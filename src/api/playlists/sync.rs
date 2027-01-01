//! Playlist snapshots and bounded edits. Never infer an occurrence ID from a video ID.
use super::*;
use std::collections::{HashMap, VecDeque};

/// Counts refer to the supplied tracks, even for a partially loaded playlist.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct PlaylistStats {
    pub total: usize,
    pub unique: usize,
    pub duplicates: usize,
    pub unidentified: usize,
    pub unavailable: usize,
    pub known_seconds: u64,
}

/// Positions are zero-based. Each target occurrence can match only once.
#[derive(Debug, PartialEq, Eq)]
pub struct PlaylistDiff {
    /// Missing IDs in source order, including missing repeats.
    pub add: Vec<String>,
    /// Unmatched target positions.
    pub remove: Vec<usize>,
    /// For each source position, its target position or None for a new item.
    pub order: Vec<Option<usize>>,
}

/// A preview tied to two complete snapshots. Obtain a fresh plan after any change.
pub struct PlaylistSync {
    /// Review before applying. Changes to this field invalidate the plan.
    pub changes: PlaylistDiff,
    source: String,
    target: String,
    wanted: Vec<String>,
    current: Vec<PlaylistEntry>,
}

fn ids(tracks: &[Track]) -> Result<Vec<&str>> {
    tracks
        .iter()
        .map(|t| {
            t.video_id
                .as_deref()
                .filter(|v| valid_id(v))
                .ok_or(Error::Invalid("unidentified playlist track"))
        })
        .collect()
}

fn entries(tracks: &[Track]) -> Result<Vec<PlaylistEntry>> {
    let mut seen = HashSet::new();
    tracks
        .iter()
        .map(|t| {
            let e = PlaylistEntry::try_from(t)?;
            if !seen.insert(e.set_video_id.clone()) {
                return Err(Error::Format("playlist.duplicateEntry"));
            }
            Ok(e)
        })
        .collect()
}

fn check_removal(n: usize, len: usize) -> Result<()> {
    if n > 10 || n > len / 2 {
        return Err(Error::Invalid("bulk playlist removal"));
    }
    Ok(())
}

