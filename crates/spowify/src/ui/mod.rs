//! Updates the window and turns user actions into requests, on the interface thread.

mod artist;
mod burrow;
mod dialogs;
mod gliding;
mod home;
mod library;
mod liked;
mod lyrics;
mod now;
mod player;
mod saving;
mod search;
mod shared;
mod songs;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use spowify_core::error::Result;
use spowify_core::model::{PlayerState, SoloistStatus, Track};
use spowify_core::spotify::{Card, Device, Profile};
use spowify_core::{Preferences, SetupStatus};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::Command;
use crate::controller::{Event, Request, Source};
use crate::covers::{CoverKey, Loader, Picture, Shape};
use crate::ears::ear_path;
use crate::format::{now_ms, wall_clock};
use crate::frame;
use crate::history::History;
use crate::links;
use crate::{
    AppWindow, ColumnWidths, CoverSizes, Ears, Library, Lyrics, MessageRow, Nav, Notice, Page,
    Saving, Search, Setup, SoloistStage, Theme,
};
use artist::ArtistState;
use burrow::BurrowState;
use dialogs::DialogState;
use home::HomeState;
use library::LibraryState;
use liked::LikedState;
use lyrics::LyricsState;
use now::NowState;
use player::QueueState;
use saving::SavingState;
use search::SearchState;
use shared::{Shared, Sizes};
use songs::SongsState;

const DEFAULT_VOLUME: u8 = 50;
const MESSAGE_LIMIT: usize = 20;
/// How long to wait after a resize before loading covers in the new size.
const RESIZE_PAUSE: Duration = Duration::from_millis(200);
/// How long a page can load before it shows placeholders.
const SLOW: Duration = Duration::from_millis(150);
/// Endings for "What do you want to ...?" in the search field.
const PROMPTS: [&str; 5] = ["play", "listen to", "hear", "put on", "sing along to"];

/// A page in the back and forward history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Home,
    Playlists,
    Liked,
    /// Holds the playlist's id.
    Playlist(String),
    /// Holds the album's id.
    Album(String),
    /// Holds the artist's id.
    Artist(String),
    /// Holds the text to search for.
    Search(String),
    Settings,
    About,
}

pub struct Ui {
    window: slint::Weak<AppWindow>,
    requests: UnboundedSender<Request>,
    shared: Rc<Shared>,
    places: RefCell<History<Place>>,
    library: LibraryState,
    songs: SongsState,
    artist: ArtistState,
    search: SearchState,
    burrow: BurrowState,
    now: NowState,
    liked: LikedState,
    home: HomeState,
    saving: SavingState,
    dialogs: DialogState,
    queue: QueueState,
    devices: RefCell<Vec<Device>>,
    player: RefCell<PlayerState>,
    /// True if Liked songs was the last thing played from this app.
    playing_liked_songs: Cell<bool>,
    volume_before_mute: Cell<u8>,
    ticker: Timer,
    resized: Timer,
    messages: Rc<VecModel<MessageRow>>,
    profile: RefCell<Option<Profile>>,
    /// `None` until the setup status is known.
    signed_in: Cell<Option<bool>>,
    sign_ins_waiting: Cell<u32>,
    stage: Cell<SoloistStage>,
    preferences: Cell<Preferences>,
    lyrics: LyricsState,
}

impl Ui {
    pub fn new(window: &AppWindow, requests: UnboundedSender<Request>, loader: Loader) -> Rc<Self> {
        let shared = Rc::new(Shared::new(loader, cover_sizes(window)));
        let ui = Rc::new(Self {
            window: window.as_weak(),
            requests,
            places: RefCell::new(History::new(Place::Home)),
            library: LibraryState::new(&shared),
            songs: SongsState::new(&shared),
            artist: ArtistState::new(&shared),
            search: SearchState::new(&shared),
            burrow: BurrowState::new(&shared),
            now: NowState::new(&shared),
            liked: LikedState::default(),
            home: HomeState::new(&shared),
            saving: SavingState::default(),
            dialogs: DialogState::new(&shared),
            queue: QueueState::new(&shared),
            shared,
            devices: RefCell::default(),
            player: RefCell::default(),
            playing_liked_songs: Cell::new(false),
            volume_before_mute: Cell::new(DEFAULT_VOLUME),
            ticker: Timer::default(),
            resized: Timer::default(),
            messages: Rc::default(),
            profile: RefCell::default(),
            signed_in: Cell::new(None),
            sign_ins_waiting: Cell::new(0),
            stage: Cell::new(SoloistStage::Checking),
            preferences: Cell::default(),
            lyrics: LyricsState::default(),
        });
        ui.connect(window);
        ui
    }

