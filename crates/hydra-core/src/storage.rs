//! The storage page's data: the fixed drives, which folder is a game's, what
//! may be done with it, and how much room it takes.
//!
//! Nothing here changes a file. [`locate`] decides what the page may offer:
//! a launcher's game is left to its launcher, and only files this app
//! downloaded can be deleted. A folder it isn't sure about gets no action.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

use crate::steam_apps::{self, InstalledApp};

/// Folders that hold games or a user's files, never one game.
const SHARED_FOLDERS: [&str; 57] = [
    "$recycle.bin",
    "appdata",
    "battle.net",
    "common",
    "common files",
    "desktop",
    "documents",
    "downloads",
    "ea games",
    "electronic arts",
    "epic games",
    "favorites",
    "game",
    "games",
    "gog galaxy",
    "gog games",
    "hydra games",
    "installs",
    "jeux",
    "library",
    "local",
    "locallow",
    "modifiablewindowsapps",
    "music",
    "my documents",
    "my games",
    "onedrive",
    "origin games",
    "perflogs",
    "pictures",
    "program files",
    "program files (x86)",
    "programdata",
    "programs",
    "public",
    "recovery",
    "repacks",
    "roaming",
    "rockstar games",
    "roms",
    "saved games",
    "steam",
    "steamapps",
    "steamlibrary",
    "system volume information",
    "system32",
    "temp",
    "téléchargements",
    "tmp",
    "torrents",
    "ubisoft",
    "ubisoft game launcher",
    "users",
    "videos",
    "windows",
    "windowsapps",
    "xboxgames",
];

/// Folders inside a game that hold its program.
const PROGRAM_FOLDERS: [&str; 15] = [
    "bin", "bin32", "bin64", "binaries", "content", "engine", "game", "retail", "runtime",
    "system", "win32", "win64", "wingdk", "x64", "x86",
];

/// A launcher that installs and removes its own games.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    Steam,
    Epic,
    Gog,
    Ubisoft,
    Ea,
    BattleNet,
    Rockstar,
    Riot,
    Xbox,
}

impl Store {
    pub fn name(self) -> &'static str {
        match self {
            Store::Steam => "Steam",
            Store::Epic => "Epic Games",
            Store::Gog => "GOG",
            Store::Ubisoft => "Ubisoft Connect",
            Store::Ea => "EA",
            Store::BattleNet => "Battle.net",
            Store::Rockstar => "Rockstar Games",
            Store::Riot => "Riot Games",
            Store::Xbox => "Xbox",
        }
    }
}

// ---- paths -----------------------------------------------------------------

/// A path for comparing: backslashes, lower case, no `\\?\`, no separator at
/// the end.
pub fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.trim_end_matches('\\').to_string()
}

/// The drive letter and the folder names below it, lower case. `None` for a
/// network path, a relative one, or one with names Windows reads as another
/// (`..`, or a dot or space at the end).
fn split(path: &Path) -> Option<(char, Vec<String>)> {
    let key = path_key(path);
    let (letter, rest) = key.split_once(':')?;
    let mut letters = letter.chars();
    let drive = letters.next().filter(char::is_ascii_lowercase)?;
    if letters.next().is_some() || !(rest.is_empty() || rest.starts_with('\\')) {
        return None;
    }
    let names: Vec<String> = rest
        .split('\\')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    if names.iter().any(|name| name.ends_with(['.', ' '])) {
        return None;
    }
    Some((drive.to_ascii_uppercase(), names))
}

/// `path` is somewhere below `folder`.
fn is_below(path: &Path, folder: &Path) -> bool {
    path_key(path)
        .strip_prefix(&path_key(folder))
        .is_some_and(|rest| rest.starts_with('\\'))
}

fn is_same_or_below(path: &Path, folder: &Path) -> bool {
    path_key(path) == path_key(folder) || is_below(path, folder)
}

/// The path with its links resolved, without Windows' `\\?\`.
fn real_path(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    let text = real.to_string_lossy();
    Some(match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => real.clone(),
    })
}

fn is_program_folder(folder: &Path) -> bool {
    split(folder)
        .and_then(|(_, names)| names.last().cloned())
        .is_some_and(|name| PROGRAM_FOLDERS.contains(&name.as_str()))
}

// ---- this PC ---------------------------------------------------------------

/// What this PC says about its games and its own folders.
#[derive(Clone, Debug, Default)]
pub struct Environment {
    pub steam_libraries: Vec<PathBuf>,
    pub steam_apps: Vec<InstalledApp>,
    /// The folders launchers recorded for their games.
    pub store_folders: Vec<(Store, PathBuf)>,
    /// Never a game's folder, and never inside one.
    pub protected: Vec<PathBuf>,
}

