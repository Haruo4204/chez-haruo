//! The game page's cards: your own play and files, the completion times, the
//! store's facts, controllers and English, and the wide column's text and
//! requirements. A fact that isn't known says so; none is made up.

use std::time::Instant;

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, InteractiveElement, IntoElement,
    MotionDurationExt, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
    div, millis, prelude::*, px, svg,
};
use gpui_elements::editable_text::EditableTextState;

use hydra_db::keys;

use super::facts::{self, SPECS, Times};
use super::page::{CARD_PADDING, card, fact};
use super::{GamePage, rich};
use crate::app::{i18n, tr, tr_with};
use crate::assets::icon;
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, button, toast, tooltip};
use crate::theme::{self, ease, hex, white};

gpui::actions!(game_page, [CloseTimes]);

/// The requirements are a table from this width on.
const REQUIREMENTS_TABLE: f32 = 560.0;

/// Escape in the times form, over the field's own.
pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("escape", CloseTimes, Some("GameTimes > EditableText")),
        gpui::KeyBinding::new("escape", CloseTimes, Some("GameTimes")),
    ]);
}

/// The times being typed in.
pub(super) struct TimesEdit {
    fields: [Entity<EditableTextState>; 3],
    /// A field holds something that isn't hours.
    invalid: bool,
}

const TIME_LABELS: [&str; 3] = [
    "game_page.time_main",
    "game_page.time_extras",
    "game_page.time_complete",
];

fn text_button(
    id: &'static str,
    glyph: &'static str,
    label: SharedString,
) -> crate::components::button::Button {
    let button = button(id, ButtonTheme::Outline).small(true);
    button.glyph(glyph, 14.0).label(label)
}

fn hours_label(hours: f64) -> SharedString {
    tr_with(
        "game_page.hours_count",
        &[("hours", facts::hours_text(hours).into())],
    )
}

impl GamePage {
    // ---- your own play -------------------------------------------------------

