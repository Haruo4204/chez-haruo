//! Discover: every game on Steam, to look through by genre, order, rating
//! and year, with what each one is about. The user's own sources are only
//! where a game is installed from: a row says when they have it. A row opens
//! the game's page, where it is installed from.

mod filters;
mod find;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, InteractiveElement, IntoElement,
    MotionDurationExt, ParentElement, Render, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, canvas, div, img, millis, prelude::*, px,
    relative, svg,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_core::store_catalogue::{self as store, Sort, StoreGame};
use hydra_media::images::{self as media, Op};

use crate::app::{self, i18n, tr, tr_with};
use crate::assets::icon;
use crate::components::checkbox::checkbox;
use crate::components::select::{Select, SelectOption};
use crate::components::side_panel::{self, SidePanel};
use crate::components::text_field::text_state;
use crate::components::{ButtonTheme, ScrollArea, button, focus, key, panel, toast, tooltip};
use crate::nav::{GameRoute, NavEvent};
use crate::palette;
use crate::theme::{self, ease, hex, white};
use crate::ui_thread;
use filters::{Chosen, Filters};
use find::{About, Listed, Owned};

const DEBOUNCE: Duration = Duration::from_millis(350);
/// A genre takes two presses to hide.
const PRESSED: Duration = Duration::from_millis(450);
const GAP: f32 = 20.0;
const PADDING: f32 = 32.0;
const MAX_WIDTH: f32 = 1500.0;
const CORNER: f32 = 8.0;
/// A row's picture, in Steam's own shape (460 x 215).
const PICTURE: (f32, f32) = (300.0, 140.0);
const ROW: f32 = 164.0;
const ROW_GAP: f32 = 12.0;
const HEADING: f32 = 78.0;
/// Rows drawn beyond what is seen, and pictures kept.
const BEYOND: f32 = 600.0;
const KEPT_PICTURES: usize = 60;
/// The genres shown before "More genres".
const FIRST_GENRES: usize = 10;

#[derive(Default)]
enum Load {
    #[default]
    Waiting,
    Failed,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    All,
    ForYou,
    Awards,
    Saved,
}

impl View {
    const ALL: [(View, &str, &str); 4] = [
        (View::All, "all", "discover.all"),
        (View::ForYou, "for_you", "discover.for_you"),
        (View::Awards, "awards", "discover.awards"),
        (View::Saved, "saved", "discover.want_to_play"),
    ];

    fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|v| v.0 == self)
            .map_or("all", |v| v.1)
    }
}

enum Item {
    Heading(SharedString, Option<SharedString>),
    Game(Listed),
}

impl Item {
    fn height(&self) -> f32 {
        match self {
            Item::Heading(..) => HEADING,
            Item::Game(_) => ROW + ROW_GAP,
        }
    }
}

/// What a worker found.
#[derive(Default)]
struct Found {
    games: Vec<Listed>,
    /// In the views with headings.
    groups: Vec<find::Group>,
    /// Steam's own list: where it goes on, how long it is, whether it ended.
    list: Option<(u64, u64, bool)>,
}

pub struct DiscoverPage {
    scroll: ScrollArea,
    /// The search and the filters, on the right.
    panel: SidePanel,
    field: Entity<EditableTextState>,
    query: String,
    view: View,
    filters: Filters,
    load: Load,
    items: Vec<Item>,
    /// Steam's list: where the next press goes on, its length, its end.
    list: Option<(u64, u64, bool)>,
    loading_more: bool,
    more_failed: bool,
    surprising: bool,
    owned: Owned,
    /// The sources that are on, to look again when they change.
    sources: Vec<String>,
    saved: HashSet<u64>,
    names: HashMap<u32, String>,
    all_genres: bool,
    selects: [Select; 4],
    /// Bumped per question: an older one's answer is dropped.
    asked: u64,
    debounce: Option<Task<()>>,
    images: HashMap<u64, Option<Arc<RenderImage>>>,
    /// Where the rows start in the scrolled content (last frame).
    rows_top: Rc<Cell<f32>>,
    want_focus: bool,
    _typed: gpui::Subscription,
}

impl EventEmitter<NavEvent> for DiscoverPage {}

