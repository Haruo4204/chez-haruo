//! The library page: the toolbar row and the virtualized cover grid.
//!
//! The grid is laid out by hand (columns from width breakpoints, the
//! estimated row pitch, the 9px scrollbar gutter).
//! Only rows on screen plus one row of overscan get elements; covers are
//! decoded for three rows of overscan and evicted (CPU and GPU) beyond that.
//!
//! The Custom sort orders the cards by hand: `custom_order` (the local
//! order, a collection's positions), `drag` (drag to reorder) and
//! `order_saves` (collection orders still being saved).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{
    Bounds, Context, CursorStyle, InteractiveElement, IntoElement, MotionDurationExt, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render, RenderImage,
    ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, Transformation, Window,
    canvas, div, millis, prelude::*, px, radians, svg,
};
use hydra_core::library::{Presentation, SortBy};
use hydra_media::images::Loader;

use crate::Args;
use crate::assets::icon;
use crate::card::{CardArt, CardCtx, card};
use crate::components::button::{ButtonTheme, button};
use crate::components::menu_surface::{self, Lead, Row, Trail};
use crate::data::{self, ArtMode, CardInfo, PageFilters, Shared, ViewMode};
use crate::frames;
use crate::gradients::{GradientCache, paint_vertical};
use crate::images::{self, ImageCache, Recipe};
use crate::scroll::SmoothScroll;
use crate::shell;
use crate::theme::{self, Tween, black, ease, hex, white};

mod custom_order;
mod drag;
pub(crate) mod lead;
mod menu_keys;
mod order_saves;

const GAP: f32 = 16.0;
/// Rows of elements beyond the viewport (each side).
const ELEMENT_OVERSCAN: i64 = 1;
/// Rows of decoded covers beyond the viewport (each side).
const IMAGE_OVERSCAN: i64 = 3;
/// Decoded covers kept after they scroll out of the overscan, on software
/// rendering only (48 MB: about 180 covers at 100% scale).
const RETAINED_COVER_BYTES: usize = 48 << 20;

/// Where the measured sizes are kept.
const SIZES_KEY: &str = "library-game-sizes";
/// Where the installed games' launchers are kept.
const STORES_KEY: &str = "library-game-stores";

/// How long a toolbar change waits before the cards follow: past the
/// menu's check (140ms) and the Show installed only switch (150ms).
const CARDS_AFTER_MS: u64 = 170;

/// The preferences `data::card_info` reads (with the language): a change
/// drops the cached card infos.
const BADGE_PREFS: [&str; 5] = [
    "hideLibraryGameBadges",
    "hideSteamLibraryBadges",
    "hideEpicLibraryBadges",
    "hideLibraryReadySizeBadges",
    "hideLibraryAchievementProgress",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Display,
    Filters,
}

struct Hover {
    scale: Tween,
    sheen: Tween,
}

#[derive(Clone, Copy, Debug)]
struct Grid {
    columns: usize,
    card_w: f32,
    card_h: f32,
    row_step: f32,
    /// Where the covers start in the scrolled content.
    lead: f32,
    /// The main page's parts, in place of the covers.
    home: Option<lead::Home>,
    rows: usize,
    total: f32,
    viewport: f32,
    max_scroll: f32,
    overflows: bool,
    scroll_x: f32,
    scroll_y: f32,
    scroll_w: f32,
    scroll_h: f32,
    /// The page width less the container's 9px gutter and the 4px margin
    /// (the toolbar and the empty state); the scroll itself is wider.
    inner_w: f32,
}

/// The columns for a width, at the breakpoints 3000, 2600, 2000, 1300 and
/// 900.
fn columns_for(view: ViewMode, width: f32) -> usize {
    match view {
        ViewMode::Large => {
            if width >= 900.0 {
                2
            } else {
                1
            }
        }
        ViewMode::Grid => match width {
            w if w >= 3000.0 => 12,
            w if w >= 2600.0 => 8,
            w if w >= 2000.0 => 6,
            w if w >= 1300.0 => 5,
            w if w >= 900.0 => 4,
            _ => 2,
        },
        ViewMode::Compact => match width {
            w if w >= 3000.0 => 14,
            w if w >= 2600.0 => 12,
            w if w >= 2000.0 => 9,
            w if w >= 1700.0 => 8,
            w if w >= 1300.0 => 7,
            w if w >= 900.0 => 5,
            _ => 3,
        },
    }
}

/// The cell for a content `width` (the container less the scrollbar gutter
/// and the padding): (card width, card height); the cells are laid out by
/// hand, so the row pitch is the height plus GAP.
fn cell_for(view: ViewMode, width: f32, columns: usize) -> (f32, f32) {
    // the width less GAP (the grid's right margin)
    let w = (width - GAP - GAP * (columns as f32 - 1.0)) / columns as f32;
    let h = if view == ViewMode::Large {
        LARGE_CARD_HEIGHT
    } else {
        (w * 1.5).round()
    };
    (w, h)
}

/// Under a cover: the title, and the line with the hours and the size.
const CAPTION_HEIGHT: f32 = 48.0;
/// .library-game-card-large: height 300px.
const LARGE_CARD_HEIGHT: f32 = 300.0;
const SWITCH_ROW_PADDING_Y: f32 = 6.0;
const SWITCH_LABEL_LINE_HEIGHT: f32 = 16.0;

pub struct LibraryPage {
    shared: Rc<Shared>,
    args: Rc<Args>,
    groups: Vec<Rc<Presentation>>,
    loading: bool,
    cards_dirty: bool,
    /// The hidden games (Collection::Hidden), for the "Hidden games" choice.
    hidden: Vec<Rc<Presentation>>,
    hidden_loading: bool,
    hidden_failed: bool,
    /// The library load the hidden games are being read after.
    hidden_after: u64,
    filters: PageFilters,
    /// Every card (library or hidden) in the sort, before the filters: what a
    /// drag reorders.
    ordered: Vec<Rc<Presentation>>,
    shown: Vec<Rc<Presentation>>,
    /// Each shown card's `shop:objectId`, and each key's place.
    shown_keys: Vec<String>,
    shown_index: HashMap<String, usize>,
    /// The local custom order and the account it was read for (`None`:
    /// not read yet).
    custom_order: Vec<String>,
    order_account: Option<Option<String>>,
    /// The chosen collection's games and their order (Custom sort).
    collection_games: Vec<hydra_core::library::LibraryGame>,
    collection_order: Option<Vec<String>>,
    /// There is a custom order to reset (the display menu's reset).
    can_reset_order: bool,
    press: Option<drag::Press>,
    drag: Option<drag::Drag>,
    reorder: drag::Reorder,
    /// Taken while a drag runs (its Escape).
    drag_focus: gpui::FocusHandle,
    infos: Vec<CardInfo>,
    /// Each game's card info by its record id and identity, kept across filter changes (`card_info`
    /// formats the play time and reads every badge preference): cleared
    /// when the library reloads or a badge preference or the language
    /// changes (`info_inputs`).
    info_cache: HashMap<SharedString, CardInfo>,
    info_inputs: String,
    /// A toolbar change (a menu item, a category tab) waiting for the cards:
    /// it shows at once and the cards follow once its feedback has played
    /// (`filters_changed`, `flush_filters`). `Some(reset_scroll)`, and when.
    filters_pending: Option<bool>,
    filters_due: Option<Instant>,
    /// A view mode picked in the sort menu, waiting with the cards: the
    /// grid's layout reads `filters.view`, so it changes only when they do.
    view_pending: Option<ViewMode>,

    covers: ImageCache,
    thumbs: HashMap<String, Arc<RenderImage>>,
    thumb_order: VecDeque<String>,
    variant_failed: HashSet<String>,
    grads: Rc<RefCell<GradientCache>>,

    scroll: SmoothScroll,
    scroll_shadow: Tween,

    hovers: HashMap<SharedString, Hover>,
    hovered: Option<usize>,
    /// The autoplayAnimatedArtwork preference: animated covers play without a
    /// hover.
    autoplay_animated: bool,
    mouse: Option<Point<Pixels>>,
    /// The last wheel event (software rendering: hover waits for a pause).
    wheel_at: Option<Instant>,
    /// Redraws once the wheel has paused, so the hover catches up.
    hover_catch_up: Option<gpui::Task<()>>,
    page_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    sort_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    filters_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    menu: Option<Menu>,
    /// The menu fading out after a close.
    menu_closing: Option<Menu>,
    menu_motion: menu_surface::Motion,
    chevron: Tween,
    /// The toolbar menus' keyboard (`library/menu_keys.rs`).
    menu_nav: menu_keys::MenuNav,
    thumb_drag: Option<(f32, f32)>,

    last_grid: Option<Grid>,
    covers_logged: bool,
    auto: Option<AutoScroll>,
    /// A toolbar or menu transition wants another frame.
    needs_frame: bool,
    /// The games' sizes by key: the last ones measured, then today's.
    sizes: HashMap<String, u64>,
    /// The launchers that installed games, by the games' keys, kept the same way.
    stores: HashMap<String, String>,
    /// The games they were measured for.
    sized: Vec<String>,
    /// What stands above the covers.
    lead: lead::Lead,
    /// The address is the main page's.
    home: bool,
    _games: Vec<gpui::Subscription>,
    /// The loading skeleton's shimmer clock.
    skeleton_started: Instant,
    /// The cards' bars easing their widths.
    bars: crate::card::BarTweens,
}

struct AutoScroll {
    start: Option<Instant>,
    next: Instant,
    notches: usize,
    done: bool,
}

