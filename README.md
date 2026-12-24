<div align="center">

<img src="resources/icon.png" width="112" alt="A pixel arcade cabinet" />

# Chez Haruo

**One launcher for every game on my PC. Yours too, if you want it.**

### [Download for Windows](../../releases/latest)

Windows 10/11, 64-bit · free · no account needed

</div>

![The library: installed games first, the others grayed out below](docs/library.png)

I didn't want a different launcher for every game, so I made one that scans the
drives, finds what's installed and starts it from a single library. It's
written in Rust, runs locally and doesn't track you.

## Features

- Finds games from Steam, Epic, Riot and any folder you point it at
- Imports Steam hours, including games you've uninstalled
- Achievements with points and levels, also for non-Steam games when the game
  saves them somewhere readable
- Discover: Steam's catalogue by genre, rating and release date
- Storage: what's filling each drive, and moving or removing games
- Installs from Steam, local files, or JSON download sources you add
- Optional friends: who's online and what they're playing

| Discover | Game page |
|---|---|
| ![Discover](docs/discover.png) | ![A game's page](docs/game.png) |

## Install

Get `Chez-Haruo-Setup` from the [latest release](../../releases/latest), or the
`.zip` for a portable copy.

SmartScreen will warn about an unknown publisher: I don't pay for a code signing
certificate. **More info > Run anyway** gets past it. Only trust builds from
this repo. Updates inside the app are signed with my own key and ask before
they install.

## How I built it

- **No injection, hooks or overlay.** I start games the way a shortcut does and
  never touch the running process.
- **Local first.** Your library stays on your PC. I list every connection the
  app makes in the [guide](docs/guide.md#privacy).
- **No sources included.** You pick them, and you're responsible for what you
  download.
- **Defender scans downloaded games** before their first run, and no installer
  runs without your OK. It isn't a sandbox, so a bad file can still do damage.

## Docs

[Guide](docs/guide.md) · [Changelog](CHANGELOG.md) ·
[Building](docs/development.md) · [Issues](../../issues)

## License

I built this on top of [Hydra](https://github.com/hydralauncher/hydra). It's my
own fork, not made or supported by the Hydra team.
[What I changed](docs/FORK.md)

[Apache 2.0 with the Commons Clause](LICENSE): use it, change it, share it, don't
sell it. Third-party parts are in [NOTICE](NOTICE). Game names and art belong to
their owners, and the screenshots show a made-up library.
