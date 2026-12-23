//! The title bar's search, in a dropdown under its field: recent searches
//! (LevelDB `searchHistory`) until two characters are typed, then the games
//! of the library, the user's own installers and sources, and Steam's store.
//! Enter runs the active row, else filters the library.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, Focusable, FontWeight, Global,
    InteractiveElement, IntoElement, MotionDurationExt, MouseButton, ParentElement, Pixels, Render,
    RenderImage, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task, WeakEntity,
    Window, div, millis, prelude::*, px, svg,
};
use gpui_elements::editable_text::{EditableTextState, actions::SelectAll};
use hydra_core::installers::Installer;
use hydra_core::library::Presentation;
use hydra_media::images::{self as media, Op};
use serde_json::{Value, json};

use crate::app::{self, tr};
use crate::assets::icon;
use crate::services::installers;
use crate::theme::{self, ease, hex, white};
use crate::ui_thread;

gpui::actions!(
    title_search,
    [
        /// Up in the title bar's field: the previous row.
        SearchUp,
        /// Down: the next row (opening the dropdown).
        SearchDown,
        /// Escape: the dropdown closes, the field lets go.
        SearchEscape,
        /// Ctrl+K or Ctrl+F anywhere: the field.
        FocusSearch,
    ]
);

/// The field's keys, over its own Up / Down / Escape.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    let context = Some("TitleSearch > EditableText");
    vec![
        gpui::KeyBinding::new("up", SearchUp, context),
        gpui::KeyBinding::new("down", SearchDown, context),
        gpui::KeyBinding::new("escape", SearchEscape, context),
        gpui::KeyBinding::new("ctrl-k", FocusSearch, None),
        gpui::KeyBinding::new("ctrl-f", FocusSearch, None),
    ]
}

const HISTORY_KEY: &str = "searchHistory";
const MAX_HISTORY_ENTRIES: usize = 15;
const MAX_QUERY_LENGTH: usize = 255;
/// Shorter texts show the recent searches instead of results.
const MIN_QUERY_LENGTH: usize = 2;
const LIBRARY_LIMIT: usize = 5;
const INSTALLERS_LIMIT: usize = 3;
const STEAM_LIMIT: usize = 5;
const SOURCES_LIMIT: usize = 4;
const STEAM_SEARCH: &str = "https://store.steampowered.com/api/storesearch/";
const STEAM_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEIGHT: f32 = 520.;
const ICON_WIDTH: f32 = 16.;
/// Steam's small capsule (231 x 87).
const CAPSULE_WIDTH: f32 = 42.;
const PICTURE_HEIGHT: f32 = 16.;
/// How long typing pauses before Steam is asked.
const STEAM_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Clone)]
struct HistoryEntry {
    query: String,
    timestamp: i64,
    context: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Suggestion {
    pub title: String,
    pub object_id: String,
    pub shop: String,
    pub icon_url: Option<String>,
    /// What the store asks for it, when it says.
    pub price: Option<Price>,
}

/// A store's price, as shown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Price {
    /// "SAR 57.25"; `None` when it is free.
    pub now: Option<SharedString>,
    /// The price without the discount, and the discount in percent.
    pub before: Option<(SharedString, u64)>,
}

impl Price {
    /// Amounts in hundredths. `None` without a currency.
    pub fn new(currency: &str, before: u64, now: u64) -> Option<Price> {
        if currency.is_empty() {
            return None;
        }
        let text = |hundredths: u64| -> SharedString {
            let (whole, rest) = (hundredths / 100, hundredths % 100);
            let sign = match currency {
                "USD" => "$",
                "EUR" => "€",
                "GBP" => "£",
                _ => "",
            };
            let amount = if rest == 0 && sign.is_empty() {
                whole.to_string()
            } else {
                format!("{whole}.{rest:02}")
            };
            if sign.is_empty() {
                format!("{currency} {amount}").into()
            } else {
                format!("{sign}{amount}").into()
            }
        };
        Some(Price {
            now: (now > 0).then(|| text(now)),
            before: (before > now && now > 0)
                .then(|| (text(before), (before - now) * 100 / before))
                .filter(|(_, percent)| *percent > 0),
        })
    }
}

/// The country set in Windows, whose prices Steam gives.
pub(crate) fn country() -> &'static str {
    static COUNTRY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    COUNTRY.get_or_init(|| {
        #[cfg(windows)]
        let set = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey("Control Panel\\International\\Geo")
            .and_then(|key| key.get_value::<String, _>("Name"))
            .ok();
        #[cfg(not(windows))]
        let set: Option<String> = None;
        set.filter(|name| name.len() == 2 && name.bytes().all(|b| b.is_ascii_alphabetic()))
            .map_or_else(|| "us".into(), |name| name.to_ascii_lowercase())
    })
}

/// What the typed text found, in the order shown.
#[derive(Default)]
struct Results {
    library: Vec<Suggestion>,
    installers: Vec<Installer>,
    sources: Vec<Suggestion>,
    steam: Vec<Suggestion>,
}

/// One row of the dropdown.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    History(String),
    Game(Suggestion),
    Installer(Installer),
}

impl Results {
    fn rows(&self) -> Vec<Row> {
        let library = self.library.iter().cloned().map(Row::Game);
        let installers = self.installers.iter().cloned().map(Row::Installer);
        let steam = self.steam.iter().cloned().map(Row::Game);
        let sources = self.sources.iter().cloned().map(Row::Game);
        library
            .chain(installers)
            .chain(sources)
            .chain(steam)
            .collect()
    }
}

