//! The results column: the rows, the skeleton,
//! and the pagination.

use std::time::Instant;

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, canvas, div,
    linear_color_stop, linear_gradient, prelude::*, px, svg,
};
use gpui_elements::editable_text::TextChanged;
use image::imageops::FilterType;

use super::{CataloguePage, data, language};
use crate::app::{self, tr};
use crate::assets::icon;
use crate::components::skeleton::skeleton;
use crate::components::{ButtonTheme, button, focus};
use crate::geom::{cover_fit, image_aspect};
use crate::nav::{GameRoute, NavEvent};
use crate::theme::{self, black, hex, white};

/// Decode a result's cover at its drawn size (200px wide) and hand it back.
pub(super) fn load_cover(
    page: &mut CataloguePage,
    index: usize,
    request: u64,
    cx: &mut Context<CataloguePage>,
) {
    let Some(url) = page.results.get(index).and_then(|i| i.cover_url.clone()) else {
        return;
    };
    let scale = app::scale();
    let weak = cx.entity().downgrade();
    app::loader().run(move |http| {
        let source: hydra_media::images::Source = url.clone().into();
        let Some(img) = hydra_media::images::fetch(http, &source)
            .and_then(|bytes| hydra_media::images::open_bytes(&bytes))
        else {
            return;
        };
        let w = (200.0 * scale).ceil() as u32;
        let h = (103.0 * scale).ceil() as u32;
        let cover = img.resize_to_fill(w, h, FilterType::CatmullRom);
        let cover = crate::images::render_image(cover.to_rgba8());
        crate::ui_thread::invoke(move |cx| {
            let _ = weak.update(cx, |page, cx| {
                if page.request == request
                    && let Some(item) = page.results.get_mut(index)
                {
                    item.cover = Some(cover);
                    cx.notify();
                } else {
                    page.retired.push(cover);
                }
            });
        });
    });
}

fn localized_genres(page: &CataloguePage, genres: &[String]) -> Vec<String> {
    let language = language();
    let en = page.genres.get("en");
    let local = page.genres.get(&language);
    genres
        .iter()
        .map(|genre| {
            en.and_then(|en| en.iter().position(|e| e == genre))
                .and_then(|i| local?.get(i).cloned())
                .unwrap_or_else(|| genre.clone())
        })
        .collect()
}

fn plus_button(
    id: (&'static str, usize),
    added: bool,
    adding: bool,
    hover_t: f32,
) -> gpui::Stateful<gpui::Div> {
    let tooltip = if added {
        tr("game_details.already_in_library")
    } else {
        tr("game_details.add_to_library")
    };
    // button.game-item__plus-wrapper
    let slot = Some(crate::custom_theme::slot::GAME_ITEM_PLUS);
    // a theme's plain opacity is the resting one: the card's hover (1) and
    // :disabled (0.5) are more specific rules in the stylesheet store themes
    // were written against
    let rest = slot
        .and_then(|slot| {
            crate::custom_theme::with_style(slot, hydra_theme::State::Normal, |s| s.opacity)
        })
        .flatten()
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    // added or being added: the check at 0.5
    let opacity = if added || adding {
        0.5
    } else {
        rest + (1.0 - rest) * hover_t
    };
    // the button's `title` (shown on the disabled check too)
    let button = div()
        .id(id)
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .rounded(px(999.))
        .p(px(2.))
        .when_some(slot, |d, slot| {
            crate::custom_theme::apply::with_hover(
                crate::custom_theme::apply::surface(d, slot, 999.),
                slot,
            )
        })
        .opacity(opacity)
        .when(!added && !adding, |d| d.cursor_pointer())
        // a <button> (disabled once added): no ring (its outline uses the
        // undefined --color-primary), shown while keyboard-focused
        .when(!added && !adding, |d| {
            focus::keyboard_button_plain(d).focus_visible(|s| s.opacity(1.0))
        })
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            svg()
                .path(icon(if added { "check" } else { "plus" }))
                .size(px(16.))
                .text_color(
                    slot.and_then(crate::custom_theme::apply::text_color)
                        .unwrap_or(hex(theme::MUTED)),
                ),
        );
    crate::components::title_tip::title(button, tooltip)
}