    /// Connects the callbacks. The window owns them, so `Ui` holds it weakly.
    fn connect(self: &Rc<Self>, window: &AppWindow) {
        let nav = window.global::<Nav>();
        nav.on_back(self.on(|ui| ui.step(History::go_back)));
        nav.on_forward(self.on(|ui| ui.step(History::go_forward)));
        nav.on_open(self.on_value(|ui, page: Page| match page {
            Page::Home => ui.open_page(Place::Home),
            Page::Playlists => ui.open_page(Place::Playlists),
            Page::Settings => ui.open_page(Place::Settings),
            Page::About => ui.open_page(Place::About),
            // `open_item` or a search opens these.
            Page::Songs | Page::Artist | Page::Search => {}
        }));
        nav.on_open_item(self.on_value(|ui, uri: SharedString| ui.open_item(&uri)));
        nav.on_play_item(self.on_value(|ui, uri: SharedString| ui.play_item(&uri)));

        let setup = window.global::<Setup>();
        setup.set_version(env!("CARGO_PKG_VERSION").into());
        setup.on_save_client_id(self.on_value(|ui, id: SharedString| {
            ui.run(Command::SaveClientId(id.into()));
        }));
        setup.on_sign_in(self.on(|ui| ui.sign_in()));
        setup.on_sign_out(self.on(|ui| ui.run(Command::SignOut)));
        setup.on_install(self.on(|ui| ui.run(Command::InstallSoloist)));
        setup.on_save_key(self.on_value(|ui, key: SharedString| {
            ui.run(Command::SaveSoloistKey(key.into()));
        }));
        setup.on_restart(self.on(|ui| ui.run(Command::RestartSoloist)));

        window
            .global::<crate::Profile>()
            .on_open_in_spotify(self.on(|ui| {
                let id = ui.profile.borrow().as_ref().map(|p| p.id.clone());
                if let Some(id) = id {
                    ui.run(Command::OpenInSpotify(format!("spotify:user:{id}")));
                }
            }));

        let notice = window.global::<Notice>();
        notice.set_messages(ModelRc::from(Rc::clone(&self.messages)));
        notice.on_seen(self.on(|ui| {
            ui.with_window(|window| window.global::<Notice>().set_unread(0));
        }));

        window
            .global::<ColumnWidths>()
            .on_save(self.on(|ui| ui.save_column_widths()));

        let ui = Rc::downgrade(self);
        window.global::<CoverSizes>().on_changed_size(move || {
            let Some(strong) = ui.upgrade() else { return };
            let ui = ui.clone();
            strong
                .resized
                .start(TimerMode::SingleShot, RESIZE_PAUSE, move || {
                    if let Some(ui) = ui.upgrade() {
                        ui.resize_covers();
                    }
                });
        });

        let prompt = PROMPTS[usize::try_from(now_ms()).unwrap_or(0) % PROMPTS.len()];
        window
            .global::<Search>()
            .set_prompt(format!("What do you want to {prompt}?").into());

        self.connect_library(window);
        self.connect_songs(window);
        self.connect_artist(window);
        self.connect_search(window);
        self.connect_burrow(window);
        self.connect_now(window);
        self.connect_lyrics(window);
        frame::connect(window);
        window
            .global::<Ears>()
            .on_shape(|bend, left| ear_path(bend, left).into());
        self.connect_home(window);
        self.connect_saving(window);
        self.connect_dialogs(window);
        self.connect_player(window);
        gliding::connect(window);
    }

    pub fn apply_preferences(&self, preferences: Preferences) {
        self.preferences.set(preferences);
        self.with_window(|window| {
            let widths = window.global::<ColumnWidths>();
            widths.set_library(preferences.library_width.unwrap_or(0.0));
            widths.set_panel(preferences.panel_width.unwrap_or(0.0));
            window
                .global::<Lyrics>()
                .set_enabled(preferences.show_lyrics);
        });
    }

    /// Saves preferences if they have changed.
    fn change_preferences(&self, change: impl FnOnce(&mut Preferences)) {
        let mut preferences = self.preferences.get();
        change(&mut preferences);
        if self.preferences.replace(preferences) != preferences {
            self.apply_preferences(preferences);
            self.run(Command::SavePreferences(preferences));
        }
    }

