# Progress

What is done, what is being worked on and what is left, so work can resume here.

## Goal

A finished, local-first game manager: own library, optional sources, no
mandatory account or server, no injection into games, nothing bundled as a
source, and no downloaded installer run without a yes.

## Decisions

- Name Chez Haruo; English only; Library, Discover, Downloads, Settings.
- The logo is the 8-bit name with the rising sun (`tools/brand-icons.py`).
- The Library has two pages: Home, large and calm, and All games.
- One accent-coloured button per page: Play.
- Hydra's servers stay off (`ONLINE_SERVICES = false`); no updater yet.
- `origin` is the upstream project: nothing is pushed there.

## Plan

1. [x] Library in two pages, new logo
2. [x] Audits: product, code, security, release
3. [x] Security and reliability fixes
4. [x] The other screens: Storage, Discover, Downloads, the game page,
   Settings; Home and Library in the top bar
5. [x] The arcade look the user chose, in every screen: `components/key.rs`
   (buttons), `pixel_icons.rs`, `theme::PIXEL` (names, headings and buttons at
   22, 33, 44 or 55px only, never bold: a bold 2 reads as an 8), stepped
   corners in `third_party/gpui-ce-render`
6. [x] How long to beat without Hydra's server; system requirements at the
   side; settings and controls tested; review findings fixed
7. [ ] A real source: download, install, start
8. [ ] A last independent review, then publishing
9. [ ] Windows installer, only if wanted

## Bugs

| Found | Severity | Cause | Fix | Checked |
|---|---|---|---|---|
| Moving a game to another drive always failed | High | The target folder was no longer made (d1c43f5) | Copied as `<name>.chezharuo-moving`, then renamed | Tests |
| An archive called `...zip` unpacked above the download folder | High | The output folder was the archive's name without a check | `filename::extracted_name` | Tests |
| A download reused, and could delete, a file of the user's with its name | High | Any file with the name counted as its own partial file | `filename::unused` for new downloads and for unpacking | Tests |
| A closed app left a half-moved folder that blocked the next move | Medium | Copied straight to the final name | Same as the first row | Tests |
| Downloads stopped by the network stayed paused | Medium | Nothing resumed them | `NetworkState::stopped` | Tests of the rules, not with a real drop |
| Without a network the whole queue failed, one by one | Medium | Each start was tried | The queue waits | Code only |
| Unpacking cut short by a quit never went on | Medium | The flag was only cleared | Goes on at the next start | Code only |
| Installed games were not linked to their program | Medium | Asked Hydra's server for the program's name | Found by the game's name on this PC | Tests |
| Hours asleep counted as play time | Medium | The whole gap between two ticks counted | Gaps over a minute don't | Test |
| A game that didn't start said nothing | Medium | The error was only logged | A message | Code only |
| A failed download didn't say why | Medium | The reason was only counted | A message with the reason | Code only |
| Multi-part downloads of a source were left out | Medium | Waited for a flag from Hydra's server | On | Code only |
| A crafted source could crash the app | Medium | serde_json 1.0.154 (RUSTSEC-2026-0650) | 1.0.157 | Version |
| GoFile's script ran in an engine with memory bugs | Medium | rquickjs 0.14 (RUSTSEC-2026-0709) | 0.15 | Version |
| The scan added Steam's folder as a game, and moved games twice | Low | No check of known games | `holds_games`, `lost` | Tests |
| An environment variable could switch the updater on | Low | Read whatever the build says | Off while `ONLINE_SERVICES` is false | Code only |
| Links to other hosts counted as a known site's | Low | Compared by prefix | `on_host` | Code only |
| How long to beat was always empty | High | It asked Hydra's server, which is off | SteamSpy, or IGDB with the user's key | 13 games on SteamSpy; IGDB only against a local stand-in |
| Two moves at once could remove a game whose copy was incomplete | High | Moves overlapped, and the copy wasn't checked | One at a time; files and bytes compared before the original goes | Test |
| A torrent's removal could delete a folder of the user's | High | Torrents wrote straight into the downloads folder | A folder of its own for each | Test |
| Enter in the search started the wrong game | High | Any name with the letters counted | Only a whole name, or one picked with the arrows | Test, on screen |
| Windows couldn't be used with the keyboard | High | The window took the focus back at every frame | `focus::trap` | On screen |
| Tab reached buttons outside the view | High | Nothing scrolled to them | `RevealFocused` | Test, on screen |
| A deleted game still said it was ready | Medium | Only the saved path was read | `services/missing_programs.rs` | On screen |
| A failed removal of a source said it worked | Low | The result was only logged | An error message | Code only |

## Known limits

- A `chezharuo://run` link from a web page starts a game already in the
  library, after the browser's own question.
- A source can be added by `http://`; its list isn't protected on the way.
- Unpacked files don't carry Windows' internet mark: it would stop some games.
- IGDB's times were never read with a real key.
- With a debrid service (off in this version), a batch of files still goes
  straight into the downloads folder.
- Not tested: dragging games into an order, the notification area menu, start
  with Windows, and anything on Linux.
