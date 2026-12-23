//! What the game page knows about a game beyond the store's text: the
//! requirements as a table, the files on this PC, the completion times.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use hydra_core::steam_apps;
use hydra_db::keys;
use serde_json::{Value, json};

use super::{data, rich};

// ---- requirements ------------------------------------------------------------

/// The rows of the requirements table, in order. What fits none of them is
/// a note.
pub const SPECS: [&str; 6] = [
    "os",
    "processor",
    "memory",
    "graphics",
    "directx",
    "storage",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Specs {
    values: [Option<String>; 6],
    /// The other lines, as they are written ("Sound Card: ...").
    pub notes: Vec<String>,
}

impl Specs {
    pub fn get(&self, index: usize) -> Option<&str> {
        self.values[index].as_deref()
    }

    /// Whether a line could be told apart: the text is shown as it is
    /// otherwise.
    pub fn is_empty(&self) -> bool {
        self.values.iter().all(Option::is_none)
    }
}

fn spec_of(label: &str) -> Option<usize> {
    let label = label.trim().trim_end_matches('*').trim().to_lowercase();
    Some(match label.as_str() {
        "os" | "operating system" | "supported os" => 0,
        "processor" | "cpu" => 1,
        "memory" | "ram" | "system memory" => 2,
        "graphics" | "graphics card" | "video card" | "video" | "gpu" => 3,
        "directx" | "directx version" | "directx®" => 4,
        "storage" | "hard drive" | "hard disk" | "hard disk space" | "hard drive space"
        | "disk space" => 5,
        _ => return None,
    })
}

/// Store text without its stray colons, and with a trademark sign where the
/// store's superscript became letters ("AthlonTM", "CoreTM2").
fn tidy(text: &str) -> String {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == ':');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("TM") {
        let (before, after) = (&rest[..at], &rest[at + 2..]);
        out.push_str(before);
        let sign = before.ends_with(char::is_lowercase) && !after.starts_with(char::is_alphabetic);
        out.push_str(if sign { "\u{2122}" } else { "TM" });
        rest = after;
    }
    out + rest
}

/// The requirement lines of a store, one "Label: value" each.
pub fn specs(lines: &[rich::Line]) -> Specs {
    let mut specs = Specs::default();
    let text = lines.iter().flat_map(|line| match line {
        rich::Line::Paragraph(r) | rich::Line::Bullet(r) => r.text.split('\n'),
    });
    for line in text.map(str::trim).filter(|line| !line.is_empty()) {
        let (label, value) = line.split_once(':').unwrap_or((line, ""));
        let value = tidy(value);
        match spec_of(label) {
            Some(_) if value.is_empty() => {}
            Some(row) if specs.values[row].is_none() => specs.values[row] = Some(value),
            // the block's own title ("Minimum:")
            None if value.is_empty() && line.ends_with(':') => {}
            _ if value.is_empty() => specs.notes.push(tidy(line)),
            _ => specs.notes.push(format!("{}: {value}", label.trim())),
        }
    }
    specs
}

// ---- the files on this PC ----------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    /// The game's folder (its program when the folder isn't known).
    pub path: PathBuf,
    /// The launcher that installed it.
    pub store: Option<&'static str>,
    pub version: Option<String>,
    pub size: Option<u64>,
    /// Its size is still being added up.
    pub measuring: bool,
    /// Its drive's free and whole space.
    pub drive: Option<(u64, u64)>,
}

/// What the files were looked up for: the member's key and its program.
pub type InstallOf = (String, Option<String>);

/// Looks the game's files up on a worker, then adds up their size.
pub fn fetch_install(of: InstallOf, tx: data::Tx) {
    let find = crate::pages::storage::installed_files(&of.0);
    std::thread::spawn(move || {
        let Some(game) = find() else {
            let _ = tx.unbounded_send(data::Msg::Install(of, None));
            return;
        };
        let version = (game.shop == "steam")
            .then(|| {
                let steam = steam_apps::steam_location()?;
                let libraries = steam_apps::library_folders(&steam);
                steam_apps::find_installed_app(&game.object_id, &libraries)?.build_id
            })
            .flatten();
        let mut install = Install {
            path: game.measured.clone().unwrap_or(game.path),
            store: game.store.map(hydra_core::storage::Store::name),
            version,
            size: None,
            measuring: game.measured.is_some(),
            drive: None,
        };
        install.drive = hydra_core::storage::drives()
            .into_iter()
            .find(|drive| {
                let path = install.path.to_string_lossy().to_uppercase();
                path.starts_with(drive.letter.to_ascii_uppercase())
            })
            .map(|drive| (drive.free, drive.total));
        let _ = tx.unbounded_send(data::Msg::Install(of.clone(), Some(install.clone())));
        if let Some(folder) = game.measured {
            install.size = hydra_core::storage::measure(&folder, &AtomicBool::new(false))
                .map(|size| size.bytes);
            install.measuring = false;
            let _ = tx.unbounded_send(data::Msg::Install(of, Some(install)));
        }
    });
}

