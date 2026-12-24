//! The app's updates: a look at the newest release at startup and every few
//! hours, the popup that offers it, and, once the user chose **Update now**,
//! the download and the restart that installs it. Nothing is downloaded or
//! installed without that. The signature, the checked download, the install
//! and the rollback are `hydra-update`; the title bar's part is
//! `update_indicator.rs` and `update_callout.rs`.
//!
//! Dev hook: `HYDRA_DEV_UPDATE_STATE=available|manual|downloading|ready|failed|flow`
//! shows a state without a release.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Context, Entity, Global, SharedString};
use hydra_update::stage::Staged;
use hydra_update::{Config, Release, Target};

use crate::app::{self, tr, tr_with};
use crate::components::{modal, toast};
use crate::ui_thread;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Up to date, or still looking: no indicator.
    Hidden,
    /// A newer version the user hasn't said yes to.
    Available {
        version: String,
    },
    /// An update this copy can't install itself: the release page.
    Manual {
        version: String,
    },
    Downloading {
        version: String,
        /// 0..1
        progress: f32,
    },
    Ready {
        version: String,
    },
    Failed {
        version: String,
    },
}

pub struct AppUpdate {
    pub phase: Phase,
    /// When the phase last changed.
    pub changed_at: Instant,
}

impl AppUpdate {
    fn set(&mut self, phase: Phase, cx: &mut Context<Self>) {
        if phase == self.phase {
            return;
        }
        if std::mem::discriminant(&phase) != std::mem::discriminant(&self.phase) {
            self.changed_at = Instant::now();
        }
        self.phase = phase;
        cx.notify();
    }
}

struct UpdateGlobal(Entity<AppUpdate>);

impl Global for UpdateGlobal {}

pub fn entity(cx: &App) -> Option<Entity<AppUpdate>> {
    cx.try_global::<UpdateGlobal>().map(|g| g.0.clone())
}

fn set_phase(phase: Phase, cx: &mut App) {
    if let Some(entity) = entity(cx) {
        entity.update(cx, |u, cx| u.set(phase, cx));
    }
}

