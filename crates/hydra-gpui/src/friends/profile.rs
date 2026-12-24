//! A friend's page: what they play, the games both have, and what they did.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    div, prelude::*, px,
};
use hydra_core::friends::{Error, Event, Friend, Person, Profile, Shared, State};

use super::{Face, PLAYING, face, pictures, pixel, quiet, says};
use crate::app::{tr, tr_with};
use crate::components::cover::cover_rounded;
use crate::components::{ButtonTheme, button, focus, key, panel};
use crate::services::friends as service;
use crate::theme::{self, hex, white};

const GAP: f32 = 16.0;
/// A game's picture is 460 by 215.
const SHAPE: f32 = 215.0 / 460.0;

fn art(game: &str, title: &str, width: f32, height: f32, wide: bool) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(key::CORNER))
        .overflow_hidden()
        .bg(white(0.05))
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match pictures::game(game, wide) {
            Some(image) => d.child(cover_rounded(image, key::CORNER)),
            // not there (yet): its name, where it fits
            None if width >= 140. => d
                .p(px(10.))
                .child(quiet(title.to_string()).text_center().overflow_hidden()),
            None => d,
        })
}

fn hours(minutes: i64) -> SharedString {
    if minutes < 60 {
        return tr_with("friends.minutes", &[("count", minutes.into())]);
    }
    tr_with("friends.hours", &[("count", (minutes / 60).into())])
}

/// Opens the game's page in the app.
fn open_game(game: &str, title: &str) -> Option<String> {
    let (shop, id) = game.split_once(':')?;
    // a page for a game that isn't in the library is there for Steam's
    if shop != "steam" && crate::app::find_library_game(shop, id).is_none() {
        return None;
    }
    Some(
        crate::nav::GameRoute {
            shop: shop.into(),
            object_id: id.into(),
            title: title.into(),
        }
        .path(),
    )
}

pub fn page(
    friend: &Friend,
    read: Option<&Result<Profile, Error>>,
    width: f32,
    cx: &App,
) -> AnyElement {
    let profile = read.and_then(|read| read.as_ref().ok());
    let mut parts = vec![head(friend, profile, width, cx)];
    match read {
        None => parts.push(quiet(tr("friends.loading")).into_any_element()),
        Some(Err(_)) => parts.push(
            super::notice(
                tr("friends.page_failed"),
                tr("friends.failed_hint"),
                button("friend-again", ButtonTheme::Outline)
                    .label(tr("friends.try_again"))
                    .on_click(|_, _, cx| {
                        if let Some(friends) = service::entity(cx) {
                            friends.update(cx, |friends, cx| friends.read_open(cx));
                        }
                    }),
            )
            .into_any_element(),
        ),
        Some(Ok(profile)) => {
            let shares = profile.shared.is_some() || profile.activity.is_some();
            if let Some(shared) = &profile.shared {
                parts.push(both_have(shared, width));
            }
            if let Some(activity) = &profile.activity {
                parts.push(recently(activity));
            }
            if !shares {
                let name = friend.name.clone().into();
                parts.push(
                    quiet(tr_with("friends.shares_nothing", &[("name", name)])).into_any_element(),
                );
            }
        }
    }
    div()
        .w(px(width))
        .flex()
        .flex_col()
        .gap(px(32.))
        .children(parts)
        .into_any_element()
}

