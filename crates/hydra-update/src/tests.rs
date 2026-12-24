//! The updater against a small web server on this PC.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ring::signature::{Ed25519KeyPair, KeyPair};

use super::*;

struct Site {
    url: String,
    key: Ed25519KeyPair,
    folder: PathBuf,
}

impl Site {
    /// Serves the files in `folder` until the test ends.
    fn new(name: &str) -> Site {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let folder = std::env::temp_dir().join(format!("updates-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("site")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let site = folder.join("site");
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().and_then(Result::ok).unwrap_or_default();
                for line in lines.map_while(Result::ok) {
                    if line.is_empty() {
                        break;
                    }
                }
                let name = first
                    .split(' ')
                    .nth(1)
                    .unwrap_or("/")
                    .trim_start_matches('/');
                let mut stream = stream;
                let (status, body) = match std::fs::read(site.join(name)) {
                    Ok(body) => ("200 OK", body),
                    Err(_) => ("404 Not Found", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        let random = ring::rand::SystemRandom::new();
        let key = Ed25519KeyPair::generate_pkcs8(&random).unwrap();
        Site {
            url,
            key: Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap(),
            folder,
        }
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.folder.join("site").join(name), bytes).unwrap();
    }

    /// A release holding `app.exe`, signed.
    fn publish(&self, version: &str) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("App/app.exe", options).unwrap();
        zip.write_all(version.as_bytes()).unwrap();
        let zip = zip.finish().unwrap().into_inner();
        self.put("app.zip", &zip);
        let mut hash = verify::Hasher::default();
        hash.update(&zip);
        let info = format!(
            "version: {version}\nnotes: |\n  - One thing\n  - Another\nfiles:\n  - url: app.zip\n    sha512: {}\n    size: {}\n",
            hash.finish_base64(),
            zip.len()
        );
        self.put("latest.yml", info.as_bytes());
        let signature = STANDARD.encode(self.key.sign(info.as_bytes()));
        self.put("latest.yml.sig", signature.as_bytes());
    }

    fn config(&self) -> Config {
        let key = STANDARD.encode(self.key.public_key().as_ref());
        Config::new(self.url.clone(), &key, String::new()).unwrap()
    }

    fn check(&self, current: &str) -> Result<Option<Release>, String> {
        check(&client(), &self.config(), &self.target(), current)
    }

    fn target(&self) -> Target {
        Target::Folder {
            dir: self.folder.join("app"),
            exe_name: "app.exe".into(),
        }
    }

    fn download(&self, release: &Release) -> Result<PathBuf, String> {
        let never = AtomicBool::new(false);
        let folder = self.folder.join("updater");
        download::download(&client(), release, &folder, &mut |_, _| {}, &never)
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn an_update_is_found_installed_and_undone() {
    let site = Site::new("whole");
    site.publish("1.1.0");
    let app = site.folder.join("app");
    std::fs::create_dir_all(app.join("data")).unwrap();
    std::fs::write(app.join("app.exe"), "1.0.0").unwrap();
    std::fs::write(app.join("data").join("games"), "mine").unwrap();
    let updater = site.folder.join("updater");

    let release = site.check("1.0.0").unwrap().unwrap();
    assert_eq!(release.version(), "1.1.0");
    assert_eq!(
        release.info.notes.as_deref(),
        Some("- One thing\n- Another\n")
    );
    let file = site.download(&release).unwrap();
    let staged = stage::stage(&updater, &release, &file, &site.target()).unwrap();
    assert_eq!(read(&app.join("app.exe")), "1.0.0");
    apply::apply(&updater, &staged, &site.target(), "1.0.0").unwrap();
    assert_eq!(read(&app.join("app.exe")), "1.1.0");
    assert_eq!(read(&app.join("data").join("games")), "mine");
    assert!(site.check("1.1.0").unwrap().is_none());

    // a build that keeps dying goes away; there is nothing to start here
    for _ in 0..=health::MAX_UNCONFIRMED_STARTS {
        health::on_start(&updater, "1.1.0");
    }
    assert_eq!(read(&app.join("app.exe")), "1.0.0");
    assert_eq!(read(&app.join("data").join("games")), "mine");
    assert_eq!(health::refused(&updater), ["1.1.0"]);
}

#[test]
fn only_the_right_signature_is_accepted() {
    let site = Site::new("signature");
    site.publish("1.1.0");
    let info = read(&site.folder.join("site").join("latest.yml"));
    site.put("latest.yml", info.replace("1.1.0", "9.9.9").as_bytes());
    assert!(site.check("1.0.0").is_err());

    let other = Site::new("other");
    site.publish("1.1.0");
    let forged = STANDARD.encode(other.key.sign(info.as_bytes()));
    site.put("latest.yml.sig", forged.as_bytes());
    assert!(site.check("1.0.0").is_err());

    std::fs::remove_file(site.folder.join("site").join("latest.yml.sig")).unwrap();
    assert!(site.check("1.0.0").is_err());
}

#[test]
fn an_older_version_is_not_offered() {
    let site = Site::new("older");
    site.publish("0.9.0");
    assert!(site.check("1.0.0").unwrap().is_none());
}

#[test]
fn a_changed_file_is_refused() {
    let site = Site::new("changed");
    site.publish("1.1.0");
    let release = site.check("1.0.0").unwrap().unwrap();
    let zip = site.folder.join("site").join("app.zip");
    let mut bytes = std::fs::read(&zip).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    site.put("app.zip", &bytes);
    assert!(site.download(&release).is_err());
    bytes.extend([0; 4096]);
    site.put("app.zip", &bytes);
    assert!(site.download(&release).unwrap_err().contains("larger"));
}

#[test]
fn a_zip_cannot_write_outside_its_folder() {
    let folder = std::env::temp_dir().join(format!("updates-zip-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for name in ["../out.txt", "a/../../out.txt", "/out.txt", "C:/out.txt"] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        let file = folder.join("bad.zip");
        std::fs::write(&file, zip.finish().unwrap().into_inner()).unwrap();
        let _ = stage::unzip(&file, &folder.join("in"));
        assert!(!folder.join("out.txt").exists(), "{name}");
        assert!(!Path::new("/out.txt").exists(), "{name}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn an_unprotected_address_or_a_missing_key_is_refused() {
    let key = STANDARD.encode([0; 32]);
    let new = |url: &str, key: &str| Config::new(url.into(), key, String::new());
    assert!(new("https://example.com", &key).is_ok());
    assert!(new("http://example.com", &key).is_err());
    assert!(new("https://example.com", "").is_err());
    assert!(verify::public_key(hydra_brand::UPDATE_KEY).is_ok());
}
