//! The startup scan: every game installed on this PC, found offline from what
//! the launchers record (Steam, Epic, GOG, Ubisoft, EA, Battle.net, Rockstar,
//! Xbox) and from a `Games` folder on any fixed drive. It only reads files and
//! the registry; it never opens or changes a game.
//!
//! A game is added once. Removing it from the library keeps it removed: its
//! id stays in [`SEEN_KEY`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use hydra_db::{Db, keys};
use serde_json::{Map, Value, json};

use crate::{executables, library_actions, scan, steam_apps};

type Obj = Map<String, Value>;

/// The ids the scan has already added, in the database's root.
const SEEN_KEY: &str = "localGamesSeen";
const MAX_DEPTH: usize = 6;
const MAX_ENTRIES: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalGame {
    pub title: String,
    pub executable: PathBuf,
    /// Steam's app id; other stores' games are kept as custom games.
    pub steam_id: Option<String>,
}

impl LocalGame {
    fn id(&self) -> String {
        match &self.steam_id {
            Some(id) => format!("steam:{id}"),
            None => format!("path:{}", path_key(&self.executable.to_string_lossy())),
        }
    }
}

fn path_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// Letters and digits only, lower case: for comparing names.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A program that comes with a game but isn't the game.
fn is_helper(stem: &str) -> bool {
    const PARTS: [&str; 16] = [
        "unins",
        "crash",
        "setup",
        "install",
        "helper",
        "config",
        "settings",
        "updat",
        "patch",
        "report",
        "server",
        "editor",
        "benchmark",
        "redist",
        "webview",
        "cefprocess",
    ];
    let stem = plain(stem);
    PARTS.iter().any(|part| stem.contains(part))
}

/// The program of a game unpacked into `folder`. `None` when the folder holds
/// an installer: the game isn't there yet.
pub fn ready_program(folder: &Path, title: &str) -> Option<PathBuf> {
    let has_installer = std::fs::read_dir(folder).ok()?.flatten().any(|entry| {
        let path = entry.path();
        let stem = plain(&path.file_stem().unwrap_or_default().to_string_lossy());
        let ext = path.extension().unwrap_or_default().to_ascii_lowercase();
        (ext == "msi" || ext == "exe") && (stem.contains("setup") || stem.contains("install"))
    });
    if has_installer {
        return None;
    }
    main_executable(folder, title)
}

/// The program in `folder` when the folder or the program is named after the
/// game.
pub fn named_program(folder: &Path, title: &str) -> Option<PathBuf> {
    let wanted = plain(title);
    if wanted.is_empty() {
        return None;
    }
    let program = main_executable(folder, title)?;
    let same = |name: Option<&std::ffi::OsStr>| {
        name.is_some_and(|name| plain(&name.to_string_lossy()) == wanted)
    };
    (same(folder.file_name()) || same(program.file_stem())).then_some(program)
}

