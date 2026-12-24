//! All of one game's achievements: how far it is, and each one with what it
//! is worth and how many players have it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement,
    Render, RenderImage, SharedString, Styled, Window, div, img, prelude::*, px, relative, svg,
};
use gpui_elements::editable_text::{EditableTextState, TextChanged};
use hydra_core::achievement_list::{
    self as lists, SearchNormalization, Sort, Status, filter_and_sort,
};
use hydra_core::achievement_rewards::{self as rewards, Progress};
use hydra_core::achievements::Achievement;
use hydra_media::images::{self as media, Op};

use crate::app::{self, i18n, tr, tr_with};
use crate::assets::icon;
use crate::components::pixel_bar::pixel_bar;
use crate::components::select::{Select, SelectOption};
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, ScrollArea, button, panel};
use crate::game::achievements_card::{count_text, trophy, unknown_text};
use crate::nav::NavEvent;
use crate::palette;
use crate::theme::{self, hex};
use crate::ui_thread;

const PADDING: f32 = 32.0;
const MAX_WIDTH: f32 = 960.0;
const PICTURE: f32 = 56.0;
/// Rows at a time.
const STEP: usize = 60;

enum Load {
    Waiting,
    /// Steam's list isn't here and can't be asked for.
    Failed,
    Done,
}

pub struct AchievementListPage {
    scroll: ScrollArea,
    game: (String, String),
    title: SharedString,
    load: Load,
    list: Vec<Achievement>,
    progress: Progress,
    /// Nothing says which are unlocked.
    unknown: bool,
    asked: u64,
    field: Entity<EditableTextState>,
    query: String,
    status: Status,
    sort: Sort,
    select: Select,
    shown: usize,
    /// Hidden ones the user looked at.
    revealed: HashSet<String>,
    images: HashMap<String, Option<Arc<RenderImage>>>,
    _subs: Vec<gpui::Subscription>,
}

impl EventEmitter<NavEvent> for AchievementListPage {}

