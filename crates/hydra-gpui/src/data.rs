//! The library data, read and shaped by hydra-core, and the page-level glue:
//! filters, the card fields, the art plan.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::SharedString;
use hydra_core::library::{self, Collection, Presentation, SortBy};
use hydra_db::{Db, keys};
use hydra_i18n::I18n;
use serde_json::Value;

pub const FAVORITES_COLLECTION_ID: &str = "__favorites__";
pub const HIDDEN_COLLECTION_ID: &str = "__hidden__";

/// What the worker thread reads before the window shows anything.
pub struct Loaded {
    /// The visible rows.
    pub groups: Vec<Presentation>,
    /// The rows with the concealed games too (what the game page looks its
    /// game up in).
    pub all_groups: Vec<Presentation>,
    pub library_len: usize,
    pub millis: u128,
}

/// Read, then group. Every game is read; the unconcealed ones are the
/// library, and all of them are `all_groups`.
pub fn load(db: &Db) -> Loaded {
    let started = std::time::Instant::now();
    let auth = hydra_core::library_sync::auth_context(db);
    let all = library::load_library(db, Collection::All, auth.as_ref()).unwrap_or_else(|e| {
        log::error!("library: {e}");
        Vec::new()
    });
    let visible: Vec<library::LibraryGame> = all
        .iter()
        .filter(|g| !g.flag("isConcealed"))
        .cloned()
        .collect();
    let groups = library::group_library_games(&visible, &[]);
    let all_groups = if visible.len() == all.len() {
        groups.clone()
    } else {
        library::group_library_games(&all, &[])
    };
    Loaded {
        library_len: visible.len(),
        groups,
        all_groups,
        millis: started.elapsed().as_millis(),
    }
}

pub fn local_storage(db: &Db, key: &str) -> Option<String> {
    db.get_in::<String>(keys::LOCAL_STORAGE, key)
}

fn parse_list(value: Option<String>) -> Vec<String> {
    value
        .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
        .unwrap_or_default()
}

pub fn pref(prefs: &Value, key: &str) -> bool {
    prefs.get(key).and_then(Value::as_bool).unwrap_or(false)
}

// ---- the library page ---------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Grid,
    Compact,
    Large,
}

impl ViewMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ViewMode::Grid => "grid",
            ViewMode::Large => "large",
            ViewMode::Compact => "compact",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "grid" => ViewMode::Grid,
            "large" => ViewMode::Large,
            _ => ViewMode::Compact,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PageFilters {
    pub sort_by: SortBy,
    pub view: ViewMode,
    /// Where the games came from; none chosen shows them all.
    pub origins: Vec<Origin>,
    pub installed_only: bool,
    pub collection: Option<String>,
    pub query: String,
}

impl PageFilters {
    /// The library page's filters saved in `localStorage`.
    pub fn stored(db: &Db) -> Self {
        let chosen = parse_list(local_storage(db, "library-sources"));
        let origins = Origin::ALL
            .into_iter()
            .filter(|origin| chosen.iter().any(|id| id == origin.id()))
            .collect();
        let view = ViewMode::parse(&local_storage(db, "library-view-mode").unwrap_or_default());
        PageFilters {
            sort_by: local_storage(db, "library-sort-by")
                .map(|v| SortBy::parse(&v))
                .unwrap_or(SortBy::TitleAsc),
            view,
            origins,
            installed_only: local_storage(db, "library-installed-only").as_deref() == Some("true"),
            collection: local_storage(db, "library-collection").filter(|c| !c.is_empty()),
            query: String::new(),
        }
    }
}

/// The library's fuzzy title search: every query character in order.
pub fn fuzzy_matches(title: &str, query: &str) -> bool {
    let mut query_chars = query.chars().peekable();
    for ch in title.chars() {
        match query_chars.peek() {
            Some(&q) if q == ch => {
                query_chars.next();
            }
            Some(_) => {}
            None => break,
        }
    }
    query_chars.peek().is_none()
}

/// The lists that fill themselves from when a game was last played. Every
/// game is in exactly one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activity {
    /// Played in the last `PLAYING_DAYS` days.
    Playing,
    /// Has hours, none of them lately.
    Paused,
    /// No hours known; not every launcher shares them.
    Unplayed,
}

