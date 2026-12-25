//! Tests reordering, menus, the library's order and playlist pictures.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use spowify_core::PlaylistLayout;
use spowify_core::spotify::{PlaylistCover, PlaylistEdit, PlaylistSettings, Profile};

use super::*;
use crate::backend::SongEdit;
use crate::frame::WindowInput;
use crate::{Clipboard, Drag, Menu, MenuAction, Origin, Sort, Toast};

fn failure() -> AppError {
    AppError::new(ErrorKind::Network, "Couldn't reach Spotify.")
}

impl Harness {
    /// Returns the edits of songs that were sent.
    fn edits(&self) -> Vec<SongEdit> {
        let edits = self.sent().into_iter().filter_map(|request| match request {
            Request::EditSongs { edit, .. } => Some(edit),
            _ => None,
        });
        edits.collect()
    }

    fn edited(&self, result: Result<u32, AppError>) {
        self.ui.event(Event::SongsEdited {
            playlist: "p0".into(),
            result,
        });
    }

    fn shift(&self, index: i32, by: i32) {
        self.window.global::<Songs>().invoke_shift(index, by);
    }

    fn actions(&self) -> Vec<MenuAction> {
        let entries = self.window.global::<Menu>().get_entries();
        entries.iter().map(|entry| entry.action).collect()
    }

    /// Picks an entry of the open menu.
    fn pick(&self, action: MenuAction) {
        self.settle();
        let entries = self.window.global::<Menu>().get_entries();
        let entry = entries.iter().find(|entry| entry.action == action);
        let entry = entry.unwrap_or_else(|| panic!("the menu has no {action:?}"));
        self.element(&entry.text).invoke_accessible_default_action();
        self.settle();
    }

    fn ask_song(&self, row: u32) {
        let uri = track_row(row).track.uri;
        let menu = self.window.global::<Menu>();
        menu.invoke_ask_song(uri.into(), row.cast_signed(), Origin::Page);
    }

    fn ask_playlist(&self, n: u32) {
        let menu = self.window.global::<Menu>();
        menu.invoke_ask_item(playlist(n).uri.into());
    }

    fn toast(&self) -> String {
        self.window.global::<Toast>().get_text().into()
    }

    fn library_names(&self) -> Vec<String> {
        let rows = self.window.global::<Library>().get_rows();
        rows.iter().map(|row| row.name.into()).collect()
    }

    fn library_row(&self, n: u32) -> ElementHandle {
        self.element_starting(&format!("{}, ", playlist(n).name))
    }
}

fn names(songs: &[u32]) -> Vec<String> {
    songs.iter().map(|n| track_row(*n).track.name).collect()
}

fn playlist_names(playlists: &[u32]) -> Vec<String> {
    playlists.iter().map(|n| playlist(*n).name).collect()
}

/// Returns a place in the upper part of an element.
fn top_of(element: &ElementHandle) -> LogicalPosition {
    let at = centre(element);
    LogicalPosition::new(at.x, element.absolute_position().y + 4.0)
}

#[test]
fn a_song_can_be_dragged_to_a_new_place_in_its_playlist() {
    let app = harness();
    app.load_playlist(5);
    let drag = app.window.global::<Drag>();

    let to = top_of(&app.song(3));
    app.drag(centre(&app.song(0)), to);
    assert_eq!(drag.get_song_line(), 3);
    app.drop_at(to);

    assert_eq!(app.titles(), names(&[1, 2, 0, 3, 4]));
    let edits = app.edits();
    let [SongEdit::Move(change)] = &edits[..] else {
        panic!("one move");
    };
    assert_eq!((change.first, change.insert_before), (0, 3));
    app.edited(Ok(0));
    assert_eq!(app.titles(), names(&[1, 2, 0, 3, 4]));

    // The list has the keyboard again, on the moved song.
    app.press(Key::DownArrow);
    assert_eq!(app.window.global::<Songs>().get_selected(), 3);
}

