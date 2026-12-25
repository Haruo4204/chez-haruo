//! The "For you" order on the page: worked out when the library loads and
//! kept once the covers were seen, so nothing jumps under the pointer. New
//! games find their place in it; the rest moves at the next start.

use hydra_core::for_you::{self, Group};

use super::*;

impl LibraryPage {
    /// The library was read: its order, or the games that are new to it.
    pub(super) fn order_for_you(&mut self) {
        let fresh = for_you::arrange(self.groups.iter().map(Rc::as_ref), crate::app::now_ms());
        self.for_you = if self.for_you_shown {
            for_you::keep(&self.for_you, fresh)
        } else {
            fresh
        };
    }

    /// The covers are on screen in this order.
    pub(super) fn for_you_seen(&mut self) {
        if !self.for_you_shown
            && !self.loading
            && !self.at_home()
            && !self.shown.is_empty()
            && self.filters.sort_by == SortBy::ForYou
        {
            self.for_you_shown = true;
        }
    }

    fn for_you_places(&self) -> HashMap<&str, (usize, Group)> {
        let places = self.for_you.iter().enumerate();
        places
            .map(|(at, place)| (place.key.as_str(), (at, place.group)))
            .collect()
    }

    pub(super) fn sort_for_you(&self, mut cards: Vec<Rc<Presentation>>) -> Vec<Rc<Presentation>> {
        let places = self.for_you_places();
        // a card it doesn't know (a hidden game) goes last
        cards.sort_by_cached_key(|card| {
            places
                .get(card.game.identity_key().as_str())
                .map_or(usize::MAX, |(at, _)| *at)
        });
        cards
    }

    /// The group each of these cards stands in.
    pub(super) fn for_you_groups(&self, cards: &[Rc<Presentation>]) -> Vec<Group> {
        let places = self.for_you_places();
        cards
            .iter()
            .map(|card| {
                places
                    .get(card.game.identity_key().as_str())
                    .map_or(Group::Everything, |(_, group)| *group)
            })
            .collect()
    }
}
