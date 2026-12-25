//! The library's "For you" order: the games on this PC in a few named groups,
//! then the others.
//!
//! Nothing here reads a clock or the database: the time comes in, so the same
//! library at the same moment always gives the same order.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::library::{LibraryGame, Presentation, compare_titles, parse_iso_millis};

const DAY: i64 = 24 * 60 * 60 * 1000;
const HOUR: f64 = 60.0 * 60.0 * 1000.0;

/// Played this lately: "Playing now".
const PLAYING_DAYS: i64 = 14;
/// Added this lately and played less than `BARELY_HOURS`: "New here".
const NEW_DAYS: i64 = 30;
const BARELY_HOURS: f64 = 2.0;
/// The games that came in with the library itself aren't new.
const FIRST_DAY: i64 = DAY;
/// This much play is a regular, until a break of `REGULAR_BREAK_DAYS`; the
/// biggest ones stay longer.
const REGULAR_HOURS: f64 = 10.0;
const REGULAR_BREAK_DAYS: i64 = 180;
const BIG_HOURS: f64 = 100.0;
const BIG_BREAK_DAYS: i64 = 365;
/// This much play and this long away: "Pick it back up".
const REAL_HOURS: f64 = 2.0;
const DROPPED_DAYS: i64 = 60;

/// How fast a game's play counts for less, and the part that never fades.
const HALF_LIFE_DAYS: f64 = 60.0;
const NEVER_FADES: f64 = 0.25;

/// Fewer installed games than this stand in one group.
pub const FEW_GAMES: usize = 8;

/// The groups, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    PlayingNow,
    NewHere,
    Regulars,
    PickBackUp,
    Everything,
    /// Not on this PC.
    Away,
}

/// A card's place in the order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// `shop:objectId` of the card.
    pub key: String,
    pub group: Group,
}

/// What the order reads of a game.
struct Facts {
    hours: f64,
    /// Milliseconds since it was played; `None` when that isn't known.
    since: Option<i64>,
    /// When it came to this PC, as far as that is known.
    added: Option<i64>,
    favorite: bool,
    installed: bool,
}

/// A date that can be true. One a little ahead is a clock that was set right
/// since; one further ahead says nothing.
fn believable(at: i64, now: i64) -> Option<i64> {
    (at > 0 && at <= now + DAY).then_some(at.min(now))
}

/// When the game's finished download began.
fn downloaded(game: &LibraryGame) -> Option<i64> {
    let download = game.download()?;
    let done = download.get("progress").and_then(Value::as_f64) >= Some(1.0);
    let at = download.get("timestamp").and_then(Value::as_f64)?;
    done.then_some(at as i64)
}

fn facts(card: &Presentation, now: i64) -> Facts {
    let date = |key: &str| card.game.str(key).and_then(parse_iso_millis);
    let hours = card.game.displayed_play_time() / HOUR;
    Facts {
        hours: if hours.is_finite() { hours } else { 0.0 },
        since: date("lastTimePlayed")
            .and_then(|at| believable(at, now))
            .map(|at| now - at),
        added: card
            .members
            .iter()
            .filter_map(downloaded)
            .chain(date("addedToLibraryAt"))
            .filter_map(|at| believable(at, now))
            .max(),
        favorite: card.game.flag("favorite"),
        installed: card.game.is_playable(),
    }
}

/// How much a game matters now: its hours, each one counting for less than
/// the one before, faded by the time since it was played.
pub fn score(hours: f64, since: Option<i64>) -> f64 {
    let kept = since.map_or(0.0, |ms| {
        0.5f64.powf(ms.max(0) as f64 / DAY as f64 / HALF_LIFE_DAYS)
    });
    hours.max(0.0).ln_1p() * (NEVER_FADES + (1.0 - NEVER_FADES) * kept)
}

