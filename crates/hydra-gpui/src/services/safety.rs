//! Keeps games that didn't come from a store away from the ones that did:
//! Windows' own antivirus reads them before they first run, and the two kinds
//! don't run side by side. It lowers the risk, no more: a program that runs
//! as the user can reach whatever the user can.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use gpui::App;
use hydra_core::library::Presentation;
use serde_json::{Map, Value, json};

use super::games;
use crate::app::{self, tr, tr_with};
use crate::components::{modal, toast};
use crate::data::{self, Origin};
use crate::ui_thread;

/// What was read and found clean, by the game's program: its folder's
/// [`stamp`] then.
const CHECKED_KEY: &str = "checked-games";
/// How long a game asked to close may take.
const CLOSE_WAIT: Duration = Duration::from_secs(15);

/// "Checking" stays up until the answer.
const CHECK_TOAST_MS: u64 = 60 * 60 * 1000;

/// What the antivirus said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Threat,
    /// It is off, another one is used, or it couldn't read the files.
    Unknown,
}

/// The scanner's exit code and words. It also exits with 2 when it fails, so
/// only its words tell a threat from an error. They include the path, whose
/// name a source or an archive chose: that part never counts.
fn verdict(code: Option<i32>, output: &str, path: &Path) -> Verdict {
    let output = output.to_lowercase();
    // no file name can have a `<`, so this line is the scanner's own
    let listed = output
        .lines()
        .any(|line| line.trim().starts_with("<=") && line.contains("detected threats"));
    if code == Some(2) && listed {
        return Verdict::Threat;
    }
    let output = output.replace(&path.to_string_lossy().to_lowercase(), "");
    let clean = output.contains("found no threats");
    match code {
        Some(0) if clean => Verdict::Clean,
        Some(2) if !clean && (output.contains("threat") && !output.contains("failed with hr")) => {
            Verdict::Threat
        }
        _ => Verdict::Unknown,
    }
}

/// Reads a file or a folder with Windows' antivirus (blocking). It only
/// looks: nothing is removed.
#[cfg(windows)]
pub fn scan(path: &Path) -> Verdict {
    // a test run can ask for an answer: there is no virus to try it with
    if hydra_core::test_mode::account_writes_blocked()
        && let Ok(answer) = std::env::var("HYDRA_DEV_SCAN")
    {
        return match answer.as_str() {
            "threat" => Verdict::Threat,
            "unknown" => Verdict::Unknown,
            _ => Verdict::Clean,
        };
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(programs) = std::env::var_os("ProgramFiles") else {
        return Verdict::Unknown;
    };
    let scanner = PathBuf::from(programs).join(r"Windows Defender\MpCmdRun.exe");
    if !scanner.is_file() || !path.is_absolute() {
        return Verdict::Unknown;
    }
    let result = hydra_core::process::system(&scanner)
        .args(["-Scan", "-ScanType", "3", "-File"])
        .arg(path)
        .arg("-DisableRemediation")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .output();
    match result {
        Ok(output) => {
            let verdict = verdict(
                output.status.code(),
                &String::from_utf8_lossy(&output.stdout),
                path,
            );
            log::info!("[Safety] {} read: {verdict:?}", path.display());
            verdict
        }
        Err(error) => {
            log::warn!("[Safety] The antivirus didn't start: {error}");
            Verdict::Unknown
        }
    }
}

#[cfg(not(windows))]
pub fn scan(_path: &Path) -> Verdict {
    Verdict::Unknown
}

/// What Windows can run, or load into a program.
const PROGRAM_FILES: [&str; 13] = [
    "exe", "dll", "bat", "cmd", "com", "scr", "msi", "ps1", "vbs", "asi", "ocx", "sys", "jar",
];

/// Changes when a program file in `place` (a game's folder, or its program
/// alone) is added, removed or changed. None when it can't be read.
fn stamp(place: &Path) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let runs = |path: &Path| {
        path.extension().is_some_and(|extension| {
            PROGRAM_FILES
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
    };
    let mut files = Vec::new();
    let mut note = |path: PathBuf, data: std::fs::Metadata| {
        let time = data
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_millis());
        files.push((path, data.len(), time));
    };
    let data = std::fs::metadata(place).ok()?;
    if data.is_dir() {
        let mut folders = vec![place.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).ok()?.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    folders.push(entry.path());
                } else if runs(&entry.path())
                    && let Ok(data) = entry.metadata()
                {
                    note(entry.path(), data);
                }
            }
        }
    } else {
        note(place.to_path_buf(), data);
    }
    files.sort();
    let mut hasher = std::hash::DefaultHasher::new();
    files.hash(&mut hasher);
    Some(format!("{}-{:016x}", files.len(), hasher.finish()))
}