pub struct Search {
    history: Vec<HistoryEntry>,
    results: Results,
    /// the text the results are for (and highlight); empty: recent searches
    results_query: String,
    /// Steam's answers, by `steam_key`
    steam_cache: HashMap<String, Vec<Suggestion>>,
    /// the key of the Steam search waiting to go out or for its answer
    steam_pending: Option<String>,
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    debounce: Option<Task<()>>,
    /// bumped per request: older responses are dropped
    generation: u64,
    /// The dropdown shows: set on focus, cleared on Escape, a pick or a
    /// press outside.
    open: bool,
    focused: bool,
    active_index: i32,
    scroll: ScrollHandle,
    /// The active row moved: it scrolls into view.
    reveal_active: bool,
    /// The text this module put in the field: it isn't typed, so it never
    /// goes to Steam.
    set_text: Option<String>,
    /// "library" | "catalogue" | other routes
    route: &'static str,
    /// The title bar's field and where it is (window coordinates).
    field: Option<WeakEntity<EditableTextState>>,
    pub(crate) anchor: Option<Bounds<Pixels>>,
    blur_task: Option<Task<()>>,
    /// the search applied after typing stops: 180ms on the library, 250ms
    /// elsewhere
    apply_task: Option<Task<()>>,
}

struct SearchGlobal(Entity<Search>);

impl Global for SearchGlobal {}

pub fn install(cx: &mut App) {
    let history: Vec<HistoryEntry> = app::db()
        .get::<Vec<Value>>(HISTORY_KEY)
        .unwrap_or_default()
        .iter()
        .map(|e| HistoryEntry {
            query: e
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            timestamp: e
                .get("timestamp")
                .and_then(Value::as_i64)
                .unwrap_or_default(),
            context: e
                .get("context")
                .and_then(Value::as_str)
                .unwrap_or("catalogue")
                .to_string(),
        })
        .filter(|e| !e.query.is_empty())
        .collect();
    let entity = cx.new(|_| Search {
        history,
        results: Results::default(),
        results_query: String::new(),
        steam_cache: HashMap::new(),
        steam_pending: None,
        icons: HashMap::new(),
        debounce: None,
        generation: 0,
        open: false,
        focused: false,
        active_index: -1,
        scroll: ScrollHandle::new(),
        reveal_active: false,
        set_text: None,
        route: "library",
        field: None,
        anchor: None,
        blur_task: None,
        apply_task: None,
    });
    cx.set_global(SearchGlobal(entity));
    cx.on_action(|_: &FocusSearch, cx| {
        // the window is busy with the key: after it
        cx.defer(|cx| {
            let field = with(cx, |s, _| s.field.clone()).flatten();
            let (Some(field), Some(window)) = (
                field.and_then(|f| f.upgrade()),
                crate::shell::main_window(cx),
            ) else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                field.read(cx).focus_handle(cx).focus(window, cx);
                // what was typed before is replaced, once the field has the keys
                window.on_next_frame(|window, cx| {
                    window.dispatch_action(Box::new(SelectAll), cx);
                });
            });
        });
    });
}

pub fn entity(cx: &App) -> Option<Entity<Search>> {
    cx.try_global::<SearchGlobal>().map(|g| g.0.clone())
}

fn with<R>(cx: &mut App, f: impl FnOnce(&mut Search, &mut Context<Search>) -> R) -> Option<R> {
    let entity = entity(cx)?;
    Some(entity.update(cx, f))
}

/// The title bar's field (its text follows the searches).
pub fn set_field(field: WeakEntity<EditableTextState>, cx: &mut App) {
    with(cx, |s, _| s.field = Some(field));
}

/// The route changed: the context (library / catalogue) and the field's
/// text (it follows the library query or the catalogue title).
pub fn set_route(route: &'static str, text: String, cx: &mut App) {
    with(cx, |s, cx| {
        s.route = route;
        s.set_field_text(&text, cx);
        s.refresh(false, cx);
    });
}

/// The index of installers was read again.
pub fn installers_changed(cx: &mut App) {
    with(cx, |s, cx| {
        if s.results_query.is_empty() {
            return;
        }
        let found = installers::search(&s.results_query, INSTALLERS_LIMIT);
        if found == s.results.installers {
            return;
        }
        s.results.installers = found;
        // the rows from there on moved
        if s.active_index >= s.results.library.len() as i32 {
            s.active_index = -1;
        }
        cx.notify();
    });
}

fn context(route: &str) -> &'static str {
    if route == "library" {
        "library"
    } else {
        "catalogue"
    }
}

/// Field focus: the dropdown opens.
pub fn on_focus(cx: &mut App) {
    with(cx, |s, cx| {
        s.blur_task = None;
        s.focused = true;
        s.active_index = -1;
        s.open = true;
        s.refresh(false, cx);
    });
}

/// The field lost focus: a click on the dropdown lands before it closes
/// (200ms).
pub fn on_blur(cx: &mut App) {
    with(cx, |s, cx| {
        s.blur_task = Some(cx.spawn(async move |s, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = s.update(cx, |s, cx| {
                s.focused = false;
                s.close(cx);
                s.refresh(false, cx);
            });
        }));
    });
}

/// The field's text changed: the results, and after a pause the search
/// itself (the library's query, or the catalogue's title), so clearing the
/// field brings the full list back.
pub fn on_edited(cx: &mut App) {
    with(cx, |s, cx| {
        s.active_index = -1;
        s.scroll.set_offset(gpui::point(px(0.), px(0.)));
        let query = s.field_text(cx);
        let typed = s.set_text.as_deref() != Some(query.as_str());
        if typed {
            s.set_text = None;
        }
        s.refresh(typed, cx);
        let on_library = s.route == "library";
        // offline the dropdown answers and the covers stay; an emptied field
        // brings back what Enter filtered
        if !hydra_core::config::ONLINE_SERVICES && !query.is_empty() {
            s.apply_task = None;
            return;
        }
        let delay = if on_library { 180 } else { 250 };
        s.apply_task = Some(cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = cx.update(|cx| crate::shell::live_search(query, on_library, cx));
        }));
    });
}

