//! The page's header: the artwork faded into the page, the game's logo or
//! name, who made it and when, its genres, its state on this PC, and the main
//! buttons (which the bar over a scrolled page shows too).

use std::time::Instant;

use gpui::{
    AnyElement, Bounds, Context, Corners, InteractiveElement, IntoElement, MotionDurationExt,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
    linear_color_stop, linear_gradient, millis, point, prelude::*, px, size,
};

use super::GamePage;
use super::actions::LibraryAction;
use super::widgets::{outline_button_in, skeleton};
use crate::services::missing_programs;
use crate::theme::{self, ease, hex, white};
use hydra_core::config::ONLINE_SERVICES;

/// The header's height: enough for its text and buttons, no more.
pub(super) const HEADER_HEIGHT: f32 = 272.0;
const LOGO: (f32, f32) = (300.0, 88.0);
const ICON: f32 = 88.0;

/// `position_y` places taller art: 0 shows its top, 1 its bottom. `zoom`
/// enlarges it from the middle.
fn cover_rect(b: Bounds<Pixels>, aspect: f32, position_y: f32, zoom: f32) -> Bounds<Pixels> {
    let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
    let (w, h) = if aspect > bw / bh {
        (bh * aspect * zoom, bh * zoom)
    } else {
        (bw * zoom, bw / aspect * zoom)
    };
    Bounds {
        origin: point(
            b.origin.x + px((bw - w) / 2.0),
            b.origin.y + px((bh - h) * position_y),
        ),
        size: size(px(w), px(h)),
    }
}

/// A fact or a genre in a small rounded frame.
fn chip(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(10.))
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .bg(white(0.08))
        .text_size(px(theme::SMALL_SIZE))
        .text_color(hex(theme::MUTED))
        .whitespace_nowrap()
        .child(text.into())
}

