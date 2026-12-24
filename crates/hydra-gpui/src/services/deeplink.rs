//! `hydralauncher://` links, the protocol registration and the arguments a
//! second instance hands over.

use gpui::App;
use serde_json::Value;

use crate::app::{tr, tr_with};
use crate::components::modal;

pub const PROTOCOL: &str = hydra_brand::PROTOCOL;

/// Where this copy's own code is kept.
const KEY: &str = "link-key";

/// The code that tells this copy's own shortcuts from any other link, made
/// at the first shortcut.
fn own_key(db: &hydra_db::Db) -> String {
    static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(key) = crate::data::local_storage(db, KEY).filter(|key| !key.is_empty()) {
        return key;
    }
    let key = uuid::Uuid::new_v4().simple().to_string();
    if let Err(error) = db.put_in(hydra_db::keys::LOCAL_STORAGE, KEY, &key) {
        log::error!("The shortcuts' code couldn't be saved: {error}");
    }
    key
}

/// The link a shortcut of ours opens: it starts the game without asking.
pub fn own_run_link(db: &hydra_db::Db, shop: &str, object_id: &str) -> String {
    format!(
        "{}&key={}",
        hydra_core::steam_shortcuts::run_deep_link(shop, object_id),
        own_key(db)
    )
}

fn param(url: &reqwest::Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, value)| value.into_owned())
}

/// A shortcut of this copy made the link. Any web page can open the others.
fn is_own(url: &reqwest::Url, db: &hydra_db::Db) -> bool {
    param(url, "key").is_some_and(|key| {
        crate::data::local_storage(db, KEY).is_some_and(|own| !own.is_empty() && own == key)
    })
}

/// What the app was started with. Behind a link nothing else counts but the
/// app's own error report: a quote in the link could have ended it early and
/// added options.
pub fn startup_args(args: impl Iterator<Item = String>) -> Vec<String> {
    let mut args: Vec<String> = args.collect();
    if args.first().is_some_and(|arg| is_link(arg)) {
        let report = args
            .iter()
            .position(|arg| arg == "--error-report")
            .and_then(|at| args.get(at..at + 2))
            .map(<[String]>::to_vec);
        args.truncate(1);
        args.extend(report.unwrap_or_default());
    }
    args
}

fn is_link(arg: &str) -> bool {
    arg.to_ascii_lowercase()
        .starts_with(&format!("{PROTOCOL}:"))
}

pub fn find(args: &[String]) -> Option<String> {
    args.iter()
        .find(|a| a.starts_with(&format!("{PROTOCOL}://")))
        .cloned()
}

/// The link does its work without the window: our own shortcut starting a
/// game, or a key binding taking a screenshot (Linux).
pub fn is_background(uri: Option<&str>) -> bool {
    uri.and_then(|uri| reqwest::Url::parse(uri).ok())
        .is_some_and(|url| match url.host_str() {
            Some("run") => is_own(&url, &crate::app::db()),
            Some("screenshot") => cfg!(target_os = "linux"),
            _ => false,
        })
}

/// A second instance started: bring the window up unless the link runs in
/// the background, then handle the link.
pub fn on_second_instance(args: Vec<String>, cx: &mut App) {
    if args.iter().any(|arg| arg == super::instance::QUIT) {
        super::quit::request(cx, false);
        return;
    }
    let link = find(&args);
    if !is_background(link.as_deref()) {
        show_main_window(cx);
    }
    if let Some(link) = link {
        handle(&link, cx);
    }
}

/// Links macOS delivered before the UI thread was up (a link that started
/// the app), handled by [`take_pending`].
static PENDING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// macOS: clicking a `hydralauncher://` link doesn't start a second process
/// with the link in its arguments, as on Windows and Linux: LaunchServices
/// sends it to the running app (starting it first if needed) as an "open
/// URLs" event. Each link is then handled like a second instance's.
pub fn on_open_urls(urls: Vec<String>) {
    let prefix = format!("{PROTOCOL}://");
    for link in urls.into_iter().filter(|u| u.starts_with(&prefix)) {
        if crate::ui_thread::ready() {
            crate::ui_thread::invoke(move |cx| on_second_instance(vec![link], cx));
        } else if let Ok(mut pending) = PENDING.lock() {
            pending.push(link);
        }
    }
}

/// The links [`on_open_urls`] kept while the app was starting.
pub fn take_pending() -> Vec<String> {
    PENDING
        .lock()
        .map(|mut pending| std::mem::take(&mut *pending))
        .unwrap_or_default()
}

