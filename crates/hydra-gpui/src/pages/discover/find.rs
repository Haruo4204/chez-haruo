//! Finds the games Discover shows. All of it blocks: call it from a worker.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hydra_core::achievement_catalogue::{exact_match, plain_title};
use hydra_core::store_catalogue::{self as store, Answer, Sort, StoreGame};

use super::filters::Filters;
use crate::{app, search};

/// Enough matches for one press of "Load more".
const ENOUGH: usize = 30;
/// How far one press looks through Steam's list.
const FAR: u64 = 1000;
const CHUNK: u64 = 100;
/// Without anything to leave out, a page is one question.
const PAGE: u64 = 50;
/// "Because you played": how many games it starts from, and shows of each.
const PLAYED: usize = 4;
const LIKE_EACH: usize = 8;

#[derive(Clone)]
pub struct Listed {
    pub game: Arc<StoreGame>,
    pub in_sources: bool,
    /// Won its year.
    pub winner: bool,
}

/// The games the user has.
#[derive(Clone, Default)]
pub struct Owned {
    pub ids: HashSet<u64>,
    /// Those that came from elsewhere, by name.
    pub titles: HashSet<String>,
}

impl Owned {
    /// Reads the library: on the UI thread.
    pub fn read() -> Self {
        let mut owned = Owned::default();
        for group in app::library().iter() {
            match group.catalogue_object_id.parse() {
                Ok(id) if group.catalogue_shop == "steam" => {
                    owned.ids.insert(id);
                }
                _ => {
                    owned
                        .titles
                        .insert(name_key(&plain_title(group.game.title())));
                }
            }
        }
        owned
    }

    pub fn has(&self, game: &StoreGame) -> bool {
        self.ids.contains(&game.id) || self.titles.contains(&name_key(&game.title))
    }
}