impl AchievementListPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let field = text_state(cx);
        let mut subs = vec![
            cx.subscribe(&field, |page: &mut Self, field, _: &TextChanged, cx| {
                page.query = field.read(cx).as_str().to_string();
                page.shown = STEP;
                cx.notify();
            }),
        ];
        if let Some(updates) = crate::services::achievements::updates(cx) {
            subs.push(cx.observe(&updates, |page: &mut Self, updates, cx| {
                let ours = updates.read(cx).last.as_ref().is_none_or(|(shop, id, _)| {
                    (shop.as_str(), id.as_str()) == (page.game.0.as_str(), page.game.1.as_str())
                });
                if ours && !page.game.0.is_empty() {
                    page.read(cx);
                }
            }));
        }
        AchievementListPage {
            scroll: ScrollArea::new().with_end_space(),
            game: Default::default(),
            title: Default::default(),
            load: Load::Waiting,
            list: Vec::new(),
            progress: Progress::default(),
            unknown: false,
            asked: 0,
            field,
            query: String::new(),
            status: Status::All,
            sort: Sort::RecentlyUnlocked,
            select: Select::default(),
            shown: STEP,
            revealed: HashSet::new(),
            images: HashMap::new(),
            _subs: subs,
        }
    }

    pub fn open(&mut self, shop: &str, object_id: &str, title: &str, cx: &mut Context<Self>) {
        let game = (shop.to_string(), object_id.to_string());
        if game != self.game {
            self.game = game;
            self.load = Load::Waiting;
            self.list.clear();
            self.revealed.clear();
            self.status = Status::All;
            self.field.update(cx, |field, cx| field.emplace("", cx));
            self.query.clear();
        }
        self.title = title.to_string().into();
        self.shown = STEP;
        self.scroll.reset();
        crate::services::achievements::viewing("achievements", shop, object_id);
        self.read(cx);
        cx.notify();
    }

    pub fn release(&mut self, window: &mut Window) {
        for (_, image) in self.images.drain() {
            if let Some(image) = image {
                let _ = window.drop_image(image);
            }
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let (shop, id) = self.game.clone();
        let (api, db) = (app::api(), app::db());
        let page = cx.entity().downgrade();
        ui_thread::spawn(
            "achievement-list",
            move || {
                let list = crate::services::achievements::sync_and_get(&api, &db, &shop, &id)
                    .map_err(|e| log::warn!(target: "achievements", "list: {e}"));
                let progress = hydra_core::achievement_catalogue::app_id(&db, &shop, &id)
                    .and_then(|app_id| rewards::progress(&db, &app_id))
                    .unwrap_or_default();
                let unknown = crate::services::achievements::unlocks_unknown(&shop, &id);
                (list, progress, unknown)
            },
            move |(list, progress, unknown), cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.asked != asked {
                        return;
                    }
                    match list {
                        Ok(list) => {
                            page.list = list;
                            page.progress = progress;
                            page.unknown = unknown;
                            page.load = Load::Done;
                        }
                        Err(()) if page.list.is_empty() => page.load = Load::Failed,
                        Err(()) => {}
                    }
                    cx.notify();
                });
            },
        );
    }

    fn picture(&mut self, url: &str, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some(image) = self.images.get(url) {
            return image.clone();
        }
        self.images.insert(url.to_string(), None);
        if url.is_empty() {
            return None;
        }
        let page = cx.entity().downgrade();
        let key = url.to_string();
        let side = (PICTURE * app::scale()).ceil() as u32;
        app::loader().run(move |http| {
            let source: media::Source = key.clone().into();
            let Some(decoded) =
                media::fetch(http, &source).and_then(|bytes| media::open_bytes(&bytes))
            else {
                return;
            };
            let op = Op::Cover {
                width: side,
                height: side,
            };
            let frame = ::image::Frame::new(media::to_pixels(decoded, op).into_bgra());
            let image = Arc::new(RenderImage::new(vec![frame]));
            ui_thread::invoke(move |cx| {
                let _ = page.update(cx, |page, cx| {
                    page.images.insert(key, Some(image));
                    cx.notify();
                });
            });
        });
        None
    }

    fn row(&mut self, at: usize, language: &str, cx: &mut Context<Self>) -> AnyElement {
        let a = self.list[at].clone();
        let hidden = lists::is_concealed(&a, false) && !self.revealed.contains(&a.name);
        let picture = if hidden {
            None
        } else {
            self.picture(&a.icon, cx)
        };
        // what it was worth when it was unlocked
        let worth = self
            .progress
            .unlocks
            .iter()
            .find(|u| u.name == a.name.to_uppercase())
            .map(|u| u.points)
            .or(a.points)
            .unwrap_or_default();
        let (name, about): (SharedString, SharedString) = if hidden {
            (
                tr("achievement.hidden_achievement"),
                tr("rewards.hidden_hint"),
            )
        } else {
            (a.display_name.clone().into(), a.description.clone().into())
        };
        let mut facts: Vec<String> = Vec::new();
        if let Some(ms) = a.unlock_time.filter(|_| a.unlocked) {
            facts.push(hydra_i18n::date::format_date_time(language, ms));
        }
        if let Some(percent) = a.global_unlock_percentage {
            let percent = format!("{percent:.1}");
            facts.push(app::tr_with_string(
                "rewards.players",
                &[("percent", percent.into())],
            ));
        }
        let key = a.name.clone();
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .size(px(PICTURE))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hex(theme::BACKGROUND))
                    .children(picture.map(|p| img(p).size(px(PICTURE)).grayscale(!a.unlocked)))
                    .when(hidden, |d| {
                        d.child(
                            svg()
                                .path(icon("lock"))
                                .size(px(24.))
                                .text_color(hex(theme::SUBTLE)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_color(hex(if a.unlocked {
                                theme::MUTED
                            } else {
                                theme::BODY
                            }))
                            .child(name),
                    )
                    .when(!about.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(theme::HINT_SIZE))
                                .text_color(hex(theme::BODY))
                                .child(about),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(hex(theme::SUBTLE))
                            .child(facts.join("  ·  ")),
                    ),
            )
            .when(hidden, |d| {
                d.child(
                    button(
                        SharedString::from(format!("reveal-{key}")),
                        ButtonTheme::Outline,
                    )
                    .small(true)
                    .label(tr("rewards.show"))
                    .on_click(cx.listener(move |page: &mut Self, _, _, cx| {
                        page.revealed.insert(key.clone());
                        cx.notify();
                    })),
                )
            })
            .child(
                div()
                    .flex_none()
                    .w(px(56.))
                    .flex()
                    .justify_end()
                    .font_family(theme::PIXEL)
                    .font_features(theme::pixel_features())
                    .text_size(px(22.))
                    .text_color(if a.unlocked {
                        palette::accent()
                    } else {
                        hex(theme::SUBTLE)
                    })
                    .child(if a.unlocked {
                        format!("+{worth}")
                    } else {
                        worth.to_string()
                    }),
            )
            .into_any_element()
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let note = |key: &str| {
            vec![
                div()
                    .text_color(hex(theme::BODY))
                    .child(tr(key))
                    .into_any_element(),
            ]
        };
        match self.load {
            Load::Waiting => return note("rewards.loading"),
            Load::Failed => return note("rewards.failed"),
            Load::Done if self.list.is_empty() => return note("rewards.none"),
            Load::Done => {}
        }
        let (all, unlocked, locked) = lists::status_counts(&self.list);
        let earned = i18n().format_number(self.progress.points() as f64);
        let head = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_color(hex(theme::BODY))
                    .child(if self.unknown {
                        unknown_text(&self.game, all)
                    } else {
                        count_text(unlocked, all)
                    })
                    .when(!self.unknown, |d| {
                        d.child(tr_with("rewards.points", &[("points", earned.into())]))
                    }),
            )
            .when(!self.unknown, |d| {
                d.child(pixel_bar(unlocked as f32 / all as f32, 40, 18.0))
            })
            .when(self.progress.completed_at.is_some(), |d| d.child(trophy()));

        let weak = cx.entity().downgrade();
        let tab = |key: &str, count: usize| tr_with(key, &[("count", (count as i64).into())]);
        let tabs = panel::tabs(
            "achievements",
            [
                ("all", tab("achievement.filter_all", all)),
                ("unlocked", tab("achievement.filter_unlocked", unlocked)),
                ("locked", tab("achievement.filter_locked", locked)),
            ],
            self.status.as_str(),
            std::rc::Rc::new(move |id, _, cx| {
                let _ = weak.update(cx, |page, cx| {
                    page.status = Status::parse(id);
                    page.shown = STEP;
                    cx.notify();
                });
            }),
        );
        let options: Vec<SelectOption> = [
            (Sort::RecentlyUnlocked, "achievement.sort_recently_unlocked"),
            (Sort::MostCommon, "achievement.sort_most_common"),
            (Sort::MostRare, "achievement.sort_most_rare"),
        ]
        .iter()
        .map(|(sort, key)| SelectOption::new(sort.as_str(), tr(key)))
        .collect();
        let sort = self.select.render(
            "achievements-sort",
            &options,
            self.sort.as_str(),
            false,
            window,
            cx,
            |page: &mut Self| &mut page.select,
            |page: &mut Self, value, _, cx| {
                page.sort = Sort::parse(&value);
                cx.notify();
            },
        );
        let tools = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().child(text_field(
                "achievements-search",
                &self.field,
                tr("achievement.search_achievements"),
                FieldTheme::Primary,
            )))
            .child(div().w(px(220.)).flex_none().child(sort));

        let visible = {
            let revealed = &self.revealed;
            filter_and_sort(
                &self.list,
                &self.query,
                self.status,
                self.sort,
                |a| lists::is_concealed(a, false) && !revealed.contains(&a.name),
                SearchNormalization::CharMap,
            )
        };
        let language = i18n().language().to_string();
        let more = visible.len().saturating_sub(self.shown);
        let rows: Vec<AnyElement> = visible
            .into_iter()
            .take(self.shown)
            .map(|at| self.row(at, &language, cx))
            .collect();
        let mut out = vec![
            head.into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(tabs)
                .child(tools)
                .into_any_element(),
        ];
        out.push(if rows.is_empty() {
            div()
                .text_color(hex(theme::BODY))
                .child(tr("achievement.no_achievements_found"))
                .into_any_element()
        } else {
            panel::rows(rows).into_any_element()
        });
        if more > 0 {
            out.push(
                div()
                    .flex()
                    .justify_center()
                    .child(
                        button("achievements-more", ButtonTheme::Outline)
                            .label(tr_with(
                                "rewards.show_more",
                                &[("count", (more as i64).into())],
                            ))
                            .on_click(cx.listener(|page: &mut Self, _, _, cx| {
                                page.shown += STEP;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

impl Render for AchievementListPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = crate::shell::container_width() - 9.0;
        let width = (page - 2.0 * PADDING).clamp(280.0, MAX_WIDTH);
        let body = self.body(window, cx);
        let content = div()
            .w_full()
            .px(px(((page - width) / 2.0).max(0.0)))
            .py(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(
                div()
                    .font_family(theme::PIXEL)
                    .font_features(theme::pixel_features())
                    .text_size(px(33.))
                    .child(self.title.clone()),
            )
            .children(body);
        let body = self.scroll.render(Instant::now(), window, content);
        div()
            .id("achievement-list")
            .relative()
            .size_full()
            .bg(hex(theme::BACKGROUND))
            .text_size(px(theme::BODY_SIZE))
            .line_height(relative(1.362))
            .text_color(hex(theme::MUTED))
            .on_scroll_wheel(cx.listener(|page: &mut Self, ev, _, cx| {
                if page.scroll.wheel(ev) {
                    cx.notify();
                }
            }))
            .child(body)
    }
}