impl YTMusic {
    /// Summarizes tracks without guessing the identity of unavailable items.
    pub fn get_playlist_stats(tracks: &[Track]) -> PlaylistStats {
        let mut stats = PlaylistStats {
            total: tracks.len(),
            ..Default::default()
        };
        let mut seen = HashSet::new();
        for t in tracks {
            if let Some(id) = t.video_id.as_deref().filter(|v| valid_id(v)) {
                if !seen.insert(id) {
                    stats.duplicates += 1;
                }
            } else {
                stats.unidentified += 1;
            }
            if t.is_available == Some(false) {
                stats.unavailable += 1;
            }
            stats.known_seconds = stats
                .known_seconds
                .saturating_add(t.duration_seconds.unwrap_or_default());
        }
        stats.unique = seen.len();
        stats
    }
    /// Returns positions of second and later occurrences, skipping unknown IDs.
    pub fn find_playlist_duplicates(tracks: &[Track]) -> Vec<usize> {
        let mut seen = HashSet::new();
        tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let id = t.video_id.as_deref().filter(|v| valid_id(v))?;
                (!seen.insert(id)).then_some(i)
            })
            .collect()
    }
    /// Compares the supplied tracks, preserving order and multiplicity. No network access.
    pub fn compare_playlists(source: &[Track], target: &[Track]) -> Result<PlaylistDiff> {
        let mut by_id: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (index, id) in ids(target)?.into_iter().enumerate() {
            by_id.entry(id).or_default().push_back(index);
        }
        let mut add = Vec::new();
        let mut used = vec![false; target.len()];
        let mut order = Vec::with_capacity(source.len());
        for id in ids(source)? {
            let pos = by_id.get_mut(id).and_then(VecDeque::pop_front);
            if let Some(i) = pos {
                used[i] = true;
            } else {
                add.push(id.to_owned())
            }
            order.push(pos);
        }
        let remove = used
            .into_iter()
            .enumerate()
            .filter_map(|(i, used)| (!used).then_some(i))
            .collect();
        Ok(PlaylistDiff { add, remove, order })
    }

    async fn snapshot(&self, id: &str, editable: bool) -> Result<Playlist> {
        let page = self.read_snapshot(id, editable).await?;
        if page
            .track_count
            .is_some_and(|n| n != page.tracks.len() as u64)
        {
            return Err(Error::Format("playlist.incomplete"));
        }
        Ok(page)
    }

    async fn read_snapshot(&self, id: &str, editable: bool) -> Result<Playlist> {
        let (mut page, pager) = self
            .playlist_pages(
                id,
                PlaylistOptions {
                    limit: None,
                    ..Default::default()
                },
                super::Reading::Snapshot,
            )
            .await?;
        page.tracks = pager.items;
        if editable && page.owned != Some(true) {
            return Err(Error::Invalid("owned playlist required"));
        }
        ids(&page.tracks)?;
        Ok(page)
    }

    // Only repeat reads. Block further writes while the outcome is uncertain.
    async fn updated_entries(
        &self,
        id: &str,
        before: &[PlaylistEntry],
        expected_len: usize,
    ) -> Result<Vec<PlaylistEntry>> {
        let mut lagging = None;
        for delay in [0, 500, 1500] {
            if delay > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
            let page = self
                .read_snapshot(id, true)
                .await
                .map_err(|_| Error::UnknownOutcome)?;
            let current = entries(&page.tracks).map_err(|_| Error::UnknownOutcome)?;
            // A stale read can return the original rows between two views of the edit.
            // Keep the candidate until its entries and count agree in the same response.
            if current == before
                && page
                    .track_count
                    .is_some_and(|n| n == before.len() as u64 || n == expected_len as u64)
            {
                continue;
            }
            if lagging.as_ref().is_some_and(|seen| seen != &current) {
                return Err(Error::UnknownOutcome);
            }
            // Header and rows can reflect the same edit at different times.
            if page.track_count.is_some_and(|n| n != current.len() as u64) {
                if page.track_count == Some(before.len() as u64) && current.len() == expected_len {
                    lagging = Some(current);
                    continue;
                }
                return Err(Error::UnknownOutcome);
            }
            if current != before {
                if lagging.is_some() && page.track_count.is_none() {
                    return Err(Error::UnknownOutcome);
                }
                return Ok(current);
            }
        }
        Err(Error::UnknownOutcome)
    }

    async fn source_matches(&self, plan: &PlaylistSync) -> Result<bool> {
        let source = self.snapshot(&plan.source, false).await?;
        if !plan.changes.remove.is_empty() && source.track_count.is_none() {
            return Err(Error::Format("playlist.incomplete"));
        }
        Ok(ids(&source.tracks)? == plan.wanted)
    }

    // Keep the final reads, write and verification under the same client lock.
    async fn checked_edit<'a>(
        &self,
        id: &str,
        before: &[PlaylistEntry],
        expected: impl Iterator<Item = &'a PlaylistEntry>,
        added: &[&str],
        plan: Option<&PlaylistSync>,
        request: impl Future<Output = Result<PlaylistEdit>>,
    ) -> Result<bool> {
        let mut pending = self.playlist_edits.lock().await;
        let fresh = self.snapshot(id, true).await?;
        if entries(&fresh.tracks)? != before {
            return Err(Error::Invalid("stale playlist target"));
        }
        let expected: Vec<_> = expected.collect();
        if expected.len() < before.len() && fresh.track_count.is_none() {
            return Err(Error::Format("playlist.incomplete"));
        }
        drop(fresh);
        // The source may have changed while fetching the target.
        if let Some(plan) = plan
            && !self.source_matches(plan).await?
        {
            return Err(Error::Invalid("stale playlist plan"));
        }
        if let Some(counts) = pending.get(id) {
            let mut remaining = counts.clone();
            for entry in before {
                if let Some(n) = remaining.get_mut(&entry.video_id) {
                    *n = n.saturating_sub(1);
                }
            }
            if remaining.values().any(|&n| n != 0) {
                return Err(Error::UnknownOutcome);
            }
            pending.remove(id);
        }
        if added.is_empty() && expected.iter().copied().eq(before) {
            return Ok(true);
        }
        if !added.is_empty() {
            // Reserve before sending: dropping the future can also leave an uncertain write.
            let mut counts = HashMap::new();
            for &video in added {
                *counts.entry(video.to_owned()).or_insert(0) += 1;
            }
            for entry in before {
                if let Some(n) = counts.get_mut(&entry.video_id) {
                    *n += 1;
                }
            }
            pending.insert(id.to_owned(), counts);
        }
        if let Err(err) = request.await.and_then(|edit| confirm_edit(&edit)) {
            if !matches!(err, Error::UnknownOutcome) {
                pending.remove(id);
            }
            return Err(err);
        }
        let current = self
            .updated_entries(id, before, expected.len() + added.len())
            .await?;
        if current.len() != expected.len() + added.len() {
            return Err(Error::UnknownOutcome);
        }
        // The playlist's insert-at-top setting moves the whole new batch, never old entries.
        let matches = |old: &[PlaylistEntry], new: &[PlaylistEntry]| {
            old.iter().eq(expected.iter().copied())
                && new
                    .iter()
                    .map(|e| e.video_id.as_str())
                    .eq(added.iter().copied())
        };
        let (old, tail) = current.split_at(expected.len());
        let (head, rest) = current.split_at(added.len());
        if !matches(old, tail) && !matches(rest, head) {
            return Err(Error::UnknownOutcome);
        }
        pending.remove(id);
        if let Some(plan) = plan
            && plan.changes.add.is_empty()
            && plan.changes.remove.is_empty()
        {
            return self
                .source_matches(plan)
                .await
                .map_err(|_| Error::UnknownOutcome);
        }
        Ok(true)
    }

    async fn append_checked(
        &self,
        id: &str,
        before: &[PlaylistEntry],
        missing: &[&str],
        plan: Option<&PlaylistSync>,
    ) -> Result<()> {
        if missing.is_empty() {
            return Ok(());
        }
        if missing.len() > 100 {
            return Err(Error::Invalid("more than 100 playlist additions"));
        }
        self.checked_edit(
            id,
            before,
            before.iter(),
            missing,
            plan,
            self.add_playlist_items(id, missing, None, plan.is_some()),
        )
        .await
        .map(|_| ())
    }

    /// Adds each absent ID once to an owned playlist. Returns the verified additions in order.
    /// Up to 100 additions, in one batch at either end. Existing occurrence IDs must stay in order.
    /// After [`Error::UnknownOutcome`] inspect the list before any further edit.
    /// This client blocks checked writes until it can observe the outstanding additions.
    /// Other clients and direct edits are not covered by this in-memory check.
    pub async fn add_missing_playlist_items(
        &self,
        id: &str,
        video_ids: &[&str],
    ) -> Result<Vec<String>> {
        self.require_auth()?;
        let id = playlist_key(id)?;
        for v in video_ids {
            if !valid_id(v) {
                return Err(Error::Invalid("videoId"));
            }
        }
        if video_ids.is_empty() {
            return Ok(Vec::new());
        }
        let tracks = self.snapshot(id, true).await?.tracks;
        let mut known: HashSet<_> = ids(&tracks)?.into_iter().collect();
        let missing: Vec<_> = video_ids
            .iter()
            .copied()
            .filter(|&id| known.insert(id))
            .collect();
        self.append_checked(id, &entries(&tracks)?, &missing, None)
            .await?;
        Ok(missing.into_iter().map(str::to_owned).collect())
    }

    /// Reads both lists in full. A sync target must be owned and have unique entry IDs.
    /// A plan that would remove entries requires confirmed track counts on both lists.
    pub async fn plan_playlist_sync(&self, source: &str, target: &str) -> Result<PlaylistSync> {
        self.require_auth()?;
        let (source, target) = (playlist_key(source)?, playlist_key(target)?);
        if source == target {
            return Err(Error::Invalid("identical playlists"));
        }
        let from = self.snapshot(source, false).await?;
        if from.tracks.is_empty() {
            return Err(Error::Invalid("empty sync source"));
        }
        let to = self.snapshot(target, true).await?;
        let changes = Self::compare_playlists(&from.tracks, &to.tracks)?;
        if !changes.remove.is_empty() && (from.track_count.is_none() || to.track_count.is_none()) {
            return Err(Error::Format("playlist.incomplete"));
        }
        Ok(PlaylistSync {
            changes,
            source: source.into(),
            target: target.into(),
            wanted: ids(&from.tracks)?.into_iter().map(str::to_owned).collect(),
            current: entries(&to.tracks)?,
        })
    }

    /// Adds missing occurrences only. Existing entries and intentional repeats are retained.
    pub async fn merge_playlists(&self, source: &str, target: &str) -> Result<Vec<String>> {
        let plan = self.plan_playlist_sync(source, target).await?;

        let missing = plan
            .changes
            .add
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        self.append_checked(&plan.target, &plan.current, &missing, Some(&plan))
            .await?;
        Ok(plan.changes.add)
    }

    /// Copies a playlist into a new private playlist using the service's copy action.
    pub async fn copy_playlist(&self, source: &str, title: &str) -> Result<String> {
        self.create_playlist(
            title,
            "",
            CreatePlaylist {
                source_playlist: Some(source),
                ..Default::default()
            },
        )
        .await
    }

    /// Removes only supplied duplicate occurrences. Never removes a first occurrence.
    /// If the count lags behind the rows, only reads are repeated. The original
    /// entries may reappear while waiting for the confirmed result.
    pub async fn remove_playlist_duplicates(
        &self,
        id: &str,
        selected: &[PlaylistEntry],
    ) -> Result<()> {
        self.require_auth()?;
        let id = playlist_key(id)?;
        if selected.is_empty() {
            return Ok(());
        }
        let tracks = self.snapshot(id, true).await?.tracks;
        let all = entries(&tracks)?;
        check_removal(selected.len(), all.len())?;
        let mut indices = HashSet::new();
        for i in Self::find_playlist_duplicates(&tracks) {
            if selected.contains(&all[i]) {
                indices.insert(i);
            }
        }
        if indices.len() != selected.len() {
            return Err(Error::Invalid("duplicate selection"));
        }
        let remaining = all
            .iter()
            .enumerate()
            .filter_map(|(i, e)| (!indices.contains(&i)).then_some(e));
        self.checked_edit(
            id,
            &all,
            remaining,
            &[],
            None,
            self.remove_playlist_items(id, selected),
        )
        .await
        .map(|_| ())
    }

    /// Applies a complete permutation of an owned playlist. At most 100 moves per call.
    pub async fn reorder_playlist_items(&self, id: &str, order: &[PlaylistEntry]) -> Result<()> {
        self.require_auth()?;
        let id = playlist_key(id)?;
        let current = entries(&self.snapshot(id, true).await?.tracks)?;
        self.reorder(id, &current, order, None).await.map(|_| ())
    }

    async fn reorder(
        &self,
        id: &str,
        before: &[PlaylistEntry],
        order: &[PlaylistEntry],
        plan: Option<&PlaylistSync>,
    ) -> Result<bool> {
        if before.len() != order.len() {
            return Err(Error::Invalid("playlist order length"));
        }
        let mut current = before.iter().collect::<Vec<_>>();
        let mut actions = Vec::new();
        for (i, entry) in order.iter().enumerate() {
            if current[i] == entry {
                continue;
            }
            let offset = current[i..]
                .iter()
                .position(|&v| v == entry)
                .ok_or(Error::Invalid("playlist order"))?;
            if actions.len() >= 100 {
                return Err(Error::Invalid("more than 100 playlist moves"));
            }
            actions.push(json!({"action":"ACTION_MOVE_VIDEO_BEFORE","setVideoId":entry.set_video_id,"movedSetVideoIdSuccessor":current[i].set_video_id}));
            current[i..=i + offset].rotate_right(1);
        }
        if actions.is_empty() && plan.is_none() {
            return Ok(true);
        }
        self.checked_edit(id, before, order.iter(), &[], plan, async {
            self.update_playlist(id, actions).await.map(edit_result)
        })
        .await
    }

    /// Applies one reviewed stage: additions, removals, or reordering, in that order.
    /// Returns true when the last verified target matches the rechecked source. Reads and writes
    /// are not atomic. On false inspect a fresh plan before continuing, even after reordering.
    /// Refuses stale plans, removal of over ten entries or more than half the target.
    pub async fn sync_playlists(&self, plan: &PlaylistSync) -> Result<bool> {
        let fresh = self.plan_playlist_sync(&plan.source, &plan.target).await?;
        if fresh.wanted != plan.wanted
            || fresh.current != plan.current
            || fresh.changes != plan.changes
        {
            return Err(Error::Invalid("stale playlist plan"));
        }
        let diff = &fresh.changes;
        let id = &fresh.target;
        check_removal(diff.remove.len(), fresh.current.len())?;
        if !diff.add.is_empty() {
            let missing = diff.add.iter().map(String::as_str).collect::<Vec<_>>();
            self.append_checked(id, &fresh.current, &missing, Some(&fresh))
                .await?;
            return Ok(false);
        }
        if !diff.remove.is_empty() {
            let remove = diff
                .remove
                .iter()
                .map(|&i| fresh.current[i].clone())
                .collect::<Vec<_>>();
            let remaining = fresh.current.iter().filter(|v| !remove.contains(v));
            self.checked_edit(
                id,
                &fresh.current,
                remaining,
                &[],
                Some(&fresh),
                self.remove_playlist_items(id, &remove),
            )
            .await?;
            return Ok(false);
        }
        let order = diff
            .order
            .iter()
            .flatten()
            .map(|&i| fresh.current[i].clone())
            .collect::<Vec<_>>();
        self.reorder(id, &fresh.current, &order, Some(&fresh)).await
    }
}