fn name_key(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub struct More {
    pub games: Vec<Listed>,
    /// Where the next press goes on.
    pub next: u64,
    pub total: u64,
    pub ended: bool,
}

fn now() -> i64 {
    app::now_ms() / 1000
}

/// The games with whether the user's sources have them.
fn listed(games: Vec<StoreGame>) -> Vec<Listed> {
    let titles: Vec<(String, String)> = games
        .iter()
        .map(|game| (game.id.to_string(), game.title.clone()))
        .collect();
    let have = hydra_core::download_sources::available(&app::db(), &titles);
    games
        .into_iter()
        .map(|game| Listed {
            in_sources: have.contains(&game.id.to_string()),
            game: Arc::new(game),
            winner: false,
        })
        .collect()
}

/// What `filters` leave, the sources aside, of games that Steam already
/// chose by genre.
fn fitting(games: Vec<StoreGame>, filters: &Filters, owned: &Owned) -> Vec<StoreGame> {
    let now = now();
    games
        .into_iter()
        .filter(|game| !search::is_extra(&game.title))
        .filter(|game| filters.fits(game, now))
        .filter(|game| !filters.hide_owned || !owned.has(game))
        .collect()
}

/// `fitting`, with what the sources have.
fn sift(games: Vec<StoreGame>, filters: &Filters, owned: &Owned) -> Vec<Listed> {
    let mut games = listed(fitting(games, filters, owned));
    games.retain(|game| !filters.in_sources || game.in_sources);
    games
}

/// Steam's list from `start` on, until there are enough games to show or it
/// has looked far enough.
pub fn more(filters: &Filters, owned: &Owned, start: u64) -> Result<More, String> {
    let with = filters.wanted();
    let sifts = filters.sifts();
    let chunk = if sifts { CHUNK } else { PAGE };
    let ask = |start| {
        store::list(
            filters.sort,
            &with,
            &filters.without,
            start,
            chunk,
            search::country(),
        )
    };
    let mut out = More {
        games: Vec::new(),
        next: start,
        total: 0,
        ended: false,
    };
    let mut at_once = 1;
    loop {
        let starts: Vec<u64> = (0..at_once).map(|i| out.next + i * chunk).collect();
        let answers: Vec<Result<Arc<Answer>, String>> = std::thread::scope(|scope| {
            let asked: Vec<_> = starts
                .iter()
                .map(|start| scope.spawn(|| ask(*start)))
                .collect();
            asked
                .into_iter()
                .map(|thread| thread.join().unwrap_or_else(|_| Err("stopped".into())))
                .collect()
        });
        for answer in answers {
            let answer = match answer {
                Ok(answer) => answer,
                // what was found stays; the next press asks again
                Err(_) if !out.games.is_empty() => return Ok(out),
                Err(error) => return Err(error),
            };
            out.total = answer.total;
            out.next += answer.read;
            let past = filters.sort == Sort::Newest
                && filters.years > 0
                && answer
                    .games
                    .last()
                    .is_some_and(|game| filters.too_old(game, now()));
            out.games.extend(sift(answer.games.clone(), filters, owned));
            if answer.read < chunk || out.next >= answer.total || past {
                out.ended = true;
                return Ok(out);
            }
        }
        if out.games.len() >= ENOUGH || out.next - start >= FAR {
            return Ok(out);
        }
        at_once = 3;
    }
}

/// Games by name, with the filters. The user's words choose, not the order.
pub fn by_name(words: &str, filters: &Filters, owned: &Owned) -> Result<Vec<Listed>, String> {
    let answer = store::search(words, search::country())?;
    let games = answer.games.iter();
    let games = games.filter(|game| filters.has_genres(game)).cloned();
    Ok(sift(games.collect(), filters, owned))
}

/// The games saved for later.
pub fn saved(filters: &Filters, owned: &Owned) -> Vec<Listed> {
    let games = store::saved(&app::db()).into_iter();
    let games = games.filter(|game| filters.has_genres(game));
    sift(games.collect(), filters, owned)
}

/// A heading and its games.
pub struct Group {
    pub about: About,
    pub games: Vec<Listed>,
}

pub enum About {
    /// Games like one that was played.
    Like(String),
    /// The Game Awards' year, and its winner when Steam doesn't have it.
    Year(i32, Option<&'static str>),
}

/// The Game Awards' games, the last year first.
pub fn awards(filters: &Filters, owned: &Owned) -> Result<Vec<Group>, String> {
    let mut ids: Vec<u64> = store::YEARS
        .iter()
        .flat_map(|year| year.games.iter().copied())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let games: HashMap<u64, StoreGame> = store::by_ids(&ids, search::country())?
        .into_iter()
        .map(|game| (game.id, game))
        .collect();
    let groups = store::YEARS.iter().map(|year| {
        let games = year
            .games
            .iter()
            .filter_map(|id| games.get(id))
            .filter(|game| filters.has_genres(game))
            .cloned()
            .collect();
        let mut games = sift(games, filters, owned);
        for listed in &mut games {
            listed.winner = year.elsewhere.is_none() && listed.game.id == year.games[0];
        }
        Group {
            about: About::Year(year.year, year.elsewhere),
            games,
        }
    });
    Ok(groups.filter(|group| !group.games.is_empty()).collect())
}

/// The most played games (their name and Steam's number when it is known):
/// on the UI thread.
pub fn most_played() -> Vec<(Option<u64>, String)> {
    let library = app::library();
    let mut played: Vec<_> = library
        .iter()
        .map(|group| (group.game.displayed_play_time(), group))
        // half an hour says something about a game
        .filter(|(time, _)| *time >= 30.0 * 60_000.0)
        .collect();
    played.sort_by(|a, b| b.0.total_cmp(&a.0));
    played
        .into_iter()
        // some won't be on Steam
        .take(2 * PLAYED)
        .map(|(_, group)| {
            let id = (group.catalogue_shop == "steam")
                .then(|| group.catalogue_object_id.parse().ok())
                .flatten();
            (id, group.game.title().to_string())
        })
        .collect()
}

/// Games like the most played ones, a game once.
pub fn for_you(
    played: &[(Option<u64>, String)],
    filters: &Filters,
    owned: &Owned,
) -> Result<Vec<Group>, String> {
    let country = search::country();
    let mut groups = Vec::new();
    let mut seen = HashSet::new();
    let mut error = None;
    for (id, title) in played {
        if groups.len() == PLAYED {
            break;
        }
        let like = || -> Result<Option<Vec<StoreGame>>, String> {
            let id = match id {
                Some(id) => *id,
                None => {
                    let title = plain_title(title);
                    let answer = store::search(&title, country)?;
                    let names: Vec<(String, &str)> = answer
                        .games
                        .iter()
                        .map(|game| (game.id.to_string(), game.title.as_str()))
                        .collect();
                    let names = names.iter().map(|(id, name)| (id.as_str(), *name));
                    match exact_match(&title, names).and_then(|id| id.parse().ok()) {
                        Some(id) => id,
                        None => return Ok(None),
                    }
                }
            };
            let Some(game) = store::by_ids(&[id], country)?.pop() else {
                return Ok(None);
            };
            store::like(&game, 60, country).map(Some)
        };
        let games = match like() {
            Ok(Some(games)) => games,
            Ok(None) => continue,
            Err(e) => {
                error = Some(e);
                continue;
            }
        };
        let games = games
            .into_iter()
            .filter(|game| !owned.has(game) && !seen.contains(&game.id))
            .filter(|game| filters.has_genres(game))
            .collect();
        let mut games = sift(games, filters, owned);
        games.truncate(LIKE_EACH);
        seen.extend(games.iter().map(|listed| listed.game.id));
        if !games.is_empty() {
            groups.push(Group {
                about: About::Like(title.clone()),
                games,
            });
        }
    }
    match error {
        Some(error) if groups.is_empty() => Err(error),
        _ => Ok(groups),
    }
}

/// A well liked game the user doesn't have, within the filters.
pub fn surprise(filters: &Filters, owned: &Owned) -> Result<Option<StoreGame>, String> {
    let mut filters = filters.clone();
    filters.rating = filters.rating.max(80);
    filters.hide_owned = true;
    let with = filters.wanted();
    let ask = |start| {
        store::list(
            Sort::Popular,
            &with,
            &filters.without,
            start,
            CHUNK,
            search::country(),
        )
    };
    // among the known ones
    let reach = ask(0)?.total.min(FAR);
    for attempt in 0..5 {
        // the last try is the start of the list, where the most are
        let pages = reach.div_ceil(CHUNK).max(1);
        let page = if attempt == 4 { 0 } else { random() % pages };
        let answer = ask(page * CHUNK)?;
        let known = answer.games.iter().filter(|game| game.reviews >= 100);
        let mut games = fitting(known.cloned().collect(), &filters, owned);
        if filters.in_sources {
            games = listed(games)
                .into_iter()
                .filter(|listed| listed.in_sources)
                .map(|listed| (*listed.game).clone())
                .collect();
        }
        if !games.is_empty() {
            let pick = random() as usize % games.len();
            return Ok(Some(games.swap_remove(pick)));
        }
    }
    Ok(None)
}

fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // each state has new keys
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}
