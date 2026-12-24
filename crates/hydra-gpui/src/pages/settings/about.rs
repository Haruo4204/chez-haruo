//! Settings' About page: the version, help when something goes wrong, and
//! the way back to how the settings came.

use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, px};
use hydra_core::config::app_version;

use super::{SettingsPage, group, path_box};
use crate::app::{self, tr, tr_with};
use crate::components::modal::{self, Confirm};
use crate::components::{ButtonTheme, button, panel, toast};
use crate::services::{app_update, checkout::open_external, prefs};
use crate::theme::{self, hex};

/// What "Put back" puts back: the switches and choices of these pages. The
/// downloads folder, the colours, the sources, the Steam account, the torrent
/// adapter (it may keep them inside a VPN) and the
/// keys stay.
const PUT_BACK: &[&str] = &[
    super::START_PAGE,
    "runAtStartup",
    "startMinimized",
    "preferQuitInsteadOfHiding",
    "hideToTrayOnGameStart",
    "pauseDownloadsWhilePlaying",
    "alwaysAnimate",
    "autoplayAnimatedArtwork",
    "hideLibraryGameBadges",
    "hideLibraryAchievementProgress",
    "hideLibraryReadySizeBadges",
    "hideSteamLibraryBadges",
    "hideEpicLibraryBadges",
    crate::services::rendering::PREF,
    "autoplayGameTrailers",
    "disableNsfwAlert",
    "showHiddenAchievementsDescription",
    "lookUpPlayTimes",
    "maxDownloadSpeedBytesPerSecond",
    "showDownloadSpeedInMegabytes",
    "extractFilesByDefault",
    "deleteArchiveFilesAfterExtractionByDefault",
    "installAfterDownloadByDefault",
    "createStartMenuShortcut",
    "seedAfterDownloadComplete",
    "downloadNotificationsEnabled",
    "achievementNotificationsEnabled",
    "achievementSoundVolume",
    crate::services::friends::ALERT_REQUESTS,
    crate::services::friends::ALERT_PLAYING,
];

fn site(path: &str) -> String {
    format!("https://github.com/{}{path}", hydra_brand::REPOSITORY)
}

/// A row that opens a page in the browser.
fn link(id: &'static str, label: &str, hint: &str, says: &str, path: &'static str) -> AnyElement {
    panel::row(
        tr(label),
        Some(tr(hint)),
        button(id, ButtonTheme::Outline)
            .small(true)
            .glyph("link-external-14", 14.)
            .label(tr(says))
            .on_click(move |_, _, _| open_external(&site(path))),
    )
    .into_any_element()
}

/// A folder, and the button that opens it.
fn folder(id: &'static str, label: &str, hint: &str, path: std::path::PathBuf) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(panel::words(tr(label), Some(tr(hint))))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(path_box(path.display().to_string()))
                .child(
                    button(id, ButtonTheme::Outline)
                        .glyph("file-directory-14", 14.)
                        .label(tr("game_details.open_folder"))
                        .on_click(move |_, _, _| crate::game::reveal(&path)),
                ),
        )
        .into_any_element()
}

impl SettingsPage {
    pub(super) fn about(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let version: SharedString = format!("{} {}", hydra_brand::NAME, app_version()).into();
        let data = app::db().path().parent().map(std::path::Path::to_path_buf);
        let logs = hydra_core::logger::logs_dir().map(std::path::Path::to_path_buf);
        let check = app_update::enabled().then(|| {
            button("settings-check-updates", ButtonTheme::Primary)
                .glyph("sync", 14.)
                .label(tr("header.update_check"))
                .on_click(|_, _, cx| app_update::look_now(cx))
        });
        let name = div()
            .flex()
            .items_center()
            .gap(px(20.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(super::group_title(version))
                    .child(
                        div()
                            .pt(px(4.))
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(hex(theme::SUBTLE))
                            .child(tr("settings.about_app")),
                    ),
            )
            .children(check);
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                group(tr("settings.version"))
                    .child(name)
                    .child(link(
                        "settings-whats-new",
                        "settings.whats_new",
                        "settings.whats_new_hint",
                        "settings.read",
                        "/releases",
                    ))
                    .child(link(
                        "settings-code",
                        "settings.source_code",
                        "settings.source_code_hint",
                        "settings.open_github",
                        "",
                    )),
            )
            .child(
                group(tr("settings.help"))
                    .child(link(
                        "settings-report",
                        "settings.report",
                        "settings.report_hint",
                        "settings.report_button",
                        "/issues/new",
                    ))
                    .children(logs.map(|path| {
                        folder(
                            "settings-open-logs",
                            "settings.logs_folder",
                            "settings.logs_folder_hint",
                            path,
                        )
                    })),
            )
            .child(
                group(tr("settings.your_data"))
                    .children(data.map(|path| {
                        folder(
                            "settings-open-data",
                            "settings.data_folder",
                            "settings.about_data",
                            path,
                        )
                    }))
                    .child(panel::row(
                        tr("settings.reset"),
                        Some(tr("settings.reset_hint")),
                        button("settings-reset", ButtonTheme::Outline)
                            .small(true)
                            .glyph("history-14", 14.)
                            .label(tr("settings.reset_button"))
                            .on_click(cx.listener(|page: &mut Self, _, _, cx| page.ask_reset(cx))),
                    )),
            )
            .into_any_element()
    }

    fn ask_reset(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        modal::confirm(
            Confirm::new(
                tr("settings.reset_title"),
                tr("settings.reset_description"),
                tr("settings.reset_button"),
                tr("settings.reset_cancel"),
                true,
                move |_, cx| {
                    let _ = weak.update(cx, |page, cx| page.reset(cx));
                },
            ),
            cx,
        );
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        prefs::remove(PUT_BACK, cx);
        crate::services::autolaunch::apply(false, false);
        self.fill_fields(cx);
        crate::achievement_notification::dispose(cx);
        crate::shell::reload_library(cx);
        toast::success(tr_with("settings.reset_done", &[]), cx);
        cx.notify();
    }
}
