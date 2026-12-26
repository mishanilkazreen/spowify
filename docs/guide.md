# User guide

Spowify is a desktop music client for Spotify Premium. It is unofficial: Spotify didn't make it and doesn't endorse it.

## What you need

- Spotify Premium. A free account can't use it.
- Your own Spotify developer app, for its Client ID.
- Your own [Soloist](https://developer.spotify.com/documentation/soloist) API key.
- Windows. Linux builds are provided but are less tested. A Mac version will follow.

## Install

Download the newest version from the [releases page](https://github.com/mishanilkazreen/spowify/releases).

- **Windows:** run the setup program. It installs for your user only and needs no admin rights. The installer isn't signed, so Windows may show "Windows protected your PC". Choose "More info", then "Run anyway".
- **Debian or Ubuntu:** install the `.deb` file with `sudo apt install ./FILE.deb`.
- **Other Linux:** make the `.AppImage` file executable and run it.

Each release has a `SHA256SUMS` file to check your download against.

## First-run setup

1. **Developer app.** Create an app on the [Spotify developer dashboard](https://developer.spotify.com/dashboard). Add `http://127.0.0.1:8989/login` as a redirect URI, then paste the app's Client ID into Spowify.
2. **Sign in.** Your browser opens. Sign in with the account that owns the developer app, or add the account to the app under User Management.
3. **Extra features.** Choose whether to turn them on. They add Spotify's own lyrics, play counts, monthly listeners, profile pictures and more. They are unofficial and could put your account at risk. The box is ticked by default. To choose again, sign out and back in.
4. **Player.** Spowify downloads Soloist, Spotify's headless player, from Spotify. Paste your Soloist API key. The key goes straight to Soloist and Spowify keeps no copy.
5. **Pairing.** Open Spotify on your phone or computer, on the same network, tap the devices icon and pick Spowify. You do this once.

## Features

- Play, pause, skip, seek, shuffle, repeat and volume, and see what comes up next.
- Your playlists, saved songs and albums. Create and edit playlists.
- Search, album pages and artist pages.
- **The Burrow:** a tray at the bottom of the library. Drag songs into it, then play them or save them as a playlist. It empties when you close Spowify.
- See what plays on your other devices and move it here.
- Lyrics.

### Keys

| Key | Does |
|---|---|
| Alt + Left, Alt + Right | Back and forward |
| Space | Play or pause, on the lyrics screen |
| Esc | Closes lyrics, suggestions and the licences |

### Lyrics

Lyrics are on by default. With the extra features on, Spotify's lyrics are tried first. Otherwise they come from [LRCLIB](https://lrclib.net), which receives each song's title, artist, album and length. Spotify's rules don't allow lyrics from other services, so leaving them on could put your developer access at risk.

## Settings

- **Account:** your Client ID and sign out.
- **Display:** light, dark, system or your own [theme](themes.md), zoom, compact rows and contrast mode.
- **Player:** Soloist, your API key, the name shown in Spotify, sound output (Windows) and volume levelling.
- **Library:** lyrics and playlist order.
- **System:** updates and, where supported, opening Spowify when you sign in.
- **Storage:** the size of Soloist's cache.
- **About:** version, credits and open-source licences.

## Updates

Spowify asks GitHub once a day whether there is a newer version. You can turn this off under Settings, System. On Windows it downloads the installer, checks it against `SHA256SUMS` and runs it. Elsewhere it opens the release page.

Soloist builds stop working 90 days after they are made. Spowify fetches newer ones from Spotify.

## Troubleshooting

**Spowify doesn't appear in Spotify's device list.** Use the same Wi-Fi on both, turn off any VPN and allow Soloist through your firewall. Then choose "Restart Soloist". If it still doesn't show, save your key again.

**Sign-in fails.** Check that the redirect URI is exactly `http://127.0.0.1:8989/login` and that nothing else uses port 8989.

**"Spotify refused this account".** The developer app must belong to an account with Premium, and any other account has to be added under User Management.

**Some things stop loading for a while.** Spotify limits how often an app may ask. Spowify waits as long as Spotify says.

**Media keys or headphone buttons do nothing.** They work on Windows only. Start a song in Spowify first, so Windows knows which player to send them to.

**Spotify's own playlists are missing.** Spotify doesn't let new developer apps read them without the extra features.

**The sound quality can't be changed.** Soloist has no setting for it.

## Privacy

Spowify has no server of its own and collects nothing.

| What | Where |
|---|---|
| Sign-in tokens | Your system's credential store, under `spowify` |
| Client ID and settings, including themes | `settings.json` in the `app.spowify.desktop` folder of your config directory |
| Soloist, its key, pairing and cache | The `app.spowify.desktop` folder of your local data directory |
| Cover pictures | Memory only, at most 24 MB |

On Windows these directories are `%APPDATA%` and `%LOCALAPPDATA%`. On Linux they are `~/.config` and `~/.local/share`.

Spowify talks to Spotify, to GitHub for updates and, for lyrics, to LRCLIB.

## Uninstall

Uninstalling keeps your settings, pairing and sign-in. To remove them too, sign out first, then delete the `app.spowify.desktop` folders.
