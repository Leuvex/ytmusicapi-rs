//! Plain text, extended M3U and PLS. Locations are data, never resources to open.
use super::{Error, PlaylistFormat, PlaylistPreview, Recording, Result, Track, video_id};
use std::{collections::BTreeMap, fmt::Write};

const UNMATCHED: &str = "ytmusic:unmatched";
const META: &str = "#YTMUSIC:";

pub(super) fn export(tracks: &[Track], format: PlaylistFormat) -> Result<String> {
    let mut out = String::new();
    let pls = format == PlaylistFormat::Pls;
    let txt = format == PlaylistFormat::Txt;
    if pls {
        out.push_str("[playlist]\n");
    } else if !txt {
        out.push_str("#EXTM3U\n");
    }
    for (i, track) in tracks.iter().enumerate() {
        let row = Recording::from(track);
        if !row.valid() {
            return Err(Error::Invalid("playlist row"));
        }
        let location = match &row.video_id {
            Some(id) => format!("https://music.youtube.com/watch?v={id}"),
            None => UNMATCHED.to_owned(),
        };
        let mut label = row.artists.join(", ");
        if !label.is_empty() {
            label.push_str(" - ");
        }
        label.push_str(row.title.as_deref().unwrap_or(&location));
        let label = label.replace(char::is_control, " ");
        let duration = row
            .duration_seconds
            .map_or_else(|| "-1".into(), |s| s.to_string());
        // Keep the standard display fields useful even when a player discards custom tags.
        let meta = serde_json::to_string(&row)?;
        if pls {
            let n = i + 1;
            writeln!(
                out,
                "File{n}={location}\nTitle{n}={label}\nLength{n}={duration}\nX-YTMusic{n}={meta}"
            )
            .unwrap();
        } else {
            if !txt {
                writeln!(out, "#EXTINF:{duration},{label}").unwrap();
            }
            writeln!(out, "{META}{meta}\n{location}").unwrap();
        }
    }
    if pls {
        writeln!(out, "NumberOfEntries={}\nVersion=2", tracks.len()).unwrap();
    }
    Ok(out)
}

#[derive(Default)]
struct Entry<'a> {
    file: Option<&'a str>,
    label: Option<&'a str>,
    length: Option<&'a str>,
    meta: Option<&'a str>,
}

impl Entry<'_> {
    fn recording(self, txt: bool) -> Option<Recording> {
        let file = self.file?;
        let id = video_id(file);
        if let Some(meta) = self.meta {
            let row: Recording = serde_json::from_str(meta).ok()?;
            if row.video_id != id || (id.is_none() && file != UNMATCHED) {
                return None;
            }
            return Some(row);
        }
        let mut label = self.label;
        if id.is_none() {
            if !txt
                || file.contains("://")
                || file.starts_with(['/', '\\'])
                || file.contains(":\\")
                || file.starts_with("file:")
                || file == UNMATCHED
            {
                return None;
            }
            label = Some(file);
        }
        let mut row = Recording {
            video_id: id,
            ..Default::default()
        };
        if let Some(s) = label.filter(|s| !s.is_empty()) {
            let title = if let Some((artist, title)) = s.split_once(" - ") {
                row.artists.push(artist.trim().to_owned());
                title
            } else {
                s
            };
            row.title = Some(title.trim().to_owned());
        }
        if let Some(length) = self.length.filter(|s| *s != "-1") {
            row.duration_seconds = Some(length.parse().ok()?);
        }
        Some(row)
    }
}

pub(super) fn import(input: &str, format: PlaylistFormat) -> Result<PlaylistPreview> {
    let mut preview = PlaylistPreview::default();
    let mut entry = Entry::default();
    let txt = format == PlaylistFormat::Txt;
    for line in input.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(meta) = line.strip_prefix(META) {
            if entry.meta.replace(meta).is_some() {
                return Err(Error::Format("playlist metadata"));
            }
        } else if line.starts_with("#EXT-X-") {
            return Err(Error::Format("HLS stream"));
        } else if !txt && let Some(info) = line.strip_prefix("#EXTINF:") {
            let (length, label) = info.split_once(',').ok_or(Error::Format("EXTINF"))?;
            if entry.length.replace(length.trim()).is_some() {
                return Err(Error::Format("EXTINF"));
            }
            entry.label = Some(label.trim());
        } else if !line.starts_with('#') {
            entry.file = Some(line);
            preview.push(std::mem::take(&mut entry).recording(txt));
        }
    }
    if entry.meta.is_some() || entry.length.is_some() {
        preview.push(None);
    }
    Ok(preview)
}

pub(super) fn pls(input: &str) -> Result<PlaylistPreview> {
    let invalid = || Error::Format("PLS");
    let mut lines = input
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with([';', '#']));
    if !lines
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("[playlist]"))
    {
        return Err(invalid());
    }
    let mut entries = BTreeMap::<usize, Entry>::new();
    let mut count = None;
    let mut version = None;
    for line in lines {
        let (key, value) = line.split_once('=').ok_or_else(invalid)?;
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key == "numberofentries" {
            if count
                .replace(value.parse::<usize>().map_err(|_| invalid())?)
                .is_some()
            {
                return Err(invalid());
            }
        } else if key == "version" {
            if version.replace(value).is_some() || value != "2" {
                return Err(invalid());
            }
        } else {
            let field = key.trim_end_matches(|c: char| c.is_ascii_digit());
            if !matches!(field, "file" | "title" | "length" | "x-ytmusic") {
                continue;
            }
            let i = key[field.len()..].parse::<usize>().map_err(|_| invalid())?;
            let entry = entries.entry(i).or_default();
            let slot = match field {
                "file" => &mut entry.file,
                "title" => &mut entry.label,
                "length" => &mut entry.length,
                _ => &mut entry.meta,
            };
            if slot.replace(value).is_some() {
                return Err(invalid());
            }
        }
    }
    if count.is_some_and(|n| n != entries.len()) {
        return Err(invalid());
    }
    let mut preview = PlaylistPreview::default();
    for (i, (index, entry)) in entries.into_iter().enumerate() {
        if index != i + 1 {
            return Err(invalid());
        }
        preview.push(entry.recording(false));
    }
    Ok(preview)
}
