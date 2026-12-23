//! Riot's games (League of Legends, VALORANT, ...): where Riot's client put
//! them, and the command of their own shortcuts. They only ever start through
//! Riot's client, untouched; the game's program is only used to know when it
//! runs.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::storage::path_key;

const CLIENT: &str = "RiotClientServices.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RiotGame {
    /// `valorant`
    pub product: String,
    /// `live`
    pub patchline: String,
    pub title: String,
    pub folder: PathBuf,
    /// The game's own program, by its path below the folder.
    pub program: PathBuf,
}

fn data_folder() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|data| PathBuf::from(data).join("Riot Games"))
}

/// The program that runs while a product is played. Products that aren't
/// known are left out: a guess could start the wrong thing.
fn program_of(product: &str) -> Option<&'static str> {
    Some(match product {
        "league_of_legends" => "LeagueClient.exe",
        "valorant" => r"ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
        "teamfighttactics" => r"TFT\Binaries\Win64\TFTClient-Win64-Shipping.exe",
        _ => return None,
    })
}

/// A top-level text value of Riot's settings file.
fn setting<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .map(|value| value.trim().trim_matches('"'))
        .filter(|value| !value.is_empty())
}

/// The game of a `Metadata\<product>.<patchline>` folder.
fn read_game(id: &str, settings: &str) -> Option<RiotGame> {
    let (product, patchline) = id.split_once('.')?;
    // Riot writes it with slashes, which Explorer doesn't open
    let folder = setting(settings, "product_install_full_path")?.replace('/', r"\");
    let folder = PathBuf::from(folder.trim_end_matches('\\'));
    let title = setting(settings, "shortcut_name")
        .map(|name| name.trim_end_matches(".lnk"))
        .unwrap_or(product);
    Some(RiotGame {
        product: product.to_string(),
        patchline: patchline.to_string(),
        title: title.to_string(),
        program: folder.join(program_of(product)?),
        folder,
    })
}

/// The installed games: a record outlives an uninstall, so the program has to
/// be there.
pub fn games() -> Vec<RiotGame> {
    let Some(entries) =
        data_folder().and_then(|data| std::fs::read_dir(data.join("Metadata")).ok())
    else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().into_owned();
            let settings = entry.path().join(format!("{id}.product_settings.yaml"));
            read_game(&id, &std::fs::read_to_string(settings).ok()?)
        })
        .filter(|game| game.program.is_file())
        .collect()
}

/// The icon Riot keeps for the game a program belongs to.
pub fn icon_of(program: &Path) -> Option<PathBuf> {
    let wanted = path_key(program);
    let game = games()
        .into_iter()
        .find(|game| path_key(&game.program) == wanted)?;
    let id = format!("{}.{}", game.product, game.patchline);
    let icon = data_folder()?
        .join("Metadata")
        .join(&id)
        .join(format!("{id}.ico"));
    icon.is_file().then_some(icon)
}

/// Riot's client, from its own list.
fn client() -> Option<PathBuf> {
    let text = std::fs::read_to_string(data_folder()?.join("RiotClientInstalls.json")).ok()?;
    let installs: Value = serde_json::from_str(&text).ok()?;
    ["rc_live", "rc_default"]
        .iter()
        .filter_map(|key| installs.get(key).and_then(Value::as_str))
        .map(PathBuf::from)
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(CLIENT))
                && path.is_file()
        })
}

fn arguments(game: &RiotGame) -> [String; 2] {
    [
        format!("--launch-product={}", game.product),
        format!("--launch-patchline={}", game.patchline),
    ]
}

/// How Riot starts the game this program belongs to: `None` when it isn't one
/// of its games, an error when its client is missing (the program must not be
/// started on its own).
pub fn launch_command(program: &str) -> Option<Result<(PathBuf, [String; 2]), String>> {
    let key = path_key(Path::new(program));
    let game = games()
        .into_iter()
        .find(|game| path_key(&game.program) == key)?;
    Some(
        client()
            .map(|client| (client, arguments(&game)))
            .ok_or_else(|| "Riot's client wasn't found".to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = "locale_data:\n    default_locale: \"en_US\"\n\
        product_install_full_path: \"E:/Riot Games/VALORANT/live\"\n\
        product_install_root: \"E:/Riot Games/\"\nshortcut_name: \"VALORANT.lnk\"\n";

    #[test]
    fn reads_riots_record_of_a_game() {
        let game = read_game("valorant.live", SETTINGS).unwrap();
        assert_eq!(game.title, "VALORANT");
        assert_eq!(
            game.folder.to_string_lossy(),
            r"E:\Riot Games\VALORANT\live"
        );
        assert!(game.program.ends_with("VALORANT-Win64-Shipping.exe"));
        // as Riot's own shortcut
        assert_eq!(
            arguments(&game),
            ["--launch-product=valorant", "--launch-patchline=live"]
        );
    }

    #[test]
    fn leaves_out_what_it_doesnt_know() {
        assert!(read_game("something.live", SETTINGS).is_none());
        assert!(read_game("valorant.live", "").is_none());
        assert!(launch_command(r"C:\Windows\notepad.exe").is_none());
    }
}