#[test]
fn a_drag_that_leaves_the_row_at_once_still_starts() {
    let app = harness();
    app.load_playlist(5);
    let row = app.song(1);
    let edge = LogicalPosition::new(centre(&row).x, row.absolute_position().y + 1.0);
    let window = app.window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position: edge });
    app.settle();

    window.dispatch_event(WindowEvent::PointerPressed {
        position: edge,
        button: PointerEventButton::Left,
    });
    let away = LogicalPosition::new(edge.x, edge.y - 60.0);
    window.dispatch_event(WindowEvent::PointerMoved { position: away });
    app.settle();

    assert!(app.window.global::<Burrow>().get_dragging());
    assert_eq!(
        app.window.global::<Burrow>().get_dragged().title,
        track_row(1).track.name.as_str()
    );
    app.drop_at(away);
}

#[test]
fn changes_go_out_one_by_one_and_a_failure_undoes_them() {
    let app = harness();
    app.load_playlist(5);

    app.shift(0, 1);
    app.shift(1, 1);
    app.window.global::<Songs>().invoke_shift(4, 1);
    assert_eq!(app.titles(), names(&[1, 2, 0, 3, 4]));
    assert_eq!(app.edits().len(), 1);
    app.edited(Ok(0));
    assert_eq!(app.edits().len(), 1);

    app.edited(Err(failure()));

    assert_eq!(app.titles(), names(&[1, 0, 2, 3, 4]));
    assert!(app.error().contains("undone"));
    // Nothing can move until the playlist has loaded again.
    assert!(!app.window.global::<Songs>().get_can_move());
    app.shift(0, 1);
    assert_eq!(app.titles(), names(&[1, 0, 2, 3, 4]));
    let requests = app.sent();
    let [Request::Playlist { epoch, .. }] = requests[..] else {
        panic!("the playlist loads again");
    };
    app.playlist_arrives(epoch, detail(playlist(0), 5));
    app.wait(300);
    assert_eq!(app.titles(), names(&[0, 1, 2, 3, 4]));
    assert!(app.window.global::<Songs>().get_can_move());
}

#[test]
fn songs_only_move_in_playlist_order_and_without_a_search() {
    let app = harness();
    app.load_playlist(5);
    let page = app.window.global::<Songs>();
    assert!(page.get_can_move());

    page.invoke_pick_order(Order::Title);
    assert!(!page.get_can_move());
    page.invoke_pick_order(Order::Playlist);
    page.invoke_search("a".into());
    assert!(!page.get_can_move());

    app.load_songs();
    assert!(!page.get_can_move(), "Liked songs have a fixed order");
}

#[test]
fn removing_one_copy_leaves_the_others() {
    let app = harness();
    app.load_library();
    app.open(&playlist(0).uri);
    let mut twice = detail(playlist(0), 4);
    let songs = &mut twice.tracks.as_mut().expect("songs").items;
    songs[3].track = songs[1].track.clone();
    app.playlist_arrives(app.epoch(), twice);
    app.wait(300);
    app.sent();
    let uri = track_row(1).track.uri;

    let menu = app.window.global::<Menu>();
    menu.invoke_ask_song((&uri).into(), 3, Origin::Page);
    app.pick(MenuAction::RemoveSong);

    assert_eq!(app.titles(), names(&[0, 1, 2]));
    let edits = app.edits();
    let [
        SongEdit::Remove {
            uri: removed,
            position: 3,
            copies: Some(2),
        },
    ] = &edits[..]
    else {
        panic!("one removal");
    };
    assert_eq!(*removed, uri);

    app.edited(Err(failure()));
    assert_eq!(app.titles(), names(&[0, 1, 2, 1]));
}

#[test]
fn the_number_of_copies_is_unknown_until_everything_has_loaded() {
    let app = harness();
    app.load_library();
    app.open(&playlist(0).uri);
    let mut long = detail(playlist(0), 40);
    let songs = long.tracks.as_mut().expect("songs");
    songs.total = 80;
    songs.next_offset = Some(40);
    app.playlist_arrives(app.epoch(), long);
    app.wait(300);
    app.sent();

    app.ask_song(2);
    app.pick(MenuAction::RemoveSong);

    let edits = app.edits();
    assert!(matches!(edits[..], [SongEdit::Remove { copies: None, .. }]));
    // The next page waits, because its start has moved.
    app.window.global::<Songs>().invoke_need_more();
    assert!(app.sent().is_empty());
    app.edited(Ok(0));
    assert!(matches!(
        app.sent()[..],
        [Request::Songs { offset: 39, .. }]
    ));
}

