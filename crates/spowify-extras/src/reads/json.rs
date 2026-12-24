//! Reads fields from answers that Spotify can change at any time.

use serde_json::Value;
use spowify_core::model::{ImageSize, NamedRef};
use spowify_core::spotify::{Card, CardKind};

use crate::error::{Error, Result};

/// The preferred picture width in pixels.
const WIDTH: u32 = 300;

/// Checks that an ID is safe to put in a request.
pub fn id(id: &str) -> Result<&str> {
    let valid = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    valid.then_some(id).ok_or(Error::InvalidId)
}

pub fn parse(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| Error::BadAnswer)
}

/// Takes the part of a query's answer at `pointer`.
pub fn data(bytes: &[u8], pointer: &str) -> Result<Value> {
    let mut answer = parse(bytes)?;
    match answer.pointer_mut(pointer).map(Value::take) {
        Some(found) if !found.is_null() => Ok(found),
        _ => Err(Error::BadAnswer),
    }
}

/// Returns the text at `pointer`, unless it is empty.
pub fn text(value: &Value, pointer: &str) -> Option<String> {
    let found = value.pointer(pointer)?.as_str()?;
    (!found.is_empty()).then(|| found.to_owned())
}

/// Returns the number at `pointer`. Spotify sends some as strings.
pub fn number(value: &Value, pointer: &str) -> Option<u64> {
    let found = value.pointer(pointer)?;
    found.as_u64().or_else(|| found.as_str()?.parse().ok())
}

pub fn list<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    let found = value.pointer(pointer).and_then(Value::as_array);
    found.map_or(&[], Vec::as_slice)
}

/// Reads the sizes of a picture from a list of sources.
pub fn pictures(value: &Value, pointer: &str) -> Vec<ImageSize> {
    let sources = list(value, pointer).iter();
    sources
        .filter_map(|source| {
            let url = text(source, "/url").filter(|url| url.starts_with("https://"))?;
            let side = number(source, "/width").and_then(|width| width.try_into().ok());
            Some(ImageSize {
                url,
                side: side.unwrap_or(0),
            })
        })
        .collect()
}

/// Picks the smallest picture that is wide enough, or else the widest.
pub fn best(sizes: &[ImageSize]) -> Option<String> {
    let enough = sizes.iter().filter(|size| size.side >= WIDTH);
    enough
        .min_by_key(|size| size.side)
        .or_else(|| sizes.iter().max_by_key(|size| size.side))
        .map(|size| size.url.clone())
}

/// Builds the name of something from its URI.
pub fn named(uri: Option<String>, name: String) -> NamedRef {
    let id = uri.as_deref().and_then(|uri| uri.rsplit(':').next());
    NamedRef {
        id: id.map(str::to_owned),
        uri,
        name,
    }
}

/// Builds a card without the details that only the Web API knows.
pub fn card(kind: CardKind, uri: String, name: String, image_sizes: Vec<ImageSize>) -> Card {
    Card {
        kind,
        id: uri.rsplit(':').next().unwrap_or_default().to_owned(),
        uri,
        name,
        subtitle: String::new(),
        image_url: best(&image_sizes),
        image_sizes,
        editable: false,
        owned: false,
        song_count: None,
        album_kind: None,
        release_year: None,
        artists: Vec::new(),
        playlist: None,
    }
}
