//! Lets media keys and headphone buttons control playback. Soloist doesn't listen for them.

#[cfg(any(windows, test))]
use slint::ComponentHandle;

use crate::AppWindow;
#[cfg(any(windows, test))]
use crate::Playback;

/// A media button that was pressed.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Play,
    Pause,
    Next,
    Previous,
}

/// What the system is told about playback. It picks Play or Pause for a headphone button from this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// The app's entry among the system's media players.
pub trait MediaSession {
    /// Shows what plays, or takes the entry away with `None`.
    fn show(&mut self, now: Option<&NowPlaying>);
}

/// Does what the button asks for, through the same callbacks as the player bar.
#[cfg(any(windows, test))]
pub fn press(window: &AppWindow, button: Button) {
    let playback = window.global::<Playback>();
    match button {
        Button::Play if !playback.get_playing() => playback.invoke_toggle(),
        Button::Pause if playback.get_playing() => playback.invoke_toggle(),
        Button::Play | Button::Pause => {}
        Button::Next => playback.invoke_next(),
        Button::Previous => playback.invoke_previous(),
    }
}

/// Returns the system's media controls for the window, where the app supports them.
#[cfg(windows)]
pub fn system(window: &AppWindow) -> Option<Box<dyn MediaSession>> {
    Some(Box::new(windows_controls::Controls::new(window.as_weak())))
}

/// Returns the system's media controls for the window, where the app supports them.
#[cfg(not(windows))]
pub fn system(_: &AppWindow) -> Option<Box<dyn MediaSession>> {
    None
}

#[cfg(windows)]
mod windows_controls {
    use slint::ComponentHandle;
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs as Pressed,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::core::{HSTRING, Ref, factory};

    use super::{Button, MediaSession, NowPlaying, press};
    use crate::AppWindow;

    pub struct Controls {
        window: slint::Weak<AppWindow>,
        /// Made once the window exists.
        system: Option<SystemMediaTransportControls>,
    }

    impl Controls {
        pub fn new(window: slint::Weak<AppWindow>) -> Self {
            Self {
                window,
                system: None,
            }
        }

        fn update(&mut self, now: Option<&NowPlaying>) -> windows::core::Result<()> {
            if self.system.is_none() && now.is_some() {
                self.system = connect(&self.window)?;
            }
            let Some(system) = &self.system else {
                return Ok(());
            };
            system.SetIsEnabled(now.is_some())?;
            let Some(now) = now else { return Ok(()) };
            system.SetPlaybackStatus(if now.playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            })?;
            let display = system.DisplayUpdater()?;
            display.SetType(MediaPlaybackType::Music)?;
            let song = display.MusicProperties()?;
            song.SetTitle(&HSTRING::from(&now.title))?;
            song.SetArtist(&HSTRING::from(&now.artist))?;
            display.Update()
        }
    }

    impl MediaSession for Controls {
        fn show(&mut self, now: Option<&NowPlaying>) {
            if let Err(error) = self.update(now) {
                tracing::warn!(%error, "could not update the media controls");
            }
        }
    }

    /// Returns the window's media controls, or `None` while the window doesn't exist yet.
    fn connect(
        window: &slint::Weak<AppWindow>,
    ) -> windows::core::Result<Option<SystemMediaTransportControls>> {
        let Some(shown) = window.upgrade() else {
            return Ok(None);
        };
        let handle = shown.window().with_winit_window(|window| {
            let handle = window.window_handle().ok()?;
            match handle.as_raw() {
                RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                _ => None,
            }
        });
        let Some(Some(handle)) = handle else {
            return Ok(None);
        };
        let interop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        // SAFETY: the handle is that of this app's window, which is open.
        let system: SystemMediaTransportControls =
            unsafe { interop.GetForWindow(HWND(handle as *mut core::ffi::c_void))? };
        system.SetIsPlayEnabled(true)?;
        system.SetIsPauseEnabled(true)?;
        system.SetIsNextEnabled(true)?;
        system.SetIsPreviousEnabled(true)?;
        let window = window.clone();
        system.ButtonPressed(&TypedEventHandler::new(move |_, args: Ref<'_, Pressed>| {
            let Some(args) = args.as_ref() else {
                return Ok(());
            };
            let button = match args.Button()? {
                SystemMediaTransportControlsButton::Play => Button::Play,
                SystemMediaTransportControlsButton::Pause => Button::Pause,
                SystemMediaTransportControlsButton::Next => Button::Next,
                SystemMediaTransportControlsButton::Previous => Button::Previous,
                _ => return Ok(()),
            };
            // The handler runs on a thread of the system.
            // This only fails after the window has closed.
            let _ = window.upgrade_in_event_loop(move |window| press(&window, button));
            Ok(())
        }))?;
        Ok(Some(system))
    }
}
