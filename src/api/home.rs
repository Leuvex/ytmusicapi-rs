//! YouTube Music home feed.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_home` parses mixed sections and fetches whole pages until it reaches the
// requested section count or runs out of results. The last page stays intact.

use crate::{
    Error, Pager, Result, Section, YTMusic,
    content::{browse, list, mixed},
    page::{Page, contents, section_list},
};
use serde_json::{Value, json};

/// Кнопка из заголовка главной страницы. Для выбора используй ее позицию в
/// [`Pager::home_filters`]. Параметры запроса остаются внутри клиента.
#[derive(serde::Serialize)]
pub struct HomeFilter {
    /// Название на языке интерфейса YouTube Music.
    pub title: String,
    /// Сервис отметил эту подборку как выбранную.
    pub selected: bool,
    #[serde(skip)]
    browse_id: Option<String>,
    #[serde(skip)]
    params: Option<String>,
}

fn home_filter(row: &Value) -> Option<HomeFilter> {
    let chip = row.get("chipCloudChipRenderer")?;
    let text = &chip["text"];
    let title = match text["simpleText"].as_str() {
        Some(label) => label.to_owned(),
        None => list(&text["runs"])
            .iter()
            .filter_map(|r| r["text"].as_str())
            .collect(),
    };
    let selected = chip["isSelected"] == true;
    let endpoint = browse(chip);
    let field = |key: &str| {
        endpoint[key]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    };
    let browse_id = field("browseId");
    let params = field("params");
    if title.trim().is_empty() || (!selected && browse_id.is_none() && params.is_none()) {
        return None;
    }
    Some(HomeFilter {
        title,
        selected,
        browse_id,
        params,
    })
}

impl YTMusic {
    /// Загружает разделы главной страницы в порядке показа.
    ///
    /// `limit` задает число разделов, а не треков. Клиент сохраняет последнюю страницу
    /// целиком. В `SectionContents` могут быть карточки или текст.
    pub async fn get_home(&self, limit: usize) -> Result<Vec<Section>> {
        let mut feed = self.get_home_page().await?;
        feed.fill(limit).await?;
        Ok(feed.items)
    }

    /// Загружает первую страницу главной без автоматического продолжения.
    /// В `items` лежат разделы. Получи кнопки через [`Pager::home_filters`],
    /// а для продолжения вызови [`Pager::next_page`].
    pub async fn get_home_page(&self) -> Result<Pager<'_, Section>> {
        self.home_page(None).await
    }

    async fn home_page(&self, filter: Option<&HomeFilter>) -> Result<Pager<'_, Section>> {
        let id = filter
            .and_then(|f| f.browse_id.as_deref())
            .unwrap_or("FEmusic_home");
        let mut body = json!({"browseId":id});
        if let Some(params) = filter.and_then(|f| f.params.as_deref()) {
            body["params"] = params.into();
        }
        let response = self.post("browse", &body, None).await?;
        // Signed-in feeds can start with an empty tab before the selected one.
        let tabs = &response["contents"]["singleColumnBrowseResultsRenderer"]["tabs"];
        let page = match list(tabs)
            .iter()
            .map(|t| &t["tabRenderer"])
            .find(|t| t["selected"] == true)
        {
            Some(tab) => &tab["content"]["sectionListRenderer"],
            None => section_list(&response)?,
        };
        let mut feed = Pager::new(self, body, mixed(contents(page)?)?);
        feed.home_filters = list(&page["header"]["chipCloudRenderer"]["chips"])
            .iter()
            .filter_map(home_filter)
            .collect();
        feed.follow(Page::Home, Page::Home.token(page), mixed);
        Ok(feed)
    }
}

impl Pager<'_, Section> {
    /// Возвращает фильтры из первого ответа главной без дополнительного запроса.
    /// Порядок сохраняется при переходе на следующую страницу. Список может быть пустым.
    pub fn home_filters(&self) -> &[HomeFilter] {
        &self.home_filters
    }

    /// Открывает подборку по позиции в [`Self::home_filters`] или общую ленту при `None`.
    ///
    /// Позиции начинаются с нуля. Неверная позиция вызывает [`Error::Invalid`].
    /// Повторный выбор активной кнопки не отправляет запрос. При ошибке текущая страница
    /// и ее продолжение сохраняются. После смены подборки прочитай фильтры заново.
    pub async fn apply_home_filter(&mut self, index: Option<usize>) -> Result<()> {
        let filter = match index {
            Some(i) => Some(
                self.home_filters
                    .get(i)
                    .ok_or(Error::Invalid("home filter index"))?,
            ),
            None => None,
        };
        if filter.is_some_and(|f| f.selected) {
            return Ok(());
        }
        *self = self.client.home_page(filter).await?;
        Ok(())
    }
}