const PLAYING_DAYS: i64 = 30;

impl Activity {
    pub const ALL: [Activity; 3] = [Activity::Playing, Activity::Paused, Activity::Unplayed];

    /// The list's id, in the place of a collection's.
    pub fn id(self) -> &'static str {
        match self {
            Activity::Playing => "__playing__",
            Activity::Paused => "__paused__",
            Activity::Unplayed => "__unplayed__",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Activity::Playing => "library.list_playing",
            Activity::Paused => "library.list_paused",
            Activity::Unplayed => "library.list_unplayed",
        }
    }

    pub fn empty_text(self) -> &'static str {
        match self {
            Activity::Playing => "library.empty_playing",
            Activity::Paused => "library.empty_paused",
            Activity::Unplayed => "library.empty_unplayed",
        }
    }

    pub fn of_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|activity| activity.id() == id)
    }

    pub fn of(game: &library::LibraryGame, now_ms: i64) -> Self {
        let last = game
            .str("lastTimePlayed")
            .and_then(library::parse_iso_millis);
        match last {
            Some(at) if now_ms - at <= PLAYING_DAYS * 24 * 60 * 60 * 1000 => Activity::Playing,
            Some(_) => Activity::Paused,
            None if game.displayed_play_time() > 0.0 => Activity::Paused,
            None => Activity::Unplayed,
        }
    }
}

/// The game's lists once `list` is put on, or taken off when it was there.
pub fn toggled_lists(lists: &[String], list: &str) -> Vec<String> {
    let mut next: Vec<String> = lists.iter().filter(|own| *own != list).cloned().collect();
    if next.len() == lists.len() {
        next.push(list.to_string());
    }
    next
}

/// Where a game came from, as far as this PC can tell. It says nothing about
/// what was paid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    /// Steam, Epic, Riot and the like installed it.
    Store,
    /// This app downloaded it from one of the user's sources.
    Download,
    /// Found in a folder, or added by hand.
    Other,
}

impl Origin {
    pub const ALL: [Origin; 3] = [Origin::Store, Origin::Download, Origin::Other];

    pub fn id(self) -> &'static str {
        match self {
            Origin::Store => "store",
            Origin::Download => "download",
            Origin::Other => "other",
        }
    }
}

/// `stores`: the launcher of each installed game that has one, by key
/// (`pages::storage::installed_stores`).
pub fn origin(group: &Presentation, stores: &HashMap<String, String>) -> Origin {
    let store = |m: &library::LibraryGame| stores.get(&m.identity_key()).map(String::as_str);
    let any = |test: &dyn Fn(&library::LibraryGame) -> bool| group.members.iter().any(test);
    // the copy that starts decides, not a Steam record it shares the card with
    let copy = &group.members[group.operational];
    if copy.shop() == "custom" && store(copy).is_none() {
        return if any(&downloaded_here) {
            Origin::Download
        } else {
            Origin::Other
        };
    }
    // a downloaded installer can leave the same records as a store's own, but
    // not in Steam's library
    if any(&|m| store(m) == Some("Steam") || from_epic(m)) {
        Origin::Store
    } else if any(&downloaded_here) {
        Origin::Download
    } else if any(&|m| store(m).is_some() || library::game_source(m) != "hydra") {
        Origin::Store
    } else {
        Origin::Other
    }
}

fn from_epic(game: &library::LibraryGame) -> bool {
    game.download()
        .and_then(|d| d.get("downloader"))
        .and_then(Value::as_i64)
        == Some(hydra_core::repacks::Downloader::Epic as i64)
}

/// The app downloaded it, or is about to. A download given up halfway doesn't
/// count.
fn downloaded_here(game: &library::LibraryGame) -> bool {
    game.flag("downloadedHere")
        || game.download().is_some_and(|download| {
            download.get("status").and_then(Value::as_str) != Some("removed")
                || download.get("progress").and_then(Value::as_f64) >= Some(1.0)
        })
}

