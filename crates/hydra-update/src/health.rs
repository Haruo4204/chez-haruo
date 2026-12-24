//! After an install, the old files stay until the new build proves it
//! starts: it runs for a minute, or quits cleanly. A build that dies
//! before either, [`MAX_UNCONFIRMED_STARTS`] times in a row, puts the old
//! files back and starts the old build, which never takes that version
//! again (`refused.json`).
//!
//! Files in the updater folder:
//! - `pending-health.json`: the install waiting for that proof, with what
//!   undoes it;
//! - `refused.json`: versions this install rolled back from.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Starts the new build gets to confirm itself before the old one returns.
pub const MAX_UNCONFIRMED_STARTS: u32 = 3;

const BAD_SUFFIX: &str = ".hydra-bad";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// (installed file, the old file it replaced, under its kept name)
    pub restore: Vec<(PathBuf, PathBuf)>,
    /// Files the install added.
    pub remove: Vec<PathBuf>,
    /// What to start after undoing it.
    pub relaunch: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Pending {
    version: String,
    from: String,
    attempts: u32,
    plan: Plan,
}

fn pending_path(dir: &Path) -> PathBuf {
    dir.join("pending-health.json")
}

fn refused_path(dir: &Path) -> PathBuf {
    dir.join("refused.json")
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes through a temporary file and a rename, so an interrupted write
/// never leaves half a record.
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    std::fs::write(&temp, bytes).map_err(|e| format!("{}: {e}", temp.display()))?;
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("{}: {e}", path.display())
    })
}

fn write_or_log<T: Serialize>(path: &Path, value: &T) {
    if let Err(e) = write_json(path, value) {
        log::error!("Auto-update: could not save {e}");
    }
}

pub fn refused(dir: &Path) -> Vec<String> {
    read_json(&refused_path(dir)).unwrap_or_default()
}

/// Called by the install: the new files are in, the old ones kept. An
/// error means the rollback couldn't be recorded (the caller undoes the
/// install).
pub fn arm(dir: &Path, version: &str, from: &str, plan: Plan) -> Result<(), String> {
    // an earlier install still waiting: this one replaces it for good
    discard(dir);
    write_json(
        &pending_path(dir),
        &Pending {
            version: version.to_string(),
            from: from.to_string(),
            attempts: 0,
            plan,
        },
    )
}

/// Drops the old files of the waiting install (it's confirmed, or
/// replaced). Files still held are left for the next start.
fn discard(dir: &Path) {
    let Some(pending) = read_json::<Pending>(&pending_path(dir)) else {
        return;
    };
    let left: Vec<PathBuf> = pending
        .plan
        .restore
        .iter()
        .map(|(_, old)| old.clone())
        .filter(|old| old.exists() && std::fs::remove_file(old).is_err())
        .collect();
    crate::apply::leave_for_next_start(dir, left);
    let _ = std::fs::remove_file(pending_path(dir));
}

/// The new build is healthy: a minute of running, or a clean quit.
pub fn confirm(dir: &Path, current: &str) {
    let Some(pending) = read_json::<Pending>(&pending_path(dir)) else {
        return;
    };
    if crate::manifest::version(&pending.version) != crate::manifest::version(current) {
        return;
    }
    log::info!("Update {} confirmed", pending.version);
    discard(dir);
}

/// What [`on_start`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    Normal,
    /// The old build was put back and started: exit now.
    RolledBack,
}

fn bad_name(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(BAD_SUFFIX);
    let first = PathBuf::from(name);
    if !first.exists() || std::fs::remove_file(&first).is_ok() {
        return first;
    }
    (1..100)
        .map(|n| {
            let mut name = path.as_os_str().to_owned();
            name.push(format!("{BAD_SUFFIX}-{n}"));
            PathBuf::from(name)
        })
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Puts the old files back. Each step is skipped once done (an added file
/// gone, an old copy back under its name), so a rollback that stopped
/// halfway finishes on the next try. Returns the new files' new names, to
/// delete later.
pub fn undo(plan: &Plan) -> Result<Vec<PathBuf>, String> {
    let mut bad = Vec::new();
    for path in &plan.remove {
        if path.exists() {
            let to = bad_name(path);
            std::fs::rename(path, &to).map_err(|e| format!("{}: {e}", path.display()))?;
            bad.push(to);
        }
    }
    for (target, old) in &plan.restore {
        if !old.exists() {
            // already put back by an earlier try
            continue;
        }
        if target.exists() {
            let to = bad_name(target);
            std::fs::rename(target, &to).map_err(|e| format!("{}: {e}", target.display()))?;
            bad.push(to);
        }
        std::fs::rename(old, target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(bad)
}

/// First thing in `main`, before any window: counts this start against the
/// waiting install, and rolls it back once it has failed too often.
pub fn on_start(dir: &Path, current: &str) -> Start {
    let Some(mut pending) = read_json::<Pending>(&pending_path(dir)) else {
        return Start::Normal;
    };
    if crate::manifest::version(&pending.version) != crate::manifest::version(current) {
        // the install didn't take (or was undone by hand): nothing to watch
        if crate::manifest::version(&pending.from) == crate::manifest::version(current) {
            let _ = std::fs::remove_file(pending_path(dir));
        }
        return Start::Normal;
    }
    pending.attempts += 1;
    if pending.attempts <= MAX_UNCONFIRMED_STARTS {
        write_or_log(&pending_path(dir), &pending);
        return Start::Normal;
    }
    log::error!(
        "Update {} didn't start {} times, going back to {}",
        pending.version,
        MAX_UNCONFIRMED_STARTS,
        pending.from
    );
    match undo(&pending.plan) {
        Ok(bad) => {
            crate::apply::leave_for_next_start(dir, bad);
            let _ = std::fs::remove_file(pending_path(dir));
            let mut refused = refused(dir);
            refused.push(pending.version.clone());
            write_or_log(&refused_path(dir), &refused);
            crate::stage::clear(dir);
            match crate::apply::relaunch(&pending.plan.relaunch, std::process::id()) {
                Ok(()) => Start::RolledBack,
                Err(e) => {
                    log::error!("Could not start {}: {e}", pending.plan.relaunch.display());
                    Start::Normal
                }
            }
        }
        Err(e) => {
            // the record stays (with its count past the limit): the next
            // start finishes the rollback
            log::error!(
                "Could not roll back {}, trying again next start: {e}",
                pending.version
            );
            write_or_log(&pending_path(dir), &pending);
            Start::Normal
        }
    }
}