/// The ProtonDB badge's tier: the first of tier, bestReportedTier,
/// protondbSupportBadge and protondbSupportBadges[0], lowercased, when it
/// is a ProtonDB tier.
pub fn proton_tier(game: &serde_json::Value) -> Option<&'static str> {
    let raw = ["tier", "bestReportedTier", "protondbSupportBadge"]
        .iter()
        .find_map(|key| game.get(*key).and_then(serde_json::Value::as_str))
        .or_else(|| {
            game.get("protondbSupportBadges")?
                .as_array()?
                .first()?
                .as_str()
        })?;
    let value = raw.trim().to_lowercase();
    ["borked", "bronze", "silver", "gold", "platinum"]
        .into_iter()
        .find(|tier| *tier == value)
}

/// The ProtonDB badge: the logo and the tier's name on its color, 8px from
/// the cover's bottom-right corner; it lets the pointer through (no `title`
/// shows).
fn proton_badge(tier: &'static str) -> AnyElement {
    let (bg, light_text) = match tier {
        "gold" => (theme::rgba8(207, 181, 59, 1.0), false),
        "silver" => (theme::rgba8(166, 166, 166, 1.0), false),
        "bronze" => (theme::rgba8(205, 127, 50, 1.0), true),
        "borked" => (hex(0xd72626), true),
        _ => (theme::rgba8(180, 199, 220, 1.0), false),
    };
    div()
        .absolute()
        .right(px(8.))
        .bottom(px(8.))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(black(0.25))
        .bg(bg)
        .shadow(vec![
            BoxShadow::new(px(0.), px(2.), black(0.28)).blur_radius(px(4.)),
        ])
        .text_size(px(theme::SMALL_SIZE))
        .line_height(px(theme::SMALL_SIZE * 1.25))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if light_text {
            hex(0xffffff)
        } else {
            hex(0x0a0a0a)
        })
        .whitespace_nowrap()
        .child(
            gpui::img(SharedString::from("icons/protondb-logo.svg"))
                .size(px(12.))
                .flex_none()
                .opacity(0.95),
        )
        .child(tr(&format!("game_details.protondb_tier_{tier}")))
        .into_any_element()
}