#[test]
fn a_song_dropped_on_a_playlist_is_added_to_it() {
    let app = harness();
    app.load_playlist(5);

    let to = centre(&app.library_row(1));
    app.drag(centre(&app.song(2)), to);
    assert_eq!(app.window.global::<Drag>().get_library_target(), 2);
    app.drop_at(to);
    assert!(matches!(
        &app.sent()[..],
        [Request::Place { playlist, inside: true, anyway: false, .. }] if playlist == "p1"
    ));

    // The third playlist belongs to someone else.
    let to = centre(&app.library_row(2));
    app.drag(centre(&app.song(2)), to);
    assert_eq!(app.window.global::<Drag>().get_library_target(), -1);
    app.drop_at(to);
    assert!(app.sent().is_empty());
}

#[test]
fn the_menu_of_a_playlist_only_offers_what_is_allowed() {
    let app = harness();
    app.load_library();

    app.ask_playlist(0);
    let own = app.actions();
    assert!(own.contains(&MenuAction::Picture) && own.contains(&MenuAction::LetOthersAdd));
    assert!(
        !own.contains(&MenuAction::MakePrivate),
        "it is already private"
    );
    assert!(own.contains(&MenuAction::RemovePlaylist));
    assert!(!own.contains(&MenuAction::MoveUp), "it is the first one");

    app.ask_playlist(2);
    let other = app.actions();
    for action in [
        MenuAction::Picture,
        MenuAction::Details,
        MenuAction::MakePrivate,
        MenuAction::LetOthersAdd,
    ] {
        assert!(!other.contains(&action), "{action:?}");
    }
    assert!(other.contains(&MenuAction::CopyLink));

    app.pick(MenuAction::CopyLink);
    let clipboard = app.window.global::<Clipboard>();
    assert_eq!(clipboard.get_text(), "https://open.spotify.com/playlist/p2");
    assert_eq!(app.toast(), "Link copied");
}

#[test]
fn the_page_menu_leaves_playing_and_moving_to_the_library() {
    let app = harness();
    app.load_playlist(3);
    app.window.global::<Menu>().invoke_ask_page();
    let actions = app.actions();
    for action in [
        MenuAction::Play,
        MenuAction::Pause,
        MenuAction::Pin,
        MenuAction::MoveUp,
        MenuAction::MoveDown,
    ] {
        assert!(!actions.contains(&action), "{action:?}");
    }
    assert!(actions.contains(&MenuAction::Details) && actions.contains(&MenuAction::Reload));

    let entries = app.window.global::<Menu>().get_entries();
    let separated: Vec<_> = entries
        .iter()
        .filter(|entry| entry.separated)
        .map(|entry| entry.action)
        .collect();
    assert_eq!(
        separated,
        [
            MenuAction::LetOthersAdd,
            MenuAction::CopyLink,
            MenuAction::RemovePlaylist
        ]
    );
}

#[test]
fn share_copies_the_link_of_the_open_playlist() {
    let app = harness();
    app.load_playlist(3);

    app.window.global::<Songs>().invoke_share();

    let clipboard = app.window.global::<Clipboard>();
    assert_eq!(clipboard.get_text(), "https://open.spotify.com/playlist/p0");
    assert_eq!(app.toast(), "Link copied");
}