// ---- completion times --------------------------------------------------------

/// The hours for the main story, with the extras, and for everything, as the
/// user entered them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times(pub [Option<f64>; 3]);

const TIMES: &str = "completionTimes";
const TIME_KEYS: [&str; 3] = ["main", "extras", "complete"];

impl Times {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    pub fn load(record: &str) -> Self {
        crate::app::db()
            .get_in::<Value>(keys::GAMES, record)
            .map(|game| Self::of(&game))
            .unwrap_or_default()
    }

    fn of(game: &Value) -> Self {
        Times(TIME_KEYS.map(|key| {
            game.get(TIMES)?
                .get(key)?
                .as_f64()
                .filter(|hours| *hours > 0.0)
        }))
    }

    /// Kept with the game's record; false when it isn't in the library.
    pub fn save(self, record: &str) -> bool {
        crate::app::db()
            .update_in(keys::GAMES, record, |game| self.write(game))
            .unwrap_or_else(|error| {
                log::error!("[GamePage] Couldn't save the completion times: {error}");
                false
            })
    }

    fn write(self, game: &mut Value) {
        let mut times = serde_json::Map::new();
        for (key, hours) in TIME_KEYS.iter().zip(self.0) {
            if let Some(hours) = hours {
                times.insert((*key).into(), json!(hours));
            }
        }
        game[TIMES] = Value::Object(times);
    }
}

/// Typed hours: "12", "12.5", "12,5" or "12½" (as HowLongToBeat writes them),
/// with or without the word. `None` for anything else.
pub fn parse_hours(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase();
    let text = text
        .trim_end_matches("hours")
        .trim_end_matches("hour")
        .trim_end_matches('h')
        .trim()
        .replace(',', ".")
        .replace('½', ".5");
    text.parse::<f64>()
        .ok()
        .filter(|hours| hours.is_finite() && *hours > 0.0 && *hours <= 10_000.0)
}

/// "12", "12.5"
pub fn hours_text(hours: f64) -> String {
    let rounded = (hours * 10.0).round() / 10.0;
    format!("{rounded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(html: &str) -> Specs {
        specs(&rich::lines(&hydra_store::html::requirements_markdown(
            html,
        )))
    }

    #[test]
    fn reads_steams_requirements() {
        let specs = read(concat!(
            r#"<strong>Minimum:</strong><br><ul class="bb_ul">"#,
            "<li>Requires a 64-bit processor and operating system<br></li>",
            "<li><strong>OS *:</strong> Windows 10<br></li>",
            "<li><strong>Memory:</strong> 8 GB RAM<br></li>",
            "<li><strong>DirectX:</strong> Version 11<br></li>",
            "<li><strong>Sound Card:</strong> Any</li></ul>",
        ));
        assert_eq!(specs.get(0), Some("Windows 10"));
        assert_eq!(specs.get(1), None);
        assert_eq!(specs.get(2), Some("8 GB RAM"));
        assert_eq!(specs.get(4), Some("Version 11"));
        assert_eq!(
            specs.notes,
            [
                "Requires a 64-bit processor and operating system",
                "Sound Card: Any"
            ]
        );
    }

    #[test]
    fn leaves_other_text_alone() {
        assert!(read("Any PC from this century").is_empty());
        assert!(specs(&[]).is_empty());
    }

    #[test]
    fn tidies_store_text() {
        assert_eq!(tidy(": Intel CoreTM2 Duo"), "Intel Core\u{2122}2 Duo");
        assert_eq!(tidy("AMD AthlonTM X2"), "AMD Athlon\u{2122} X2");
        assert_eq!(tidy("ATM or HTMl"), "ATM or HTMl");
    }

    #[test]
    fn reads_typed_hours() {
        assert_eq!(parse_hours(" 12½ Hours"), Some(12.5));
        assert_eq!(parse_hours("12,5"), Some(12.5));
        assert_eq!(parse_hours("40h"), Some(40.0));
        for bad in ["", "0", "-3", "abc", "inf", "99999"] {
            assert_eq!(parse_hours(bad), None, "{bad}");
        }
        assert_eq!(hours_text(12.0), "12");
        assert_eq!(hours_text(12.54), "12.5");
    }

    #[test]
    fn keeps_times_with_the_game() {
        let mut game = json!({ "title": "A" });
        let times = Times([Some(10.0), None, Some(40.5)]);
        times.write(&mut game);
        assert_eq!(Times::of(&game), times);
        Times::default().write(&mut game);
        assert!(Times::of(&game).is_empty());
        assert_eq!(game["title"], "A");
    }
}
