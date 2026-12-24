//! Settings' search: every setting by its words and the page it is on.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*, px, svg,
};

use super::{SettingsPage, categories};
use crate::app::tr;
use crate::assets::icon;
use crate::components::{focus, panel};
use crate::theme::{self, hex, white};

/// `(page, the setting's text, other words for it)`
const INDEX: &[(&str, &str, &str)] = &[
    ("general", "settings.start_page", "home first open startup"),
    (
        "general",
        "settings.launch_with_system",
        "startup autostart boot",
    ),
    (
        "general",
        "settings.launch_minimized",
        "tray startup minimized",
    ),
    ("general", "settings.quit_app_instead_hiding", "exit tray x"),
    ("general", "settings.hide_to_tray_on_game_start", "minimize"),
    ("general", "settings.pause_while_playing", "stop lag ping"),
    ("appearance", "settings.colors", "theme colour palette dark"),
    ("appearance", "settings.always_animate", "motion"),
    (
        "appearance",
        "settings.autoplay_animated_artwork",
        "motion covers",
    ),
    (
        "appearance",
        "settings.show_library_playtime",
        "covers hours badges",
    ),
    (
        "appearance",
        "settings.show_library_sizes",
        "covers gb badges",
    ),
    (
        "appearance",
        "settings.show_library_stores",
        "covers steam epic badges",
    ),
    (
        "appearance",
        "settings.rendering",
        "graphics gpu blurry broken",
    ),
    (
        "content_gameplay",
        "steam_setup.settings_label",
        "import link",
    ),
    ("content_gameplay", "discover.scan", "import detect add"),
    (
        "content_gameplay",
        "settings.autoplay_trailers_on_game_page",
        "video",
    ),
    ("content_gameplay", "settings.warn_adult_games", "nsfw 18"),
    (
        "content_gameplay",
        "settings.show_hidden_achievement_description",
        "secret spoiler",
    ),
    (
        "content_gameplay",
        "settings.play_times_look_up",
        "beat igdb twitch",
    ),
    (
        "downloads",
        "settings.downloads_path",
        "folder drive location where",
    ),
    (
        "downloads",
        "settings.max_download_speed_short",
        "bandwidth slow",
    ),
    (
        "downloads",
        "settings.show_download_speed_in_megabytes",
        "mbps unit",
    ),
    (
        "downloads",
        "settings.extract_files_by_default",
        "zip rar extract",
    ),
    (
        "downloads",
        "settings.delete_archive_files_after_extraction",
        "zip rar space",
    ),
    (
        "downloads",
        "settings.create_shortcuts_on_download",
        "desktop start",
    ),
    ("downloads", "settings.network_interface", "vpn torrent"),
    (
        "downloads",
        "settings.seed_after_download_complete",
        "torrent upload",
    ),
    ("downloads", "settings.global_trackers", "torrent"),
    (
        "download_sources",
        "sources.title",
        "add source link json repack",
    ),
    (
        "notifications",
        "settings.enable_download_notifications",
        "alert",
    ),
    (
        "notifications",
        "settings.enable_achievement_notifications",
        "alert trophy popup",
    ),
    (
        "notifications",
        "settings.achievement_sound_volume",
        "mute loud",
    ),
    ("notifications", "settings.alert_friend_requests", "alert"),
    (
        "notifications",
        "settings.alert_friend_playing",
        "alert started",
    ),
    (
        "friends",
        "settings.friends_account",
        "profile picture privacy recovery code password sign out",
    ),
    (
        "storage",
        "settings.storage_find",
        "space disk drive size uninstall",
    ),
    ("about", "header.update_check", "version new"),
    ("about", "settings.whats_new", "version changes"),
    ("about", "settings.data_folder", "files folder backup"),
    (
        "about",
        "settings.logs_folder",
        "folder problem bug crash error",
    ),
    ("about", "settings.report", "problem bug help"),
    ("about", "settings.reset", "default restore"),
];

/// Every word typed starts one of the setting's.
fn fits(query: &str, words: &str) -> bool {
    let words = words.to_lowercase();
    let words: Vec<&str> = words.split(|c: char| !c.is_alphanumeric()).collect();
    let query = query.to_lowercase();
    query
        .split(|c: char| !c.is_alphanumeric())
        .all(|typed| words.iter().any(|word| word.starts_with(typed)))
}

pub(super) struct Hit {
    pub page: &'static str,
    page_name: SharedString,
    label: SharedString,
}

/// The settings `query` is about, on the pages this build has.
pub(super) fn hits(query: &str, cx: &gpui::App) -> Vec<Hit> {
    let pages = categories(cx);
    INDEX
        .iter()
        .filter_map(|(page, label, others)| {
            let (page, _, page_name) = pages.iter().find(|(id, _, _)| id == page)?;
            let label = tr(label);
            fits(query, &format!("{label} {others} {page_name}")).then(|| Hit {
                page,
                page_name: page_name.clone(),
                label,
            })
        })
        .collect()
}

impl SettingsPage {
    /// What the search found, each a way to its page.
    pub(super) fn found(&self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let hits = hits(query, cx);
        if hits.is_empty() {
            return div()
                .py(px(40.))
                .flex()
                .justify_center()
                .text_color(hex(theme::SUBTLE))
                .child(tr("settings.nothing_found"))
                .into_any_element();
        }
        let rows = hits.into_iter().enumerate().map(|(index, hit)| {
            let page = hit.page;
            div()
                .id(("settings-hit", index))
                // all of its line can be pressed
                .mx(px(-20.))
                .my(px(-14.))
                .px(px(20.))
                .py(px(14.))
                .flex()
                .items_center()
                .gap(px(16.))
                .cursor_pointer()
                .hover(|s| s.bg(white(0.04)))
                .map(focus::keyboard_button)
                .on_click(cx.listener(move |settings: &mut Self, _, _, cx| {
                    settings.clear_search(cx);
                    settings.select(page, cx);
                }))
                .child(panel::words(hit.label, None))
                .child(
                    div()
                        .flex_none()
                        .text_color(hex(theme::SUBTLE))
                        .child(hit.page_name),
                )
                .child(
                    svg()
                        .path(icon("chevron-right"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(hex(theme::SUBTLE)),
                )
                .into_any_element()
        });
        panel::rows(rows.collect()).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_found_by_any_of_its_words() {
        let words = "Pause downloads while I play stop lag ping General";
        assert!(fits("pause", words) && fits("LAG", words));
        assert!(fits("down pla", words));
        assert!(!fits("trailer", words) && !fits("pause trailer", words));
    }

    #[test]
    fn every_setting_has_its_text() {
        let texts: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../assets/locales/en/translation.json"
        ))
        .unwrap();
        for (_, label, _) in INDEX {
            let (group, key) = label.split_once('.').unwrap();
            assert!(texts[group][key].is_string(), "{label}");
        }
    }
}
