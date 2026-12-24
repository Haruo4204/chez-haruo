//! The app's updater.
//!
//! - **Feed**: the newest GitHub release holds `latest.yml` (the version, what
//!   is new, and the release file with its size and sha512) and `latest.yml.sig`,
//!   its Ed25519 signature. `tools/release/publish.ps1` makes them.
//! - **Check**: the signature first, with the key in the build. Without a
//!   valid one nothing in the file is read. Then its version against ours (no
//!   downgrades).
//! - **Download** into `updater/pending` in the data folder, checked against
//!   the signed size and sha512, then **stage**: the zip is unpacked into
//!   `updater/staged/<version>`.
//! - **Install** when the app quits or restarts: the app folder's files are
//!   swapped (the running ones are renamed out of the way). A restart starts
//!   the new build with `--updated-from <pid>`, which waits for this process
//!   to exit before it takes the single-instance lock.
//! - **Rollback** ([`health`]): the old files stay until the new build ran a
//!   minute or quit cleanly; one that keeps dying is undone.

pub mod apply;
pub mod download;
pub mod health;
pub mod manifest;
pub mod stage;
pub mod verify;

use std::path::{Path, PathBuf};

use manifest::UpdateInfo;

/// Where updates come from and the key they are signed with. Both are part
/// of the build: only a development build can be pointed elsewhere
/// (`HYDRA_UPDATE_FEED_URL`, `HYDRA_UPDATE_PUBLIC_KEY`), to test updating.
#[derive(Clone, Debug)]
pub struct Config {
    feed_url: String,
    public_key: Vec<u8>,
    /// The page with every release.
    pub releases_url: String,
}

fn overridden(name: &str) -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// An address nobody on the way can change: HTTPS, or this PC itself in a
/// development build.
fn protected(url: &str) -> bool {
    url.starts_with("https://") || (cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:"))
}

impl Config {
    /// None when this build has no place to update from.
    pub fn current() -> Result<Option<Config>, String> {
        let repository = hydra_brand::REPOSITORY;
        let page = format!("https://github.com/{repository}/releases");
        let feed = overridden("HYDRA_UPDATE_FEED_URL")
            .or_else(|| (!repository.is_empty()).then(|| format!("{page}/latest/download")));
        let Some(feed_url) = feed else {
            return Ok(None);
        };
        let key = overridden("HYDRA_UPDATE_PUBLIC_KEY")
            .unwrap_or_else(|| hydra_brand::UPDATE_KEY.to_string());
        Config::new(feed_url, &key, page).map(Some)
    }

    fn new(feed_url: String, key: &str, releases_url: String) -> Result<Config, String> {
        if !protected(&feed_url) {
            return Err("the update address isn't protected".into());
        }
        Ok(Config {
            feed_url,
            public_key: verify::public_key(key)?,
            releases_url,
        })
    }
}

/// This platform's update info file: `latest` plus the platform suffix
/// electron-builder publishes.
pub fn channel_file() -> &'static str {
    if cfg!(windows) {
        "latest.yml"
    } else if cfg!(target_os = "macos") {
        "latest-mac.yml"
    } else if cfg!(target_arch = "aarch64") {
        "latest-linux-arm64.yml"
    } else {
        "latest-linux.yml"
    }
}

/// How this copy of the app can be updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Windows: the app folder (`hydra.exe` and its DLLs) is replaced from
    /// the release zip.
    Folder { dir: PathBuf, exe_name: String },
    /// Linux: the AppImage file the app runs from (`$APPIMAGE`).
    AppImage { path: PathBuf },
    /// Only a link to the release page: macOS, a read-only Windows install,
    /// Linux outside an AppImage (.deb, Flatpak), and Hydra's dev builds.
    /// Everything else installs every update: they aren't optional.
    Manual { reason: String },
}

impl Target {
    pub fn can_install(&self) -> bool {
        !matches!(self, Target::Manual { .. })
    }

    /// The release files this target installs, in order of preference.
    pub fn extensions(&self) -> &'static [&'static str] {
        match self {
            Target::Folder { .. } => &["zip"],
            Target::AppImage { .. } => &["AppImage"],
            Target::Manual { .. } => {
                if cfg!(windows) {
                    &["zip", "exe"]
                } else if cfg!(target_os = "macos") {
                    &["dmg", "zip"]
                } else {
                    &["AppImage", "deb", "rpm"]
                }
            }
        }
    }
}

