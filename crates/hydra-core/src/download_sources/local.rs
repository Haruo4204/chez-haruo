//! Matching without the catalogue's titles: a source is indexed by its
//! downloads' own titles, and the ones for a game are looked up when its page
//! or a search asks. The rules are the catalogue matcher's, with a catalogue
//! of the one game.

use std::sync::LazyLock;

use regex::Regex;

use super::catalogue::{Catalogue, GameId, SteamGame};
use super::feed::Download;
use super::index_file::IndexFile;
use super::matcher::Matcher;
use super::segments::{SegmentOptions, title_segments};
use super::titles::{VariantOptions, match_score, normalize, pc_download_variants, title_variants};

/// Marks an index key that is a title, not a `shop:objectId`.
const TITLE_KEY: &str = "title:";
/// Too common to tell games apart.
const COMMON_WORDS: [&str; 6] = ["the", "and", "for", "game", "edition", "year"];
const NUMERALS: [&str; 9] = ["ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"];
/// The least [`match_score`] of a release of the game.
const RELEASE_SCORE: i32 = 70;
/// Other platforms' downloads don't run here.
const PC_PLATFORMS: [&str; 3] = ["pc", "windows", "win"];

/// The key a download is indexed under, or None for one that isn't for a PC.
pub fn key(download: &Download) -> Option<String> {
    if let Some(platform) = &download.platform {
        let platform = platform.trim().to_lowercase();
        if !platform.is_empty() && !PC_PLATFORMS.contains(&platform.as_str()) {
            return None;
        }
    }
    Some(match &download.game {
        Some(game) => format!("{}:{}", game.shop, game.object_id),
        None => format!("{TITLE_KEY}{}", download.title),
    })
}

/// Lowercase letters and digits without spaces, to look words up in.
pub fn compact(title: &str) -> String {
    normalize(title, false).replace(' ', "")
}

/// The word every download of the game has in its title.
fn telling_word(title: &str) -> Option<String> {
    normalize(title, true)
        .split(' ')
        .find(|word| {
            word.len() >= 3
                && word.chars().all(|c| c.is_ascii_alphabetic())
                && !COMMON_WORDS.contains(word)
                && !NUMERALS.contains(word)
        })
        .map(str::to_string)
}

fn game(id: String, title: &str) -> SteamGame {
    SteamGame {
        id,
        title: title.to_string(),
        english_title: None,
        group: 0,
    }
}

fn is_number(word: &str) -> bool {
    NUMERALS.contains(&word) || (!word.is_empty() && word.chars().all(|c| c.is_ascii_digit()))
}

/// The game's title, and the other games of its series: a download of "Hades
/// II" is not one of "Hades", nor the other way round.
fn catalogue_of(title: &str) -> Catalogue {
    let mut steam = vec![game(WANTED.into(), title)];
    let normalized = normalize(title, true);
    let words: Vec<&str> = normalized.split(' ').collect();
    if !is_number(words.last().unwrap_or(&"")) {
        for (index, numeral) in NUMERALS.iter().enumerate() {
            let number = (index + 2).to_string();
            for number in [*numeral, &number] {
                let id = format!("later-{number}");
                steam.push(game(id, &format!("{normalized} {number}")));
            }
        }
    }
    for (index, word) in words.iter().enumerate().skip(1) {
        if is_number(word) {
            steam.push(game(format!("earlier-{index}"), &words[..index].join(" ")));
        }
    }
    Catalogue {
        steam,
        epic: Vec::new(),
    }
}

const WANTED: &str = "wanted";

/// A download's name as written, and without what sources add that the title
/// rules don't know: "Free Download", a version such as 42.21.0 and an
/// edition's own name ("Settler's Edition").
fn written(download: &str) -> Vec<String> {
    static FREE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\s+free download\b.*$").unwrap());
    static DIGITAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:digital|premium) (deluxe|premium)\b").unwrap());
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s+[vV]?\d+\.\d+\.\d.*$").unwrap());
    static EDITION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(.+?)\s*(?::|\s[-\u{2013}\u{2014}])\s+((?:[\w'\u{2019}]+ ){1,4})(?:edition|bundle)\b")
            .unwrap()
    });
    /// Editions that are games of their own.
    const OWN_GAMES: [&str; 12] = [
        "legendary",
        "enhanced",
        "classic",
        "remastered",
        "remake",
        "redux",
        "vr",
        "hd",
        "trilogy",
        "anniversary",
        "special",
        "reloaded",
    ];
    let mut names = vec![download.to_string()];
    let plain = FREE.replace(download, "");
    let plain = DIGITAL.replace(&plain, "$1");
    let plain = VERSION.replace(&plain, "").trim().to_string();
    if let Some(edition) = EDITION.captures(&plain) {
        let own = edition[2]
            .split(' ')
            .any(|word| OWN_GAMES.contains(&word.to_lowercase().as_str()));
        if !own {
            names.push(edition[1].to_string());
        }
    }
    if plain != download && !plain.is_empty() {
        names.push(plain);
    }
    names
}

/// Whether a download's name, or a part of a collection's, is the game's title
/// with nothing but an edition or release details after it: the matcher alone
/// takes "Portal Stories: Mel" for the only "Portal" it knows.
fn is_named(download: &str, titles: &[String]) -> bool {
    written(download)
        .into_iter()
        .chain(title_segments(download, SegmentOptions::default()))
        .any(|part| {
            pc_download_variants(&part, false).iter().any(|variant| {
                titles
                    .iter()
                    .any(|title| match_score(variant, title) >= RELEASE_SCORE)
            })
        })
}

/// The keys of `indexes` that hold downloads of a game, index by index.
pub fn keys_of(
    indexes: &[&IndexFile],
    shop: &str,
    object_id: &str,
    title: &str,
) -> Vec<Vec<String>> {
    let own = format!("{shop}:{object_id}");
    let catalogue = catalogue_of(title);
    let matcher = Matcher::new(&catalogue);
    let wanted = GameId::steam(WANTED);
    let word = telling_word(title);
    let titles = title_variants(title, VariantOptions::default());
    indexes
        .iter()
        .map(|index| {
            let mut keys = Vec::new();
            if index.has(&own) {
                keys.push(own.clone());
            }
            if title.trim().is_empty() {
                return keys;
            }
            let named = index.titles().iter().filter(|(compact, _)| {
                word.as_ref()
                    .is_none_or(|word| compact.contains(word.as_str()))
            });
            for (_, key) in named {
                let name = &key[TITLE_KEY.len()..];
                if name == title
                    || (is_named(name, &titles) && matcher.games_of_title(name).contains(&wanted))
                {
                    keys.push(key.clone());
                }
            }
            keys
        })
        .collect()
}

/// The titles of an index with what [`keys_of`] looks words up in.
pub fn titles<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<(String, String)> {
    let mut titles: Vec<(String, String)> = keys
        .filter_map(|key| Some((compact(key.strip_prefix(TITLE_KEY)?), key.clone())))
        .collect();
    titles.sort_by(|a, b| a.1.cmp(&b.1));
    titles
}
