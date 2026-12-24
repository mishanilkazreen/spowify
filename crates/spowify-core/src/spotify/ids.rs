//! Checks ids and URIs before they are used in a request.

use crate::error::Result;

use super::invalid;

pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(super) fn id(id: &str) -> Result<&str> {
    if is_id(id) {
        Ok(id)
    } else {
        Err(invalid("That isn't a valid Spotify ID."))
    }
}

/// Checks that `uri` is `spotify:<kind>:<id>` with one of `kinds`, and returns the kind.
pub(super) fn uri<'a>(uri: &'a str, kinds: &[&str]) -> Result<&'a str> {
    match uri.split(':').collect::<Vec<_>>()[..] {
        ["spotify", kind, value] if kinds.contains(&kind) && id(value).is_ok() => Ok(kind),
        _ => Err(invalid("Spotify can't do that with this item.")),
    }
}

pub(super) fn uris(uris: &[String], kinds: &[&str]) -> Result<()> {
    uris.iter().try_for_each(|item| uri(item, kinds).map(drop))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_anything_that_could_change_a_url() {
        for bad in ["", "a/b", "a?b", "..", "a b", "a%2F"] {
            assert!(id(bad).is_err(), "{bad:?}");
        }
        assert!(id("4aB9").is_ok());
        assert_eq!(uri("spotify:track:4aB9", &["track"]).unwrap(), "track");
        assert!(uri("spotify:local:a:b:c:1", &["track"]).is_err());
        assert!(uri("spotify:album:4aB9", &["track"]).is_err());
    }
}
