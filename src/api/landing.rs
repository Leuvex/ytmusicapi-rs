//! Mixed library landing page and its server-provided filters.
use super::{ReadReport, Reading};
use crate::{
    Card, Error, Pager, Result, YTMusic,
    content::*,
    page::{Page, contents, section_list},
};
use serde_json::{Value, json};

const LANDING: &str = "FEmusic_library_landing";

/// Filter returned by YouTube Music. Navigation data stays inside the pager.
#[derive(serde::Serialize)]
pub struct LibraryFilter {
    /// Localized button label.
    pub title: String,
    /// Selection as reported by the current response.
    pub selected: bool,
    #[serde(skip)]
    body: Value,
}

/// Counts cards in a snapshot, including repeated and unrecognized entries.
#[derive(Default, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LibraryStats {
    pub tracks: usize,
    pub playlists: usize,
    pub albums: usize,
    pub artists: usize,
    pub profiles: usize,
    pub podcasts: usize,
    pub episodes: usize,
    pub unknown: usize,
}

/// Localized order offered by this library page. The opaque command stays private.
#[derive(serde::Serialize)]
pub struct LibrarySort {
    pub title: String,
    #[serde(skip)]
    token: String,
}

fn sorts(section: &Value) -> Vec<LibrarySort> {
    let header = &section["header"]["musicSideAlignedItemRenderer"];
    list(&header["endItems"]).iter()
        .flat_map(|row|list(&row["musicSortFilterButtonRenderer"]["menu"]["musicMultiSelectMenuRenderer"]["options"]))
        .filter_map(|row|{
            let option=&row["musicMultiSelectMenuItemRenderer"];
            let commands=list(&option["selectedCommand"]["commandExecutorCommand"]["commands"]);
            let token=commands.iter().find_map(|c|c.pointer("/browseSectionListReloadEndpoint/continuation/reloadContinuationData/continuation")?.as_str().filter(|v|!v.is_empty()))?;
            Some(LibrarySort{title:text(&option["title"])?,token:token.to_owned()})
        }).collect()
}

fn filters(section: &Value) -> Vec<LibraryFilter> {
    let header = &section["header"]["musicSideAlignedItemRenderer"];
    list(&header["startItems"])
        .iter()
        .flat_map(|r| list(&r["chipCloudRenderer"]["chips"]))
        .filter_map(|row| {
            let chip = &row["chipCloudChipRenderer"];
            let nav = &chip["navigationEndpoint"];
            let ep = std::iter::once(nav)
                .chain(list(&nav["commandExecutorCommand"]["commands"]))
                .filter_map(|v| v.get("browseEndpoint"))
                .find(|e| {
                    e["browseId"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("FEmusic_"))
                })?;
            let mut body = json!({"browseId":ep["browseId"]});
            if let Some(params) = ep["params"].as_str() {
                body["params"] = params.into();
            }
            Some(LibraryFilter {
                title: text(&chip["text"])?,
                selected: chip["isSelected"] == true,
                body,
            })
        })
        .collect()
}

fn cards(rows: &[Value]) -> Result<Vec<Card>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(v) = row.get(TILE) {
            let card = tile(v)?;
            out.push(match card {
                Card::Artist(a)
                    if page_type(title_link(v)).or_else(|| page_type(v))
                        == Some("MUSIC_PAGE_TYPE_USER_CHANNEL") =>
                {
                    Card::Profile(a)
                }
                c => c,
            });
        } else if let Some(v) = row.get(ROW) {
            out.push(Card::media(flat(v)?, v));
        } else if let Some(v) = row.get(EPISODE) {
            out.push(Card::Episode(crate::cards::parse(
                episode(v)?,
                "library.episode",
            )?));
        } else if row.get("continuationItemRenderer").is_none() {
            out.push(Card::Unknown(row.clone()));
        }
    }
    Ok(out)
}

impl YTMusic {
    /// Reads whole pages of the signed-in mixed library. Use Some(0) for the first page.
    pub async fn get_library(&self, limit: Option<usize>) -> Result<Vec<Card>> {
        let mut page = self.get_library_page().await?;
        page.fill(limit.unwrap_or(usize::MAX)).await?;
        Ok(page.items)
    }
    /// Reads the first page of the mixed library, including filter buttons.
    /// All initial shelves appear before their continuations, which load in shelf order.
    pub async fn get_library_page(&self) -> Result<Pager<'_, Card>> {
        self.landing(json!({"browseId":LANDING}), Reading::Normal)
            .await
    }

    /// Displays usable mixed library cards, reporting damaged rows across pages.
    pub async fn get_library_with_report(
        &self,
        limit: Option<usize>,
    ) -> Result<ReadReport<Vec<Card>>> {
        let mode = Reading::report();
        let mut page = self
            .landing(json!({"browseId":LANDING}), mode.clone())
            .await?;
        page.fill(limit.unwrap_or(usize::MAX)).await?;
        mode.finish(page.items)
    }

    async fn landing(&self, body: Value, mode: Reading) -> Result<Pager<'_, Card>> {
        self.require_auth()?;
        let response = self.post("browse", &body, None).await?;
        let section = if body.get("continuation").is_some() {
            response
                .pointer("/continuationContents/sectionListContinuation")
                .ok_or(Error::Format("library.sort"))?
        } else {
            section_list(&response)?
        };
        let mut pager = Pager::new(self, body, Vec::new());
        pager.library_filters = Some(filters(section));
        pager.library_sorts = sorts(section).into_boxed_slice();
        let mut known = false;
        for row in contents(section)? {
            let group = match row.get("itemSectionRenderer") {
                Some(inner) => contents(inner)?,
                None => std::slice::from_ref(row),
            };
            for row in group {
                let (kind, shelf, key) = if let Some(g) = row.get("gridRenderer") {
                    (Page::Grid, g, "items")
                } else if let Some(s) = row.get("musicShelfRenderer") {
                    (Page::Shelf, s, "contents")
                } else {
                    known |= row.get("messageRenderer").is_some()
                        || row.get("musicNotifierShelfRenderer").is_some();
                    continue;
                };
                known = true;
                let rows = shelf[key]
                    .as_array()
                    .ok_or(Error::Format("library.items"))?;
                let (rows, token) = crate::page::checked_rows(shelf, rows)?;
                pager.items.extend(mode.rows(rows, cards)?);
                let mode = mode.clone();
                pager.follow(kind, token, move |rows| mode.rows(rows, cards));
            }
        }
        if !known && !contents(section)?.is_empty() {
            return Err(Error::Format("library.shelf"));
        }
        Ok(pager)
    }
    /// Counts only the supplied cards. No requests or implicit deduplication.
    pub fn get_library_stats(cards: &[Card]) -> LibraryStats {
        let mut stats = LibraryStats::default();
        for card in cards {
            let count = match card {
                Card::Track(_) | Card::Song(_) | Card::Video(_) => &mut stats.tracks,
                Card::Playlist(_) => &mut stats.playlists,
                Card::Album(_) => &mut stats.albums,
                Card::Artist(_) => &mut stats.artists,
                Card::Profile(_) => &mut stats.profiles,
                Card::Podcast(_) => &mut stats.podcasts,
                Card::Episode(_) => &mut stats.episodes,
                Card::Unknown(_) => &mut stats.unknown,
            };
            *count += 1;
        }
        stats
    }
}

