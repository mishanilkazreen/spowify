//! Handles the playlist details dialog and the picture popup over it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, SharedString, Timer};
use spowify_core::error::Result;
use spowify_core::spotify::PlaylistCover;

use super::Ui;
use crate::controller::Request;
use crate::covers::{Shape, decode};
use crate::format::plain_text;
use crate::{AppWindow, DialogKind, Dialogs, PictureStep};

/// The side of the preview in pixels, before screen scaling.
const PREVIEW: f32 = 240.0;
/// How long to wait for the other files of one drop.
const DROP_PAUSE: Duration = Duration::from_millis(50);

/// The playlist whose details are open.
struct Editing {
    playlist: String,
    /// The name and description that Spotify has.
    name: String,
    description: String,
    /// The picture in the popup that hasn't been accepted yet.
    candidate: Option<PlaylistCover>,
    /// The picture to upload on Save.
    picture: Option<PlaylistCover>,
    saving: Option<Saving>,
}

/// A save in progress.
struct Saving {
    name: String,
    description: String,
    /// False while Spotify's permission to change pictures is checked.
    is_sent: bool,
    details: Part,
    picture: Part,
}

/// One of the two requests of a save.
enum Part {
    Unchanged,
    Waiting,
    Saved,
    /// Holds the error's message.
    Failed(String),
}

#[derive(Default)]
pub struct PictureState {
    editing: RefCell<Option<Editing>>,
    dropped: RefCell<Vec<PathBuf>>,
}

impl PictureState {
    pub fn clear(&self) {
        self.editing.take();
        self.dropped.take();
    }
}

impl Ui {
    pub(super) fn connect_picture(self: &Rc<Self>, window: &AppWindow) {
        let dialogs = window.global::<Dialogs>();
        dialogs.on_choose_picture(self.on(|ui| ui.ask_for_file()));
        dialogs.on_use_picture(self.on(|ui| ui.use_picture()));
        dialogs.on_back(self.on(|ui| ui.back_to_details()));
        dialogs.on_sign_in_again(self.on(|ui| {
            ui.with_window(|window| window.global::<Dialogs>().set_busy(true));
            ui.sign_in();
        }));
    }

    pub(super) fn open_details(&self, id: &str) {
        let (name, description) = match self.library.playlist(id) {
            Some(card) => {
                let about = card.playlist.as_ref();
                let description = about.map_or_else(String::new, |a| plain_text(&a.description));
                (card.name.clone(), description)
            }
            None => self.songs.details(),
        };
        self.open_playlist_dialog(DialogKind::Details, id, &name, &description);
        self.picture.editing.replace(Some(Editing {
            playlist: id.to_owned(),
            name,
            description,
            candidate: None,
            picture: None,
            saving: None,
        }));
        self.show_edit_picture();
    }

    /// Opens the details with the picture popup over them.
    pub(super) fn change_picture(&self, id: &str) {
        self.open_details(id);
        self.show_popup(PictureStep::Choosing);
    }

