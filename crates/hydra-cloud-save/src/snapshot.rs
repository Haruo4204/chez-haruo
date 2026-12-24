//! What is on disk now, as a snapshot, and its aggregate hash.

use crate::cloud_save::hashing::{
    build_snapshot_aggregate_hash, BuildSnapshotAggregateHashInput, LocalFileHashCacheEntry,
    SnapshotAggregateHashFile,
};
use crate::cloud_save::identity::{LocalResolutionBindings, SnapshotVariant as NativeVariant};
use crate::cloud_save::pipeline::{
    build_local_game_snapshot_pipeline, BuildLocalGameSnapshotPipelineInput,
};
use crate::context::{GameContext, PathContext};
use crate::ctx::{game_str, Ctx};
use crate::custom_path_store;
use crate::error::Result;
use crate::model::{
    Coverage, CustomPathBindings, FileIdentity, GameId, SnapshotFile, SnapshotVariant,
};

/// `LocalGameSnapshotSourceFile`: a snapshot file and where it is on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFile {
    pub variant_id: String,
    pub rule_id: String,
    pub raw_path: String,
    pub relative_path: String,
    pub absolute_path: String,
    pub hash: String,
    pub size_bytes: u64,
    pub last_modified_at: String,
    pub local_bindings: LocalBindings,
    pub confidence: String,
    pub provenance: Vec<String>,
}

/// `LocalResolutionBindings`
#[derive(Clone, Debug, PartialEq)]
pub struct LocalBindings {
    pub environment_id: String,
    pub root_id: String,
    pub prefix_generation_id: Option<String>,
    pub concrete_user_segment: String,
    pub concrete_path: String,
}

impl From<LocalResolutionBindings> for LocalBindings {
    fn from(b: LocalResolutionBindings) -> Self {
        LocalBindings {
            environment_id: b.environment_id,
            root_id: b.root_id,
            prefix_generation_id: b.prefix_generation_id,
            concrete_user_segment: b.concrete_user_segment,
            concrete_path: b.concrete_path,
        }
    }
}

impl FileIdentity for SourceFile {
    fn variant_id(&self) -> &str {
        &self.variant_id
    }
    fn raw_path(&self) -> &str {
        &self.raw_path
    }
    fn relative_path(&self) -> &str {
        &self.relative_path
    }
}

