# Spowify

A lightweight desktop music client for Spotify Premium, written in Rust. The interface is drawn with [Slint](https://slint.dev), and playback goes through [Soloist](https://developer.spotify.com/documentation/soloist), Spotify's own headless player.

Spowify is an unofficial, independent project. It is not made by, endorsed by or affiliated with Spotify.

## What works

- Playing, pausing, skipping, seeking, shuffle, repeat and volume, and seeing what comes up next
- Your playlists, saved songs and albums, and creating and editing playlists
- Search, album pages and artist pages
- A tray for collecting songs before playing them or saving them as a playlist
- Seeing what is playing on your other devices, and moving it to this one
- Lyrics (see [below](#lyrics))

Spowify is developed and used on Windows. Linux builds are provided but nobody has tried them on a desktop yet. A Mac version will follow.

## What you need

- Spotify Premium
- Your own Client ID from the [Spotify developer dashboard](https://developer.spotify.com/dashboard). Add `http://127.0.0.1:8989/login` to that app as a redirect URI.
- Your own [Soloist](https://developer.spotify.com/documentation/soloist) API key

## First start

Install a release, or [run Spowify from source](#run-from-source). The first time you open it, a setup takes you through five steps:

1. Create an app on Spotify's developer site and paste its Client ID.
2. Sign in with Spotify in your browser. A free account can't go further.
3. Choose whether to turn on the extra features: Spotify's own lyrics, play counts and monthly listeners, profile pictures, playlists made for you and friend activity. They are unofficial, Spotify hasn't approved them, and they could put your account at risk. Turning them on opens your browser once more. They are ticked by default.
4. Download Soloist, which Spowify fetches from Spotify and keeps up to date, and paste your Soloist API key. The key goes straight to Soloist, and Spowify keeps no copy.
5. Open Spotify on your phone or computer and pick Spowify from the device list. You only do this once.

You can leave the last three for later. To change the account or player afterwards, open "Account and player" from the profile menu at the top right. To choose about the extra features again, sign out and back in.

The installers aren't signed. Windows may show "Windows protected your PC": choose "More info", then "Run anyway".

On Windows, Spowify installs for your user only and needs no admin rights. Uninstalling it keeps your settings, pairing and sign-in. To remove those too, sign out first, then delete the `app.spowify.desktop` folders in `%APPDATA%` and `%LOCALAPPDATA%`.

## Lyrics

Lyrics are on by default, and you can turn them off under "Account and player". If you turned on the extra features during setup, Spotify's own lyrics are shown first. Otherwise, or if Spotify has none, they come from [LRCLIB](https://lrclib.net), a separate service that receives the title, artist, album and length of each song. Spotify's rules don't allow apps to show lyrics from other services, so leaving them on could put your developer access at risk.

## Updates

Spowify asks GitHub once a day whether there is a newer version, which you can turn off under Settings, System. On Windows it downloads the installer, checks it against the release's `SHA256SUMS` file and runs it. On macOS and Linux it opens the release page.

## Run from source

Install [Rust](https://rustup.rs). On Debian or Ubuntu, also run `sudo apt install build-essential libfontconfig-dev libxkbcommon-dev`. Then:

```
cargo run -p spowify
```

The first build takes several minutes.

Development builds can read your keys from a file, which saves typing them in. Copy `.env.example` to `.env` and fill in what you need:

```
SPOTIFY_CLIENT_ID=your-client-id
SOLOIST_API_KEY=your-soloist-key
SOLOIST_PATH=
```

`SOLOIST_PATH` is optional and points to a copy of Soloist that you manage yourself. Git ignores `.env`: never commit it.

## Docs

[User guide](docs/guide.md), [custom themes](docs/themes.md), [architecture](docs/architecture.md) and [crate API](docs/api.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). If you use a coding agent, read [AGENTS.md](AGENTS.md) too.

## Third-party notices

The licences of the Rust libraries are in [THIRD-PARTY-NOTICES.txt](crates/spowify/assets/THIRD-PARTY-NOTICES.txt), and in the app under Settings, About.

## License

Spowify's code is under the [MIT License](LICENSE).

## Credits

Icons by [Lucide](https://lucide.dev) (ISC License). Figtree typeface by Erik Kennedy (SIL Open Font License 1.1).