impl Environment {
    /// Reads the launchers' records. `download_roots`: the folders downloads
    /// go into. Slow (registry and files): not on the UI thread.
    pub fn read(download_roots: Vec<PathBuf>) -> Self {
        let steam_libraries = steam_apps::steam_location()
            .map(|steam| steam_apps::library_folders(&steam))
            .unwrap_or_default();
        let mut protected = download_roots;
        for name in [
            "SystemRoot",
            "USERPROFILE",
            "PUBLIC",
            "ProgramData",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "OneDrive",
        ] {
            protected.extend(std::env::var_os(name).map(PathBuf::from));
        }
        protected.extend(
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        );
        for library in &steam_libraries {
            protected.push(library.clone());
        }
        #[allow(unused_mut)]
        let mut store_folders = epic_folders();
        store_folders.extend(
            crate::riot::games()
                .into_iter()
                .map(|game| (Store::Riot, game.folder)),
        );
        #[cfg(windows)]
        {
            store_folders.extend(windows::store_folders());
            protected.extend(windows::user_folders());
        }
        protected.retain(|path| path.is_absolute());
        Environment {
            steam_apps: steam_apps::installed_apps(&steam_libraries),
            steam_libraries,
            store_folders,
            protected,
        }
    }

    /// Whether `folder` can be one game's folder: not a drive, a library, a
    /// user's or Windows' folder, nor a folder that holds one of those.
    pub fn is_game_folder(&self, folder: &Path) -> bool {
        let Some((_, names)) = split(folder) else {
            return false;
        };
        let Some(last) = names.last() else {
            return false;
        };
        let name = |index: usize| names.get(index).map(String::as_str);
        let is_shared = SHARED_FOLDERS.contains(&last.as_str())
            || last.starts_with("onedrive")
            || *last == format!("{} games", hydra_brand::NAME).to_lowercase();
        // C:\Users\<name>, and Steam's own folders beside `common`
        let is_user = name(0) == Some("users") && names.len() <= 2;
        let is_steams = names.len() >= 2 && names[names.len() - 2] == "steamapps";
        !(is_shared
            || is_user
            || is_steams
            || matches!(name(0), Some("windows" | "$recycle.bin"))
            || self.protected.iter().any(|p| is_same_or_below(p, folder)))
    }

    /// The launcher that recorded a game holding `path`, with its folder.
    fn recorded(&self, path: &Path) -> Option<&(Store, PathBuf)> {
        self.store_folders
            .iter()
            .find(|(_, folder)| self.is_game_folder(folder) && is_same_or_below(path, folder))
    }

    fn in_steam_library(&self, path: &Path) -> bool {
        self.steam_libraries
            .iter()
            .any(|library| is_below(path, &library.join("steamapps")))
    }

    /// The launcher `path` belongs to by its record or its place.
    fn store_of(&self, path: &Path) -> Option<Store> {
        if self.in_steam_library(path) {
            return Some(Store::Steam);
        }
        self.recorded(path)
            .map(|(store, _)| *store)
            .or_else(|| store_by_place(path))
    }
}

/// The launcher whose usual folder holds `path`.
fn store_by_place(path: &Path) -> Option<Store> {
    let (_, names) = split(path)?;
    let parents = &names[..names.len().saturating_sub(1)];
    if parents.windows(2).any(|w| w == ["steamapps", "common"]) {
        return Some(Store::Steam);
    }
    parents.iter().find_map(|name| match name.as_str() {
        "epic games" => Some(Store::Epic),
        "gog galaxy" | "gog games" => Some(Store::Gog),
        "ubisoft" | "ubisoft game launcher" => Some(Store::Ubisoft),
        "ea games" | "origin games" | "electronic arts" => Some(Store::Ea),
        "battle.net" => Some(Store::BattleNet),
        "rockstar games" => Some(Store::Rockstar),
        "riot games" => Some(Store::Riot),
        "xboxgames" | "windowsapps" | "modifiablewindowsapps" => Some(Store::Xbox),
        _ => None,
    })
}

/// The launcher that left its files in `folder`. A copy of a launcher's game
/// has them too, so this only holds actions back.
fn store_by_files(folder: &Path) -> Option<Store> {
    let has = |name: &str| folder.join(name).exists();
    if has(".egstore") {
        Some(Store::Epic)
    } else if has("uplay_install.manifest") || has("uplay_install.state") {
        Some(Store::Ubisoft)
    } else if has(r"__Installer\installerdata.xml") {
        Some(Store::Ea)
    } else if has(".product.db") {
        Some(Store::BattleNet)
    } else if ["MicrosoftGame.config", "appxmanifest.xml"]
        .iter()
        .any(|name| has(name) || folder.join("Content").join(name).exists())
    {
        Some(Store::Xbox)
    } else {
        std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .any(|entry| {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                name.starts_with("goggame-") && name.ends_with(".info")
            })
            .then_some(Store::Gog)
    }
}

