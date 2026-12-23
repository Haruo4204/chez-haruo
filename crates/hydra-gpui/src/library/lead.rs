//! The Library's main page: the last game played with its Play button, the
//! ones before it, and the painted line of the hours, all large and apart.
//! The covers have their own page, All games.

use super::*;
use crate::components::painted_line::{OnClick, Piece, painted_line};

/// Where the pages' names stand, on both pages.
pub(super) const TABS_TOP: f32 = 16.0;
pub(super) const TABS_HEIGHT: f32 = 40.0;
const RECENT_GAP: f32 = 28.0;
/// A cover is at least this wide.
const RECENT_LEAST: f32 = 200.0;
const RECENT_MOST: usize = 7;
const HEADING: f32 = 32.0;
const UNDER_HEADING: f32 = 18.0;
/// Between the parts.
const APART: f32 = 52.0;
/// Under a cover: its name, when it was played, its Play button.
const RECENT_PLAY: f32 = 44.0;
const RECENT_WORDS: f32 = 60.0;
const LINE_HEIGHT: f32 = 44.0;
const ALL_BUTTON: f32 = 56.0;
/// The line names this many games; the others are one piece.
const NAMED_PIECES: usize = 8;
/// A game with less than this part of the hours joins the others.
const LEAST_SHARE: f64 = 0.015;
pub(super) const HOME_PATH: &str = "/library";
pub(crate) const ALL_PATH: &str = "/library?view=all";
/// The image cache's keys for this row, apart from the covers' own.
const HERO_KEY: &str = "wide:";
const RECENT_KEY: &str = "disc:";

/// Where each part of the main page stands in the scrolled content.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Home {
    pub width: f32,
    pub hero: f32,
    pub hero_h: f32,
    /// The covers under it: how many, how large, and where.
    pub recent: Option<f32>,
    pub count: usize,
    pub cover_w: f32,
    pub cover_h: f32,
    pub line: Option<f32>,
    pub all: f32,
    pub end: f32,
}

/// `others`: the games played before the last one.
pub(super) fn home(width: f32, viewport: f32, others: usize, line: bool) -> Home {
    let hero = TABS_TOP + TABS_HEIGHT + 20.0;
    let hero_h = (viewport * 0.52).clamp(320.0, 560.0).round();
    let fit = (((width + RECENT_GAP) / (RECENT_LEAST + RECENT_GAP)).floor() as usize)
        .clamp(2, RECENT_MOST);
    let cover_w = ((width - (fit as f32 - 1.0) * RECENT_GAP) / fit as f32).floor();
    let cover_h = (cover_w * 1.5).round();
    let mut y = hero + hero_h + APART;
    let mut out = Home {
        width,
        hero,
        hero_h,
        count: others.min(fit),
        cover_w,
        cover_h,
        ..Default::default()
    };
    if others > 0 {
        out.recent = Some(y);
        y += HEADING + UNDER_HEADING + cover_h + RECENT_WORDS + RECENT_PLAY + APART;
    }
    if line {
        out.line = Some(y);
        y += HEADING + UNDER_HEADING + LINE_HEIGHT + APART;
    }
    out.all = y;
    out.end = y + ALL_BUTTON + 40.0;
    out
}

/// Where the covers start on the page of all games.
pub(super) const ALL_TOP: f32 = TABS_TOP + TABS_HEIGHT + 20.0;

#[derive(Default)]
pub(super) struct Lead {
    /// The games that can be played, last played first.
    pub played: Vec<Rc<Presentation>>,
    /// The games with hours, most first, and the hours together (ms).
    pub hours: Vec<Rc<Presentation>>,
    pub total: f64,
    /// Each cover's colour, by its address (`None`: being read, or unreadable).
    pub colors: HashMap<String, Option<gpui::Rgba>>,
}

fn last_played(group: &Presentation) -> Option<i64> {
    group
        .game
        .str("lastTimePlayed")
        .and_then(hydra_core::library::parse_iso_millis)
}

