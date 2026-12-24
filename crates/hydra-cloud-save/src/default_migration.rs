//! The automatic sync startup migration: [`migrate_automatic_sync_defaults`]
//! moves Steam games to the cloud save v2 default. It runs once: the stored v2
//! settings go away (so v2's "on unless stored false" default applies) and
//! the completed marker lands in the same batch.
//!
//! The legacy `automaticCloudSync` flag on those games is left as it is:
//! Hydra has no legacy cloud saves, and the mode rules (`automatic::read_mode`)
//! don't read it.

use hydra_db::{keys, Batch, Db};
use serde_json::Value;

/// The sublevel of the migration markers.
pub const MIGRATION_SUBLEVEL: &str = "cloud-save-v2-default-migration";
/// The Steam defaults migration's marker.
const DEFAULTS_COMPLETED: &str = "completed";

fn completed(db: &Db, key: &str) -> bool {
    db.get_in::<Value>(MIGRATION_SUBLEVEL, key)
        .and_then(|v| v.as_bool())
        == Some(true)
}

/// Deletes the settings and writes the marker, in one batch.
fn commit(
    db: &Db,
    settings_to_delete: &[String],
    completed_key: &str,
) -> Result<(), hydra_db::Error> {
    let mut batch = Batch::default();
    for key in settings_to_delete {
        batch.delete_in(keys::CLOUD_SAVE_AUTOMATIC_SYNC_SETTINGS, key);
    }
    batch.put_in(MIGRATION_SUBLEVEL, completed_key, &true)?;
    db.write(batch)
}

/// Every stored v2 setting under a `steam:` key goes away. Ok(true) when it
/// ran.
pub fn migrate_automatic_sync_defaults(db: &Db) -> Result<bool, hydra_db::Error> {
    if completed(db, DEFAULTS_COMPLETED) {
        return Ok(false);
    }
    let settings = db.entries::<Value>(keys::CLOUD_SAVE_AUTOMATIC_SYNC_SETTINGS)?;
    let delete: Vec<String> = settings
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.starts_with("steam:"))
        .collect();
    commit(db, &delete, DEFAULTS_COMPLETED)?;
    Ok(true)
}

/// The migration. A failure is logged and retried on the next
/// start (the marker only lands with the batch).
pub fn run_startup_migrations(db: &Db) {
    match migrate_automatic_sync_defaults(db) {
        Ok(true) => log::info!("[cloud-save] automatic sync defaults migrated"),
        Ok(false) => {}
        Err(error) => log::error!("[cloud-save] automatic sync defaults migration: {error}"),
    }
}
