//! pages/storage: each fixed drive as a line cut into its games, the rest and
//! the free space, then the games by size or by when they were played, with what can be done to
//! each: open its folder, move it, uninstall it.
//!
//! What may be done comes from `hydra_core::storage`. The actions are the
//! existing ones: the game mover (services/game_transfer.rs), the download
//! removal and Steam's uninstall. Each asks first, naming the game and its
//! folder, and looks at the disk again before it starts.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, EventEmitter, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, RenderImage, Rgba, SharedString, StatefulInteractiveElement, Styled,
    WeakEntity, Window, div, img, prelude::*, px, relative, svg,
};
use hydra_core::library::Presentation;
use hydra_core::repacks::Downloader;
use hydra_core::storage::{self, Blocked, Drive, Environment, Game, Input, Kind, Size, Uninstall};
use hydra_db::keys;
use hydra_downloads::layout;
use hydra_downloads::transfer::Failure;
use serde_json::{Map, Value};

use crate::app::{self, tr, tr_with};
use crate::assets::icon;
use crate::components::focus;
use crate::components::modal::{self, Confirm};
use crate::components::painted_line::{Piece, painted_line};
use crate::components::{ButtonTheme, ScrollArea, button, toast};
use crate::data::format_bytes;
use crate::nav::NavEvent;
use crate::services::{deleting, downloads, game_transfer, games};
use crate::theme::{self, hex, white};
use crate::{shell, ui_thread};

const THUMB: (f32, f32) = (86., 40.);
const ICON: f32 = 28.;
/// A game's row.
const ROW: f32 = 60.;
/// A drive's line.
const LINE: f32 = 34.;
/// The most games with a piece of their own on a line.
const NAMED: usize = 10;

thread_local! {
    /// The games an action is checking or moving, also once the page is left.
    static PENDING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

struct Row {
    game: Game,
    size: Option<Size>,
}

impl Row {
    fn bytes(&self) -> u64 {
        self.size.map_or(0, |size| size.bytes)
    }
}

pub struct StoragePage {
    scroll: ScrollArea,
    drives: Vec<Drive>,
    rows: Vec<Row>,
    /// The game a piece of a drive's line was clicked for.
    lit: Option<String>,
    /// What wasn't played for long comes first, not what is large.
    rarely: bool,
    /// Each game's play time (ms) and when it was last played (ms).
    played: HashMap<String, (f64, Option<i64>)>,
    /// Each game's icon.
    icons: HashMap<String, String>,
    /// Each cover's colour (`None`: being read, or unreadable).
    colors: HashMap<String, Option<Rgba>>,
    /// The colour of each game with a piece of its own on a drive's line.
    pieces: HashMap<String, Rgba>,
    /// The row whose destinations are shown.
    picking: Option<String>,
    /// The library the page last looked at, and what storage needs of it.
    library: Option<Rc<Vec<Presentation>>>,
    inputs: Vec<Input>,
    loaded: bool,
    /// The drives whose games are being measured.
    measuring: usize,
    /// Stops the scan's threads.
    cancel: Arc<AtomicBool>,
    /// Bumped with each scan: an older one's answers are dropped.
    generation: u64,
    images: HashMap<String, Option<Arc<RenderImage>>>,
    _games: Option<gpui::Subscription>,
}

impl EventEmitter<NavEvent> for StoragePage {}

// ---- what is on the disks --------------------------------------------------

/// The library's games, as storage needs them.
fn inputs(library: &[Presentation]) -> Vec<Input> {
    let mut seen = HashSet::new();
    library
        .iter()
        .flat_map(|group| &group.members)
        .filter(|member| seen.insert(member.identity_key()))
        .map(|member| {
            let text = |key: &str| {
                member
                    .str(key)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            let download = member.download().and_then(|download| {
                let field = |key: &str| {
                    download
                        .get(key)
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                };
                Some(storage::Download {
                    root: PathBuf::from(field("downloadPath")?),
                    name: field("folderName")?.to_string(),
                    epic: download.get("downloader").and_then(Value::as_i64)
                        == Some(Downloader::Epic as i64),
                })
            });
            Input {
                key: member.identity_key(),
                shop: member.shop().to_string(),
                object_id: member.object_id().to_string(),
                title: member.title().to_string(),
                image: text("customCoverImageUrl")
                    .or_else(|| text("libraryImageUrl"))
                    .or_else(|| text("coverImageUrl")),
                executable: member.executable_path().map(str::to_string),
                download,
            }
        })
        .collect()
}

/// The folder the game mover takes for a program.
fn mover_root(program: &str) -> Option<PathBuf> {
    hydra_cloud_save::game_root::find_game_root_from_exe(program).map(PathBuf::from)
}

/// The games' files. Reads the disk: on a worker.
fn locate(inputs: &[Input], downloads_folder: Option<PathBuf>) -> Vec<Game> {
    let mut roots: Vec<PathBuf> = inputs
        .iter()
        .filter_map(|input| input.download.as_ref())
        .map(|download| download.root.clone())
        .collect();
    roots.extend(downloads_folder);
    roots.sort();
    roots.dedup();
    storage::locate(inputs, &Environment::read(roots), &mover_root)
}

/// Looks for the files the game runs from (on a worker).
pub(crate) fn installed_files(key: &str) -> impl FnOnce() -> Option<Game> + Send + 'static {
    let inputs = inputs(&app::library());
    let downloads_folder = downloads_folder();
    let key = key.to_string();
    move || {
        locate(&inputs, downloads_folder)
            .into_iter()
            .find(|game| game.key == key && game.kind == Kind::Installed)
    }
}

/// Looks for the folder a move of the game may take, by this page's own
/// rules (on a worker). Its files are read again: a link may be new.
pub(crate) fn movable_folder(key: &str) -> impl FnOnce() -> Option<PathBuf> + Send + 'static {
    let inputs = inputs(&app::library());
    let downloads_folder = downloads_folder();
    let key = key.to_string();
    move || {
        let folder = locate(&inputs, downloads_folder)
            .into_iter()
            .find(|game| game.key == key && game.kind == Kind::Installed)?
            .relocate
            .ok()?;
        storage::forget_size(&folder);
        let size = storage::measure(&folder, &AtomicBool::new(false))?;
        (!size.links).then_some(folder)
    }
}

