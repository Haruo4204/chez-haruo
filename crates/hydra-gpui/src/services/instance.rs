//! One app per data folder. A second launch hands its arguments (a
//! `hydralauncher://` link, `--hidden`) to the running app over a local
//! socket and exits.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, prelude::*};

/// The most a second launch may send (bytes).
const MAX_ARGUMENTS: u64 = 64 * 1024;

/// The socket name for a data folder, so test instances on other folders
/// (HYDRA_USER_DATA) run side by side.
fn socket_name(user_data: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    user_data.to_string_lossy().to_lowercase().hash(&mut hasher);
    format!("hydra-native-{:016x}.sock", hasher.finish())
}

pub enum Lock {
    /// This is the only instance; `on_args` gets later launches' arguments.
    Acquired,
    /// Another instance took the arguments; exit now.
    Forwarded,
}

/// What setup starts the app with, to have the open one quit.
pub const QUIT: &str = "--quit";

/// Asks the open app to quit and waits until it did. False when it is still
/// open after `patience`.
pub fn quit_running(user_data: &Path, patience: std::time::Duration) -> bool {
    let name = socket_name(user_data);
    let connect = || {
        let name = name.as_str().to_ns_name::<GenericNamespaced>().ok()?;
        Stream::connect(name).ok()
    };
    let Some(mut stream) = connect() else {
        return true;
    };
    let _ = stream.write_all(format!("[\"{QUIT}\"]\n").as_bytes());
    let _ = stream.flush();
    drop(stream);
    let until = std::time::Instant::now() + patience;
    while std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if connect().is_none() {
            // it lets go of its files right after
            std::thread::sleep(std::time::Duration::from_secs(1));
            return true;
        }
    }
    false
}

/// Call before opening the database. `on_args` runs on the listener thread.
pub fn acquire(
    user_data: &Path,
    args: &[String],
    on_args: impl Fn(Vec<String>) + Send + Sync + 'static,
) -> Lock {
    // The X11 retry after a Wayland failure runs while the failed process
    // (which holds the lock) waits for it: it is the one instance.
    if std::env::var_os("HYDRA_X11_RETRY").is_some() {
        return Lock::Acquired;
    }
    let name = socket_name(user_data);
    let Ok(ns_name) = name.as_str().to_ns_name::<GenericNamespaced>() else {
        return Lock::Acquired;
    };
    // Someone is listening: hand over the arguments, and let it take the
    // foreground (Windows only lets the foreground process do that).
    if let Ok(mut stream) = Stream::connect(ns_name.clone()) {
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn AllowSetForegroundWindow(process_id: u32) -> i32;
            }
            const ASFW_ANY: u32 = u32::MAX;
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        }
        let payload = serde_json::to_string(args).unwrap_or_else(|_| "[]".into());
        let _ = stream.write_all(payload.as_bytes());
        let _ = stream.write_all(b"\n");
        let _ = stream.flush();
        return Lock::Forwarded;
    }
    let on_args = std::sync::Arc::new(on_args);
    let listener = match ListenerOptions::new().name(ns_name).create_sync() {
        Ok(listener) => listener,
        Err(error) => {
            log::error!("single instance: {error}");
            return Lock::Acquired;
        }
    };
    std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming().filter_map(Result::ok) {
                // read apart, so a program that connects and says nothing
                // doesn't block the next one
                let on_args = on_args.clone();
                let _ = std::thread::Builder::new()
                    .name("single-instance: read".into())
                    .spawn(move || {
                        let mut line = String::new();
                        let stream = stream.take(MAX_ARGUMENTS);
                        if BufReader::new(stream).read_line(&mut line).is_ok()
                            && let Ok(args) = serde_json::from_str::<Vec<String>>(line.trim())
                        {
                            on_args(args);
                        }
                    });
            }
        })
        .ok();
    Lock::Acquired
}
