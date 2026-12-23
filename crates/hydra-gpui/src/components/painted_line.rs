//! The painted line: a thick bar with square ends, cut into pieces by what
//! each one amounts to (hours, space). It only ever shows real amounts.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Rgba, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use crate::components::tooltip;
use crate::theme;

/// Between two pieces.
const CUT: f32 = 2.0;
/// A piece narrower than this shows no name.
const NAMED_FROM: f32 = 72.0;

pub type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct Piece {
    pub label: SharedString,
    pub amount: f64,
    pub color: Rgba,
    /// What the piece says under the pointer.
    pub tip: SharedString,
    pub on_click: Option<OnClick>,
}

/// The pieces' widths on a line `width` wide: in proportion, with at least
/// 3px for each so that none disappears.
fn widths(amounts: &[f64], width: f32) -> Vec<f32> {
    const LEAST: f32 = 3.0;
    let total: f64 = amounts.iter().sum();
    if amounts.is_empty() || total <= 0.0 {
        return Vec::new();
    }
    let room = (width - CUT * (amounts.len() - 1) as f32 - LEAST * amounts.len() as f32).max(0.0);
    amounts
        .iter()
        .map(|a| LEAST + (a / total) as f32 * room)
        .collect()
}

/// Dark or light text, whichever reads better on `back`.
fn ink(back: Rgba) -> Rgba {
    let light = 0.299 * back.red + 0.587 * back.green + 0.114 * back.blue;
    if light > 0.5 {
        theme::black(0.88)
    } else {
        theme::white(0.95)
    }
}

pub fn painted_line(id: &'static str, pieces: &[Piece], width: f32, height: f32) -> AnyElement {
    let amounts: Vec<f64> = pieces.iter().map(|p| p.amount).collect();
    div()
        .w(px(width))
        .h(px(height))
        .flex()
        .gap(px(CUT))
        .children(
            pieces
                .iter()
                .zip(widths(&amounts, width))
                .enumerate()
                .map(|(i, (piece, w))| {
                    let over = theme::mix(piece.color, theme::white(1.0), 0.18);
                    let el = div()
                        .id((id, i))
                        .w(px(w))
                        .h_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .bg(piece.color)
                        .when(w >= NAMED_FROM, |d| {
                            d.px(px(8.)).child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(if height > 32.0 {
                                        16.0
                                    } else {
                                        theme::SMALL_SIZE
                                    }))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(ink(piece.color))
                                    .child(piece.label.clone()),
                            )
                        });
                    let el = match piece.on_click.clone() {
                        Some(click) => el
                            .map(crate::components::focus::keyboard_button)
                            .cursor_pointer()
                            .hover(move |s| s.bg(over))
                            .on_click(move |_, window, cx| click(window, cx)),
                        None => el,
                    };
                    tooltip::attach(
                        el,
                        format!("{id}-{i}"),
                        piece.tip.clone(),
                        tooltip::Place::Top,
                    )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_fill_the_line_in_proportion() {
        let w = widths(&[60.0, 30.0, 10.0], 1000.0);
        let sum: f32 = w.iter().sum::<f32>() + CUT * 2.0;
        assert!((sum - 1000.0).abs() < 0.01);
        assert!(w[0] > w[1] && w[1] > w[2]);
    }

    #[test]
    fn a_tiny_piece_stays_visible() {
        assert!(widths(&[1_000_000.0, 1.0], 500.0)[1] >= 3.0);
    }

    #[test]
    fn nothing_to_measure_draws_nothing() {
        assert!(widths(&[], 500.0).is_empty());
        assert!(widths(&[0.0], 500.0).is_empty());
    }
}
