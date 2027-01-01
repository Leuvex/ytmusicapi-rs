//! UTF-8 CSV with quoted newlines and doubled quotes.
use super::{Error, PlaylistPreview, Recording, Result, Track, video_id};

const HEADER: &str = "video_id,title,artists,album,duration_seconds,is_explicit,video_type";

pub(super) fn export(tracks: &[Track]) -> Result<String> {
    let mut out = format!("{HEADER}\r\n");
    for track in tracks {
        let r = Recording::from(track);
        if !r.valid() {
            return Err(Error::Invalid("playlist row"));
        }
        let fields = [
            r.video_id,
            r.title,
            Some(serde_json::to_string(&r.artists)?),
            r.album,
            r.duration_seconds.map(|v| v.to_string()),
            r.is_explicit.map(|v| v.to_string()),
            r.video_type,
        ];
        for (i, field) in fields.into_iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            if let Some(value) = field {
                if value.contains('\0') {
                    return Err(Error::Invalid("playlist text"));
                }
                out.push('"');
                // Quoting alone doesn't prevent spreadsheet formula evaluation.
                if needs_escape(&value) {
                    out.push('\'');
                }
                out.push_str(&value.replace('"', "\"\""));
                out.push('"');
            }
        }
        out.push_str("\r\n");
    }
    Ok(out)
}

fn needs_escape(s: &str) -> bool {
    s.is_empty()
        || s.starts_with(['\'', '\t', '\r', '\n'])
        || s.trim_start().starts_with(['=', '+', '-', '@'])
}

// Consume one logical record. Broken quoting makes all following row boundaries ambiguous.
fn record(input: &mut &str, sep: char) -> Result<Vec<String>> {
    let mut fields = Vec::new();
    loop {
        let field = if let Some(mut rest) = input.strip_prefix('"') {
            let mut value = String::new();
            loop {
                let (part, tail) = rest.split_once('"').ok_or(Error::Format("CSV quote"))?;
                value.push_str(part);
                if let Some(after) = tail.strip_prefix('"') {
                    value.push('"');
                    rest = after;
                } else {
                    *input = tail;
                    break value;
                }
            }
        } else {
            let end = input.find([sep, '\n', '\r', '"']).unwrap_or(input.len());
            let (value, tail) = input.split_at(end);
            *input = tail;
            value.to_owned()
        };
        fields.push(field);
        if let Some(rest) = input.strip_prefix(sep) {
            *input = rest;
        } else {
            if !input.is_empty() {
                *input = input
                    .strip_prefix("\r\n")
                    .or_else(|| input.strip_prefix(['\r', '\n']))
                    .ok_or(Error::Format("CSV delimiter"))?;
            }
            return Ok(fields);
        }
    }
}

pub(super) fn import(mut input: &str) -> Result<PlaylistPreview> {
    let first = input.lines().next().unwrap_or_default();
    let sep = if first.contains(';') && !first.contains(',') {
        ';'
    } else {
        ','
    };
    let escaped = first == HEADER;
    let mut headers = record(&mut input, sep)?;
    for name in &mut headers {
        *name = name.trim().to_ascii_lowercase().replace(' ', "_");
        *name = match name.as_str() {
            "track_name" | "track" => "title",
            "artist" | "artist_name" => "artists",
            "album_name" => "album",
            "video_url" | "track_url" => "url",
            _ => continue,
        }
        .to_owned();
    }
    if !headers
        .iter()
        .any(|h| matches!(h.as_str(), "video_id" | "url" | "title"))
        || headers
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != headers.len()
    {
        return Err(Error::Format("CSV header"));
    }
    let mut preview = PlaylistPreview::default();
    while !input.is_empty() {
        let fields = record(&mut input, sep)?;
        let row = (|| {
            if fields.len() != headers.len() {
                return None;
            }
            let mut row = Recording::default();
            for (name, mut field) in headers.iter().zip(fields) {
                if field.is_empty() {
                    continue;
                }
                if escaped && field.strip_prefix('\'').is_some_and(needs_escape) {
                    field.remove(0);
                }
                match name.as_str() {
                    "video_id" | "url" => {
                        let id = if name == "url" {
                            video_id(field.trim())?
                        } else {
                            field
                        };
                        if row.video_id.as_ref().is_some_and(|old| old != &id) {
                            return None;
                        }
                        row.video_id = Some(id);
                    }
                    "title" => row.title = Some(field),
                    "artists" if field.starts_with('[') => {
                        row.artists = match serde_json::from_str(&field) {
                            Ok(names) => names,
                            // A single name like [Band] is not a JSON array of strings.
                            Err(e)
                                if e.is_syntax() && field.contains(']') && !field.contains('"') =>
                            {
                                vec![field]
                            }
                            Err(_) => return None,
                        }
                    }
                    "artists" => row.artists.push(field),
                    "album" => row.album = Some(field),
                    "duration_seconds" => row.duration_seconds = Some(field.parse().ok()?),
                    "is_explicit" => row.is_explicit = Some(field.parse().ok()?),
                    "video_type" => row.video_type = Some(field),
                    _ => {}
                }
            }
            Some(row)
        })();
        preview.push(row);
    }
    Ok(preview)
}