impl GamePage {
    pub(super) fn render_hero(
        &mut self,
        inset: f32,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let loaded = self.loaded;
        let started = self.skeleton_started;
        let hero = self.images.get("hero").cloned();
        // without artwork: the game's icon, blurred, as a wash of its colours
        let wash = hero
            .is_none()
            .then(|| self.images.get("icon-blur").cloned())
            .flatten();
        let position_y = self.hero_position_y();
        // the artwork settles into place as the page opens
        let shown = self.entrance(0, 700.0, now);
        let zoom = 1.0 + 0.05 * (1.0 - shown);
        let art = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if !loaded {
                    return;
                }
                let background = hex(theme::BACKGROUND);
                let clear = theme::with_alpha(background, 0.0);
                window.paint_quad(gpui::fill(bounds, hex(theme::DARK_BACKGROUND)));
                let picture = hero.as_ref().or(wash.as_ref());
                window.with_content_mask(
                    Some(gpui::ContentMask {
                        bounds,
                        ..Default::default()
                    }),
                    |window| {
                        if let Some(picture) = picture {
                            let rect = cover_rect(bounds, picture.aspect(), position_y, zoom);
                            let frame = picture.image.frame_in(bounds, window, cx);
                            let corners = Corners::default();
                            let _ = window.paint_image(rect, rect, corners, 0.0, frame, 0, false);
                        } else {
                            window.paint_quad(gpui::fill(
                                bounds,
                                linear_gradient(
                                    90.0,
                                    linear_color_stop(background, 0.3),
                                    linear_color_stop(crate::palette::selected(), 1.0),
                                ),
                            ));
                        }
                        // the text side stays dark, and the artwork melts into
                        // the page below it
                        let dim = 0.35 + 0.65 * (1.0 - shown);
                        window.paint_quad(gpui::fill(bounds, theme::with_alpha(background, dim)));
                        window.paint_quad(gpui::fill(
                            bounds,
                            linear_gradient(
                                90.0,
                                linear_color_stop(theme::with_alpha(background, 0.88), 0.1),
                                linear_color_stop(clear, 0.75),
                            ),
                        ));
                        window.paint_quad(gpui::fill(
                            bounds,
                            linear_gradient(
                                180.0,
                                linear_color_stop(clear, 0.35),
                                linear_color_stop(background, 1.0),
                            ),
                        ));
                    },
                );
            },
        )
        .absolute()
        .inset_0();

        let bars = self.progress_bars(now, cx);
        let text = if loaded {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(self.render_name())
                .children(self.render_credits())
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(skeleton(Some(280.0), 56.0, 8.0, started))
                .child(skeleton(Some(340.0), 16.0, 4.0, started))
                .child(skeleton(Some(200.0), 24.0, 12.0, started))
                .into_any_element()
        };
        // the cloud save's state, with the servers on
        let cloud = (ONLINE_SERVICES && self.entry.is_some())
            .then(|| crate::cloud_save::hero_widget(window))
            .flatten()
            .map(|(label, status, _)| {
                outline_button_in(
                    crate::custom_theme::slot::GAME_DETAILS_CLOUD_SYNC,
                    "hero-cloud",
                    None,
                    Some(label),
                    hex(theme::MUTED),
                    true,
                )
                .on_click(|_, _, _| crate::cloud_save::widget_clicked())
                .child(status)
            });
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(20.))
            .child(self.render_actions(cx))
            .children(self.render_want(cx))
            .children(cloud)
            .child(self.render_status(cx))
            .into_any_element();
        // div.game-details__hero
        div()
            .relative()
            .w_full()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .overflow_hidden()
            .map(|d| {
                crate::custom_theme::apply::surface(
                    d,
                    crate::custom_theme::slot::GAME_DETAILS_HERO,
                    0.,
                )
            })
            .child(art)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .px(px(inset))
                    .pb(px(20.))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .gap(px(18.))
                    .child(self.entering(1, now, text))
                    .child(self.entering(2, now, actions)),
            )
            .children(bars)
    }

    /// The logo, else the name (beside the icon of a game without artwork).
    fn render_name(&self) -> AnyElement {
        if let Some(logo) = self.images.get("logo").cloned() {
            let aspect = logo.aspect();
            let (w, h) = if aspect > LOGO.0 / LOGO.1 {
                (LOGO.0, LOGO.0 / aspect)
            } else {
                (LOGO.1 * aspect, LOGO.1)
            };
            return canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let frame = logo.image.frame_in(bounds, window, cx);
                    let corners = Corners::default();
                    let _ = window.paint_image(bounds, bounds, corners, 0.0, frame, 0, false);
                },
            )
            .w(px(w))
            .h(px(h))
            .into_any_element();
        }
        let icon = self.images.get("icon").cloned().map(|icon| {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let frame = icon.image.frame_in(bounds, window, cx);
                    let corners = Corners::all(px(16.));
                    let _ = window.paint_image(bounds, bounds, corners, 0.0, frame, 0, false);
                },
            )
            .size(px(ICON))
            .flex_none()
        });
        div()
            .flex()
            .items_center()
            .gap(px(20.))
            .children(icon)
            .child(
                div()
                    .min_w_0()
                    .max_w(px(720.))
                    .font_family(theme::PIXEL)
                    .font_features(theme::pixel_features())
                    .text_size(px(44.))
                    .line_height(gpui::relative(1.15))
                    .text_color(hex(theme::MUTED))
                    .line_clamp(2)
                    .child(if self.title.is_empty() {
                        self.tr("game_page.unnamed")
                    } else {
                        self.title.clone()
                    }),
            )
            .into_any_element()
    }

    /// "Developer · Publisher · date", then the genres; what is known of them.
    fn render_credits(&self) -> Vec<AnyElement> {
        let Some(details) = &self.details else {
            return Vec::new();
        };
        let mut credits: Vec<SharedString> = Vec::new();
        let developers = details.developers.join(", ");
        for text in [
            SharedString::from(developers),
            self.publisher.clone(),
            self.release_date.clone(),
        ] {
            if !text.is_empty() && !credits.contains(&text) {
                credits.push(text);
            }
        }
        let mut rows = Vec::new();
        let store = self.render_store();
        if !credits.is_empty() {
            rows.push(
                div()
                    .max_w(px(720.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(theme::BODY_SIZE))
                    .text_color(hex(theme::BODY))
                    .child(credits.join("  \u{b7}  "))
                    .into_any_element(),
            );
        }
        if !details.genres.is_empty() {
            let genres = details.genres.iter().take(6).cloned().map(chip);
            rows.push(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(genres)
                    .into_any_element(),
            );
        }
        rows.extend(store);
        rows
    }

    /// How many players like it and, for a game the user doesn't have, its
    /// price on Steam.
    fn render_store(&self) -> Option<AnyElement> {
        use crate::app::{i18n, tr_with};
        let game = self.store.as_ref()?;
        let mut facts: Vec<SharedString> = Vec::new();
        if let Some(rating) = game.rating {
            facts.push(tr_with(
                "discover.liked_by",
                &[
                    ("percent", i64::from(rating).into()),
                    ("count", i18n().format_number(game.reviews as f64).into()),
                ],
            ));
        }
        if self.entry.is_none() {
            if let Some(price) = &game.price {
                facts.push(match &price.before {
                    Some((before, percent)) => tr_with(
                        "discover.price_off",
                        &[
                            ("price", price.now.clone().into()),
                            ("percent", (*percent as i64).into()),
                            ("before", before.clone().into()),
                        ],
                    ),
                    None => tr_with("discover.price", &[("price", price.now.clone().into())]),
                });
            } else if game.free {
                facts.push(self.tr("discover.free"));
            }
        }
        (!facts.is_empty()).then(|| {
            div()
                .text_size(px(theme::BODY_SIZE))
                .text_color(hex(theme::MUTED))
                .child(facts.join("  \u{b7}  "))
                .into_any_element()
        })
    }

    /// Saves a game the user doesn't have to play later.
    fn render_want(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use hydra_core::store_catalogue as store;
        if !self.loaded || self.entry.is_some() {
            return None;
        }
        let game = self.store.clone()?;
        let wanted = self.wanted;
        let (glyph, label) = if wanted {
            ("check", "discover.saved")
        } else {
            ("plus", "discover.want_to_play")
        };
        Some(
            outline_button_in(
                crate::custom_theme::slot::HERO_PANEL_ACTION,
                "hero-want",
                Some(glyph),
                Some(self.tr(label)),
                white(0.18),
                true,
            )
            .on_click(cx.listener(move |page: &mut GamePage, _, _, cx| {
                store::save(&crate::app::db(), &game, !wanted);
                page.wanted = !wanted;
                cx.notify();
            }))
            .into_any_element(),
        )
    }

    /// The game's state on this PC: a dot and a word, or the download's
    /// progress, linked to Downloads.
    fn render_status(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.loaded {
            return div().into_any_element();
        }
        let download = self.hero_download_state(cx);
        let link_row = |key: &str, percent: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("hero-download-link")
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(hex(theme::BODY))
                        .underline()
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .on_click(|_, _, cx| crate::shell::navigate("/downloads", cx))
                        .map(|d| {
                            crate::custom_theme::apply::text(
                                d,
                                crate::custom_theme::slot::CONTENT_LINK,
                            )
                        })
                        .map(|d| {
                            crate::custom_theme::apply::with_hover(
                                d,
                                crate::custom_theme::slot::CONTENT_LINK,
                            )
                        })
                        .child(crate::app::tr(key)),
                )
                // small
                .child(
                    div()
                        .text_size(px(11.67))
                        .text_color(hex(theme::BODY))
                        .map(|d| {
                            crate::custom_theme::apply::text(
                                d,
                                crate::custom_theme::slot::CONTENT_SMALL,
                            )
                        })
                        .child(percent),
                )
                .into_any_element()
        };

        if let Some(progress) = download.extraction {
            return link_row(
                "game_details.extracting",
                crate::pages::downloads::format_progress(progress, 2),
            );
        }
        if download.has_download {
            return link_row(
                if download.active {
                    "game_details.download_in_progress"
                } else if download.failed {
                    "sources.download_failed"
                } else {
                    "game_details.download_paused"
                },
                crate::pages::downloads::format_progress(download.shown, 2),
            );
        }
        let (text, color) = match &self.entry {
            Some(entry) => {
                let member = &entry.members[entry.operational];
                let key = format!("{}:{}", member.shop(), member.object_id());
                if crate::services::games::is_running(&key, cx) {
                    (
                        self.tr("game_details.playing_now"),
                        crate::palette::accent(),
                    )
                } else if missing_programs::is_missing(member) {
                    (self.tr("game_page.program_missing"), hex(theme::ERROR))
                } else if member.is_playable() {
                    (self.tr("game_page.ready"), hex(theme::SUCCESS))
                } else {
                    (self.tr("game_simple.not_installed"), hex(theme::SUBTLE))
                }
            }
            None => {
                let missing = self
                    .steam_install_target()
                    .is_some_and(|app| !self.steam_has_game(&app));
                let text = match self.download_summary() {
                    Some((_, count)) if ONLINE_SERVICES => crate::app::i18n()
                        .t_count("game_details.download_options", count as f64, &[])
                        .into(),
                    _ if missing => self.tr("game_simple.not_installed"),
                    _ => self.tr("game_simple.not_in_library"),
                };
                // the user has sources, and they were looked through
                let nowhere = self
                    .download
                    .repacks_state
                    .as_ref()
                    .is_some_and(|r| r.loaded && !r.sources.is_empty() && r.list.is_empty());
                let text: SharedString = if nowhere && !ONLINE_SERVICES {
                    format!("{text}  \u{b7}  {}", self.tr("sources.none_have_it")).into()
                } else {
                    text
                };
                (text, hex(theme::SUBTLE))
            }
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                // the colour eases when the state changes
                div()
                    .id("status-dot")
                    .size(px(8.))
                    .rounded(px(4.))
                    .bg(color)
                    .transitions(|t| t.bg(millis(400).with_easing(ease))),
            )
            .child(
                div()
                    .text_size(px(theme::HINT_SIZE))
                    .text_color(hex(theme::MUTED))
                    .child(text),
            )
            .into_any_element()
    }

    /// The main button for the game's state (Play, Close, Install...), the
    /// favorite and Options.
    pub(super) fn render_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let started = self.skeleton_started;
        let download = self.hero_download_state(cx);
        // a game that isn't installed: Steam's own install
        let steam_app = (!ONLINE_SERVICES)
            .then(|| self.steam_install_target())
            .flatten();
        // fainter than Play, the page's one filled button
        let border = white(0.18);
        // the Epic update states take Play's place
        let epic_buttons = self
            .entry
            .as_ref()
            .filter(|_| self.loaded)
            .map(|entry| entry.members[entry.operational].clone())
            .and_then(|member| Some((self.epic_hero(&member, cx)?, member)))
            .map(|(state, member)| self.render_epic_hero(state, &member, border, cx));
        // the download member's finished step (the group's download game,
        // else the operational one), shown instead of Download
        let finished_button = self
            .entry
            .as_ref()
            .filter(|_| self.loaded)
            .and_then(|entry| {
                let member = entry
                    .game
                    .str("downloadGameId")
                    .and_then(|id| entry.members.iter().find(|m| m.id() == id))
                    .unwrap_or(&entry.members[entry.operational])
                    .clone();
                Some((super::finished_step::step(&member)?, member))
            })
            .map(|(step, member)| self.render_finished_step(step, &member, border, cx));
        let open_modal = cx.listener(|this: &mut GamePage, _, _, cx| {
            this.want_focus = true;
            this.open_repacks(cx);
        });
        if !self.loaded {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(skel(36.0, 36.0, started))
                .child(skel(36.0, 36.0, started))
                .child(skel(100.0, 36.0, started))
                .into_any_element()
        } else if let Some(entry) = &self.entry {
            let operational = &entry.members[entry.operational];
            let playable = missing_programs::can_play(operational);
            let favorite = entry.game.flag("favorite");
            let pinned = entry.game.flag("isPinned");
            let show_pin = ONLINE_SERVICES
                && entry.game.shop() != "custom"
                && crate::app::session(cx).read(cx).signed_in;
            let (op_shop, op_id) = (
                operational.shop().to_string(),
                operational.object_id().to_string(),
            );
            let running = crate::services::games::is_running(&format!("{op_shop}:{op_id}"), cx);
            let members: Vec<(String, String)> = entry
                .members
                .iter()
                .map(|m| (m.shop().to_string(), m.object_id().to_string()))
                .collect();
            let busy = self.library_action_pending;
            // a download in progress keeps the Download button
            let choose = !ONLINE_SERVICES
                && !download.has_download
                && download.extraction.is_none()
                && !hydra_core::library::is_downloading(operational);
            // a transfer in progress: the move's percentage (an English-only
            // label), opening Locations
            let transfer = crate::services::game_transfer::state(&op_shop, &op_id)
                .or_else(|| {
                    crate::services::game_transfer::state(&self.route.shop, &self.route.object_id)
                })
                .filter(|s| s.transferring());
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(if let Some(transfer) = transfer {
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-transfer",
                        None,
                        Some(
                            format!("Transferring {}%", (transfer.progress * 100.0).round()).into(),
                        ),
                        border,
                        true,
                    )
                    .on_click(cx.listener(|page: &mut GamePage, _, window, cx| {
                        page.open_options("locations", window, cx)
                    }))
                    .into_any_element()
                } else if running {
                    let (shop, id) = (op_shop.clone(), op_id.clone());
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-close",
                        Some("x-circle"),
                        Some(self.tr("game_details.close")),
                        border,
                        true,
                    )
                    .on_click(move |_, _, _| crate::services::games::close(&shop, &id))
                    .into_any_element()
                } else if let Some(epic) = epic_buttons {
                    epic
                } else if playable {
                    // Play launches the member
                    let member = operational.clone();
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-play",
                        Some("play"),
                        Some(self.tr("game_details.play")),
                        border,
                        true,
                    )
                    .on_click(cx.listener(move |page: &mut GamePage, _, _, cx| {
                        page.launch_member(&member, Default::default(), cx)
                    }))
                    .into_any_element()
                } else if let Some(finished) = finished_button {
                    finished
                } else if !ONLINE_SERVICES && download.has_download {
                    // the download's own controls: pause, go on, try again
                    let (shop, id) = (self.route.shop.clone(), self.route.object_id.clone());
                    let active = download.active;
                    let (glyph, label) = if active {
                        ("columns", "game_details.pause")
                    } else if download.failed {
                        ("sync", "game_page.try_again")
                    } else {
                        ("play", "game_details.resume")
                    };
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-download-control",
                        Some(glyph),
                        Some(self.tr(label)),
                        border,
                        true,
                    )
                    .on_click(move |_, _, cx| {
                        if active {
                            crate::services::downloads::pause(&shop, &id, false);
                        } else {
                            crate::services::downloads::resume_now(&shop, &id, cx);
                        }
                    })
                    .into_any_element()
                } else if choose && self.has_source_downloads() {
                    // the user's sources have it: Steam and they are one list
                    choose_install_button(border)
                        .on_click(open_modal)
                        .into_any_element()
                } else if let Some(app_id) = steam_app.clone().filter(|_| choose) {
                    {
                        let has = self.steam_has_game(&app_id);
                        let own = self.steam_game_is_own(&app_id);
                        install_button(app_id, has, own, border, cx)
                    }
                } else if choose {
                    // a game from elsewhere: its program on this PC
                    let (shop, id) = (op_shop.clone(), op_id.clone());
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-choose-program",
                        Some("file"),
                        Some(self.tr("game_simple.choose_program")),
                        border,
                        true,
                    )
                    .on_click(move |_, _, cx| {
                        crate::services::installer::pick_executable(&shop, &id, cx)
                    })
                    .into_any_element()
                } else {
                    // disabled while the download member downloads; dimmed
                    // (opacity .5, still clickable) with no repacks, no Steam
                    // import to download and no Epic import
                    let download_member = entry
                        .game
                        .str("downloadGameId")
                        .and_then(|id| entry.members.iter().find(|m| m.id() == id))
                        .unwrap_or(operational);
                    let downloading = hydra_core::library::is_downloading(download_member);
                    let has_repacks = self
                        .download
                        .repacks_state
                        .as_ref()
                        .is_some_and(|r| !r.list.is_empty());
                    let active = || entry.members.iter().filter(|m| !m.flag("isDeleted"));
                    // the Steam import can still download on Steam (no
                    // executable yet)
                    let steam = active()
                        .find(|m| m.shop() == "steam" && m.flag("hasActiveSteamImport"))
                        .is_some_and(|m| m.str("executablePath").is_none_or(str::is_empty));
                    let epic =
                        active().any(|m| m.shop() == "epic" && m.flag("hasActiveEpicImport"));
                    let dim = !has_repacks && !steam && !epic;
                    // disabled while downloading: no hover, the not-allowed
                    // cursor
                    super::widgets::outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-download",
                        Some("download"),
                        Some(self.tr("game_details.download")),
                        border,
                        !downloading,
                    )
                    .when(dim || downloading, |b| b.opacity(theme::DISABLED_OPACITY))
                    .when(!downloading, |b| b.on_click(open_modal))
                    .into_any_element()
                })
                // the heart fills, pops and bursts (like_burst.rs); the
                // library shows the change at once (services/favorites.rs)
                .child(
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION,
                        "hero-favorite",
                        None,
                        None,
                        border,
                        true,
                    )
                    .child(
                        self.favorite_fx
                            .render(favorite, hex(theme::MUTED), Instant::now()),
                    )
                    .on_click({
                        let members = members.clone();
                        cx.listener(move |page: &mut GamePage, _, _, cx| {
                            page.toggle_favorite(members.clone(), !favorite, cx)
                        })
                    }),
                )
                // Pin: signed in and not a custom game
                .when(show_pin, |d| {
                    d.child(
                        outline_button_in(
                            crate::custom_theme::slot::HERO_PANEL_ACTION,
                            "hero-pin",
                            Some(if pinned { "pin-slash" } else { "pin" }),
                            None,
                            border,
                            true,
                        )
                        .when(!busy, |b| {
                            let members = members.clone();
                            b.on_click(cx.listener(move |page: &mut GamePage, _, _, cx| {
                                page.library_group_action(
                                    members.clone(),
                                    LibraryAction::Pin(!pinned),
                                    cx,
                                )
                            }))
                        }),
                    )
                })
                // the user's own lists
                .child({
                    let (glyph, label) = if entry.game.collection_ids().is_empty() {
                        ("plus", "game_details.add_to_list")
                    } else {
                        ("check", "game_details.in_list")
                    };
                    let group = std::rc::Rc::new(entry.clone());
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION,
                        "hero-lists",
                        Some(glyph),
                        Some(self.tr(label)),
                        border,
                        true,
                    )
                    .on_click(move |ev, _, cx| {
                        let at = ev.position();
                        crate::services::game_menu::show_lists(
                            group.clone(),
                            f32::from(at.x) - 24.0,
                            // under the button, so its new word can be read
                            f32::from(at.y) + 28.0,
                            cx,
                        );
                    })
                })
                .child(
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION,
                        "hero-options",
                        Some("gear"),
                        Some(self.tr("game_details.options")),
                        border,
                        true,
                    )
                    .on_click(cx.listener(
                        |page: &mut GamePage, _, window, cx| {
                            page.open_options("general", window, cx)
                        },
                    )),
                )
                .into_any_element()
        } else if !ONLINE_SERVICES
            && self.has_source_downloads()
            && !steam_app
                .as_ref()
                .is_some_and(|app| self.steam_has_game(app))
        {
            choose_install_button(border)
                .on_click(open_modal)
                .into_any_element()
        } else if let Some(app_id) = steam_app {
            {
                let has = self.steam_has_game(&app_id);
                let own = self.steam_game_is_own(&app_id);
                install_button(app_id, has, own, border, cx)
            }
        } else {
            // not in the library: Add to library and Open download options;
            // with no repacks only Add to library
            let has_repacks = self
                .download
                .repacks_state
                .as_ref()
                .is_some_and(|r| !r.list.is_empty());
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    outline_button_in(
                        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
                        "hero-add",
                        Some("plus-circle"),
                        Some(self.tr("game_details.add_to_library")),
                        border,
                        true,
                    )
                    .on_click(cx.listener(|page: &mut GamePage, _, _, cx| page.add_to_library(cx))),
                )
                .when(has_repacks, |d| {
                    d.child(
                        outline_button_in(
                            crate::custom_theme::slot::HERO_PANEL_ACTION,
                            "hero-download-options",
                            None,
                            Some(self.tr("game_details.open_download_options")),
                            border,
                            true,
                        )
                        .on_click(open_modal),
                    )
                })
                .into_any_element()
        }
    }

    /// The extraction's and the download's progress along the header's bottom
    /// (the width eases 0.2s, the download's is dimmed while paused).
    fn progress_bars(&mut self, now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let download = self.hero_download_state(cx);
        let mut bars = Vec::new();
        if let Some(progress) = download.extraction {
            self.hero_bars[0].set(progress as f32, now);
            bars.push(bottom_bar(
                self.hero_bars[0].value(now),
                crate::palette::accent(),
                1.0,
            ));
        }
        if download.show_bar {
            self.hero_bars[1].set(download.shown as f32, now);
            self.hero_bars[2].set(
                if download.active {
                    1.0
                } else {
                    theme::DISABLED_OPACITY
                },
                now,
            );
            bars.push(bottom_bar(
                self.hero_bars[1].value(now),
                crate::palette::accent(),
                self.hero_bars[2].value(now),
            ));
        }
        bars
    }
}