#[test]
fn a_public_playlist_can_only_be_made_private() {
    let app = harness();
    app.load_library();
    let private = PlaylistEdit {
        public: Some(false),
        ..PlaylistEdit::default()
    };
    let answer = |is_public| Event::PlaylistEdited {
        playlist: "p0".into(),
        edit: private.clone(),
        saved: Ok(Some(PlaylistSettings {
            name: playlist(0).name,
            description: String::new(),
            public: is_public,
            collaborative: false,
        })),
    };
    app.ui.event(answer(true));

    app.ask_playlist(0);
    app.settle();
    app.sent();
    app.pick(MenuAction::MakePrivate);
    assert!(matches!(
        &app.sent()[..],
        [Request::EditPlaylist { playlist, edit }] if playlist == "p0" && *edit == private
    ));
    app.ui.event(answer(true));
    assert!(app.error().contains("still public"), "{}", app.error());

    app.ui.event(answer(false));
    assert!(app.toast().contains("now private"));
    app.ask_playlist(0);
    assert!(!app.actions().contains(&MenuAction::MakePrivate));
}

#[test]
fn removing_a_playlist_asks_first_and_leaves_its_page() {
    let app = harness();
    app.load_playlist(3);
    app.window.global::<Menu>().invoke_ask_page();
    app.pick(MenuAction::RemovePlaylist);
    let dialogs = app.window.global::<Dialogs>();
    assert_eq!(dialogs.get_kind(), DialogKind::Remove);
    assert!(app.sent().is_empty());

    dialogs.invoke_remove();
    let sent = app.sent();
    assert!(matches!(&sent[..], [Request::RemovePlaylist(id)] if id == "p0"));
    app.ui.event(Event::PlaylistRemoved {
        playlist: "p0".into(),
        result: Err(failure()),
    });
    assert!(!dialogs.get_error().is_empty());
    assert_eq!(app.library_names().len(), 7);

    app.ui.event(Event::PlaylistRemoved {
        playlist: "p0".into(),
        result: Ok(()),
    });
    assert_eq!(app.library_names().len(), 6);
    assert_eq!(app.page(), crate::Page::Home);
}

#[test]
fn a_menu_of_a_song_leads_to_its_places() {
    let app = harness();
    app.load_playlist(3);
    app.click(&app.song(1));
    app.press(Key::Menu);
    app.settle();
    app.element("Go to artist");

    app.ask_song(1);
    app.pick(MenuAction::AddToPlaylist);
    assert_eq!(
        app.window.global::<Saving>().get_title(),
        track_row(1).track.name.as_str()
    );
    app.ask_song(1);
    app.pick(MenuAction::Album);
    assert_eq!(app.page(), crate::Page::Songs);
    assert!(app.window.global::<Songs>().get_is_album());

    // Songs of an album can't be removed or moved.
    app.ui.player(playing(PlaybackStatus::Paused));
    let menu = app.window.global::<Menu>();
    menu.invoke_ask_song(track_row(2).track.uri.into(), 0, Origin::Page);
    let actions = app.actions();
    assert!(!actions.contains(&MenuAction::RemoveSong));
    assert!(!actions.contains(&MenuAction::MoveDown));
}

#[test]
fn playlists_can_be_pinned_and_dragged_into_a_new_order() {
    let app = harness();
    app.load_library();
    let expect = |playlists: &[u32]| {
        let mut expected = vec!["Liked songs".to_owned()];
        expected.extend(playlist_names(playlists));
        assert_eq!(app.library_names(), expected);
    };

    app.ask_playlist(3);
    app.pick(MenuAction::Pin);
    expect(&[3, 0, 1, 2, 4, 5]);
    assert!(app.toast().contains("only exist in Spowify"));
    let commands = app.commands();
    assert!(matches!(
        &commands[..],
        [Command::SavePlaylistLayout(layout), Command::SavePreferences(_)]
            if layout.pinned == ["p3"]
    ));

    let to = top_of(&app.library_row(1));
    app.drag(centre(&app.library_row(5)), to);
    assert_eq!(app.window.global::<Drag>().get_library_line(), 3);
    app.drop_at(to);
    expect(&[3, 0, 5, 1, 2, 4]);
    let library = app.window.global::<Library>();
    assert_eq!(library.get_sort(), Sort::Own);
    // Dropping a playlist doesn't open it.
    assert_eq!(app.page(), crate::Page::Home);

    // The explanation only shows once.
    app.window.global::<Toast>().invoke_dismiss();
    library.invoke_shift(2, 1);
    expect(&[3, 5, 0, 1, 2, 4]);
    assert_eq!(app.toast(), "");

    library.invoke_pick_sort(Sort::Spotify);
    expect(&[3, 0, 1, 2, 4, 5]);
}

