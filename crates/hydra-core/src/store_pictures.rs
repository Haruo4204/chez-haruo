//! Where Steam keeps a game's pictures. The older games have them under plain
//! names; the newer ones only under addresses that have to be asked for. Only
//! the games' numbers are sent.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use hydra_db::{Db, keys};
use serde_json::{Map, Value, json};

use crate::achievement_formats::now_ms;
use crate::store_catalogue;

type Obj = Map<String, Value>;

/// When a game's missing pictures were last asked for.
const ASKED_AT: &str = "picturesAskedAt";
const ASK_AGAIN_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pictures {
    pub hero: Option<String>,
    /// The tall one.
    pub cover: Option<String>,
    /// The wide one.
    pub header: Option<String>,
}

fn parse(answer: &Value) -> HashMap<String, Pictures> {
    let items = answer.pointer("/response/store_items");
    items
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("appid")?.as_u64()?;
            let asset = |key: &str| store_catalogue::picture(item, key);
            let pictures = Pictures {
                hero: asset("library_hero"),
                cover: asset("library_capsule"),
                header: asset("header"),
            };
            Some((id.to_string(), pictures))
        })
        .collect()
}

/// A game's pictures, kept while the app is open. `None` when Steam can't be
/// reached or doesn't have the game. Blocking.
pub fn of(app_id: u64) -> Option<Pictures> {
    static KEPT: LazyLock<Mutex<HashMap<u64, Pictures>>> = LazyLock::new(Mutex::default);
    if let Some(kept) = KEPT.lock().ok()?.get(&app_id) {
        return Some(kept.clone());
    }
    let answer = store_catalogue::ask_pictures(&[app_id]).ok()?;
    let found = parse(&answer).remove(&app_id.to_string())?;
    KEPT.lock().ok()?.insert(app_id, found.clone());
    Some(found)
}

/// Nothing, or an address made from the game's number alone: a guess that is
/// wrong for the newer games.
fn is_guess(url: Option<&Value>, app_id: &str) -> bool {
    let Some(url) = url.and_then(Value::as_str).filter(|url| !url.is_empty()) else {
        return true;
    };
    url.split_once(&format!("/store_item_assets/steam/apps/{app_id}/"))
        .is_some_and(|(_, file)| !file.contains(['/', '?']))
}

const FIELDS: [&str; 3] = ["libraryHeroImageUrl", "coverImageUrl", "libraryImageUrl"];

fn put(record: &mut Obj, app_id: &str, field: &str, url: Option<&String>) -> bool {
    match url {
        Some(url) if is_guess(record.get(field), app_id) => {
            record.insert(field.into(), json!(url));
            true
        }
        _ => false,
    }
}

/// The library's Steam games whose pictures are missing or guessed.
fn wanted(db: &Db, now: i64) -> Vec<(String, u64)> {
    db.entries::<Obj>(keys::GAMES)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, game)| game.get("isDeleted").and_then(Value::as_bool) != Some(true))
        .filter_map(|(_, game)| {
            // Steam's own, and the ones linked to a Steam game
            let own = game.get("shop")?.as_str()? == "steam";
            let id = match own {
                true => game.get("objectId")?.as_str()?.to_string(),
                false => crate::achievement_catalogue::app_id_of(&Value::Object(game))?,
            };
            let key = keys::game("steam", &id);
            let assets: Obj = db.get_in(keys::GAME_SHOP_ASSETS, &key).unwrap_or_default();
            let asked = assets.get(ASKED_AT).and_then(Value::as_i64).unwrap_or(0);
            let wants = !(0..ASK_AGAIN_MS).contains(&(now - asked))
                && FIELDS.iter().any(|field| is_guess(assets.get(*field), &id));
            wants.then(|| id.parse().ok()).flatten().map(|id| (key, id))
        })
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_iter()
        .collect()
}

fn keep(db: &Db, key: &str, app_id: &str, found: &Pictures, now: i64) -> bool {
    let mut assets: Obj = db.get_in(keys::GAME_SHOP_ASSETS, key).unwrap_or_default();
    let mut changed = false;
    for (field, url) in FIELDS
        .iter()
        .zip([&found.hero, &found.cover, &found.header])
    {
        changed |= put(&mut assets, app_id, field, url.as_ref());
    }
    assets.insert(ASKED_AT.into(), json!(now));
    for (field, value) in [("objectId", app_id), ("shop", "steam")] {
        assets.entry(field).or_insert_with(|| json!(value));
    }
    let kept = db
        .put_in(keys::GAME_SHOP_ASSETS, key, &assets)
        .and_then(|()| {
            crate::library_actions::update_game_record(db, key, |game| {
                changed |= put(game, app_id, FIELDS[0], found.hero.as_ref());
            })
        });
    if let Err(error) = kept {
        log::error!("[Pictures] {key}: {error}");
        return false;
    }
    changed
}

/// Gives the library's Steam games their real pictures where they have none
/// or a guess. The user's own and those on this PC stay. True when a game
/// changed. Blocking.
pub fn fill(db: &Db) -> bool {
    let now = now_ms();
    let mut changed = false;
    for games in wanted(db, now).chunks(50) {
        let ids: Vec<u64> = games.iter().map(|(_, id)| *id).collect();
        let answer = match store_catalogue::ask_pictures(&ids) {
            Ok(answer) => answer,
            Err(error) => {
                log::warn!("[Pictures] Steam didn't answer: {error}");
                break;
            }
        };
        let found = parse(&answer);
        if found.is_empty() {
            break;
        }
        for (key, id) in games {
            let id = id.to_string();
            let pictures = found.get(&id).cloned().unwrap_or_default();
            changed |= keep(db, key, &id, &pictures, now);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/7";

    #[test]
    fn reads_steams_addresses() {
        let answer = json!({"response": {"store_items": [
            {"appid": 7, "assets": {
                "asset_url_format": "steam/apps/7/${FILENAME}?t=1",
                "library_hero": "ab/library_hero.jpg", "library_capsule": "cd/library_capsule.jpg"}},
            {"appid": 8},
        ]}});
        let found = parse(&answer);
        assert_eq!(
            found["7"],
            Pictures {
                hero: Some(format!("{BASE}/ab/library_hero.jpg?t=1")),
                cover: Some(format!("{BASE}/cd/library_capsule.jpg?t=1")),
                header: None,
            }
        );
        assert_eq!(found["8"], Pictures::default());
    }

    #[test]
    fn only_guesses_are_replaced() {
        let guess = |url: &str| is_guess(Some(&json!(url)), "7");
        assert!(is_guess(None, "7") && is_guess(Some(&Value::Null), "7") && guess(""));
        assert!(guess(&format!("{BASE}/library_600x900.jpg")));
        assert!(!guess(&format!("{BASE}/header.jpg?t=1")));
        assert!(!guess(&format!("{BASE}/cd/library_capsule.jpg?t=1")));
        assert!(!guess("local:C:\\art\\library_hero.jpg"));
        assert!(!guess("https://example.com/mine.png"));

        let mut record = Obj::new();
        record.insert("coverImageUrl".into(), json!("local:mine.png"));
        let url = "new".to_string();
        assert!(!put(&mut record, "7", "coverImageUrl", Some(&url)));
        assert!(put(&mut record, "7", "libraryImageUrl", Some(&url)));
        assert!(!put(&mut record, "7", "libraryHeroImageUrl", None));
        assert_eq!(record["coverImageUrl"], "local:mine.png");
    }
}
