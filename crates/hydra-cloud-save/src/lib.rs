//! Hydra Cloud saves v2, compatible with the Electron app: both sync the
//! same cloud snapshots.
//!
//! - [`cloud_save`] is the engine (save rules from the Ludusavi manifest,
//!   path resolution, scanning, hashing, local snapshots, blob
//!   upload/download, restore targets and replacement). Its types are
//!   camelCase serde types, its errors a reason string
//!   ([`cloud_save::error::Error`]); async entry points run on [`runtime()`].
//! - The other modules drive it: the game context and environment identity,
//!   the remote snapshot contract, sync anchors, custom save locations, the
//!   three-way merge, upload/restore, the sync state machine, the launch
//!   gate and the automatic syncs around a game session, and the automatic
//!   sync defaults migration.
//! - [`save_folder`] is the options modal's "Open save folder" lookup.

// The `cloud_save_*` error codes written in this crate (build.rs), for the
// analytics (`hydra_analytics::set_known_codes`).
include!(concat!(env!("OUT_DIR"), "/error_codes.rs"));

/// The codes this crate builds at run time (`format!`), spelled out so that
/// build.rs collects them into [`ERROR_CODES`]. Add one here with its
/// `format!`.
#[allow(dead_code)]
const BUILT_ERROR_CODES: &[&str] = &[
    // cloud_save/restore/replace_targets.rs `hash_path`
    "cloud_save_restore_temp_hash_task_failed",
    "cloud_save_restore_temp_hash_failed",
    "cloud_save_restore_staging_hash_task_failed",
    "cloud_save_restore_staging_hash_failed",
    "cloud_save_restore_final_hash_task_failed",
    "cloud_save_restore_final_hash_failed",
    "cloud_save_restore_skip_hash_task_failed",
    "cloud_save_restore_skip_hash_failed",
];

// ---- the native engine
#[allow(dead_code)]
mod constants;

#[allow(dead_code, unused_imports, clippy::all)]
pub mod cloud_save;

pub mod actions;
pub mod analyze;
pub mod anchors;
pub mod approval;
pub mod automatic;
pub mod context;
pub mod contract;
pub mod ctx;
pub mod custom_path;
pub mod custom_path_store;
pub mod default_migration;
pub mod details;
pub mod eligibility;
pub mod environment;
pub mod error;
pub mod game_root;
pub mod launch;
pub mod merge;
pub mod model;
pub mod paths;
pub mod remote;
pub mod restore;
pub mod restore_plan;
pub mod save_files;
pub mod save_folder;
pub mod snapshot;
pub mod steam;
pub mod sync;
pub mod upload;
pub mod util;

pub use ctx::{Ctx, Event, init};
pub use error::{Error, Result};

// ---- pure presentation logic (what the UI shows)
pub mod errors;
pub mod file_browser_policy;
pub mod file_tree;
pub mod presentation;

use std::sync::OnceLock;

/// The runtime the engine's async functions (tokio fs, reqwest streams) run on.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("cloud-save")
            .enable_all()
            .build()
            .expect("cloud save runtime")
    })
}

/// Runs one of the engine's async functions to completion on a worker thread.
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    runtime().block_on(future)
}
