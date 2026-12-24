# Development

How to build, run and test Chez Haruo: a Rust backend and a
[GPUI CE](https://crates.io/crates/gpui-ce) UI in one Cargo workspace. It
follows Hydra's code closely, so crates and many names still say `hydra`; the
name shown is set in `crates/hydra-brand`.

Rules that every change keeps:

- Nothing is injected into a game, no game process is hooked or patched.
- `hydra_core::config::ONLINE_SERVICES` stays off: no Hydra server is used.
- No source comes with the app, and no downloaded installer runs without a yes.
- Tests use a copy of the data (`HYDRA_USER_DATA`) and `HYDRA_TEST_MODE=1`,
  which blocks starting games, installers and downloads.

Only Windows is tested. [`web/`](../web/README.md) and the Linux and macOS
parts are Hydra's, unchanged and unused.

## Requirements

- Rust 1.95+ (edition 2024).
- CMake on Windows, to build the bundled SDL gamepad backend.
- FFmpeg 7 or 8 and dav1d, found through `pkg-config`.
  - Windows: vcpkg `ffmpeg[core,avcodec,avformat,avfilter,avdevice,swscale,swresample,dav1d,network]` +
    `dav1d`, and LLVM (for FFmpeg's bindings); `tools/env-windows.ps1` puts
    them on the path.
  - Linux: see "Building on Linux" below.
  - macOS: `brew install ffmpeg pkg-config`.

### Building on Linux

Ubuntu 24.04 packages (other distributions have the same libraries under
their own names):

```sh
sudo apt install build-essential pkg-config clang libclang-dev cmake ninja-build \
  nasm xz-utils curl ca-certificates patchelf libdav1d-dev zlib1g-dev libasound2-dev \
  libfontconfig1-dev libxkbcommon-dev \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libdbus-1-dev libssl-dev \
  libpipewire-0.3-dev libudev-dev libva-dev libvdpau-dev
export HYDRA_FFMPEG_PREFIX="$HOME/.local/hydra-ffmpeg"
bash tools/package/build-ffmpeg-linux.sh
export PKG_CONFIG_PATH="$HYDRA_FFMPEG_PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LD_LIBRARY_PATH="$HYDRA_FFMPEG_PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo build -p hydra-gpui             # target/debug/hydra
```

`build-ffmpeg-linux.sh` builds FFmpeg 8.0.1 from its checksum-pinned source
into an empty prefix of its own; running it again does nothing until the
version or flags change. `libpipewire-0.3-dev` is for capturing Wayland
windows (`hydra-capture`'s `pipewire` feature). The libtorrent bridge is
prebuilt; `hydra-torrent`'s build script copies it next to the binary, so
ship it in the same folder as `hydra`. In WSL, build in a WSL folder, not
under `/mnt/c`.

### Sidecars

Debug builds find these in the repository; packages carry them beside the
executable.

| Sidecar | Where | How to get it |
|---|---|---|
| 7-Zip (`7z.exe`/`7z.dll`, `7zzs`, `7zz`) and umu-run | `binaries/` | committed. `7z.exe` and `7z.dll` are the official 7-Zip x64 build (26.06), unchanged, so they are files Windows already knows; a rebuilt or modified copy is new to Smart App Control and may be blocked. Replace them only with another official build |
| The libtorrent bridge | `crates/hydra-torrent/bridge/prebuilt/` | committed; `bridge/prebuilt.ps1 update` rebuilds it |
| Legendary (Epic) | `legendary/<win32\|linux>/x64/` | `python tools/package/prepare-legendary.py [--platform win32\|linux]` (downloads the pinned release, and on Linux its private Python and glibc, and checks their hashes; `package-windows.ps1 -WithLegendary` and `package-linux.sh` run it; the Linux bundle needs a Linux host for its symlinks), or point `HYDRA_LEGENDARY_DIR` at one |
| The Epic prerequisite runner (Linux) | `binaries/epic-prerequisite-runner/x64/` | `tools/package/build-epic-prerequisite-runner.sh` (rustup's `x86_64-pc-windows-gnu` target and mingw) |

Without Legendary the app runs; Epic says what is missing.
`HYDRA_DEV_PACKAGE_PROBE=1` logs where each sidecar resolves.

## Run

```sh
cargo run -p hydra-gpui                                   # target/debug/hydra
cargo run -p hydra-gpui -- --path /game/steam/1091500     # open a route
cargo run -p hydra-gpui -- --locale en --size 1440x900
tools/bundle.sh                                           # macOS .app (dev build)
tools/package/package-linux.sh                            # release AppImage
```

Windows: `tools/package/package-windows.ps1` (release zip; `-Setup` for the setup
program too, with Inno Setup 7). Both strip the
build machine's paths and check the package for them.

On Windows, `. tools/env-windows.ps1` first; `--features console` keeps a
console for the logs.

Arguments: `--path <route>`, `--locale <code>`, `--size WxH`, `--hidden`
(no visible window, for scripted runs), `--quit-after <seconds>`.

Optional environment:

| Variable | Effect |
|---|---|
| `HYDRA_USER_DATA` | The data folder (use a copy for tests, never someone's real data). |
| `HYDRA_MUTE=1` | No sound. |
| `HYDRA_SAVE_STATS_LIBRARY=<file>` | Debug builds load the save stats library from this path, and again when it changes. |
| `HYDRA_LIBRARY_SYNC_DRY_RUN`, `HYDRA_STEAM_SYNC_DRY_RUN`, `HYDRA_EPIC_DRY_RUN` | Keep the integrations' writes local. With `HYDRA_EPIC_DRY_RUN=1` and no Legendary, Epic's Connect still opens the Epic sign-in window and stops before `auth --code` and the link. |
| `HYDRA_CLOUD_SAVE_DRY_RUN=1` | Every cloud save network write (v2 uploads, restores, snapshot and data deletions; emulation save uploads, restores, renames and deletions) is logged and skipped. Use it in every UI test. |
| `HYDRA_TORRENT_DRY_RUN=1` | The torrent engine never starts: torrent requests are logged and answered like an idle engine, so nothing downloads, seeds or reaches trackers and the DHT. `HYDRA_LIBRARY_SYNC_DRY_RUN` turns it on too. |
| `HYDRA_SOUVENIR_DRY_RUN=1` | The grouped souvenir worker's upload reservation, picture upload and achievements PUT are answered locally and logged (`achievements.txt`), and every other souvenir write (delete, visibility, like, report) is skipped. `=<error code>` (e.g. `subscription/active-subscription-required`) makes the reservation fail with that code instead. `HYDRA_LIBRARY_SYNC_DRY_RUN` and `HYDRA_DEV_SOUVENIR_SYNC_MOCK` turn it on too. |
| `HYDRA_GAMIFICATION_MOCK=1` | The profile's Missions tab with sample progress and missions; its reads, claims and swaps are answered in memory (never the API), and the GAMIFICATION flag is on. |
| `HYDRA_STEAM_PATH=<folder>` | Use this folder as the Steam install (a fixture copy), so tests never read or write the real one. |
| `HYDRA_CHAT_MOCK=1` | Fake conversations in the chat window (nothing is sent). |
| `HYDRA_CLOUD_SAVE_MOCK=<state>` | Sample cloud save data, no network (see `src/cloud_save/ui.rs`). |
| `HYDRA_DEV_*` | Screens and states opened for checks (each is read where it applies; search `crates/` for the name). |
| `HYDRA_ANALYTICS_DEBUG=1` | Prints every analytics event instead of sending it, in any build. Nothing is stored. |
| `HYDRA_UPDATE_FEED_URL`, `HYDRA_UPDATE_PUBLIC_KEY`, `HYDRA_UPDATE_INSTALL_DIR` | Debug builds only: the folder with `latest.yml`, the key it is signed with, and the folder an update goes into. They drive a whole update against a local server. |

## Releasing

Building and signing happen on the owner's PC, so the signing key never goes
to GitHub. That PC needs `gh` (signed in), OpenSSL 3, Python 3, Inno Setup 7 and
cargo-about 0.9.3.

1. Raise the number in `VERSION`.
2. Add a `## <version>` section to `CHANGELOG.md`: its lines are what people
   read in the update window.
3. Commit, and push to `main`.
4. Run `powershell -File tools\release\publish.ps1`. It stops unless
   everything is committed and pushed and the version is new. Then it runs all
   tests, builds the zip and the setup file, signs `latest.yml` and publishes
   the release. `-DryRun` does everything but publish, and leaves the files in
   `target\package`.

**How an update reaches people.** The app reads `latest.yml` and
`latest.yml.sig` from the newest release of `hydra_brand::REPOSITORY`. The
signature is checked before anything in the file is read; then the zip's size
and SHA-512. Only a higher version counts. GitHub doesn't show the releases of
a private repository to others, so updates work for them once it is public.

**The signing key** is an Ed25519 key in
`%USERPROFILE%\chezharuo-signing\update-key.pem`; `-Key` names another place.
`hydra_brand::UPDATE_KEY` is its public half. Keep a copy somewhere safe and
offline. Without it, the copies people have can't be updated any more; anybody
who gets it can sign a false update. To replace a key while you still have it,
publish a version signed with the old key that carries the new public half.

The **Build** workflow runs the tests and a release build on GitHub, by hand.

## Validating work

1. **Never drive a visible window with real input** on a machine someone is
   using. Run with `--hidden`, or on Linux under a private X server
   (`Xvfb :93 -screen 0 1600x1000x24`, then `DISPLAY=:93 GDK_BACKEND=x11`
   with `WAYLAND_DISPLAY` unset), with `HYDRA_USER_DATA` on a data copy, and
   drive it with `xdotool`. Without `GDK_BACKEND=x11`, GTK opens on the
   Wayland desktop instead.
2. **Watch memory and frame time**: the `HYDRA_FRAME_STATS=1` and
   `GPUI_DAMAGE_STATS=1` counters.

## Layout

```
Cargo.toml                    workspace (shared dependency versions, profiles)
VERSION                       the app version (read by hydra-core, hydra-gpui, tools/package)
crates/hydra-gpui/            the app (binary `hydra`)
  src/main.rs                 startup, windows, arguments
  src/shell.rs                the main window: title bar, routes, layers
  src/pages/                  the pages (catalogue, library, profile, settings, ...)
  src/game/                   the game page
  src/components/             shared widgets (buttons, modals, menus, scroll area, ...)
  src/services/               API, realtime, notifications, integrations, ...
  assets/                     icons, images and fonts embedded in the binary
crates/hydra-core/            main-process logic (API client, library, achievements, ...)
crates/hydra-db/              local data in LevelDB (imports an Electron install's data)
crates/hydra-i18n/            the locale files with i18next semantics
crates/hydra-media/           image loader, video engine
crates/hydra-store/           Steam store client, Hydra API artwork, Steam HTML
crates/hydra-launch/          launching games, process watching
crates/hydra-downloads/, hydra-torrent/, hydra-archive/, hydra-cloud-save/,
hydra-epic/, hydra-capture/
  (hydra-torrent/bridge/ is the C++ libtorrent bridge)
assets/                       the texts (assets/locales/en)
web/                          Hydra in the browser (Vite + React; web/README.md)
resources/                    the app and tray icons, sounds, Legendary's and umu's notices
about.toml, about.hbs         cargo-about's settings and template (the packages' Rust licenses)
binaries/                     sidecars (see "Sidecars")
epic-prerequisite-runner/     the Windows helper Epic prerequisites run through on Linux
packaging/                    the Windows setup program (setup.iss), the Linux desktop
                              file, the macOS icon
tools/
  bundle.sh                   macOS .app bundle for local testing
  env-windows.ps1             Windows build environment (vcpkg, FFmpeg)
  package/                    release packages (Windows zip and setup, AppImage, deb)
  release/publish.ps1         publishes a version
  test.ps1                    builds and runs every test
  run-hidden.ps1, window-shot.ps1   hidden test runs and window captures (Windows)
```

Icons in `crates/hydra-gpui/assets/icons/` are added by hand. Take the SVG
from Octicons, Phosphor or Lucide at the size it is drawn, keeping its
`width`, `height` and `viewBox`. Write every `currentColor` as `#ffffff`, and
give the root `<svg>` an `xmlns="http://www.w3.org/2000/svg"` and a
`fill="#ffffff"` when it has none (GPUI tints the alpha mask, so any opaque
color works). Save it as `<name>.svg`.

## Conventions

- The UI thread only touches UI state. Network, disk and decoding run on
  workers; results come back through `ui_thread::spawn` / `ui_thread::invoke`.
- HTTP goes through reqwest with rustls and ring.