impl Pager<'_, Card> {
    /// Lists the sort choices returned with the current library page.
    pub fn library_sorts(&self) -> &[LibrarySort] {
        &self.library_sorts
    }

    /// Reloads the current library section using its own sort command. Preserves state on errors.
    pub async fn apply_library_sort(&mut self, index: usize) -> Result<()> {
        let sort = self
            .library_sorts
            .get(index)
            .ok_or(Error::Invalid("library sort"))?;
        let mut next = self
            .client
            .as_ref()
            .landing(json!({"continuation":sort.token}), Reading::Normal)
            .await?;
        if next.library_sorts.is_empty() {
            next.library_sorts = std::mem::take(&mut self.library_sorts);
        }
        if next.library_filters().is_empty() {
            next.library_filters = self.library_filters.take();
        }
        *self = next.with_client(self.client.clone());
        Ok(())
    }
    /// Localized library filters. Empty for non-library pages.
    pub fn library_filters(&self) -> &[LibraryFilter] {
        self.library_filters.as_deref().unwrap_or_default()
    }

    /// Replaces this library page on success only. None restores the unfiltered page.
    pub async fn apply_library_filter(&mut self, index: Option<usize>) -> Result<()> {
        let filters = self
            .library_filters
            .as_ref()
            .ok_or(Error::Invalid("library pager"))?;
        let body = if let Some(i) = index {
            let filter = filters.get(i).ok_or(Error::Invalid("library filter"))?;
            if filter.selected {
                return Ok(());
            }
            filter.body.clone()
        } else {
            json!({"browseId":LANDING})
        };
        let next = self.client.as_ref().landing(body, Reading::Normal).await?;
        *self = next.with_client(self.client.clone());
        Ok(())
    }
}

/// Occurrence-level differences. Items without a stable key are reported separately.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct LibraryChanges {
    pub added: Vec<usize>,
    pub removed: Vec<usize>,
    pub unidentified_before: Vec<usize>,
    pub unidentified_after: Vec<usize>,
}

fn key(card: &Card) -> Option<(&'static str, &str)> {
    let (kind, id) = match card {
        Card::Song(t) | Card::Video(t) | Card::Track(t) => ("track", t.video_id.as_deref()),
        Card::Playlist(p) => ("playlist", p.playlist_id.as_deref()),
        Card::Album(a) => ("album", a.browse_id.as_deref()),
        Card::Artist(a) => ("artist", a.browse_id.as_deref()),
        Card::Profile(p) => ("profile", p.browse_id.as_deref()),
        Card::Podcast(p) => (
            "podcast",
            p.podcast_id.as_deref().or(p.browse_id.as_deref()),
        ),
        Card::Episode(e) => ("episode", e.video_id.as_deref().or(e.browse_id.as_deref())),
        Card::Unknown(_) => return None,
    };
    Some((kind, id.filter(|id| !id.is_empty())?))
}

impl YTMusic {
    /// Compares two snapshots by card kind and ID, preserving multiplicity and ignoring reordering.
    pub fn get_library_changes(before: &[Card], after: &[Card]) -> LibraryChanges {
        use std::collections::{HashMap, VecDeque};
        let mut changes = LibraryChanges::default();
        let mut positions: HashMap<_, VecDeque<usize>> = HashMap::new();
        for (i, card) in before.iter().enumerate() {
            if let Some(id) = key(card) {
                positions.entry(id).or_default().push_back(i)
            } else {
                changes.unidentified_before.push(i)
            }
        }
        for (i, card) in after.iter().enumerate() {
            let Some(id) = key(card) else {
                changes.unidentified_after.push(i);
                continue;
            };
            if positions
                .get_mut(&id)
                .and_then(VecDeque::pop_front)
                .is_none()
            {
                changes.added.push(i);
            }
        }
        changes.removed = positions.into_values().flatten().collect();
        changes.removed.sort_unstable();
        changes
    }
}
