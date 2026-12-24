//! Playing games: the process watcher (hydra-launch) and the Play / Close
//! actions. Views observe the `Games` entity for the running set.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use gpui::{App, AppContext, Entity, Global, SharedString};
use hydra_analytics::Shop;
use hydra_db::keys;
use hydra_launch::watcher::{Running, Watcher};
use serde_json::Value;

use crate::app::{self, tr};
use crate::components::toast;
use crate::{shell, ui_thread};

static WATCHER: OnceLock<Arc<Watcher>> = OnceLock::new();

/// The running games, as the process watcher reports them.
#[derive(Default)]
pub struct Games {
    /// "shop:objectId" of the running games
    pub running: HashSet<String>,
    /// The last running library game, and its session (ms)
    pub shown: Option<String>,
    pub session_ms: u64,
}

struct GamesGlobal(Entity<Games>);

impl Global for GamesGlobal {}

pub fn entity(cx: &App) -> Option<Entity<Games>> {
    cx.try_global::<GamesGlobal>().map(|g| g.0.clone())
}

pub fn is_running(id: &str, cx: &App) -> bool {
    entity(cx).is_some_and(|e| e.read(cx).running.contains(id))
}

/// A running session that wasn't counting Hydra playtime starts now. False
/// when the game isn't running.
pub fn enable_hydra_playtime_for_running_session(id: &str) -> bool {
    WATCHER.get().is_some_and(|w| w.enable_hydra_playtime(id))
}

/// After the playtime was changed or reset: the running session counts only
/// the time from now on. From any thread.
pub fn reset_hydra_playtime_ticks(id: &str) {
    if let Some(watcher) = WATCHER.get() {
        watcher.reset_hydra_playtime_ticks(id);
    }
}

/// Whether the game is running, from any thread (the watcher's sessions).
pub fn is_running_now(id: &str) -> bool {
    WATCHER.get().is_some_and(|w| w.is_running(id))
}

/// The running games' keys, from any thread.
pub fn running_keys() -> Vec<String> {
    WATCHER
        .get()
        .map(|w| w.running().into_iter().map(|r| r.id).collect())
        .unwrap_or_default()
}

/// Start the process watcher.
pub fn init(cx: &mut App) {
    let entity = cx.new(|_| Games::default());
    cx.set_global(GamesGlobal(entity));
    dev_running_game();
    // a test run never starts the process watcher: a game the user plays
    // meanwhile would write lastTimePlayed / playtime (into the data copy
    // and, through track_playtime_in, the account)
    // (HYDRA_TEST_GAMES=1 starts it for a run on made-up data)
    if std::env::var_os("HYDRA_TEST_GAMES").is_none()
        && hydra_core::test_mode::block("process watcher")
    {
        return;
    }
    let core = app::core();
    let watcher = Watcher::new(
        core.db.clone(),
        Some(core.api.clone()),
        Box::new(|running: Vec<Running>| {
            ui_thread::invoke(move |cx| on_running(running, cx));
        }),
    );
    watcher.spawn();

    let _ = WATCHER.set(watcher);
    // Linux: umu-launcher's update check at startup, not only before a
    // launch (skipped in test runs: it downloads umu-launcher)
    if cfg!(target_os = "linux") {
        if hydra_core::library_sync::dry_run() {
            log::info!("umu-launcher update check skipped (HYDRA_LIBRARY_SYNC_DRY_RUN)");
        } else {
            hydra_launch::umu_updater::check_for_updates();
        }
    }
}

fn dev_running_game() {
    // HYDRA_DEV_RUNNING_GAME=<shop:objectId>: the sidebar profile shows that
    // library game as playing; nothing is launched
    if let Ok(id) = std::env::var("HYDRA_DEV_RUNNING_GAME") {
        ui_thread::invoke(move |cx| {
            let running = [Running {
                id,
                session_millis: 0,
            }];
            if let Some(entity) = entity(cx) {
                let id = running[0].id.clone();
                entity.update(cx, |games, cx| {
                    games.running.insert(id);
                    cx.notify();
                });
            }
            if let Some((_, title, icon)) = shown_game(&running) {
                app::session(cx).update(cx, |s, cx| {
                    s.running_game = Some((title, icon));
                    cx.notify();
                });
            }
        });
    }
}