/// Down: the next row (opening the dropdown when closed).
pub fn on_down(cx: &mut App) {
    with(cx, |s, cx| {
        if !s.open {
            s.open = true;
            s.refresh(false, cx);
        }
        if s.active_index < s.rows().len() as i32 - 1 {
            s.active_index += 1;
            s.reveal_active = true;
        }
        cx.notify();
    });
}

pub fn on_up(cx: &mut App) {
    with(cx, |s, cx| {
        if s.active_index > -1 {
            s.active_index -= 1;
            s.reveal_active = true;
        }
        cx.notify();
    });
}

/// Escape: the dropdown closes and the field lets go.
pub fn on_escape(window: &mut Window, cx: &mut App) {
    with(cx, |s, cx| s.close(cx));
    window.blur(cx);
}

/// Enter: the active row, else the search itself.
pub fn on_enter(window: &mut Window, cx: &mut App) {
    let Some((active, text)) = with(cx, |s, cx| {
        let active = usize::try_from(s.active_index)
            .ok()
            .and_then(|index| s.rows().into_iter().nth(index));
        (active, s.field_text(cx))
    }) else {
        return;
    };
    match active {
        Some(row) => enter(&row, true, &text, window, cx),
        None if !text.trim().is_empty() => {
            // the first of the user's own games, marked in the dropdown
            if !hydra_core::config::ONLINE_SERVICES
                && let Some(game) = with(cx, |s, _| s.results.library.first().cloned()).flatten()
            {
                enter(&Row::Game(game), false, &text, window, cx);
                return;
            }
            // nothing of the user's own matches: Enter takes the first result
            let first = with(cx, |s, _| {
                s.results
                    .library
                    .is_empty()
                    .then(|| s.rows().into_iter().next())
                    .flatten()
            })
            .flatten();
            match first {
                Some(row @ Row::Game(_)) => activate(&row, window, cx),
                _ => execute(&text, window, cx),
            }
        }
        None => {}
    }
}

/// Enter on a row: a game that can be played starts, when it was `picked`
/// with the arrows or its whole name was typed; the others open.
fn enter(row: &Row, picked: bool, text: &str, window: &mut Window, cx: &mut App) {
    if let Row::Game(game) = row
        && let Some(group) = owned(game)
        && can_start(&group, cx)
        && (picked || is_name(&game.title, text))
    {
        play(&group, window, cx);
        return;
    }
    activate(row, window, cx);
}

fn is_name(title: &str, text: &str) -> bool {
    title.to_lowercase() == text.trim().to_lowercase()
}

/// The library's game behind a result.
fn owned(item: &Suggestion) -> Option<Presentation> {
    app::library()
        .iter()
        .find(|g| g.catalogue_shop == item.shop && g.catalogue_object_id == item.object_id)
        .cloned()
}

fn can_start(group: &Presentation, cx: &App) -> bool {
    crate::services::missing_programs::can_play(&group.game)
        && !crate::services::games::is_running(group.game.id(), cx)
}

fn play(group: &Presentation, window: &mut Window, cx: &mut App) {
    with(cx, |s, cx| {
        s.close(cx);
        // done with: the next search starts empty
        s.set_field_text("", cx);
    });
    window.blur(cx);
    crate::services::games::play(group.game.shop(), group.game.object_id(), cx);
}

/// A row's click, or Enter on it.
fn activate(row: &Row, window: &mut Window, cx: &mut App) {
    match row {
        Row::History(query) => execute(query, window, cx),
        Row::Game(game) => open_game(game, window, cx),
        Row::Installer(installer) => {
            with(cx, |s, cx| s.close(cx));
            window.blur(cx);
            installers::confirm_run(installer, cx);
        }
    }
}

/// Run a search: a history pick or Enter.
pub fn execute(query: &str, window: &mut Window, cx: &mut App) {
    with(cx, |s, _| s.apply_task = None);
    let query: String = query.chars().take(MAX_QUERY_LENGTH).collect();
    let route = with(cx, |s, cx| {
        s.set_field_text(&query, cx);
        if !query.trim().is_empty() {
            s.add_to_history(&query, context(s.route));
        }
        s.close(cx);
        s.route
    })
    .unwrap_or("library");
    window.blur(cx);
    // the library applies it now; elsewhere the catalogue opens on it
    crate::shell::submit_search(query, route == "library", cx);
}

fn open_game(item: &Suggestion, window: &mut Window, cx: &mut App) {
    with(cx, |s, cx| s.close(cx));
    window.blur(cx);
    crate::shell::navigate(
        crate::nav::GameRoute {
            shop: item.shop.clone(),
            object_id: item.object_id.clone(),
            title: item.title.clone(),
        }
        .path(),
        cx,
    );
}

