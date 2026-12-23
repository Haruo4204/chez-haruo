//! Discover: where a game is installed from. Steam's store (its search, best
//! sellers, new releases and offers), the sources the user added, an installer
//! file, or the games this PC already has. A card opens the game's page, where
//! it is installed from.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, InteractiveElement, IntoElement,
    MotionDurationExt, ParentElement, Render, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, div, img, millis, prelude::*, px, relative,
    svg,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_media::images::{self as media, Op};
use serde_json::Value;

use crate::app::{self, tr};
use crate::assets::icon;
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, ScrollArea, button, focus};
use crate::nav::{GameRoute, NavEvent};
use crate::search::{self, Price, Suggestion};
use crate::theme::{self, ease, hex, white};
use crate::ui_thread;

const FRONT: &str = "https://store.steampowered.com/api/featuredcategories/";
const TIMEOUT: Duration = Duration::from_secs(10);
const DEBOUNCE: Duration = Duration::from_millis(350);
const SOURCES_LIMIT: usize = 24;
const GAP: f32 = 20.0;
const PADDING: f32 = 32.0;
const MAX_WIDTH: f32 = 1800.0;
const CARD: f32 = 290.0;
const CORNER: f32 = 8.0;
/// Steam's header picture.
const ASPECT: f32 = 460.0 / 215.0;

/// Steam sells its own devices in the same lists.
const DEVICES: [&str; 5] = [
    "steam machine",
    "steam frame",
    "steam deck",
    "steam controller",
    "steam controller puck",
];

#[derive(Default)]
enum Load<T> {
    #[default]
    Waiting,
    Failed,
    Done(T),
}