fn on_running(running: Vec<Running>, cx: &mut App) {
    let Some(entity) = entity(cx) else { return };
    let session = running.last().map(|r| r.session_millis).unwrap_or(0);
    let shown = shown_game(&running);
    let ids: HashSet<String> = running.into_iter().map(|r| r.id).collect();
    // screenshot capture follows the running games
    crate::screenshots::on_running_games(&ids);
    let (changed, started, shown_changed) = entity.update(cx, |g, cx| {
        g.session_ms = session;
        let shown_changed = g.shown != shown.as_ref().map(|(id, ..)| id.clone());
        g.shown = shown.as_ref().map(|(id, ..)| id.clone());
        let started: Vec<String> = ids.difference(&g.running).cloned().collect();
        let changed = g.running != ids;
        if changed {
            g.running = ids;
        }
        if changed || shown_changed {
            cx.notify();
        }
        (changed, started, shown_changed)
    });
    if changed {
        // the game page's cloud saves (a running game blocks manual syncs)
        crate::cloud_save::page::on_games_running();
    }
    if shown_changed {
        // the sidebar's "playing" row
        let running_game = shown.map(|(_, title, icon)| (title, icon));
        app::session(cx).update(cx, |s, cx| {
            s.running_game = running_game;
            cx.notify();
        });
    }
    // hideToTrayOnGameStart hides the main window when the process watcher
    // finds a game
    let watcher_session = !started.is_empty();
    for id in started {
        // the achievement files of each game that just started are synced
        super::achievements::on_game_opened(&id);
        super::friends::on_game_opened(&id, cx);
        // the game launcher window closes (Linux: shows the game started)
        crate::game_launcher::on_game_opened(&id, cx);
    }
    if watcher_session
        && super::prefs::flag(&super::prefs::get(), "hideToTrayOnGameStart")
        && let Some(window) = shell::main_window(cx)
    {
        log::info!("[ProcessWatcher] A game started, hiding Hydra to the tray");
        crate::hydra_cloud::on_main_hidden(cx);
        let _ = window.update(cx, |_, window, _| window.set_visible(false));
        super::main_window::mark_in_tray();
    }
    if changed {
        super::downloads::follow_games(cx);
        super::downloads::touch(cx);
        shell::reload_library(cx);
    }
}

/// The last running library game, unless a concealed duplicate that is
/// also running shares its executable. The game under the sidebar profile's
/// name: its id, title and icon.
type Shown = (String, SharedString, SharedString);

fn shown_game(running: &[Running]) -> Option<Shown> {
    let db = app::db();
    let ids: HashSet<&str> = running.iter().map(|r| r.id.as_str()).collect();
    let last = running.last()?;
    let game = db.get_in::<Value>(keys::GAMES, &last.id)?;
    let executable = game
        .get("executablePath")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let concealed_twin = running.iter().any(|r| {
        ids.contains(r.id.as_str())
            && db.get_in::<Value>(keys::GAMES, &r.id).is_some_and(|g| {
                g.get("isConcealed").and_then(Value::as_bool) == Some(true)
                    && g.get("executablePath")
                        .and_then(Value::as_str)
                        .is_some_and(|p| !p.is_empty() && p.to_lowercase() == executable)
            })
    });
    if concealed_twin {
        return None;
    }
    let text = |key: &str| -> SharedString {
        game.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
            .into()
    };
    Some((last.id.clone(), text("title"), text("iconUrl")))
}

/// Between the preflight and the launch.
const LAUNCH_DELAY: std::time::Duration = std::time::Duration::from_millis(2_000);

/// Launch the game's executable with its launch options; the
/// cloud save gate may restore saves first or hold the launch.
pub fn play(shop: &str, object_id: &str, cx: &mut App) {
    play_with(shop, object_id, EpicLaunch::default(), cx);
}

pub use super::epic_launch::EpicLaunch;

/// `play` with Epic's launch options: a managed Epic install launches
/// through Legendary (`epic_launch`), never directly.
pub fn play_with(shop: &str, object_id: &str, epic: EpicLaunch, cx: &mut App) {
    play_member(shop, object_id, epic, None, cx);
}

/// What the game page does with a managed Epic launch that failed: it gets
/// Legendary's / the gate's error code (and toasts itself).
pub type EpicLaunchFailed = Box<dyn FnOnce(String, &mut App) + Send + 'static>;

/// play_with whose managed Epic failure goes to `on_epic_failure` instead of
/// the plain toast. Every way to start a game comes through here, and
/// through `safety`'s checks.
pub fn play_member(
    shop: &str,
    object_id: &str,
    epic: EpicLaunch,
    on_epic_failure: Option<EpicLaunchFailed>,
    cx: &mut App,
) {
    let key = keys::game(shop, object_id);
    let executable = app::db()
        .get_in::<Value>(keys::GAMES, &key)
        .and_then(|game| Some(game.get("executablePath")?.as_str()?.to_string()))
        .unwrap_or_default();
    let (shop, object_id) = (shop.to_string(), object_id.to_string());
    super::safety::before_play(
        &key,
        &executable,
        move |cx| start_member(&shop, &object_id, epic, on_epic_failure, cx),
        cx,
    );
}

