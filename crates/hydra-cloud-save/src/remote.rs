//! The Hydra API's cloud save endpoints (the snapshot list, the restore
//! manifest, the download URL list).

use hydra_core::api::Options;
use serde_json::Value;

use crate::contract;
use crate::ctx::Ctx;
use crate::error::{Result, fail};
use crate::model::{GameId, RemoteSnapshotSummary, RestoreManifest, SnapshotFile, SnapshotRef};
use crate::snapshot::aggregate_hash;

/// GET /profile/cloud-saves/snapshots (at most one active).
pub fn list_snapshots(ctx: &Ctx, game: &GameId) -> Result<Vec<RemoteSnapshotSummary>> {
    ctx.assert_subscription()?;
    let value = ctx.api.get(
        "/profile/cloud-saves/snapshots",
        &[
            ("shop", game.shop.clone()),
            ("objectId", game.object_id.clone()),
        ],
        Options::default(),
    )?;
    let Value::Array(items) = value else {
        return fail("Invalid snapshots response");
    };
    if items.len() > 1 {
        return fail("Cloud Save API returned more than one active snapshot");
    }
    items
        .iter()
        .map(|item| contract::validate_snapshot_summary(item).map_err(Into::into))
        .collect()
}

/// GET /profile/cloud-saves/snapshot-restore-manifest, checked against the
/// summary it belongs to.
pub fn restore_manifest(ctx: &Ctx, snapshot: &SnapshotRef) -> Result<RestoreManifest> {
    ctx.assert_subscription()?;
    let value = ctx.api.get(
        "/profile/cloud-saves/snapshot-restore-manifest",
        &[("snapshotId", snapshot.id.clone())],
        Options::default(),
    )?;
    let manifest = contract::validate_restore_manifest(&value)?;
    let total: u64 = manifest.files.iter().map(|f| f.size_bytes).sum();
    if manifest.snapshot.id != snapshot.id
        || manifest.snapshot.version != snapshot.version
        || manifest.files.len() as u64 != snapshot.file_count
        || total != snapshot.total_size_bytes
        || aggregate_hash(&manifest.variants, &manifest.files)? != snapshot.aggregate_hash
    {
        return fail("Restore manifest does not match its snapshot summary");
    }
    Ok(manifest)
}

/// GET /profile/cloud-saves/snapshot-download-urls
pub fn download_urls(ctx: &Ctx, snapshot_id: &str) -> Result<Vec<(SnapshotFile, String)>> {
    ctx.assert_subscription()?;
    let value = ctx.api.get(
        "/profile/cloud-saves/snapshot-download-urls",
        &[("snapshotId", snapshot_id.to_string())],
        Options::default(),
    )?;
    Ok(contract::validate_download_urls(&value)?)
}
