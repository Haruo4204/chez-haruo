//! Before a launch: the achievement watcher looks for the game's files again.
//! Nothing here writes to the game's folder.

pub fn prepare_for_launch(key: &str) {
    let Some((shop, object_id)) = key.split_once(':') else {
        return;
    };
    if let Some(watcher) = hydra_core::achievement_watcher::shared() {
        watcher.forget_locations(shop, object_id);
    }
}
