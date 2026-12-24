//! The player themself, over their friends: what they are to the others, and
//! changing it.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};
use hydra_core::friends::{Choice, State};

use super::{Face, face, pixel, quiet, state_color};
use crate::app::tr;
use crate::components::{ButtonTheme, button, focus, key, panel};
use crate::services::friends::{self as service, Phase};
use crate::theme::{self, hex, white};

const CHOICES: [(Choice, State, &str, Option<&str>); 4] = [
    (Choice::Online, State::Online, "is_online", None),
    (Choice::Idle, State::Away, "away", None),
    (Choice::Busy, State::Busy, "busy", None),
    (
        Choice::Offline,
        State::Offline,
        "is_offline",
        Some("offline_hint"),
    ),
];

pub struct Me {
    open: bool,
    ground: u32,
    _seen: Option<Subscription>,
}

impl Me {
    /// `ground`: the colour it lies on.
    pub fn new(ground: u32, cx: &mut Context<Self>) -> Self {
        let seen = service::entity(cx).map(|f| cx.observe(&f, |_, _, cx| cx.notify()));
        Me {
            open: false,
            ground,
            _seen: seen,
        }
    }

    pub fn fold(&mut self) {
        self.open = false;
    }

    fn choices(&self, chosen: Choice, hides: bool, cx: &mut Context<Self>) -> AnyElement {
        let rows = CHOICES.map(|(choice, state, name, hint)| {
            div()
                .id(SharedString::from(format!("status-{name}")))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(key::CORNER))
                .flex()
                .items_center()
                .gap(px(14.))
                .cursor_pointer()
                .when(choice == chosen, |d| d.bg(white(0.1)))
                .hover(|s| s.bg(white(0.07)))
                .map(focus::keyboard_button)
                .on_click(cx.listener(move |me, _, _, cx| {
                    me.open = false;
                    if let Some(friends) = service::entity(cx) {
                        friends.update(cx, |friends, cx| friends.set_status(choice, cx));
                    }
                }))
                .child(div().size(px(12.)).flex_none().bg(hex(state_color(state))))
                .child(panel::words(
                    tr(&format!("friends.{name}")),
                    hint.map(|hint| tr(&format!("friends.{hint}"))),
                ))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(rows)
            .child(
                div().px(px(10.)).py(px(10.)).child(
                    panel::switch_row(
                        "hide-activity",
                        hides,
                        tr("friends.hide_activity"),
                        Some(tr("friends.hide_activity_hint")),
                        false,
                    )
                    .on_click(move |_, _, cx| {
                        if let Some(friends) = service::entity(cx) {
                            friends.update(cx, |friends, cx| {
                                let mut shows = friends.list.me.shows;
                                shows.game = hides;
                                friends.set_shows(shows, cx);
                            });
                        }
                    }),
                ),
            )
            .child(
                div().px(px(10.)).flex().child(
                    button("me-picture", ButtonTheme::Outline)
                        .small(true)
                        .label(tr("friends.change_picture"))
                        .on_click(|_, _, cx| super::pictures::choose(cx)),
                ),
            )
            .into_any_element()
    }
}

impl Render for Me {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(friends) = service::entity(cx) else {
            return div().into_any_element();
        };
        let friends = friends.read(cx);
        if matches!(friends.phase, Phase::SignedOut) || friends.list.me.name.is_empty() {
            return div().into_any_element();
        }
        let me = friends.list.me.clone();
        let (_, state, name, _) = CHOICES
            .iter()
            .find(|(choice, ..)| *choice == me.status)
            .unwrap_or(&CHOICES[0]);
        let says = if me.shows.online || me.status == Choice::Offline {
            tr(&format!("friends.{name}"))
        } else {
            // the switch in Settings hides more than any status
            tr("friends.online_hidden")
        };
        let who = Face {
            id: &me.id,
            name: &me.name,
            picture: &me.picture,
            state: Some(*state),
        };
        let head = div()
            .id("friends-me")
            .p(px(10.))
            .rounded(px(key::CORNER))
            .flex()
            .items_center()
            .gap(px(14.))
            .cursor_pointer()
            .hover(|s| s.bg(white(0.07)))
            .map(focus::keyboard_button)
            .on_click(cx.listener(|me, _, _, cx| {
                me.open = !me.open;
                cx.notify();
            }))
            .child(face(who, 48., hex(self.ground), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(hex(theme::MUTED))
                            .child(me.name.clone()),
                    )
                    .child(quiet(says)),
            )
            .child(
                pixel(22.)
                    .text_color(hex(theme::SUBTLE))
                    .child(if self.open { "-" } else { "+" }),
            );
        let open = self.open;
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .mx(px(-10.))
            .child(head)
            .when(open, |d| {
                d.child(self.choices(me.status, !me.shows.game, cx))
            })
            .into_any_element()
    }
}
