//! Drives the main window from a script (`HYDRA_MAIN_TEST` with `--hidden`,
//! `HYDRA_MAIN_SCRIPT`), to look at the app without showing it.

use std::time::Duration;

use gpui::{AnyWindowHandle, App, AppContext};

/// `shot <file.png>`: the window's last presented frame, read the way
/// `tools/window-shot.ps1` reads it (PrintWindow with PW_CLIENTONLY |
/// PW_RENDERFULLCONTENT), so it works while the window is covered and at an
/// exact moment of a script (a transition's frames).
#[cfg(windows)]
fn shot(window: AnyWindowHandle, path: &str, cx: &mut gpui::AsyncApp) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let hwnd = cx.update_window(
        window,
        |_, window, _| match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
            _ => None,
        },
    );
    let Ok(Some(hwnd)) = hwnd else {
        eprintln!("script: shot {path}: no window handle");
        return;
    };
    match print_window(hwnd as _) {
        Some(image) => match image.save(path) {
            Ok(()) => eprintln!(
                "script: wrote {path} ({}x{})",
                image.width(),
                image.height()
            ),
            Err(error) => eprintln!("script: shot {path}: {error}"),
        },
        None => eprintln!("script: shot {path}: PrintWindow failed"),
    }
}

#[cfg(windows)]
fn print_window(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<image::RgbaImage> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn PrintWindow(
            hwnd: windows_sys::Win32::Foundation::HWND,
            hdc: *mut core::ffi::c_void,
            flags: u32,
        ) -> i32;
    }
    const PW_CLIENTONLY: u32 = 1;
    const PW_RENDERFULLCONTENT: u32 = 2;

    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bitmap as _);
        let printed = PrintWindow(hwnd, dc as _, PW_CLIENTONLY | PW_RENDERFULLCONTENT) != 0;
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let read = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            pixels.as_mut_ptr() as _,
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(dc, old);
        DeleteObject(bitmap as _);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        if !printed || read == 0 {
            return None;
        }
        // BGRA -> RGBA, opaque
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        image::RgbaImage::from_raw(w as u32, h as u32, pixels)
    }
}

/// `shot <file.png>` on Linux (X11 only, for runs under a private Xvfb, see
/// docs/development.md, "Validating work"): ImageMagick's `import` reads the window's
/// pixels from the X server. It runs to the end on the UI thread, so no new frame is presented
/// meanwhile: the shot is the frame of that moment, as on Windows.
#[cfg(target_os = "linux")]
fn shot(window: AnyWindowHandle, path: &str, cx: &mut gpui::AsyncApp) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let xid = cx.update_window(
        window,
        |_, window, _| match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Xlib(handle)) => Some(handle.window as u64),
            Ok(RawWindowHandle::Xcb(handle)) => Some(handle.window.get() as u64),
            _ => None,
        },
    );
    let Ok(Some(xid)) = xid else {
        eprintln!("script: shot {path}: not an X11 window");
        return;
    };
    let status = std::process::Command::new("import")
        .args(["-window", &format!("0x{xid:x}"), path])
        .stdin(std::process::Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => match image::image_dimensions(path) {
            Ok((w, h)) => eprintln!("script: wrote {path} ({w}x{h})"),
            Err(error) => eprintln!("script: shot {path}: {error}"),
        },
        Ok(status) => eprintln!("script: shot {path}: import exited with {status}"),
        Err(error) => eprintln!("script: shot {path}: import: {error}"),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn shot(_window: AnyWindowHandle, path: &str, _cx: &mut gpui::AsyncApp) {
    eprintln!("script: shot {path}: Windows and Linux only");
}

/// `HYDRA_MAIN_TEST=WxH` with `--hidden`: the main window
/// as a background test window, just left of the desktop at that client
/// size, shown without the focus, for captures of the desktop UI
/// (`HYDRA_MAIN_SCRIPT`). Returns its bounds.
pub fn window_bounds(
    hidden: bool,
    display: gpui::Bounds<gpui::Pixels>,
) -> Option<gpui::WindowBounds> {
    if !hidden {
        return None;
    }
    let value = std::env::var("HYDRA_MAIN_TEST").ok()?;
    let (w, h) = value.split_once('x')?;
    let (w, h): (f32, f32) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
        gpui::point(display.origin.x - gpui::px(w + 100.), display.origin.y),
        gpui::size(gpui::px(w), gpui::px(h)),
    )))
}

