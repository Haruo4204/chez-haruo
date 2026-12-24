//! Steam's public list of games: what Discover shows, searches and filters.
//! No account and no key. Only the search words, the genres and the games'
//! numbers are sent.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use hydra_db::{Db, keys};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::achievement_formats::now_ms;

const API: &str = "https://api.steampowered.com";
const PICTURES: &str = "https://shared.akamai.steamstatic.com/store_item_assets";
const TIMEOUT: Duration = Duration::from_secs(12);
const TAG_NAMES_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Answers kept while the app is open.
const KEPT_ANSWERS: usize = 200;
/// Steam's marks for games that are only sexual content.
const ADULT_ONLY: [i64; 2] = [3, 4];
/// Fewer reviews than this say nothing about a game.
const FEWEST_REVIEWS: u64 = 10;

pub const SOLO: u32 = 4182;
pub const CO_OP: u32 = 1685;
pub const MULTIPLAYER: u32 = 3859;

/// The genres that can be chosen, the usual ones first.
pub const GENRES: [(u32, &str); 26] = [
    (19, "Action"),
    (21, "Adventure"),
    (122, "RPG"),
    (1667, "Horror"),
    (1774, "Shooter"),
    (9, "Strategy"),
    (599, "Simulation"),
    (1695, "Open World"),
    (1662, "Survival"),
    (1742, "Story Rich"),
    (699, "Racing"),
    (701, "Sports"),
    (1743, "Fighting"),
    (1664, "Puzzle"),
    (1625, "Platformer"),
    (1716, "Roguelike"),
    (29482, "Souls-like"),
    (32322, "Deckbuilding"),
    (3810, "Sandbox"),
    (1687, "Stealth"),
    (4085, "Anime"),
    (3942, "Sci-fi"),
    (1684, "Fantasy"),
    (3964, "Pixel Graphics"),
    (597, "Casual"),
    (113, "Free to Play"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Popular,
    Best,
    Newest,
    Name,
}

impl Sort {
    fn number(self) -> u32 {
        match self {
            Sort::Popular => 10,
            Sort::Best => 21,
            Sort::Newest => 40,
            Sort::Name => 1,
        }
    }
}

/// A price as the store writes it ("$38.99").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub now: String,
    /// The price without the discount, and the discount (percent).
    pub before: Option<(String, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StoreGame {
    pub id: u64,
    pub title: String,
    pub about: String,
    /// The most telling first.
    pub tags: Vec<u32>,
    /// How many players of 100 like it.
    pub rating: Option<u8>,
    pub reviews: u64,
    /// Seconds since 1970.
    pub released: Option<i64>,
    pub picture: Option<String>,
    /// The tall cover.
    pub cover: Option<String>,
    #[serde(default)]
    pub free: bool,
    #[serde(default)]
    pub price: Option<Price>,
}

impl StoreGame {
    pub fn year(&self) -> Option<i32> {
        use chrono::Datelike;
        chrono::DateTime::from_timestamp(self.released?, 0).map(|date| date.year())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub games: Vec<StoreGame>,
    /// How many entries Steam's list has.
    pub total: u64,
    /// How many of them this answer went through, the left out ones too.
    pub read: u64,
}

/// The address of one of an entry's pictures.
pub(crate) fn picture(item: &Value, key: &str) -> Option<String> {
    let assets = item.get("assets")?;
    let file = assets.get(key)?.as_str().filter(|file| !file.is_empty())?;
    let format = assets.get("asset_url_format")?.as_str()?;
    Some(format!(
        "{PICTURES}/{}",
        format.replace("${FILENAME}", file)
    ))
}

/// Steam's answer about the pictures of these games (50 at most).
pub(crate) fn ask_pictures(ids: &[u64]) -> Result<Value, String> {
    let ids: Vec<Value> = ids.iter().map(|id| json!({ "appid": id })).collect();
    let input = json!({
        "ids": ids,
        "context": { "language": "english", "country_code": "US", "steam_realm": 1 },
        "data_request": { "include_assets": true },
    });
    let url = reqwest::Url::parse_with_params(
        &format!("{API}/IStoreBrowseService/GetItems/v1/"),
        &[("input_json", input.to_string())],
    )
    .map_err(|error| error.to_string())?;
    get(url)
}

/// A game of an answer. `None` for what isn't one to show.
fn game(item: &Value) -> Option<StoreGame> {
    if item.get("visible").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let marks = item.get("content_descriptorids").and_then(Value::as_array);
    if marks
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .any(|mark| ADULT_ONLY.contains(&mark))
    {
        return None;
    }
    let platforms = item.get("platforms");
    if platforms.is_some_and(|p| p.get("windows").and_then(Value::as_bool) != Some(true)) {
        return None;
    }
    let id = item.get("appid")?.as_u64()?;
    let title = item.get("name")?.as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let asset = |key: &str| picture(item, key);
    let reviews = item.pointer("/reviews/summary_filtered");
    let count = reviews
        .and_then(|r| r.get("review_count")?.as_u64())
        .unwrap_or(0);
    let offer = item.get("best_purchase_option");
    let price = offer.and_then(|offer| {
        let text = |key: &str| offer.get(key).and_then(Value::as_str).map(str::to_string);
        let percent = offer.get("discount_pct").and_then(Value::as_u64);
        Some(Price {
            now: text("formatted_final_price")?,
            before: text("formatted_original_price").zip(percent.filter(|p| *p > 0)),
        })
    });
    Some(StoreGame {
        id,
        title: title.to_string(),
        about: item
            .pointer("/basic_info/short_description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        tags: item
            .get("tagids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|tag| u32::try_from(tag.as_u64()?).ok())
            .collect(),
        rating: reviews
            .filter(|_| count >= FEWEST_REVIEWS)
            .and_then(|r| r.get("percent_positive")?.as_u64())
            .map(|percent| percent.min(100) as u8),
        reviews: count,
        // some games have 0 for the first
        released: ["original_release_date", "steam_release_date"]
            .iter()
            .filter_map(|date| item.get("release")?.get(date)?.as_i64())
            .find(|date| *date > 0),
        picture: asset("header"),
        cover: asset("library_capsule"),
        free: item.get("is_free").and_then(Value::as_bool) == Some(true),
        price,
    })
}

/// `None` when it isn't an answer with games.
fn parse(answer: &Value) -> Option<Answer> {
    let response = answer.get("response")?.as_object()?;
    let items = response.get("store_items").and_then(Value::as_array);
    let ids = response.get("ids").and_then(Value::as_array);
    let count = ids.or(items).map_or(0, Vec::len) as u64;
    Some(Answer {
        games: items.into_iter().flatten().filter_map(game).collect(),
        total: response
            .get("metadata")
            .and_then(|m| m.get("total_matching_records")?.as_u64())
            .unwrap_or(count),
        read: count,
    })
}

fn ask(method: &str, mut input: Value, country: &str) -> Result<Arc<Answer>, String> {
    static KEPT: LazyLock<Mutex<HashMap<String, Arc<Answer>>>> = LazyLock::new(Mutex::default);
    input["context"] = json!({
        "language": "english", "country_code": country.to_uppercase(), "steam_realm": 1,
    });
    input["data_request"] = json!({
        "include_assets": true,
        "include_release": true,
        "include_reviews": true,
        "include_basic_info": true,
        "include_platforms": true,
        "include_tag_count": 20,
    });
    let key = format!("{method}{input}");
    if let Some(answer) = KEPT.lock().ok().and_then(|kept| kept.get(&key).cloned()) {
        return Ok(answer);
    }
    let url = reqwest::Url::parse_with_params(
        &format!("{API}/{method}/v1/"),
        &[("input_json", input.to_string())],
    )
    .map_err(|error| error.to_string())?;
    let answer = Arc::new(parse(&get(url)?).ok_or("not a list of games")?);
    if let Ok(mut kept) = KEPT.lock() {
        if kept.len() >= KEPT_ANSWERS {
            kept.clear();
        }
        kept.insert(key, answer.clone());
    }
    Ok(answer)
}

fn get(url: reqwest::Url) -> Result<Value, String> {
    static CLIENT: LazyLock<reqwest::Result<reqwest::blocking::Client>> = LazyLock::new(|| {
        reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .build()
    });
    CLIENT
        .as_ref()
        .map_err(|error| error.to_string())?
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        // the address has the typed text: it stays out of the log
        .map_err(|error| error.without_url().to_string())
}

fn question(sort: Sort, with: &[u32], without: &[u32], start: u64, count: u64) -> Value {
    let mut filters = json!({
        "released_only": true,
        "type_filters": { "include_games": true },
    });
    if !with.is_empty() {
        // one group each: a game has all of them
        let groups: Vec<Value> = with.iter().map(|tag| json!({ "tagids": [tag] })).collect();
        filters["tagids_must_match"] = groups.into();
    }
    if !without.is_empty() {
        filters["tagids_exclude"] = json!(without);
    }
    json!({ "query": {
        "start": start, "count": count, "sort": sort.number(), "filters": filters,
    }})
}

/// `count` entries of the list from `start`. Blocking, as all that ask Steam.
pub fn list(
    sort: Sort,
    with: &[u32],
    without: &[u32],
    start: u64,
    count: u64,
    country: &str,
) -> Result<Arc<Answer>, String> {
    let input = question(sort, with, without, start, count);
    ask("IStoreQueryService/Query", input, country)
}

pub fn search(words: &str, country: &str) -> Result<Arc<Answer>, String> {
    let input = json!({
        "query_name": "search",
        "search_term": words,
        "max_results": 50,
        "filters": { "type_filters": { "include_games": true } },
    });
    ask("IStoreQueryService/SearchSuggestions", input, country)
}

/// The games with these numbers, in this order; without those Steam no
/// longer has.
pub fn by_ids(ids: &[u64], country: &str) -> Result<Vec<StoreGame>, String> {
    let mut found = Vec::new();
    for ids in ids.chunks(50) {
        let list: Vec<Value> = ids.iter().map(|id| json!({ "appid": id })).collect();
        let answer = ask(
            "IStoreBrowseService/GetItems",
            json!({ "ids": list }),
            country,
        )?;
        let game = |id: &u64| answer.games.iter().find(|game| game.id == *id).cloned();
        found.extend(ids.iter().filter_map(game));
    }
    Ok(found)
}

/// How many of a game's tags say what kind of game it is: the first ones.
const TELLING: usize = 10;

/// How alike two games are: the tags they share, the first ones most, and
/// a little for being well known.
fn alike(game: &StoreGame, other: &StoreGame) -> f64 {
    let theirs = &other.tags[..other.tags.len().min(TELLING)];
    let shared: usize = kinds(game)
        .take(TELLING)
        .enumerate()
        .filter(|(_, tag)| theirs.contains(tag))
        .map(|(place, _)| TELLING - place)
        .sum();
    shared as f64 * (1.0 + (other.reviews.max(1) as f64).log10() / 6.0)
}

/// A game's tags without those that name no kind of game.
fn kinds(game: &StoreGame) -> impl Iterator<Item = u32> {
    const FREE: u32 = 113;
    const INDIE: u32 = 492;
    let tags = game.tags.iter().copied();
    tags.filter(|tag| ![SOLO, CO_OP, MULTIPLAYER, FREE, INDIE].contains(tag))
}

/// Well liked games of the same kind, the most alike first: looked for with
/// pairs of its most telling tags.
pub fn like(game: &StoreGame, count: usize, country: &str) -> Result<Vec<StoreGame>, String> {
    let tags: Vec<u32> = kinds(game).take(4).collect();
    let pairs: Vec<Vec<u32>> = match tags[..] {
        [] => return Ok(Vec::new()),
        [only] => vec![vec![only]],
        [first, ref others @ ..] => others.iter().map(|tag| vec![first, *tag]).collect(),
    };
    let answers: Vec<Result<Arc<Answer>, String>> = std::thread::scope(|scope| {
        let asked: Vec<_> = pairs
            .iter()
            .map(|with| scope.spawn(|| list(Sort::Popular, with, &[], 0, 100, country)))
            .collect();
        asked
            .into_iter()
            .map(|thread| thread.join().unwrap_or_else(|_| Err("stopped".into())))
            .collect()
    });
    if let Some(Err(error)) = answers.iter().find(|_| answers.iter().all(Result::is_err)) {
        return Err(error.clone());
    }
    let mut found: Vec<(f64, StoreGame)> = Vec::new();
    for other in answers.iter().flatten().flat_map(|answer| &answer.games) {
        let liked = other.rating.is_some_and(|rating| rating >= 80) && other.reviews >= 100;
        if liked && other.id != game.id && !found.iter().any(|(_, have)| have.id == other.id) {
            found.push((alike(game, other), other.clone()));
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(count);
    Ok(found.into_iter().map(|(_, game)| game).collect())
}

/// The tags' names, asked for again after a week; the genres' own without
/// Steam. Blocking.
pub fn tag_names(db: &Db) -> HashMap<u32, String> {
    let kept: Option<Value> = db.get(keys::STORE_TAG_NAMES);
    let read = |value: &Value| -> HashMap<u32, String> {
        serde_json::from_value(value.get("names").cloned().unwrap_or_default()).unwrap_or_default()
    };
    let mut names: HashMap<u32, String> = GENRES
        .iter()
        .map(|(id, name)| (*id, name.to_string()))
        .collect();
    let fresh = kept
        .as_ref()
        .and_then(|k| k.get("fetchedAt")?.as_i64())
        .is_some_and(|at| (0..TAG_NAMES_KEPT_MS).contains(&(now_ms() - at)));
    if let Some(kept) = &kept {
        names.extend(read(kept));
    }
    if fresh {
        return names;
    }
    let asked = reqwest::Url::parse(&format!(
        "{API}/IStoreService/GetTagList/v1/?language=english"
    ))
    .map_err(|error| error.to_string())
    .and_then(get);
    match asked {
        Ok(answer) => {
            let list = answer.pointer("/response/tags").and_then(Value::as_array);
            let new: HashMap<u32, String> = list
                .into_iter()
                .flatten()
                .filter_map(|tag| {
                    let id = u32::try_from(tag.get("tagid")?.as_u64()?).ok()?;
                    Some((id, tag.get("name")?.as_str()?.to_string()))
                })
                .collect();
            if !new.is_empty() {
                let value = json!({ "names": new, "fetchedAt": now_ms() });
                if let Err(error) = db.put(keys::STORE_TAG_NAMES, &value) {
                    log::warn!("[store] keep the tags: {error}");
                }
                names.extend(new);
            }
        }
        Err(error) => log::warn!("[store] tags: {error}"),
    }
    names
}

// ---- the games to play later -------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Saved {
    at: i64,
    game: StoreGame,
}

/// The games the user saved to play later, the last one first.
pub fn saved(db: &Db) -> Vec<StoreGame> {
    let mut saved: Vec<Saved> = db.values(keys::WANT_TO_PLAY).unwrap_or_default();
    saved.sort_by_key(|saved| std::cmp::Reverse(saved.at));
    saved.into_iter().map(|saved| saved.game).collect()
}

/// Saves the game, or takes it off the list.
pub fn save(db: &Db, game: &StoreGame, on: bool) {
    let key = game.id.to_string();
    let result = if on {
        let saved = Saved {
            at: now_ms(),
            game: game.clone(),
        };
        db.put_in(keys::WANT_TO_PLAY, &key, &saved)
    } else {
        db.delete_in(keys::WANT_TO_PLAY, &key)
    };
    if let Err(error) = result {
        log::error!("[store] keep {key} for later: {error}");
    }
}

// ---- the games of the year ---------------------------------------------------

/// One year of The Game Awards: the winner and the nominees that Steam sells,
/// the winner first.
pub struct Year {
    pub year: i32,
    /// The winner when Steam doesn't have it.
    pub elsewhere: Option<&'static str>,
    /// The winner first, unless it is `elsewhere`.
    pub games: &'static [u64],
}

/// The Game Awards' "Game of the Year", the last year first. A game's Steam
/// edition stands for it (Persona 5 Royal for Persona 5).
pub const YEARS: [Year; 13] = [
    Year {
        year: 2026,
        elsewhere: Some("Grand Theft Auto VI"),
        // 007 First Light, Control Resonant, Phantom Blade Zero, Resident Evil Requiem
        games: &[3768760, 3669870, 4115450, 3764200],
    },
    Year {
        year: 2025,
        elsewhere: None,
        // Clair Obscur, Death Stranding 2, Hades II, Silksong, Kingdom Come II
        games: &[1903340, 3280350, 1145350, 1030300, 1771300],
    },
    Year {
        year: 2024,
        elsewhere: Some("Astro Bot"),
        // Balatro, Black Myth: Wukong, Elden Ring (Shadow of the Erdtree),
        // Final Fantasy VII Rebirth, Metaphor
        games: &[2379780, 2358720, 1245620, 2909400, 2679460],
    },
    Year {
        year: 2023,
        elsewhere: None,
        // Baldur's Gate 3, Spider-Man 2, Resident Evil 4
        games: &[1086940, 2651280, 2050650],
    },
    Year {
        year: 2022,
        elsewhere: None,
        // Elden Ring, A Plague Tale: Requiem, Ragnarök, Forbidden West, Stray
        games: &[1245620, 1182900, 2322010, 2420110, 1332010],
    },
    Year {
        year: 2021,
        elsewhere: None,
        // It Takes Two, Deathloop, Psychonauts 2, Rift Apart, Village
        games: &[1426210, 1252330, 607080, 1895880, 1196590],
    },
    Year {
        year: 2020,
        elsewhere: None,
        // The Last of Us Part II, Doom Eternal, FF VII Remake, Tsushima, Hades
        games: &[2531310, 782330, 1462040, 2215430, 1145360],
    },
    Year {
        year: 2019,
        elsewhere: None,
        // Sekiro, Control, Death Stranding, The Outer Worlds, Resident Evil 2
        games: &[814380, 870780, 1850570, 1920490, 883710],
    },
    Year {
        year: 2018,
        elsewhere: None,
        // God of War, Odyssey, Celeste, Spider-Man, Monster Hunter, Red Dead 2
        games: &[1593500, 812140, 504230, 1817070, 582010, 1174180],
    },
    Year {
        year: 2017,
        elsewhere: Some("The Legend of Zelda: Breath of the Wild"),
        // Horizon Zero Dawn, Persona 5, PUBG
        games: &[2561580, 1687950, 578080],
    },
    Year {
        year: 2016,
        elsewhere: None,
        // Overwatch, Doom, Inside, Titanfall 2, Uncharted 4
        games: &[2357570, 379720, 304430, 1237970, 1659420],
    },
    Year {
        year: 2015,
        elsewhere: None,
        // The Witcher 3, Fallout 4, Metal Gear Solid V
        games: &[292030, 377160, 287700],
    },
    Year {
        year: 2014,
        elsewhere: None,
        // Dragon Age: Inquisition, Dark Souls II, Shadow of Mordor
        games: &[1222690, 335300, 241930],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, name: &str) -> Value {
        json!({
            "appid": id, "name": name, "visible": true,
            "platforms": { "windows": true }, "tagids": [1667, 19],
            "content_descriptorids": [2, 5],
            "basic_info": { "short_description": " Scary. " },
            "reviews": { "summary_filtered": { "review_count": 1200, "percent_positive": 96 } },
            "release": { "steam_release_date": 1772168388 },
            "assets": {
                "asset_url_format": "steam/apps/7/${FILENAME}?t=1",
                "header": "abc/header.jpg",
            },
            "best_purchase_option": {
                "formatted_final_price": "$38.99",
                "formatted_original_price": "$59.99", "discount_pct": 35,
            },
        })
    }

    #[test]
    fn steams_answer_becomes_games() {
        let answer = json!({ "response": {
            "metadata": { "total_matching_records": 900 },
            "store_items": [item(7, "Resident Evil Requiem")],
        }});
        let answer = parse(&answer).unwrap();
        let game = &answer.games[0];
        assert_eq!((answer.total, answer.read), (900, 1));
        assert_eq!(
            (game.id, game.rating, game.year()),
            (7, Some(96), Some(2026))
        );
        assert_eq!(game.about, "Scary.");
        assert_eq!(
            game.picture.as_deref(),
            Some(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/7/abc/header.jpg?t=1"
            )
        );
        assert_eq!(game.cover, None);
        assert_eq!(game.price.as_ref().unwrap().before.as_ref().unwrap().1, 35);
        assert!(parse(&json!({ "error": 1 })).is_none());
    }

    #[test]
    fn what_isnt_to_show_is_left_out_but_counted() {
        let mut adult = item(1, "Adult");
        adult["content_descriptorids"] = json!([1, 3]);
        let mut gone = item(2, "Gone");
        gone["visible"] = json!(false);
        let mut mac = item(3, "Mac only");
        mac["platforms"] = json!({ "mac": true });
        // no picture and hardly a review: shown, without either
        let bare = json!({
            "appid": 5, "name": "Bare",
            "reviews": { "summary_filtered": { "review_count": 2, "percent_positive": 100 } },
        });
        let answer = json!({ "response": {
            "store_items": [adult, gone, mac, item(4, " "), bare],
        }});
        let answer = parse(&answer).unwrap();
        assert_eq!(answer.read, 5);
        assert_eq!(answer.games.len(), 1);
        let bare = &answer.games[0];
        assert_eq!((bare.id, bare.rating, bare.reviews), (5, None, 2));
        assert_eq!((&bare.picture, bare.year()), (&None, None));
    }

    #[test]
    fn genres_are_all_asked_for_and_hidden_ones_left_out() {
        let input = question(Sort::Best, &[1667, 1685], &[19], 100, 50);
        let query = &input["query"];
        assert_eq!((&query["start"], &query["sort"]), (&json!(100), &json!(21)));
        assert_eq!(
            query["filters"]["tagids_must_match"],
            json!([{ "tagids": [1667] }, { "tagids": [1685] }])
        );
        assert_eq!(query["filters"]["tagids_exclude"], json!([19]));
        let plain = question(Sort::Popular, &[], &[], 0, 50);
        assert!(plain["query"]["filters"].get("tagids_exclude").is_none());
    }

    #[test]
    fn saved_games_outlive_a_restart() {
        let folder = std::env::temp_dir().join(format!("want-{}", now_ms()));
        let game = |id| StoreGame {
            id,
            title: format!("Game {id}"),
            ..Default::default()
        };
        {
            let db = Db::open(&folder).unwrap();
            save(&db, &game(1), true);
            std::thread::sleep(Duration::from_millis(3));
            save(&db, &game(2), true);
            save(&db, &game(3), true);
            save(&db, &game(3), false);
        }
        let db = Db::open(&folder).unwrap();
        let titles: Vec<_> = saved(&db).into_iter().map(|game| game.title).collect();
        assert_eq!(titles, ["Game 2", "Game 1"]);
        drop(db);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn each_year_has_games_once() {
        for (index, year) in YEARS.iter().enumerate() {
            assert_eq!(year.year, 2026 - index as i32);
            let mut ids = year.games.to_vec();
            ids.sort();
            ids.dedup();
            assert!(ids.len() == year.games.len() && !ids.is_empty() && ids[0] > 0);
        }
    }

    #[test]
    fn the_first_shared_tags_make_games_alike() {
        let game = |tags: &[u32], reviews| StoreGame {
            tags: tags.to_vec(),
            reviews,
            ..Default::default()
        };
        // being played alone or free to play says nothing
        let one = game(&[SOLO, 113, 10, 11, 12], 0);
        let first = alike(&one, &game(&[10], 1000));
        assert!(first > alike(&one, &game(&[12], 1000)));
        assert!(alike(&one, &game(&[10, 11], 1000)) > first);
        assert!(alike(&one, &game(&[10], 100_000)) > first);
        assert_eq!(alike(&one, &game(&[SOLO, 113], 1000)), 0.0);
    }
}
