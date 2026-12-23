//! Keyboard focus: Tab and Shift+Tab walk the tab stops; a button is one,
//! Enter / Space press it, and focus that came from the keyboard draws the
//! focus ring (`focus_ring`). A press focuses a button (blurring a text
//! field), without the ring: the ring shows after keyboard input only. A
//! few buttons and the menu triggers keep the focus where it was
//! (`keep_focus`, `menu_trigger`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    App, Bounds, Div, EntityId, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    MouseButton, ParentElement, Pixels, ScrollHandle, Stateful, StatefulInteractiveElement, Styled,
    WeakFocusHandle, Window, prelude::FluentBuilder,
};

use crate::theme::{self, hex};

gpui::actions!(hydra_focus, [FocusNext, FocusPrevious, RevealFocused]);

thread_local! {
    /// Where the element that just got the keyboard's focus is, in the window.
    static FOCUSED: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Room left between a revealed element and the edge of its scroller.
const REVEAL_MARGIN: f32 = 24.0;

/// The element says where it is when Tab reaches it, and the scroller around
/// it (`revealed_by`) brings it into view.
pub fn reveals<E: InteractiveElement + ParentElement>(el: E) -> E {
    let place = Rc::new(Cell::new(None));
    let seen = place.clone();
    el.on_action(move |_: &RevealFocused, _, cx| {
        // the innermost element is the focused one
        if FOCUSED.get().is_none() {
            FOCUSED.set(place.get());
        }
        cx.propagate();
    })
    .child(
        gpui::canvas(move |bounds, _, _| seen.set(Some(bounds)), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
    )
}

/// How far a scroller showing `view` moves to show the focused element whole;
/// `None` when it already does.
pub fn reveal_by(view: Bounds<Pixels>) -> Option<f32> {
    let item = FOCUSED.get()?;
    distance(
        (f32::from(view.top()), f32::from(view.bottom())),
        (f32::from(item.top()), f32::from(item.bottom())),
    )
}

/// `el` scrolls to what Tab reaches in it.
pub fn scrolls_to_focus<E: StatefulInteractiveElement>(el: E, handle: &ScrollHandle) -> E {
    let handle = handle.clone();
    el.track_scroll(&handle)
        .on_action(move |_: &RevealFocused, window, _| {
            if let Some(by) = reveal_by(handle.bounds()) {
                let mut offset = handle.offset();
                let most = f32::from(handle.max_offset().y).max(0.0);
                offset.y = gpui::px((f32::from(offset.y) - by).clamp(-most, 0.0));
                handle.set_offset(offset);
                window.refresh();
            }
        })
}

/// `el` stays in sight over a scroller: Tab in it doesn't move what is below.
pub fn pinned<E: InteractiveElement>(el: E) -> E {
    el.on_action(|_: &RevealFocused, _, _| {})
}

fn distance(view: (f32, f32), item: (f32, f32)) -> Option<f32> {
    let above = item.0 - REVEAL_MARGIN - view.0;
    let below = item.1 + REVEAL_MARGIN - view.1;
    match (above < 0.0, below > 0.0) {
        (true, false) => Some(above),
        // never past its own start, for one taller than the view
        (false, true) => Some(below.min(above)).filter(|by| *by > 0.0),
        _ => None,
    }
}

fn reveal(window: &mut Window, cx: &mut App) {
    FOCUSED.set(None);
    window.dispatch_action(Box::new(RevealFocused), cx);
}

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]
}

thread_local! {
    /// The dialogs on screen, the newest last (`trap`).
    static TRAPS: RefCell<Vec<WeakFocusHandle>> = const { RefCell::new(Vec::new()) };
}

/// Tab stays inside `dialog` while it is the top one. It fills the window.
pub fn trap(id: impl Into<gpui::ElementId>, dialog: impl IntoElement) -> impl IntoElement {
    Trap {
        id: id.into(),
        dialog: dialog.into_any_element(),
    }
}

#[derive(IntoElement)]
struct Trap {
    id: gpui::ElementId,
    dialog: gpui::AnyElement,
}

