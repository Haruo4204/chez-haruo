//! The Integrations tab: the integration cards above the debrid services.
//! The Steam and Epic Games cards are
//! `integrations_steam.rs` and `integrations_epic.rs`.

use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, Global, InteractiveElement,
    IntoElement, ParentElement, RenderImage, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, img, prelude::FluentBuilder, px, svg,
};

use super::SettingsPage;
use crate::app::{self, tr, tr_with};
use crate::assets::icon;
use crate::components::button::{ButtonTheme, button};
use crate::components::skeleton::skeleton;
use crate::theme::{self, hex, white};

#[path = "integrations_steam.rs"]
mod steam;
pub use steam::{on_steam_openid_return, on_steam_sync_finished, on_steam_sync_progress};

#[path = "integrations_epic.rs"]
mod epic;
pub use epic::{on_epic_state, on_epic_sync, on_epic_sync_finished};

fn t(key: &str) -> SharedString {
    tr(&format!("settings.{key}"))
}

/// The cards' state.
pub struct Integrations {
    steam: steam::Steam,
    epic: epic::Epic,
    started: Instant,
}

struct IntegrationsGlobal(Entity<Integrations>);

impl Global for IntegrationsGlobal {}

pub fn install(cx: &mut App) {
    let entity = cx.new(|_| Integrations {
        steam: steam::Steam::default(),
        epic: epic::Epic::default(),
        started: Instant::now(),
    });
    cx.set_global(IntegrationsGlobal(entity));
}

pub fn entity(cx: &App) -> Option<Entity<Integrations>> {
    cx.try_global::<IntegrationsGlobal>().map(|g| g.0.clone())
}

fn update(cx: &mut App, f: impl FnOnce(&mut Integrations, &mut Context<Integrations>)) {
    if let Some(entity) = entity(cx) {
        entity.update(cx, |s, cx| {
            f(s, cx);
            cx.notify();
        });
    }
}

/// The Integrations tab opened (the cards mount): fetch every status.
pub fn refresh(cx: &mut App) {
    update(cx, |s, _| s.started = Instant::now());
    steam::refresh_on_mount(cx);
    epic::refresh(true, cx);
}

// ---- the card -----------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Neutral,
    Success,
    Warning,
}

struct Action {
    id: &'static str,
    label: SharedString,
    theme: ButtonTheme,
    /// "" | "link" | "sync"
    icon: &'static str,
    enabled: bool,
}

fn action(
    id: &'static str,
    label: SharedString,
    theme: ButtonTheme,
    icon: &'static str,
    enabled: bool,
) -> Action {
    Action {
        id,
        label,
        theme,
        icon,
        enabled,
    }
}

struct Profile {
    avatar: Option<Arc<RenderImage>>,
    username: SharedString,
    /// The last sync's line
    meta: SharedString,
}

/// What an integration card shows.
struct Card {
    id: &'static str,
    title: SharedString,
    status: SharedString,
    tone: Tone,
    loading: bool,
    actions: Vec<Action>,
    description: Option<SharedString>,
    profile: Option<Profile>,
    messages: Vec<SharedString>,
    /// a bare <p> (14px): "Sign in to Hydra to connect your Steam account"
    plain: Option<SharedString>,
    /// __progress: the label, the count, the bar (None: indeterminate)
    progress: Option<ProgressView>,
}

/// settings-integration-card__progress
struct ProgressView {
    label: SharedString,
    count: Option<SharedString>,
    /// 0..100; None: the indeterminate bar
    percent: Option<f32>,
}

fn last_synced(at: Option<i64>) -> SharedString {
    match at {
        Some(ms) => tr_with(
            "settings.integration_last_synced",
            &[(
                "date",
                hydra_i18n::date::format_date_time(app::i18n().language(), ms)
                    .as_str()
                    .into(),
            )],
        ),
        None => t("integration_never_synced"),
    }
}

fn card_action(card: &'static str, action: &str, cx: &mut App) {
    match card {
        "steam" => steam::on_action(action, cx),
        "epic" => epic::on_action(action, cx),
        _ => {}
    }
}

