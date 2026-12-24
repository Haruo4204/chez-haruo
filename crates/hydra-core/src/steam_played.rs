//! The games played on Steam that aren't installed here, and whose hours the
//! library shows. Steam keeps both on this PC, in each account's
//! `localconfig.vdf`: nothing is asked of Steam or of a server.
//!
//! A PC can hold several people's accounts. The one signed in (else the one
//! used last) is taken, unless the user picked another.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use hydra_db::{Db, keys};
use serde_json::{Map, Value, json};

use crate::local_games::{self, LocalGame, SteamPlaytime};
use crate::{library_actions, steam_apps};

type Obj = Map<String, Value>;

/// The account the user picked, in the database's root.
const ACCOUNT_KEY: &str = "steamAccountPicked";
/// The user wants the games that aren't installed too.
const PLAYED_KEY: &str = "steamPlayedGames";
/// The set-up window was answered; `false`: seen, with no hours to set up yet.
const ASKED_KEY: &str = "steamSetupAnswered";
/// Marks a game this module added.
const FROM_HOURS: &str = "fromSteamHours";

static PICKED: Mutex<Option<String>> = Mutex::new(None);
/// When the account's file was last read, and its own date then.
static READ: Mutex<Option<(PathBuf, SystemTime)>> = Mutex::new(None);

/// An account with playtimes on this PC.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: Option<String>,
    /// The games it played.
    pub games: usize,
    pub minutes: u64,
    /// Those that aren't in the library.
    pub missing: usize,
}

/// What the set-up window shows.
#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub steam: bool,
    /// The games in the library that are on this PC.
    pub installed: usize,
    pub accounts: Vec<Account>,
    /// The account whose hours are shown.
    pub current: Option<String>,
    pub wants_played: bool,
}

/// Takes up the user's pick; before anything reads Steam's files.
pub fn load(db: &Db) {
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = db.get(ACCOUNT_KEY);
}

pub(crate) fn picked() -> Option<String> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether the set-up window was answered; none until it was seen.
pub fn answered(db: &Db) -> Option<bool> {
    db.get(ASKED_KEY)
}

pub fn set_answered(db: &Db, answered: bool) {
    if let Err(error) = db.put(ASKED_KEY, &answered) {
        log::error!("[SteamPlayed] Couldn't save the answer: {error}");
    }
}

/// Whether the account has hours in the game, so it is most likely its own.
/// Steam keeps no list of what an account owns where other programs may read
/// it. Reads Steam's file.
pub fn has_hours(app_id: &str) -> bool {
    steam_apps::steam_location().is_some_and(|steam| {
        local_games::steam_playtimes(&steam)
            .get(app_id)
            .is_some_and(|played| played.minutes > 0)
    })
}

/// Where a game that isn't installed is got from: Steam's install for the
/// player's own (`steam://install` fails for any other), else its store page,
/// in the browser when Steam isn't on this PC.
pub fn get_address(app_id: &str, own: bool, steam_here: bool) -> String {
    match (steam_here, own) {
        (true, true) => format!("steam://install/{app_id}"),
        (true, false) => format!("steam://store/{app_id}"),
        (false, _) => web_page(app_id),
    }
}

/// The game's store page on the web.
pub fn web_page(app_id: &str) -> String {
    format!("https://store.steampowered.com/app/{app_id}/")
}

fn wants_played(db: &Db) -> bool {
    db.get::<bool>(PLAYED_KEY) == Some(true)
}

/// The account's own name, as its friends see it.
fn persona(text: &str) -> Option<String> {
    let mut name = None;
    local_games::read_vdf(text, |path, key, value| {
        if matches!(path, [_, friends] if friends.eq_ignore_ascii_case("friends"))
            && key.eq_ignore_ascii_case("PersonaName")
            && !value.trim().is_empty()
        {
            name = Some(value.trim().to_string());
        }
    });
    name
}

struct Read {
    id: String,
    name: Option<String>,
    playtimes: HashMap<String, SteamPlaytime>,
}