/// Restores, shows and focuses the main window (the tray brings it back
/// too).
pub fn show_main_window(cx: &mut App) {
    let Some(window) = crate::shell::main_window(cx) else {
        return;
    };
    let _ = window.update(cx, |_, window, _| {
        if !show_in_place(window) {
            window.set_visible(true);
        }
        window.activate();
        crate::services::main_window::mark_shown();
    });
    // a shown window lost its overlay while hidden
    crate::services::taskbar_badge::reapply(cx);
}

#[cfg(windows)]
fn show_in_place(window: &gpui::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, IsZoomed, SW_SHOWNA, ShowWindowAsync,
    };
    let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw())
    else {
        return false;
    };
    let hwnd = h.hwnd.get() as HWND;
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            return true;
        }
        (crate::services::main_window::was_shown() || IsZoomed(hwnd) != 0)
            && ShowWindowAsync(hwnd, SW_SHOWNA) != 0
    }
}

#[cfg(not(windows))]
fn show_in_place(_window: &gpui::Window) -> bool {
    false
}

#[cfg(windows)]
pub fn bring_to_front(window: &gpui::Window, cx: &App) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw())
    else {
        window.activate();
        return;
    };
    let hwnd = h.hwnd.get() as HWND;
    cx.foreground_executor()
        .spawn(async move {
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);
            }
        })
        .detach();
    window.activate();
}

#[cfg(not(windows))]
pub fn bring_to_front(window: &gpui::Window, _cx: &App) {
    window.activate();
}

/// Handles a `hydralauncher://` link by its host.
pub fn handle(uri: &str, cx: &mut App) {
    let Ok(url) = reqwest::Url::parse(uri) else {
        log::error!("A link couldn't be read");
        return;
    };
    let param = |key: &str| param(&url, key);
    match url.host_str().unwrap_or_default() {
        // a key binding of the desktop opens it there
        "screenshot" if cfg!(target_os = "linux") => crate::screenshots::trigger_deeplink(),
        "run" => {
            if let (Some(shop), Some(object_id)) = (param("shop"), param("objectId")) {
                let own = is_own(&url, &crate::app::db());
                run_game(shop, object_id, own, cx);
            }
        }
        "profile" if hydra_core::config::ONLINE_SERVICES => {
            if let Some(user_id) = param("userId") {
                crate::shell::navigate(format!("/profile/{user_id}"), cx);
            }
        }
        // the theme store's install button: Settings with the import theme
        // modal
        "install-theme" if hydra_core::config::ONLINE_SERVICES => {
            if let (Some(theme), Some(author_id), Some(author_name)) =
                (param("theme"), param("authorId"), param("authorName"))
                && !theme.is_empty()
                && !author_id.is_empty()
                && !author_name.is_empty()
            {
                let encode = crate::nav::encode;
                crate::shell::navigate(
                    format!(
                        "/settings?theme={}&authorId={}&authorName={}",
                        encode(&theme),
                        encode(&author_id),
                        encode(&author_name)
                    ),
                    cx,
                );
            }
        }
        // the Steam OpenID return (hydralauncher://steam-connected)
        "steam-connected" => {
            super::steam_openid::close(cx);
            let result = hydra_core::integrations::parse_steam_openid_return(uri)
                .unwrap_or(hydra_core::integrations::OpenIdReturn::Success);
            if let hydra_core::integrations::OpenIdReturn::Error(code) = &result {
                log::error!(target: "steam-sync", "Steam OpenID failed {code} (deep link)");
            }
            crate::pages::settings::integrations::on_steam_openid_return(result, cx);
        }
        other => log::warn!("deep link: unknown host {other:?}"),
    }
}

/// Plays the game, after asking when the link isn't `own`. The window only
/// comes up for that, and when hideToTrayOnGameStart is off.
fn run_game(shop: String, object_id: String, own: bool, cx: &mut App) {
    let key = format!("{shop}:{object_id}");
    let game: Option<Value> = crate::app::db().get_in(hydra_db::keys::GAMES, &key);
    let Some(game) = game else {
        log::error!("A link asked for a game that isn't in the library");
        return;
    };
    if own {
        if !super::prefs::flag(&super::prefs::get(), "hideToTrayOnGameStart") {
            show_main_window(cx);
        }
        super::games::play(&shop, &object_id, cx);
        return;
    }
    show_main_window(cx);
    let name = game
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    modal::confirm(
        modal::Confirm::new(
            tr_with("safety.link_title", &[("name", name.into())]),
            tr("safety.link_description"),
            tr("safety.link_start"),
            tr("search.cancel"),
            false,
            move |_, cx| super::games::play(&shop, &object_id, cx),
        ),
        cx,
    );
}