fn modern_item(
    page: &CataloguePage,
    index: usize,
    now: Instant,
    library: &std::collections::HashSet<String>,
    cx: &mut Context<CataloguePage>,
) -> AnyElement {
    let item = &page.results[index];
    let t = item.hover.value(now);
    let key = format!("{}:{}", item.shop, item.object_id);
    let added = library.contains(&key);
    let adding = page.adding.contains(&key);
    let genres = localized_genres(page, &item.genres);
    let cover = item.cover.clone();
    let has_cover = item.cover_url.is_some();
    let proton = item.proton.filter(|_| data::show_proton());
    let route = GameRoute {
        shop: item.shop.clone(),
        object_id: item.object_id.clone(),
        title: item.title.to_string(),
    };
    let cover_radii =
        crate::custom_theme::apply::radii(crate::custom_theme::slot::GAME_ITEM_COVER_WRAPPER, 0.);
    let cover_box = div()
        .relative()
        .w(px(200.))
        .h(px(103.))
        .flex_none()
        .overflow_hidden()
        .border_r_1()
        .border_color(theme::border())
        // .game-item__cover-wrapper > img.game-item__cover: the wrapper
        // (200x103, overflow hidden) crops the image, so the cover's own
        // size never sizes the box (a `height: 100%` is the wrapper's)
        .map(|d| crate::custom_theme::apply::base(d, crate::custom_theme::slot::GAME_ITEM_COVER))
        // div.game-item__cover-wrapper: a theme's size (an aspect-ratio
        // too), its margins, border and corners
        .map(|d| {
            let slot = crate::custom_theme::slot::GAME_ITEM_COVER_WRAPPER;
            crate::custom_theme::apply::boxed(
                crate::custom_theme::apply::surface(d, slot, 0.),
                slot,
                crate::custom_theme::apply::BoxProps {
                    margin: true,
                    ..crate::custom_theme::apply::BoxProps::SIZE
                },
            )
        })
        .map(|d| {
            if has_cover {
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            if let Some(cover) = cover {
                                let fit = cover_fit(bounds, image_aspect(&cover));
                                let _ = window.paint_image(
                                    bounds,
                                    fit,
                                    cover_radii,
                                    0.0,
                                    cover,
                                    0,
                                    false,
                                );
                            }
                        },
                    )
                    .size_full(),
                )
            } else {
                // linear-gradient(90deg, white .1, .05, .1) with the question mark
                d.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            canvas(
                                |_, _, _| (),
                                |bounds, _, window, _| {
                                    let half = gpui::Bounds {
                                        origin: bounds.origin,
                                        size: gpui::size(
                                            bounds.size.width / 2.0,
                                            bounds.size.height,
                                        ),
                                    };
                                    let right = gpui::Bounds {
                                        origin: gpui::point(
                                            bounds.origin.x + bounds.size.width / 2.0,
                                            bounds.origin.y,
                                        ),
                                        size: half.size,
                                    };
                                    window.paint_quad(gpui::PaintQuad::new(half).background(
                                        linear_gradient(
                                            90.,
                                            linear_color_stop(white(0.1), 0.),
                                            linear_color_stop(white(0.05), 1.),
                                        ),
                                    ));
                                    window.paint_quad(gpui::PaintQuad::new(right).background(
                                        linear_gradient(
                                            90.,
                                            linear_color_stop(white(0.05), 0.),
                                            linear_color_stop(white(0.1), 1.),
                                        ),
                                    ));
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            svg()
                                .path(icon("question"))
                                .size(px(28.))
                                .text_color(hex(theme::BODY)),
                        ),
                )
            }
        })
        // the ProtonDB badge (Linux)
        .children(proton.map(proton_badge));
    let details = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(4.))
        .py(px(16.))
        .min_w_0()
        // div.game-item__details
        .map(|d| {
            let slot = crate::custom_theme::slot::GAME_ITEM_DETAILS;
            crate::custom_theme::apply::boxed(
                crate::custom_theme::apply::base(d, slot),
                slot,
                crate::custom_theme::apply::BoxProps::INNER,
            )
        })
        // the title: body size, muted, one line elided
        .child(
            div()
                .w_full()
                .text_size(px(theme::BODY_SIZE))
                .text_color(hex(theme::MUTED))
                // .game-item__details > span
                .map(|d| {
                    crate::custom_theme::apply::text(d, crate::custom_theme::slot::GAME_ITEM_TITLE)
                })
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(item.title.clone()),
        )
        .child(if genres.is_empty() {
            div()
                .mb(px(4.))
                .text_size(px(theme::SMALL_SIZE))
                .italic()
                .text_color(white(0.35))
                .child(tr("catalogue.no_genres"))
        } else {
            div()
                .mb(px(4.))
                .text_size(px(theme::SMALL_SIZE))
                .text_color(hex(theme::BODY))
                // span.game-item__genres
                .map(|d| {
                    crate::custom_theme::apply::text(d, crate::custom_theme::slot::GAME_ITEM_GENRES)
                })
                .child(genres.join(", "))
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(item.sources.iter().map(|s| {
                    crate::components::badge::flat_badge_in(
                        crate::custom_theme::slot::GAME_ITEM_BADGE,
                        s.clone(),
                    )
                })),
        );
    div()
        .id(("catalogue-item", index))
        // the card's link: a tab stop, no ring (var(--color-primary))
        .map(focus::keyboard_link_plain)
        .relative()
        .w_full()
        .min_h(px(103.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::border())
        .bg(hex(theme::DARK_BACKGROUND))
        .map(|d| crate::custom_theme::apply::surface(d, crate::custom_theme::slot::GAME_ITEM, 4.))
        .map(|d| {
            crate::custom_theme::apply::boxed(
                d,
                crate::custom_theme::slot::GAME_ITEM,
                crate::custom_theme::apply::BoxProps::INNER,
            )
        })
        .map(|d| crate::custom_theme::apply::with_hover(d, crate::custom_theme::slot::GAME_ITEM))
        .map(|d| crate::custom_theme::apply::transitions(d, crate::custom_theme::slot::GAME_ITEM))
        .overflow_hidden()
        .cursor_pointer()
        .on_hover(
            cx.listener(move |page: &mut CataloguePage, hovered: &bool, _, cx| {
                if let Some(item) = page.results.get_mut(index) {
                    item.hover
                        .set(if *hovered { 1.0 } else { 0.0 }, Instant::now());
                    crate::game::prefetch::hovered(&item.shop, &item.object_id, *hovered);
                }
                cx.notify();
            }),
        )
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(NavEvent::game(route.clone()))))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .w_full()
                .bg(white(0.05 * t))
                .child(cover_box)
                .child(details),
        )
        .child(
            plus_button(("catalogue-plus", index), added, adding, t).on_click(cx.listener(
                move |page: &mut CataloguePage, _, _, cx| {
                    cx.stop_propagation();
                    page.add_to_library(index, cx);
                },
            )),
        )
        // a theme's .game-item animation (entrances)
        .map(|d| {
            crate::custom_theme::apply::animate(
                d,
                crate::custom_theme::slot::GAME_ITEM,
                ("theme-anim-item", index),
            )
        })
}

