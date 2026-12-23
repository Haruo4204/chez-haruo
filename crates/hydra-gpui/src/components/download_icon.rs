//! The Downloads entry's icon, on 8 by 8 squares of 2px. Idle, the download
//! arrow. While a game downloads, a box whose 36 squares fill from the
//! bottom with the real progress; paused, two bars half as strong;
//! preparing, a square runs around the box. When a download lands, the icon
//! hops (560ms) and its row flashes (1s).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{Bounds, IntoElement, Pixels, Rgba, Styled, canvas, point, px, size};

use crate::services::download_indicator::{IDLE, IndicatorState, Phase};
use crate::theme;

const CELL: f32 = 2.0;
/// Squares to a side, and inside the box's edge.
const SIDE: usize = 8;
const INSIDE: usize = 6;
const HOP_MS: f32 = 560.0;
/// The running square's step.
const STEP_MS: f32 = 60.0;
pub const FLASH_MS: f32 = 1000.0;

pub struct DownloadIcon {
    state: IndicatorState,
    preparing_since: Instant,
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl DownloadIcon {
    pub fn new(target: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        DownloadIcon {
            state: IDLE,
            preparing_since: Instant::now(),
            bounds: target,
        }
    }

    pub fn apply(&mut self, state: IndicatorState, now: Instant) {
        if state.phase == Phase::Preparing && self.state.phase != Phase::Preparing {
            self.preparing_since = now;
        }
        self.state = state;
    }

    pub fn idle(&self) -> bool {
        self.state.phase == Phase::Idle
    }

    pub fn running(&self, now: Instant, landed_at: Option<Instant>) -> bool {
        self.state.phase == Phase::Preparing
            || landed_at.is_some_and(|at| now.duration_since(at).as_secs_f32() * 1000.0 < FLASH_MS)
    }

    /// The 16px icon in `color`; `landed_at` plays the hop.
    pub fn element(
        &self,
        color: Rgba,
        now: Instant,
        landed_at: Option<Instant>,
    ) -> impl IntoElement {
        let hop = landed_at
            .map(|at| hop(now.duration_since(at).as_secs_f32() * 1000.0 / HOP_MS))
            .unwrap_or(0.0);
        let squares = if self.idle() {
            crate::pixel_icons::squares("download")
        } else {
            let steps = (now.duration_since(self.preparing_since).as_secs_f32() * 1000.0 / STEP_MS)
                as usize;
            the_box(self.state, steps)
        };
        let color = if self.state.phase == Phase::Paused {
            theme::with_alpha(color, 0.6)
        } else {
            color
        };
        let bounds_cell = self.bounds.clone();
        canvas(
            move |b, _, _| bounds_cell.set(Some(b)),
            move |b, _, window, _| {
                for (x, y) in &squares {
                    let at = point(
                        b.origin.x + px(*x as f32 * CELL),
                        b.origin.y + px(*y as f32 * CELL + hop),
                    );
                    let square = Bounds::new(at, size(px(CELL), px(CELL)));
                    window.paint_quad(gpui::fill(square, color));
                }
            },
        )
        .size(px(CELL * SIDE as f32))
        .flex_none()
    }
}

/// The squares that are lit: the box's edge and as many inside as the
/// progress, or the one running around while a download is prepared.
fn the_box(state: IndicatorState, steps: usize) -> Vec<(usize, usize)> {
    let last = SIDE - 1;
    let mut edge = Vec::new();
    edge.extend((1..last).map(|x| (x, 0)));
    edge.extend((1..last).map(|y| (last, y)));
    edge.extend((1..last).rev().map(|x| (x, last)));
    edge.extend((1..last).rev().map(|y| (0, y)));
    if state.phase == Phase::Preparing {
        let gap = steps % edge.len();
        return (edge.iter().enumerate())
            .filter(|(i, _)| (i + edge.len() - gap) % edge.len() >= 6)
            .map(|(_, square)| *square)
            .collect();
    }
    if state.phase == Phase::Paused {
        // two bars: an empty box looked like something to tick
        return [1, 2, 5, 6]
            .into_iter()
            .flat_map(|x| (1..last).map(move |y| (x, y)))
            .collect();
    }
    let all = INSIDE * INSIDE;
    let lit = (state.progress.unwrap_or(0.0).clamp(0.0, 1.0) * all as f64) as usize;
    edge.extend((0..lit).map(|i| (1 + i % INSIDE, INSIDE - i / INSIDE)));
    edge
}

/// How far down the icon is at `t` (0..1) of its hop, in whole squares.
fn hop(t: f32) -> f32 {
    match t {
        t if !(0.0..1.0).contains(&t) => 0.0,
        t if t < 0.2 => CELL,
        t if t < 0.5 => -2.0 * CELL,
        t if t < 0.75 => -CELL,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(progress: f64) -> usize {
        let state = |progress| IndicatorState {
            phase: Phase::Downloading,
            progress: Some(progress),
            games: 1,
        };
        the_box(state(progress), 0).len() - the_box(state(0.0), 0).len()
    }

    #[test]
    fn the_box_fills_with_the_real_progress() {
        assert_eq!(lit(0.0), 0);
        assert_eq!(lit(0.5), 18);
        assert_eq!(lit(0.99), 35, "full only when it is done");
        assert_eq!(lit(1.0), 36);
    }

    #[test]
    fn every_square_is_inside_the_icon() {
        for phase in [Phase::Preparing, Phase::Extracting, Phase::Paused] {
            let state = IndicatorState {
                phase,
                progress: Some(1.0),
                games: 1,
            };
            for steps in 0..60 {
                let squares = the_box(state, steps);
                assert!(!squares.is_empty());
                assert!(squares.iter().all(|(x, y)| *x < SIDE && *y < SIDE));
            }
        }
    }
}
