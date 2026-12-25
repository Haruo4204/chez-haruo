//! The covers in parts, each under its heading: the installed games, then the
//! others in gray; with the "For you" order the installed ones stand in its
//! groups. Each part starts on a row of its own, so its last row can have
//! empty cells: a card's `index` in the shown list and its `cell` in the grid
//! differ after them.

use hydra_core::for_you::{self, Group};

use super::*;

/// Over each part.
pub(super) const HEADING: f32 = 56.0;

/// The groups of the "For you" order, the not installed games one of them.
const MOST: usize = 6;

/// A part's heading: a group of the "For you" order, or (`None`) the
/// installed games together.
type Kind = Option<Group>;

/// The parts the shown cards stand in, in their order; none when the cards
/// need no headings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Parts {
    /// Each part's heading and the index after its last card.
    ends: [(Kind, usize); MOST],
    len: usize,
}

impl Parts {
    fn new(parts: Vec<(Kind, usize)>) -> Self {
        // one part says nothing the page's title doesn't
        if parts.len() < 2 {
            return Parts::default();
        }
        let mut out = Parts::default();
        let mut end = 0;
        for (kind, count) in parts.into_iter().take(MOST) {
            end += count;
            out.ends[out.len] = (kind, end);
            out.len += 1;
        }
        out
    }

    /// The groups of cards in the "For you" order.
    pub(super) fn grouped(groups: &[Group]) -> Self {
        Self::new(for_you::headings(groups))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn ends(&self) -> &[(Kind, usize)] {
        &self.ends[..self.len]
    }

    /// Where each part's cards start and end, and its heading.
    fn spans(&self) -> impl DoubleEndedIterator<Item = (usize, usize, Kind)> + '_ {
        (0..self.len).map(|i| {
            let start = if i == 0 { 0 } else { self.ends[i - 1].1 };
            (start, self.ends[i].1, self.ends[i].0)
        })
    }

    /// Which part card `index` is in.
    pub(super) fn of(&self, index: usize) -> usize {
        self.ends()
            .iter()
            .position(|(_, end)| index < *end)
            .unwrap_or(0)
    }

    /// The space the headings take.
    pub(super) fn room(&self) -> f32 {
        self.len as f32 * HEADING
    }

    pub(super) fn rows(&self, count: usize, columns: usize) -> usize {
        if self.is_empty() {
            return count.div_ceil(columns);
        }
        self.spans()
            .map(|(start, end, _)| (end - start).div_ceil(columns))
            .sum()
    }

    /// The first row and the cards of each part.
    fn starts(&self, columns: usize) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        let mut row = 0;
        self.spans().map(move |(start, end, _)| {
            let first = row;
            row += (end - start).div_ceil(columns);
            (first, start, end)
        })
    }
}

/// The installed ones first, both parts in their order, and the parts.
pub(super) fn part<T>(all: Vec<T>, installed: impl Fn(&T) -> bool) -> (Vec<T>, Parts) {
    let (mut here, away): (Vec<T>, Vec<T>) = all.into_iter().partition(installed);
    let mut parts = vec![(None, here.len()), (Some(Group::Away), away.len())];
    parts.retain(|(_, count)| *count > 0);
    here.extend(away);
    (here, Parts::new(parts))
}

impl Grid {
    /// The cell card `index` stands in.
    pub(super) fn cell(&self, index: usize) -> usize {
        self.parts
            .starts(self.columns)
            .find(|(_, start, end)| (*start..*end).contains(&index))
            .map_or(index, |(row, start, _)| row * self.columns + index - start)
    }

    /// The card in a cell, of `count`.
    pub(super) fn index_at(&self, cell: usize, count: usize) -> Option<usize> {
        let row = cell / self.columns;
        let part = self
            .parts
            .starts(self.columns)
            .filter(|(first, ..)| *first <= row)
            .last();
        let index = match part {
            Some((first, start, end)) => {
                let index = start + cell - first * self.columns;
                (index < end).then_some(index)?
            }
            None => cell,
        };
        (index < count).then_some(index)
    }

    /// Where a row starts in the scrolled content.
    pub(super) fn row_top(&self, row: usize) -> f32 {
        // the first heading is part of the lead
        let headings = self
            .parts
            .starts(self.columns)
            .skip(1)
            .filter(|(first, ..)| *first <= row)
            .count();
        self.lead + 4.0 + row as f32 * self.row_step + headings as f32 * HEADING
    }

    /// The row at `y` in the scrolled content; none over a heading.
    pub(super) fn row_at(&self, y: f32) -> Option<usize> {
        let firsts: Vec<usize> = self
            .parts
            .starts(self.columns)
            .map(|(first, ..)| first)
            .collect();
        let part = firsts
            .iter()
            .rposition(|first| y >= self.row_top(*first))
            .unwrap_or(0);
        let from = firsts.get(part).copied().unwrap_or(0);
        let row = ((y - self.row_top(from)) / self.row_step).floor();
        if row < 0.0 {
            return None;
        }
        let row = from + row as usize;
        firsts
            .get(part + 1)
            .is_none_or(|next| row < *next)
            .then_some(row)
    }

