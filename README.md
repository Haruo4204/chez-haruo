<div align="center">

<img src="resources/icon.png" width="96" alt="" />

# Chez Haruo

Local-first Windows game launcher in Rust + GPUI. No Electron.

[![Latest release](https://img.shields.io/github/v/release/Haruo4204/chez-haruo?label=release&color=f2b3c0)](https://github.com/Haruo4204/chez-haruo/releases/latest)
[![Rust 1.95+](https://img.shields.io/badge/rust-1.95%2B-b7410e)](docs/development.md#requirements)
[![Windows 10/11](https://img.shields.io/badge/windows-10%20%2F%2011-0078d4)](#install)
[![Apache 2.0 + Commons Clause](https://img.shields.io/badge/license-Apache%202.0%20%2B%20Commons%20Clause-555)](LICENSE)

</div>

![The library in the For you order: Playing now, New here and Your regulars](docs/library.png)

I wanted one library for everything installed on my PC, without a browser engine
drawing it and without an account. It scans the drives, reads what the stores
already keep on disk, and starts games the way a shortcut does.

## Features

- **Library**: Steam, Epic, Riot and any folder. Steam hours are read from
  Steam's own files, uninstalled games included.
- **For you**: the default order groups games by when you played them, when they
  were added and how many hours they have. A-Z, most played, drag to reorder and the rest are still there.
- **Achievements** with points and levels, also for non-Steam games that save
  their unlocks somewhere readable.
- **Discover**: Steam's catalogue by genre, players, rating and release date.
- **Storage**: what fills each drive, and moving or removing games.
- **Downloads**: HTTP and torrents, from JSON sources you add. None are included.
- **Friends** (optional): who is online and what they play.

| Discover | Game page |
|---|---|
| ![Discover](docs/discover.png) | ![A game's page](docs/game.png) |

## Install

From the [latest release](https://github.com/Haruo4204/chez-haruo/releases/latest):

- `Chez-Haruo-Setup-*.exe`: the setup.
- `Chez-Haruo-*-windows-x64.zip`: portable. An empty `data` folder beside the
  executable keeps everything in it.

The builds have no code signing certificate, so SmartScreen warns about an
unknown publisher: **More info > Run anyway**.

## Build from source

Needs Rust 1.95+, CMake, LLVM and [vcpkg](https://github.com/microsoft/vcpkg)
(in `%USERPROFILE%\vcpkg`, or set `VCPKG_ROOT`). In PowerShell:

```powershell
git clone https://github.com/Haruo4204/chez-haruo
cd chez-haruo

vcpkg install "ffmpeg[core,avcodec,avformat,avfilter,avdevice,swscale,swresample,dav1d,network]:x64-windows" dav1d:x64-windows pkgconf:x64-windows

. .\tools\env-windows.ps1       # FFmpeg, dav1d and LLVM on the path
cargo run -p hydra-gpui

powershell -File tools\test.ps1 # every test
```

`tools\package\package-windows.ps1` makes the release zip, and the setup too
with `-Setup`. Arguments, test mode and releasing are in
[docs/development.md](docs/development.md).

## How it works

```mermaid
flowchart LR
    UI["hydra-gpui<br/>window, pages, services"] --> CORE["hydra-core<br/>library, scan, achievements"]
    UI --> LAUNCH["hydra-launch<br/>start and watch games"]
    UI --> DL["hydra-downloads<br/>HTTP, libtorrent, unpacking"]
    UI --> UPD["hydra-update<br/>signed updates"]
    CORE --> DB[("hydra-db<br/>LevelDB")]
    UI -. optional .-> SRV["server/<br/>friends"]
```

- **UI**: [GPUI CE](https://crates.io/crates/gpui-ce) draws the window on the
  GPU. Network, disk and image decoding run on workers and hand results back to
  the UI thread.
- **Starting games**: Steam games go through `steam://`, Riot games through
  Riot's client, and others as ordinary programs of their own.
- **Watching games**: every 2 seconds the running processes are compared with
  the library's executables. That is where play time comes from; only process names and
  paths are read.
- **Updates**: a release carries `latest.yml` and an Ed25519 signature of it.
  The signature is checked against the key in the build before the file is read,
  then the zip's size and SHA-512. Nothing is downloaded until you press
  **Update now**, and the old version comes back if the new one keeps crashing.
- **Data**: LevelDB in `%APPDATA%\chezharuo`, or in `data` beside the executable.
  No analytics. Every connection the app makes, and what it sends, is in the
  [guide](docs/guide.md#privacy).
- **Friends**: the one optional account. A Cloudflare Worker with D1 and one
  Durable Object; the password is hashed on the PC before anything is sent.

## Project layout

| Path | What it is |
|---|---|
| `crates/hydra-gpui` | the app: window, pages, services |
| `crates/hydra-core` | library, scanning, sorting, achievements, sources |
| `crates/hydra-launch` | launching, process watching, installers |
| `crates/hydra-downloads`, `hydra-torrent`, `hydra-archive` | download queue, libtorrent bridge, zip/7z/rar |
| `crates/hydra-store`, `hydra-epic` | Steam's store data, Epic through Legendary |
| `crates/hydra-update` | update feed, signature, staging, rollback |
| `crates/hydra-db` | LevelDB storage |
| `server/` | the friends server (JavaScript, Cloudflare Workers) |
| `tools/`, `packaging/` | build, test, package and release scripts |

The crates keep Hydra's names, because this is a fork.

## Limits

- No injection, hooks or overlay. I don't control how an anti-cheat behaves, but
  nothing here touches a running game's memory or files.
- Microsoft Defender scans a downloaded game before its first run, and a
  downloaded installer needs your OK. That lowers the risk; it isn't a sandbox.
- Windows only. The Linux and macOS code from upstream is still there, unbuilt
  and untested.
- What still hasn't been tested is under
  [Known limits](docs/guide.md#known-limits).

## Contributing

Bug reports and ideas go in the
[issues](https://github.com/Haruo4204/chez-haruo/issues). Read
[CONTRIBUTING](.github/CONTRIBUTING.md) before sending a change, and
[SECURITY](.github/SECURITY.md) for vulnerabilities.

## Docs

[Guide](docs/guide.md) · [Changelog](CHANGELOG.md) ·
[Development](docs/development.md) · [Changes from Hydra](docs/FORK.md)

## License

[Apache 2.0 with the Commons Clause](LICENSE): source available. Use it, change
it and share it, but don't sell it.

Built on [Hydra](https://github.com/hydralauncher/hydra) by Los Broxas. This is
my own fork, not made or supported by the Hydra team. Third-party parts are in
[NOTICE](NOTICE). Game names and art belong to their owners; the screenshots show
a made-up library.