/// The library page's filters, minus the hidden-games collection (that needs
/// the account's hidden list), over cards already sorted (the page sorts
/// them, by the chosen sort or the custom order).
pub fn filter_ordered(
    groups: &[Rc<Presentation>],
    f: &PageFilters,
    stores: &HashMap<String, String>,
) -> Vec<Rc<Presentation>> {
    let mut out: Vec<Rc<Presentation>> = groups.to_vec();
    match f.collection.as_deref() {
        Some(FAVORITES_COLLECTION_ID) => out.retain(|g| g.game.flag("favorite")),
        Some(HIDDEN_COLLECTION_ID) | None => {}
        Some(collection) if let Some(activity) = Activity::of_id(collection) => {
            let now = crate::app::now_ms();
            out.retain(|g| Activity::of(&g.game, now) == activity)
        }
        Some(collection) => {
            out.retain(|g| g.game.collection_ids().iter().any(|id| id == collection))
        }
    }
    if !f.origins.is_empty() {
        out.retain(|g| f.origins.contains(&origin(g, stores)));
    }
    if f.installed_only {
        out.retain(|g| g.game.is_installed());
    }
    let query = library::search_key(&f.query);
    if !query.trim().is_empty() {
        let titles: Vec<String> = out
            .iter()
            .map(|g| library::search_key(g.game.title()))
            .collect();
        let mut keep = matching(&titles, &query).into_iter();
        out.retain(|_| keep.next().unwrap_or(false));
    }
    out
}

/// Which `titles` the search finds: the ones with its words in them, or else
/// the ones it may be a misspelling of.
fn matching(titles: &[String], query: &str) -> Vec<bool> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let has = |title: &String| words.iter().all(|word| title.contains(word));
    let found: Vec<bool> = titles.iter().map(has).collect();
    if found.contains(&true) {
        return found;
    }
    titles.iter().map(|t| fuzzy_matches(t, query)).collect()
}

/// How a card frames its art.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArtMode {
    /// object-fit: cover
    Cover,
    /// a picked cover: contain on #0a0a0a
    Contain,
    /// only an icon: blurred backdrop + the icon at up to 80% x 80%
    Framed,
    /// no art at all: the image icon placeholder
    None,
}

/// The card's art (grid and compact views).
#[derive(Clone, Debug)]
pub struct Plan {
    pub load_url: String,
    pub thumb_hash: Option<String>,
    pub mode: ArtMode,
    /// The original (no resized copies) may be animated; the card holds its
    /// first frame until hovered.
    pub animated: bool,
}

fn image_variants<'a>(
    game: &'a library::LibraryGame,
    url: &str,
) -> Option<&'a serde_json::Map<String, Value>> {
    let variants = game.get("images")?.get(url.trim())?.as_object()?;
    let has_base = variants
        .get("base")
        .and_then(Value::as_str)
        .is_some_and(|b| !b.is_empty());
    let has_widths = variants
        .get("widths")
        .and_then(Value::as_array)
        .is_some_and(|w| !w.is_empty());
    (has_base && has_widths).then_some(variants)
}

/// The smallest copy at least `target` wide, else the largest.
fn pick_variant(variants: &serde_json::Map<String, Value>, target: f32) -> Option<String> {
    let base = variants.get("base")?.as_str()?;
    let mut widths: Vec<u64> = variants
        .get("widths")?
        .as_array()?
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    widths.sort_unstable();
    let width = widths
        .iter()
        .copied()
        .find(|w| *w as f32 >= target)
        .or_else(|| widths.last().copied())?;
    Some(format!("{base}/w{width}.webp"))
}

