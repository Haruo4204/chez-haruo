//! The 40px title bar: the Hydra mark and the navigation arrows over the
//! sidebar, the library search, and the Windows caption buttons (hit-tested
//! by Windows itself, so snap layouts work).
//! No version badge: the 8-bit name (its H in a narrow window), or the
//! moving cloud one (cloud_mark.rs) for Hydra Cloud subscribers.
//! On Linux the window has client-side decorations: the bar moves the window
//! (double-click maximizes) and the buttons call GPUI's window actions.
//! On macOS the traffic lights are the window controls: main.rs centers them
//! on the bar, the bar keeps their gutter clear and drops the mark, and the
//! sidebar's column runs up to the window's top edge.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, MotionDurationExt,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity,
    Window, WindowControlArea, div, millis, prelude::*, px, svg,
};

thread_local! {
    /// Where the bar was pressed, until the pointer travels or lets go.
    static DRAG_PRESS: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> =
        const { std::cell::Cell::new(None) };
}

/// The bar's drag area: Windows hit-tests it natively (snap layouts). Other
/// platforms start the move only after the pointer travels 4px, like GTK
/// header bars: the window manager owns the pointer once a move starts and
/// would swallow a double-click's second press (which maximizes).
/// The Friends and Messages windows' bars use it on macOS too.
pub(crate) fn drag_area(bar: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    if cfg!(windows) {
        bar.window_control_area(WindowControlArea::Drag)
    } else {
        bar.on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
            if event.click_count >= 2 {
                DRAG_PRESS.with(|p| p.set(None));
                // macOS: System Settings' "Double-click a window's title bar
                // to" (zoom, minimize, fill or nothing)
                if cfg!(target_os = "macos") {
                    window.titlebar_double_click();
                } else {
                    window.zoom_window();
                }
            } else {
                DRAG_PRESS.with(|p| p.set(Some(event.position)));
            }
        })
        .on_mouse_move(|event, window, _| {
            let Some(press) = DRAG_PRESS.with(|p| p.get()) else {
                return;
            };
            if event.pressed_button != Some(gpui::MouseButton::Left) {
                DRAG_PRESS.with(|p| p.set(None));
                return;
            }
            let (dx, dy) = (
                f32::from(event.position.x - press.x).abs(),
                f32::from(event.position.y - press.y).abs(),
            );
            if dx > 4.0 || dy > 4.0 {
                DRAG_PRESS.with(|p| p.set(None));
                window.start_window_move();
            }
        })
        .on_mouse_up(gpui::MouseButton::Left, |_, _, _| {
            DRAG_PRESS.with(|p| p.set(None));
        })
    }
}
use gpui_elements::editable_text::{EditableTextState, StringStorage, TextChanged, text_input};

use crate::assets::icon;
use crate::cloud_mark::{self, CloudMark};
use crate::components::download_icon::DownloadIcon;
use crate::components::key;
use crate::custom_theme::{apply, slot};
use crate::data::Shared;
use crate::library::LibraryPage;
use crate::nav::NavEvent;
use crate::shell::TITLE_BAR_HEIGHT;
use crate::theme::{self, ease, ease_out, hex, white};
use crate::update_indicator::UpdateIndicator;

/// macOS: the traffic lights' column (main.rs puts them 14px in, 20px apart),
/// kept clear of the bar's own controls. Full screen hides the lights.
const TRAFFIC_LIGHT_GUTTER: f32 = 80.0;

const NAV_ARROW_SIZE: f32 = 28.0;
/// Between the back and forward arrows.
const NAV_ARROW_GAP: f32 = 2.0;
/// The window's width from which the name stands in full.
const WORD_FROM: f32 = 1290.0;
/// The rising sun in the name, the screen of the cabinet.
const SUN: u32 = 0xf39bb0;

/// The 8-bit logo, two pixels to a cell: the whole name, or the cabinet.
fn logo(word: bool) -> gpui::AnyElement {
    let (letters, sun, w, h) = if word {
        ("brand-word", "brand-word-sun", 152., 16.)
    } else {
        (
            "brand-mark",
            "brand-mark-sun",
            cloud_mark::MARK_W,
            cloud_mark::MARK_H,
        )
    };
    let ink = apply::text_color(slot::TITLE_BAR_TITLE).unwrap_or(white(1.0));
    let layer = |name, color| {
        svg()
            .path(icon(name))
            .absolute()
            .inset_0()
            .w(px(w))
            .h(px(h))
            .text_color(color)
    };
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(layer(letters, ink))
        .child(layer(sun, hex(SUN)))
        .into_any_element()
}