/// The most likely game program in `folder`: named after the game first, then
/// the largest, then the nearest to the top.
pub fn main_executable(folder: &Path, title: &str) -> Option<PathBuf> {
    let title = plain(title);
    let mut best: Option<((bool, u64, usize), PathBuf)> = None;
    let mut pending = vec![(folder.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((directory, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_ENTRIES {
                return best.map(|(_, path)| path);
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let name = entry.file_name();
                if depth < MAX_DEPTH
                    && !executables::is_redistributable_directory(&name.to_string_lossy())
                {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            let is_exe = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
            if !kind.is_file() || !is_exe {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let relative = path.strip_prefix(folder).unwrap_or(&path);
            if is_helper(&stem) || executables::is_redistributable_path(&relative.to_string_lossy())
            {
                continue;
            }
            let name = plain(&stem);
            let named = !title.is_empty()
                && (name == title || (name.len() >= 4 && title.starts_with(&name)));
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            let rank = (named, size, MAX_DEPTH - depth);
            if best.as_ref().is_none_or(|(current, _)| rank > *current) {
                best = Some((rank, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

fn folder_name(folder: &Path) -> Option<String> {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
}

/// A game in `folder`: the given program when it exists, else the likeliest.
fn from_folder(
    folder: &Path,
    title: Option<String>,
    program: Option<PathBuf>,
) -> Option<LocalGame> {
    let title = title
        .map(|title| title.trim().to_string())
        .filter(|title| !title.is_empty())
        .or_else(|| folder_name(folder))?;
    let executable = program
        .filter(|path| path.is_file())
        .or_else(|| main_executable(folder, &title))?;
    Some(LocalGame {
        title,
        executable,
        steam_id: None,
    })
}

fn steam_games(steam: &Path) -> Vec<LocalGame> {
    let apps = steam_apps::installed_apps(&steam_apps::library_folders(steam));
    let ids: HashSet<String> = apps.iter().map(|app| app.app_id.clone()).collect();
    let infos = steam_apps::read_steam_app_info(steam, &ids).unwrap_or_else(|error| {
        log::warn!("[LocalGames] Steam's app info can't be read: {error}");
        HashMap::new()
    });
    apps.into_iter()
        .filter_map(|app| {
            let info = infos.get(&app.app_id);
            // tools, soundtracks and redistributables aren't games
            if info
                .and_then(|info| info.kind.as_deref())
                .is_some_and(|kind| {
                    !["game", "demo", "beta"]
                        .iter()
                        .any(|game| kind.eq_ignore_ascii_case(game))
                })
            {
                return None;
            }
            let title = app
                .name
                .clone()
                .or_else(|| info.and_then(|info| info.name.clone()))
                .or_else(|| folder_name(&app.install_directory))?;
            let executable = info
                .and_then(|info| steam_apps::resolve_executable(info, &app.install_directory))
                .or_else(|| main_executable(&app.install_directory, &title))?;
            Some(LocalGame {
                title,
                executable,
                steam_id: Some(app.app_id),
            })
        })
        .collect()
}

/// One of Epic's `.item` manifests.
fn epic_game(manifest: &Value) -> Option<LocalGame> {
    let text = |key: &str| {
        manifest
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    let flag = |key: &str| manifest.get(key).and_then(Value::as_bool);
    let is_game = manifest
        .get("AppCategories")
        .and_then(Value::as_array)
        .is_none_or(|all| all.iter().any(|category| category == "games"));
    if !is_game
        || flag("bIsIncompleteInstall") == Some(true)
        || flag("bIsApplication") == Some(false)
    {
        return None;
    }
    let folder = PathBuf::from(text("InstallLocation")?);
    let program = text("LaunchExecutable").map(|program| folder.join(program));
    from_folder(&folder, text("DisplayName").map(str::to_string), program)
}

fn epic_games() -> Vec<LocalGame> {
    let Some(data) = std::env::var_os("ProgramData") else {
        return Vec::new();
    };
    let folder = PathBuf::from(data).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "item"))
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .filter_map(|manifest| epic_game(&manifest))
        .collect()
}

fn riot_games() -> Vec<LocalGame> {
    crate::riot::games()
        .into_iter()
        .map(|game| LocalGame {
            title: game.title,
            executable: game.program,
            steam_id: None,
        })
        .collect()
}

/// Whether a folder of `Games` holds a store's games, or one of the `known`:
/// it isn't a game of its own.
fn holds_games(folder: &Path, known: &[LocalGame]) -> bool {
    let start = format!("{}\\", path_key(&folder.to_string_lossy()));
    folder.join("steamapps").is_dir()
        || known
            .iter()
            .any(|game| path_key(&game.executable.to_string_lossy()).starts_with(&start))
}

/// The games in a drive's `Games` and `XboxGames` folders, apart from the
/// `known` ones.
fn drive_games(drive: &Path, known: &[LocalGame]) -> Vec<LocalGame> {
    let folders = |name: &str| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(drive.join(name)) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect()
    };
    let mut games = Vec::new();
    for folder in folders("Games") {
        if holds_games(&folder, known) {
            continue;
        }
        games.extend(from_folder(&folder, None, None));
    }
    // Xbox games start through their launch helper; a folder without one holds
    // saves or an add-on
    for folder in folders("XboxGames") {
        let program = folder.join("Content").join("gamelaunchhelper.exe");
        if program.is_file() {
            games.extend(from_folder(&folder, None, Some(program)));
        }
    }
    games
}

#[cfg(windows)]
mod windows_stores {
    use std::path::PathBuf;

    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};

    use super::{LocalGame, from_folder};

    /// The subkeys of `path` under HKLM, from the 32-bit and 64-bit views.
    fn subkeys(path: &str) -> Vec<RegKey> {
        let root = RegKey::predef(HKEY_LOCAL_MACHINE);
        let mut found = Vec::new();
        for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            let Ok(key) = root.open_subkey_with_flags(path, KEY_READ | view) else {
                continue;
            };
            for name in key.enum_keys().flatten() {
                found.extend(key.open_subkey_with_flags(name, KEY_READ | view).ok());
            }
        }
        found
    }

    fn text(key: &RegKey, name: &str) -> Option<String> {
        key.get_value::<String, _>(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn game(key: &RegKey, folder: &str, title: &str, program: Option<&str>) -> Option<LocalGame> {
        let folder = text(key, folder)?;
        let folder = PathBuf::from(folder.trim_matches('"'));
        if !folder.is_absolute() || folder.parent().is_none() || !folder.is_dir() {
            return None;
        }
        let program = program
            .and_then(|name| text(key, name))
            .map(|program| folder.join(program));
        from_folder(&folder, text(key, title), program)
    }

    /// Battle.net and Rockstar list their games among Windows' installed apps.
    fn is_store_uninstaller(command: &str) -> bool {
        let command = command.to_lowercase();
        (command.contains("battle.net") && command.contains("--uid="))
            || (command.contains(r"rockstar games\launcher\uninstall.exe")
                && command.contains("-uninstall=")
                && !command.contains("-uninstall=launcher")
                && !command.contains("-uninstall=socialclub"))
    }

    pub(super) fn games() -> Vec<LocalGame> {
        let mut found = Vec::new();
        for key in subkeys(r"SOFTWARE\GOG.com\Games") {
            found.extend(game(&key, "path", "gameName", Some("exe")));
        }
        for key in subkeys(r"SOFTWARE\Ubisoft\Launcher\Installs") {
            found.extend(game(&key, "InstallDir", "DisplayName", None));
        }
        for key in subkeys(r"SOFTWARE\EA Games") {
            found.extend(game(&key, "Install Dir", "DisplayName", None));
        }
        for key in subkeys(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall") {
            if text(&key, "UninstallString").is_some_and(|c| is_store_uninstaller(&c)) {
                found.extend(game(&key, "InstallLocation", "DisplayName", None));
            }
        }
        found
    }

    /// The fixed drives (not network, USB or disc drives, which can be slow or
    /// gone).
    pub(super) fn fixed_drives() -> Vec<PathBuf> {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_FIXED: u32 = 3;
        ('A'..='Z')
            .map(|letter| format!("{letter}:\\"))
            .filter(|drive| {
                let wide: Vec<u16> = drive.encode_utf16().chain(Some(0)).collect();
                // SAFETY: `wide` is NUL-terminated and outlives the call.
                unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED }
            })
            .map(PathBuf::from)
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::is_store_uninstaller;

        #[test]
        fn store_launchers_are_not_games() {
            let rockstar =
                r#""C:\Program Files\Rockstar Games\Launcher\uninstall.exe" -uninstall="#;
            assert!(!is_store_uninstaller(&format!("{rockstar}launcher")));
            assert!(is_store_uninstaller(&format!("{rockstar}rdr2")));
            assert!(!is_store_uninstaller(r"C:\Program Files\App\uninstall.exe"));
        }
    }
}

/// The key and value (none for a section's name) of a line of Steam's text
/// format.
fn vdf_line(line: &str) -> Option<(&str, Option<&str>)> {
    let mut parts = line.trim().split('"');
    parts.next()?;
    let key = parts.next()?;
    parts.next()?;
    Some((key, parts.next()))
}

/// Calls `visit(section path, key, value)` for every value of a text VDF.
pub(crate) fn read_vdf(text: &str, mut visit: impl FnMut(&[&str], &str, &str)) {
    let mut path: Vec<&str> = Vec::new();
    let mut section = "";
    for line in text.lines() {
        match line.trim() {
            "{" => path.push(section),
            "}" => {
                path.pop();
            }
            line => match vdf_line(line) {
                Some((key, Some(value))) => visit(&path, key, value),
                Some((key, None)) => section = key,
                None => {}
            },
        }
    }
}

/// An app's minutes played and when it was last played (Unix seconds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SteamPlaytime {
    pub(crate) minutes: u64,
    pub(crate) last_played: i64,
}

/// The playtimes in an account's `localconfig.vdf`.
pub(crate) fn read_playtimes(text: &str) -> HashMap<String, SteamPlaytime> {
    let mut found: HashMap<String, SteamPlaytime> = HashMap::new();
    read_vdf(text, |path, key, value| {
        let [.., steam, apps, app_id] = path else {
            return;
        };
        if !steam.eq_ignore_ascii_case("steam") || !apps.eq_ignore_ascii_case("apps") {
            return;
        }
        if key.eq_ignore_ascii_case("playtime") {
            found.entry(app_id.to_string()).or_default().minutes = value.parse().unwrap_or(0);
        } else if key.eq_ignore_ascii_case("lastplayed") {
            found.entry(app_id.to_string()).or_default().last_played = value.parse().unwrap_or(0);
        }
    });
    found
}

/// The account signed in to Steam now; none while Steam isn't running.
#[cfg(windows)]
fn signed_in_account() -> Option<String> {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam\ActiveProcess")
        .and_then(|key| key.get_value::<u32, _>("ActiveUser"))
        .ok()
        .filter(|id| *id != 0)
        .map(|id| id.to_string())
}

#[cfg(not(windows))]
fn signed_in_account() -> Option<String> {
    None
}

/// The `userdata` folder name of the account the library follows: the one the
/// user picked, else the one Steam used last.
pub fn steam_account(steam: &Path) -> Option<String> {
    crate::steam_played::picked()
        .filter(|id| playtimes_file(steam, id).is_file())
        .or_else(|| account_in_use(steam))
}

/// The account Steam used last: a PC can hold several people's.
/// `config/loginusers.vdf` would say it, but antivirus programs stop a program
/// that reads it, taking it for a password thief.
pub(crate) fn account_in_use(steam: &Path) -> Option<String> {
    account_of(steam, signed_in_account())
}

/// Where Steam keeps an account's hours.
pub(crate) fn playtimes_file(steam: &Path, account: &str) -> PathBuf {
    steam
        .join("userdata")
        .join(account)
        .join("config")
        .join("localconfig.vdf")
}

fn account_of(steam: &Path, signed_in: Option<String>) -> Option<String> {
    let accounts = steam.join("userdata");
    if let Some(id) = signed_in.filter(|id| accounts.join(id).is_dir()) {
        return Some(id);
    }
    std::fs::read_dir(&accounts)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let settings = entry.path().join("config").join("localconfig.vdf");
            // Steam writes it while the account is in use
            let used = std::fs::metadata(settings).ok()?.modified().ok()?;
            Some((used, id))
        })
        .max()
        .map(|(_, id)| id.to_string())
}

/// Steam's playtimes of the account the library follows.
pub(crate) fn steam_playtimes(steam: &Path) -> HashMap<String, SteamPlaytime> {
    let read = || {
        let text = std::fs::read(playtimes_file(steam, &steam_account(steam)?)).ok()?;
        Some(read_playtimes(&String::from_utf8_lossy(&text)))
    };
    read().unwrap_or_default()
}

/// Whether Steam's hours of the signed-in account can be read here.
pub fn reads_steam_hours() -> bool {
    steam_apps::steam_location().is_some_and(|steam| !steam_playtimes(&steam).is_empty())
}

/// Copies Steam's hours to the library's Steam games. They are marked as
/// counted by Steam, so the app doesn't count the same session again. Returns
/// whether anything changed.
pub fn sync_steam_hours(db: &Db) -> bool {
    let Some(steam) = steam_apps::steam_location() else {
        return false;
    };
    let playtimes = steam_playtimes(&steam);
    library_actions::with_write_lock(|| apply_steam_hours(db, &playtimes))
}

pub(crate) fn apply_steam_hours(db: &Db, playtimes: &HashMap<String, SteamPlaytime>) -> bool {
    let mut changed = false;
    for (key, game) in db.entries::<Obj>(keys::GAMES).unwrap_or_default() {
        let text = |field: &str| game.get(field).and_then(Value::as_str);
        if text("shop") != Some("steam") {
            continue;
        }
        let Some(played) = text("objectId").and_then(|id| playtimes.get(id)) else {
            continue;
        };
        let milliseconds = played.minutes * 60_000;
        let last_played = chrono::DateTime::from_timestamp(played.last_played, 0)
            .filter(|_| played.last_played > 0)
            .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .filter(|at| text("lastTimePlayed").is_none_or(|known| known < at.as_str()));
        let same = game
            .get("steamPlayTimeInMilliseconds")
            .and_then(Value::as_u64)
            == Some(milliseconds)
            && game.get("hasActiveSteamImport") == Some(&Value::Bool(true));
        if same && last_played.is_none() {
            continue;
        }
        let saved = db.update_in(keys::GAMES, &key, |game| {
            game["steamPlayTimeInMilliseconds"] = json!(milliseconds);
            game["hasActiveSteamImport"] = json!(true);
            if let Some(at) = last_played {
                game["lastTimePlayed"] = json!(at);
            }
        });
        match saved {
            Ok(updated) => changed |= updated,
            Err(error) => log::error!("[LocalGames] Couldn't save {key}'s hours: {error}"),
        }
    }
    changed
}

/// Every installed game, one per program. Steam's record of a game wins over
/// another store's.
pub fn find() -> Vec<LocalGame> {
    let mut found = steam_apps::steam_location()
        .map(|steam| steam_games(&steam))
        .unwrap_or_default();
    found.extend(epic_games());
    found.extend(riot_games());
    #[cfg(windows)]
    {
        found.extend(windows_stores::games());
        for drive in windows_stores::fixed_drives() {
            let more = drive_games(&drive, &found);
            found.extend(more);
        }
    }
    without_duplicates(found)
}

/// Folders of a drive that hold games' folders, not one game.
fn is_container(name: &str) -> bool {
    ["games", "program files", "program files (x86)", "xboxgames"]
        .iter()
        .any(|container| name.eq_ignore_ascii_case(container))
}

/// Folders of a drive that are Windows' own.
fn is_system(name: &str) -> bool {
    name.starts_with(['$', '.'])
        || [
            "windows",
            "programdata",
            "users",
            "system volume information",
            "recovery",
            "perflogs",
        ]
        .iter()
        .any(|system| name.eq_ignore_ascii_case(system))
}

/// The game each folder in `folder` holds, or the one `folder` itself is (a
/// program right in it), apart from the `known` ones.
fn folder_games(folder: &Path, known: &[LocalGame], cancel: &AtomicBool) -> Vec<LocalGame> {
    let entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    let program = |path: &PathBuf| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && path.is_file()
            && !path
                .file_stem()
                .is_some_and(|stem| is_helper(&stem.to_string_lossy()))
    };
    let mut games = Vec::new();
    if folder.parent().is_some() && entries.iter().any(program) {
        if !holds_games(folder, known) {
            games.extend(from_folder(folder, None, None));
        }
        return games;
    }
    for path in entries.into_iter().filter(|path| path.is_dir()) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let name = folder_name(&path).unwrap_or_default();
        if is_system(&name) || executables::is_redistributable_directory(&name) {
            continue;
        }
        if is_container(&name) {
            games.extend(folder_games(&path, known, cancel));
        } else if !holds_games(&path, known) {
            games.extend(from_folder(&path, None, None));
        }
    }
    games
}

/// The installed games in the picked `folders` that the library doesn't have,
/// removed ones too: the user looks for them again.
pub fn find_in(db: &Db, folders: &[PathBuf], cancel: &AtomicBool) -> Vec<LocalGame> {
    let library: HashMap<String, Obj> = db
        .entries(keys::GAMES)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, game): &(String, Obj)| {
            game.get("isDeleted").and_then(Value::as_bool) != Some(true)
        })
        .collect();
    not_in_library(&library, folders, &find(), cancel)
}

fn not_in_library(
    library: &HashMap<String, Obj>,
    folders: &[PathBuf],
    known: &[LocalGame],
    cancel: &AtomicBool,
) -> Vec<LocalGame> {
    let programs: HashSet<String> = library
        .values()
        .filter_map(|game| game.get("executablePath").and_then(Value::as_str))
        .map(path_key)
        .collect();
    let mut found = Vec::new();
    for folder in folders {
        let start = format!(
            "{}\\",
            path_key(&folder.to_string_lossy()).trim_end_matches('\\')
        );
        found.extend(
            known
                .iter()
                .filter(|game| path_key(&game.executable.to_string_lossy()).starts_with(&start))
                .cloned(),
        );
        found.extend(folder_games(folder, known, cancel));
    }
    let mut found = without_duplicates(found);
    found.retain(|game| {
        !library.contains_key(&game.id())
            && !programs.contains(&path_key(&game.executable.to_string_lossy()))
    });
    found.sort_by_key(|game| game.title.to_lowercase());
    found
}

/// Adds games the user picked from [`find_in`]'s. Returns the added ones'
/// shops and ids, with each game.
pub fn add(db: &Db, games: Vec<LocalGame>) -> Vec<(String, String, LocalGame)> {
    let steam = steam_apps::steam_location();
    library_actions::with_write_lock(|| {
        let mut seen: Vec<String> = db.get(SEEN_KEY).unwrap_or_default();
        let mut added = Vec::new();
        for game in games {
            let result = match &game.steam_id {
                Some(app_id) => add_steam(db, steam.as_deref(), &game, app_id)
                    .map(|()| ("steam".to_string(), app_id.clone()))
                    .map_err(|e| e.to_string()),
                None => scan::add_custom_game(db, &game.title, &game.executable.to_string_lossy())
                    .map(|(id, _)| ("custom".to_string(), id))
                    .map_err(|e| e.to_string()),
            };
            match result {
                Ok((shop, object_id)) => {
                    let id = game.id();
                    if !seen.contains(&id) {
                        seen.push(id);
                    }
                    added.push((shop, object_id, game));
                }
                Err(error) => log::error!("[LocalGames] Couldn't add {}: {error}", game.title),
            }
        }
        if !added.is_empty()
            && let Err(error) = db.put(SEEN_KEY, &seen)
        {
            log::error!("[LocalGames] Couldn't save the scan's list: {error}");
        }
        added
    })
}

fn without_duplicates(games: Vec<LocalGame>) -> Vec<LocalGame> {
    let mut seen = HashSet::new();
    games
        .into_iter()
        .filter(|game| seen.insert(path_key(&game.executable.to_string_lossy())))
        .collect()
}

/// The artwork Steam keeps on this PC for an app, by file name: in
/// `librarycache\<id>`, or in a folder below it.
fn cached_artwork(steam: &Path, app_id: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let root = steam.join("appcache").join("librarycache").join(app_id);
    let mut pending = vec![(root, 0)];
    while let Some((folder, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                if depth == 0 {
                    pending.push((path, 1));
                }
            } else if let Some(name) = folder_name(&path) {
                found
                    .entry(name.to_lowercase())
                    .or_insert_with(|| format!("local:{}", path.display()));
            }
        }
    }
    found
}

