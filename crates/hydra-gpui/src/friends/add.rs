//! Adding friends: looking for someone, the player's own code, and the
//! requests of both sides.

use gpui::{
    AnyElement, App, Context, Entity, IntoElement, KeyDownEvent, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_core::friends::{Asked, Error, Person, Request};

use super::{Face, face, pixel, quiet};
use crate::app::{tr, tr_with};
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, button, panel, toast};
use crate::services::friends as service;
use crate::theme::{self, hex};

enum Found {
    Nothing,
    Looking,
    Person(Person),
    /// Asked, or friends at once.
    Asked(Person, Asked),
    Not(SharedString),
}

pub struct Add {
    who: Entity<EditableTextState>,
    found: Found,
    _subs: Vec<Subscription>,
}

impl Add {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let who = text_state(cx);
        let mut subs = vec![
            cx.subscribe(&who, |add: &mut Self, _, _: &TextChanged, cx| {
                add.found = Found::Nothing;
                cx.notify();
            }),
        ];
        subs.extend(service::entity(cx).map(|f| cx.observe(&f, |_, _, cx| cx.notify())));
        Add {
            who,
            found: Found::Nothing,
            _subs: subs,
        }
    }

    pub fn field(&self, cx: &App) -> gpui::FocusHandle {
        gpui::Focusable::focus_handle(self.who.read(cx), cx)
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let who = self.who.read(cx).as_str().trim().to_string();
        let Some(friends) = service::entity(cx).filter(|_| !who.is_empty()) else {
            return;
        };
        if matches!(self.found, Found::Looking) {
            return;
        }
        let me = friends.read(cx).list.me.clone();
        if who.eq_ignore_ascii_case(&me.name) || who.eq_ignore_ascii_case(&me.code) {
            self.found = Found::Not(tr("friends.thats_you"));
            cx.notify();
            return;
        }
        self.found = Found::Looking;
        cx.notify();
        let weak = cx.entity().downgrade();
        let typed = who.clone();
        friends.read(cx).with_server(
            move |server, session| server.find(session, &who),
            move |answer, cx| {
                let _ = weak.update(cx, |add, cx| {
                    // another name was typed meanwhile
                    if add.who.read(cx).as_str().trim() != typed {
                        return;
                    }
                    add.found = match answer {
                        Ok(person) => Found::Person(person),
                        Err(error) => Found::Not(super::why(&error)),
                    };
                    cx.notify();
                });
            },
        );
    }

    fn ask(&mut self, person: Person, cx: &mut Context<Self>) {
        let Some(friends) = service::entity(cx) else {
            return;
        };
        let weak = cx.entity().downgrade();
        let id = person.id.clone();
        self.found = Found::Looking;
        cx.notify();
        friends.read(cx).with_server(
            move |server, session| server.ask(session, &id),
            move |answer: Result<Asked, Error>, cx| {
                let _ = weak.update(cx, |add, cx| {
                    add.found = match answer {
                        Ok(asked) => Found::Asked(person, asked),
                        Err(error) => Found::Not(super::why(&error)),
                    };
                    cx.notify();
                });
                if let Some(friends) = service::entity(cx) {
                    friends.update(cx, |friends, cx| friends.read(cx));
                }
            },
        );
    }

    fn search(&self, cx: &mut Context<Self>) -> AnyElement {
        let result = match &self.found {
            Found::Nothing => None,
            Found::Looking => Some(quiet(tr("friends.looking")).into_any_element()),
            Found::Not(why) => Some(div().child(why.clone()).into_any_element()),
            Found::Person(person) => {
                let (friend, asked) = service::entity(cx).map_or((false, false), |f| {
                    let list = &f.read(cx).list;
                    (
                        list.friends.iter().any(|f| f.id == person.id),
                        list.outgoing.iter().any(|r| r.id == person.id),
                    )
                });
                let action = if friend {
                    quiet(tr("friends.already_friends")).into_any_element()
                } else if asked {
                    quiet(tr("friends.already_asked")).into_any_element()
                } else {
                    let person = person.clone();
                    button("friend-ask", ButtonTheme::Primary)
                        .label(tr("friends.ask"))
                        .on_click(cx.listener(move |add, _, _, cx| add.ask(person.clone(), cx)))
                        .into_any_element()
                };
                Some(someone(person, None, action, cx))
            }
            Found::Asked(person, asked) => {
                let says = match asked {
                    Asked::Sent => "friends.asked",
                    Asked::Friends => "friends.now_friends",
                };
                Some(someone(person, None, quiet(tr(says)), cx))
            }
        };
        let row = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().child(text_field(
                "friend-who",
                &self.who,
                tr("friends.who_example"),
                FieldTheme::Dark,
            )))
            .child(
                button("friend-look", ButtonTheme::Outline)
                    .label(tr("friends.search"))
                    .disabled(self.who.read(cx).as_str().trim().is_empty())
                    .on_click(cx.listener(|add, _, _, cx| add.look(cx))),
            );
        part(tr("friends.add_friend"), Some(tr("friends.add_hint")))
            .child(row)
            .children(result)
            .into_any_element()
    }
}

/// A named card of the page.
pub fn part(title: SharedString, hint: Option<SharedString>) -> gpui::Div {
    panel::panel().p(px(20.)).gap(px(16.)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(pixel(22.).child(title))
            .children(hint.map(quiet)),
    )
}

