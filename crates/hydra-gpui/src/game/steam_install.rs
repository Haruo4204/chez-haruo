//! A Steam game that isn't installed: the hero's "Install on Steam", and its
//! program linked once Steam has finished.
//!
//! Steam's install is watched by services/steam_install_watch.rs, which links
//! the program Steam's own app info names. When it names none, the local scan
//! looks for the program in the game's folder.

use gpui::Context;
use hydra_core::config::ONLINE_SERVICES;
use hydra_core::library_actions;
use hydra_core::steam_apps;
use hydra_core::steam_link::{self, SteamPaths};

use super::GamePage;
use crate::app;
use crate::ui_thread;

/// What the check after a Steam install found.
enum Found {
    NotInstalled,
    Linked,
    /// Installed, with no program Steam's app info names.
    NoProgram,
}

impl GamePage {
    /// The Steam app this page can install: a Steam page whose game isn't in
    /// the library, or has nothing to launch.
    pub(super) fn steam_install_target(&self) -> Option<String> {
        let playable = self
            .entry
            .as_ref()
            .is_some_and(|e| e.members[e.operational].is_playable());
        (self.route.shop == "steam" && !playable).then(|| self.route.object_id.clone())
    }

    /// Whether Steam already has the game (one the user took out of the
    /// library): it is added back, not installed.
    pub(super) fn steam_has_game(&self, app_id: &str) -> bool {
        *self.steam_has_game.get_or_init(|| {
            steam_apps::find_installed_app(app_id, &SteamPaths::detect().libraries).is_some()
        })
    }

    /// Whether the player has hours in the game on Steam. Its install works for
    /// their own games only.
    pub(super) fn steam_game_is_own(&self, app_id: &str) -> bool {
        *self
            .steam_game_is_own
            .get_or_init(|| hydra_core::steam_played::has_hours(app_id))
    }

    /// Adds back a game Steam has, with its program.
    fn add_installed(&mut self, app_id: &str, cx: &mut Context<Self>) {
        let (db, api) = (app::db(), app::api());
        let (app_id, title) = (app_id.to_string(), self.title.to_string());
        let missing = self.entry.is_none();
        ui_thread::spawn(
            "steam-add-installed",
            move || {
                if missing {
                    library_actions::add_to_library(&db, &api, "steam", &app_id, &title, None)
                        .map_err(|error| format!("{error:?}"))?;
                }
                steam_link::refresh_game(&db, &api, &SteamPaths::detect(), &app_id);
                hydra_core::local_games::sync(&db);
                hydra_core::local_games::sync_steam_hours(&db);
                Ok::<_, String>(())
            },
            |result, cx| {
                if let Err(error) = result {
                    log::error!("Couldn't add the game back: {error}");
                    crate::components::toast::error(
                        app::tr("game_details.failed_add_to_library"),
                        cx,
                    );
                }
                crate::shell::reload_library(cx);
            },
        );
        cx.notify();
    }

    /// Installs the game as soon as its page has loaded.
    pub fn install_when_loaded(&mut self) {
        self.install_asked = true;
    }

    /// Asks Steam for the game: its install, or its store page when it may
    /// still have to be bought. It joins the library once Steam has installed
    /// it.
    pub(super) fn get_from_steam(&mut self, app_id: &str, cx: &mut Context<Self>) {
        if self.steam_has_game(app_id) {
            self.add_installed(app_id, cx);
            return;
        }
        crate::services::steam_install_watch::add_when_installed(app_id, &self.title);
        super::download_flow::get_on_steam(app_id, self.steam_game_is_own(app_id));
    }

    /// The window is back in front: links the game when Steam has installed
    /// it. The scan reads every drive's games, so it runs once per page.
    pub(super) fn link_steam_install(&self, cx: &mut Context<Self>) {
        if ONLINE_SERVICES || self.entry.is_none() || self.steam_install_scanned {
            return;
        }
        let Some(app_id) = self.steam_install_target() else {
            return;
        };
        let (db, api) = (app::db(), app::api());
        let page = cx.entity().downgrade();
        ui_thread::spawn(
            "steam-install-link",
            move || {
                let paths = SteamPaths::detect();
                if steam_apps::find_installed_app(&app_id, &paths.libraries).is_none() {
                    Found::NotInstalled
                } else if steam_link::refresh_game(&db, &api, &paths, &app_id).linked {
                    Found::Linked
                } else {
                    Found::NoProgram
                }
            },
            move |found, cx| match found {
                Found::NotInstalled => {}
                Found::Linked => crate::shell::reload_library(cx),
                Found::NoProgram => {
                    let _ = page.update(cx, |page, _| page.steam_install_scanned = true);
                    crate::services::local_games::scan(false, cx);
                    // the watcher may have linked it meanwhile
                    crate::shell::reload_library(cx);
                }
            },
        );
    }
}