/// An installed build (not `cargo run` from a checkout).
pub(crate) fn installed() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let text = exe.to_string_lossy().to_lowercase();
    let sep = std::path::MAIN_SEPARATOR;
    !cfg!(debug_assertions) && !text.contains(&format!("{sep}target{sep}"))
}

#[cfg(windows)]
fn open_command(exe: &std::path::Path) -> String {
    format!("\"{}\" \"%1\"", exe.to_string_lossy())
}

#[cfg(windows)]
pub(crate) fn registered_to_this_exe() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(format!(
            "Software\\Classes\\{PROTOCOL}\\shell\\open\\command"
        ))
        .and_then(|key| key.get_value::<String, _>(""))
        .is_ok_and(|command| command.eq_ignore_ascii_case(&open_command(&exe)))
}

#[cfg(not(windows))]
pub(crate) fn registered_to_this_exe() -> bool {
    false
}

/// Registers the `hydralauncher://` handler. Only installed builds register:
/// a dev build would take the links away from the installed app.
pub fn register_protocol() {
    if !installed() {
        return;
    }
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let result = (|| -> std::io::Result<()> {
            let (key, _) = hkcu.create_subkey(format!("Software\\Classes\\{PROTOCOL}"))?;
            key.set_value("", &format!("URL:{PROTOCOL}"))?;
            key.set_value("URL Protocol", &"")?;
            let (command, _) = key.create_subkey("shell\\open\\command")?;
            command.set_value("", &open_command(&exe))?;
            Ok(())
        })();
        if let Err(error) = result {
            log::error!("Failed to register {PROTOCOL}://: {error}");
        }
    }
    // Linux: the package installs hydralauncher.desktop with the MimeType;
    // make it the scheme's default handler with xdg-settings.
    #[cfg(target_os = "linux")]
    std::thread::spawn(|| {
        use std::process::{Command, Stdio};
        const DESKTOP_FILE: &str = "hydralauncher.desktop";
        // XDG_DATA_HOME, then XDG_DATA_DIRS (a package installed it)
        let home = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")));
        let system = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let installed = home
            .into_iter()
            .chain(
                system
                    .split(':')
                    .filter(|p| !p.is_empty())
                    .map(std::path::PathBuf::from),
            )
            .any(|dir| dir.join("applications").join(DESKTOP_FILE).exists());
        if !installed {
            return;
        }
        let current = hydra_core::process::command("xdg-settings")
            .args(["get", "default-url-scheme-handler", PROTOCOL])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        if current == DESKTOP_FILE {
            return;
        }
        let status = hydra_core::process::command("xdg-settings")
            .args(["set", "default-url-scheme-handler", PROTOCOL, DESKTOP_FILE])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !status.is_ok_and(|s| s.success()) {
            log::error!("Failed to register {PROTOCOL}:// with xdg-settings");
        }
    });
    // macOS registers through Info.plist CFBundleURLTypes (tools/bundle.sh)
    // and receives the links through `on_open_urls`.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_brings_no_options() {
        let args = |text: &str| startup_args(text.split(' ').map(str::to_string));
        assert_eq!(
            args("chezharuo://run --quit --frames x"),
            ["chezharuo://run"]
        );
        assert_eq!(args("CHEZHARUO:run --quit"), ["CHEZHARUO:run"]);
        assert_eq!(
            args("chezharuo://run --error-report f --quit"),
            ["chezharuo://run", "--error-report", "f"]
        );
        assert_eq!(args("--hidden --quit"), ["--hidden", "--quit"]);
    }

    #[test]
    fn only_our_own_shortcuts_are_trusted() {
        let folder = std::env::temp_dir().join(format!("links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let db = hydra_db::Db::open(&folder).unwrap();
        let read = |link: &str| reqwest::Url::parse(link).unwrap();
        let bare = hydra_core::steam_shortcuts::run_deep_link("steam", "10");
        // before there is a code, an empty one isn't it
        assert!(!is_own(&read(&bare), &db));
        assert!(!is_own(&read(&format!("{bare}&key=")), &db));
        let own = own_run_link(&db, "steam", "10");
        assert_eq!(own, own_run_link(&db, "steam", "10"));
        assert!(is_own(&read(&own), &db));
        assert!(!is_own(&read(&bare), &db));
        assert!(!is_own(&read(&format!("{bare}&key=guess")), &db));
        drop(db);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
