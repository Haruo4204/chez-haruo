//! What unlocks are worth: points, a level and trophies, always counted from
//! the unlocks kept here, so none counts twice. Kept by the Steam game's
//! number: they stay when a game is removed from the library.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use hydra_db::{Db, keys};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::achievement_formats::now_ms;
use crate::achievement_store::{StoredUnlock, definition_key};

/// Fewer players than this have a rare achievement (percent).
pub const RARE_BELOW: f64 = 5.0;
const TROPHY_POINTS: i64 = 100;
/// Going from level N to the next takes N times this.
const LEVEL_STEP: i64 = 100;

/// An achievement's points, by the players who have it (percent).
pub fn points(percent: Option<f64>) -> i64 {
    match percent {
        Some(p) if p < RARE_BELOW => 80,
        Some(p) if p < 20.0 => 40,
        Some(p) if p < 50.0 => 20,
        _ => 10,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unlock {
    pub name: String,
    /// Milliseconds since the epoch.
    pub time: i64,
    /// What it was worth when it was seen: Steam's percentages move.
    pub points: i64,
}

/// One game's unlocks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Progress {
    pub title: String,
    pub total: usize,
    pub unlocks: Vec<Unlock>,
    /// When everything was unlocked. It stays when the game gets more.
    pub completed_at: Option<i64>,
}

impl Progress {
    /// Adds the unlocks that aren't there yet and are in the game's list:
    /// their points together, and whether they complete the game.
    pub fn add(
        &mut self,
        unlocks: &[StoredUnlock],
        definitions: &[Value],
        now: i64,
    ) -> (i64, bool) {
        let worth: HashMap<String, i64> = definitions
            .iter()
            .map(|d| {
                let points = d.get("points").and_then(Value::as_i64);
                (definition_key(d), points.unwrap_or(points_of_unknown()))
            })
            .collect();
        let mut known: HashSet<String> = self.unlocks.iter().map(|u| u.name.clone()).collect();
        let mut earned = 0;
        for unlock in unlocks {
            let name = unlock.name.to_uppercase();
            let Some(points) = worth.get(&name) else {
                continue;
            };
            if !known.insert(name.clone()) {
                continue;
            }
            earned += points;
            self.unlocks.push(Unlock {
                name,
                time: if unlock.unlock_time > 0 {
                    unlock.unlock_time
                } else {
                    now
                },
                points: *points,
            });
        }
        self.total = worth.len();
        let complete = !worth.is_empty() && worth.keys().all(|name| known.contains(name));
        let trophy = complete && self.completed_at.is_none();
        if trophy {
            self.completed_at = Some(now);
        }
        (earned, trophy)
    }

    /// Everything the game brought, its trophy included.
    pub fn points(&self) -> i64 {
        let trophy = if self.completed_at.is_some() {
            TROPHY_POINTS
        } else {
            0
        };
        self.unlocks.iter().map(|u| u.points).sum::<i64>() + trophy
    }
}

fn points_of_unknown() -> i64 {
    points(None)
}

/// Everything earned so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub points: i64,
    pub unlocked: usize,
    pub trophies: usize,
    pub level: i64,
    /// Points since this level began, and how many it takes.
    pub into: i64,
    pub needed: i64,
}

pub fn summarize<'a>(games: impl IntoIterator<Item = &'a Progress>) -> Summary {
    let mut summary = Summary::default();
    for game in games {
        summary.points += game.points();
        summary.unlocked += game.unlocks.len();
        summary.trophies += usize::from(game.completed_at.is_some());
    }
    (summary.level, summary.into, summary.needed) = level(summary.points);
    summary
}

/// The level at `points`, the points into it and what it takes.
fn level(points: i64) -> (i64, i64, i64) {
    let (mut level, mut left) = (1, points.max(0));
    while left >= level * LEVEL_STEP {
        left -= level * LEVEL_STEP;
        level += 1;
    }
    (level, left, level * LEVEL_STEP)
}

pub fn summary(db: &Db) -> Summary {
    let games: Vec<Progress> = db.values(keys::ACHIEVEMENT_PROGRESS).unwrap_or_default();
    summarize(&games)
}

pub fn progress(db: &Db, app_id: &str) -> Option<Progress> {
    db.get_in(keys::ACHIEVEMENT_PROGRESS, app_id)
}

