//! The friends in their groups: the same in the panel and on the page.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};
use hydra_core::friends::{Friend, Group, State, grouped};

use super::{Face, PLAYING, face, pixel, quiet, says};
use crate::app::tr;
use crate::components::{focus, key};
use crate::theme::{self, hex, white};

pub type Pick = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// `chosen`: the one whose page is open. Nothing at all when `search` finds
/// nobody.
pub fn list(
    friends: &[Friend],
    search: &str,
    chosen: Option<&str>,
    ground: gpui::Rgba,
    pick: Pick,
    cx: &App,
) -> Vec<AnyElement> {
    grouped(friends, search)
        .into_iter()
        .map(|(group, some)| {
            let name = match group {
                Group::Playing => "friends.group_playing",
                Group::Online => "friends.group_online",
                Group::Offline => "friends.group_offline",
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    pixel(22.)
                        .pb(px(4.))
                        .flex()
                        .justify_between()
                        .child(tr(name))
                        .child(
                            div()
                                .text_color(hex(theme::SUBTLE))
                                .child(some.len().to_string()),
                        ),
                )
                .children(some.into_iter().map(|friend| {
                    row(
                        friend,
                        chosen == Some(friend.id.as_str()),
                        ground,
                        &pick,
                        cx,
                    )
                }))
                .into_any_element()
        })
        .collect()
}

fn row(friend: &Friend, chosen: bool, ground: gpui::Rgba, pick: &Pick, cx: &App) -> AnyElement {
    let (id, pick) = (friend.id.clone(), pick.clone());
    let state = friend.presence.state;
    div()
        .id(SharedString::from(format!("friend-{}", friend.id)))
        .mx(px(-10.))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(key::CORNER))
        .flex()
        .items_center()
        .gap(px(14.))
        .cursor_pointer()
        .when(chosen, |d| d.bg(white(0.1)))
        .hover(|s| s.bg(white(0.07)))
        .map(focus::keyboard_button)
        .on_click(move |_, window, cx| pick(&id, window, cx))
        .child(face(
            Face {
                id: &friend.id,
                name: &friend.name,
                picture: &friend.picture,
                state: Some(state),
            },
            48.,
            ground,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(hex(theme::MUTED))
                        .child(friend.name.clone()),
                )
                .child(
                    quiet(says(&friend.presence))
                        .truncate()
                        .when(state == State::Playing, |d| d.text_color(hex(PLAYING))),
                ),
        )
        .into_any_element()
}
