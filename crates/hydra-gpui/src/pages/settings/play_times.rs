//! Library > How long to beat: the lookup's switch and the user's own free
//! IGDB key, checked with Twitch before it is kept.

use gpui::{AnyElement, Context, Entity, IntoElement, ParentElement, Styled, div, prelude::*, px};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_store::times::{Error, Key};
use serde_json::{Map, Value};

use super::{SettingsPage, group};
use crate::app::tr;
use crate::components::text_field::{FieldTheme, password_field, text_field, text_state};
use crate::components::{ButtonTheme, button, toast};
use crate::services::{play_times, prefs};
use crate::theme::{self, hex};

const APPS_PAGE: &str = "https://dev.twitch.tv/console/apps";

pub struct Form {
    id: Entity<EditableTextState>,
    secret: Entity<EditableTextState>,
    secret_visible: bool,
    busy: bool,
    _subs: [gpui::Subscription; 2],
}

fn typed(field: &Entity<EditableTextState>, cx: &gpui::App) -> String {
    field.read(cx).as_str().trim().to_string()
}

impl SettingsPage {
    fn igdb_form(&mut self, cx: &mut Context<Self>) -> &mut Form {
        self.igdb.get_or_insert_with(|| {
            let (id, secret) = (text_state(cx), text_state(cx));
            let subs = [&id, &secret]
                .map(|field| cx.subscribe(field, |_, _, _: &TextChanged, cx| cx.notify()));
            Form {
                id,
                secret,
                secret_visible: false,
                busy: false,
                _subs: subs,
            }
        })
    }

    fn igdb_save(&mut self, cx: &mut Context<Self>) {
        let form = self.igdb_form(cx);
        let (id, secret) = (form.id.clone(), form.secret.clone());
        let key = Key {
            client_id: typed(&id, cx),
            client_secret: typed(&secret, cx),
        };
        let form = self.igdb_form(cx);
        if form.busy || key.client_id.is_empty() || key.client_secret.is_empty() {
            return;
        }
        form.busy = true;
        let page = cx.entity().downgrade();
        crate::ui_thread::spawn(
            "igdb-key",
            move || {
                let checked = play_times::check(&key);
                (key, checked)
            },
            move |(key, checked), cx| {
                let saved = match checked {
                    Err(Error::Key) => {
                        toast::error(tr("settings.igdb_refused"), cx);
                        false
                    }
                    Err(Error::Unreachable) => {
                        toast::error(tr("settings.igdb_unreachable"), cx);
                        false
                    }
                    Ok(()) => match play_times::key_patch(Some(&key)) {
                        Ok(patch) => {
                            prefs::update(patch, cx);
                            toast::success(tr("settings.igdb_saved"), cx);
                            true
                        }
                        Err(error) => {
                            log::error!("[PlayTimes] Couldn't encrypt the key: {error}");
                            toast::error(tr("settings.igdb_not_saved"), cx);
                            false
                        }
                    },
                };
                let _ = page.update(cx, |page, cx| {
                    if saved {
                        // the typed secret doesn't stay in the window
                        page.igdb = None;
                    } else if let Some(form) = page.igdb.as_mut() {
                        form.busy = false;
                    }
                    cx.notify();
                });
            },
        );
        cx.notify();
    }

    pub(super) fn play_times_group(
        &mut self,
        p: &Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = play_times::enabled(p);
        let hint = |text| {
            div()
                .text_size(px(theme::HINT_SIZE))
                .line_height(px(20.))
                .text_color(hex(theme::SUBTLE))
                .child(tr(text))
        };
        let switch = self.hinted(
            play_times::PREF,
            tr("settings.play_times_look_up"),
            tr("settings.play_times_hint"),
            on,
            true,
            cx,
        );
        let connected = play_times::key(p).is_some();
        let key = on.then(|| {
            let title = div()
                .text_color(hex(theme::MUTED))
                .child(tr("settings.igdb_title"));
            let column = div().flex().flex_col().gap(px(10.)).child(title);
            if connected {
                return column.child(hint("settings.igdb_connected")).child(
                    div().flex().child(
                        button("igdb-remove", ButtonTheme::Outline)
                            .label(tr("settings.igdb_remove"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                if let Ok(patch) = play_times::key_patch(None) {
                                    prefs::update(patch, cx);
                                }
                                cx.notify();
                            })),
                    ),
                );
            }
            if self.igdb.is_none() {
                return div().child(crate::components::panel::row(
                    tr("settings.igdb_title"),
                    Some(tr("settings.igdb_short")),
                    button("igdb-open", ButtonTheme::Outline)
                        .small(true)
                        .label(tr("settings.igdb_add"))
                        .on_click(cx.listener(|page, _, _, cx| {
                            page.igdb_form(cx);
                            cx.notify();
                        })),
                ));
            }
            let form = self.igdb_form(cx);
            let (id, secret) = (form.id.clone(), form.secret.clone());
            let (visible, busy) = (form.secret_visible, form.busy);
            let (id_text, secret_text) = (typed(&id, cx), typed(&secret, cx));
            let ready = !busy && !id_text.is_empty() && !secret_text.is_empty();
            let page = cx.entity().downgrade();
            let length = secret.read(cx).as_str().chars().count();
            column
                .child(hint("settings.igdb_hint"))
                .child(text_field(
                    "igdb-id",
                    &id,
                    tr("settings.igdb_client_id"),
                    FieldTheme::Primary,
                ))
                .child(password_field(
                    "igdb-secret",
                    &secret,
                    length,
                    visible,
                    tr("settings.igdb_client_secret"),
                    FieldTheme::Primary,
                    move |_, cx| {
                        let _ = page.update(cx, |page, cx| {
                            if let Some(form) = page.igdb.as_mut() {
                                form.secret_visible = !form.secret_visible;
                            }
                            cx.notify();
                        });
                    },
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            button("igdb-save", ButtonTheme::Primary)
                                .disabled(!ready)
                                .label(tr(if busy {
                                    "settings.igdb_checking"
                                } else {
                                    "settings.igdb_save"
                                }))
                                .on_click(cx.listener(|page, _, _, cx| page.igdb_save(cx))),
                        )
                        .child(
                            button("igdb-get", ButtonTheme::Outline)
                                .label(tr("settings.igdb_get_key"))
                                .on_click(|_, _, _| {
                                    crate::services::checkout::open_external(APPS_PAGE)
                                }),
                        ),
                )
        });
        group(tr("settings.play_times"))
            .child(switch)
            .when_some(key, |d, key| d.child(key))
            .into_any_element()
    }
}
