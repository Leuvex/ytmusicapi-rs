//! Pagination for YouTube Music responses.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Automatic and manual reads share the same continuation requests and loop checks.

use crate::{Error, HomeFilter, Result, YTMusic};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};

pub(crate) fn tab_content(tabs: &Value, fallback: usize) -> &Value {
    let selected = crate::content::list(tabs)
        .iter()
        .map(|tab| &tab["tabRenderer"])
        .find(|tab| tab["selected"] == true && tab["content"].is_object());
    &selected.unwrap_or(&tabs[fallback]["tabRenderer"])["content"]
}

fn check_page_limit(loaded: usize, limit: usize) -> Result<()> {
    if loaded >= limit {
        return Err(Error::Format("pagination.limit"));
    }
    Ok(())
}

pub(crate) fn check_continuation(seen: &HashSet<String>, token: &str, limit: usize) -> Result<()> {
    if seen.contains(token) {
        return Err(Error::PaginationLoop);
    }
    check_page_limit(seen.len(), limit)
}

pub(crate) fn section_list(response: &Value) -> Result<&Value> {
    let contents = &response["contents"];
    let tabs = contents
        .get("singleColumnBrowseResultsRenderer")
        .unwrap_or(&contents["twoColumnBrowseResultsRenderer"]);
    tab_content(&tabs["tabs"], 0)
        .get("sectionListRenderer")
        .ok_or(Error::Format("browse.sectionListRenderer"))
}

pub(crate) fn contents(section: &Value) -> Result<&[Value]> {
    section["contents"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or(Error::Format("section.contents"))
}

#[derive(Clone, Copy)]
pub(crate) enum Page {
    Home,
    History,
    HistoryShelf,
    SavedSongs,
    Search,
    Carousel,
    Grid,
    Shelf,
    Suggestions,
    PlaylistShelf,
    Queue { radio: bool },
}

pub(crate) fn next_token(page: &Value) -> Option<&str> {
    token_for(page, "nextContinuationData")
}

// A damaged continuation must not look like the end of the results.
pub(crate) fn checked_next_token(page: &Value) -> Result<Option<&str>> {
    let Some(value) = page.get("continuations") else {
        return Ok(None);
    };
    match value.as_array().map(Vec::as_slice) {
        Some([]) => Ok(None),
        Some([entry]) => entry["nextContinuationData"]["continuation"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(Some)
            .ok_or(Error::Format("pagination.continuation")),
        _ => Err(Error::Format("pagination.continuation")),
    }
}
fn token_for<'a>(page: &'a Value, key: &str) -> Option<&'a str> {
    crate::content::list(&page["continuations"])
        .iter()
        .find_map(|entry| {
            entry[key]["continuation"]
                .as_str()
                .filter(|t| !t.trim().is_empty())
        })
}

// The token location controls the request, not the shape of the next response.
pub(crate) struct Continuation {
    pub(crate) token: String,
    inline: bool,
}

impl Continuation {
    fn query(token: &str) -> Self {
        Self {
            token: token.to_owned(),
            inline: false,
        }
    }

    pub(crate) async fn load(
        &self,
        client: &YTMusic,
        endpoint: &str,
        body: &Value,
        tracks: bool,
    ) -> Result<Value> {
        let inline;
        let (body, token) = if self.inline {
            inline = json!({"continuation":self.token});
            (&inline, None)
        } else {
            (body, Some(self.token.as_str()))
        };
        if tracks {
            client.browse_tracks(body, token).await
        } else {
            client.post(endpoint, body, token).await
        }
    }
}

// Keep control rows out of history groups, occurrence matching and deletion checks.
pub(crate) fn checked_rows<'a>(
    page: &Value,
    rows: &'a [Value],
) -> Result<(&'a [Value], Option<Continuation>)> {
    split_rows(rows, checked_next_token(page)?)
}

// A refresh command can accompany the next page, but it never advances the feed.
pub(crate) fn feed_rows<'a>(
    page: &Value,
    rows: &'a [Value],
) -> Result<(&'a [Value], Option<Continuation>)> {
    let refresh = |item: &Value| {
        item["reloadContinuationData"].is_object() && item.get("nextContinuationData").is_none()
    };
    match page["continuations"].as_array().map(Vec::as_slice) {
        Some([entry]) if refresh(entry) => split_rows(rows, None),
        Some([a, b]) if refresh(a) || refresh(b) => {
            let next = next_token(page).ok_or(Error::Format("pagination.continuation"))?;
            split_rows(rows, Some(next))
        }
        _ => checked_rows(page, rows),
    }
}