/// A row of the front page: its title's key and games.
type Section = (&'static str, Vec<Suggestion>);

pub struct DiscoverPage {
    scroll: ScrollArea,
    field: Entity<EditableTextState>,
    query: String,
    front: Load<Vec<Section>>,
    found: Load<Vec<Suggestion>>,
    /// What the user's own sources have for the query.
    in_sources: Vec<Suggestion>,
    /// Bumped per question: an older one's answer is dropped.
    asked: u64,
    debounce: Option<Task<()>>,
    images: HashMap<String, Option<Arc<RenderImage>>>,
    want_focus: bool,
    _typed: gpui::Subscription,
}

impl EventEmitter<NavEvent> for DiscoverPage {}

/// Steam's front page lists, a game once, without devices.
fn sections(answer: &Value) -> Vec<Section> {
    let mut seen = std::collections::HashSet::new();
    [
        ("specials", "discover.offers"),
        ("top_sellers", "discover.popular"),
        ("new_releases", "discover.new"),
    ]
    .into_iter()
    .filter_map(|(key, title)| {
        let games: Vec<Suggestion> = answer
            .get(key)?
            .get("items")?
            .as_array()?
            .iter()
            .filter(|item| item.get("windows_available").and_then(Value::as_bool) != Some(false))
            .filter_map(|item| {
                let id = item.get("id")?.as_u64()?;
                let name = item.get("name")?.as_str()?.trim();
                let device = DEVICES.contains(&name.to_lowercase().as_str());
                if name.is_empty() || device || search::is_extra(name) || !seen.insert(id) {
                    return None;
                }
                Some(Suggestion {
                    title: name.to_string(),
                    object_id: id.to_string(),
                    shop: "steam".into(),
                    icon_url: item
                        .get("header_image")
                        .and_then(Value::as_str)
                        .filter(|url| url.starts_with("https://"))
                        .map(str::to_string),
                    price: item
                        .get("final_price")
                        .and_then(Value::as_u64)
                        .zip(item.get("currency").and_then(Value::as_str))
                        .and_then(|(now, currency)| {
                            let before = item.get("original_price").and_then(Value::as_u64);
                            Price::new(currency, before.unwrap_or(now), now)
                        }),
                })
            })
            .take(20)
            .collect();
        (!games.is_empty()).then_some((title, games))
    })
    .collect()
}

fn fetch_front() -> Result<Vec<Section>, String> {
    let params = [("cc", search::country()), ("l", "english")];
    let url = reqwest::Url::parse_with_params(FRONT, &params).map_err(|error| error.to_string())?;
    let answer: Value = hydra_store::http_client()
        .get(url)
        .timeout(TIMEOUT)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(|error| error.without_url().to_string())?;
    Ok(sections(&answer))
}

impl DiscoverPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let field = text_state(cx);
        let typed = cx.subscribe(&field, |page: &mut Self, field, _: &TextChanged, cx| {
            let query = field.read(cx).as_str().trim().to_string();
            page.set_query(query, cx);
        });
        let mut page = DiscoverPage {
            scroll: ScrollArea::new(),
            field,
            query: String::new(),
            front: Load::Waiting,
            found: Load::Waiting,
            in_sources: Vec::new(),
            asked: 0,
            debounce: None,
            images: HashMap::new(),
            want_focus: true,
            _typed: typed,
        };
        page.load_front(cx);
        page
    }

    /// The page is shown again: what couldn't be loaded is asked again.
    pub fn on_enter(&mut self, cx: &mut Context<Self>) {
        self.want_focus = true;
        self.scroll.reset();
        if matches!(self.front, Load::Failed) {
            self.load_front(cx);
        }
        cx.notify();
    }

    pub fn release(&mut self, window: &mut Window) {
        for (_, image) in self.images.drain() {
            if let Some(image) = image {
                let _ = window.drop_image(image);
            }
        }
    }

    fn load_front(&mut self, cx: &mut Context<Self>) {
        self.front = Load::Waiting;
        let page = cx.entity().downgrade();
        ui_thread::spawn("discover-front", fetch_front, move |answer, cx| {
            let _ = page.update(cx, |page, cx| {
                page.front = match answer {
                    Ok(sections) => Load::Done(sections),
                    Err(error) => {
                        log::warn!("[discover] Steam's front page: {error}");
                        Load::Failed
                    }
                };
                cx.notify();
            });
        });
        cx.notify();
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.emplace("", cx));
        self.set_query(String::new(), cx);
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.scroll.reset();
        self.ask(DEBOUNCE, cx);
    }

    /// Searches the store once typing pauses.
    fn ask(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.asked += 1;
        self.found = Load::Waiting;
        self.debounce = None;
        cx.notify();
        if self.query.is_empty() {
            self.in_sources.clear();
            return;
        }
        let (asked, query) = (self.asked, self.query.clone());
        self.debounce = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(wait).await;
            let weak = page.clone();
            let (sources, words) = (page.clone(), query.clone());
            ui_thread::spawn(
                "discover-sources",
                move || search::from_sources(&words, SOURCES_LIMIT),
                move |games, cx| {
                    let _ = sources.update(cx, |page, cx| {
                        if page.asked == asked {
                            page.in_sources = games;
                            cx.notify();
                        }
                    });
                },
            );
            ui_thread::spawn(
                "discover-search",
                move || search::fetch_steam(&query, "english"),
                move |answer, cx| {
                    let _ = weak.update(cx, |page, cx| {
                        if page.asked != asked {
                            return;
                        }
                        page.found = match answer {
                            Ok(games) => Load::Done(games),
                            Err(error) => {
                                log::warn!("[discover] Steam's search: {error}");
                                Load::Failed
                            }
                        };
                        cx.notify();
                    });
                },
            );
        }));
    }

    /// The game's wide picture: the one Steam named when it is large enough,
    /// else the store's usual address, else the small one.
    fn picture(&mut self, game: &Suggestion, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.images.get(&game.object_id) {
            return image.clone();
        }
        self.images.insert(game.object_id.clone(), None);
        // a source has no pictures
        if game.shop != "steam" {
            return None;
        }
        let usual = format!(
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{}/header.jpg",
            game.object_id
        );
        let mut urls = vec![usual];
        if let Some(url) = game.icon_url.clone() {
            let at = if url.contains("header") { 0 } else { 1 };
            urls.insert(at, url);
        }
        let key = game.object_id.clone();
        // cropped to the card's shape, so its corners round
        let width = (460.0 * app::scale()).ceil();
        let op = Op::Cover {
            width: width as u32,
            height: (width / ASPECT).ceil() as u32,
        };
        self.load(key, urls, op, cx);
        None
    }

    /// Reads the first of `urls` that answers.
    fn load(&self, key: String, urls: Vec<String>, op: Op, cx: &mut Context<Self>) {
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
                    page.images.insert(key, Some(image));
                    cx.notify();
                });
            });
        });
    }

    fn game_card(
        &mut self,
        section: &'static str,
        game: &Suggestion,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picture = self.picture(game, cx);
        let open = path(game);
        let id = SharedString::from(format!("{section}-{}", game.object_id));
        let under = if search::in_library(game) {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(hex(theme::WARNING))
                .child(
                    svg()
                        .path(icon("check"))
                        .size(px(13.))
                        .text_color(hex(theme::WARNING)),
                )
                .child(tr("discover.in_library"))
        } else if let Some(price) = &game.price {
            price_line(price, 14.0)
        } else if game.shop != "steam" {
            div().child(tr("discover.from_sources"))
        } else {
            // the store gives none: not out yet, or not sold alone
            div().child(tr("discover.no_price"))
        };
        div()
            .id(id)
            .group("discover-card")
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(CORNER))
            .cursor_pointer()
            .map(focus::keyboard_button)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(NavEvent::Navigate(open.clone()))))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px((width / ASPECT).floor()))
                    .rounded(px(CORNER))
                    .overflow_hidden()
                    .bg(white(0.05))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(game.shop != "steam", |d| {
                        d.child(
                            svg()
                                .path(icon("gamepad-2"))
                                .size(px(36.))
                                .text_color(hex(theme::SUBTLE)),
                        )
                    })
                    .children(picture.map(|image| {
                        img(image)
                            .size_full()
                            .rounded(px(CORNER))
                            .object_fit(gpui::ObjectFit::Cover)
                    }))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(CORNER))
                            .group_hover("discover-card", |s| s.bg(white(0.08))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(game.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(hex(theme::BODY))
                            .child(under),
                    ),
            )
            .into_any_element()
    }

    fn grid(
        &mut self,
        key: &'static str,
        games: &[Suggestion],
        rows: usize,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let across = ((width + GAP) / (CARD + GAP)).floor().max(1.0);
        // of a store's list, only the rows it fills
        let games = if rows == usize::MAX {
            games
        } else {
            let full = (games.len() / across as usize).clamp(1, rows);
            &games[..games.len().min(full * across as usize)]
        };
        // whole pixels, or the last card of a row wraps
        let card = ((width - (across - 1.0) * GAP) / across).floor();
        let cards: Vec<AnyElement> = games
            .iter()
            .map(|game| self.game_card(key, game, card, cx))
            .collect();
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(GAP))
            .gap_y(px(28.))
            .children(cards)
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

    fn results(&mut self, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.query.is_empty() {
            let content = match &self.found {
                Load::Waiting => self.message(tr("discover.searching"), None, cx),
                Load::Failed => self.message(
                    tr("discover.failed"),
                    Some(|page, cx| page.ask(Duration::ZERO, cx)),
                    cx,
                ),
                Load::Done(games) if games.is_empty() => {
                    self.message(tr("discover.nothing"), None, cx)
                }
                Load::Done(games) => {
                    let games = games.clone();
                    self.grid("found", &games, usize::MAX, width, cx)
                }
            };
            let mut results = Vec::new();
            if !self.in_sources.is_empty() {
                let games = self.in_sources.clone();
                let grid = self.grid("sources", &games, usize::MAX, width, cx);
                results.push(titled(tr("sources.your_sources"), grid));
            }
            results.push(titled(tr("search.steam_store"), content));
            return results;
        }
        let sections = match &self.front {
            Load::Waiting => return vec![self.message(tr("discover.loading"), None, cx)],
            Load::Failed => {
                return vec![self.message(
                    tr("discover.failed"),
                    Some(|page, cx| page.load_front(cx)),
                    cx,
                )];
            }
            Load::Done(sections) => sections.clone(),
        };
        let mut shown = Vec::new();
        // the largest discount opens the page
        let best = sections
            .iter()
            .flat_map(|(_, games)| games)
            .filter(|game| !search::in_library(game))
            .max_by_key(|game| discount(game))
            .filter(|game| discount(game) > 0)
            .cloned();
        if let Some(game) = &best {
            shown.push(self.feature(game, width, cx));
        }
        for (title, games) in sections {
            let games: Vec<Suggestion> = games
                .into_iter()
                .filter(|game| best.as_ref() != Some(game))
                .collect();
            let grid = self.grid(title, &games, 2, width, cx);
            shown.push(titled(tr(title), grid));
        }
        shown
    }

    /// The page's opening: one game, large, with its price.
    fn feature(&mut self, game: &Suggestion, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let height = (width * 0.3).clamp(260.0, 420.0).floor();
        let art = self.wide(game, width, height, cx);
        let open = path(game);
        div()
            .id("discover-feature")
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(CORNER))
            .overflow_hidden()
            .bg(hex(theme::DARK_BACKGROUND))
            .cursor_pointer()
            .map(focus::keyboard_button)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(NavEvent::Navigate(open.clone()))))
            .children(art.map(|art| {
                img(art)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(CORNER))
                    .object_fit(gpui::ObjectFit::Cover)
            }))
            .child(div().absolute().inset_0().bg(gpui::linear_gradient(
                90.0,
                gpui::linear_color_stop(theme::black(0.85), 0.0),
                gpui::linear_color_stop(theme::black(0.0), 0.7),
            )))
            .child(
                div()
                    .absolute()
                    .left(px(40.))
                    .bottom(px(36.))
                    .w(relative(0.5))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(14.))
                    .child(
                        div()
                            .font_family(theme::PIXEL)
                            .font_features(theme::pixel_features())
                            .text_size(px(44.))
                            .line_height(px(42.))
                            .text_color(white(1.0))
                            .child(game.title.clone()),
                    )
                    .children(
                        game.price
                            .as_ref()
                            .map(|price| price_line(price, 20.0).text_color(white(0.95))),
                    )
                    // a look, not a second target: the whole picture opens it
                    .child(
                        div()
                            .mt(px(4.))
                            .h(px(48.))
                            .px(px(24.))
                            .flex()
                            .items_center()
                            .rounded(px(crate::components::key::CORNER))
                            .border_b(px(6.))
                            .border_color(crate::components::key::side(crate::palette::accent()))
                            .bg(crate::palette::accent())
                            .text_color(crate::palette::on_accent())
                            .font_family(theme::PIXEL)
                            .font_features(theme::pixel_features())
                            .text_size(px(22.))
                            .child(tr("discover.see_game")),
                    ),
            )
            .into_any_element()
    }

    /// The game's widest art, for the opening.
    fn wide(
        &mut self,
        game: &Suggestion,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let key = format!("wide:{}", game.object_id);
        if let Some(image) = self.images.get(&key) {
            return image.clone();
        }
        self.images.insert(key.clone(), None);
        let mut urls = vec![format!(
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{}/library_hero.jpg",
            game.object_id
        )];
        urls.extend(game.icon_url.clone());
        let op = Op::Cover {
            width: (width * app::scale()).ceil() as u32,
            height: (height * app::scale()).ceil() as u32,
        };
        self.load(key, urls, op, cx);
        None
    }
}