fn epic_folders() -> Vec<(Store, PathBuf)> {
    let Some(data) = std::env::var_os("ProgramData") else {
        return Vec::new();
    };
    let manifests = PathBuf::from(data).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(entries) = std::fs::read_dir(manifests) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "item"))
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .filter_map(|item| item.get("InstallLocation")?.as_str().map(PathBuf::from))
        .map(|folder| (Store::Epic, folder))
        .collect()
}

// ---- the games -------------------------------------------------------------

/// A download's record: its folder is `root` joined with `name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub root: PathBuf,
    pub name: String,
    /// Installed from Epic by this app, which has its own removal.
    pub epic: bool,
}

impl Download {
    /// What the download left on the disk (a folder, or a single file):
    /// always below its root.
    pub fn path(&self) -> Option<PathBuf> {
        let name = Path::new(&self.name);
        let plain = name.components().next().is_some()
            && name.components().all(|c| matches!(c, Component::Normal(_)));
        let path = self.root.join(name);
        (plain && split(&path).is_some() && is_below(&path, &self.root) && path.exists())
            .then_some(path)
    }
}

/// A library game, as far as storage needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    /// `shop:objectId`
    pub key: String,
    pub shop: String,
    pub object_id: String,
    pub title: String,
    pub image: Option<String>,
    pub executable: Option<String>,
    pub download: Option<Download>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The folder the game runs from.
    Installed,
    /// Downloaded files the game doesn't run from (an installer, an archive).
    Download,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uninstall {
    /// Steam's own uninstall, by app id.
    Steam(String),
    /// This app's removal of the files it downloaded.
    Download,
}

/// Why a game can't be moved here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Its launcher moves it.
    Launcher,
    /// There is no program to follow the move.
    NotInstalled,
    /// Its downloaded installer is still there: the move would mix up the two.
    Installer,
    /// Its folder can't be told for sure.
    Folder,
    /// Its folder is reached through a link.
    Link,
    /// Another library game is in its folder.
    Shared,
}

/// A game's files on a drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    /// The game and the path: a game can have a folder and an installer.
    pub id: String,
    pub key: String,
    pub shop: String,
    pub object_id: String,
    pub title: String,
    pub image: Option<String>,
    pub executable: Option<String>,
    /// The game's folder or file; its program when the folder isn't known.
    pub path: PathBuf,
    /// What [`measure`] takes, when the folder is known.
    pub measured: Option<PathBuf>,
    pub drive: char,
    pub kind: Kind,
    pub store: Option<Store>,
    /// The launcher's own record or folder says so, not just files a copy of
    /// its game would have too.
    pub store_certain: bool,
    pub uninstall: Option<Uninstall>,
    /// The folder a move takes.
    pub relocate: Result<PathBuf, Blocked>,
    /// Inside another listed folder, whose size has it already.
    pub nested: bool,
}

/// The highest folder above `path` directly inside one named `parent`.
fn below_named(path: &Path, parent: &str) -> Option<PathBuf> {
    path.ancestors()
        .skip(1)
        .filter(|folder| {
            folder
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name.eq_ignore_ascii_case(parent))
        })
        .last()
        .map(Path::to_path_buf)
}

/// The game's folder, from its program: the mover's guess when it is a
/// game's folder, else the program's folder, above `bin` and the like.
fn folder_of_program(
    program: &Path,
    mover_root: Option<&Path>,
    environment: &Environment,
) -> Option<PathBuf> {
    if let Some(root) = mover_root
        && is_below(program, root)
        && environment.is_game_folder(root)
        && !is_program_folder(root)
    {
        return Some(root.to_path_buf());
    }
    let mut folder = program.parent()?;
    while is_program_folder(folder)
        && let Some(parent) = folder.parent()
        && environment.is_game_folder(parent)
    {
        folder = parent;
    }
    environment
        .is_game_folder(folder)
        .then(|| folder.to_path_buf())
}

