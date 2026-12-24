//! The row of lists over the covers: all games, the favorites, the lists that
//! fill themselves by when a game was last played, and the user's own.

use super::*;
use crate::data::Activity;

pub(super) const HEIGHT: f32 = 48.0;
const BAR: f32 = 4.0;

struct Tab {
    id: Option<String>,
    label: SharedString,
    count: usize,
    /// The user's own: it can be renamed and deleted.
    own: bool,
}

impl LibraryPage {
    fn list_tabs(&self, cx: &gpui::App) -> Vec<Tab> {
        let tr = |key: &str| self.shared.tr(key);
        let within = |id: &str| {
            self.groups
                .iter()
                .filter(|group| group.game.collection_ids().iter().any(|own| own == id))
                .count()
        };
        let favorites = self.groups.iter().filter(|g| g.game.flag("favorite"));
        let mut tabs = vec![
            Tab {
                id: None,
                label: tr("library.list_all"),
                count: self.groups.len(),
                own: false,
            },
            Tab {
                id: Some(data::FAVORITES_COLLECTION_ID.to_string()),
                label: tr("library.favorites"),
                count: favorites.count(),
                own: false,
            },
        ];
        let now = crate::app::now_ms();
        tabs.extend(Activity::ALL.map(|activity| {
            let games = self.groups.iter();
            Tab {
                id: Some(activity.id().to_string()),
                label: tr(activity.label()),
                count: games
                    .filter(|group| Activity::of(&group.game, now) == activity)
                    .count(),
                own: false,
            }
        }));
        let own = crate::services::collections::entity(cx)
            .map(|lists| lists.read(cx).items.clone())
            .unwrap_or_default();
        tabs.extend(own.into_iter().map(|(id, name)| Tab {
            count: within(&id),
            id: Some(id),
            label: name.into(),
            own: true,
        }));
        tabs
    }

    pub(super) fn lists(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tabs = self.list_tabs(cx);
        let mut chosen_own = None;
        let mut cells: Vec<gpui::AnyElement> = Vec::new();
        for (i, tab) in tabs.into_iter().enumerate() {
            let open = tab.id == self.filters.collection;
            if open && self.lists_shown.replace(tab.id.clone()) != tab.id {
                // a list picked elsewhere (just made, say) comes into view
                self.lists_scroll.scroll_to_item(i);
            }
            if open && tab.own {
                chosen_own = tab.id.clone().map(|id| (id, tab.label.to_string()));
            }
            let id = tab.id.clone();
            cells.push(
                cell(("library-list", i), open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_collection(id.clone(), cx);
                    }))
                    .when_some(tab.id.filter(|_| tab.own), |d, id| {
                        let name = tab.label.to_string();
                        d.on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            list_menu(&id, &name, ev.position, cx);
                        })
                    })
                    .child(tab.label)
                    .child(
                        div()
                            .text_color(hex(theme::SUBTLE))
                            .child(tab.count.to_string()),
                    )
                    .into_any_element(),
            );
        }
        let edit = chosen_own.map(|(id, name)| {
            cell("library-list-edit", false)
                .on_click(move |ev, _, cx| list_menu(&id, &name, ev.position(), cx))
                .child(sign("pencil"))
        });
        let page = cx.entity().downgrade();
        let new = cell("library-list-new", false)
            .on_click(move |_, _, cx| {
                let page = page.clone();
                crate::services::collection_modals::create_collection_modal(
                    Some(Rc::new(move |id: String, cx: &mut gpui::App| {
                        let _ = page.update(cx, |this, cx| this.select_collection(Some(id), cx));
                    })),
                    cx,
                )
            })
            .child(sign("plus"))
            .child(self.shared.tr("library.list_new"));
        div()
            .h(px(HEIGHT))
            .w_full()
            .flex()
            .child(
                // many lists scroll; the two buttons stay in reach
                div()
                    .id("library-lists")
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .overflow_x_scroll()
                    .track_scroll(&self.lists_scroll)
                    .children(cells)
                    .child(
                        div()
                            .flex_1()
                            .border_b(px(BAR))
                            .border_color(hex(theme::DARK_BACKGROUND)),
                    ),
            )
            .children(edit)
            .child(new)
            .into_any_element()
    }
}

fn list_menu(id: &str, name: &str, at: gpui::Point<Pixels>, cx: &mut gpui::App) {
    let (x, y) = (f32::from(at.x), f32::from(at.y));
    crate::services::collection_modals::open_context_menu(id, name, x, y, None, cx);
}

fn sign(name: &str) -> impl IntoElement {
    svg()
        .path(icon(name))
        .size(px(14.))
        .flex_none()
        .text_color(hex(theme::SUBTLE))
}

fn cell(id: impl Into<gpui::ElementId>, open: bool) -> gpui::Stateful<gpui::Div> {
    crate::components::focus::keyboard_button(div().id(id))
        .h(px(HEIGHT))
        .flex_none()
        .px(px(14.))
        .flex()
        .items_center()
        .gap(px(8.))
        .border_b(px(BAR))
        .border_color(if open {
            crate::palette::accent()
        } else {
            hex(theme::DARK_BACKGROUND)
        })
        .font_family(theme::PIXEL)
        .font_features(theme::pixel_features())
        .text_size(px(22.))
        .whitespace_nowrap()
        .text_color(hex(if open { theme::MUTED } else { theme::BODY }))
        .when(!open, |d| d.hover(|s| s.text_color(hex(theme::MUTED))))
        .cursor_pointer()
}
