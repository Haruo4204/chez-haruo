//! Which games' programs are gone from the disk (deleted, or on a drive that
//! isn't connected). Looked up off the UI thread: a page asks each time it is
//! drawn, and is drawn again when an answer changes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use hydra_core::library::LibraryGame;

/// How long an answer stands.
const FRESH: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Known {
    answers: HashMap<String, (bool, Instant)>,
    asked: HashSet<String>,
    looking: bool,
    /// Counts the answers that changed.
    changes: u64,
}

thread_local! {
    static KNOWN: RefCell<Known> = RefCell::default();
}

/// The game has a program, and it isn't where it was. UI thread; `false`
/// until the disk answered.
pub fn is_missing(game: &LibraryGame) -> bool {
    let Some(path) = game.executable_path().filter(|path| on_disk(path)) else {
        return false;
    };
    let (missing, look) = KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        let answer = known.answers.get(path).copied();
        if answer.is_none_or(|(_, at)| at.elapsed() > FRESH) {
            known.asked.insert(path.to_string());
        }
        let look = !known.asked.is_empty() && !std::mem::replace(&mut known.looking, true);
        (answer.is_some_and(|(missing, _)| missing), look)
    });
    if look {
        // after this frame: every game it draws has asked by then
        crate::ui_thread::invoke(|_| look_up());
    }
    missing
}

/// Goes up when an answer changes, for what is worked out from them ahead of
/// drawing.
pub fn changes() -> u64 {
    KNOWN.with(|known| known.borrow().changes)
}

/// The user is back in the window, and may have moved a game or connected a
/// drive meanwhile: every answer is looked up again.
pub fn recheck() {
    let look = KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        let paths: Vec<String> = known.answers.keys().cloned().collect();
        known.asked.extend(paths);
        !known.asked.is_empty() && !std::mem::replace(&mut known.looking, true)
    });
    if look {
        look_up();
    }
}

/// The game can be started now.
pub fn can_play(game: &LibraryGame) -> bool {
    game.is_playable() && !is_missing(game)
}

/// A file's path, not a store's address (`steam://…`).
fn on_disk(path: &str) -> bool {
    !path.contains("://") && Path::new(path).is_absolute()
}

fn look_up() {
    let asked = KNOWN.with(|known| std::mem::take(&mut known.borrow_mut().asked));
    crate::ui_thread::spawn(
        "missing-programs",
        move || {
            asked
                .into_iter()
                .map(|path| {
                    // an error other than "not there" (no permission) says nothing
                    let missing = matches!(Path::new(&path).try_exists(), Ok(false));
                    (path, missing)
                })
                .collect::<Vec<_>>()
        },
        |found, cx| {
            let (changed, more) = KNOWN.with(|known| {
                let mut known = known.borrow_mut();
                let mut changed = false;
                for (path, missing) in found {
                    let before = known.answers.insert(path, (missing, Instant::now()));
                    changed |= before.is_some_and(|(b, _)| b) != missing;
                }
                known.changes += u64::from(changed);
                // asked for while the disk answered
                known.looking = !known.asked.is_empty();
                (changed, known.looking)
            });
            if changed {
                cx.refresh_windows();
            }
            if more {
                look_up();
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_can_be_missing() {
        assert!(!on_disk("steam://rungameid/620"));
        assert!(!on_disk("game.exe"));
        #[cfg(windows)]
        assert!(on_disk("C:\\Games\\game.exe"));
    }
}
