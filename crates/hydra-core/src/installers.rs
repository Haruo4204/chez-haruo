//! The user's own folders of installers (GOG setups, for example): which setup
//! files they hold, by the name of the game. Local files only.

use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 5;
const MAX_ENTRIES: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    pub title: String,
    pub path: PathBuf,
}

/// The installers in `folders`, by name.
pub fn find(folders: &[PathBuf]) -> Vec<Installer> {
    let mut found = Vec::new();
    let mut visited = 0usize;
    let mut pending: Vec<(PathBuf, usize)> = folders.iter().map(|f| (f.clone(), 0)).collect();
    while let Some((folder, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_ENTRIES {
                log::warn!("[Installers] Too many files: some folders weren't read");
                return sorted(found);
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    pending.push((path, depth + 1));
                }
            } else if kind.is_file()
                && let Some(title) = installer_title(&path)
            {
                found.push(Installer { title, path });
            }
        }
    }
    sorted(found)
}

fn sorted(mut found: Vec<Installer>) -> Vec<Installer> {
    found.sort_by_cached_key(|installer| (installer.title.to_lowercase(), installer.path.clone()));
    found.dedup_by(|a, b| a.path == b.path);
    found
}

/// The game an installer is for, or none when the file isn't an installer.
fn installer_title(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_string_lossy().to_lowercase();
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let lower = stem.to_lowercase();
    let named = lower.contains("setup") || lower.contains("install");
    if lower.contains("unins") || !(extension == "msi" || (extension == "exe" && named)) {
        return None;
    }
    let title = clean(&stem);
    if !title.is_empty() {
        return Some(title);
    }
    // a plain `setup.exe`: its folder has the name
    let folder = path.parent()?.file_name()?.to_string_lossy().into_owned();
    Some(clean(&folder)).filter(|title| !title.is_empty())
}

/// `setup_hollow_knight_1.5.78_(64bit)` -> `hollow knight`.
fn clean(name: &str) -> String {
    let mut words = Vec::new();
    for word in name.split([' ', '_', '-']).filter(|word| !word.is_empty()) {
        let lower = word.to_lowercase();
        if matches!(lower.as_str(), "setup" | "install" | "installer") {
            continue;
        }
        let version = lower.trim_start_matches('v');
        let is_version =
            version.contains('.') && version.chars().all(|c| c.is_ascii_digit() || c == '.');
        // the version and what follows it (the build, the language)
        if is_version || word.starts_with('(') {
            break;
        }
        words.push(word);
    }
    words.join(" ")
}

/// Lower case, without accents.
fn plain(text: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The installers whose name has every word of `query`.
pub fn search(installers: &[Installer], query: &str, limit: usize) -> Vec<Installer> {
    let words: Vec<String> = query.split_whitespace().map(plain).collect();
    if words.is_empty() {
        return Vec::new();
    }
    installers
        .iter()
        .filter(|installer| {
            let title = plain(&installer.title);
            words.iter().all(|word| title.contains(word))
        })
        .take(limit)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_game_of_an_installer() {
        let title = |path: &str| installer_title(Path::new(path));
        let gog = "D:/GOG/setup_hollow_knight_1.5.78_(64bit).exe";
        assert_eq!(title(gog).as_deref(), Some("hollow knight"));
        assert_eq!(title("D:/Celeste/setup.exe").as_deref(), Some("Celeste"));
        assert_eq!(title("D:/Portal 2.msi").as_deref(), Some("Portal 2"));
        assert_eq!(title("D:/Celeste/Celeste.exe"), None);
        assert_eq!(title("D:/Celeste/uninstall.exe"), None);
        assert_eq!(title("D:/Celeste/setup-1.bin"), None);
    }

    #[test]
    fn finds_every_word() {
        let installers = [Installer {
            title: "hollow knight".into(),
            path: "a.exe".into(),
        }];
        assert_eq!(search(&installers, "Knight hol", 3).len(), 1);
        assert!(search(&installers, "knight silksong", 3).is_empty());
        assert!(search(&installers, " ", 3).is_empty());
        assert_eq!(plain("Pokémon"), "pokemon");
    }
}
