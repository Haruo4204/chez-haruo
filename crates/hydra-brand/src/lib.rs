//! This fork's name and identifiers. To rename the app, change the two
//! macros below (and the packaged file names in
//! `tools/package/package-windows.ps1`).

/// The name people see. A macro, so `concat!` can use it.
#[macro_export]
macro_rules! name {
    () => {
        "Chez Haruo"
    };
}

/// The identifier: lowercase letters and digits only, since it is also the
/// link scheme (`chezharuo://`) and a folder name.
#[macro_export]
macro_rules! id {
    () => {
        "chezharuo"
    };
}

pub const NAME: &str = name!();
pub const ID: &str = id!();
/// The data folder in the platform's config folder, and the one in
/// `%LOCALAPPDATA%` for the in-game helpers.
pub const DATA_FOLDER: &str = ID;
/// The scheme of the links that open this app.
pub const PROTOCOL: &str = ID;
/// The app's own GitHub repository, `owner/name`: updates come from its
/// releases. Empty: this build doesn't look for updates.
pub const REPOSITORY: &str = "Haruo4204/chez-haruo";
/// The friends server's address (`server/`). Empty: this build has no
/// friends, and shows nothing of them.
pub const FRIENDS_SERVER: &str = "https://chez-haruo-friends.chez-haruo-friends.workers.dev";
/// The Ed25519 key (base64) every update must be signed with. Its private
/// half never goes into the repository (docs/development.md).
pub const UPDATE_KEY: &str = "4LyFOUHEhU2YspVYmYU1YBkRS7UWtTdfzTCS7bEdvw4=";
/// Windows' AppUserModelID (taskbar grouping and notifications).
pub const APP_USER_MODEL_ID: &str = concat!(id!(), ".desktop");