impl DiscoverPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let field = text_state(cx);
        let typed = cx.subscribe(&field, |page: &mut Self, field, _: &TextChanged, cx| {
            let query = field.read(cx).as_str().trim().to_string();
            page.set_query(query, cx);
        });
        let mut page = DiscoverPage {
            scroll: ScrollArea::new().with_end_space(),
            panel: SidePanel::default(),
            field,
            query: String::new(),
            view: View::All,
            filters: Filters::kept(),
            load: Load::Waiting,
            items: Vec::new(),
            list: None,
            loading_more: false,
            more_failed: false,
            surprising: false,
            owned: Owned::read(),
            sources: sources_on(),
            saved: HashSet::new(),
            names: HashMap::new(),
            all_genres: false,
            selects: Default::default(),
            asked: 0,
            debounce: None,
            images: HashMap::new(),
            rows_top: Rc::new(Cell::new(600.0)),
            want_focus: true,
            _typed: typed,
        };
        page.read_saved();
        page.ask(Duration::ZERO, cx);
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "discover-genres",
            || store::tag_names(&app::db()),
            move |names, cx| {
                let _ = weak.update(cx, |page, cx| {
                    page.names = names;
                    cx.notify();
                });
            },
        );
        page
    }

    /// The page is shown again, where it was left. What couldn't be loaded
    /// is asked again.
    pub fn on_enter(&mut self, cx: &mut Context<Self>) {
        self.want_focus = true;
        self.panel.leave();
        self.owned = Owned::read();
        let saved = self.saved.clone();
        self.read_saved();
        let sources = sources_on();
        let changed = std::mem::replace(&mut self.sources, sources) != self.sources;
        if changed
            || matches!(self.load, Load::Failed)
            || (self.view == View::Saved && self.saved != saved)
        {
            self.ask(Duration::ZERO, cx);
        }
        cx.notify();
    }

    /// "Install a game" while the page is open: back to its search.
    pub fn to_top(&mut self, cx: &mut Context<Self>) {
        self.scroll.reset();
        self.on_enter(cx);
    }

    pub fn release(&mut self, window: &mut Window) {
        for (_, image) in self.images.drain() {
            if let Some(image) = image {
                let _ = window.drop_image(image);
            }
        }
    }

    fn read_saved(&mut self) {
        self.saved = store::saved(&app::db())
            .iter()
            .map(|game| game.id)
            .collect();
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.emplace("", cx));
        self.set_query(String::new(), cx);
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.query != query {
            self.query = query;
            self.ask(DEBOUNCE, cx);
        }
    }

    fn set_view(&mut self, id: &str, cx: &mut Context<Self>) {
        let view = View::ALL
            .iter()
            .find(|v| v.1 == id)
            .map_or(View::All, |v| v.0);
        if self.view == view && self.query.is_empty() {
            return;
        }
        self.view = view;
        if self.query.is_empty() {
            self.ask(Duration::ZERO, cx);
        } else {
            self.clear_search(cx);
        }
    }

    /// Changes what is chosen and looks again.
    fn choose(
        &mut self,
        wait: Duration,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Filters),
    ) {
        let was = self.filters.clone();
        change(&mut self.filters);
        if self.filters != was {
            self.filters.keep();
            self.ask(wait, cx);
        }
    }

    /// Looks for the games of the view or the search, from their start.
    fn ask(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.asked += 1;
        self.load = Load::Waiting;
        self.items.clear();
        self.list = None;
        self.loading_more = false;
        self.more_failed = false;
        self.debounce = None;
        cx.notify();
        if wait.is_zero() {
            self.look(cx);
            return;
        }
        self.debounce = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(wait).await;
            let _ = page.update(cx, |page, cx| page.look(cx));
        }));
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        if self.no_sources() {
            self.load = Load::Done;
            cx.notify();
            return;
        }
        let (query, view, filters) = (self.query.clone(), self.view, self.filters.clone());
        let owned = self.owned.clone();
        let played = if view == View::ForYou {
            find::most_played()
        } else {
            Vec::new()
        };
        let work = move || -> Result<Found, String> {
            let games = |games: Vec<Listed>| Found {
                games,
                ..Default::default()
            };
            if !query.is_empty() {
                return find::by_name(&query, &filters, &owned).map(games);
            }
            let groups = match view {
                View::All => {
                    let more = find::more(&filters, &owned, 0)?;
                    let list = Some((more.next, more.total, more.ended));
                    return Ok(Found {
                        list,
                        ..games(more.games)
                    });
                }
                View::Saved => return Ok(games(find::saved(&filters, &owned))),
                View::ForYou => find::for_you(&played, &filters, &owned)?,
                View::Awards => find::awards(&filters, &owned)?,
            };
            Ok(Found {
                groups,
                ..Default::default()
            })
        };
        self.start(work, cx, |page, found| {
            match found {
                Ok(found) => {
                    // the headings' words are only read on this thread
                    let groups = found.groups.into_iter().flat_map(grouped);
                    let games = found.games.into_iter().map(Item::Game);
                    page.items = groups.chain(games).collect();
                    page.list = found.list;
                    page.load = Load::Done;
                }
                Err(error) => {
                    log::warn!("[discover] {error}");
                    page.load = Load::Failed;
                }
            };
        });
    }

    /// Only the games of the sources are wanted, and there are none.
    fn no_sources(&self) -> bool {
        self.filters.in_sources && self.sources.is_empty()
    }

    /// Goes on in Steam's list.
    fn look_on(&mut self, cx: &mut Context<Self>) {
        let Some((start, _, false)) = self.list.filter(|_| !self.loading_more) else {
            return;
        };
        self.loading_more = true;
        self.more_failed = false;
        cx.notify();
        let (filters, owned) = (self.filters.clone(), self.owned.clone());
        self.start(
            move || find::more(&filters, &owned, start),
            cx,
            |page, more| {
                page.loading_more = false;
                match more {
                    Ok(more) => {
                        // the list moves while it is read
                        let have: HashSet<u64> = page
                            .items
                            .iter()
                            .filter_map(|item| match item {
                                Item::Game(listed) => Some(listed.game.id),
                                Item::Heading(..) => None,
                            })
                            .collect();
                        let new = more.games.into_iter();
                        let new = new.filter(|listed| !have.contains(&listed.game.id));
                        page.items.extend(new.map(Item::Game));
                        page.list = Some((more.next, more.total, more.ended));
                    }
                    Err(error) => {
                        log::warn!("[discover] {error}");
                        page.more_failed = true;
                    }
                }
            },
        );
    }

    /// Runs `work`; its answer is dropped when something else was asked.
    fn start<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        let (asked, weak) = (self.asked, cx.entity().downgrade());
        ui_thread::spawn("discover", work, move |found, cx| {
            let _ = weak.update(cx, |page, cx| {
                if page.asked == asked {
                    done(page, found);
                    cx.notify();
                }
            });
        });
    }

    fn surprise(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.surprising, true) {
            return;
        }
        cx.notify();
        let (filters, owned) = (self.filters.clone(), self.owned.clone());
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "discover-surprise",
            move || find::surprise(&filters, &owned),
            move |found, cx| {
                let _ = weak.update(cx, |page, cx| {
                    page.surprising = false;
                    cx.notify();
                    match found {
                        Ok(Some(game)) => cx.emit(NavEvent::Navigate(path(&game))),
                        Ok(None) => toast::warning(tr("discover.no_surprise"), cx),
                        Err(error) => {
                            log::warn!("[discover] surprise: {error}");
                            toast::error(tr("discover.failed"), cx);
                        }
                    }
                });
            },
        );
    }

    fn save(&mut self, game: &StoreGame, cx: &mut Context<Self>) {
        let on = !self.saved.contains(&game.id);
        store::save(&app::db(), game, on);
        if on {
            self.saved.insert(game.id);
        } else {
            self.saved.remove(&game.id);
        }
        cx.notify();
    }

    fn picture(&mut self, game: &StoreGame, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.images.get(&game.id) {
            return image.clone();
        }
        self.images.insert(game.id, None);
        let id = game.id;
        let usual = format!(
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/header.jpg"
        );
        let urls = game.picture.clone().into_iter().chain([usual]);
        let scale = app::scale();
        let op = Op::Cover {
            width: (PICTURE.0 * scale).ceil() as u32,
            height: (PICTURE.1 * scale).ceil() as u32,
        };
        let page = cx.entity().downgrade();
        app::loader().run(move |http| {
            let decoded = urls.into_iter().find_map(|url| {
                let source: media::Source = url.into();
                media::fetch(http, &source).and_then(|bytes| media::open_bytes(&bytes))
            });
            let Some(decoded) = decoded else { return };
            let pixels = media::to_pixels(decoded, op);
            let frame = ::image::Frame::new(pixels.into_bgra());
            let image = Arc::new(RenderImage::new(vec![frame]));
            ui_thread::invoke(move |cx| {
                let _ = page.update(cx, |page, cx| {
                    // scrolled past meanwhile, or read twice
                    if let Some(none @ None) = page.images.get_mut(&id) {
                        *none = Some(image);
                        cx.notify();
                    }
                });
            });
        });
        None
    }

    // ---- the rows ------------------------------------------------------------

    /// The rows in sight, with the space of the others over and under them.
    fn rows(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let seen = self.scroll.offset(Instant::now()) - self.rows_top.get();
        let end = seen + self.scroll.viewport_height().max(600.0) + BEYOND;
        let seen = seen - BEYOND;
        let (mut over, mut under, mut y) = (0.0, 0.0, 0.0);
        let mut shown = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            let height = item.height();
            if y + height < seen {
                over += height;
            } else if y > end {
                under += height;
            } else {
                shown.push(index);
            }
            y += height;
        }
        let mut rows = Vec::new();
        let mut ids = HashSet::new();
        for index in shown {
            let row = match &self.items[index] {
                Item::Heading(title, note) => heading_row(title.clone(), note.clone()),
                Item::Game(listed) => {
                    let listed = listed.clone();
                    ids.insert(listed.game.id);
                    self.row(index, &listed, width, cx)
                }
            };
            rows.push(row);
        }
        if self.images.len() > KEPT_PICTURES {
            let gone: Vec<u64> = self
                .images
                .keys()
                .copied()
                .filter(|id| !ids.contains(id))
                .collect();
            for id in gone {
                if let Some(Some(image)) = self.images.remove(&id) {
                    let _ = window.drop_image(image);
                }
            }
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().h(px(over)).flex_none())
            .children(rows)
            .child(div().h(px(under)).flex_none())
            .into_any_element()
    }

    fn row(
        &mut self,
        index: usize,
        listed: &Listed,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let game = listed.game.clone();
        let picture = self.picture(&game, cx);
        let open = path(&game);
        let saved = self.saved.contains(&game.id);
        let owned = self.owned.has(&game);
        let genres: Vec<&str> = game
            .tags
            .iter()
            .filter_map(|tag| self.names.get(tag))
            .map(String::as_str)
            .take(if width < 900.0 { 3 } else { 5 })
            .collect();
        let mark = |glyph: &'static str, text: SharedString, color: gpui::Rgba| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.))
                .text_size(px(theme::HINT_SIZE))
                .text_color(color)
                .child(svg().path(icon(glyph)).size(px(13.)).text_color(color))
                .child(text)
        };
        let marks = div()
            .flex()
            .items_center()
            .gap(px(18.))
            .when(listed.winner, |d| {
                d.child(mark("trophy", tr("discover.winner"), hex(theme::WARNING)))
            })
            .when(owned, |d| {
                d.child(mark(
                    "check",
                    tr("discover.in_library"),
                    hex(theme::WARNING),
                ))
            })
            .when(listed.in_sources, |d| {
                d.child(mark(
                    "download",
                    tr("sources.in_sources"),
                    palette::accent(),
                ))
            });
        let rating = match game.rating {
            Some(rating) => {
                let liked = i18n().format_number(game.reviews as f64);
                let tip = tr_with(
                    "discover.liked_by",
                    &[
                        ("percent", i64::from(rating).into()),
                        ("count", liked.into()),
                    ],
                );
                let score = div()
                    .id(("rating", index))
                    .relative()
                    // (the pixel font's 5 and 8 look the same in a percentage)
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(hex(theme::MUTED))
                    .child(format!("{rating}%"));
                tooltip::attach(
                    score,
                    format!("rating-{}", game.id),
                    tip,
                    tooltip::Place::Top,
                )
                .into_any_element()
            }
            None => div()
                .text_size(px(theme::HINT_SIZE))
                .text_color(hex(theme::SUBTLE))
                .child(tr("discover.no_rating"))
                .into_any_element(),
        };
        let keep = {
            let game = game.clone();
            button(("save", index), ButtonTheme::Outline)
                .small(true)
                .glyph(if saved { "check" } else { "plus" }, 12.)
                .label(tr(if saved {
                    "discover.saved"
                } else {
                    "discover.save"
                }))
                .on_click(cx.listener(move |page: &mut Self, _, _, cx| {
                    // not the row's own click under it
                    cx.stop_propagation();
                    page.save(&game, cx);
                }))
        };
        div()
            .h(px(ROW + ROW_GAP))
            .flex_none()
            .child(
                div()
                    .id(("game", index))
                    .group("discover-row")
                    .w_full()
                    .h(px(ROW))
                    .p(px(12.))
                    .flex()
                    .gap(px(20.))
                    .rounded(px(CORNER))
                    .bg(hex(theme::DARK_BACKGROUND))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::mix(hex(theme::DARK_BACKGROUND), white(1.0), 0.05)))
                    .map(focus::keyboard_button)
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(NavEvent::Navigate(open.clone()))),
                    )
                    .child(
                        div()
                            .w(px(PICTURE.0))
                            .h(px(PICTURE.1))
                            .flex_none()
                            .rounded(px(CORNER))
                            .overflow_hidden()
                            .bg(white(0.05))
                            .flex()
                            .items_center()
                            .justify_center()
                            .map(|d| match picture {
                                Some(image) => d.child(
                                    img(image)
                                        .size_full()
                                        .rounded(px(CORNER))
                                        .object_fit(gpui::ObjectFit::Cover),
                                ),
                                None => d.child(
                                    svg()
                                        .path(icon("gamepad-2"))
                                        .size(px(32.))
                                        .text_color(hex(theme::SUBTLE)),
                                ),
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(game.title.clone()),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(theme::HINT_SIZE))
                                    .text_color(palette::accent())
                                    .child(genres.join("  \u{b7}  ")),
                            )
                            .child(
                                div()
                                    .mt(px(8.))
                                    .text_size(px(theme::HINT_SIZE))
                                    .text_color(hex(theme::BODY))
                                    .line_clamp(2)
                                    .text_ellipsis()
                                    .child(one_line(&game.about)),
                            )
                            .child(div().flex_1())
                            .child(marks),
                    )
                    .child(
                        div()
                            .w(px(104.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(2.))
                            .child(rating)
                            .children(game.year().map(|year| {
                                div()
                                    .text_size(px(theme::HINT_SIZE))
                                    .text_color(hex(theme::BODY))
                                    .child(year.to_string())
                            }))
                            .child(div().flex_1())
                            .child(keep),
                    ),
            )
            .into_any_element()
    }

    // ---- what is chosen ------------------------------------------------------

    fn genre_key(&self, genre: u32, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.filters.chosen(genre);
        let fill = match chosen {
            Chosen::With => key::main(),
            _ => key::plain(),
        };
        let ink = match chosen {
            Chosen::Without => hex(theme::SUBTLE),
            _ => key::ink(fill),
        };
        let el = div()
            .id(("genre", genre as usize))
            .h(px(34.))
            .px(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .text_size(px(theme::HINT_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .cursor_pointer();
        key::key_with(el, fill, 3.0)
            .map(focus::keyboard_button)
            .on_click(cx.listener(move |page: &mut Self, _, _, cx| {
                page.choose(PRESSED, cx, |filters| filters.press(genre))
            }))
            .when(chosen != Chosen::No, |d| {
                let glyph = if chosen == Chosen::With { "check" } else { "x" };
                d.child(svg().path(icon(glyph)).size(px(11.)).text_color(ink))
            })
            .child(
                div()
                    .when(chosen == Chosen::Without, |d| d.line_through())
                    .child(name.to_string()),
            )
            .into_any_element()
    }

    fn genres(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = if self.all_genres {
            store::GENRES.len()
        } else {
            FIRST_GENRES
        };
        let genres: Vec<AnyElement> = store::GENRES
            .iter()
            .enumerate()
            // a chosen one stays in sight
            .filter(|(i, (id, _))| *i < shown || self.filters.chosen(*id) != Chosen::No)
            .map(|(_, (id, name))| self.genre_key(*id, name, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div().flex().flex_wrap().gap(px(8.)).children(genres).child(
                    button("discover-genres", ButtonTheme::Outline)
                        .small(true)
                        .label(tr(if self.all_genres {
                            "discover.fewer_genres"
                        } else {
                            "discover.more_genres"
                        }))
                        .on_click(cx.listener(|page: &mut Self, _, _, cx| {
                            page.all_genres = !page.all_genres;
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .text_size(px(theme::HINT_SIZE))
                    .text_color(hex(theme::SUBTLE))
                    .child(tr("discover.genres_hint")),
            )
            .into_any_element()
    }

    fn tools(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let options = |list: &[(&'static str, &str)]| -> Vec<SelectOption> {
            list.iter()
                .map(|(value, text)| SelectOption::new(*value, tr(text)))
                .collect()
        };
        let boxed = |label: &str, select: AnyElement| side_panel::section(tr(label), select);
        // the other views have an order of their own
        let sort = (self.view == View::All && self.query.is_empty()).then(|| {
            let value = match self.filters.sort {
                Sort::Popular => "popular",
                Sort::Best => "best",
                Sort::Newest => "newest",
                Sort::Name => "name",
            };
            let select = self.selects[0].render(
                "discover-sort",
                &options(&[
                    ("popular", "discover.sort_popular"),
                    ("best", "discover.sort_best"),
                    ("newest", "discover.sort_newest"),
                    ("name", "discover.sort_name"),
                ]),
                value,
                true,
                window,
                cx,
                |page: &mut Self| &mut page.selects[0],
                |page: &mut Self, value, _, cx| {
                    page.choose(Duration::ZERO, cx, |filters| {
                        filters.sort = match value.as_ref() {
                            "best" => Sort::Best,
                            "newest" => Sort::Newest,
                            "name" => Sort::Name,
                            _ => Sort::Popular,
                        }
                    })
                },
            );
            boxed("discover.sort", select)
        });
        let players = self.selects[1].render(
            "discover-players",
            &options(&[
                ("0", "discover.any"),
                ("4182", "discover.solo"),
                ("1685", "discover.co_op"),
                ("3859", "discover.multiplayer"),
            ]),
            &self.filters.players.unwrap_or(0).to_string(),
            true,
            window,
            cx,
            |page: &mut Self| &mut page.selects[1],
            |page: &mut Self, value, _, cx| {
                page.choose(Duration::ZERO, cx, |filters| {
                    filters.players = value.parse().ok().filter(|tag| *tag > 0)
                })
            },
        );
        let mut ratings = options(&[("0", "discover.any")]);
        ratings.extend(["70", "80", "90", "95"].map(|percent| {
            let text = tr_with("discover.at_least", &[("percent", percent.into())]);
            SelectOption::new(percent, text)
        }));
        let rating = self.selects[2].render(
            "discover-rating",
            &ratings,
            &self.filters.rating.to_string(),
            true,
            window,
            cx,
            |page: &mut Self| &mut page.selects[2],
            |page: &mut Self, value, _, cx| {
                page.choose(Duration::ZERO, cx, |filters| {
                    filters.rating = value.parse().unwrap_or(0)
                })
            },
        );
        let years = self.selects[3].render(
            "discover-years",
            &options(&[
                ("0", "discover.any_time"),
                ("1", "discover.last_year"),
                ("3", "discover.last_3"),
                ("5", "discover.last_5"),
                ("10", "discover.last_10"),
            ]),
            &self.filters.years.to_string(),
            true,
            window,
            cx,
            |page: &mut Self| &mut page.selects[3],
            |page: &mut Self, value, _, cx| {
                page.choose(Duration::ZERO, cx, |filters| {
                    filters.years = value.parse().unwrap_or(0)
                })
            },
        );
        let checks = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                checkbox(
                    "discover-in-sources",
                    self.filters.in_sources,
                    tr("discover.only_sources"),
                    false,
                )
                .on_click(cx.listener(|page: &mut Self, _, _, cx| {
                    page.choose(Duration::ZERO, cx, |f| f.in_sources = !f.in_sources)
                })),
            )
            .child(
                checkbox(
                    "discover-hide-owned",
                    self.filters.hide_owned,
                    tr("discover.hide_owned"),
                    false,
                )
                .on_click(cx.listener(|page: &mut Self, _, _, cx| {
                    page.choose(Duration::ZERO, cx, |f| f.hide_owned = !f.hide_owned)
                })),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .children(sort)
            .child(side_panel::section(tr("discover.genres"), self.genres(cx)))
            .child(boxed("discover.players", players))
            .child(boxed("discover.rating", rating))
            .child(boxed("discover.released", years))
            .child(checks)
            .into_any_element()
    }

    /// What the panel on the right holds.
    fn side(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = side_panel::search(
            "discover-search",
            &self.field,
            tr("discover.search"),
            cx,
            |page: &mut Self| &mut page.panel,
            Self::clear_search,
        );
        let clear = button("discover-clear-all", ButtonTheme::Outline)
            .disabled(!self.filters.any())
            .label(tr("discover.clear_all"))
            .on_click(cx.listener(|page: &mut Self, _, _, cx| {
                page.choose(Duration::ZERO, cx, Filters::clear)
            }));
        let surprise = tooltip::attach(
            button("discover-surprise", ButtonTheme::Primary)
                .disabled(self.surprising)
                .label(tr("discover.surprise"))
                .on_click(cx.listener(|page: &mut Self, _, _, cx| page.surprise(cx)))
                .relative(),
            "discover-surprise",
            tr("discover.surprise_hint"),
            tooltip::Place::Top,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(search)
            .child(self.tools(window, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(clear)
                    .child(surprise),
            )
            .into_any_element()
    }

    /// An open list would stay behind when what is under it moves.
    fn close_lists(&mut self) {
        for select in &mut self.selects {
            select.close();
        }
    }

    /// What is chosen, each to take off again.
    fn chosen(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        type Drop = Box<dyn Fn(&mut Filters)>;
        let filters = &self.filters;
        if !filters.any() {
            return None;
        }
        let name = |tag: &u32| {
            store::GENRES
                .iter()
                .find(|(id, _)| id == tag)
                .map_or_else(String::new, |(_, name)| name.to_string())
        };
        let mut labels: Vec<(SharedString, Drop)> = Vec::new();
        for tag in filters.with.iter().copied() {
            let drop: Drop = Box::new(move |f| f.drop_genre(tag));
            labels.push((name(&tag).into(), drop));
        }
        for tag in filters.without.iter().copied() {
            let text = tr_with("discover.no_genre", &[("genre", name(&tag).into())]);
            labels.push((text, Box::new(move |f| f.drop_genre(tag))));
        }
        if let Some(players) = filters.players {
            let text = tr(match players {
                store::SOLO => "discover.solo",
                store::CO_OP => "discover.co_op",
                _ => "discover.multiplayer",
            });
            labels.push((text, Box::new(|f| f.players = None)));
        }
        if filters.rating > 0 {
            let percent = filters.rating.to_string();
            let text = tr_with("discover.at_least", &[("percent", percent.into())]);
            labels.push((text, Box::new(|f| f.rating = 0)));
        }
        if filters.years > 0 {
            let text = tr(match filters.years {
                1 => "discover.last_year",
                3 => "discover.last_3",
                5 => "discover.last_5",
                _ => "discover.last_10",
            });
            labels.push((text, Box::new(|f| f.years = 0)));
        }
        if filters.in_sources {
            let drop: Drop = Box::new(|f| f.in_sources = false);
            labels.push((tr("sources.in_sources"), drop));
        }
        if filters.hide_owned {
            let drop: Drop = Box::new(|f| f.hide_owned = false);
            labels.push((tr("discover.hide_owned"), drop));
        }
        let labels: Vec<AnyElement> = labels
            .into_iter()
            .enumerate()
            .map(|(i, (text, drop))| {
                button(("discover-chosen", i), ButtonTheme::Dark)
                    .small(true)
                    .label(text)
                    .glyph("x", 9.)
                    .on_click(cx.listener(move |page: &mut Self, _, _, cx| {
                        page.choose(Duration::ZERO, cx, |filters| drop(filters))
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(labels)
                .into_any_element(),
        )
    }

    /// Under the rows: how far Steam's list was gone through, and on.
    fn end(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (looked, total, ended) = self.list?;
        let number = |n: u64| i18n().format_number(n as f64);
        let text = if self.more_failed {
            tr("discover.failed")
        } else {
            tr_with(
                "discover.looked",
                &[
                    ("count", number(self.items.len() as u64).into()),
                    ("looked", number(looked.min(total)).into()),
                    ("total", number(total).into()),
                ],
            )
        };
        Some(
            div()
                .w_full()
                .pt(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .text_color(hex(theme::BODY))
                .child(text)
                .when(!ended, |d| {
                    d.child(
                        button("discover-more", ButtonTheme::Outline)
                            .disabled(self.loading_more)
                            .label(tr(if self.loading_more {
                                "discover.loading"
                            } else {
                                "discover.load_more"
                            }))
                            .on_click(cx.listener(|page: &mut Self, _, _, cx| page.look_on(cx))),
                    )
                })
                .into_any_element(),
        )
    }

    /// The rows, or why there are none.
    fn results(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.load {
            Load::Waiting => {
                let text = if self.query.is_empty() {
                    "discover.loading"
                } else {
                    "discover.searching"
                };
                return self.message(tr(text), None, cx);
            }
            Load::Failed => {
                return self.message(
                    tr("discover.failed"),
                    Some(|page, cx| page.ask(Duration::ZERO, cx)),
                    cx,
                );
            }
            Load::Done => {}
        }
        if self.items.is_empty() {
            let text = if self.no_sources() {
                "discover.no_sources"
            } else if self.filters.any() {
                "discover.nothing_fits"
            } else if !self.query.is_empty() {
                "discover.nothing"
            } else {
                match self.view {
                    View::Saved => "discover.nothing_saved",
                    View::ForYou => "discover.nothing_played",
                    _ => "discover.nothing",
                }
            };
            return div()
                .child(self.message(tr(text), None, cx))
                .children(self.end(cx))
                .into_any_element();
        }
        div()
            .w_full()
            .child(self.rows(width, window, cx))
            .children(self.end(cx))
            .into_any_element()
    }

    /// The ways that aren't a store.
    fn ways(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let across = ((width + GAP) / (300.0 + GAP)).floor().clamp(1.0, 3.0);
        let each = ((width - (across - 1.0) * GAP) / across).floor();
        let way = |id: &'static str, glyph: &'static str, title: &str, text: &str| {
            div()
                .id(id)
                .w(px(each))
                .p(px(18.))
                .flex()
                .items_center()
                .gap(px(16.))
                .rounded(px(CORNER))
                .bg(hex(theme::DARK_BACKGROUND))
                .cursor_pointer()
                .transitions(|t| t.bg(millis(200).with_easing(ease)))
                .hover(|s| s.bg(theme::mix(hex(theme::DARK_BACKGROUND), white(1.0), 0.07)))
                .map(focus::keyboard_button)
                .child(
                    div()
                        .size(px(44.))
                        .flex_none()
                        .rounded(px(crate::components::key::CORNER))
                        .bg(crate::palette::selected())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path(icon(glyph))
                                .size(px(18.))
                                .text_color(crate::palette::accent()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().font_weight(FontWeight::BOLD).child(tr(title)))
                        .child(
                            div()
                                .text_size(px(theme::HINT_SIZE))
                                .text_color(hex(theme::SUBTLE))
                                .child(tr(text)),
                        ),
                )
        };
        div()
            .flex()
            .flex_wrap()
            .gap(px(GAP))
            .child(
                way(
                    "way-file",
                    "file-directory",
                    "discover.file",
                    "discover.file_hint",
                )
                .on_click(|_, _, cx| crate::library_modals::open_add(cx)),
            )
            .child(
                way("way-scan", "sync", "discover.scan", "discover.scan_hint")
                    .on_click(|_, _, cx| crate::services::local_games::scan(true, cx)),
            )
            .child(
                way("way-sources", "link", "sources.title", "sources.add_hint").on_click(
                    cx.listener(|_, _, _, cx| {
                        cx.emit(NavEvent::Navigate(
                            "/settings?tab=download_sources".to_string(),
                        ))
                    }),
                ),
            )
            .into_any_element()
    }

    fn message(
        &self,
        text: SharedString,
        retry: Option<fn(&mut Self, &mut Context<Self>)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .py(px(40.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .text_color(hex(theme::SUBTLE))
            .child(text)
            .children(retry.map(|retry| {
                button("discover-retry", ButtonTheme::Outline)
                    .glyph("sync", 14.)
                    .label(tr("game_page.try_again"))
                    .on_click(cx.listener(move |page, _, _, cx| retry(page, cx)))
            }))
            .into_any_element()
    }
}

/// A group's heading and rows.
fn grouped(group: find::Group) -> Vec<Item> {
    let (title, note) = match group.about {
        About::Like(title) => (
            app::tr_with_string("discover.because", &[("game", title.into())]).into(),
            None,
        ),
        About::Year(year, elsewhere) => (
            year.to_string().into(),
            elsewhere.map(|game| tr_with("discover.elsewhere", &[("game", game.into())])),
        ),
    };
    std::iter::once(Item::Heading(title, note))
        .chain(group.games.into_iter().map(Item::Game))
        .collect()
}

fn heading_row(title: SharedString, note: Option<SharedString>) -> AnyElement {
    div()
        .h(px(HEADING))
        .flex_none()
        .pb(px(14.))
        .flex()
        .items_end()
        .gap(px(20.))
        .child(heading(title).whitespace_nowrap().overflow_hidden())
        .children(note.map(|note| {
            div()
                .flex_none()
                .pb(px(6.))
                .text_size(px(theme::HINT_SIZE))
                .text_color(hex(theme::BODY))
                .child(note)
        }))
        .into_any_element()
}

/// The sources that are on and ready.
fn sources_on() -> Vec<String> {
    use hydra_core::download_sources as sources;
    sources::stored(&app::db())
        .iter()
        .filter(|source| sources::is_enabled(source) && !sources::is_pending(source))
        .map(sources::id_of)
        .collect()
}

/// A description without its line breaks: the row has two lines.
fn one_line(text: &str) -> String {
    let text = hydra_store::html::decode_entities(text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn path(game: &StoreGame) -> String {
    GameRoute {
        shop: "steam".into(),
        object_id: game.id.to_string(),
        title: game.title.clone(),
    }
    .path()
}

fn heading(text: SharedString) -> gpui::Div {
    div()
        .font_family(theme::PIXEL)
        .font_features(theme::pixel_features())
        .text_size(px(33.))
        .child(text)
}

impl Render for DiscoverPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let whole = crate::shell::container_width();
        let room = side_panel::room(whole);
        if std::mem::take(&mut self.want_focus) && room > 0.0 {
            use gpui::Focusable;
            self.field.focus_handle(cx).focus(window, cx);
        }
        let page = whole - room - 9.0;
        let width = (page - 2.0 * PADDING).clamp(280.0, MAX_WIDTH);
        let results = self.results(width, window, cx);
        let weak = cx.entity().downgrade();
        let views = panel::tabs(
            "discover",
            View::ALL.map(|(_, id, text)| (id, tr(text))),
            // a search is none of them
            if self.query.is_empty() {
                self.view.id()
            } else {
                ""
            },
            Rc::new(move |id, _, cx| {
                let _ = weak.update(cx, |page, cx| page.set_view(id, cx));
            }),
        );
        let title =
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(heading(tr("discover.title")))
                .when(room == 0.0, |d| {
                    let filters = self.filters.count() + usize::from(!self.query.is_empty());
                    d.child(side_panel::opener("discover-panel-open", filters).on_click(
                        cx.listener(|page: &mut Self, _, window, cx| {
                            use gpui::Focusable;
                            let field = page.field.focus_handle(cx);
                            page.panel.open(&field, window, cx);
                            cx.notify();
                        }),
                    ))
                });
        let (rows_top, offset) = (self.rows_top.clone(), self.scroll.offset(Instant::now()));
        let top = self.scroll.viewport_top();
        let content = div()
            .w_full()
            .px(px(((page - width) / 2.0).max(0.0)))
            .py(px(32.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(title)
            .child(views)
            .children(self.chosen(cx))
            .child(
                // the rows need to know how far down they start
                div()
                    .relative()
                    .child(
                        canvas(
                            move |b, _, _| {
                                rows_top.set(f32::from(b.origin.y) - top + offset);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(results),
            )
            .child(
                div()
                    .pt(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(heading(tr("discover.have_it")))
                    .child(self.ways(width, cx)),
            );
        let body = self.scroll.render(Instant::now(), window, content);
        let panel = (room > 0.0 || self.panel.is_over(whole)).then(|| self.side(window, cx));
        let panel = panel.and_then(|panel| {
            self.panel.render(
                "discover-panel",
                whole,
                panel,
                window,
                cx,
                |page: &mut Self| &mut page.panel,
                Self::close_lists,
            )
        });
        div()
            .id("discover")
            .relative()
            .size_full()
            .bg(hex(theme::BACKGROUND))
            .text_size(px(theme::BODY_SIZE))
            .line_height(relative(1.362))
            .text_color(hex(theme::MUTED))
            .on_scroll_wheel(cx.listener(|page: &mut DiscoverPage, ev, _, cx| {
                if page.scroll.wheel(ev) {
                    page.close_lists();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right(px(room))
                    .child(body),
            )
            .children(panel)
    }
}
