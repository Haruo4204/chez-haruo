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

/// What the password is asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Code,
    Erase,
}

pub struct Account {
    password: Entity<EditableTextState>,
    visible: bool,
    asking: Option<Ask>,
    /// A new recovery code, until it is written down.
    code: Option<String>,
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
            asking: None,
            code: None,
            busy: false,
            _seen: seen,
        }
    }

    fn who(&mut self, me: &Me, cx: &mut Context<Self>) -> AnyElement {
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
            self.recovery(cx),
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
        let seen = shows.online && (shows.game || shows.hours || shows.shared);
        let on = service::shows_others();
        let others = panel::switch_row(
            "show_others",
            on && seen,
            tr("friends.show_others"),
            Some(tr("friends.show_others_hint")),
            !seen,
        )
        .when(seen, |d| {
            d.on_click(move |_, _, cx| service::show_others(!on, cx))
        })
        .into_any_element();
        panel::rows(rows.into_iter().chain([others]).collect()).into_any_element()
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

    /// Opens or closes the password field.
    fn ask(&mut self, what: Option<Ask>, cx: &mut Context<Self>) {
        self.asking = what;
        self.visible = false;
        self.password.update(cx, |field, cx| field.emplace("", cx));
        cx.notify();
    }

    /// Sends what was asked for, with the password.
    fn confirm(&mut self, what: Ask, cx: &mut Context<Self>) {
        let password = self.password.read(cx).as_str().to_string();
        let Some(friends) = service::entity(cx).filter(|_| !self.busy) else {
            return;
        };
        self.busy = true;
        cx.notify();
        let name = friends.read(cx).list.me.name.clone();
        let weak = cx.entity().downgrade();
        friends.read(cx).with_server(
            move |server, session| match what {
                Ask::Code => server.new_code(session, &name, &password).map(Some),
                Ask::Erase => server.erase(session, &name, &password).map(|()| None),
            },
            move |answer, cx| {
                let _ = weak.update(cx, |account, cx| {
                    account.busy = false;
                    let next = answer.is_err().then_some(what);
                    account.code = answer.as_ref().ok().cloned().flatten();
                    account.ask(next, cx);
                });
                match answer {
                    Ok(_) if what == Ask::Erase => {
                        toast::success(tr("friends.erased"), cx);
                        if let Some(friends) = service::entity(cx) {
                            friends.update(cx, |friends, cx| friends.erased(cx));
                        }
                    }
                    Ok(_) => {}
                    Err(error) => toast::error(super::why(&error), cx),
                }
            },
        );
    }

    /// The password field, and what happens with it.
    fn with_password(&mut self, what: Ask, cx: &mut Context<Self>) -> AnyElement {
        let (title, hint, send, theme) = match what {
            Ask::Code => (
                "code_sure",
                "code_sure_hint",
                "code_get",
                ButtonTheme::Primary,
            ),
            Ask::Erase => (
                "erase_sure",
                "erase_sure_hint",
                "erase_now",
                ButtonTheme::Danger,
            ),
        };
        let text = |name: &str| tr(&format!("friends.{name}"));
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
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(panel::words(text(title), Some(text(hint))))
            .child(field)
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        button("account-confirm", theme)
                            .label(text(send))
                            .disabled(self.busy || length == 0)
                            .on_click(
                                cx.listener(move |account, _, _, cx| account.confirm(what, cx)),
                            ),
                    )
                    .child(
                        button("account-cancel", ButtonTheme::Outline)
                            .label(tr("settings.cancel"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|account, _, _, cx| account.ask(None, cx))),
                    ),
            )
            .into_any_element()
    }

    /// A new recovery code in place of a lost one.
    fn recovery(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(code) = self.code.clone() {
            let copied = code.clone();
            return div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(panel::words(
                    tr("friends.keep_title"),
                    Some(tr("friends.keep_hint")),
                ))
                .child(super::letters(&code))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            button("account-code-kept", ButtonTheme::Primary)
                                .label(tr("friends.kept"))
                                .on_click(cx.listener(|account, _, _, cx| {
                                    account.code = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            button("account-code-copy", ButtonTheme::Outline)
                                .label(tr("friends.copy"))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copied.clone(),
                                    ));
                                    toast::success(tr("friends.copied"), cx);
                                }),
                        ),
                )
                .into_any_element();
        }
        if self.asking == Some(Ask::Code) {
            return self.with_password(Ask::Code, cx);
        }
        let start = button("account-code", ButtonTheme::Outline)
            .small(true)
            .label(tr("friends.code_get"))
            .disabled(self.busy)
            .on_click(cx.listener(|account, _, _, cx| account.ask(Some(Ask::Code), cx)));
        panel::row(
            tr("friends.recovery_code"),
            Some(tr("friends.code_hint")),
            start,
        )
        .into_any_element()
    }

    fn eraser(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let inside = if self.asking == Some(Ask::Erase) {
            self.with_password(Ask::Erase, cx)
        } else {
            let start = button("account-erase", ButtonTheme::Danger)
                .label(tr("friends.erase"))
                .disabled(self.busy)
                .on_click(cx.listener(|account, _, _, cx| account.ask(Some(Ask::Erase), cx)));
            panel::row(
                tr("friends.erase_title"),
                Some(tr("friends.erase_hint")),
                start,
            )
            .into_any_element()
        };
        panel::rows(vec![inside]).into_any_element()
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
