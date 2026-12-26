//! Sets up the window's frame, where the top bar replaces the title bar.

use std::path::PathBuf;

use slint::platform::WindowEvent;
use slint::winit_030::winit::event::{ElementState, TouchPhase, WindowEvent as WinitEvent};
use slint::winit_030::winit::window::{UserAttentionType, WindowAttributes};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{BackendSelector, ComponentHandle, LogicalPosition, PlatformError};

use crate::{AppWindow, Frame};

/// The space for the buttons that macOS draws in the top left corner.
const MACOS_BUTTONS: f32 = 72.0;

/// Prepares the window's attributes before it is created.
pub fn prepare(on_gpu: bool) -> Result<(), PlatformError> {
    let mut selector = BackendSelector::new().with_winit_window_attributes_hook(attributes);
    // Other builds only have the software renderer.
    if cfg!(feature = "femtovg") {
        let renderer = if on_gpu { "femtovg" } else { "software" };
        selector = selector.renderer_name(renderer.to_owned());
    }
    selector.select()?;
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

/// Restores the window and asks for the focus. Where the system refuses, the window asks for
/// attention in the taskbar.
pub fn bring_forward(window: &AppWindow) {
    window.window().with_winit_window(|window| {
        window.set_minimized(false);
        window.focus_window();
        window.request_user_attention(Some(UserAttentionType::Informational));
    });
}

/// Something that happens to the window that Slint doesn't report.
pub enum WindowInput {
    /// A press anywhere, before Slint handles it.
    Pressed(LogicalPosition),
    /// A file from another app is held over the window.
    FileOver,
    FileLeft,
    FileDropped(PathBuf),
    /// The window was shown, resized or moved to another screen.
    Shown,
}

/// Connects the top bar to the window, and reports presses and dragged files.
pub fn connect(window: &AppWindow, mut report: impl FnMut(WindowInput) + 'static) {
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
    frame.on_bring_forward(move || {
        if let Some(window) = weak.upgrade() {
            bring_forward(&window);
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
    let mut pointer = LogicalPosition::default();
    window.window().on_winit_window_event(move |shown, event| {
        let logical = |x: f64, y: f64| {
            let scale = shown.scale_factor();
            LogicalPosition::new(x as f32 / scale, y as f32 / scale)
        };
        match event {
            WinitEvent::CursorMoved { position, .. } => pointer = logical(position.x, position.y),
            WinitEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => report(WindowInput::Pressed(pointer)),
            WinitEvent::Touch(touch) if touch.phase == TouchPhase::Started => {
                report(WindowInput::Pressed(logical(
                    touch.location.x,
                    touch.location.y,
                )));
            }
            WinitEvent::Focused(active) => {
                if let Some(window) = weak.upgrade() {
                    window.global::<Frame>().set_active(*active);
                }
                report(WindowInput::Shown);
            }
            WinitEvent::Resized(_) | WinitEvent::ScaleFactorChanged { .. } => {
                report(WindowInput::Shown);
            }
            WinitEvent::HoveredFile(_) => report(WindowInput::FileOver),
            WinitEvent::HoveredFileCancelled => report(WindowInput::FileLeft),
            WinitEvent::DroppedFile(path) => report(WindowInput::FileDropped(path.clone())),
            _ => {}
        }
        EventResult::Propagate
    });
}
