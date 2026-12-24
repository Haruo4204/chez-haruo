//! Scans the local saves, reads the active remote snapshot and the anchor,
//! merges them and names the state.

use std::collections::HashSet;

use crate::anchors;
use crate::context::{self, GameContext};
use crate::ctx::Ctx;
use crate::custom_path;
use crate::custom_path_store;
use crate::error::{fail, Result};
use crate::merge::{self, Direction, MergeInput, MergeResult, ObservedTarget};
use crate::model::{
    CloudSaveState, CustomPathBindings, FileIdentity, GameId, RemoteSnapshotSummary,
    RestoreManifest, SnapshotRef, SyncAnchor,
};
use crate::remote;
use crate::restore_plan;
use crate::snapshot::{self, LocalSnapshot};

#[derive(Default)]
pub struct AnalyzeOptions {
    pub custom_path_bindings: Option<CustomPathBindings>,
    pub allow_installation_owned_custom_path_deletion: bool,
}

/// The result of [`analyze`].
#[derive(Clone, Debug)]
pub struct Analysis {
    pub context: GameContext,
    pub custom_path_bindings: CustomPathBindings,
    pub pending_custom_path_raw_paths: Vec<String>,
    pub installation_owned_custom_path_raw_paths: Vec<String>,
    /// The local snapshot, with its context.
    pub local: LocalSnapshot,
    pub environment_id: String,
    pub sync_direction: Direction,
    pub anchor: Option<SyncAnchor>,
    pub active_remote_snapshot: Option<RemoteSnapshotSummary>,
    pub remote_manifest: Option<RestoreManifest>,
    pub merge: MergeResult,
    pub merged_custom_path_raw_paths: Vec<String>,
    pub merged_aggregate_hash: String,
    pub state: CloudSaveState,
}

impl Analysis {
    pub fn remote_custom_path_raw_paths(&self) -> Vec<String> {
        self.remote_manifest
            .as_ref()
            .map(|m| m.custom_path_raw_paths.clone())
            .unwrap_or_default()
    }

    pub fn resolve_merge(
        &self,
        resolution: Option<crate::model::ConflictResolution>,
    ) -> Result<MergeResult> {
        let Some(resolution) = resolution else {
            return Ok(self.merge.clone());
        };
        if self.merge.conflicts.is_empty() {
            return fail("cloud_save_conflict_no_longer_exists");
        }
        let resolutions = self
            .merge
            .conflicts
            .iter()
            .map(|c| (c.entry_id.clone(), resolution))
            .collect();
        let pending: HashSet<String> = self.pending_custom_path_raw_paths.iter().cloned().collect();
        let owned: HashSet<String> = self
            .installation_owned_custom_path_raw_paths
            .iter()
            .cloned()
            .collect();
        merge::merge(&MergeInput {
            local_files: &self.local.files,
            local_variants: &self.local.variants,
            coverage: &self.local.coverage,
            remote_variants: self
                .remote_manifest
                .as_ref()
                .map(|m| m.variants.as_slice())
                .unwrap_or(&[]),
            remote_files: self
                .remote_manifest
                .as_ref()
                .map(|m| m.files.as_slice())
                .unwrap_or(&[]),
            base: self.anchor.as_ref(),
            direction: self.sync_direction,
            resolutions: Some(&resolutions),
            preserve_local_missing_raw_paths: &owned,
            treat_local_as_new_raw_paths: &pending,
        })
    }
}

