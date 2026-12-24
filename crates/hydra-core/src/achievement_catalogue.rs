//! Steam's public list of a game's achievements, kept in the database so it
//! is there offline, and which Steam game a game in the library is. Only the
//! game's number is sent; no account and no key.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hydra_db::{Db, keys};
use regex::Regex;
use serde_json::{Value, json};

use crate::achievement_formats::now_ms;

const LIST_URL: &str = "https://api.steampowered.com/IPlayerService/GetGameAchievements/v1/";
const TIMEOUT: Duration = Duration::from_secs(10);
const KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// How long Steam is left alone after it didn't answer.
const PAUSE: Duration = Duration::from_secs(120);

/// The game record's field: the Steam game's number, or [`OFF`]. An empty
/// text: looked for and not found.
pub const APP_ID: &str = "achievementAppId";
/// The user doesn't want achievements for the game.
pub const OFF: &str = "off";

fn is_number(id: &str) -> bool {
    !id.is_empty() && id.len() <= 10 && id.bytes().all(|b| b.is_ascii_digit())
}

/// The Steam game whose achievements a stored game has.
pub fn app_id_of(game: &Value) -> Option<String> {
    let text = |key: &str| game.get(key).and_then(Value::as_str).unwrap_or_default();
    let chosen = text(APP_ID);
    if chosen == OFF {
        return None;
    }
    if is_number(chosen) {
        return Some(chosen.to_string());
    }
    (text("shop") == "steam" && is_number(text("objectId"))).then(|| text("objectId").to_string())
}

pub fn app_id(db: &Db, shop: &str, object_id: &str) -> Option<String> {
    app_id_of(&db.get_in(keys::GAMES, &keys::game(shop, object_id))?)
}

/// Steam's answer in the shape of the app's definitions. `None` when it isn't
/// an answer about a game.
pub fn parse(app_id: &str, answer: &Value) -> Option<Vec<Value>> {
    let list = answer.get("response")?.as_object()?.get("achievements");
    let text = |a: &Value, key: &str| {
        a.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(
        list.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|a| a.get("archived").and_then(Value::as_bool) != Some(true))
            .filter(|a| !text(a, "internal_name").is_empty())
            .map(|a| {
                let percent = a.get("player_percent_unlocked").and_then(|p| {
                    p.as_f64()
                        .or_else(|| p.as_str().and_then(|p| p.parse().ok()))
                });
                let icon =
                    |key: &str| crate::steam_sync::achievement_icon_url(app_id, &text(a, key));
                json!({
                    "name": text(a, "internal_name"),
                    "displayName": text(a, "localized_name"),
                    "description": text(a, "localized_desc"),
                    "icon": icon("icon"),
                    "icongray": icon("icon_gray"),
                    "hidden": a.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                    "globalUnlockPercentage": percent,
                    "points": crate::achievement_rewards::points(percent),
                })
            })
            .collect(),
    )
}

fn fetch(app_id: &str) -> Result<Vec<Value>, String> {
    let answer: Value = reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .and_then(|client| {
            client
                .get(format!("{LIST_URL}?appid={app_id}&language=english"))
                .send()
        })
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(|error| error.to_string())?;
    parse(app_id, &answer).ok_or_else(|| "not a list of achievements".to_string())
}

/// The game's achievements: the kept list, asked for again after a week.
/// `None` when there is none and Steam can't be reached. Blocking.
pub fn definitions(db: &Db, app_id: &str) -> Option<Vec<Value>> {
    static FAILED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let kept: Option<Value> = db.get_in(keys::ACHIEVEMENT_LISTS, app_id);
    let list = kept
        .as_ref()
        .and_then(|k| k.get("achievements")?.as_array().cloned());
    let age = kept
        .as_ref()
        .and_then(|k| k.get("fetchedAt")?.as_i64())
        .map(|at| now_ms() - at);
    if list.is_some() && age.is_some_and(|age| (0..KEPT_MS).contains(&age)) {
        return list;
    }
    let failed = FAILED.get_or_init(Mutex::default);
    let paused = |map: &HashMap<String, Instant>| {
        map.get(app_id)
            .is_some_and(|at: &Instant| at.elapsed() < PAUSE)
    };
    if failed.lock().is_ok_and(|map| paused(&map)) {
        return list;
    }
    match fetch(app_id) {
        // a list that was there doesn't become empty by a bad answer
        Ok(fresh) if fresh.is_empty() && list.as_ref().is_some_and(|l| !l.is_empty()) => list,
        Ok(fresh) => {
            let record = json!({ "fetchedAt": now_ms(), "achievements": fresh });
            if let Err(error) = db.put_in(keys::ACHIEVEMENT_LISTS, app_id, &record) {
                log::error!(target: "achievements", "Failed to keep the list of {app_id}: {error}");
            }
            Some(fresh)
        }
        Err(error) => {
            log::warn!(target: "achievements", "Steam's list for {app_id}: {error}");
            if let Ok(mut map) = failed.lock() {
                map.insert(app_id.to_string(), Instant::now());
            }
            list
        }
    }
}

