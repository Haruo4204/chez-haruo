//! The lists in the side panel: all games, the favorites, the lists that
//! fill themselves by when a game was last played, and the user's own.

use super::*;
use crate::data::Activity;

const HEIGHT: f32 = 40.0;
const BAR: f32 = 8.0;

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

    /// The open list's name (none: all games).
    pub(super) fn open_list(&self, cx: &gpui::App) -> Option<SharedString> {
        self.filters.collection.as_ref()?;
        let mut tabs = self.list_tabs(cx).into_iter();
        tabs.find(|tab| tab.id == self.filters.collection)
            .map(|tab| tab.label)
    }

    pub(super) fn lists(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for (i, tab) in self.list_tabs(cx).into_iter().enumerate() {
            let open = tab.id == self.filters.collection;
            let id = tab.id.clone();
            let own = tab.id.filter(|_| tab.own);
            let name = tab.label.to_string();
            let edit = own.clone().filter(|_| open).map(|id| {
                let name = name.clone();
                crate::components::focus::keyboard_button(div().id("library-list-edit"))
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(crate::components::key::CORNER))
                    .hover(|s| s.bg(white(0.08)))
                    .on_click(move |ev, _, cx| {
                        cx.stop_propagation();
                        list_menu(&id, &name, ev.position(), cx);
                    })
                    .child(
                        svg()
                            .path(icon("pencil"))
                            .size(px(14.))
                            .text_color(hex(theme::BODY)),
                    )
            });
            rows.push(
                list_row(("library-list", i), open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_collection(id.clone(), cx);
                    }))
                    .when_some(own, |d, id| {
                        d.on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            list_menu(&id, &name, ev.position, cx);
                        })
                    })
                    .child(div().flex_1().min_w_0().truncate().child(tab.label))
                    .children(edit)
                    .child(
                        div()
                            .flex_none()
                            .text_color(hex(theme::SUBTLE))
                            .child(tab.count.to_string()),
                    )
                    .into_any_element(),
            );
        }
        let page = cx.entity().downgrade();
        let new = button("library-list-new", ButtonTheme::Outline)
            .small(true)
            .glyph("plus", 12.)
            .label(self.shared.tr("library.list_new"))
            .on_click(move |_, _, cx| {
                let page = page.clone();
                crate::services::collection_modals::create_collection_modal(
                    Some(Rc::new(move |id: String, cx: &mut gpui::App| {
                        let _ = page.update(cx, |this, cx| this.select_collection(Some(id), cx));
                    })),
                    cx,
                )
            });
        div()
            .flex()
            .flex_col()
            .children(rows)
            .child(div().pt(px(12.)).flex().child(new))
            .into_any_element()
    }
}

fn list_menu(id: &str, name: &str, at: gpui::Point<Pixels>, cx: &mut gpui::App) {
    let (x, y) = (f32::from(at.x), f32::from(at.y));
    crate::services::collection_modals::open_context_menu(id, name, x, y, None, cx);
}

fn list_row(id: impl Into<gpui::ElementId>, open: bool) -> gpui::Stateful<gpui::Div> {
    crate::components::focus::keyboard_button(div().id(id))
        .h(px(HEIGHT))
        .w_full()
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .border_l(px(BAR))
        .border_color(if open {
            crate::palette::accent()
        } else {
            hex(theme::BACKGROUND)
        })
        .when(open, |d| d.bg(hex(theme::BACKGROUND)))
        .font_family(theme::PIXEL)
        .font_features(theme::pixel_features())
        .text_size(px(22.))
        .whitespace_nowrap()
        .text_color(hex(if open { theme::MUTED } else { theme::BODY }))
        .when(!open, |d| d.hover(|s| s.text_color(hex(theme::MUTED))))
        .cursor_pointer()
}
