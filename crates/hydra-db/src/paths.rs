//! Where the Electron app keeps its data, and where Hydra keeps its own.

use std::path::PathBuf;

/// The official Electron app's `userData` folder, only when
/// `HYDRA_ELECTRON_USER_DATA` names it: this fork never reads or imports a
/// Hydra install's data by itself.
pub fn electron_user_data() -> Option<PathBuf> {
    std::env::var_os("HYDRA_ELECTRON_USER_DATA").map(PathBuf::from)
}

/// This app's data folder, apart from any Hydra install's. `HYDRA_USER_DATA` overrides it.
pub fn native_user_data() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HYDRA_USER_DATA") {
        return Some(PathBuf::from(path));
    }
    platform_config_dir().map(|dir| dir.join(hydra_brand::DATA_FOLDER))
}

/// `hydra-db`, or `hydra-db-staging` when the API URL says staging.
pub fn database_name(api_url: &str) -> &'static str {
    if api_url.contains("staging") {
        "hydra-db-staging"
    } else {
        "hydra-db"
    }
}

fn platform_config_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }
}