#[test]
fn a_saved_order_comes_back_and_new_playlists_come_first() {
    let app = harness();
    app.ui.apply_preferences(Preferences {
        own_order: true,
        ..Preferences::default()
    });
    app.ui.apply_layout(PlaylistLayout {
        pinned: vec!["p2".into()],
        order: vec!["p2".into(), "p4".into(), "p0".into(), "p5".into()],
    });

    app.load_library();

    let mut expected = vec!["Liked songs".to_owned()];
    expected.extend(playlist_names(&[2, 1, 3, 4, 0, 5]));
    assert_eq!(app.library_names(), expected);
}

fn picture() -> PlaylistCover {
    let runtime = Runtime::new().expect("runtime");
    let file = mock::png(300, 200, [200, 40, 90]);
    let picture = runtime.block_on(PlaylistCover::from_picture(file));
    picture.expect("a picture")
}

fn red(image: &slint::Image) -> bool {
    let Some(pixels) = image.to_rgba8() else {
        return false;
    };
    let pixel = pixels.as_slice()[pixels.as_slice().len() / 2];
    pixel.r > 150 && pixel.g < 90
}

impl Harness {
    /// Opens the details of the open playlist and chooses a picture for it.
    fn pick_picture(&self) {
        self.window.global::<Songs>().invoke_change_picture();
        self.ui.file_chosen(PathBuf::from("cat.png"));
        self.ui.event(Event::PictureRead(Ok(picture())));
        self.settle();
    }

    /// Stands in for the file dialog and counts how often it is asked for.
    fn count_file_dialogs(&self) -> Rc<Cell<u32>> {
        let asked: Rc<Cell<u32>> = Rc::default();
        let count = Rc::clone(&asked);
        let dialogs = self.window.global::<Dialogs>();
        dialogs.on_choose_picture(move || count.set(count.get() + 1));
        asked
    }
}

#[test]
fn a_new_picture_is_only_a_preview_until_save() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    let asked = app.count_file_dialogs();
    app.window.global::<Songs>().invoke_change_picture();
    assert_eq!(dialogs.get_kind(), DialogKind::Details);
    assert_eq!(asked.get(), 1);

    app.ui.file_chosen(PathBuf::from("cat.png"));
    assert!(matches!(app.sent()[..], [Request::ReadPicture(_)]));
    let broken = AppError::new(ErrorKind::InvalidInput, "That file isn't a picture.");
    app.ui.event(Event::PictureRead(Err(broken)));
    assert_eq!(dialogs.get_error(), "That file isn't a picture.");

    app.ui.file_chosen(PathBuf::from("cat.png"));
    app.ui.event(Event::PictureRead(Ok(picture())));
    assert_eq!(dialogs.get_error(), "");
    assert_eq!(dialogs.get_kind(), DialogKind::Details);
    assert!(red(&dialogs.get_picture()));
    assert!(!red(&app.window.global::<Songs>().get_cover()));
    assert!(matches!(app.sent()[..], [Request::ReadPicture(_)]));

    // Closing the dialog drops the picture.
    dialogs.invoke_closed();
    app.window
        .global::<Dialogs>()
        .invoke_open(DialogKind::Details);
    assert!(!red(&dialogs.get_picture()));
}

#[test]
fn clicking_the_picture_asks_for_a_file_straight_away() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    let asked = app.count_file_dialogs();
    dialogs.invoke_open(DialogKind::Details);
    app.settle();

    app.element("Choose a picture")
        .invoke_accessible_default_action();
    app.settle();

    assert_eq!(asked.get(), 1);
    assert_eq!(dialogs.get_kind(), DialogKind::Details);
}

