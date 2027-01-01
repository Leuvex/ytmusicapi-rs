//! Per-client read limits, without logging request bodies or credentials.
use crate::{Album, Error, Result, YTMusic};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{OnceCell, Semaphore};

/// Optional controls for JSON reads. The client timeout is the budget across attempts.
#[derive(Clone, Copy, Debug)]
pub struct ReadPolicy {
    /// Total attempts per read, including the initial request. Between one and five.
    pub max_attempts: u8,
    /// Maximum simultaneous JSON reads. Zero disables the limit and keeps batch reads sequential.
    /// Positive values also enable independent batches, capped at eight workers per call.
    pub parallelism: usize,
    /// Retain up to 16 successful albums for this long. Zero only shares in-flight reads.
    pub album_ttl: Duration,
}
impl Default for ReadPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 1,
            parallelism: 0,
            album_ttl: Duration::ZERO,
        }
    }
}

/// Per-client counters for JSON reads, excluding login, site discovery and writes.
#[derive(Clone, Copy, Default, Debug)]
pub struct ReadStats {
    pub requests: u64,
    pub retries: u64,
    pub rate_limits: u64,
    pub shared: u64,
    pub cache_hits: u64,
    /// Most recent valid Retry-After, in seconds when received. Later missing or invalid
    /// headers leave this statistic intact and never reuse it as a delay.
    pub retry_after_seconds: Option<u64>,
}

type Slot = Arc<OnceCell<(Instant, Result<Album>)>>;

// Counters and cached reads can be discarded. Never reuse a partially updated cache.
fn lock_or_reset<T: Default>(state: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    state.lock().unwrap_or_else(|error| {
        let mut guard = error.into_inner();
        *guard = T::default();
        state.clear_poison();
        guard
    })
}

#[test]
fn poisoned_cache_is_discarded_once() {
    let cache = Mutex::new(vec![1]);
    let _ = std::panic::catch_unwind(|| {
        let _guard = cache.lock().unwrap();
        panic!("interrupted update");
    });
    let mut guard = lock_or_reset(&cache);
    assert!(guard.is_empty());
    guard.push(2);
    drop(guard);
    assert_eq!(*lock_or_reset(&cache), [2]);
}

// The initiating caller keeps the original non-Clone transport or decoder error.
fn shared_error(error: &Error) -> Error {
    use std::io::ErrorKind;
    match error {
        Error::Network(e) if e.is_timeout() => Error::Io(ErrorKind::TimedOut.into()),
        Error::Network(_) => Error::Io(ErrorKind::NotConnected.into()),
        Error::Io(e) => Error::Io(e.kind().into()),
        Error::Json(_) => Error::Format("album JSON"),
        Error::Http(code) => Error::Http(*code),
        Error::Format(field) => Error::Format(field),
        Error::Invalid(field) => Error::Invalid(field),
        Error::OAuth(reason) => Error::OAuth(reason),
        Error::AuthenticationRequired => Error::AuthenticationRequired,
        Error::SessionExpired => Error::SessionExpired,
        Error::Rejected => Error::Rejected,
        Error::PlaylistUnavailable => Error::PlaylistUnavailable,
        Error::ConfirmationRequired => Error::ConfirmationRequired,
        Error::UnknownOutcome => Error::UnknownOutcome,
        Error::PaginationLoop => Error::PaginationLoop,
    }
}
#[derive(Default)]
pub(crate) struct Reads {
    policy: ReadPolicy,
    permits: Option<Semaphore>,
    stats: Mutex<ReadStats>,
    albums: Mutex<HashMap<String, Slot>>,
}

impl YTMusic {
    /// Installs new read settings, resetting the cache and counters. Does not affect writes.
    pub fn with_read_policy(mut self, policy: ReadPolicy) -> Result<Self> {
        if !(1..=5).contains(&policy.max_attempts) || policy.parallelism > Semaphore::MAX_PERMITS {
            return Err(Error::Invalid("read policy"));
        }
        self.reads = Reads {
            policy,
            permits: (policy.parallelism != 0).then(|| Semaphore::new(policy.parallelism)),
            ..Default::default()
        };
        Ok(self)
    }
    /// Returns aggregate read counters for this client.
    pub fn read_stats(&self) -> ReadStats {
        *lock_or_reset(&self.reads.stats)
    }

    pub(crate) fn verification_attempts(&self) -> u8 {
        self.reads.policy.max_attempts
    }

    pub(crate) fn batch_parallelism(&self) -> usize {
        self.reads.policy.parallelism.clamp(1, 8)
    }
    /// Evicts cached albums and detaches pending lookups without cancelling active callers.
    pub fn clear_cache(&self) {
        lock_or_reset(&self.reads.albums).clear()
    }

