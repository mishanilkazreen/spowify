//! Handles the dialog for changing a playlist's picture.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, SharedString};
use spowify_core::error::Result;
use spowify_core::spotify::PlaylistCover;

use super::Ui;
use crate::controller::Request;
use crate::covers::{Shape, decode};
use crate::{AppWindow, DialogKind, Dialogs, PictureStep};

/// The side of the preview in pixels, before screen scaling.
const PREVIEW: f32 = 240.0;

/// The change in progress.
struct Change {
    playlist: String,
    picture: Option<PlaylistCover>,
}

#[derive(Default)]
pub struct PictureState {
    change: RefCell<Option<Change>>,
}

impl PictureState {
    pub fn clear(&self) {
        self.change.take();
    }

    fn is_open(&self) -> bool {
        self.change.borrow().is_some()
    }
}

impl Ui {
    pub(super) fn connect_picture(self: &Rc<Self>, window: &AppWindow) {
        let dialogs = window.global::<Dialogs>();
        dialogs.on_choose_picture(self.on(|ui| ui.ask_for_file()));
        dialogs.on_use_picture(self.on(|ui| ui.upload_picture()));
        dialogs.on_sign_in_again(self.on(|ui| {
            ui.with_window(|window| window.global::<Dialogs>().set_busy(true));
            ui.sign_in();
        }));
    }

    /// Opens the dialog and checks whether Spotify allows the change.
    pub(super) fn change_picture(&self, id: &str) {
        let name = self.library.playlist(id).map(|card| card.name.clone());
        let name = name.unwrap_or_else(|| self.songs.details().0);
        self.picture.change.replace(Some(Change {
            playlist: id.to_owned(),
            picture: None,
        }));
        self.show_step(PictureStep::Checking);
        self.open_playlist_dialog(DialogKind::Picture, id, &name, "");
        self.send(Request::CanUploadCovers);
    }

    fn show_step(&self, step: PictureStep) {
        self.with_window(|window| window.global::<Dialogs>().set_step(step));
    }

    /// Shows an error in the dialog, or removes the last one.
    fn show_picture_error(&self, message: &str) {
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(false);
            dialogs.set_error(message.into());
        });
    }

    pub(super) fn picture_rights_checked(&self, allowed: Result<bool>) {
        if !self.picture.is_open() {
            return;
        }
        self.show_picture_error("");
        match allowed {
            Ok(true) => self.show_step(PictureStep::Choosing),
            Ok(false) => self.show_step(PictureStep::NeedsSignIn),
            Err(error) => {
                self.show_step(PictureStep::Choosing);
                self.show_picture_error(&error.message);
            }
        }
    }

    /// Continues after the user signed in again for this change.
    pub(super) fn picture_sign_in_ended(&self, result: &Result<()>) {
        if !self.picture.is_open() {
            return;
        }
        match result {
            Ok(()) => {
                self.show_step(PictureStep::Checking);
                self.send(Request::CanUploadCovers);
            }
            Err(error) => self.show_picture_error(&error.message),
        }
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
        if self.picture.is_open() {
            self.show_picture_error("");
            self.with_window(|window| window.global::<Dialogs>().set_busy(true));
            self.send(Request::ReadPicture(path));
        }
    }

    pub(super) fn picture_read(&self, picture: Result<PlaylistCover>) {
        let mut change = self.picture.change.borrow_mut();
        let Some(change) = change.as_mut() else {
            return;
        };
        let picture = match picture {
            Ok(picture) => picture,
            Err(error) => return self.show_picture_error(&error.message),
        };
        self.show_picture_error("");
        self.with_window(|window| {
            let side = (PREVIEW * window.window().scale_factor()).round() as u32;
            let preview = decode(picture.jpeg(), side, Shape::Square);
            let preview = preview.map_or_else(Image::default, Image::from_rgba8);
            window.global::<Dialogs>().set_picture(preview);
        });
        change.picture = Some(picture);
        self.show_step(PictureStep::Ready);
    }

    fn upload_picture(&self) {
        let change = self.picture.change.borrow();
        let Some(Change {
            playlist,
            picture: Some(picture),
        }) = change.as_ref()
        else {
            return;
        };
        self.with_window(|window| {
            let dialogs = window.global::<Dialogs>();
            dialogs.set_busy(true);
            dialogs.set_error(SharedString::default());
        });
        self.send(Request::UploadPicture {
            playlist: playlist.clone(),
            picture: picture.clone(),
        });
    }

    pub(super) fn picture_uploaded(
        &self,
        playlist: &str,
        picture: &PlaylistCover,
        result: Result<()>,
    ) {
        let is_open = {
            let change = self.picture.change.borrow();
            change.as_ref().is_some_and(|c| c.playlist == playlist)
        };
        match result {
            Ok(()) => {
                let uri = format!("spotify:playlist:{playlist}");
                self.shared.change_picture(&uri, picture.jpeg());
                self.redraw_playlist(&uri);
                if is_open {
                    self.dialog_ended(None);
                }
                self.toast("Picture changed");
            }
            Err(error) if is_open => self.show_picture_error(&error.message),
            Err(error) => self.show_error(&error.message),
        }
    }
}
