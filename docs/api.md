# Crate API

The full reference is generated from the source: [spowify-core](api/spowify_core/index.html) and [spowify-extras](api/spowify_extras/index.html). To build it yourself, run `cargo doc --no-deps --open`.

These crates are parts of the app. They aren't published to crates.io, and their APIs can change between versions.

## spowify-core

| Item | What it is |
|---|---|
| `App` | Starts everything and holds the Spotify client, the player, lyrics and settings |
| `spotify::SpotifyClient` | Signs in and makes Web API requests |
| `player::Player` | The trait every player implements |
| `player::Soloist` | The player that runs Soloist |
| `model` | `PlayerState`, `Queue`, `Track`, `SoloistStatus` and other shared types |
| `Preferences`, `Themes` | What the user chose |
| `lyrics` | Lyrics from LRCLIB |
| `releases` | Finds and downloads new versions of Spowify |
| `paths::Paths` | The folders the app uses |
| `error::AppError` | An error with a kind and a message that is safe to show |

### Player commands

`resume`, `pause`, `play_uri`, `skip_next`, `skip_previous`, `seek`, `set_volume` (0 to 100), `set_shuffle`, `set_repeat`, `add_to_queue`, `queue` and `activate`. They return before they take effect.

### Player events

`Player` gives three watch channels.

| Method | Value |
|---|---|
| `state()` | `PlayerState`: status, track, position, volume, shuffle, repeat and quality |
| `queue_updates()` | `Queue`: what comes next |
| `status()` | `SoloistStatus`: `NotInstalled`, `Installing`, `NeedsKey`, `Starting`, `NeedsPairing`, `Ready`, `Expired` or `Failed` |

## spowify-extras

| Item | What it is |
|---|---|
| `Extras` | The extra features, and whether they are working |
| `Librespot` | The connection the data is read through |
| `Artist`, `Home`, `Friend`, `SpotifyLyrics` | What they return |
