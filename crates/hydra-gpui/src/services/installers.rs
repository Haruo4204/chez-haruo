//! The user's own folders of installers (`installerFolders` in the
//! preferences): the index of what they hold, read on a worker and kept in
//! memory, and running one of them.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::App;
use hydra_core::installers::{self, Installer};
use serde_json::{Map, Value, json};

use super::prefs;
use crate::app::{tr, tr_with};
use crate::components::{modal, toast};
use crate::ui_thread;

const PREF: &str = "installerFolders";
/// An older index is read again at the next search: new files show up
/// without a restart.
const MAX_AGE: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Index {
    installers: Vec<Installer>,
    read_at: Option<Instant>,
    reading: bool,
    /// bumped per read: an older read's answer is dropped
    generation: u64,
}

thread_local! {
    /// UI thread only.
    static INDEX: RefCell<Index> = RefCell::new(Index::default());
}

/// The saved folders.
pub fn folders() -> Vec<String> {
    prefs::get()
        .get(PREF)
        .and_then(Value::as_array)
        .map(|folders| {
            folders
                .iter()
                .filter_map(Value::as_str)
                .filter(|folder| !folder.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn save(folders: &[String], cx: &mut App) {
    let mut patch = Map::new();
    patch.insert(PREF.into(), json!(folders));
    prefs::update(patch, cx);
}

/// Saves `folder` and returns it as saved: a folder already there keeps its
/// entry. `refresh` reads it.
pub fn add_folder(folder: &Path, cx: &mut App) -> String {
    let folder = folder.to_string_lossy().into_owned();
    let mut saved = folders();
    if let Some(known) = saved.iter().find(|known| same_folder(known, &folder)) {
        return known.clone();
    }
    saved.push(folder.clone());
    save(&saved, cx);
    folder
}

/// Forgets `folder`; its files stay.
pub fn remove_folder(folder: &str, cx: &mut App) {
    let mut saved = folders();
    saved.retain(|known| known != folder);
    save(&saved, cx);
    refresh(|_, _| {});
}

/// The same folder, whatever its last separator (and its case on Windows).
fn same_folder(a: &str, b: &str) -> bool {
    let plain = |path: &str| {
        let path = path.trim_end_matches(['/', '\\']);
        if cfg!(windows) {
            path.replace('/', "\\").to_lowercase()
        } else {
            path.to_string()
        }
    };
    plain(a) == plain(b)
}

/// Reads the folders at the first search, and again once the index is old.
pub fn ensure() {
    let wanted = INDEX.with(|index| {
        let index = index.borrow();
        !index.reading && index.read_at.is_none_or(|at| at.elapsed() > MAX_AGE)
    });
    if wanted {
        refresh(|_, _| {});
    }
}

/// Reads the folders on a worker, then `done` with every installer found.
pub fn refresh(done: impl FnOnce(&[Installer], &mut App) + Send + 'static) {
    let generation = INDEX.with(|index| {
        let mut index = index.borrow_mut();
        index.generation += 1;
        index.reading = true;
        index.generation
    });
    ui_thread::spawn(
        "installer-index",
        || {
            let folders: Vec<PathBuf> = folders().into_iter().map(PathBuf::from).collect();
            installers::find(&folders)
        },
        move |found, cx| {
            done(&found, cx);
            let current = INDEX.with(|index| {
                let mut index = index.borrow_mut();
                if index.generation != generation {
                    return false;
                }
                index.installers = found;
                index.read_at = Some(Instant::now());
                index.reading = false;
                true
            });
            if current {
                crate::search::installers_changed(cx);
            }
        },
    );
}

/// The indexed installers matching `query`.
pub fn search(query: &str, limit: usize) -> Vec<Installer> {
    INDEX.with(|index| installers::search(&index.borrow().installers, query, limit))
}

/// Asks before running an installer, naming its file, folder and publisher.
pub fn confirm_run(installer: &Installer, _cx: &mut App) {
    let file = installer.path.clone();
    ui_thread::spawn(
        "read-publisher",
        move || (super::signature::signer(&file), file),
        |(signer, file), cx| {
            let path = file.to_string_lossy().into_owned();
            ask_to_run("search.run_description", &file, signer, cx, move |cx| {
                check_and_run(path, cx)
            });
        },
    );
}

/// "Run this installer?", with who made it as far as Windows can tell.
pub fn ask_to_run(
    description: &str,
    path: &Path,
    signer: Option<String>,
    cx: &mut App,
    run: impl FnOnce(&mut App) + 'static,
) {
    let name = |part: Option<&std::ffi::OsStr>| {
        part.map(|part| {
            // no characters that turn the name around on screen
            hydra_core::download_sources::feed::readable(&part.to_string_lossy())
        })
        .unwrap_or_default()
    };
    let file = name(path.file_name());
    let folder = name(path.parent().map(Path::as_os_str));
    let mut dialog = modal::Confirm::new(
        tr("search.run_title"),
        tr_with(
            description,
            &[("file", file.into()), ("folder", folder.into())],
        ),
        tr("search.run"),
        tr("search.cancel"),
        false,
        move |_, cx| run(cx),
    );
    dialog.note = super::signature::words(signer);
    modal::confirm(dialog, cx);
}

/// Has the antivirus read an installer, then runs it.
pub fn check_and_run(path: String, cx: &mut App) {
    let file = PathBuf::from(&path);
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    super::safety::check(file, name, move |_, _| run(path), cx);
}

fn run(path: String) {
    ui_thread::spawn(
        "run-installer",
        move || super::checkout::open_external_checked(&path),
        report,
    );
}

/// The toast after starting an installer.
pub fn report(started: Result<(), String>, cx: &mut App) {
    match started {
        Ok(()) => toast::success(tr("add_game.installer_started"), cx),
        Err(error) => {
            log::error!("Couldn't start the installer: {error}");
            toast::error(tr("add_game.installer_failed"), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_saved_folder() {
        assert!(same_folder("D:/GOG", "D:/GOG/"));
        assert!(!same_folder("D:/GOG", "D:/GOG2"));
        assert_eq!(same_folder("D:\\GOG", "d:/gog"), cfg!(windows));
    }
}