/// Library suggestions: a substring match, or the query's letters in order.
fn library_suggestions(query: &str, limit: usize) -> Vec<Suggestion> {
    let normalized = query.trim().to_lowercase();
    if normalized.chars().count() < MIN_QUERY_LENGTH {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for group in app::library().iter() {
        let title = group.game.title().to_string();
        let lower = title.to_lowercase();
        let found = lower.contains(&normalized) || {
            let mut wanted = normalized.chars().peekable();
            for c in lower.chars() {
                if wanted.peek() == Some(&c) {
                    wanted.next();
                }
            }
            wanted.peek().is_none()
        };
        if found {
            matches.push(Suggestion {
                icon_url: crate::data::cover_url(group),
                title,
                object_id: group.catalogue_object_id.clone(),
                shop: group.catalogue_shop.clone(),
                price: None,
            });
        }
    }
    matches.sort_by_key(|game| rank(&game.title, &normalized));
    matches.truncate(limit);
    matches
}

/// The better a name fits the text, the lower: the whole name, its start, the
/// start of a word in it, anywhere, only its letters.
fn rank(title: &str, text: &str) -> u8 {
    let title = title.to_lowercase();
    let word_start = || {
        title
            .match_indices(text)
            .any(|(at, _)| !title[..at].ends_with(char::is_alphanumeric))
    };
    match title.find(text) {
        _ if title == text => 0,
        Some(0) => 1,
        Some(_) if word_start() => 2,
        Some(_) => 3,
        None => 4,
    }
}

/// The downloads of the user's sources that match, a title once. Reads the
/// disk: call it from a worker.
pub(crate) fn from_sources(query: &str, limit: usize) -> Vec<Suggestion> {
    let mut found: Vec<Suggestion> = Vec::new();
    for download in hydra_core::download_sources::search(&app::db(), query, limit * 3) {
        let title = download
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if title.is_empty() || found.iter().any(|game| game.title == title) {
            continue;
        }
        let route = crate::nav::GameRoute::from_source(title);
        found.push(Suggestion {
            title: route.title,
            object_id: route.object_id,
            shop: route.shop,
            icon_url: None,
            price: None,
        });
    }
    found.truncate(limit);
    found
}

fn steam_key(query: &str) -> String {
    query.to_lowercase()
}

fn steam_url(query: &str, language: &str) -> Result<reqwest::Url, String> {
    let params = [("term", query), ("l", language), ("cc", country())];
    reqwest::Url::parse_with_params(STEAM_SEARCH, &params).map_err(|error| error.to_string())
}

/// Steam's public store search. Blocks: call it from a worker.
pub(crate) fn fetch_steam(query: &str, language: &str) -> Result<Vec<Suggestion>, String> {
    let answer: Value = hydra_store::http_client()
        .get(steam_url(query, language)?)
        .timeout(STEAM_TIMEOUT)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        // the address has the typed text: it stays out of the log
        .map_err(|error| error.without_url().to_string())?;
    Ok(parse_steam(&answer))
}

/// Whether a store entry is an extra for a game, by its name: Steam's answer
/// calls everything an "app".
pub(crate) fn is_extra(name: &str) -> bool {
    let name = name.to_lowercase();
    if name.ends_with("soundtrack") || name.ends_with(" dlc") {
        return true;
    }
    // "Rust - Voice Props Pack", "Game: Season Pass"
    const EXTRAS: [&str; 7] = [
        "pack",
        "pass",
        "dlc",
        "skin",
        "skins",
        "artbook",
        "wallpapers",
    ];
    name.rsplit_once([':', '-', '–'])
        .and_then(|(_, extra)| extra.split_whitespace().last())
        .is_some_and(|last| EXTRAS.contains(&last))
}

/// The games of Steam's answer, without their extras.
fn parse_steam(answer: &Value) -> Vec<Suggestion> {
    let items = answer.get("items").and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("app"))
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_u64)?;
            let name = item.get("name").and_then(Value::as_str)?.trim();
            if name.is_empty() || is_extra(name) {
                return None;
            }
            Some(Suggestion {
                title: name.to_string(),
                object_id: id.to_string(),
                shop: "steam".into(),
                icon_url: item
                    .get("tiny_image")
                    .and_then(Value::as_str)
                    .filter(|url| url.starts_with("https://"))
                    .map(str::to_string),
                price: item.get("price").and_then(|price| {
                    let amount = |key| price.get(key).and_then(Value::as_u64);
                    let currency = price.get("currency").and_then(Value::as_str)?;
                    let now = amount("final")?;
                    Price::new(currency, amount("initial").unwrap_or(now), now)
                }),
            })
        })
        .collect()
}

/// The Steam results shown: the games `owned` doesn't have.
fn steam_results(found: &[Suggestion], owned: impl Fn(&Suggestion) -> bool) -> Vec<Suggestion> {
    found
        .iter()
        .filter(|game| !owned(game))
        .take(STEAM_LIMIT)
        .cloned()
        .collect()
}

pub(crate) fn in_library(game: &Suggestion) -> bool {
    app::library_keys().contains(&format!("{}:{}", game.shop, game.object_id))
        || app::library().iter().any(|group| {
            group.catalogue_shop == game.shop && group.catalogue_object_id == game.object_id
        })
}

/// The highlight: the words that start as the query's do, merged, in order: (text,
/// highlighted).
fn highlight(text: &str, query: &str) -> Vec<(String, bool)> {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return vec![(text.to_string(), false)];
    }
    let lower = text.to_lowercase();
    // byte offsets line up only while lowercasing keeps lengths; otherwise skip
    if lower.len() != text.len() {
        return vec![(text.to_string(), false)];
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for word in &words {
        let mut from = 0;
        while let Some(found) = lower[from..].find(word.as_str()) {
            let start = from + found;
            let end = start + word.len();
            // where a word starts
            if start == 0 || !lower[..start].ends_with(char::is_alphanumeric) {
                ranges.push((start, end));
            }
            from = start + word.len().max(1);
            if from >= lower.len() {
                break;
            }
        }
    }
    // one letter grown and another shrunk keep the length but not the offsets
    let fits = |(start, end): &(usize, usize)| {
        text.is_char_boundary(*start) && text.is_char_boundary(*end)
    };
    if ranges.is_empty() || !ranges.iter().all(fits) {
        return vec![(text.to_string(), false)];
    }
    ranges.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut parts = Vec::new();
    let mut last = 0;
    for (start, end) in merged {
        if start > last {
            parts.push((text[last..start].to_string(), false));
        }
        parts.push((text[start..end].to_string(), true));
        last = end;
    }
    if last < text.len() {
        parts.push((text[last..].to_string(), false));
    }
    parts
}