/// Where each game's files are, and what can be done with them. `mover_root`
/// is the folder the game mover would take for a program. Reads folders: not
/// on the UI thread.
pub fn locate(
    inputs: &[Input],
    environment: &Environment,
    mover_root: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<Game> {
    let downloads: Vec<Option<PathBuf>> = inputs
        .iter()
        .map(|input| input.download.as_ref().and_then(Download::path))
        .collect();
    // every place a game uses: two in one folder keep it from being touched
    let mut places: Vec<(&str, PathBuf)> = Vec::new();
    for (input, download) in inputs.iter().zip(&downloads) {
        places.extend(
            input
                .executable
                .iter()
                .map(|exe| (input.key.as_str(), exe.into())),
        );
        places.extend(
            download
                .iter()
                .map(|path| (input.key.as_str(), path.clone())),
        );
    }
    let mut games: Vec<Game> = Vec::new();
    let mut by_path: HashMap<String, usize> = HashMap::new();
    let mut add = |game: Game| {
        let path = game.measured.as_deref().unwrap_or(&game.path);
        match by_path.get(&path_key(path)) {
            Some(&index) => {
                if games[index].uninstall.is_none() && game.uninstall.is_some() {
                    games[index] = game;
                }
            }
            None => {
                by_path.insert(path_key(path), games.len());
                games.push(game);
            }
        }
    };
    for (input, download) in inputs.iter().zip(&downloads) {
        let program = input
            .executable
            .as_ref()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.exists());
        let runs_from_download = program
            .as_ref()
            .zip(download.as_ref())
            .is_some_and(|(program, folder)| is_same_or_below(program, folder));
        if let Some(program) = &program {
            let own = download.as_deref().filter(|_| runs_from_download);
            add_installed(
                input,
                program,
                own,
                download.is_some() && !runs_from_download,
                environment,
                mover_root,
                &places,
                &mut add,
            );
        }
        if let Some(path) = download
            && !runs_from_download
        {
            let place = Place::new(&input.key, path, environment, &places);
            let store = environment.store_of(path);
            let epic = input.download.as_ref().is_some_and(|d| d.epic);
            if let Some(drive) = place.drive {
                add(Game {
                    id: format!("{}|{}", input.key, path_key(path)),
                    key: input.key.clone(),
                    shop: input.shop.clone(),
                    object_id: input.object_id.clone(),
                    title: input.title.clone(),
                    image: input.image.clone(),
                    executable: input.executable.clone(),
                    path: path.clone(),
                    measured: place.safe.then(|| place.real.clone()).flatten(),
                    drive,
                    kind: Kind::Download,
                    store: if epic { Some(Store::Epic) } else { store },
                    store_certain: epic || store.is_some(),
                    uninstall: ((epic || store.is_none()) && place.is_ours_to_change())
                        .then_some(Uninstall::Download),
                    relocate: Err(Blocked::NotInstalled),
                    nested: false,
                });
            }
        }
    }
    let folders: Vec<Option<PathBuf>> = games.iter().map(|g| g.measured.clone()).collect();
    for game in &mut games {
        game.nested = game.measured.as_ref().is_some_and(|folder| {
            folders
                .iter()
                .flatten()
                .any(|other| is_below(folder, other))
        });
    }
    games
}

/// A path's checks before anything may change it.
struct Place {
    real: Option<PathBuf>,
    drive: Option<char>,
    /// A game's folder (or a single file), as written and with its links
    /// resolved.
    safe: bool,
    linked: bool,
    shared: bool,
}

impl Place {
    fn new(key: &str, path: &Path, environment: &Environment, places: &[(&str, PathBuf)]) -> Self {
        let real = real_path(path);
        let is_file = path.is_file();
        let safe = |path: &Path| is_file || environment.is_game_folder(path);
        Place {
            drive: split(real.as_deref().unwrap_or(path)).map(|(drive, _)| drive),
            safe: safe(path) && real.as_deref().is_some_and(safe),
            linked: real
                .as_ref()
                .is_none_or(|real| path_key(real) != path_key(path)),
            shared: places
                .iter()
                .any(|(other, used)| *other != key && is_same_or_below(used, path)),
            real,
        }
    }

    fn is_ours_to_change(&self) -> bool {
        self.safe && !self.linked && !self.shared
    }
}

