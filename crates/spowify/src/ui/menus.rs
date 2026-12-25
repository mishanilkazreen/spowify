//! Handles the menus for songs, playlists, albums and artists.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use spowify_core::error::Result;
use spowify_core::model::Track;
use spowify_core::spotify::{Card, PlaylistEdit, PlaylistSettings};

use super::{Place, Ui};
use crate::controller::{Request, Source};
use crate::{
    AppWindow, Area, Clipboard, DialogKind, Menu, MenuAction, MenuEntry, Origin, Saving, links,
};

/// What the menu is open for.
enum Target {
    /// Holds the URI of a playlist, album or artist.
    Item(String),
    Song {
        track: Box<Track>,
        row: i32,
        origin: Origin,
    },
}

#[derive(Default)]
pub struct MenuState {
    target: RefCell<Option<Target>>,
    actions: RefCell<Vec<MenuAction>>,
}

impl MenuState {
    pub fn clear(&self) {
        self.target.take();
        self.actions.take();
    }
}

type Entries = Vec<(MenuAction, SharedString)>;

/// Returns which group of a playlist's or album's menu an action is in.
fn group(action: MenuAction) -> u8 {
    match action {
        MenuAction::Play | MenuAction::Pause => 0,
        MenuAction::Pin | MenuAction::Unpin | MenuAction::MoveUp | MenuAction::MoveDown => 1,
        MenuAction::Details | MenuAction::Picture | MenuAction::Like | MenuAction::Unlike => 2,
        MenuAction::MakePrivate | MenuAction::LetOthersAdd | MenuAction::StopOthersAdding => 3,
        MenuAction::RemovePlaylist => 5,
        _ => 4,
    }
}

impl Ui {
    pub(super) fn connect_menus(self: &Rc<Self>, window: &AppWindow) {
        let menu = window.global::<Menu>();
        menu.on_ask_item(self.on_value(|ui, uri: SharedString| {
            let entries = ui.item_entries(&uri);
            ui.open_menu(Target::Item(uri.into()), entries);
        }));
        menu.on_ask_page(self.on(|ui| ui.open_page_menu()));
        let ui = Rc::clone(self);
        menu.on_ask_song(move |uri, row, origin| ui.open_song_menu(&uri, row, origin));
        menu.on_pick(self.on_index(|ui, index| {
            let action = usize::try_from(index)
                .ok()
                .and_then(|index| ui.menu.actions.borrow().get(index).copied());
            if let (Some(action), Some(target)) = (action, ui.menu.target.take()) {
                match target {
                    Target::Item(uri) => ui.do_with_item(action, &uri),
                    Target::Song { track, row, origin } => {
                        ui.do_with_song(action, &track, row, origin);
                    }
                }
            }
        }));
    }

    fn open_menu(&self, target: Target, entries: Entries) {
        if entries.is_empty() {
            return;
        }
        self.menu.target.replace(Some(target));
        let actions = entries.iter().map(|(action, _)| *action);
        self.menu.actions.replace(actions.collect());
        let is_grouped = matches!(self.menu.target.borrow().as_ref(), Some(Target::Item(_)));
        let (mut lines, mut above) = (0, None);
        let entries: Vec<_> = entries
            .into_iter()
            .map(|(action, text)| {
                let separated = is_grouped
                    && above
                        .replace(group(action))
                        .is_some_and(|g| g != group(action));
                lines += i32::from(separated);
                MenuEntry {
                    action,
                    text,
                    separated,
                    lines,
                }
            })
            .collect();
        self.with_window(|window| {
            let menu = window.global::<Menu>();
            menu.set_lines(lines);
            menu.set_entries(ModelRc::new(VecModel::from(entries)));
            menu.set_opened(menu.get_opened() + 1);
        });
    }

