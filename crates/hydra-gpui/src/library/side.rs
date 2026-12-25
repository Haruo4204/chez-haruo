//! The Library's side panel: the search, the lists, the order, the view and
//! the filters, beside the page of all games.

use super::*;
use crate::components::checkbox::checkbox;
use crate::components::focus;
use crate::components::select::SelectOption;

const SORTS: [(SortBy, &str); 8] = [
    (SortBy::ForYou, "library.sort_for_you"),
    (SortBy::TitleAsc, "library.sort_title_asc"),
    (SortBy::RecentlyPlayed, "library.recently_played"),
    (SortBy::MostPlayed, "library.sort_most_played"),
    (SortBy::Achievements, "library.sort_achievements"),
    (SortBy::InstalledFirst, "library.sort_installed_first"),
    (SortBy::TitleDesc, "library.sort_title_desc"),
    (SortBy::Custom, "library.sort_custom"),
];

const VIEWS: [(ViewMode, &str, &str); 3] = [
    (ViewMode::Compact, "library.view_compact", "square"),
    (ViewMode::Grid, "library.view_grid", "apps"),
    (ViewMode::Large, "library.view_large", "rows"),
];

impl LibraryPage {
    pub(super) fn page_width(&self, window: &Window) -> f32 {
        self.page_bounds
            .get()
            .map_or(window.viewport_size().width, |b| b.size.width)
            .into()
    }

    /// The page of all games, with games to look through.
    pub(super) fn has_panel(&self) -> bool {
        !self.at_home() && (self.loading || !self.groups.is_empty())
    }

    /// What the panel takes from a page `page` wide.
    pub(super) fn panel_room(&self, page: f32) -> f32 {
        if self.has_panel() {
            side_panel::room(page)
        } else {
            0.0
        }
    }

    /// How many filters are on, the search one of them (the lists aren't).
    pub(super) fn filters_on(&self) -> usize {
        let f = &self.filters;
        f.origins.len() + usize::from(f.installed_only) + usize::from(!f.query.trim().is_empty())
    }

    pub(super) fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters.origins.clear();
        self.filters.installed_only = false;
        self.store_filters();
        self.set_query(String::new(), cx);
        self.scroll.set(0.0);
    }

    pub(super) fn side(
        &mut self,
        page: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.has_panel() || (self.panel_room(page) == 0.0 && !self.panel.is_over(page)) {
            return None;
        }
        let tr = |key: &str| self.shared.tr(key);
        let search = side_panel::search(
            "library-search",
            &self.search,
            tr("library.search"),
            cx,
            |page: &mut Self| &mut page.panel,
            |page, cx| page.set_query(String::new(), cx),
        );
        let lists = side_panel::section(tr("library.lists"), self.lists(cx));
        let clear = button("library-clear-filters", ButtonTheme::Outline)
            .disabled(self.filters_on() == 0)
            .label(tr("library.clear_filters"))
            .on_click(cx.listener(|this: &mut Self, _, _, cx| this.clear_filters(cx)));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(search)
            .child(lists)
            .child(self.order(window, cx))
            .child(side_panel::section(tr("library.view_mode"), self.views(cx)))
            .child(side_panel::section(tr("library.from"), self.origins(cx)))
            .child(div().flex().child(clear));
        self.panel.render(
            "library-panel",
            page,
            content,
            window,
            cx,
            |page: &mut Self| &mut page.panel,
            |page| page.sort_select.close(),
        )
    }

    fn order(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let options =
            SORTS.map(|(sort, key)| SelectOption::new(sort.as_str(), self.shared.tr(key)));
        let select = self.sort_select.render(
            "library-sort",
            &options,
            self.filters.sort_by.as_str(),
            true,
            window,
            cx,
            |page: &mut Self| &mut page.sort_select,
            |page: &mut Self, value, _, cx| {
                page.filters.sort_by = SortBy::parse(&value);
                crate::app::storage_set("library-sort-by", &value);
                page.filters_changed(true, false);
                cx.notify();
            },
        );
        let for_you = (self.filters.sort_by == SortBy::ForYou).then(|| {
            div()
                .text_size(px(theme::HINT_SIZE))
                .text_color(hex(theme::SUBTLE))
                .child(self.shared.tr("library.for_you_hint"))
        });
        // the custom order is dragged on the covers, and undone here
        let custom = self.custom_sort().then(|| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(theme::HINT_SIZE))
                        .text_color(hex(theme::SUBTLE))
                        .child(self.shared.tr("library.custom_hint")),
                )
                .child(
                    button("reset-custom-order", ButtonTheme::Outline)
                        .small(true)
                        .disabled(!self.can_reset_order)
                        .label(self.shared.tr("library.reset_custom_order"))
                        .on_click(
                            cx.listener(|this: &mut Self, _, _, cx| this.confirm_reset_order(cx)),
                        ),
                )
        });
        side_panel::section(
            self.shared.tr("library.sort_by"),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(select)
                .children(for_you)
                .children(custom),
        )
        .into_any_element()
    }

    fn views(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let views = VIEWS.map(|(mode, key, glyph)| {
            let open = mode == self.view_choice();
            let color = hex(if open { theme::MUTED } else { theme::BODY });
            focus::keyboard_button(div().id(key))
                .flex_1()
                .py(px(10.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .rounded(px(crate::components::key::CORNER))
                .border_2()
                .border_color(if open {
                    crate::palette::accent()
                } else {
                    hex(theme::BACKGROUND)
                })
                .bg(hex(theme::BACKGROUND))
                .when(!open, |d| d.hover(|s| s.bg(white(0.06))))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.view_choice() != mode {
                        // the grid takes it with the cards (`flush_filters`)
                        this.view_pending = Some(mode);
                        crate::app::storage_set("library-view-mode", mode.as_str());
                        this.filters_changed(false, false);
                        cx.notify();
                    }
                }))
                .child(svg().path(icon(glyph)).size(px(16.)).text_color(color))
                .child(
                    div()
                        .text_size(px(theme::HINT_SIZE))
                        .text_color(color)
                        .child(self.shared.tr(key)),
                )
        });
        div().flex().gap(px(8.)).children(views).into_any_element()
    }

    fn origins(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let origins = data::Origin::ALL.map(|origin| {
            let games = self.groups.iter();
            let count = games
                .filter(|group| data::origin(group, &self.stores) == origin)
                .count();
            let name = self.shared.tr(&format!("library.from_{}", origin.id()));
            checkbox(
                SharedString::from(format!("origin-{}", origin.id())),
                self.filters.origins.contains(&origin),
                format!("{name} ({count})"),
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let origins = &mut this.filters.origins;
                if origins.contains(&origin) {
                    origins.retain(|o| *o != origin);
                } else {
                    origins.push(origin);
                }
                this.filters_changed(true, true);
                cx.notify();
            }))
        });
        let installed = checkbox(
            "installed-only",
            self.filters.installed_only,
            self.shared.tr("library.show_installed_only"),
            false,
        )
        .on_click(cx.listener(|this: &mut Self, _, _, cx| {
            this.filters.installed_only = !this.filters.installed_only;
            this.filters_changed(true, true);
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(origins)
            .child(div().pt(px(10.)).child(installed))
            .into_any_element()
    }
}
