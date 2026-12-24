//! "Your games": the window of the first start. It says what was found on
//! this PC, whose Steam hours are shown, and offers the games played on Steam
//! that aren't installed. Settings opens it again.

use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Global, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div, prelude::*, px,
};
use hydra_core::steam_played::{self, Account, Overview};

use crate::app::{self, i18n, tr, tr_count, tr_with};
use crate::components::modal::{self, ModalAnim, ModalSpec, modal_frame};
use crate::components::select::{Select, SelectOption};
use crate::components::{ButtonTheme, button, checkbox::checkbox, panel, toast};
use crate::theme::{self, hex};
use crate::ui_thread;

pub struct SteamSetup {
    anim: Option<ModalAnim>,
    found: Overview,
    account: Option<String>,
    played: bool,
    busy: bool,
    select: Select,
    focus: FocusHandle,
    opener: crate::components::focus::Opener,
}

struct SteamSetupGlobal(Entity<SteamSetup>);

impl Global for SteamSetupGlobal {}

pub fn install(cx: &mut App) {
    let entity = cx.new(|cx| SteamSetup {
        anim: None,
        found: Overview::default(),
        account: None,
        played: true,
        busy: false,
        select: Select::default(),
        focus: cx.focus_handle(),
        opener: Default::default(),
    });
    cx.set_global(SteamSetupGlobal(entity));
}

pub fn entity(cx: &App) -> Option<Entity<SteamSetup>> {
    cx.try_global::<SteamSetupGlobal>().map(|g| g.0.clone())
}

/// UI thread, after the scan at the start: opens the window until it was
/// answered once.
pub fn offer(cx: &mut App) {
    look(false, cx);
}

/// Opens the window (Settings).
pub fn open(cx: &mut App) {
    look(true, cx);
}

fn look(asked: bool, cx: &mut App) {
    let answered = steam_played::answered(&app::db());
    if !asked && answered == Some(true) {
        return;
    }
    ui_thread::spawn(
        "steam-setup",
        || steam_played::overview(&app::db()),
        move |found, cx| {
            // seen before Steam had hours here, and it still has none
            if !asked && answered.is_some() && found.accounts.is_empty() {
                return;
            }
            let show = move |cx: &mut App| {
                if let Some(entity) = entity(cx) {
                    entity.update(cx, |setup, cx| setup.show(found, cx));
                }
            };
            if asked {
                show(cx);
            } else {
                // the update window goes first
                modal::when_idle(show, cx);
            }
        },
    );
}

/// UI thread, the window is back in front: Steam may have written its hours
/// since.
pub fn on_window_focus() {
    std::thread::spawn(|| {
        if steam_played::refresh(&app::db()) {
            ui_thread::invoke(crate::shell::reload_library);
        }
    });
}

fn number(value: usize) -> String {
    i18n().format_number(value as f64)
}

fn hours(account: &Account) -> usize {
    (account.minutes as f64 / 60.0).round() as usize
}

fn name(account: &Account) -> SharedString {
    match &account.name {
        Some(name) => name.clone().into(),
        None => tr_with("steam_setup.unnamed", &[("id", account.id.clone().into())]),
    }
}

/// "157 games, 3,200 hours"
fn played(account: &Account) -> SharedString {
    tr_count(
        "steam_setup.played",
        account.games as f64,
        &[
            ("games", number(account.games).into()),
            ("hours", number(hours(account)).into()),
        ],
    )
}

impl SteamSetup {
    fn show(&mut self, found: Overview, cx: &mut Context<Self>) {
        self.account = found
            .current
            .clone()
            .or_else(|| found.accounts.first().map(|account| account.id.clone()));
        self.played = found.wants_played || steam_played::answered(&app::db()) != Some(true);
        self.found = found;
        self.busy = false;
        self.select = Select::default();
        if self.anim.as_ref().is_none_or(|anim| anim.closing) {
            self.anim = Some(ModalAnim::opening());
        }
        cx.notify();
    }

