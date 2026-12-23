//! The hero's library actions: favorite and pin for every member of the
//! grouped game, add to library. A favorite shows at once
//! (services/favorites.rs); pin and add wait for their write.

use gpui::Context;
use hydra_core::library_actions;
use hydra_db::keys;
use serde_json::{Value, json};

use super::GamePage;
use crate::app::{self, tr};
use crate::components::toast;
use crate::{shell, ui_thread};

#[derive(Clone, Copy)]
pub enum LibraryAction {
    Pin(bool),
}

impl GamePage {
    /// Favorites or unfavorites the game: the heart animates and the library
    /// changes now; the write follows in the background.
    pub(crate) fn toggle_favorite(
        &mut self,
        members: Vec<(String, String)>,
        favorite: bool,
        cx: &mut Context<Self>,
    ) {
        self.favorite_fx.toggle(favorite);
        crate::services::favorites::set(members, favorite, cx);
        cx.notify();
    }

    /// Pins or unpins every member, then reloads the library.
    pub(crate) fn library_group_action(
        &mut self,
        members: Vec<(String, String)>,
        action: LibraryAction,
        cx: &mut Context<Self>,
    ) {
        if self.library_action_pending {
            return;
        }
        self.library_action_pending = true;
        cx.notify();
        let (db, api) = (app::db(), app::api());
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "library-group-action",
            move || {
                for (shop, object_id) in &members {
                    let result = match action {
                        LibraryAction::Pin(on) => {
                            library_actions::set_pinned(&db, &api, shop, object_id, on)
                        }
                    };
                    if let Err(error) = result {
                        return Err(format!("{error:?}"));
                    }
                }
                Ok(())
            },
            move |result: Result<(), String>, cx| {
                let message = match (&result, action) {
                    (Ok(()), LibraryAction::Pin(true)) => "game_details.game_added_to_pinned",
                    (Ok(()), LibraryAction::Pin(false)) => "game_details.game_removed_from_pinned",
                    (Err(_), LibraryAction::Pin(_)) => "game_details.failed_update_pinned",
                };
                match &result {
                    Ok(()) => toast::success(tr(message), cx),
                    Err(error) => {
                        log::error!("library action failed: {error}");
                        toast::error(tr(message), cx);
                    }
                }
                shell::reload_library(cx);
                let _ = weak.update(cx, |page, cx| {
                    page.library_action_pending = false;
                    cx.notify();
                });
            },
        );
    }

    /// Adds the game to the library, then reloads the library.
    pub(crate) fn add_to_library(&mut self, cx: &mut Context<Self>) {
        if self.library_action_pending {
            return;
        }
        self.library_action_pending = true;
        cx.notify();
        let (db, api) = (app::db(), app::api());
        let (shop, object_id) = (self.route.shop.clone(), self.route.object_id.clone());
        let title = self.title.to_string();
        // the artwork the page found, for the library's card
        let artwork = (!hydra_core::config::ONLINE_SERVICES && shop == "steam")
            .then(|| self.assets.clone())
            .flatten();
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "add-to-library",
            move || {
                if let Some(artwork) = artwork {
                    keep_artwork(&db, &shop, &object_id, &title, &artwork);
                }
                library_actions::add_to_library(&db, &api, &shop, &object_id, &title, None)
                    .map_err(|e| format!("{e:?}"))
            },
            move |result, cx| {
                if let Err(error) = result {
                    log::error!(target: "renderer", "Failed to add game to library: {error}");
                    toast::error(tr("game_details.failed_add_to_library"), cx);
                }
                shell::reload_library(cx);
                let _ = weak.update(cx, |page, cx| {
                    page.library_action_pending = false;
                    cx.notify();
                });
            },
        );
    }
}

/// Keeps a store page's artwork as the game's, unless it already has some.
pub(super) fn keep_artwork(
    db: &hydra_db::Db,
    shop: &str,
    object_id: &str,
    title: &str,
    artwork: &hydra_store::steam::Assets,
) {
    let key = keys::game(shop, object_id);
    if db
        .get_in::<Value>(keys::GAME_SHOP_ASSETS, &key)
        .is_some_and(|stored| stored.is_object())
    {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    let assets = json!({
        "updatedAt": now,
        "objectId": object_id,
        "shop": shop,
        "title": title,
        "iconUrl": artwork.icon,
        "libraryHeroImageUrl": artwork.hero,
        "libraryImageUrl": artwork.library,
        "logoImageUrl": artwork.logo,
        "logoPosition": null,
        "coverImageUrl": artwork.cover,
        "downloadSources": [],
    });
    if let Err(error) = db.put_in(keys::GAME_SHOP_ASSETS, &key, &assets) {
        log::error!("Couldn't keep {key}'s artwork: {error}");
    }
}