impl LibraryPage {
    pub fn new(
        shared: Rc<Shared>,
        loader: Loader,
        args: Rc<Args>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filters = PageFilters::stored(&shared.db);
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        cx.spawn(async move |this, cx| {
            while let Some(done) = rx.next().await {
                if this
                    .update(cx, |p: &mut LibraryPage, cx| {
                        if p.covers.finish(done) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let _scale = window.scale_factor();
        let sizes = data::local_storage(&shared.db, SIZES_KEY)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let stores = data::local_storage(&shared.db, STORES_KEY)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // the covers say what runs and what downloads
        let mut watched = Vec::new();
        if let Some(games) = crate::services::games::entity(cx) {
            watched.push(cx.observe(&games, |_, _, cx| cx.notify()));
        }
        if let Some(downloads) = crate::services::downloads::state(cx) {
            watched.push(cx.observe(&downloads, |_, _, cx| cx.notify()));
        }
        LibraryPage {
            shared,
            auto: args.auto_scroll.then(|| AutoScroll {
                start: None,
                next: Instant::now(),
                notches: 0,
                done: false,
            }),
            args,
            groups: Vec::new(),
            loading: true,
            cards_dirty: false,
            hidden: Vec::new(),
            hidden_loading: true,
            hidden_failed: false,
            hidden_after: 0,
            filters,
            ordered: Vec::new(),
            shown: Vec::new(),
            shown_keys: Vec::new(),
            shown_index: HashMap::new(),
            custom_order: Vec::new(),
            order_account: None,
            collection_games: Vec::new(),
            collection_order: None,
            can_reset_order: false,
            press: None,
            drag: None,
            reorder: Default::default(),
            drag_focus: cx.focus_handle(),
            infos: Vec::new(),
            info_cache: HashMap::new(),
            info_inputs: String::new(),
            filters_pending: None,
            filters_due: None,
            view_pending: None,
            covers: ImageCache::new(loader, tx),
            thumbs: HashMap::new(),
            thumb_order: VecDeque::new(),
            variant_failed: HashSet::new(),
            grads: Rc::new(RefCell::new(GradientCache::default())),
            scroll: SmoothScroll::default(),
            scroll_shadow: Tween::new(0.0, 200.0, ease),
            hovers: HashMap::new(),
            hovered: None,
            autoplay_animated: false,
            mouse: None,
            wheel_at: None,
            hover_catch_up: None,
            page_bounds: Rc::new(Cell::new(None)),
            sort_trigger: Rc::new(Cell::new(None)),
            filters_trigger: Rc::new(Cell::new(None)),
            menu: None,
            menu_closing: None,
            menu_motion: menu_surface::Motion::closed(),
            chevron: Tween::new(0.0, 150.0, ease),
            menu_nav: menu_keys::MenuNav::new(cx),
            thumb_drag: None,
            last_grid: None,
            covers_logged: false,
            needs_frame: false,
            sizes,
            stores,
            sized: Vec::new(),
            lead: Default::default(),
            home: true,
            _games: watched,
            skeleton_started: Instant::now(),
            bars: Default::default(),
        }
    }

    pub fn set_library(&mut self, groups: Vec<Presentation>, _len: usize, cx: &mut Context<Self>) {
        self.groups = groups.into_iter().map(Rc::new).collect();
        self.lead.read(&self.groups);
        self.loading = false;
        self.info_cache.clear();
        self.cards_dirty = true;
        // the hidden games reload with the library (visibility changes reload
        // it), read after this load
        self.hidden_after = crate::shell::library_load_shown();
        self.load_hidden(cx);
        self.measure(cx);
        cx.notify();
    }

    /// Measures the games' files, once for the same installed games.
    fn measure(&mut self, cx: &mut Context<Self>) {
        let mut installed: Vec<String> = self
            .groups
            .iter()
            .flat_map(|g| &g.members)
            .filter_map(|m| Some(format!("{}|{}", m.identity_key(), m.executable_path()?)))
            .collect();
        installed.sort();
        if installed == self.sized {
            return;
        }
        self.sized = installed.clone();
        let page = cx.entity().downgrade();
        let (of, there) = (installed.clone(), page.clone());
        crate::ui_thread::spawn(
            "library-stores",
            crate::pages::storage::installed_stores(),
            move |stores, cx| {
                let _ = there.update(cx, |page, cx| {
                    if page.sized != of || page.stores == stores {
                        return;
                    }
                    if let Ok(text) = serde_json::to_string(&stores) {
                        crate::app::storage_set(STORES_KEY, &text);
                    }
                    page.stores = stores;
                    page.cards_dirty = true;
                    cx.notify();
                });
            },
        );
        crate::ui_thread::spawn(
            "library-sizes",
            crate::pages::storage::installed_sizes(),
            move |sizes, cx| {
                let _ = page.update(cx, |page, cx| {
                    // the games changed meanwhile: a newer measure runs
                    if page.sized != installed || page.sizes == sizes {
                        return;
                    }
                    if let Ok(text) = serde_json::to_string(&sizes) {
                        crate::app::storage_set(SIZES_KEY, &text);
                    }
                    page.sizes = sizes;
                    page.info_cache.clear();
                    page.cards_dirty = true;
                    cx.notify();
                });
            },
        );
    }

    /// The hidden games (signed in only).
    fn load_hidden(&mut self, cx: &mut Context<Self>) {
        let after = self.hidden_after;
        if !crate::app::api().is_logged_in() {
            self.hidden.clear();
            self.hidden_loading = false;
            // the settled collection orders are read back
            order_saves::read_back(after);
            self.cards_dirty |= self.hidden_selected() || self.custom_sort();
            return;
        }
        self.hidden_loading = true;
        let db = crate::app::db();
        let weak = cx.entity().downgrade();
        crate::ui_thread::spawn(
            "library-hidden",
            move || {
                let auth = hydra_core::library_sync::auth_context(&db);
                hydra_core::library::load_library(
                    &db,
                    hydra_core::library::Collection::Hidden,
                    auth.as_ref(),
                )
                .map(|games| hydra_core::library::group_library_games(&games, &[]))
                .map_err(|e| e.to_string())
            },
            move |result, cx| {
                let _ = weak.update(cx, |this, cx| {
                    match result {
                        Ok(groups) => {
                            this.hidden = groups.into_iter().map(Rc::new).collect();
                            this.info_cache.clear();
                            this.hidden_failed = false;
                        }
                        Err(error) => {
                            log::error!(target: "renderer", "hidden library: {error}");
                            this.hidden_failed = true;
                        }
                    }
                    this.hidden_loading = false;
                    // the settled collection orders are read back
                    // (whether the hidden list loaded or not)
                    order_saves::read_back(after);
                    this.cards_dirty |= this.hidden_selected() || this.custom_sort();
                    cx.notify();
                });
            },
        );
    }

    fn hidden_selected(&self) -> bool {
        self.filters.collection.as_deref() == Some(data::HIDDEN_COLLECTION_ID)
    }

    /// The empty state's kind.
    fn empty_state(&self) -> &'static str {
        let signed_in = crate::app::api().is_logged_in();
        let hidden_selected = self.hidden_selected();
        let favorites_selected =
            self.filters.collection.as_deref() == Some(data::FAVORITES_COLLECTION_ID);
        let has_games = !self.groups.is_empty()
            || (signed_in && !self.hidden.is_empty())
            || (hidden_selected && signed_in);
        let no_filtered = self.shown.is_empty();
        // still loading, or empty while the account syncs
        let loading =
            self.loading || (crate::services::library_sync::is_syncing() && self.groups.is_empty());
        let hidden_pending = hidden_selected && (self.hidden_failed || self.hidden_loading);
        let favorites_empty = has_games && !loading && favorites_selected && no_filtered;
        let collection_empty = has_games
            && !loading
            && !favorites_empty
            && !hidden_pending
            && self.filters.collection.is_some()
            && !favorites_selected
            && no_filtered;
        let no_results = has_games
            && !loading
            && no_filtered
            && !favorites_empty
            && !collection_empty
            && !hidden_pending;
        if !has_games && !loading {
            "no-games"
        } else if favorites_empty {
            "favorites"
        } else if collection_empty {
            if hidden_selected {
                "hidden"
            } else {
                "collection"
            }
        } else if has_games && hidden_selected && self.hidden_loading {
            "hidden-loading"
        } else if has_games && hidden_selected && self.hidden_failed {
            "hidden-failed"
        } else if no_results {
            "no-results"
        } else {
            ""
        }
    }

    /// Leaving the page: its covers leave the CPU cache and the GPU atlas
    /// (they decode again from the disk cache on the way back).
    pub fn release_images(&mut self, window: &mut Window) {
        // the covers kept for scrolling back go too
        self.covers.set_retained(0);
        self.covers.set_wanted(HashSet::new());
        self.covers.drop_evicted(window);
        for (_, image) in self.thumbs.drain() {
            let _ = window.drop_image(image);
        }
        self.thumb_order.clear();
        self.hovered = None;
        self.mouse = None;
        // a drag still running is dropped with its preview
        if self.dragging() {
            self.drop_drag_state();
            self.apply_filters(false);
        }
    }

    /// The library's search (the title bar's text on this page).
    pub fn query(&self) -> String {
        self.filters.query.clone()
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.filters.query = query;
        self.apply_filters(false);
        cx.notify();
    }

    /// The filters changed from the toolbar (a menu item, a category tab):
    /// the menu's check, the switch or the tab shows it at once, and the
    /// cards follow `CARDS_AFTER_MS` later, once that feedback has played.
    /// Rebuilding the cards takes a long frame (the new cards' layout), which
    /// would swallow an animation it lands in. Quick changes push it back.
    /// `store`: save them now (a few small writes), so leaving the page
    /// before the cards follow keeps the choice.
    pub(super) fn filters_changed(&mut self, reset_scroll: bool, store: bool) {
        self.filters_pending = Some(self.filters_pending.unwrap_or(false) || reset_scroll);
        self.filters_due = Some(Instant::now() + Duration::from_millis(CARDS_AFTER_MS));
        if store {
            self.store_filters();
        }
    }

    /// The view mode the page shows or is about to (a pick waiting with the
    /// cards): the sort menu's chosen tile.
    pub(super) fn view_choice(&self) -> ViewMode {
        self.view_pending.unwrap_or(self.filters.view)
    }

    /// At the start of a frame: a toolbar change reaches the cards once due.
    fn flush_filters(&mut self, now: Instant) {
        let Some(due) = self.filters_due else {
            return;
        };
        if now < due {
            self.needs_frame = true;
            return;
        }
        self.filters_due = None;
        if let Some(view) = self.view_pending.take() {
            self.filters.view = view;
        }
        if let Some(reset_scroll) = self.filters_pending.take() {
            self.apply_filters(reset_scroll);
        }
    }

    /// The Custom sort's orders: the chosen collection's games and order
    /// (a save's pending order first), and whether there is one to reset.
    fn update_order_state(&mut self) {
        let Some(collection_id) = self.order_collection_id() else {
            self.collection_games.clear();
            self.collection_order = None;
            self.can_reset_order = !self.custom_order.is_empty();
            return;
        };
        let games = self
            .groups
            .iter()
            .chain(self.hidden.iter())
            .flat_map(|g| g.members.iter());
        self.collection_games = custom_order::collection_games(games, &collection_id);
        let pending = order_saves::pending_order(&collection_id);
        self.collection_order = Some(match &pending {
            Some(order) => custom_order::pending_collection_order(
                &self.collection_games,
                order,
                &self.custom_order,
            ),
            None => custom_order::build_collection_order(
                &self.collection_games,
                &collection_id,
                &self.custom_order,
            ),
        });
        self.can_reset_order = match &pending {
            Some(order) => !order.is_empty(),
            None => custom_order::has_collection_order(&self.collection_games, &collection_id),
        };
    }

    fn apply_filters(&mut self, reset_scroll: bool) {
        self.cards_dirty = false;
        let started = Instant::now();
        // the hidden games stand in for the library when chosen
        let base: &[Rc<Presentation>] = if self.hidden_selected() {
            if crate::app::api().is_logged_in() {
                &self.hidden
            } else {
                &[]
            }
        } else {
            &self.groups
        };
        let base = base.to_vec();
        // the custom order (the drag's while one runs), or the chosen sort
        self.ordered = if self.custom_sort() {
            self.update_order_state();
            match self.preview_order() {
                Some(order) => custom_order::sort_groups(base, order),
                None => custom_order::sort_groups(base, &self.saved_order()),
            }
        } else {
            let mut base = base;
            base.sort_by(|a, b| {
                hydra_core::library::compare_presentations(a, b, self.filters.sort_by)
            });
            base
        };
        self.shown = data::filter_ordered(&self.ordered, &self.filters, &self.stores);
        self.shown_keys = self
            .shown
            .iter()
            .map(|g| custom_order::game_key(&g.game))
            .collect();
        self.shown_index = self
            .shown_keys
            .iter()
            .enumerate()
            .map(|(i, k)| (k.clone(), i))
            .collect();
        let live_prefs = serde_json::Value::Object(crate::services::prefs::get());
        self.autoplay_animated = live_prefs.get("autoplayAnimatedArtwork") == Some(&true.into());
        let i18n = crate::app::i18n();
        // the cached infos hold while what they read stays the same
        let inputs: String = std::iter::once(i18n.language().to_string())
            .chain(BADGE_PREFS.iter().map(|key| {
                if data::pref(&live_prefs, key) {
                    "1".to_string()
                } else {
                    "0".to_string()
                }
            }))
            .collect::<Vec<_>>()
            .join("|");
        if inputs != self.info_inputs {
            self.info_cache.clear();
            self.info_inputs = inputs;
        }
        let sizes = &self.sizes;
        let cache = &mut self.info_cache;
        self.infos = self
            .shown
            .iter()
            .map(|g| {
                cache
                    .entry(SharedString::from(format!(
                        "{}|{}",
                        g.game.id(),
                        g.game.identity_key()
                    )))
                    .or_insert_with(|| {
                        let size = g
                            .members
                            .iter()
                            .find_map(|m| sizes.get(&m.identity_key()).copied());
                        data::card_info(g, size, &live_prefs, &i18n)
                    })
                    .clone()
            })
            .collect();
        // (a drag's live reorder applies them on every move)
        if !self.dragging() {
            eprintln!(
                "library: {} cards (sort {}, query {:?}) in {:.1} ms",
                self.shown.len(),
                self.filters.sort_by.as_str(),
                self.filters.query,
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
        self.hovered = None;
        if reset_scroll {
            self.scroll.set(0.0);
        }
    }

    fn grid(&self, window: &Window) -> Grid {
        let page = self.page_bounds.get().map(|b| b.size).unwrap_or_else(|| {
            let v = window.viewport_size();
            gpui::size(v.width, v.height - px(shell::TITLE_BAR_HEIGHT))
        });
        let (pw, ph) = (f32::from(page.width), f32::from(page.height));
        let section = pw - 9.0;
        let scroll_x = 20.0;
        let scroll_y = 0.0;
        // the empty state and the games scroll keep the
        // container's 9px gutter (`.container__content`'s scrollbar-gutter:
        // stable): the scroll is the section's content width (`width: 100%`)
        // moved 4px left by its -4px margin. Its scrollbar is drawn in the
        // page's 9px gutter, against the window's edge.
        let inner_w = section - 24.0;
        let scroll_w = inner_w;
        let scroll_h = ph;
        let viewport = scroll_h;
        let count = self.shown.len();
        let view = self.filters.view;
        // scrollbar-gutter: stable: the scrollbar's 9px stay reserved, so the
        // cards keep their size when a scrollbar comes or goes
        let content_w = scroll_w - 8.0 - 9.0;
        let columns = columns_for(view, content_w);
        let (card_w, card_h) = cell_for(view, content_w, columns);
        // the large card has its title and hours on it
        let caption = if view == ViewMode::Large {
            0.0
        } else {
            CAPTION_HEIGHT
        };
        let row_step = card_h + caption + GAP;
        let home = self.home_places(content_w - GAP, viewport);
        let lead = home.map_or(lead::ALL_TOP, |home| home.end);
        let rows = if home.is_some() {
            0
        } else {
            count.div_ceil(columns)
        };
        let total = lead + rows as f32 * row_step + 8.0;
        let overflows = total > viewport;
        Grid {
            columns,
            card_w,
            card_h,
            row_step,
            lead,
            home,
            rows,
            total,
            viewport,
            max_scroll: (total - viewport).max(0.0),
            overflows,
            scroll_x,
            scroll_y,
            scroll_w,
            scroll_h,
            inner_w,
        }
    }

    /// The card under the pointer (window coordinates), from the grid math.
    fn card_at(&self, grid: &Grid, offset: f32, mouse: Point<Pixels>) -> Option<usize> {
        let origin = self.page_bounds.get()?.origin;
        let lx = f32::from(mouse.x - origin.x) - grid.scroll_x - 4.0;
        let ly = f32::from(mouse.y - origin.y) - grid.scroll_y;
        if lx < 0.0 || ly < 0.0 || ly > grid.scroll_h || lx > grid.scroll_w {
            return None;
        }
        let ly = ly - 4.0 + offset - grid.lead;
        let col = (lx / (grid.card_w + GAP)).floor();
        let row = (ly / grid.row_step).floor();
        if col < 0.0 || row < 0.0 || col as usize >= grid.columns || row as usize >= grid.rows {
            return None;
        }
        if lx - col * (grid.card_w + GAP) > grid.card_w
            || ly - row * grid.row_step > grid.row_step - GAP
        {
            return None;
        }
        let index = row as usize * grid.columns + col as usize;
        (index < self.shown.len()).then_some(index)
    }

    fn set_hovered(&mut self, index: Option<usize>, now: Instant) {
        if index == self.hovered {
            return;
        }
        // the hovered card's game page: details and hero art ahead of the click
        for (i, on) in [(self.hovered, false), (index, true)] {
            if let Some(group) = i.and_then(|i| self.shown.get(i)) {
                crate::game::prefetch::hovered(
                    &group.catalogue_shop,
                    &group.catalogue_object_id,
                    on,
                );
            }
        }
        if let Some(old) = self.hovered.and_then(|i| self.infos.get(i)) {
            if let Some(h) = self.hovers.get_mut(&old.id) {
                h.scale.set(1.0, now);
                h.sheen.set(0.0, now);
            }
        }
        if let Some(new) = index.and_then(|i| self.infos.get(i)) {
            let h = self.hovers.entry(new.id.clone()).or_insert_with(|| Hover {
                scale: Tween::new(1.0, 200.0, ease),
                sheen: Tween::new(0.0, 300.0, ease),
            });
            h.scale.set(1.02, now);
            h.sheen.set(1.0, now);
        }
        self.hovered = index;
    }

    fn on_wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.wheel_at = Some(now);
        // a scroll closes the open menu (the focus goes back to the trigger)
        self.close_menu(true, window, cx);
        let grid = self.grid(window);
        self.scroll.wheel(event, grid.max_scroll, now);
        cx.notify();
        cx.stop_propagation();
    }

    /// Decode the art of the rows on screen (plus overscan) and evict the rest.
    fn load_visible(&mut self, grid: &Grid, offset: f32, scale: f32) -> (usize, usize) {
        let first_row = ((offset - 4.0 - grid.lead) / grid.row_step).floor() as i64;
        let visible_rows = (grid.viewport / grid.row_step).ceil() as i64 + 1;
        let lo = (first_row - IMAGE_OVERSCAN).max(0) as usize;
        let hi = ((first_row + visible_rows + IMAGE_OVERSCAN).max(0) as usize).min(grid.rows);
        let large = self.filters.view == ViewMode::Large;
        // room for the hover scale (1.02 grid, 1.01 large)
        let grow = if large { 1.01 } else { 1.02 };
        let (w_px, h_px) = (
            (grid.card_w * scale * grow).ceil() as u32,
            (grid.card_h * scale * grow).ceil() as u32,
        );
        let logo_px = (data::LOGO_DISPLAY_WIDTH * scale).ceil() as u32;
        let logo_h = (120.0 * scale).ceil() as u32;
        let card_px = grid.card_w * scale;
        // Visible rows first, then the overscan around them.
        let vis_lo = first_row.max(0) as usize;
        let vis_hi = ((first_row + visible_rows).max(0) as usize).min(grid.rows);
        let order = (vis_lo..vis_hi).chain(lo..vis_lo).chain(vis_hi..hi);
        let columns = grid.columns;
        let mut indices: Vec<usize> = order
            .flat_map(|row| (0..columns).map(move |col| row * columns + col))
            .collect();
        // the dragged card's overlay keeps its art wherever the card scrolls
        if let Some(dragged) = self.dragged_index()
            && !indices.contains(&dragged)
        {
            indices.push(dragged);
        }
        // the row above the covers first
        let mut jobs = self.lead_jobs(grid, scale);
        let mut wanted: HashSet<String> = jobs.iter().map(|(key, ..)| key.clone()).collect();
        {
            for index in indices {
                let Some(group) = self.shown.get(index).cloned() else {
                    continue;
                };
                let plan = self.plan(&group, card_px);
                if large && let Some(logo) = self.logo(&group, scale) {
                    wanted.insert(logo.clone());
                    jobs.push((
                        logo,
                        Recipe::Logo {
                            w: logo_px,
                            h: logo_h,
                            scale,
                        },
                        logo_px,
                    ));
                }
                if plan.load_url.is_empty() {
                    continue;
                }
                wanted.insert(plan.load_url.clone());
                // an animated cover holds its first frame (the still) and
                // plays while hovered, or always with autoplayAnimatedArtwork
                // (the large card's hero too, unless it is a framed
                // icon); its frames load only then.
                // Never on software rendering (every frame drawn on the CPU).
                if plan.animated
                    && !crate::theme::software_rendering()
                    && matches!(plan.mode, ArtMode::Cover | ArtMode::Contain)
                    && (self.autoplay_animated || self.hovered == Some(index))
                {
                    let key = format!("anim:{}", plan.load_url);
                    wanted.insert(key.clone());
                    jobs.push((
                        key,
                        Recipe::Animated {
                            w: w_px,
                            h: h_px,
                            fill: plan.mode == ArtMode::Cover,
                        },
                        w_px,
                    ));
                }
                let recipe = if large {
                    Recipe::Hero {
                        framed: plan.mode == ArtMode::Framed,
                        w: w_px,
                        h: h_px,
                        scale,
                    }
                } else {
                    Recipe::Card {
                        mode: plan.mode,
                        w: w_px,
                        h: h_px,
                        scale,
                    }
                };
                jobs.push((plan.load_url, recipe, w_px));
            }
        }
        // Software rendering (a low-end PC): covers that scrolled away stay
        // decoded, up to RETAINED_COVER_BYTES of them, so scrolling back and
        // forth doesn't download, decode, resize and blur them again on the
        // CPU each time.
        let retained = if crate::theme::software_rendering() {
            RETAINED_COVER_BYTES
        } else {
            0
        };
        self.covers.set_retained(retained);
        self.covers.set_wanted(wanted);
        for (url, recipe, px_w) in jobs {
            self.covers.request(&url, recipe, px_w);
        }
        (vis_lo, vis_hi)
    }

    /// The plan, after walking past broken copies and originals.
    fn plan(&mut self, group: &Presentation, card_px: f32) -> data::Plan {
        self.plan_as(group, card_px, self.filters.view == ViewMode::Large, "")
    }

    /// `plan` for a wide (`large`) or an upright picture kept in the image
    /// cache under `prefix` and its address.
    fn plan_as(
        &mut self,
        group: &Presentation,
        card_px: f32,
        large: bool,
        prefix: &str,
    ) -> data::Plan {
        let mut level = 0;
        loop {
            let plan = data::plan_for(group, card_px, level, &self.variant_failed, large);
            if plan.load_url.is_empty()
                || !self.covers.is_failed(&format!("{prefix}{}", plan.load_url))
            {
                return plan;
            }
            match data::has_variants(group, level, large)
                .filter(|raw| !self.variant_failed.contains(raw))
            {
                Some(raw) => {
                    self.variant_failed.insert(raw);
                }
                None => level += 1,
            }
        }
    }

    fn logo(&mut self, group: &Presentation, scale: f32) -> Option<String> {
        let url = data::logo_url(group, scale, &self.variant_failed)?;
        if !self.covers.is_failed(&url) {
            return Some(url);
        }
        match data::logo_raw(group) {
            Some(raw) if !self.variant_failed.contains(raw) && raw != url => {
                self.variant_failed.insert(raw.to_string());
                data::logo_url(group, scale, &self.variant_failed)
            }
            _ => Some(url),
        }
    }

    fn placeholder(&mut self, hash: &str) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.thumbs.get(hash) {
            return Some(image.clone());
        }
        let image = images::thumbhash_image(hash)?;
        self.thumbs.insert(hash.to_string(), image.clone());
        self.thumb_order.push_back(hash.to_string());
        Some(image)
    }

    /// Tab reached something outside the view.
    fn reveal_focused(
        &mut self,
        _: &crate::components::focus::RevealFocused,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_bounds.get() else {
            return;
        };
        let grid = self.grid(window);
        let view = gpui::Bounds::new(
            page.origin + gpui::point(px(0.), px(grid.scroll_y)),
            gpui::size(page.size.width, px(grid.scroll_h)),
        );
        if let Some(by) = crate::components::focus::reveal_by(view) {
            let now = Instant::now();
            let to = (self.scroll.offset(now) + by).clamp(0.0, grid.max_scroll);
            self.scroll.set(to);
            cx.notify();
        }
    }

    fn drive_auto_scroll(&mut self, grid: &Grid, now: Instant, window: &mut Window) {
        let Some(mut auto) = self.auto.take() else {
            return;
        };
        if auto.done || !self.covers_logged {
            self.auto = Some(auto);
            return;
        }
        // Warm-up: 3 seconds after every visible cover is on screen.
        let start = *auto.start.get_or_insert_with(|| {
            let start = now + Duration::from_secs(3);
            auto.next = start;
            start
        });
        if now < start {
            window.request_animation_frame();
            self.auto = Some(auto);
            return;
        }
        if auto.notches == 0 {
            frames::FRAMES.with(|f| f.borrow_mut().recording = true);
            eprintln!("auto-scroll: start at {:.0} ms", frames::since_start_ms());
        }
        // One wheel notch (100px) every 50ms, like the external wheel driver.
        while now >= auto.next {
            auto.next += Duration::from_millis(50);
            if self.scroll.target() >= grid.max_scroll - 0.5 {
                auto.done = true;
                let end = frames::since_start_ms();
                frames::FRAMES.with(|f| f.borrow_mut().recording = false);
                let began = frames::FRAMES.with(|f| f.borrow().started);
                let begin = start.duration_since(began).as_secs_f64() * 1000.0;
                eprintln!("{}", frames::summary("auto-scroll", begin, end));
                break;
            }
            self.scroll.towards(100.0, grid.max_scroll, now);
            auto.notches += 1;
        }
        self.auto = Some(auto);
        window.request_animation_frame();
        shell::animating();
    }

    fn toolbar(&mut self, now: Instant, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tr = |k: &str| self.shared.tr(k);
        let menu_open = self.menu == Some(Menu::Display);
        let trigger = |id: &'static str,
                       glyph: &'static str,
                       label: SharedString,
                       _open: bool,
                       chevron: Option<f32>| {
            div()
                .id(id)
                .h(px(44.))
                .px(px(16.))
                .rounded(px(crate::components::key::CORNER))
                .border_b(px(4.))
                .border_color(crate::components::key::side(crate::components::key::plain()))
                .bg(crate::components::key::plain())
                .hover(|s| s.bg(crate::components::key::over(crate::components::key::plain())))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    svg()
                        .path(icon(glyph))
                        .size(px(16.))
                        .flex_none()
                        .text_color(hex(0xdadbe1)),
                )
                .child(
                    div()
                        .font_family(theme::PIXEL)
                        .font_features(theme::pixel_features())
                        .text_size(px(22.))
                        .text_color(hex(0xdadbe1))
                        .whitespace_nowrap()
                        .child(label),
                )
                .when_some(chevron, |d, turn| {
                    d.child(
                        svg()
                            .path(icon("chevron-down-12"))
                            .size(px(12.))
                            .flex_none()
                            .text_color(hex(theme::MUTED))
                            .with_transformation(Transformation::rotate(radians(
                                std::f32::consts::PI * turn,
                            ))),
                    )
                })
        };
        let sort_label = match self.filters.sort_by {
            SortBy::RecentlyPlayed => tr("library.recently_played"),
            SortBy::MostPlayed => tr("library.sort_most_played"),
            SortBy::Achievements => tr("library.sort_achievements"),
            SortBy::InstalledFirst => tr("library.sort_installed_first"),
            SortBy::TitleDesc => tr("library.sort_short_title_desc"),
            SortBy::TitleAsc => tr("library.sort_short_title"),
            SortBy::Custom => tr("library.sort_custom"),
        };
        let chevron = self.chevron.value(now);
        if self.chevron.running(now) {
            self.needs_frame = true;
        }
        let sort_bounds = self.sort_trigger.clone();
        let filters_bounds = self.filters_trigger.clone();
        let filters_trigger = trigger(
            "filters-trigger",
            "filter",
            tr("library.filters"),
            self.menu == Some(Menu::Filters),
            None,
        )
        // the active filters' dot: 6px, muted, after the label
        .when(self.filters_active(), |d| {
            d.child(
                div()
                    .size(px(6.))
                    .flex_none()
                    .rounded(px(crate::components::key::CORNER))
                    .bg(hex(theme::MUTED)),
            )
        })
        .child(
            canvas(move |b, _, _| filters_bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .relative()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                crate::services::analytics::pressed("library_filters");
                this.toggle_menu(Menu::Filters, window, cx);
            }),
        )
        // the keyboard presses it with Enter / Space (Tab reaches it)
        .on_click(cx.listener(|this, ev: &gpui::ClickEvent, window, cx| {
            if ev.is_keyboard() {
                crate::services::analytics::typed("library_filters");
                this.toggle_menu(Menu::Filters, window, cx);
            }
        }));
        let filters_trigger = crate::components::focus::menu_trigger(menu_keys::trigger_keys(
            filters_trigger,
            Menu::Filters,
            &self.menu_nav.filters_trigger,
            cx,
        ));
        let sort_trigger = trigger(
            "sort-trigger",
            "sort-desc",
            sort_label,
            menu_open,
            Some(chevron),
        )
        .child(
            canvas(move |b, _, _| sort_bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .relative()
        // The menu opens and closes on the press, not on the click.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                crate::services::analytics::pressed("library_display");
                this.toggle_menu(Menu::Display, window, cx);
            }),
        )
        // the keyboard presses it with Enter / Space (Tab reaches it)
        .on_click(cx.listener(|this, ev: &gpui::ClickEvent, window, cx| {
            if ev.is_keyboard() {
                crate::services::analytics::typed("library_display");
                this.toggle_menu(Menu::Display, window, cx);
            }
        }));
        let sort_trigger = crate::components::focus::menu_trigger(menu_keys::trigger_keys(
            sort_trigger,
            Menu::Display,
            &self.menu_nav.sort_trigger,
            cx,
        ));

        // a scan running says so
        let scanning =
            crate::services::local_games::scanning() || crate::library_modals::is_scanning(cx);
        let scan = scanning.then(|| {
            self.needs_frame = true;
            let turn = (crate::app::now_ms() % 2000) as f32 / 2000.0 * std::f32::consts::TAU;
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .pr(px(8.))
                .child(
                    svg()
                        .path(icon("sync"))
                        .size(px(14.))
                        .text_color(hex(theme::SUBTLE))
                        .with_transformation(Transformation::rotate(radians(turn))),
                )
                .child(
                    div()
                        .text_size(px(theme::HINT_SIZE))
                        .text_color(hex(theme::SUBTLE))
                        .whitespace_nowrap()
                        .child(tr("library.scanning")),
                )
        });
        // the category switch, Filters and Sort show with games or when signed in
        let show_controls = !self.groups.is_empty() || crate::app::session(cx).read(cx).signed_in;
        // how many the filters leave
        let narrowed =
            (self.filters_active() || !self.filters.query.trim().is_empty()).then(|| {
                div()
                    .text_size(px(theme::BODY_SIZE))
                    .text_color(hex(theme::SUBTLE))
                    .whitespace_nowrap()
                    .child(crate::app::tr_with(
                        "library.games_shown",
                        &[("count", self.shown.len().to_string().into())],
                    ))
            });
        // div.library__toolbar
        div()
            .w_full()
            .h(px(40.))
            .flex()
            .items_center()
            .justify_between()
            .map(|d| {
                crate::custom_theme::apply::surface(
                    d,
                    crate::custom_theme::slot::LIBRARY_TOOLBAR,
                    0.,
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(8.))
                    .child(self.title())
                    .when(show_controls, |d| d.child(filters_trigger))
                    .children(narrowed),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap(px(8.))
                    .children(scan)
                    .when(show_controls, |d| d.child(sort_trigger)),
            )
    }

    /// `menu` while it shows: open, or fading out after a close (its
    /// progress, and whether it is closing).
    fn menu_shown(&mut self, menu: Menu, now: Instant) -> Option<(f32, bool)> {
        let closing = if self.menu == Some(menu) {
            false
        } else if self.menu_closing == Some(menu) && !self.menu_motion.finished(now) {
            true
        } else {
            return None;
        };
        if self.menu_motion.running(now) {
            self.needs_frame = true;
        }
        Some((self.menu_motion.value(now), closing))
    }

    /// The sort and view menu in the shared menu surface: the sorts with the
    /// chosen one's check, then the view modes.
    fn display_menu(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (t, closing) = self.menu_shown(Menu::Display, now)?;
        let page = self.page_bounds.get()?;
        let anchor = self.sort_trigger.get()?;
        let tr = |k: &str| self.shared.tr(k);
        let width = 280.0;
        let right = f32::from(anchor.origin.x + anchor.size.width - page.origin.x);
        let x = (right - width)
            .min(f32::from(page.size.width) - width - 16.0)
            .max(16.0);
        let y = f32::from(anchor.origin.y + anchor.size.height - page.origin.y) + menu_surface::GAP;
        // it grows from the trigger
        let trigger_mid =
            f32::from(anchor.origin.x - page.origin.x) + f32::from(anchor.size.width) / 2.0;
        let origin = menu_surface::Origin::new((trigger_mid - x) / width, 0.0);
        let current = self.filters.sort_by;
        let highlight = if closing {
            None
        } else {
            self.menu_nav.keys.highlight
        };
        let mut entries: Vec<(SharedString, menu_keys::MenuAction)> = Vec::new();
        let items: Vec<_> = [
            (SortBy::TitleAsc, "library.sort_title_asc"),
            (SortBy::RecentlyPlayed, "library.recently_played"),
            (SortBy::MostPlayed, "library.sort_most_played"),
            (SortBy::Achievements, "library.sort_achievements"),
            (SortBy::InstalledFirst, "library.sort_installed_first"),
            (SortBy::TitleDesc, "library.sort_title_desc"),
            (SortBy::Custom, "library.sort_custom"),
        ]
        .into_iter()
        .map(|(sort, key)| {
            let i = entries.len();
            entries.push((tr(key), menu_keys::MenuAction::Sort(sort)));
            menu_surface::row(
                SharedString::from(format!("sort-{key}")),
                Row::new(tr(key))
                    .checked(sort == current)
                    .highlighted(highlight == Some(i)),
            )
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(i, *h, cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_menu_action(menu_keys::MenuAction::Sort(sort), window, cx)
            }))
        })
        .collect();
        // "Reset custom order" (the undo icon) under the sorts in the custom
        // sort, muted, off while there is no order to reset
        let mut disabled = Vec::new();
        let reset = (current == SortBy::Custom).then(|| {
            let i = entries.len();
            let enabled = self.can_reset_order;
            entries.push((
                tr("library.reset_custom_order"),
                menu_keys::MenuAction::ResetOrder,
            ));
            if !enabled {
                disabled.push(i);
            }
            menu_surface::row(
                "reset-custom-order",
                Row::new(tr("library.reset_custom_order"))
                    .icon("undo")
                    .muted(true)
                    .disabled(!enabled)
                    .highlighted(highlight == Some(i)),
            )
            .when(enabled, |row| {
                row.on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(i, *h, cx)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_menu_action(menu_keys::MenuAction::ResetOrder, window, cx)
                    }))
            })
        });
        let view = self.view_choice();
        let views: Vec<_> = [
            (ViewMode::Compact, "library.view_compact", "square"),
            (ViewMode::Grid, "library.view_grid", "apps"),
            (ViewMode::Large, "library.view_large", "rows"),
        ]
        .into_iter()
        .map(|(mode, key, glyph)| {
            let checked = mode == view;
            let i = entries.len();
            entries.push((tr(key), menu_keys::MenuAction::View(mode)));
            // the highlight is the hover's look; the checked one keeps its own
            let highlighted = highlight == Some(i) && !checked;
            let fg = if checked || highlighted {
                hex(theme::MUTED)
            } else {
                hex(theme::SUBTLE)
            };
            let group: SharedString = format!("view-{key}").into();
            div()
                .id(key)
                .group(group.clone())
                .flex_1()
                .pt(px(10.))
                .pb(px(8.))
                .rounded(px(menu_surface::ROW_RADIUS))
                .border_1()
                .border_color(if checked { white(0.12) } else { white(0.0) })
                .bg(if checked {
                    white(0.06)
                } else if highlighted {
                    menu_surface::highlight()
                } else {
                    white(0.0)
                })
                .when(!checked, |d| d.hover(|s| s.bg(menu_surface::highlight())))
                .cursor_pointer()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(i, *h, cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_menu_action(menu_keys::MenuAction::View(mode), window, cx)
                }))
                .child(
                    svg()
                        .path(icon(glyph))
                        .size(px(16.))
                        .text_color(fg)
                        .when(!checked, |s| {
                            s.group_hover(group.clone(), |s| s.text_color(hex(theme::MUTED)))
                        }),
                )
                .child(
                    div()
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(fg)
                        .when(!checked, |s| {
                            s.group_hover(group, |s| s.text_color(hex(theme::MUTED)))
                        })
                        .child(tr(key)),
                )
        })
        .collect();
        if !closing {
            self.menu_nav.entries = entries;
            self.menu_nav.disabled = disabled;
            self.menu_nav.collections_range = 0..0;
        }
        let body = menu_surface::surface("display-menu", t, closing, origin)
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width));
        let body = if closing {
            body
        } else {
            menu_keys::menu_root(body, &self.menu_nav.focus, cx)
                .occlude()
                .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    // A press on the trigger is the trigger's own toggle.
                    if anchor.contains(&ev.position) {
                        return;
                    }
                    this.close_menu(false, window, cx);
                }))
        };
        Some(
            body.child(menu_surface::section_label(tr("library.sort_by")))
                .children(items)
                .children(reset)
                .child(menu_surface::separator())
                .child(menu_surface::section_label(tr("library.view_mode")))
                .child(div().flex().gap(px(4.)).children(views))
                .when(closing, |d| d.child(menu_surface::fading_cover())),
        )
    }
}

