//! Sets up the window's frame, where the top bar replaces the title bar.

use slint::platform::WindowEvent;
use slint::winit_030::winit::event::WindowEvent as WinitEvent;
use slint::winit_030::winit::window::WindowAttributes;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{BackendSelector, ComponentHandle, PlatformError};

use crate::{AppWindow, Frame};

/// The space for the buttons that macOS draws in the top left corner.
const MACOS_BUTTONS: f32 = 72.0;

/// Prepares the window's attributes before it is created.
pub fn prepare() -> Result<(), PlatformError> {
    BackendSelector::new()
        .with_winit_window_attributes_hook(attributes)
        .select()?;
    // Linux desktops use this to find the icon, so it must match the name of the .desktop file.
    slint::set_xdg_app_id("spowify")
}

#[cfg(windows)]
fn attributes(attributes: WindowAttributes) -> WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    // Windows only draws the shadow and round corners of a window without a title bar with this.
    attributes.with_undecorated_shadow(true)
}

#[cfg(target_os = "macos")]
fn attributes(attributes: WindowAttributes) -> WindowAttributes {
    use winit::platform::macos::WindowAttributesExtMacOS;
    attributes
        .with_titlebar_transparent(true)
        .with_title_hidden(true)
        .with_fullsize_content_view(true)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn attributes(attributes: WindowAttributes) -> WindowAttributes {
    attributes
}

/// Connects the top bar to the window.
pub fn connect(window: &AppWindow) {
    let macos = cfg!(target_os = "macos");
    let frame = window.global::<Frame>();
    frame.set_own_buttons(!macos);
    frame.set_left_room(if macos { MACOS_BUTTONS } else { 0.0 });

    let weak = window.as_weak();
    frame.on_close(move || {
        if let Some(window) = weak.upgrade() {
            // The system's own close button sends the same event.
            window.window().dispatch_event(WindowEvent::CloseRequested);
        }
    });
    let weak = window.as_weak();
    frame.on_show_menu(move |x, y| {
        if let Some(window) = weak.upgrade() {
            let position = winit::dpi::LogicalPosition::new(x, y);
            window
                .window()
                .with_winit_window(|window| window.show_window_menu(position));
        }
    });
    let weak = window.as_weak();
    frame.on_show_pointer(move |shown| {
        if let Some(window) = weak.upgrade() {
            window
                .window()
                .with_winit_window(|window| window.set_cursor_visible(shown));
        }
    });
    let weak = window.as_weak();
    window.window().on_winit_window_event(move |_, event| {
        if let WinitEvent::Focused(active) = event
            && let Some(window) = weak.upgrade()
        {
            window.global::<Frame>().set_active(*active);
        }
        EventResult::Propagate
    });
}