fn checked() -> Map<String, Value> {
    data::local_storage(&app::db(), CHECKED_KEY)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn remember(program: &str, stamp: &str) {
    let mut known = checked();
    known.retain(|path, _| Path::new(path).exists());
    known.insert(program.to_string(), json!(stamp));
    if let Ok(text) = serde_json::to_string(&known) {
        app::storage_set(CHECKED_KEY, &text);
    }
}

/// A running game of the other kind.
struct Other {
    key: String,
    title: String,
}

struct Findings {
    /// The program and what to read, when it has to be read first.
    unread: Option<(String, String, PathBuf)>,
    others: Vec<Other>,
}

fn group_of<'a>(library: &'a [Presentation], key: &str) -> Option<&'a Presentation> {
    library
        .iter()
        .find(|group| group.members.iter().any(|m| m.identity_key() == key))
}

/// Checks the game, asks what has to be asked, then `play`. A game from a
/// store with nothing else running goes straight on.
pub fn before_play(
    key: &str,
    executable: &str,
    play: impl FnOnce(&mut App) + Send + 'static,
    cx: &mut App,
) {
    let library = app::library();
    let running: Vec<String> = games::entity(cx)
        .map(|games| games.read(cx).running.iter().cloned().collect())
        .unwrap_or_default();
    let title = group_of(&library, key)
        .map(|group| group.game.title().to_string())
        .unwrap_or_default();
    // the groups can't leave this thread: the keys and titles do
    let groups: Vec<Presentation> = std::iter::once(key.to_string())
        .chain(running.iter().cloned())
        .filter_map(|key| group_of(&library, &key).cloned())
        .collect();
    let places = crate::pages::storage::installed_places();
    let (key, program) = (key.to_string(), executable.to_string());
    ui_thread::spawn(
        "check-game",
        move || {
            let places = places();
            let stores = places
                .iter()
                .filter_map(|(key, place)| Some((key.clone(), place.store.clone()?)))
                .collect();
            let from_store = |key: &str| {
                group_of(&groups, key)
                    .is_some_and(|group| data::origin(group, &stores) == Origin::Store)
            };
            let trusted = from_store(&key);
            let others = running
                .iter()
                .filter(|other| **other != key && from_store(other) != trusted)
                .filter_map(|other| {
                    Some(Other {
                        title: group_of(&groups, other)?.game.title().to_string(),
                        key: other.clone(),
                    })
                })
                .collect();
            let file = Path::new(&program);
            let unread = (!trusted && file.is_file())
                .then(|| {
                    let folder = places.get(&key).and_then(|place| place.folder.clone());
                    folder.unwrap_or_else(|| file.to_path_buf())
                })
                // what can't be read is asked about each time, never skipped
                .map(|place| (stamp(&place).unwrap_or_default(), place))
                .filter(|(stamp, _)| {
                    stamp.is_empty() || checked().get(&program) != Some(&json!(stamp))
                })
                .map(|(stamp, place)| (program.clone(), stamp, place));
            Findings { unread, others }
        },
        move |findings, cx| {
            let Findings { unread, others } = findings;
            let named = title.clone();
            apart(
                others,
                title,
                move |cx| match unread {
                    None => play(cx),
                    Some((program, stamp, target)) => check(
                        target,
                        named,
                        move |verdict, cx| {
                            if verdict == Verdict::Clean && !stamp.is_empty() {
                                remember(&program, &stamp);
                            }
                            play(cx);
                        },
                        cx,
                    ),
                },
                cx,
            );
        },
    );
}

/// Reads `target`, then `go`. A threat stops here; when nothing could be
/// read, the user decides.
pub fn check(
    target: PathBuf,
    name: String,
    go: impl FnOnce(Verdict, &mut App) + Send + 'static,
    cx: &mut App,
) {
    // no characters that turn the name around on screen
    let name = hydra_core::download_sources::feed::readable(&name);
    let checking = tr_with("safety.checking", &[("name", name.clone().into())]);
    toast::show(
        toast::Kind::Warning,
        checking.clone(),
        Some(tr("safety.checking_hint")),
        CHECK_TOAST_MS,
        cx,
    );
    ui_thread::spawn(
        "antivirus",
        move || scan(&target),
        move |verdict, cx| {
            toast::close_titled(&checking, cx);
            match verdict {
                Verdict::Clean => go(verdict, cx),
                Verdict::Threat => modal::confirm(
                    modal::Confirm::new(
                        tr("safety.threat_title"),
                        tr_with("safety.threat_description", &[("name", name.into())]),
                        tr("safety.open_security"),
                        tr("safety.close"),
                        false,
                        |_, _| {
                            std::thread::spawn(|| {
                                super::checkout::open_external_checked("windowsdefender://threat/")
                            });
                        },
                    ),
                    cx,
                ),
                Verdict::Unknown => modal::confirm(
                    modal::Confirm::new(
                        tr("safety.unknown_title"),
                        tr_with("safety.unknown_description", &[("name", name.into())]),
                        tr("safety.run_anyway"),
                        tr("search.cancel"),
                        true,
                        move |_, cx| go(verdict, cx),
                    ),
                    cx,
                ),
            }
        },
    );
}

