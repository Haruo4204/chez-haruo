//! Which games' achievements the app follows: the Steam client's own, by what
//! the client keeps on this PC, and the ones that didn't come from a store,
//! each matched to its game on Steam. Reads only; nothing in a game's folder
//! or in Steam's is changed.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use gpui::App;
use hydra_core::achievement_catalogue::{self as catalogue, APP_ID, OFF};
use hydra_core::config::ONLINE_SERVICES;
use hydra_core::library_actions::update_game_record;
use hydra_db::{Db, keys};
use serde_json::{Map, Value, json};

use crate::{app, data, ui_thread};

/// The matched game's name there, to show.
const TITLE: &str = "achievementTitle";
/// When the game was last looked for, and by which title.
const TRIED_AT: &str = "achievementTriedAt";
const TRIED_AS: &str = "achievementTriedAs";
const TRY_AGAIN_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Between two searches.
const PAUSE: Duration = Duration::from_millis(400);

static FOLLOWED: RwLock<Option<Followed>> = RwLock::new(None);
/// The newest reading asked for; an older one stops.
static ASKED: AtomicU64 = AtomicU64::new(0);
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone, Default)]
struct Followed {
    /// The Steam client's own games.
    steams: HashSet<String>,
    /// The ones that didn't come from a store.
    others: HashSet<String>,
}

/// The game is the Steam client's own (any thread).
pub fn is_steams(shop: &str, object_id: &str) -> bool {
    let key = keys::game(shop, object_id);
    FOLLOWED
        .read()
        .is_ok_and(|f| f.as_ref().is_some_and(|f| f.steams.contains(&key)))
}

/// The game's achievements are followed (any thread). No until the library
/// was read.
pub fn follows(shop: &str, object_id: &str) -> bool {
    let key = keys::game(shop, object_id);
    FOLLOWED.read().is_ok_and(|f| {
        f.as_ref()
            .is_some_and(|f| f.steams.contains(&key) || f.others.contains(&key))
    })
}

fn text<'a>(game: &'a Map<String, Value>, key: &str) -> &'a str {
    game.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// What the game's options say.
pub enum Match {
    Off,
    None,
    /// The Steam game's name, or its number.
    Game(String),
}

pub fn matched(game: &Map<String, Value>) -> Match {
    if text(game, APP_ID) == OFF {
        return Match::Off;
    }
    match catalogue::app_id_of(&Value::Object(game.clone())) {
        None => Match::None,
        Some(id) => {
            let title = text(game, TITLE);
            let own = text(game, "shop") == "steam" && text(game, "objectId") == id;
            Match::Game(if own {
                text(game, "title").to_string()
            } else if title.is_empty() {
                id
            } else {
                title.to_string()
            })
        }
    }
}

/// Reads again which games to follow, after the library changed (UI thread).
/// and gives them their Steam game's page and pictures.
pub fn refresh(cx: &App) {
    if ONLINE_SERVICES {
        return;
    }
    let playing = super::games::entity(cx).is_some_and(|games| !games.read(cx).running.is_empty());
    let groups = app::library();
    let mut seen: Vec<String> = groups
        .iter()
        .flat_map(|g| &g.members)
        .map(|m| {
            format!(
                "{}|{}|{}|{}",
                m.identity_key(),
                m.executable_path().unwrap_or_default(),
                m.str("title").unwrap_or_default(),
                m.str(APP_ID).unwrap_or("-"),
            )
        })
        .collect();
    seen.sort();
    if let Ok(mut last) = SEEN.lock() {
        let first = ASKED.load(Ordering::SeqCst) == 0;
        if *last == seen && !first {
            return;
        }
        *last = seen;
    }
    let asked = ASKED.fetch_add(1, Ordering::SeqCst) + 1;
    let groups: Vec<_> = groups.iter().cloned().collect();
    let stores = crate::pages::storage::installed_stores();
    let db = app::db();
    ui_thread::spawn(
        "achievement-games",
        move || {
            let stores = stores();
            let mut followed = Followed::default();
            let mut added = HashSet::new();
            for group in &groups {
                for (at, member) in group.members.iter().enumerate() {
                    // each copy by itself: Steam's record and one from this PC
                    // can share a card
                    let mut alone = group.clone();
                    if group.members.iter().any(|m| m.shop() == "custom") {
                        alone.members = vec![group.members[at].clone()];
                        alone.operational = 0;
                    }
                    let store = data::origin(&alone, &stores) == data::Origin::Store;
                    if member.shop() == "custom" {
                        added.insert(member.identity_key());
                    }
                    if !store {
                        followed.others.insert(member.identity_key());
                    } else if member.str("shop") == Some("steam") {
                        followed.steams.insert(member.identity_key());
                    }
                }
            }
            let current = || ASKED.load(Ordering::SeqCst) == asked;
            if !current() {
                return;
            }
            if let Ok(mut now) = FOLLOWED.write() {
                *now = Some(followed.clone());
            }
            let matched = match_games(&db, &added, &current);
            let joined = !playing && hydra_core::store_links::join_copies(&db);
            let pictures = hydra_core::store_pictures::fill(&db);
            if matched || joined || pictures {
                ui_thread::invoke(crate::shell::reload_library);
            }
            if current() {
                super::achievements::games_changed();
            }
        },
        |(), _| {},
    );
}

