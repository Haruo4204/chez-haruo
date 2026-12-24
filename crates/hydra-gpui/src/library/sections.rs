//! The covers in two parts: the installed games, then the others in gray,
//! each under its heading. Each part starts on a row of its own, so the last
//! row of the installed games can have empty cells: a card's `index` in the
//! shown list and its `cell` in the grid differ after them.

use super::*;

/// Over each part.
pub(super) const HEADING: f32 = 56.0;

/// The installed ones first, both parts in their order, and how many are
/// installed: 0 when there is only one part.
pub(super) fn part<T>(all: Vec<T>, installed: impl Fn(&T) -> bool) -> (Vec<T>, usize) {
    let (mut here, away): (Vec<T>, Vec<T>) = all.into_iter().partition(installed);
    let count = if away.is_empty() { 0 } else { here.len() };
    here.extend(away);
    (here, count)
}

pub(super) fn rows(count: usize, installed: usize, columns: usize) -> usize {
    installed.div_ceil(columns) + (count - installed.min(count)).div_ceil(columns)
}

impl Grid {
    /// The rows of the installed games.
    fn first_rows(&self) -> usize {
        self.installed.div_ceil(self.columns)
    }

    /// The cell card `index` stands in.
    pub(super) fn cell(&self, index: usize) -> usize {
        if index < self.installed {
            index
        } else {
            self.first_rows() * self.columns + index - self.installed
        }
    }

    /// The card in a cell, of `count`.
    pub(super) fn index_at(&self, cell: usize, count: usize) -> Option<usize> {
        let second = self.first_rows() * self.columns;
        let index = if cell < second {
            (cell < self.installed).then_some(cell)?
        } else {
            self.installed + cell - second
        };
        (index < count).then_some(index)
    }

    /// Where a row starts in the scrolled content.
    pub(super) fn row_top(&self, row: usize) -> f32 {
        let between = if self.installed > 0 && row >= self.first_rows() {
            HEADING
        } else {
            0.0
        };
        self.lead + 4.0 + row as f32 * self.row_step + between
    }

    /// The row at `y` in the scrolled content; none over a heading.
    pub(super) fn row_at(&self, y: f32) -> Option<usize> {
        let first = self.first_rows();
        let second = self.row_top(first);
        let (from, start) = if self.installed > 0 && y >= second {
            (first, second)
        } else {
            (0, self.lead + 4.0)
        };
        let row = ((y - start) / self.row_step).floor();
        if row < 0.0 {
            return None;
        }
        let row = from + row as usize;
        (from > 0 || self.installed == 0 || row < first).then_some(row)
    }

    /// The first row on screen and how many: one more than needed around the
    /// second heading.
    pub(super) fn rows_in_view(&self, offset: f32) -> (i64, i64) {
        let (heading, more) = if self.installed > 0 {
            (HEADING, 1)
        } else {
            (0.0, 0)
        };
        let first = ((offset - 4.0 - self.lead - heading) / self.row_step).floor() as i64;
        (
            first,
            (self.viewport / self.row_step).ceil() as i64 + 1 + more,
        )
    }
}

impl LibraryPage {
    /// The headings and where they stand; none when there is one part.
    pub(super) fn section_headings(&self, grid: &Grid) -> Vec<(f32, gpui::Div)> {
        if grid.installed == 0 {
            return Vec::new();
        }
        let heading = |key: &str, count: usize| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .font_family(theme::PIXEL)
                .font_features(theme::pixel_features())
                .text_size(px(22.))
                .line_height(px(26.))
                .child(
                    div()
                        .text_color(hex(theme::MUTED))
                        .child(self.shared.tr(key)),
                )
                .child(
                    div()
                        .text_color(hex(theme::SUBTLE))
                        .child(count.to_string()),
                )
        };
        let up = HEADING - 10.0;
        vec![
            (
                grid.row_top(0) - up,
                heading("library.installed_games", grid.installed),
            ),
            (
                grid.row_top(grid.first_rows()) - up,
                heading(
                    "library.not_installed_games",
                    self.shown.len() - grid.installed,
                ),
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(installed: usize, count: usize) -> Grid {
        Grid {
            columns: 5,
            card_w: 190.0,
            card_h: 285.0,
            row_step: 349.0,
            lead: 100.0,
            installed,
            home: None,
            rows: rows(count, installed, 5),
            total: 0.0,
            viewport: 800.0,
            max_scroll: 0.0,
            overflows: true,
            scroll_x: 0.0,
            scroll_y: 0.0,
            scroll_w: 1000.0,
            scroll_h: 800.0,
            inner_w: 1000.0,
        }
    }

    #[test]
    fn installed_games_come_first_in_their_order() {
        let odd = |n: &i32| n % 2 == 1;
        assert_eq!(part(vec![2, 1, 4, 3], odd), (vec![1, 3, 2, 4], 2));
        // one kind only: nothing to part
        assert_eq!(part(vec![1, 3], odd), (vec![1, 3], 0));
        assert_eq!(part(vec![2, 4], odd), (vec![2, 4], 0));
    }

    #[test]
    fn every_card_is_found_where_it_stands() {
        for (installed, count) in [(0, 12), (7, 20), (5, 6), (1, 2), (10, 31)] {
            let grid = grid(installed, count);
            for index in 0..count {
                let cell = grid.cell(index);
                assert_eq!(grid.index_at(cell, count), Some(index));
                let row = cell / grid.columns;
                assert!(row < grid.rows);
                assert_eq!(grid.row_at(grid.row_top(row) + 1.0), Some(row));
                // on screen when the view starts at it
                let (first, shown) = grid.rows_in_view(grid.row_top(row));
                assert!((first..first + shown).contains(&(row as i64)));
            }
        }
        // seven of ten cells are taken, and the heading isn't a card
        let grid = grid(7, 20);
        assert_eq!(grid.index_at(8, 20), None);
        assert_eq!(grid.row_at(grid.row_top(2) - 10.0), None);
    }
}