impl Lead {
    pub fn read(&mut self, groups: &[Rc<Presentation>]) {
        let mut played: Vec<(i64, Rc<Presentation>)> = groups
            .iter()
            .filter(|g| g.game.is_playable())
            .filter_map(|g| Some((last_played(g)?, g.clone())))
            .collect();
        played.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        self.played = played.into_iter().map(|(_, g)| g).take(RECENT_MOST + 1).collect();
        let mut hours: Vec<Rc<Presentation>> = groups
            .iter()
            .filter(|g| play_time(g) >= 60_000.0)
            .cloned()
            .collect();
        hours.sort_by(|a, b| play_time(b).total_cmp(&play_time(a)));
        self.total = hours.iter().map(|g| play_time(g)).sum();
        self.hours = hours;
    }
}

/// The time shown under a game's cover.
fn play_time(group: &Presentation) -> f64 {
    group.game.displayed_play_time()
}

/// How many of `hours` (most first) get a piece of their own.
fn named(hours: &[f64]) -> usize {
    let total: f64 = hours.iter().sum();
    let big = hours
        .iter()
        .take(NAMED_PIECES)
        .take_while(|h| **h >= total * LEAST_SHARE)
        .count();
    // a single game left over keeps its name
    if hours.len() == big + 1 {
        hours.len()
    } else {
        big
    }
}

/// A cover's colour, calmed to sit on the near-black: its hue, with the
/// strength and the lightness kept in a narrow range.
fn calm(rgb: [f32; 3]) -> gpui::Rgba {
    let mut c = theme::hsla(gpui::Rgba::new(rgb[0], rgb[1], rgb[2], 1.0));
    c.saturation = c.saturation.clamp(0.0, 0.42);
    c.lightness = c.lightness.clamp(0.6, 0.72);
    gpui::hsla_to_rgba(c)
}

/// The mean colour, the vivid pixels counting more.
pub(crate) fn cover_color(url: &str) -> Option<gpui::Rgba> {
    let client = hydra_store::http_client();
    let bytes = hydra_media::images::fetch(&client, &images::source_of(url))?;
    let small = hydra_media::images::open_bytes(&bytes)?
        .thumbnail(64, 64)
        .to_rgba8();
    let (mut sum, mut weight) = ([0f32; 3], 0f32);
    for p in small.pixels().filter(|p| p[3] > 0) {
        let c = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
        let vivid = c.iter().copied().fold(0.0, f32::max) - c.iter().copied().fold(1.0, f32::min);
        let w = 0.02 + vivid * vivid;
        for i in 0..3 {
            sum[i] += c[i] * w;
        }
        weight += w;
    }
    (weight > 0.0).then(|| calm(sum.map(|s| s / weight)))
}

fn route(group: &Presentation) -> crate::nav::GameRoute {
    crate::nav::GameRoute {
        shop: group.catalogue_shop.clone(),
        object_id: group.catalogue_object_id.clone(),
        title: group.game.title().to_string(),
    }
}

fn open_page(group: &Presentation) -> OnClick {
    let path = route(group).path();
    Rc::new(move |_, cx| crate::shell::navigate(path.clone(), cx))
}

/// "2 days ago"
pub(crate) fn time_ago(at: i64) -> String {
    hydra_i18n::date::format_distance(at, crate::app::now_ms(), true)
}

fn ago(group: &Presentation) -> Option<String> {
    last_played(group).map(time_ago)
}

impl LibraryPage {
    /// The main page shows, not the one of all games (which is the only one
    /// until something was played).
    pub(super) fn at_home(&self) -> bool {
        self.home && !self.loading && !self.lead.played.is_empty()
    }

    pub(super) fn home_places(&self, width: f32, viewport: f32) -> Option<Home> {
        self.at_home().then(|| {
            home(
                width,
                viewport,
                self.lead.played.len() - 1,
                self.lead.hours.len() > 1,
            )
        })
    }

    /// The main page or all games, as the address says. The main page starts
    /// without a search.
    pub fn set_home(&mut self, home: bool, cx: &mut Context<Self>) {
        if home && !self.filters.query.is_empty() {
            self.set_query(String::new(), cx);
        }
        if self.home != home {
            self.home = home;
            self.menu = None;
            self.hovered = None;
            self.scroll.set(0.0);
            cx.notify();
        }
    }