/// How much is off a game's price (percent).
fn discount(game: &Suggestion) -> u64 {
    let before = game.price.as_ref().and_then(|price| price.before.as_ref());
    before.map_or(0, |(_, percent)| *percent)
}

fn path(game: &Suggestion) -> String {
    GameRoute {
        shop: game.shop.clone(),
        object_id: game.object_id.clone(),
        title: game.title.clone(),
    }
    .path()
}

/// "-50%  SAR 57.25", with the price before it crossed out.
fn price_line(price: &Price, size: f32) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(size * 0.6))
        .text_size(px(size))
        .children(price.before.as_ref().map(|(_, percent)| {
            div()
                .px(px(size * 0.45))
                .rounded(px(4.))
                .bg(crate::palette::selected())
                .text_color(crate::palette::accent())
                .font_weight(FontWeight::BOLD)
                .child(format!("-{percent}%"))
        }))
        .child(price.now.clone().unwrap_or_else(|| tr("discover.free")))
        .children(price.before.as_ref().map(|(before, _)| {
            div()
                .text_color(white(0.55))
                .line_through()
                .child(before.clone())
        }))
}

fn heading(text: SharedString) -> gpui::Div {
    div()
        .font_family(theme::PIXEL)
        .font_features(theme::pixel_features())
        .text_size(px(33.))
        .child(text)
}

