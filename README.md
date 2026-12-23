<div align="center">

<img src="resources/icon.png" width="112" alt="" />

# Chez Haruo

**All the games on your PC in one place.**

A local-first game library for Windows: it finds what you have installed,
starts it, keeps track of your hours, and helps you install more.

</div>

![A game's page](docs/screenshot-game.png)

Chez Haruo is a personal, modified version of
[Hydra](https://github.com/hydralauncher/hydra). It is not made, endorsed or
supported by the Hydra team. [FORK.md](FORK.md) lists what differs.

## What it does

- **Finds your games.** It reads what Steam, Epic Games, Riot and others have
  installed, and can look through your own folders. Nothing is moved.
- **Starts them.** Play from the home page, the library or the search bar.
  Steam and Epic games still start through their own launcher.
- **Counts your hours**, using Steam's own numbers for Steam games. You can
  correct the rest.
- **Shows useful pages** for each game: pictures, details, system
  requirements, size on disk and how long it takes.
- **Manages space.** Storage shows what fills each drive, and can move or
  uninstall games.
- **Installs games** from Steam, from your own installers, or from lists of
  downloads (*sources*) that you add.
- **Looks like an arcade**, in eight colour palettes.

## What it doesn't do

- It has no account, no servers of its own and no telemetry.
- It comes with no sources. You choose what to add, and you are responsible
  for having the right to download it.
- It never runs a downloaded installer without asking you.
- It doesn't inject code into games, change their memory or draw over them.

Chez Haruo starts games the way a shortcut does. No launcher can promise how
an anti-cheat behaves, but nothing here touches a running game.

## Install

There is no ready-made download yet: [build it](#build) for now. Windows 10 or
11, 64-bit. Linux code from Hydra is still in the repository but isn't tested.

## Use

1. Open the app. Your installed games appear by themselves.
2. Something missing? Press **+**: choose its program, or let the app look
   through folders you pick.
3. To install from a list of downloads, open **Settings > Sources**, press
   **Add a source** and paste the address of its `.json` file. Matching games
   then offer **Install**.
4. **Settings** also has the palettes, the downloads folder, the speed limit
   and **Storage**.

Ctrl+K opens the search. Tab, Enter and Esc work everywhere.

### Format of a source

```json
{
  "name": "My games",
  "downloads": [
    {
      "title": "Example Game 1.2",
      "uris": ["https://example.com/example-game-1.2.zip"],
      "uploadDate": "2026-12-01T00:00:00Z",
      "fileSize": "150 MB"
    }
  ]
}
```

Links may be magnet links, or `https` links to `.zip`, `.7z`, `.rar`, `.exe` or
`.msi` files.

### How long to beat

- Without any setup, a game shows its **typical playtime** from
  [SteamSpy](https://steamspy.com): half of its players on Steam have played
  longer. It isn't the time to finish the game, and the page says so.
- For **main story, extras and completionist** times, add a free key from
  [IGDB](https://api-docs.igdb.com/#getting-started) in **Settings > Library**.
- You can also type your own.

## Privacy

Your library, hours and settings stay in `%APPDATA%\chezharuo` on your PC. The app
connects to:

| To | For | Sent |
|---|---|---|
| Steam's store | search, pictures, details | the game's number, or what you search |
| SteamSpy, IGDB | how long games take (can be turned off) | the game's number or name |
| Twitch (only with an IGDB key) | signing in to IGDB, which Twitch runs | the key you typed |
| Epic's store | details of your Epic games | the game's Epic name |
| the sources you add, and the hosts they link to | lists and downloads | an ordinary web request |
| other people, for torrents | downloading | your IP address, as with any torrent |

An IGDB key is stored encrypted for your Windows account.

## Build

You need Windows, [Rust](https://rustup.rs) (stable), Visual Studio's C++ build
tools, CMake, LLVM, and [vcpkg](https://github.com/microsoft/vcpkg) with FFmpeg
and dav1d:

```powershell
vcpkg install "ffmpeg[core,avcodec,avformat,avfilter,avdevice,swscale,swresample,dav1d,network]:x64-windows" dav1d:x64-windows pkgconf:x64-windows
. .\tools\env-windows.ps1
cargo run -p hydra-gpui
```

Tests: `cargo test --workspace`. A folder to share:
`powershell -File tools\package\package-windows.ps1`. More in
[docs/development.md](docs/development.md).

## Known limits

- Windows may warn about the program, as it isn't signed.
- The app doesn't update itself.
- Story times from IGDB need your own key.
- Some settings and texts that only matter on Linux are Hydra's.

[docs/PROGRESS.md](docs/PROGRESS.md) has the full list, with what was tested
and how.

## License

[Apache License 2.0 with the Commons Clause](LICENSE), like Hydra: you may use,
change and share it, but not sell it. Bundled parts keep their own licences,
listed in [NOTICE](NOTICE). Game names, pictures and logos belong to their
owners.