/// URLs pass through, Windows/Unix paths become `local:`.
pub fn resolve_source(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
    {
        return trimmed.to_string();
    }
    if let Some(path) = trimmed.strip_prefix("local:") {
        return format!("local:{}", path.replace('\\', "/"));
    }
    let normalized = trimmed.replace('\\', "/");
    let bytes = normalized.as_bytes();
    if (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/')
        || normalized.starts_with('/')
    {
        return format!("local:{normalized}");
    }
    normalized
}

/// plan_for, for the grid and compact views. `failed` holds originals whose
/// resized copy failed; `level` is the fallback step (customCover -> cover ->
/// library -> icon) after broken originals.
pub fn plan_for(
    group: &Presentation,
    card_px_width: f32,
    level: usize,
    variant_failed: &HashSet<String>,
    large: bool,
) -> Plan {
    let game = &group.game;
    let selected = |kind: &str| {
        game.get("selectedArtworkTypes")
            .and_then(Value::as_array)
            .is_some_and(|types| types.iter().any(|t| t.as_str() == Some(kind)))
    };
    let candidates = art_candidates(group, large, &selected);
    let Some(&(raw, chosen)) = candidates.get(level) else {
        return Plan {
            load_url: String::new(),
            thumb_hash: None,
            mode: ArtMode::None,
            animated: false,
        };
    };
    // The large card fills its hero box even for a chosen grid cover.
    let mode = if !chosen && game.str("iconUrl") == Some(raw) {
        ArtMode::Framed
    } else if chosen && !large {
        ArtMode::Contain
    } else {
        ArtMode::Cover
    };
    // HYDRA_DEV_ANIMATED_COVER=<url or path>: every card (grid and large) shows this
    // (animated) cover, to check the hover playback
    if let Ok(dev) = std::env::var("HYDRA_DEV_ANIMATED_COVER") {
        return Plan {
            load_url: resolve_source(&dev),
            thumb_hash: None,
            mode: ArtMode::Cover,
            animated: crate::images::is_animated_candidate(&dev),
        };
    }
    let raw_trimmed = raw.trim().to_string();
    match image_variants(game, raw).filter(|_| !variant_failed.contains(&raw_trimmed)) {
        Some(variants) => Plan {
            thumb_hash: variants
                .get("thumbHash")
                .and_then(Value::as_str)
                .map(str::to_string),
            load_url: pick_variant(variants, card_px_width).unwrap_or_else(|| resolve_source(raw)),
            mode,
            animated: false,
        },
        None => Plan {
            load_url: resolve_source(raw),
            thumb_hash: None,
            mode,
            animated: crate::images::is_animated_candidate(raw),
        },
    }
}

/// The art a card tries, in fallback order (the heroes first on the large
/// card): (url, whether the user chose it).
fn art_candidates<'a>(
    group: &'a Presentation,
    large: bool,
    selected: &dyn Fn(&str) -> bool,
) -> Vec<(&'a str, bool)> {
    let game = &group.game;
    let mut candidates: Vec<(Option<&str>, bool)> = Vec::new();
    if large {
        candidates.push((game.str("customHeroImageUrl"), true));
        candidates.push((game.str("libraryHeroImageUrl"), selected("hero")));
        candidates.push((game.str("customCoverImageUrl"), true));
        candidates.push((game.str("coverImageUrl"), selected("grid")));
    } else {
        candidates.push((game.str("customCoverImageUrl"), true));
        candidates.push((game.str("coverImageUrl"), selected("grid")));
    }
    candidates.push((game.str("libraryImageUrl"), false));
    candidates.push((game.str("iconUrl"), false));
    candidates
        .into_iter()
        .filter_map(|(url, chosen)| url.filter(|u| !u.trim().is_empty()).map(|u| (u, chosen)))
        .collect()
}

/// A game's cover, for its colour (its icon without one).
pub fn cover_url(group: &Presentation) -> Option<String> {
    art_candidates(group, false, &|_| false)
        .first()
        .map(|(url, _)| resolve_source(url))
}

/// The original artwork a card's plan came from, to mark a broken resized copy.
pub fn has_variants(group: &Presentation, level: usize, large: bool) -> Option<String> {
    let game = &group.game;
    let candidates = art_candidates(group, large, &|_| false);
    let (raw, _) = candidates.get(level)?;
    image_variants(game, raw).map(|_| raw.trim().to_string())
}

/// The logo's width on the large card.
pub const LOGO_DISPLAY_WIDTH: f32 = 400.0;

pub fn logo_raw(group: &Presentation) -> Option<&str> {
    group
        .game
        .str("customLogoImageUrl")
        .or_else(|| group.game.str("logoImageUrl"))
        .filter(|l| !l.trim().is_empty())
        .map(str::trim)
}

