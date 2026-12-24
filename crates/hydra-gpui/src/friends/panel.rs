//! The friends beside any page: opened from the top bar, gone with Escape,
//! its Close, or a press outside.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Global, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Render, ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::*, px,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_core::friends::State;

use super::{Face, add, face, list, me::Me, pixel, quiet};
use crate::app::{tr, tr_with};
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, ScrollArea, button, focus, key};
use crate::services::friends::{self as service, Phase};
use crate::shell::TITLE_BAR_HEIGHT;
use crate::theme::{self, black, hex};

const WIDTH: f32 = 400.0;
const GROUND: u32 = 0x1b1b1d;

pub struct Panel {
    open: bool,
    search: Entity<EditableTextState>,
    me: Entity<Me>,
    scroll: ScrollArea,
    focus: FocusHandle,
    opener: focus::Opener,
    _subs: Vec<Subscription>,
}

struct PanelGlobal(Entity<Panel>);

impl Global for PanelGlobal {}

pub fn install(cx: &mut App) {
    if service::entity(cx).is_none() {
        return;
    }
    let entity = cx.new(|cx| {
        let search = text_state(cx);
        let mut subs = vec![
            cx.subscribe(&search, |panel: &mut Panel, _, _: &TextChanged, cx| {
                panel.scroll.reset();
                cx.notify();
            }),
        ];
        subs.extend(service::entity(cx).map(|friends| {
            cx.observe(&friends, |panel: &mut Panel, _, cx| {
                if panel.open {
                    cx.notify();
                }
            })
        }));
        Panel {
            open: false,
            search,
            me: cx.new(|cx| Me::new(GROUND, cx)),
            scroll: ScrollArea::new(),
            focus: cx.focus_handle(),
            opener: Default::default(),
            _subs: subs,
        }
    });
    cx.set_global(PanelGlobal(entity));
}

pub fn entity(cx: &App) -> Option<Entity<Panel>> {
    cx.try_global::<PanelGlobal>().map(|g| g.0.clone())
}

pub fn toggle(cx: &mut App) {
    if let Some(panel) = entity(cx) {
        panel.update(cx, |panel, cx| {
            if panel.open {
                panel.close(cx);
                return;
            }
            panel.open = true;
            panel.scroll.reset();
            panel.search.update(cx, |field, cx| field.emplace("", cx));
            panel.me.update(cx, |me, _| me.fold());
            if let Some(friends) = service::entity(cx)
                && friends.read(cx).phase == Phase::Ready
            {
                friends.update(cx, |friends, cx| friends.read(cx));
            }
            cx.notify();
        });
    }
}

/// Another page is shown.
pub fn close(cx: &mut App) {
    if let Some(panel) = entity(cx) {
        panel.update(cx, |panel, cx| panel.close(cx));
    }
}

fn go(path: String, cx: &mut App) {
    close(cx);
    crate::shell::navigate(path, cx);
}

