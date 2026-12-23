//! Small pieces the game page repeats: Hydra's outline button, the skeleton
//! shimmer, round overlay buttons.

use std::time::Instant;

use gpui::{
    Bounds, Div, ElementId, InteractiveElement, IntoElement, MotionDurationExt, ParentElement,
    Pixels, SharedString, Stateful, Styled, canvas, div, millis, prelude::*, px, svg,
};

use crate::assets::icon;
use crate::components::key;
use crate::theme::{self, ease, hex, white};

/// Hydra's outline button with a `border` color (the hero's is the muted
/// color): 40px, radius 8, 1px border, hover white .1 over 200ms. An icon
/// alone keeps the 16px sides (Favorite and Pin are 50px wide).
pub fn outline_button(
    id: impl Into<ElementId>,
    glyph: Option<&'static str>,
    label: Option<SharedString>,
    border: gpui::Rgba,
) -> Stateful<Div> {
    outline_button_with(id, glyph, label, border, true)
}

/// `outline_button` that can be disabled (no hover, the not-allowed
/// cursor). GPUI allows one hover style per element, so a
/// disabled button must not get the enabled one first.
pub fn outline_button_with(
    id: impl Into<ElementId>,
    glyph: Option<&'static str>,
    label: Option<SharedString>,
    border: gpui::Rgba,
    enabled: bool,
) -> Stateful<Div> {
    outline_button_in(
        crate::custom_theme::slot::BUTTON_OUTLINE,
        id,
        glyph,
        label,
        border,
        enabled,
    )
}

/// `outline_button_with` as the custom theme's `slot` (the hero panel's
/// actions are `.hero-panel-actions__action`).
pub fn outline_button_in(
    slot: &'static str,
    id: impl Into<ElementId>,
    glyph: Option<&'static str>,
    label: Option<SharedString>,
    _border: gpui::Rgba,
    enabled: bool,
) -> Stateful<Div> {
    use crate::custom_theme::apply;
    // the page's main action (Play, Install) is filled with the accent
    let main = enabled && slot == crate::custom_theme::slot::HERO_PANEL_ACTION_FIRST;
    let color = apply::text_color(slot).unwrap_or_else(|| {
        if main {
            crate::palette::on_accent()
        } else {
            hex(theme::MUTED)
        }
    });
    let glyph_color = apply::icon_color(slot).unwrap_or(color);
    let (fill, fill_hover) = if main {
        (key::main(), key::over(key::main()))
    } else {
        (key::plain(), key::over(key::plain()))
    };
    div()
        .id(id)
        .h(px(44.))
        .px(px(if label.is_some() { 20. } else { 14. }))
        .rounded(px(key::CORNER))
        .border_b(px(4.))
        .border_color(key::side(fill))
        .bg(fill)
        .map(|d| apply::text(apply::surface(d, slot, key::CORNER), slot))
        .map(|d| apply::boxed(d, slot, apply::BoxProps::INNER_HEIGHT))
        .transitions(|t| {
            crate::custom_theme::apply::eased(t.bg(millis(200).with_easing(ease)), slot)
        })
        .when(enabled, |d| {
            d.hover(move |s| apply::hover(s.bg(fill_hover), slot))
                .active(move |s| apply::active(s, slot))
                .cursor_pointer()
                .map(crate::components::focus::keyboard_button)
        })
        .when(!enabled, |d| {
            d.cursor(gpui::CursorStyle::OperationNotAllowed)
        })
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .when_some(glyph, |d, g| {
            d.child(
                svg()
                    .path(icon(g))
                    .size(px(16.))
                    .flex_none()
                    .text_color(glyph_color),
            )
        })
        .when_some(label, |d, l| {
            d.child(
                div()
                    .font_family(theme::PIXEL)
                    .font_features(theme::pixel_features())
                    .text_size(px(22.))
                    .text_color(color)
                    .whitespace_nowrap()
                    .child(l),
            )
        })
}

/// The game page's skeleton colors (#1c1c1c, #2a2a2a).
pub fn paint_skeleton(
    window: &mut gpui::Window,
    bounds: Bounds<Pixels>,
    radius: f32,
    started: Instant,
) {
    crate::components::skeleton::paint(window, bounds, radius, started, hex(0x2a2a2a));
}

pub fn skeleton(w: Option<f32>, h: f32, radius: f32, started: Instant) -> impl IntoElement {
    div()
        .h(px(h))
        .map(|d| match w {
            Some(w) => d.w(px(w)).flex_none(),
            None => d.w_full(),
        })
        .rounded(px(radius))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| paint_skeleton(window, bounds, radius, started),
            )
            .size_full(),
        )
}

/// A round button: a circle with rest/hover fills (150ms).
pub fn round_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    size_px: f32,
    icon_px: f32,
    alpha: f32,
) -> Stateful<Div> {
    round_button_in(None, id, glyph, size_px, icon_px, alpha)
}

/// `round_button` with a theme slot: its style, hover and timing over the
/// native ones, and its text color on the glyph.
pub fn round_button_in(
    slot: Option<&'static str>,
    id: impl Into<ElementId>,
    glyph: &'static str,
    size_px: f32,
    icon_px: f32,
    alpha: f32,
) -> Stateful<Div> {
    use crate::custom_theme::apply;
    let glyph_color = slot
        .and_then(apply::text_color)
        .map(|c| theme::with_alpha(c, alpha))
        .unwrap_or(white(alpha));
    div()
        .id(id)
        .size(px(size_px))
        .rounded(px(size_px / 2.0))
        .bg(theme::black(0.4 * alpha))
        .when_some(slot, |d, slot| apply::surface(d, slot, size_px / 2.0))
        .transitions(move |t| {
            let t = t.bg(millis(150).with_easing(ease));
            match slot {
                Some(slot) => apply::eased(t, slot),
                None => t,
            }
        })
        .hover(move |s| {
            let s = s.bg(theme::black(0.6 * alpha));
            match slot {
                Some(slot) => apply::hover(s, slot),
                None => s,
            }
        })
        .cursor_pointer()
        // a button's click is not also the slide's click (play/pause, lightbox)
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path(icon(glyph))
                .size(px(icon_px))
                .text_color(glyph_color),
        )
}