/// A person and what can be done.
pub fn someone(
    person: &Person,
    says: Option<SharedString>,
    action: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let who = Face {
        id: &person.id,
        name: &person.name,
        picture: &person.picture,
        state: None,
    };
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(face(who, 48., hex(theme::DARK_BACKGROUND), cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(hex(theme::MUTED))
                        .child(person.name.clone()),
                )
                .children(says.map(quiet)),
        )
        .child(action)
        .into_any_element()
}

fn act(
    id: String,
    theme: ButtonTheme,
    label: &str,
    who: &str,
    work: fn(&hydra_core::friends::Server, &str, &str) -> Result<(), Error>,
) -> gpui::Stateful<gpui::Div> {
    let who = who.to_string();
    button(SharedString::from(id), theme)
        .small(true)
        .label(tr(label))
        .on_click(move |_, _, cx| {
            let who = who.clone();
            if let Some(friends) = service::entity(cx) {
                friends.update(cx, |friends, cx| {
                    friends.change(move |server, session| work(server, session, &who), cx);
                });
            }
        })
}

fn requests(incoming: bool, list: &[Request], cx: &App) -> AnyElement {
    let (title, none) = if incoming {
        ("friends.waiting_for_you", "friends.none_waiting")
    } else {
        ("friends.sent_by_you", "friends.none_sent")
    };
    let rows = list.iter().map(|request| {
        let person = Person {
            id: request.id.clone(),
            name: request.name.clone(),
            picture: request.picture.clone(),
        };
        let id = &request.id;
        let actions = if incoming {
            div()
                .flex()
                .gap(px(8.))
                .child(act(
                    format!("accept-{id}"),
                    ButtonTheme::Primary,
                    "friends.accept",
                    id,
                    |server, session, who| server.accept(session, who),
                ))
                .child(act(
                    format!("decline-{id}"),
                    ButtonTheme::Outline,
                    "friends.decline",
                    id,
                    |server, session, who| server.drop_request(session, who),
                ))
                .child(act(
                    format!("block-{id}"),
                    ButtonTheme::Outline,
                    "friends.block",
                    id,
                    |server, session, who| server.block(session, who),
                ))
        } else {
            div().child(act(
                format!("cancel-{id}"),
                ButtonTheme::Outline,
                "friends.take_back",
                id,
                |server, session, who| server.drop_request(session, who),
            ))
        };
        let when = crate::library::lead::time_ago(request.sent);
        someone(&person, Some(when.into()), actions, cx)
    });
    part(tr(title), None)
        .children(list.is_empty().then(|| quiet(tr(none))))
        .children(rows)
        .into_any_element()
}

/// The player's own code, and copying it.
pub fn own_code(code: &str) -> AnyElement {
    let copied = code.to_string();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .child(super::letters(code))
        .child(
            button("friends-copy-code", ButtonTheme::Outline)
                .label(tr("friends.copy"))
                .on_click(move |_, _, cx| super::copy(copied.clone(), cx)),
        )
        .into_any_element()
}

impl Render for Add {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(friends) = service::entity(cx) else {
            return div().into_any_element();
        };
        let list = friends.read(cx).list.clone();
        div()
            .id("friends-add")
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .capture_key_down(cx.listener(|add, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "enter" && add.field(cx).is_focused(window) {
                    cx.stop_propagation();
                    add.look(cx);
                }
            }))
            .child(self.search(cx))
            .child(
                part(tr("friends.your_code"), Some(tr("friends.your_code_hint")))
                    .child(own_code(&list.me.code)),
            )
            .child(requests(true, &list.incoming, cx))
            .child(requests(false, &list.outgoing, cx))
            .into_any_element()
    }
}

/// "2 friend requests", leading there.
pub fn waiting(count: usize) -> Option<SharedString> {
    match count {
        0 => None,
        1 => Some(tr("friends.one_request")),
        n => Some(tr_with("friends.requests", &[("count", (n as i64).into())])),
    }
}

/// Asks before a friend is removed or blocked.
pub fn part_ways(person: &Person, block: bool, cx: &mut App) {
    let (title, text, label) = if block {
        ("block_title", "block_text", "block")
    } else {
        ("remove_title", "remove_text", "remove")
    };
    let name = person.name.clone();
    let named = |key: &str| tr_with(&format!("friends.{key}"), &[("name", name.clone().into())]);
    let id = person.id.clone();
    let done = named(if block { "blocked" } else { "removed" });
    crate::components::modal::confirm(
        crate::components::modal::Confirm::new(
            named(title),
            named(text),
            tr(&format!("friends.{label}")),
            tr("settings.cancel"),
            true,
            move |_, cx| {
                let Some(friends) = service::entity(cx) else {
                    return;
                };
                friends.read(cx).with_server(
                    move |server, session| {
                        if block {
                            server.block(session, &id)
                        } else {
                            server.remove(session, &id)
                        }
                    },
                    move |answer, cx| {
                        match answer {
                            Ok(()) => {
                                toast::success(done, cx);
                                crate::shell::navigate("/friends", cx);
                            }
                            Err(error) => toast::error(super::why(&error), cx),
                        }
                        if let Some(friends) = service::entity(cx) {
                            friends.update(cx, |friends, cx| {
                                friends.read(cx);
                                friends.read_blocked(cx);
                            });
                        }
                    },
                );
            },
        ),
        cx,
    );
}