/// The folder a game runs from. `own`: the download it runs from.
/// `has_installer`: its download is somewhere else.
#[allow(clippy::too_many_arguments)]
fn add_installed(
    input: &Input,
    program: &Path,
    own: Option<&Path>,
    has_installer: bool,
    environment: &Environment,
    mover_root: &dyn Fn(&str) -> Option<PathBuf>,
    places: &[(&str, PathBuf)],
    add: &mut dyn FnMut(Game),
) {
    let epic_download = own.is_some() && input.download.as_ref().is_some_and(|d| d.epic);
    let root = mover_root(&program.to_string_lossy());
    // two apps can share a folder: the game's own first
    let holds = |app: &&InstalledApp| is_below(program, &app.install_directory);
    let apps = || environment.steam_apps.iter().filter(holds);
    let steam_app = apps()
        .find(|app| input.shop == "steam" && app.app_id == input.object_id)
        .or_else(|| apps().next());
    let mut store = environment.store_of(program);
    let store_certain = store.is_some() || epic_download;
    let folder = if let Some(app) = steam_app {
        Some(app.install_directory.clone())
    } else if let Some(own) = own {
        Some(own.to_path_buf())
    } else {
        match store {
            Some(Store::Steam) => below_named(program, "common"),
            Some(Store::Xbox) => below_named(program, "xboxgames"),
            _ => environment
                .recorded(program)
                .map(|(_, folder)| folder.clone()),
        }
        .filter(|folder| environment.is_game_folder(folder))
        .or_else(|| folder_of_program(program, root.as_deref(), environment))
    };
    if own.is_none() && store.is_none() {
        store = folder.as_deref().and_then(store_by_files);
    }
    if epic_download {
        store = Some(Store::Epic);
    }
    // the folder isn't known: the game is listed with its program only
    let path = folder.clone().unwrap_or_else(|| program.to_path_buf());
    let place = Place::new(&input.key, &path, environment, places);
    let Some(drive) = place.drive else {
        return;
    };
    let known = folder.is_some() && place.safe;
    let uninstall = match steam_app {
        Some(app) => Some(Uninstall::Steam(app.app_id.clone())),
        None => (own.is_some()
            && known
            && (epic_download || store.is_none())
            && place.is_ours_to_change())
        .then_some(Uninstall::Download),
    };
    let relocate = if store.is_some() || steam_app.is_some() {
        Err(Blocked::Launcher)
    } else if has_installer {
        Err(Blocked::Installer)
    } else if !known {
        Err(Blocked::Folder)
    } else if place.linked {
        Err(Blocked::Link)
    } else if place.shared {
        Err(Blocked::Shared)
    } else {
        // the mover takes its own guess: only a folder it agrees on
        root.filter(|root| {
            (path_key(root) == path_key(&path) || (own.is_some() && is_below(root, &path)))
                && is_below(program, root)
                && environment.is_game_folder(root)
                && !is_program_folder(root)
                && real_path(root).is_some_and(|real| path_key(&real) == path_key(root))
        })
        .ok_or(Blocked::Folder)
    };
    add(Game {
        id: format!("{}|{}", input.key, path_key(&path)),
        key: input.key.clone(),
        shop: input.shop.clone(),
        object_id: input.object_id.clone(),
        title: input.title.clone(),
        image: input.image.clone(),
        executable: input.executable.clone(),
        measured: known.then(|| place.real.clone()).flatten(),
        path,
        drive,
        kind: Kind::Installed,
        store,
        store_certain,
        uninstall,
        relocate,
        nested: false,
    });
}

// ---- sizes -----------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    /// There are links inside, which the size leaves out (and a move would
    /// lose).
    pub links: bool,
}

/// The sizes measured since the app started, by path.
static SIZES: LazyLock<Mutex<HashMap<String, Size>>> = LazyLock::new(Mutex::default);

fn sizes() -> std::sync::MutexGuard<'static, HashMap<String, Size>> {
    SIZES.lock().unwrap_or_else(|error| error.into_inner())
}

pub fn cached_size(path: &Path) -> Option<Size> {
    sizes().get(&path_key(path)).copied()
}

/// Forgets one path's size (its files changed).
pub fn forget_size(path: &Path) {
    sizes().remove(&path_key(path));
}

/// Forgets every size, so they are measured again.
pub fn forget_sizes() {
    sizes().clear();
}

/// The size of a folder or file, links not followed, kept for the session.
/// `None` when cancelled or when `path` can't be read.
pub fn measure(path: &Path, cancel: &AtomicBool) -> Option<Size> {
    if let Some(size) = cached_size(path) {
        return Some(size);
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    let mut size = Size::default();
    let mut pending = Vec::new();
    if meta.file_type().is_symlink() {
        size.links = true;
    } else if meta.is_dir() {
        pending.push(path.to_path_buf());
    } else {
        size.bytes = meta.len();
    }
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            // a junction counts as a link too
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                size.links = true;
            } else if kind.is_dir() {
                pending.push(entry.path());
            } else if let Ok(meta) = entry.metadata() {
                size.bytes += meta.len();
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    sizes().insert(path_key(path), size);
    Some(size)
}

// ---- drives ----------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub letter: char,
    /// The volume's name, often empty.
    pub label: String,
    pub free: u64,
    pub total: u64,
}