    /// The first row on screen, and how many can be: the headings between
    /// them only leave room for fewer.
    pub(super) fn rows_in_view(&self, offset: f32) -> (i64, i64) {
        let headings = if self.parts.is_empty() { 0.0 } else { HEADING };
        let count = ((self.viewport + headings) / self.row_step).ceil() as i64 + 1;
        let above = ((offset - self.row_top(0)) / self.row_step).floor() as i64;
        if above <= 0 {
            return (above, count);
        }
        // a row starts at or under where it would without headings
        let mut first = above as usize;
        while first > 0 && self.row_top(first) > offset {
            first -= 1;
        }
        (first as i64, count)
    }
}

impl LibraryPage {
    /// The headings and where they stand; none when there is one part.
    pub(super) fn section_headings(&self, grid: &Grid) -> Vec<(f32, gpui::Div)> {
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
        grid.parts
            .starts(grid.columns)
            .zip(grid.parts.spans())
            .map(|((row, start, end), (_, _, kind))| {
                (grid.row_top(row) - up, heading(label(kind), end - start))
            })
            .collect()
    }
}

fn label(kind: Kind) -> &'static str {
    match kind {
        None => "library.installed_games",
        Some(Group::PlayingNow) => "library.group_playing_now",
        Some(Group::NewHere) => "library.group_new_here",
        Some(Group::Regulars) => "library.group_regulars",
        Some(Group::PickBackUp) => "library.group_pick_back_up",
        Some(Group::Everything) => "library.group_everything",
        Some(Group::Away) => "library.not_installed_games",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; MOST] = [
        Some(Group::PlayingNow),
        Some(Group::NewHere),
        Some(Group::Regulars),
        Some(Group::PickBackUp),
        Some(Group::Everything),
        Some(Group::Away),
    ];

    fn grid(counts: &[usize]) -> (Grid, usize) {
        let parts = Parts::new(KINDS.into_iter().zip(counts.iter().copied()).collect());
        let count = counts.iter().sum();
        let grid = Grid {
            columns: 5,
            card_w: 190.0,
            card_h: 285.0,
            row_step: 349.0,
            lead: 100.0,
            parts,
            home: None,
            rows: parts.rows(count, 5),
            total: 0.0,
            viewport: 800.0,
            max_scroll: 0.0,
            overflows: true,
            scroll_x: 0.0,
            scroll_y: 0.0,
            scroll_w: 1000.0,
            scroll_h: 800.0,
            inner_w: 1000.0,
        };
        (grid, count)
    }

    #[test]
    fn installed_games_come_first_in_their_order() {
        let odd = |n: &i32| n % 2 == 1;
        let (cards, parts) = part(vec![2, 1, 4, 3], odd);
        assert_eq!(cards, vec![1, 3, 2, 4]);
        assert_eq!(parts.ends(), [(None, 2), (Some(Group::Away), 4)]);
        assert_eq!((parts.of(1), parts.of(2)), (0, 1));
        // one kind only: nothing to part
        assert_eq!(part(vec![1, 3], odd), (vec![1, 3], Parts::default()));
        assert_eq!(part(vec![2, 4], odd), (vec![2, 4], Parts::default()));
    }

    #[test]
    fn every_card_is_found_where_it_stands() {
        for counts in [
            &[12][..],
            &[7, 13],
            &[5, 1],
            &[1, 1],
            &[10, 21],
            &[3, 1, 8, 5, 40, 11],
            &[1, 1, 1, 1, 1, 1],
        ] {
            let (grid, count) = grid(counts);
            let mut taken = 0;
            for index in 0..count {
                let cell = grid.cell(index);
                assert_eq!(grid.index_at(cell, count), Some(index));
                let row = cell / grid.columns;
                assert!(row < grid.rows);
                assert_eq!(grid.row_at(grid.row_top(row) + 1.0), Some(row));
            }
            for cell in 0..grid.rows * grid.columns {
                taken += usize::from(grid.index_at(cell, count).is_some());
            }
            assert_eq!(taken, count);
        }
        // seven of ten cells are taken, and the heading isn't a card
        let (grid, count) = grid(&[7, 13]);
        assert_eq!(grid.index_at(8, count), None);
        assert_eq!(grid.row_at(grid.row_top(2) - 10.0), None);
        assert_eq!(grid.row_at(10.0), None);
    }

    #[test]
    fn every_row_on_screen_is_drawn() {
        for counts in [&[60][..], &[7, 53], &[3, 1, 8, 5, 40, 11], &[1; 6]] {
            let (grid, _) = grid(counts);
            let end = grid.row_top(grid.rows) as i32;
            for offset in (0..end).step_by(13) {
                let offset = offset as f32;
                let (first, shown) = grid.rows_in_view(offset);
                for row in 0..grid.rows {
                    let top = grid.row_top(row);
                    if top < offset + grid.viewport && top + grid.row_step > offset {
                        assert!((first..first + shown).contains(&(row as i64)));
                    }
                }
            }
        }
    }
}
