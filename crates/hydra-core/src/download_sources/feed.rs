//! A download source's JSON: `{ "name", "downloads": [...] }`. A malformed
//! download is skipped; a malformed source is an error.

use std::fmt;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use super::catalogue::GameId;
use super::titles::trim;

const TEXT_MAX_LENGTH: usize = 255;
const TAGS_MAX_COUNT: usize = 10;
const TAG_MAX_LENGTH: usize = 64;
const LAUNCH_ARGS_MAX_LENGTH: usize = 4096;
const SHOPS: [&str; 2] = ["steam", "epic"];
/// The upload date of a download without a readable one.
const UNKNOWN_DATE: &str = "1970-01-01T00:00:00.000Z";

#[derive(Debug, PartialEq)]
pub struct Download {
    pub title: String,
    pub uris: Vec<String>,
    pub uri_groups: Vec<Vec<String>>,
    /// ISO 8601, UTC.
    pub upload_date: String,
    pub file_size: String,
    /// Another platform the source names; PC when missing.
    pub platform: Option<String>,
    pub tags: Vec<String>,
    pub file_password: Option<String>,
    pub launch_args: Option<String>,
    /// The game the source says the download is for.
    pub game: Option<GameId>,
}

#[derive(Debug)]
pub struct Feed {
    pub name: String,
    pub downloads: Vec<Download>,
}

impl Feed {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        serde_json::from_str(text).map_err(|error| error.to_string())
    }
}

fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

struct Downloads {
    valid: Vec<Download>,
    empty: bool,
}

impl<'de> Deserialize<'de> for Downloads {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct List;
        impl<'de> Visitor<'de> for List {
            type Value = Downloads;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list of downloads")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Downloads, A::Error> {
                let mut downloads = Downloads {
                    valid: Vec::new(),
                    empty: true,
                };
                while let Some(item) = items.next_element::<Value>()? {
                    downloads.empty = false;
                    downloads.valid.extend(download(item));
                }
                Ok(downloads)
            }
        }
        deserializer.deserialize_seq(List)
    }
}

impl<'de> Deserialize<'de> for Feed {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Source;
        impl<'de> Visitor<'de> for Source {
            type Value = Feed;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a download source")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Feed, A::Error> {
                use serde::de::Error;
                let mut name: Option<String> = None;
                let mut downloads: Option<Downloads> = None;
                while let Some(key) = fields.next_key::<String>()? {
                    match key.as_str() {
                        "name" => name = Some(fields.next_value()?),
                        "downloads" => downloads = Some(fields.next_value()?),
                        _ => {
                            fields.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                let name = name.ok_or_else(|| A::Error::missing_field("name"))?;
                if length(&name) > TEXT_MAX_LENGTH {
                    return Err(A::Error::custom("the name is too long"));
                }
                let downloads = downloads.ok_or_else(|| A::Error::missing_field("downloads"))?;
                if downloads.valid.is_empty() && !downloads.empty {
                    return Err(A::Error::custom("no valid downloads"));
                }
                Ok(Feed {
                    name,
                    downloads: downloads.valid,
                })
            }
        }
        deserializer.deserialize_map(Source)
    }
}

/// The field, `Some(None)` when it is missing and `None` when it is invalid.
fn optional(
    fields: &mut Map<String, Value>,
    key: &str,
    lengths: std::ops::RangeInclusive<usize>,
) -> Option<Option<String>> {
    match fields.remove(key) {
        None => Some(None),
        Some(Value::String(text)) if lengths.contains(&length(&text)) => Some(Some(text)),
        Some(_) => None,
    }
}

fn required(fields: &mut Map<String, Value>, key: &str) -> Option<String> {
    optional(fields, key, 0..=TEXT_MAX_LENGTH)?
}

fn strings(value: Value) -> Option<Vec<String>> {
    let Value::Array(items) = value else {
        return None;
    };
    items
        .into_iter()
        .map(|item| match item {
            Value::String(text) => Some(text),
            _ => None,
        })
        .collect()
}

/// What a download may point to: the web or a torrent, never a file or
/// program of this PC or its network.
fn is_link(uri: &str) -> bool {
    let uri = trim(uri).to_ascii_lowercase();
    ["http://", "https://", "magnet:"]
        .iter()
        .any(|kind| uri.starts_with(kind))
}

/// The links among a download's addresses; None when it has only others.
fn links(value: Value) -> Option<Vec<String>> {
    let all = strings(value)?;
    let had_any = !all.is_empty();
    let links: Vec<String> = all.into_iter().filter(|uri| is_link(uri)).collect();
    (!had_any || !links.is_empty()).then_some(links)
}

/// The parts of a split archive, for each mirror that has several.
fn uri_groups(value: Option<Value>) -> Option<Vec<Vec<String>>> {
    let groups = match value {
        None => return Some(Vec::new()),
        Some(Value::Array(groups)) => groups,
        Some(_) => return None,
    };
    let mut groups: Vec<Vec<String>> = groups.into_iter().map(strings).collect::<Option<_>>()?;
    groups.retain(|group| {
        let unique: std::collections::HashSet<&String> = group.iter().collect();
        group.len() > 1 && unique.len() == group.len() && group.iter().all(|uri| is_link(uri))
    });
    Some(groups)
}

fn tags(value: Option<Value>) -> Option<Vec<String>> {
    let Some(value) = value else {
        return Some(Vec::new());
    };
    let items = strings(value)?;
    if items.len() > TAGS_MAX_COUNT {
        return None;
    }
    let mut tags: Vec<String> = Vec::new();
    for item in items {
        let tag = trim(&item);
        if !(1..=TAG_MAX_LENGTH).contains(&length(tag)) {
            return None;
        }
        if !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_string());
        }
    }
    Some(tags)
}