/// The installed games' sizes by key, as this page measures them (on a
/// worker; what was measured this session isn't read again).
pub(crate) fn installed_sizes() -> impl FnOnce() -> HashMap<String, u64> + Send + 'static {
    let inputs = inputs(&app::library());
    let downloads_folder = downloads_folder();
    move || {
        let never = AtomicBool::new(false);
        locate(&inputs, downloads_folder)
            .into_iter()
            .filter(|game| game.kind == Kind::Installed)
            .filter_map(|game| {
                let size = storage::measure(game.measured.as_deref()?, &never)?;
                Some((game.key, size.bytes))
            })
            .collect()
    }
}

/// Where an installed game is.
pub(crate) struct Place {
    /// The launcher that surely installed it.
    pub store: Option<String>,
    /// Its own folder, when that is known.
    pub folder: Option<PathBuf>,
}

/// The installed games' places, by key (on a worker; it reads no sizes).
pub(crate) fn installed_places() -> impl FnOnce() -> HashMap<String, Place> + Send + 'static {
    let inputs = inputs(&app::library());
    let downloads_folder = downloads_folder();
    move || {
        locate(&inputs, downloads_folder)
            .into_iter()
            .filter(|game| game.kind == Kind::Installed)
            .map(|game| {
                let store = game.store.filter(|_| game.store_certain);
                let place = Place {
                    store: store.map(|store| store.name().to_string()),
                    folder: game.measured,
                };
                (game.key, place)
            })
            .collect()
    }
}

/// The launchers of the installed games that surely have one, by key.
pub(crate) fn installed_stores() -> impl FnOnce() -> HashMap<String, String> + Send + 'static {
    let places = installed_places();
    move || {
        places()
            .into_iter()
            .filter_map(|(key, place)| Some((key, place.store?)))
            .collect()
    }
}

