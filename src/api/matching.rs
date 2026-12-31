//! Explainable ranking for track searches. Scores are evidence points, not probabilities.
use crate::{
    Card, Error, Filter, Result, SearchOptions, SectionContents, Track, VideoType, WatchOptions,
    YTMusic,
};
use futures_util::{StreamExt, stream};
use std::collections::HashSet;

/// Candidate for manual review. A mismatch never triggers a replacement.
#[derive(Clone, Debug)]
pub struct TrackMatch {
    pub track: Track,
    pub score: u8,
    pub same_title: bool,
    pub same_artist: Option<bool>,
    pub same_album: Option<bool>,
    pub seconds_apart: Option<u64>,
    pub version_conflict: bool,
    pub explicit_conflict: bool,
    pub media_conflict: bool,
}

fn normalize(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn version(title: &str) -> u16 {
    let tags = [
        "live",
        "remix",
        "cover",
        "acoustic",
        "instrumental",
        "karaoke",
        "remaster",
        "sped",
        "slowed",
        "radio",
        "mix",
        "demo",
        "nightcore",
        "unplugged",
        "extended",
        "reprise",
    ];
    title
        .split_whitespace()
        .filter_map(|word| {
            let tag = match word {
                "концерт" | "концертная" => "live",
                "ремикс" => "remix",
                "кавер" => "cover",
                "акустика" | "акустическая" => "acoustic",
                "remastered" => "remaster",
                "демо" => "demo",
                _ => word,
            };
            tags.iter().position(|t| *t == tag)
        })
        .fold(0, |bits, i| bits | (1 << i))
}

// Some catalogs append a guest credit in parentheses to an otherwise identical title.
fn title_without_guest(raw: &str) -> Option<String> {
    let raw = raw.trim_end();
    let (base, credit) = raw
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once('('))
        .or_else(|| raw.strip_suffix(']').and_then(|s| s.rsplit_once('[')))?;
    if credit.contains(['(', ')', '[', ']']) {
        return None;
    }
    let credit = normalize(credit);
    let (label, guest) = credit.split_once(' ')?;
    (matches!(label, "feat" | "ft" | "featuring") && !guest.is_empty() && version(guest) == 0)
        .then(|| normalize(base))
}

fn artists(t: &Track) -> HashSet<String> {
    t.artists
        .iter()
        .filter_map(|a| a.name.as_deref())
        .map(normalize)
        .filter(|s| !s.is_empty())
        .collect()
}

fn album(t: &Track) -> Option<String> {
    t.album
        .as_ref()?
        .name
        .as_deref()
        .map(normalize)
        .filter(|s| !s.is_empty())
}

fn video(t: &Track) -> Option<bool> {
    match t.video_type()? {
        VideoType::Audio => Some(false),
        VideoType::OfficialVideo | VideoType::UserVideo => Some(true),
        _ => None,
    }
}

