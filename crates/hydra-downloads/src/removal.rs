//! Removing a download's files (not an Epic install), optionally with the
//! archive it was extracted from.

use std::path::{Path, PathBuf};

use hydra_db::{Db, keys};
use serde_json::{Map, Value};

use crate::layout;

fn text(download: &Map<String, Value>, key: &str) -> Option<String> {
    download
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn folder_path(download: &Map<String, Value>) -> Option<PathBuf> {
    let folder = text(download, "folderName")?;
    Some(Path::new(&text(download, "downloadPath").unwrap_or_default()).join(folder))
}

/// `sourceArchiveName` inside the download path, never the folder itself or
/// anything outside it.
fn source_archive_path(download: &Map<String, Value>) -> Option<PathBuf> {
    let name = text(download, "sourceArchiveName")?;
    let base = PathBuf::from(text(download, "downloadPath").unwrap_or_default());
    let archive = base.join(&name);
    if Some(&archive) == folder_path(download).as_ref() {
        return None;
    }
    let relative = Path::new(&name);
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(archive)
}

pub fn source_archive(download: &Map<String, Value>) -> Option<PathBuf> {
    source_archive_path(download).filter(|p| p.is_file())
}

pub fn has_source_archive(db: &Db, id: &str) -> bool {
    db.get_in::<Map<String, Value>>(keys::DOWNLOADS, id)
        .as_ref()
        .and_then(source_archive)
        .is_some()
}

/// (pattern index, base name) for multi-volume names.
fn archive_volume(name: &str) -> Option<(usize, String)> {
    let lower = name.to_lowercase();
    let key = |base: &str| {
        if cfg!(windows) {
            base.to_lowercase()
        } else {
            base.to_string()
        }
    };
    // /^(.*)\.part\d+\.rar$/i
    if let Some(stem) = lower.strip_suffix(".rar")
        && let Some(index) = stem.rfind(".part")
        && stem.len() > index + 5
        && stem[index + 5..].chars().all(|c| c.is_ascii_digit())
    {
        return Some((0, key(&name[..index])));
    }
    // /^(.*\.(?:7z|zip|rar))\.\d{3}$/i
    if lower.len() > 4 {
        let (head, tail) = lower.split_at(lower.len() - 4);
        if tail.starts_with('.')
            && tail[1..].chars().all(|c| c.is_ascii_digit())
            && (head.ends_with(".7z") || head.ends_with(".zip") || head.ends_with(".rar"))
        {
            return Some((1, key(&name[..name.len() - 4])));
        }
    }
    // /^(.*)\.(?:rar|r\d{2})$/i
    if let Some(stem) = lower.strip_suffix(".rar") {
        return Some((2, key(&name[..stem.len()])));
    }
    if lower.len() > 4 {
        let (head, tail) = lower.split_at(lower.len() - 4);
        if tail.starts_with(".r") && tail[2..].chars().all(|c| c.is_ascii_digit()) {
            return Some((2, key(&name[..head.len()])));
        }
    }
    None
}

/// Every volume of the same multi-part set.
pub fn archive_volumes(archive: &Path) -> Vec<PathBuf> {
    let Some(name) = archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
    else {
        return vec![archive.to_path_buf()];
    };
    let Some(volume) = archive_volume(&name) else {
        return vec![archive.to_path_buf()];
    };
    let directory = archive.parent().unwrap_or(Path::new("."));
    let volumes: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| archive_volume(&e.file_name().to_string_lossy()).as_ref() == Some(&volume))
        .map(|e| e.path())
        .collect();
    if volumes.is_empty() {
        vec![archive.to_path_buf()]
    } else {
        volumes
    }
}

fn is_within(path: &str, folder: &Path) -> bool {
    let (path, folder) = (Path::new(path), folder);
    if cfg!(windows) {
        let p = path.to_string_lossy().to_lowercase().replace('/', "\\");
        let f = folder.to_string_lossy().to_lowercase().replace('/', "\\");
        p == f || p.starts_with(&format!("{}\\", f.trim_end_matches('\\')))
    } else {
        path.starts_with(folder)
    }
}

