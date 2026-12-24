//! What the friends' panel and page are both made of: the one list of
//! friends, their pictures, and signing in.

pub mod account;
pub mod add;
pub mod enter;
pub mod list;
pub mod me;
pub mod panel;
pub mod pictures;
pub mod profile;

use gpui::{
    App, Div, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, relative,
};
use hydra_core::friends::{Error, Presence, State};

use crate::app::{tr, tr_with};
use crate::components::cover::cover_rounded;
use crate::components::key;
use crate::theme::{self, hex};

/// The squares a person's letter can lie on.
const COLORS: [u32; 10] = [
    0xe0a7b2, 0x7fb7d9, 0xa3c79a, 0xe0b878, 0xb8a1d9, 0x7fc8a9, 0xd98f7f, 0x9aa8c7, 0xc7b89a,
    0xd9a1c9,
];
pub const PLAYING: u32 = 0xe0a7b2;
pub const ONLINE: u32 = 0xb3bd84;
const AWAY: u32 = 0xe0b878;
const BUSY: u32 = 0xd9706b;

pub fn pixel(size: f32) -> Div {
    div()
        .font_family(theme::PIXEL)
        .font_features(theme::pixel_features())
        .text_size(px(size))
        .line_height(relative(1.2))
        .text_color(hex(theme::MUTED))
}

/// A code to be read out or written down: in the pixel letters, H and W or
/// 7 and T are too much alike.
pub fn letters(code: &str) -> Div {
    div()
        .text_size(px(24.))
        .line_height(px(32.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(crate::palette::accent())
        .child(code.to_string())
}

pub fn quiet(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(theme::SMALL_SIZE))
        .line_height(px(19.))
        .text_color(hex(theme::SUBTLE))
        .child(text.into())
}

/// A picture for someone new: a colour of their own.
pub fn new_picture(name: &str) -> String {
    let sum: usize = name.to_lowercase().bytes().map(usize::from).sum();
    format!("letter:{}", sum % COLORS.len())
}

/// Someone, as their picture needs them.
#[derive(Clone, Copy)]
pub struct Face<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub picture: &'a str,
    /// The square that says whether they are here.
    pub state: Option<State>,
}

pub fn state_color(state: State) -> u32 {
    match state {
        State::Playing => PLAYING,
        State::Online => ONLINE,
        State::Away => AWAY,
        State::Busy => BUSY,
        State::Offline => 0x6b6870,
    }
}

/// Someone's picture, or their letter on their colour. `ground` is what it
/// lies on, for the edge of the square.
pub fn face(who: Face, size: f32, ground: gpui::Rgba, cx: &App) -> Div {
    let color = who
        .picture
        .rsplit_once(':')
        .and_then(|(_, at)| at.parse::<usize>().ok())
        .and_then(|at| COLORS.get(at))
        .unwrap_or(&COLORS[0]);
    let letter = match size {
        s if s >= 80.0 => 55.,
        s if s >= 44.0 => 33.,
        _ => 22.,
    };
    let dot = match size {
        s if s >= 80.0 => 22.0,
        s if s >= 36.0 => 14.0,
        _ => 11.0,
    };
    let picture = pictures::person(who.id, who.picture, cx);
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            div()
                .size_full()
                .rounded(px(key::CORNER))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .when(who.state == Some(State::Offline), |d| d.opacity(0.45))
                .map(|d| match picture {
                    Some(image) => d.child(cover_rounded(image, key::CORNER)),
                    None => d.bg(hex(*color)).child(
                        pixel(letter)
                            .text_color(hex(0x1a171d))
                            .child(who.name.chars().take(1).collect::<String>().to_uppercase()),
                    ),
                }),
        )
        .children(who.state.map(|state| {
            div()
                .absolute()
                .right(px(-4.))
                .bottom(px(-4.))
                .size(px(dot))
                .bg(ground)
                .p(px(3.))
                .child(div().size_full().bg(hex(state_color(state))))
        }))
}

/// Why something wasn't done.
pub fn why(error: &Error) -> SharedString {
    let Error::Refused(why) = error else {
        return tr("friends.no_answer");
    };
    tr(match why.as_str() {
        "nobody" => "friends.nobody_found",
        "already_friends" => "friends.already_friends",
        "too_many_requests" | "too_many_tries" => "friends.too_many_tries",
        "too_many_friends" => "friends.too_many_friends",
        "no_request" => "friends.no_request",
        "bad_picture" | "too_large" => "friends.bad_image",
        "wrong" => "friends.wrong_password",
        _ => "friends.no_answer",
    })
}

pub fn copy(code: String, cx: &mut App) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(code));
    crate::components::toast::success(tr("friends.copied"), cx);
}

/// "Playing Hades for 40 minutes", "Online", "Last seen 2 days ago"
pub fn says(presence: &Presence) -> SharedString {
    match (presence.state, &presence.game, presence.seen) {
        (State::Playing, Some(game), _) => {
            let minutes = (crate::app::now_ms() - game.since).max(0) / 60_000;
            if game.since <= 0 || minutes == 0 {
                return tr_with("friends.playing", &[("game", game.title.clone().into())]);
            }
            let time = hydra_i18n::date::format_distance(game.since, crate::app::now_ms(), false);
            tr_with(
                "friends.playing_for",
                &[("game", game.title.clone().into()), ("time", time.into())],
            )
        }
        (State::Away, ..) => tr("friends.away"),
        (State::Busy, ..) => tr("friends.busy"),
        (State::Offline, _, Some(at)) => tr_with(
            "friends.last_seen",
            &[("when", crate::library::lead::time_ago(at).into())],
        ),
        (State::Offline, ..) => tr("friends.is_offline"),
        _ => tr("friends.is_online"),
    }
}

/// A line of words with something to do under it, for a list that has
/// nothing to show.
pub fn notice(title: SharedString, hint: SharedString, action: impl IntoElement) -> Div {
    div()
        .py(px(40.))
        .px(px(24.))
        .rounded(px(key::CORNER))
        .bg(hex(theme::DARK_BACKGROUND))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.))
        .text_center()
        .child(pixel(22.).child(title))
        .child(div().max_w(px(440.)).child(hint))
        .child(action)
}
