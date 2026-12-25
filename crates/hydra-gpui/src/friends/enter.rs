//! Signing in, making an account, and the way back in without the password.

use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_core::friends::{self, Entered, Error, Weak};

use super::{new_picture, pixel, quiet};
use crate::app::{tr, tr_with};
use crate::components::text_field::{FieldTheme, password_field, text_field, text_state};
use crate::components::{ButtonTheme, button, panel, toast};
use crate::services::friends as service;
use crate::theme::{self, hex};
use crate::ui_thread;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    In,
    Up,
    Recover,
}

pub struct Enter {
    way: Way,
    name: Entity<EditableTextState>,
    password: Entity<EditableTextState>,
    code: Entity<EditableTextState>,
    visible: bool,
    busy: bool,
    error: Option<SharedString>,
    /// The account is there; its recovery code has to be kept first.
    made: Option<Entered>,
    _typed: [Subscription; 3],
}

impl Enter {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let fields = [text_state(cx), text_state(cx), text_state(cx)];
        let typed = fields.each_ref().map(|field| {
            cx.subscribe(field, |enter: &mut Self, _, _: &TextChanged, cx| {
                enter.error = None;
                cx.notify();
            })
        });
        let [name, password, code] = fields;
        Enter {
            way: Way::Up,
            name,
            password,
            code,
            visible: false,
            busy: false,
            error: None,
            made: None,
            _typed: typed,
        }
    }

    fn go(&mut self, way: Way, cx: &mut Context<Self>) {
        if !self.busy {
            self.way = way;
            self.error = None;
            cx.notify();
        }
    }

    fn refuse(&mut self, why: SharedString, cx: &mut Context<Self>) {
        self.error = Some(why);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self.name.read(cx).as_str().trim().to_string();
        let password = self.password.read(cx).as_str().to_string();
        let code = self.code.read(cx).as_str().to_string();
        if !friends::name_is_fine(&name) {
            return self.refuse(tr("friends.bad_name"), cx);
        }
        let way = self.way;
        if way == Way::In && password.is_empty() {
            return self.refuse(tr("friends.wrong"), cx);
        }
        if way != Way::In {
            match friends::weakness(&name, &password) {
                Some(Weak::Short) => {
                    let least = friends::SHORTEST_PASSWORD as i64;
                    let why = tr_with("friends.short_password", &[("count", least.into())]);
                    return self.refuse(why, cx);
                }
                Some(Weak::Common) => return self.refuse(tr("friends.common_password"), cx),
                None => {}
            }
        }
        let Some(service) = service::entity(cx) else {
            return;
        };
        let server = service.read(cx).server();
        self.busy = true;
        cx.notify();
        let enter = cx.entity().downgrade();
        ui_thread::spawn(
            "friends-enter",
            move || match way {
                Way::In => server.sign_in(&name, &password),
                Way::Up => server.sign_up(&name, &password, &new_picture(&name)),
                Way::Recover => server.recover(&name, &code, &password),
            },
            move |answer, cx| {
                let _ = enter.update(cx, |enter, cx| enter.answered(answer, cx));
            },
        );
    }

    fn answered(&mut self, answer: Result<Entered, Error>, cx: &mut Context<Self>) {
        self.busy = false;
        let recovering = self.way == Way::Recover;
        match answer {
            Ok(entered) => {
                for field in [&self.password, &self.code] {
                    field.update(cx, |field, cx| field.emplace("", cx));
                }
                self.visible = false;
                self.error = None;
                if entered.recovery.is_some() {
                    // closing the app on the code's screen doesn't sign out
                    service::keep_session(&entered.session);
                    self.made = Some(entered);
                } else {
                    self.done(entered, cx);
                }
            }
            Err(Error::Offline) => self.error = Some(tr("friends.no_answer")),
            Err(Error::Refused(why)) => {
                self.error = Some(tr(match why.as_str() {
                    "name_taken" => "friends.name_taken",
                    "bad_name" => "friends.bad_name",
                    "too_many_tries" => "friends.too_many_tries",
                    "wrong" if recovering => "friends.wrong_code",
                    "wrong" => "friends.wrong",
                    _ => "friends.no_answer",
                }));
            }
        }
        cx.notify();
    }

    fn done(&mut self, entered: Entered, cx: &mut Context<Self>) {
        self.way = Way::In;
        if let Some(service) = service::entity(cx) {
            service.update(cx, |friends, cx| friends.entered(&entered, cx));
        }
    }

    /// The code to keep, before anything else.
    fn keep(&self, code: &str, cx: &mut Context<Self>) -> AnyElement {
        let copied = code.to_string();
        part(tr("friends.keep_title"), tr("friends.keep_hint"))
            .child(
                div()
                    .p(px(20.))
                    .rounded(px(crate::components::key::CORNER))
                    .bg(hex(theme::DARK_BACKGROUND))
                    .child(super::letters(code)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        button("friends-kept", ButtonTheme::Primary)
                            .label(tr("friends.kept"))
                            .on_click(cx.listener(|enter, _, _, cx| {
                                if let Some(entered) = enter.made.take() {
                                    enter.done(entered, cx);
                                }
                            })),
                    )
                    .child(
                        button("friends-copy-recovery", ButtonTheme::Outline)
                            .label(tr("friends.copy"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copied.clone(),
                                ));
                                toast::success(tr("friends.copied"), cx);
                            }),
                    ),
            )
            .into_any_element()
    }

    fn form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (title, hint, send) = match self.way {
            Way::In => ("in_title", "in_hint", "sign_in"),
            Way::Up => ("up_title", "up_hint", "sign_up"),
            Way::Recover => ("recover_title", "recover_hint", "recover"),
        };
        let text = |name: &str| tr(&format!("friends.{name}"));
        let enter = cx.entity().downgrade();
        let length = self.password.read(cx).as_str().chars().count();
        let password = password_field(
            "friends-password",
            &self.password,
            length,
            self.visible,
            "",
            FieldTheme::Dark,
            move |_, cx| {
                let _ = enter.update(cx, |enter, cx| {
                    enter.visible = !enter.visible;
                    cx.notify();
                });
            },
        );
        let new = self.way != Way::In;
        let rows = vec![
            Some(field(
                text("name"),
                (self.way == Way::Up).then(|| text("name_hint")),
                text_field("friends-name", &self.name, "", FieldTheme::Dark),
            )),
            (self.way == Way::Recover).then(|| {
                field(
                    text("recovery_code"),
                    None,
                    text_field("friends-recovery", &self.code, "", FieldTheme::Dark),
                )
            }),
            Some(field(
                text(if self.way == Way::Recover {
                    "new_password"
                } else {
                    "password"
                }),
                new.then(|| text("password_hint")),
                password,
            )),
        ];
        let link = |id: &'static str, label: &str, way: Way| {
            button(id, ButtonTheme::Outline)
                .small(true)
                .label(text(label))
                .on_click(cx.listener(move |enter, _, _, cx| enter.go(way, cx)))
        };
        let others = match self.way {
            Way::Up => vec![link("friends-to-in", "have_account", Way::In)],
            Way::In => vec![
                link("friends-to-up", "no_account", Way::Up),
                link("friends-to-recover", "forgot", Way::Recover),
            ],
            Way::Recover => vec![link("friends-back-in", "back", Way::In)],
        };
        part(text(title), text(hint))
            .child(panel::rows(rows.into_iter().flatten().collect()))
            .child(
                div().flex().child(
                    button("friends-enter", ButtonTheme::Primary)
                        .label(if self.busy {
                            text("working")
                        } else {
                            text(send)
                        })
                        .disabled(self.busy)
                        .on_click(cx.listener(|enter, _, _, cx| enter.submit(cx))),
                ),
            )
            // under the button, which stays where it is
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_color(hex(0xff8a94)).child(error)),
            )
            .child(div().flex().gap(px(10.)).children(others))
            .when(self.way == Way::Up, |d| {
                d.child(quiet(text("what_is_kept")))
            })
            .into_any_element()
    }
}

fn part(title: SharedString, hint: SharedString) -> gpui::Div {
    div().w_full().flex().flex_col().gap(px(20.)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(pixel(33.).child(title))
            .child(hint),
    )
}

fn field(label: SharedString, hint: Option<SharedString>, input: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(panel::words(label, hint))
        .child(input)
        .into_any_element()
}

impl Render for Enter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let code = self.made.as_ref().and_then(|made| made.recovery.clone());
        let body = match code {
            Some(code) => self.keep(&code, cx),
            None => self.form(cx),
        };
        div()
            .id("friends-enter-form")
            .w_full()
            .max_w(px(560.))
            .capture_key_down(cx.listener(|enter, ev: &KeyDownEvent, window, cx| {
                let typing = [&enter.name, &enter.password, &enter.code]
                    .iter()
                    .any(|field| {
                        gpui::Focusable::focus_handle(field.read(cx), cx).is_focused(window)
                    });
                if ev.keystroke.key == "enter" && typing && enter.made.is_none() {
                    cx.stop_propagation();
                    enter.submit(cx);
                }
            }))
            .child(body)
    }
}