fn game(fields: &mut Map<String, Value>) -> Option<Option<GameId>> {
    let shop = optional(fields, "shop", 1..=TEXT_MAX_LENGTH)?;
    let object_id = match fields.remove("objectId") {
        None => None,
        Some(Value::String(id)) => Some(trim(&id).to_string()),
        Some(_) => return None,
    };
    match (shop, object_id) {
        (None, None) => Some(None),
        (Some(shop), Some(object_id))
            if SHOPS.contains(&shop.as_str())
                && (1..=TEXT_MAX_LENGTH).contains(&length(&object_id)) =>
        {
            Some(Some(GameId { shop, object_id }))
        }
        _ => None,
    }
}

fn download(value: Value) -> Option<Download> {
    let Value::Object(mut fields) = value else {
        return None;
    };
    let fields = &mut fields;
    let platform = optional(fields, "platform", 0..=TEXT_MAX_LENGTH)?;
    Some(Download {
        title: readable(&required(fields, "title")?),
        uris: links(fields.remove("uris")?)?,
        uri_groups: uri_groups(fields.remove("uriGroups"))?,
        upload_date: iso_date(&required(fields, "uploadDate")?),
        file_size: size(&required(fields, "fileSize")?),
        platform,
        tags: tags(fields.remove("tags"))?,
        file_password: optional(fields, "filePassword", 1..=TEXT_MAX_LENGTH)?,
        launch_args: optional(fields, "defaultCommandArgs", 0..=LAUNCH_ARGS_MAX_LENGTH)?,
        game: game(fields)?,
    })
}

