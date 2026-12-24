//! Archives made to write outside the folder they are unpacked into.

use std::cell::Cell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
        .filter(|name| !["out", "a.zip", "a.7z", "a.rar", "a.tar"].contains(&name.as_str()))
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

/// The formats written by hand below. Tar is not an extension Hydra extracts,
/// but 7-Zip opens one whatever it is called. RAR is RAR5, stored.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    SevenZip,
    Rar,
    Tar,
}

impl Kind {
    fn file_name(self) -> &'static str {
        match self {
            Kind::SevenZip => "a.7z",
            Kind::Rar => "a.rar",
            Kind::Tar => "a.tar",
        }
    }
}

const KINDS: [Kind; 3] = [Kind::SevenZip, Kind::Rar, Kind::Tar];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    Symbolic,
    /// Windows only, and unlike a symbolic link it needs no special rights.
    Junction,
}

/// A file, or a link when `link` is set: `data` is then where it leads.
struct Entry {
    name: String,
    data: String,
    link: Option<Link>,
}

fn file(name: &str, data: &str) -> Entry {
    Entry {
        name: name.into(),
        data: data.into(),
        link: None,
    }
}

fn link(name: &str, target: &str, link: Link) -> Entry {
    Entry {
        name: name.into(),
        data: target.into(),
        link: Some(link),
    }
}

/// An uncompressed archive of one good file, then `entries`.
fn by_hand(kind: Kind, at: &Path, entries: Vec<Entry>) {
    let mut all = vec![file("game.txt", "game")];
    all.extend(entries);
    let bytes = match kind {
        Kind::SevenZip => seven_zip_bytes(&all),
        Kind::Rar => rar_bytes(&all),
        Kind::Tar => tar_bytes(&all),
    };
    std::fs::write(at, bytes).unwrap();
}

fn crc32(bytes: &[u8]) -> [u8; 4] {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 * (crc & 1));
        }
    }
    (!crc).to_le_bytes()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// What NTFS keeps for a junction: its tag, then the target twice.
fn junction_data(target: &str) -> Vec<u8> {
    let real = utf16(&format!("\\??\\{target}"));
    let shown = utf16(target);
    let (real_size, shown_size) = (real.len() as u16, shown.len() as u16);
    let mut data = 0xA000_0003_u32.to_le_bytes().to_vec();
    let sizes = [
        real_size + shown_size + 12,
        0,
        0,
        real_size,
        real_size + 2,
        shown_size,
    ];
    data.extend(sizes.into_iter().flat_map(u16::to_le_bytes));
    data.extend([real, vec![0, 0], shown, vec![0, 0]].concat());
    data
}

fn seven_zip_bytes(entries: &[Entry]) -> Vec<u8> {
    // a number in its longest form
    let number = |n: usize| [&[0xFF][..], &(n as u64).to_le_bytes()].concat();
    let (mut data, mut names) = (Vec::new(), vec![0]);
    let (mut sizes, mut sums, mut attributes) = (Vec::new(), vec![1], vec![1, 0]);
    for (index, entry) in entries.iter().enumerate() {
        let (attribute, content) = match entry.link {
            None => (0x20_u32, entry.data.clone().into_bytes()),
            // a Unix mode in the upper half
            Some(Link::Symbolic) => (0xA1FF_8000, entry.data.clone().into_bytes()),
            Some(Link::Junction) => (0x410, junction_data(&entry.data)),
        };
        names.extend(utf16(&entry.name));
        names.extend([0, 0]);
        attributes.extend(attribute.to_le_bytes());
        sums.extend(crc32(&content));
        // the last size is left out: it is what remains
        if index + 1 < entries.len() {
            sizes.extend(number(content.len()));
        }
        data.extend(content);
    }
    let header = [
        // one packed stream
        vec![1, 4, 6, 0, 1, 9],
        number(data.len()),
        // one folder, "copy" as its only method
        vec![0, 7, 0x0B, 1, 0, 1, 1, 0, 0x0C],
        number(data.len()),
        // the files in it
        vec![0, 8, 0x0D],
        number(entries.len()),
        [vec![9], sizes, vec![0x0A], sums, vec![0, 0]].concat(),
        [vec![5], number(entries.len())].concat(),
        [vec![0x11], number(names.len()), names].concat(),
        [vec![0x15], number(attributes.len()), attributes].concat(),
        vec![0, 0],
    ]
    .concat();
    let start = [
        &(data.len() as u64).to_le_bytes()[..],
        &(header.len() as u64).to_le_bytes(),
        &crc32(&header),
    ]
    .concat();
    let magic = b"7z\xBC\xAF\x27\x1C\x00\x04";
    [&magic[..], &crc32(&start), &start, &data, &header].concat()
}