/// The folder downloads go to by default, if one was chosen.
fn downloads_folder() -> Option<PathBuf> {
    app::preferences()
        .get("downloadsPath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

// ---- the actions -----------------------------------------------------------

/// Why nothing can be done to the game now (a message's key), if so.
fn busy(game: &Game, moving: bool, cx: &App) -> Option<&'static str> {
    if games::is_running(&game.key, cx) {
        return Some("storage.busy_running");
    }
    if deleting::is_deleting(&game.key)
        || game_transfer::state(&game.shop, &game.object_id).is_some()
    {
        return Some("storage.busy_working");
    }
    let download = layout::get(&app::db(), &game.key)?;
    let seeding = layout::status(&download) == "seeding"
        || downloads::state(cx).is_some_and(|state| state.read(cx).seeding.contains(&game.key));
    if layout::is_active_like(&download)
        || layout::is_queued(&download)
        || (moving && layout::is_paused(&download))
    {
        Some("storage.busy_downloading")
    } else if moving && seeding {
        Some("storage.busy_seeding")
    } else {
        None
    }
}

/// Looks at the disk again: `then` learns whether the game is still where the
/// page showed it with the same actions, and gets the drives as they are now.
fn recheck(
    game: &Game,
    cx: &mut App,
    then: impl FnOnce(bool, Vec<Drive>, &mut App) + Send + 'static,
) {
    // the record, in case the library on screen is behind
    let record: Option<Map<String, Value>> = app::db().get_in(keys::GAMES, &game.key);
    let executable = record
        .as_ref()
        .and_then(|record| record.get("executablePath"))
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let program_changed = game.executable.is_some() && executable != game.executable;
    // the removal deletes what the download's record says now
    let download_changed = game.uninstall == Some(Uninstall::Download)
        && layout::get(&app::db(), &game.key)
            .as_ref()
            .and_then(hydra_downloads::removal::folder_path)
            .as_ref()
            != Some(&game.path);
    if program_changed || download_changed {
        then(false, Vec::new(), cx);
        return;
    }
    let (game, inputs, folder) = (game.clone(), inputs(&app::library()), downloads_folder());
    ui_thread::spawn(
        "storage-check",
        move || {
            let same = locate(&inputs, folder).iter().any(|now| {
                now.id == game.id
                    && now.path == game.path
                    && now.measured == game.measured
                    && now.uninstall == game.uninstall
                    && now.relocate == game.relocate
            });
            (same, storage::drives())
        },
        move |(same, drives), cx| then(same, drives, cx),
    );
}

/// Marks the game as taken by an action; false when one has it already.
fn begin(key: &str, cx: &mut App) -> bool {
    let added = PENDING.with(|p| p.borrow_mut().insert(key.to_string()));
    cx.refresh_windows();
    added
}

fn end(key: &str, cx: &mut App) {
    PENDING.with(|p| p.borrow_mut().remove(key));
    cx.refresh_windows();
}

fn is_pending(key: &str) -> bool {
    PENDING.with(|p| p.borrow().contains(key))
}

/// "X will move from A to B", then the move.
fn confirm_move(
    game: Game,
    from: PathBuf,
    size: u64,
    drive: char,
    page: WeakEntity<StoragePage>,
    cx: &mut App,
) {
    if let Some(reason) = busy(&game, true, cx) {
        toast::error(tr(reason), cx);
        return;
    }
    let parent = format!("{drive}:\\{} Games", hydra_brand::NAME);
    let target = Path::new(&parent).join(from.file_name().unwrap_or_default());
    let mut description = tr_with(
        "storage.move_description",
        &[
            ("game", game.title.clone().into()),
            ("from", from.to_string_lossy().into_owned().into()),
            ("to", target.to_string_lossy().into_owned().into()),
        ],
    )
    .to_string();
    if from != game.path {
        description.push(' ');
        description.push_str(&tr_with(
            "storage.move_rest_stays",
            &[("folder", game.path.to_string_lossy().into_owned().into())],
        ));
    } else if game.uninstall.is_none() {
        description.push(' ');
        description.push_str(&tr("storage.move_shortcuts"));
    }
    modal::confirm(
        Confirm::new(
            tr_with("storage.move_title", &[("game", game.title.clone().into())]),
            description.into(),
            tr("storage.move"),
            tr("storage.cancel"),
            false,
            move |_, cx| start_move(game, from, size, drive, parent, page, cx),
        ),
        cx,
    );
}

fn start_move(
    game: Game,
    from: PathBuf,
    size: u64,
    drive: char,
    parent: String,
    page: WeakEntity<StoragePage>,
    cx: &mut App,
) {
    if !begin(&game.key, cx) {
        return;
    }
    let checked = game.clone();
    recheck(&checked, cx, move |same, drives, cx| {
        if !same {
            end(&game.key, cx);
            toast::error(tr("storage.changed"), cx);
            return;
        }
        if let Some(reason) = busy(&game, true, cx) {
            end(&game.key, cx);
            toast::error(tr(reason), cx);
            return;
        }
        // the mover only checks a destination folder that exists already
        let has_room = drives
            .iter()
            .any(|now| now.letter == drive && now.free > size);
        if !has_room {
            end(&game.key, cx);
            toast::error(tr("storage.not_enough_space"), cx);
            return;
        }
        let title = game.title.clone();
        game_transfer::start(
            &game.shop,
            &game.object_id,
            parent,
            cx,
            move |result, cx| {
                end(&game.key, cx);
                storage::forget_size(&from);
                storage::forget_size(&game.path);
                match result {
                    Ok(_) => toast::show(
                        toast::Kind::Success,
                        tr("game_details.transfer_complete"),
                        Some(tr_with(
                            "game_details.transfer_complete_description",
                            &[("game", title.into())],
                        )),
                        toast::DEFAULT_MS,
                        cx,
                    ),
                    Err(failure) => {
                        let (title, message) = failure_text(&failure);
                        toast::show(toast::Kind::Error, title, message, toast::DEFAULT_MS, cx);
                    }
                }
                let _ = page.update(cx, |page, cx| page.scan(cx));
            },
        );
    });
}

/// A failed move's message, as the game options word it.
fn failure_text(failure: &Failure) -> (SharedString, Option<SharedString>) {
    let t = |key: &str| tr(&format!("game_details.{key}"));
    match failure {
        Failure::Cancelled => (t("transfer_cancelled"), None),
        Failure::Busy => (t("transfer_busy"), None),
        Failure::NotEnoughSpace { needed, available } => (
            t("transfer_not_enough_space"),
            Some(tr_with(
                "game_details.not_enough_space_detail",
                &[
                    ("needed", format_bytes(*needed as f64).into()),
                    ("available", format_bytes(*available as f64).into()),
                ],
            )),
        ),
        Failure::SameFolder => (t("transfer_same_folder"), None),
        Failure::InsideSource => (t("transfer_destination_inside_source"), None),
        Failure::DestinationExists => (t("transfer_destination_exists"), None),
        Failure::DestinationUnavailable => (t("transfer_destination_unavailable"), None),
        Failure::RootNotFound => (t("transfer_root_not_found"), None),
        Failure::GameNotFound => (t("transfer_game_not_found"), None),
        Failure::DatabaseUpdate => (t("transfer_failed"), Some(t("transfer_db_update_failed"))),
        Failure::Other(_) => (t("transfer_failed"), None),
    }
}

fn confirm_cancel_move(shop: String, object_id: String, cx: &mut App) {
    modal::confirm(
        Confirm::new(
            tr("game_details.transfer_cancel_title"),
            tr("game_details.transfer_cancel_description"),
            tr("game_details.transfer_cancel_confirm"),
            tr("game_details.transfer_continue"),
            true,
            move |_, _| game_transfer::cancel(&shop, &object_id),
        ),
        cx,
    );
}

/// The uninstall's confirmation, naming the game and its folder.
fn confirm_uninstall(game: Game, page: WeakEntity<StoragePage>, cx: &mut App) {
    let Some(uninstall) = game.uninstall.clone() else {
        return;
    };
    if let Some(reason) = busy(&game, false, cx) {
        toast::error(tr(reason), cx);
        return;
    }
    let from_steam = matches!(uninstall, Uninstall::Steam(_));
    let has_archive =
        !from_steam && hydra_downloads::removal::has_source_archive(&app::db(), &game.key);
    // the files a setup came with: the game itself stays
    let leftovers = game.kind != Kind::Installed;
    let description = tr_with(
        if from_steam {
            "storage.uninstall_steam_description"
        } else if leftovers {
            "storage.delete_files_description"
        } else {
            "storage.uninstall_description"
        },
        &[
            ("game", game.title.clone().into()),
            ("folder", game.path.to_string_lossy().into_owned().into()),
        ],
    );
    modal::confirm(
        Confirm {
            title: tr_with(
                if leftovers {
                    "storage.delete_files_title"
                } else {
                    "storage.uninstall_title"
                },
                &[("game", game.title.clone().into())],
            ),
            description,
            confirm_label: tr(if leftovers {
                "storage.delete_files"
            } else {
                "storage.uninstall"
            }),
            cancel_label: tr("storage.cancel"),
            danger: true,
            delete_layout: true,
            note: None,
            link: None,
            checkbox: has_archive.then(|| tr("downloads.delete_source_archive")),
            checkbox_hint: None,
            require_checkbox: false,
            keep_open: false,
            pinned: false,
            on_cancel: None,
            on_confirm: Box::new(move |checked, _, cx| {
                if !begin(&game.key, cx) {
                    return;
                }
                let checked_game = game.clone();
                recheck(&checked_game, cx, move |same, _, cx| {
                    end(&game.key, cx);
                    if !same {
                        toast::error(tr("storage.changed"), cx);
                        return;
                    }
                    if let Some(reason) = busy(&game, false, cx) {
                        toast::error(tr(reason), cx);
                        return;
                    }
                    match uninstall {
                        // Steam asks again, then removes the files itself
                        Uninstall::Steam(app_id) => {
                            crate::game::option_actions::request_steam_uninstall(&app_id, cx)
                        }
                        Uninstall::Download => {
                            remove_download(game, has_archive && checked, page, cx)
                        }
                    }
                });
            }),
        },
        cx,
    );
}

/// The Downloads page's removal: the downloaded files and their record.
fn remove_download(game: Game, delete_archive: bool, page: WeakEntity<StoragePage>, cx: &mut App) {
    if !deleting::begin(&game.key, cx) {
        return;
    }
    let key = game.key.clone();
    let remove = crate::services::epic::removal(&key, delete_archive);
    ui_thread::spawn(
        "storage-uninstall",
        move || remove(&app::db()),
        move |result, cx| {
            deleting::end(&game.key, cx);
            storage::forget_size(&game.path);
            if let Err(error) = result {
                log::error!("Failed to remove files: {error}");
                toast::error(tr("game_details.remove_files_failed"), cx);
            }
            downloads::touch(cx);
            shell::reload_library(cx);
            let _ = page.update(cx, |page, cx| page.scan(cx));
        },
    );
}

/// Steam's own page for its libraries, where it moves its games.
fn open_steam_storage() {
    ui_thread::spawn(
        "steam-storage",
        || crate::services::checkout::open_external_checked("steam://settings/storage"),
        |opened: Result<(), String>, cx| {
            if let Err(error) = opened {
                log::error!("[steam] the storage settings didn't open: {error}");
                toast::error(tr("game_details.steam_uninstall_failed"), cx);
            }
        },
    );
}

/// A long path keeps its drive and its end, the part that names the game.
fn short_path(path: &Path) -> String {
    const LIMIT: usize = 46;
    let full = path.to_string_lossy().into_owned();
    if full.chars().count() <= LIMIT {
        return full;
    }
    let mut end: Vec<char> = full.chars().rev().take(LIMIT - 5).collect();
    end.reverse();
    let start: String = full.chars().take(3).collect();
    format!("{start}…{}", end.into_iter().collect::<String>())
}

// ---- the page --------------------------------------------------------------

impl StoragePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        StoragePage {
            scroll: ScrollArea::new().with_end_space(),
            drives: Vec::new(),
            rows: Vec::new(),
            lit: None,
            rarely: false,
            played: HashMap::new(),
            icons: HashMap::new(),
            colors: HashMap::new(),
            pieces: HashMap::new(),
            picking: None,
            library: None,
            inputs: Vec::new(),
            loaded: false,
            measuring: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            generation: 0,
            images: HashMap::new(),
            // a running game can't be moved or removed
            _games: games::entity(cx).map(|games| cx.observe(&games, |_, _, cx| cx.notify())),
        }
    }

    /// The page was left: the scan stops and the images go. Coming back scans
    /// again; the sizes already measured are kept.
    pub fn release(&mut self, window: &mut Window) {
        self.cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        self.measuring = 0;
        self.picking = None;
        self.library = None;
        for (_, image) in self.images.drain() {
            if let Some(image) = image {
                let _ = window.drop_image(image);
            }
        }
    }

    /// Scans when the page opens and when the library's games changed.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let library = app::library();
        if self
            .library
            .as_ref()
            .is_some_and(|shown| Rc::ptr_eq(shown, &library))
        {
            return;
        }
        let first = self.library.is_none();
        let inputs = inputs(&library);
        self.icons = library
            .iter()
            .flat_map(|group| &group.members)
            .filter_map(|game| {
                let icon = game.str("iconUrl").filter(|url| !url.is_empty())?;
                Some((game.identity_key(), icon.to_string()))
            })
            .collect();
        self.played = library
            .iter()
            .flat_map(|group| &group.members)
            .map(|game| {
                let last = game
                    .str("lastTimePlayed")
                    .and_then(hydra_core::library::parse_iso_millis);
                (game.identity_key(), (game.displayed_play_time(), last))
            })
            .collect();
        self.library = Some(library);
        if first || inputs != self.inputs {
            self.inputs = inputs;
            self.scan(cx);
        }
    }

    /// Finds the games on a worker, then measures them.
    fn scan(&mut self, cx: &mut Context<Self>) {
        // left meanwhile: the next visit scans
        if self.library.is_none() {
            return;
        }
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation += 1;
        self.measuring = 0;
        let generation = self.generation;
        let (inputs, folder) = (self.inputs.clone(), downloads_folder());
        let page = cx.entity().downgrade();
        ui_thread::spawn(
            "storage-scan",
            move || {
                let rows: Vec<Row> = locate(&inputs, folder)
                    .into_iter()
                    .map(|game| Row {
                        size: game.measured.as_deref().and_then(storage::cached_size),
                        game,
                    })
                    .collect();
                (storage::drives(), rows)
            },
            move |(drives, rows), cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.generation != generation {
                        return;
                    }
                    page.drives = drives;
                    page.rows = rows;
                    page.loaded = true;
                    page.sort();
                    page.measure(cx);
                    cx.notify();
                });
            },
        );
    }

    /// Measures the folders without a size, one thread per drive.
    fn measure(&mut self, cx: &mut Context<Self>) {
        let mut by_drive: HashMap<char, Vec<(String, PathBuf)>> = HashMap::new();
        for row in self.rows.iter().filter(|row| row.size.is_none()) {
            if let Some(folder) = &row.game.measured {
                by_drive
                    .entry(row.game.drive)
                    .or_default()
                    .push((row.game.id.clone(), folder.clone()));
            }
        }
        self.measuring = by_drive.len();
        let generation = self.generation;
        for folders in by_drive.into_values() {
            let cancel = self.cancel.clone();
            let page = cx.entity().downgrade();
            let done = page.clone();
            ui_thread::spawn(
                "storage-sizes",
                move || {
                    for (id, folder) in folders {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let Some(size) = storage::measure(&folder, &cancel) else {
                            continue;
                        };
                        let page = page.clone();
                        ui_thread::invoke(move |cx| {
                            let _ = page.update(cx, |page, cx| {
                                if page.generation == generation
                                    && let Some(row) =
                                        page.rows.iter_mut().find(|row| row.game.id == id)
                                {
                                    row.size = Some(size);
                                    page.sort();
                                    cx.notify();
                                }
                            });
                        });
                    }
                },
                move |(), cx| {
                    let _ = done.update(cx, |page, cx| {
                        if page.generation == generation {
                            page.measuring = page.measuring.saturating_sub(1);
                            cx.notify();
                        }
                    });
                },
            );
        }
    }

    /// The largest first, or the ones played longest ago first; the ones without
    /// a size last.
    fn sort(&mut self) {
        let last = |row: &Row| {
            self.played
                .get(&row.game.key)
                .and_then(|p| p.1)
                .unwrap_or(0)
        };
        self.rows.sort_by(|a, b| {
            let rarely = if self.rarely {
                last(a).cmp(&last(b))
            } else {
                std::cmp::Ordering::Equal
            };
            rarely
                .then_with(|| b.bytes().cmp(&a.bytes()))
                .then_with(|| a.game.title.cmp(&b.game.title))
                .then_with(|| a.game.id.cmp(&b.game.id))
        });
    }

    /// The game's art cropped to its box, requested once.
    fn thumb(
        &mut self,
        url: Option<&str>,
        size: (f32, f32),
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let url = url?;
        if let Some(image) = self.images.get(url) {
            return image.clone();
        }
        self.images.insert(url.to_string(), None);
        let scale = app::scale();
        let (w, h) = ((size.0 * scale) as u32, (size.1 * scale) as u32);
        let key = url.to_string();
        let page = cx.entity().downgrade();
        crate::images::load_processed(
            url.to_string(),
            move |img| {
                img.resize_to_fill(w.max(1), h.max(1), image::imageops::FilterType::CatmullRom)
                    .to_rgba8()
            },
            move |image, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.images.insert(key, Some(image));
                    cx.notify();
                });
            },
        );
        None
    }

    /// The colour of a game's cover, read once.
    fn color(&mut self, url: Option<String>, cx: &mut Context<Self>) -> Rgba {
        const UNREAD: u32 = 0x555555;
        let Some(url) = url else {
            return hex(UNREAD);
        };
        if let Some(color) = self.colors.get(&url) {
            return color.unwrap_or_else(|| hex(UNREAD));
        }
        self.colors.insert(url.clone(), None);
        let page = cx.entity().downgrade();
        let from = url.clone();
        ui_thread::spawn(
            "storage-colour",
            move || crate::library::lead::cover_color(&from),
            move |color, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.colors.insert(url, color);
                    cx.notify();
                });
            },
        );
        hex(UNREAD)
    }

    /// Shows a game's row: lit, and scrolled to.
    fn light(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lit = Some(id.to_string());
        let at = self
            .rows
            .iter()
            .position(|row| row.game.id == id)
            .unwrap_or(0);
        let list = self.scroll.content_height() - 24.0 - self.rows.len() as f32 * (ROW + 1.0);
        let middle = list + at as f32 * (ROW + 1.0) - self.scroll.viewport_height() / 2.0;
        self.scroll.glide_to(middle.max(0.0), 300.0);
        cx.notify();
    }

    /// A drive: its name and free space over a line cut into its games.
    fn drive_line(&mut self, index: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        const IDS: [&str; 6] = [
            "drive-0", "drive-1", "drive-2", "drive-3", "drive-4", "drive-5",
        ];
        let drive = self.drives[index].clone();
        let mut games: Vec<(String, String, Option<String>, u64)> = self
            .rows
            .iter()
            .filter(|row| row.game.drive == drive.letter && !row.game.nested && row.bytes() > 0)
            .map(|row| {
                let game = &row.game;
                let art = game
                    .image
                    .clone()
                    .or_else(|| self.icons.get(&game.key).cloned());
                (game.id.clone(), game.title.clone(), art, row.bytes())
            })
            .collect();
        games.sort_by_key(|game| std::cmp::Reverse(game.3));
        let all: u64 = games.iter().map(|game| game.3).sum();
        // a piece too thin to point at joins the others
        let least = drive.total / 100;
        let own = games
            .iter()
            .take_while(|game| game.3 >= least)
            .count()
            .min(NAMED);
        let rest: u64 = games[own..].iter().map(|game| game.3).sum();
        let mut pieces = Vec::new();
        for (id, title, image, bytes) in games[..own].iter().cloned() {
            let color = self.color(image, cx);
            self.pieces.insert(id.clone(), color);
            let page = cx.entity().downgrade();
            pieces.push(Piece {
                tip: format!("{title}: {}", format_bytes(bytes as f64)).into(),
                label: title.into(),
                amount: bytes as f64,
                color,
                on_click: Some(Rc::new(move |_, cx| {
                    let _ = page.update(cx, |page, cx| page.light(&id, cx));
                })),
            });
        }
        let mut plain = |label: SharedString, bytes: u64, color: Rgba| {
            if bytes > 0 {
                pieces.push(Piece {
                    tip: format!("{label}: {}", format_bytes(bytes as f64)).into(),
                    label,
                    amount: bytes as f64,
                    color,
                    on_click: None,
                });
            }
        };
        plain(
            tr_with(
                "library.other_games",
                &[("count", (games.len() - own).to_string().into())],
            ),
            rest,
            hex(0x6a6a6a),
        );
        plain(
            tr("storage.other"),
            drive.used().saturating_sub(all),
            hex(0x3a3a3a),
        );
        plain(tr("storage.free"), drive.free, hex(0x191919));
        let name = if drive.label.is_empty() {
            format!("{}:", drive.letter)
        } else {
            format!("{}:  ({})", drive.letter, drive.label)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        one_line(name)
                            .text_size(px(18.))
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(hex(theme::BODY))
                            .child(tr_with(
                                "storage.free_of",
                                &[
                                    ("free", format_bytes(drive.free as f64).into()),
                                    ("total", format_bytes(drive.total as f64).into()),
                                ],
                            )),
                    ),
            )
            .child(painted_line(
                IDS[index.min(IDS.len() - 1)],
                &pieces,
                width,
                LINE,
            ))
            .into_any_element()
    }

    /// The choice of what comes first.
    fn orders(&self, cx: &mut Context<Self>) -> AnyElement {
        let order = |id: &'static str, rarely: bool, label: &'static str| {
            let on = self.rarely == rarely;
            div()
                .id(id)
                .h(px(32.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(crate::components::key::CORNER))
                .cursor_pointer()
                .text_color(hex(if on { theme::MUTED } else { theme::BODY }))
                .when(on, |d| d.bg(crate::palette::selected()))
                .when(!on, |d| d.hover(|s| s.bg(white(0.06))))
                .map(focus::keyboard_button)
                .on_click(cx.listener(move |page: &mut StoragePage, _, _, cx| {
                    page.rarely = rarely;
                    page.lit = None;
                    page.sort();
                    cx.notify();
                }))
                .child(tr(label))
        };
        div()
            .flex()
            .gap(px(4.))
            .child(order("storage-by-size", false, "storage.biggest"))
            .child(order("storage-by-play", true, "storage.not_played"))
            .into_any_element()
    }

    fn row(&mut self, index: usize, position: usize, cx: &mut Context<Self>) -> AnyElement {
        let image = self.rows[index].game.image.clone();
        let art = self.thumb(image.as_deref(), THUMB, cx);
        // a game without a picture shows its icon
        let small = match image {
            Some(_) => None,
            None => {
                let url = self.icons.get(&self.rows[index].game.key).cloned();
                self.thumb(url.as_deref(), (ICON, ICON), cx)
            }
        };
        let row = &self.rows[index];
        let game = &row.game;
        let transfer = game_transfer::state(&game.shop, &game.object_id)
            .filter(|state| state.transferring() && game.kind == Kind::Installed);
        let locked = transfer.is_some()
            || is_pending(&game.key)
            || deleting::is_deleting(&game.key)
            || game_transfer::state(&game.shop, &game.object_id).is_some()
            || games::is_running(&game.key, cx);
        let has_links = row.size.is_some_and(|size| size.links);
        let size: SharedString = match row.size {
            Some(size) => format_bytes(size.bytes as f64).into(),
            None if game.measured.is_some() && self.measuring > 0 => tr("storage.calculating"),
            None => tr("storage.unknown_size"),
        };
        let hint = hint(game, has_links);
        let picking = self.picking.as_deref() == Some(game.id.as_str());
        // a move needs the size, to know that it fits
        let movable = game
            .relocate
            .as_ref()
            .ok()
            .filter(|_| !has_links)
            .zip(row.size)
            .map(|(from, size)| (from.clone(), size.bytes));
        let i18n = app::i18n();
        let (time, last) = self.played.get(&game.key).copied().unwrap_or_default();
        let played: SharedString = match last {
            Some(at) => format!(
                "{}  ·  {}",
                crate::data::format_play_time(&i18n, time, false),
                crate::library::lead::time_ago(at)
            )
            .into(),
            None if time >= 60_000.0 => crate::data::format_play_time(&i18n, time, false).into(),
            None => tr("storage.never_played"),
        };
        let info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(
                one_line(game.title.clone())
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hex(theme::MUTED)),
            )
            .child(
                one_line(match hint {
                    Some(hint) => format!("{played}  ·  {hint}").into(),
                    None => played,
                })
                .text_size(px(theme::HINT_SIZE))
                .text_color(hex(theme::BODY)),
            );
        let open = {
            let path = game.path.clone();
            let tip = format!("{}\n{}", tr("storage.open_folder"), short_path(&game.path));
            crate::components::tooltip::attach(
                div()
                    .id(("storage-open", position))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(crate::components::key::CORNER))
                    .cursor_pointer()
                    .hover(|s| s.bg(white(0.08)))
                    .map(focus::keyboard_button)
                    .on_click(move |_, _, _| crate::game::options::reveal(&path))
                    .child(
                        svg()
                            .path(icon("folder-open-14"))
                            .size(px(16.))
                            .text_color(hex(theme::BODY)),
                    ),
                format!("storage-open-{position}"),
                tip,
                crate::components::tooltip::Place::Top,
            )
        };
        let move_button = (game.relocate.is_ok() && !has_links).then(|| {
            let id = game.id.clone();
            button(("storage-move", position), ButtonTheme::Outline)
                .small(true)
                .disabled(locked || movable.is_none())
                .label(tr("storage.move"))
                .on_click(cx.listener(move |page: &mut StoragePage, _, _, cx| {
                    page.picking = if page.picking.as_deref() == Some(id.as_str()) {
                        None
                    } else {
                        Some(id.clone())
                    };
                    cx.notify();
                }))
        });
        let uninstall = game.uninstall.is_some().then(|| {
            let game = game.clone();
            button(("storage-uninstall", position), ButtonTheme::Outline)
                .small(true)
                .disabled(locked)
                .label(tr(if game.kind == Kind::Installed {
                    "storage.uninstall"
                } else {
                    "storage.delete_files"
                }))
                .on_click(cx.listener(move |_: &mut StoragePage, _, _, cx| {
                    let page = cx.entity().downgrade();
                    confirm_uninstall(game.clone(), page, cx);
                }))
        });
        let destinations = movable
            .filter(|_| picking && !locked)
            .map(|(from, bytes)| self.destinations(game, from, bytes, position, cx));
        let progress = transfer.map(|state| moving(game, state.progress, position));
        let lit = self.lit.as_deref() == Some(game.id.as_str());
        // the same colour as its piece of the drive's line
        let mark = self.pieces.get(&game.id).copied();
        let letter = (self.drives.len() > 1).then(|| {
            div()
                .w(px(28.))
                .flex_none()
                .text_color(hex(theme::BODY))
                .child(format!("{}:", game.drive))
        });
        div()
            .w_full()
            .px(px(12.))
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(white(0.06))
            .rounded(px(4.))
            .when(lit, |d| d.bg(crate::palette::selected()))
            .child(
                div()
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(4.))
                            .h(px(THUMB.1))
                            .flex_none()
                            .when_some(mark, |d, color| d.bg(color)),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(THUMB.0))
                            .h(px(THUMB.1))
                            .flex_none()
                            .rounded(px(4.))
                            .overflow_hidden()
                            .bg(white(0.06))
                            .when(art.is_none(), |d| {
                                d.flex().items_center().justify_center().child(match small {
                                    Some(small) => {
                                        img(small).size(px(ICON)).rounded(px(4.)).into_any_element()
                                    }
                                    None => svg()
                                        .path(icon("gamepad-2"))
                                        .size(px(20.))
                                        .text_color(hex(theme::SUBTLE))
                                        .into_any_element(),
                                })
                            })
                            .children(art.map(|art| {
                                img(art)
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .rounded(px(4.))
                                    .object_fit(gpui::ObjectFit::Cover)
                            })),
                    )
                    .child(info)
                    .children(letter)
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .child(size),
                    )
                    .child(
                        div()
                            .w(px(196.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .children(move_button)
                            .children(uninstall)
                            .child(open),
                    ),
            )
            .children(destinations.map(|d| div().pb(px(12.)).child(d)))
            .children(progress.map(|p| div().pb(px(12.)).child(p)))
            .into_any_element()
    }

    /// "Move to": a button per other drive.
    fn destinations(
        &self,
        game: &Game,
        from: PathBuf,
        bytes: u64,
        position: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drives: Vec<AnyElement> = self
            .drives
            .iter()
            .filter(|drive| drive.letter != game.drive)
            .enumerate()
            .map(|(i, drive)| {
                let letter = drive.letter;
                let fits = drive.free > bytes;
                let (game, from) = (game.clone(), from.clone());
                let label = if fits {
                    tr_with(
                        "storage.drive_free",
                        &[
                            ("drive", format!("{letter}:").into()),
                            ("free", format_bytes(drive.free as f64).into()),
                        ],
                    )
                } else {
                    tr_with(
                        "storage.drive_full",
                        &[("drive", format!("{letter}:").into())],
                    )
                };
                button(("storage-to", position * 32 + i), ButtonTheme::Outline)
                    .small(true)
                    .disabled(!fits)
                    .label(label)
                    .on_click(cx.listener(move |_: &mut StoragePage, _, _, cx| {
                        let page = cx.entity().downgrade();
                        confirm_move(game.clone(), from.clone(), bytes, letter, page, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let text = if drives.is_empty() {
            tr("storage.no_other_drive")
        } else {
            tr("storage.move_to")
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(hex(theme::BODY))
                    .child(text),
            )
            .children(drives)
            .into_any_element()
    }
}

/// Text on one line, ending in "…" when it is too long.
fn one_line(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text.into())
}

/// What to know about a row: whose game it is, or why it can't be moved.
fn hint(game: &Game, has_links: bool) -> Option<SharedString> {
    if let Some(store) = game.store {
        return Some(store.name().into());
    }
    if game.kind == Kind::Download {
        return Some(tr("storage.downloaded_files"));
    }
    let key = match game.relocate {
        Ok(_) if has_links => "storage.blocked_link",
        Ok(_) if game.uninstall.is_none() => "storage.not_downloaded_here",
        Ok(_) | Err(Blocked::Launcher | Blocked::NotInstalled) => return None,
        Err(Blocked::Installer) => "storage.blocked_installer",
        Err(Blocked::Folder) => "storage.blocked_folder",
        Err(Blocked::Link) => "storage.blocked_link",
        Err(Blocked::Shared) => "storage.blocked_shared",
    };
    Some(tr(key))
}

/// The move in progress: its bar and Cancel.
fn moving(game: &Game, progress: f64, position: usize) -> AnyElement {
    let (shop, object_id) = (game.shop.clone(), game.object_id.clone());
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .flex_none()
                .text_size(px(theme::SMALL_SIZE))
                .text_color(hex(theme::BODY))
                .child(tr_with(
                    "storage.moving",
                    &[(
                        "percentage",
                        format!("{}%", (progress * 100.0).round() as i64).into(),
                    )],
                )),
        )
        .child(
            div()
                .flex_1()
                .h(px(4.))
                .rounded(px(crate::components::key::CORNER))
                .overflow_hidden()
                .bg(white(0.1))
                .child(
                    div()
                        .h_full()
                        .w(relative(progress.clamp(0.0, 1.0) as f32))
                        .bg(white(0.9)),
                ),
        )
        .child(
            button(("storage-cancel", position), ButtonTheme::Outline)
                .small(true)
                .label(tr("storage.cancel"))
                .on_click(move |_, _, cx| confirm_cancel_move(shop.clone(), object_id.clone(), cx)),
        )
        .into_any_element()
}

fn message(text: SharedString) -> AnyElement {
    div()
        .py(px(24.))
        .text_color(hex(theme::BODY))
        .child(text)
        .into_any_element()
}

impl Render for StoragePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(cx);
        let now = Instant::now();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(super::settings::page_title(tr("storage.title")))
                    .child(
                        div()
                            .text_color(hex(theme::BODY))
                            .child(tr("storage.description")),
                    ),
            )
            .child(
                button("storage-refresh", ButtonTheme::Outline)
                    .disabled(!self.loaded || self.measuring > 0)
                    .glyph("sync-14", 14.)
                    .label(tr("storage.refresh"))
                    .on_click(cx.listener(|page: &mut StoragePage, _, _, cx| {
                        storage::forget_sizes();
                        page.scan(cx);
                        cx.notify();
                    })),
            );
        let page = shell::container_width() - 9.0 - super::settings::MENU;
        let width = (page - 2.0 * 32.0).clamp(280.0, 1200.0).floor();
        let drives: Vec<AnyElement> = (0..self.drives.len())
            .map(|i| self.drive_line(i, width, cx))
            .collect();
        let games = if !self.loaded {
            message(tr("storage.loading"))
        } else if self.drives.is_empty() {
            message(tr("storage.no_drives"))
        } else if self.rows.is_empty() {
            message(tr("storage.no_games"))
        } else {
            let from_steam = self
                .rows
                .iter()
                .any(|row| row.game.store == Some(storage::Store::Steam));
            let rows: Vec<AnyElement> = (0..self.rows.len())
                .map(|index| self.row(index, index, cx))
                .collect();
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .pb(px(12.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(self.orders(cx))
                        // Steam moves its own games
                        .children(from_steam.then(|| {
                            button("storage-steam", ButtonTheme::Outline)
                                .small(true)
                                .glyph("link-external-14", 14.)
                                .label(tr("storage.move_in_steam"))
                                .on_click(|_, _, _| open_steam_storage())
                        })),
                )
                .children(rows)
                .into_any_element()
        };
        let content = div()
            .w_full()
            .px(px(((page - width) / 2.0).max(0.0)))
            .py(px(24.))
            .flex()
            .flex_col()
            .gap(px(32.))
            .child(header)
            .children(drives)
            .child(games);
        let body = self.scroll.render(now, window, content);
        let weak = cx.entity().downgrade();
        let menu = super::settings::menu(
            "storage",
            Rc::new(move |id, _, cx| {
                let _ = weak.update(cx, |_, cx| {
                    if id != "storage" {
                        cx.emit(NavEvent::Navigate(format!("/settings?tab={id}")))
                    }
                });
            }),
            cx,
        );
        div()
            .id("storage")
            .relative()
            .size_full()
            .bg(hex(theme::BACKGROUND))
            .map(crate::custom_theme::apply::page_root)
            .text_size(px(theme::BODY_SIZE))
            .line_height(relative(1.362))
            .text_color(hex(theme::MUTED))
            .on_scroll_wheel(cx.listener(|page: &mut StoragePage, ev, _, cx| {
                if page.scroll.wheel(ev) {
                    cx.notify();
                }
            }))
            .flex()
            .child(menu)
            .child(div().flex_1().min_w_0().h_full().child(body))
    }
}
