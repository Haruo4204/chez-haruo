//! Installing a finished download by itself, when the user asked for it: which
//! setups can run without their window, and where the game goes.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::layout::Download;

/// On a download: install it once it is done. Taken off when that was tried.
pub const WANTED: &str = "installAfterDownload";
/// On a download: the folder its setup was told to put the game in.
pub const FOLDER: &str = "installFolder";

/// The start of a setup, where its own description is.
const READ: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    Inno,
    Nsis,
}

/// What made the setup, by the name in its description. None for the ones
/// that need their window.
pub fn maker(setup: &Path) -> Option<Maker> {
    let mut bytes = Vec::new();
    std::fs::File::open(setup)
        .ok()?
        .take(READ)
        .read_to_end(&mut bytes)
        .ok()?;
    let says = |name: &[u8]| bytes.windows(name.len()).any(|part| part == name);
    if !bytes.starts_with(b"MZ") {
        None
    } else if says(b"JR.Inno.Setup") {
        Some(Maker::Inno)
    } else if says(b"Nullsoft.NSIS") {
        Some(Maker::Nsis)
    } else {
        None
    }
}

/// What such a setup is started with.
pub fn arguments(maker: Maker, folder: &Path) -> String {
    let folder = folder.to_string_lossy().replace('/', "\\");
    match maker {
        Maker::Inno => {
            format!("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=\"{folder}\"")
        }
        // the folder is last and has no quotes, whatever it holds
        Maker::Nsis => format!("/S /D={folder}"),
    }
}

/// A new folder for the game beside the download, never inside it: clearing
/// the download leaves the game.
pub fn folder(download: &Download, title: &str) -> Option<PathBuf> {
    let place = Path::new(download.get("downloadPath")?.as_str()?);
    let own = download
        .get(crate::manager::torrent::OWN_FOLDER)
        .and_then(Value::as_bool)
        == Some(true);
    let place = if own { place.parent()? } else { place };
    if !place.is_absolute() {
        return None;
    }
    let name = crate::filename::sanitize_filename(title);
    let name = match name.trim() {
        "" => "Game",
        name => name,
    };
    Some(place.join(crate::filename::unused_folder(place, name, |_| false)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn knows_the_setups_that_can_run_hidden() {
        let file = std::env::temp_dir().join(format!("quiet-{}.exe", std::process::id()));
        let told = |bytes: &[u8]| {
            std::fs::write(&file, bytes).unwrap();
            maker(&file)
        };
        assert_eq!(told(b"MZ..name=\"JR.Inno.Setup\".."), Some(Maker::Inno));
        assert_eq!(told(b"MZ..Nullsoft.NSIS.exehead"), Some(Maker::Nsis));
        assert_eq!(told(b"MZ..something else"), None);
        assert_eq!(told(b"JR.Inno.Setup"), None);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(maker(&file), None);
    }

    #[test]
    fn the_game_goes_beside_the_download() {
        let root = std::env::temp_dir().join(format!("quiet-place-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Photos")).unwrap();
        let of = |value: serde_json::Value| value.as_object().unwrap().clone();
        let plain = of(json!({"downloadPath": root, "folderName": "Photos"}));
        assert_eq!(folder(&plain, "Photos"), Some(root.join("Photos (2)")));
        assert_eq!(folder(&plain, "Other"), Some(root.join("Other")));
        let own = of(json!({"downloadPath": root.join("Photos"), "ownFolder": true}));
        assert_eq!(folder(&own, "Photos"), Some(root.join("Photos (2)")));
        assert_eq!(folder(&of(json!({"downloadPath": "here"})), "Photos"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_folder_reaches_the_setup() {
        let folder = Path::new("D:\\My Games\\Photos");
        assert!(arguments(Maker::Inno, folder).ends_with("/DIR=\"D:\\My Games\\Photos\""));
        let mixed = Path::new("D:/My Games\\Photos");
        assert_eq!(
            arguments(Maker::Nsis, mixed),
            arguments(Maker::Nsis, folder)
        );
        assert!(arguments(Maker::Nsis, folder).ends_with("/D=D:\\My Games\\Photos"));
    }
}
