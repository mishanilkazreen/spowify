# Architecture

Spowify is a Cargo workspace with three crates.

| Crate | Holds |
|---|---|
| `spowify` | The app: the Slint interface in `ui/` and the Rust that connects it to the other crates |
| `spowify-core` | Playback, sign-in, Web API requests, settings, lyrics and release checks |
| `spowify-extras` | Data the Web API doesn't give, read through librespot |

## The parts

```
 Slint interface  <->  ui/*  <->  controller and backend  <->  spowify-core  <->  Spotify Web API
                                                         |                    <->  Soloist (child process)
                                                         +->  spowify-extras  <->  Spotify (unofficial)
```

- The interface only shows state and reports what the user did.
- `ui/` turns interface callbacks into requests and puts the results on screen.
- `controller` handles requests. `backend` runs commands against the other crates on a Tokio runtime, so the interface never waits on the network.

## Playback

Spowify starts [Soloist](https://developer.spotify.com/documentation/soloist) as a child process and talks to its local WebSocket API. That API has no login, so it is bound to `127.0.0.1` with port `0`, and the chosen port is read from `ws.port`.

A command result only means the command was sent. State events say what is playing. They reach the interface through watch channels. Soloist sits behind the `Player` trait, so another player can replace it.

## Spotify data

Search, library and playlists use the Web API with the user's own Client ID, through a PKCE sign-in that redirects to `127.0.0.1:8989`. This login is separate from Soloist. `Retry-After` is respected.

`spowify-extras` runs only if the user turned on the extra features. It reads data. It never reads audio or DRM keys, and it doesn't start for free accounts. The app keeps working if it fails.

## Storage

Tokens are in the system credential store. Settings are a JSON file with no secrets in it. Cover pictures stay in memory. Spotify content is never written to disk.

## Testing

Tests need no account or network. Fakes stand in for Soloist, the Web API and GitHub. The interface is tested in a window that is never shown. `--mock` runs the app with invented data.
