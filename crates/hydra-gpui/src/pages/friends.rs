//! The Friends page: the list on the left, and on the right a friend, or
//! adding one. Signed out, signing in.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Subscription, Window, div, prelude::*, px, relative,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};

use crate::app::{tr, tr_with};
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, ScrollArea, button};
use crate::friends::{add, add::Add, enter::Enter, list, me::Me, notice, pixel, profile, quiet};
use crate::nav::{Location, NavEvent};
use crate::services::friends::{self as service, Phase};
use crate::theme::{self, hex};

const PADDING: f32 = 32.0;
const LIST: f32 = 340.0;
/// The widest a friend's page gets.
const WIDEST: f32 = 1100.0;
/// Narrower than this, the list and the page take turns.
const BESIDE: f32 = 900.0;

pub struct FriendsPage {
    list_scroll: ScrollArea,
    scroll: ScrollArea,
    search: Entity<EditableTextState>,
    enter: Entity<Enter>,
    add: Entity<Add>,
    me: Entity<Me>,
    chosen: Option<String>,
    adding: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<NavEvent> for FriendsPage {}

/// What is right of the list.
enum Side {
    Add,
    Friend(String),
}

impl FriendsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = text_state(cx);
        let mut subs = vec![
            cx.subscribe(&search, |page: &mut Self, _, _: &TextChanged, cx| {
                page.list_scroll.reset();
                cx.notify();
            }),
        ];
        subs.extend(service::entity(cx).map(|friends| {
            cx.observe(&friends, |page: &mut Self, _, cx| {
                page.read(cx);
                cx.notify();
            })
        }));
        FriendsPage {
            list_scroll: ScrollArea::new(),
            scroll: ScrollArea::new().with_end_space(),
            search,
            enter: cx.new(Enter::new),
            add: cx.new(Add::new),
            me: cx.new(|cx| Me::new(theme::BACKGROUND, cx)),
            chosen: None,
            adding: false,
            _subs: subs,
        }
    }

    /// The page is shown, for one friend, for adding one, or for all.
    pub fn show(&mut self, location: &Location, cx: &mut Context<Self>) {
        self.chosen = location.param("who").map(str::to_string);
        self.adding = location.param("add").is_some();
        self.scroll.reset();
        self.read(cx);
        cx.notify();
    }

    fn beside() -> bool {
        crate::shell::container_width() >= BESIDE
    }

    /// None: only the list, in a narrow window.
    fn side(&self, cx: &Context<Self>) -> Option<Side> {
        let service = service::entity(cx)?;
        let all = &service.read(cx).list.friends;
        if self.adding || (all.is_empty() && Self::beside()) {
            return Some(Side::Add);
        }
        // one that is no friend any more isn't shown
        let chosen = self
            .chosen
            .clone()
            .filter(|id| all.iter().any(|friend| friend.id == *id));
        if chosen.is_some() || !Self::beside() {
            return chosen.map(Side::Friend);
        }
        let first = hydra_core::friends::grouped(all, "")
            .into_iter()
            .next()
            .and_then(|(_, some)| some.first().map(|friend| friend.id.clone()));
        first.map(Side::Friend)
    }

    /// Has the shown friend's page read.
    fn read(&mut self, cx: &mut Context<Self>) {
        let shown = match self.side(cx) {
            Some(Side::Friend(id)) => Some(id),
            _ => None,
        };
        if let Some(friends) = service::entity(cx)
            && friends.read(cx).phase == Phase::Ready
            && friends.read(cx).open.as_ref().map(|(id, _)| id) != shown.as_ref()
        {
            // not from inside its own news
            cx.defer(move |cx| friends.update(cx, |friends, cx| friends.open(shown, cx)));
        }
    }

    fn list(
        &mut self,
        shown: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(service) = service::entity(cx) else {
            return div().into_any_element();
        };
        let friends = service.read(cx);
        let search = self.search.read(cx).as_str().to_string();
        let some = !friends.list.friends.is_empty();
        let weak = cx.entity().downgrade();
        let mut rows = list::list(
            &friends.list.friends,
            &search,
            shown,
            hex(theme::BACKGROUND),
            Rc::new(move |id, _, cx| {
                let _ = weak.update(cx, |_, cx| {
                    cx.emit(NavEvent::Navigate(format!("/friends?who={id}")));
                });
            }),
            cx,
        );
        if !some {
            rows.push(
                notice(tr("friends.nobody"), tr("friends.nobody_hint"), div()).into_any_element(),
            );
        } else if rows.is_empty() {
            let name = search.trim().to_string().into();
            rows.push(quiet(tr_with("friends.no_match", &[("name", name)])).into_any_element());
        }
        let old = !friends.connected;
        let waiting = add::waiting(friends.list.incoming.len());
        let to_add = |button: crate::components::Button| {
            button.on_click(cx.listener(|_, _, _, cx| {
                cx.emit(NavEvent::Navigate("/friends?add=1".into()));
            }))
        };
        let content =
            div()
                .pl(px(PADDING))
                .pr(px(20.))
                .py(px(28.))
                .flex()
                .flex_col()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(pixel(33.).child(tr("friends.title")))
                        .child(to_add(
                            button("friends-add-friend", ButtonTheme::Primary)
                                .small(true)
                                .label(tr("friends.add_friend")),
                        )),
                )
                .child(self.me.clone())
                .when(old, |d| d.child(quiet(tr("friends.old_list"))))
                .children(waiting.map(|says| {
                    to_add(button("friends-requests", ButtonTheme::Outline).label(says))
                }))
                .when(some, |d| {
                    d.child(text_field(
                        "friends-find",
                        &self.search,
                        tr("friends.find"),
                        FieldTheme::Dark,
                    ))
                })
                .children(rows);
        let scrolled = self.list_scroll.render(Instant::now(), window, content);
        div()
            .id("friends-list")
            .h_full()
            .map(|d| {
                if Self::beside() {
                    d.w(px(LIST)).flex_none()
                } else {
                    d.flex_1().min_w_0()
                }
            })
            .on_scroll_wheel(cx.listener(|page: &mut FriendsPage, ev, _, cx| {
                if page.list_scroll.wheel(ev) {
                    cx.notify();
                }
            }))
            .child(scrolled)
            .into_any_element()
    }

    fn beside_list(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = crate::shell::container_width() - 9.0;
        let room = if Self::beside() { page - LIST } else { page };
        let width = (room - 2.0 * PADDING).clamp(280.0, WIDEST).floor();
        let inside = match side {
            Side::Add => self.add.clone().into_any_element(),
            Side::Friend(id) => {
                let Some(service) = service::entity(cx) else {
                    return div().into_any_element();
                };
                let friends = service.read(cx);
                let Some(friend) = friends.list.friends.iter().find(|f| f.id == id) else {
                    return div().into_any_element();
                };
                let read = friends
                    .open
                    .as_ref()
                    .filter(|(open, _)| *open == id)
                    .and_then(|(_, read)| read.as_ref());
                profile::page(friend, read, width, cx)
            }
        };
        let back = (!Self::beside()).then(|| {
            div().flex().child(
                button("friends-back", ButtonTheme::Outline)
                    .small(true)
                    .glyph("arrow-left", 16.)
                    .label(tr("friends.see_all"))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(NavEvent::Navigate("/friends".into()));
                    })),
            )
        });
        let content = div()
            .w_full()
            .px(px(PADDING))
            .py(px(28.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .children(back)
            .child(inside);
        self.scrolled(content, window, cx)
    }

    /// The page's main part.
    fn scrolled(
        &mut self,
        content: impl IntoElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = self.scroll.render(Instant::now(), window, content);
        div()
            .id("friends-main")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_scroll_wheel(cx.listener(|page: &mut FriendsPage, ev, _, cx| {
                if page.scroll.wheel(ev) {
                    cx.notify();
                }
            }))
            .child(body)
            .into_any_element()
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let phase = service::entity(cx).map(|friends| friends.read(cx).phase);
        let alone = match phase {
            None => return Vec::new(),
            Some(Phase::Ready) => None,
            Some(Phase::SignedOut) => Some(self.enter.clone().into_any_element()),
            Some(Phase::Loading) => Some(quiet(tr("friends.loading")).into_any_element()),
            Some(Phase::Failed) => Some(
                notice(
                    tr("friends.failed"),
                    tr("friends.failed_hint"),
                    button("friends-retry", ButtonTheme::Primary)
                        .label(tr("friends.try_again"))
                        .on_click(|_, _, cx| {
                            if let Some(friends) = service::entity(cx) {
                                friends.update(cx, |friends, cx| friends.retry(cx));
                            }
                        }),
                )
                .into_any_element(),
            ),
        };
        if let Some(alone) = alone {
            let column = div()
                .w_full()
                .flex()
                .justify_center()
                .p(px(PADDING))
                .child(div().w_full().max_w(px(560.)).child(alone));
            return vec![self.scrolled(column, window, cx)];
        }
        let side = self.side(cx);
        if !Self::beside() {
            return vec![match side {
                Some(side) => self.beside_list(side, window, cx),
                None => self.list(None, window, cx),
            }];
        }
        let shown = match &side {
            Some(Side::Friend(id)) => Some(id.clone()),
            _ => None,
        };
        let list = self.list(shown.as_deref(), window, cx);
        let mut parts = vec![list];
        if let Some(side) = side {
            parts.push(self.beside_list(side, window, cx));
        }
        parts
    }
}

impl Render for FriendsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("friends")
            .relative()
            .size_full()
            .flex()
            .bg(hex(theme::BACKGROUND))
            .text_size(px(theme::BODY_SIZE))
            .line_height(relative(1.362))
            .text_color(hex(theme::BODY))
            .children(self.body(window, cx))
    }
}