fn split_rows<'a>(
    rows: &'a [Value],
    next: Option<&str>,
) -> Result<(&'a [Value], Option<Continuation>)> {
    let Some(index) = rows
        .iter()
        .position(|r| r.get("continuationItemRenderer").is_some())
    else {
        return Ok((rows, next.map(Continuation::query)));
    };
    if index + 1 != rows.len()
        || next.is_some()
        || rows[index].get(crate::content::ROW).is_some()
        || rows[index].get(crate::content::TILE).is_some()
    {
        return Err(Error::Format("pagination.continuation"));
    }
    let token = playlist_token(rows).ok_or(Error::Format("pagination.continuation"))?;
    Ok((
        &rows[..index],
        Some(Continuation {
            token: token.to_owned(),
            inline: true,
        }),
    ))
}

pub(crate) fn continuation_items<'a>(
    response: &'a Value,
    key: &str,
) -> Result<(&'a Value, &'a [Value])> {
    let mut actions = crate::content::list(&response["onResponseReceivedActions"])
        .iter()
        .filter_map(|action| action.get("appendContinuationItemsAction"));
    let pages = &response["continuationContents"];
    if pages.as_object().is_some_and(|pages| pages.len() > 1) {
        return Err(Error::Format("continuation.items"));
    }
    let (page, rows) = if let Some(action) = actions.next() {
        if actions.next().is_some() || pages.as_object().is_some_and(|p| !p.is_empty()) {
            return Err(Error::Format("continuation.items"));
        }
        (action, &action["continuationItems"])
    } else {
        let page = if key == "musicCarouselShelfContinuation" {
            pages
                .get(key)
                .or_else(|| pages.get("gridContinuation"))
                .unwrap_or(&pages["musicShelfContinuation"])
        } else {
            &pages[key]
        };
        let rows = match (page.get("contents"), page.get("items")) {
            (Some(rows), None) | (None, Some(rows)) => rows,
            _ => return Err(Error::Format("continuation.items")),
        };
        (page, rows)
    };
    Ok((
        page,
        rows.as_array().ok_or(Error::Format("continuation.items"))?,
    ))
}

pub(crate) fn suggestion_token(page: &Value) -> Option<Continuation> {
    token_for(page, "reloadContinuationData")
        .or_else(|| next_token(page))
        .map(Continuation::query)
}

// A regular playlist can advertise a separate radio after its last track.
pub(crate) fn queue_token(
    page: &Value,
    rows: &[Value],
    radio: bool,
) -> Result<Option<Continuation>> {
    let mix = token_for(page, "nextRadioContinuationData");
    let token = mix.filter(|_| radio).or_else(|| next_token(page));
    if let Some(token) = token {
        return Ok(Some(Continuation::query(token)));
    }
    if mix.is_none()
        || !page["continuations"]
            .as_array()
            .is_some_and(|v| v.len() == 1)
    {
        checked_next_token(page)?;
    }
    // The next endpoint needs the original request even for a trailing marker.
    let (_, next) = split_rows(rows, None)?;
    Ok(next.map(|token| Continuation {
        inline: false,
        ..token
    }))
}

pub(crate) fn playlist_token(rows: &[Value]) -> Option<&str> {
    let endpoint = &rows.last()?["continuationItemRenderer"]["continuationEndpoint"];
    endpoint["continuationCommand"]["token"]
        .as_str()
        .or_else(|| {
            crate::content::list(&endpoint["commandExecutorCommand"]["commands"])
                .iter()
                .map(|v| &v["continuationCommand"])
                .find(|v| v["request"] == "CONTINUATION_REQUEST_TYPE_BROWSE")?["token"]
                .as_str()
        })
        .filter(|token| !token.trim().is_empty())
}

struct Cursor {
    kind: Page,
    token: Option<Continuation>,
    seen: HashSet<String>,
}

impl Cursor {
    fn new(kind: Page, token: Option<Continuation>) -> Self {
        Self {
            kind,
            token,
            seen: HashSet::new(),
        }
    }