    pub(crate) async fn shared_album(
        &self,
        id: &str,
        fetch: impl Future<Output = Result<Album>>,
    ) -> Result<Album> {
        let ttl = self.reads.policy.album_ttl;
        let slot = {
            let mut slots = lock_or_reset(&self.reads.albums);
            slots.retain(|_, cell| match cell.get() {
                Some((when, value)) => value.is_ok() && when.elapsed() < ttl,
                None => Arc::strong_count(cell) > 1,
            });
            if let Some(cell) = slots.get(id) {
                let mut stats = lock_or_reset(&self.reads.stats);
                if cell.initialized() {
                    stats.cache_hits += 1;
                } else {
                    stats.shared += 1;
                }
                cell.clone()
            } else {
                let cell = Arc::new(OnceCell::new());
                slots.insert(id.to_owned(), cell.clone());
                cell
            }
        };
        let mut original = None;
        let result = slot
            .get_or_init(|| async {
                let value = fetch.await.map_err(|error| {
                    let shared = shared_error(&error);
                    original = Some(error);
                    shared
                });
                (Instant::now(), value)
            })
            .await;
        {
            let mut slots = lock_or_reset(&self.reads.albums);
            if ttl.is_zero() || result.1.is_err() {
                if slots.get(id).is_some_and(|other| Arc::ptr_eq(other, &slot)) {
                    slots.remove(id);
                }
            } else if slots.len() > 16 {
                // Pending reads are shared independently of the completed cache budget.
                let ready = slots.iter().filter_map(|(key, cell)| {
                    let (when, album) = cell.get()?;
                    album.is_ok().then_some((key, *when))
                });
                if ready.clone().nth(16).is_some()
                    && let Some((oldest, _)) = ready.min_by_key(|(_, when)| *when)
                {
                    let oldest = oldest.clone();
                    slots.remove(&oldest);
                }
            }
        }
        result
            .1
            .as_ref()
            .cloned()
            .map_err(|e| original.unwrap_or_else(|| shared_error(e)))
    }

    pub(crate) async fn read_json(
        &self,
        request: reqwest::RequestBuilder,
        authenticated: bool,
        mode: crate::decode::Read,
    ) -> Result<serde_json::Value> {
        let started = Instant::now();
        let mut attempt = 0;
        let mut next = Some(request);
        loop {
            let permit = match &self.reads.permits {
                Some(s) => Some(
                    tokio::time::timeout(
                        self.request_timeout.saturating_sub(started.elapsed()),
                        s.acquire(),
                    )
                    .await
                    .map_err(|_| Error::Io(std::io::ErrorKind::TimedOut.into()))?
                    .expect("private semaphore"),
                ),
                None => None,
            };
            let req = next.take().expect("pending request");
            attempt += 1;
            if attempt < self.reads.policy.max_attempts {
                next = req.try_clone();
            }
            let remaining = self.request_timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(Error::Io(std::io::ErrorKind::TimedOut.into()));
            }
            {
                let mut stats = lock_or_reset(&self.reads.stats);
                stats.requests += 1;
                if attempt > 1 {
                    stats.retries += 1;
                }
            }
            let response = crate::http::execute(req.timeout(remaining), attempt > 1).await;
            let mut delay = None;
            if let Ok(res) = &response {
                let status = res.status().as_u16();
                if matches!(status, 429 | 500 | 502..=504) {
                    if let Some(value) = res.headers().get(reqwest::header::RETRY_AFTER) {
                        delay = value.to_str().ok().and_then(retry_after);
                        if delay.is_none() {
                            next = None;
                        }
                    }
                    let mut stats = lock_or_reset(&self.reads.stats);
                    if status == 429 {
                        stats.rate_limits += 1;
                    }
                    if delay.is_some() {
                        stats.retry_after_seconds = delay;
                    }
                }
            }
            let result = match response {
                Ok(res) => Self::decode_api(res, authenticated, mode).await,
                Err(e) => Err(e.into()),
            };
            drop(permit);
            let retry = match &result {
                Err(Error::Http(429 | 500 | 502..=504)) => true,
                Err(Error::Network(e)) => e.is_timeout() || e.is_connect() || e.is_body(),
                _ => false,
            };
            let wait = delay
                .map(Duration::from_secs)
                .unwrap_or_else(|| Duration::from_millis(200 << (attempt - 1)));
            if next.is_none()
                || !retry
                || wait >= self.request_timeout.saturating_sub(started.elapsed())
            {
                return result;
            }
            tokio::time::sleep(wait).await;
        }
    }
}

fn retry_after(value: &str) -> Option<u64> {
    let val = value.trim();
    if let Ok(n) = val.parse::<u64>() {
        return Some(n);
    }
    let date =
        time::OffsetDateTime::parse(val, &time::format_description::well_known::Rfc2822).ok()?;
    Some((date.unix_timestamp() - time::OffsetDateTime::now_utc().unix_timestamp()).max(0) as u64)
}

// Clear both before and after a mutation, including cancellation and ambiguous outcomes.
pub(crate) struct Mutation<'a>(&'a YTMusic);
impl YTMusic {
    pub(crate) fn mutating(&self) -> Mutation<'_> {
        self.clear_cache();
        Mutation(self)
    }
}
impl Drop for Mutation<'_> {
    fn drop(&mut self) {
        self.0.clear_cache();
    }
}