    fn save_column_widths(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let widths = window.global::<ColumnWidths>();
        let chosen = |width: f32| (width > 0.0).then_some(width);
        self.change_preferences(|preferences| {
            preferences.library_width = chosen(widths.get_library());
            preferences.panel_width = chosen(widths.get_panel());
        });
    }

    fn on(self: &Rc<Self>, act: impl Fn(&Self) + 'static) -> impl Fn() + 'static {
        let ui = Rc::clone(self);
        move || act(&ui)
    }

    fn on_value<T>(self: &Rc<Self>, act: impl Fn(&Self, T) + 'static) -> impl Fn(T) + 'static {
        let ui = Rc::clone(self);
        move |value| act(&ui, value)
    }

    fn on_index(self: &Rc<Self>, act: impl Fn(&Self, i32) + 'static) -> impl Fn(i32) + 'static {
        self.on_value(act)
    }

    fn send(&self, request: Request) {
        // This only fails while the app is closing.
        let _ = self.requests.send(request);
    }

    fn run(&self, command: Command) {
        self.send(Request::Do(command));
    }

    fn with_window(&self, change: impl FnOnce(&AppWindow)) {
        if let Some(window) = self.window.upgrade() {
            change(&window);
        }
    }

    pub fn show_error(&self, message: &str) {
        self.with_window(|window| window.global::<Notice>().set_error(message.into()));
        self.notify(message);
    }

    /// Adds a message to the notifications.
    fn notify(&self, text: &str) {
        self.messages.insert(
            0,
            MessageRow {
                text: text.into(),
                time: wall_clock(now_ms()).into(),
            },
        );
        if self.messages.row_count() > MESSAGE_LIMIT {
            self.messages.remove(MESSAGE_LIMIT);
        }
        self.with_window(|window| {
            let notice = window.global::<Notice>();
            notice.set_unread(notice.get_unread() + 1);
        });
    }

    /// Closes what covers the page.
    fn uncover_page(&self) {
        self.with_window(|window| {
            window.global::<Lyrics>().set_open(false);
            window.global::<Search>().set_suggesting(false);
        });
    }

    fn open_page(&self, place: Place) {
        self.uncover_page();
        if self.places.borrow_mut().visit(place) {
            self.show_place();
        }
    }

    /// Opens the page of a playlist, album or artist.
    fn open_item(&self, uri: &str) {
        if let Some(place) = place_of(uri) {
            self.open_page(place);
        }
    }

    /// Shows a page's placeholders if it is still loading after a short while.
    fn show_when_slow(&self, timer: &Timer, show: fn(&AppWindow, bool)) {
        self.with_window(|window| show(window, false));
        let window = self.window.clone();
        timer.start(TimerMode::SingleShot, SLOW, move || {
            if let Some(window) = window.upgrade() {
                show(&window, true);
            }
        });
    }

    fn step(&self, step: fn(&mut History<Place>) -> bool) {
        self.uncover_page();
        if step(&mut self.places.borrow_mut()) {
            self.show_place();
        }
    }

    fn show_place(&self) {
        let place = self.places.borrow().current().clone();
        self.search.stop_typing();
        let page = match &place {
            Place::Home => Page::Home,
            Place::Playlists => Page::Playlists,
            Place::Liked | Place::Playlist(_) | Place::Album(_) => Page::Songs,
            Place::Artist(_) => Page::Artist,
            Place::Search(_) => Page::Search,
            Place::Settings => Page::Settings,
            Place::About => Page::About,
        };
        self.mark_open(match &place {
            Place::Liked => Some(links::LIKED.to_owned()),
            Place::Playlist(id) => Some(format!("spotify:playlist:{id}")),
            Place::Album(id) => Some(format!("spotify:album:{id}")),
            Place::Artist(id) => Some(format!("spotify:artist:{id}")),
            _ => None,
        });
        match place {
            Place::Home => self.load_history(),
            Place::Liked => self.show_songs_of(Source::Liked),
            Place::Playlist(id) => self.show_songs_of(Source::Playlist(id)),
            Place::Album(id) => self.show_songs_of(Source::Album(id)),
            Place::Artist(id) => self.show_artist(id),
            Place::Search(text) => self.show_search(text),
            Place::Playlists | Place::Settings | Place::About => {}
        }
        self.with_window(|window| {
            let nav = window.global::<Nav>();
            let places = self.places.borrow();
            nav.set_page(page);
            nav.set_can_go_back(places.can_go_back());
            nav.set_can_go_forward(places.can_go_forward());
        });
    }

    /// Highlights the open playlist, album or artist in the library.
    fn mark_open(&self, uri: Option<String>) {
        let previous = self.shared.page.replace(uri.clone());
        if previous != uri {
            self.library.refresh(|card| {
                let card = Some(card.uri.as_str());
                card == previous.as_deref() || card == uri.as_deref()
            });
        }
    }

    pub fn setup(self: &Rc<Self>, status: &SetupStatus) {
        let before = self.signed_in.replace(Some(status.signed_in));
        let (stage, detail) = stage(&status.soloist);
        self.with_window(|window| {
            let setup = window.global::<Setup>();
            setup.set_known(true);
            setup.set_has_client_id(status.has_client_id);
            setup.set_signed_in(status.signed_in);
            setup.set_soloist(stage);
            setup.set_detail((&detail).into());
        });
        if before.is_none() && (!status.signed_in || needs_the_user(stage)) {
            self.open_page(Place::Settings);
        }
        if self.stage.replace(stage) != stage {
            self.notify_stage(stage, &detail);
        }
        match (before, status.signed_in) {
            (None | Some(false), true) => self.load_account(),
            (Some(true), false) => self.forget_account(),
            _ => {}
        }
    }

    fn notify_stage(&self, stage: SoloistStage, detail: &str) {
        match stage {
            SoloistStage::NeedsPairing => self.notify(&format!(
                "Pick \"{detail}\" as the device in a Spotify app to finish setting up the player."
            )),
            SoloistStage::Expired => self.notify("Soloist has expired and needs an update."),
            SoloistStage::Failed => self.notify(&format!("The player stopped: {detail}")),
            _ => {}
        }
    }

    fn sign_in(&self) {
        self.sign_ins_waiting.set(self.sign_ins_waiting.get() + 1);
        self.with_window(|window| window.global::<Setup>().set_signing_in(true));
        self.run(Command::SignIn);
    }

    fn sign_in_ended(&self, result: Result<()>) {
        let waiting = self.sign_ins_waiting.get().saturating_sub(1);
        self.sign_ins_waiting.set(waiting);
        // A new sign-in cancels the old one, which isn't an error.
        if waiting > 0 {
            return;
        }
        self.with_window(|window| window.global::<Setup>().set_signing_in(false));
        if let Err(error) = result {
            self.show_error(&error.message);
        }
    }

    fn is_signed_in(&self) -> bool {
        self.signed_in.get() == Some(true)
    }

    fn load_account(self: &Rc<Self>) {
        self.send(Request::Profile);
        self.send(Request::CountLiked);
        self.load_library();
        self.load_history();
        self.load_songs();
        self.check_saved(self.shared.song.borrow().as_deref().into_iter());
        self.show_now();
        self.count_liked_by_artist();
    }

    fn forget_account(&self) {
        self.shared.clear();
        self.library.clear();
        self.songs.clear();
        self.artist.clear();
        self.search.clear();
        self.empty_burrow();
        self.now.clear();
        self.liked.clear();
        self.home.clear();
        self.saving.clear();
        self.dialogs.found.show(Vec::new());
        self.devices.borrow_mut().clear();
        self.profile.take();
        self.playing_liked_songs.set(false);

        let place = self.places.borrow().current().clone();
        self.places.replace(History::new(Place::Home));
        if matches!(place, Place::Settings | Place::About) {
            self.places.borrow_mut().visit(place);
        }
        self.show_place();
        self.with_window(|window| {
            window.global::<Library>().set_selected(0);
            window.global::<Search>().set_text(SharedString::default());
            window.global::<Saving>().set_selected(0);
        });
        self.show_profile();
        self.show_library_state();
        self.show_home();
        self.show_songs_page();
        self.show_playing_saved();
        self.show_player_covers();
        self.show_artist_page();
        self.show_lead();
    }

    fn show_profile(&self) {
        let name = self.profile_name();
        self.with_window(|window| {
            let profile = window.global::<crate::Profile>();
            profile.set_initial(initial(&name));
            profile.set_name(name.into());
        });
        self.show_profile_picture();
    }

    fn show_profile_picture(&self) {
        let profile = self.profile.borrow();
        let url = profile.as_ref().and_then(|p| p.image_url.as_deref());
        let art = self
            .shared
            .art(url, &[], |sizes| sizes.profile, Shape::Square);
        self.with_window(|window| {
            window.global::<crate::Profile>().set_picture(art.image);
        });
    }

    fn profile_name(&self) -> String {
        let profile = self.profile.borrow();
        profile.as_ref().map(|p| p.name.clone()).unwrap_or_default()
    }

    pub fn event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Failed(message) => self.show_error(&message),
            Event::SignInEnded(result) => self.sign_in_ended(result),
            Event::Cover { key, picture } => self.cover_arrived(key, picture),
            // Ignore results that arrive after signing out.
            _ if !self.is_signed_in() => {}
            Event::Profile(Ok(profile)) => {
                self.profile.replace(Some(profile));
                self.show_profile();
            }
            Event::Profile(Err(error)) => self.show_error(&error.message),
            Event::History(history) => self.history_arrived(history),
            Event::LikedCount(count) => self.show_liked_count(count),
            Event::Library { shelf, epoch, page } => self.library_arrived(shelf, epoch, page),
            Event::Songs { epoch, page } => self.songs_arrived(epoch, page),
            Event::Playlist { epoch, detail } => self.playlist_arrived(epoch, detail),
            Event::Album { epoch, detail } => self.album_arrived(epoch, detail),
            Event::Artist { epoch, detail } => self.artist_arrived(epoch, detail),
            Event::NowArtist { id, detail } => self.now_artist_arrived(id, detail),
            Event::ArtistFacts { id, facts } => self.artist_facts_arrived(&id, facts),
            Event::TopArtists(artists) => self.top_artists_arrived(artists),
            Event::LikedPage { epoch, page } => self.liked_page_arrived(epoch, page),
            Event::Lyrics { uri, found } => self.lyrics_arrived(uri, found),
            Event::ArtistAlbums { epoch, page } => self.artist_albums_arrived(epoch, page),
            Event::Found {
                text,
                epoch,
                results,
            } => self.search_arrived(text, epoch, results),
            Event::Saved { uri, saved } => self.saved_changed(uri, saved),
            Event::CheckedSaved { uris, saved } => self.saved_checked(uris, saved),
            Event::Placed {
                playlist,
                uri,
                outcome,
            } => self.placed(playlist, uri, outcome),
            Event::Filled {
                playlist,
                uris,
                result,
            } => self.playlist_filled(playlist, &uris, result),
            Event::PlaylistCreated(card) => self.playlist_created(card),
            Event::PlaylistUpdated {
                playlist,
                name,
                description,
                result,
            } => self.playlist_updated(&playlist, &name, &description, result),
            Event::FoundSongs { epoch, songs } => self.songs_found(epoch, songs),
            Event::Devices(devices) => self.devices_arrived(devices),
        }
    }

    /// Finds a song in any of the loaded lists.
    fn find_track(&self, uri: &str) -> Option<Track> {
        let playing = || self.player.borrow().track.clone().filter(|t| t.uri == uri);
        let found = || {
            let songs = self.dialogs.found.items();
            songs.iter().find(|t| t.uri == uri).map(|t| Track::clone(t))
        };
        found()
            .or_else(|| self.songs.track(uri))
            .or_else(|| self.search.track(uri))
            .or_else(playing)
            .or_else(|| self.queue.track(uri))
            .or_else(|| self.home.track(uri))
            .or_else(|| self.burrow.track(uri))
    }

    /// Finds a playlist, album or artist in any of the loaded lists.
    fn find_card(&self, uri: &str) -> Option<Rc<Card>> {
        self.library
            .card(uri)
            .or_else(|| self.search.card(uri))
            .or_else(|| self.artist.card(uri))
            .or_else(|| self.songs.album(uri))
    }

    /// Redraws matching songs in every list.
    fn refresh_songs(&self, matches: impl Fn(&str) -> bool) {
        self.songs.rows.refresh(|row| matches(&row.track.uri));
        self.search.songs.refresh(|track| matches(&track.uri));
        self.burrow.songs.refresh(|track| matches(&track.uri));
        self.search.offers.refresh(|offer| matches(offer.uri()));
        self.home.heard.refresh(|heard| matches(&heard.track.uri));
        self.home
            .activity
            .refresh(|heard| matches(&heard.track.uri));
        self.queue.rows.refresh(|next| matches(&next.track.uri));
        self.show_playing_saved();
    }

    fn cover_arrived(&self, key: CoverKey, picture: Option<Picture>) {
        let url = key.url.clone();
        self.shared.store_cover(key, picture);
        self.refresh_covers(|other| other == Some(url.as_str()));
    }

    fn resize_covers(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let sizes = cover_sizes(&window);
        if self.shared.sizes.replace(sizes) != sizes {
            self.refresh_covers(|_| true);
        }
    }

    fn refresh_covers(&self, matches: impl Fn(Option<&str>) -> bool + Copy) {
        let of_track = |track: &Track| matches(track.image_url.as_deref());
        self.songs.rows.refresh(|row| of_track(&row.track));
        self.home.heard.refresh(|heard| of_track(&heard.track));
        self.home.activity.refresh(|heard| of_track(&heard.track));
        self.queue.rows.refresh(|next| of_track(&next.track));
        self.dialogs.found.refresh(|track| of_track(track));
        self.search.songs.refresh(|track| of_track(track));
        self.burrow.songs.refresh(|track| of_track(track));
        let of_card = |card: &Card| matches(card.image_url.as_deref());
        self.library.refresh(of_card);
        self.home.tiles.refresh(of_card);
        self.search.refresh_cards(of_card);
        self.artist.albums.refresh(of_card);
        self.now.more.refresh(of_card);
        self.search
            .offers
            .refresh(|offer| matches(offer.image_url()));
        self.show_lead();
        self.show_best();
        self.show_artist_picture();
        self.show_page_cover();
        self.show_carry_cover();
        self.show_player_covers();
        self.show_profile_picture();
    }
}

fn cover_sizes(window: &AppWindow) -> Sizes {
    let theme = window.global::<Theme>();
    let following = window.global::<CoverSizes>();
    Sizes {
        scale: window.window().scale_factor(),
        row: theme.get_cover_row(),
        library: theme.get_cover_library(),
        tile: theme.get_cover_tile(),
        bar: theme.get_cover_bar(),
        hero: theme.get_cover_hero(),
        portrait: theme.get_cover_portrait(),
        card: following.get_card(),
        page: following.get_page(),
        panel: following.get_panel(),
        about: following.get_panel() - 2.0 * theme.get_gap_medium(),
        profile: theme.get_control_height(),
    }
}

/// Returns the page for a playlist, album or artist, or `None` for anything else.
fn place_of(uri: &str) -> Option<Place> {
    if links::is_liked_songs(uri) {
        return Some(Place::Liked);
    }
    let (kind, id) = uri.strip_prefix("spotify:")?.split_once(':')?;
    match kind {
        "playlist" => Some(Place::Playlist(id.to_owned())),
        "album" => Some(Place::Album(id.to_owned())),
        "artist" => Some(Place::Artist(id.to_owned())),
        _ => None,
    }
}

/// Returns the first letter of a name for the profile badge.
fn initial(name: &str) -> SharedString {
    let letter = name.chars().find(|c| c.is_alphanumeric());
    letter.map_or_else(SharedString::default, |letter| {
        letter.to_uppercase().to_string().into()
    })
}

fn stage(status: &SoloistStatus) -> (SoloistStage, String) {
    match status {
        SoloistStatus::NotInstalled => (SoloistStage::NotInstalled, String::new()),
        SoloistStatus::Installing {
            received_bytes,
            total_bytes,
        } => {
            let megabytes = |bytes: u64| bytes as f64 / 1_048_576.0;
            let detail = match total_bytes {
                Some(total) => format!(
                    "{:.1} of {:.1} MB",
                    megabytes(*received_bytes),
                    megabytes(*total)
                ),
                None => format!("{:.1} MB", megabytes(*received_bytes)),
            };
            (SoloistStage::Installing, detail)
        }
        SoloistStatus::NeedsKey => (SoloistStage::NeedsKey, String::new()),
        SoloistStatus::Starting => (SoloistStage::Starting, String::new()),
        SoloistStatus::NeedsPairing { device_name } => {
            (SoloistStage::NeedsPairing, device_name.clone())
        }
        SoloistStatus::Ready { device_name } => (SoloistStage::Ready, device_name.clone()),
        SoloistStatus::Expired => (SoloistStage::Expired, String::new()),
        SoloistStatus::Failed { message } => (SoloistStage::Failed, message.clone()),
    }
}

fn needs_the_user(stage: SoloistStage) -> bool {
    !matches!(
        stage,
        SoloistStage::Checking | SoloistStage::Starting | SoloistStage::Ready
    )
}