/// The large card's logo: the resized copy at 400px (density-aware), else the original.
pub fn logo_url(
    group: &Presentation,
    scale: f32,
    variant_failed: &HashSet<String>,
) -> Option<String> {
    let game = &group.game;
    let logo = logo_raw(group)?;
    Some(
        match image_variants(game, logo).filter(|_| !variant_failed.contains(logo)) {
            Some(variants) => pick_variant(variants, LOGO_DISPLAY_WIDTH * scale)
                .unwrap_or_else(|| resolve_source(logo)),
            None => resolve_source(logo),
        },
    )
}

/// 1024-based, truncated to one decimal.
pub fn format_bytes(bytes: f64) -> String {
    const UNITS: [&str; 9] = ["B", "KB", "MB", "GB", "TB", "PB", "EB", "ZB", "YB"];
    if !bytes.is_finite() || bytes <= 0.0 {
        return "0 B".into();
    }
    let i = ((bytes.ln() / 1024f64.ln()).floor() as usize).min(UNITS.len() - 1);
    let value = bytes / 1024f64.powi(i as i32);
    let truncated = (value * 10.0).trunc() / 10.0;
    let text = if truncated.fract() == 0.0 {
        format!("{}", truncated as i64)
    } else {
        format!("{truncated:.1}")
    };
    format!("{text} {}", UNITS[i])
}

/// What a card shows besides its art.
#[derive(Clone, Debug)]
pub struct CardInfo {
    pub id: SharedString,
    pub title: SharedString,
    pub show_playtime: bool,
    pub playtime_long: SharedString,
    /// The line under the cover: the hours, then the size on the disk.
    pub meta: SharedString,
    pub manual_playtime: bool,
    pub hidden_from_others: bool,
    pub concealed: bool,
    pub steam_badge: bool,
    pub epic_badge: bool,
    pub show_achievements: bool,
    pub achievements: i32,
    pub unlocked: i32,
    /// The large card's size bars: (installer 0 / installed 1, label, width px).
    pub size_bars: Vec<(u8, SharedString, f32)>,
}

impl CardInfo {
    pub fn has_achievements(&self) -> bool {
        self.show_achievements && (self.achievements > 0 || self.unlocked > 0)
    }
    pub fn completed(&self) -> bool {
        self.achievements > 0 && self.unlocked >= self.achievements
    }
}

/// A card's play time: minutes under two hours, else hours.
pub fn format_play_time(i18n: &I18n, ms: f64, short: bool) -> String {
    let minutes = ms / 60000.0;
    if minutes < 120.0 {
        let key = if short {
            "library.amount_minutes_short"
        } else if minutes.round() as i64 == 1 {
            "library.amount_minute"
        } else {
            "library.amount_minutes"
        };
        return i18n.t_with(
            key,
            &[("amount", format!("{}", minutes.round() as i64).into())],
        );
    }
    let hours = minutes / 60.0;
    if short {
        i18n.t_with(
            "library.amount_hours_short",
            &[("amount", format!("{}", hours.floor() as i64).into())],
        )
    } else {
        i18n.t_with(
            "library.amount_hours",
            &[("amount", i18n.format_number(hours.round()).into())],
        )
    }
}