/// What the update indicator may take beside the mark, and in a window too
/// narrow for its words.
const UPDATE_ROOM: f32 = 120.0;
const UPDATE_ROOM_NARROW: f32 = 32.0;
/// The window's width from which the indicator keeps its words.
const UPDATE_WORDS_FROM: f32 = 1100.0;
/// The room under which the menu's entries stand closer together.
const TIGHT_BELOW: f32 = 960.0;
/// Narrower still, Downloads is its icon alone.
const TIGHTEST_BELOW: f32 = 800.0;

pub struct TitleBar {
    shared: Rc<Shared>,
    page: WeakEntity<LibraryPage>,
    search: Entity<EditableTextState>,
    search_focus: FocusHandle,
    debounce: Option<Task<()>>,
    /// Hydra Cloud subscribers' mark; None draws the white one.
    cloud_mark: Option<Entity<CloudMark>>,
    /// The update indicator right of the mark, and the room it has.
    update: Entity<UpdateIndicator>,
    update_room: Rc<Cell<f32>>,
    /// The Downloads entry's icon: the progress, and the target a new
    /// download flies to.
    download_icon: DownloadIcon,
    can_back: bool,
    can_forward: bool,
    /// The field's focus as last rendered (the dropdown opens and closes with it).
    was_focused: bool,
    on_library: bool,
    /// The page's path, sent with feedback.
    route: String,
    /// Only signed-in users can send feedback.
    signed_in: bool,
    /// Maximized, full screen and viewport size as last seen by the bounds
    /// observer.
    window_shape: Option<(bool, bool, gpui::Size<gpui::Pixels>)>,
    _subs: Vec<Subscription>,
}

impl gpui::EventEmitter<NavEvent> for TitleBar {}

