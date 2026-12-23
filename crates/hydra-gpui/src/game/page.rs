//! The game page's composition under the header: the pictures, the text and
//! the requirements in the wide column, the cards (your own play, the
//! completion times, the store's facts) in the narrow one, or all in one
//! column in a small window. Also the bar that stays over a scrolled page.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MotionDurationExt,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, millis,
    prelude::*, px, svg,
};
use hydra_core::config::ONLINE_SERVICES;

use super::hero::HEADER_HEIGHT;
use super::widgets::{outline_button_in, skeleton};
use super::{GamePage, track_bounds};
use crate::assets::icon;
use crate::theme::{self, cubic_bezier, ease, hex, white};

const PADDING: f32 = 32.0;
const GAP: f32 = 24.0;
/// The page doesn't grow wider than this; it is centered from there.
const MAX_WIDTH: f32 = 1800.0;
/// From this width on the cards have two columns of their own.
const WIDE: f32 = 1640.0;
const WIDE_SIDE: f32 = 680.0;
/// Stacked cards share a row from this width on.
const CARD_PAIR: f32 = 600.0;
/// Two columns from this width on.
const TWO_COLUMNS: f32 = 820.0;
const BAR_HEIGHT: f32 = 60.0;
pub(super) const SCROLLBAR: f32 = 9.0;

/// Each part of the page comes in a moment after the one before it.
const ENTER_STEP: f32 = 55.0;
const ENTER_MS: f32 = 420.0;
const ENTER_SHIFT: f32 = 18.0;
/// The last part has come in (the header's artwork takes the longest).
const ENTER_TOTAL: Duration = Duration::from_millis(1000);

/// The page's columns, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Columns {
    /// From the page's left edge to its content.
    pub inset: f32,
    pub main: f32,
    /// The cards' column; as wide as the main one when they are stacked.
    pub side: f32,
    pub stacked: bool,
    /// The cards are two beside each other.
    pub pairs: bool,
}

pub(super) fn columns(page: f32) -> Columns {
    let width = (page - 2.0 * PADDING).clamp(240.0, MAX_WIDTH);
    let inset = ((page - width) / 2.0).max(0.0);
    if width < TWO_COLUMNS {
        return Columns {
            inset,
            main: width,
            side: width,
            stacked: true,
            pairs: width >= CARD_PAIR,
        };
    }
    let pairs = width >= WIDE;
    let side = if pairs {
        WIDE_SIDE
    } else {
        (width * 0.3).clamp(290.0, 380.0)
    };
    Columns {
        inset,
        main: width - GAP - side,
        side,
        stacked: false,
        pairs,
    }
}