/// Looks for the games that have no match yet (blocking). True when one was
/// found.
fn match_games(db: &Db, games: &HashSet<String>, current: &dyn Fn() -> bool) -> bool {
    let mut matched = false;
    for key in games {
        if !current() {
            return matched;
        }
        let Some(game) = db.get_in::<Map<String, Value>>(keys::GAMES, key) else {
            continue;
        };
        if !wants_match(&game, app::now_ms()) {
            continue;
        }
        let title = catalogue::plain_title(text(&game, "title"));
        let beside = catalogue::app_id_beside(Path::new(text(&game, "executablePath")));
        let found = crate::search::fetch_steam(&title, "english");
        if found.is_err() && beside.is_none() {
            // Steam can't be reached: the next start tries again
            log::info!(target: "achievements", "no match now: Steam didn't answer");
            return matched;
        }
        let found = found.unwrap_or_default();
        let id = beside.or_else(|| {
            let titles = found
                .iter()
                .map(|s| (s.object_id.as_str(), s.title.as_str()));
            catalogue::exact_match(&title, titles).map(str::to_string)
        });
        let name = id
            .as_ref()
            .and_then(|id| found.iter().find(|s| s.object_id == *id))
            .map(|s| s.title.clone())
            .unwrap_or_default();
        matched |= id.is_some();
        let written = update_game_record(db, key, |game| {
            // chosen by the user in the meantime
            if text(game, APP_ID).is_empty() {
                game.insert(APP_ID.into(), json!(id.unwrap_or_default()));
                game.insert(TITLE.into(), json!(name));
                game.insert(TRIED_AT.into(), json!(app::now_ms()));
                let title = text(game, "title").to_string();
                game.insert(TRIED_AS.into(), json!(title));
            }
        });
        if let Err(error) = written {
            log::error!(target: "achievements", "Failed to keep a match: {error}");
        }
        std::thread::sleep(PAUSE);
    }
    matched
}

/// A game added by hand that is on this PC, not looked for lately.
fn wants_match(game: &Map<String, Value>, now: i64) -> bool {
    text(game, "shop") == "custom"
        && text(game, APP_ID).is_empty()
        && !text(game, "executablePath").is_empty()
        && !text(game, "title").trim().is_empty()
        && (text(game, TRIED_AS) != text(game, "title")
            || game
                .get(TRIED_AT)
                .and_then(Value::as_i64)
                .is_none_or(|at| !(0..TRY_AGAIN_MS).contains(&(now - at))))
}

/// The user's choice for a game: a Steam game, or `None` to turn its
/// achievements off. What was unlocked before stays kept.
pub fn choose(key: &str, choice: Option<(&str, &str)>) -> Result<(), String> {
    write_choice(key, choice.map_or((OFF, ""), |c| c))
}

/// Turned on again: its own number, or looked for anew.
pub fn turn_on(key: &str) -> Result<(), String> {
    write_choice(key, ("", ""))
}

fn write_choice(key: &str, (id, title): (&str, &str)) -> Result<(), String> {
    update_game_record(&app::db(), key, |game| {
        if id.is_empty() {
            game.remove(APP_ID);
        } else {
            game.insert(APP_ID.into(), json!(id));
        }
        game.insert(TITLE.into(), json!(title));
        game.remove(TRIED_AS);
        // the other game's counts
        for count in ["achievementCount", "unlockedAchievementCount"] {
            game.remove(count);
        }
    })
    .map_err(|error| error.to_string())?;
    if let Some((shop, object_id)) = key.split_once(':') {
        hydra_core::achievement_store::memory().delete(shop, object_id);
    }
    super::achievements::clear_unlocked_cache();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(more: Value) -> Map<String, Value> {
        let mut game = json!({
            "shop": "custom", "objectId": "a", "title": "Hades",
            "executablePath": "C:\\Games\\Hades\\Hades.exe",
        });
        for (key, value) in more.as_object().unwrap() {
            game[key] = value.clone();
        }
        game.as_object().unwrap().clone()
    }

    #[test]
    fn looks_for_a_game_once_in_a_while() {
        let now = 100 * TRY_AGAIN_MS;
        assert!(wants_match(&game(json!({})), now));
        assert!(!wants_match(
            &game(json!({"achievementAppId": "1145360"})),
            now
        ));
        assert!(!wants_match(&game(json!({"achievementAppId": "off"})), now));
        assert!(!wants_match(&game(json!({"shop": "steam"})), now));
        assert!(!wants_match(&game(json!({"executablePath": null})), now));
        let tried = |ago: i64, name: &str| {
            game(
                json!({"achievementAppId": "", "achievementTriedAt": now - ago,
                        "achievementTriedAs": name}),
            )
        };
        assert!(!wants_match(&tried(1000, "Hades"), now));
        assert!(wants_match(&tried(TRY_AGAIN_MS, "Hades"), now));
        // another title
        assert!(wants_match(&tried(1000, "Hadse"), now));
    }

    #[test]
    fn says_what_a_game_is_matched_to() {
        let name = |more: Value| match matched(&game(more)) {
            Match::Off => "off".to_string(),
            Match::None => "none".to_string(),
            Match::Game(name) => name,
        };
        assert_eq!(name(json!({})), "none");
        assert_eq!(name(json!({"achievementAppId": "off"})), "off");
        assert_eq!(name(json!({"achievementAppId": "12"})), "12");
        assert_eq!(
            name(json!({"achievementAppId": "12", "achievementTitle": "Hades II"})),
            "Hades II"
        );
        assert_eq!(name(json!({"shop": "steam", "objectId": "9"})), "Hades");
    }
}
