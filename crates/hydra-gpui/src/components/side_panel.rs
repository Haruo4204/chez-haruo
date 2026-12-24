//! The panel on a page's right with its search and filters. The games stay on
//! the left and scroll without it. In a narrow window it would squeeze them:
//! there a button opens it over them instead.

use std::time::Instant;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, WeakFocusHandle, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_elements::editable_text::EditableTextState;

use crate::app::{tr, tr_with};
use crate::components::text_field::{FieldTheme, text_field};
use crate::components::{Button, ButtonTheme, ScrollArea, button, focus, scroll_area, tooltip};
use crate::theme::{self, black, hex};

gpui::actions!(
    side_panel,
    [
        /// Escape in the panel's search: the text goes.
        ClearSearch,
    ]
);

/// The search's Escape, over the field's own (which only lets go of it).
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    let context = Some("PanelSearch > EditableText");
    vec![gpui::KeyBinding::new("escape", ClearSearch, context)]
}

const WIDTH: f32 = 320.0;
const PADDING: f32 = 20.0;
/// What the panel's parts have, beside the scrollbar's gutter.
pub const INNER: f32 = WIDTH - 2.0 * PADDING - scroll_area::GUTTER;
/// A page this wide has the panel beside its games.
const BESIDE: f32 = 1080.0;

/// What the panel takes from a page `page` wide: nothing when it opens over
/// the games.
pub fn room(page: f32) -> f32 {
    if page >= BESIDE { WIDTH } else { 0.0 }
}

#[derive(Default)]
pub struct SidePanel {
    open: bool,
    scroll: ScrollArea,
    /// Had the keys before the panel opened over the page.
    before: Option<WeakFocusHandle>,
}

impl SidePanel {
    /// It lies over the games of a page `page` wide.
    pub fn is_over(&self, page: f32) -> bool {
        self.open && room(page) == 0.0
    }

    /// Opens it over the page, with the keys in `field`.
    pub fn open(&mut self, field: &FocusHandle, window: &mut Window, cx: &mut App) {
        self.open = true;
        self.before = window.focused(cx).map(|focus| focus.downgrade());
        window.focus(field, cx);
    }

    /// Closes it; the keys go back to where they were.
    pub fn close(&mut self, window: &mut Window, cx: &mut App) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        match self.before.take().and_then(|focus| focus.upgrade()) {
            Some(focus) => window.focus(&focus, cx),
            None => window.blur(cx),
        }
    }

    /// The page is left.
    pub fn leave(&mut self) {
        self.open = false;
        self.before = None;
    }

    /// The panel of a page `page` wide, or nothing while it is closed.
    /// `moved`: it scrolled (an open list would stay behind).
    #[allow(clippy::too_many_arguments)]
    pub fn render<V: 'static>(
        &mut self,
        id: &'static str,
        page: f32,
        content: impl IntoElement,
        window: &mut Window,
        cx: &mut Context<V>,
        get: fn(&mut V) -> &mut SidePanel,
        moved: fn(&mut V),
    ) -> Option<AnyElement> {
        let beside = room(page) > 0.0;
        if beside {
            self.leave();
        } else if !self.open {
            return None;
        }
        let content = div()
            .w_full()
            .px(px(PADDING))
            .py(px(24.))
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(content);
        let body = self.scroll.render(Instant::now(), window, content);
        let panel = div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(WIDTH.min(page)))
            .bg(hex(theme::DARK_BACKGROUND))
            .text_size(px(theme::BODY_SIZE))
            .text_color(hex(theme::MUTED))
            .on_scroll_wheel(cx.listener(move |view: &mut V, ev, _, cx| {
                cx.stop_propagation();
                if get(view).scroll.wheel(ev) {
                    moved(view);
                    cx.notify();
                }
            }))
            .child(body);
        if beside {
            return Some(panel.into_any_element());
        }
        let shade = div()
            .id("side-panel-shade")
            .absolute()
            .inset_0()
            .occlude()
            .bg(black(0.6))
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_key_down(
                cx.listener(move |view: &mut V, ev: &gpui::KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        get(view).close(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |_, _, window, cx| {
                // after this press: what is under the shade gets none of it
                cx.defer_in(window, move |view, window, cx| {
                    get(view).close(window, cx);
                    cx.notify();
                });
            }))
            // a press on the panel is none on the shade
            .child(panel.on_any_mouse_down(|_, _, cx| cx.stop_propagation()));
        Some(focus::trap("side-panel", shade).into_any_element())
    }
}

/// The button that opens the panel in a narrow window, with how many filters
/// are on.
pub fn opener(id: &'static str, filters: usize) -> Button {
    let label = if filters == 0 {
        tr("side_panel.open")
    } else {
        tr_with(
            "side_panel.open_with",
            &[("count", filters.to_string().into())],
        )
    };
    button(id, ButtonTheme::Outline)
        .glyph("filter", 14.)
        .label(label)
}

/// A named part of the panel.
pub fn section(label: SharedString, child: impl IntoElement) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(theme::HINT_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hex(theme::BODY))
                .child(label),
        )
        .child(child)
}

/// The search and, with a text in it, the button that empties it.
pub fn search<V: 'static>(
    id: &'static str,
    field: &Entity<EditableTextState>,
    hint: SharedString,
    cx: &mut Context<V>,
    get: fn(&mut V) -> &mut SidePanel,
    clear: fn(&mut V, &mut Context<V>),
) -> AnyElement {
    let empty = field.read(cx).as_str().is_empty();
    div()
        .w_full()
        .flex()
        .items_center()
        .h(px(44.))
        .gap(px(8.))
        .key_context("PanelSearch")
        .on_action(
            cx.listener(move |view: &mut V, _: &ClearSearch, window, cx| {
                if !empty {
                    clear(view, cx);
                } else if get(view).open {
                    get(view).close(window, cx);
                } else {
                    window.blur(cx);
                }
                cx.notify();
            }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(text_field(id, field, hint, FieldTheme::Dark)),
        )
        .when(!empty, |d| {
            d.child(tooltip::attach(
                button("panel-search-clear", ButtonTheme::Outline)
                    .flex_none()
                    .glyph("x", 12.)
                    .on_click(cx.listener(move |view: &mut V, _, _, cx| clear(view, cx)))
                    .relative(),
                "panel-search-clear",
                tr("side_panel.clear_search"),
                tooltip::Place::Bottom,
            ))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_page_keeps_its_width() {
        assert_eq!(room(951.0), 0.0);
        assert_eq!(room(1271.0), WIDTH);
        let mut panel = SidePanel::default();
        assert!(!panel.is_over(951.0));
        panel.open = true;
        assert!(panel.is_over(951.0));
        assert!(!panel.is_over(1271.0));
    }
}
