# Contributing

This is a personal project. Bug reports and ideas are welcome as issues: say
what you did, what you expected and what happened, with the version or
commit you built.

Before sending a change:

- run `cargo fmt`, `cargo clippy --workspace --all-targets` and
  `cargo test --workspace`;
- keep to the rules in [docs/development.md](docs/development.md): nothing is
  injected into games, no source comes with the app, and no downloaded
  installer runs without a yes.

Security problems: see [SECURITY.md](SECURITY.md). Problems of Hydra itself
belong to [its own project](https://github.com/hydralauncher/hydra).
