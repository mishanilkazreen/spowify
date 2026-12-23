# Contributing

Follow the setup in [README.md](README.md) first.

## Layout

- `crates/undertone-core/`: playback, sign-in, Spotify requests and settings, with no interface code
- `crates/undertone/`: the native app, drawn with [Slint](https://slint.dev)
- `src-tauri/` and `src/`: the web version, kept until the native app does everything it does

Tokens and playback logic stay in Rust. In the native app, `ui/theme.slint` holds the colours and sizes, and `ui/shell.slint` places the regions of the window.

## Native app

```
cargo run -p undertone-native
cargo run -p undertone-native -- --mock
```

`--mock` uses invented songs and no account, so use it for interface work and screenshots. It also takes `setup`, `error`, `--about`, `--queue`, `--light` and `--dark`. Release builds need `--features mock` for it. `--features femtovg` adds a GPU renderer, chosen at run time with `SLINT_BACKEND=winit-femtovg`.

To save pictures of the interface without opening a window, set `UNDERTONE_SNAPSHOTS` to a folder and run `cargo test -p undertone-native -- --ignored`.

On Linux, install `libfontconfig-dev libxkbcommon-dev libxcb-shape0-dev libxcb-xfixes0-dev`.

## Checks

```
npm run lint
npm run build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Tests must run without a Spotify login or a network connection.

## Branches and commits

Work on a branch such as `feat/queue` or `fix/seek`. Start each commit and pull request title with a type: `feat:`, `fix:`, `docs:`, `refactor:`, `perf:`, `test:`, `ci:` or `chore:`.

CI checks pull requests on Windows, macOS and Linux.

## Ground rules

- Never commit `.env`, keys, tokens or Soloist's data folder.
- Don't bundle or upload the Soloist program. Users download it from Spotify.
- Don't add ways around Spotify's DRM or account limits.
- Don't use Spotify's name, logo or artwork as the app's own branding.
