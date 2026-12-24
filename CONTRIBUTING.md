# Contributing

Follow [README.md](README.md) to run Spowify from source first.

## Layout

- `crates/spowify-core/`: playback, sign-in, Spotify requests, lyrics and settings, with no interface code
- `crates/spowify/`: the app itself, in the package `spowify-native`
  - `ui/`: the interface in Slint. `theme.slint` holds the colours and sizes, and `shell.slint` places the regions of the window.
  - `src/`: the code that connects the interface to `spowify-core`
- `assets/icon.svg`: the logo

Tokens and playback logic stay in `spowify-core`.

## Working on the interface

```
cargo run -p spowify-native -- --mock
```

`--mock` uses invented songs and no account. These can follow it:

- `setup`, `error` or `no-pictures` for other situations
- `--about` or `--queue` to start on that page or panel
- `--light` or `--dark` to choose the colours

Release builds need `--features mock` for it. `--features femtovg` adds a GPU renderer, which you choose at run time with `SLINT_BACKEND=winit-femtovg`.

To save pictures of the interface without opening a window, set `SPOWIFY_SNAPSHOTS` to a folder and run:

```
cargo test -p spowify-native save_snapshots -- --ignored
```

Set `SPOWIFY_SNAPSHOT_FILTER=album,small` to draw only the pictures whose names contain one of those words.

## Checks

```
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Tests must run without a Spotify login or a network connection.

CI runs these on Linux and Windows for pull requests that change code. macOS minutes are expensive, so macOS is checked after merging. To check it earlier, start the CI workflow by hand on your branch.

## Branches and commits

- Work on a branch such as `feat/queue` or `fix/seek`.
- Start each commit and pull request title with a type: `feat:`, `fix:`, `docs:`, `refactor:`, `perf:`, `test:`, `ci:` or `chore:`. Follow it with a short instruction, such as `feat: add queue reordering`.
- Keep the history linear. Rebase your branch on `main`, and merge pull requests with "Rebase and merge".

## Installers

[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) builds the installers for the system it runs on, using the settings in `crates/spowify/Cargo.toml`:

```
cargo install cargo-packager --version 0.11.8 --locked
cargo packager --release -p spowify-native
```

They are saved in `target/release`: a setup program on Windows, and a `.dmg` on macOS. On Linux, add `--formats deb,appimage` to the second command.

## Releases

1. Change `version` in the root `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and merge both to `main`.
2. Tag that commit with the same version and push the tag: `git tag v0.2.0`, then `git push origin v0.2.0`.
3. The release workflow builds the installers and creates a draft release.
4. Try the installers, edit the notes and publish the draft.

To build the installers without a release, start the release workflow by hand.

## Ground rules

- Never commit `.env`, keys, tokens or Soloist's data folder.
- Don't bundle or upload the Soloist program. Users download it from Spotify.
- Don't add ways around Spotify's DRM or account limits.
- Don't use Spotify's name, logo or artwork as the app's own branding.
