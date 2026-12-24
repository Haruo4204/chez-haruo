//! Settings, Friends: the account, what friends may see, who is blocked,
//! and erasing it all.

use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_elements::editable_text::EditableTextState;
use hydra_core::friends::{Me, Shows};

use super::{Face, add, face, pixel, quiet};
use crate::app::tr;
use crate::components::text_field::{FieldTheme, password_field, text_state};
use crate::components::{ButtonTheme, button, panel, toast};
use crate::services::friends::{self as service, Phase};
use crate::theme::{self, hex};

pub struct Account {
    password: Entity<EditableTextState>,
    visible: bool,
    erasing: bool,
    busy: bool,
    _seen: Option<Subscription>,
}

type Switch = (&'static str, fn(&mut Shows) -> &mut bool);

const SWITCHES: [Switch; 4] = [
    ("show_online", |shows| &mut shows.online),
    ("show_activity", |shows| &mut shows.game),
    ("show_hours", |shows| &mut shows.hours),
    ("show_shared", |shows| &mut shows.shared),
];

impl Account {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let seen = service::entity(cx).map(|friends| {
            friends.update(cx, |friends, cx| friends.read_blocked(cx));
            cx.observe(&friends, |_, _, cx| cx.notify())
        });
        Account {
            password: text_state(cx),
            visible: false,
            erasing: false,
            busy: false,
            _seen: seen,
        }
    }

    fn who(&self, me: &Me, cx: &mut Context<Self>) -> AnyElement {
        let own = me.picture.starts_with("photo:");
        let who = Face {
            id: &me.id,
            name: &me.name,
            picture: &me.picture,
            state: None,
        };
        let row = div()
            .flex()
            .items_center()
            .gap(px(20.))
            .child(face(who, 88., hex(theme::DARK_BACKGROUND), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(pixel(33.).truncate().child(me.name.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                button("account-picture", ButtonTheme::Outline)
                                    .small(true)
                                    .label(tr("friends.change_picture"))
                                    .on_click(|_, _, cx| super::pictures::choose(cx)),
                            )
                            .when(own, |d| {
                                d.child(
                                    button("account-no-picture", ButtonTheme::Outline)
                                        .small(true)
                                        .label(tr("friends.remove_picture"))
                                        .on_click(|_, _, cx| {
                                            if let Some(friends) = service::entity(cx) {
                                                friends.update(cx, |friends, cx| {
                                                    friends.change(
                                                        |server, session| {
                                                            server.drop_picture(session)
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }
                                        }),
                                )
                            })
                            .child(
                                button("account-sign-out", ButtonTheme::Outline)
                                    .small(true)
                                    .label(tr("friends.sign_out"))
                                    .on_click(|_, _, cx| {
                                        if let Some(friends) = service::entity(cx) {
                                            friends.update(cx, |friends, cx| friends.sign_out(cx));
                                        }
                                    }),
                            ),
                    ),
            );
        panel::rows(vec![
            row.into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(panel::words(
                    tr("friends.your_code"),
                    Some(tr("friends.your_code_hint")),
                ))
                .child(add::own_code(&me.code))
                .into_any_element(),
        ])
        .into_any_element()
    }

    fn switches(&self, shows: Shows) -> AnyElement {
        let rows = SWITCHES.map(|(name, part)| {
            let mut now = shows;
            let on = *part(&mut now);
            // hidden, nothing tells that they play
            let idle = name == "show_activity" && !shows.online;
            panel::switch_row(
                name,
                on && !idle,
                tr(&format!("friends.{name}")),
                Some(tr(&format!("friends.{name}_hint"))),
                idle,
            )
            .when(!idle, |d| {
                d.on_click(move |_, _, cx| {
                    if let Some(friends) = service::entity(cx) {
                        friends.update(cx, |friends, cx| {
                            let mut shows = friends.list.me.shows;
                            *part(&mut shows) = !on;
                            friends.set_shows(shows, cx);
                        });
                    }
                })
            })
            .into_any_element()
        });
        panel::rows(rows.into()).into_any_element()
    }

    fn blocked(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let service = service::entity(cx)?;
        let blocked = service.read(cx).blocked.clone();
        if blocked.is_empty() {
            return Some(quiet(tr("friends.nobody_blocked")).into_any_element());
        }
        let rows = blocked.iter().map(|person| {
            let id = person.id.clone();
            let unblock = button(
                SharedString::from(format!("unblock-{}", person.id)),
                ButtonTheme::Outline,
            )
            .small(true)
            .label(tr("friends.unblock"))
            .on_click(move |_, _, cx| {
                let id = id.clone();
                if let Some(friends) = service::entity(cx) {
                    friends.update(cx, |friends, cx| {
                        friends.blocked.retain(|person| person.id != id);
                        friends.change(move |server, session| server.unblock(session, &id), cx);
                    });
                }
            });
            add::someone(person, None, unblock, cx)
        });
        Some(panel::rows(rows.collect()).into_any_element())
    }

    fn erase(&mut self, cx: &mut Context<Self>) {
        let password = self.password.read(cx).as_str().to_string();
        let Some(friends) = service::entity(cx).filter(|_| !self.busy) else {
            return;
        };
        self.busy = true;
        cx.notify();
        let name = friends.read(cx).list.me.name.clone();
        let weak = cx.entity().downgrade();
        friends.read(cx).with_server(
            move |server, session| server.erase(session, &name, &password),
            move |answer, cx| {
                let _ = weak.update(cx, |account, cx| {
                    account.busy = false;
                    account
                        .password
                        .update(cx, |field, cx| field.emplace("", cx));
                    account.erasing = answer.is_err();
                    cx.notify();
                });
                match answer {
                    Ok(()) => {
                        toast::success(tr("friends.erased"), cx);
                        if let Some(friends) = service::entity(cx) {
                            friends.update(cx, |friends, cx| friends.erased(cx));
                        }
                    }
                    Err(error) => toast::error(super::why(&error), cx),
                }
            },
        );
    }

    fn eraser(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.erasing {
            let start = button("account-erase", ButtonTheme::Danger)
                .label(tr("friends.erase"))
                .on_click(cx.listener(|account, _, _, cx| {
                    account.erasing = true;
                    cx.notify();
                }));
            let row = panel::row(
                tr("friends.erase_title"),
                Some(tr("friends.erase_hint")),
                start,
            );
            return panel::rows(vec![row.into_any_element()]).into_any_element();
        }
        let weak = cx.entity().downgrade();
        let length = self.password.read(cx).as_str().chars().count();
        let field = password_field(
            "account-password",
            &self.password,
            length,
            self.visible,
            "",
            FieldTheme::Dark,
            move |_, cx| {
                let _ = weak.update(cx, |account, cx| {
                    account.visible = !account.visible;
                    cx.notify();
                });
            },
        );
        let form = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(panel::words(
                tr("friends.erase_sure"),
                Some(tr("friends.erase_sure_hint")),
            ))
            .child(field)
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        button("account-erase-now", ButtonTheme::Danger)
                            .label(tr("friends.erase_now"))
                            .disabled(self.busy || length == 0)
                            .on_click(cx.listener(|account, _, _, cx| account.erase(cx))),
                    )
                    .child(
                        button("account-erase-not", ButtonTheme::Outline)
                            .label(tr("settings.cancel"))
                            .on_click(cx.listener(|account, _, _, cx| {
                                account.erasing = false;
                                account
                                    .password
                                    .update(cx, |field, cx| field.emplace("", cx));
                                cx.notify();
                            })),
                    ),
            );
        panel::rows(vec![form.into_any_element()]).into_any_element()
    }
}

impl Render for Account {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(friends) = service::entity(cx) else {
            return div().into_any_element();
        };
        let friends = friends.read(cx);
        if friends.phase == Phase::SignedOut {
            return super::notice(
                tr("friends.up_title"),
                tr("friends.up_hint"),
                button("account-start", ButtonTheme::Primary)
                    .label(tr("friends.start"))
                    .on_click(|_, _, cx| crate::shell::navigate("/friends", cx)),
            )
            .into_any_element();
        }
        if friends.list.me.name.is_empty() {
            if friends.phase != Phase::Failed {
                return quiet(tr("friends.loading")).into_any_element();
            }
            return super::notice(
                tr("friends.failed"),
                tr("friends.failed_hint"),
                button("account-retry", ButtonTheme::Primary)
                    .label(tr("friends.try_again"))
                    .on_click(|_, _, cx| {
                        if let Some(friends) = service::entity(cx) {
                            friends.update(cx, |friends, cx| friends.retry(cx));
                        }
                    }),
            )
            .into_any_element();
        }
        let me = friends.list.me.clone();
        let group = |title: &str, inside: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(pixel(22.).child(tr(title)))
                .child(inside)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(32.))
            .child(group("friends.account", self.who(&me, cx)))
            .child(
                group("friends.can_see", self.switches(me.shows))
                    .child(quiet(tr("friends.can_see_hint"))),
            )
            .children(
                self.blocked(cx)
                    .map(|blocked| group("friends.blocked_people", blocked)),
            )
            .child(group("friends.leave", self.eraser(cx)))
            .into_any_element()
    }
}
