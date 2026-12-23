# Undertone

A lightweight desktop music client built with Rust and Tauri 2. It plays through [Soloist](https://developer.spotify.com/documentation/soloist), Spotify's headless player, and reads your library through the Spotify Web API.

Undertone is an independent project. It is not made or endorsed by Spotify. You need Spotify Premium, your own Client ID and your own Soloist API key.

## Run it locally

1. Install [Rust](https://rustup.rs), Node 24 and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system.
2. Copy `.env.example` to `.env` and fill it in.
3. Run:

```
npm install
npm run app
```

The first launch compiles everything and takes longer. After that, interface changes appear straight away and Rust changes restart the app.

To build an installer, run `npm run tauri build`.

A native interface that uses much less memory is being built alongside. Run it with `cargo run -p undertone-native`.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the project layout, checks and pull requests.
