//! Archives made to write outside the folder they are unpacked into.

use std::io::Write;
use std::path::{Path, PathBuf};

use hydra_archive::{extract_archive, seven_zip, Request};
use zip::write::SimpleFileOptions;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("archive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("out")).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Zip = zip::ZipWriter<std::fs::File>;

/// A zip with one good file, then what `write` adds.
fn archive(at: &Path, write: impl FnOnce(&mut Zip)) {
    let mut zip = Zip::new(std::fs::File::create(at).unwrap());
    zip.start_file("game.txt", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"game").unwrap();
    write(&mut zip);
    zip.finish().unwrap();
}

/// What lies beside the output folder and the archive.
fn outside(root: &Path) -> Vec<String> {
    std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "out" && name != "a.zip")
        .collect()
}

/// Unpacks with 7-Zip and in place: neither may write outside.
fn stays_inside(name: &str, write: impl Fn(&mut Zip)) {
    for in_place in [false, true] {
        let folder = Folder::new(&format!("{name}-{in_place}"));
        let (file, output) = (folder.0.join("a.zip"), folder.0.join("out"));
        archive(&file, &write);
        let request = Request {
            file: &file,
            output: &output,
            in_place,
            resume: false,
            in_place_enabled: in_place,
        };
        // refusing the archive is as good as leaving the entry out
        let _ = extract_archive(request, &|| {}, &|| {}, &|_| {});
        let found = outside(&folder.0);
        assert!(found.is_empty(), "{name}, in place {in_place}: {found:?}");
    }
}

#[test]
fn a_name_cannot_climb_out() {
    let names = ["../stray.txt", "a/../../stray.txt", "..\\stray.txt"];
    for (index, name) in names.into_iter().enumerate() {
        stays_inside(&format!("climb-{index}"), |zip| {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"stray").unwrap();
        });
    }
}

#[test]
fn a_full_path_stays_inside() {
    let target = std::env::temp_dir().join(format!("stray-{}.txt", std::process::id()));
    let name = target.to_string_lossy().into_owned();
    stays_inside("full", |zip| {
        zip.start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"stray").unwrap();
    });
    assert!(!target.exists());
}

#[test]
fn a_link_cannot_lead_out() {
    stays_inside("link", |zip| {
        let options = SimpleFileOptions::default();
        zip.add_symlink("door", "../", options).unwrap();
        zip.start_file("door/stray.txt", options).unwrap();
        zip.write_all(b"stray").unwrap();
    });
}

#[test]
fn a_good_archive_still_opens() {
    let folder = Folder::new("good");
    let (file, output) = (folder.0.join("a.zip"), folder.0.join("out"));
    archive(&file, |_| {});
    assert_eq!(seven_zip::extract(&file, &output, &|_| {}), Ok(true));
    let text = std::fs::read_to_string(output.join("game.txt")).unwrap();
    assert_eq!(text, "game");
}