/// A card: a title and its content on the raised surface, its border a
/// little lighter under the pointer.
pub(super) fn card(
    id: &'static str,
    title: SharedString,
    action: Option<AnyElement>,
    content: AnyElement,
) -> AnyElement {
    div()
        .id(id)
        .relative()
        .w_full()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded(px(14.))
        .border_1()
        .border_color(theme::border())
        .bg(hex(theme::DARK_BACKGROUND))
        .transitions(|t| t.border_color(millis(200).with_easing(ease)))
        .hover(|s| s.border_color(white(0.18)))
        .map(|d| {
            crate::custom_theme::apply::surface(d, crate::custom_theme::slot::SIDEBAR_SECTION, 14.)
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .min_h(px(24.))
                .child(super::content::section_title(title))
                .children(action),
        )
        .child(content)
        .into_any_element()
}

/// "label ........ value"; a value that isn't known is dimmed.
pub(super) fn fact(label: SharedString, value: Option<AnyElement>) -> AnyElement {
    let unknown = value.is_none();
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .text_size(px(theme::HINT_SIZE))
        .child(
            div()
                .flex_none()
                .text_color(hex(theme::SUBTLE))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .text_right()
                .text_color(hex(if unknown { theme::SUBTLE } else { theme::MUTED }))
                .child(value.unwrap_or_else(|| {
                    crate::app::tr("game_page.not_available").into_any_element()
                })),
        )
        .into_any_element()
}

impl GamePage {
    // ---- coming in -----------------------------------------------------------

    /// How far (0 to 1) the page's part `order` has come in over `span` ms;
    /// at once with reduced motion.
    pub(super) fn entrance(&self, order: u32, span: f32, now: Instant) -> f32 {
        let Some(start) = self.entered.filter(|_| !self.still) else {
            return if self.loaded { 1.0 } else { 0.0 };
        };
        let ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        let t = ((ms - order as f32 * ENTER_STEP) / span).clamp(0.0, 1.0);
        cubic_bezier(0.22, 1.0, 0.36, 1.0, t)
    }

    pub(super) fn is_entering(&self, now: Instant) -> bool {
        !self.still
            && self
                .entered
                .is_some_and(|start| now.saturating_duration_since(start) < ENTER_TOTAL)
    }

    /// `el` rising and fading in as the page's part `order`.
    pub(super) fn entering(&self, order: u32, now: Instant, el: AnyElement) -> AnyElement {
        let t = if self.loaded {
            self.entrance(order, ENTER_MS, now)
        } else {
            1.0
        };
        // an element's opacity is an offscreen pass: only while it comes in
        if t > 0.999 {
            return el;
        }
        div()
            .relative()
            .w_full()
            .top(px(ENTER_SHIFT * (1.0 - t)))
            .opacity(t)
            .child(el)
            .into_any_element()
    }

    // ---- the body ------------------------------------------------------------

    pub(super) fn render_body(
        &mut self,
        columns: Columns,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.loaded {
            return self.body_skeleton(columns);
        }
        self.reveal_times_form(now, cx);
        let mut order = 2;
        let mut next = || {
            order += 1;
            order
        };
        let main = columns.main;
        let scale = window.scale_factor();
        let mut wide: Vec<AnyElement> = Vec::new();
        let mut narrow: Vec<AnyElement> = Vec::new();
        let gallery = if self.media.is_empty() {
            self.lazy_part("no-pictures", |p| p.render_no_pictures(cx))
        } else {
            self.lazy_part("gallery", |p| {
                Some(p.render_gallery(main, now, window, cx).into_any_element())
            })
        };
        if let Some(gallery) = gallery {
            wide.push(self.entering(next(), now, gallery));
        }
        for (key, part) in [
            ("yours", Self::render_yours as Part),
            ("times", Self::render_times),
            ("details", Self::render_details),
        ] {
            if let Some(part) = self.lazy_part(key, |p| part(p, now, cx)) {
                let order = next();
                narrow.push(self.entering(order, now, part));
            }
        }
        let mut below: Vec<AnyElement> = Vec::new();
        if let Some(about) = self.lazy_part("description", |p| p.render_about(main, now, scale, cx))
        {
            below.push(self.entering(next(), now, about));
        }
        if let Some(requirements) = self.lazy_part("requirements", |p| p.render_requirements(main))
        {
            below.push(self.entering(next(), now, requirements));
        }
        self.push_online_parts(&mut below, &mut narrow, columns, now, window, cx);

        let column = |children: Vec<AnyElement>, width: f32| {
            div()
                .w(px(width))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(GAP))
                .children(children)
        };
        let row = div()
            .relative()
            .w_full()
            .flex()
            .px(px(columns.inset))
            .pt(px(8.))
            .pb(px(48.))
            .gap(px(GAP));
        if columns.pairs && narrow.len() > 1 {
            // the tallest (your own play) beside the others
            let half = (columns.side - GAP) / 2.0;
            let rest = narrow.split_off(1);
            narrow = vec![
                div()
                    .flex()
                    .gap(px(GAP))
                    .child(column(narrow, half))
                    .child(column(rest, half))
                    .into_any_element(),
            ];
        }
        if columns.stacked {
            wide.extend(narrow);
            wide.extend(below);
            row.child(column(wide, main))
        } else {
            wide.extend(below);
            row.child(column(wide, main))
                .child(column(narrow, columns.side))
        }
        .into_any_element()
    }

    /// What only the servers give: similar games, reviews, achievements.
    fn push_online_parts(
        &mut self,
        wide: &mut Vec<AnyElement>,
        narrow: &mut Vec<AnyElement>,
        columns: Columns,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !ONLINE_SERVICES || self.route.shop == "custom" {
            return;
        }
        let width = columns.main;
        if let Some(prompt) = self.render_review_prompt(width, now, cx) {
            wide.push(prompt.into_any_element());
        }
        let scale = window.scale_factor();
        if self.route.shop == "steam"
            && let Some(similar) = self.lazy_part("similar", |p| {
                p.render_similar(width, now, scale, cx)
                    .map(IntoElement::into_any_element)
            })
        {
            wide.push(similar);
        }
        let anchor = self.reviews_anchor.clone();
        if let Some(reviews) = self.lazy_part("reviews", |p| {
            p.render_reviews(width, window, cx)
                .map(IntoElement::into_any_element)
        }) {
            wide.push(track_bounds(reviews, &anchor).into_any_element());
        }
        narrow.push(
            self.render_sidebar(columns.side, now, window, cx)
                .into_any_element(),
        );
    }

    /// Scrolls the opened times form into the window, once it is measured.
    fn reveal_times_form(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.reveal_times == 0 {
            return;
        }
        self.reveal_times -= 1;
        if self.reveal_times > 0 {
            cx.notify();
            return;
        }
        let (Some(form), Some(view)) = (self.lazy.bounds("times"), self.viewport.get()) else {
            return;
        };
        let hidden = f32::from(form.bottom() - view.bottom()) + 24.0;
        if hidden > 0.0 {
            self.scroll_to(self.bar_offset + hidden, now, cx);
        }
    }

    /// Returns where the page ends up.
    fn scroll_to(&mut self, target: f32, now: Instant, cx: &mut Context<Self>) -> f32 {
        let max = self.max_scroll();
        let target = target.clamp(0.0, max);
        if self.still {
            self.scroll.set(target);
        } else {
            self.scroll.glide_out(target, max, now, 420.0);
        }
        cx.notify();
        target
    }

    fn body_skeleton(&self, columns: Columns) -> AnyElement {
        let started = self.skeleton_started;
        let picture = columns.main * 9.0 / 16.0;
        let card = |height: f32| skeleton(None, height, 14.0, started);
        div()
            .w_full()
            .flex()
            .px(px(columns.inset))
            .pt(px(8.))
            .gap(px(GAP))
            .child(
                div()
                    .w(px(columns.main))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .child(skeleton(None, picture.min(420.0), 14.0, started))
                    .children(
                        [1.0, 0.92, 0.97, 0.6]
                            .map(|part| skeleton(Some(columns.main * part), 16.0, 4.0, started)),
                    ),
            )
            .when(!columns.stacked, |d| {
                d.child(
                    div()
                        .w(px(columns.side))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(GAP))
                        .child(card(230.0))
                        .child(card(180.0))
                        .child(card(160.0)),
                )
            })
            .into_any_element()
    }

    // ---- the bar over a scrolled page ----------------------------------------

    /// The game's name, the page's sections and the main buttons, once the
    /// header's own are scrolled away.
    pub(super) fn render_bar(
        &mut self,
        columns: Columns,
        offset: f32,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let show = self.loaded && offset > HEADER_HEIGHT - BAR_HEIGHT;
        let want = if show { 1.0 } else { 0.0 };
        if self.still {
            self.bar.jump(want);
        } else {
            self.bar.set(want, now);
        }
        let last_offset = std::mem::replace(&mut self.bar_offset, offset);
        let t = self.bar.value(now);
        if t < 0.001 {
            return None;
        }
        let mut sections: Vec<(&'static str, &'static str)> = vec![("top", "game_page.overview")];
        if self.has_about() {
            sections.push(("description", "game_page.about"));
        }
        if !self.specs.iter().all(super::facts::Specs::is_empty) {
            sections.push(("requirements", "game_details.requirements"));
        }
        // scrolling away from the picked section lets go of it
        if let Some((_, target)) = self.section_picked
            && (offset - target).abs() > (last_offset - target).abs() + 0.5
        {
            self.section_picked = None;
        }
        let current = self.current_section(&sections, offset, last_offset);

        let links = sections.iter().map(|(key, label)| {
            let (key, active) = (*key, *key == current);
            div()
                .id(key)
                .h_full()
                .px(px(12.))
                .flex()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if active {
                    crate::palette::accent()
                } else {
                    white(0.0)
                })
                .text_size(px(theme::HINT_SIZE))
                .text_color(hex(if active { theme::MUTED } else { theme::SUBTLE }))
                .transitions(|t| {
                    t.border_color(millis(200).with_easing(ease))
                        .text_color(millis(200).with_easing(ease))
                })
                .hover(|s| s.text_color(hex(theme::MUTED)))
                .map(crate::components::focus::keyboard_button)
                .on_click(cx.listener(move |page, _, _, cx| page.go_to_section(key, cx)))
                .child(self.tr(label))
        });
        let links: Vec<_> = links.collect();
        // a single link says nothing
        let links = (links.len() > 1 && columns.inset + columns.main > 640.0).then_some(links);
        let bar = div()
            .id("page-bar")
            .absolute()
            .left_0()
            .right_0()
            .top(px(-BAR_HEIGHT * (1.0 - t)))
            .h(px(BAR_HEIGHT))
            .pl(px(columns.inset))
            // the page's scrollbar is beside the columns, under the bar
            .pr(px(columns.inset + SCROLLBAR))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .bg(hex(theme::BACKGROUND))
            .border_b_1()
            .border_color(theme::border())
            // what is under the bar doesn't take its clicks
            .occlude()
            .child(
                div()
                    .h_full()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(hex(theme::MUTED))
                            .child(self.title.clone()),
                    )
                    .children(links.map(|links| div().h_full().flex().flex_none().children(links))),
            )
            .child(div().flex_none().child(self.render_actions(cx)));
        Some(bar.into_any_element())
    }

    /// The last section whose top is above the window's upper third.
    /// At the page's end it is the last one, however short.
    fn current_section(
        &self,
        sections: &[(&'static str, &'static str)],
        offset: f32,
        last_offset: f32,
    ) -> &'static str {
        if let Some((key, _)) = self.section_picked {
            return key;
        }
        let Some(view) = self.viewport.get() else {
            return "top";
        };
        let max = self.max_scroll();
        if max > 0.0 && offset >= max - 2.0 {
            return sections.last().map_or("top", |(key, _)| *key);
        }
        // the bounds are the last frame's: bring them to this one's offset
        let line = view.top() + view.size.height * 0.35 + px(offset - last_offset);
        sections
            .iter()
            .rev()
            .find(|(key, _)| self.lazy.bounds(key).is_some_and(|b| b.top() < line))
            .map_or("top", |(key, _)| *key)
    }

    fn go_to_section(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let now = Instant::now();
        let target = match (self.lazy.bounds(key), self.viewport.get()) {
            (Some(part), Some(view)) if key != "top" => {
                self.bar_offset + f32::from(part.top() - view.top()) - BAR_HEIGHT - 16.0
            }
            _ => 0.0,
        };
        let target = self.scroll_to(target, now, cx);
        self.section_picked = Some((key, target));
    }

    // ---- a game without pictures ---------------------------------------------

    /// In the gallery's place: what to do about it.
    fn render_no_pictures(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // the store answered: it has none, and the text follows
        if self.details.is_some() {
            return None;
        }
        let store = self.route.shop != "custom";
        let playable = self
            .entry
            .as_ref()
            .is_some_and(|e| e.members[e.operational].is_playable());
        let (title, text) = if store {
            (
                "game_page.details_failed",
                if playable {
                    "game_page.details_failed_hint"
                } else {
                    "game_page.details_failed_check"
                },
            )
        } else {
            ("game_page.own_game", "game_page.own_game_hint")
        };
        let border = theme::border();
        let slot = crate::custom_theme::slot::HERO_PANEL_ACTION;
        let button = if store {
            Some(
                outline_button_in(
                    slot,
                    "details-retry",
                    Some("sync"),
                    Some(self.tr("game_page.try_again")),
                    border,
                    true,
                )
                .on_click(cx.listener(|page, _, _, cx| page.retry_details(cx))),
            )
        } else {
            self.entry.is_some().then(|| {
                outline_button_in(
                    slot,
                    "own-pictures",
                    Some("image"),
                    Some(self.tr("game_page.change_pictures")),
                    border,
                    true,
                )
                .on_click(
                    cx.listener(|page, _, window, cx| page.open_options("assets", window, cx)),
                )
            })
        };
        Some(
            div()
                .w_full()
                .px(px(32.))
                .py(px(44.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .rounded(px(14.))
                .border_1()
                .border_color(border)
                .bg(hex(theme::DARK_BACKGROUND))
                .child(
                    svg()
                        .path(icon(if store {
                            "cloud-slash-fill"
                        } else {
                            "image-48"
                        }))
                        .size(px(40.))
                        .text_color(crate::palette::accent()),
                )
                .child(
                    div()
                        .pt(px(6.))
                        .text_size(px(18.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(hex(theme::MUTED))
                        .child(self.tr(title)),
                )
                .child(
                    div()
                        .max_w(px(460.))
                        .text_center()
                        .line_height(px(21.))
                        .text_color(hex(theme::SUBTLE))
                        .child(self.tr(text)),
                )
                .children(button.map(|button| div().pt(px(10.)).child(button)))
                .into_any_element(),
        )
    }
}

type Part = fn(&mut GamePage, Instant, &mut Context<GamePage>) -> Option<AnyElement>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fill_the_page() {
        for page in [320.0, 640.0, 883.0, 884.0, 1141.0, 1700.0, 3400.0] {
            let c = columns(page);
            let used = if c.stacked {
                c.main
            } else {
                c.main + GAP + c.side
            };
            assert!((2.0 * c.inset + used - page).abs() < 0.01, "{page}");
            assert!(c.stacked || c.main > c.side, "{page}");
        }
        assert!(columns(883.0).stacked);
        assert!(!columns(884.0).stacked);
        assert_eq!(columns(3400.0).main + GAP + columns(3400.0).side, MAX_WIDTH);
    }
}