fn start_member(
    shop: &str,
    object_id: &str,
    epic: EpicLaunch,
    on_epic_failure: Option<EpicLaunchFailed>,
    cx: &mut App,
) {
    let db = app::db();
    let key = keys::game(shop, object_id);
    let game: Option<Value> = db.get_in(keys::GAMES, &key);
    let managed_epic = shop == "epic"
        && game
            .as_ref()
            .and_then(|g| g.get("epicInstallation"))
            .is_some_and(|i| !i.is_null());
    // the game launcher window
    crate::game_launcher::open(shop, object_id, cx);
    if managed_epic {
        play_managed_epic(db, game, object_id, epic, on_epic_failure);
        return;
    }
    let executable = game
        .as_ref()
        .and_then(|g| g.get("executablePath"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let options = game
        .as_ref()
        .and_then(|g| g.get("launchOptions"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let (shop, object_id) = (shop.to_string(), object_id.to_string());
    let (steam_shop, steam_app_id) = (shop == "steam", object_id.clone());
    let analytics_shop = Shop::from(shop.as_str());
    ui_thread::spawn(
        "launch-game",
        move || {
            let launch = || {
                let launched = hydra_launch::launch_game(
                    &db,
                    &shop,
                    &object_id,
                    &executable,
                    options.as_deref(),
                );
                let started = matches!(launched, Ok(hydra_launch::Launch::Started(_)));
                track_launch(analytics_shop, started);
                launched
            };
            if std::path::Path::new(&executable).exists() {
                let mut outcome = None;
                super::cloud_saves::gate_launch(&shop, &object_id, &executable, || {
                    // common redistributables (Windows; the launch goes on either way)
                    super::common_redist::run_preflight(&db);
                    super::achievement_setup::prepare_for_launch(&keys::game(&shop, &object_id));
                    std::thread::sleep(LAUNCH_DELAY);
                    outcome = Some(launch());
                });
                outcome
            } else {
                Some(launch())
            }
        },
        move |result, cx| match result {
            // held by the cloud save gate (it opened the game page if needed)
            None => crate::game_launcher::close(cx),
            Some(Ok(hydra_launch::Launch::ExecutableNotFound)) => {
                crate::game_launcher::close(cx);
                // a Steam game Steam moved or uninstalled: its executable is found again
                if steam_shop {
                    super::steam_install_watch::refresh_executable(&steam_app_id);
                }
                toast::error_with(
                    tr("game_details.executable_not_found_title"),
                    tr("game_details.executable_not_found_description"),
                    toast::DEFAULT_MS,
                    cx,
                );
            }
            Some(Ok(hydra_launch::Launch::Started(_))) => refresh_running(),
            Some(Err(error)) => {
                crate::game_launcher::close(cx);
                log::error!("Failed to start game: {error}");
                toast::error_with(
                    tr("game_details.launch_failed_title"),
                    tr("game_details.launch_failed_description"),
                    toast::DEFAULT_MS,
                    cx,
                );
            }
        },
    );
}

/// Analytics' `game_launch` (a launch the cloud save gate holds isn't one).
pub fn track_launch(shop: Shop, started: bool) {
    hydra_analytics::track(hydra_analytics::Event::GameLaunch {
        shop,
        result: if started {
            hydra_analytics::LaunchResult::Started
        } else {
            hydra_analytics::LaunchResult::Failed
        },
    });
}

/// A managed Epic install: the launch through Legendary, then the error
/// toast.
fn play_managed_epic(
    db: std::sync::Arc<hydra_db::Db>,
    game: Option<Value>,
    object_id: &str,
    epic: EpicLaunch,
    on_failure: Option<EpicLaunchFailed>,
) {
    let text = |key: &str| {
        game.as_ref()
            .and_then(|g| g.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let (executable, options) = (
        text("executablePath").unwrap_or_default(),
        text("launchOptions"),
    );
    let object_id = object_id.to_string();
    ui_thread::spawn(
        "launch-epic-game",
        move || super::epic_launch::launch(&db, &object_id, &executable, options.as_deref(), epic),
        move |result, cx| match result {
            Ok(Some(_)) => {
                track_launch(Shop::Epic, true);
                refresh_running();
            }
            // Hydra's cloud save gate held it
            Ok(None) => crate::game_launcher::close(cx),
            Err(code) => {
                track_launch(Shop::Epic, false);
                crate::game_launcher::close(cx);
                // a conflict, an update, a sign-in or a busy prefix: the toast says what to do
                if matches!(
                    code.as_str(),
                    "save-conflict"
                        | "update-required"
                        | "hydra-auth-required"
                        | "session-expired"
                        | "different-account"
                        | "save-operation-active"
                        | "compatibility-prefix-busy"
                        | "game-running"
                ) {
                    log::warn!("[epic] managed launch failed: {code}");
                } else {
                    log::error!("[epic] managed launch failed: {code}");
                }
                match on_failure {
                    Some(on_failure) => on_failure(code, cx),
                    None => toast::error(tr(&super::epic_launch::launch_error_key(&code)), cx),
                }
            }
        },
    );
}

/// Close the game: the processes running the game's executables.
pub fn close(shop: &str, object_id: &str) {
    let db = app::db();
    let (shop, object_id) = (shop.to_string(), object_id.to_string());
    std::thread::spawn(move || hydra_launch::close_game(&db, &shop, &object_id));
}

/// Send the running games now instead of on the watcher's next tick.
pub fn refresh_running() {
    if let Some(watcher) = WATCHER.get().cloned() {
        std::thread::spawn(move || watcher.notify());
    }
}

/// At quit: every running session closes as if its game had exited.
pub fn close_all_for_quit(timeout: std::time::Duration) {
    if let Some(watcher) = WATCHER.get() {
        watcher.close_all_for_quit(timeout);
    }
}