fn read_accounts(steam: &Path) -> Vec<Read> {
    let Ok(entries) = std::fs::read_dir(steam.join("userdata")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let file = entry.path().join("config").join("localconfig.vdf");
            let text = std::fs::read(file).ok()?;
            let text = String::from_utf8_lossy(&text);
            let mut playtimes = local_games::read_playtimes(&text);
            playtimes.retain(|_, played| played.minutes > 0);
            Some(Read {
                id: id.to_string(),
                name: persona(&text),
                playtimes,
            })
        })
        .filter(|account| !account.playtimes.is_empty())
        .collect()
}

/// The names of the `ids` that are games. What Steam has no name for here is
/// left out.
fn game_names(steam: &Path, ids: &HashSet<String>) -> HashMap<String, String> {
    if ids.is_empty() {
        return HashMap::new();
    }
    let infos = steam_apps::read_steam_app_info(steam, ids).unwrap_or_else(|error| {
        log::warn!("[SteamPlayed] Steam's app info can't be read: {error}");
        HashMap::new()
    });
    let known = infos.len();
    let names: HashMap<String, String> = infos
        .into_iter()
        .filter(|(_, info)| {
            info.kind
                .as_deref()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("game"))
        })
        .filter_map(|(id, info)| Some((id, info.name.filter(|name| !name.trim().is_empty())?)))
        .collect();
    log::info!(
        "[SteamPlayed] of {} apps, {} are games, {} are tools, demos or tests, {} unknown to Steam here",
        ids.len(),
        names.len(),
        known - names.len(),
        ids.len() - known.min(ids.len())
    );
    names
}