impl gpui::RenderOnce for Trap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window
            .use_keyed_state(self.id, cx, |_, cx| {
                let handle = cx.focus_handle();
                TRAPS.with(|traps| traps.borrow_mut().push(handle.downgrade()));
                handle
            })
            .read(cx)
            .clone();
        gpui::div()
            .absolute()
            .inset_0()
            .track_focus(&handle)
            // the page behind stays where it is
            .map(pinned)
            .child(self.dialog)
    }
}

/// The top dialog of `window`.
fn top_trap(window: &Window) -> Option<FocusHandle> {
    TRAPS.with(|traps| {
        let mut traps = traps.borrow_mut();
        traps.retain(|trap| trap.upgrade().is_some());
        traps
            .iter()
            .rev()
            .filter_map(WeakFocusHandle::upgrade)
            .find(|trap| window.is_focus_rendered(trap))
    })
}

/// More tab stops than a page has.
const MOST_STOPS: usize = 2000;

/// The next tab stop, or the one before; in the top dialog while one is open.
fn step(forward: bool, window: &mut Window, cx: &mut App) {
    let trap = top_trap(window);
    let before = window.focused(cx);
    for _ in 0..MOST_STOPS {
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        let inside = |trap: &FocusHandle| {
            window.focused(cx).as_ref() != Some(trap) && trap.contains_focused(window, cx)
        };
        if trap.as_ref().is_none_or(inside) {
            reveal(window, cx);
            return;
        }
    }
    // a dialog without a button
    if let Some(before) = before {
        window.focus(&before, cx);
    }
}

/// The window root's handlers: the bindings above, and a single-line field's
/// Tab, which it passes on to the surrounding view.
pub fn handle_tab<E: InteractiveElement>(el: E) -> E {
    el.on_action(|_: &FocusNext, window, cx| step(true, window, cx))
        .on_action(|_: &FocusPrevious, window, cx| step(false, window, cx))
        .on_action(
            |_: &gpui_elements::editable_text::actions::Tab, window, cx| step(true, window, cx),
        )
}

/// A button's keyboard side: a tab stop (Enter / Space click it, GPUI's own
/// keyboard click), the ring on keyboard focus; a press focuses it.
pub fn keyboard_button(el: Stateful<Div>) -> Stateful<Div> {
    reveals(el.tab_index(0).focus_visible(focus_ring))
}

/// A button without the ring: a tab stop that Enter / Space press.
pub fn keyboard_button_plain(el: Stateful<Div>) -> Stateful<Div> {
    reveals(el.tab_index(0))
}

/// A link: `keyboard_button`, but only Enter follows it; Space is left to
/// scroll the page.
pub fn keyboard_link(el: Stateful<Div>) -> Stateful<Div> {
    enter_only(keyboard_button(el))
}

/// `keyboard_link` without the ring.
pub fn keyboard_link_plain(el: Stateful<Div>) -> Stateful<Div> {
    enter_only(keyboard_button_plain(el))
}

/// GPUI's keyboard click takes Enter and Space; a Space press on the focused
/// element itself is kept from it (its key-down marks the default prevented,
/// which the click's key handlers check).
fn enter_only(el: Stateful<Div>) -> Stateful<Div> {
    el.capture_key_down(|ev, window, _| {
        if ev.keystroke.key == "space" {
            window.prevent_default();
        }
    })
}

/// A button that draws a solid `width`px outline in `color`, `offset`px out,
/// on keyboard focus in place of the ring.
pub fn keyboard_button_outline(
    el: Stateful<Div>,
    color: gpui::Rgba,
    width: f32,
    offset: f32,
) -> Stateful<Div> {
    let outline = gpui::Outline {
        color: theme::hsla(color),
        width: gpui::px(width),
        offset: gpui::px(offset),
    };
    reveals(el.tab_index(0).focus_visible(move |mut s| {
        s.outline = Some(outline);
        s
    }))
}

/// `keyboard_button_outline` in the muted color, 2px: the usual one.
pub fn keyboard_button_muted(el: Stateful<Div>, offset: f32) -> Stateful<Div> {
    keyboard_button_outline(el, hex(theme::MUTED), 2.0, offset)
}

