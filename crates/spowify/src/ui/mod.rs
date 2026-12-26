//! Updates the window and turns user actions into requests, on the interface thread.

mod artist;
mod burrow;
mod devices;
mod dialogs;
mod discover;
mod dragging;
mod editing;
mod gliding;
mod home;
mod library;
mod liked;
mod lyrics;
mod menus;
mod now;
mod onboarding;
mod picture;
mod player;
mod saving;
mod search;
mod settings;
mod shared;
mod songs;
mod toast;

pub use picture::connect_file_picker;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::{
    ComponentHandle, Image, LogicalPosition, Model, ModelRc, SharedString, Timer, TimerMode,
    VecModel,
};
use spowify_core::error::Result;
use spowify_core::model::{PlayerState, SoloistStatus, Track};
use spowify_core::spotify::{Card, Profile, ReleaseGroup};
use spowify_core::{PlayerSetup, Preferences, SetupStatus, Themes};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::Command;
use crate::controller::{Event, Request, Source};
use crate::covers::{CoverKey, Loader, Picture, Shape};
use crate::ears::ear_path;
use crate::format::{now_ms, wall_clock};
use crate::frame::{self, WindowInput};
use crate::history::History;
use crate::links;
use crate::media::{MediaSession, NowPlaying};
use crate::{
    AppWindow, ColumnWidths, CoverSizes, Ears, Held, Library, Lyrics, MessageRow, Nav, Notice,
    Page, Saving, Search, Setup, SetupStep, SoloistStage, Theme,
};
use artist::ArtistState;
use burrow::BurrowState;
use devices::DeviceState;
use dialogs::DialogState;
use discover::DiscoverState;
use dragging::DragState;
use home::HomeState;
use library::LibraryState;
use liked::LikedState;
use lyrics::LyricsState;
use menus::MenuState;
use now::NowState;
use onboarding::OnboardingState;
use picture::PictureState;
use player::QueueState;
use saving::SavingState;
use search::SearchState;
use shared::{Shared, Sizes};
use songs::SongsState;
use toast::ToastState;

const DEFAULT_VOLUME: u8 = 50;
const MESSAGE_LIMIT: usize = 20;
/// How long to wait after a resize before loading covers in the new size.
const RESIZE_PAUSE: Duration = Duration::from_millis(200);
/// How long to wait before loading failed covers again.
const COVER_RETRY: Duration = Duration::from_secs(2 * 60);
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
    /// Every release of one kind by the artist with this id.
    Releases(String, ReleaseGroup),
    /// The user's Liked songs by the artist with this id.
    LikedBy(String),
    /// Holds the text to search for.
    Search(String),
    Settings,
    About,
}

pub struct Ui {
    /// Lets timers hold this weakly.
    myself: Weak<Self>,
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
    discover: DiscoverState,
    saving: SavingState,
    dialogs: DialogState,
    queue: QueueState,
    devices: DeviceState,
    drag: DragState,
    menu: MenuState,
    toast: ToastState,
    picture: PictureState,
    /// What plays, here or on another device.
    player: RefCell<PlayerState>,
    /// True if Liked songs was the last thing played from this app.
    playing_liked_songs: Cell<bool>,
    volume_before_mute: Cell<u8>,
    ticker: Timer,
    resized: Timer,
    /// Runs while failed covers wait to be loaded again.
    cover_retry: Timer,
    messages: Rc<VecModel<MessageRow>>,
    profile: RefCell<Option<Profile>>,
    /// `None` until the setup status is known.
    signed_in: Cell<Option<bool>>,
    sign_ins_waiting: Cell<u32>,
    stage: Cell<SoloistStage>,
    preferences: Cell<Preferences>,
    themes: RefCell<Themes>,
    /// How much the window has been zoomed.
    zoomed: Cell<f32>,
    media: RefCell<Option<Box<dyn MediaSession>>>,
    /// What the media controls were last told.
    media_shown: RefCell<Option<NowPlaying>>,
    lyrics: LyricsState,
    onboarding: OnboardingState,
}