#[test]
fn save_asks_for_permission_and_then_sends_what_changed() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    app.pick_picture();
    app.sent();

    dialogs.invoke_submit("New name".into(), "".into());
    assert!(matches!(app.sent()[..], [Request::CanUploadCovers]));
    app.ui.event(Event::CanUploadCovers(Ok(false)));
    assert_eq!(dialogs.get_kind(), DialogKind::PictureSignIn);
    dialogs.invoke_sign_in_again();
    assert!(matches!(app.commands()[..], [Command::SignIn]));
    app.ui.event(Event::SignInEnded(Ok(())));
    assert!(matches!(app.sent()[..], [Request::CanUploadCovers]));
    app.ui.event(Event::CanUploadCovers(Ok(true)));

    let sent = app.sent();
    assert!(matches!(
        &sent[..],
        [
            Request::UpdatePlaylist { name, .. },
            Request::UploadPicture { playlist, .. },
        ] if name == "New name" && playlist == "p0"
    ));
    app.ui.event(Event::PlaylistUpdated {
        playlist: "p0".into(),
        name: "New name".into(),
        description: String::new(),
        result: Ok(()),
    });
    app.ui.event(Event::PictureUploaded {
        playlist: "p0".into(),
        picture: picture(),
        result: Err(failure()),
    });
    assert!(dialogs.get_error().contains("but the picture wasn't"));
    assert_eq!(app.library_names()[1], "New name");

    // Only the picture is left to save.
    dialogs.invoke_submit("New name".into(), "".into());
    assert!(matches!(app.sent()[..], [Request::CanUploadCovers]));
    app.ui.event(Event::CanUploadCovers(Ok(true)));
    assert!(matches!(app.sent()[..], [Request::UploadPicture { .. }]));
    let finished = dialogs.get_finished();
    app.ui.event(Event::PictureUploaded {
        playlist: "p0".into(),
        picture: picture(),
        result: Ok(()),
    });
    assert_eq!(dialogs.get_finished(), finished + 1);
    assert_eq!(app.toast(), "Picture changed");
    assert!(red(&app.window.global::<Songs>().get_cover()));
}

#[test]
fn declining_the_permission_keeps_the_dialog_as_it_was() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    app.pick_picture();
    app.sent();
    dialogs.set_name("Typed".into());
    dialogs.invoke_submit("Typed".into(), "".into());
    app.ui.event(Event::CanUploadCovers(Ok(false)));

    dialogs.invoke_back();

    assert_eq!(dialogs.get_kind(), DialogKind::Details);
    assert_eq!(dialogs.get_name(), "Typed");
    assert!(red(&dialogs.get_picture()));
    assert!(!dialogs.get_busy());
    let sent = app.sent();
    assert!(matches!(sent[..], [Request::CanUploadCovers]));
}

#[test]
fn a_sign_in_that_fails_keeps_the_details_as_typed() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    app.pick_picture();
    dialogs.set_name("Typed".into());
    dialogs.invoke_submit("Typed".into(), "".into());
    app.ui.event(Event::CanUploadCovers(Ok(false)));
    dialogs.invoke_sign_in_again();
    app.sent();

    let declined = AppError::new(ErrorKind::InvalidInput, "Sign-in was cancelled.");
    app.ui.event(Event::SignInEnded(Err(declined)));

    assert!(dialogs.get_error().contains("Nothing was saved"));
    assert_eq!(dialogs.get_name(), "Typed");
    assert!(red(&dialogs.get_picture()));
    assert!(app.sent().is_empty());
}