/// A cargo output folder (`target/debug`): never installed over.
pub fn is_cargo_output(dir: &Path) -> bool {
    dir.join(".fingerprint").is_dir() && dir.join("deps").is_dir()
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".hydra-update-probe-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Where this copy installs updates. `HYDRA_UPDATE_INSTALL_DIR` (Windows)
/// and `APPIMAGE` (Linux) point the install at a fixture in tests.
pub fn detect_target() -> Target {
    let manual = |reason: &str| Target::Manual {
        reason: reason.into(),
    };
    if cfg!(target_os = "macos") {
        return manual("macOS installs updates from the release page");
    }
    if cfg!(windows) {
        let exe = std::env::current_exe().ok();
        let exe_name = exe
            .as_ref()
            .and_then(|e| e.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "hydra.exe".into());
        let (dir, overridden) =
            match std::env::var_os("HYDRA_UPDATE_INSTALL_DIR").filter(|_| cfg!(debug_assertions)) {
                Some(dir) => (PathBuf::from(dir), true),
                None => match exe.as_ref().and_then(|e| e.parent()) {
                    Some(dir) => (dir.to_path_buf(), false),
                    None => return manual("no executable path"),
                },
            };
        if !overridden && is_cargo_output(&dir) {
            return manual("development build");
        }
        if !writable(&dir) {
            return manual("the install folder is read-only");
        }
        return Target::Folder { dir, exe_name };
    }
    match std::env::var_os("APPIMAGE") {
        Some(path) if !path.is_empty() => Target::AppImage {
            path: PathBuf::from(path),
        },
        _ => manual("not running from an AppImage"),
    }
}

pub fn running_program() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
}

/// An update the feed offers.
#[derive(Clone, Debug)]
pub struct Release {
    pub info: UpdateInfo,
    pub file: manifest::FileInfo,
    /// The file's resolved URL.
    pub url: String,
    pub file_name: String,
}

impl Release {
    pub fn version(&self) -> &str {
        &self.info.version
    }
}

/// The HTTP client for the feed and the downloads: no total timeout (a
/// download can take minutes), 30 s per read and connect.
pub fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("ChezHaruo-Updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(30))
        .timeout(std::time::Duration::from_secs(30))
        .https_only(!cfg!(debug_assertions))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new())
}

/// The signed update info, read only once its signature checks out.
fn read_signed(bytes: Vec<u8>, signature: &str, key: &[u8]) -> Result<UpdateInfo, String> {
    verify::check_signature(&bytes, signature, key)?;
    let text = String::from_utf8(bytes).map_err(|_| "update info is not UTF-8".to_string())?;
    manifest::parse(&text)
}

/// The feed's newer release for this target, if any.
pub fn check(
    client: &reqwest::blocking::Client,
    config: &Config,
    target: &Target,
    current_version: &str,
) -> Result<Option<Release>, String> {
    let info_url = manifest::resolve(&config.feed_url, channel_file());
    let bytes = download::fetch(client, &info_url)?;
    let signature = download::fetch(client, &format!("{info_url}.sig"))?;
    let signature = String::from_utf8_lossy(&signature);
    let info = read_signed(bytes, &signature, &config.public_key)?;
    if !manifest::is_newer(&info.version, current_version) {
        log::info!(
            "Update for version {current_version} is not available (latest version: {})",
            info.version
        );
        return Ok(None);
    }
    let files = info.file_list();
    let file = manifest::pick(&files, target.extensions(), cfg!(target_arch = "aarch64"))
        .cloned()
        .ok_or_else(|| format!("no release file for this platform in {}", info.version))?;
    let ext = file
        .url
        .rsplit('.')
        .next()
        .filter(|e| e.len() <= 8)
        .unwrap_or("bin");
    let file_name = manifest::safe_file_name(&file.url, ext);
    let url = manifest::resolve(&config.feed_url, &file.url);
    if !protected(&url) {
        return Err("the update's address isn't protected".into());
    }
    Ok(Some(Release {
        url,
        file,
        file_name,
        info,
    }))
}

#[cfg(test)]
mod tests;
