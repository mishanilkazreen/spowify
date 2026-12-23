# Contributing

Follow the setup in [README.md](README.md) first.

## Layout

- `src/`: React and TypeScript interface
- `src-tauri/`: Rust app, including playback, sign-in and Spotify requests

Tokens and playback logic stay in Rust. The interface calls commands and listens for events.

## Checks

```
npm run lint
npm run build
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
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