fn rar_bytes(entries: &[Entry]) -> Vec<u8> {
    // seven bits a byte, the lowest first
    fn number(mut n: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        while n > 0x7F {
            bytes.push(n as u8 | 0x80);
            n >>= 7;
        }
        bytes.push(n as u8);
        bytes
    }
    fn block(content: Vec<u8>) -> Vec<u8> {
        let sized = [number(content.len()), content].concat();
        [crc32(&sized).to_vec(), sized].concat()
    }
    let text = |text: &str| [number(text.len()), text.as_bytes().to_vec()].concat();
    let mut bytes = [b"Rar!\x1A\x07\x01\x00".to_vec(), block(vec![1, 0, 0])].concat();
    for entry in entries {
        let (attribute, data, extra) = match entry.link {
            None => (0x20, entry.data.as_str(), Vec::new()),
            Some(kind) => {
                // a redirection: which sort, to a folder, where to
                let (sort, target) = match kind {
                    Link::Symbolic => (1, entry.data.clone()),
                    Link::Junction => (3, format!("\\??\\{}", entry.data)),
                };
                let record = [vec![5, sort, 1], text(&target)].concat();
                (0x410, "", [number(record.len()), record].concat())
            }
        };
        bytes.extend(block(
            [
                // a file, with an extra part and data
                vec![2, 3],
                number(extra.len()),
                number(data.len()),
                // a checksum follows the size and attributes
                vec![4],
                number(data.len()),
                number(attribute),
                crc32(data.as_bytes()).to_vec(),
                // stored, on Windows
                vec![0, 0],
                text(&entry.name),
                extra,
            ]
            .concat(),
        ));
        bytes.extend(data.as_bytes());
    }
    bytes.extend(block(vec![5, 0, 0]));
    bytes
}

fn tar_bytes(entries: &[Entry]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in entries {
        let (sort, data, target) = match entry.link {
            None => (b'0', entry.data.as_str(), ""),
            Some(_) => (b'2', "", entry.data.as_str()),
        };
        let mut header = [0; 512];
        let mut put = |at: usize, text: &str| {
            header[at..at + text.len()].copy_from_slice(text.as_bytes());
        };
        assert!(entry.name.len() <= 100 && target.len() <= 100);
        put(0, &entry.name);
        put(100, "0000644\0");
        put(108, "0000000\0");
        put(116, "0000000\0");
        put(124, &format!("{:011o}\0", data.len()));
        put(136, "00000000000\0");
        put(148, "        ");
        put(157, target);
        put(257, "ustar\x0000");
        header[156] = sort;
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        bytes.extend(header);
        bytes.extend(data.as_bytes());
        bytes.resize(bytes.len().next_multiple_of(512), 0);
    }
    bytes.resize(bytes.len() + 1024, 0);
    bytes
}

/// One spelling for a path: 7-Zip lists `/` as `\` on Windows, and a `\` it
/// does not take for a separator as `_`.
fn plain(text: &str) -> String {
    text.replace(['\\', '_', '\u{F05C}'], "/")
}

/// What 7-Zip says about every entry.
fn details(archive: &Path) -> String {
    let output = Command::new(seven_zip::binary())
        .args(["l", "-slt", "-ba", "-spd", "-p"])
        .arg(archive)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    plain(&String::from_utf8_lossy(&output.stdout))
}

/// Unpacks into the folder's `out`, and says whether it was done in place.
fn unpack(folder: &Folder, archive: &Path, in_place: bool) -> bool {
    let refused = Cell::new(false);
    let request = Request {
        file: archive,
        output: &folder.0.join("out"),
        in_place,
        resume: false,
        in_place_enabled: in_place,
    };
    // refusing the archive is as good as leaving the entry out
    let _ = extract_archive(request, &|| {}, &|| refused.set(true), &|_| {});
    in_place && !refused.get()
}

/// `stays_inside`, for one stray file in each format written by hand.
/// `name` is given the folder around the output folder.
fn stray_stays_inside(test: &str, name: impl Fn(&Path) -> String) {
    for kind in KINDS {
        for in_place in [false, true] {
            let folder = Folder::new(&format!("{test}-{kind:?}-{in_place}"));
            let (archive, name) = (folder.0.join(kind.file_name()), name(&folder.0));
            by_hand(kind, &archive, vec![file(&name, "stray")]);
            // the archive opens, and the name is in it as written
            let names = seven_zip::list_files(&archive).unwrap();
            let names: Vec<String> = names.iter().map(|name| plain(name)).collect();
            assert_eq!(names, ["game.txt".to_string(), plain(&name)], "{kind:?}");
            unpack(&folder, &archive, in_place);
            let found = outside(&folder.0);
            assert!(
                found.is_empty(),
                "{name}, {kind:?}, in place {in_place}: {found:?}"
            );
        }
    }
}

#[test]
fn a_good_archive_by_hand_opens() {
    for kind in KINDS {
        for in_place in [false, true] {
            let folder = Folder::new(&format!("good-{kind:?}-{in_place}"));
            let archive = folder.0.join(kind.file_name());
            by_hand(kind, &archive, vec![file("data/more.txt", "more")]);
            // else the in-place half of these tests would only try 7-Zip
            let was = unpack(&folder, &archive, in_place);
            assert_eq!(was, in_place, "{kind:?}");
            for (name, text) in [("game.txt", "game"), ("data/more.txt", "more")] {
                let found = std::fs::read_to_string(folder.0.join("out").join(name));
                assert_eq!(found.unwrap(), text, "{kind:?}, in place {in_place}");
            }
        }
    }
}