impl Search {
    fn field_text(&self, cx: &App) -> String {
        self.field
            .as_ref()
            .and_then(|f| f.upgrade())
            .map(|f| f.read(cx).as_str().to_string())
            .unwrap_or_default()
    }

    fn set_field_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(field) = self.field.as_ref().and_then(|f| f.upgrade())
            && field.read(cx).as_str() != text
        {
            self.set_text = Some(text.to_string());
            field.update(cx, |t, cx| t.emplace(text, cx));
        }
    }

    fn visible_history(&self) -> Vec<String> {
        let context = context(self.route);
        self.history
            .iter()
            .filter(|e| e.context == context)
            .take(3)
            .map(|e| e.query.clone())
            .collect()
    }

    /// The rows shown, in order.
    fn rows(&self) -> Vec<Row> {
        if self.results_query.is_empty() {
            let history = self.visible_history();
            history.into_iter().map(Row::History).collect()
        } else {
            self.results.rows()
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.active_index = -1;
        self.cancel_steam();
        cx.notify();
    }

    fn save_history(&self) {
        let history: Vec<Value> = self
            .history
            .iter()
            .map(|e| json!({ "query": e.query, "timestamp": e.timestamp, "context": e.context }))
            .collect();
        let _ = app::db().put(HISTORY_KEY, &history);
    }

    fn add_to_history(&mut self, query: &str, context: &str) {
        let query = query.trim();
        if query.is_empty() {
            return;
        }
        let lower = query.to_lowercase();
        self.history.retain(|e| e.query.to_lowercase() != lower);
        self.history.insert(
            0,
            HistoryEntry {
                query: query.to_string(),
                timestamp: app::now_ms(),
                context: context.to_string(),
            },
        );
        self.history.truncate(MAX_HISTORY_ENTRIES);
        self.save_history();
    }

    /// The results for the field's text, while the dropdown is open and
    /// focused. Only a `typed` text goes to Steam.
    fn refresh(&mut self, typed: bool, cx: &mut Context<Self>) {
        cx.notify();
        let query: String = self
            .field_text(cx)
            .trim()
            .chars()
            .take(MAX_QUERY_LENGTH)
            .collect();
        let enabled = self.open && self.focused;
        if !enabled || query.chars().count() < MIN_QUERY_LENGTH {
            self.cancel_steam();
            self.results = Results::default();
            self.results_query.clear();
            return;
        }
        installers::ensure();
        let key = steam_key(&query);
        let known = self.steam_cache.get(&key);
        self.results = Results {
            library: library_suggestions(&query, LIBRARY_LIMIT),
            installers: installers::search(&query, INSTALLERS_LIMIT),
            // the last text's stay until this one's are read
            sources: std::mem::take(&mut self.results.sources),
            steam: known
                .map(|found| steam_results(found, in_library))
                .unwrap_or_default(),
        };
        let known = known.is_some();
        self.results_query = query.clone();
        self.search_sources(query.clone(), cx);
        if self.steam_pending.as_ref() == Some(&key) {
            return;
        }
        self.cancel_steam();
        if typed && !known {
            self.search_steam(query, key, cx);
        }
    }

    /// Forgets the Steam search on its way: its answer is dropped.
    fn cancel_steam(&mut self) {
        self.generation += 1;
        self.debounce = None;
        self.steam_pending = None;
    }

    fn search_sources(&self, query: String, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "sources-search",
            move || (from_sources(&query, SOURCES_LIMIT), query),
            move |(mut found, query), cx| {
                let _ = weak.update(cx, |s, cx| {
                    found.retain(|game| !in_library(game));
                    if s.results_query == query && s.results.sources != found {
                        s.results.sources = found;
                        cx.notify();
                    }
                });
            },
        );
    }

    /// Asks Steam once typing stops.
    fn search_steam(&mut self, query: String, key: String, cx: &mut Context<Self>) {
        self.steam_pending = Some(key.clone());
        let generation = self.generation;
        self.debounce = Some(cx.spawn(async move |s, cx| {
            cx.background_executor().timer(STEAM_DEBOUNCE).await;
            let _ = s.update(cx, |_, cx| {
                let weak = cx.entity().downgrade();
                let language = hydra_store::steam::steam_language(&app::shop_language());
                ui_thread::spawn(
                    "steam-search",
                    move || fetch_steam(&query, language),
                    move |answer, cx| {
                        let _ = weak.update(cx, |s, cx| s.on_steam(answer, key, generation, cx));
                    },
                );
            });
        }));
    }

    fn on_steam(
        &mut self,
        answer: Result<Vec<Suggestion>, String>,
        key: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let current = self.generation == generation;
        match answer {
            Ok(found) => {
                if current {
                    self.results.steam = steam_results(&found, in_library);
                }
                self.steam_cache.insert(key, found);
            }
            // offline, say: the local results stay
            Err(error) => log::warn!("[Search] Steam's store didn't answer: {error}"),
        }
        if current {
            self.steam_pending = None;
            cx.notify();
        }
    }

    /// A picture `width` px wide, loaded once.
    fn icon(&mut self, url: &str, width: f32, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.icons.get(url) {
            return image.clone();
        }
        self.icons.insert(url.to_string(), None);
        let key = url.to_string();
        let device = (width * app::scale()).ceil() as u32;
        let weak = cx.entity().downgrade();
        app::loader().run(move |http| {
            let source: media::Source = key.clone().into();
            let Some(decoded) = media::fetch(http, &source).and_then(|b| media::open_bytes(&b))
            else {
                return;
            };
            let pixels = media::to_pixels(decoded, Op::MaxWidth(device));
            let image = Arc::new(RenderImage::new(vec![::image::Frame::new(
                pixels.into_bgra(),
            )]));
            ui_thread::invoke(move |cx| {
                let _ = weak.update(cx, |s, cx| {
                    s.icons.insert(key, Some(image));
                    cx.notify();
                });
            });
        });
        None
    }

    fn visible(&self) -> bool {
        self.open
            && self.focused
            && (!self.rows().is_empty()
                || self.steam_pending.is_some()
                || !self.results_query.is_empty())
    }

    fn history_row(&self, i: usize, q: String, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let on_click = click(Row::History(q.clone()));
        let remove = q.clone();
        let id: SharedString = format!("search-history-{i}").into();
        let remove_group: SharedString = format!("search-history-remove-{i}").into();
        row(id.clone(), active)
            .relative()
            .on_click(on_click)
            .child(
                svg()
                    .path(icon("clock-16"))
                    .size(px(16.))
                    .flex_none()
                    .text_color(hex(theme::MUTED)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(theme::BODY_SIZE))
                    .text_color(hex(0xdadbe1))
                    .child(q),
            )
            // __item-remove: over the row's end, 8px in; fades in
            // with the row's hover (0.15s), the error tint on its own
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(8.))
                    .flex()
                    .items_center()
                    .child(crate::components::title_tip::title(
                        div()
                            .id(remove_group.clone())
                            .group(remove_group.clone())
                            .size(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .opacity(0.0)
                            .transitions(|t| t.opacity(gpui::millis(150).with_easing(theme::ease)))
                            .group_hover(id.clone(), |s| s.opacity(1.0))
                            .hover(|s| s.bg(theme::rgba8(225, 29, 72, 0.18)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.history.retain(|e| e.query != remove);
                                s.save_history();
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path(icon("x-small"))
                                    .size(px(12.))
                                    .text_color(hex(theme::MUTED))
                                    .group_hover(remove_group, |s| s.text_color(hex(theme::ERROR))),
                            ),
                        crate::app::tr("header.remove_from_history"),
                    )),
            )
            .into_any_element()
    }

    /// A game's row, its picture `width` px wide.
    fn game_row(
        &mut self,
        id: SharedString,
        item: &Suggestion,
        width: f32,
        placeholder: &'static str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picture = item
            .icon_url
            .as_deref()
            .and_then(|url| self.icon(url, width, cx));
        row(id, active)
            .on_click(click(Row::Game(item.clone())))
            .child(if item.icon_url.is_some() {
                div()
                    .w(px(width))
                    .h(px(PICTURE_HEIGHT))
                    .flex_none()
                    .rounded(px(4.))
                    .overflow_hidden()
                    .children(picture.map(|p| crate::components::cover::cover_rounded(p, 4.0)))
                    .into_any_element()
            } else {
                div()
                    .w(px(width))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(row_glyph(placeholder))
                    .into_any_element()
            })
            .child(highlighted(&item.title, &self.results_query))
            .into_any_element()
    }

    /// One of the user's own games: its cover, its hours and Play.
    fn library_row(
        &mut self,
        i: usize,
        item: &Suggestion,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const COVER: (f32, f32) = (32., 48.);
        let picture = item
            .icon_url
            .as_deref()
            .and_then(|url| self.icon(url, COVER.0, cx));
        let group = owned(item);
        let startable = group.clone().filter(|g| can_start(g, cx));
        let hours = group
            .as_ref()
            .map(|g| g.game.displayed_play_time())
            .filter(|ms| *ms >= 60_000.0)
            .map_or_else(
                || tr("library.no_hours"),
                |ms| crate::data::format_play_time(&app::i18n(), ms, false).into(),
            );
        row(format!("search-library-{i}").into(), active)
            .h(px(64.))
            .on_click(click(Row::Game(item.clone())))
            .child(
                div()
                    .w(px(COVER.0))
                    .h(px(COVER.1))
                    .flex_none()
                    .rounded(px(4.))
                    .bg(white(0.06))
                    .overflow_hidden()
                    .children(picture.map(|p| crate::components::cover::cover_rounded(p, 4.0))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(highlighted(&item.title, &self.results_query))
                    .child(crate::card::one_line(
                        hours,
                        theme::SMALL_SIZE,
                        18.0,
                        hex(theme::SUBTLE),
                    )),
            )
            .children(startable.map(|group| {
                let accent = crate::palette::accent();
                div()
                    .id(SharedString::from(format!("search-play-{i}")))
                    .h(px(30.))
                    .px(px(14.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(4.))
                    .bg(if active { accent } else { white(0.1) })
                    .hover(move |s| s.bg(crate::palette::accent_hover()))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        // not the row's own click under it
                        cx.stop_propagation();
                        play(&group, window, cx);
                    })
                    .child(
                        div()
                            .text_size(px(theme::BUTTON_SIZE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if active {
                                crate::palette::on_accent()
                            } else {
                                hex(theme::MUTED)
                            })
                            .child(tr("library.play")),
                    )
            }))
            .into_any_element()
    }

    fn installer_row(&self, i: usize, installer: &Installer, active: bool) -> AnyElement {
        let file = installer
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        row(format!("search-installer-{i}").into(), active)
            .on_click(click(Row::Installer(installer.clone())))
            .child(row_glyph("download-16"))
            .child(highlighted(&installer.title, &self.results_query))
            .child(
                div()
                    .max_w(px(180.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(hex(theme::SUBTLE))
                    .child(file),
            )
            .into_any_element()
    }
}

/// __item: 35px, 12px in, the window background on hover or when active.
fn row(id: SharedString, active: bool) -> gpui::Stateful<gpui::Div> {
    use crate::custom_theme::{apply, slot};
    // button.search-dropdown__item {--active}
    let item = if active {
        slot::SEARCH_DROPDOWN_ITEM_ACTIVE
    } else {
        slot::SEARCH_DROPDOWN_ITEM
    };
    div()
        .id(id.clone())
        .group(id)
        .relative()
        .h(px(35.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(if active {
            crate::palette::selected()
        } else {
            white(0.0)
        })
        .map(|d| {
            apply::boxed(
                apply::text(apply::surface(d, item, 0.), item),
                item,
                apply::BoxProps::INNER_HEIGHT,
            )
        })
        .transitions(move |t| apply::eased(t.bg(millis(100).with_easing(ease)), item))
        .hover(move |s| apply::hover(s.bg(hex(theme::BACKGROUND)), item))
        .cursor_pointer()
}

fn section_header(title: SharedString) -> gpui::Div {
    div()
        .px(px(12.))
        .pt(px(8.))
        .pb(px(8.))
        .flex()
        .items_center()
        .child(
            div()
                .flex_1()
                .text_size(px(theme::SMALL_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hex(theme::MUTED))
                // span.search-dropdown__section-title
                .map(|d| {
                    crate::custom_theme::apply::text(
                        d,
                        crate::custom_theme::slot::SEARCH_DROPDOWN_TITLE,
                    )
                })
                .child(title.to_uppercase()),
        )
}

/// A group's header, under a line when another group is above.
fn group_header(children: &mut Vec<AnyElement>, title: SharedString) {
    if !children.is_empty() {
        let line = div().my(px(4.)).h(px(1.)).bg(theme::border());
        children.push(line.into_any_element());
    }
    children.push(section_header(title).into_any_element());
}

/// A row's click. Not a listener: `activate` updates the Search the listener
/// would hold (a double lease).
fn click(row: Row) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| activate(&row, window, cx)
}

fn row_glyph(glyph: &'static str) -> gpui::Svg {
    svg()
        .path(icon(glyph))
        .size(px(16.))
        .flex_none()
        .text_color(hex(theme::MUTED))
}

/// A row's title, the query's whole words highlighted.
fn highlighted(title: &str, query: &str) -> gpui::Div {
    let mut at = 0;
    let mut marks = Vec::new();
    for (text, mark) in highlight(title, query) {
        let end = at + text.len();
        if mark {
            marks.push((
                at..end,
                gpui::HighlightStyle {
                    color: Some(theme::hsla(crate::palette::accent())),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
        at = end;
    }
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(theme::BODY_SIZE))
        .text_color(hex(0xdadbe1))
        .child(gpui::StyledText::new(title.to_string()).with_highlights(marks))
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(anchor) = self.anchor.filter(|_| self.visible()) else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        // wide enough for names, whatever the box's own width
        let width = f32::from(anchor.size.width).max(420.0).min(vw - 20.0);
        let x = (f32::from(anchor.origin.x) + f32::from(anchor.size.width) - width).max(10.0);
        let y = (f32::from(anchor.origin.y) + f32::from(anchor.size.height) + 4.0)
            .min(vh - 60.0)
            .max(10.0);
        let active = usize::try_from(self.active_index).ok();
        // direct children of the scrolling box, so it can reveal a row
        let mut children: Vec<AnyElement> = Vec::new();
        // each row's place among them
        let mut places: Vec<usize> = Vec::new();
        if self.results_query.is_empty() {
            let history = self.visible_history();
            if !history.is_empty() {
                children.push(
                    section_header(tr("header.recent_searches"))
                        .child(
                            div()
                                .id("search-clear-history")
                                .text_size(px(theme::TINY_SIZE))
                                .font_weight(FontWeight::BOLD)
                                .text_color(hex(theme::BODY))
                                .hover(|s| s.text_color(hex(theme::MUTED)))
                                .cursor_pointer()
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.history.clear();
                                    let _ = app::db().delete(HISTORY_KEY);
                                    cx.notify();
                                }))
                                .child(tr("header.clear_history").to_uppercase()),
                        )
                        .into_any_element(),
                );
            }
            for (i, query) in history.into_iter().enumerate() {
                let active = active == Some(places.len());
                places.push(children.len());
                children.push(self.history_row(i, query, active, cx));
            }
        } else {
            let library = self.results.library.clone();
            let installers = self.results.installers.clone();
            let sources = self.results.sources.clone();
            let steam = self.results.steam.clone();
            if !library.is_empty() {
                group_header(&mut children, tr("search.in_library"));
            }
            for (i, item) in library.iter().enumerate() {
                // without a pick, Enter takes the first
                let active = active.unwrap_or(0) == places.len();
                places.push(children.len());
                children.push(self.library_row(i, item, active, cx));
            }
            if !installers.is_empty() {
                group_header(&mut children, tr("search.your_installers"));
            }
            for (i, installer) in installers.iter().enumerate() {
                let active = active == Some(places.len());
                places.push(children.len());
                children.push(self.installer_row(i, installer, active));
            }
            if !sources.is_empty() {
                group_header(&mut children, tr("sources.in_sources"));
            }
            for (i, item) in sources.iter().enumerate() {
                let active = active == Some(places.len());
                places.push(children.len());
                let id = format!("search-source-{i}").into();
                children.push(self.game_row(id, item, ICON_WIDTH, "link", active, cx));
            }
            if !steam.is_empty() {
                group_header(&mut children, tr("search.steam_store"));
            }
            for (i, item) in steam.iter().enumerate() {
                let active = active == Some(places.len());
                places.push(children.len());
                let id = format!("search-steam-{i}").into();
                children.push(self.game_row(id, item, CAPSULE_WIDTH, "steam-logo", active, cx));
            }
            // nothing local, and Steam hasn't answered yet or has nothing
            if children.is_empty() {
                let text = if self.steam_pending.is_some() {
                    tr("header.loading")
                } else {
                    tr("search.nothing_found")
                };
                children.push(
                    div()
                        .h(px(51.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(theme::BODY_SIZE))
                        .text_color(hex(theme::MUTED))
                        .child(text)
                        .into_any_element(),
                );
            }
        }
        if std::mem::take(&mut self.reveal_active)
            && let Some(index) = active
            && let Some(place) = places.get(index)
        {
            // the first row brings its header
            self.scroll
                .scroll_to_item(if index == 0 { 0 } else { *place });
        }
        div()
            .id("search-dropdown")
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .max_h(px((vh - y - 10.0).clamp(0.0, MAX_HEIGHT)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .py(px(4.))
            .rounded(px(8.))
            .bg(hex(theme::DARK_BACKGROUND))
            .border_1()
            .border_color(theme::border())
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(4.), theme::black(0.3)).blur_radius(px(12.)),
            ])
            // div.search-dropdown
            .map(|d| {
                crate::custom_theme::apply::surface(
                    d,
                    crate::custom_theme::slot::SEARCH_DROPDOWN,
                    8.,
                )
            })
            // a press here keeps the field's focus (the 200ms blur waits for the click)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(children)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(title: &str, id: &str) -> Suggestion {
        Suggestion {
            title: title.into(),
            object_id: id.into(),
            shop: "steam".into(),
            icon_url: None,
            price: None,
        }
    }

    #[test]
    fn a_price_says_its_discount() {
        let price = Price::new("SAR", 11450, 5725).unwrap();
        assert_eq!(price.now.unwrap(), "SAR 57.25");
        assert_eq!(price.before, Some(("SAR 114.50".into(), 50)));
        assert_eq!(
            Price::new("USD", 5999, 5999).unwrap().now.unwrap(),
            "$59.99"
        );
        assert_eq!(Price::new("USD", 5999, 5999).unwrap().before, None);
        assert_eq!(
            Price::new("JPY", 120000, 120000).unwrap().now.unwrap(),
            "JPY 1200"
        );
        assert_eq!(Price::new("USD", 0, 0).unwrap().now, None);
        assert!(Price::new("", 1, 1).is_none());
    }

    #[test]
    fn leaves_out_the_extras_of_a_game() {
        assert!(is_extra("Rust - Voice Props Pack"));
        assert!(is_extra("Game: Season Pass"));
        assert!(!is_extra("Rust"));
        assert!(!is_extra("Half-Life"));
        assert!(!is_extra("The Jackbox Party Pack"));
        assert!(!is_extra("Hades' Star"));
    }

    #[test]
    fn reads_the_games_of_steams_answer() {
        let answer = json!({ "total": 6, "items": [
            { "type": "app", "name": "Hades", "id": 1145360, "tiny_image": "https://cdn/h.jpg" },
            { "type": "app", "name": "Hades Original Soundtrack", "id": 1 },
            { "type": "bundle", "name": "Hades Bundle", "id": 2 },
            { "type": "app", "name": "No id" },
            { "type": "app", "name": " ", "id": 3 },
            { "type": "app", "name": "Hades II", "id": 1145350, "tiny_image": "C:/h.jpg" },
        ] });
        let hades = Suggestion {
            icon_url: Some("https://cdn/h.jpg".into()),
            ..game("Hades", "1145360")
        };
        assert_eq!(parse_steam(&answer), [hades, game("Hades II", "1145350")]);
        assert!(parse_steam(&json!({})).is_empty());
        assert!(parse_steam(&json!({ "items": null })).is_empty());
    }

    #[test]
    fn steam_results_skip_the_library() {
        let found: Vec<Suggestion> = (0..8).map(|i| game("Game", &i.to_string())).collect();
        let shown = steam_results(&found, |game| game.object_id == "1");
        let ids: Vec<&str> = shown.iter().map(|game| game.object_id.as_str()).collect();
        assert_eq!(ids, ["0", "2", "3", "4", "5"]);
    }

    #[test]
    fn rows_go_library_installers_sources_steam() {
        let installer = Installer {
            title: "hades".into(),
            path: "setup_hades.exe".into(),
        };
        let results = Results {
            library: vec![game("Hades", "1")],
            installers: vec![installer.clone()],
            sources: vec![game("Hades v1", "3")],
            steam: vec![game("Hades II", "2")],
        };
        let expected = [
            Row::Game(game("Hades", "1")),
            Row::Installer(installer),
            Row::Game(game("Hades v1", "3")),
            Row::Game(game("Hades II", "2")),
        ];
        assert_eq!(results.rows(), expected);
    }

    #[test]
    fn the_typed_text_is_encoded() {
        let url = steam_url("a&cc=fr #b", "english").unwrap();
        // the country is this PC's
        let query = url.query().unwrap();
        assert!(query.starts_with("term=a%26cc%3Dfr+%23b&l=english&cc="));
        assert_eq!(
            url.query_pairs().filter(|(name, _)| name == "cc").count(),
            1
        );
        assert_eq!(url.fragment(), None);
    }

    #[test]
    fn letters_that_change_length_do_not_cut_a_letter() {
        for query in ["étoile", "e", "ß"] {
            let parts = highlight("İ Étoile ẞ", query);
            let text: String = parts.into_iter().map(|(text, _)| text).collect();
            assert_eq!(text, "İ Étoile ẞ");
        }
    }

    #[test]
    fn names_that_start_with_the_text_come_first() {
        let mut names = ["Balatro", "Euro Truck", "The Rock", "Rocket League", "Ro"];
        names.sort_by_key(|name| rank(name, "ro"));
        assert_eq!(
            names,
            ["Ro", "Rocket League", "The Rock", "Balatro", "Euro Truck"]
        );
    }
}