/// `size`: what the game's files were measured at.
pub fn card_info(group: &Presentation, size: Option<u64>, prefs: &Value, i18n: &I18n) -> CardInfo {
    let game = &group.game;
    let active: Vec<&library::LibraryGame> = group
        .members
        .iter()
        .filter(|m| !m.flag("isDeleted"))
        .collect();
    let steam_import = active
        .iter()
        .any(|m| m.0.get("hasActiveSteamImport") == Some(&Value::Bool(true)));
    let epic_import = active
        .iter()
        .any(|m| m.0.get("hasActiveEpicImport") == Some(&Value::Bool(true)));
    let play_ms = [
        "playTimeInMilliseconds",
        "steamPlayTimeInMilliseconds",
        "epicPlayTimeInMilliseconds",
    ]
    .iter()
    .map(|k| game.number(k).unwrap_or(0.0).max(0.0))
    .sum::<f64>();
    let achievements = game.number("achievementCount").unwrap_or(0.0).max(0.0) as i32;
    let unlocked = game
        .number("unlockedAchievementCount")
        .unwrap_or(0.0)
        .max(0.0) as i32;
    // the size bars: larger first, proportional widths up to 80px
    let mut sizes: Vec<(u8, f64)> = Vec::new();
    if let Some(bytes) = game.number("installerSizeInBytes").filter(|b| *b > 0.0) {
        sizes.push((0, bytes));
    }
    if let Some(bytes) = game.number("installedSizeInBytes").filter(|b| *b > 0.0) {
        sizes.push((1, bytes));
    }
    sizes.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let max_bytes = sizes.first().map(|s| s.1).unwrap_or(1.0);
    let size_bars = if pref(prefs, "hideLibraryReadySizeBadges") {
        Vec::new()
    } else {
        sizes
            .iter()
            .map(|(kind, bytes)| {
                (
                    *kind,
                    SharedString::from(format_bytes(*bytes)),
                    ((bytes / max_bytes) * 80.0).round() as f32,
                )
            })
            .collect()
    };
    let mut meta = Vec::new();
    if !pref(prefs, "hideLibraryGameBadges") {
        meta.push(if play_ms >= 60_000.0 {
            format_play_time(i18n, play_ms, false)
        } else {
            i18n.t("library.no_hours")
        });
    }
    if !pref(prefs, "hideLibraryReadySizeBadges")
        && let Some(bytes) = size
            .map(|bytes| bytes as f64)
            .or_else(|| game.number("installedSizeInBytes"))
            .filter(|bytes| *bytes > 0.0)
    {
        meta.push(format_bytes(bytes));
    }
    CardInfo {
        size_bars,
        meta: meta.join(" \u{b7} ").into(),
        id: game.id().to_string().into(),
        title: match game.title() {
            "" => crate::app::tr("game_details.unknown_game"),
            title => title.to_string().into(),
        },
        // a game never played says nothing
        show_playtime: play_ms >= 60_000.0 && !pref(prefs, "hideLibraryGameBadges"),
        playtime_long: format_play_time(i18n, play_ms, false).into(),
        manual_playtime: game.flag("hasManuallyUpdatedPlaytime"),
        hidden_from_others: game.flag("isHiddenFromOthers"),
        concealed: game.flag("isConcealed"),
        steam_badge: steam_import && !pref(prefs, "hideSteamLibraryBadges"),
        epic_badge: epic_import && !pref(prefs, "hideEpicLibraryBadges"),
        show_achievements: !pref(prefs, "hideLibraryAchievementProgress"),
        achievements: achievements.max(unlocked),
        unlocked,
    }
}

/// The signed-in user from the cached `userDetails` (no /profile/me call).
pub struct User {
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub has_subscription: bool,
}