impl Ui {
    pub fn new(window: &AppWindow, requests: UnboundedSender<Request>, loader: Loader) -> Rc<Self> {
        let shared = Rc::new(Shared::new(loader, cover_sizes(window)));
        let ui = Rc::new_cyclic(|myself| Self {
            myself: Weak::clone(myself),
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
            discover: DiscoverState::new(&shared),
            saving: SavingState::new(&shared),
            dialogs: DialogState::new(&shared),
            queue: QueueState::new(&shared),
            shared,
            devices: DeviceState::default(),
            drag: DragState::default(),
            menu: MenuState::default(),
            toast: ToastState::default(),
            picture: PictureState::default(),
            player: RefCell::default(),
            playing_liked_songs: Cell::new(false),
            volume_before_mute: Cell::new(DEFAULT_VOLUME),
            ticker: Timer::default(),
            resized: Timer::default(),
            cover_retry: Timer::default(),
            messages: Rc::default(),
            profile: RefCell::default(),
            signed_in: Cell::new(None),
            sign_ins_waiting: Cell::new(0),
            stage: Cell::new(SoloistStage::Checking),
            preferences: Cell::default(),
            themes: RefCell::default(),
            zoomed: Cell::new(1.0),
            media: RefCell::default(),
            media_shown: RefCell::default(),
            lyrics: LyricsState::default(),
            onboarding: OnboardingState::default(),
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
            Page::Songs | Page::Artist | Page::Releases | Page::Search => {}
        }));
        nav.on_open_item(self.on_value(|ui, uri: SharedString| ui.open_item(&uri)));
        nav.on_play_item(self.on_value(|ui, uri: SharedString| ui.play_item(&uri)));