    pub(super) fn render_yours(
        &mut self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.entry.as_ref()?;
        let game = &entry.game;
        let ms = game.displayed_play_time();
        let last = game
            .str("lastTimePlayed")
            .and_then(hydra_core::library::parse_iso_millis);
        let minutes = ms / 60_000.0;
        let (amount, unit) = if minutes < 120.0 {
            let amount = format!("{minutes:.0}");
            let unit = if amount == "1" {
                "game_page.minute"
            } else {
                "game_page.minutes"
            };
            (amount, unit)
        } else {
            (
                i18n().format_number((minutes / 60.0).round()),
                "game_page.hours",
            )
        };
        let played: SharedString = match last {
            Some(at) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64);
                let period = hydra_i18n::date::format_distance(at, now, true);
                tr_with(
                    "game_details.last_time_played",
                    &[("period", period.into())],
                )
            }
            None if ms > 0.0 => self.tr("game_page.last_played_unknown"),
            None => self.tr("game_page.counts_while_open"),
        };
        let counted = ms > 0.0 || last.is_some();
        let manual = game.flag("hasManuallyUpdatedPlaytime");
        let total = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(if counted { 44. } else { 22. }))
                            .line_height(gpui::relative(1.1))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hex(theme::MUTED))
                            .child(if counted {
                                amount.into()
                            } else {
                                self.tr("game_page.not_counted")
                            }),
                    )
                    .when(counted, |d| {
                        d.child(
                            div()
                                .pb(px(6.))
                                .font_family(theme::PIXEL)
                                .font_features(theme::pixel_features())
                                .text_size(px(22.))
                                .text_color(hex(theme::BODY))
                                .child(self.tr(unit)),
                        )
                    })
                    // a playtime set by hand says so
                    .when(manual, |d| {
                        d.child(tooltip::attach(
                            div().id("manual-playtime").pb(px(6.)).child(
                                svg()
                                    .path(icon("pencil-14"))
                                    .size(px(14.))
                                    .text_color(hex(theme::SUBTLE)),
                            ),
                            "manual-playtime",
                            tr("game_details.manual_playtime_tooltip"),
                            tooltip::Place::Top,
                        ))
                    }),
            )
            .child(
                div()
                    .text_size(px(theme::HINT_SIZE))
                    .text_color(hex(theme::SUBTLE))
                    .child(played),
            );

        let installed = entry.members[entry.operational].is_playable();
        let install = self.install.clone().filter(|_| installed);
        let mut rows: Vec<AnyElement> = Vec::new();
        if installed {
            let text = |text: String| SharedString::from(text).into_any_element();
            rows.push(fact(
                self.tr("game_page.source"),
                install.as_ref().map(|i| {
                    let ours = entry.members.iter().any(|m| m.download().is_some());
                    i.store
                        .or(ours.then_some(hydra_brand::NAME))
                        .map_or_else(|| self.tr("game_page.source_pc"), SharedString::from)
                        .into_any_element()
                }),
            ));
            rows.push(fact(
                self.tr("game_page.version"),
                install.as_ref().and_then(|i| i.version.as_ref()).map(|v| {
                    tr_with("game_page.build", &[("number", v.clone().into())]).into_any_element()
                }),
            ));
            rows.push(fact(
                self.tr("game_page.size"),
                match &install {
                    Some(i) if i.measuring => {
                        Some(self.tr("game_page.measuring").into_any_element())
                    }
                    Some(i) => i
                        .size
                        .map(|bytes| text(crate::data::format_bytes(bytes as f64))),
                    None => None,
                },
            ));
        }
        let line = install
            .as_ref()
            .and_then(|i| self.drive_piece(i, width - 2.0 * CARD_PADDING));
        let location = install.map(|install| {
            let path = install.path.clone();
            let shown: SharedString = path.display().to_string().into();
            // the whole path shows over the row, which opens it
            tooltip::attach(
                div()
                    .id("open-folder")
                    .w_full()
                    .h(px(38.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(8.))
                    .bg(white(0.04))
                    .cursor_pointer()
                    .transitions(|t| t.bg(millis(200).with_easing(ease)))
                    .hover(|s| s.bg(white(0.1)))
                    .active(|s| s.opacity(theme::ACTIVE_OPACITY))
                    .map(crate::components::focus::keyboard_button)
                    .on_click(move |_, _, _| super::options::reveal(&path))
                    .child(
                        svg()
                            .path(icon("folder-open"))
                            .size(px(16.))
                            .flex_none()
                            .text_color(crate::palette::accent()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(hex(theme::BODY))
                            .child(shown.clone()),
                    ),
                "open-folder",
                shown,
                tooltip::Place::Top,
            )
        });
        let manage = [
            text_button(
                "yours-playtime",
                "clock-16",
                self.tr("game_page.edit_playtime"),
            )
            .on_click(cx.listener(|page: &mut GamePage, _, _, cx| {
                let (shop, object_id) = page.achievement_identity();
                page.open_playtime_of(super::playtime::Kind::Update, shop, object_id, cx)
            })),
            text_button(
                "yours-pictures",
                "image",
                self.tr("game_page.change_pictures"),
            )
            .on_click(cx.listener(|page: &mut GamePage, _, window, cx| {
                page.open_options("assets", window, cx)
            })),
        ];
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(total)
            .children(line)
            .when(!rows.is_empty(), |d| {
                d.child(div().flex().flex_col().gap(px(8.)).children(rows))
            })
            .children(location)
            .child(div().flex().flex_wrap().gap(px(8.)).children(manage))
            .into_any_element();
        Some(card(
            "card-yours",
            self.tr("game_page.your_game"),
            None,
            content,
        ))
    }

    /// The game's drive as a line: this game, everything else, what is free.
    fn drive_piece(&self, install: &facts::Install, width: f32) -> Option<AnyElement> {
        use crate::components::painted_line::{Piece, painted_line};
        use crate::data::format_bytes;
        let size = install.size.filter(|size| *size > 0)?;
        let (free, total) = install.drive?;
        let used = total.checked_sub(free)?.saturating_sub(size);
        let piece = |label: SharedString, amount: u64, color| Piece {
            tip: format!("{label}: {}", format_bytes(amount as f64)).into(),
            label,
            amount: amount as f64,
            color,
            on_click: None,
        };
        let pieces = [
            piece(self.title.clone(), size, crate::palette::accent()),
            piece(tr("storage.other"), used, hex(0x3a3a3a)),
            piece(tr("storage.free"), free, hex(0x232323)),
        ];
        Some(painted_line("game-drive", &pieces, width, 20.0))
    }

    // ---- completion times ----------------------------------------------------

    pub(super) fn render_times(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.times_edit.is_some() {
            return Some(self.render_times_edit(cx));
        }
        use crate::services::play_times::Answer;
        let note = |text: SharedString| {
            div()
                .text_size(px(theme::SMALL_SIZE))
                .text_color(hex(theme::SUBTLE))
                .child(text)
        };
        let own = !self.times.is_empty();
        let in_library = self.entry.is_some();
        let found = match &self.play_times {
            Some(Answer::Found(found)) => Some(found),
            _ => None,
        };
        let completion = found.and_then(|found| found.completion.as_ref());
        let mut actions: Vec<AnyElement> = Vec::new();
        let content = if own {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .children(self.time_rows(self.times.0, now))
                .child(note(self.tr("game_page.times_yours")))
        } else if let Some(completion) = completion {
            let source = if completion.reports > 0 {
                tr_with(
                    "game_page.times_igdb_count",
                    &[("count", completion.reports.to_string().as_str().into())],
                )
            } else {
                self.tr("game_page.times_igdb")
            };
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .children(self.time_rows(completion.hours, now))
                .child(note(source))
        } else {
            let body = div().flex().flex_col().gap(px(10.));
            let body = match &self.play_times {
                None => body.child(note(self.tr("game_page.times_looking"))),
                Some(Answer::Found(found)) if found.median.is_some() => body
                    .child(fact(
                        self.tr("game_page.times_played"),
                        found
                            .median
                            .map(|hours| hours_label(hours).into_any_element()),
                    ))
                    .child(note(self.tr("game_page.times_played_note"))),
                Some(Answer::Unreachable) => {
                    actions.push(
                        text_button("times-again", "sync-16", self.tr("game_page.times_again"))
                            .on_click(cx.listener(|page, _, _, cx| {
                                page.look_up_times_online();
                                page.lazy.invalidate();
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                    body.child(note(self.tr("game_page.times_unreachable")))
                }
                Some(Answer::KeyRefused) => {
                    body.child(note(self.tr("game_page.times_key_refused")))
                }
                Some(Answer::Off) => body.child(note(self.tr("game_page.times_off"))),
                Some(Answer::Found(_)) => body.child(note(self.tr("game_page.times_none"))),
            };
            if self.play_times.is_some() {
                let prefs = crate::services::prefs::get();
                if crate::services::play_times::key(&prefs).is_none()
                    || matches!(self.play_times, Some(Answer::KeyRefused | Answer::Off))
                {
                    actions.push(
                        text_button("times-setup", "gear", self.tr("game_page.times_setup"))
                            .on_click(|_, _, cx| {
                                crate::shell::navigate("/settings?tab=content_gameplay", cx)
                            })
                            .into_any_element(),
                    );
                }
                if in_library {
                    actions.push(
                        text_button("times-add", "pencil-14", self.tr("game_page.times_add"))
                            .on_click(
                                cx.listener(|page, _, window, cx| page.edit_times(window, cx)),
                            )
                            .into_any_element(),
                    );
                }
                actions.push(self.look_up_times());
            }
            body.when(!actions.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap(px(8.)).children(actions))
            })
        };
        let edit = (in_library && (own || completion.is_some())).then(|| {
            tooltip::attach(
                div()
                    .id("times-edit")
                    .p(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .transitions(|t| t.bg(millis(200).with_easing(ease)))
                    .hover(|s| s.bg(white(0.1)))
                    .map(crate::components::focus::keyboard_button)
                    .on_click(cx.listener(|page, _, window, cx| page.edit_times(window, cx)))
                    .child(
                        svg()
                            .path(icon("pencil-14"))
                            .size(px(14.))
                            .text_color(hex(theme::SUBTLE)),
                    ),
                "times-edit",
                self.tr("game_page.times_edit"),
                tooltip::Place::Top,
            )
            .into_any_element()
        });
        Some(card(
            "card-times",
            self.tr("game_page.times"),
            edit,
            content.into_any_element(),
        ))
    }

    /// The three times, each with a bar as long as its share of the longest.
    fn time_rows(&self, times: [Option<f64>; 3], now: Instant) -> Vec<AnyElement> {
        let longest = times.iter().flatten().copied().fold(0.0, f64::max);
        let grown = self.entrance(6, 900.0, now);
        let row = |(label, hours): (&&'static str, Option<f64>)| {
            let share = hours.map_or(0.0, |h| (h / longest) as f32) * grown;
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(fact(
                    self.tr(label),
                    hours.map(|hours| hours_label(hours).into_any_element()),
                ))
                .child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(white(0.07))
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(share))
                                .rounded(px(2.))
                                .bg(crate::palette::accent()),
                        ),
                )
                .into_any_element()
        };
        TIME_LABELS.iter().zip(times).map(row).collect()
    }

    /// The website with these times, in the browser.
    fn look_up_times(&self) -> AnyElement {
        let title = self.title.to_string();
        let look_up = text_button(
            "times-look-up",
            "link-external",
            self.tr("game_page.times_look_up"),
        )
        .on_click(move |_, _, _| {
            let query = hydra_core::leaderboards::encode_uri_component(&title);
            crate::services::checkout::open_external(&format!(
                "https://howlongtobeat.com/?q={query}"
            ));
        });
        div().flex().child(look_up).into_any_element()
    }

    /// The library's record the times are kept with: the page's own, else (a
    /// game linked to a store page) its first one.
    pub(super) fn times_record(&self) -> String {
        let own = keys::game(&self.route.shop, &self.route.object_id);
        match &self.entry {
            Some(entry)
                if crate::app::db()
                    .get_in::<serde_json::Value>(keys::GAMES, &own)
                    .is_none() =>
            {
                let member = &entry.members[0];
                keys::game(member.shop(), member.object_id())
            }
            _ => own,
        }
    }

    fn edit_times(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let times = self.times;
        self.times_edit = Some(TimesEdit {
            fields: times.0.map(|hours| {
                let state = text_state(cx);
                if let Some(hours) = hours {
                    state.update(cx, |t, cx| t.emplace(&facts::hours_text(hours), cx));
                }
                state
            }),
            invalid: false,
        });
        if let Some(edit) = &self.times_edit {
            edit.fields[0].focus_handle(cx).focus(window, cx);
        }
        self.reveal_times = 3;
        self.lazy.invalidate();
        cx.notify();
    }

    fn save_times(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.times_edit.as_mut() else {
            return;
        };
        let mut times = Times::default();
        for (field, hours) in edit.fields.iter().zip(&mut times.0) {
            let text = field.read(cx).as_str().to_string();
            *hours = facts::parse_hours(&text);
            if hours.is_none() && !text.trim().is_empty() {
                edit.invalid = true;
                cx.notify();
                return;
            }
        }
        if times.save(&self.times_record()) {
            self.times = times;
            self.times_edit = None;
            self.want_focus = true;
        } else {
            toast::error(self.tr("game_page.times_not_saved"), cx);
        }
        self.lazy.invalidate();
        cx.notify();
    }

    fn close_times(&mut self, cx: &mut Context<Self>) {
        self.times_edit = None;
        // the page takes its keys back
        self.want_focus = true;
        self.lazy.invalidate();
        cx.notify();
    }

    fn render_times_edit(&self, cx: &mut Context<Self>) -> AnyElement {
        let edit = self.times_edit.as_ref().expect("checked by the caller");
        let rows = TIME_LABELS
            .iter()
            .zip(&edit.fields)
            .enumerate()
            .map(|(i, (label, field))| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(theme::HINT_SIZE))
                            .text_color(hex(theme::BODY))
                            .child(self.tr(label)),
                    )
                    .child(div().w(px(110.)).flex_none().child(text_field(
                        ("times-field", i),
                        field,
                        self.tr("game_page.hours"),
                        FieldTheme::Primary,
                    )))
            });
        let content = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .key_context("GameTimes")
            .on_action(cx.listener(|page, _: &CloseTimes, _, cx| page.close_times(cx)))
            .capture_key_down(cx.listener(|page, event: &gpui::KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => page.save_times(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .children(rows)
            .when(edit.invalid, |d| {
                d.child(
                    div()
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(hex(theme::ERROR))
                        .child(self.tr("game_page.times_invalid")),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        button("times-save", ButtonTheme::Primary)
                            .small(true)
                            .label(self.tr("game_page.save"))
                            .on_click(cx.listener(|page, _, _, cx| page.save_times(cx))),
                    )
                    .child(
                        button("times-cancel", ButtonTheme::Outline)
                            .small(true)
                            .label(self.tr("game_page.cancel"))
                            .on_click(cx.listener(|page, _, _, cx| page.close_times(cx))),
                    )
                    .child(self.look_up_times()),
            )
            .into_any_element();
        card("card-times", self.tr("game_page.times"), None, content)
    }

    // ---- the store's facts ---------------------------------------------------

    /// Controllers, the game's own English, and who made it (the genres are
    /// in the header).
    pub(super) fn render_details(
        &mut self,
        _: Instant,
        _: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let details = self.details.as_ref()?;
        // Epic's store says nothing about controllers
        let controller = match self.controller {
            "full" => Some(("game_details.controller_support_full_label", Some(true))),
            "partial" => Some(("game_details.controller_support_partial_label", None)),
            _ if self.route.shop == "steam" => Some(("game_page.controller_none", Some(false))),
            _ => None,
        };
        // the store lists a language, and whether it has full audio
        let known = !self.languages.is_empty();
        let english = self
            .languages
            .iter()
            .find(|(name, _)| name.starts_with("English"));
        let yes_no = |yes: bool| {
            known.then_some(if yes {
                ("game_page.yes", Some(true))
            } else {
                ("game_page.no", Some(false))
            })
        };
        let rows = [
            ("gamepad-2", "game_page.controller", controller),
            (
                "comment",
                "game_page.english_text",
                yes_no(english.is_some()),
            ),
            (
                "speaker-high",
                "game_page.english_audio",
                yes_no(english.is_some_and(|(_, audio)| *audio)),
            ),
        ];
        let rows = rows.map(|(glyph, label, state)| {
            let (text, color, mark) = match state {
                Some((text, Some(true))) => (text, theme::SUCCESS, Some("check")),
                Some((text, None)) => (text, theme::WARNING, None),
                Some((text, Some(false))) => (text, theme::SUBTLE, None),
                None => ("game_page.unknown", theme::SUBTLE, None),
            };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(theme::HINT_SIZE))
                .child(
                    svg()
                        .path(icon(glyph))
                        .size(px(16.))
                        .flex_none()
                        .text_color(hex(theme::SUBTLE)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(hex(theme::BODY))
                        .child(self.tr(label)),
                )
                .children(mark.map(|mark| {
                    svg()
                        .path(icon(mark))
                        .size(px(13.))
                        .flex_none()
                        .text_color(hex(color))
                }))
                .child(div().text_color(hex(color)).child(self.tr(text)))
        });
        let list = |values: &[String]| {
            (!values.is_empty()).then(|| SharedString::from(values.join(", ")).into_any_element())
        };
        let released =
            (!self.release_date.is_empty()).then(|| self.release_date.clone().into_any_element());
        let credits = [
            fact(self.tr("game_page.developer"), list(&details.developers)),
            fact(self.tr("game_page.publisher"), list(&details.publishers)),
            fact(self.tr("game_page.released"), released),
        ];
        let content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(rows)
            .child(div().w_full().h(px(1.)).bg(theme::border()))
            .children(credits)
            .into_any_element();
        Some(card(
            "card-details",
            self.tr("game_page.details"),
            None,
            content,
        ))
    }

    // ---- the wide column's text ----------------------------------------------

    pub(super) fn has_about(&self) -> bool {
        !self.desc.is_empty()
            || self
                .details
                .as_ref()
                .is_some_and(|d| !d.short_description.is_empty())
    }

    /// The store's one-line summary, then its long text, folded.
    pub(super) fn render_about(
        &mut self,
        width: f32,
        now: Instant,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.has_about() {
            return None;
        }
        let summary = self
            .details
            .as_ref()
            .map(|d| hydra_store::html::decode_entities(&d.short_description))
            .filter(|text| !text.is_empty());
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(summary.map(|text| {
                div()
                    .text_size(px(16.))
                    .line_height(px(25.))
                    .text_color(hex(theme::MUTED))
                    .child(text)
            }))
            .when(!self.desc.is_empty(), |d| {
                d.child(self.render_description(width - 42.0, now, scale, cx))
            })
            .into_any_element();
        Some(card(
            "card-about",
            self.tr("game_details.about_this_game"),
            None,
            content,
        ))
    }

    /// Minimum, then recommended, each a list of its own: what fits beside
    /// the page's text. Only the first list, without its notes, until
    /// "Show more": both are much longer than the text beside them.
    fn requirements_lists(
        &self,
        shown: &[usize],
        missing: Option<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.requirements_open;
        let folds = shown.len() > 1 || shown.iter().any(|side| !self.specs[*side].notes.is_empty());
        let listed = if open { shown.len() } else { 1 };
        let labels = ["game_details.minimum", "game_details.recommended"];
        let lists = shown.iter().take(listed).enumerate().map(|(place, side)| {
            let specs = &self.specs[*side];
            let line = |label: SharedString, text: AnyElement| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(hex(theme::SUBTLE))
                            .child(label),
                    )
                    .child(div().w_full().child(text))
            };
            // what a side doesn't list is left out: the other one has it
            let lines = SPECS.iter().enumerate().filter_map(|(at, name)| {
                let text = specs.get(at)?.to_string();
                let label = self.tr(&format!("game_page.spec_{name}"));
                Some(line(label, text.into_any_element()))
            });
            // notes both sides share are written once, under the first
            let repeated = place > 0 && self.specs[shown[0]].notes == specs.notes;
            let notes = (open && !specs.notes.is_empty() && !repeated).then(|| {
                let notes = specs.notes.iter().map(|note| div().child(note.clone()));
                let notes = div().flex().flex_col().gap(px(4.)).children(notes);
                line(self.tr("game_page.spec_notes"), notes.into_any_element())
            });
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .when(place > 0, |d| {
                    d.pt(px(16.)).border_t_1().border_color(theme::border())
                })
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(crate::palette::accent())
                        .child(self.tr(labels[*side])),
                )
                .children(lines)
                .children(notes)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_size(px(theme::HINT_SIZE))
            .line_height(px(20.))
            .text_color(hex(theme::MUTED))
            .children(lists)
            .children(missing)
            .children(folds.then(|| {
                div().flex().child(
                    crate::components::button(
                        "requirements-toggle",
                        crate::components::ButtonTheme::Outline,
                    )
                    .small(true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.requirements_open = !this.requirements_open;
                        cx.notify();
                    }))
                    .child(self.tr(if open {
                        "game_details.show_less"
                    } else {
                        "game_details.show_more"
                    })),
                )
            }))
            .into_any_element()
    }

    /// Minimum and recommended side by side where there is room.
    pub(super) fn render_requirements(
        &mut self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.details.as_ref()?;
        let title = self.tr("game_details.requirements");
        let has = [
            !self.requirements[0].is_empty(),
            !self.requirements[1].is_empty(),
        ];
        if has == [false, false] {
            let content = div()
                .text_color(hex(theme::SUBTLE))
                .child(self.tr("game_page.no_requirements"))
                .into_any_element();
            return Some(card("card-requirements", title, None, content));
        }
        // text that isn't "Label: value" is shown as the store wrote it
        let raw = |lines: &[rich::Line]| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(lines.iter().map(|line| match line {
                    rich::Line::Paragraph(r) | rich::Line::Bullet(r) => div().child(r.element()),
                }))
        };
        // a side that only repeats a note ("Requires a 64-bit processor") has
        // nothing to compare
        let readable = !self.specs.iter().all(facts::Specs::is_empty);
        let shown: Vec<usize> = (0..2)
            .filter(|i| has[*i] && !(readable && self.specs[*i].is_empty()))
            .collect();
        let missing = (shown.len() == 1).then(|| {
            div()
                .px(px(12.))
                .pt(px(10.))
                .text_color(hex(theme::SUBTLE))
                .child(self.tr(if shown[0] == 0 {
                    "game_page.no_recommended"
                } else {
                    "game_page.no_minimum"
                }))
        });
        if readable && width < REQUIREMENTS_TABLE {
            let content = self.requirements_lists(&shown, missing.map(|m| m.px_0()), cx);
            return Some(card("card-requirements", title, None, content));
        }
        let label_w = 130.0;
        let labels = ["game_details.minimum", "game_details.recommended"];
        let cell = || div().flex_1().min_w_0();
        let row = |label: Option<SharedString>, cells: Vec<AnyElement>, head: bool, odd: bool| {
            div()
                .w_full()
                .flex()
                .gap(px(16.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .when(odd, |d| d.bg(white(0.03)))
                .when(head, |d| {
                    d.font_weight(FontWeight::BOLD)
                        .text_color(crate::palette::accent())
                })
                .child(
                    div()
                        .w(px(label_w))
                        .flex_none()
                        .text_color(hex(theme::SUBTLE))
                        .children(label),
                )
                .children(cells)
        };
        let mut rows = vec![row(
            None,
            shown
                .iter()
                .map(|i| cell().child(self.tr(labels[*i])).into_any_element())
                .collect(),
            true,
            false,
        )];
        if !readable {
            let cells = shown
                .iter()
                .map(|i| cell().child(raw(&self.requirements[*i])).into_any_element());
            rows.push(row(None, cells.collect(), false, true));
        } else {
            let listed = SPECS
                .iter()
                .enumerate()
                .filter(|(at, _)| shown.iter().any(|i| self.specs[*i].get(*at).is_some()));
            for (at, name) in listed {
                let cells = shown.iter().map(|i| match self.specs[*i].get(at) {
                    Some(text) => cell().child(text.to_string()).into_any_element(),
                    None => cell()
                        .text_color(hex(theme::SUBTLE))
                        .child(self.tr("game_page.not_listed"))
                        .into_any_element(),
                });
                let label = self.tr(&format!("game_page.spec_{name}"));
                rows.push(row(
                    Some(label),
                    cells.collect(),
                    false,
                    rows.len() % 2 == 1,
                ));
            }
            let list = |notes: &[String]| {
                let notes = notes.iter().map(|note| div().child(note.clone()));
                let notes = div().flex().flex_col().gap(px(6.)).children(notes);
                cell().child(notes).into_any_element()
            };
            let notes: Vec<&[String]> = shown
                .iter()
                .map(|i| self.specs[*i].notes.as_slice())
                .collect();
            if notes.iter().any(|notes| !notes.is_empty()) {
                // the same notes on both sides are written once
                let same = notes.windows(2).all(|pair| pair[0] == pair[1]);
                let notes = if same { &notes[..1] } else { &notes[..] };
                let cells = notes.iter().map(|notes| list(notes)).collect();
                let label = self.tr("game_page.spec_notes");
                let odd = rows.len() % 2 == 1;
                rows.push(row(Some(label), cells, false, odd));
            }
        }
        let content = div()
            .flex()
            .flex_col()
            .text_size(px(theme::HINT_SIZE))
            .line_height(px(20.))
            .text_color(hex(theme::MUTED))
            .children(rows)
            .children(missing)
            .into_any_element();
        Some(card("card-requirements", title, None, content))
    }
}