pub fn cached_user(db: &Db) -> Option<User> {
    let user: Value = serde_json::from_str(&local_storage(db, "userDetails")?).ok()?;
    let name = user.get("displayName")?.as_str()?.to_string();
    if name.is_empty() {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default();
    Some(User {
        display_name: name,
        avatar_url: user
            .get("profileImageUrl")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .map(str::to_string),
        has_subscription: user
            .get("subscription")
            .and_then(|s| s.get("expiresAt"))
            .and_then(Value::as_str)
            .and_then(library::parse_iso_millis)
            .is_some_and(|expires| expires > now),
    })
}

/// Everything the window shares.
pub struct Shared {
    pub db: Arc<Db>,
}

impl Shared {
    /// The live language (Settings can change it).
    pub fn tr(&self, key: &str) -> SharedString {
        crate::app::i18n().t(key).into()
    }
}

#[cfg(test)]
mod origin_tests {
    use super::*;
    use serde_json::json;

    fn group(fields: Value) -> Presentation {
        let mut game = library::LibraryGame::default();
        game.set("shop", json!("steam"));
        game.set("objectId", json!("1"));
        for (key, value) in fields.as_object().unwrap() {
            game.set(key, value.clone());
        }
        Presentation {
            members: vec![game.clone()],
            game,
            operational: 0,
            catalogue_shop: "steam".into(),
            catalogue_object_id: "1".into(),
        }
    }

    fn told(fields: Value, store: Option<&str>) -> Origin {
        let group = group(fields);
        let stores = store
            .map(|s| (group.game.identity_key(), s.to_string()))
            .into_iter()
            .collect();
        origin(&group, &stores)
    }

    #[test]
    fn stores_downloads_and_the_rest_are_told_apart() {
        let done = json!({"download": {"status": "complete", "progress": 1}});
        assert_eq!(told(json!({}), Some("Steam")), Origin::Store);
        assert_eq!(told(json!({}), Some("Riot Games")), Origin::Store);
        assert_eq!(told(json!({}), None), Origin::Other);
        assert_eq!(told(done.clone(), None), Origin::Download);
        // its installer may write a store's record
        assert_eq!(told(done.clone(), Some("GOG")), Origin::Download);
        // the copy that runs is Steam's
        assert_eq!(told(done, Some("Steam")), Origin::Store);
    }

    #[test]
    fn a_steam_record_beside_it_doesnt_make_a_copy_trusted() {
        let mut both = group(json!({"hasActiveSteamImport": true}));
        assert_eq!(origin(&both, &HashMap::new()), Origin::Store);
        let copy = group(json!({"shop": "custom", "objectId": "a"})).game;
        both.members.push(copy.clone());
        both.operational = 1;
        both.game = copy;
        assert_eq!(origin(&both, &HashMap::new()), Origin::Other);
        both.members[0].set("downloadedHere", json!(true));
        assert_eq!(origin(&both, &HashMap::new()), Origin::Download);
        // its own launcher installed it
        let stores = HashMap::from([("custom:a".to_string(), "GOG".to_string())]);
        both.members[0].set("downloadedHere", json!(false));
        assert_eq!(origin(&both, &stores), Origin::Store);
    }

    #[test]
    fn a_download_is_remembered_once_it_finished() {
        let removed =
            |progress: f64| json!({"download": {"status": "removed", "progress": progress}});
        assert_eq!(told(removed(1.0), None), Origin::Download);
        assert_eq!(told(removed(0.4), None), Origin::Other);
        assert_eq!(
            told(json!({"downloadedHere": true}), None),
            Origin::Download
        );
        let epic = hydra_core::repacks::Downloader::Epic as i64;
        let epic = json!({"download": {"status": "complete", "downloader": epic}});
        assert_eq!(told(epic, None), Origin::Store);
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;
    use serde_json::json;

    fn game(record: serde_json::Value) -> library::LibraryGame {
        library::LibraryGame(record.as_object().cloned().unwrap_or_default().into())
    }

    #[test]
    fn games_sort_themselves_by_when_they_were_played() {
        let now = library::parse_iso_millis("2026-12-24T12:00:00.000Z").unwrap();
        let of = |record| Activity::of(&game(record), now);
        assert_eq!(
            of(json!({"lastTimePlayed": "2026-12-01T12:00:00.000Z"})),
            Activity::Playing
        );
        assert_eq!(
            of(json!({"lastTimePlayed": "2026-10-01T12:00:00.000Z"})),
            Activity::Paused
        );
        // hours from the launcher, without a date
        assert_eq!(
            of(json!({"steamPlayTimeInMilliseconds": 60000})),
            Activity::Paused
        );
        assert_eq!(of(json!({"lastTimePlayed": null})), Activity::Unplayed);
    }

    #[test]
    fn a_list_goes_on_and_off() {
        let one = vec!["list-1".to_string()];
        let both = toggled_lists(&one, "list-2");
        assert_eq!(both, ["list-1", "list-2"]);
        assert_eq!(toggled_lists(&both, "list-2"), one);
    }
}

#[cfg(test)]
mod search_tests {
    use super::matching;

    #[test]
    fn the_words_come_before_a_guess() {
        let titles = ["devil may cry hd collection", "resident evil 6"].map(String::from);
        assert_eq!(matching(&titles, "dev"), [true, false]);
        assert_eq!(matching(&titles, "cry devil"), [true, false]);
        assert_eq!(matching(&titles, "evil"), [true, true]);
        // letters left out
        assert_eq!(matching(&titles, "rsdnt"), [false, true]);
    }
}