impl SourceFile {
    pub fn snapshot_file(&self) -> SnapshotFile {
        SnapshotFile {
            variant_id: self.variant_id.clone(),
            raw_path: self.raw_path.clone(),
            relative_path: self.relative_path.clone(),
            hash: self.hash.clone(),
            size_bytes: self.size_bytes,
            last_modified_at: self.last_modified_at.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct LocalSnapshot {
    pub game_id: GameId,
    pub manifest_key: Option<String>,
    pub rule_source_revision: String,
    pub discovery_engine_version: u32,
    pub coverage: Vec<Coverage>,
    pub variants: Vec<SnapshotVariant>,
    pub files: Vec<SnapshotFile>,
    pub source_files: Vec<SourceFile>,
    pub aggregate_hash: String,
    pub environment_id: String,
    pub path_context: PathContext,
    pub custom_path_raw_paths: Vec<String>,
}

impl LocalSnapshot {
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn total_size_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size_bytes).sum()
    }
}

fn to_native_variant(v: &SnapshotVariant) -> NativeVariant {
    NativeVariant {
        variant_id: v.variant_id.clone(),
        kind: v.kind.clone(),
        steam_id64: v.steam_id64.clone(),
        concrete_folder_id: v.concrete_folder_id.clone(),
    }
}

fn from_native_variant(v: NativeVariant) -> SnapshotVariant {
    SnapshotVariant {
        variant_id: v.variant_id,
        kind: v.kind,
        steam_id64: v.steam_id64,
        concrete_folder_id: v.concrete_folder_id,
    }
}

/// The native V1 hash.
pub fn aggregate_hash(variants: &[SnapshotVariant], files: &[SnapshotFile]) -> Result<String> {
    Ok(build_snapshot_aggregate_hash(
        BuildSnapshotAggregateHashInput {
            variants: variants.iter().map(to_native_variant).collect(),
            files: files
                .iter()
                .map(|f| SnapshotAggregateHashFile {
                    variant_id: f.variant_id.clone(),
                    raw_path: f.raw_path.clone(),
                    relative_path: f.relative_path.clone(),
                    hash: f.hash.clone(),
                    size_bytes: f.size_bytes as f64,
                })
                .collect(),
        },
    )?)
}

fn hash_cache_key(game: &GameId) -> String {
    game.level_key()
}

pub fn build(
    ctx: &Ctx,
    game: &GameId,
    context: &GameContext,
    bindings: Option<CustomPathBindings>,
    remote_files: &[SnapshotFile],
) -> Result<LocalSnapshot> {
    let path_context = &context.path_context;
    let hash_cache: Vec<LocalFileHashCacheEntry> = ctx
        .db
        .get_in(
            hydra_db::keys::CLOUD_SAVE_LOCAL_HASH_CACHE,
            &hash_cache_key(game),
        )
        .unwrap_or_default();
    let bindings = match bindings {
        Some(b) => b,
        None => custom_path_store::usable_bindings(ctx, game, context, None, remote_files, None)?,
    };
    let extra_rules: Vec<_> = bindings
        .ready
        .iter()
        .map(custom_path_store::to_rule)
        .collect();
    let mut custom_path_raw_paths: Vec<String> =
        bindings.ready.iter().map(|b| b.raw_path.clone()).collect();
    custom_path_raw_paths.sort();
    let pipeline_input = BuildLocalGameSnapshotPipelineInput {
        shop: game.shop.clone(),
        object_id: game.object_id.clone(),
        title: game_str(context.game.as_ref(), "title").map(str::to_string),
        remote_id: game_str(context.game.as_ref(), "remoteId").map(str::to_string),
        user_data_path: ctx.user_data.to_string_lossy().into_owned(),
        source_url: None,
        platform: path_context.platform.clone(),
        home_dir: path_context.home_dir.clone(),
        documents_dir: path_context.documents_dir.clone(),
        app_data_dir: path_context.app_data_dir.clone(),
        executable_path: path_context.executable_path.clone(),
        wine_prefix_path: path_context.wine_prefix_path.clone(),
        steam_path: path_context.steam_path.clone(),
        environment_id: context.environment_id.clone(),
        hash_cache,
        extra_rules: Some(extra_rules),
    };
    let native = crate::block_on(build_local_game_snapshot_pipeline(pipeline_input))?;

    let key = hash_cache_key(game);
    if native.hash_cache.is_empty() {
        ctx.db
            .delete_in(hydra_db::keys::CLOUD_SAVE_LOCAL_HASH_CACHE, &key)?;
    } else {
        ctx.db.put_in(
            hydra_db::keys::CLOUD_SAVE_LOCAL_HASH_CACHE,
            &key,
            &native.hash_cache,
        )?;
    }

    let variants: Vec<SnapshotVariant> = native
        .variants
        .into_iter()
        .map(from_native_variant)
        .collect();
    let files: Vec<SnapshotFile> = native
        .files
        .into_iter()
        .map(|f| SnapshotFile {
            variant_id: f.variant_id,
            raw_path: f.raw_path,
            relative_path: f.relative_path,
            hash: f.hash,
            size_bytes: f.size_bytes as u64,
            last_modified_at: f.last_modified_at,
        })
        .collect();
    let source_files: Vec<SourceFile> = native
        .source_files
        .into_iter()
        .map(|f| SourceFile {
            variant_id: f.variant_id,
            rule_id: f.rule_id,
            raw_path: f.raw_path,
            relative_path: f.relative_path,
            absolute_path: f.absolute_path,
            hash: f.hash,
            size_bytes: f.size_bytes as u64,
            last_modified_at: f.last_modified_at,
            local_bindings: f.local_bindings.into(),
            confidence: f.confidence,
            provenance: f.provenance,
        })
        .collect();
    let coverage = native
        .coverage
        .into_iter()
        .map(|c| Coverage {
            candidate_id: c.candidate_id,
            rule_id: c.rule_id,
            variant_id: c.variant_id,
            raw_path: c.raw_path,
            relative_path: c.relative_path,
            selected_root: c.selected_root,
            authority: c.authority,
            outcome: c.outcome,
            enumerated_completely: c.enumerated_completely,
            warning_codes: c.warning_codes,
        })
        .collect();
    let aggregate_hash = aggregate_hash(&variants, &files)?;
    Ok(LocalSnapshot {
        game_id: game.clone(),
        manifest_key: native.manifest_key,
        rule_source_revision: native.rule_source_revision,
        discovery_engine_version: native.discovery_engine_version,
        coverage,
        variants,
        files,
        source_files,
        aggregate_hash,
        environment_id: context.environment_id.clone(),
        path_context: path_context.clone(),
        custom_path_raw_paths,
    })
}