        let setup = window.global::<Setup>();
        setup.set_version(env!("CARGO_PKG_VERSION").into());
        setup.on_sign_in(self.on(|ui| ui.sign_in()));
        setup.on_sign_out(self.on(|ui| ui.run(Command::SignOut)));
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
        frame::connect(window, self.on_value(|ui, input| ui.window_input(input)));
        let held = window.global::<Held>();
        held.on_leave_field(self.on(|ui| ui.leave_field()));
        window
            .global::<Ears>()
            .on_shape(|bend, left| ear_path(bend, left).into());
        self.connect_home(window);
        self.connect_saving(window);
        self.connect_dialogs(window);
        self.connect_player(window);
        self.connect_devices(window);
        self.connect_discover(window);
        self.connect_dragging(window);
        self.connect_menus(window);
        self.connect_picture(window);
        self.connect_toast(window);
        self.connect_onboarding(window);
        self.connect_settings(window);
        gliding::connect(window);
    }

    pub fn apply_preferences(&self, preferences: Preferences) {
        let before = self.preferences.replace(preferences);
        // Painting only on a change keeps a scheme that was forced on the window.
        if before.theme != preferences.theme {
            self.paint_theme();
        }
        self.with_window(|window| {
            self.show_options(window);
            let widths = window.global::<ColumnWidths>();
            widths.set_library(preferences.library_width.unwrap_or(0.0));
            widths.set_panel(preferences.panel_width.unwrap_or(0.0));
            widths.set_folded(preferences.library_collapsed);
            let theme = window.global::<Theme>();
            theme.set_contrast(preferences.contrast);
            theme.set_compact(preferences.compact);
            window
                .global::<Lyrics>()
                .set_enabled(preferences.show_lyrics);
            let setup = window.global::<Setup>();
            setup.set_blocked(onboarding::blocked(preferences.account_problem));
        });
        if before.compact != preferences.compact {
            self.resize_covers();
        }
        if before.zoom != preferences.zoom {
            self.keep_zoom();
        }
    }

    /// Saves preferences if they have changed.
    fn change_preferences(&self, change: impl FnOnce(&mut Preferences)) {
        let mut preferences = self.preferences.get();
        change(&mut preferences);
        if self.preferences.get() != preferences {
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
            preferences.library_collapsed = widths.get_folded();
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

    /// Adds a message to the notifications.
    pub(super) fn notify(&self, text: &str) {
        let message = MessageRow {
            text: text.into(),
            time: wall_clock(now_ms()).into(),
        };
        // The same message again only moves its time.
        let newest = self.messages.row_data(0);
        if newest.is_some_and(|newest| newest.text == text) {
            return self.messages.set_row_data(0, message);
        }
        self.messages.insert(0, message);
        if self.messages.row_count() > MESSAGE_LIMIT {
            self.messages.remove(MESSAGE_LIMIT);
        }
        self.with_window(|window| {
            let notice = window.global::<Notice>();
            notice.set_unread(notice.get_unread() + 1);
        });
    }

    /// Handles what Slint doesn't report about the window.
    pub(crate) fn window_input(&self, input: WindowInput) {
        match input {
            WindowInput::Pressed(at) => self.pressed_at(at),
            WindowInput::FileOver => self.file_over(true),
            WindowInput::FileLeft => self.file_over(false),
            WindowInput::FileDropped(path) => self.file_dropped(path),
            WindowInput::Shown => {
                // Slint handles the event after this.
                let ui = self.myself.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(ui) = ui.upgrade() {
                        ui.keep_zoom();
                    }
                });
            }
        }
    }

    /// Leaves the text field and closes the suggestions if the press is outside both.
    fn pressed_at(&self, at: LogicalPosition) {
        self.with_window(|window| {
            let held = window.global::<Held>();
            let field = held.get_field();
            let in_field = (field.x..field.x + field.width).contains(&at.x)
                && (field.y..field.y + field.height).contains(&at.y);
            if in_field || window.get_over_suggestions() {
                return;
            }
            window.global::<Search>().set_suggesting(false);
            if held.get_typing() {
                window.invoke_leave_field();
            }
        });
    }

    fn leave_field(&self) {
        self.with_window(|window| window.invoke_leave_field());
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
            Place::Liked | Place::LikedBy(_) | Place::Playlist(_) | Place::Album(_) => Page::Songs,
            Place::Artist(_) => Page::Artist,
            Place::Releases(..) => Page::Releases,
            Place::Search(_) => Page::Search,
            Place::Settings => Page::Settings,
            Place::About => Page::About,
        };
        self.mark_open(match &place {
            Place::Liked => Some(links::LIKED.to_owned()),
            Place::Playlist(id) => Some(format!("spotify:playlist:{id}")),
            Place::Album(id) => Some(format!("spotify:album:{id}")),
            Place::Artist(id) | Place::Releases(id, _) | Place::LikedBy(id) => {
                Some(format!("spotify:artist:{id}"))
            }
            _ => None,
        });
        match place {
            Place::Home => {
                self.load_history();
                self.refresh_parts();
            }
            Place::Liked => self.show_songs_of(Source::Liked),
            Place::Playlist(id) => self.show_songs_of(Source::Playlist(id)),
            Place::Album(id) => self.show_songs_of(Source::Album(id)),
            Place::LikedBy(id) => self.show_songs_of(Source::LikedBy(id)),
            Place::Artist(id) => self.show_artist(id),
            Place::Releases(id, group) => {
                self.show_artist(id);
                self.show_all_releases(group);
            }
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
            setup.set_progress(progress(&status.soloist));
        });
        let changed = self.stage.replace(stage) != stage;
        if status.signed_in && stage == SoloistStage::Ready {
            self.change_preferences(|preferences| preferences.player_setup = PlayerSetup::Done);
        }
        self.follow_setup(before, status.has_client_id);
        // Settings handles what the setup doesn't.
        // Settings opens behind the extra features step, which closes onto it.
        if before.is_none()
            && matches!(self.setup_step(), SetupStep::Closed | SetupStep::Extras)
            && needs_the_user(stage)
        {
            self.open_page(Place::Settings);
        }
        if changed {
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
        let command = self.begin_sign_in();
        self.run(command);
    }

    fn sign_in_ended(&self, result: Result<()>) {
        let waiting = self.sign_ins_waiting.get().saturating_sub(1);
        self.sign_ins_waiting.set(waiting);
        // A new sign-in cancels the old one, which isn't an error.
        if waiting > 0 {
            return;
        }
        self.with_window(|window| window.global::<Setup>().set_signing_in(false));
        self.picture_sign_in_ended(&result);
        self.finish_sign_in(result);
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
        self.connect_extras();
        self.check_saved(self.shared.song.borrow().as_deref().into_iter());
        self.show_now();
        self.follow_after(Duration::ZERO);
    }

    fn forget_account(&self) {
        self.forget_extras();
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
        self.discover.clear();
        self.devices.clear();
        self.menu.clear();
        self.picture.clear();
        self.cancel_drag();
        self.hide_toast();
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
        let here = self.devices.here();
        self.show_player(here);
        self.show_devices();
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
        self.show_owner_picture();
    }

    fn profile_picture(&self) -> Image {
        let mut picture = Image::default();
        self.with_window(|window| picture = window.global::<crate::Profile>().get_picture());
        picture
    }

    fn profile_uri(&self) -> Option<String> {
        let profile = self.profile.borrow();
        profile.as_ref().map(|profile| links::user(&profile.id))
    }

    fn profile_name(&self) -> String {
        let profile = self.profile.borrow();
        profile.as_ref().map(|p| p.name.clone()).unwrap_or_default()
    }

    pub fn event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Failed(error) => self.command_failed(&error),
            Event::SignInEnded(result) => self.sign_in_ended(result),
            Event::SetupEnded(action, result) => self.setup_ended(action, result),
            Event::Account(problem) => self.account_checked(problem),
            Event::ExtrasEnded(result) => self.extras_ended(result),
            Event::Cover { key, picture } => self.cover_arrived(key, picture),
            // Ignore results that arrive after signing out.
            _ if !self.is_signed_in() => {}
            Event::Profile(Ok(profile)) => {
                self.profile.replace(Some(profile));
                self.show_profile();
            }
            Event::Profile(Err(error)) => self.report(&error),
            Event::History(history) => self.history_arrived(history),
            Event::LikedCount(count) => self.show_liked_count(count),
            Event::Library { shelf, epoch, page } => self.library_arrived(shelf, epoch, page),
            Event::Songs { epoch, page } => self.songs_arrived(epoch, page),
            Event::Playlist { epoch, detail } => self.playlist_arrived(epoch, detail),
            Event::Album { epoch, detail } => self.album_arrived(epoch, detail),
            Event::Artist { epoch, detail } => self.artist_arrived(epoch, detail),
            Event::AlbumPlays { id, found } => self.album_plays_arrived(&id, found),
            Event::ArtistExtras { id, found } => self.artist_extras_arrived(&id, found),
            Event::UserProfile { id, found } => self.user_profile_arrived(id, found),
            Event::NowArtist { id, card } => self.now_artist_arrived(id, card),
            Event::TopArtists(artists) => self.top_artists_arrived(artists),
            Event::LikedPage { epoch, page } => self.liked_page_arrived(epoch, page),
            Event::Lyrics { uri, found } => self.lyrics_arrived(uri, found),
            Event::ArtistSongs { id, songs } => self.artist_songs_arrived(&id, songs),
            Event::TopSongsBy { id, songs } => self.top_songs_by_arrived(&id, songs),
            Event::Releases {
                id,
                group,
                epoch,
                page,
            } => self.releases_arrived(&id, group, epoch, page),
            Event::Found {
                text,
                epoch,
                results,
            } => self.search_arrived(text, epoch, results),
            Event::FoundMore {
                text,
                kind,
                epoch,
                page,
            } => self.more_found(&text, kind, epoch, page),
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
            Event::SystemOptions(found) => self.show_system_options(found),
            Event::Playback(playback) => self.playback_arrived(playback),
            Event::SongsEdited { playlist, result } => self.songs_edited(playlist, result),
            Event::PlaylistEdited {
                playlist,
                edit,
                saved,
            } => self.playlist_edited(&playlist, &edit, saved),
            Event::PlaylistRemoved { playlist, result } => {
                self.playlist_removed(&playlist, result);
            }
            Event::CanUploadCovers(allowed) => self.picture_rights_checked(allowed),
            Event::PictureRead(picture) => self.picture_read(picture),
            Event::PictureUploaded {
                playlist,
                picture,
                result,
            } => self.picture_uploaded(&playlist, &picture, result),
            Event::Home { part, found } => self.home_part_arrived(&part, found),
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
            .or_else(|| self.artist.track(uri))
            .or_else(|| self.search.track(uri))
            .or_else(playing)
            .or_else(|| self.queue.track(uri))
            .or_else(|| self.home.track(uri))
            .or_else(|| self.discover.track(uri))
            .or_else(|| self.burrow.track(uri))
    }

    /// Finds a playlist, album or artist in any of the loaded lists.
    fn find_card(&self, uri: &str) -> Option<Rc<Card>> {
        self.library
            .card(uri)
            .or_else(|| self.search.card(uri))
            .or_else(|| self.artist.card(uri))
            .or_else(|| self.songs.album(uri))
            .or_else(|| self.discover.card(uri))
    }

    /// Redraws matching songs in every list.
    fn refresh_songs(&self, matches: impl Fn(&str) -> bool) {
        self.songs.rows.refresh(|row| matches(&row.track.uri));
        self.artist.refresh_songs(|track| matches(&track.uri));
        self.search.refresh_songs(|track| matches(&track.uri));
        self.burrow.songs.refresh(|track| matches(&track.uri));
        self.search.offers.refresh(|offer| matches(offer.uri()));
        self.discover.songs.refresh(|track| matches(&track.uri));
        self.home.heard.refresh(|heard| matches(&heard.track.uri));
        self.home
            .activity
            .refresh(|heard| matches(&heard.track.uri));
        self.queue.rows.refresh(|next| matches(&next.track.uri));
        self.show_playing_saved();
    }

    fn cover_arrived(&self, key: CoverKey, picture: Option<Picture>) {
        let url = key.url.clone();
        if picture.is_none() && !self.cover_retry.running() {
            self.retry_covers_later();
        }
        self.shared.store_cover(key, picture);
        self.refresh_covers(|other| other == Some(url.as_str()));
        self.show_edit_picture();
    }

    fn retry_covers_later(&self) {
        let ui = self.myself.clone();
        self.cover_retry
            .start(TimerMode::SingleShot, COVER_RETRY, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.cover_retry.stop();
                    ui.shared.forget_failed_covers();
                    ui.refresh_covers(|_| true);
                }
            });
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
        self.discover.songs.refresh(|track| of_track(track));
        self.home.heard.refresh(|heard| of_track(&heard.track));
        self.home.activity.refresh(|heard| of_track(&heard.track));
        self.queue.rows.refresh(|next| of_track(&next.track));
        self.dialogs.found.refresh(|track| of_track(track));
        self.artist.refresh_songs(of_track);
        self.search.refresh_songs(of_track);
        self.burrow.songs.refresh(|track| of_track(track));
        let of_card = |card: &Card| matches(card.image_url.as_deref());
        self.library.refresh(of_card);
        self.home.tiles.refresh(of_card);
        self.discover.refresh_cards(of_card);
        self.saving.rows.refresh(|spot| of_card(&spot.card));
        self.search.refresh_cards(of_card);
        self.artist.refresh_cards(of_card);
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

/// Returns the share of Soloist that has downloaded, or -1 if unknown.
fn progress(status: &SoloistStatus) -> f32 {
    match status {
        SoloistStatus::Installing {
            received_bytes,
            total_bytes: Some(total @ 1..),
        } => (*received_bytes as f64 / *total as f64) as f32,
        _ => -1.0,
    }
}

fn needs_the_user(stage: SoloistStage) -> bool {
    !matches!(
        stage,
        SoloistStage::Checking | SoloistStage::Starting | SoloistStage::Ready
    )
}