pub fn analyze(
    ctx: &Ctx,
    game: &GameId,
    supplied: Option<&GameContext>,
    direction: Direction,
    options: AnalyzeOptions,
) -> Result<Analysis> {
    let context = match supplied {
        Some(c) => c.clone(),
        None => context::game_context(ctx, game, None)?,
    };
    let snapshots = remote::list_snapshots(ctx, game)?;
    let active = snapshots.into_iter().next();
    let manifest = match &active {
        Some(snapshot) => Some(remote::restore_manifest(ctx, &SnapshotRef::from(snapshot))?),
        None => None,
    };
    if let Some(m) = &manifest {
        if m.snapshot.shop != game.shop || m.snapshot.object_id != game.object_id {
            return fail("Active Cloud Save snapshot belongs to another game");
        }
    }
    let anchor = anchors::get(ctx, game, &context.environment_id, active.is_none())?;
    let custom_context = custom_path::context_from_path_context(&context.path_context);
    let remote_custom = manifest
        .as_ref()
        .map(|m| m.custom_path_raw_paths.clone())
        .unwrap_or_default();
    let (tracked, pending) = if let Some(bindings) = options.custom_path_bindings {
        (bindings, Vec::new())
    } else if manifest.is_none() && anchor.is_some() {
        custom_path_store::tracking_state(ctx, game, &custom_context)?
    } else {
        custom_path_store::reconcile_with_remote(ctx, game, &remote_custom, &custom_context)?
    };
    let remote_files = manifest
        .as_ref()
        .map(|m| m.files.clone())
        .unwrap_or_default();
    let bindings = custom_path_store::usable_bindings(
        ctx,
        game,
        &context,
        None,
        &remote_files,
        Some(tracked),
    )?;
    let installation_owned: HashSet<String> =
        if options.allow_installation_owned_custom_path_deletion {
            HashSet::new()
        } else {
            custom_path_store::installation_owned_raw_paths(&bindings, &context.path_context)
        };

    let mut local = snapshot::build(ctx, game, &context, Some(bindings.clone()), &remote_files)?;

    if let Some(manifest) = &manifest {
        let local_ids: HashSet<String> = local.files.iter().map(|f| f.file_key()).collect();
        let missing: Vec<_> = manifest
            .files
            .iter()
            .filter(|f| !local_ids.contains(&f.file_key()))
            .cloned()
            .collect();
        if !missing.is_empty() {
            let used: HashSet<&String> = missing.iter().map(|f| &f.variant_id).collect();
            let subset = RestoreManifest {
                variants: manifest
                    .variants
                    .iter()
                    .filter(|v| used.contains(&v.variant_id))
                    .cloned()
                    .collect(),
                files: missing.clone(),
                ..manifest.clone()
            };
            match restore_plan::resolve_targets(
                ctx,
                &subset,
                Some(&context.path_context),
                Some(&bindings.ready),
            ) {
                Ok(plan) => {
                    let actions: Vec<ObservedTarget> = plan
                        .actions
                        .iter()
                        .map(|a| ObservedTarget {
                            file: &a.file,
                            target_path: &a.target_path,
                            restore_root_path: &a.restore_root_path,
                            observed: a.observed.clone(),
                        })
                        .collect();
                    let blocked: Vec<_> =
                        plan.blocked.iter().map(|(f, r)| (f, r.clone())).collect();
                    let deferred: Vec<_> =
                        plan.deferred.iter().map(|(f, r)| (f, r.clone())).collect();
                    local = merge::reconcile_remote_target_observations(
                        &local,
                        &manifest.variants,
                        &missing,
                        &actions,
                        &blocked,
                        &deferred,
                    )?;
                }
                Err(error) if restore_plan::is_unavailable_environment(&error) => {
                    log::warn!(
                        "[Cloud Save] Skipping remote target observation without a usable restore environment ({error})"
                    );
                }
                Err(error) => return Err(error),
            }
        }
    }

    let pending_set: HashSet<String> = pending.iter().cloned().collect();
    let merge = merge::merge(&MergeInput {
        local_files: &local.files,
        local_variants: &local.variants,
        coverage: &local.coverage,
        remote_variants: manifest
            .as_ref()
            .map(|m| m.variants.as_slice())
            .unwrap_or(&[]),
        remote_files: &remote_files,
        base: anchor.as_ref(),
        direction,
        resolutions: None,
        preserve_local_missing_raw_paths: &installation_owned,
        treat_local_as_new_raw_paths: &pending_set,
    })?;
    let merged_custom = crate::util::sorted_unique(
        remote_custom
            .iter()
            .cloned()
            .chain(local.custom_path_raw_paths.iter().cloned()),
    );
    let merged_hash = snapshot::aggregate_hash(&merge.variants, &merge.files)?;
    let state = match &active {
        None => CloudSaveState::Untracked,
        Some(_) if !merge.conflicts.is_empty() => CloudSaveState::Conflict,
        Some(active) if merged_hash != active.aggregate_hash || merged_custom != remote_custom => {
            CloudSaveState::LocalAhead
        }
        Some(_)
            if !merge.restore_entry_ids.is_empty() || !merge.delete_local_entry_ids.is_empty() =>
        {
            CloudSaveState::RemoteAhead
        }
        Some(_) if merge.partial => CloudSaveState::Partial,
        Some(_) => CloudSaveState::Synced,
    };
    let mut owned: Vec<String> = installation_owned.into_iter().collect();
    owned.sort();
    Ok(Analysis {
        environment_id: local.environment_id.clone(),
        context,
        custom_path_bindings: bindings,
        pending_custom_path_raw_paths: pending,
        installation_owned_custom_path_raw_paths: owned,
        local,
        sync_direction: direction,
        anchor,
        active_remote_snapshot: active,
        remote_manifest: manifest,
        merge,
        merged_custom_path_raw_paths: merged_custom,
        merged_aggregate_hash: merged_hash,
        state,
    })
}

pub fn first_sync_state(analysis: &Analysis) -> CloudSaveState {
    let has_local = !analysis.local.files.is_empty();
    match (&analysis.active_remote_snapshot, has_local) {
        (Some(remote), true) => {
            if analysis.local.aggregate_hash == remote.aggregate_hash {
                CloudSaveState::Synced
            } else {
                CloudSaveState::Conflict
            }
        }
        (None, true) => CloudSaveState::LocalAhead,
        (Some(_), false) => CloudSaveState::RemoteAhead,
        (None, false) => CloudSaveState::Untracked,
    }
}