fn library(db: &Db) -> HashMap<String, Obj> {
    db.entries(keys::GAMES)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

/// Blocking.
pub fn overview(db: &Db) -> Overview {
    let library = library(db);
    let installed = library
        .values()
        .filter(|game| game.get("isDeleted").and_then(Value::as_bool) != Some(true))
        .filter(|game| game.get("executablePath").is_some_and(Value::is_string))
        .count();
    let wants_played = wants_played(db);
    let Some(steam) = steam_apps::steam_location() else {
        return Overview {
            installed,
            wants_played,
            ..Default::default()
        };
    };
    let accounts = read_accounts(&steam);
    let missing: HashSet<String> = accounts
        .iter()
        .flat_map(|account| account.playtimes.keys())
        .filter(|id| !library.contains_key(&format!("steam:{id}")))
        .cloned()
        .collect();
    let names = game_names(&steam, &missing);
    let mut accounts: Vec<Account> = accounts
        .into_iter()
        .map(|account| Account {
            games: account.playtimes.len(),
            minutes: account
                .playtimes
                .values()
                .map(|played| played.minutes)
                .sum(),
            missing: account
                .playtimes
                .keys()
                .filter(|id| names.contains_key(*id))
                .count(),
            id: account.id,
            name: account.name,
        })
        .collect();
    accounts.sort_by_key(|account| std::cmp::Reverse(account.minutes));
    Overview {
        steam: true,
        installed,
        current: local_games::steam_account(&steam)
            .filter(|id| accounts.iter().any(|account| account.id == *id)),
        accounts,
        wants_played,
    }
}

/// Uses `account`'s hours from now on, and with `played` adds the games it
/// played that aren't installed. Returns how many were added. Blocking.
pub fn set_up(db: &Db, account: Option<&str>, played: bool) -> usize {
    let Some(steam) = steam_apps::steam_location() else {
        return 0;
    };
    if let Some(account) = account {
        let before = local_games::steam_account(&steam);
        // the one Steam uses anyway stays followed when it changes
        let pick = (local_games::account_in_use(&steam).as_deref() != Some(account))
            .then(|| account.to_string());
        let saved = match &pick {
            Some(pick) => db.put(ACCOUNT_KEY, pick),
            None => db.delete(ACCOUNT_KEY),
        };
        if let Err(error) = saved {
            log::error!("[SteamPlayed] Couldn't save the account: {error}");
        }
        *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = pick;
        if before.as_deref() != Some(account) {
            let playtimes = local_games::steam_playtimes(&steam);
            library_actions::with_write_lock(|| drop_others(db, &playtimes));
        }
    }
    if let Err(error) = db.put(PLAYED_KEY, &played) {
        log::error!("[SteamPlayed] Couldn't save the choice: {error}");
    }
    let added = add_played(db);
    local_games::sync_steam_hours(db);
    added
}

/// Another account's hours leave the library, and the games that were only
/// there for them.
fn drop_others(db: &Db, playtimes: &HashMap<String, SteamPlaytime>) {
    for (key, game) in library(db) {
        let Some(id) = key.strip_prefix("steam:") else {
            continue;
        };
        if game.get("hasActiveSteamImport") != Some(&Value::Bool(true))
            || playtimes.get(id).is_some_and(|played| played.minutes > 0)
        {
            continue;
        }
        let is = |field: &str| game.get(field) == Some(&Value::Bool(true));
        let own_time = game
            .get("playTimeInMilliseconds")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            > 0.0;
        let kept = own_time
            || is("favorite")
            || is("isDeleted")
            || game.get("executablePath").is_some_and(Value::is_string)
            || game
                .get("collectionIds")
                .and_then(Value::as_array)
                .is_some_and(|lists| !lists.is_empty());
        let saved = if is(FROM_HOURS) && !kept {
            db.delete_in(keys::GAMES, &key)
        } else {
            db.update_in(keys::GAMES, &key, |game| {
                game["steamPlayTimeInMilliseconds"] = json!(0);
                game["hasActiveSteamImport"] = json!(false);
                if !own_time {
                    game["lastTimePlayed"] = Value::Null;
                }
            })
            .map(|_| ())
        };
        if let Err(error) = saved {
            log::error!("[SteamPlayed] Couldn't change {key}: {error}");
        }
    }
}

/// Adds the games the account played that aren't in the library, when the
/// user asked for them. A game taken out of the library stays out. Blocking.
pub fn add_played(db: &Db) -> usize {
    if !wants_played(db) {
        return 0;
    }
    let Some(steam) = steam_apps::steam_location() else {
        return 0;
    };
    let playtimes = local_games::steam_playtimes(&steam);
    let known = library(db);
    let missing: HashSet<String> = playtimes
        .iter()
        .filter(|(id, played)| played.minutes > 0 && !known.contains_key(&format!("steam:{id}")))
        .map(|(id, _)| id.clone())
        .collect();
    let names = game_names(&steam, &missing);
    let (total, named) = (missing.len(), names.len());
    let added = library_actions::with_write_lock(|| add(db, Some(&steam), names));
    if total > 0 {
        log::info!("[SteamPlayed] {total} played games aren't here, {named} named, {added} added");
    }
    added
}

fn add(db: &Db, steam: Option<&Path>, names: HashMap<String, String>) -> usize {
    let mut added = 0;
    for (app_id, title) in names {
        let key = format!("steam:{app_id}");
        // it may have come in meanwhile
        if db.get_in::<Obj>(keys::GAMES, &key).is_some() {
            continue;
        }
        let game = LocalGame {
            title,
            executable: PathBuf::new(),
            steam_id: Some(app_id.clone()),
        };
        let saved = local_games::add_steam(db, steam, &game, &app_id).and_then(|()| {
            db.update_in(keys::GAMES, &key, |game| {
                game["executablePath"] = Value::Null;
                game["executablePathUpdatedAt"] = Value::Null;
                game[FROM_HOURS] = json!(true);
            })
        });
        match saved {
            Ok(_) => added += 1,
            Err(error) => log::error!("[SteamPlayed] Couldn't add {app_id}: {error}"),
        }
    }
    added
}

/// Reads the hours again when Steam has written its file since: it does once
/// somebody signs in, or a game closes. Returns whether anything changed.
/// Blocking.
pub fn refresh(db: &Db) -> bool {
    let Some(steam) = steam_apps::steam_location() else {
        return false;
    };
    let Some(account) = local_games::steam_account(&steam) else {
        return false;
    };
    let file = local_games::playtimes_file(&steam, &account);
    let Ok(written) = std::fs::metadata(&file).and_then(|data| data.modified()) else {
        return false;
    };
    let now = Some((file, written));
    {
        let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
        if *read == now {
            return false;
        }
        *read = now;
    }
    let added = add_played(db) > 0;
    local_games::sync_steam_hours(db) || added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_players_own_games_go_to_steams_install() {
        assert_eq!(get_address("620", true, true), "steam://install/620");
        assert_eq!(get_address("620", false, true), "steam://store/620");
        for own in [true, false] {
            assert_eq!(
                get_address("620", own, false),
                "https://store.steampowered.com/app/620/"
            );
        }
    }

    fn db() -> (PathBuf, Db) {
        let path = std::env::temp_dir().join(format!("steam-played-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        let db = Db::open(path.join("db")).unwrap();
        (path, db)
    }

    fn played(ids: &[&str]) -> HashMap<String, SteamPlaytime> {
        ids.iter()
            .map(|id| {
                let time = SteamPlaytime {
                    minutes: 90,
                    last_played: 1_700_000_000,
                };
                (id.to_string(), time)
            })
            .collect()
    }

    fn names(ids: &[&str]) -> HashMap<String, String> {
        ids.iter()
            .map(|id| (id.to_string(), format!("Game {id}")))
            .collect()
    }

    #[test]
    fn played_games_join_with_their_hours_and_no_program() {
        let (path, db) = db();
        assert_eq!(add(&db, None, names(&["10", "20"])), 2);
        local_games::apply_steam_hours(&db, &played(&["10", "20"]));
        let game: Obj = db.get_in(keys::GAMES, "steam:10").unwrap();
        assert_eq!(game["executablePath"], Value::Null);
        assert_eq!(game["steamPlayTimeInMilliseconds"], json!(90 * 60_000));
        assert!(game["lastTimePlayed"].is_string());
        // a second time adds nothing, nor does a game the user took out
        db.update_in(keys::GAMES, "steam:20", |game| {
            game["isDeleted"] = json!(true)
        })
        .unwrap();
        assert_eq!(add(&db, None, names(&["10", "20"])), 0);
        drop(db);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn another_accounts_hours_leave_and_the_users_own_games_stay() {
        let (path, db) = db();
        add(&db, None, names(&["1", "2", "3", "4"]));
        local_games::apply_steam_hours(&db, &played(&["1", "2", "3", "4"]));
        let set = |key: &str, field: &str, value: Value| {
            db.update_in(keys::GAMES, key, |game| game[field] = value.clone())
                .unwrap();
        };
        set("steam:2", "favorite", json!(true));
        set("steam:3", "executablePath", json!(r"C:\g\g.exe"));
        drop_others(&db, &played(&["4"]));
        let left = library(&db);
        assert!(!left.contains_key("steam:1"));
        for key in ["steam:2", "steam:3"] {
            assert_eq!(left[key]["steamPlayTimeInMilliseconds"], json!(0), "{key}");
            assert_eq!(left[key]["lastTimePlayed"], Value::Null, "{key}");
        }
        assert_eq!(
            left["steam:4"]["steamPlayTimeInMilliseconds"],
            json!(90 * 60_000)
        );
        drop(db);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn reads_each_accounts_name_and_hours() {
        let (path, db) = db();
        let write = |id: &str, name: &str, minutes: u32| {
            let folder = path.join("userdata").join(id).join("config");
            std::fs::create_dir_all(&folder).unwrap();
            let text = format!(
                "\"UserLocalConfigStore\"\n{{\n\"friends\"\n{{\n\"PersonaName\"\t\t\"{name}\"\n\"7\"\n{{\n\"name\"\t\t\"x\"\n}}\n}}\n\"Software\"\n{{\n\"Valve\"\n{{\n\"Steam\"\n{{\n\"apps\"\n{{\n\"10\"\n{{\n\"Playtime\"\t\t\"{minutes}\"\n}}\n}}\n}}\n}}\n}}\n}}\n"
            );
            std::fs::write(folder.join("localconfig.vdf"), text).unwrap();
        };
        write("1", "Ann", 60);
        write("2", "Never played", 0);
        let found = read_accounts(&path);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name.as_deref(), Some("Ann"));
        assert_eq!(found[0].playtimes["10"].minutes, 60);
        drop(db);
        let _ = std::fs::remove_dir_all(path);
    }
}