/// A recursive remove for a folder, which also removes a download that is a
/// single file (an archive never extracted) or a link.
fn remove(path: &Path, directory: bool) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    // up to 5 retries, 200 ms apart
    let mut last = None;
    for _ in 0..6 {
        let is_folder = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
        let result = if directory && is_folder {
            std::fs::remove_dir_all(path)
        } else {
            // a Windows folder link or junction goes with remove_dir
            std::fs::remove_file(path).or_else(|error| {
                if directory && path.is_dir() {
                    std::fs::remove_dir(path).map_err(|_| error)
                } else {
                    Err(error)
                }
            })
        };
        match result {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => last = Some(error),
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err(format!(
        "{}: {}",
        path.display(),
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

/// Only something below the download's own folder, and never a drive, a
/// library or a folder of the user's or Windows'.
fn is_removable(download: &Map<String, Value>, folder: &Path) -> bool {
    let root = PathBuf::from(text(download, "downloadPath").unwrap_or_default());
    let checked = hydra_core::storage::Download {
        root: root.clone(),
        name: text(download, "folderName").unwrap_or_default(),
        epic: false,
    };
    if checked.path().is_none() {
        return false;
    }
    !cfg!(windows)
        || folder.is_file()
        || hydra_core::storage::Environment::read(vec![root]).is_game_folder(folder)
}

/// The folder made for a torrent alone, once nothing is left in it.
pub fn remove_own_folder(download: &Map<String, Value>) {
    if download
        .get(crate::manager::torrent::OWN_FOLDER)
        .and_then(Value::as_bool)
        == Some(true)
        && let Some(folder) = text(download, "downloadPath")
    {
        // fails, and changes nothing, while it holds anything
        let _ = std::fs::remove_dir(folder);
    }
}

/// What an extraction that failed left behind: the folder it was filling.
pub fn delete_unfinished_extraction(download: &Map<String, Value>) -> Result<(), String> {
    let Some(name) = text(download, crate::extraction::EXTRACT_TO)
        .filter(|name| crate::filename::is_inside(name))
    else {
        return Ok(());
    };
    let folder = PathBuf::from(text(download, "downloadPath").unwrap_or_default()).join(&name);
    let mut extracted = download.clone();
    extracted.insert("folderName".into(), Value::String(name));
    if folder.exists() && !is_removable(&extracted, &folder) {
        return Err(format!("{} isn't a download's folder", folder.display()));
    }
    remove(&folder, true)
}

/// An archive that couldn't be unpacked, with its other volumes and what came
/// out of it.
pub fn delete_damaged_archive(download: &Map<String, Value>) -> Result<(), String> {
    delete_unfinished_extraction(download)?;
    let Some(archive) = folder_path(download).filter(|path| path.is_file()) else {
        return Ok(());
    };
    if !is_removable(download, &archive) {
        return Err(format!("{} isn't a download", archive.display()));
    }
    for volume in archive_volumes(&archive) {
        remove(&volume, false)?;
    }
    Ok(())
}

/// Removes a Hydra download's files (Epic installs are a TODO).
pub fn delete_game_folder(db: &Db, id: &str, delete_source_archive: bool) -> Result<(), String> {
    let Some(download) = db.get_in::<Map<String, Value>>(keys::DOWNLOADS, id) else {
        return Ok(());
    };
    if download.get("downloader").and_then(Value::as_i64)
        == Some(hydra_core::repacks::Downloader::Epic as i64)
    {
        return Err("TODO(downloads): removing Epic installations".into());
    }
    // the download itself can still go
    if let Err(error) = delete_unfinished_extraction(&download) {
        log::error!("[deleteGameFolder] {error}");
    }
    let folder = folder_path(&download);
    if let Some(folder) = &folder {
        if folder.exists() && !is_removable(&download, folder) {
            return Err(format!("{} isn't a download's folder", folder.display()));
        }
        remove(folder, true)?;
        remove(Path::new(&format!("{}.meta", folder.display())), false)?;
    }
    let volumes = if delete_source_archive {
        source_archive(&download)
            .map(|a| archive_volumes(&a))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for volume in volumes {
        if let Err(error) = remove(&volume, false) {
            log::error!("[deleteGameFolder] Failed to delete source archive {error}");
        }
    }
    remove_own_folder(&download);
    let _ = db.delete_in(keys::DOWNLOADS, id);
    // the layout forgets it
    let downloads = layout::all(db);
    layout::remove(db, id, &downloads);

    let _ = hydra_core::library_actions::update_game_record(db, id, |game| {
        game.insert("installerSizeInBytes".into(), Value::Null);
        let executable = game
            .get("executablePath")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let removed =
            executable.is_empty() || folder.as_ref().is_none_or(|f| is_within(&executable, f));
        if removed {
            game.insert("executablePath".into(), Value::Null);
            game.insert("installedSizeInBytes".into(), Value::Null);
        } else {
            // only its installer went: the library still knows where the
            // installed game came from
            game.insert("downloadedHere".into(), Value::Bool(true));
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_damaged_archive_goes_with_what_came_out_of_it() {
        let root = std::env::temp_dir().join(format!("damaged-{}", std::process::id()));
        for folder in ["Portal", "Mine"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("a.bin"), b"x").unwrap();
        }
        std::fs::write(root.join("Portal.zip"), b"half").unwrap();
        std::fs::write(root.join("Other.zip"), b"mine").unwrap();
        let record = |to: &str| {
            json!({ "downloadPath": root, "folderName": "Portal.zip", "extractTo": to })
                .as_object()
                .cloned()
                .unwrap()
        };
        delete_damaged_archive(&record("Portal")).unwrap();
        assert!(!root.join("Portal").exists() && !root.join("Portal.zip").exists());
        assert!(root.join("Mine/a.bin").exists() && root.join("Other.zip").exists());
        // a record can't point outside its folder
        delete_unfinished_extraction(&record("../Mine")).unwrap();
        delete_unfinished_extraction(&record("")).unwrap();
        assert!(root.join("Mine/a.bin").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