/// "Install", in Play's place: the user's sources have the game, so the
/// dialog asks which one, or Steam.
fn choose_install_button(border: gpui::Rgba) -> gpui::Stateful<gpui::Div> {
    outline_button_in(
        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
        "hero-install",
        Some("download"),
        Some(crate::app::tr("game_details.install")),
        border,
        true,
    )
}

/// "Install on Steam", or "Get it on Steam" for a game that may still have to
/// be bought, in Play's place.
fn install_button(
    app_id: String,
    installed: bool,
    own: bool,
    border: gpui::Rgba,
    cx: &mut Context<GamePage>,
) -> gpui::AnyElement {
    outline_button_in(
        crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST,
        "hero-install-steam",
        Some("steam-logo"),
        Some(crate::app::tr(if installed {
            "game_details.add_to_library"
        } else if own {
            "game_simple.install_on_steam"
        } else {
            "game_simple.get_on_steam"
        })),
        border,
        true,
    )
    .on_click(cx.listener(move |page: &mut GamePage, _, _, cx| page.get_from_steam(&app_id, cx)))
    .into_any_element()
}

/// The hero panel's view of the open game's extraction and download.
pub(super) struct HeroDownload {
    /// the extraction's progress (0..1)
    extraction: Option<f64>,
    /// active or paused and not finished
    has_download: bool,
    active: bool,
    /// stopped by an error: it can be tried again
    failed: bool,
    /// the live packet's progress while active, else the stored one
    shown: f64,
    show_bar: bool,
}

