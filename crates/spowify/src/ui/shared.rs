//! Holds what every list needs for its rows: covers, the playing song and saved songs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use slint::{Image, ModelRc, SharedString};
use spowify_core::model::{ImageSize, NamedRef, Track};
use spowify_core::spotify::{AlbumKind, Card, CardKind};

use crate::covers::{ByteCache, CoverKey, Job, Loader, Picture, Shape, decode};
use crate::format::songs;
use crate::links;
use crate::playlist_art;
use crate::saved::SavedSongs;
use crate::{CardRow, NameLink, Saved, SongRow, Tint};

const COVER_BYTES: usize = 24 * 1024 * 1024;
const COVER_ENTRIES: usize = 2500;

/// A cover image and its background colour.
#[derive(Clone, Default)]
pub struct Art {
    pub image: Image,
    pub tint: Tint,
    /// True if the picture couldn't be loaded.
    failed: bool,
}

impl Art {
    fn new(picture: Picture) -> Self {
        Self {
            image: Image::from_rgba8(picture.pixels),
            tint: picture.tint.map_or_else(Tint::default, |tint| Tint {
                dark: tint.dark,
                light: tint.light,
                dark_first: tint.dark_pair[0],
                dark_second: tint.dark_pair[1],
                light_first: tint.light_pair[0],
                light_second: tint.light_pair[1],
            }),
            failed: false,
        }
    }

    /// Returns true while no picture has loaded.
    pub fn is_waiting(&self) -> bool {
        !self.failed && self.image.size().width == 0
    }

    fn failed() -> Self {
        Self {
            failed: true,
            ..Self::default()
        }
    }
}

/// The loaded covers, including which ones failed.
struct CoverShelf {
    loaded: RefCell<ByteCache<CoverKey, Art>>,
    loader: Loader,
}

impl CoverShelf {
    /// Returns a cover, or requests it and returns a stand-in.
    fn get(&self, key: CoverKey, offered: &[ImageSize]) -> Art {
        if let Some(art) = self.loaded.borrow_mut().get(&key) {
            return art.clone();
        }
        let loaded = self.loaded.borrow();
        let other_size = loaded
            .find(|other| other.url == key.url && other.shape == key.shape)
            .cloned();
        self.loader.request(Job::new(key, offered));
        other_size.unwrap_or_default()
    }

    /// Returns our own picture for a playlist.
    fn drawn(&self, playlist: &str, side: u32) -> Art {
        let key = CoverKey {
            url: format!("drawn:{playlist}"),
            side,
            shape: Shape::Square,
        };
        if let Some(art) = self.loaded.borrow_mut().get(&key) {
            return art.clone();
        }
        let picture = Picture::from(playlist_art::draw(playlist, side));
        let bytes = picture.pixels.as_bytes().len();
        let art = Art::new(picture);
        self.loaded.borrow_mut().insert(key, art.clone(), bytes);
        art
    }

    /// Returns a picture made from a file in memory.
    fn decoded(&self, key: CoverKey, file: &[u8]) -> Option<Art> {
        if let Some(art) = self.loaded.borrow_mut().get(&key) {
            return Some(art.clone());
        }
        let pixels = decode(file, key.side, key.shape)?;
        let bytes = pixels.as_bytes().len();
        let art = Art::new(pixels.into());
        self.loaded.borrow_mut().insert(key, art.clone(), bytes);
        Some(art)
    }

    fn store(&self, key: CoverKey, picture: Option<Picture>) {
        let bytes = picture.as_ref().map_or(0, |p| p.pixels.as_bytes().len());
        let art = picture.map_or_else(Art::failed, Art::new);
        self.loader.finished(&key);
        self.loaded.borrow_mut().insert(key, art, bytes);
    }
}

/// The cover sizes in the interface, before screen scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub scale: f32,
    pub row: f32,
    pub library: f32,
    pub tile: f32,
    pub bar: f32,
    pub hero: f32,
    /// The best search result.
    pub portrait: f32,
    pub card: f32,
    pub page: f32,
    pub panel: f32,
    /// The artist's picture in the Now playing panel.
    pub about: f32,
    pub profile: f32,
}

pub struct Shared {
    covers: CoverShelf,
    /// The JPEG files of playlist pictures that the user changed, by the playlist's URI.
    changed_pictures: RefCell<HashMap<String, (u32, Vec<u8>)>>,
    pub saved: RefCell<SavedSongs>,
    pub sizes: Cell<Sizes>,
    /// The URI of the playing song.
    pub song: RefCell<Option<String>>,
    /// The URI of the playlist, album or artist being played.
    pub context: RefCell<Option<String>>,
    /// The URI of the open playlist.
    pub page: RefCell<Option<String>>,
    pub liked_count: Cell<Option<u32>>,
}

