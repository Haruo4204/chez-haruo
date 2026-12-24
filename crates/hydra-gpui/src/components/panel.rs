//! What Settings, a game's options and Storage are built of: a strip of
//! tabs, and panels of rows with the words on the left and the control on
//! the right.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, MotionDurationExt,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, millis,
    px,
};

use super::key::CORNER;
use crate::palette;
use crate::theme::{self, ease, hex};

const TAB_BAR: f32 = 4.0;
const ROW_X: f32 = 20.0;
const ROW_Y: f32 = 14.0;

pub type OnTab = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

/// The tabs over a thick line, the open one's part of it lit.
pub fn tabs(
    prefix: &str,
    items: impl IntoIterator<Item = (&'static str, SharedString)>,
    active: &str,
    on_tab: OnTab,
) -> Div {
    let tabs: Vec<AnyElement> = items
        .into_iter()
        .map(|(id, label)| {
            let open = id == active;
            let on_tab = on_tab.clone();
            super::focus::keyboard_button(div().id(SharedString::from(format!("{prefix}-{id}"))))
                .h(px(48.))
                .px(px(16.))
                .flex()
                .items_center()
                .border_b(px(TAB_BAR))
                .border_color(if open {
                    palette::accent()
                } else {
                    hex(theme::DARK_BACKGROUND)
                })
                .transitions(|t| t.border_color(millis(150).with_easing(ease)))
                .font_family(theme::PIXEL)
                .font_features(theme::pixel_features())
                .text_size(px(22.))
                .whitespace_nowrap()
                .text_color(hex(if open { theme::MUTED } else { theme::SUBTLE }))
                .when(!open, |d| d.hover(|s| s.text_color(hex(theme::MUTED))))
                .cursor_pointer()
                .on_click(move |_, window, cx| on_tab(id, window, cx))
                .child(label)
                .into_any_element()
        })
        .collect();
    div().flex().flex_none().children(tabs).child(
        // the line goes on to the edge
        div()
            .flex_1()
            .border_b(px(TAB_BAR))
            .border_color(hex(theme::DARK_BACKGROUND)),
    )
}

/// The same choices one under another, the open one marked by a block.
pub fn side_tabs(
    prefix: &str,
    items: impl IntoIterator<Item = (&'static str, &'static str, SharedString)>,
    active: &str,
    on_tab: OnTab,
) -> Div {
    let tabs: Vec<AnyElement> = items
        .into_iter()
        .map(|(id, glyph, label)| {
            let open = id == active;
            let on_tab = on_tab.clone();
            super::focus::keyboard_button(div().id(SharedString::from(format!("{prefix}-{id}"))))
                .h(px(46.))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(12.))
                .border_l(px(2. * TAB_BAR))
                .border_color(if open {
                    palette::accent()
                } else {
                    hex(theme::DARK_BACKGROUND)
                })
                .when(open, |d| d.bg(hex(theme::DARK_BACKGROUND)))
                .transitions(|t| t.border_color(millis(150).with_easing(ease)))
                .font_family(theme::PIXEL)
                .font_features(theme::pixel_features())
                .text_size(px(22.))
                .whitespace_nowrap()
                .text_color(hex(if open { theme::MUTED } else { theme::SUBTLE }))
                .when(!open, |d| d.hover(|s| s.text_color(hex(theme::MUTED))))
                .cursor_pointer()
                .on_click(move |_, window, cx| on_tab(id, window, cx))
                .child(
                    gpui::svg()
                        .path(crate::assets::icon(glyph))
                        .size(px(16.))
                        .flex_none()
                        .text_color(if open {
                            palette::accent()
                        } else {
                            hex(theme::SUBTLE)
                        }),
                )
                .child(label)
                .into_any_element()
        })
        .collect();
    div().flex().flex_col().flex_none().children(tabs)
}

/// The surface the rows lie on; fill it with [`line`]s.
pub fn panel() -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(CORNER))
        .bg(hex(theme::DARK_BACKGROUND))
}

/// One line of a panel, parted from the one above it.
pub fn line(first: bool, child: impl IntoElement) -> Div {
    div()
        .px(px(ROW_X))
        .py(px(ROW_Y))
        .when(!first, |d| {
            d.border_t_2().border_color(hex(theme::BACKGROUND))
        })
        .child(child)
}

/// A panel of `rows`.
pub fn rows(rows: Vec<AnyElement>) -> Div {
    panel().children(
        rows.into_iter()
            .enumerate()
            .map(|(i, row)| line(i == 0, row)),
    )
}

/// What a row is, and under it what it does.
pub fn words(label: impl Into<SharedString>, hint: Option<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_color(hex(theme::MUTED)).child(label.into()))
        .children(hint.map(|hint| {
            div()
                .text_size(px(theme::SMALL_SIZE))
                .line_height(px(19.))
                .text_color(hex(theme::SUBTLE))
                .child(hint)
        }))
}

pub fn row(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(20.))
        .child(words(label, hint))
        .child(div().flex_none().child(control))
}

/// The on/off block: a square knob in a square slot.
fn knob(on: bool) -> Stateful<Div> {
    const W: f32 = 48.0;
    const H: f32 = 26.0;
    const KNOB: f32 = 18.0;
    const INSET: f32 = 4.0;
    div()
        .id("knob")
        .w(px(W))
        .h(px(H))
        .flex_none()
        .flex()
        .items_center()
        .px(px(INSET))
        .bg(if on {
            palette::accent()
        } else {
            gpui::rgb(palette::active().key)
        })
        .transitions(|t| t.bg(millis(150).with_easing(ease)))
        .child(
            div()
                .id("way")
                .flex_none()
                .w(px(if on { W - KNOB - 2. * INSET } else { 0. }))
                .transitions(|t| t.w(millis(150).with_easing(ease))),
        )
        .child(div().size(px(KNOB)).flex_none().bg(if on {
            palette::on_accent()
        } else {
            hex(theme::SUBTLE)
        }))
}

/// A row that turns something on or off, anywhere it is clicked. The caller
/// adds `on_click`. Space turns it, Enter doesn't, as for a checkbox.
pub fn switch_row(
    id: impl Into<ElementId>,
    on: bool,
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(20.))
        .map(|d| {
            if disabled {
                d.opacity(theme::DISABLED_OPACITY)
                    .cursor(gpui::CursorStyle::OperationNotAllowed)
            } else {
                super::focus::reveals(d.cursor_pointer().tab_index(0))
                    .focus_visible(super::focus::focus_ring)
                    .capture_key_down(|ev, window, _| {
                        if ev.keystroke.key == "enter" {
                            window.prevent_default();
                        }
                    })
            }
        })
        .child(words(label, hint))
        .child(knob(on))
}