fn titled(title: SharedString, content: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(heading(title))
        .child(content)
        .into_any_element()
}

impl Render for DiscoverPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.want_focus) {
            use gpui::Focusable;
            self.field.focus_handle(cx).focus(window, cx);
        }
        let page = crate::shell::container_width() - 9.0;
        let width = (page - 2.0 * PADDING).clamp(280.0, MAX_WIDTH);
        let results = self.results(width, cx);
        let content = div()
            .w_full()
            .px(px(((page - width) / 2.0).max(0.0)))
            .py(px(32.))
            .flex()
            .flex_col()
            .gap(px(40.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .font_family(theme::PIXEL)
                            .font_features(theme::pixel_features())
                            .text_size(px(33.))
                            .child(tr("discover.title")),
                    )
                    .child(
                        div()
                            .text_color(hex(theme::BODY))
                            .child(tr("discover.description")),
                    )
                    .child(
                        div()
                            .pt(px(14.))
                            .w_full()
                            .max_w(px(640.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .on_key_down(cx.listener(
                                |page: &mut DiscoverPage, ev: &gpui::KeyDownEvent, _, cx| {
                                    if ev.keystroke.key == "escape" && !page.query.is_empty() {
                                        page.clear_search(cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .child(text_field(
                                "discover-search",
                                &self.field,
                                tr("discover.search"),
                                FieldTheme::Primary,
                            ))
                            .when(!self.query.is_empty(), |d| {
                                d.child(
                                    button("discover-clear", ButtonTheme::Outline)
                                        .flex_none()
                                        .label(tr("discover.clear"))
                                        .on_click(cx.listener(
                                            |page: &mut DiscoverPage, _, _, cx| {
                                                page.clear_search(cx)
                                            },
                                        )),
                                )
                            }),
                    ),
            )
            .children(results)
            .child(
                div()
                    .pt(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(heading(tr("discover.have_it")))
                    .child(self.ways(width, cx)),
            );
        let body = self.scroll.render(Instant::now(), window, content);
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
                    cx.notify();
                }
            }))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn front_page_lists_games_once_without_devices() {
        let game = |id: u64, name: &str| json!({ "id": id, "name": name, "header_image": "https://a/header.jpg" });
        let answer = json!({
            "top_sellers": { "items": [game(1, "Steam Deck"), game(2, "Hades"), game(2, "Hades")] },
            "new_releases": { "items": [game(2, "Hades"), game(3, "Hades Soundtrack")] },
            "specials": { "items": [{
                "id": 4, "name": "Balatro", "currency": "USD",
                "original_price": 1400, "final_price": 700,
            }] },
        });
        let found = sections(&answer);
        let price = found[0].1[0].price.clone().unwrap();
        assert_eq!(price.before.unwrap().1, 50);
        let names: Vec<_> = found
            .iter()
            .map(|(title, games)| (*title, games[0].title.as_str(), games.len()))
            .collect();
        assert_eq!(
            names,
            [
                ("discover.offers", "Balatro", 1),
                ("discover.popular", "Hades", 1)
            ]
        );
    }
}