    async fn load<T>(
        &mut self,
        client: &YTMusic,
        body: &Value,
        parse: impl FnOnce(&[Value]) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        let Some(next) = &self.token else {
            return Ok(Vec::new());
        };
        check_continuation(&self.seen, &next.token, client.page_limit)?;
        let (endpoint, key) = match self.kind {
            Page::Shelf | Page::Suggestions | Page::HistoryShelf | Page::SavedSongs => {
                ("browse", "musicShelfContinuation")
            }
            Page::PlaylistShelf => ("browse", "musicPlaylistShelfContinuation"),
            Page::Queue { .. } => ("next", "playlistPanelContinuation"),
            Page::Carousel => ("browse", "musicCarouselShelfContinuation"),
            Page::Grid => ("browse", "gridContinuation"),
            Page::Home | Page::History => ("browse", "sectionListContinuation"),
            Page::Search => ("search", "musicShelfContinuation"),
        };
        let tracks = matches!(
            self.kind,
            Page::History | Page::HistoryShelf | Page::SavedSongs
        );
        let response = next.load(client, endpoint, body, tracks).await?;
        let key = if next.inline
            && matches!(self.kind, Page::Grid | Page::Shelf)
            && response["continuationContents"]
                .get("musicPlaylistShelfContinuation")
                .is_some()
        {
            "musicPlaylistShelfContinuation"
        } else {
            key
        };
        let (page, rows) = continuation_items(&response, key)?;
        let (rows, next) = match self.kind {
            Page::Queue { radio } => (rows, queue_token(page, rows, radio)?),
            Page::Suggestions => (rows, suggestion_token(page)),
            Page::Home | Page::Search => feed_rows(page, rows)?,
            _ => checked_rows(page, rows)?,
        };
        let items = parse(rows)?;
        // Commit only after decoding succeeds so a failed or cancelled read can be retried.
        if let Some(used) = self.token.take() {
            self.seen.insert(used.token);
        }
        // Empty pages can advance or loop just like nonempty pages.
        self.token = next;
        Ok(items)
    }
}

type Parser<T> = Box<dyn FnMut(&[Value], &mut Vec<Pending<T>>) -> Result<Vec<T>> + Send + Sync>;

pub(crate) struct Pending<T> {
    cursor: Cursor,
    parse: Parser<T>,
    // Rows of later history groups must follow every continuation of the current group.
    pub(crate) after: Vec<T>,
}

impl<T> Pending<T> {
    pub(crate) fn new(
        kind: Page,
        token: Continuation,
        parse: impl FnMut(&[Value], &mut Vec<Self>) -> Result<Vec<T>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            cursor: Cursor::new(kind, Some(token)),
            parse: Box::new(parse),
            after: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub(crate) enum PageClient<'a> {
    Borrowed(&'a YTMusic),
    Owned(Arc<YTMusic>),
}

impl AsRef<YTMusic> for PageClient<'_> {
    fn as_ref(&self) -> &YTMusic {
        match self {
            Self::Borrowed(yt) => yt,
            Self::Owned(yt) => yt,
        }
    }
}

/// A page of results tied to the client and the original request. Start a new pager for a
/// different query.
pub struct Pager<'a, T> {
    /// Current items in service order.
    pub items: Vec<T>,
    pub(crate) client: PageClient<'a>,
    pub(crate) home_filters: Box<[HomeFilter]>,
    pub(crate) library_sorts: Box<[crate::LibrarySort]>,
    pub(crate) library_filters: Option<Vec<crate::LibraryFilter>>,
    body: Value,
    // A filtered search can have several shelves, each with its own continuation.
    pub(crate) pending: VecDeque<Pending<T>>,
    loaded: usize,
}

impl<'a, T> Pager<'a, T> {
    pub(crate) fn new(client: &'a YTMusic, body: Value, items: Vec<T>) -> Self {
        Self {
            client: PageClient::Borrowed(client),
            body,
            items,
            home_filters: Box::default(),
            library_filters: None,
            library_sorts: Box::default(),
            pending: VecDeque::new(),
            loaded: 0,
        }
    }

    pub(crate) fn follow(
        &mut self,
        kind: Page,
        token: Option<Continuation>,
        mut parse: impl FnMut(&[Value]) -> Result<Vec<T>> + Send + Sync + 'static,
    ) {
        if let Some(token) = token {
            self.pending
                .push_back(Pending::new(kind, token, move |rows, _| parse(rows)));
        }
    }