impl TitleBar {
    pub fn new(
        shared: Rc<Shared>,
        page: WeakEntity<LibraryPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let search_focus = search.read(cx).focus_handle(cx);
        // a tab stop
        crate::components::focus::register_field(search.entity_id(), search_focus.clone());
        let mut subs =
            vec![
                cx.subscribe(&search, |this: &mut Self, state, _: &TextChanged, cx| {
                    // Offline the dropdown answers, and the covers stay: only
                    // an emptied field brings back what Enter filtered.
                    let emptied = state.read(cx).as_str().is_empty();
                    if this.on_library && (emptied || hydra_core::config::ONLINE_SERVICES) {
                        let text: String = state.read(cx).as_str().chars().take(255).collect();
                        let page = this.page.clone();
                        this.debounce = Some(cx.spawn(async move |_, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(180))
                                .await;
                            let _ = page.update(cx, |page, cx| page.set_query(text, cx));
                        }));
                    }
                    crate::search::on_edited(cx);
                    cx.notify();
                }),
            ];
        if let Some(updates) = crate::services::app_update::entity(cx) {
            subs.push(cx.observe(&updates, |_, _, cx| cx.notify()));
        }
        subs.push(cx.on_focus(&search_focus, window, |_, _, cx| cx.notify()));
        subs.push(cx.on_blur(&search_focus, window, |_, _, cx| cx.notify()));
        crate::search::set_field(search.downgrade(), cx);
        let session = crate::app::session(cx);
        subs.push(cx.observe(&session, |this: &mut Self, session, cx| {
            let signed_in = session.read(cx).signed_in;
            if this.signed_in != signed_in {
                this.signed_in = signed_in;
                cx.notify();
            }
        }));
        let signed_in = session.read(cx).signed_in;
        // Only a size or maximize change redraws the bar. Moves fire this
        // too, and a redraw per move made dragging the window lag.
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            let shape = window_shape(window);
            if this.window_shape != Some(shape) {
                this.window_shape = Some(shape);
                cx.notify();
            }
        }));
        // macOS draws no mark (the traffic lights take that corner)
        let cloud_mark = (!cfg!(target_os = "macos")
            && crate::data::cached_user(&shared.db).is_some_and(|u| u.has_subscription))
        .then(|| cx.new(|cx| CloudMark::new(window, cx)));
        let indicator = crate::services::download_indicator::entity(cx);
        let target = indicator
            .as_ref()
            .map(|i| i.read(cx).target.clone())
            .unwrap_or_default();
        if let Some(indicator) = indicator {
            subs.push(cx.observe(&indicator, |_, _, cx| cx.notify()));
        }
        if let Some(friends) = crate::services::friends::entity(cx) {
            subs.push(cx.observe(&friends, |_, _, cx| cx.notify()));
        }
        let update_room = Rc::new(Cell::new(0.0));
        let update = {
            let room = update_room.clone();
            cx.new(|cx| UpdateIndicator::new(room, cx))
        };
        TitleBar {
            shared,
            page,
            search,
            search_focus,
            debounce: None,
            cloud_mark,
            update,
            update_room,
            download_icon: DownloadIcon::new(target),
            can_back: false,
            can_forward: false,
            was_focused: false,
            on_library: true,
            route: "/".to_string(),
            signed_in,
            window_shape: Some(window_shape(window)),
            _subs: subs,
        }
    }

    pub fn set_nav(
        &mut self,
        can_back: bool,
        can_forward: bool,
        on_library: bool,
        route: String,
        cx: &mut Context<Self>,
    ) {
        self.can_back = can_back;
        self.can_forward = can_forward;
        self.on_library = on_library;
        self.route = route;
        cx.notify();
    }

    /// The open game page is about a game of the library.
    fn owned_game(&self, location: &crate::nav::Location) -> bool {
        location.game().is_some_and(|game| {
            crate::app::library_keys().contains(&format!("{}:{}", game.shop, game.object_id))
                || crate::app::find_library_game(&game.shop, &game.object_id).is_some()
        })
    }

    /// The menu's entries: a page each, the open one on the accent's wash.
    fn menu(
        &mut self,
        compact: bool,
        tight: bool,
        tightest: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use crate::nav::RouteName;
        let location = crate::nav::Location::parse(&self.route);
        let route = location.route();
        let home = route == RouteName::Library && location.param("view") != Some("all");
        let owned = route == RouteName::Game && self.owned_game(&location);
        let now = std::time::Instant::now();
        let (shown, landed_at) = crate::services::download_indicator::entity(cx)
            .map(|i| {
                let i = i.read(cx);
                (i.shown(), i.landed_at)
            })
            .unwrap_or((crate::services::download_indicator::IDLE, None));
        self.download_icon.apply(shown, now);
        if self.download_icon.running(now, landed_at) {
            window.request_animation_frame();
            crate::shell::animating();
        }
        let friends = crate::services::friends::entity(cx).is_some();
        let entries: [(&'static str, &'static str, &'static str, bool); 5] = [
            (
                crate::library::lead::HOME_PATH,
                "home",
                "library.home",
                home,
            ),
            (
                crate::library::lead::ALL_PATH,
                "book",
                "sidebar.library",
                (!home && route == RouteName::Library)
                    || route == RouteName::Achievements
                    || (route == RouteName::Game && owned),
            ),
            (
                "/discover",
                "globe",
                "discover.title",
                route == RouteName::Discover || (route == RouteName::Game && !owned),
            ),
            (
                "/friends",
                "people",
                "friends.title",
                route == RouteName::Friends,
            ),
            (
                "/downloads",
                "download",
                "sidebar.downloads",
                route == RouteName::Downloads,
            ),
        ];
        let entries = entries
            .into_iter()
            .filter(|(path, ..)| *path != "/friends" || friends);
        let entries = entries.map(|(path, glyph, label, active)| {
            let color = if active {
                crate::palette::on_accent()
            } else {
                hex(theme::SUBTLE)
            };
            let tint = color;
            // only Downloads has an icon: it shows how far a download is
            let alone = tightest && path == "/downloads";
            let bare = path != "/downloads" || (compact && !alone && self.download_icon.idle());
            let glyph = if path == "/downloads" {
                self.download_icon
                    .element(tint, now, landed_at)
                    .into_any_element()
            } else {
                svg()
                    .path(icon(glyph))
                    .size(px(16.))
                    .flex_none()
                    .text_color(tint)
                    .into_any_element()
            };
            div()
                .id(path)
                .occlude()
                .h(px(44.))
                .px(px(if tight {
                    5.
                } else if compact {
                    8.
                } else {
                    14.
                }))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .rounded(px(key::CORNER))
                .bg(if active {
                    crate::palette::accent()
                } else {
                    white(0.0)
                })
                .transitions(|t| t.bg(millis(200).with_easing(ease)))
                .when(!active, |d| d.hover(|s| s.bg(white(0.08))))
                .cursor_pointer()
                .map(crate::components::focus::keyboard_button)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(NavEvent::Navigate(path.into()))))
                .when(!bare, |d| d.child(glyph))
                .when(alone, |d| {
                    crate::components::title_tip::title(d.px(px(12.)), crate::app::tr(label))
                })
                .when(!alone, |d| {
                    d.child(
                        div()
                            .whitespace_nowrap()
                            .font_family(theme::PIXEL)
                            .font_features(theme::pixel_features())
                            .text_size(px(22.))
                            .text_color(color)
                            .child(crate::app::tr(label)),
                    )
                })
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(if tight { 1. } else { 4. }))
            .children(entries)
            .into_any_element()
    }

    /// Settings, a gear beside the window's buttons.
    fn settings_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::nav::RouteName;
        let route = crate::nav::Location::parse(&self.route).route();
        let open = matches!(route, RouteName::Settings | RouteName::Storage);
        let fill = if open { key::main() } else { key::plain() };
        let face = div()
            .id("/settings")
            .occlude()
            .size(px(46.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .cursor_pointer();
        let button = key::key(face, fill)
            .map(crate::components::focus::keyboard_button)
            .on_click(cx.listener(|_, _, _, cx| {
                crate::components::tooltip::hide("settings-open", cx);
                cx.emit(NavEvent::Navigate("/settings".into()))
            }))
            .child(
                svg()
                    .path(icon("gear"))
                    .size(px(18.))
                    .flex_none()
                    .text_color(key::ink(fill)),
            );
        crate::components::tooltip::attach(
            button,
            "settings-open",
            crate::app::tr("sidebar.settings"),
            crate::components::tooltip::Place::Bottom,
        )
        .into_any_element()
    }

    /// "Install a game": every way to add one. Quiet: Play is the filled
    /// button.
    fn install_button(&self, compact: bool) -> gpui::AnyElement {
        let ink = hex(theme::MUTED);
        let face = div()
            .id("install-a-game")
            .occlude()
            .h(px(46.))
            .px(px(16.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .cursor_pointer();
        let button = key::key(face, key::plain())
            .map(crate::components::focus::keyboard_button)
            .on_click(|_, _, cx| crate::library_modals::open_add(cx))
            .child(
                svg()
                    .path(icon("plus"))
                    .size(px(16.))
                    .flex_none()
                    .text_color(ink),
            )
            // a narrow bar keeps the plus, and says the rest under the pointer
            .when(!compact, |d| {
                d.child(
                    div()
                        .whitespace_nowrap()
                        .font_family(theme::PIXEL)
                        .font_features(theme::pixel_features())
                        .text_size(px(22.))
                        .text_color(ink)
                        .child(crate::app::tr("discover.install_a_game")),
                )
            });
        if compact {
            let says = crate::app::tr("discover.install_a_game");
            crate::components::tooltip::attach(
                button,
                "install-a-game",
                says,
                crate::components::tooltip::Place::Bottom,
            )
            .into_any_element()
        } else {
            button.into_any_element()
        }
    }
}

fn window_shape(window: &Window) -> (bool, bool, gpui::Size<gpui::Pixels>) {
    (
        window.is_maximized(),
        window.is_fullscreen(),
        window.viewport_size(),
    )
}

/// .navigation-arrows__button: hover white .1, opacity 0.3 while disabled (100ms),
/// its `title` ("Back" / "Forward")
fn nav_arrow(id: &'static str, name: &'static str, enabled: bool) -> gpui::Stateful<gpui::Div> {
    let title = crate::app::tr(if id == "back" {
        "header.back"
    } else {
        "header.forward"
    });
    let el = div()
        .id(id)
        .occlude()
        .w(px(NAV_ARROW_SIZE))
        .h(px(NAV_ARROW_SIZE))
        .rounded(px(4.))
        .bg(white(0.0))
        // button.navigation-arrows__button
        .relative()
        .map(|d| apply::surface(d, slot::TITLE_BAR_ARROW, 4.))
        .transitions(|t| {
            crate::custom_theme::apply::eased(
                t.bg(millis(100).with_easing(ease)),
                slot::TITLE_BAR_ARROW,
            )
        })
        .when(enabled, |d| {
            d.hover(|s| apply::hover(s.bg(white(0.1)), slot::TITLE_BAR_ARROW))
                .cursor_pointer()
        })
        // a disabled <button> isn't focusable
        .map(|d| {
            if enabled {
                crate::components::focus::keyboard_button(d)
            } else {
                d
            }
        })
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path(icon(name))
                .size(px(14.))
                .text_color(theme::with_alpha(
                    hex(theme::MUTED),
                    if enabled { 1.0 } else { 0.3 },
                )),
        );
    crate::components::title_tip::title(el, title)
}

/// The feedback button left of Big Picture: an icon in the Big Picture
/// button's look (0.6 opacity, full with white .1 under the pointer).
fn feedback_button(route: String) -> impl IntoElement {
    div()
        .id("title-bar-feedback")
        .occlude()
        .map(crate::components::focus::keyboard_button)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .mr(px(4.))
        .rounded(px(4.))
        .opacity(0.6)
        .cursor_pointer()
        .transitions(|t| {
            t.opacity(millis(100).with_easing(ease))
                .bg(millis(100).with_easing(ease))
        })
        .hover(|s| s.opacity(1.).bg(white(0.1)))
        .child(
            svg()
                .path(icon("bug"))
                .size(px(14.))
                .text_color(hex(theme::MUTED)),
        )
        .on_click(move |_, window, cx| {
            let skipped = crate::services::rendering::skipped_legacy_gpu();
            let gpu = window.gpu_specs().map(|gpu| {
                // on the CPU because the GPU is on AMD's legacy driver: the
                // report names the GPU, not WARP
                if let Some(skipped) = skipped {
                    format!("{skipped} (software rendering, AMD legacy driver)")
                } else if gpu.driver_name.is_empty() {
                    gpu.device_name
                } else {
                    format!(
                        "{} ({} {})",
                        gpu.device_name, gpu.driver_name, gpu.driver_info
                    )
                    .trim_end()
                    .to_string()
                }
            });
            crate::components::feedback_modal::open(route.clone(), gpu, cx);
        })
}

/// The caption buttons: 10px line glyphs in #DADBE1, hover 10% of it
/// (close: #E81123 with a white glyph), pressed 20%.
pub(crate) fn caption_button(
    id: &'static str,
    glyph: &'static str,
    area: WindowControlArea,
    close: bool,
) -> impl IntoElement {
    let hover = if close {
        hex(0xe81123)
    } else {
        theme::rgba8(0xda, 0xdb, 0xe1, 0.1)
    };
    let pressed = if close {
        hex(0xe81123)
    } else {
        theme::rgba8(0xda, 0xdb, 0xe1, 0.2)
    };
    div()
        .id(id)
        .group(id)
        .occlude()
        .map(|d| {
            if cfg!(windows) {
                // Windows presses it: no click listener hears of it
                d.window_control_area(area)
                    .on_mouse_up(gpui::MouseButton::Left, move |_, _, _| {
                        crate::services::analytics::pressed(match area {
                            WindowControlArea::Min => "window_minimize",
                            WindowControlArea::Max => "window_maximize",
                            _ => "window_close",
                        });
                    })
            } else {
                d.on_click(move |_, window, cx| match area {
                    WindowControlArea::Min => window.minimize_window(),
                    WindowControlArea::Max => window.zoom_window(),
                    // the close button goes through main_window::on_close
                    _ => {
                        if crate::services::main_window::on_close(window, cx) {
                            window.remove_window();
                        }
                    }
                })
            }
        })
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::rgba8(0xda, 0xdb, 0xe1, 0.0))
        .transitions(|t| t.bg(millis(150).with_easing(ease_out)))
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(
            svg()
                .path(icon(glyph))
                .size(px(10.))
                .text_color(hex(0xdadbe1))
                .when(close, |s| {
                    s.group_hover(id, |s| s.text_color(hex(0xffffff)))
                }),
        )
}