fn steam_assets(steam: Option<&Path>, app_id: &str, title: &str) -> Obj {
    let artwork = steam
        .map(|steam| cached_artwork(steam, app_id))
        .unwrap_or_default();
    let art = |names: &[&str]| names.iter().find_map(|name| artwork.get(*name)).cloned();
    // the game's small icon is named by its hash
    let icon = artwork
        .iter()
        .find(|(name, _)| {
            name.strip_suffix(".jpg").is_some_and(|hash| {
                hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        })
        .map(|(_, url)| url.clone());
    let assets = json!({
        "updatedAt": chrono::Utc::now().timestamp_millis(),
        "objectId": app_id,
        "shop": "steam",
        "title": title,
        "iconUrl": icon,
        "libraryHeroImageUrl": art(&["library_hero.jpg"]),
        "libraryImageUrl": art(&["header.jpg", "library_header.jpg"]),
        "logoImageUrl": art(&["logo.png"]),
        "logoPosition": null,
        "coverImageUrl": art(&["library_600x900.jpg", "library_capsule.jpg"]),
        "downloadSources": [],
    });
    match assets {
        Value::Object(assets) => assets,
        _ => Obj::new(),
    }
}

pub(crate) fn add_steam(
    db: &Db,
    steam: Option<&Path>,
    game: &LocalGame,
    app_id: &str,
) -> Result<(), hydra_db::Error> {
    let key = format!("steam:{app_id}");
    let assets = steam_assets(steam, app_id, &game.title);
    db.put_in(keys::GAME_SHOP_ASSETS, &key, &assets)?;
    let now = library_actions::now_iso();
    let record = json!({
        "title": game.title,
        "iconUrl": assets["iconUrl"],
        "libraryHeroImageUrl": assets["libraryHeroImageUrl"],
        "logoImageUrl": assets["logoImageUrl"],
        "objectId": app_id,
        "shop": "steam",
        "remoteId": null,
        "isDeleted": false,
        "playTimeInMilliseconds": 0,
        "lastTimePlayed": null,
        "addedToLibraryAt": now,
        "platform": null,
        "source": "hydra",
        "executablePath": game.executable.to_string_lossy(),
        "executablePathUpdatedAt": now,
    });
    db.put_in(keys::GAMES, &key, &record)
}

fn set_executable(db: &Db, key: &str, executable: &Path) -> Result<(), hydra_db::Error> {
    db.update_in(keys::GAMES, key, |game| {
        game["executablePath"] = json!(executable.to_string_lossy());
        game["executablePathUpdatedAt"] = json!(library_actions::now_iso());
    })
    .map(|_| ())
}

/// Adds the installed games the library doesn't have, and gives its Steam
/// games without a program theirs. Returns how many changed.
pub fn sync(db: &Db) -> usize {
    let found = find();
    let steam = steam_apps::steam_location();
    library_actions::with_write_lock(|| apply(db, steam.as_deref(), found))
}

/// The custom game called `title` whose program is gone.
fn lost(library: &HashMap<String, Obj>, title: &str) -> Option<String> {
    let mut found = library.iter().filter(|(_, game)| {
        let text = |field: &str| game.get(field).and_then(Value::as_str);
        text("shop") == Some("custom")
            && game.get("isDeleted").and_then(Value::as_bool) != Some(true)
            && text("title").is_some_and(|t| plain(t) == plain(title))
            && text("executablePath").is_some_and(|p| {
                // on a drive that is there: an unplugged one comes back
                let path = Path::new(p);
                !path.exists() && path.ancestors().last().is_some_and(Path::exists)
            })
    });
    let (key, _) = found.next()?;
    found.next().is_none().then(|| key.clone())
}

fn apply(db: &Db, steam: Option<&Path>, found: Vec<LocalGame>) -> usize {
    let library: HashMap<String, Obj> = db
        .entries(keys::GAMES)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let programs: HashSet<String> = library
        .values()
        .filter_map(|game| game.get("executablePath").and_then(Value::as_str))
        .map(path_key)
        .collect();
    let mut seen: Vec<String> = db.get(SEEN_KEY).unwrap_or_default();
    let (total, mut changed) = (found.len(), 0);
    let mut remembered = false;
    for game in found {
        let id = game.id();
        let program = path_key(&game.executable.to_string_lossy());
        let result = match (&game.steam_id, library.get(&id)) {
            (Some(_), Some(record)) => {
                let deleted = record.get("isDeleted").and_then(Value::as_bool) == Some(true);
                if deleted || record.get("executablePath").is_some_and(|p| !p.is_null()) {
                    continue;
                }
                set_executable(db, &id, &game.executable).map_err(|e| e.to_string())
            }
            _ if seen.contains(&id) => continue,
            // added by hand: remembered, so removing it lasts
            _ if programs.contains(&program) => {
                seen.push(id);
                remembered = true;
                continue;
            }
            (Some(app_id), None) => add_steam(db, steam, &game, app_id).map_err(|e| e.to_string()),
            // the same game, moved or with its program renamed by an update
            (None, _) if let Some(key) = lost(&library, &game.title) => {
                set_executable(db, &key, &game.executable).map_err(|e| e.to_string())
            }
            (None, _) => scan::add_custom_game(db, &game.title, &game.executable.to_string_lossy())
                .map(|_| ())
                .map_err(|e| e.to_string()),
        };
        match result {
            Ok(()) => {
                changed += 1;
                if !seen.contains(&id) {
                    seen.push(id);
                }
            }
            Err(error) => log::error!("[LocalGames] Couldn't add {}: {error}", game.title),
        }
    }
    if (changed > 0 || remembered)
        && let Err(error) = db.put(SEEN_KEY, &seen)
    {
        log::error!("[LocalGames] Couldn't save the scan's list: {error}");
    }
    log::info!("[LocalGames] {total} installed games found, {changed} added or linked");
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("local-games-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        fn file(&self, name: &str, size: usize) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, vec![0u8; size]).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn game(path: &Path, steam_id: Option<&str>) -> LocalGame {
        LocalGame {
            title: "Game".into(),
            executable: path.to_path_buf(),
            steam_id: steam_id.map(str::to_string),
        }
    }

    #[test]
    fn picks_the_program_named_after_the_game() {
        let folder = Folder::new();
        folder.file("engine.exe", 900);
        folder.file("unins000.exe", 2000);
        folder.file("UnityCrashHandler64.exe", 2000);
        folder.file("_CommonRedist/vcredist_x64.exe", 3000);
        folder.file("bin/Hollow Knight.exe", 10);
        let found = main_executable(&folder.0, "Hollow Knight").unwrap();
        assert!(found.ends_with("bin/Hollow Knight.exe"));
    }

    #[test]
    fn picks_the_largest_program_when_none_has_the_name() {
        let folder = Folder::new();
        folder.file("small.exe", 10);
        folder.file("bin/x64/abc.exe", 900);
        let found = main_executable(&folder.0, "Some Game").unwrap();
        assert!(found.ends_with("bin/x64/abc.exe"));
        assert_eq!(main_executable(&folder.0.join("missing"), "x"), None);
    }

    #[test]
    fn finds_games_in_a_drives_folders() {
        let drive = Folder::new();
        drive.file("Games/My Game/MyGame.exe", 10);
        drive.file("Games/Empty/readme.txt", 10);
        drive.file("XboxGames/Halo/Content/gamelaunchhelper.exe", 10);
        drive.file("XboxGames/GameSave/data.bin", 10);
        let mut titles: Vec<String> = drive_games(&drive.0, &[])
            .into_iter()
            .map(|g| g.title)
            .collect();
        titles.sort();
        assert_eq!(titles, ["Halo", "My Game"]);
    }

    #[test]
    fn finds_games_in_a_picked_folder() {
        let picked = Folder::new();
        let mine = picked.file("My Game/bin/MyGame.exe", 10);
        picked.file("Games/Other Game/Other.exe", 10);
        picked.file("Empty/readme.txt", 10);
        picked.file("Windows/explorer.exe", 10);
        let store = picked.file("Store Game/Store.exe", 10);
        let known = [game(&store, Some("7"))];
        let cancel = AtomicBool::new(false);
        let titles = |library: &HashMap<String, Obj>, folder: &Path| -> Vec<String> {
            not_in_library(library, &[folder.to_path_buf()], &known, &cancel)
                .into_iter()
                .map(|g| g.title)
                .collect()
        };
        let mut library = HashMap::new();
        assert_eq!(
            titles(&library, &picked.0),
            ["Game", "My Game", "Other Game"]
        );
        // the game's own folder is one game
        assert_eq!(
            titles(&library, &picked.0.join("Games/Other Game")),
            ["Other Game"]
        );
        // what the library has isn't listed again
        let Value::Object(have) = json!({ "executablePath": mine.to_string_lossy() }) else {
            unreachable!()
        };
        library.insert("custom:1".into(), have);
        library.insert("steam:7".into(), Obj::new());
        assert_eq!(titles(&library, &picked.0), ["Other Game"]);
    }

    #[test]
    fn reads_an_epic_manifest() {
        let folder = Folder::new();
        folder.file("Binaries/Play.exe", 10);
        let mut manifest = json!({
            "DisplayName": "Epic Game",
            "InstallLocation": folder.0.to_string_lossy(),
            "LaunchExecutable": "Binaries/Play.exe",
            "AppCategories": ["public", "games"],
            "bIsIncompleteInstall": false,
        });
        let found = epic_game(&manifest).unwrap();
        assert_eq!(found.title, "Epic Game");
        assert!(found.executable.ends_with("Binaries/Play.exe"));
        manifest["bIsIncompleteInstall"] = json!(true);
        assert_eq!(epic_game(&manifest), None);
    }

    const LOCAL_CONFIG: &str = r#"
"UserLocalConfigStore"
{
	"Software"
	{
		"Valve"
		{
			"Steam"
			{
				"Apps"
				{
					"10"
					{
						"LastPlayed"		"1700000000"
						"Playtime"		"90"
						"cloud"
						{
							"Playtime"		"5"
						}
					}
				}
			}
		}
	}
	"Other"
	{
		"Playtime"		"7"
	}
}
"#;

    #[test]
    fn reads_steams_hours() {
        let expected = SteamPlaytime {
            minutes: 90,
            last_played: 1_700_000_000,
        };
        let found = read_playtimes(LOCAL_CONFIG);
        assert_eq!(found, HashMap::from([("10".to_string(), expected)]));
    }

    #[test]
    fn reads_only_the_account_used_last() {
        let folder = Folder::new();
        for (id, day) in [("11", 1), ("22", 3), ("33", 2)] {
            let config = folder.0.join("userdata").join(id).join("config");
            std::fs::create_dir_all(&config).unwrap();
            let file = std::fs::File::create(config.join("localconfig.vdf")).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400);
            file.set_modified(at).unwrap();
        }
        // a folder that is no account's
        std::fs::create_dir_all(folder.0.join("userdata").join("anonymous")).unwrap();
        let of = |id: Option<&str>| account_of(&folder.0, id.map(str::to_string));
        assert_eq!(of(None).as_deref(), Some("22"));
        assert_eq!(of(Some("33")).as_deref(), Some("33"));
        assert_eq!(of(Some("44")).as_deref(), Some("22"));
        assert_eq!(account_of(&folder.0.join("none"), None), None);
    }

    #[test]
    fn steams_hours_replace_the_last_ones() {
        let folder = Folder::new();
        let db = Db::open(folder.0.join("db")).unwrap();
        let record = json!({ "shop": "steam", "objectId": "10", "playTimeInMilliseconds": 0 });
        db.put_in(keys::GAMES, "steam:10", &record).unwrap();
        let mut hours = read_playtimes(LOCAL_CONFIG);
        assert!(apply_steam_hours(&db, &hours));
        assert!(!apply_steam_hours(&db, &hours));
        hours.get_mut("10").unwrap().minutes = 120;
        assert!(apply_steam_hours(&db, &hours));
        let saved: Obj = db.get_in(keys::GAMES, "steam:10").unwrap();
        assert_eq!(saved["steamPlayTimeInMilliseconds"], json!(7_200_000));
        assert_eq!(saved["lastTimePlayed"], json!("2023-11-14T22:13:20.000Z"));
        drop(db);
    }

    #[test]
    fn lists_a_program_once() {
        let steam = game(Path::new(r"E:\Games\A\a.exe"), Some("10"));
        let other = game(Path::new("e:/games/a/A.exe"), None);
        assert_eq!(without_duplicates(vec![steam.clone(), other]), [steam]);
    }

    #[test]
    fn finds_steams_own_artwork() {
        let steam = Folder::new();
        steam.file("appcache/librarycache/10/header.jpg", 1);
        steam.file("appcache/librarycache/10/abc/library_600x900.jpg", 1);
        let hash = "b6018068070ab0e23561694c11f7950dd6f4c752.jpg";
        steam.file(&format!("appcache/librarycache/10/{hash}"), 1);
        let assets = steam_assets(Some(&steam.0), "10", "Game");
        assert!(assets["iconUrl"].as_str().unwrap().ends_with(hash));
        let cover = assets["coverImageUrl"].as_str().unwrap();
        assert!(cover.starts_with("local:") && cover.ends_with("library_600x900.jpg"));
        assert!(assets["libraryImageUrl"].is_string());
        assert!(assets["logoImageUrl"].is_null());
    }

    #[test]
    fn a_game_keeps_its_own_picture() {
        let folder = Folder::new();
        let db = Db::open(folder.0.join("db")).unwrap();
        let game =
            json!({ "shop": "custom", "objectId": "a", "title": "A", "iconUrl": "local:a.png" });
        db.put_in(keys::GAMES, "custom:a", &game).unwrap();
        db.put_in(
            keys::GAME_SHOP_ASSETS,
            "custom:a",
            &json!({ "title": "A", "iconUrl": null, "coverImageUrl": "" }),
        )
        .unwrap();
        let list = crate::library::load_library(&db, crate::library::Collection::All, None);
        assert_eq!(list.unwrap()[0].str("iconUrl"), Some("local:a.png"));
        drop(db);
    }

    #[test]
    fn old_console_games_are_hidden_not_deleted() {
        let folder = Folder::new();
        let db = Db::open(folder.0.join("db")).unwrap();
        for (key, shop, id) in [
            ("launchbox:7", "launchbox", "7"),
            ("steam:10", "steam", "10"),
        ] {
            let game = json!({ "shop": shop, "objectId": id, "title": id });
            db.put_in(keys::GAMES, key, &game).unwrap();
        }
        let list = crate::library::load_library(&db, crate::library::Collection::All, None);
        let list = list.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].shop(), "steam");
        assert!(db.get_in::<Obj>(keys::GAMES, "launchbox:7").is_some());
        drop(db);
    }

    #[test]
    fn a_removed_game_stays_removed() {
        let folder = Folder::new();
        let db = Db::open(folder.0.join("db")).unwrap();
        let found = || {
            vec![
                game(&folder.0.join("a.exe"), None),
                game(&folder.0.join("b.exe"), Some("10")),
            ]
        };
        assert_eq!(apply(&db, None, found()), 2);
        assert_eq!(apply(&db, None, found()), 0);
        let games: Vec<(String, Obj)> = db.entries(keys::GAMES).unwrap();
        assert_eq!(games.len(), 2);
        for (key, _) in &games {
            db.delete_in(keys::GAMES, key).unwrap();
        }
        assert_eq!(apply(&db, None, found()), 0);
        drop(db);
    }

    #[test]
    fn a_steam_game_without_a_program_gets_one() {
        let folder = Folder::new();
        let db = Db::open(folder.0.join("db")).unwrap();
        let record = json!({ "title": "Game", "isDeleted": false, "executablePath": null });
        db.put_in(keys::GAMES, "steam:10", &record).unwrap();
        let program = folder.0.join("b.exe");
        assert_eq!(apply(&db, None, vec![game(&program, Some("10"))]), 1);
        let saved: Obj = db.get_in(keys::GAMES, "steam:10").unwrap();
        assert_eq!(saved["executablePath"], json!(program.to_string_lossy()));
        drop(db);
    }

    #[test]
    fn an_unpacked_game_is_ready_and_an_installer_isnt() {
        let folder = Folder::new();
        let program = folder.file("bin/Some Game.exe", 900);
        assert_eq!(ready_program(&folder.0, "Some Game"), Some(program));
        folder.file("setup.exe", 10);
        assert_eq!(ready_program(&folder.0, "Some Game"), None);
    }

    #[test]
    fn a_new_folder_is_the_game_only_by_name() {
        let folder = Folder::new();
        folder.file("Other/tool.exe", 900);
        let program = folder.file("Some Game/run.exe", 900);
        assert_eq!(named_program(&folder.0.join("Other"), "Some Game"), None);
        assert_eq!(
            named_program(&folder.0.join("Some Game"), "Some Game"),
            Some(program)
        );
    }

    #[test]
    fn a_stores_folder_isnt_a_game() {
        let drive = Folder::new();
        drive.file("Games/Steam/steamapps/common/a/a.exe", 10);
        let epic = drive.file("Games/Epic/b/b.exe", 10);
        drive.file("Games/Mine/mine.exe", 10);
        let known = [game(&epic, None)];
        let titles: Vec<String> = drive_games(&drive.0, &known)
            .into_iter()
            .map(|g| g.title)
            .collect();
        assert_eq!(titles, ["Mine"]);
    }

    #[test]
    fn a_moved_custom_game_is_found_by_its_title() {
        let folder = Folder::new();
        let there = folder.file("there.exe", 10);
        let record = |path: &Path| {
            json!({ "shop": "custom", "title": "Some Game", "executablePath": path })
                .as_object()
                .cloned()
                .unwrap()
        };
        let mut library = HashMap::from([("custom:1".to_string(), record(&there))]);
        assert_eq!(lost(&library, "Some Game"), None);
        library.insert("custom:1".into(), record(&folder.0.join("gone.exe")));
        assert_eq!(lost(&library, "some game").as_deref(), Some("custom:1"));
        assert_eq!(lost(&library, "Another"), None);
    }
}
