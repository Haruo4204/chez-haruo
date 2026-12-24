//! What the user chose to see in Discover, kept between visits.

use hydra_core::store_catalogue::{Sort, StoreGame};
use serde::{Deserialize, Serialize};

use crate::app;

const KEPT: &str = "discoverFilters";
const YEAR: i64 = 365 * 24 * 60 * 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub sort: Sort,
    /// The genres a game must have.
    pub with: Vec<u32>,
    /// The genres it must not have.
    pub without: Vec<u32>,
    /// Alone or with others: that genre's number.
    pub players: Option<u32>,
    /// The least rating (percent); 0: any.
    pub rating: u8,
    /// Released in the last so many years; 0: ever.
    pub years: u8,
    pub in_sources: bool,
    pub hide_owned: bool,
}

/// How a genre is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    No,
    With,
    Without,
}

impl Filters {
    pub fn kept() -> Self {
        app::storage_get(KEPT)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn keep(&self) {
        if let Ok(text) = serde_json::to_string(self) {
            app::storage_set(KEPT, &text);
        }
    }

    pub fn chosen(&self, genre: u32) -> Chosen {
        if self.with.contains(&genre) {
            Chosen::With
        } else if self.without.contains(&genre) {
            Chosen::Without
        } else {
            Chosen::No
        }
    }

    /// Pressed: shown, then hidden, then neither.
    pub fn press(&mut self, genre: u32) {
        let was = self.chosen(genre);
        self.drop_genre(genre);
        match was {
            Chosen::No => self.with.push(genre),
            Chosen::With => self.without.push(genre),
            Chosen::Without => {}
        }
    }

    pub fn drop_genre(&mut self, genre: u32) {
        self.with.retain(|g| *g != genre);
        self.without.retain(|g| *g != genre);
    }

    /// Every genre a game must have, the players' too.
    pub fn wanted(&self) -> Vec<u32> {
        let mut tags = self.with.clone();
        tags.extend(self.players);
        tags
    }

    /// Whether something is chosen besides the order.
    pub fn any(&self) -> bool {
        let sort = self.sort;
        *self
            != Self {
                sort,
                ..Self::default()
            }
    }

    /// How many are on.
    pub fn count(&self) -> usize {
        self.with.len()
            + self.without.len()
            + usize::from(self.players.is_some())
            + usize::from(self.rating > 0)
            + usize::from(self.years > 0)
            + usize::from(self.in_sources)
            + usize::from(self.hide_owned)
    }

    /// Forgets all but the order.
    pub fn clear(&mut self) {
        *self = Self {
            sort: self.sort,
            ..Self::default()
        };
    }

    /// Whether the app itself has to leave games out of Steam's list.
    pub fn sifts(&self) -> bool {
        self.rating > 0 || self.years > 0 || self.in_sources || self.hide_owned
    }

    /// Older than the years chosen. `now` in seconds.
    pub fn too_old(&self, game: &StoreGame, now: i64) -> bool {
        self.years > 0
            && game
                .released
                .is_none_or(|at| at < now - i64::from(self.years) * YEAR)
    }

    /// The rating and the years: what Steam can't be asked for.
    pub fn fits(&self, game: &StoreGame, now: i64) -> bool {
        (self.rating == 0 || game.rating.is_some_and(|rating| rating >= self.rating))
            && !self.too_old(game, now)
    }

    /// The genres, for a list that isn't Steam's own.
    pub fn has_genres(&self, game: &StoreGame) -> bool {
        self.wanted().iter().all(|tag| game.tags.contains(tag))
            && !self.without.iter().any(|tag| game.tags.contains(tag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_genre_is_shown_then_hidden_then_neither() {
        let mut filters = Filters::default();
        let states: Vec<Chosen> = (0..3)
            .map(|_| {
                filters.press(19);
                filters.chosen(19)
            })
            .collect();
        assert_eq!(states, [Chosen::With, Chosen::Without, Chosen::No]);
        assert!(!filters.any());
    }

    #[test]
    fn clearing_keeps_the_order() {
        let mut filters = Filters {
            sort: Sort::Newest,
            ..Default::default()
        };
        assert!(!filters.any());
        filters.rating = 80;
        assert!(filters.any() && filters.sifts());
        filters.clear();
        assert_eq!((filters.any(), filters.sort), (false, Sort::Newest));
    }

    #[test]
    fn rating_years_and_genres_leave_games_out() {
        let now = 1_800_000_000;
        let game = StoreGame {
            tags: vec![1667, 4182],
            rating: Some(80),
            released: Some(now - 2 * YEAR),
            ..Default::default()
        };
        let unknown = StoreGame::default();
        let filters = |rating, years| Filters {
            rating,
            years,
            ..Default::default()
        };
        assert!(filters(80, 3).fits(&game, now));
        assert!(!filters(81, 0).fits(&game, now));
        assert!(!filters(0, 1).fits(&game, now));
        // without reviews or a date: only without those filters
        assert!(filters(0, 0).fits(&unknown, now));
        assert!(!filters(70, 0).fits(&unknown, now) && !filters(0, 1).fits(&unknown, now));
        let mut genres = filters(0, 0);
        genres.with = vec![1667];
        genres.players = Some(4182);
        assert!(genres.has_genres(&game));
        genres.without = vec![4182];
        assert!(!genres.has_genres(&game));
    }
}