pub(super) fn results(
    page: &mut CataloguePage,
    now: Instant,
    width: f32,
    cx: &mut Context<CataloguePage>,
) -> AnyElement {
    let skeleton_on = !page.search_failed
        && (page.loading
            || page.results_page != page.page
            || page.results_title != page.filters.title);
    let mut cells: Vec<AnyElement> = Vec::new();
    let error = page.search_failed.then(|| {
        const LOAD_ERROR_ROW_GAP: f32 = 8.;

        div()
            .flex()
            .items_center()
            .gap(px(LOAD_ERROR_ROW_GAP))
            .child(tr("catalogue.page_load_failed"))
            .child(
                button("retry-catalogue-page", ButtonTheme::Outline)
                    .label(tr("catalogue.retry_page"))
                    .on_click(cx.listener(|page: &mut CataloguePage, _, _, cx| page.refresh(cx))),
            )
    });
    if skeleton_on {
        for _ in 0..data::PAGE_SIZE {
            cells.push({
                div()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(white(0.15))
                    .overflow_hidden()
                    .child(skeleton(None, 103., 4., page.started, hex(0x444444)))
                    .into_any_element()
            });
        }
    } else if !page.search_failed {
        let library = app::library_keys();
        for index in 0..page.results.len() {
            cells.push(modern_item(page, index, now, &library, cx));
        }
    }
    let pagination = pagination(page, cx);
    // div.catalogue__games-container
    let games = |d: gpui::Div| {
        let d = crate::custom_theme::apply::surface(
            d.relative(),
            crate::custom_theme::slot::CATALOGUE_GAMES,
            0.,
        );
        crate::custom_theme::apply::boxed(
            d,
            crate::custom_theme::slot::CATALOGUE_GAMES,
            crate::custom_theme::apply::BoxProps::INNER,
        )
    };
    {
        // a theme's div.catalogue__games-container grid
        // (`grid-template-columns: repeat(4, 24%)`): its rows of items
        let (themed, row_gap, column_gap) =
            crate::custom_theme::apply::grid(crate::custom_theme::slot::CATALOGUE_GAMES);
        let column_gap = column_gap.unwrap_or(0.);
        // its own box: the results' width (beside the filter rail, inside
        // the page's padding) less its padding; the page's before the
        // first layout
        let measured = page.results_w.get();
        let grid_w = if measured > 0.0 {
            (measured
                - crate::custom_theme::apply::padding_x(crate::custom_theme::slot::CATALOGUE_GAMES))
            .max(0.0)
        } else {
            width
        };
        let cells: Vec<AnyElement> = match themed.map(|c| c.count(grid_w, column_gap)) {
            Some(columns) if columns > 1 => {
                let mut rows = Vec::new();
                let mut cells = cells.into_iter().peekable();
                while cells.peek().is_some() {
                    let row: Vec<_> = cells.by_ref().take(columns).collect();
                    let missing = columns - row.len();
                    rows.push(
                        div()
                            .flex()
                            .gap(px(column_gap))
                            .children(row.into_iter().map(|c| div().flex_1().min_w_0().child(c)))
                            .children((0..missing).map(|_| div().flex_1()))
                            .into_any_element(),
                    );
                }
                rows
            }
            _ => cells,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(row_gap.unwrap_or(8.)))
            .map(games)
            .children(error)
            .children(cells)
            .child(pagination)
            .into_any_element()
    }
}