fn group_of(game: &Facts, library_began: Option<i64>, now: i64) -> Group {
    if !game.installed {
        return Group::Away;
    }
    let within = |days: i64| game.since.is_some_and(|ms| ms <= days * DAY);
    if within(PLAYING_DAYS) {
        return Group::PlayingNow;
    }
    let new = game.added.is_some_and(|at| {
        now - at <= NEW_DAYS * DAY && library_began.is_some_and(|began| at - began > FIRST_DAY)
    });
    if new && game.hours < BARELY_HOURS {
        return Group::NewHere;
    }
    // hours without a date: a regular, as nothing says it was dropped
    let regular = game.hours >= REGULAR_HOURS
        && (game.since.is_none()
            || within(REGULAR_BREAK_DAYS)
            || (game.hours >= BIG_HOURS && within(BIG_BREAK_DAYS)));
    if regular {
        return Group::Regulars;
    }
    if game.hours >= REAL_HOURS && game.since.is_some() && !within(DROPPED_DAYS) {
        return Group::PickBackUp;
    }
    Group::Everything
}

fn compare(group: Group, a: &Facts, b: &Facts) -> Ordering {
    let most = |a: f64, b: f64| b.total_cmp(&a);
    let favorites = b.favorite.cmp(&a.favorite);
    favorites.then_with(|| match group {
        Group::PlayingNow => a.since.cmp(&b.since),
        Group::NewHere => b.added.cmp(&a.added),
        Group::Regulars | Group::PickBackUp => {
            most(score(a.hours, a.since), score(b.hours, b.since))
        }
        Group::Away => most(a.hours, b.hours),
        Group::Everything => Ordering::Equal,
    })
}

/// Every card once, in its place.
pub fn arrange<'a>(cards: impl IntoIterator<Item = &'a Presentation>, now: i64) -> Vec<Place> {
    let mut seen = HashSet::new();
    let read: Vec<(&Presentation, String, Facts)> = cards
        .into_iter()
        .map(|card| (card, card.game.identity_key(), facts(card, now)))
        .filter(|(_, key, _)| seen.insert(key.clone()))
        .collect();
    let began = read
        .iter()
        .filter_map(|(card, ..)| {
            let at = card
                .game
                .str("addedToLibraryAt")
                .and_then(parse_iso_millis)?;
            believable(at, now)
        })
        .min();
    let mut placed: Vec<(Group, &Presentation, String, Facts)> = read
        .into_iter()
        .map(|(card, key, facts)| (group_of(&facts, began, now), card, key, facts))
        .collect();
    placed.sort_by(|(ga, a, ka, fa), (gb, b, kb, fb)| {
        ga.cmp(gb)
            .then_with(|| compare(*ga, fa, fb))
            .then_with(|| compare_titles(a.game.title(), b.game.title()))
            .then_with(|| ka.cmp(kb))
    });
    placed
        .into_iter()
        .map(|(group, _, key, _)| Place { key, group })
        .collect()
}

/// `fresh` with the games of `kept` left where they were: only a new game, or
/// one that was installed or removed since, takes a new place, behind the game
/// it follows in `fresh`.
pub fn keep(kept: &[Place], fresh: Vec<Place>) -> Vec<Place> {
    let now: HashMap<&str, Group> = fresh.iter().map(|p| (p.key.as_str(), p.group)).collect();
    let mut order: Vec<Place> = kept
        .iter()
        .filter(|place| {
            now.get(place.key.as_str())
                .is_some_and(|group| (*group == Group::Away) == (place.group == Group::Away))
        })
        .cloned()
        .collect();
    let stayed: HashMap<String, Group> = order.iter().map(|p| (p.key.clone(), p.group)).collect();
    // the game before in the same group, placed by now
    let mut before: Option<Place> = None;
    for place in fresh {
        if let Some(old) = stayed.get(&place.key) {
            // one that changed its group leads nobody in the new one
            if *old == place.group {
                before = Some(place);
            }
            continue;
        }
        let behind = before
            .take()
            .filter(|p| p.group == place.group)
            .and_then(|p| order.iter().position(|o| o.key == p.key))
            .map(|at| at + 1);
        let at = behind.unwrap_or_else(|| {
            order
                .iter()
                .position(|o| o.group >= place.group)
                .unwrap_or(order.len())
        });
        order.insert(at, place.clone());
        before = Some(place);
    }
    order
}

