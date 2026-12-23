//! The look every button shares: a block with stepped corners (the renderer
//! draws them) and a darker side under it, like a key. Pressed, the side
//! takes the whole key.

use gpui::{Div, InteractiveElement, Rgba, Stateful, StatefulInteractiveElement, Styled, px};

use crate::palette;
use crate::theme;

/// The corners of everything large enough: two steps of 4px.
pub const CORNER: f32 = 8.0;

/// The page's first choice.
pub fn main() -> Rgba {
    palette::accent()
}

/// Every other button.
pub fn plain() -> Rgba {
    gpui::rgb(palette::active().key)
}

/// The side under a key of this colour.
pub fn side(fill: Rgba) -> Rgba {
    // darker and fuller, so that a light colour does not turn grey
    let most = fill.red.max(fill.green).max(fill.blue);
    let part = |c: f32| (c - (most - c) * 0.8).max(0.0) * 0.66;
    Rgba::new(
        part(fill.red),
        part(fill.green),
        part(fill.blue),
        fill.alpha,
    )
}

pub fn over(fill: Rgba) -> Rgba {
    theme::mix(fill, theme::white(1.0), 0.14)
}

/// The words on a key of this colour.
pub fn ink(fill: Rgba) -> Rgba {
    if fill == palette::accent() {
        palette::on_accent()
    } else {
        theme::hex(theme::MUTED)
    }
}

pub fn key(el: Stateful<Div>, fill: Rgba) -> Stateful<Div> {
    key_with(el, fill, 4.0)
}

/// `key` with a side of `depth`.
pub fn key_with(el: Stateful<Div>, fill: Rgba, depth: f32) -> Stateful<Div> {
    let side = side(fill);
    el.rounded(px(CORNER))
        .border_b(px(depth))
        .border_color(side)
        .bg(fill)
        .hover(move |s| s.bg(over(fill)))
        .active(move |s| s.bg(side))
}