impl Drive {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

/// The fixed drives (not network, USB stick or disc drives).
pub fn drives() -> Vec<Drive> {
    #[cfg(windows)]
    {
        windows::drives()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
mod windows {
    use std::path::PathBuf;

    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW,
    };
    use winreg::RegKey;
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };

    use super::{Drive, Store};

    const DRIVE_FIXED: u32 = 3;

    pub(super) fn drives() -> Vec<Drive> {
        ('A'..='Z').filter_map(drive).collect()
    }

    fn drive(letter: char) -> Option<Drive> {
        let root: Vec<u16> = format!("{letter}:\\")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let (mut free, mut total) = (0u64, 0u64);
        let mut label = [0u16; 261];
        // SAFETY: `root` is NUL-terminated, `label`'s length is the one
        // given, and every buffer outlives the calls; the null pointers are
        // for optional answers.
        unsafe {
            if GetDriveTypeW(root.as_ptr()) != DRIVE_FIXED
                || GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
                    == 0
                || total == 0
            {
                return None;
            }
            // without a name the label stays empty
            GetVolumeInformationW(
                root.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            );
        }
        let end = label.iter().position(|c| *c == 0).unwrap_or(0);
        Some(Drive {
            letter,
            label: String::from_utf16_lossy(&label[..end]),
            free,
            total,
        })
    }

    fn text(key: &RegKey, name: &str) -> Option<String> {
        key.get_value::<String, _>(name)
            .ok()
            .map(|value| value.trim().trim_matches('"').to_string())
            .filter(|value| !value.is_empty())
    }

    /// Where Windows keeps this user's Documents, Downloads and so on, also
    /// when they were moved to another drive.
    pub(super) fn user_folders() -> Vec<PathBuf> {
        let path = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";
        let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(path, KEY_READ)
        else {
            return Vec::new();
        };
        key.enum_values()
            .flatten()
            .filter_map(|(name, _)| text(&key, &name))
            .map(PathBuf::from)
            .collect()
    }

    /// The folders of the games GOG, Ubisoft, EA, Battle.net and Rockstar
    /// recorded in the registry.
    pub(super) fn store_folders() -> Vec<(Store, PathBuf)> {
        let root = RegKey::predef(HKEY_LOCAL_MACHINE);
        let mut found = Vec::new();
        for (path, value, store) in [
            (r"SOFTWARE\GOG.com\Games", "path", Some(Store::Gog)),
            (
                r"SOFTWARE\Ubisoft\Launcher\Installs",
                "InstallDir",
                Some(Store::Ubisoft),
            ),
            (r"SOFTWARE\EA Games", "Install Dir", Some(Store::Ea)),
            (
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                "InstallLocation",
                None,
            ),
        ] {
            for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
                let Ok(key) = root.open_subkey_with_flags(path, KEY_READ | view) else {
                    continue;
                };
                for name in key.enum_keys().flatten() {
                    let Ok(game) = key.open_subkey_with_flags(name, KEY_READ | view) else {
                        continue;
                    };
                    let store = store.or_else(|| {
                        text(&game, "UninstallString").and_then(|c| store_of_uninstaller(&c))
                    });
                    if let Some(store) = store
                        && let Some(folder) = text(&game, value)
                    {
                        found.push((store, PathBuf::from(folder)));
                    }
                }
            }
        }
        found
    }