/// Has the running games of the other kind closed first, then `go`.
fn apart(
    others: Vec<Other>,
    title: String,
    go: impl FnOnce(&mut App) + Send + 'static,
    cx: &mut App,
) {
    if others.is_empty() {
        return go(cx);
    }
    let names: Vec<&str> = others.iter().map(|other| other.title.as_str()).collect();
    let words = [("other", names.join(", ").into()), ("name", title.into())];
    let confirm = modal::Confirm::new(
        tr_with("safety.apart_title", &words),
        tr_with("safety.apart_description", &words),
        tr("safety.apart_confirm"),
        tr("search.cancel"),
        true,
        move |_, _| {
            let keys: Vec<String> = others.into_iter().map(|other| other.key).collect();
            ui_thread::spawn(
                "close-games",
                move || close(&keys),
                move |closed, cx| {
                    if closed {
                        go(cx);
                    } else {
                        toast::error(tr("safety.still_open"), cx);
                    }
                },
            );
        },
    );
    modal::confirm(confirm, cx);
}

/// Closes the games and waits for them (blocking).
fn close(keys: &[String]) -> bool {
    for key in keys {
        if let Some((shop, object_id)) = key.split_once(':') {
            games::close(shop, object_id);
        }
    }
    let started = std::time::Instant::now();
    while started.elapsed() < CLOSE_WAIT {
        std::thread::sleep(Duration::from_millis(500));
        if !keys.iter().any(|key| games::is_running_now(key)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_scan_is_neither_clean_nor_a_threat() {
        let path = Path::new("C:\\G");
        let clean = "Scan starting...\nScan finished.\nScanning C:\\G found no threats.";
        assert_eq!(verdict(Some(0), clean, path), Verdict::Clean);
        let found = "Scan finished.\nScanning C:\\G found 1 threats.\n\
                     <===LIST OF DETECTED THREATS===>";
        assert_eq!(verdict(Some(2), found, path), Verdict::Threat);
        let failed = "CmdTool: Failed with hr = 0x80070002. Check MpCmdRun.log";
        assert_eq!(verdict(Some(2), failed, path), Verdict::Unknown);
        assert_eq!(verdict(Some(0), "", path), Verdict::Unknown);
        assert_eq!(verdict(None, clean, path), Verdict::Unknown);
    }

    #[test]
    fn a_folder_name_cant_talk_a_threat_away() {
        for name in ["found no threats", "Failed with hr = 1"] {
            let folder = format!("C:\\G {name}");
            let path = Path::new(&folder);
            let short = format!("Scanning {folder} found 1 threats.");
            assert_eq!(verdict(Some(2), &short, path), Verdict::Threat);
            // even when the console wrote the path another way
            let listed = format!("{short}\n<===LIST OF DETECTED THREATS===>");
            assert_eq!(
                verdict(Some(2), &listed, Path::new("C:\\?")),
                Verdict::Threat
            );
            let unsure = format!("Scanning {folder} stopped.");
            assert_eq!(verdict(Some(0), &unsure, path), Verdict::Unknown);
        }
    }

    #[test]
    fn a_changed_program_file_is_read_again() {
        let folder = std::env::temp_dir().join(format!("safety-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        write("game.exe", "one");
        write("bin/engine.dll", "one");
        let mut last = stamp(&folder).unwrap();
        // what a game saves for itself changes nothing
        write("save.dat", "a save");
        assert_eq!(stamp(&folder).as_ref(), Some(&last));
        for (name, text) in [
            ("bin/engine.dll", "longer"),
            ("bin/version.DLL", "new"),
            ("game.exe", "longer"),
        ] {
            write(name, text);
            let now = stamp(&folder).unwrap();
            assert_ne!(now, last, "{name}");
            last = now;
        }
        let alone = stamp(&folder.join("game.exe"));
        assert!(alone.is_some() && alone != Some(last));
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(stamp(&folder), None);
    }
}