/// settings-integration-card__progress: the label and the count (12px,
/// the count in a monospace face),
/// then the 4px track; the determinate bar eases its width (0.2s, done by
/// the caller), the
/// indeterminate one slides across (35% wide, -110% to 300%, 1.2s
/// ease-in-out, repeating).
fn progress_view(p: ProgressView, started: Instant) -> AnyElement {
    let bar = match p.percent {
        Some(percent) => div()
            .absolute()
            .left_0()
            .top_0()
            .h_full()
            .w(gpui::relative(percent.clamp(0.0, 100.0) / 100.0))
            .rounded_full()
            .bg(hex(theme::MUTED))
            .into_any_element(),
        None => {
            let t = (started.elapsed().as_secs_f32() / 1.2).fract();
            let eased = theme::cubic_bezier(0.42, 0.0, 0.58, 1.0, t);
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(gpui::relative(0.35))
                .left(gpui::relative(0.35 * (-1.1 + 4.1 * eased)))
                .rounded_full()
                .bg(hex(theme::MUTED))
                .into_any_element()
        }
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .text_size(px(theme::SMALL_SIZE))
                .text_color(hex(theme::BODY))
                .child(div().flex_1().min_w_0().child(p.label))
                .children(p.count.map(|count| {
                    div()
                        .flex_none()
                        .font_family(theme::monospace())
                        .child(count)
                })),
        )
        .child(
            div()
                .relative()
                .h(px(4.))
                .rounded_full()
                .bg(white(0.08))
                .overflow_hidden()
                .child(bar),
        )
        .into_any_element()
}

/// A paragraph at 12px, line-height 1.5 (`__description`, `__message`).
fn para(text: SharedString) -> gpui::Div {
    div()
        .text_size(px(theme::SMALL_SIZE))
        .line_height(px(18.))
        .text_color(hex(theme::BODY))
        .child(text)
}

fn status_row(card: &Card) -> AnyElement {
    let tint = match card.tone {
        Tone::Warning => hex(theme::WARNING),
        Tone::Success => hex(theme::MUTED),
        Tone::Neutral => hex(theme::BODY),
    };
    let mark = match card.tone {
        Tone::Success => svg()
            .path(icon("check-circle-fill-14"))
            .size(px(14.))
            .text_color(tint)
            .into_any_element(),
        Tone::Warning => svg()
            .path(icon("alert-14"))
            .size(px(14.))
            .text_color(tint)
            .into_any_element(),
        // __status-dot: a 12px ring in currentColor
        Tone::Neutral => div()
            .size(px(12.))
            .rounded_full()
            .border_1()
            .border_color(tint)
            .into_any_element(),
    };
    div()
        .h(px(17.))
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(theme::SMALL_SIZE))
        .text_color(tint)
        .child(mark)
        .child(card.status.clone())
        .into_any_element()
}