fn pagination(page: &mut CataloguePage, cx: &mut Context<CataloguePage>) -> AnyElement {
    let total = page.count.div_ceil(data::PAGE_SIZE as u64) as usize;
    let current = page.page;
    let container = div().flex().justify_end().items_center().mt(px(16.));
    if total <= 1 {
        return container.into_any_element();
    }
    let i18n = app::i18n();
    let mut start = current.saturating_sub(1).max(1);
    let mut end = start + 4;
    if end > total {
        end = total;
        start = end.saturating_sub(4).max(1);
    }
    let leading_jump = end >= total && start > 1;
    let trailing_jump = end < total;
    let square = |id: SharedString, theme: ButtonTheme| button(id, theme);
    let page_button = |n: usize, cx: &mut Context<CataloguePage>| {
        square(
            format!("page-{n}").into(),
            if n == current {
                ButtonTheme::Primary
            } else {
                ButtonTheme::Outline
            },
        )
        .theme_slot(if n == current {
            crate::custom_theme::slot::PAGINATION_BUTTON_ACTIVE
        } else {
            crate::custom_theme::slot::PAGINATION_BUTTON
        })
        .label(i18n.format_number(n as f64))
        .w(px(40.))
        .px_0()
        .on_click(cx.listener(move |page: &mut CataloguePage, _, _, cx| page.set_page(n, cx)))
        .into_any_element()
    };
    // the arrows name what they do in a tooltip
    let arrow = |id: &'static str,
                 glyph: &'static str,
                 size: f32,
                 target: usize,
                 disabled: bool,
                 cx: &mut Context<CataloguePage>| {
        // English defaults: no locale has these keys
        let (key, default) = match id {
            "page-first" => ("catalogue.go_to_first_page", "Go to first page"),
            "page-prev" => ("catalogue.go_to_previous_page", "Go to previous page"),
            "page-next" => ("catalogue.go_to_next_page", "Go to next page"),
            _ => ("catalogue.go_to_last_page", "Go to last page"),
        };
        let tip = crate::app::tr_or(key, default);
        let el =
            div().id(SharedString::from(format!("{id}-tip"))).child(
                square(id.into(), ButtonTheme::Outline)
                    .theme_slot(crate::custom_theme::slot::PAGINATION_BUTTON)
                    .disabled(disabled)
                    .glyph(glyph, size)
                    .w(px(40.))
                    .px_0()
                    .on_click(cx.listener(move |page: &mut CataloguePage, _, _, cx| {
                        page.set_page(target, cx)
                    })),
            );
        crate::components::tooltip::attach(el, id, tip, crate::components::tooltip::Place::Top)
            .into_any_element()
    };
    let jump = |page: &mut CataloguePage, cx: &mut Context<CataloguePage>| -> AnyElement {
        if let Some(state) = page.jump.clone() {
            return div()
                .id("page-jump")
                .w(px(40.))
                .h(px(40.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::SMALL_SIZE))
                .on_key_down(cx.listener(
                    move |page: &mut CataloguePage, ev: &KeyDownEvent, _, cx| {
                        match ev.keystroke.key.as_str() {
                            "enter" => {
                                let total = page.count.div_ceil(data::PAGE_SIZE as u64) as i32;
                                let text = page
                                    .jump
                                    .as_ref()
                                    .map(|j| j.read(cx).as_str().to_string())
                                    .unwrap_or_default();
                                let value = data::jump_value(&text, total);
                                if let Ok(n) = value.parse::<usize>() {
                                    page.set_page(n, cx);
                                }
                                page.jump = None;
                                cx.notify();
                            }
                            "escape" => {
                                page.jump = None;
                                cx.notify();
                            }
                            _ => {}
                        }
                    },
                ))
                .on_mouse_down_out(cx.listener(|page: &mut CataloguePage, _, _, cx| {
                    page.jump = None;
                    cx.notify();
                }))
                // __page-input: text-align center, 0 4px padding. The editable
                // text draws left-aligned, so the field takes its text's width
                // (no width set) and the box centers it; the caret is the text
                // color (muted), 1px wide.
                .child(
                    gpui_elements::editable_text::text_input("page-jump-input")
                        .state(state.downgrade())
                        .max_w(px(30.))
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(hex(theme::MUTED))
                        .caret_color(theme::hsla(hex(theme::MUTED)))
                        .caret_w(px(1.))
                        .map(|input| {
                            crate::components::input_viewport::input_viewport(input, &state)
                        }),
                )
                .into_any_element();
        }
        square("page-jump-open".into(), ButtonTheme::Outline)
            .label("...")
            .w(px(40.))
            .px_0()
            .on_click(cx.listener(|page: &mut CataloguePage, _, window, cx| {
                let state = crate::components::text_field::text_state(cx);
                let total = page.count.div_ceil(data::PAGE_SIZE as u64) as i32;
                cx.subscribe(&state, move |_, state, _: &TextChanged, cx| {
                    let text = state.read(cx).as_str().to_string();
                    let value = data::jump_value(&text, total);
                    if value != text {
                        state.update(cx, |s, cx| s.emplace(&value, cx));
                    }
                })
                .detach();
                let focus = gpui::Focusable::focus_handle(state.read(cx), cx);
                window.focus(&focus, cx);
                page.jump = Some(state);
                cx.notify();
            }))
            .into_any_element()
    };
    let mut row: Vec<AnyElement> = Vec::new();
    if start > 1 {
        row.push(arrow(
            "page-first",
            "lucide-chevrons-left",
            18.,
            1,
            false,
            cx,
        ));
    }
    row.push(arrow(
        "page-prev",
        "lucide-chevron-left",
        16.,
        current.saturating_sub(1).max(1),
        current == 1,
        cx,
    ));
    if leading_jump {
        row.push(page_button(1, cx));
        row.push(jump(page, cx));
    }
    for n in start..=end {
        row.push(page_button(n, cx));
    }
    if trailing_jump {
        row.push(jump(page, cx));
        row.push(
            square("page-last-number".into(), ButtonTheme::Outline)
                .disabled(current == total)
                .label(i18n.format_number(total as f64))
                .w(px(40.))
                .px_0()
                .on_click(
                    cx.listener(move |page: &mut CataloguePage, _, _, cx| page.set_page(total, cx)),
                )
                .into_any_element(),
        );
    }
    row.push(arrow(
        "page-next",
        "lucide-chevron-right",
        16.,
        (current + 1).min(total),
        current == total,
        cx,
    ));
    if end < total {
        row.push(arrow(
            "page-last",
            "lucide-chevrons-right",
            18.,
            total,
            false,
            cx,
        ));
    }
    container
        .child(div().flex().gap(px(4.)).children(row))
        .into_any_element()
}