    fn open_page_menu(&self) {
        let uri = self.songs.uri();
        let mut entries = self.item_entries(&uri);
        // These are about the library, so only its own menu has them.
        entries.retain(|(action, _)| group(*action) > 1);
        let can_reload = !matches!(self.songs.source(), Some(Source::LikedBy(_)));
        if can_reload && self.songs.list.borrow().edits.is_empty() {
            entries.push((MenuAction::Reload, "Refresh".into()));
        }
        entries.sort_by_key(|(action, _)| group(*action));
        self.open_menu(Target::Item(uri), entries);
    }

    /// Lists what can be done with a playlist, album or artist.
    fn item_entries(&self, uri: &str) -> Entries {
        let is_open = uri == self.songs.uri();
        if links::is_own_list(uri) && !is_open {
            // Only the page knows the songs, because Spotify can't play Liked songs as a whole.
            return Vec::new();
        }
        let mut entries = vec![if self.shared.is_playing_from(uri) && self.is_playing() {
            (MenuAction::Pause, "Pause".into())
        } else {
            (MenuAction::Play, "Play".into())
        }];
        if links::is_own_list(uri) {
            return entries;
        }
        if let Some(id) = uri.strip_prefix("spotify:playlist:") {
            self.add_playlist_entries(&mut entries, id);
            return entries;
        }
        let is_artist = uri.starts_with("spotify:artist:");
        let saved = self.shared.saved.borrow().is_liked(uri);
        match (saved, is_artist) {
            (Some(true), true) => entries.push((MenuAction::Unlike, "Unfollow".into())),
            (Some(true), false) => {
                entries.push((MenuAction::Unlike, "Remove from library".into()));
            }
            (Some(false), true) => entries.push((MenuAction::Like, "Follow".into())),
            (Some(false), false) => entries.push((MenuAction::Like, "Save to library".into())),
            (None, _) => {}
        }
        entries.push((MenuAction::CopyLink, "Copy link".into()));
        entries
    }

    fn add_playlist_entries(&self, entries: &mut Entries, id: &str) {
        let mut add = |action, text: &str| entries.push((action, text.into()));
        let in_library = self.library.playlist(id);
        if in_library.is_some() {
            if self.library.is_pinned(id) {
                add(MenuAction::Unpin, "Unpin");
            } else {
                add(MenuAction::Pin, "Pin to the top");
            }
            if self.library.can_shift(id, -1) {
                add(MenuAction::MoveUp, "Move up");
            }
            if self.library.can_shift(id, 1) {
                add(MenuAction::MoveDown, "Move down");
            }
        }
        // Only the owner can change these.
        let owned = in_library.as_ref().filter(|card| card.owned);
        if let Some(about) = owned.and_then(|card| card.playlist.as_ref()) {
            add(MenuAction::Details, "Playlist details");
            add(MenuAction::Picture, "Change picture");
            // Spotify doesn't let apps make a playlist public.
            if about.public {
                add(MenuAction::MakePrivate, "Make private");
            }
            if about.collaborative {
                add(MenuAction::StopOthersAdding, "Stop collaboration");
            } else {
                add(MenuAction::LetOthersAdd, "Allow collaboration");
            }
        }
        add(MenuAction::CopyLink, "Share");
        if in_library.is_some() {
            add(MenuAction::RemovePlaylist, "Remove from library");
        }
    }