/// Without the characters that aren't seen but turn the text around or break
/// its line.
pub fn readable(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The size as the source writes it; empty when it says none ("N/A", "0", a
/// negative one).
fn size(text: &str) -> String {
    let text = readable(text);
    let text = trim(&text);
    if text.starts_with('-') || !text.contains(|c: char| ('1'..='9').contains(&c)) {
        return String::new();
    }
    text.to_string()
}

/// The date formats sources use besides RFC 3339 and RFC 2822.
const ZONED_FORMATS: [&str; 3] = [
    "%Y-%m-%d %H:%M:%S%.f%z",
    "%Y-%m-%d %H:%M:%S %z",
    "%a %b %d %Y %H:%M:%S %z",
];
const TIME_FORMATS: [&str; 9] = [
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%d %H:%M",
    "%Y/%m/%d %H:%M:%S",
    "%m/%d/%Y %H:%M:%S",
    "%m/%d/%Y, %I:%M:%S %p",
    "%m/%d/%Y %H:%M",
    "%B %d, %Y %H:%M:%S",
    "%d %B %Y %H:%M:%S",
    "%a %b %d %Y %H:%M:%S",
];
const DAY_FORMATS: [&str; 8] = [
    "%Y-%m-%d",
    "%Y/%m/%d",
    "%m/%d/%Y",
    "%m.%d.%Y",
    "%B %d, %Y",
    "%B %d %Y",
    "%d %B %Y",
    "%a %b %d %Y",
];

/// A date as ISO 8601; one without a time zone is UTC.
fn iso_date(text: &str) -> String {
    let text = trim(text);
    let text = text.split(" (").next().unwrap_or(text);
    let text = text.strip_suffix(" UTC").unwrap_or(text);
    let numeric = text.starts_with(|c: char| c.is_ascii_digit());
    let plain = match text.len() {
        4 if numeric => format!("{text}-01-01"),
        7 if numeric => format!("{text}-01"),
        _ if numeric => text.replacen('T', " ", 1),
        _ => text.replace("GMT+", "+").replace("GMT-", "-"),
    };
    let zoned = || {
        ZONED_FORMATS
            .iter()
            .find_map(|format| DateTime::parse_from_str(&plain, format).ok())
    };
    let time = || {
        TIME_FORMATS
            .iter()
            .find_map(|format| NaiveDateTime::parse_from_str(&plain, format).ok())
    };
    let day = || {
        DAY_FORMATS
            .iter()
            .find_map(|format| NaiveDate::parse_from_str(&plain, format).ok())
            .map(|date| date.and_time(NaiveTime::MIN))
    };
    DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_rfc2822(text))
        .ok()
        .or_else(zoned)
        .map(|date| date.to_utc())
        .or_else(|| time().or_else(day).map(|date| date.and_utc()))
        .filter(|date| date.timestamp_millis() >= 0 && chrono::Datelike::year(date) <= 9999)
        .map_or_else(
            || UNKNOWN_DATE.to_string(),
            |date| date.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        )
}

#[cfg(test)]
mod tests {
    use super::{Feed, readable, size};
    use serde_json::json;

    #[test]
    fn only_the_web_and_torrents_are_links() {
        let with = |uris: serde_json::Value| {
            let download = json!({ "title": "G", "uris": uris, "uploadDate": "", "fileSize": "" });
            Feed::parse(&json!({ "name": "S", "downloads": [download] }).to_string())
        };
        for uri in [
            "file:///C:/setup.zip",
            r"\\server\share\setup.zip",
            "C:/setup.zip",
            "other:setup",
            "",
            "é",
        ] {
            assert!(with(json!([uri])).is_err(), "{uri}");
            let mixed = with(json!([uri, "https://example.com/a.zip"])).unwrap();
            assert_eq!(mixed.downloads[0].uris, ["https://example.com/a.zip"]);
        }
        let known = with(json!(["MAGNET:?xt=urn:btih:0", "http://example.com/a.zip"])).unwrap();
        assert_eq!(known.downloads[0].uris.len(), 2);
    }

    #[test]
    fn a_broken_source_is_an_error_not_a_crash() {
        for text in [
            "",
            "null",
            "[]",
            r#"{"name":1,"downloads":[]}"#,
            r#"{"name":"S","downloads":{}}"#,
            r#"{"name":"S","downloads":[1,null,[],{}]}"#,
        ] {
            assert!(Feed::parse(text).is_err(), "{text}");
        }
        let deep = "[".repeat(100_000);
        assert!(Feed::parse(&format!(r#"{{"name":"S","downloads":[{deep}"#)).is_err());
        let long = "x".repeat(300);
        assert!(Feed::parse(&json!({ "name": long, "downloads": [] }).to_string()).is_err());
    }

    #[test]
    fn only_a_real_size_is_shown() {
        assert_eq!(size(" 12.5 GB "), "12.5 GB");
        for none in ["", "N/A", "0", "0 MB", "-5 GB"] {
            assert_eq!(size(none), "", "{none}");
        }
    }

    #[test]
    fn a_title_reads_the_way_it_is_written() {
        assert_eq!(readable("Game\u{202e}exe\nv2"), "Gameexe v2");
        assert_eq!(readable("ゼルダ é ™"), "ゼルダ é ™");
    }
}