impl Shared {
    pub fn new(loader: Loader, sizes: Sizes) -> Self {
        Self {
            covers: CoverShelf {
                loaded: RefCell::new(ByteCache::new(COVER_BYTES, COVER_ENTRIES)),
                loader,
            },
            changed_pictures: RefCell::default(),
            saved: RefCell::default(),
            sizes: Cell::new(sizes),
            song: RefCell::default(),
            context: RefCell::default(),
            page: RefCell::default(),
            liked_count: Cell::new(None),
        }
    }

    /// Returns a cover in the size chosen by `side`.
    pub fn art(
        &self,
        url: Option<&str>,
        offered: &[ImageSize],
        side: fn(&Sizes) -> f32,
        shape: Shape,
    ) -> Art {
        url.map_or_else(Art::default, |url| {
            self.covers.get(self.cover_key(url, side, shape), offered)
        })
    }

    /// Returns a playlist's picture, or one of our own.
    pub fn playlist_art(
        &self,
        uri: &str,
        url: Option<&str>,
        offered: &[ImageSize],
        side: fn(&Sizes) -> f32,
    ) -> Art {
        if let Some(art) = self.changed_picture(uri, side) {
            return art;
        }
        if url.is_some() {
            let art = self.art(url, offered, side, Shape::Square);
            if !art.failed {
                return art;
            }
        }
        self.covers.drawn(uri, self.pixels(side))
    }

    /// Uses a new playlist picture before Spotify has it.
    pub fn change_picture(&self, uri: &str, jpeg: &[u8]) {
        let mut pictures = self.changed_pictures.borrow_mut();
        let version = pictures.get(uri).map_or(0, |(version, _)| version + 1);
        pictures.insert(uri.to_owned(), (version, jpeg.to_owned()));
    }

    fn changed_picture(&self, uri: &str, side: fn(&Sizes) -> f32) -> Option<Art> {
        let pictures = self.changed_pictures.borrow();
        let (version, jpeg) = pictures.get(uri)?;
        let key = self.cover_key(&format!("changed:{version}:{uri}"), side, Shape::Square);
        self.covers.decoded(key, jpeg)
    }

    /// Returns the picture of a playlist, album or artist.
    pub fn card_art(&self, card: &Card, side: fn(&Sizes) -> f32) -> Art {
        let url = card.image_url.as_deref();
        match card.kind {
            CardKind::Playlist if card.uri == links::LIKED => Art::default(),
            CardKind::Playlist => self.playlist_art(&card.uri, url, &card.image_sizes, side),
            CardKind::Album | CardKind::Artist => {
                self.art(url, &card.image_sizes, side, Shape::Whole)
            }
        }
    }

    fn pixels(&self, side: fn(&Sizes) -> f32) -> u32 {
        let sizes = self.sizes.get();
        (side(&sizes) * sizes.scale).round().max(1.0) as u32
    }

    fn cover_key(&self, url: &str, side: fn(&Sizes) -> f32, shape: Shape) -> CoverKey {
        CoverKey {
            url: url.to_owned(),
            side: self.pixels(side),
            shape,
        }
    }