impl GamePage {
    /// Whether the user's sources have downloads of the game.
    pub(super) fn has_source_downloads(&self) -> bool {
        self.download
            .repacks_state
            .as_ref()
            .is_some_and(|r| !r.list.is_empty())
    }

    fn hero_download_state(&self, cx: &gpui::App) -> HeroDownload {
        let id = format!("{}:{}", self.route.shop, self.route.object_id);
        let state = crate::services::downloads::state(cx);
        let extraction = state
            .as_ref()
            .and_then(|s| s.read(cx).extraction.clone())
            .filter(|(visible, _)| *visible == id)
            .map(|(_, p)| p);
        let mut out = HeroDownload {
            extraction,
            has_download: false,
            active: false,
            failed: false,
            shown: 0.0,
            show_bar: false,
        };
        // HYDRA_DEV_HERO_DOWNLOAD=active:0.6 | paused:0.42 | extract:0.3 shows
        // a state without a download
        if let Ok(dev) = std::env::var("HYDRA_DEV_HERO_DOWNLOAD")
            && let Some((kind, value)) = dev.split_once(':')
            && let Ok(value) = value.parse::<f64>()
        {
            match kind {
                "extract" => out.extraction = Some(value),
                _ => {
                    out.has_download = true;
                    out.active = kind == "active";
                    out.shown = value;
                    out.show_bar = true;
                }
            }
            return out;
        }
        let Some(download) = hydra_downloads::layout::get(&crate::app::db(), &id) else {
            return out;
        };
        let status = hydra_downloads::layout::status(&download).to_string();
        let progress = download
            .get("progress")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let live = state
            .and_then(|s| s.read(cx).last_packet.clone())
            .filter(|p| p.game_id == id && status == "active");
        out.shown = live.map_or(progress, |p| p.progress);
        out.has_download =
            matches!(status.as_str(), "active" | "paused" | "error") && progress != 1.0;
        out.failed = status == "error" && progress != 1.0;
        out.active = status == "active";
        out.show_bar = (status == "active" && progress < 1.0) || status == "paused";
        out
    }
}