impl YTMusic {
    /// Scores a single candidate locally: title 45 (35 with a missing guest credit), artists 30, duration 15, album 10.
    /// Artist, version, explicit or media conflicts and duration gaps over 15 s cap the score at 49.
    pub fn score_track(reference: &Track, candidate: &Track) -> TrackMatch {
        let original = reference.title.as_deref().unwrap_or_default();
        let alternative = candidate.title.as_deref().unwrap_or_default();
        let title = normalize(original);
        let other = normalize(alternative);
        let exact_title = !title.is_empty() && title == other;
        let same_title = exact_title
            || (!title.is_empty()
                && !other.is_empty()
                && (title_without_guest(original).as_ref() == Some(&other)
                    || title_without_guest(alternative).as_ref() == Some(&title)));
        let (a, b) = (artists(reference), artists(candidate));
        let same_artist = (!a.is_empty() && !b.is_empty()).then(|| a == b);
        let same_album = album(reference).zip(album(candidate)).map(|(a, b)| a == b);
        let seconds_apart = reference
            .duration_seconds
            .zip(candidate.duration_seconds)
            .map(|(x, y)| x.abs_diff(y));
        let version_conflict = version(&title) != version(&other);
        let explicit_conflict = reference
            .is_explicit
            .zip(candidate.is_explicit)
            .is_some_and(|(x, y)| x != y);
        let media_conflict = video(reference)
            .zip(video(candidate))
            .is_some_and(|(x, y)| x != y);
        let mut score = 35 * u8::from(same_title)
            + 10 * u8::from(exact_title)
            + 30 * u8::from(same_artist == Some(true))
            + 10 * u8::from(same_album == Some(true))
            + match seconds_apart {
                Some(0..=2) => 15,
                Some(3..=5) => 8,
                _ => 0,
            };
        if same_artist == Some(false)
            || seconds_apart.is_some_and(|s| s > 15)
            || version_conflict
            || explicit_conflict
            || media_conflict
        {
            score = score.min(49);
        }
        TrackMatch {
            track: candidate.clone(),
            score,
            same_title,
            same_artist,
            same_album,
            seconds_apart,
            version_conflict,
            explicit_conflict,
            media_conflict,
        }
    }

    /// Ranks unique playable song candidates from one search page. Never edits a playlist.
    pub async fn match_track(&self, reference: &Track) -> Result<Vec<TrackMatch>> {
        let title = reference
            .title
            .as_deref()
            .filter(|s| !normalize(s).is_empty())
            .ok_or(Error::Invalid("track title"))?;
        let mut query = title.to_owned();
        for name in reference.artists.iter().filter_map(|a| a.name.as_deref()) {
            query.push(' ');
            query.push_str(name);
        }
        let page = self
            .search_page(
                &query,
                SearchOptions {
                    filter: Some(Filter::Songs),
                    ..Default::default()
                },
            )
            .await?;
        let mut seen = HashSet::new();
        let mut results = page
            .items
            .iter()
            .filter_map(Card::track)
            .filter(|t| {
                t.is_available != Some(false)
                    && t.video_id
                        .as_deref()
                        .is_some_and(|id| !id.is_empty() && seen.insert(id))
            })
            .map(|t| Self::score_track(reference, t))
            .collect::<Vec<_>>();
        results.sort_by_key(|v| std::cmp::Reverse(v.score));
        Ok(results)
    }

    /// Preserves input order and stops on error. Set `ReadPolicy::parallelism` to overlap searches.
    pub async fn match_tracks(&self, references: &[Track]) -> Result<Vec<Vec<TrackMatch>>> {
        let mut out: Vec<_> = (0..references.len()).map(|_| Vec::new()).collect();
        let mut searches = stream::iter(0..references.len())
            .map(|i| async move { (i, self.match_track(&references[i]).await) })
            .buffer_unordered(self.batch_parallelism());
        while let Some((index, result)) = searches.next().await {
            out[index] = result?;
        }
        Ok(out)
    }

    /// Reads track cards from the related sections for a video. Excludes the seed and repeated IDs.
    pub async fn find_similar_tracks(&self, video_id: &str) -> Result<Vec<Track>> {
        let queue = self
            .get_watch_playlist(WatchOptions {
                video_id: Some(video_id),
                limit: 1,
                ..Default::default()
            })
            .await?;
        let related = queue.related.ok_or(Error::Format("queue.related"))?;
        let mut seen = HashSet::from([video_id.to_owned()]);
        let mut out = Vec::new();
        for section in self.get_song_related(&related).await? {
            if let SectionContents::Items(items) = section.contents {
                for item in items {
                    if let Card::Song(t) | Card::Track(t) | Card::Video(t) = item
                        && t.is_available != Some(false)
                        && t.video_id
                            .as_ref()
                            .is_some_and(|id| !id.is_empty() && seen.insert(id.clone()))
                    {
                        out.push(t);
                    }
                }
            }
        }
        Ok(out)
    }
}