    /// Loads the covers of `soon` and keeps those of `visible` in the cache.
    pub fn look_ahead<'a>(
        &self,
        visible: impl Iterator<Item = &'a Track>,
        soon: impl Iterator<Item = &'a Track>,
    ) {
        let key = |track: &Track| {
            let url = track.image_url.as_deref()?;
            Some(self.cover_key(url, |sizes| sizes.row, Shape::Whole))
        };
        let mut loaded = self.covers.loaded.borrow_mut();
        for key in visible.filter_map(key) {
            loaded.get(&key);
        }
        let jobs = soon.filter_map(|track| {
            let key = key(track)?;
            let is_loaded = loaded.get(&key).is_some();
            (!is_loaded).then(|| Job::new(key, &track.image_sizes))
        });
        self.covers.loader.look_ahead(jobs.collect());
    }

    pub fn store_cover(&self, key: CoverKey, picture: Option<Picture>) {
        self.covers.store(key, picture);
    }

    /// Lets the covers that failed be asked for again.
    pub fn forget_failed_covers(&self) {
        self.covers.loaded.borrow_mut().retain(|art| !art.failed);
    }

    pub fn is_playing_from(&self, uri: &str) -> bool {
        self.context.borrow().as_deref() == Some(uri)
    }

    pub fn saved_state(&self, uri: &str) -> Saved {
        if !links::can_be_saved(uri) {
            return Saved::None;
        }
        match self.saved.borrow().is_liked(uri) {
            Some(true) => Saved::Yes,
            Some(false) => Saved::No,
            None => Saved::Unknown,
        }
    }

    pub fn song_row(&self, track: &Track, time: String) -> SongRow {
        SongRow {
            uri: (&track.uri).into(),
            title: (&track.name).into(),
            artist: artists(track),
            artists: artist_links(track),
            album: track.album.as_ref().map(link).unwrap_or_default(),
            time: time.into(),
            plays: SharedString::new(),
            cover: self
                .art(
                    track.image_url.as_deref(),
                    &track.image_sizes,
                    |sizes| sizes.row,
                    Shape::Whole,
                )
                .image,
            explicit: track.explicit,
            playable: track.playable,
            current: self.song.borrow().as_deref() == Some(track.uri.as_str()),
            saved: self.saved_state(&track.uri),
        }
    }

    pub fn card_row(&self, card: &Card, side: fn(&Sizes) -> f32) -> CardRow {
        let is_liked_songs = card.uri == links::LIKED;
        CardRow {
            uri: (&card.uri).into(),
            name: (&card.name).into(),
            detail: self.card_detail(card).into(),
            cover: self.card_art(card, side).image,
            playing: self.is_playing_from(&card.uri),
            open: self.page.borrow().as_deref() == Some(card.uri.as_str()),
            is_liked_songs,
            ..CardRow::default()
        }
    }

    pub fn card_detail(&self, card: &Card) -> String {
        if card.uri == links::LIKED {
            return self.liked_count.get().map(songs).unwrap_or_default();
        }
        match card.kind {
            CardKind::Playlist => card.song_count.map_or_else(|| card.subtitle.clone(), songs),
            CardKind::Album => format!("{} \u{b7} {}", album_kind(card.album_kind), card.subtitle),
            CardKind::Artist => card.subtitle.clone(),
        }
    }

    pub fn clear(&self) {
        self.covers.loader.drop_waiting();
        self.covers.loaded.borrow_mut().clear();
        self.changed_pictures.borrow_mut().clear();
        self.saved.borrow_mut().clear();
        self.liked_count.set(None);
        *self.page.borrow_mut() = None;
    }
}

pub fn album_kind(kind: Option<AlbumKind>) -> &'static str {
    match kind {
        Some(AlbumKind::Single) => "Single",
        Some(AlbumKind::Compilation) => "Compilation",
        Some(AlbumKind::Album) | None => "Album",
    }
}

/// Describes an album where its artist is already known, such as "Album · 2024".
pub fn kind_and_year(card: &Card) -> String {
    let kind = album_kind(card.album_kind);
    match &card.release_year {
        Some(year) => format!("{kind} \u{b7} {year}"),
        None => kind.to_owned(),
    }
}

/// Makes a name that opens the page of what it names.
pub fn link(named: &NamedRef) -> NameLink {
    NameLink {
        name: (&named.name).into(),
        uri: named.uri.as_deref().unwrap_or_default().into(),
    }
}

pub fn artist_links(track: &Track) -> ModelRc<NameLink> {
    let links: Vec<_> = track.artists.iter().map(link).collect();
    ModelRc::from(links.as_slice())
}

pub fn artists(track: &Track) -> SharedString {
    let names: Vec<&str> = track.artists.iter().map(|a| a.name.as_str()).collect();
    names.join(", ").into()
}

#[cfg(test)]
mod cover_tests {
    use std::sync::Arc;

    use super::*;
    use crate::mock;

    #[test]
    fn a_failed_cover_is_asked_for_again_once_forgotten() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let loader = Loader::start(runtime.handle(), Arc::new(mock::Covers), |_, _| {});
        let covers = CoverShelf {
            loaded: RefCell::new(ByteCache::new(COVER_BYTES, COVER_ENTRIES)),
            loader: loader.clone(),
        };
        let key = CoverKey {
            url: "https://covers.invalid/1".into(),
            side: 96,
            shape: Shape::Square,
        };

        covers.store(key.clone(), None);
        assert!(covers.get(key.clone(), &[]).failed);
        assert_eq!(loader.waiting(), 0);

        covers.loaded.borrow_mut().retain(|art| !art.failed);
        assert!(covers.get(key, &[]).is_waiting());
        assert_eq!(loader.waiting(), 1);
    }
}
