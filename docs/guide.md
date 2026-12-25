# Guide

How everything works, in more detail than the [front page](../README.md).

- [First steps](#first-steps)
- [Your Steam games and hours](#your-steam-games-and-hours)
- [Achievements](#achievements)
- [Sources](#sources)
- [Updates](#updates)
- [Safety](#safety)
- [Privacy](#privacy)
- [Known limits](#known-limits)

## First steps

- Installed games show up on their own. **Add a game** covers the rest: pick an
  executable, or folders to scan.
- **Save** in **Discover** puts a game under *Want to play*.
- Palettes, downloads folder, speed limit, sources and **Storage** are in
  **Settings**.
- Tab, Enter and Esc work everywhere.

### How long a game takes

- Without any setup, a game shows its **typical playtime** from
  [SteamSpy](https://steamspy.com): half of its players on Steam have played
  longer. That's not the time to finish it.
- For **main story, extras and completionist** times, add a free key from
  [IGDB](https://api-docs.igdb.com/#getting-started) in **Settings > Library**.
- You can also type your own.

### Portable

Unpack the `.zip` from the [newest release](../../../releases/latest) and open
`Chez Haruo.exe`. For a fully portable library, create
an empty `data` folder beside it before the first start.

### Uninstalling

Windows Settings > Apps removes the program. Your games stay, and it asks
whether your library list and settings should stay too.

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

### The For you order

The Library's default order puts installed games in groups, each game in the
first one that fits:

1. **Playing now**: played in the last two weeks, newest first
2. **New here**: added in the last 30 days and played less than two hours. What
   came in on the library's first day doesn't count
3. **Your regulars**: 10 hours or more and played in the last six months, or 100
   hours or more in the last year
4. **Pick it back up**: two hours or more, then nothing for two months
5. **Everything else**: A to Z

Favorites lead their group. With fewer than eight installed games they stay
together. The order is worked out on this PC and doesn't change while the app is
open; only new games are added to it. The other orders are under **Sort by**.

## Achievements

![A game's achievements](achievements.png)

- **Steam games:** read from the files Steam keeps on this PC, for the account
  you chose, or the one Steam used last. When Steam has saved nothing about a
  game here, the app shows the list and says that the unlocked ones can't be
  read.
- **Other games:** matched to the same game on Steam by name. An unlock shows
  when the game saves it somewhere the app can read. Some never do.
- Rare achievements give more points. Points add up to a level, and a finished
  list gives a trophy. All of it stays on your PC.

## Sources

A source is a list of downloads somebody publishes as a `.json` file. I don't
ship any. Add one in **Settings > Sources** by its `https` address;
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
`.msi` files. A source decides what ends up on your PC, so add ones you trust
and download what you have the right to.

## Updates

When a new version is out, a window says what is new. **Update now** downloads
it; nothing is downloaded before that. **Later** leaves you alone until the
next start or a newer version. It never appears while a game is running.
**Settings > About** can look for an update at any time.

The app only accepts updates signed with my key. If the new version keeps
crashing, the old one comes back.
Your library and settings are not part of an update.

## Safety

I start games the way a shortcut does: no code injection, no memory changes, no
overlay. I can't promise how any anti-cheat behaves, but nothing here touches a
running game.

What I put in place:

- Before a downloaded game first runs, Microsoft Defender checks its folder.
  It is checked again when one of its program files changes. If Defender can't
  check it, the app asks you.
- Downloaded installers start only after you say yes (or tick **Install it for me
  when it's done** for that download), through Windows' normal check. The question
  names the verified publisher or says that it is unknown.
- Directly downloaded files, and the installers in torrents and archives, get
  Windows' "from the internet" mark.
- An archive can't write outside the folder it is unpacked into.
- A link on a web page can't start a game without asking you.
- Games from stores and games from elsewhere don't run at the same time.

**This lowers the risk, it doesn't remove it.** The app isn't a sandbox, and
Defender doesn't know every threat. Found a hole? See [SECURITY.md](../.github/SECURITY.md).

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
| my friends server, only with an account | friends | your name, friend code, picture, status, friends, and what you chose to share |
| other people and public trackers, for torrents | downloading | your IP address, as with any torrent |

An IGDB key is stored encrypted for your Windows account.

**Friends are optional.** Without an account, nothing goes to my server.
With one:

- There is no email. Your password is scrambled on your PC, and the server never
  gets the password itself. The recovery code is the only way back in, so keep it.
- Friends see when you are online and which store game you play. Hours and games
  you both have are off until you turn them on. **Settings > Friends** has all
  the switches.
- Games from outside Steam and Epic are named only if you turn that on, and only
  the ones that are on Steam too.
- **Delete account** erases your name, picture, friends and activity from the
  server.

## Known limits

- Windows warns about the setup file, because I don't have a paid certificate.
- Achievements of games that aren't Steam's depend on what the game writes.
- Story times from IGDB need your own key. I've only tested them against a
  stand-in for IGDB.
- I haven't tested these with real files yet: a large torrent, archives in several parts,
  and `.exe` installers from a source.
- I only test on Windows. Parts of the code for Linux and macOS are still
  there, unused.
- The app is in English only.