fn head(friend: &Friend, profile: Option<&Profile>, width: f32, cx: &App) -> AnyElement {
    let playing = friend.presence.game.as_ref();
    let state = friend.presence.state;
    let ground = hex(theme::DARK_BACKGROUND);
    let person = Person {
        id: friend.id.clone(),
        name: friend.name.clone(),
        picture: friend.picture.clone(),
    };
    let ways = |id: &'static str, label: &str, block: bool| {
        let person = person.clone();
        button(id, ButtonTheme::Outline)
            .small(true)
            .label(tr(label))
            .on_click(move |_, _, cx| super::add::part_ways(&person, block, cx))
    };
    let hidden = pictures::is_hidden(&friend.id);
    let hide = friend.picture.starts_with("photo:").then(|| {
        let id = friend.id.clone();
        button("friend-hide-picture", ButtonTheme::Outline)
            .small(true)
            .label(tr(if hidden {
                "friends.show_picture"
            } else {
                "friends.hide_picture"
            }))
            .on_click(move |_, _, cx| pictures::hide(&id, !hidden, cx))
    });
    let who = Face {
        id: &friend.id,
        name: &friend.name,
        picture: &friend.picture,
        state: Some(state),
    };
    let time = profile
        .and_then(|p| p.minutes)
        .filter(|minutes| *minutes > 0)
        .map(|minutes| {
            let count = (minutes / 60).into();
            quiet(tr_with("friends.hours_in_all", &[("count", count)]))
        });
    let name = div()
        .p(px(20.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(20.))
        .child(face(who, 88., ground, cx))
        .child(
            div()
                .flex_1()
                .min_w(px(200.))
                .child(pixel(44.).truncate().child(friend.name.clone()))
                .child(
                    div()
                        .truncate()
                        .when(state == State::Playing, |d| d.text_color(hex(PLAYING)))
                        .child(says(&friend.presence)),
                )
                .children(friend.presence.busy.then(|| quiet(tr("friends.busy"))))
                .children(time),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(playing.and_then(|game| {
                    let path = open_game(&game.game, &game.title)?;
                    Some(
                        button("friend-game", ButtonTheme::Primary)
                            .small(true)
                            .label(tr("friends.see_game"))
                            .on_click(move |_, _, cx| crate::shell::navigate(path.clone(), cx)),
                    )
                }))
                .children(hide)
                .child(ways("friend-remove", "friends.remove", false))
                .child(ways("friend-block", "friends.block", true)),
        );
    panel::panel()
        .overflow_hidden()
        .children(playing.map(|game| {
            art(
                &game.game,
                &game.title,
                width,
                (width * 0.32).min(300.),
                true,
            )
        }))
        .child(name)
        .into_any_element()
}

fn heading(name: &str) -> gpui::Div {
    pixel(22.).child(tr(name))
}

fn both_have(shared: &[Shared], width: f32) -> AnyElement {
    const MOST: usize = 9;
    let across = if width >= 640.0 { 3.0 } else { 2.0 };
    let card = ((width - (across - 1.0) * GAP) / across).floor();
    let cards = shared.iter().take(MOST).map(|game| {
        let path = open_game(&game.game, &game.title);
        let played = game.minutes.filter(|minutes| *minutes > 0).map(hours);
        div()
            .id(SharedString::from(format!("both-{}", game.game)))
            .w(px(card))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(art(
                &game.game,
                &game.title,
                card,
                (card * SHAPE).round(),
                false,
            ))
            .child(
                div()
                    .child(
                        div()
                            .truncate()
                            .text_color(hex(theme::MUTED))
                            .child(game.title.clone()),
                    )
                    .children(played.map(quiet)),
            )
            .when_some(path, |d, path| {
                d.cursor_pointer()
                    .map(focus::keyboard_button)
                    .on_click(move |_, _, cx| crate::shell::navigate(path.clone(), cx))
            })
    });
    let rest = shared.len().saturating_sub(MOST) as i64;
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(heading("friends.both_have"))
        .children(shared.is_empty().then(|| quiet(tr("friends.none_shared"))))
        .child(div().flex().flex_wrap().gap(px(GAP)).children(cards))
        .children((rest > 0).then(|| quiet(tr_with("friends.and_more", &[("count", rest.into())]))))
        .into_any_element()
}

fn recently(activity: &[Event]) -> AnyElement {
    let rows = activity
        .iter()
        .take(10)
        .map(|event| {
            let (text, detail) = match event.kind.as_str() {
                "started" => ("friends.did_start", String::new()),
                "achievement" => ("friends.did_unlock", event.detail.clone()),
                "hours" => ("friends.did_hours", event.detail.clone()),
                _ => ("friends.did_finish", String::new()),
            };
            let said = tr_with(
                text,
                &[
                    ("game", event.title.clone().into()),
                    ("detail", detail.into()),
                ],
            );
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .child(art(&event.game, &event.title, 92., 43., false))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(hex(theme::MUTED)).child(said))
                        .child(quiet(crate::library::lead::time_ago(event.at))),
                )
                .into_any_element()
        })
        .collect::<Vec<_>>();
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(heading("friends.recently"))
        .map(|d| {
            if rows.is_empty() {
                d.child(quiet(tr("friends.nothing_recent")))
            } else {
                d.child(panel::rows(rows))
            }
        })
        .into_any_element()
}
