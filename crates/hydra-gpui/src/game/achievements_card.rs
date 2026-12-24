//! The game page's achievements: how many are unlocked, the latest ones and
//! the way to the whole list.

use std::time::Instant;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, img, prelude::*, px,
};

use super::GamePage;
use super::page::card;
use crate::app::{i18n, tr, tr_with};
use crate::components::pixel_bar::pixel_bar;
use crate::components::{ButtonTheme, button};
use crate::nav::NavEvent;
use crate::theme::{self, hex};

const LATEST: usize = 3;
const PICTURE: f32 = 40.0;

impl GamePage {
    pub(super) fn render_achievements_card(
        &mut self,
        _now: Instant,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let list = self.achievements.clone().filter(|list| !list.is_empty())?;
        let mut unlocked: Vec<_> = list.iter().filter(|a| a.unlocked).collect();
        unlocked.sort_by_key(|a| std::cmp::Reverse(a.unlock_time.unwrap_or(0)));
        let (done, total) = (unlocked.len(), list.len());
        let language = i18n().language().to_string();
        let latest: Vec<AnyElement> = unlocked
            .into_iter()
            .take(LATEST)
            .map(|a| {
                let key = format!("ach:{}", a.name);
                let size = PICTURE as u32;
                self.images
                    .request(&key, &a.icon, super::Recipe::Fill(size, size));
                let picture = self.images.get(&key).map(|i| i.image.clone());
                let date = a
                    .unlock_time
                    .map(|ms| hydra_i18n::date::format_date_time(&language, ms))
                    .unwrap_or_default();
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(PICTURE))
                            .flex_none()
                            .bg(hex(theme::BACKGROUND))
                            .children(picture.map(|p| img(p).size(px(PICTURE)))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(crate::card::one_line(
                                a.display_name.clone().into(),
                                theme::BODY_SIZE,
                                20.0,
                                hex(theme::MUTED),
                            ))
                            .child(crate::card::one_line(
                                date.into(),
                                theme::SMALL_SIZE,
                                18.0,
                                hex(theme::SUBTLE),
                            )),
                    )
                    .into_any_element()
            })
            .collect();
        let path = crate::nav::achievements_path(
            &self.achievement_target.0,
            &self.achievement_target.1,
            &self.title,
            None,
        );
        let see_all = button("see-all-achievements", ButtonTheme::Outline)
            .small(true)
            .label(tr("rewards.see_all"))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(NavEvent::Navigate(path.clone()))))
            .into_any_element();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .text_color(hex(theme::BODY))
                    .child(if self.achievements_unknown {
                        unknown_text(&self.achievement_target, total)
                    } else {
                        count_text(done, total)
                    }),
            )
            .when(!self.achievements_unknown, |d| {
                d.child(pixel_bar(done as f32 / total as f32, 20, 14.0))
            })
            .when(done == total, |d| d.child(trophy()))
            .children(latest)
            .into_any_element();
        Some(card(
            "achievements",
            self.tr("game_details.achievements"),
            Some(see_all),
            content,
        ))
    }
}

pub(crate) fn count_text(done: usize, total: usize) -> SharedString {
    tr_with(
        "rewards.count",
        &[
            ("done", (done as i64).into()),
            ("total", (total as i64).into()),
        ],
    )
}

/// Said in place of a count of none, which would be a guess.
pub(crate) fn unknown_text((shop, object_id): &(String, String), total: usize) -> SharedString {
    let key = if crate::services::achievement_games::is_steams(shop, object_id) {
        "rewards.unknown"
    } else {
        "rewards.unknown_other"
    };
    tr_with(key, &[("total", (total as i64).into())])
}

/// The game's trophy: everything is unlocked.
pub(crate) fn trophy() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            gpui::svg()
                .path(crate::assets::icon("trophy"))
                .size(px(24.))
                .flex_none()
                .text_color(crate::palette::accent()),
        )
        .child(
            div()
                .font_family(theme::PIXEL)
                .font_features(theme::pixel_features())
                .text_size(px(22.))
                .text_color(crate::palette::accent())
                .child(tr("rewards.trophy")),
        )
}
