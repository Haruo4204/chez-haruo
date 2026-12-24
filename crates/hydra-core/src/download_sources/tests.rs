use std::collections::BTreeMap;

use super::feed::Feed;
use super::index_file::IndexFile;
use super::*;

fn index(titles: &[&str]) -> IndexFile {
    let downloads: Vec<Value> = titles
        .iter()
        .map(|title| {
            json!({
                "title": title,
                "uris": ["https://example.com/game.zip"],
                "uploadDate": "2026-01-02",
                "fileSize": "1 GB",
            })
        })
        .collect();
    let feed = Feed::parse(&json!({ "name": "Test", "downloads": downloads }).to_string()).unwrap();
    let mut games: BTreeMap<String, Vec<&Download>> = BTreeMap::new();
    for download in &feed.downloads {
        games
            .entry(local::key(download).unwrap())
            .or_default()
            .push(download);
    }
    let path = std::env::temp_dir().join(format!("{}.index", new_id()));
    IndexFile::write(&path, &games, None, "2026-01-03").unwrap();
    let index = IndexFile::open(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    index
}

fn found(index: &IndexFile, title: &str) -> Vec<String> {
    local::keys_of(&[index], "steam", "1", title)
        .remove(0)
        .into_iter()
        .map(|key| key.trim_start_matches("title:").to_string())
        .collect()
}

#[test]
fn a_game_finds_its_own_downloads() {
    let index = index(&[
        "SuperTuxKart",
        "SuperTuxKart v1.4",
        "Hades",
        "Hades II",
        "The Battle for Wesnoth (v1.18)",
        "Open Kart",
    ]);
    assert_eq!(
        found(&index, "SuperTuxKart"),
        ["SuperTuxKart", "SuperTuxKart v1.4"]
    );
    assert_eq!(found(&index, "Hades"), ["Hades"]);
    assert_eq!(found(&index, "Hades II"), ["Hades II"]);
    assert_eq!(
        found(&index, "The Battle for Wesnoth"),
        ["The Battle for Wesnoth (v1.18)"]
    );
    assert!(found(&index, "Celeste").is_empty());
    assert!(found(&index, "").is_empty());
}

#[test]
fn other_games_of_a_series_stay_apart() {
    let index = index(&[
        "Portal",
        "Portal 2",
        "Portal Stories: Mel",
        "Dark Souls III Deluxe Edition (v1.15 + All DLCs)",
        "Dark Souls II",
        "Rocket League",
        "Rust",
        "Rusty Lake Hotel",
        "Cyberpunk 2077: Ultimate Edition (v2.13 + All DLCs, MULTi19)",
        "Resident Evil 6",
        "Resident Evil",
    ]);
    assert_eq!(found(&index, "Portal"), ["Portal"]);
    assert_eq!(found(&index, "Portal 2"), ["Portal 2"]);
    assert_eq!(
        found(&index, "DARK SOULS™ III"),
        ["Dark Souls III Deluxe Edition (v1.15 + All DLCs)"]
    );
    assert!(found(&index, "DARK SOULS™").is_empty());
    assert_eq!(found(&index, "Rust"), ["Rust"]);
    assert_eq!(
        found(&index, "Cyberpunk 2077"),
        ["Cyberpunk 2077: Ultimate Edition (v2.13 + All DLCs, MULTi19)"]
    );
    assert_eq!(found(&index, "Resident Evil 6"), ["Resident Evil 6"]);
    assert_eq!(found(&index, "Resident Evil"), ["Resident Evil"]);
}

#[test]
fn a_sources_own_words_dont_hide_a_game() {
    let titles = [
        "Project Zomboid 42.21.0",
        "Baldur\u{2019}s Gate 3 Free Download (v4.1.1.6995620)",
        "Baldur\u{2019}s Gate 3: Digital Deluxe Edition (v4.1.1.3622274 - Full Release + DLC)",
        "Mortal Shell 2: Devout Edition (v92086 + All DLCs + MULTi15) [DODI Repack]",
        "Sid Meier\u{2019}s Civilization VII: Settler\u{2019}s Edition \u{2013} v1.3.2 (1217315) + 34 DLCs",
        "Black Myth: Wukong DenuvOwO Crack only",
        "Mass Effect: Legendary Edition (v2.0 + MULTi9)",
        "Metro Exodus \u{2013} Enhanced Edition Free Download",
        "Baldur's Gate: Dark Alliance II (MULTi5) - [DODI Repack]",
    ];
    let index = index(&titles);
    let count = |title| found(&index, title).len();
    assert_eq!(count("Project Zomboid"), 1);
    assert_eq!(count("Baldur's Gate 3"), 2);
    assert_eq!(count("Mortal Shell II"), 1);
    assert_eq!(count("Sid Meier's Civilization VII"), 1);
    // other games, and no game at all
    let others = [
        "Baldur's Gate",
        "Mortal Shell",
        "Sid Meier's Civilization VI",
        "Black Myth: Wukong",
        "Mass Effect",
        "Metro Exodus",
        "Project Zomboid 2",
    ];
    for title in others {
        assert_eq!(count(title), 0, "{title}");
    }
}

#[test]
fn other_platforms_are_left_out() {
    let feed = |platform: &str| {
        json!({ "name": "T", "downloads": [{
            "title": "Game", "uris": [], "uploadDate": "", "fileSize": "", "platform": platform,
        }] })
        .to_string()
    };
    let key = |platform: &str| local::key(&Feed::parse(&feed(platform)).unwrap().downloads[0]);
    assert_eq!(key("Windows").as_deref(), Some("title:Game"));
    assert_eq!(key("PS2"), None);
}

#[test]
fn a_source_can_be_named_and_turned_off() {
    let source = json!({ "name": "Own", "customName": "Mine" });
    assert_eq!(name_of(&source), "Mine");
    assert!(is_enabled(&source));
    let off = json!({ "name": "Own", "customName": "", "enabled": false });
    assert_eq!(name_of(&off), "Own");
    assert!(!is_enabled(&off));
}
