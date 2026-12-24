//! Which Steam game a game added from this PC is: with the link it has that
//! game's page and pictures, and one card with a Steam record of it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use hydra_db::{Db, keys};
use serde_json::{Map, Value, json};

use crate::achievement_catalogue::app_id_of;
use crate::library_actions::update_game_record;

type Obj = Map<String, Value>;

/// On a joined copy: the record that stands for it now.
pub const JOINED: &str = "joinedInto";

fn text<'a>(game: &'a Obj, key: &str) -> &'a str {
    game.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn is_there(game: &Obj) -> bool {
    game.get("isDeleted").and_then(Value::as_bool) != Some(true)
}

fn program(game: &Obj) -> Option<String> {
    let path = text(game, "executablePath");
    (!path.is_empty()).then(|| path.replace('/', "\\").to_lowercase())
}

/// The Steam game's number of each linked game, by the game's key. Two
/// installed copies stay apart: each has its own program, and where it came
/// from.
pub fn links<'a>(
    games: impl IntoIterator<Item = (&'a String, &'a Obj)>,
) -> HashMap<String, String> {
    let (mut own, mut steams) = (Vec::new(), HashMap::new());
    for (key, game) in games {
        if !is_there(game) {
            continue;
        }
        match text(game, "shop") {
            "custom" => own.push((key, game)),
            "steam" => {
                steams.insert(text(game, "objectId"), game);
            }
            _ => {}
        }
    }
    own.sort_by_key(|(key, _)| *key);
    let mut taken = HashSet::new();
    let mut links = HashMap::new();
    for (key, game) in own {
        let Some(id) = app_id_of(&Value::Object(game.clone())) else {
            continue;
        };
        let other = steams.get(id.as_str()).and_then(|steam| {
            program(steam).filter(|_| Path::new(text(steam, "executablePath")).exists())
        });
        let apart = other.is_some_and(|other| Some(other) != program(game));
        if !apart && taken.insert(id.clone()) {
            links.insert(key.clone(), id);
        }
    }
    links
}

/// A program that is in the library twice, as Steam's game and as one added
/// from this PC, stays once: the Steam record takes over the other's hours
/// and lists. True when there was one. Not while a game runs.
pub fn join_copies(db: &Db) -> bool {
    let games: HashMap<String, Obj> = db
        .entries(keys::GAMES)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, game)| is_there(game))
        .collect();
    let steams: HashMap<String, &String> = games
        .iter()
        .filter(|(_, game)| text(game, "shop") == "steam")
        .filter_map(|(key, game)| Some((program(game)?, key)))
        .collect();
    let mut joined = false;
    for (key, copy) in games.iter().filter(|(_, g)| text(g, "shop") == "custom") {
        let Some(steam) = program(copy).and_then(|program| steams.get(&program)) else {
            continue;
        };
        let kept = update_game_record(db, steam, |game| take_over(game, copy));
        if !matches!(kept, Ok(Some(_))) {
            continue;
        }
        let gone = update_game_record(db, key, |game| {
            game.insert("isDeleted".into(), json!(true));
            game.insert(JOINED.into(), json!(steam));
        });
        joined |= gone.is_ok();
        log::info!("[Library] {key} is the same program as {steam}: joined");
    }
    joined
}

fn take_over(game: &mut Obj, copy: &Obj) {
    // both counted the same sessions
    let hours = |g: &Obj| {
        g.get("playTimeInMilliseconds")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    if hours(copy) > hours(game) {
        game.insert(
            "playTimeInMilliseconds".into(),
            copy["playTimeInMilliseconds"].clone(),
        );
    }
    if text(copy, "lastTimePlayed") > text(game, "lastTimePlayed") {
        game.insert("lastTimePlayed".into(), copy["lastTimePlayed"].clone());
    }
    for field in ["favorite", "isPinned"] {
        if copy.get(field) == Some(&json!(true)) {
            game.insert(field.into(), json!(true));
        }
    }
    let lists = |g: &Obj| -> Vec<Value> {
        let lists = g.get("collectionIds").and_then(Value::as_array);
        lists.cloned().unwrap_or_default()
    };
    let mut all = lists(game);
    all.extend(
        lists(copy)
            .into_iter()
            .filter(|id| !lists(game).contains(id)),
    );
    if !all.is_empty() {
        game.insert("collectionIds".into(), json!(all));
    }
    // what the user chose stays
    for field in [
        "customIconUrl",
        "customLogoImageUrl",
        "customHeroImageUrl",
        "customCoverImageUrl",
        "launchOptions",
    ] {
        if text(game, field).is_empty() && !text(copy, field).is_empty() {
            game.insert(field.into(), copy[field].clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(value: Value) -> Obj {
        value.as_object().unwrap().clone()
    }

    fn custom(id: &str, program: &str) -> Obj {
        obj(
            json!({"shop": "custom", "objectId": "a", "achievementAppId": id,
                   "executablePath": program}),
        )
    }

    fn linked(games: &[(&str, Obj)]) -> Vec<(String, String)> {
        let games: Vec<(String, Obj)> = games
            .iter()
            .map(|(k, g)| (k.to_string(), g.clone()))
            .collect();
        let mut links: Vec<_> = links(games.iter().map(|(k, g)| (k, g)))
            .into_iter()
            .collect();
        links.sort();
        links
    }

    #[test]
    fn links_the_matched_games() {
        let one = |key: &str, id: &str| vec![(key.to_string(), id.to_string())];
        let hades = ("custom:a", custom("7", "C:\\Hades.exe"));
        assert_eq!(linked(&[hades.clone()]), one("custom:a", "7"));
        // not matched, or turned off
        assert!(linked(&[("custom:a", custom("", "x"))]).is_empty());
        assert!(linked(&[("custom:a", custom("off", "x"))]).is_empty());
        // only one of two copies
        let second = ("custom:b", custom("7", "D:\\Hades.exe"));
        assert_eq!(linked(&[second, hades.clone()]), one("custom:a", "7"));
        // Steam's record without a program, then with another one
        let steam = |program: Value| {
            let game = json!({"shop": "steam", "objectId": "7", "executablePath": program});
            ("steam:7", obj(game))
        };
        assert_eq!(linked(&[hades.clone(), steam(Value::Null)]).len(), 1);
        let here = std::env::current_exe().unwrap();
        assert!(linked(&[hades, steam(json!(here))]).is_empty());
    }

    #[test]
    fn nothing_is_lost_when_joined() {
        let mut game = obj(json!({"playTimeInMilliseconds": 5, "collectionIds": ["a"],
            "lastTimePlayed": null, "launchOptions": "-dx11"}));
        let copy = obj(
            json!({"playTimeInMilliseconds": 9, "collectionIds": ["a", "b"],
            "lastTimePlayed": "2026-12-24T10:00:00.000Z", "favorite": true,
            "launchOptions": "-dx12", "customCoverImageUrl": "local:mine.png"}),
        );
        take_over(&mut game, &copy);
        assert_eq!(
            Value::Object(game),
            json!({"playTimeInMilliseconds": 9, "collectionIds": ["a", "b"],
                "lastTimePlayed": "2026-12-24T10:00:00.000Z", "favorite": true,
                "launchOptions": "-dx11", "customCoverImageUrl": "local:mine.png"})
        );
    }
}