#[test]
fn files_dropped_on_the_dialog_are_checked() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    let drop = |name: &str| {
        let file = PathBuf::from(name);
        app.ui.window_input(WindowInput::FileDropped(file));
    };
    app.ui.window_input(WindowInput::FileOver);
    assert!(!dialogs.get_file_over());
    drop("cat.png");
    app.wait(100);
    assert!(app.sent().is_empty(), "no dialog takes files");

    dialogs.invoke_open(DialogKind::Details);
    app.ui.window_input(WindowInput::FileOver);
    assert!(dialogs.get_file_over());
    app.ui.window_input(WindowInput::FileLeft);
    assert!(!dialogs.get_file_over());

    drop("cat.png");
    drop("dog.png");
    app.wait(100);
    assert!(app.sent().is_empty());
    assert_eq!(dialogs.get_error(), "Drop one picture at a time.");

    drop("cat.png");
    app.wait(100);
    assert!(matches!(app.sent()[..], [Request::ReadPicture(_)]));
    app.ui.event(Event::PictureRead(Ok(picture())));
    assert_eq!(dialogs.get_kind(), DialogKind::Details);
    assert!(red(&dialogs.get_picture()));
}

#[test]
fn a_late_picture_is_ignored_after_the_dialog_closed() {
    let app = harness();
    app.load_playlist(3);
    let dialogs = app.window.global::<Dialogs>();
    app.window.global::<Songs>().invoke_change_picture();
    dialogs.invoke_closed();

    app.ui.event(Event::PictureRead(Ok(picture())));

    assert!(!red(&dialogs.get_picture()));
    assert!(app.sent().is_empty());
}

#[test]
fn the_owner_opens_in_spotify() {
    let app = harness();
    app.load_playlist(3);
    app.window.global::<Songs>().invoke_open_owner();
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::OpenInSpotify(uri)] if uri.starts_with("spotify:user:"))
    );
}

/// Returns the users whose profiles were asked for.
fn profiles_asked(app: &Harness) -> Vec<String> {
    let requests = app.sent().into_iter();
    requests
        .filter_map(|request| match request {
            Request::UserProfile(id) => Some(id),
            _ => None,
        })
        .collect()
}

fn profile_of(user: &str) -> Event {
    let url = format!("https://covers.invalid/{user}");
    Event::UserProfile {
        id: user.into(),
        found: Some(Arc::new(Profile {
            id: user.into(),
            name: user.into(),
            image_url: Some(url),
        })),
    }
}

fn picture_arrives(app: &Harness, user: &str) {
    let side = app.window.global::<Theme>().get_control_height() as u32;
    app.ui.event(Event::Cover {
        key: CoverKey {
            url: format!("https://covers.invalid/{user}"),
            side,
            shape: Shape::Square,
        },
        picture: Some(crate::covers::Picture::from(crate::covers::Pixels::new(
            side, side,
        ))),
    });
}

#[test]
fn another_owner_shows_their_picture_once_it_is_known() {
    let app = harness();
    app.load_library();
    let page = app.window.global::<Songs>();
    let width = || page.get_owner_picture().size().width;
    app.open(&playlist(2).uri);
    assert_eq!(profiles_asked(&app), ["sana"]);
    assert_eq!(width(), 0);
    assert_eq!(page.get_owner_initial(), "S");

    app.ui.event(profile_of("sana"));
    picture_arrives(&app, "sana");
    assert!(width() > 0);

    app.open(&playlist(5).uri);
    assert_eq!(profiles_asked(&app), ["theo"]);
    assert_eq!(width(), 0, "another owner");
    // A late answer for the last playlist's owner.
    app.ui.event(profile_of("sana"));
    assert_eq!(width(), 0);
    app.ui.event(Event::UserProfile {
        id: "theo".into(),
        found: None,
    });
    assert_eq!(width(), 0);
    assert_eq!(page.get_owner_initial(), "T");
    assert!(profiles_asked(&app).is_empty(), "not again and again");

    app.open(&playlist(2).uri);
    assert!(width() > 0);
    assert!(profiles_asked(&app).is_empty(), "already known");
    app.open(&playlist(5).uri);
    assert_eq!(profiles_asked(&app), ["theo"], "tried once more");
}

#[test]
fn the_users_own_playlists_ask_for_no_profile() {
    let app = harness();
    app.load_library();
    app.ui.event(Event::Profile(Ok(Profile {
        id: "robin".into(),
        name: "Robin".into(),
        image_url: None,
    })));

    app.open(&playlist(0).uri);

    assert!(profiles_asked(&app).is_empty());
}
