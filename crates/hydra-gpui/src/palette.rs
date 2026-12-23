//! The launcher's colour palettes (from the user's `themes.css`). The app's
//! design tokens resolve to the active one in `theme::hex`, so one switch
//! recolours every screen. Saved as the `colorPalette` preference.

use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{App, Rgba};
use serde_json::{Map, Value};

use crate::services::prefs;
use crate::theme;

const PREFERENCE: &str = "colorPalette";

pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub bg: u32,
    pub surface: u32,
    pub raised: u32,
    pub border: u32,
    pub text_muted: u32,
    pub text: u32,
    pub selected: u32,
    pub accent: u32,
    pub accent_2: u32,
    pub online: u32,
    pub error: u32,
    pub on_accent: u32,
}

macro_rules! palettes {
    ($($id:literal $name:literal $raised:literal $border:literal $muted:literal $text:literal
       $selected:literal $accent:literal $accent_2:literal $online:literal $error:literal;)*) => {
        &[$(Palette {
            id: $id, name: $name, bg: 0x090909, surface: 0x111111, raised: $raised,
            border: $border, text_muted: $muted, text: $text, selected: $selected,
            accent: $accent, accent_2: $accent_2, online: $online, error: $error,
            on_accent: 0x090909,
        }),*]
    };
}

/// The first is the default. Columns: raised, border, muted text, text,
/// selected, accent, second accent, online, error.
#[rustfmt::skip]
pub static PALETTES: &[Palette] = palettes!(
    "sakura-asphalt" "Sakura asphalt" 0x1a191a 0x2a282a 0x999296 0xf2ecee 0x40282d 0xe8b4b8 0xa9ae72 0x7cc2a6 0xffa05c;
    "wisteria-concrete" "Wisteria concrete" 0x1a1a1b 0x29292c 0x98969d 0xefedf3 0x352f42 0xc8b9de 0xb3ab7a 0x7cc2a6 0xff9a85;
    "apricot-tarmac" "Apricot tarmac" 0x1b1a19 0x2b2927 0x9c9691 0xf3eeea 0x42322a 0xebc3a5 0x93a9c2 0x8cc29a 0xff8580;
    "matcha-curb" "Matcha curb" 0x191a19 0x282a28 0x949993 0xeef1ec 0x2f3a2b 0xc1d1af 0xcf9da2 0x7fc4c0 0xff9468;
    "hydrangea-rain" "Hydrangea rain" 0x191a1b 0x272a2c 0x93989d 0xeceff2 0x2b3643 0xb4c8df 0xc39db5 0x8cc2a0 0xff9280;
    "rosewood-smoke" "Rosewood smoke" 0x1b191a 0x2c282a 0x9d9496 0xf3eced 0x47282f 0xde9faa 0x8ab0ad 0xa3c488 0xffaa5e;
    "old-lace" "Old lace" 0x1a1a18 0x2a2a27 0x999790 0xf2f0e9 0x3b3626 0xe8dcb9 0xada1c8 0x82c2a2 0xff8f80;
    "mono-ash" "Mono ash" 0x1a1a1a 0x292929 0x979797 0xf0f0f0 0x333333 0xe4e4e4 0xababab 0x93bba2 0xe39a92;
);

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub fn active() -> &'static Palette {
    &PALETTES[ACTIVE.load(Ordering::Relaxed)]
}

fn index_of(id: &str) -> usize {
    PALETTES.iter().position(|p| p.id == id).unwrap_or(0)
}

/// The saved palette, before the first frame.
pub fn init() {
    let prefs = prefs::get();
    let id = prefs.get(PREFERENCE).and_then(Value::as_str).unwrap_or("");
    ACTIVE.store(index_of(id), Ordering::Relaxed);
}

/// Shows a palette in every window and saves it.
pub fn select(id: &str, cx: &mut App) {
    ACTIVE.store(index_of(id), Ordering::Relaxed);
    let mut patch = Map::new();
    patch.insert(PREFERENCE.into(), id.into());
    prefs::update(patch, cx);
    cx.refresh_windows();
}

pub fn accent() -> Rgba {
    gpui::rgb(active().accent)
}
/// The accent under the pointer.
pub fn accent_hover() -> Rgba {
    theme::mix(accent(), theme::white(1.), 0.25)
}
pub fn on_accent() -> Rgba {
    gpui::rgb(active().on_accent)
}
pub fn selected() -> Rgba {
    gpui::rgb(active().selected)
}
/// A sidebar row under the pointer: the open one keeps its colour.
pub fn row_hover(open: bool) -> Rgba {
    if open {
        theme::mix(selected(), theme::white(1.), 0.06)
    } else {
        theme::white(0.08)
    }
}

/// The palette's colour for one of the app's own (`None`: not a token, drawn
/// as it is).
pub fn resolve(rgb: u32) -> Option<Rgba> {
    let p = active();
    let mix = |a: u32, b: u32, t: f32| theme::mix(gpui::rgb(a), gpui::rgb(b), t);
    Some(match rgb {
        theme::BACKGROUND => gpui::rgb(p.bg),
        theme::DARK_BACKGROUND => gpui::rgb(p.surface),
        theme::MUTED => gpui::rgb(p.text),
        theme::BODY => mix(p.text, p.text_muted, 0.25),
        theme::SUBTLE => gpui::rgb(p.text_muted),
        theme::ERROR => gpui::rgb(p.error),
        theme::WARNING => gpui::rgb(p.accent_2),
        // the destructive buttons, with dark text
        theme::DANGER => gpui::rgb(p.error),
        0xb3203f => mix(p.error, 0xffffff, 0.25),
        theme::SUCCESS => gpui::rgb(p.online),
        theme::BRAND_BLUE | theme::BRAND_TEAL => gpui::rgb(p.accent),
        0xdadbe1 => mix(p.text, p.text_muted, 0.15),
        0xc0c1c7 => mix(p.text, p.text_muted, 0.35),
        _ => {
            let [_, r, g, b] = rgb.to_be_bytes();
            let (high, low) = (r.max(g).max(b), r.min(g).min(b));
            if high - low > 8 {
                return None;
            }
            // the app's other dark greys, by how light they are
            match high {
                0x05..=0x0c => gpui::rgb(p.bg),
                0x0d..=0x17 => gpui::rgb(p.surface),
                0x18..=0x24 => gpui::rgb(p.raised),
                0x25..=0x34 => gpui::rgb(p.border),
                0x35..=0x60 => mix(p.border, p.text_muted, f32::from(high - 0x34) / 110.),
                _ => return None,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: u32) -> f32 {
        let [_, r, g, b] = rgb.to_be_bytes();
        let linear = |c: u8| {
            let c = f32::from(c) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_palette_is_readable() {
        for p in PALETTES {
            for back in [p.bg, p.surface, p.raised, p.selected] {
                assert!(contrast(p.text, back) >= 7., "{} text", p.id);
            }
            for back in [p.bg, p.surface, p.raised] {
                assert!(contrast(p.text_muted, back) >= 4.5, "{} muted", p.id);
            }
            assert!(contrast(p.on_accent, p.accent) >= 7., "{} accent", p.id);
        }
    }

    #[test]
    fn an_unknown_palette_is_the_default() {
        assert_eq!(index_of("nope"), 0);
        assert_eq!(PALETTES[index_of("mono-ash")].name, "Mono ash");
    }

    #[test]
    fn only_the_apps_own_colours_change() {
        assert_eq!(resolve(theme::BACKGROUND), Some(gpui::rgb(0x090909)));
        assert!(resolve(0x22c7ee).is_none());
        assert!(resolve(0xffffff).is_none());
    }
}
