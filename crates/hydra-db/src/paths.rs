//! Where the Electron app keeps its data, and where Hydra keeps its own.

use std::path::{Path, PathBuf};

/// The official Electron app's `userData` folder, only when
/// `HYDRA_ELECTRON_USER_DATA` names it: this fork never reads or imports a
/// Hydra install's data by itself.
pub fn electron_user_data() -> Option<PathBuf> {
    std::env::var_os("HYDRA_ELECTRON_USER_DATA").map(PathBuf::from)
}

/// This app's data folder, apart from any Hydra install's: the one
/// `HYDRA_USER_DATA` names, else a folder called `data` beside the program
/// (a copy to carry around), else the usual place.
pub fn native_user_data() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HYDRA_USER_DATA") {
        return Some(PathBuf::from(path));
    }
    if cfg!(windows)
        && let Some(own) = std::env::current_exe().ok().as_deref().and_then(beside)
    {
        return Some(own);
    }
    platform_config_dir().map(|dir| dir.join(hydra_brand::DATA_FOLDER))
}

fn beside(program: &Path) -> Option<PathBuf> {
    let data = program.parent()?.join("data");
    data.is_dir().then_some(data)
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

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn a_data_folder_beside_the_program_is_used() {
        let folder = std::env::temp_dir().join(format!("chez-data-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("Chez Haruo.exe");
        assert_eq!(beside(&program), None);
        // a file of that name is no folder
        std::fs::write(folder.join("data"), "").unwrap();
        assert_eq!(beside(&program), None);
        std::fs::remove_file(folder.join("data")).unwrap();
        std::fs::create_dir(folder.join("data")).unwrap();
        assert_eq!(beside(&program), Some(folder.join("data")));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