    fn do_with_item(&self, action: MenuAction, uri: &str) {
        let id = uri.rsplit(':').next().unwrap_or_default();
        let edit = |edit| {
            self.send(Request::EditPlaylist {
                playlist: id.to_owned(),
                edit,
            });
        };
        match action {
            MenuAction::Play | MenuAction::Pause if uri == self.songs.uri() => self.play_page(),
            MenuAction::Play | MenuAction::Pause => self.play_item(uri),
            MenuAction::Pin => self.pin_playlist(id, true),
            MenuAction::Unpin => self.pin_playlist(id, false),
            MenuAction::MoveUp => self.shift_playlist(id, -1),
            MenuAction::MoveDown => self.shift_playlist(id, 1),
            MenuAction::MakePrivate => edit(PlaylistEdit {
                public: Some(false),
                ..PlaylistEdit::default()
            }),
            MenuAction::LetOthersAdd => edit(PlaylistEdit {
                collaborative: Some(true),
                ..PlaylistEdit::default()
            }),
            MenuAction::StopOthersAdding => edit(PlaylistEdit {
                collaborative: Some(false),
                ..PlaylistEdit::default()
            }),
            MenuAction::Picture => self.change_picture(id),
            MenuAction::Details => self.open_details(id),
            MenuAction::CopyLink => self.copy_link(uri),
            MenuAction::RemovePlaylist => self.ask_to_remove(id),
            MenuAction::Reload => self.reload_songs(),
            MenuAction::Like | MenuAction::Unlike => self.toggle_saved(uri.to_owned()),
            // These are only for songs.
            MenuAction::AddToPlaylist
            | MenuAction::PutInBurrow
            | MenuAction::TakeOutOfBurrow
            | MenuAction::Artist
            | MenuAction::Album
            | MenuAction::RemoveSong => {}
        }
    }

    fn open_song_menu(&self, uri: &str, row: i32, origin: Origin) {
        let Some(track) = self.find_track(uri) else {
            return;
        };
        let mut entries = Entries::new();
        let mut add = |action, text: &str| entries.push((action, text.into()));
        if track.playable {
            let is_current = self.shared.song.borrow().as_deref() == Some(uri);
            if is_current && self.is_playing() {
                add(MenuAction::Pause, "Pause");
            } else {
                add(MenuAction::Play, "Play");
            }
        }
        if links::is_song(uri) {
            if self.shared.saved.borrow().is_liked(uri) == Some(true) {
                add(MenuAction::Unlike, "Remove from Liked songs");
            } else {
                add(MenuAction::Like, "Add to Liked songs");
            }
            add(MenuAction::AddToPlaylist, "Add to playlist");
            if self.burrow.holds(uri) {
                add(MenuAction::TakeOutOfBurrow, "Take out of the Burrow");
            } else {
                add(MenuAction::PutInBurrow, "Put in the Burrow");
            }
        }
        if track.artists.iter().any(|artist| artist.uri.is_some()) {
            add(MenuAction::Artist, "Go to artist");
        }
        if track.album.as_ref().is_some_and(|a| a.uri.is_some()) {
            add(MenuAction::Album, "Go to album");
        }
        if links::is_song(uri) {
            add(MenuAction::CopyLink, "Copy link");
        }
        if origin == Origin::Page {
            let list = self.songs.list.borrow();
            if list.can_move() {
                if row > 0 {
                    add(MenuAction::MoveUp, "Move up");
                }
                if usize::try_from(row).is_ok_and(|row| row + 1 < list.all.len()) {
                    add(MenuAction::MoveDown, "Move down");
                }
            }
            if list.can_edit() && links::is_song(uri) && self.songs.playlist_id().is_some() {
                add(MenuAction::RemoveSong, "Remove from this playlist");
            }
        }
        let track = Box::new(track);
        self.open_menu(Target::Song { track, row, origin }, entries);
    }

