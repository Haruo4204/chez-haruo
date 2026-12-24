//! The pictures of friends and of the games they play, kept while the app
//! runs. A friend's picture comes from the friends server, a game's from
//! Steam.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, RenderImage};
use hydra_core::friends::PICTURE;
use hydra_media::images::{self, Op};

use crate::app::{self, tr};
use crate::components::{image_crop, toast};
use crate::services::friends as service;
use crate::ui_thread;

const HIDDEN: &str = "friendsHiddenPictures";
/// A picture someone picks may be as large as this.
const LARGEST: u64 = 30 * 1024 * 1024;

type Kept = RefCell<HashMap<String, Option<Arc<RenderImage>>>>;

thread_local! {
    static PEOPLE: Kept = RefCell::new(HashMap::new());
    static GAMES: Kept = RefCell::new(HashMap::new());
}

/// Signed out.
pub fn forget() {
    PEOPLE.with(|kept| kept.borrow_mut().clear());
}

/// The connection is back: what couldn't be read is asked for again.
pub fn try_again() {
    for all in [&PEOPLE, &GAMES] {
        all.with(|kept| kept.borrow_mut().retain(|_, image| image.is_some()));
    }
}

fn image(bytes: &[u8], width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let decoded = images::open_bytes(bytes)?;
    let pixels = images::to_pixels(decoded, Op::Cover { width, height });
    let frame = ::image::Frame::new(pixels.into_bgra());
    Some(Arc::new(RenderImage::new(vec![frame])))
}

fn arrived(all: &'static std::thread::LocalKey<Kept>, key: String, image: Arc<RenderImage>) {
    ui_thread::invoke(move |cx| {
        all.with(|kept| {
            if let Some(slot) = kept.borrow_mut().get_mut(&key) {
                *slot = Some(image);
            }
        });
        if let Some(friends) = service::entity(cx) {
            friends.update(cx, |_, cx| cx.notify());
        }
    });
}

/// The picture a person chose, once it is here. None: their letter.
pub fn person(id: &str, picture: &str, cx: &App) -> Option<Arc<RenderImage>> {
    if !picture.starts_with("photo:") || is_hidden(id) {
        return None;
    }
    let key = format!("{id} {picture}");
    if let Some(image) = PEOPLE.with(|kept| kept.borrow().get(&key).cloned()) {
        return image;
    }
    PEOPLE.with(|kept| kept.borrow_mut().insert(key.clone(), None));
    let (id, friends) = (id.to_string(), service::entity(cx)?);
    friends.read(cx).with_server(
        move |server, session| {
            let bytes = server.picture(session, &id)?;
            if let Some(image) = image(&bytes, PICTURE, PICTURE) {
                arrived(&PEOPLE, key, image);
            }
            Ok(())
        },
        |_, _| {},
    );
    None
}

/// A Steam game's picture: the wide one, or the usual one.
pub fn game(game: &str, wide: bool) -> Option<Arc<RenderImage>> {
    let id: u64 = game.strip_prefix("steam:")?.parse().ok()?;
    let key = format!("{id} {wide}");
    if let Some(image) = GAMES.with(|kept| kept.borrow().get(&key).cloned()) {
        return image;
    }
    GAMES.with(|kept| kept.borrow_mut().insert(key.clone(), None));
    let (names, width, height): (&[&str], _, _) = if wide {
        (&["library_hero.jpg", "header.jpg"], 1400, 452)
    } else {
        (&["header.jpg"], 460, 215)
    };
    app::loader().run(move |http| {
        let found = hydra_core::store_pictures::of(id).unwrap_or_default();
        let known = [found.hero.filter(|_| wide), found.header];
        let usual = names.iter().map(|name| {
            format!(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/{name}"
            )
        });
        let image = known.into_iter().flatten().chain(usual).find_map(|url| {
            let bytes = images::fetch(http, &images::Source::from(url))?;
            image(&bytes, width, height)
        });
        if let Some(image) = image {
            arrived(&GAMES, key, image);
        }
    });
    None
}

// ---- hiding someone's picture, on this PC only

thread_local! {
    /// As kept in the database, once read.
    static HIDES: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
}

fn hides<T>(look: impl FnOnce(&mut HashSet<String>) -> T) -> T {
    HIDES.with(|hides| {
        look(
            hides
                .borrow_mut()
                .get_or_insert_with(|| app::db().get(HIDDEN).unwrap_or_default()),
        )
    })
}

pub fn is_hidden(id: &str) -> bool {
    hides(|all| all.contains(id))
}

pub fn hide(id: &str, on: bool, cx: &mut App) {
    hides(|all| {
        if on {
            all.insert(id.to_string());
        } else {
            all.remove(id);
        }
        let _ = app::db().put(HIDDEN, all);
    });
    if let Some(friends) = service::entity(cx) {
        friends.update(cx, |_, cx| cx.notify());
    }
}

// ---- the player's own

/// Asks for an image, lets the player cut a square of it, and sends that.
pub fn choose(cx: &mut App) {
    if service::entity(cx).is_none() {
        return;
    }
    let label = tr("friends.images").to_string();
    ui_thread::spawn(
        "friends-picture",
        move || {
            // answers the dialog in scripted runs
            if let Some(path) = std::env::var_os("HYDRA_DEV_PICK_FILE") {
                return Some(PathBuf::from(path));
            }
            crate::services::file_dialog::FileDialog::new()
                .add_filter(&label, &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                .pick_file()
        },
        |picked, cx| {
            if let Some(path) = picked {
                crop(path, cx);
            }
        },
    );
}

fn crop(path: PathBuf, cx: &mut App) {
    image_crop::open(
        image_crop::Request {
            path,
            output: (PICTURE, PICTURE),
            preserve_source_aspect: false,
            max_frame_width: None,
            title: tr("friends.your_picture"),
            description: Some(tr("friends.picture_hint")),
            error_message: tr("friends.bad_image"),
            max_bytes: Some(LARGEST),
            too_large_message: tr("friends.image_too_large"),
            dimensions_message: image_crop::dimensions_message(),
            unsupported_message: tr("friends.bad_image"),
            labels: image_crop::Labels::profile(),
            on_apply: Box::new(|cropped, cx| {
                let Some(friends) = service::entity(cx) else {
                    return;
                };
                friends.update(cx, |friends, cx| {
                    let weak = cx.entity().downgrade();
                    friends.with_server(
                        move |server, session| {
                            let png = plain(&cropped);
                            let _ = std::fs::remove_file(&cropped);
                            let refused =
                                || hydra_core::friends::Error::Refused("bad_picture".into());
                            server.put_picture(session, png.ok_or_else(refused)?)
                        },
                        move |answer, cx| {
                            match answer {
                                Ok(()) => toast::success(tr("friends.picture_set"), cx),
                                Err(error) => toast::error(super::why(&error), cx),
                            }
                            let _ = weak.update(cx, |friends, cx| friends.read(cx));
                        },
                    );
                });
            }),
            on_close: Box::new(|_| {}),
        },
        cx,
    );
}

/// The cut square as a new PNG of nothing but its pixels: no place, date or
/// name a photo may carry.
fn plain(path: &std::path::Path) -> Option<Vec<u8>> {
    let image = images::open_path(path)?.to_rgb8();
    let image = ::image::imageops::resize(
        &image,
        PICTURE,
        PICTURE,
        ::image::imageops::FilterType::Lanczos3,
    );
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, ::image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}
