//! Runs the offline scan for installed games (`hydra_core::local_games`): once
//! when the app starts, and from the library's "Scan games" button.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::App;

use crate::app::{self, tr_with};
use crate::ui_thread;

static SCANNING: AtomicBool = AtomicBool::new(false);

pub fn scanning() -> bool {
    SCANNING.load(Ordering::Relaxed)
}

/// UI thread: scans in the background, then reloads the library when it
/// changed. `asked`: the user started it, so it always reports back.
pub fn scan(asked: bool, cx: &mut App) {
    if SCANNING.swap(true, Ordering::Relaxed) {
        return;
    }
    // the library's button starts turning
    cx.refresh_windows();
    ui_thread::spawn(
        "local-games",
        || {
            let db = app::db();
            // a panic must not leave the button turning forever
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let changed = hydra_core::local_games::sync(&db);
                let played = hydra_core::steam_played::add_played(&db);
                // the list below changes too when a game got its picture
                let icons = super::game_icons::fill_missing(&db);
                let hours = hydra_core::local_games::sync_steam_hours(&db);
                (changed, icons || hours || played > 0)
            }))
            .map_err(|_| log::error!("[LocalGames] The scan stopped unexpectedly"))
        },
        move |result, cx| {
            SCANNING.store(false, Ordering::Relaxed);
            if let Ok((changed, refresh)) = result {
                if changed > 0 || refresh {
                    crate::shell::reload_library(cx);
                }
                if changed > 0 || asked {
                    notify(changed, cx);
                }
            }
            cx.refresh_windows();
            if !asked {
                crate::steam_setup::offer(cx);
            }
        },
    );
}

/// Steam saves its hours a little after a game closes: reads them again then.
pub fn refresh_steam_hours_later() {
    const DELAYS: [u64; 2] = [15, 45];
    std::thread::spawn(|| {
        for delay in DELAYS {
            std::thread::sleep(std::time::Duration::from_secs(delay));
            if hydra_core::local_games::sync_steam_hours(&app::db()) {
                ui_thread::invoke(crate::shell::reload_library);
            }
        }
    });
}

fn notify(changed: usize, cx: &mut App) {
    let (_, description) = if changed > 0 {
        hydra_core::scan::notification_keys(changed, 0, 0)
    } else {
        ("scan_games_no_results_title", "scan_games_nothing_new")
    };
    crate::components::toast::success(
        tr_with(
            &format!("notifications.{description}"),
            &[
                ("added", changed.to_string().into()),
                ("linked", "0".to_string().into()),
                ("pending", "0".to_string().into()),
            ],
        ),
        cx,
    );
}
