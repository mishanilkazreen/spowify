//! Works with Spotify URIs and web links.

use crate::backend::HelpPage;

/// Our own URI for Liked songs, because the Web API has none.
pub const LIKED: &str = "spotify:collection";

/// The start of our own URIs for Liked songs by one artist.
const LIKED_BY: &str = "liked-by:";

pub fn liked_by(artist_id: &str) -> String {
    format!("{LIKED_BY}{artist_id}")
}

/// Checks for a list that Spotify can't play as a whole.
pub fn is_own_list(uri: &str) -> bool {
    uri == LIKED || uri.starts_with(LIKED_BY)
}

pub fn user(id: &str) -> String {
    format!("spotify:user:{id}")
}

/// Returns the Spotify web page for a URI, or `None` if it has none.
pub fn web_address(uri: &str) -> Option<String> {
    if uri == LIKED {
        return Some("https://open.spotify.com/collection/tracks".into());
    }
    let mut parts = uri.strip_prefix("spotify:")?.split(':');
    let (kind, id) = (parts.next()?, parts.next()?);
    let known = ["track", "episode", "album", "artist", "playlist", "user"];
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let whole = parts.next().is_none() && !id.is_empty() && id.chars().all(safe);
    (whole && known.contains(&kind)).then(|| format!("https://open.spotify.com/{kind}/{id}"))
}

pub fn help_address(page: HelpPage) -> &'static str {
    match page {
        HelpPage::Author => "https://github.com/mishanilkazreen",
        HelpPage::Contributors => "https://github.com/mishanilkazreen/spowify/graphs/contributors",
        HelpPage::Dashboard => "https://developer.spotify.com/dashboard",
        HelpPage::SoloistKey => "https://developer.spotify.com/dashboard/soloist",
        HelpPage::Premium => "https://www.spotify.com/premium/",
        HelpPage::MissingDevice => "https://support.spotify.com/article/spotify-connect/",
        HelpPage::SupportedDevices => {
            "https://support.spotify.com/article/supported-devices-for-spotify/"
        }
    }
}

/// Checks for Liked songs, which the player calls `spotify:user:<id>:collection`.
pub fn is_liked_songs(context_uri: &str) -> bool {
    context_uri == LIKED || context_uri.ends_with(":collection")
}

pub fn is_song(uri: &str) -> bool {
    uri.starts_with("spotify:track:") || uri.starts_with("spotify:episode:")
}

/// Checks whether something can be saved or followed.
pub fn can_be_saved(uri: &str) -> bool {
    is_song(uri) || uri.starts_with("spotify:album:") || uri.starts_with("spotify:artist:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_to_known_pages() {
        assert_eq!(
            web_address("spotify:track:4aB9").as_deref(),
            Some("https://open.spotify.com/track/4aB9")
        );
        assert!(web_address(LIKED).is_some());
        for bad in [
            "spotify:local:a:b:c:1",
            "spotify:track:",
            "spotify:track:../x",
            "spotify:track:a?b",
            "https://example.com",
        ] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn knows_liked_songs_by_the_players_name_for_them() {
        assert!(is_liked_songs("spotify:user:ada:collection"));
        assert!(!is_liked_songs("spotify:playlist:p1"));
    }
}