    /// Keep a pager in application state or move it into a task. Pass the exact client that
    /// created it, already held in an `Arc`. No extra request or account change is performed.
    pub fn into_owned(self, client: &Arc<YTMusic>) -> Result<Pager<'static, T>> {
        if !std::ptr::eq(self.client.as_ref(), client.as_ref()) {
            return Err(Error::Invalid("pager client"));
        }
        Ok(self.with_client(PageClient::Owned(client.clone())))
    }

    pub(crate) fn with_client<'b>(self, client: PageClient<'b>) -> Pager<'b, T> {
        Pager {
            client,
            items: self.items,
            home_filters: self.home_filters,
            library_sorts: self.library_sorts,
            library_filters: self.library_filters,
            body: self.body,
            pending: self.pending,
            loaded: self.loaded,
        }
    }

    /// Number of successfully decoded pages, counting the initial response and empty pages.
    /// Changing a filter or sort starts a new count.
    pub fn pages_loaded(&self) -> usize {
        self.loaded + 1
    }

    /// Checks for a continuation without making a request. The next page may still be empty.
    pub fn has_next(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Loads the next nonempty page and replaces `items` on success. Returns `false` at the end
    /// and leaves the last page intact. A failed read can be retried. Repeated tokens return
    /// [`Error::PaginationLoop`]. After the configured limit (default 1,000 continuations) the pager returns
    /// `Error::Format("pagination.limit")` without sending another request.
    pub async fn next_page(&mut self) -> Result<bool> {
        if let Some(items) = self.more().await? {
            self.items = items;
            return Ok(true);
        }
        Ok(false)
    }

    /// Appends up to `count` additional nonempty pages. A failed read preserves progress.
    pub async fn load_pages(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            let Some(items) = self.more().await? else {
                break;
            };
            self.items.extend(items);
        }
        Ok(())
    }

    /// Appends whole pages until there are at least `limit` items or no pages remain.
    pub async fn load_until(&mut self, limit: usize) -> Result<()> {
        self.fill(limit).await
    }

    /// Appends all remaining pages, subject to the usual loop and continuation limits.
    pub async fn load_all(&mut self) -> Result<()> {
        self.fill(usize::MAX).await
    }

    /// Yields the current items first, then one nonempty page per poll for the next item.
    /// The stream ends after an error. Dropping it cancels any pending read.
    pub fn into_stream(self) -> impl futures_util::Stream<Item = Result<Vec<T>>> + 'a
    where
        T: 'a,
    {
        futures_util::stream::try_unfold((self, true), |(mut pager, first)| async move {
            if !first && !pager.next_page().await? {
                return Ok(None);
            }
            Ok(Some((std::mem::take(&mut pager.items), (pager, false))))
        })
    }

    async fn more(&mut self) -> Result<Option<Vec<T>>> {
        while let Some(Pending {
            cursor,
            parse,
            after,
        }) = self.pending.front_mut()
        {
            let yt = self.client.as_ref();
            check_page_limit(self.loaded, yt.page_limit)?;
            let mut extra = Vec::new();
            let mut items = cursor
                .load(yt, &self.body, |rows| parse(rows, &mut extra))
                .await?;
            self.loaded += 1;
            if cursor.token.is_none() {
                items.append(after);
                self.pending.pop_front();
            }
            for nested in extra.into_iter().rev() {
                self.pending.push_front(nested);
            }
            if !items.is_empty() {
                return Ok(Some(items));
            }
        }
        Ok(None)
    }

    pub(crate) async fn fill(&mut self, limit: usize) -> Result<()> {
        while self.items.len() < limit {
            let Some(items) = self.more().await? else {
                break;
            };
            self.items.extend(items);
        }
        Ok(())
    }
}

impl YTMusic {
    /// Sets the maximum continuation count per traversal (1 to 100,000, default 1,000).
    /// The initial response is free. Repeated tokens are still rejected.
    pub fn with_page_limit(mut self, limit: usize) -> Result<Self> {
        if !(1..=100_000).contains(&limit) {
            return Err(Error::Invalid("page limit"));
        }
        self.page_limit = limit;
        Ok(self)
    }

    pub(crate) async fn extend<T>(
        &self,
        kind: Page,
        body: &Value,
        token: Option<Continuation>,
        items: &mut Vec<T>,
        limit: usize,
        parse: impl Fn(&[Value]) -> Result<Vec<T>>,
    ) -> Result<()> {
        let mut cursor = Cursor::new(kind, token);
        while items.len() < limit && cursor.token.is_some() {
            items.extend(cursor.load(self, body, &parse).await?);
        }
        Ok(())
    }
}
