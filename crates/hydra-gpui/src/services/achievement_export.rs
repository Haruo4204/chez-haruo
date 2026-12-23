//! What follows an executable bound to a game (one found in a download): the
//! automatic cloud save sync and the desktop shortcut.
//!
//! No achievement metadata is exported any more: it was written into the
//! game's folder, and nothing in this app changes a game's files on launch.

/// Watches for bound executables.
pub fn init() {
    super::game_shortcuts::init();
    hydra_core::executables::set_on_bound(|key, game| {
        if let Some((shop, object_id)) = key.split_once(':') {
            super::cloud_saves::sync_environment_changed(shop, object_id);
        }
        // The desktop shortcut, off the UI thread (the icon may come from
        // the network)
        let (key, game) = (key.to_string(), game.clone());
        std::thread::spawn(move || super::game_shortcuts::on_executable_bound(&key, &game));
    });
}