    /// The two pages' names; the one shown is underlined.
    pub(super) fn tabs(&self) -> gpui::AnyElement {
        let tab = |id: &'static str, label: SharedString, count: Option<usize>, path, on: bool| {
            div()
                .id(id)
                .relative()
                .h(px(TABS_HEIGHT))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .whitespace_nowrap()
                .text_size(px(20.))
                .font_weight(FontWeight::BOLD)
                .text_color(hex(if on { theme::MUTED } else { theme::SUBTLE }))
                .when(!on, |d| d.hover(|s| s.text_color(hex(theme::MUTED))))
                .map(crate::components::focus::keyboard_button)
                .on_click(move |_, _, cx| crate::shell::navigate(String::from(path), cx))
                .child(label)
                .children(count.map(|n| {
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(hex(theme::SUBTLE))
                        .child(n.to_string())
                }))
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(3.))
                            .bg(crate::palette::accent()),
                    )
                })
        };
        let home = self.at_home();
        div()
            .flex()
            .flex_none()
            .gap(px(28.))
            .pr(px(20.))
            .when(!self.lead.played.is_empty(), |d| {
                d.child(tab(
                    "library-home",
                    self.shared.tr("library.home"),
                    None,
                    HOME_PATH,
                    home,
                ))
            })
            .child(tab(
                "library-all",
                self.shared.tr("library.all_games"),
                Some(self.groups.len()),
                ALL_PATH,
                !home,
            ))
            .into_any_element()
    }

    /// The main page's parts, each with its top.
    pub(super) fn home_parts(
        &mut self,
        at: &Home,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Vec<(f32, gpui::AnyElement)> {
        let played = self.lead.played.clone();
        let Some(last) = played.first() else {
            return Vec::new();
        };
        let mut parts = vec![
            (TABS_TOP, self.tabs()),
            (at.hero, self.hero(last, at.width, at.hero_h, scale, cx)),
        ];
        if let Some(y) = at.recent {
            let covers: Vec<gpui::AnyElement> = played
                .iter()
                .skip(1)
                .take(at.count)
                .map(|group| self.recent(group, at, scale, cx))
                .collect();
            let row = div()
                .w(px(at.width))
                .child(heading(self.shared.tr("library.played_recently")))
                .child(div().flex().gap(px(RECENT_GAP)).children(covers));
            parts.push((y, row.into_any_element()));
        }
        if let Some(y) = at.line {
            parts.push((y, self.hours_line(at.width, cx)));
        }
        let label = crate::app::tr_with(
            "library.see_all",
            &[("count", self.groups.len().to_string().into())],
        );
        let all = div().w(px(at.width)).flex().justify_center().child(
            div()
                .id("see-all-games")
                .h(px(ALL_BUTTON))
                .px(px(40.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(white(0.08))
                .hover(|s| s.bg(white(0.14)))
                .cursor_pointer()
                .text_size(px(18.))
                .font_weight(FontWeight::BOLD)
                .text_color(hex(theme::MUTED))
                .map(crate::components::focus::keyboard_button)
                .on_click(|_, _, cx| crate::shell::navigate(String::from(ALL_PATH), cx))
                .child(label),
        );
        parts.push((at.all, all.into_any_element()));
        parts
    }

    /// The width of the covers together.
    pub(super) fn lead_width(grid: &Grid) -> f32 {
        grid.columns as f32 * (grid.card_w + GAP) - GAP
    }

    /// The images the row shows: (key, recipe, width).
    pub(super) fn lead_jobs(&mut self, grid: &Grid, scale: f32) -> Vec<(String, Recipe, u32)> {
        let Some(at) = grid.home else {
            return Vec::new();
        };
        let mut jobs = Vec::new();
        let played = self.lead.played.clone();
        let px_of = |v: f32| (v * scale).ceil() as u32;
        if let Some(group) = played.first() {
            let w = at.width;
            let plan = self.plan_as(group, w * scale, true, HERO_KEY);
            if !plan.load_url.is_empty() {
                jobs.push((
                    format!("{HERO_KEY}{}", plan.load_url),
                    Recipe::Hero {
                        framed: plan.mode == ArtMode::Framed,
                        w: px_of(w),
                        h: px_of(at.hero_h),
                        scale,
                    },
                    px_of(w),
                ));
            }
            if let Some(logo) = self.logo(group, scale) {
                let w = px_of(data::LOGO_DISPLAY_WIDTH);
                jobs.push((
                    logo,
                    Recipe::Logo {
                        w,
                        h: px_of(120.0),
                        scale,
                    },
                    w,
                ));
            }
        }
        for group in played.iter().skip(1).take(at.count) {
            let plan = self.plan_as(group, at.cover_w * scale, false, RECENT_KEY);
            if !plan.load_url.is_empty() {
                jobs.push((
                    format!("{RECENT_KEY}{}", plan.load_url),
                    Recipe::Card {
                        mode: plan.mode,
                        w: px_of(at.cover_w),
                        h: px_of(at.cover_h),
                        scale,
                    },
                    px_of(at.cover_w),
                ));
            }
        }
        jobs
    }

    fn hero(
        &mut self,
        group: &Rc<Presentation>,
        width: f32,
        height: f32,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let plan = self.plan_as(group, width * scale, true, HERO_KEY);
        let art = self.covers.get(&format!("{HERO_KEY}{}", plan.load_url));
        let framed = plan.mode == ArtMode::Framed;
        let (picture, side) = match art {
            Some(art) if framed => (art.backdrop.clone(), Some(art.image.clone())),
            Some(art) => (Some(art.image.clone()), None),
            None => (None, None),
        };
        let logo = self
            .logo(group, scale)
            .and_then(|url| self.covers.get(&url))
            .map(|logo| logo.image.clone());
        let radius = gpui::Corners::all(px(8.));
        let back = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                window.paint_quad(
                    gpui::PaintQuad::new(b)
                        .background(hex(0x1a1a1a))
                        .corner_radii(radius),
                );
                if let Some(image) = picture {
                    let fit = crate::geom::cover_fit(b, crate::geom::image_aspect(&image));
                    let _ = window.paint_image(b, fit, radius, 0.0, image, 0, false);
                }
                // the words' side goes dark
                let shade = gpui::linear_gradient(
                    90.0,
                    gpui::linear_color_stop(black(0.82), 0.0),
                    gpui::linear_color_stop(black(0.0), 0.75),
                );
                window.paint_quad(
                    gpui::PaintQuad::new(b)
                        .background(shade)
                        .corner_radii(radius),
                );
                if let Some(image) = side {
                    let size = px((height * 0.6).min(280.));
                    let boxed = Bounds {
                        origin: gpui::point(
                            b.origin.x + b.size.width - size - px(64.),
                            b.origin.y + (b.size.height - size) / 2.0,
                        ),
                        size: gpui::size(size, size),
                    };
                    let fit = crate::geom::contain_fit(boxed, crate::geom::image_aspect(&image));
                    let r = gpui::Corners::all(px(4.));
                    let _ = window.paint_image(fit, fit, r, 0.0, image, 0, false);
                }
            },
        )
        .absolute()
        .inset_0();
        let name = match logo {
            Some(image) => {
                let s = image.size(0);
                let (w, h) = (s.width.0 as f32, s.height.0 as f32);
                let k = (400.0 / w.max(1.0)).min((height * 0.36).min(160.0) / h.max(1.0));
                canvas(
                    |_, _, _| (),
                    move |b, _, window, _| {
                        let r = gpui::Corners::default();
                        let _ = window.paint_image(b, b, r, 0.0, image, 0, false);
                    },
                )
                .w(px(w * k))
                .h(px(h * k))
                .into_any_element()
            }
            None => div()
                .max_w(px(width - 96.0))
                .text_size(px(48.))
                .line_height(px(56.))
                .font_weight(FontWeight::BOLD)
                .text_color(white(1.0))
                .line_clamp(2)
                .child(group.game.title().to_string())
                .into_any_element(),
        };
        let time = play_time(group);
        let mut said = Vec::new();
        if time >= 60_000.0 {
            said.push(data::format_play_time(&crate::app::i18n(), time, false));
        }
        if let Some(ago) = ago(group) {
            said.push(crate::app::tr_with("library.played_ago", &[("ago", ago.into())]).into());
        }
        let running = crate::services::games::is_running(group.game.id(), cx);
        let open = open_page(group);
        div()
            .id("keep-playing")
            .relative()
            .w(px(width))
            .h(px(height))
            .cursor_pointer()
            .on_click(move |_, window, cx| open(window, cx))
            .child(back)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .items_start()
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(white(0.9))
                            .child(self.shared.tr(if running {
                                "library.running_now"
                            } else {
                                "library.keep_playing"
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(24.))
                            .child(name)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(20.))
                                    .child(play_button(
                                        "keep-playing-play".into(),
                                        group,
                                        64.0,
                                        true,
                                        running,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(18.))
                                            .text_color(white(0.9))
                                            .whitespace_nowrap()
                                            .child(said.join("  \u{b7}  ")),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// One of the games played before the last one. Its Play button always
    /// shows.
    fn recent(
        &mut self,
        group: &Rc<Presentation>,
        at: &Home,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let plan = self.plan_as(group, at.cover_w * scale, false, RECENT_KEY);
        let art = self.covers.get(&format!("{RECENT_KEY}{}", plan.load_url));
        let key = group.game.identity_key();
        let running = crate::services::games::is_running(group.game.id(), cx);
        let open = open_page(group);
        div()
            .w(px(at.cover_w))
            .flex_none()
            .child(
                div()
                    .id(SharedString::from(format!("recent:{key}")))
                    .w_full()
                    .h(px(at.cover_h + RECENT_WORDS))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .map(crate::components::focus::keyboard_button)
                    .on_click(move |_, window, cx| open(window, cx))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(at.cover_h))
                            .child(crate::card::still(plan.mode, art)),
                    )
                    .child(
                        div()
                            .pt(px(8.))
                            .child(crate::card::one_line(
                                group.game.title().to_string().into(),
                                16.0,
                                22.0,
                                hex(theme::MUTED),
                            ))
                            .child(crate::card::one_line(
                                if running {
                                    self.shared.tr("library.running_now")
                                } else {
                                    ago(group).unwrap_or_default().into()
                                },
                                theme::BODY_SIZE,
                                20.0,
                                hex(theme::SUBTLE),
                            )),
                    ),
            )
            .child(play_button(
                format!("recent-play:{key}").into(),
                group,
                RECENT_PLAY,
                false,
                running,
            ))
            .into_any_element()
    }

    /// The hours together, over the line that divides them by game.
    pub(super) fn hours_line(&mut self, width: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let hours: Vec<f64> = self.lead.hours.iter().map(|g| play_time(g)).collect();
        let own = named(&hours);
        let i18n = crate::app::i18n();
        let share = |ms: f64| format!("{:.0}%", ms / self.lead.total.max(1.0) * 100.0);
        let shown: Vec<Rc<Presentation>> = self.lead.hours.iter().take(own).cloned().collect();
        let mut pieces = Vec::new();
        let mut unread = Vec::new();
        for (i, group) in shown.iter().enumerate() {
            let url = data::cover_url(group);
            let color = match url.as_ref().and_then(|u| self.lead.colors.get(u)) {
                Some(color) => *color,
                None => {
                    unread.extend(url);
                    None
                }
            };
            let title = group.game.title().to_string();
            pieces.push(Piece {
                label: format!("{title}  {}", share(hours[i])).into(),
                amount: hours[i],
                color: color.unwrap_or_else(|| hex(0x444444)),
                tip: format!(
                    "{title}: {}",
                    data::format_play_time(&i18n, hours[i], false)
                )
                .into(),
                on_click: Some(open_page(group)),
            });
        }
        if own < hours.len() {
            let rest: f64 = hours[own..].iter().sum();
            let label = crate::app::tr_with(
                "library.other_games",
                &[("count", (hours.len() - own).to_string().into())],
            );
            pieces.push(Piece {
                tip: format!("{label}: {}", data::format_play_time(&i18n, rest, false)).into(),
                label,
                amount: rest,
                color: hex(0x2a2a2a),
                on_click: None,
            });
        }
        for url in unread {
            self.read_color(url, cx);
        }
        div()
            .w(px(width))
            .child(heading(crate::app::tr_with(
                "library.total_played",
                &[(
                    "time",
                    data::format_play_time(&i18n, self.lead.total, false).into(),
                )],
            )))
            .child(painted_line("hours-line", &pieces, width, LINE_HEIGHT))
            .into_any_element()
    }

    fn read_color(&mut self, url: String, cx: &mut Context<Self>) {
        if self.lead.colors.contains_key(&url) {
            return;
        }
        self.lead.colors.insert(url.clone(), None);
        let page = cx.entity().downgrade();
        let from = url.clone();
        crate::ui_thread::spawn(
            "cover-colour",
            move || cover_color(&from),
            move |color, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.lead.colors.insert(url, color);
                    cx.notify();
                });
            },
        );
    }
}