    fn do_with_song(&self, action: MenuAction, track: &Track, row: i32, origin: Origin) {
        let uri = &track.uri;
        let row_index = usize::try_from(row).ok();
        match action {
            MenuAction::Pause => self.toggle(),
            MenuAction::Play if self.shared.song.borrow().as_ref() == Some(uri) => self.toggle(),
            MenuAction::Play if origin == Origin::Page => self.play_song(row),
            MenuAction::Play => self.play_in_album(track, None),
            MenuAction::Like | MenuAction::Unlike => {
                self.set_saved(uri.clone(), action == MenuAction::Like);
            }
            MenuAction::AddToPlaylist => self.save_from_menu(track),
            MenuAction::PutInBurrow => self.put_in_burrow(Rc::new(track.clone())),
            MenuAction::TakeOutOfBurrow => self.take_out_of_burrow(std::slice::from_ref(uri)),
            MenuAction::Artist => {
                if let Some(uri) = track.artists.iter().find_map(|a| a.uri.as_deref()) {
                    self.open_item(uri);
                }
            }
            MenuAction::Album => {
                if let Some(uri) = track.album.as_ref().and_then(|a| a.uri.as_deref()) {
                    self.open_item(uri);
                }
            }
            MenuAction::CopyLink => self.copy_link(uri),
            MenuAction::MoveUp | MenuAction::MoveDown => {
                if let Some(row) = row_index {
                    self.shift_song(row, if action == MenuAction::MoveUp { -1 } else { 1 });
                }
            }
            MenuAction::RemoveSong => self.remove_song(row),
            // These are only for playlists.
            MenuAction::Pin
            | MenuAction::Unpin
            | MenuAction::MakePrivate
            | MenuAction::LetOthersAdd
            | MenuAction::StopOthersAdding
            | MenuAction::Picture
            | MenuAction::Details
            | MenuAction::RemovePlaylist
            | MenuAction::Reload => {}
        }
    }

    /// Opens the save popup where the menu was.
    fn save_from_menu(&self, track: &Track) {
        self.with_window(|window| {
            let at = window.global::<Menu>().get_at();
            window.global::<Saving>().set_beside(Area {
                x: at.x,
                y: at.y,
                ..Area::default()
            });
        });
        self.open_save_menu(track.uri.clone(), (&track.name).into());
    }

    pub(super) fn copy_link(&self, uri: &str) {
        let Some(address) = links::web_address(uri) else {
            return;
        };
        self.with_window(|window| {
            let clipboard = window.global::<Clipboard>();
            clipboard.set_text(address.into());
            clipboard.set_copied(clipboard.get_copied() + 1);
        });
        self.toast("Link copied");
    }

    fn ask_to_remove(&self, id: &str) {
        if let Some(card) = self.library.playlist(id) {
            self.open_playlist_dialog(DialogKind::Remove, id, &card.name, "");
        }
    }

    pub(super) fn playlist_removed(&self, id: &str, result: Result<()>) {
        if let Err(error) = result {
            return self.dialog_ended(Some(&error.message));
        }
        let card = self.library.playlist(id);
        self.dialog_ended(None);
        self.drop_from_library(id);
        if *self.places.borrow().current() == Place::Playlist(id.to_owned()) {
            self.open_page(Place::Home);
        }
        if let Some(card) = card {
            self.toast(&format!("Removed {}", card.name));
        }
    }

    /// Shows what Spotify saved, and says so if it differs from what the user chose.
    pub(super) fn playlist_edited(
        &self,
        id: &str,
        edit: &PlaylistEdit,
        saved: Result<Option<PlaylistSettings>>,
    ) {
        let saved = match saved {
            Ok(saved) => saved,
            Err(error) => return self.report(&error),
        };
        let name = self.library.playlist(id).map(|card| card.name.clone());
        let name = name.unwrap_or_default();
        let Some(saved) = saved else {
            return self.toast(&format!("Spotify didn't say whether {name} changed."));
        };
        self.change_playlist(id, |card| show_settings(card, &saved));
        self.show_privacy(id, saved.public);
        let refused = edit.public.is_some_and(|public| public != saved.public)
            || edit
                .collaborative
                .is_some_and(|on| on != saved.collaborative);
        let now = match (saved.public, saved.collaborative) {
            (_, true) => "open for others to add songs",
            (true, false) => "public",
            (false, false) => "private",
        };
        if refused {
            self.show_error(&format!(
                "Spotify didn't accept that. {name} is still {now}."
            ));
        } else {
            self.toast(&format!("{name} is now {now}"));
        }
    }
}

fn show_settings(card: &mut Card, saved: &PlaylistSettings) {
    card.name.clone_from(&saved.name);
    if let Some(about) = &mut card.playlist {
        about.description.clone_from(&saved.description);
        about.public = saved.public;
        about.collaborative = saved.collaborative;
    }
}
