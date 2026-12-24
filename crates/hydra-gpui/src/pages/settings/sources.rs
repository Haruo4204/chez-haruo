//! The download sources: the list, the add modal and the sync, add and
//! remove actions.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Transformation, Window, div,
    prelude::*, px, radians, svg,
};
use gpui_elements::editable_text::actions::Enter;
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_core::download_sources::{self, AddError};
use serde_json::Value;

use super::SettingsPage;
use crate::app::{self, tr};
use crate::assets::icon;
use crate::components::modal::{self, Confirm, ModalAnim, ModalSpec, modal_frame};
use crate::components::panel;
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, button, prompt, toast};
use crate::theme::{self, hex};
use crate::ui_thread;

pub struct AddSource {
    pub anim: ModalAnim,
    field: Entity<EditableTextState>,
    name: Entity<EditableTextState>,
    /// The address takes the focus once.
    focused: bool,
    error: Option<SharedString>,
    busy: bool,
    _sub: gpui::Subscription,
}

/// An absolute http(s) URL: a host with a dot, no spaces.
fn valid_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && host.contains('.')
        && !url.contains(' ')
}

impl SettingsPage {
    /// Fill the list (and read it again every 5s while a source is being matched).
    pub(super) fn refresh_sources(&mut self, cx: &mut Context<Self>) {
        self.sources = download_sources::stored(&app::db());
        self.sources_loaded = true;
        let any_pending = self.sources.iter().any(download_sources::is_pending);
        if any_pending && self.sources_poll.is_none() && self.category == "download_sources" {
            self.sources_poll = Some(cx.spawn(async move |page, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let Ok(keep) = page.update(cx, |page, cx| {
                        if page.category != "download_sources" {
                            page.sources_poll = None;
                            return false;
                        }
                        page.refresh_sources(cx);
                        true
                    }) else {
                        return;
                    };
                    if !keep {
                        return;
                    }
                }
            }));
        } else if !any_pending {
            self.sources_poll = None;
        }
        cx.notify();
    }

    /// Downloads and matches the sources that changed.
    fn sync_sources(&mut self, cx: &mut Context<Self>) {
        self.sources_syncing = true;
        let (db, api) = (app::db(), app::api());
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "sources-sync",
            move || download_sources::sync(&db, &api),
            move |result, cx| {
                let _ = weak.update(cx, |page, cx| {
                    page.sources_syncing = false;
                    // a source that failed says so in the list
                    match result {
                        Ok(()) => {
                            toast::success(tr("settings.download_sources_synced_successfully"), cx)
                        }
                        Err(problem) => {
                            toast::error(tr(&format!("sources.problem_{}", problem.key())), cx)
                        }
                    }
                    page.refresh_sources(cx);
                });
            },
        );
        cx.notify();
    }

    /// Downloads one source again.
    fn sync_source(&mut self, id: String, cx: &mut Context<Self>) {
        self.sources_syncing = true;
        let (db, api) = (app::db(), app::api());
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "source-sync",
            move || download_sources::sync_one(&db, &api, &id),
            move |result, cx| {
                match result {
                    Ok(()) => toast::success(tr("sources.refreshed"), cx),
                    Err(problem) => {
                        toast::error(tr(&format!("sources.problem_{}", problem.key())), cx)
                    }
                }
                let _ = weak.update(cx, |page, cx| {
                    page.sources_syncing = false;
                    page.refresh_sources(cx);
                });
            },
        );
        cx.notify();
    }

    fn rename_source(id: String, name: String, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        prompt::show(
            prompt::Prompt {
                title: tr("sources.rename"),
                description: None,
                body: None,
                label: tr("sources.name"),
                placeholder: tr("sources.name_hint"),
                text: name,
                confirm_label: tr("sources.save"),
                confirm_icon: None,
                cancel_label: tr("settings.cancel"),
                max_len: Some(60),
                needs_text: false,
                submit_on_enter: true,
                on_submit: std::rc::Rc::new(move |name, _, cx| {
                    download_sources::rename(&app::db(), &id, &name);
                    prompt::close(cx);
                    let _ = weak.update(cx, |page, cx| page.refresh_sources(cx));
                }),
            },
            cx,
        );
    }

    /// Removes the source `id`, or all of them (None).
    fn remove_source(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let all = id.is_none();
        self.sources_removing = true;
        let db = app::db();
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "sources-remove",
            move || download_sources::remove(&db, id.as_deref()),
            move |result, cx| {
                if let Err(error) = result {
                    log::error!("Failed to remove download sources: {error}");
                    toast::error(tr("sources.remove_failed"), cx);
                } else {
                    toast::success(
                        tr(if all {
                            "settings.removed_all_download_sources"
                        } else {
                            "settings.removed_download_source"
                        }),
                        cx,
                    );
                }
                let _ = weak.update(cx, |page, cx| {
                    page.sources_removing = false;
                    page.refresh_sources(cx);
                });
            },
        );
        cx.notify();
    }

    /// The add modal (`url` prefilled from a hydralauncher:// link).
    pub(super) fn open_add_source(&mut self, url: &str, cx: &mut Context<Self>) {
        let field = text_state(cx);
        field.update(cx, |t, cx| t.emplace(url, cx));
        let sub = cx.subscribe(&field, |page: &mut SettingsPage, _, _: &TextChanged, cx| {
            if let Some(a) = page.add_source.as_mut() {
                a.error = None;
            }
            cx.notify();
        });
        self.add_source = Some(AddSource {
            anim: ModalAnim::opening(),
            field,
            name: text_state(cx),
            focused: false,
            error: None,
            busy: false,
            _sub: sub,
        });
        cx.notify();
    }

    fn close_add_source(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.add_source.as_mut() {
            a.anim.close();
        }
        cx.notify();
    }

    /// Adds the source: its downloads are matched before the modal closes.
    fn submit_add_source(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.add_source.as_mut().filter(|a| !a.busy) else {
            return;
        };
        let url = a.field.read(cx).as_str().trim().to_string();
        let name = a.name.read(cx).as_str().trim().to_string();
        if url.is_empty() {
            a.error = Some(tr("settings.required_field"));
            cx.notify();
            return;
        }
        if !valid_url(&url) {
            a.error = Some(tr("sources.bad_address"));
            cx.notify();
            return;
        }
        a.busy = true;
        let (db, api) = (app::db(), app::api());
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "sources-add",
            move || download_sources::add(&db, &api, &url, &name),
            move |result, cx| {
                let _ = weak.update(cx, |page, cx| {
                    if let Some(a) = page.add_source.as_mut() {
                        a.busy = false;
                        match result {
                            Ok(()) => a.anim.close(),
                            Err(error) => {
                                a.error = Some(match error {
                                    AddError::AlreadyAdded => tr("settings.source_already_exists"),
                                    AddError::BadUrl => tr("sources.bad_address"),
                                    AddError::Failed(problem) => {
                                        tr(&format!("sources.problem_{}", problem.key()))
                                    }
                                })
                            }
                        }
                    }
                    page.refresh_sources(cx);
                });
            },
        );
        cx.notify();
    }

    pub(super) fn render_add_source(
        &mut self,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.add_source.as_ref().is_some_and(|a| a.anim.done(now)) {
            self.add_source = None;
        }
        let a = self.add_source.as_mut()?;
        if !std::mem::replace(&mut a.focused, true) {
            let focus = a.field.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        let a = self.add_source.as_ref()?;
        if a.anim.running(now) {
            window.request_animation_frame();
        }
        let body = div()
            .w(px(568.))
            // Escape closes it from a field too, Enter in a field adds
            .key_context("PromptDialog")
            .on_action(
                cx.listener(|page: &mut SettingsPage, _: &prompt::ClosePrompt, _, cx| {
                    page.close_add_source(cx)
                }),
            )
            .on_action(
                cx.listener(|page: &mut SettingsPage, _: &Enter, _, cx| page.submit_add_source(cx)),
            )
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_color(hex(theme::BODY))
                    .child(tr("sources.address")),
            )
            .child(text_field(
                "add-source-url",
                &a.field,
                tr("sources.address_hint"),
                FieldTheme::Primary,
            ))
            .children(a.error.clone().map(|e| {
                div()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(hex(theme::ERROR))
                    .child(e)
            }))
            .child(
                div()
                    .pt(px(8.))
                    .text_color(hex(theme::BODY))
                    .child(tr("sources.name")),
            )
            .child(text_field(
                "add-source-name",
                &a.name,
                tr("sources.name_hint"),
                FieldTheme::Primary,
            ))
            .child(
                div()
                    .pt(px(16.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("add-source-cancel", ButtonTheme::Outline)
                            .label(tr("settings.cancel"))
                            .on_click(cx.listener(|page: &mut SettingsPage, _, _, cx| {
                                page.close_add_source(cx)
                            })),
                    )
                    .child(
                        button("add-source-submit", ButtonTheme::Primary)
                            .disabled(a.busy)
                            .label(if a.busy {
                                tr("sources.checking")
                            } else {
                                tr("settings.add_download_source")
                            })
                            .on_click(cx.listener(|page: &mut SettingsPage, _, _, cx| {
                                page.submit_add_source(cx)
                            })),
                    ),
            )
            .into_any_element();
        let weak = cx.entity().downgrade();
        Some(crate::overlay::window_layer(
            window,
            crate::overlay::priority::MODAL,
            modal_frame(
                "add-source",
                ModalSpec {
                    title: tr("settings.add_download_source"),
                    description: Some(tr("sources.add_description")),
                    large: false,
                    no_padding: false,
                    count: None,
                },
                &a.anim,
                now,
                body,
                move |_, cx| {
                    let _ = weak.update(cx, |page, cx| page.close_add_source(cx));
                },
            ),
        ))
    }

    fn source_card(
        &self,
        index: usize,
        source: &Value,
        spin: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = download_sources::id_of(source);
        let field = |key: &str| source.get(key).and_then(Value::as_str).unwrap_or_default();
        let name = download_sources::name_of(source).to_string();
        let enabled = download_sources::is_enabled(source);
        let pending = download_sources::is_pending(source);
        let failed = field("status") == "FAILED";
        let busy = self.sources_syncing || self.sources_removing;
        let count = source
            .get("downloadCount")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let i18n = app::i18n();
        let (color, status): (gpui::Rgba, SharedString) = if !enabled {
            (hex(theme::SUBTLE), tr("sources.off"))
        } else if pending {
            (hex(theme::WARNING), tr("sources.checking"))
        } else if failed {
            let problem = field("problem");
            (
                hex(theme::ERROR),
                tr(&format!(
                    "sources.problem_{}",
                    if problem.is_empty() {
                        "unreachable"
                    } else {
                        problem
                    }
                )),
            )
        } else {
            let number = i18n.format_number(count);
            (
                hex(theme::SUCCESS),
                i18n.t_count(
                    "sources.downloads",
                    count,
                    &[("countFormatted", number.into())],
                )
                .into(),
            )
        };
        let (toggle, sync, rename, remove) = (id.clone(), id.clone(), id.clone(), id.clone());
        let shown = name.clone();
        div()
            .id(SharedString::from(format!("source-row-{id}")))
            .p(px(18.))
            .rounded(px(crate::components::key::CORNER))
            .bg(hex(theme::DARK_BACKGROUND))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(theme::PIXEL)
                            .font_features(theme::pixel_features())
                            .text_size(px(22.))
                            .when(!enabled, |d| d.text_color(hex(theme::SUBTLE)))
                            .child(name),
                    )
                    .child(
                        panel::switch_row(
                            ("source-on", index),
                            enabled,
                            tr("sources.use"),
                            None,
                            false,
                        )
                        .on_click(cx.listener(
                            move |page: &mut SettingsPage, _, _, cx| {
                                download_sources::set_enabled(&app::db(), &toggle, !enabled);
                                page.refresh_sources(cx);
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .text_size(px(theme::HINT_SIZE))
                    .text_color(hex(theme::SUBTLE))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(field("url").to_string()),
            )
            .when(!download_sources::is_protected(source), |card| {
                card.child(
                    div()
                        .text_size(px(theme::HINT_SIZE))
                        .text_color(hex(theme::WARNING))
                        .child(tr("sources.unprotected")),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(if pending && enabled {
                        svg()
                            .path(icon("sync-12"))
                            .size(px(12.))
                            .flex_none()
                            .text_color(color)
                            .with_transformation(Transformation::rotate(radians(spin)))
                            .into_any_element()
                    } else {
                        div()
                            .size(px(8.))
                            .flex_none()
                            .rounded(px(4.))
                            .bg(color)
                            .into_any_element()
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(theme::HINT_SIZE))
                            .child(status),
                    )
                    .child(
                        button(("source-sync", index), ButtonTheme::Outline)
                            .small(true)
                            .disabled(busy || !enabled)
                            .glyph("sync", 12.)
                            .label(tr("sources.refresh"))
                            .on_click(cx.listener(move |page: &mut SettingsPage, _, _, cx| {
                                page.sync_source(sync.clone(), cx)
                            })),
                    )
                    .child(
                        button(("source-rename", index), ButtonTheme::Outline)
                            .small(true)
                            .glyph("pencil", 12.)
                            .label(tr("sources.rename_short"))
                            .on_click(cx.listener(move |_: &mut SettingsPage, _, _, cx| {
                                Self::rename_source(rename.clone(), shown.clone(), cx)
                            })),
                    )
                    .child(
                        button(("source-remove", index), ButtonTheme::Outline)
                            .small(true)
                            .disabled(busy)
                            .glyph("trash", 12.)
                            .label(tr("settings.remove_download_source"))
                            .on_click(cx.listener(move |_: &mut SettingsPage, _, _, cx| {
                                let (weak, id) = (cx.entity().downgrade(), remove.clone());
                                modal::confirm(
                                    Confirm::new(
                                        tr("sources.remove_title"),
                                        tr("sources.remove_description"),
                                        tr("settings.remove_download_source"),
                                        tr("settings.cancel"),
                                        false,
                                        move |_, cx| {
                                            let _ = weak.update(cx, |page, cx| {
                                                page.remove_source(Some(id.clone()), cx)
                                            });
                                        },
                                    ),
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn sources_panel(
        &mut self,
        _now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.sources_syncing || self.sources_removing;
        let empty = self.sources_loaded && self.sources.is_empty();
        let spin = (app::now_ms() % 1000) as f32 / 1000.0 * std::f32::consts::TAU;
        if busy || self.sources.iter().any(download_sources::is_pending) {
            window.request_animation_frame();
        }
        let cards: Vec<AnyElement> = self
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| self.source_card(index, source, spin, cx))
            .collect();
        let add = button("sources-add", ButtonTheme::Primary)
            .disabled(busy)
            .glyph("plus", 14.)
            .label(tr("sources.add"))
            .on_click(
                cx.listener(|page: &mut SettingsPage, _, _, cx| page.open_add_source("", cx)),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(24.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(hex(theme::BODY))
                            .child(tr("sources.description")),
                    )
                    .when(!empty, |d| {
                        d.child(
                            button("sources-sync", ButtonTheme::Outline)
                                .disabled(busy)
                                .glyph("sync", 14.)
                                .label(tr("sources.refresh_all"))
                                .on_click(cx.listener(|page: &mut SettingsPage, _, _, cx| {
                                    page.sync_sources(cx)
                                })),
                        )
                    })
                    .child(add),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .py(px(36.))
                        .rounded(px(crate::components::key::CORNER))
                        .bg(hex(theme::DARK_BACKGROUND))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .child(tr("sources.empty")),
                        )
                        .child(
                            div()
                                .text_size(px(theme::HINT_SIZE))
                                .text_color(hex(theme::SUBTLE))
                                .child(tr("sources.empty_hint")),
                        ),
                )
            })
            .children(cards)
            .child(
                div()
                    .text_size(px(theme::HINT_SIZE))
                    .text_color(hex(theme::SUBTLE))
                    .child(tr("sources.format")),
            )
            .into_any_element()
    }
}