fn card_view(card: Card, narrow: bool, started: Instant) -> AnyElement {
    let light = hex(0x444444);
    let logo = svg()
        .path(icon(if card.id == "steam" {
            "steam-integration-logo"
        } else {
            "epic-integration-logo"
        }))
        .size(px(18.))
        .flex_none()
        .text_color(hex(theme::BODY));
    // __heading: logo, title, status (flex-wrap: the status drops under)
    let heading = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .child(
            div().flex().items_center().gap(px(8.)).child(logo).child(
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex(theme::MUTED))
                    .child(card.title.clone()),
            ),
        )
        .child(if card.loading {
            skeleton(Some(96.), 14., 4., started, light).into_any_element()
        } else {
            status_row(&card)
        });
    let has_actions = card.loading || !card.actions.is_empty();
    let id = card.id;
    let actions = if card.loading {
        skeleton(Some(104.), 40., 8., started, light).into_any_element()
    } else {
        div()
            .flex()
            .flex_none()
            .gap(px(8.))
            .children(card.actions.into_iter().map(|a| {
                let action_id = a.id;
                let mut b =
                    button(format!("integration-{id}-{action_id}"), a.theme).disabled(!a.enabled);
                b = match a.icon {
                    "link" => b.glyph("link-external-14", 14.),
                    "sync" => b.glyph("sync-14", 14.),
                    _ => b,
                };
                b.label(a.label)
                    .on_click(move |_, _, cx| card_action(id, action_id, cx))
            }))
            .into_any_element()
    };
    // __header: space-between, gap 16, min-height 40 (stacked when narrow)
    let header = div()
        .min_h(px(40.))
        .flex()
        .gap(px(16.))
        .map(|d| {
            if narrow && has_actions {
                d.flex_col().items_start()
            } else {
                d.items_center().justify_between()
            }
        })
        .child(heading)
        .when(has_actions, |d| d.child(actions));
    // __content: min-height 40, gap 12
    let content = if card.loading {
        div()
            .flex()
            .gap(px(12.))
            .child(skeleton(Some(40.), 40., 6., started, light))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(4.))
                    .child(skeleton(Some(156.), 14., 4., started, light))
                    .child(skeleton(Some(112.), 12., 4., started, light)),
            )
            .into_any_element()
    } else {
        let profile = card.profile.map(|p| {
            let picture = match p.avatar {
                // the box's 6px corner inside its 1px border
                Some(image) => img(image)
                    .size(px(38.))
                    .rounded(px(5.))
                    .object_fit(gpui::ObjectFit::Cover)
                    .into_any_element(),
                None => svg()
                    .path(icon("person"))
                    .size(px(28.))
                    .text_color(hex(theme::BODY))
                    .into_any_element(),
            };
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(40.))
                        .flex_none()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme::border())
                        .bg(white(0.04))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(picture),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .h(px(19.))
                                .flex()
                                .items_center()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hex(theme::MUTED))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(p.username),
                        )
                        .when(!p.meta.is_empty(), |d| {
                            d.child(
                                div()
                                    .h(px(17.))
                                    .flex()
                                    .items_center()
                                    .text_size(px(theme::SMALL_SIZE))
                                    .child(p.meta),
                            )
                        }),
                )
        });
        div()
            .min_h(px(40.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(card.plain.map(|text| {
                // a bare <p> (line-height 20px)
                div()
                    .line_height(px(20.))
                    .text_color(hex(theme::BODY))
                    .child(text)
            }))
            .children(card.description.map(para))
            .children(profile)
            .children(card.progress.map(|p| progress_view(p, started)))
            .children(card.messages.into_iter().map(para))
            .into_any_element()
    };
    div()
        .p(px(17.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme::border())
        .bg(gpui::rgba(0x0000001f))
        .child(header)
        .child(content)
        .into_any_element()
}

impl SettingsPage {
    /// The cards, the divider, then the debrid services.
    pub(super) fn integrations_panel(
        &mut self,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let signed_in = app::session(cx).read(cx).signed_in;
        let (cards, started, loading) = match entity(cx) {
            // the cards sign in through Hydra's servers
            Some(e) if hydra_core::config::ONLINE_SERVICES => {
                let s = e.read(cx);
                (
                    vec![steam::card(s, signed_in), epic::card(s, signed_in)],
                    s.started,
                    steam::animating(s, signed_in) || epic::animating(s),
                )
            }
            _ => (Vec::new(), now, false),
        };
        if loading {
            // the skeletons shimmer, the indeterminate bar moves
            window.request_animation_frame();
        }
        // page-max-width(760px): the app container, not the card
        let narrow = crate::shell::container_width() <= 760.0;
        // settings-context-panel__group
        let column = div()
            .pt(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .map(super::group_box)
            .children(
                cards
                    .into_iter()
                    .map(|card| card_view(card, narrow, started)),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .when(hydra_core::config::ONLINE_SERVICES, |d| {
                d.child(column)
                    // settings-context-panel__divider
                    .child(div().h(px(1.)).flex_none().bg(theme::border()))
            })
            .child(self.debrid_panel(now, cx))
            .into_any_element()
    }
}

/// The main window regained focus while the tab is open.
pub fn on_window_focus(cx: &mut App) {
    steam::on_window_focus(cx);
}