impl Panel {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.notify();
        }
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(service) = service::entity(cx) else {
            return Vec::new();
        };
        let friends = service.read(cx);
        let search = self.search.read(cx).as_str().to_string();
        let inside = match friends.phase {
            Phase::SignedOut => {
                return vec![
                    div()
                        .px(px(24.))
                        .child(super::notice(
                            tr("friends.up_title"),
                            tr("friends.up_hint"),
                            button("panel-sign-in", ButtonTheme::Primary)
                                .label(tr("friends.start"))
                                .on_click(|_, _, cx| go("/friends".into(), cx)),
                        ))
                        .into_any_element(),
                ];
            }
            Phase::Loading => vec![quiet(tr("friends.loading")).into_any_element()],
            Phase::Failed => vec![
                super::notice(
                    tr("friends.failed"),
                    tr("friends.failed_hint"),
                    button("panel-retry", ButtonTheme::Outline)
                        .label(tr("friends.try_again"))
                        .on_click(|_, _, cx| {
                            if let Some(friends) = service::entity(cx) {
                                friends.update(cx, |friends, cx| friends.retry(cx));
                            }
                        }),
                )
                .into_any_element(),
            ],
            Phase::Ready if friends.list.friends.is_empty() => vec![
                super::notice(tr("friends.nobody"), tr("friends.nobody_hint"), div())
                    .into_any_element(),
            ],
            Phase::Ready => {
                let rows = list::list(
                    &friends.list.friends,
                    &search,
                    None,
                    hex(GROUND),
                    Rc::new(|id, _, cx| go(format!("/friends?who={id}"), cx)),
                    cx,
                );
                if rows.is_empty() {
                    let name = search.trim().to_string().into();
                    vec![quiet(tr_with("friends.no_match", &[("name", name)])).into_any_element()]
                } else {
                    rows
                }
            }
        };
        let old = friends.phase == Phase::Ready && !friends.connected;
        let some = !friends.list.friends.is_empty();
        let waiting = add::waiting(friends.list.incoming.len());
        let content = div()
            .px(px(24.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .when(old, |d| d.child(quiet(tr("friends.old_list"))))
            .children(waiting.map(|says| {
                button("panel-requests", ButtonTheme::Primary)
                    .label(says)
                    .on_click(|_, _, cx| go("/friends?add=1".into(), cx))
            }))
            .children(inside);
        let scrolled = self.scroll.render(Instant::now(), window, content);
        vec![
            div()
                .flex_none()
                .px(px(24.))
                .pb(px(20.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.me.clone())
                .when(some, |d| {
                    d.child(text_field(
                        "panel-find",
                        &self.search,
                        tr("friends.find"),
                        FieldTheme::Dark,
                    ))
                })
                .into_any_element(),
            div().flex_1().min_h_0().child(scrolled).into_any_element(),
            div()
                .flex_none()
                .p(px(24.))
                .flex()
                .gap(px(12.))
                .child(
                    button("panel-all", ButtonTheme::Outline)
                        .label(tr("friends.see_all"))
                        .on_click(|_, _, cx| go("/friends".into(), cx)),
                )
                .child(
                    button("panel-add", ButtonTheme::Outline)
                        .label(tr("friends.add_friend"))
                        .on_click(|_, _, cx| go("/friends?add=1".into(), cx)),
                )
                .into_any_element(),
        ]
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            let own = self.focus.clone();
            self.opener.give_back(&[&own], window, cx);
            return div().into_any_element();
        }
        // what it opened (the picture's window) keeps the keys
        let covered = crate::components::modal::is_open(cx)
            || crate::components::image_crop::entity(cx)
                .is_some_and(|crop| crop.read(cx).is_open());
        if !covered && !self.focus.contains_focused(window, cx) {
            self.opener.take(&self.focus, window, cx);
            window.focus(&self.focus, cx);
        }
        let body = self.body(window, cx);
        let side = crate::overlay::block_presses(div())
            .id("friends-panel")
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(WIDTH))
            .max_w_full()
            .bg(hex(GROUND))
            .border_l_2()
            .border_color(hex(theme::DARK_BACKGROUND))
            .flex()
            .flex_col()
            .text_size(px(theme::BODY_SIZE))
            .text_color(hex(theme::BODY))
            .on_scroll_wheel(cx.listener(|panel, ev: &ScrollWheelEvent, _, cx| {
                if panel.scroll.wheel(ev) {
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_none()
                    .p(px(24.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(pixel(33.).child(tr("friends.title")))
                    .child(
                        button("panel-close", ButtonTheme::Outline)
                            .small(true)
                            .label(tr("friends.close"))
                            .on_click(cx.listener(|panel, _, _, cx| panel.close(cx))),
                    ),
            )
            .children(body);
        let layer = crate::overlay::block_presses(div())
            .id("friends-backdrop")
            .absolute()
            .top(px(TITLE_BAR_HEIGHT))
            .left_0()
            .right_0()
            .bottom_0()
            .bg(black(0.6))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|panel, _, _, cx| {
                    panel.close(cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|panel, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    panel.close(cx);
                    cx.stop_propagation();
                }
            }))
            .child(side);
        focus::trap("friends-panel-keys", layer).into_any_element()
    }
}

// ---- the button in the top bar

/// What the button and the menu's "Friends" take of the bar.
pub const ROOM: f32 = 225.0;

/// How many are here, and the first of their pictures. `compact`: the number
/// alone.
pub fn opener(compact: bool, cx: &App) -> Option<AnyElement> {
    let service = service::entity(cx)?;
    let friends = service.read(cx);
    let here: Vec<_> = friends
        .list
        .friends
        .iter()
        .filter(|friend| friend.presence.state != State::Offline)
        .collect();
    let waits = friends.list.incoming.len();
    let says: SharedString = match add::waiting(waits) {
        Some(waiting) => waiting,
        None if friends.phase == Phase::Ready => {
            tr_with("friends.here", &[("count", (here.len() as i64).into())])
        }
        None => tr("friends.title"),
    };
    let ground = key::plain();
    let ink = hex(theme::MUTED);
    let face_of = |friend: &&hydra_core::friends::Friend| {
        let who = Face {
            id: &friend.id,
            name: &friend.name,
            picture: &friend.picture,
            state: None,
        };
        face(who, 26., ground, cx)
    };
    let shown = if compact { 0 } else { 2 };
    let button = div()
        .id("friends-open")
        .occlude()
        .relative()
        .h(px(46.))
        .px(px(12.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .cursor_pointer();
    let button = key::key(button, ground)
        .map(focus::keyboard_button)
        .on_click(|_, _, cx| {
            crate::components::tooltip::hide("friends-open", cx);
            toggle(cx);
        })
        .children(here.iter().take(shown).map(face_of))
        .when(here.is_empty() || compact, |d| {
            d.child(
                gpui::svg()
                    .path(crate::assets::icon("people"))
                    .size(px(18.))
                    .flex_none()
                    .text_color(ink),
            )
        })
        .when(friends.phase == Phase::Ready, |d| {
            d.child(pixel(22.).child(here.len().to_string()))
        })
        .when(waits > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .size(px(10.))
                    .bg(hex(super::PLAYING)),
            )
        });
    Some(
        crate::components::tooltip::attach(
            button,
            "friends-open",
            says,
            crate::components::tooltip::Place::Bottom,
        )
        .into_any_element(),
    )
}
