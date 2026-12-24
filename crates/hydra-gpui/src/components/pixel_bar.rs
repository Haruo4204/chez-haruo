//! A bar of blocks that fills from the left: how much of something is done.

use gpui::{Div, ParentElement, Styled, div, prelude::*, px};

use crate::palette;
use crate::theme;

/// Blocks filled of `blocks`: none only at nothing, all only at everything.
fn filled(done: f32, blocks: usize) -> usize {
    if done <= 0.0 {
        0
    } else if done >= 1.0 {
        blocks
    } else {
        ((done * blocks as f32).round() as usize).clamp(1, blocks - 1)
    }
}

pub fn pixel_bar(done: f32, blocks: usize, height: f32) -> Div {
    let full = filled(done, blocks);
    div()
        .w_full()
        .h(px(height))
        .flex()
        .gap(px(3.))
        .children((0..blocks).map(|i| {
            div()
                .flex_1()
                .h_full()
                .bg(theme::white(0.1))
                .when(i < full, |d| d.bg(palette::accent()))
        }))
}

#[cfg(test)]
mod tests {
    use super::filled;

    #[test]
    fn only_everything_fills_it() {
        assert_eq!(filled(0.0, 20), 0);
        assert_eq!(filled(0.001, 20), 1);
        assert_eq!(filled(0.5, 20), 10);
        assert_eq!(filled(0.999, 20), 19);
        assert_eq!(filled(1.0, 20), 20);
    }
}
