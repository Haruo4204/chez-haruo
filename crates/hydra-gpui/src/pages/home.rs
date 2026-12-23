//! The game page's randomizer: walks a shuffled Steam250 list.

use std::cell::RefCell;

use crate::pages::home_data;
use crate::ui_thread;

thread_local! {
    /// The shuffled Steam250 list and position.
    static RANDOM: RefCell<(Vec<(String, String)>, usize)> = const { RefCell::new((Vec::new(), 0)) };
}

/// One step through the shuffled list (reshuffled at its end); `None` while
/// it is empty.
fn advance_random() -> Option<(String, String)> {
    RANDOM.with(|r| {
        let mut r = r.borrow_mut();
        if r.0.is_empty() {
            return None;
        }
        r.1 += 1;
        if r.1 == r.0.len() {
            r.1 = 0;
            r.0 = home_data::shuffled(std::mem::take(&mut r.0));
        }
        r.0.get(r.1).cloned()
    })
}

/// The game page's randomizer: loads the Steam250 list first when it is
/// empty; `done` runs on a later turn of the UI thread.
pub fn next_random_game(
    done: impl FnOnce(Option<(String, String)>, &mut gpui::App) + Send + 'static,
) {
    if RANDOM.with(|r| !r.borrow().0.is_empty()) {
        let game = advance_random();
        ui_thread::invoke(move |cx| done(game, cx));
        return;
    }
    ui_thread::spawn("steam250", home_data::steam250_list, move |list, cx| {
        RANDOM.with(|r| {
            let mut r = r.borrow_mut();
            if r.0.is_empty() {
                *r = (home_data::shuffled(list), 0);
            }
        });
        done(advance_random(), cx);
    });
}
