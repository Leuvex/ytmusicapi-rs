//! Selective JSON decoding for YouTube Music responses.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// For known card and track layouts, `decode` skips tracking data and unused menu
// branches during parsing to avoid allocating values the caller will discard.

use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::{borrow::Cow, fmt};

// Borrow unescaped keys until we know that the field will be kept.
#[derive(serde::Deserialize)]
struct Key<'a>(#[serde(borrow)] Cow<'a, str>);

#[derive(Clone, Copy)]
pub(crate) enum Read {
    Full,
    Card,
    Queue,
    Tracks,
    TrackMenu,
    Login,
}

pub(crate) fn decode(bytes: &[u8], mode: Read) -> serde_json::Result<Value> {
    if matches!(mode, Read::Full) {
        return serde_json::from_slice(bytes);
    }
    let mut input = serde_json::Deserializer::from_slice(bytes);
    let value = mode.deserialize(&mut input)?;
    input.end()?;
    Ok(value)
}

impl<'de> DeserializeSeed<'de> for Read {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Read {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(self)? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let mut obj = Map::new();
        while let Some(Key(key)) = map.next_key()? {
            let mode = match (self, key.as_ref()) {
                // Retain only the two sign-out signals used by auth::check_login.
                (
                    Self::Login,
                    "mainAppWebResponseContext"
                    | "loggedOut"
                    | "serviceTrackingParams"
                    | "service"
                    | "params"
                    | "key"
                    | "value",
                ) => self,
                (Self::Card | Self::Tracks, "responseContext") => Self::Login,
                (Self::Card, "menu") => Self::Queue,
                (Self::Tracks, "menu") => Self::TrackMenu,
                (
                    Self::Queue,
                    "menuRenderer"
                    | "items"
                    | "menuServiceItemRenderer"
                    | "serviceEndpoint"
                    | "queueAddEndpoint"
                    | "queueTarget"
                    | "videoId",
                ) => self,
                (
                    Self::TrackMenu,
                    "menuRenderer"
                    | "items"
                    | "queueAddEndpoint"
                    | "queueTarget"
                    | "videoId"
                    | "topLevelButtons"
                    | "likeButtonRenderer"
                    | "likeStatus"
                    | "menuNavigationItemRenderer"
                    | "menuServiceItemRenderer"
                    | "toggleMenuServiceItemRenderer"
                    | "defaultIcon"
                    | "icon"
                    | "iconType"
                    | "isToggled"
                    | "defaultServiceEndpoint"
                    | "toggledServiceEndpoint"
                    | "serviceEndpoint"
                    | "feedbackEndpoint"
                    | "feedbackToken"
                    | "playlistEditEndpoint"
                    | "actions"
                    | "setVideoId"
                    | "removedVideoId"
                    | "navigationEndpoint"
                    | "browseEndpoint"
                    | "browseId"
                    | "watchEndpoint"
                    | "watchEndpointMusicSupportedConfigs"
                    | "watchEndpointMusicConfig"
                    | "musicVideoType"
                    | "playlistEditorEndpoint"
                    | "playlistId",
                ) => self,
                (Self::Queue | Self::TrackMenu | Self::Login, _)
                | (
                    _,
                    "trackingParams"
                    | "clickTrackingParams"
                    | "accessibility"
                    | "loggingDirectives"
                    | "multiSelectCheckbox"
                    | "loggingContext"
                    | "accessibilityPlayData"
                    | "accessibilityPauseData"
                    | "rippleTarget"
                    | "playIcon"
                    | "playingIcon",
                ) => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
                _ => self,
            };
            obj.insert(key.into_owned(), map.next_value_seed(mode)?);
        }
        Ok(Value::Object(obj))
    }
}
