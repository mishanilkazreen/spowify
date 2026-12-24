use super::*;

impl Harness {
    fn hover(&self, position: LogicalPosition) {
        self.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
    }

    /// Returns the open tooltip and the text in it.
    fn tip(&self) -> Option<(ElementHandle, ElementHandle)> {
        let find = |id| ElementHandle::find_by_element_id(&self.window, id).next();
        Some((find("Tip::card")?, find("Tip::words")?))
    }

    /// Checks that the open tooltip shows all of `text`, and returns its size.
    fn assert_tip(&self, text: &str) -> slint::LogicalSize {
        let (card, words) = self.tip().unwrap_or_else(|| panic!("no tip for {text:?}"));
        assert_eq!(words.accessible_label().as_deref(), Some(text));
        let size = card.size();
        assert!(
            size.width >= words.size().width + 15.0,
            "{size:?} {:?}",
            words.size()
        );
        assert!(size.height >= words.size().height + 8.0, "{text:?}");
        size
    }
}

#[test]
fn a_tip_fits_its_text_when_the_text_changes_under_the_pointer() {
    let app = harness();
    let state = PlayerState {
        repeat: spowify_core::model::RepeatMode::Off,
        ..playing(PlaybackStatus::Paused)
    };
    app.ui.player(state.clone());
    app.settle();
    let on_repeat = centre(&app.element("Repeat off"));
    app.hover(on_repeat);
    app.wait(1_000);
    let short = app.assert_tip("Repeat off");

    app.ui.player(PlayerState {
        repeat: spowify_core::model::RepeatMode::Track,
        ..state
    });
    app.wait(100);
    app.hover(LogicalPosition::new(on_repeat.x + 1.0, on_repeat.y));
    app.wait(1_000);
    let long = app.assert_tip("Repeating one song");
    assert!(long.width > short.width + 20.0, "{short:?} {long:?}");
    assert_eq!(long.height, short.height, "both fit on one line");
}

#[test]
fn a_long_tip_wraps() {
    let app = harness();
    app.sign_in();
    let name = "Somebody with a very long name that doesn't fit on a single line of a tip";
    app.window.global::<crate::Profile>().set_name(name.into());
    app.settle();
    app.hover(centre(&app.element("Your profile")));
    app.wait(1_000);
    let size = app.assert_tip(name);
    assert!(size.width <= 276.0 && size.height > 30.0, "{size:?}");
}