fn heading(text: SharedString) -> gpui::Div {
    div()
        .h(px(HEADING))
        .mb(px(UNDER_HEADING))
        .text_size(px(24.))
        .line_height(px(HEADING))
        .font_weight(FontWeight::BOLD)
        .text_color(hex(theme::MUTED))
        .whitespace_nowrap()
        .child(text)
}

/// Play, `height` tall; on a running game, Close. `loud`: in the accent
/// colour, for the page's first choice.
pub(super) fn play_button(
    id: SharedString,
    group: &Presentation,
    height: f32,
    loud: bool,
    running: bool,
) -> gpui::Stateful<gpui::Div> {
    let (shop, object_id) = (
        group.game.shop().to_string(),
        group.game.object_id().to_string(),
    );
    // padding, glyph, words
    let (pad, glyph, words) = match height {
        h if h > 56.0 => (40., 20., 22.),
        h if h > 40.0 => (24., 14., 16.),
        _ => (12., 12., theme::BUTTON_SIZE),
    };
    let (fill, over, ink) = if running || !loud {
        (white(0.12), white(0.22), white(1.0))
    } else {
        (
            crate::palette::accent(),
            crate::palette::accent_hover(),
            crate::palette::on_accent(),
        )
    };
    div()
        .id(id)
        .h(px(height))
        .px(px(pad))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .rounded_full()
        .bg(fill)
        .hover(move |s| s.bg(over))
        .active(|s| s.opacity(theme::ACTIVE_OPACITY))
        .cursor_pointer()
        .map(crate::components::focus::keyboard_button)
        .on_click(move |_, _, cx| {
            // not the cover's own click under it
            cx.stop_propagation();
            if running {
                crate::services::games::close(&shop, &object_id);
            } else {
                crate::services::games::play(&shop, &object_id, cx);
            }
        })
        .when(!running, |d| {
            d.child(
                svg()
                    .path(icon("play"))
                    .size(px(glyph))
                    .flex_none()
                    .text_color(ink),
            )
        })
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(words))
                .font_weight(FontWeight::BOLD)
                .text_color(ink)
                .child(crate::app::tr(if running {
                    "game_details.close"
                } else {
                    "library.play"
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_pages_parts_dont_touch() {
        for (width, viewport) in [(960.0, 640.0), (1330.0, 800.0), (1850.0, 1020.0)] {
            let at = home(width, viewport, 7, true);
            let recent = at.recent.unwrap();
            assert!(at.hero + at.hero_h < recent);
            assert!(recent + HEADING + at.cover_h + RECENT_WORDS + RECENT_PLAY < at.line.unwrap());
            assert!(at.line.unwrap() + HEADING + LINE_HEIGHT < at.all);
            let covers = at.count as f32 * (at.cover_w + RECENT_GAP) - RECENT_GAP;
            assert!(at.cover_w >= RECENT_LEAST && covers <= width);
        }
        // one game played: neither covers nor the line
        let at = home(1330.0, 800.0, 0, false);
        assert_eq!((at.recent, at.line, at.count), (None, None, 0));
    }

    #[test]
    fn small_games_share_a_piece() {
        assert_eq!(named(&[1000.0, 600.0, 250.0, 5.0, 4.0, 1.0]), 3);
        // one left over keeps its own
        assert_eq!(named(&[1000.0, 600.0, 5.0]), 3);
        assert_eq!(named(&[10.0; 20]), NAMED_PIECES);
    }

    #[test]
    fn a_covers_colour_is_calmed() {
        let c = theme::hsla(calm([1.0, 0.0, 0.0]));
        assert!(c.saturation <= 0.43 && c.lightness <= 0.73);
        let c = theme::hsla(calm([0.0, 0.0, 0.02]));
        assert!(c.lightness >= 0.59);
    }
}