/// What the quit installs, once an update is staged.
struct Pending {
    updater_dir: PathBuf,
    staged: Staged,
    target: Target,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// The release on offer.
static FOUND: Mutex<Option<Release>> = Mutex::new(None);
/// The version the popup already offered in this run.
static OFFERED: Mutex<Option<String>> = Mutex::new(None);
/// A restart into the update was asked for; else a plain quit installs
/// without starting the app again.
static RESTART: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

/// Set by [`on_start`], so quitting (after the app core is gone) still
/// finds it.
static UPDATER_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn updater_dir() -> PathBuf {
    UPDATER_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| app::core().native_dir.join("updater"))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long a new build runs before it counts as healthy.
const CONFIRM_AFTER: Duration = Duration::from_secs(60);
/// The time between two looks for a newer version.
const LOOK_AGAIN: Duration = Duration::from_secs(4 * 60 * 60);
/// How often the popup asks whether the game that holds it back is closed.
const GAME_CHECK: Duration = Duration::from_secs(30);
/// How much of the release's notes the popup shows.
const NOTES_LENGTH: usize = 900;

/// Windows lists the version setup installed. After an update from inside the
/// app, that entry gets the new one.
#[cfg(windows)]
pub fn refresh_installed_version() {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    // AppId in packaging/windows/setup.iss
    const ENTRY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{7B0C2F5E-3D1A-4C86-9E47-51A8D0C6B2F9}_is1";
    let Ok(entry) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(ENTRY, KEY_READ | KEY_SET_VALUE)
    else {
        return;
    };
    let folder: String = entry.get_value("InstallLocation").unwrap_or_default();
    let ours = std::env::current_exe().is_ok_and(|exe| {
        exe.parent().is_some_and(|dir| {
            dir.to_string_lossy()
                .eq_ignore_ascii_case(folder.trim_end_matches('\\'))
        })
    });
    let version = hydra_core::config::app_version();
    let listed: String = entry.get_value("DisplayVersion").unwrap_or_default();
    if ours && listed != version {
        let _ = entry.set_value("DisplayVersion", &version.to_string());
    }
}

/// Right after the single-instance lock: counts this start against the last
/// install, which is rolled back once it failed too often. True when the old
/// build was started instead: exit at once.
pub fn on_start(user_data: &std::path::Path) -> bool {
    let current = hydra_core::config::app_version();
    let dir = UPDATER_DIR.get_or_init(|| user_data.join("updater"));
    hydra_update::health::on_start(dir, current) == hydra_update::health::Start::RolledBack
}

/// The new build is healthy (a minute of running, or a clean quit).
fn confirm() {
    hydra_update::health::confirm(&updater_dir(), hydra_core::config::app_version());
}

/// `--updated-from <pid>`: wait for the build that installed us to exit
/// before taking the single-instance lock. Call first thing in `main`.
pub fn wait_for_previous(args: &[String]) {
    if hydra_update::apply::wait_for_previous(args, Duration::from_secs(60)) {
        eprintln!("started by the updater");
    }
}

/// The build's update address, None without one (or with a broken one).
fn config() -> Option<Config> {
    Config::current().unwrap_or_else(|error| {
        log::error!("Updates: {error}");
        None
    })
}

/// Whether this build knows where to look for updates.
pub fn enabled() -> bool {
    config().is_some()
}

/// At startup: how the last install went, then the look for a newer version.
pub fn init(cx: &mut App) {
    let entity = cx.new(|_| AppUpdate {
        phase: Phase::Hidden,
        changed_at: Instant::now(),
    });
    cx.set_global(UpdateGlobal(entity));
    if let Ok(state) = std::env::var("HYDRA_DEV_UPDATE_STATE") {
        dev_state(&state, cx);
        return;
    }
    let dir = updater_dir();
    let current = hydra_core::config::app_version().to_string();
    ui_thread::spawn(
        "update: previous",
        move || {
            let last = hydra_update::apply::finish_previous(&dir, &current);
            // one the user said yes to, whose run ended before it went in
            let waiting = hydra_update::apply::waiting(&dir, &current);
            (last, waiting)
        },
        |(last, waiting), cx| {
            let failed = last.as_ref().is_some_and(|last| !last.ok);
            if let Some(last) = last {
                if last.ok {
                    log::info!("Updated to version {}", last.version);
                    #[cfg(windows)]
                    super::taskbar_identity::program_changed();
                    toast::success(
                        tr_with("header.updated", &[("version", last.version.into())]),
                        cx,
                    );
                } else {
                    log::error!(
                        "The update to {} failed: {}",
                        last.version,
                        last.error.as_deref().unwrap_or("unknown error")
                    );
                    set_phase(
                        Phase::Failed {
                            version: last.version,
                        },
                        cx,
                    );
                }
            }
            if let Some((staged, target)) = waiting {
                let version = staged.version.clone();
                *lock(&PENDING) = Some(Pending {
                    updater_dir: updater_dir(),
                    staged,
                    target,
                });
                if !failed {
                    set_phase(Phase::Ready { version }, cx);
                }
            } else if !failed {
                look(false, cx);
            }
            every(CONFIRM_AFTER, false, |_| confirm());
            every(LOOK_AGAIN, true, |cx| look(false, cx));
        },
    );
}

/// Runs `then` on the UI thread after `wait`, once or again and again.
fn every(wait: Duration, again: bool, then: fn(&mut App)) {
    std::thread::Builder::new()
        .name("update: timer".into())
        .spawn(move || {
            loop {
                std::thread::sleep(wait);
                ui_thread::invoke(then);
                if !again {
                    return;
                }
            }
        })
        .ok();
}

/// Looks for a newer version now, and says what came of it.
pub fn look_now(cx: &mut App) {
    look(true, cx);
}

fn look(asked: bool, cx: &mut App) {
    let settled = entity(cx).is_some_and(|e| {
        matches!(
            e.read(cx).phase,
            Phase::Downloading { .. } | Phase::Ready { .. }
        )
    });
    if settled {
        return;
    }
    let Some(config) = config() else {
        return;
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let dir = updater_dir();
    ui_thread::spawn(
        "update: look",
        move || {
            let current = hydra_core::config::app_version();
            let target = hydra_update::detect_target();
            hydra_update::check(&hydra_update::client(), &config, &target, current).map(|found| {
                found
                    .filter(|release| {
                        let version = hydra_update::manifest::version(release.version());
                        // one that kept crashing here
                        !hydra_update::health::refused(&dir)
                            .iter()
                            .any(|refused| hydra_update::manifest::version(refused) == version)
                    })
                    .map(|release| (release, target.can_install()))
            })
        },
        move |found, cx| {
            BUSY.store(false, Ordering::SeqCst);
            match found {
                Ok(Some((release, can_install))) => found_one(release, can_install, asked, cx),
                Ok(None) if asked => toast::success(tr("header.update_none"), cx),
                Ok(None) => {}
                Err(error) => {
                    log::error!("Updates: {error}");
                    if asked {
                        toast::error(tr("header.update_check_failed"), cx);
                    }
                }
            }
        },
    );
}

fn found_one(release: Release, can_install: bool, asked: bool, cx: &mut App) {
    let version = release.version().to_string();
    log::info!("Version {version} is out");
    *lock(&FOUND) = Some(release);
    set_phase(
        if can_install {
            Phase::Available {
                version: version.clone(),
            }
        } else {
            Phase::Manual {
                version: version.clone(),
            }
        },
        cx,
    );
    if asked || lock(&OFFERED).as_deref() != Some(&version) {
        offer(cx);
    }
}

/// The popup, once no game runs and no other question is open.
pub fn offer(cx: &mut App) {
    if !super::games::running_keys().is_empty() {
        every(GAME_CHECK, false, offer);
        return;
    }
    modal::when_idle(show_offer, cx);
}

fn show_offer(cx: &mut App) {
    let Some(entity) = entity(cx) else {
        return;
    };
    let (version, installs) = match &entity.read(cx).phase {
        Phase::Available { version } => (version.clone(), true),
        Phase::Manual { version } => (version.clone(), false),
        _ => return,
    };
    let notes = lock(&FOUND)
        .as_ref()
        .and_then(|release| release.info.notes.clone())
        .unwrap_or_default();
    *lock(&OFFERED) = Some(version.clone());
    let mut dialog = modal::Confirm::new(
        tr_with("header.update_title", &[("version", version.into())]),
        notes_text(&notes),
        tr(if installs {
            "header.update_now"
        } else {
            "header.update_get_it_on_github"
        }),
        tr("header.update_later"),
        false,
        move |_, cx| {
            if installs {
                start(cx);
            } else {
                open_release_page();
            }
        },
    );
    dialog.note = Some(tr(if installs {
        "header.update_hint"
    } else {
        "header.update_manual_hint"
    }));
    modal::confirm(dialog, cx);
}

/// The notes as plain lines, cut at a line when they are long.
fn notes_text(notes: &str) -> SharedString {
    let mut text = String::new();
    for line in notes.trim().lines() {
        if text.len() + line.len() > NOTES_LENGTH {
            text.push('…');
            break;
        }
        let line = line.trim_end();
        match line.trim_start().strip_prefix("- ") {
            Some(item) => text.push_str(&format!("• {item}")),
            None => text.push_str(line.trim_start_matches('#').trim_start()),
        }
        text.push('\n');
    }
    text.trim_end().to_string().into()
}

/// The user said yes: downloads and unpacks the update.
fn start(cx: &mut App) {
    let Some(release) = lock(&FOUND).clone() else {
        return;
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let version = release.version().to_string();
    let downloading = |version: &str, progress: f32| Phase::Downloading {
        version: version.to_string(),
        progress,
    };
    set_phase(downloading(&version, 0.0), cx);
    let dir = updater_dir();
    ui_thread::spawn(
        "update: download",
        move || {
            let target = hydra_update::detect_target();
            let mut shown = 0;
            let mut progress = |done: u64, total: Option<u64>| {
                let Some(total) = total.filter(|total| *total > 0) else {
                    return;
                };
                let percent = (done.min(total) * 100 / total) as i32;
                if percent != shown {
                    shown = percent;
                    let phase = downloading(release.version(), percent as f32 / 100.0);
                    ui_thread::invoke(move |cx| set_phase(phase, cx));
                }
            };
            let client = hydra_update::client();
            let never = AtomicBool::new(false);
            hydra_update::download::download(&client, &release, &dir, &mut progress, &never)
                .and_then(|file| hydra_update::stage::stage(&dir, &release, &file, &target))
                .map(|staged| Pending {
                    updater_dir: dir,
                    staged,
                    target,
                })
        },
        move |pending, cx| {
            BUSY.store(false, Ordering::SeqCst);
            match pending {
                Ok(pending) => {
                    *lock(&PENDING) = Some(pending);
                    set_phase(Phase::Ready { version }, cx);
                }
                Err(error) => {
                    log::error!("Downloading the update {version}: {error}");
                    toast::error(tr("header.update_download_failed"), cx);
                    set_phase(Phase::Failed { version }, cx);
                }
            }
        },
    );
}

/// The indicator's retry: looks again and offers what it finds (a finished
/// download is reused).
pub fn try_again(cx: &mut App) {
    set_phase(Phase::Hidden, cx);
    look(true, cx);
}

/// Restarts into the update: quit; the install and the new start happen on
/// the way out ([`on_exit`]).
pub fn restart(cx: &mut App) {
    if lock(&PENDING).is_none() {
        log::warn!("Updates: restart asked with nothing to install");
        return;
    }
    let started =
        super::main_window::quit_or(cx, Box::new(|_| RESTART.store(false, Ordering::SeqCst)));
    if started {
        RESTART.store(true, Ordering::SeqCst);
    }
}

/// Every release, in the browser.
pub fn open_release_page() {
    if let Some(config) = config() {
        super::checkout::open_external(&config.releases_url);
    }
}

/// The last step of quitting, after everything else let go of its files:
/// installs the staged update, then starts the new build when this was a
/// restart.
pub fn on_exit() {
    // a clean quit: this build works
    if UPDATER_DIR.get().is_some() {
        confirm();
    }
    let pending = lock(&PENDING).take();
    if let Some(pending) = pending
        && !hydra_core::test_mode::block("update install on quit")
    {
        install(pending, RESTART.load(Ordering::SeqCst));
    }
    log::logger().flush();
}

fn install(pending: Pending, restart: bool) {
    log::info!("Updates: installing {}", pending.staged.version);
    let program = hydra_update::apply::apply(
        &pending.updater_dir,
        &pending.staged,
        &pending.target,
        hydra_core::config::app_version(),
    )
    .map(|applied| applied.relaunch)
    // the old build comes back and shows the failure
    .ok()
    .or_else(hydra_update::running_program);
    if restart
        && let Some(program) = program
        && let Err(error) = hydra_update::apply::relaunch(&program, std::process::id())
    {
        log::error!("Updates: could not start {}: {error}", program.display());
    }
}

/// HYDRA_DEV_UPDATE_STATE: the indicator's states without a feed.
fn dev_state(state: &str, cx: &mut App) {
    let version = "4.5.0".to_string();
    let phase = match state {
        "available" => {
            set_phase(Phase::Available { version }, cx);
            offer(cx);
            return;
        }
        "manual" => Phase::Manual { version },
        "downloading" => Phase::Downloading {
            version,
            progress: 0.65,
        },
        "ready" => Phase::Ready { version },
        "failed" => Phase::Failed { version },
        "flow" => {
            // downloading 0 -> 100% over 5s, then ready
            cx.spawn(async move |cx| {
                for step in 0..=50 {
                    cx.update(|cx| {
                        set_phase(
                            Phase::Downloading {
                                version: "4.5.0".into(),
                                progress: step as f32 / 50.0,
                            },
                            cx,
                        )
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                }
                cx.update(|cx| {
                    set_phase(
                        Phase::Ready {
                            version: "4.5.0".into(),
                        },
                        cx,
                    )
                });
            })
            .detach();
            return;
        }
        other => {
            log::warn!("HYDRA_DEV_UPDATE_STATE: unknown state {other:?}");
            return;
        }
    };
    set_phase(phase, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_read_as_plain_lines() {
        let notes = "## New\n- One\n- Two\n";
        assert_eq!(notes_text(notes).as_ref(), "New\n• One\n• Two");
        assert_eq!(notes_text("").as_ref(), "");
        assert!(notes_text(&"- a line\n".repeat(500)).ends_with('…'));
    }
}
