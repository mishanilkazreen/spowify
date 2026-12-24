//! Handles dragging songs and playlists to a new place.

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;
use spowify_core::model::Track;
use spowify_core::spotify::Card;

use super::Ui;
use crate::{AppWindow, Burrow, Drag, Origin, SongRow, links};

enum Dragged {
    Song(Rc<Track>),
    Playlist(Rc<Card>),
}

#[derive(Default)]
pub struct DragState {
    dragged: RefCell<Option<Dragged>>,
}

/// Where the pointer let go. Rows are `None` away from the lists.
struct Landing {
    in_burrow: bool,
    song_row: Option<usize>,
    from: Option<usize>,
    library_row: Option<i32>,
    library_line: Option<usize>,
}

impl Ui {
    pub(super) fn connect_dragging(self: &Rc<Self>, window: &AppWindow) {
        let drag = window.global::<Drag>();
        drag.on_start(self.on(|ui| ui.start_drag()));
        drag.on_drop(self.on(|ui| {
            let landing = ui.window.upgrade().map(|window| landing(&window));
            let dragged = ui.end_drag();
            if let (Some(dragged), Some(landing)) = (dragged, landing) {
                ui.land(dragged, &landing);
            }
        }));
        drag.on_cancel(self.on(|ui| ui.cancel_drag()));
    }

    fn start_drag(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let drag = window.global::<Drag>();
        let uri = drag.get_ready();
        let origin = drag.get_ready_origin();
        drag.set_from(drag.get_ready_index());
        drag.set_origin(origin);

        let burrow = window.global::<Burrow>();
        if origin == Origin::Library {
            let Some(card) = self.library.card(&uri) else {
                return;
            };
            burrow.set_dragged(SongRow {
                title: (&card.name).into(),
                artist: self.shared.card_detail(&card).into(),
                cover: self.shared.card_art(&card, |sizes| sizes.row).image,
                ..SongRow::default()
            });
            self.drag.dragged.replace(Some(Dragged::Playlist(card)));
            drag.set_playlist(true);
            return;
        }
        let Some(track) = self.find_track(&uri).map(Rc::new) else {
            return;
        };
        burrow.set_dragged(self.shared.song_row(&track, String::new()));
        burrow.set_duplicate(self.burrow.holds(&uri));
        self.drag.dragged.replace(Some(Dragged::Song(track)));
        burrow.set_dragging(true);
    }

    pub(super) fn cancel_drag(&self) {
        self.end_drag();
    }

    fn end_drag(&self) -> Option<Dragged> {
        self.with_window(|window| {
            window.global::<Drag>().set_playlist(false);
            window.global::<Burrow>().set_dragging(false);
        });
        self.drag.dragged.take()
    }

    fn land(&self, dragged: Dragged, landing: &Landing) {
        match dragged {
            Dragged::Playlist(card) => {
                if let Some(line) = landing.library_line {
                    self.drop_playlist(&card.id, line);
                }
            }
            Dragged::Song(track) if landing.in_burrow => self.put_in_burrow(track),
            Dragged::Song(track) => {
                if let (Some(from), Some(to)) = (landing.from, landing.song_row) {
                    self.move_song(from, to);
                } else if let Some(row) = landing.library_row {
                    self.drop_on_library(&track, row);
                }
            }
        }
    }

    /// Adds a song to the playlist in a row of the library, or to Liked songs.
    fn drop_on_library(&self, track: &Track, row: i32) {
        let Some(card) = self.library.rows.get(row) else {
            return;
        };
        if !links::is_song(&track.uri) {
            return self.show_error("Spotify only lets its own songs into playlists from here.");
        }
        if card.uri == links::LIKED {
            self.set_saved(track.uri.clone(), true);
        } else {
            self.send_place(card.id.clone(), track.uri.clone(), true, false);
        }
    }
}

fn landing(window: &AppWindow) -> Landing {
    let drag = window.global::<Drag>();
    let row = |row: i32| usize::try_from(row).ok();
    Landing {
        in_burrow: window.global::<Burrow>().get_over(),
        song_row: row(drag.get_song_line()),
        from: row(drag.get_from()),
        library_row: Some(drag.get_library_target()).filter(|row| *row >= 0),
        library_line: row(drag.get_library_line()),
    }
}
