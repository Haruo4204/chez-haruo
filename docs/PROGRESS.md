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

1. [ ] Library in two pages, new logo
2. [ ] Audits: product, code, security, release
3. [ ] Security and reliability fixes
4. [ ] The other screens
5. [ ] Testing, then independent reviews
6. [ ] Windows installer
7. [ ] README, changelog, release files

## Bugs

| Found | Severity | Cause | Fix | Checked |
|---|---|---|---|---|
