# Security

Report a vulnerability privately, with the **Report a vulnerability** button in
this repository's Security tab, not in a public issue. Say what is affected,
how to reproduce it and what an attacker gains.

Only the newest version gets fixes. This is a personal project, so there is no
promised response time, and no claim that the app is free of problems.

## What counts

- A source, an archive, a web page or a link that makes the app write outside
  a download's folder, run a program without a yes, or read private files.
- An update that is accepted without this project's signature.
- Anything that sends the library, keys or files somewhere it shouldn't.

## What doesn't

- The games, sources and file hosts you use with the app. A bad program from a
  bad source can do harm once you run it; the app asks first, but it isn't a
  sandbox.
- Hydra's own services, which this version doesn't use.

## Is this file real?

Get the app only from this repository's Releases page. An update from inside
the app is checked against the key in `crates/hydra-brand/src/lib.rs`. The setup
file has no paid certificate, so Windows calls its publisher unknown.