/// `HYDRA_MAIN_SCRIPT` for the `HYDRA_MAIN_TEST` window: `wait <ms>`,
/// `nav <path>` (the shell's router), `move` / `click` / `down` / `up <x> <y>`
/// and `wheel <x> <y> <dy>` (the mouse through the window's own event
/// handling; a `move` between a `down` and its `up` has the left button
/// held, a drag), `key <keystroke>`, `type <text>`, `shot <png>`,
/// `notifshot <prefix> <count> <ms>` (the achievement notification host),
/// `quit`.
pub fn run(cx: &mut App) {
    let Ok(script) = std::env::var("HYDRA_MAIN_SCRIPT") else {
        return;
    };
    let commands: Vec<String> = script
        .split(';')
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect();
    cx.spawn(async move |cx| {
        // a `down` without its `up` holds the left button: the `move`s in
        // between are drag moves (pressed_button Left), as a real mouse's
        let mut held = false;
        for command in commands {
            let (name, arg) = match command.split_once(char::is_whitespace) {
                Some((name, arg)) => (name, arg.trim().to_string()),
                None => (command.as_str(), String::new()),
            };
            match name {
                "wait" => {
                    let ms = arg.parse().unwrap_or(0);
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                }
                "nav" => {
                    let _ = cx.update(|cx| crate::shell::navigate(arg, cx));
                }
                "shot" => {
                    let window = cx.update(|cx| crate::shell::main_window(cx));
                    match window {
                        Some(window) => shot(window, &arg, cx),
                        None => eprintln!("main script: shot {arg}: no main window"),
                    }
                }
                // `notifshot <prefix> <count> <ms>`: the achievement
                // notification host window (Windows), `count` captures `ms`
                // apart as <prefix>-NNN.png, while it is open
                "notifshot" => {
                    let mut parts = arg.split_whitespace();
                    let prefix = parts.next().unwrap_or_default().to_string();
                    let count: usize = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1);
                    let every: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(250);
                    for index in 0..count {
                        let window =
                            cx.update(|cx| crate::achievement_notification::host_window(cx));
                        if let Some(window) = window {
                            shot(window, &format!("{prefix}-{index:03}.png"), cx);
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(every))
                            .await;
                    }
                }
                "move" | "click" => {
                    let mut parts = arg.split_whitespace().filter_map(|v| v.parse::<f32>().ok());
                    let (Some(x), Some(y)) = (parts.next(), parts.next()) else {
                        eprintln!("main script: {name} <x> <y>");
                        continue;
                    };
                    let Some(window) = cx.update(|cx| crate::shell::main_window(cx)) else {
                        eprintln!("main script: {name}: no main window");
                        continue;
                    };
                    let click = name == "click";
                    let _ = cx.update_window(window, |_, window, cx| {
                        let position = gpui::point(gpui::px(x), gpui::px(y));
                        window.dispatch_event(
                            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position,
                                pressed_button: (held && !click).then_some(gpui::MouseButton::Left),
                                modifiers: Default::default(),
                            }),
                            cx,
                        );
                        if click {
                            window.dispatch_event(
                                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                                    button: gpui::MouseButton::Left,
                                    position,
                                    modifiers: Default::default(),
                                    click_count: 1,
                                    first_mouse: false,
                                }),
                                cx,
                            );
                            window.dispatch_event(
                                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                                    button: gpui::MouseButton::Left,
                                    position,
                                    modifiers: Default::default(),
                                    click_count: 1,
                                }),
                                cx,
                            );
                        }
                        window.refresh();
                    });
                }
                "down" | "up" | "mdown" | "mup" | "wheel" => {
                    let values: Vec<f32> = arg
                        .split_whitespace()
                        .filter_map(|v| v.parse::<f32>().ok())
                        .collect();
                    let (Some(&x), Some(&y)) = (values.first(), values.get(1)) else {
                        eprintln!("main script: {name} <x> <y> [dy]");
                        continue;
                    };
                    let Some(window) = cx.update(|cx| crate::shell::main_window(cx)) else {
                        eprintln!("main script: {name}: no main window");
                        continue;
                    };
                    let position = gpui::point(gpui::px(x), gpui::px(y));
                    match name {
                        "down" => held = true,
                        "up" => held = false,
                        _ => {}
                    }
                    let input = match name {
                        "mdown" => gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            button: gpui::MouseButton::Middle,
                            position,
                            modifiers: Default::default(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        "mup" => gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                            button: gpui::MouseButton::Middle,
                            position,
                            modifiers: Default::default(),
                            click_count: 1,
                        }),
                        "down" => gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            button: gpui::MouseButton::Left,
                            position,
                            modifiers: Default::default(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        "up" => gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                            button: gpui::MouseButton::Left,
                            position,
                            modifiers: Default::default(),
                            click_count: 1,
                        }),
                        // `wheel x y dy`: dy > 0 scrolls the content down.
                        _ => gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                            position,
                            delta: gpui::ScrollDelta::Pixels(gpui::point(
                                gpui::px(0.),
                                gpui::px(-values.get(2).copied().unwrap_or(0.)),
                            )),
                            modifiers: Default::default(),
                            touch_phase: gpui::TouchPhase::Moved,
                        }),
                    };
                    let _ = cx.update_window(window, |_, window, cx| {
                        window.dispatch_event(input, cx);
                        window.refresh();
                    });
                }
                // `key escape`, `key enter`, `key ctrl-a` (gpui keystroke syntax);
                // `type <text>` types each character as a keystroke.
                "key" | "type" => {
                    let keystrokes: Vec<gpui::Keystroke> = if name == "key" {
                        match gpui::Keystroke::parse(&arg) {
                            Ok(keystroke) => vec![keystroke],
                            Err(_) => {
                                eprintln!("main script: key {arg}: not a keystroke");
                                continue;
                            }
                        }
                    } else {
                        arg.chars()
                            .map(|c| gpui::Keystroke {
                                modifiers: Default::default(),
                                key: if c == ' ' {
                                    "space".to_string()
                                } else {
                                    c.to_lowercase().to_string()
                                },
                                key_char: Some(c.to_string()),
                            })
                            .collect()
                    };
                    let Some(window) = cx.update(|cx| crate::shell::main_window(cx)) else {
                        eprintln!("main script: {name}: no main window");
                        continue;
                    };
                    let _ = cx.update_window(window, |_, window, cx| {
                        for keystroke in keystrokes {
                            window.dispatch_keystroke(keystroke.clone(), cx);
                            // a focused button is pressed as the key comes up
                            let up = gpui::KeyUpEvent { keystroke };
                            window.dispatch_event(gpui::PlatformInput::KeyUp(up), cx);
                        }
                        window.refresh();
                    });
                }
                "quit" => {
                    let _ = cx.update(|cx| cx.quit());
                    return;
                }
                other => eprintln!("main script: unknown command {other}"),
            }
        }
    })
    .detach();
}
