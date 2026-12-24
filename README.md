<div align="center">

<img src="resources/icon.png" width="128" alt="A pixel arcade cabinet" />

# Chez Haruo

**All the games on your PC in one place.**

A local-first game library for Windows. It finds what you have installed,
starts it, counts your hours, follows your achievements and helps you find
the next one.

[Download](../../releases/latest) · [First steps](#first-steps) ·
[Privacy](#privacy) · [Build it yourself](#build-it-yourself) ·
[What changed](CHANGELOG.md)

</div>

![The library, with search and filters on the right](docs/library.png)

> Chez Haruo is a personal, modified version of
> [Hydra](https://github.com/hydralauncher/hydra). It is not made, endorsed or
> supported by the Hydra team. [FORK.md](FORK.md) lists what differs.

## Contents

- [What it does](#what-it-does)
- [What it doesn't do](#what-it-doesnt-do)
- [Install](#install)
- [First steps](#first-steps)
- [Sources](#sources)
- [Achievements](#achievements)
- [Updates](#updates)
- [Safety](#safety)
- [Privacy](#privacy)
- [Known limits](#known-limits)
- [Build it yourself](#build-it-yourself)
- [How it is put together](#how-it-is-put-together)
- [Releasing](#releasing)
- [License](#license)

## What it does

| | |
|---|---|
| **Finds your games** | Reads what Steam, Epic Games, Riot and other launchers installed, and can look through folders you pick. Nothing is moved. Games you played on Steam but don't have installed can join too. |
| **Starts them** | From the home page, the library or the search (<kbd>Ctrl</kbd>+<kbd>K</kbd>). Steam and Epic games still start through their own launcher. |
| **Keeps them in order** | Your own lists, sorting, a custom order, and filters for where a game came from. |
| **Counts your hours** | Steam's own numbers for Steam games. You can correct the rest. |
| **Follows achievements** | With points, levels and a trophy for a finished list. |
| **Finds the next game** | Discover searches Steam's store by genre, players, rating and release date, and has the Game of the Year winners. |
| **Shows the details** | Pictures, description, system requirements, size on disk and how long a game takes. |
| **Manages space** | Storage shows what fills each drive, and can move or uninstall games. |
| **Installs games** | From Steam, from your own installers, or from lists of downloads (*sources*) that you add. |
| **Looks like an arcade** | Pixel letters, drawn icons and eight colour palettes. |

| Discover | A game's page |
|---|---|
| ![Discover](docs/discover.png) | ![A game's page](docs/game.png) |

| Home | Achievements |
|---|---|
| ![Home](docs/home.png) | ![A game's achievements](docs/achievements.png) |

<sub>The pictures use a made-up library. Game names, pictures and logos belong
to their owners.</sub>

## What it doesn't do

- It has no account, no servers of its own and no telemetry.
- It comes with no sources. You choose what to add, and you are responsible
  for having the right to download it.
- It never runs a downloaded installer without asking you.
- It doesn't inject code into games, change their memory or draw over them.

Chez Haruo starts games the way a shortcut does. No launcher can promise how
an anti-cheat behaves, but nothing here touches a running game.

## Install

You need Windows 10 (version 1809 or newer) or Windows 11, 64-bit.

1. Get `Chez-Haruo-Setup-<version>.exe` from the
   [newest release](../../releases/latest).
2. Open it. It installs only for you, and needs no administrator rights.

**Windows may say "Windows protected your PC".** The setup file isn't signed
with a paid certificate, so Windows doesn't know who made it. If you got it
from this page, choose **More info**, then **Run anyway**. If you got it
anywhere else, don't.

**Without installing:** unpack the `.zip` from the same page and open
`Chez Haruo.exe`. To keep your library in that folder as well, make an empty
folder called `data` beside the program before you first open it.

**Uninstalling** (Windows Settings > Apps) removes the program. Your games
stay, and it asks whether your library list and settings should stay too.

## First steps

1. Open the app. The games you have installed appear by themselves.
2. Something missing? Press **Add a game**: choose its program, or let the app
   look through folders you pick.
3. Open **Discover** to look for something new. **Save** keeps a game under
   *Want to play*.
4. **Settings** has the palettes, the downloads folder, the speed limit, your
   sources and **Storage**.

Tab, Enter and Esc work everywhere.

### How long a game takes

- Without any setup, a game shows its **typical playtime** from
  [SteamSpy](https://steamspy.com): half of its players on Steam have played
  longer. It isn't the time to finish the game, and the page says so.
- For **main story, extras and completionist** times, add a free key from
  [IGDB](https://api-docs.igdb.com/#getting-started) in **Settings > Library**.
- You can also type your own.

## Sources

A source is a list of downloads somebody publishes as a `.json` file. The app
comes with none. Add one in **Settings > Sources** by its `https` address;
matching games then offer **Install**.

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
`.msi` files. Only add a source you trust, and only download what you have the
right to: a source decides what ends up on your PC.

## Your Steam games and hours

The first start shows what was found and asks two things: which Steam account
is yours, if several people use Steam on the PC, and whether to add the games
you played but don't have installed. **Settings > Library > Steam** opens the
same window later.

- Hours come from the file Steam keeps on this PC for each account. There is no
  Steam login, and nothing in Steam is changed.
- Steam writes that file once you have signed in to it. On a new PC, open Steam
  first.
- Games you own but never played aren't in that file, so they don't show. Games
  whose name Steam hasn't saved on this PC are left out too.
- The Library shows installed games first, and the others grayed out below
  them.

## Achievements

- **Steam games:** read from the files Steam keeps on this PC, for the account
  you chose, or the one Steam used last. No Steam login is needed and nothing in Steam is changed. When
  Steam has saved nothing about a game here, the app shows the list and says
  that the unlocked ones can't be read.
- **Other games:** matched to the same game on Steam by name. An unlock shows
  when the game saves it somewhere the app can read. Some never do.
- Rare achievements give more points. Points add up to a level, and a finished
  list gives a trophy. It is all just for you, on your PC.

## Updates

When a new version is out, a window says what is new. **Update now** downloads
it; nothing is downloaded before that. **Later** leaves you alone until the
next start or a newer version. It never appears while a game is running.
**Settings > General**, under About, can look for an update at any time.

An update is only accepted when it is signed with this project's key and
arrives unchanged. If the new version keeps crashing, the old one comes back.
Your library and settings are not part of an update.

## Safety

What the app does to protect you:

- Before a downloaded game first runs, Microsoft Defender checks its folder.
  It is checked again when one of its program files changes. If Defender can't
  check it, the app asks you.
- Downloaded installers start only after you say yes, through Windows' normal check, and
  the question names the verified publisher or says that it is unknown.
- Directly downloaded files, and the installers in torrents and archives, get
  Windows' "from the internet" mark.
- An archive can't write outside the folder it is unpacked into.
- A link on a web page can't start a game without asking you.
- Games from stores and games from elsewhere don't run at the same time.

**This lowers the risk. It doesn't remove it.** The app is not a sandbox: a
program from a bad source can still do harm once you run it, and an antivirus
doesn't know every threat. Found a hole? See [SECURITY.md](SECURITY.md).

## Privacy

Your library, hours and settings stay on your PC, in `%APPDATA%\chezharuo`. The
app connects to:

| To | For | Sent |
|---|---|---|
| Steam | search, pictures, details, lists of achievements | the game's number, what you search, or the name of a game that isn't from a store |
| SteamSpy, IGDB | how long games take (can be turned off) | the game's number or name |
| Twitch, only with an IGDB key | signing in to IGDB, which Twitch runs | the key you typed |
| Epic's store | details of your Epic games | the game's Epic name |
| GitHub | looking for a new version of this app | an ordinary web request |
| the sources you add, and the hosts they link to | lists and downloads | an ordinary web request |
| other people and public trackers, for torrents | downloading | your IP address, as with any torrent |

An IGDB key is stored encrypted for your Windows account.

## Known limits

- Windows warns about the setup file, because it isn't signed with a paid
  certificate.
- Achievements of games that aren't Steam's depend on what the game writes.
- Story times from IGDB need your own key, and were only tested against a
  stand-in for IGDB.
- Not tested with real files yet: a large torrent, archives in several parts,
  and `.exe` installers from a source.
- Only Windows is tested. Hydra's code for Linux and macOS is still in the
  repository, unused.
- The app is in English only.

## Build it yourself

You need Windows, [Rust](https://rustup.rs) (stable), Visual Studio's C++ build
tools, CMake, LLVM, and [vcpkg](https://github.com/microsoft/vcpkg) with FFmpeg
and dav1d:

```powershell
vcpkg install "ffmpeg[core,avcodec,avformat,avfilter,avdevice,swscale,swresample,dav1d,network]:x64-windows" dav1d:x64-windows pkgconf:x64-windows
. .\tools\env-windows.ps1
cargo run -p hydra-gpui
```

| To | Run |
|---|---|
| test everything | `powershell -File tools\test.ps1` |
| make the zip | `powershell -File tools\package\package-windows.ps1` |
| make the zip and the setup file | the same with `-Setup` (needs [Inno Setup 7](https://jrsoftware.org/isinfo.php)) |

[docs/development.md](docs/development.md) has the rest: rules, test switches,
and how the code is laid out.

## How it is put together

Rust throughout, with the window drawn by
[GPUI CE](https://crates.io/crates/gpui-ce). The window isn't a web
page; only one file host needs a hidden Windows web view.

```mermaid
flowchart TD
    UI["hydra-gpui<br/>window, pages, services"]
    CORE["hydra-core<br/>library, scan, achievements, sources"]
    DB[("hydra-db<br/>data on this PC")]
    STORE["hydra-store<br/>Steam's store, playtimes"]
    DL["hydra-downloads<br/>queue, file hosts"]
    TOR["hydra-torrent<br/>libtorrent"]
    ARC["hydra-archive<br/>zip, 7z, rar"]
    LAUNCH["hydra-launch<br/>starting and watching games"]
    UPD["hydra-update<br/>signed updates"]

    UI --> CORE
    UI --> STORE
    UI --> DL
    UI --> LAUNCH
    UI --> UPD
    CORE --> DB
    DL --> TOR
    DL --> ARC
```

| Folder | What is in it |
|---|---|
| `crates/` | the app; most names still say `hydra`, to stay close to the original |
| `assets/` | the texts |
| `packaging/windows/` | the setup program |
| `tools/` | building, packaging, the logo and releases |
| `third_party/` | patched copies of two libraries |
| `web/` | Hydra's web version, unused here |

## Releasing

For the owner: raise `VERSION`, write what is new in
[CHANGELOG.md](CHANGELOG.md), commit, then run `tools\release\publish.ps1`. It
tests, builds, signs and publishes; everybody's copy finds the new version by
itself. [docs/development.md](docs/development.md#releasing) explains the
signing key.

## License

[Apache License 2.0 with the Commons Clause](LICENSE), like Hydra: you may use,
change and share it, but not sell it. Thanks to the
[Hydra](https://github.com/hydralauncher/hydra) contributors, whose work this
is built on. Bundled parts keep their own licences, listed in
[NOTICE](NOTICE). Game names, pictures and logos belong to their owners.