/// Frameless Linux: Hydra's own window controls (.title-bar__window-control):
/// 46px, a 16px icon in muted that brightens under the pointer over a
/// white .08 (close: the error red, white icon), 0.2s ease.
pub(crate) fn linux_control(
    id: &'static str,
    glyph: &'static str,
    area: WindowControlArea,
    close: bool,
) -> impl IntoElement {
    div()
        .id(id)
        .group(id)
        .occlude()
        // .title-bar__window-control: a tab stop with `outline: none`
        .map(crate::components::focus::keyboard_button_plain)
        .on_click(move |_, window, cx| match area {
            WindowControlArea::Min => window.minimize_window(),
            WindowControlArea::Max => window.zoom_window(),
            _ => {
                if crate::services::main_window::on_close(window, cx) {
                    window.remove_window();
                }
            }
        })
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(white(0.0))
        .transitions(|t| t.bg(millis(200).with_easing(theme::ease)))
        .hover(move |s| {
            s.bg(if close {
                hex(theme::ERROR).into()
            } else {
                white(0.08)
            })
        })
        .child(
            svg()
                .path(icon(glyph))
                .size(px(16.))
                .text_color(hex(theme::MUTED))
                .group_hover(id, move |s| {
                    s.text_color(hex(if close { 0xffffff } else { 0xdadbe1 }))
                })
                .transitions(|t| t.text_color(millis(200).with_easing(theme::ease))),
        )
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.search_focus.is_focused(window);
        // focus / blur: the search dropdown opens, or closes after 200ms
        if focused != self.was_focused {
            self.was_focused = focused;
            cx.defer(move |cx| {
                if focused {
                    crate::search::on_focus(cx);
                } else {
                    crate::search::on_blur(cx);
                }
            });
        }
        let has_text = !self.search.read(cx).as_str().is_empty();
        let maximized = window.is_maximized();
        let search = self.search.clone();
        // the system's frame (Linux, useNativeWindowDecorations) has the
        // title and the buttons, except on Hyprland, which draws no title
        let native = crate::services::prefs::native_decorations();
        let mac = cfg!(target_os = "macos");
        // the update indicator takes its room from the rest of the bar
        let width = f32::from(window.viewport_size().width);
        let update_room = if width < UPDATE_WORDS_FROM {
            UPDATE_ROOM_NARROW
        } else {
            UPDATE_ROOM
        };
        let update = crate::services::app_update::entity(cx)
            .is_some_and(|e| e.read(cx).phase != crate::services::app_update::Phase::Hidden);
        let free = if update { width - update_room } else { width };
        // the friends' own page has them already; the bar stays as it is
        let on_friends =
            crate::nav::Location::parse(&self.route).route() == crate::nav::RouteName::Friends;
        let has_friends = crate::services::friends::entity(cx).is_some();
        let free = if has_friends {
            free - crate::friends::panel::ROOM
        } else {
            free
        };
        let wide = free > 1240.;
        let tight = free < TIGHT_BELOW;
        let apart = if tight { 8. } else { 12. };
        let friends = (has_friends && !on_friends)
            .then(|| crate::friends::panel::opener(!wide, cx))
            .flatten();
        let menu = self.menu(!wide, tight, free < TIGHTEST_BELOW, window, cx);
        let install = self.install_button(!wide);
        let settings = self.settings_button(cx);

        let nav = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(NAV_ARROW_GAP))
            .child(
                nav_arrow("back", "arrow-left", self.can_back)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NavEvent::Back))),
            )
            .child(
                nav_arrow("forward", "arrow-right", self.can_forward)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NavEvent::Forward))),
            );

        // macOS: the traffic lights' gutter instead of the mark
        let left = if !mac {
            20.
        } else if window.is_fullscreen() {
            0.
        } else {
            TRAFFIC_LIGHT_GUTTER
        };
        let mark = !mac && (!native || crate::services::prefs::hyprland());
        // `h4 { font-size: 0 }`: the theme hides the title, so the mark
        // leaves its width to the update indicator
        let title_hidden = apply::font_size(slot::TITLE_BAR_TITLE) == Some(0.0);
        self.update_room.set(update_room);
        let brand = div()
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(18.))
            .pl(px(left))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    // .title-bar__brand { overflow: hidden }: a theme's long
                    // title text stops before the arrows
                    .overflow_hidden()
                    // .title-bar__brand h4: a theme's title, the mark here (a
                    // theme hiding or recoloring the title does it to the
                    // mark); a theme's .title-bar::before / h4::before text,
                    // the mark, then the ::after texts (`content: "ALL BLACK"`)
                    .when(mark, |row| {
                        use hydra_theme::PseudoElement::{After, Before};
                        let before = apply::generated(slot::TITLE_BAR_TITLE, Before);
                        let after = apply::generated(slot::TITLE_BAR_TITLE, After);
                        // a theme that decorates the h4 (its own logo in a
                        // ::before) styles a "Hydra" title text, not the
                        // mark: the text, so the logo isn't doubled
                        let as_text =
                            self.cloud_mark.is_none() && (before.is_some() || after.is_some());
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .min_w_0()
                                .children(before)
                                .when(as_text, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(theme::BODY_SIZE))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(white(1.0))
                                            .map(|d| apply::text(d, slot::TITLE_BAR_TITLE))
                                            .when(title_hidden, |d| d.hidden())
                                            .child(hydra_brand::NAME),
                                    )
                                })
                                .when(!as_text, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .map(|d| apply::text(d, slot::TITLE_BAR_TITLE))
                                            // `h4 { font-size: 0 }`: the theme
                                            // replaces the title (its ::before
                                            // and ::after draw instead)
                                            .when(title_hidden, |d| d.hidden())
                                            .child(match &self.cloud_mark {
                                                Some(mark) => mark.clone().into_any_element(),
                                                None => logo(free >= WORD_FROM),
                                            }),
                                    )
                                })
                                .children(after),
                        )
                    })
                    .child(self.update.clone()),
            )
            .child(menu);

        let border = if focused {
            crate::palette::accent()
        } else {
            white(0.0)
        };
        let field = div()
            .id("search-field")
            .occlude()
            .w_full()
            .max_w(px(340.))
            .h(px(46.))
            .rounded(px(key::CORNER))
            .border_2()
            .border_color(border)
            .bg(hex(0x1a1a1a))
            .map(|d| {
                if focused {
                    // .title-bar-search--focused
                    apply::focused(
                        apply::base(d, slot::TITLE_BAR_SEARCH),
                        slot::TITLE_BAR_SEARCH,
                    )
                } else {
                    apply::surface(d, slot::TITLE_BAR_SEARCH, key::CORNER)
                }
            })
            .transitions(|t| {
                crate::custom_theme::apply::eased(
                    t.border_color(millis(200).with_easing(ease)),
                    slot::TITLE_BAR_SEARCH,
                )
            })
            .when(!focused, |d| {
                d.hover(|s| apply::hover(s.border_color(white(0.2)), slot::TITLE_BAR_SEARCH))
            })
            .flex()
            .items_center()
            .px(px(14.))
            // after the native padding: the theme's padding, height and width
            // (`max-width` too) win
            .map(|d| {
                apply::boxed(
                    d,
                    slot::TITLE_BAR_SEARCH,
                    apply::BoxProps {
                        padding: true,
                        gap: true,
                        width: true,
                        height: true,
                        margin: false,
                    },
                )
            })
            .gap(px(8.))
            .on_click({
                let focus = self.search_focus.clone();
                move |_, window, cx| focus.focus(window, cx)
            })
            .track_focus(&self.search_focus.clone().tab_stop(true))
            // the dropdown hangs under the field; Up / Down / Escape / Enter
            .child(
                gpui::canvas(
                    |bounds, _, cx| {
                        if let Some(search) = crate::search::entity(cx) {
                            search.update(cx, |s, _| s.anchor = Some(bounds));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .key_context("TitleSearch")
            .on_action(|_: &crate::search::SearchUp, _, cx| crate::search::on_up(cx))
            .on_action(|_: &crate::search::SearchDown, _, cx| crate::search::on_down(cx))
            .on_action(|_: &crate::search::SearchEscape, window, cx| {
                crate::search::on_escape(window, cx)
            })
            .on_action(
                |_: &gpui_elements::editable_text::actions::Enter, window, cx| {
                    crate::search::on_enter(window, cx)
                },
            )
            .child(
                // the logo's pink, as an 8-bit cursor waiting for letters
                div()
                    .w(px(10.))
                    .h(px(20.))
                    .flex_none()
                    .bg(crate::palette::accent()),
            )
            .child(
                text_input("title-bar-search")
                    .state(search.downgrade())
                    .placeholder(if !hydra_core::config::ONLINE_SERVICES {
                        self.shared.tr(if wide {
                            "search.placeholder"
                        } else {
                            "search.placeholder_short"
                        })
                    } else if self.on_library {
                        self.shared.tr("header.search_library")
                    } else {
                        self.shared.tr("header.search")
                    })
                    // input.title-bar-search__input::placeholder / ::selection
                    .placeholder_color(apply::placeholder(
                        slot::TITLE_BAR_SEARCH_INPUT,
                        hex(theme::SUBTLE),
                    ))
                    .selection_color(
                        apply::selection(slot::TITLE_BAR_SEARCH_INPUT)
                            .unwrap_or(theme::hsla(hex(0x3e62c0))),
                    )
                    .caret_color(theme::hsla(crate::palette::accent()))
                    .caret_w(px(3.))
                    .flex_1()
                    .font_family(theme::PIXEL)
                    .font_features(theme::pixel_features())
                    .text_size(px(22.))
                    .text_color(
                        apply::text_color(slot::TITLE_BAR_SEARCH_INPUT).unwrap_or(hex(0xdadbe1)),
                    )
                    .map(|input| crate::components::input_viewport::input_viewport(input, &search)),
            )
            .when(has_text, |d| {
                d.child(
                    div()
                        .id("search-clear")
                        // a <button> (its mousedown keeps the field focused)
                        .map(crate::components::focus::keyboard_button)
                        .map(crate::components::focus::keep_focus)
                        .cursor_pointer()
                        .group("search-clear")
                        .flex_none()
                        .child(
                            svg()
                                .path(icon("x-small"))
                                .size(px(12.))
                                .text_color(hex(theme::SUBTLE))
                                .group_hover("search-clear", |s| s.text_color(hex(theme::MUTED))),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.search.update(cx, |s, cx| s.emplace("", cx));
                            this.search_focus.focus(window, cx);
                        })),
                )
            });

        div()
            .id("title-bar")
            .relative()
            .w_full()
            .h(px(TITLE_BAR_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .bg(hex(theme::BACKGROUND))
            .map(|d| apply::surface(d, slot::TITLE_BAR, 0.))
            .map(drag_area)
            // header.title-bar::before / ::after: the bar's first and last
            // flex items, around the brand, the search and the buttons
            .children(
                (!native && !mac)
                    .then(|| apply::generated(slot::TITLE_BAR, hydra_theme::PseudoElement::Before))
                    .flatten(),
            )
            .child(brand)
            .child(
                div()
                    .flex_1()
                    .min_w(px(64.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(12.))
                    .gap(px(8.))
                    .child(nav)
                    .child(field),
            )
            .child(div().flex_none().pr(px(apart)).child(install))
            .children(friends.map(|friends| div().flex_none().pr(px(apart)).child(friends)))
            .child(div().flex_none().pr(px(apart)).child(settings))
            .when(self.signed_in, |bar| {
                let route = self.route.clone();
                bar.child(feedback_button(route))
            })
            .children(
                (!native && !mac)
                    .then(|| apply::generated(slot::TITLE_BAR, hydra_theme::PseudoElement::After))
                    .flatten(),
            )
            // the system's buttons are elsewhere (the frame's, the traffic lights)
            .when(native || mac, |bar| bar.pr(px(12.)))
            .when(!native && cfg!(target_os = "linux"), |bar| {
                bar.child(
                    div()
                        .flex()
                        .flex_none()
                        .h_full()
                        .pl(px(8.))
                        .child(linux_control(
                            "minimize",
                            "dash",
                            WindowControlArea::Min,
                            false,
                        ))
                        .child(linux_control(
                            "maximize",
                            if maximized {
                                "screen-normal"
                            } else {
                                "screen-full"
                            },
                            WindowControlArea::Max,
                            false,
                        ))
                        .child(linux_control(
                            "close",
                            "x-small",
                            WindowControlArea::Close,
                            true,
                        )),
                )
            })
            .when(!native && cfg!(windows), |bar| {
                bar.child(
                    div()
                        .flex()
                        .flex_none()
                        .h_full()
                        .child(caption_button(
                            "minimize",
                            "caption-minimize",
                            WindowControlArea::Min,
                            false,
                        ))
                        .child(caption_button(
                            "maximize",
                            if maximized {
                                "caption-restore"
                            } else {
                                "caption-maximize"
                            },
                            WindowControlArea::Max,
                            false,
                        ))
                        .child(caption_button(
                            "close",
                            "caption-close",
                            WindowControlArea::Close,
                            true,
                        )),
                )
            })
            .when(!apply::has_border(slot::TITLE_BAR), |bar| {
                bar.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(1.))
                        .bg(theme::border()),
                )
            })
            .map(|bar| apply::over(bar, slot::TITLE_BAR, 0.))
    }
}