/// The groups to show over cards in this order, each with its number of
/// cards. The installed games stand together, as `None`, when they are few or
/// all of one kind.
pub fn headings(groups: &[Group]) -> Vec<(Option<Group>, usize)> {
    let here = groups.iter().filter(|g| **g != Group::Away).count();
    let mut out: Vec<(Option<Group>, usize)> = Vec::new();
    for group in groups {
        match out.last_mut() {
            Some((last, count)) if *last == Some(*group) => *count += 1,
            _ => out.push((Some(*group), 1)),
        }
    }
    let kinds = out.iter().filter(|(g, _)| *g != Some(Group::Away)).count();
    if here > 0 && (here < FEW_GAMES || kinds < 2) {
        out.retain(|(g, _)| *g == Some(Group::Away));
        out.insert(0, (None, here));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2026-12-25T00:00:00Z
    const NOW: i64 = 1_798_156_800_000;

    /// The stored date format.
    fn iso(ms: i64) -> String {
        let days = ms.div_euclid(DAY);
        let rest = ms.rem_euclid(DAY) / 1000;
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
            rest / 3600,
            rest / 60 % 60,
            rest % 60
        )
    }

    struct Made(Value);

    fn game(title: &str) -> Made {
        Made(json!({
            "shop": "steam", "objectId": title, "title": title,
            "executablePath": "C:/Games/x.exe",
            "addedToLibraryAt": iso(NOW - 900 * DAY),
        }))
    }

    impl Made {
        fn set(mut self, key: &str, value: Value) -> Self {
            self.0[key] = value;
            self
        }
        fn hours(self, hours: f64) -> Self {
            self.set("playTimeInMilliseconds", json!(hours * HOUR))
        }
        fn played(self, days: i64) -> Self {
            self.set("lastTimePlayed", json!(iso(NOW - days * DAY)))
        }
        fn added(self, days: i64) -> Self {
            self.set("addedToLibraryAt", json!(iso(NOW - days * DAY)))
        }
        fn favorite(self) -> Self {
            self.set("favorite", json!(true))
        }
        fn away(self) -> Self {
            self.set("executablePath", Value::Null)
        }
        fn card(self) -> Presentation {
            let game = LibraryGame(std::sync::Arc::new(self.0.as_object().unwrap().clone()));
            crate::library::group_library_games(&[game], &[]).remove(0)
        }
    }

    fn arranged(games: Vec<Made>) -> Vec<(String, Group)> {
        let cards: Vec<Presentation> = games.into_iter().map(Made::card).collect();
        arrange(&cards, NOW)
            .into_iter()
            .map(|p| (p.key.trim_start_matches("steam:").to_string(), p.group))
            .collect()
    }

    fn names(places: &[(String, Group)]) -> Vec<&str> {
        places.iter().map(|(name, _)| name.as_str()).collect()
    }

    fn group(made: Made) -> Group {
        // beside an old game, so the library has a past
        let places = arranged(vec![made, game("~old")]);
        places.iter().find(|(name, _)| name != "~old").unwrap().1
    }

    #[test]
    fn the_test_dates_are_read_back() {
        assert_eq!(iso(NOW), "2026-12-25T00:00:00.000Z");
        assert_eq!(
            parse_iso_millis(&iso(NOW - 301 * DAY)),
            Some(NOW - 301 * DAY)
        );
    }

    #[test]
    fn each_game_is_in_the_first_group_that_fits() {
        assert_eq!(group(game("a").hours(500.0).played(13)), Group::PlayingNow);
        // new and played this week: playing
        assert_eq!(
            group(game("a").added(3).hours(1.0).played(1)),
            Group::PlayingNow
        );
        assert_eq!(group(game("a").added(3)), Group::NewHere);
        assert_eq!(
            group(game("a").added(20).hours(1.5).played(16)),
            Group::NewHere
        );
        assert_eq!(group(game("a").added(40)), Group::Everything);
        assert_eq!(group(game("a").hours(40.0).played(90)), Group::Regulars);
        assert_eq!(group(game("a").hours(400.0).played(300)), Group::Regulars);
        assert_eq!(group(game("a").hours(40.0).played(300)), Group::PickBackUp);
        assert_eq!(group(game("a").hours(400.0).played(800)), Group::PickBackUp);
        assert_eq!(group(game("a").hours(5.0).played(30)), Group::Everything);
        assert_eq!(group(game("a").hours(0.5).played(300)), Group::Everything);
        assert_eq!(group(game("a").added(1).away()), Group::Away);
    }

    #[test]
    fn every_game_appears_exactly_once() {
        let mut games = Vec::new();
        let mut expected = Vec::new();
        for i in 0..200i64 {
            let mut made = game(&format!("g{i:03}"));
            if i % 3 != 0 {
                made = made.hours((i * 7 % 300) as f64).played(i * 5 % 900);
            }
            if i % 4 == 0 {
                made = made.away();
            }
            if i % 5 == 0 {
                made = made.favorite();
            }
            if i % 7 == 0 {
                made = made.added(i % 60);
            }
            expected.push(format!("g{i:03}"));
            games.push(made);
        }
        let places = arranged(games);
        let mut found: Vec<String> = places.iter().map(|(name, _)| name.clone()).collect();
        found.sort();
        assert_eq!(found, expected);
        // the groups follow each other, none comes back
        assert!(places.windows(2).all(|w| w[0].1 <= w[1].1));
    }

    #[test]
    fn a_card_given_twice_is_placed_once() {
        assert_eq!(arranged(vec![game("a"), game("a")]).len(), 1);
    }

    #[test]
    fn recent_play_beats_old_hours_but_old_hours_still_count() {
        let days = |n: i64| Some(n * DAY);
        assert!(score(20.0, days(20)) > score(500.0, days(1500)));
        assert!(score(500.0, days(1500)) > score(3.0, days(90)));
        assert!(score(500.0, days(1500)) > score(500.0, days(3000)) * 0.99);
        let places = arranged(vec![
            game("old love").hours(120.0).played(360),
            game("this month").hours(20.0).played(20),
        ]);
        assert_eq!(names(&places), ["this month", "old love"]);
    }

    #[test]
    fn groups_have_their_own_order() {
        let places = arranged(vec![
            game("b").hours(90.0).played(9),
            game("a").hours(1.0).played(2),
            game("new").added(9),
            game("newer").added(2),
            game("z"),
            game("Y"),
            game("x"),
            game("gone, little").hours(2.0).away(),
            game("gone, much").hours(50.0).away(),
        ]);
        assert_eq!(
            names(&places),
            [
                "a",
                "b",
                "newer",
                "new",
                "x",
                "Y",
                "z",
                "gone, much",
                "gone, little"
            ]
        );
    }

    #[test]
    fn favorites_lead_their_group_and_stay_in_it() {
        let places = arranged(vec![
            game("a"),
            game("z").favorite(),
            game("now").hours(1.0).played(1),
            game("now, liked").hours(1.0).played(9).favorite(),
            game("gone").hours(50.0).away(),
            game("gone, liked").away().favorite(),
        ]);
        assert_eq!(
            names(&places),
            ["now, liked", "now", "z", "a", "gone, liked", "gone"]
        );
    }

    #[test]
    fn a_library_added_today_isnt_all_new() {
        let places = arranged(vec![game("a").added(0), game("b").added(0)]);
        assert!(places.iter().all(|(_, group)| *group == Group::Everything));
        // what comes later is
        let places = arranged(vec![game("a").added(5), game("b").added(0)]);
        assert_eq!(places[0], ("b".to_string(), Group::NewHere));
    }

    #[test]
    fn a_finished_download_is_when_an_old_game_came_back() {
        let download =
            |progress: f64| json!({ "progress": progress, "timestamp": (NOW - 2 * DAY) as f64 });
        let made = |progress| game("a").set("download", download(progress));
        assert_eq!(group(made(1.0)), Group::NewHere);
        assert_eq!(group(made(0.4)), Group::Everything);
    }

    #[test]
    fn missing_dates_are_not_made_up() {
        let bare = || game("a").set("addedToLibraryAt", Value::Null);
        assert_eq!(group(bare()), Group::Everything);
        assert_eq!(group(bare().hours(30.0)), Group::Regulars);
        assert_eq!(group(bare().hours(5.0)), Group::Everything);
        assert_eq!(
            group(bare().set("lastTimePlayed", json!("yesterday"))),
            Group::Everything
        );
        // no dates at all
        let bare = game("a").set("addedToLibraryAt", Value::Null);
        assert_eq!(arranged(vec![bare])[0].1, Group::Everything);
    }

    #[test]
    fn a_date_ahead_of_the_clock_says_nothing() {
        // hours ahead: another time zone or a clock put right
        assert_eq!(
            group(
                game("a")
                    .hours(1.0)
                    .set("lastTimePlayed", json!(iso(NOW + DAY / 2)))
            ),
            Group::PlayingNow
        );
        assert_eq!(group(game("a").hours(1.0).played(-400)), Group::Everything);
        assert_eq!(group(game("a").added(-400)), Group::Everything);
        // the PC's clock is years behind: every game is still there
        let cards: Vec<Presentation> = vec![game("a").played(1).card(), game("b").card()];
        assert_eq!(arrange(&cards, 0).len(), 2);
        assert_eq!(arrange(&cards, -DAY).len(), 2);
    }

    fn place(key: &str, group: Group) -> Place {
        Place {
            key: key.into(),
            group,
        }
    }

    #[test]
    fn an_order_in_use_only_takes_in_new_games() {
        use Group::*;
        let kept = vec![
            place("a", PlayingNow),
            place("m", Everything),
            place("p", Everything),
            place("gone", Everything),
            place("far", Away),
        ];
        // p was played, far was installed, "gone" was deleted, three are new
        let fresh = vec![
            place("p", PlayingNow),
            place("a", PlayingNow),
            place("far", NewHere),
            place("b", Everything),
            place("m", Everything),
            place("n", Everything),
            place("q", Away),
        ];
        let order = keep(&kept, fresh.clone());
        assert_eq!(
            order,
            vec![
                place("a", PlayingNow),
                place("far", NewHere),
                place("b", Everything),
                place("m", Everything),
                place("n", Everything),
                place("p", Everything),
                place("q", Away),
            ]
        );
        // the same library again changes nothing
        assert_eq!(keep(&order, fresh.clone()), order);
        // and the first time there is nothing to keep
        assert_eq!(keep(&[], fresh.clone()), fresh);
    }

    #[test]
    fn few_games_stand_together() {
        use Group::*;
        let mut groups = vec![PlayingNow, PlayingNow, Regulars, Everything, Away, Away];
        assert_eq!(headings(&groups), vec![(None, 4), (Some(Away), 2)]);
        groups.splice(3..3, [Everything; 4]);
        assert_eq!(
            headings(&groups),
            vec![
                (Some(PlayingNow), 2),
                (Some(Regulars), 1),
                (Some(Everything), 5),
                (Some(Away), 2)
            ]
        );
        // many, all of one kind
        assert_eq!(headings(&[Everything; 20]), vec![(None, 20)]);
        assert_eq!(headings(&[Away; 3]), vec![(Some(Away), 3)]);
        assert_eq!(headings(&[]), vec![]);
    }
}