impl gpui::EventEmitter<crate::nav::NavEvent> for LibraryPage {}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        // the local custom order is the signed-in account's
        self.sync_order_account(cx);
        self.lead.follow_programs(&self.groups);
        // a toolbar change reaches the cards once its feedback has played
        self.flush_filters(now);
        if self.cards_dirty {
            self.apply_filters(false);
        }
        let scale = window.scale_factor();
        self.covers.drop_evicted(window);
        let grid = self.grid(window);
        self.scroll.clamp(grid.max_scroll);
        self.drive_auto_scroll(&grid, now, window);
        // the drag's autoscroll and the motion after a drop
        let reordering = self.custom_sort() && self.drive_reorder(&grid, now, window);
        let offset = self.scroll.offset(now);
        frames::FRAMES.with(|f| f.borrow_mut().offset = offset);
        let mut animating = self.scroll.animating(now) || reordering;

        // Hover follows the pointer through scrolling too (not while a card
        // is dragged: a drag shows no hover). On software rendering it waits
        // until the wheel pauses and the scroll settles: otherwise every card
        // passing under a resting pointer scales up, shines and prefetches its
        // game page mid-scroll, all drawn on the CPU.
        if let Some(mouse) = self.mouse
            && !self.dragging()
        {
            let wait = self
                .wheel_at
                .map(|at| crate::theme::SCROLL_HOVER_DELAY.saturating_sub(now.duration_since(at)))
                .filter(|left| !left.is_zero());
            if let Some(left) = wait {
                // the scroll's own frames may end before the pause does
                self.hover_catch_up = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(left).await;
                    this.update(cx, |_, cx| cx.notify()).ok();
                }));
            } else if !self.scroll.animating(now) {
                self.hover_catch_up = None;
                let hovered = self.card_at(&grid, offset, mouse);
                self.set_hovered(hovered, now);
            }
        }
        self.hovers
            .retain(|_, h| h.scale.running(now) || h.scale.target() > 1.0);
        animating |= self
            .hovers
            .values()
            .any(|h| h.scale.running(now) || h.sheen.running(now));

        let (vis_lo, vis_hi) = if self.loading {
            (0, 0)
        } else {
            self.load_visible(&grid, offset, scale)
        };
        // Thumbhash placeholders: keep a few hundred.
        while self.thumb_order.len() > 400 {
            if let Some(old) = self.thumb_order.pop_front()
                && let Some(image) = self.thumbs.remove(&old)
            {
                let _ = window.drop_image(image);
            }
        }

        // ---- the cards on screen
        let first_row =
            ((offset - 4.0 - grid.lead) / grid.row_step).floor() as i64 - ELEMENT_OVERSCAN;
        let rows_shown = (grid.viewport / grid.row_step).ceil() as i64 + 1 + 2 * ELEMENT_OVERSCAN;
        let lo = first_row.max(0) as usize;
        let hi = ((first_row + rows_shown).max(0) as usize).min(grid.rows);
        let mut cards: Vec<gpui::AnyElement> = Vec::new();
        let mut all_loaded = vis_hi > vis_lo;
        let custom = self.custom_sort();
        let mut indices: Vec<usize> =
            (lo * grid.columns..(hi * grid.columns).min(self.shown.len())).collect();
        // a drag keeps the cards' paint order from its start
        self.paint_order(&mut indices);
        let mut drawn: HashSet<String> = HashSet::new();
        for index in indices {
            let row = index / grid.columns;
            let look = if custom {
                let key = self.shown_keys[index].clone();
                let look = self.look(&key, index, &grid, now);
                drawn.insert(key);
                Some(look)
            } else {
                None
            };
            let (x, y) = look
                .as_ref()
                .map_or_else(|| Self::slot_xy(&grid, index), |l| (l.x, l.y));
            let y = y - offset;
            let fx = CardFx {
                hover: true,
                source: look.as_ref().map_or(0.0, |l| l.source),
                settle: look.as_ref().and_then(|l| l.settle),
                overlay: false,
            };
            let (element, missing) =
                self.card_element(index, (x, y, grid.card_w, grid.card_h), fx, now, window, cx);
            if row >= vis_lo && row < vis_hi && missing {
                all_loaded = false;
            }
            cards.push(element);
            if look.as_ref().is_some_and(|l| l.outline) {
                cards.push(Self::outline(x, y, grid.card_w, grid.card_h));
            }
        }
        if custom {
            self.keep_slots(&drawn);
        }
        // the dragged card's copy under the pointer
        let overlay = self.drag_overlay(now, |this, (w, h), index| {
            let fx = CardFx {
                hover: false,
                source: 0.0,
                settle: None,
                overlay: true,
            };
            Some(
                crate::card::inert(|| {
                    this.card_element(index, (0.0, 0.0, w, h), fx, now, window, cx)
                })
                .0,
            )
        });
        if all_loaded && !self.covers_logged && !self.loading {
            self.covers_logged = true;
            frames::covers_ready();
            if let Some((x, y)) = self.args.hover {
                self.mouse = Some(gpui::point(px(x), px(y)));
                window.request_animation_frame();
            }
        }
        let sheen_w = (grid.card_w * scale).round() as u32;
        let sheen_h = (grid.card_h * 1.72 * scale).round() as u32;
        if let Some(prev) = self.last_grid
            && (prev.card_w - grid.card_w).abs() > 0.5
        {
            self.grads
                .borrow_mut()
                .drop_sheens_except(sheen_w, sheen_h, window);
        }
        self.last_grid = Some(grid);

        if animating {
            window.request_animation_frame();
            shell::animating();
        }

        // ---- above the covers, scrolling with them
        let lead_w = Self::lead_width(&grid);
        let mut lead: Vec<gpui::AnyElement> = Vec::new();
        let at = |y: f32| div().absolute().left(px(4.)).top(px(y - offset));
        if let Some(home) = &grid.home {
            for (y, part) in self.home_parts(home, scale, cx) {
                lead.push(at(y).child(part).into_any_element());
            }
        } else if offset < grid.lead {
            let toolbar = self.toolbar(now, cx);
            lead.push(
                at(lead::TOOLBAR_TOP)
                    .w(px(lead_w))
                    .map(|d| {
                        crate::custom_theme::apply::surface(
                            d,
                            crate::custom_theme::slot::LIBRARY_HEADER,
                            0.,
                        )
                    })
                    .child(toolbar)
                    .into_any_element(),
            );
        }

        // ---- the scroll shadow
        self.scroll_shadow
            .set(if offset > 0.0 { 1.0 } else { 0.0 }, now);
        if self.scroll_shadow.running(now) {
            window.request_animation_frame();
            shell::animating();
        }
        let shadow_t = self.scroll_shadow.value(now);
        // the sticky shadow spans the content box (the gutter stays out)
        let shadow_w = grid.scroll_w - 9.0;
        let scroll_shadow = (shadow_t > 0.0).then(|| {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    // fixed over the scrolling cards: on software rendering it is drawn over
                    // the presented frame, so a scroll moves the cards under it instead of
                    // redrawing all of them there every frame
                    window.paint_composited_overlay(|window| {
                        paint_vertical(
                            window,
                            bounds,
                            &[
                                (black(0.4 * shadow_t), 0.0),
                                (black(0.22 * shadow_t), 0.35),
                                (black(0.08 * shadow_t), 0.65),
                                (black(0.0), 1.0),
                            ],
                            gpui::Corners::default(),
                        );
                    });
                },
            )
            .absolute()
            .left_0()
            .top_0()
            .w(px(shadow_w))
            .h(px(40.))
        });

        // the games scroll's scrollbar, in the page's 9px gutter against the
        // window's edge (outside the scroll box, so the wheel is wired here too)
        let scrollbar =
            (grid.overflows && !self.loading && (grid.home.is_some() || !self.shown.is_empty()))
                .then(|| {
                    div()
                        .id("grid-scrollbar")
                        .absolute()
                        .top(px(grid.scroll_y))
                        .right_0()
                        .w(px(9.))
                        .h(px(grid.scroll_h))
                        .on_scroll_wheel(cx.listener(Self::on_wheel))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                let now = Instant::now();
                                let offset = this.scroll.offset(now);
                                this.thumb_drag = Some((f32::from(ev.position.y), offset));
                                cx.notify();
                            }),
                        )
                        .child(scrollbar(
                            grid.scroll_h,
                            grid.total,
                            grid.viewport,
                            offset,
                            grid.max_scroll,
                        ))
                });

        // a card's bar easing keeps the frames coming
        if self.bars.take_running() {
            window.request_animation_frame();
            shell::animating();
        }
        // the skeleton while the library loads: the grid's cells, max(2, the
        // rows that fit) rows (radius 8 large, 4 otherwise);
        // HYDRA_DEV_LIBRARY_LOADING keeps it on screen
        let loading = self.loading
            || (crate::services::library_sync::is_syncing() && self.groups.is_empty())
            || std::env::var_os("HYDRA_DEV_LIBRARY_LOADING").is_some();
        let skeleton = (loading && !self.home).then(|| {
            window.request_animation_frame();
            shell::animating();
            let rows = (((grid.viewport + 40.0) / grid.row_step).ceil() as usize).max(2);
            let radius = if self.filters.view == ViewMode::Large {
                8.0
            } else {
                4.0
            };
            let started = self.skeleton_started;
            (0..rows * grid.columns)
                .map(|k| {
                    let (row, col) = (k / grid.columns, k % grid.columns);
                    div()
                        .absolute()
                        .left(px(4.0 + col as f32 * (grid.card_w + GAP)))
                        .top(px(grid.lead + 4.0 + row as f32 * grid.row_step - offset))
                        .child(crate::components::skeleton::skeleton(
                            Some(grid.card_w),
                            grid.card_h,
                            radius,
                            started,
                            hex(0x444444),
                        ))
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        });
        let kind = self.empty_state();
        let empty = (!kind.is_empty() && grid.home.is_none()).then(|| {
            let (glyph, title, description) = match kind {
                "no-games" => (
                    "telescope-24",
                    "library.no_games_title",
                    "library.no_games_description",
                ),
                "favorites" => (
                    "heart-24",
                    "library.empty_favorites_title",
                    "library.empty_favorites_description",
                ),
                "collection" => (
                    "file-directory-24",
                    "library.empty_collection_title",
                    "library.empty_collection_description",
                ),
                "hidden" => (
                    "file-directory-24",
                    "library.empty_hidden_title",
                    "library.empty_hidden_description",
                ),
                "hidden-loading" => ("", "library.loading", ""),
                "hidden-failed" => ("", "library.hidden_games_load_failed", ""),
                _ => (
                    "search-24",
                    "library.no_results",
                    "library.no_results_description",
                ),
            };
            let title = self.shared.tr(title);
            let description = if description.is_empty() {
                SharedString::default()
            } else {
                self.shared.tr(description)
            };
            div()
                .absolute()
                .left(px(24.))
                .top(px(grid.lead))
                .w(px(grid.inner_w))
                .h(px((grid.scroll_h - grid.lead) * 0.7))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .when(!glyph.is_empty(), |d| {
                    d.child(
                        div()
                            .size(px(60.))
                            .mb(px(16.))
                            .rounded(px(30.))
                            .bg(white(0.06))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(icon(glyph))
                                    .size(px(24.))
                                    .text_color(hex(theme::MUTED)),
                            ),
                    )
                })
                .child(
                    div()
                        .font_family(theme::PIXEL)
                        .font_features(theme::pixel_features())
                        .text_size(px(22.))
                        .line_height(px(28.))
                        .text_color(hex(theme::BODY))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(theme::BODY_SIZE))
                        .line_height(px(20.))
                        .text_color(hex(theme::BODY))
                        .child(description),
                )
                .when(kind == "no-games", |d| {
                    d.child(
                        div()
                            .pt(px(16.))
                            .flex()
                            .gap(px(12.))
                            .child(
                                button("empty-scan", ButtonTheme::Primary)
                                    .label(self.shared.tr("discover.scan"))
                                    .on_click(|_, _, cx| {
                                        crate::services::local_games::scan(true, cx)
                                    }),
                            )
                            .child(
                                button("empty-add", ButtonTheme::Outline)
                                    .label(self.shared.tr("discover.install_a_game"))
                                    .on_click(|_, _, cx| crate::library_modals::open_add(cx)),
                            ),
                    )
                })
                // the failed hidden list's retry: plain muted text at the 13.33px
                // control font size
                .when(kind == "hidden-failed", |d| {
                    d.child(
                        div()
                            .id("retry-hidden-games")
                            .text_size(px(40. / 3.))
                            .text_color(hex(theme::MUTED))
                            .on_click(cx.listener(|this: &mut Self, _, _, cx| {
                                this.hidden_failed = false;
                                this.load_hidden(cx);
                                cx.notify();
                            }))
                            .child(self.shared.tr("library.retry_hidden_games")),
                    )
                })
        });

        let menu = self.display_menu(now, cx).map(|m| m.into_any_element());
        let filters_menu = self.filters_menu(now, window, cx);
        // HYDRA_DEV_LIBRARY_* (drag.rs)
        self.dev_hooks(window, cx);
        if std::mem::take(&mut self.needs_frame) {
            window.request_animation_frame();
            shell::animating();
        }
        let page_bounds = self.page_bounds.clone();
        let cursor = self.hovered.is_some();
        // the custom sort's drag: the pointer anywhere in the window (a press
        // becoming a drag, the drag, the drop, a press or a move that finds
        // the drag's release lost) and the drag's cursor
        let drag_listeners = custom.then(|| {
            let page = cx.entity().downgrade();
            let drag_cursor = self.drag_cursor(&grid);
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    if let Some(cursor) = drag_cursor {
                        window.set_window_cursor_style_with(cursor);
                    }
                    let on_move = page.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = on_move
                                .update(cx, |this, cx| this.drag_pointer_move(ev, window, cx));
                        }
                    });
                    let on_down = page.clone();
                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture && ev.button == MouseButton::Left {
                            let _ =
                                on_down.update(cx, |this, cx| this.drag_pointer_down(window, cx));
                        }
                    });
                    let on_up = page.clone();
                    window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture || ev.button != MouseButton::Left {
                            return;
                        }
                        let ended = on_up
                            .update(cx, |this, cx| this.drag_pointer_up(ev, window, cx))
                            .unwrap_or(false);
                        if ended {
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        });

        // section.library__content
        div()
            .id("library-page")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.drag_focus)
            .map(|d| crate::custom_theme::apply::surface(d, crate::custom_theme::slot::LIBRARY, 0.))
            // Escape cancels a drag
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && this.dragging() {
                    this.finish_drag(false, window, cx);
                    cx.stop_propagation();
                }
            }))
            // a press on a card may start a drag (custom sort)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, _| this.press_card(ev, window)),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let now = Instant::now();
                if this.args.hover.is_some() {
                    // --hover: the simulated pointer wins over the real one.
                    return;
                }
                this.mouse = Some(ev.position);
                if this.dragging() {
                    // the drag's own listeners follow it; no hover meanwhile
                    return;
                }
                if let Some((start_y, start_offset)) = this.thumb_drag {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let grid = this.grid(window);
                        let track = grid.scroll_h;
                        let thumb = (track * grid.viewport / grid.total).max(32.0);
                        if track > thumb {
                            let dy = f32::from(ev.position.y) - start_y;
                            let next = (start_offset + dy * grid.max_scroll / (track - thumb))
                                .clamp(0.0, grid.max_scroll);
                            this.scroll.set(next);
                        }
                        cx.notify();
                        return;
                    }
                    this.thumb_drag = None;
                }
                let grid = this.grid(window);
                let offset = this.scroll.offset(now);
                let hovered = this.card_at(&grid, offset, ev.position);
                if hovered != this.hovered {
                    this.set_hovered(hovered, now);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                // --hover keeps its simulated pointer.
                if !*hovered && this.args.hover.is_none() {
                    this.mouse = None;
                    this.set_hovered(None, Instant::now());
                    cx.notify();
                }
            }))
            // the game context menu on the card under the pointer
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    // the card under the press (no move needed before it)
                    let now = Instant::now();
                    let grid = this.grid(window);
                    let offset = this.scroll.offset(now);
                    let under = this.card_at(&grid, offset, ev.position);
                    if let Some(group) = under.and_then(|i| this.shown.get(i)).cloned() {
                        crate::services::game_menu::show(
                            group,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            this.filters.collection.clone(),
                            cx,
                        );
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseUpEvent, window, cx| {
                    let now = Instant::now();
                    if this.thumb_drag.take().is_some() {
                        cx.notify();
                        return;
                    }
                    // the card under the release, not `hovered`: on software
                    // rendering hover waits for the scroll to settle
                    let grid = this.grid(window);
                    let offset = this.scroll.offset(now);
                    let under = this.card_at(&grid, offset, ev.position);
                    // the game page of the card's catalogue game
                    if let Some(group) = under.and_then(|i| this.shown.get(i)) {
                        let route = crate::nav::GameRoute {
                            shop: group.catalogue_shop.clone(),
                            object_id: group.catalogue_object_id.clone(),
                            title: group.game.title().to_string(),
                        };
                        cx.emit(crate::nav::NavEvent::game(route));
                    }
                }),
            )
            .child(
                canvas(
                    move |b, window, _| {
                        // the first frame guessed the page's size (Hydra's
                        // sidebar width, not a theme's): lay out again with
                        // the measured one
                        if page_bounds.get().map(|p| p.size) != Some(b.size) {
                            // (a refresh while drawing is dropped)
                            window.on_next_frame(|window, _| window.refresh());
                        }
                        page_bounds.set(Some(b))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(drag_listeners)
            .children(empty)
            .child(
                div()
                    .id("library-scroll")
                    .absolute()
                    .left(px(grid.scroll_x))
                    .top(px(grid.scroll_y))
                    .w(px(grid.scroll_w))
                    .h(px(grid.scroll_h))
                    .overflow_hidden()
                    // div.library__games-scroll
                    .map(|d| {
                        crate::custom_theme::apply::surface(
                            d,
                            crate::custom_theme::slot::LIBRARY_GAMES,
                            0.,
                        )
                    })
                    .when(cursor, |d| d.cursor(CursorStyle::PointingHand))
                    .on_scroll_wheel(cx.listener(Self::on_wheel))
                    .on_action(cx.listener(Self::reveal_focused))
                    .children(lead)
                    .children(skeleton.into_iter().flatten())
                    .children((!loading).then_some(cards).into_iter().flatten())
                    .children(scroll_shadow),
            )
            .children(scrollbar)
            .children(menu)
            .children(filters_menu)
            .children(overlay)
    }
}

/// What a card shows besides its game: the hover, a drag's source look, the
/// drop's settle, or the overlay's copy.
struct CardFx {
    /// The pointer's hover scale and sheen.
    hover: bool,
    /// The drag-source look (opacity .2, scale .94, grayscale), 0..1.
    source: f32,
    /// The settle's transform (fully opaque, no filter).
    settle: Option<gpui::ElementTransform>,
    /// The overlay's copy: no keys, rounded to 8px.
    overlay: bool,
}

impl LibraryPage {
    /// Shown card `index` at `slot` (left, top, width, height), and whether
    /// its art is still loading.
    fn card_element(
        &mut self,
        index: usize,
        slot: (f32, f32, f32, f32),
        fx: CardFx,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (gpui::AnyElement, bool) {
        let scale = window.scale_factor();
        let group = self.shown[index].clone();
        let (left, top, w, h) = slot;
        // a card with its caption stands in a box of both
        let captioned = !fx.overlay && self.filters.view != ViewMode::Large;
        let slot = if captioned { (0.0, 0.0, w, h) } else { slot };
        let caption = captioned.then(|| crate::card::caption(&self.infos[index], w));
        let card_px = w * scale;
        let sheen_w = (w * scale).round() as u32;
        let sheen_h = (h * 1.72 * scale).round() as u32;
        // button.library-game-card__wrapper: a tab stop with the ring;
        // Enter / Space open the game (the pointer goes through the page's
        // own hit test)
        let open_by_key = {
            let route = crate::nav::GameRoute {
                shop: group.catalogue_shop.clone(),
                object_id: group.catalogue_object_id.clone(),
                title: group.game.title().to_string(),
            };
            cx.listener(move |_, ev: &gpui::ClickEvent, _, cx| {
                if ev.is_keyboard() {
                    cx.emit(crate::nav::NavEvent::game(route.clone()));
                }
            })
        };
        let plan = self.plan(&group, card_px);
        let large = self.filters.view == ViewMode::Large;
        let logo_url = if large {
            self.logo(&group, scale)
        } else {
            None
        };
        let missing = self.covers.get(&plan.load_url).is_none()
            && !plan.load_url.is_empty()
            && !self.covers.is_failed(&plan.load_url);
        let placeholder = if self.covers.get(&plan.load_url).is_none() {
            plan.thumb_hash.as_deref().and_then(|h| self.placeholder(h))
        } else {
            None
        };
        let running = crate::services::games::is_running(group.game.id(), cx);
        let sticker = if fx.overlay {
            None
        } else {
            self.sticker(&group, running, cx)
        };
        let info = &self.infos[index];
        let (s, sheen_t) = if fx.hover {
            self.hovers
                .get(&info.id)
                .map(|h| (h.scale.value(now), h.sheen.value(now)))
                .unwrap_or((1.0, 0.0))
        } else {
            (1.0, 0.0)
        };
        let sheen = self
            .grads
            .borrow_mut()
            .sheen(sheen_w, sheen_h, 0.5 + 0.5 * sheen_t);
        let art = self.covers.get(&plan.load_url);
        // the animated cover's frame while it plays (from its first frame
        // each time it starts: the animation is dropped when the hover ends;
        // anim_image wakes the page per frame)
        let playing = (plan.animated
            && !crate::theme::software_rendering()
            && plan.mode != ArtMode::Framed
            && (self.autoplay_animated || (fx.hover && self.hovered == Some(index))))
        .then(|| self.covers.get(&format!("anim:{}", plan.load_url)))
        .flatten()
        .and_then(|art| art.anim.as_ref())
        .map(|anim| (anim.frame(window, cx), 0));
        let mode = if plan.load_url.is_empty() {
            ArtMode::None
        } else {
            plan.mode
        };
        // a drag's source: dimmed, shrunk and gray (the settle shows it whole)
        let source = if fx.settle.is_some() { 0.0 } else { fx.source };
        let (opacity, source_scale) = drag::source_look(source);
        let element = if large {
            let logo = logo_url.and_then(|url| self.covers.get(&url));
            let large_sheen = self.grads.borrow_mut().sheen(sheen_w, sheen_h, 0.5);
            let t = ((s - 1.0) / 0.02).clamp(0.0, 1.0);
            let card = crate::card_large::card_large(
                info,
                slot,
                t,
                sheen_t,
                crate::card_large::LargeArt {
                    mode,
                    hero: art,
                    placeholder,
                    logo,
                    playing,
                },
                &CardCtx {
                    bars: &self.bars,
                    sheen: large_sheen,
                    sticker: sticker.clone(),
                    scale_factor: scale,
                    native_backdrop: self.args.native_backdrop,
                    gray: source,
                    radius: None,
                },
            );
            if source > 0.0005 {
                card.transform(gpui::ElementTransform::scale(
                    source_scale * (1.0 + 0.01 * t),
                ))
            } else {
                card
            }
        } else {
            card(
                index,
                info,
                slot,
                s * source_scale,
                sheen_t,
                CardArt {
                    mode,
                    art,
                    placeholder,
                    playing,
                },
                &CardCtx {
                    bars: &self.bars,
                    sheen,
                    sticker: sticker.clone(),
                    scale_factor: scale,
                    native_backdrop: self.args.native_backdrop,
                    gray: source,
                    radius: fx.overlay.then_some(8.0),
                },
            )
        };
        // Play over the cover under the pointer
        let play = (fx.hover
            && self.hovered == Some(index)
            && !self.dragging()
            && !running
            && crate::services::missing_programs::can_play(&group.game))
        .then(|| {
            let bottom = if info.has_achievements() && !large {
                46.0
            } else {
                8.0
            };
            let button = lead::play_button(
                SharedString::from(format!("card-play:{}", info.id)),
                &group,
                36.0,
                true,
                false,
            );
            // at the cover's bottom, over the caption
            div()
                .absolute()
                .left(px(if large { (w - 160.0) / 2.0 } else { 8.0 }))
                .w(px(if large { 160.0 } else { w - 16.0 }))
                .top(px(h - bottom - 36.0))
                // a press here is the button's: the page opens a game on any
                // release over its cover
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(button)
        });
        let element = element.children(play);
        let element = match fx.settle {
            Some(transform) => element.transform(transform),
            None if source > 0.0005 => element.opacity(opacity).opacity_group(),
            None => element,
        };
        if fx.overlay {
            return (element.into_any_element(), missing);
        }
        // keyed by game: its focus and state follow it when the order moves
        let id = SharedString::from(format!("library-card:{}", self.shown_keys[index]));
        let element = element
            .id(id)
            .map(crate::components::focus::keyboard_button)
            .on_click(open_by_key);
        let element = match caption {
            Some(caption) => div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h + CAPTION_HEIGHT))
                .child(element)
                .child(caption.absolute().left_0().top(px(h + 8.0)))
                .into_any_element(),
            None => element.into_any_element(),
        };
        (element, missing)
    }

    /// The word over a cover, when something is unusual.
    fn sticker(&self, group: &Presentation, running: bool, cx: &gpui::App) -> Option<SharedString> {
        if running {
            return Some(self.shared.tr("library.running_now"));
        }
        if crate::services::missing_programs::is_missing(&group.game) {
            return Some(self.shared.tr("game_page.program_missing"));
        }
        if group.game.is_playable() {
            return None;
        }
        let live = crate::services::downloads::state(cx).and_then(|state| {
            let packet = state.read(cx).last_packet.as_ref()?;
            group
                .members
                .iter()
                .any(|m| m.id() == packet.game_id)
                .then_some(packet.progress)
        });
        if let Some(progress) = live {
            return Some(
                format!(
                    "{} {:.0}%",
                    self.shared.tr("library.downloading"),
                    progress * 100.0
                )
                .into(),
            );
        }
        let status = group.members.iter().find_map(|m| m.download_status());
        Some(self.shared.tr(match status {
            Some("active") => "library.downloading",
            Some("paused") => "game_details.download_paused",
            Some("error") => "sources.download_failed",
            _ => "game_simple.not_installed",
        }))
    }

    fn store_filters(&self) {
        let f = &self.filters;
        let origins: Vec<&str> = f.origins.iter().map(|origin| origin.id()).collect();
        match &f.collection {
            Some(id) => crate::app::storage_set("library-collection", id),
            None => crate::app::storage_remove("library-collection"),
        }
        crate::app::storage_set(
            "library-sources",
            &serde_json::to_string(&origins).unwrap_or_default(),
        );
        crate::app::storage_set(
            "library-installed-only",
            if f.installed_only { "true" } else { "false" },
        );
    }

    /// Filters are active: a collection, where the games came from, or
    /// installed only (the trigger's dot and the menu's Clear filters).
    fn filters_active(&self) -> bool {
        let f = &self.filters;
        f.collection.is_some() || f.installed_only || !f.origins.is_empty()
    }

    /// The Filters menu in the toolbar: collections, where the games
    /// came from, installed only, clear filters.
    fn filters_menu(
        &mut self,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (t, closing) = self.menu_shown(Menu::Filters, now)?;
        let page = self.page_bounds.get()?;
        let anchor = self.filters_trigger.get()?;
        let tr = |k: &str| self.shared.tr(k);
        let width = 280.0;
        let x = f32::from(anchor.origin.x - page.origin.x)
            .min(f32::from(page.size.width) - width - 16.0)
            .max(16.0);
        let y = f32::from(anchor.origin.y + anchor.size.height - page.origin.y) + menu_surface::GAP;
        // it grows from the trigger
        let trigger_mid =
            f32::from(anchor.origin.x - page.origin.x) + f32::from(anchor.size.width) / 2.0;
        let origin = menu_surface::Origin::new((trigger_mid - x) / width, 0.0);
        let f = &self.filters;
        let collections = crate::services::collections::entity(cx)
            .map(|c| c.read(cx).items.clone())
            .unwrap_or_default();
        let filters_active = self.filters_active();

        let label = menu_surface::section_label;
        let separator = menu_surface::separator;
        let highlight = if closing {
            None
        } else {
            self.menu_nav.keys.highlight
        };
        let mut entries: Vec<(SharedString, menu_keys::MenuAction)> = Vec::new();
        // a row of the shared menu: the icon (the check orb takes its place on a
        // chosen row), the label, the count; `i` its place in the menu's items
        // (the highlight)
        let item = |i: usize,
                    id: SharedString,
                    glyph: Option<(&'static str, f32)>,
                    text: SharedString,
                    count: Option<usize>,
                    checked: Option<bool>,
                    _action: bool| {
            let lead = match glyph {
                Some((g, _)) => Lead::Icon(g),
                None => Lead::Blank,
            };
            let mut r = Row::new(text).lead(lead).highlighted(highlight == Some(i));
            if let Some(checked) = checked {
                r = r.checked(checked);
            }
            if let Some(c) = count {
                r = r.trail(Trail::Count(c.to_string().into()));
            }
            menu_surface::row(id, r)
        };
        let favorites = self
            .groups
            .iter()
            .filter(|g| g.game.flag("favorite"))
            .count();
        let hidden_row = (crate::app::api().is_logged_in()
            && (!self.hidden.is_empty() || self.hidden_selected()))
        .then(|| {
            let i = 2;
            item(
                i,
                "collection-hidden".into(),
                Some(("lock-16", 16.)),
                tr("library.hidden_games"),
                Some(self.hidden.len()),
                Some(self.hidden_selected()),
                false,
            )
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(i, *h, cx)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.select_collection(Some(data::HIDDEN_COLLECTION_ID.to_string()), cx)
            }))
            .into_any_element()
        });
        entries.push((
            menu_keys::with_count(&tr("library.all_games"), None),
            menu_keys::MenuAction::Collection(None),
        ));
        entries.push((
            menu_keys::with_count(&tr("library.favorites"), Some(favorites)),
            menu_keys::MenuAction::Collection(Some(data::FAVORITES_COLLECTION_ID.to_string())),
        ));
        if hidden_row.is_some() {
            entries.push((
                menu_keys::with_count(&tr("library.hidden_games"), Some(self.hidden.len())),
                menu_keys::MenuAction::Collection(Some(data::HIDDEN_COLLECTION_ID.to_string())),
            ));
        }
        let mut collection_rows: Vec<gpui::AnyElement> = vec![
            item(
                0,
                "collection-all".into(),
                None,
                tr("library.all_games"),
                None,
                Some(f.collection.is_none()),
                false,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| this.menu_hover(0, *h, cx)))
            .on_click(cx.listener(|this, _, _, cx| this.select_collection(None, cx)))
            .into_any_element(),
            item(
                1,
                "collection-favorites".into(),
                Some(("heart", 16.)),
                tr("library.favorites"),
                Some(favorites),
                Some(f.collection.as_deref() == Some(data::FAVORITES_COLLECTION_ID)),
                false,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| this.menu_hover(1, *h, cx)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.select_collection(Some(data::FAVORITES_COLLECTION_ID.to_string()), cx)
            }))
            .into_any_element(),
        ];
        collection_rows.extend(hidden_row);
        for (id, name) in collections {
            let count = self
                .groups
                .iter()
                .filter(|g| g.game.collection_ids().iter().any(|c| *c == id))
                .count();
            let checked = f.collection.as_deref() == Some(id.as_str());
            let i = entries.len();
            entries.push((
                menu_keys::with_count(&name, Some(count)),
                menu_keys::MenuAction::Collection(Some(id.clone())),
            ));
            collection_rows.push(
                item(
                    i,
                    SharedString::from(format!("collection-{id}")),
                    Some(("file-directory", 16.)),
                    name.clone().into(),
                    Some(count),
                    Some(checked),
                    false,
                )
                .on_mouse_down(gpui::MouseButton::Right, {
                    let (id, name) = (id.clone(), name.clone());
                    move |ev: &gpui::MouseDownEvent, _, cx: &mut gpui::App| {
                        cx.stop_propagation();
                        crate::services::collection_modals::open_context_menu(
                            &id,
                            &name,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            None,
                            cx,
                        );
                    }
                })
                .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(i, *h, cx)))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.select_collection(Some(id.clone()), cx)),
                )
                .into_any_element(),
            );
        }
        let collections_range = 0..entries.len();
        // the collections: six rows, then it scrolls
        let collection_list = menu_surface::scroll_list(
            "collections-scroll",
            div()
                .id("collections-list")
                .max_h(px(6. * menu_surface::ROW_HEIGHT))
                .flex()
                .flex_col()
                .children(collection_rows),
            Some(&self.menu_nav.collections),
            window,
            cx,
        );
        let create_at = entries.len();
        // a collection needs an account
        let collections = hydra_core::config::ONLINE_SERVICES;
        if collections {
            entries.push((
                tr("sidebar.create_collection"),
                menu_keys::MenuAction::CreateCollection,
            ));
        }
        let create = item(
            create_at,
            "collection-create".into(),
            Some(("plus", 16.)),
            tr("sidebar.create_collection"),
            None,
            None,
            true,
        )
        .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(create_at, *h, cx)))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.run_menu_action(menu_keys::MenuAction::CreateCollection, window, cx)
        }));
        let origins: Vec<gpui::AnyElement> = data::Origin::ALL
            .into_iter()
            .map(|origin| {
                let glyph = match origin {
                    data::Origin::Store => "apps",
                    data::Origin::Download => "download",
                    data::Origin::Other => "file-directory",
                };
                let count = self
                    .groups
                    .iter()
                    .filter(|g| data::origin(g, &self.stores) == origin)
                    .count();
                let text = tr(&format!("library.from_{}", origin.id()));
                let i = entries.len();
                entries.push((
                    menu_keys::with_count(&text, Some(count)),
                    menu_keys::MenuAction::Origin(origin),
                ));
                item(
                    i,
                    SharedString::from(format!("origin-{}", origin.id())),
                    Some((glyph, 16.)),
                    text,
                    Some(count),
                    Some(f.origins.contains(&origin)),
                    false,
                )
                .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(i, *h, cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_menu_action(menu_keys::MenuAction::Origin(origin), window, cx)
                }))
                .into_any_element()
            })
            .collect();
        // the Show installed only switch
        let installed = f.installed_only;
        let switch_at = entries.len();
        entries.push((
            tr("library.show_installed_only"),
            menu_keys::MenuAction::InstalledOnly,
        ));
        let switch = div()
            .id("installed-only")
            .flex_none()
            .min_h(px(menu_surface::ROW_HEIGHT))
            .py(px(SWITCH_ROW_PADDING_Y))
            .px(px(menu_surface::ROW_PADDING))
            .rounded(px(menu_surface::ROW_RADIUS))
            .flex()
            .items_center()
            .gap(px(menu_surface::ROW_GAP))
            .when(highlight == Some(switch_at), |d| {
                d.bg(menu_surface::highlight())
            })
            .hover(|s| s.bg(menu_surface::highlight()))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.menu_hover(switch_at, *h, cx)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.run_menu_action(menu_keys::MenuAction::InstalledOnly, window, cx)
            }))
            // in line with the other rows' labels
            .child(div().size(px(menu_surface::ICON_SIZE)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(SWITCH_LABEL_LINE_HEIGHT))
                    .text_size(px(menu_surface::TEXT_SIZE))
                    .text_color(hex(if highlight == Some(switch_at) {
                        theme::MUTED
                    } else {
                        theme::BODY
                    }))
                    .child(tr("library.show_installed_only")),
            )
            .child(
                div()
                    .id("installed-track")
                    .flex_none()
                    .relative()
                    .w(px(32.))
                    .h(px(18.))
                    .rounded(px(4.))
                    .bg(if installed {
                        hex(theme::MUTED)
                    } else {
                        white(0.15)
                    })
                    .transitions(|t| t.bg(millis(150).with_easing(ease)))
                    .child(
                        div()
                            .id("installed-thumb")
                            .absolute()
                            .top(px(2.))
                            .left(px(if installed { 16. } else { 2. }))
                            .size(px(14.))
                            .rounded(px(crate::components::key::CORNER))
                            .bg(if installed {
                                hex(theme::DARK_BACKGROUND)
                            } else {
                                hex(theme::MUTED)
                            })
                            .transitions(|t| {
                                t.left(millis(150).with_easing(ease))
                                    .bg(millis(150).with_easing(ease))
                            }),
                    ),
            );
        let clear_at = entries.len();
        if filters_active {
            entries.push((
                tr("library.clear_filters"),
                menu_keys::MenuAction::ClearFilters,
            ));
        }
        if !closing {
            self.menu_nav.entries = entries;
            self.menu_nav.disabled.clear();
            self.menu_nav.collections_range = collections_range;
        }
        let body = menu_surface::surface("filters-menu", t, closing, origin)
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width));
        let body = if closing {
            body
        } else {
            menu_keys::menu_root(body, &self.menu_nav.focus, cx)
                .occlude()
                // a press inside the collection context menu or a modal's box keeps
                // the menu open. Both stop the press in the bubble phase before it
                // gets here (they draw above the page). A modal's backdrop stops it
                // too, yet closes the menu: the capture phase notes the backdrop's
                // press count and checks it once the press is done.
                .on_mouse_down_all({
                    let page = cx.entity().downgrade();
                    move |ev: &MouseDownEvent, phase, hitbox: &gpui::Hitbox, window, cx| {
                        if hitbox.contains(&ev.position) || anchor.contains(&ev.position) {
                            return;
                        }
                        if phase == gpui::DispatchPhase::Capture {
                            let before = crate::components::modal::backdrop_presses(cx);
                            let page = page.clone();
                            window.defer(cx, move |window, cx| {
                                if crate::components::modal::backdrop_presses(cx) != before {
                                    let _ = page
                                        .update(cx, |this, cx| this.close_menu(false, window, cx));
                                }
                            });
                            return;
                        }
                        let _ = page.update(cx, |this, cx| this.close_menu(false, window, cx));
                    }
                })
        };
        let body = body
            .child(label(tr("library.collections")))
            .child(collection_list)
            .when(collections, |d| d.child(create))
            .child(separator())
            .child(label(tr("library.from")))
            .children(origins)
            .child(separator())
            .child(switch)
            .when(filters_active, |d| {
                d.child(separator()).child(
                    item(
                        clear_at,
                        "clear-filters".into(),
                        None,
                        tr("library.clear_filters"),
                        None,
                        None,
                        true,
                    )
                    .on_hover(
                        cx.listener(move |this, h: &bool, _, cx| this.menu_hover(clear_at, *h, cx)),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_menu_action(menu_keys::MenuAction::ClearFilters, window, cx)
                    })),
                )
            });
        Some(
            body.when(closing, |d| d.child(menu_surface::fading_cover()))
                .into_any_element(),
        )
    }

    /// A deleted collection that was selected is left.
    pub fn on_collection_deleted(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.filters.collection.as_deref() == Some(id) {
            self.select_collection(None, cx);
        }
    }

    fn select_collection(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.filters.collection = id;
        self.filters_changed(true, true);
        cx.notify();
    }
}

/// The scrollbar: 9px, track rgba(0,0,0,.2) on #0d0d0d, thumb
/// rgba(255,255,255,.15), min 32px.
fn scrollbar(track: f32, content: f32, viewport: f32, offset: f32, max: f32) -> impl IntoElement {
    let thumb_h = if content <= 0.0 {
        track
    } else {
        (track * viewport / content).max(32.0)
    };
    let y = if max <= 0.0 {
        0.0
    } else {
        (track - thumb_h) * (offset / max).clamp(0.0, 1.0)
    };
    div()
        .absolute()
        .top_0()
        .right_0()
        .w(px(9.))
        .h(px(track))
        .bg(hex(theme::DARK_BACKGROUND))
        .child(div().absolute().inset_0().bg(black(0.2)))
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(y))
                .w(px(9.))
                .h(px(thumb_h))
                .rounded(px(24.))
                .bg(white(0.15)),
        )
}