/// A press doesn't move the focus (the title bar search's clear button
/// keeps the field focused).
pub fn keep_focus(el: Stateful<Div>) -> Stateful<Div> {
    el.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// A menu trigger (`keyboard_button` that a press doesn't focus): the press
/// that opens the menu leaves the focus to the menu's content, which gives
/// it back to the trigger when the menu closes.
pub fn menu_trigger(el: Stateful<Div>) -> Stateful<Div> {
    keep_focus(keyboard_button(el))
}

/// The focus ring's color.
pub const FOCUS_RING: u32 = 0xe59700;

/// The keyboard focus style: a ring in [`FOCUS_RING`] with a white outer
/// ring, painted over the element.
pub fn focus_ring(mut s: gpui::StyleRefinement) -> gpui::StyleRefinement {
    s.focus_ring = Some(theme::hsla(hex(FOCUS_RING)));
    s
}

thread_local! {
    /// The window layers that hold the focus while open (modals, the context
    /// menu) and what had it before each (`Opener`).
    static LAYERS: RefCell<Vec<(WeakFocusHandle, WeakFocusHandle)>> = const { RefCell::new(Vec::new()) };
}

/// What had the focus before a window layer took it. The layers take the
/// keys while open; `take` remembers the focus before (through a layer that
/// opened this one, to what that one remembered) and `give_back` returns it
/// when the layer has closed, if that element is still drawn, so the menu
/// item or button that opened the layer has it again, ring included.
#[derive(Default)]
pub struct Opener(Option<WeakFocusHandle>);

impl Opener {
    /// Call before `layer` focuses itself, each frame it is open.
    pub fn take(&mut self, layer: &FocusHandle, window: &Window, cx: &App) {
        if self.0.is_some() || layer.contains_focused(window, cx) {
            return;
        }
        let Some(focused) = window.focused(cx) else {
            return;
        };
        let opener = LAYERS.with(|layers| {
            let mut layers = layers.borrow_mut();
            layers.retain(|(l, _)| l.upgrade().is_some());
            let through = layers
                .iter()
                .find(|(l, _)| {
                    l.upgrade()
                        .is_some_and(|l| l == focused || l.contains_focused(window, cx))
                })
                .map(|(_, opener)| opener.clone());
            let opener = through.unwrap_or_else(|| focused.downgrade());
            layers.retain(|(l, _)| l.upgrade().as_ref() != Some(layer));
            layers.push((layer.downgrade(), opener.clone()));
            opener
        });
        self.0 = Some(opener);
    }

    /// Call once the layer has closed; `own` are the handles it focuses (its
    /// own, a field of its).
    pub fn give_back(&mut self, own: &[&FocusHandle], window: &mut Window, cx: &mut App) {
        let Some(opener) = self.0.take() else {
            return;
        };
        LAYERS.with(|layers| {
            layers
                .borrow_mut()
                .retain(|(l, _)| l.upgrade().is_some_and(|l| !own.contains(&&l)))
        });
        let Some(opener) = opener.upgrade() else {
            return;
        };
        // only while the layer still has the keys: something else may have
        // taken them on purpose since (a page, another layer)
        let held = window.focused(cx).is_none()
            || own.iter().any(|handle| handle.contains_focused(window, cx));
        if held && window.is_focus_rendered(&opener) {
            window.focus(&opener, cx);
        }
    }
}

thread_local! {
    /// The text fields' focus handles, made tab stops (the editable text
    /// element doesn't join the tab order itself; its field does).
    static FIELDS: RefCell<HashMap<EntityId, WeakFocusHandle>> = RefCell::new(HashMap::new());
}

pub fn register_field(state: EntityId, handle: FocusHandle) {
    let handle = handle.tab_stop(true);
    FIELDS.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|_, h| h.upgrade().is_some());
        f.insert(state, handle.downgrade());
    });
}

pub fn field_handle(state: EntityId) -> Option<FocusHandle> {
    FIELDS.with(|f| f.borrow().get(&state).and_then(|h| h.upgrade()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scroller_moves_only_as_far_as_needed() {
        let view = (100.0, 600.0);
        assert_eq!(distance(view, (300.0, 340.0)), None);
        assert_eq!(distance(view, (700.0, 740.0)), Some(164.0));
        assert_eq!(distance(view, (40.0, 80.0)), Some(-84.0));
        // taller than the view: its start stays in sight
        assert_eq!(distance(view, (200.0, 1200.0)), Some(76.0));
    }
}