    fn show_popup(&self, step: PictureStep) {
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_step(step);
            dialogs.set_kind(DialogKind::Picture);
        });
    }

    fn is_popup_open(&self) -> bool {
        let mut is_open = false;
        self.with_window(|window| {
            is_open = window.global::<Dialogs>().get_kind() == DialogKind::Picture;
        });
        is_open
    }

    /// Returns from the picture popup, dropping what wasn't accepted.
    fn back_to_details(&self) {
        if let Some(editing) = self.picture.editing.borrow_mut().as_mut() {
            editing.candidate = None;
            editing.saving = None;
        }
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_kind(DialogKind::Details);
            dialogs.set_busy(false);
            dialogs.set_error(SharedString::default());
        });
        self.show_edit_picture();
    }

    fn use_picture(&self) {
        if let Some(editing) = self.picture.editing.borrow_mut().as_mut()
            && let Some(candidate) = editing.candidate.take()
        {
            editing.picture = Some(candidate);
        }
        self.back_to_details();
    }

    /// Shows the picture that the details dialog holds.
    pub(super) fn show_edit_picture(&self) {
        if self.is_popup_open() {
            return;
        }
        let editing = self.picture.editing.borrow();
        let Some(editing) = editing.as_ref() else {
            return;
        };
        match &editing.picture {
            Some(picture) => self.show_preview(picture),
            None => {
                let art = match self.library.playlist(&editing.playlist) {
                    Some(card) => self.shared.card_art(&card, |sizes| sizes.page).image,
                    None => Image::default(),
                };
                self.with_window(|window| window.global::<Dialogs>().set_picture(art));
            }
        }
    }

    fn show_preview(&self, picture: &PlaylistCover) {
        self.with_window(|window| {
            let side = (PREVIEW * window.window().scale_factor()).round() as u32;
            let preview = decode(picture.jpeg(), side, Shape::Square);
            let preview = preview.map_or_else(Image::default, Image::from_rgba8);
            window.global::<Dialogs>().set_picture(preview);
        });
    }

    /// Shows an error in the dialog, or removes the last one.
    fn show_picture_error(&self, message: &str) {
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(false);
            dialogs.set_error(message.into());
        });
    }

    /// Opens the system's file dialog.
    fn ask_for_file(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Choose a picture")
            .add_filter("Pictures", &["jpg", "jpeg", "png"]);
        let parented = window
            .window()
            .with_winit_window(|window| dialog.clone().set_parent(window));
        let picked = parented.unwrap_or(dialog).pick_file();
        let ui = self.myself.clone();
        let waiting = slint::spawn_local(async move {
            let file = picked.await;
            if let (Some(file), Some(ui)) = (file, ui.upgrade()) {
                ui.file_chosen(file.path().to_owned());
            }
        });
        if let Err(error) = waiting {
            tracing::warn!(%error, "could not wait for the file dialog");
        }
    }

    pub(crate) fn file_chosen(&self, path: PathBuf) {
        if self.takes_files() {
            self.show_picture_error("");
            self.with_window(|window| window.global::<Dialogs>().set_busy(true));
            self.send(Request::ReadPicture(path));
        }
    }

    /// Returns whether a dialog that takes a picture is open and idle.
    fn takes_files(&self) -> bool {
        if self.picture.editing.borrow().is_none() {
            return false;
        }
        let mut takes = false;
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            let kind = dialogs.get_kind();
            takes = !dialogs.get_busy()
                && (kind == DialogKind::Details
                    || kind == DialogKind::Picture
                        && dialogs.get_step() != PictureStep::NeedsSignIn);
        });
        takes
    }

    /// Highlights the dialog while a file from another app is held over the window.
    pub(super) fn file_over(&self, is_over: bool) {
        let is_over = is_over && self.takes_files();
        self.with_window(|window| window.global::<Dialogs>().set_file_over(is_over));
    }

    pub(super) fn file_dropped(&self, path: PathBuf) {
        self.file_over(false);
        let is_first = {
            let mut dropped = self.picture.dropped.borrow_mut();
            dropped.push(path);
            dropped.len() == 1
        };
        if is_first {
            let ui = self.myself.clone();
            Timer::single_shot(DROP_PAUSE, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.files_dropped();
                }
            });
        }
    }

    fn files_dropped(&self) {
        let mut dropped = self.picture.dropped.take();
        if !self.takes_files() {
            return;
        }
        match (dropped.pop(), dropped.is_empty()) {
            (Some(path), true) => self.file_chosen(path),
            (Some(_), false) => self.show_picture_error("Drop one picture at a time."),
            (None, _) => {}
        }
    }

    pub(super) fn picture_read(&self, picture: Result<PlaylistCover>) {
        let is_popup = self.is_popup_open();
        {
            let mut editing = self.picture.editing.borrow_mut();
            let Some(editing) = editing.as_mut() else {
                return;
            };
            let picture = match picture {
                Ok(picture) => picture,
                Err(error) => return self.show_picture_error(&error.message),
            };
            self.show_picture_error("");
            self.show_preview(&picture);
            if is_popup {
                editing.candidate = Some(picture);
            } else {
                editing.picture = Some(picture);
            }
        }
        if is_popup {
            self.with_window(|window| window.global::<Dialogs>().set_step(PictureStep::Ready));
        }
    }

    /// Saves what changed in the details dialog.
    pub(super) fn save_details(&self, name: String, description: String) {
        let has_picture = {
            let mut editing = self.picture.editing.borrow_mut();
            let Some(editing) = editing.as_mut() else {
                return;
            };
            let part = |changed| {
                if changed {
                    Part::Waiting
                } else {
                    Part::Unchanged
                }
            };
            let is_renamed = name != editing.name || description != editing.description;
            let has_picture = editing.picture.is_some();
            editing.saving = (is_renamed || has_picture).then(|| Saving {
                name,
                description,
                is_sent: false,
                details: part(is_renamed),
                picture: part(has_picture),
            });
            if editing.saving.is_none() {
                None
            } else {
                Some(has_picture)
            }
        };
        match has_picture {
            None => self.dialog_ended(None),
            Some(true) => {
                self.with_window(|window| window.global::<Dialogs>().set_busy(true));
                self.send(Request::CanUploadCovers);
            }
            Some(false) => self.send_save(),
        }
    }

    fn send_save(&self) {
        if self.is_popup_open() {
            self.with_window(|window| window.global::<Dialogs>().set_kind(DialogKind::Details));
        }
        self.show_edit_picture();
        let mut editing = self.picture.editing.borrow_mut();
        let Some(editing) = editing.as_mut() else {
            return;
        };
        let Some(saving) = editing.saving.as_mut() else {
            return;
        };
        saving.is_sent = true;
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(true);
            dialogs.set_error(SharedString::default());
        });
        if matches!(saving.details, Part::Waiting) {
            self.send(Request::UpdatePlaylist {
                playlist: editing.playlist.clone(),
                name: saving.name.clone(),
                description: saving.description.clone(),
            });
        }
        if let (Part::Waiting, Some(picture)) = (&saving.picture, &editing.picture) {
            self.send(Request::UploadPicture {
                playlist: editing.playlist.clone(),
                picture: picture.clone(),
            });
        }
    }

    /// Returns true while a save waits for the permission to change pictures.
    fn awaits_permission(&self) -> bool {
        let editing = self.picture.editing.borrow();
        let saving = editing.as_ref().and_then(|editing| editing.saving.as_ref());
        saving.is_some_and(|saving| !saving.is_sent)
    }

    pub(super) fn picture_rights_checked(&self, allowed: Result<bool>) {
        if !self.awaits_permission() {
            return;
        }
        match allowed {
            Ok(true) => self.send_save(),
            Ok(false) => {
                self.show_picture_error("");
                self.show_popup(PictureStep::NeedsSignIn);
            }
            Err(error) => {
                self.back_to_details();
                self.show_picture_error(&error.message);
            }
        }
    }

    /// Continues the save after the user signed in again for it.
    pub(super) fn picture_sign_in_ended(&self, result: &Result<()>) {
        if !self.awaits_permission() {
            return;
        }
        match result {
            Ok(()) => self.send(Request::CanUploadCovers),
            Err(error) => {
                self.back_to_details();
                self.show_picture_error(&format!("Nothing was saved. {}", error.message));
            }
        }
    }

    /// Returns true if the open dialog waited for this playlist's name and description.
    pub(super) fn details_saved(&self, playlist: &str, result: &Result<()>) -> bool {
        self.part_saved(playlist, result, |saving| &mut saving.details)
    }

    fn part_saved(
        &self,
        playlist: &str,
        result: &Result<()>,
        part: fn(&mut Saving) -> &mut Part,
    ) -> bool {
        {
            let mut editing = self.picture.editing.borrow_mut();
            let Some(saving) = editing
                .as_mut()
                .filter(|editing| editing.playlist == playlist)
                .and_then(|editing| editing.saving.as_mut())
            else {
                return false;
            };
            *part(saving) = match result {
                Ok(()) => Part::Saved,
                Err(error) => Part::Failed(error.message.clone()),
            };
        }
        self.finish_save();
        true
    }

    /// Closes the dialog once both requests succeeded, or says which one failed.
    fn finish_save(&self) {
        let (message, has_picture) = {
            let mut editing = self.picture.editing.borrow_mut();
            let Some(editing) = editing.as_mut() else {
                return;
            };
            let waiting = |s: &Saving| {
                matches!(s.details, Part::Waiting) || matches!(s.picture, Part::Waiting)
            };
            let Some(saving) = editing.saving.take_if(|saving| !waiting(saving)) else {
                return;
            };
            if matches!(saving.details, Part::Saved) {
                editing.name = saving.name;
                editing.description = saving.description;
            }
            if matches!(saving.picture, Part::Saved) {
                editing.picture = None;
            }
            let message = match (&saving.details, &saving.picture) {
                (Part::Failed(error), Part::Saved) => Some(format!(
                    "The picture was changed, but the name and description weren't saved. {error}"
                )),
                (Part::Saved, Part::Failed(error)) => Some(format!(
                    "The name and description were saved, but the picture wasn't. {error}"
                )),
                (Part::Failed(error), _) | (_, Part::Failed(error)) => Some(error.clone()),
                _ => None,
            };
            (message, matches!(saving.picture, Part::Saved))
        };
        match message {
            Some(message) => self.dialog_ended(Some(&message)),
            None => {
                self.dialog_ended(None);
                self.toast(if has_picture {
                    "Picture changed"
                } else {
                    "Playlist saved"
                });
            }
        }
    }

    pub(super) fn picture_uploaded(
        &self,
        playlist: &str,
        picture: &PlaylistCover,
        result: Result<()>,
    ) {
        if result.is_ok() {
            let uri = format!("spotify:playlist:{playlist}");
            self.shared.change_picture(&uri, picture.jpeg());
            self.redraw_playlist(&uri);
        }
        if !self.part_saved(playlist, &result, |saving| &mut saving.picture)
            && let Err(error) = result
        {
            self.report(&error);
        }
    }
}
