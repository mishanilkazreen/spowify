<div align="center">

<img src="assets/icon.svg" alt="" width="96" height="96">

# Spowify

A light desktop player for Spotify, written in Rust.

[![CI](https://github.com/mishanilkazreen/spowify/actions/workflows/ci.yml/badge.svg)](https://github.com/mishanilkazreen/spowify/actions/workflows/ci.yml)
[![MIT License](https://img.shields.io/badge/license-MIT-28C760)](LICENSE)

[Website](https://mishanilkazreen.github.io/spowify/) · [Download](https://github.com/mishanilkazreen/spowify/releases/latest) · [User guide](docs/guide.md)

</div>

Spowify is an unofficial application, and is not endorsed or created by Spotify.

## Features

- Play, pause, seek, shuffle, repeat and see what comes next
- Browse your library, and create and edit playlists
- Search, album pages and artist pages
- Gather songs in the Burrow, then play them or save them as a playlist
- Move playback from your other devices to this one
- Light, dark or your own colour theme
- Optional, unofficial extras such as play counts and monthly listeners

## Setup

You need:

- Spotify Premium
- Your own [Spotify developer app](https://developer.spotify.com/dashboard) and its Client ID, with `http://127.0.0.1:8989/login` as a redirect URI
- Your own [Soloist](https://developer.spotify.com/documentation/soloist) API key

Download Spowify on the [website](https://mishanilkazreen.github.io/spowify/) or on the [releases page](https://github.com/mishanilkazreen/spowify/releases), and read the [user guide](docs/guide.md) for next steps.

## Build from source

Install [Rust](https://rustup.rs). On Debian or Ubuntu, also run:

```
sudo apt install build-essential libfontconfig-dev libxkbcommon-dev
```

Then:

```
cargo run -p spowify
```

The first build takes several minutes.

To save typing your keys into development builds, copy `.env.example` to `.env` and fill it in. `SOLOIST_PATH` is optional and points to a copy of Soloist that you manage yourself. Never commit `.env`.

## Documentation

- [User guide](docs/guide.md)
- [Custom themes](docs/themes.md)
- [Architecture](docs/architecture.md)
- [Crate API](docs/api.md)
- [Website](https://mishanilkazreen.github.io/spowify/)

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md). If you use a coding agent, read [AGENTS.md](AGENTS.md) too.

<a href="https://github.com/mishanilkazreen" title="mishanilkazreen"><img src="https://images.weserv.nl/?url=github.com/mishanilkazreen.png&w=96&h=96&fit=cover&mask=circle" width="48" height="48" alt="mishanilkazreen"></a>

See everyone on the [contributors page](https://github.com/mishanilkazreen/spowify/graphs/contributors).

## License

Spowify's code is under the [MIT License](LICENSE). The licenses of the Rust libraries are in [THIRD-PARTY-NOTICES.txt](crates/spowify/assets/THIRD-PARTY-NOTICES.txt) and in the app under Settings, About. Icons are by [Lucide](https://lucide.dev) (ISC License), and the Figtree typeface is by Erik Kennedy (SIL Open Font License 1.1).
