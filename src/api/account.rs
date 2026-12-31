//! YouTube Music account details and artist preferences.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_account_info` reads the active profile. `get_tasteprofile` maps artist names
// to the form values that `set_tasteprofile` needs to submit the user's choices.

use crate::{Account, AccountInfo, TasteArtist, TasteProfile, content::string};
use crate::{
    Error, Result, YTMusic,
    content::{find_object, list, text, title, valid_id},
    page::contents,
};
use serde_json::{Value, json};

impl YTMusic {
    /// Показывает, какой аккаунт использует текущая сессия.
    ///
    /// Проверь `account_name` и `channel_handle` перед изменениями. В `account_photo_url`
    /// находится ссылка на аватар. Для вызова нужно войти.
    pub async fn get_account_info(&self) -> Result<AccountInfo> {
        self.require_auth()?;
        let response = self.post("account/account_menu", &json!({}), None).await?;
        let header = &response["actions"][0]["openPopupAction"]["popup"]["multiPageMenuRenderer"]["header"]
            ["activeAccountHeaderRenderer"];
        let name = header["accountName"]["runs"][0]["text"]
            .as_str()
            .ok_or(Error::Format("account.name"))?;
        let url = header["accountPhoto"]["thumbnails"][0]["url"]
            .as_str()
            .ok_or(Error::Format("account.photo"))?;
        Ok(AccountInfo {
            account_name: name.to_owned(),
            channel_handle: string(&header["channelHandle"]["runs"][0]["text"]),
            account_photo_url: url.to_owned(),
        })
    }

    /// Читает список профилей через переключатель на `www.youtube.com`. Нужна сессия.
    ///
    /// `is_selected` отмечает активный профиль сервиса. Поле `user` канала бренда
    /// можно передать в [`crate::ClientOptions::user`] нового клиента с той же сессией.
    /// У основного профиля и при отсутствии ID поле `user` равно `None`.
    /// Вызов не переключает аккаунт.
    pub async fn get_accounts(&self) -> Result<Vec<Account>> {
        let body = json!({
            "requestType":"ACCOUNTS_LIST_REQUEST_TYPE_CHANNEL_SWITCHER",
            "callCircumstance":"SWITCHING_USERS_FULL"
        });
        let data = self.post_web("account/accounts_list", &body).await?;
        let actions = data["actions"]
            .as_array()
            .ok_or(Error::Format("accounts.actions"))?;
        let mut profiles = Vec::new();
        for action in actions {
            collect_accounts(action, &mut profiles);
        }
        Ok(profiles)
    }

    /// Показывает исполнителей, которых сервис предлагает выбрать для рекомендаций.
    ///
    /// Имена исполнителей доступны через `profile.artists`. Передай выбранные имена и этот же объект в
    /// `set_tasteprofile`. Список предложений может меняться.
    pub async fn get_tasteprofile(&self) -> Result<TasteProfile> {
        self.require_auth()?;
        let data = self.browse("FEmusic_tastebuilder").await?;
        let mut out = TasteProfile::default();
        for group in contents(&data["contents"]["tastebuilderRenderer"])? {
            for row in contents(&group["tastebuilderItemListRenderer"])? {
                let v = &row["tastebuilderItemRenderer"];
                let artist = title(v)["text"]
                    .as_str()
                    .ok_or(Error::Format("taste.artist"))?;
                let entry = TasteArtist {
                    name: artist.to_owned(),
                    selection: string(&v["selectionFormValue"]),
                    impression: string(&v["impressionFormValue"]),
                };
                out.artists.push(entry);
            }
        }
        Ok(out)
    }

    /// Отправляет выбранных исполнителей для настройки рекомендаций.
    ///
    /// Имена должны совпадать с полями `name` из `get_tasteprofile`. Если передать `None` вместо
    /// профиля, клиент запросит предложения заново. Изменение может повлиять на будущие
    /// рекомендации.
    pub async fn set_tasteprofile(
        &self,
        artists: &[&str],
        profile: Option<&TasteProfile>,
    ) -> Result<()> {
        self.require_auth()?;
        let fetched;
        let profile = match profile {
            Some(p) => p,
            None => {
                fetched = self.get_tasteprofile().await?;
                &fetched
            }
        };
        let impressions = profile
            .artists
            .iter()
            .map(|p| {
                p.impression
                    .as_deref()
                    .filter(|v| !v.trim().is_empty())
                    .ok_or(Error::Invalid("impressionValue"))
            })
            .collect::<Result<Vec<_>>>()?;
        let selected = artists
            .iter()
            .map(|&name| {
                profile
                    .artists
                    .iter()
                    .find(|p| p.name == name)
                    .and_then(|p| p.selection.as_deref())
                    .filter(|v| !v.trim().is_empty())
                    .ok_or(Error::Invalid("unknown artist"))
            })
            .collect::<Result<Vec<_>>>()?;
        let body = json!({"browseId":"FEmusic_home","formData":{"impressionValues":impressions,"selectedValues":selected}});
        self.change("browse", &body).await?;
        Ok(())
    }
}

// Both the popup and the full channel switcher can describe the same identity.
fn collect_accounts(node: &Value, out: &mut Vec<Account>) {
    let item = node
        .get("accountItem")
        .or_else(|| node.get("accountItemRenderer"));
    if let Some(profile) = item.and_then(account_profile) {
        let duplicate = out.iter_mut().find(|p| match (&p.user, &profile.user) {
            (Some(a), Some(b)) => a == b,
            _ => profile.channel_handle.is_some() && p.channel_handle == profile.channel_handle,
        });
        if let Some(existing) = duplicate {
            existing.user = existing.user.take().or(profile.user);
            existing.channel_handle = existing.channel_handle.take().or(profile.channel_handle);
            existing.is_brand = existing.is_brand.or(profile.is_brand);
            existing.is_selected = existing.is_selected.max(profile.is_selected);
        } else {
            out.push(profile);
        }
        return;
    }
    match node {
        Value::Array(rows) => rows.iter().for_each(|row| collect_accounts(row, out)),
        Value::Object(map) => map.values().for_each(|child| collect_accounts(child, out)),
        _ => {}
    }
}

fn account_profile(item: &Value) -> Option<Account> {
    let handle = text(&item["channelHandle"]);
    let name = text(&item["accountName"]).or_else(|| handle.clone())?;
    let tokens = find_object(item, "selectActiveIdentityEndpoint")
        .map(|endpoint| list(&endpoint["supportedTokens"]))
        .unwrap_or_default();
    let page = item["onBehalfOfParameter"]
        .as_str()
        .filter(|id| valid_id(id))
        .or_else(|| {
            tokens.iter().find_map(|t| {
                t["pageIdToken"]["pageId"]
                    .as_str()
                    .filter(|id| valid_id(id))
            })
        });
    // Only the part before "||" identifies a brand. Never return sign-in URLs or sync tokens.
    let delegated = tokens.iter().find_map(|t| {
        let (brand, _) = t["datasyncIdToken"]["datasyncIdToken"]
            .as_str()?
            .split_once("||")?;
        (brand.is_empty() || valid_id(brand)).then_some(brand)
    });
    let user = page.or(delegated.filter(|id| !id.is_empty()));
    let brand = user
        .map(|_| true)
        .or_else(|| item["isBrandAccount"].as_bool())
        .or_else(|| delegated.map(|_| false));
    Some(Account {
        account_name: name,
        channel_handle: handle,
        user: user.map(str::to_owned),
        is_brand: brand,
        is_selected: item["isSelected"].as_bool(),
    })
}