#[test]
fn a_name_by_hand_cannot_climb_out() {
    let names = ["../stray.txt", "a/../../stray.txt", "..\\stray.txt"];
    for (index, name) in names.into_iter().enumerate() {
        stray_stays_inside(&format!("hand-climb-{index}"), |_| name.into());
    }
}

/// The path of a stray file beside the output folder, with `/`.
fn full_path(root: &Path) -> String {
    root.join("stray.txt").to_string_lossy().replace('\\', "/")
}

/// The same without its drive, if it has one.
fn full_path_without_drive(root: &Path) -> String {
    let path = full_path(root);
    path[path.find('/').unwrap()..].to_string()
}

#[test]
fn a_full_path_by_hand_stays_inside() {
    stray_stays_inside("hand-full", full_path);
    stray_stays_inside("hand-no-drive", full_path_without_drive);
    stray_stays_inside("hand-native", |root| {
        root.join("stray.txt").to_string_lossy().into_owned()
    });
}

/// The archives of the test above do write outside once 7-Zip is told to
/// trust full paths (-spf).
#[test]
fn a_full_path_by_hand_is_a_real_threat() {
    for kind in KINDS {
        for name in [full_path, full_path_without_drive] {
            let folder = Folder::new(&format!("hand-trusted-{kind:?}"));
            let archive = folder.0.join(kind.file_name());
            by_hand(kind, &archive, vec![file(&name(&folder.0), "stray")]);
            Command::new(seven_zip::binary())
                .args(["x", "-y", "-spf", "-p"])
                .arg(&archive)
                .current_dir(folder.0.join("out"))
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert_eq!(outside(&folder.0), ["stray.txt"], "{kind:?}");
        }
    }
}

/// 7-Zip makes links last, so a link only helps the next archive unpacked
/// into the same folder: each link is tried with a file behind it in the same
/// archive, then in a second one.
#[test]
fn a_link_by_hand_cannot_lead_out() {
    for kind in KINDS {
        for sort in [Link::Symbolic, Link::Junction] {
            // tar has no junctions
            if sort == Link::Junction && (kind == Kind::Tar || !cfg!(windows)) {
                continue;
            }
            for (index, in_place) in [(0, false), (0, true), (1, false), (1, true)] {
                let test = format!("hand-link-{kind:?}-{sort:?}-{index}-{in_place}");
                let folder = Folder::new(&test);
                let (root, output) = (&folder.0, folder.0.join("out"));
                let target = match (index, sort) {
                    (0, _) => root.to_string_lossy().into_owned(),
                    (_, Link::Symbolic) => "..".into(),
                    (_, Link::Junction) => format!("{}\\..", output.display()),
                };
                let archive = root.join(kind.file_name());
                let stray = || file("door/stray.txt", "stray");
                by_hand(kind, &archive, vec![link("door", &target, sort), stray()]);
                // 7-Zip sees a link; a 7z has its target in the data
                let listed = details(&archive);
                let seen = match (kind, sort) {
                    (Kind::SevenZip, Link::Symbolic) => "lrwxrwxrwx".to_string(),
                    (Kind::SevenZip, Link::Junction) => "Attributes = DL".to_string(),
                    (_, Link::Symbolic) => format!("Symbolic Link = {}", plain(&target)),
                    (_, Link::Junction) => format!("Symbolic Link = /??/{}", plain(&target)),
                };
                assert!(listed.contains(&seen), "{test}: {listed}");
                assert!(listed.contains("Path = door/stray.txt"), "{test}");
                unpack(&folder, &archive, in_place);
                assert!(outside(root).is_empty(), "{test}");
                // the link itself, if there is one, leads nowhere outside
                if let Ok(led) = output.join("door").canonicalize() {
                    let inside = led.starts_with(output.canonicalize().unwrap());
                    assert!(inside, "{test}: {}", led.display());
                }
                by_hand(kind, &archive, vec![stray()]);
                unpack(&folder, &archive, in_place);
                assert!(outside(root).is_empty(), "{test}, second archive");
            }
        }
    }
}

/// The second archive of the test above does write outside once a link that
/// leads there is in place.
#[test]
fn a_link_by_hand_is_a_real_threat() {
    for kind in KINDS {
        let folder = Folder::new(&format!("hand-door-{kind:?}"));
        let door = folder.0.join("out").join("door");
        #[cfg(windows)]
        {
            let made = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&door, &folder.0])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&folder.0, &door).unwrap();
        let archive = folder.0.join(kind.file_name());
        by_hand(kind, &archive, vec![file("door/stray.txt", "stray")]);
        unpack(&folder, &archive, false);
        assert_eq!(outside(&folder.0), ["stray.txt"], "{kind:?}");
    }
}
