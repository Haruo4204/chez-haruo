//! The options' row for a game's achievements: which Steam game it is, and
//! the search to say it is another one.

use gpui::{AnyElement, Context, Entity, IntoElement, ParentElement, Styled, div, prelude::*, px};
use gpui_elements::editable_text::EditableTextState;
use serde_json::{Map, Value};

use super::GamePage;
use super::options::key;
use crate::app::{tr, tr_with};
use crate::components::text_field::{FieldTheme, text_field, text_state};
use crate::components::{ButtonTheme, button, panel, toast};
use crate::search::{Suggestion, fetch_steam};
use crate::services::achievement_games::{self as games, Match};
use crate::theme::{self, hex};
use crate::ui_thread;

/// Answers shown.
const MOST: usize = 5;

enum Found {
    Waiting,
    Failed,
    Games(Vec<Suggestion>),
}

/// The search for the right game, while it is open.
pub(super) struct Finder {
    field: Entity<EditableTextState>,
    found: Found,
    asked: u64,
}

impl GamePage {
    pub(super) fn option_achievements(
        &self,
        shop: &str,
        object_id: &str,
        game: &Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if hydra_core::config::ONLINE_SERVICES
            || !matches!(shop, "steam" | "custom")
            || !(shop == "custom" || games::follows(shop, object_id))
        {
            return Vec::new();
        }
        let matched = games::matched(game);
        let steams = games::is_steams(shop, object_id);
        let finder = self.options.as_ref().and_then(|o| o.finder.as_ref());
        let hint = match &matched {
            Match::Off => tr("rewards.option_off"),
            Match::None => tr("rewards.option_none"),
            Match::Game(_) if steams => tr("rewards.option_steams"),
            Match::Game(name) => tr_with("rewards.option_game", &[("title", name.clone().into())]),
        };
        let change = button("options-achievements-change", ButtonTheme::Outline)
            .label(tr(match (&matched, finder) {
                (_, Some(_)) => "game_page.cancel",
                (Match::Game(_), None) => "rewards.change",
                _ => "rewards.choose",
            }))
            .on_click(cx.listener(|page: &mut GamePage, _, _, cx| page.toggle_finder(cx)));
        let off = matches!(matched, Match::Off);
        let controls = div()
            .flex()
            .gap(px(8.))
            .when(!off && !steams, |d| d.child(change))
            .when(!matches!(matched, Match::None), |d| {
                d.child(
                    button("options-achievements-switch", ButtonTheme::Outline)
                        .label(tr(if off {
                            "rewards.turn_on"
                        } else {
                            "rewards.turn_off"
                        }))
                        .on_click(cx.listener(move |page: &mut GamePage, _, _, cx| {
                            page.choose_achievements(
                                |key| {
                                    if off {
                                        games::turn_on(key)
                                    } else {
                                        games::choose(key, None)
                                    }
                                },
                                cx,
                            )
                        })),
                )
            });
        let mut rows = vec![
            panel::row(tr("game_details.achievements"), Some(hint), controls).into_any_element(),
        ];
        if let Some(finder) = finder {
            rows.push(self.render_finder(finder, cx));
        }
        rows
    }

    fn render_finder(&self, finder: &Finder, cx: &mut Context<Self>) -> AnyElement {
        let note = |key: &str| {
            div()
                .text_color(hex(theme::SUBTLE))
                .child(tr(key))
                .into_any_element()
        };
        let answers = match &finder.found {
            Found::Waiting => vec![note("rewards.searching")],
            Found::Failed => vec![note("rewards.search_failed")],
            Found::Games(list) if list.is_empty() => vec![note("rewards.search_empty")],
            Found::Games(list) => list
                .iter()
                .enumerate()
                .map(|(i, game)| {
                    let (id, title) = (game.object_id.clone(), game.title.clone());
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(div().flex_1().min_w_0().child(game.title.clone()))
                        .child(
                            button(("options-achievements-pick", i), ButtonTheme::Outline)
                                .small(true)
                                .label(tr("rewards.use_this"))
                                .on_click(cx.listener(move |page: &mut GamePage, _, _, cx| {
                                    page.choose_achievements(
                                        |key| games::choose(key, Some((&id, &title))),
                                        cx,
                                    )
                                })),
                        )
                        .into_any_element()
                })
                .collect(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        text_field(
                            "options-achievements-search",
                            &finder.field,
                            tr("rewards.search_placeholder"),
                            FieldTheme::Dark,
                        )
                        .on_action(cx.listener(
                            |page: &mut GamePage,
                             _: &gpui_elements::editable_text::actions::Enter,
                             _,
                             cx| page.find_game(cx),
                        )),
                    )
                    .child(
                        button("options-achievements-find", ButtonTheme::Outline)
                            .flex_none()
                            .label(tr("rewards.search"))
                            .on_click(
                                cx.listener(|page: &mut GamePage, _, _, cx| page.find_game(cx)),
                            ),
                    ),
            )
            .children(answers)
            .into_any_element()
    }

    fn toggle_finder(&mut self, cx: &mut Context<Self>) {
        let title = hydra_core::achievement_catalogue::plain_title(&self.title);
        let field = text_state(cx);
        field.update(cx, |field, cx| field.emplace(&title, cx));
        let Some(o) = self.options.as_mut() else {
            return;
        };
        if o.finder.take().is_none() {
            o.finder = Some(Finder {
                field,
                found: Found::Waiting,
                asked: 0,
            });
            self.find_game(cx);
        }
        cx.notify();
    }

    fn find_game(&mut self, cx: &mut Context<Self>) {
        let Some(finder) = self.options.as_mut().and_then(|o| o.finder.as_mut()) else {
            return;
        };
        let query = finder.field.read(cx).as_str().trim().to_string();
        if query.is_empty() {
            return;
        }
        finder.found = Found::Waiting;
        finder.asked += 1;
        let asked = finder.asked;
        let page = cx.entity().downgrade();
        ui_thread::spawn(
            "achievement-game-search",
            move || fetch_steam(&query, "english"),
            move |answer, cx| {
                let _ = page.update(cx, |page, cx| {
                    let finder = page.options.as_mut().and_then(|o| o.finder.as_mut());
                    if let Some(finder) = finder.filter(|f| f.asked == asked) {
                        finder.found = match answer {
                            Ok(mut list) => {
                                list.truncate(MOST);
                                Found::Games(list)
                            }
                            Err(_) => Found::Failed,
                        };
                        cx.notify();
                    }
                });
            },
        );
        cx.notify();
    }

    fn choose_achievements(
        &mut self,
        write: impl FnOnce(&str) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(o) = self.options.as_mut() else {
            return;
        };
        o.finder = None;
        if let Err(error) = write(&key(&o.shop, &o.object_id)) {
            log::error!(target: "achievements", "Failed to keep the choice: {error}");
            toast::error(tr("rewards.not_saved"), cx);
            return;
        }
        self.achievements = None;
        self.lazy.invalidate();
        self.refetch_achievements();
        crate::shell::reload_library(cx);
        cx.notify();
    }
}