    fn picked(&self) -> Option<&Account> {
        let id = self.account.as_ref()?;
        self.found.accounts.iter().find(|account| account.id == *id)
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        // nothing to answer yet: asked again once Steam has hours here
        let db = app::db();
        if !self.found.accounts.is_empty() {
            steam_played::set_answered(&db, true);
        } else if steam_played::answered(&db).is_none() {
            steam_played::set_answered(&db, false);
        }
        self.select.close();
        if let Some(anim) = self.anim.as_mut() {
            anim.close();
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.select.close();
        cx.notify();
        let (account, played) = (self.account.clone(), self.played);
        let setup = cx.entity().downgrade();
        ui_thread::spawn(
            "steam-setup-save",
            move || {
                let db = app::db();
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    steam_played::set_up(&db, account.as_deref(), played)
                }))
                .ok()
            },
            move |added, cx| {
                crate::shell::reload_library(cx);
                let _ = setup.update(cx, |setup, cx| {
                    setup.busy = false;
                    if added.is_some() {
                        setup.close(cx);
                    }
                    cx.notify();
                });
                match added {
                    Some(0) => toast::success(tr("steam_setup.saved"), cx),
                    Some(added) => {
                        toast::success(tr_count("steam_setup.added", added as f64, &[]), cx)
                    }
                    None => toast::error(tr("steam_setup.failed"), cx),
                }
            },
        );
    }

    /// Reads Steam's files again, after the user signed in there.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        crate::services::local_games::scan(false, cx);
        open(cx);
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let has_hours = !self.found.accounts.is_empty();
        let mut rows: Vec<AnyElement> = vec![
            panel::words(
                tr_count(
                    "steam_setup.found",
                    self.found.installed as f64,
                    &[("number", number(self.found.installed).into())],
                ),
                Some(tr("steam_setup.found_hint")),
            )
            .into_any_element(),
        ];
        if !has_hours {
            let kind = if self.found.steam {
                "no_hours"
            } else {
                "no_steam"
            };
            rows.push(
                panel::words(
                    tr(&format!("steam_setup.{kind}")),
                    Some(tr(&format!("steam_setup.{kind}_hint"))),
                )
                .into_any_element(),
            );
        }
        if self.found.accounts.len() > 1 {
            let options: Vec<SelectOption> = self
                .found
                .accounts
                .iter()
                .map(|account| {
                    SelectOption::new(
                        account.id.clone(),
                        format!("{}  ·  {}", name(account), played(account)),
                    )
                })
                .collect();
            let value = self.account.clone().unwrap_or_default();
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(panel::words(
                        tr("steam_setup.which_account"),
                        Some(tr("steam_setup.which_account_hint")),
                    ))
                    .child(self.select.render(
                        "steam-setup-account",
                        &options,
                        &value,
                        true,
                        window,
                        cx,
                        |setup| &mut setup.select,
                        |setup, value, _, cx| {
                            setup.account = Some(value.to_string());
                            cx.notify();
                        },
                    ))
                    .into_any_element(),
            );
        } else if let Some(account) = self.picked() {
            rows.push(
                panel::words(
                    tr_with(
                        "steam_setup.account",
                        &[("name", name(account).to_string().into())],
                    ),
                    Some(played(account)),
                )
                .into_any_element(),
            );
        }
        let missing = self.picked().map_or(0, |account| account.missing);
        if missing > 0 {
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        checkbox(
                            "steam-setup-played",
                            self.played,
                            tr_count(
                                "steam_setup.add_played",
                                missing as f64,
                                &[("number", number(missing).into())],
                            ),
                            self.busy,
                        )
                        .on_click(cx.listener(|setup, _, _, cx| {
                            if !setup.busy {
                                setup.played = !setup.played;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        div()
                            .text_size(px(theme::SMALL_SIZE))
                            .line_height(px(19.))
                            .text_color(hex(theme::SUBTLE))
                            .child(tr("steam_setup.add_played_hint")),
                    )
                    .into_any_element(),
            );
        }
        let buttons = div()
            .flex()
            .gap(px(12.))
            .when(has_hours, |d| {
                d.child(
                    button("steam-setup-save", ButtonTheme::Primary)
                        .label(tr(if self.busy {
                            "steam_setup.working"
                        } else {
                            "steam_setup.save"
                        }))
                        .disabled(self.busy)
                        .on_click(cx.listener(|setup, _, _, cx| setup.save(cx))),
                )
                .child(
                    button("steam-setup-later", ButtonTheme::Outline)
                        .label(tr("steam_setup.not_now"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|setup, _, _, cx| setup.close(cx))),
                )
            })
            .when(!has_hours, |d| {
                d.child(
                    button("steam-setup-again", ButtonTheme::Primary)
                        .label(tr("steam_setup.look_again"))
                        .on_click(cx.listener(|setup, _, _, cx| setup.look_again(cx))),
                )
                .child(
                    button("steam-setup-continue", ButtonTheme::Outline)
                        .label(tr("steam_setup.continue"))
                        .on_click(cx.listener(|setup, _, _, cx| setup.close(cx))),
                )
            });
        div()
            .w(px(520.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(panel::rows(rows))
            .child(buttons)
            .into_any_element()
    }
}

impl Render for SteamSetup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if self.anim.as_ref().is_some_and(|anim| anim.done(now)) {
            self.anim = None;
        }
        let Some((closing, running)) = self.anim.as_ref().map(|a| (a.closing, a.running(now)))
        else {
            let own = self.focus.clone();
            self.opener.give_back(&[&own], window, cx);
            return div().into_any_element();
        };
        if running {
            window.request_animation_frame();
        }
        if !closing && !self.focus.contains_focused(window, cx) {
            self.opener.take(&self.focus, window, cx);
            window.focus(&self.focus, cx);
        }
        let body = self.body(window, cx);
        let setup = cx.entity().downgrade();
        let Some(anim) = &self.anim else {
            return div().into_any_element();
        };
        let frame = modal_frame(
            "steam-setup",
            ModalSpec {
                title: tr("steam_setup.title"),
                description: Some(tr("steam_setup.description")),
                large: false,
                no_padding: false,
                count: None,
            },
            anim,
            now,
            body,
            move |_, cx| {
                let _ = setup.update(cx, |setup, cx| setup.close(cx));
            },
        );
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|setup, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    setup.close(cx);
                    cx.stop_propagation();
                }
            }))
            .child(frame)
            .into_any_element()
    }
}
