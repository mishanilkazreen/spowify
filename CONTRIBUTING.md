# Contributing

Follow [README.md](README.md) to run Spowify from source first.

## Layout

- `crates/spowify-core/`: playback, sign-in, Spotify requests, lyrics and settings, with no interface code
- `crates/spowify/`: the app itself, in the package `spowify`
  - `ui/`: the interface in Slint. `theme.slint` holds the colours and sizes, and `shell.slint` places the regions of the window.
  - `src/`: the code that connects the interface to `spowify-core`
- `assets/icon.svg`: the logo

Tokens and playback logic stay in `spowify-core`.

## Working on the interface

```
cargo run -p spowify -- --mock
```

`--mock` uses invented songs and no account. These can follow it:

- `setup`, `error` or `no-pictures` for other situations
- `--about` or `--queue` to start on that page or panel
- `--light` or `--dark` to choose the colours

Release builds need `--features mock` for it. `--features femtovg` adds a GPU renderer, which you choose at run time with `SLINT_BACKEND=winit-femtovg`.

To save pictures of the interface without opening a window, set `SPOWIFY_SNAPSHOTS` to a folder and run:

```
cargo test -p spowify save_snapshots -- --ignored
```

Set `SPOWIFY_SNAPSHOT_FILTER=album,small` to draw only the pictures whose names contain one of those words.

## Checks

```
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Tests must run without a Spotify login or a network connection.

CI runs these on Linux for pull requests that change code. To check Windows and macOS too, start the CI workflow by hand on your branch.

Pull requests are also checked for spelling ([typos](https://github.com/crate-ci/typos)), workflow mistakes ([actionlint](https://github.com/rhysd/actionlint)) and, when dependencies change, licences and security advisories ([cargo-deny](https://github.com/EmbarkStudios/cargo-deny)). Run `typos` or `cargo deny check` to try them yourself. A new licence has to be added to both `deny.toml` and `about.toml`.

## Branches and commits

- Work on a branch such as `feat/queue` or `fix/seek`.
- Start each commit and pull request title with a type: `feat:`, `fix:`, `docs:`, `refactor:`, `perf:`, `test:`, `ci:` or `chore:`. Follow it with a short instruction, such as `feat: add queue reordering`.
- Keep the history linear. Rebase your branch on `main`, and merge pull requests with "Rebase and merge".

## Docker

`.devcontainer/` holds a container for building and testing the Linux version. Open the folder in an editor that supports dev containers, or run:

```
docker build -t spowify-dev .devcontainer
docker run --rm -it -v "$PWD:/work" -w /work spowify-dev cargo test
```

The app itself needs a desktop and a sound device, so run it outside the container.

## Licence notices

The app shows the licences of its dependencies from `crates/spowify/assets/THIRD-PARTY-NOTICES.txt`. The release workflow makes the file again before it builds. To update the copy in the repository:

```
cargo install cargo-about --version 0.9.3 --locked --features cli
cargo about generate --locked --fail --workspace -o crates/spowify/assets/THIRD-PARTY-NOTICES.txt about.hbs
```

## Documentation and website

The pages in `docs/` are published with the landing page in `site/`. To build them into `target/site`:

```
cargo doc --no-deps -p spowify-core -p spowify-extras
pip install -r site/requirements.txt
python site/build.py --api target/doc
```

The build fails on broken links.

Screenshots in `site/img` come from the snapshot tests, drawn with `SPOWIFY_SHOWCASE=1` so that songs and artists have real names. Their covers and photos come from `site/art`, listed with their licences in `site/art/CREDITS.md`, never from Spotify. Lyrics stay made up, and so do most counts. `SPOWIFY_SNAPSHOT_SCALE=1.5` draws the pictures at the size the website uses.

## Installers

[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) builds the installers for the system it runs on, using the settings in `crates/spowify/Cargo.toml`:

```
cargo install cargo-packager --version 0.11.8 --locked
cargo packager --release -p spowify
```

They are saved in `target/release`: a setup program on Windows. On Linux, add `--formats deb,appimage` to the second command. Releases don't include macOS yet.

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
