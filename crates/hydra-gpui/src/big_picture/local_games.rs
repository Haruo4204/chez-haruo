//! What the main button of a game that can't be launched yet does without
//! Hydra's servers, as the main window's game page: a Steam game installs on
//! Steam, another one gets its program (or its game file) chosen, and one
//! with a download under way opens the Downloads page.

use gpui::{App, SharedString};
use hydra_core::config::ONLINE_SERVICES;
use hydra_core::library::LibraryGame;

use super::components::button::Button;
use super::components::toast;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalAction {
    InstallOnSteam,
    ChooseProgram,
    /// A console game: its file, in the game's settings.
    ChooseGameFile,
    OpenDownloads,
}

/// An action's icon: a phosphor `bp-` icon, or an asset of its own.
#[derive(Clone, Copy)]
pub enum ActionIcon {
    Glyph(&'static str),
    Asset(&'static str),
}

/// The game's download isn't finished, or waits for its next step (extract,
/// install).
fn has_pending_download(game: &LibraryGame) -> bool {
    hydra_core::library::is_downloading(game)
        || game.download_queued()
        || (game.download_status() == Some("paused")
            && game
                .download()
                .and_then(|d| d.get("progress"))
                .and_then(|p| p.as_f64())
                != Some(1.0))
        || crate::game::finished_step::step(game).is_some()
}

/// The game's action; `None` for a game that launches, and with Hydra's
/// servers (the download modal).
pub fn action(game: &LibraryGame) -> Option<LocalAction> {
    if ONLINE_SERVICES || hydra_bp_data::library_page::is_playable(game) {
        return None;
    }
    Some(if has_pending_download(game) {
        LocalAction::OpenDownloads
    } else {
        missing_program(game.shop())
    })
}

/// The action for a game of `shop` with nothing to launch.
pub fn missing_program(shop: &str) -> LocalAction {
    match shop {
        "steam" => LocalAction::InstallOnSteam,
        "launchbox" => LocalAction::ChooseGameFile,
        _ => LocalAction::ChooseProgram,
    }
}

impl LocalAction {
    pub fn label(self) -> SharedString {
        crate::app::tr(match self {
            LocalAction::InstallOnSteam => "game_simple.install_on_steam",
            LocalAction::ChooseProgram => "game_simple.choose_program",
            LocalAction::ChooseGameFile => "game_simple.choose_game_file",
            LocalAction::OpenDownloads => "game_details.download_in_progress",
        })
    }

    pub fn icon(self) -> ActionIcon {
        match self {
            LocalAction::InstallOnSteam => ActionIcon::Asset("steam-logo"),
            LocalAction::ChooseProgram | LocalAction::ChooseGameFile => ActionIcon::Glyph("file"),
            LocalAction::OpenDownloads => ActionIcon::Glyph("download-simple"),
        }
    }

    /// The action's label and icon on a page's main button.
    pub fn button(self, focus_id: &str) -> Button {
        let button = Button::new(focus_id, self.label());
        match self.icon() {
            ActionIcon::Glyph(name) => button.icon(name, 24.),
            ActionIcon::Asset(name) => button.icon_asset(name, 24.),
        }
    }

    /// The game's settings modal opens: its program or game file is chosen
    /// there.
    pub fn opens_settings(self) -> bool {
        matches!(self, LocalAction::ChooseProgram | LocalAction::ChooseGameFile)
    }

    /// Runs an action that doesn't open the settings.
    pub fn run(self, game: &LibraryGame, cx: &mut App) {
        match self {
            LocalAction::InstallOnSteam => install_on_steam(game.object_id()),
            LocalAction::OpenDownloads => {
                super::navigate("/downloads", cx);
            }
            LocalAction::ChooseProgram | LocalAction::ChooseGameFile => {}
        }
    }
}

/// `steam://install/<app id>`: Steam shows the size and asks for the drive.
/// The game is linked once Steam has installed it
/// (`services::steam_install_watch`).
pub fn install_on_steam(app_id: &str) {
    if app_id.is_empty() || !app_id.chars().all(|c| c.is_ascii_digit()) {
        return;
    }
    let url = format!("steam://install/{app_id}");
    let app_id = app_id.to_string();
    crate::ui_thread::spawn(
        "bp-steam-install",
        move || crate::services::checkout::open_external_checked(&url),
        move |opened: Result<(), String>, cx| {
            if let Err(error) = opened {
                // no steam:// handler
                log::error!("[steam] install of {app_id} didn't open: {error}");
                toast::show_error(
                    crate::app::tr("game_simple.steam_open_failed"),
                    Default::default(),
                    cx,
                );
                return;
            }
            crate::services::steam_install_watch::watch_app_install(&app_id);
        },
    );
}
