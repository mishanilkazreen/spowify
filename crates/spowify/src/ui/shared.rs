//! Holds what every list needs for its rows: covers, the playing song and saved songs.

use std::cell::{Cell, RefCell};

use slint::{Image, ModelRc, SharedString};
use spowify_core::model::{NamedRef, Track};
use spowify_core::spotify::{AlbumKind, Card, CardKind};

use crate::covers::{ByteCache, CoverKey, Loader, Picture, Shape};
use crate::format::songs;
use crate::links;
use crate::saved::SavedSongs;
use crate::{CardRow, NameLink, Saved, SongRow, Tint};

const COVER_BYTES: usize = 16 * 1024 * 1024;
const COVER_ENTRIES: usize = 600;

/// A cover image and its background colour.
#[derive(Clone, Default)]
pub struct Art {
    pub image: Image,
    pub tint: Tint,
}

/// The loaded covers. Covers that failed to load are stored as blank.
struct CoverShelf {
    loaded: RefCell<ByteCache<CoverKey, Art>>,
    loader: Loader,
}

impl CoverShelf {
    /// Returns a cover, or requests it if it isn't loaded. Until then it returns another size or a
    /// blank image.
    fn get(&self, url: Option<&str>, side: u32, shape: Shape) -> Art {
        let Some(url) = url else {
            return Art::default();
        };
        let key = CoverKey {
            url: url.to_owned(),
            side,
            shape,
        };
        if let Some(art) = self.loaded.borrow_mut().get(&key) {
            return art.clone();
        }
        let loaded = self.loaded.borrow();
        let other_size = loaded
            .find(|other| other.url == key.url && other.shape == shape)
            .cloned();
        self.loader.request(key);
        other_size.unwrap_or_default()
    }

    fn store(&self, key: CoverKey, picture: Option<Picture>) {
        let bytes = picture.as_ref().map_or(0, |p| p.pixels.as_bytes().len());
        let art = picture.map_or_else(Art::default, |picture| Art {
            image: Image::from_rgba8(picture.pixels),
            tint: picture.tint.map_or_else(Tint::default, |tint| Tint {
                dark: tint.dark,
                light: tint.light,
            }),
        });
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
    /// An artist's picture in a panel, or the best search result.
    pub portrait: f32,
    pub card: f32,
    pub page: f32,
    pub panel: f32,
    pub profile: f32,
}

pub struct Shared {
    covers: CoverShelf,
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
            saved: RefCell::default(),
            sizes: Cell::new(sizes),
            song: RefCell::default(),
            context: RefCell::default(),
            page: RefCell::default(),
            liked_count: Cell::new(None),
        }
    }

    /// Returns a cover in the size chosen by `side`.
    pub fn art(&self, url: Option<&str>, side: fn(&Sizes) -> f32, shape: Shape) -> Art {
        let sizes = self.sizes.get();
        let pixels = (side(&sizes) * sizes.scale).round().max(1.0) as u32;
        self.covers.get(url, pixels, shape)
    }

    pub fn store_cover(&self, key: CoverKey, picture: Option<Picture>) {
        self.covers.store(key, picture);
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
            cover: self
                .art(track.image_url.as_deref(), |sizes| sizes.row, Shape::Whole)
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
            cover: self
                .art(card.image_url.as_deref(), side, shape_of(card.kind))
                .image,
            playing: self.is_playing_from(&card.uri),
            open: self.page.borrow().as_deref() == Some(card.uri.as_str()),
            is_liked_songs,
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
        self.saved.borrow_mut().clear();
        self.liked_count.set(None);
        *self.page.borrow_mut() = None;
    }
}

/// Only playlist pictures may be cropped.
pub fn shape_of(kind: CardKind) -> Shape {
    match kind {
        CardKind::Playlist => Shape::Square,
        CardKind::Album | CardKind::Artist => Shape::Whole,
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