    /// The launcher an installed app is removed with.
    pub(super) fn store_of_uninstaller(command: &str) -> Option<Store> {
        let command = command.to_lowercase();
        if command.contains("battle.net") && command.contains("--uid=") {
            Some(Store::BattleNet)
        } else if command.contains(r"rockstar games\launcher") {
            Some(Store::Rockstar)
        } else if command.contains("eainstaller") || command.contains(r"\__installer\") {
            Some(Store::Ea)
        } else if command.contains("uplay://uninstall") || command.contains("upc.exe") {
            Some(Store::Ubisoft)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment() -> Environment {
        Environment {
            steam_libraries: vec![PathBuf::from(r"D:\Valve")],
            store_folders: vec![(Store::Gog, PathBuf::from(r"E:\Mes jeux\Witcher"))],
            protected: vec![
                PathBuf::from(r"D:\Valve"),
                PathBuf::from(r"E:\Perso\Mes documents"),
                PathBuf::from(r"F:\Telechargements du launcher"),
            ],
            ..Environment::default()
        }
    }

    fn is_game_folder(path: &str) -> bool {
        environment().is_game_folder(Path::new(path))
    }

    #[test]
    fn drives_and_libraries_are_not_games() {
        for path in [
            r"D:\",
            "D:",
            r"\\?\D:\",
            r"D:\SteamLibrary",
            r"D:\SteamLibrary\steamapps",
            r"D:\SteamLibrary\steamapps\common",
            r"d:/steamlibrary/STEAMAPPS/common/",
            r"D:\SteamLibrary\steamapps\workshop",
            r"D:\Valve",
            r"D:\Games",
            r"D:\XboxGames",
            r"C:\Program Files\Epic Games",
            r"F:\Telechargements du launcher",
        ] {
            assert!(!is_game_folder(path), "{path}");
        }
        let own = format!(r"D:\{} Games", hydra_brand::NAME);
        assert!(!is_game_folder(&own));
    }

    #[test]
    fn windows_and_user_folders_are_not_games() {
        for path in [
            r"C:\Windows",
            r"C:\Windows\System32\game",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\Users",
            r"C:\Users\Player",
            r"C:\Users\Player\Desktop",
            r"C:\Users\Player\Downloads",
            r"C:\Users\Player\OneDrive - Perso",
            r"C:\Users\Player\AppData\Local",
            // moved by the user, and a folder above it
            r"E:\Perso\Mes documents",
            r"E:\Perso",
        ] {
            assert!(!is_game_folder(path), "{path}");
        }
    }

    #[test]
    fn paths_windows_reads_differently_are_refused() {
        for path in [
            r"D:\Games\Foo\..",
            r"D:\Games\Foo\...",
            r"D:\Games\ ",
            r"D:\Games.",
            r"\\server\share\Foo",
            r"\\?\UNC\server\share\Foo",
            r"Games\Foo",
            "",
        ] {
            assert!(!is_game_folder(path), "{path}");
        }
    }

    #[test]
    fn a_games_own_folder_is_accepted() {
        for path in [
            r"D:\Games\Hollow Knight",
            r"D:\Cyberpunk 2077",
            r"D:\SteamLibrary\steamapps\common\Portal 2",
            r"C:\Program Files\Epic Games\Fortnite",
            r"C:\Users\Player\Desktop\Celeste",
        ] {
            assert!(is_game_folder(path), "{path}");
        }
    }

    #[test]
    fn launchers_are_known_by_record_and_place() {
        let environment = environment();
        let store = |path: &str| environment.store_of(Path::new(path));
        assert_eq!(
            store(r"D:\Valve\steamapps\common\A\a.exe"),
            Some(Store::Steam)
        );
        assert_eq!(
            store(r"G:\Old\steamapps\common\A\a.exe"),
            Some(Store::Steam)
        );
        assert_eq!(store(r"E:\Mes jeux\Witcher\w.exe"), Some(Store::Gog));
        assert_eq!(store(r"E:\Mes jeux\Witcher 3\w.exe"), None);
        assert_eq!(store(r"C:\XboxGames\Halo\Content\h.exe"), Some(Store::Xbox));
        assert_eq!(store(r"D:\Games\Celeste\Celeste.exe"), None);
    }

    #[test]
    fn a_neighbour_with_the_same_start_is_not_inside() {
        assert!(is_below(
            Path::new(r"D:\Games\Foo\a"),
            Path::new(r"d:/games/foo/")
        ));
        assert!(!is_below(
            Path::new(r"D:\Games\Foo 2"),
            Path::new(r"D:\Games\Foo")
        ));
        assert!(!is_below(
            Path::new(r"D:\Games\Foo"),
            Path::new(r"D:\Games\Foo")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn reads_uninstall_commands() {
        use windows::store_of_uninstaller as store;
        assert_eq!(
            store(
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=enUS --uid=wow"#
            ),
            Some(Store::BattleNet)
        );
        assert_eq!(store(r"D:\Games\Foo\unins000.exe"), None);
    }

    /// Real folders, in a temporary one.
    #[cfg(windows)]
    mod on_disk {
        use super::*;

        struct Folder(PathBuf);

        impl Folder {
            fn new() -> Self {
                let base = real_path(&std::env::temp_dir()).unwrap();
                let path = base.join(format!("storage-{}", uuid::Uuid::new_v4()));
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

        fn input(key: &str, program: Option<&Path>, download: Option<(&Path, &str)>) -> Input {
            let (shop, object_id) = key.split_once(':').unwrap();
            Input {
                key: key.into(),
                shop: shop.into(),
                object_id: object_id.into(),
                title: key.into(),
                image: None,
                executable: program.map(|p| p.to_string_lossy().into_owned()),
                download: download.map(|(root, name)| Download {
                    root: root.to_path_buf(),
                    name: name.into(),
                    epic: false,
                }),
            }
        }

        /// The mover takes the program's own folder.
        fn parent(program: &str) -> Option<PathBuf> {
            Path::new(program).parent().map(Path::to_path_buf)
        }

        fn find(inputs: &[Input], environment: &Environment) -> Vec<Game> {
            locate(inputs, environment, &parent)
        }

        #[test]
        fn a_download_can_be_removed_and_moved() {
            let disk = Folder::new();
            let program = disk.file(r"dl\Foo\foo.exe", 10);
            let root = disk.0.join("dl");
            let games = find(
                &[input("steam:1", Some(&program), Some((&root, "Foo")))],
                &Environment::default(),
            );
            assert_eq!(games.len(), 1);
            assert_eq!(games[0].path, root.join("Foo"));
            assert_eq!(games[0].uninstall, Some(Uninstall::Download));
            assert_eq!(games[0].relocate, Ok(root.join("Foo")));
        }

        #[test]
        fn a_game_from_elsewhere_is_never_deleted() {
            let disk = Folder::new();
            let program = disk.file(r"Foo\foo.exe", 10);
            let games = find(
                &[input("custom:1", Some(&program), None)],
                &Environment::default(),
            );
            assert_eq!(games[0].uninstall, None);
            assert_eq!(games[0].relocate, Ok(disk.0.join("Foo")));
        }

        #[test]
        fn an_installer_and_its_game_are_two_rows() {
            let disk = Folder::new();
            let program = disk.file(r"installed\Foo\foo.exe", 10);
            disk.file(r"dl\Foo Repack\setup.exe", 10);
            let root = disk.0.join("dl");
            let games = find(
                &[input(
                    "steam:1",
                    Some(&program),
                    Some((&root, "Foo Repack")),
                )],
                &Environment::default(),
            );
            assert_eq!(games.len(), 2);
            assert_eq!(games[0].uninstall, None);
            assert_eq!(games[0].relocate, Err(Blocked::Installer));
            assert_eq!(games[1].kind, Kind::Download);
            assert_eq!(games[1].uninstall, Some(Uninstall::Download));
        }

        #[test]
        fn a_download_name_cannot_leave_its_folder() {
            let disk = Folder::new();
            disk.file(r"dl\Foo\foo.exe", 10);
            let root = disk.0.join(r"dl\Foo");
            for name in ["", ".", "..", "...", r"..\Foo", r"C:\Windows"] {
                let games = find(
                    &[input("steam:1", None, Some((&root, name)))],
                    &Environment::default(),
                );
                assert!(games.is_empty(), "{name}");
            }
        }

        #[test]
        fn a_folder_with_two_games_is_left_alone() {
            let disk = Folder::new();
            let first = disk.file(r"dl\Pack\a.exe", 10);
            let second = disk.file(r"dl\Pack\Other\b.exe", 10);
            let root = disk.0.join("dl");
            let games = find(
                &[
                    input("steam:1", Some(&first), Some((&root, "Pack"))),
                    input("custom:2", Some(&second), None),
                ],
                &Environment::default(),
            );
            assert_eq!(games[0].uninstall, None);
            assert_eq!(games[0].relocate, Err(Blocked::Shared));
            assert!(games[1].nested && !games[0].nested);
        }

        #[test]
        fn launchers_keep_their_games() {
            let disk = Folder::new();
            let steam = disk.file(r"lib\steamapps\common\A\bin\a.exe", 10);
            let gog = disk.file(r"B\b.exe", 10);
            disk.file(r"B\goggame-1.info", 1);
            let library = disk.0.join("lib");
            let environment = Environment {
                steam_apps: vec![InstalledApp {
                    app_id: "10".into(),
                    name: None,
                    build_id: None,
                    install_directory: library.join(r"steamapps\common\A"),
                }],
                protected: vec![library.clone()],
                steam_libraries: vec![library.clone()],
                store_folders: Vec::new(),
            };
            let games = find(
                &[
                    // a Steam game stays Steam's even with a download record
                    input(
                        "steam:10",
                        Some(&steam),
                        Some((&library.join(r"steamapps\common"), "A")),
                    ),
                    input("custom:2", Some(&gog), None),
                ],
                &environment,
            );
            assert_eq!(games[0].path, library.join(r"steamapps\common\A"));
            assert_eq!(games[0].uninstall, Some(Uninstall::Steam("10".into())));
            assert_eq!(games[0].relocate, Err(Blocked::Launcher));
            assert_eq!(games[1].store, Some(Store::Gog));
            assert_eq!(games[1].uninstall, None);
            assert_eq!(games[1].relocate, Err(Blocked::Launcher));
        }

        #[test]
        fn a_program_folder_alone_is_not_moved() {
            let disk = Folder::new();
            let program = disk.file(r"Foo\bin\x64\foo.exe", 10);
            let games = find(
                &[input("custom:1", Some(&program), None)],
                &Environment::default(),
            );
            assert_eq!(games[0].path, disk.0.join("Foo"));
            assert_eq!(games[0].relocate, Err(Blocked::Folder));
        }

        #[test]
        fn measures_once_and_stops_when_cancelled() {
            let disk = Folder::new();
            disk.file("a.bin", 100);
            disk.file(r"sub\b.bin", 50);
            assert_eq!(measure(&disk.0, &AtomicBool::new(true)), None);
            assert_eq!(cached_size(&disk.0), None);
            let size = measure(&disk.0, &AtomicBool::new(false)).unwrap();
            assert_eq!((size.bytes, size.links), (150, false));
            disk.file("c.bin", 100);
            assert_eq!(measure(&disk.0, &AtomicBool::new(false)), Some(size));
        }

        #[test]
        fn links_are_not_followed() {
            let disk = Folder::new();
            disk.file(r"elsewhere\big.bin", 1000);
            disk.file(r"Foo\foo.exe", 10);
            // creating one needs Windows' developer mode
            if std::os::windows::fs::symlink_dir(
                disk.0.join("elsewhere"),
                disk.0.join(r"Foo\linked"),
            )
            .is_err()
            {
                return;
            }
            let size = measure(&disk.0.join("Foo"), &AtomicBool::new(false)).unwrap();
            assert_eq!((size.bytes, size.links), (10, true));
        }
    }
}
