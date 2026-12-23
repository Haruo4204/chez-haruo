//! Icons, images and fonts embedded in the binary: the icons and fonts the
//! app draws with (assets/). `pixel_icons` stand in for the smooth ones.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

// Every file under assets/icons and assets/images, from build.rs.
include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

static INLINE: &[(&str, &str)] = &[
    (
        "caption-minimize",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M0 5.5H10" stroke="#fff" stroke-width="1" fill="none"/></svg>"##,
    ),
    (
        "caption-maximize",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M0.5 0.5H9.5V9.5H0.5Z" stroke="#fff" stroke-width="1" fill="none"/></svg>"##,
    ),
    (
        "caption-restore",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M2.5 0.5H9.5V7.5M0.5 2.5H7.5V9.5H0.5Z" stroke="#fff" stroke-width="1" fill="none"/></svg>"##,
    ),
    (
        "caption-close",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><path d="M0 0L10 10M10 0L0 10" stroke="#fff" stroke-width="1" fill="none"/></svg>"##,
    ),
    (
        // the top border of a 22px, 2px ring (local-screenshot-tile__spinner's
        // border-top-color)
        "ring-arc-22",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="22" height="22" viewBox="0 0 22 22"><path d="M3.93 3.93A10 10 0 0 1 18.07 3.93" stroke="#fff" stroke-width="2" fill="none"/></svg>"##,
    ),
    (
        "download-idle",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#fff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.75 9.75V12.25C1.75 12.802 2.198 13.25 2.75 13.25H13.25C13.802 13.25 14.25 12.802 14.25 12.25V9.75"/><path d="M8 2V9.5M4.75 6.25L8 9.5L11.25 6.25"/></svg>"##,
    ),
];

pub static FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/HankenGrotesk-Regular.ttf"),
    include_bytes!("../assets/fonts/HankenGrotesk-Medium.ttf"),
    include_bytes!("../assets/fonts/HankenGrotesk-SemiBold.ttf"),
    include_bytes!("../assets/fonts/HankenGrotesk-Bold.ttf"),
    include_bytes!("../assets/fonts/PixelifySans-Regular.ttf"),
    include_bytes!("../assets/fonts/PixelifySans-Medium.ttf"),
    include_bytes!("../assets/fonts/PixelifySans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/PixelifySans-Bold.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Medium.ttf"),
    include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Bold.ttf"),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let named = |p: &str| Some(p.strip_prefix("icons/")?.strip_suffix(".svg")?.to_owned());
        if let Some(svg) = named(path).and_then(|name| crate::pixel_icons::svg(&name)) {
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        if let Some((_, bytes)) = EMBEDDED.iter().find(|(n, _)| *n == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"))
            .unwrap_or(path);
        if let Some((_, svg)) = INLINE.iter().find(|(n, _)| *n == name) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        Ok(None)
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(EMBEDDED
            .iter()
            .map(|(n, _)| SharedString::from(*n))
            .chain(
                INLINE
                    .iter()
                    .map(|(n, _)| SharedString::from(format!("icons/{n}.svg"))),
            )
            .collect())
    }
}

/// The path GPUI's `svg()` element asks the asset source for.
pub fn icon(name: &str) -> SharedString {
    SharedString::from(format!("icons/{name}.svg"))
}

/// Raw bytes of an embedded asset (`images/chat-empty.svg`).
pub fn bytes(path: &str) -> Option<&'static [u8]> {
    EMBEDDED.iter().find(|(n, _)| *n == path).map(|(_, b)| *b)
}