/// A title for comparing: letters and digits only.
fn title_key(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// A title as a store has it: a download's also says its version, its extras
/// and who made it.
pub fn plain_title(title: &str) -> String {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[\s,:_–-]+(?:v\.?\s?[0-9]|build\s?[0-9]|\+).*$").expect("a valid pattern")
    });
    let end = title
        .char_indices()
        .find(|(at, c)| *at > 0 && matches!(c, '[' | '(' | '|'))
        .map_or(title.len(), |(at, _)| at);
    VERSION
        .replace(&title[..end], "")
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | ',' | ':'))
        .to_string()
}

/// The one game of `found` (its number and title) with exactly this title.
/// Two of them are no answer.
pub fn exact_match<'a>(
    title: &str,
    found: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<&'a str> {
    let wanted = title_key(title);
    if wanted.is_empty() {
        return None;
    }
    let mut same = found
        .into_iter()
        .filter(|(_, name)| title_key(name) == wanted)
        .map(|(id, _)| id);
    let first = same.next()?;
    same.all(|id| id == first).then_some(first)
}

/// The number in the `steam_appid.txt` some games come with.
pub fn app_id_beside(executable: &std::path::Path) -> Option<String> {
    crate::achievement_game_files::resolve_locations(executable)
        .bases
        .iter()
        .chain(executable.parent().map(std::path::Path::to_path_buf).iter())
        .find_map(|folder| {
            let file = folder.join("steam_appid.txt");
            if std::fs::metadata(&file).ok()?.len() > 64 {
                return None;
            }
            let text = std::fs::read_to_string(file).ok()?;
            let id = text.trim_start_matches('\u{feff}').trim();
            // 480 is Valve's example game, left in by many
            (is_number(id) && id != "480").then(|| id.to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_steams_answer() {
        let answer = json!({"response": {"achievements": [
            {"internal_name": "BAL_01", "localized_name": "Ante Up!", "localized_desc": "Reach Ante 4",
             "icon": "8c.jpg", "icon_gray": "ad.jpg", "hidden": false,
             "player_percent_unlocked": "89.7", "archived": false},
            {"internal_name": "OLD", "archived": true},
            {"internal_name": "RARE", "localized_name": "Rare", "hidden": true,
             "player_percent_unlocked": "0.4"},
        ]}});
        let list = parse("2379780", &answer).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["name"], "BAL_01");
        assert_eq!(list[0]["points"], 10);
        assert!(
            list[0]["icon"]
                .as_str()
                .unwrap()
                .ends_with("/apps/2379780/8c.jpg")
        );
        assert_eq!(list[1]["globalUnlockPercentage"], 0.4);
        assert_eq!(list[1]["points"], 80);
        // a game without any, and something else
        assert_eq!(parse("1", &json!({"response": {}})), Some(Vec::new()));
        assert_eq!(parse("1", &json!([])), None);
    }

    #[test]
    fn matches_only_the_same_title() {
        let found = [
            ("1", "Dead Cells: Fatal Falls"),
            ("2", "Dead Cells™"),
            ("3", "Dead Cell"),
        ];
        assert_eq!(exact_match("dead cells", found), Some("2"));
        assert_eq!(exact_match("Dead", found), None);
        assert_eq!(exact_match("", found), None);
        // two games with one title: the user has to say
        assert_eq!(exact_match("Prey", [("4", "PREY"), ("5", "Prey")]), None);
    }

    #[test]
    fn a_downloads_title() {
        for (long, title) in [
            ("Dead Cells v35.9 + 5 DLCs [Repack]", "Dead Cells"),
            ("Hades (v1.38290, MULTi12)", "Hades"),
            ("Left 4 Dead 2", "Left 4 Dead 2"),
            ("Terraria - Build 1449", "Terraria"),
            ("Half-Life 2", "Half-Life 2"),
            ("Vampire Survivors", "Vampire Survivors"),
        ] {
            assert_eq!(plain_title(long), title);
        }
    }

    #[test]
    fn a_games_number() {
        let id = |game: Value| app_id_of(&game);
        assert_eq!(
            id(json!({"shop": "steam", "objectId": "220"})).as_deref(),
            Some("220")
        );
        assert_eq!(id(json!({"shop": "custom", "objectId": "abc"})), None);
        assert_eq!(
            id(json!({"shop": "custom", "objectId": "abc", "achievementAppId": "70"})).as_deref(),
            Some("70")
        );
        assert_eq!(
            id(json!({"shop": "steam", "objectId": "220", "achievementAppId": "off"})),
            None
        );
    }
}
