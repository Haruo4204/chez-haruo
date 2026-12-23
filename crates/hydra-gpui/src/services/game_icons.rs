//! Pictures for games that come without artwork: the icon of the game itself,
//! read from this PC (Riot's own icon file, else the program's icon), saved as
//! a PNG with the app's data and used as the game's icon. The library frames
//! it on the card until the user picks a cover. Nothing is looked up online.

use std::path::Path;

use hydra_db::{Db, keys};
use image::RgbaImage;
use serde_json::{Value, json};

/// The largest size Windows keeps an icon in.
const ICON_SIZE: u32 = 256;

/// Worker thread: gives every game without an icon its own. True when a game
/// changed.
pub fn fill_missing(db: &Db) -> bool {
    let mut changed = false;
    for (key, game) in db.entries::<Value>(keys::GAMES).unwrap_or_default() {
        let text = |field: &str| {
            game.get(field)
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
        };
        // the other shops' artwork comes with the game
        if text("shop") != Some("custom")
            || game.get("isDeleted").and_then(Value::as_bool) == Some(true)
            || text("iconUrl").is_some()
        {
            continue;
        }
        let Some(program) = text("executablePath").map(Path::new) else {
            continue;
        };
        let Some(picture) = icon_of(program) else {
            continue;
        };
        match save(&key, &picture) {
            Ok(url) => {
                let stored = db.update_in(keys::GAMES, &key, |game: &mut Value| {
                    game["iconUrl"] = json!(url);
                });
                match stored {
                    Ok(_) => changed = true,
                    Err(error) => log::error!("[GameIcons] {key}: {error}"),
                }
            }
            Err(error) => log::error!("[GameIcons] Couldn't save the icon of {key}: {error}"),
        }
    }
    changed
}

fn icon_of(program: &Path) -> Option<RgbaImage> {
    if let Some(icon) = hydra_core::riot::icon_of(program)
        && let Ok(image) = image::open(icon)
    {
        return Some(image.to_rgba8());
    }
    if let Some(logo) = xbox_logo(program)
        && let Ok(image) = image::open(logo)
    {
        return Some(image.to_rgba8());
    }
    program.is_file().then(|| program_icon(program)).flatten()
}

/// The logo an Xbox app game names in the `MicrosoftGame.Config` beside its
/// program (its launch helper has no icon).
fn xbox_logo(program: &Path) -> Option<std::path::PathBuf> {
    let folder = program.parent()?;
    let config = std::fs::read_to_string(folder.join("MicrosoftGame.Config")).ok()?;
    let name = config
        .split_once("Square150x150Logo=\"")?
        .1
        .split_once('"')?
        .0;
    // a plain file name: the config must not point out of the game's folder
    let plain = Path::new(name).components().count() == 1 && !name.contains("..");
    let logo = folder.join(name);
    (plain && logo.is_file()).then_some(logo)
}

/// Saves the picture and returns its `local:` address. The name follows the
/// game, so a game added again reuses its file.
fn save(key: &str, picture: &RgbaImage) -> Result<String, String> {
    let folder = hydra_db::paths::native_user_data()
        .ok_or("no data folder")?
        .join("Assets")
        .join("game-icons");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let name: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = folder.join(format!("{name}.png"));
    picture.save(&path).map_err(|e| e.to_string())?;
    Ok(format!("local:{}", path.display()))
}

#[cfg(not(windows))]
fn program_icon(_program: &Path) -> Option<RgbaImage> {
    None
}

/// The program's own icon, at its largest.
#[cfg(windows)]
fn program_icon(program: &Path) -> Option<RgbaImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, PrivateExtractIconsW};

    // the call reads a fixed-size path
    const MAX_PATH: usize = 260;
    let mut wide: Vec<u16> = program.as_os_str().encode_wide().collect();
    if wide.len() >= MAX_PATH {
        return None;
    }
    wide.resize(MAX_PATH, 0);
    // SAFETY: a full-length zero-terminated path and room for the one icon
    // asked for, which is destroyed after it is read.
    unsafe {
        let mut icon = std::ptr::null_mut();
        let found = PrivateExtractIconsW(
            wide.as_ptr(),
            0,
            ICON_SIZE as i32,
            ICON_SIZE as i32,
            &mut icon,
            std::ptr::null_mut(),
            1,
            0,
        );
        if found == 0 || found == u32::MAX || icon.is_null() {
            return None;
        }
        let picture = icon_rgba(icon);
        DestroyIcon(icon);
        picture
    }
}

/// An HICON's colour bitmap as RGBA (the mask gives the alpha of icons
/// without one).
///
/// # Safety
/// `icon` must be a valid icon handle.
#[cfg(windows)]
unsafe fn icon_rgba(icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> Option<RgbaImage> {
    use std::ffi::c_void;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
        GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    // SAFETY (for the block): the caller's handle; the bitmaps GetIconInfo
    // makes are ours and deleted below.
    unsafe {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut info) == 0 {
            return None;
        }
        let read = |bitmap: HBITMAP| -> Option<(u32, u32, Vec<u8>)> {
            if bitmap.is_null() {
                return None;
            }
            let mut bm: BITMAP = std::mem::zeroed();
            if GetObjectW(
                bitmap,
                std::mem::size_of::<BITMAP>() as i32,
                &mut bm as *mut BITMAP as *mut c_void,
            ) == 0
            {
                return None;
            }
            let (width, height) = (bm.bmWidth, bm.bmHeight);
            if width <= 0 || height <= 0 {
                return None;
            }
            let mut header: BITMAPINFO = std::mem::zeroed();
            header.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            header.bmiHeader.biWidth = width;
            // top-down rows
            header.bmiHeader.biHeight = -height;
            header.bmiHeader.biPlanes = 1;
            header.bmiHeader.biBitCount = 32;
            header.bmiHeader.biCompression = BI_RGB;
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            let dc = GetDC(std::ptr::null_mut());
            let lines = GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                pixels.as_mut_ptr() as *mut c_void,
                &mut header,
                DIB_RGB_COLORS,
            );
            ReleaseDC(std::ptr::null_mut(), dc);
            (lines > 0).then_some((width as u32, height as u32, pixels))
        };
        let color = read(info.hbmColor);
        let mask = read(info.hbmMask);
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask);
        }
        let (width, height, mut pixels) = color?;
        let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
        for (i, px) in pixels.chunks_exact_mut(4).enumerate() {
            // BGRA to RGBA
            px.swap(0, 2);
            if !has_alpha {
                // the AND mask: black keeps the pixel
                let opaque = mask
                    .as_ref()
                    .and_then(|(_, _, m)| m.get(i * 4))
                    .is_none_or(|v| *v == 0);
                px[3] = if opaque { 255 } else { 0 };
            }
        }
        RgbaImage::from_raw(width, height, pixels)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn reads_a_programs_icon() {
        let explorer = Path::new(r"C:\Windows\explorer.exe");
        let icon = program_icon(explorer).expect("Explorer has an icon");
        assert_eq!(icon.dimensions(), (ICON_SIZE, ICON_SIZE));
        assert!(icon.pixels().any(|pixel| pixel.0[3] == 255));
    }

    #[test]
    fn a_missing_program_has_none() {
        assert!(icon_of(Path::new(r"C:\nowhere\game.exe")).is_none());
    }
}