/// The game's kept unlocks, as the watcher holds them.
pub fn unlocks(db: &Db, app_id: &str) -> Vec<StoredUnlock> {
    progress(db, app_id)
        .map(|progress| {
            progress
                .unlocks
                .into_iter()
                .map(|u| StoredUnlock::new(u.name, u.time))
                .collect()
        })
        .unwrap_or_default()
}

/// What a write brought.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Earned {
    pub points: i64,
    pub trophy: bool,
    /// The new level, when it is one.
    pub level: Option<i64>,
}

/// Keeps a game's unlocks.
pub fn record(
    db: &Db,
    app_id: &str,
    title: &str,
    unlocks: &[StoredUnlock],
    definitions: &[Value],
) -> Result<Earned, hydra_db::Error> {
    static WRITES: Mutex<()> = Mutex::new(());
    let _one = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let before = progress(db, app_id);
    let mut next = before.clone().unwrap_or_default();
    let (points, trophy) = next.add(unlocks, definitions, now_ms());
    if next.unlocks.is_empty() || before.as_ref() == Some(&next) {
        return Ok(Earned::default());
    }
    next.title = title.to_string();
    let level = summary(db).level;
    db.put_in(keys::ACHIEVEMENT_PROGRESS, app_id, &next)?;
    let now = summary(db).level;
    Ok(Earned {
        points,
        trophy,
        level: (now > level).then_some(now),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list(names: &[(&str, i64)]) -> Vec<Value> {
        names
            .iter()
            .map(|(name, points)| json!({"name": name, "points": points}))
            .collect()
    }

    #[test]
    fn rarer_is_worth_more() {
        let of = |p: f64| points(Some(p));
        assert_eq!([of(100.0), of(50.0), of(49.9)], [10, 10, 20]);
        assert_eq!([of(20.0), of(19.9), of(5.0), of(4.9)], [20, 40, 40, 80]);
        assert_eq!(points(None), 10);
    }

    #[test]
    fn levels_take_more_and_more() {
        assert_eq!(level(0), (1, 0, 100));
        assert_eq!(level(99), (1, 99, 100));
        assert_eq!(level(100), (2, 0, 200));
        assert_eq!(level(299), (2, 199, 200));
        assert_eq!(level(300), (3, 0, 300));
    }

    #[test]
    fn nothing_counts_twice() {
        let two = list(&[("One", 10), ("Two", 80)]);
        let mut game = Progress::default();
        let one = StoredUnlock::new("one", 5);
        assert_eq!(game.add(&[one.clone(), one.clone()], &two, 9), (10, false));
        assert_eq!(game.add(&[one.clone()], &two, 9), (0, false));
        // not in the game's list
        assert_eq!(game.add(&[StoredUnlock::new("x", 5)], &two, 9), (0, false));
        assert_eq!(
            game.add(&[StoredUnlock::new("TWO", 0)], &two, 9),
            (80, true)
        );
        assert_eq!(game.unlocks[1].time, 9);
        assert_eq!(game.add(&[one], &two, 10), (0, false));
        assert_eq!(summarize([&game]).points, 190);
        assert_eq!(summarize([&game]).trophies, 1);
        // new achievements, other percentages: nothing earned is lost
        let more = list(&[("One", 80), ("Two", 10), ("Three", 10)]);
        assert_eq!(game.add(&[], &more, 11), (0, false));
        assert_eq!(game.total, 3);
        assert_eq!(summarize([&game]).points, 190);
    }

    #[test]
    fn unlocks_stay_without_their_file() {
        let folder = std::env::temp_dir().join(format!("chez-rewards-{}", uuid::Uuid::new_v4()));
        let two = list(&[("One", 60), ("Two", 60)]);
        {
            let db = Db::open(&folder).unwrap();
            let earned = record(&db, "7", "Game", &[StoredUnlock::new("One", 5)], &two).unwrap();
            assert_eq!(
                earned,
                Earned {
                    points: 60,
                    trophy: false,
                    level: None
                }
            );
            let earned = record(&db, "7", "Game", &[StoredUnlock::new("Two", 6)], &two).unwrap();
            assert_eq!(
                earned,
                Earned {
                    points: 60,
                    trophy: true,
                    level: Some(2)
                }
            );
        }
        {
            let db = Db::open(&folder).unwrap();
            // the file is gone: nothing new, nothing lost
            assert_eq!(
                record(&db, "7", "Game", &[], &two).unwrap(),
                Earned::default()
            );
            assert_eq!(unlocks(&db, "7").len(), 2);
            assert_eq!(summary(&db).points, 220);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