/// progress.hero-panel__progress-bar: the element, its
/// `::-webkit-progress-bar` (the track) and `::-webkit-progress-value`.
fn bottom_bar(value: f32, color: gpui::Rgba, opacity: f32) -> gpui::AnyElement {
    let slot = crate::custom_theme::slot::HERO_PANEL_PROGRESS;
    let pseudo =
        |p| crate::custom_theme::apply::pseudo_background(slot, hydra_theme::State::Normal, p);
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(3.))
        .when(opacity < 0.999, |d| d.opacity(opacity))
        .when_some(pseudo(hydra_theme::PseudoElement::ProgressBar), |d, c| {
            d.bg(c)
        })
        .map(|d| crate::custom_theme::apply::surface(d, slot, 0.))
        .map(|d| {
            crate::custom_theme::apply::boxed(
                d,
                slot,
                crate::custom_theme::apply::BoxProps {
                    height: true,
                    ..Default::default()
                },
            )
        })
        .child(
            div()
                .h_full()
                .w(gpui::relative(value.clamp(0.0, 1.0)))
                .bg(pseudo(hydra_theme::PseudoElement::ProgressValue).unwrap_or(color)),
        )
        .into_any_element()
}

fn skel(w: f32, h: f32, started: Instant) -> impl IntoElement {
    super::widgets::skeleton(Some(w), h, 6.0, started)
}
