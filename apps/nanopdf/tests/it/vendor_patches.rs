//! Retained window-stack patch provenance, not coverage of the resolved dependency.
//! `vendor_graph` verifies dependency identity; Wayland scroll behavior has its own module.

/// Regression test: the vendored winit commits text inserted outside a key press and leaves `selectedRange`
/// unmarked.
#[test]
fn vendor_provenance_winit_macos_text_inserted_outside_a_key_press() {
    // The macOS emoji picker inserts its text with `insertText` outside any key press and without
    // a composition. winit 0.30.13 reports `insertText` only as part of a key press or a
    // composition, so an emoji picked into a NanoPDF text field was dropped. vendor/winit commits
    // such text (rust-windowing/winit#4749, the 0.30 backport of #4748). A re-vendored copy without
    // the patch would silently bring the bug back: re-apply the patch, or drop the copy once a winit
    // 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let view = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/macos/view.rs")).unwrap();
    let outside_key_press = "} else if !self.ivars().in_key_down.get()\n                && self.ivars().ime_allowed.get()";
    assert!(view.contains(outside_key_press), "text inserted outside a key press is dropped again");
    // #4748's `selectedRange` change (for dictation) is deliberately left out: a valid selection
    // turns on press-and-hold for every held key in NanoPDF's text fields (vendor/README.md).
    let (_, selected_range) = view.split_once("fn selected_range(&self) -> NSRange {").expect("selectedRange");
    let selected_range = selected_range.split_once("\n        }\n").map_or(selected_range, |(body, _)| body);
    assert!(!selected_range.contains("marked_text"), "selectedRange reports a selection");
}

/// Regression test: the vendored winit commits a composition that ended without marked text and keeps the
/// marked-text underline.
#[test]
fn vendor_provenance_winit_macos_compositions_that_end_without_marked_text() {
    // winit 0.30.13 treats `insertText` as an IME commit only while marked text is left. Input
    // methods that end a composition with `unmarkText` first lost the committed text, and Apple
    // Korean, which clears its marked text before inserting the key typed after a syllable (`한`
    // then `5`), lost that key. vendor/winit commits when a composition was started
    // (`pending_commit`, rust-windowing/winit#4650, the 0.30 backport of #4651 on winit master), and
    // a commit outside a key press no longer swallows the next key (#4748). A re-vendored copy
    // without the patch would silently bring the bug back: re-apply the patch, or drop the copy once
    // a winit 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let view = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/macos/view.rs")).unwrap();
    assert!(view.contains("if pending_commit && ime_enabled && !is_control {"), "insertText commits only while marked text is left");
    assert!(view.contains("self.ivars().pending_commit.set(true);"), "setMarkedText no longer starts a pending commit");
    assert!(view.contains("self.ivars().in_key_down.set(true);"), "a commit outside a key press swallows the next key again");
    assert!(view.contains("NSString::from_str(\"NSUnderline\")"), "validAttributesForMarkedText lost the underline attribute");
}

/// Regression test: disallowing IME in the vendored winit discards the macOS input method's marked text.
#[test]
fn vendor_provenance_winit_discards_the_macos_composition_when_ime_is_disallowed() {
    // egui disallows IME when a text field loses focus. winit 0.30.13 then forgets the marked text
    // but doesn't tell the input method, which keeps the composition and continues it once IME is
    // allowed again: the abandoned syllable comes back in the next field. vendor/winit calls
    // `discardMarkedText` first (rust-windowing/winit#4745). A re-vendored copy without the patch
    // would silently bring the bug back: re-apply the patch, or drop the copy once a winit 0.30
    // release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let view = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/macos/view.rs")).unwrap();
    let (_, set_ime_allowed) = view.split_once("pub(super) fn set_ime_allowed(").expect("WinitView::set_ime_allowed");
    let set_ime_allowed = set_ime_allowed.split_once("\n    }\n").map_or(set_ime_allowed, |(body, _)| body);
    assert!(set_ime_allowed.contains("input_context.discardMarkedText();"), "disallowing IME leaves the input method's composition");
}

/// Regression test: the vendored winit retries the first Apple Korean key once so it starts a composition.
#[test]
fn vendor_provenance_winit_retries_the_first_apple_korean_key_once() {
    // On the first key in a freshly started app, Apple Korean can answer with `insertText` and the
    // raw compatibility jamo instead of starting a composition, so typing g k s in NanoPDF gave
    // ㅎㅏㄴ instead of 한. vendor/winit interprets that one key again before sending it to the
    // app, under the conditions `ImeStartup` checks (rust-windowing/winit#4744). A re-vendored copy
    // without the patch would silently bring the bug back: re-apply the patch, or drop the copy once
    // a winit 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let macos = root.join("vendor/winit/src/platform_impl/macos");
    let policy = std::fs::read_to_string(macos.join("ime_startup.rs")).expect("vendor/winit lost ime_startup.rs");
    assert!(policy.contains("source.starts_with(\"com.apple.inputmethod.Korean.\")"), "the retry is no longer limited to Apple Korean");
    let view = std::fs::read_to_string(macos.join("view.rs")).unwrap();
    assert!(
        view.contains("let retry = self.ivars().ime_startup.borrow_mut().finish(serial, same_context);"),
        "keyDown no longer retries the first key"
    );
    assert!(view.contains("self.ivars().ime_startup.borrow_mut().insert(&string);"), "insertText no longer reports to the retry policy");
}

/// Regression test: the vendored winit sends a key committed through macOS IME only once.
#[test]
fn vendor_provenance_winit_sends_a_key_committed_through_macos_ime_only_once() {
    // Apple Korean answers Space with no syllable in progress with `setMarkedText(" ")`,
    // `insertText(" ")` and `setMarkedText("")`. The last call resets winit 0.30.13's IME state, so
    // the key went to the app both as `Ime::Commit(" ")` and as `KeyboardInput` with text " ", and
    // NanoPDF's text fields got two spaces. vendor/winit doesn't send `KeyboardInput` for a key
    // whose text was committed, unless AppKit forwards it as a command (Enter) (the goal of
    // rust-windowing/winit#4478). A re-vendored copy without the patch would silently bring the bug
    // back: re-apply the patch, or drop the copy once a winit 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let view = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/macos/view.rs")).unwrap();
    assert!(view.contains("self.ivars().committed_in_key_down.set(true);"), "a commit in keyDown isn't recorded");
    let consumed = "let had_ime_input = self.ivars().committed_in_key_down.replace(false) || had_ime_input;";
    assert!(view.contains(consumed), "a key committed through IME is sent again as KeyboardInput");
}

/// Regression test: the vendored winit lets title-bar drags reach the app while the empty tab strip still
/// moves the window.
#[test]
fn vendor_provenance_winit_lets_macos_title_bar_drags_reach_the_app() {
    // On macOS the tab strip is the title bar: a transparent title bar over a full-size content
    // view. NSView answers YES to `mouseDownCanMoveWindow` for a view that isn't opaque, so AppKit
    // moved the whole window for a drag that began on a document tab, and tabs could not be
    // reordered. vendor/winit answers with the window's `movable_by_window_background` (NO unless
    // asked); the empty strip still moves the window through `ViewportCommand::StartDrag`. A
    // re-vendored copy without the patch would silently bring the bug back: re-apply the patch, or
    // drop the copy once winit has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let view = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/macos/view.rs")).unwrap();
    let (_, method) = view.split_once("#[method(mouseDownCanMoveWindow)]").expect("a title-bar drag moves the window again");
    let body = method.split_once("\n        }\n").map_or(method, |(body, _)| body);
    assert!(body.contains("movable_by_window_background"), "mouseDownCanMoveWindow no longer follows the window's setting");
    // The strip still moves the window itself, from its empty background.
    let chrome = std::fs::read_to_string(root.join("crates/ui-egui/src/chrome.rs")).unwrap();
    assert!(chrome.contains("ViewportCommand::StartDrag"), "the empty tab strip no longer moves the window");
}

/// Regression test: the vendored winit keeps a Wayland seat's text input until the seat itself is removed.
#[test]
fn vendor_provenance_winit_keeps_the_wayland_text_input_until_the_seat_goes() {
    // winit 0.30.13 destroys a Wayland seat's text input whenever the seat loses any capability (a
    // touch screen or tablet unplugged, a remote-desktop session ending) and recreates it only when
    // a capability is added, so IME stops working in a running NanoPDF until it is restarted.
    // vendor/winit destroys it with the seat instead (rust-windowing/winit#4747). A re-vendored copy
    // without the patch would silently bring the bug back: re-apply the patch, or drop the copy once
    // a winit 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let seat = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/linux/wayland/seat/mod.rs")).unwrap();
    let (before_remove_seat, remove_seat) = seat.split_once("fn remove_seat(").expect("SeatHandler::remove_seat");
    let (_, remove_capability) = before_remove_seat.split_once("fn remove_capability(").expect("SeatHandler::remove_capability");
    let remove_seat = remove_seat.split_once("\n    }\n").map_or(remove_seat, |(body, _)| body);
    assert!(!remove_capability.contains("text_input.destroy()"), "losing a capability destroys the seat's text input again");
    assert!(remove_seat.contains("text_input.destroy()"), "removing the seat no longer destroys its text input");
}

/// Regression test: the vendored winit maximizes a hidden Windows window only when it is shown.
#[test]
fn vendor_provenance_winit_maximizes_a_hidden_windows_window_only_when_it_is_shown() {
    // eframe creates NanoPDF's window hidden, restores the saved maximized state and shows the
    // window once its first frame is drawn. winit 0.30.13 applies the maximized state with
    // `ShowWindow(SW_MAXIMIZE)`, which shows a hidden window, so a window closed maximized came back
    // unpainted (white) before its first frame and could lose its focus. vendor/winit maximizes a
    // hidden window when it is shown, with one `SW_MAXIMIZE` (rust-windowing/winit#4587). A
    // re-vendored copy without the patch would silently bring the bug back: re-apply the patch, or
    // drop the copy once a winit 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let state = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/windows/window_state.rs")).unwrap();
    let shown_maximized = "if new.contains(WindowFlags::MAXIMIZED) && diff.contains(WindowFlags::VISIBLE) {\n                    SW_MAXIMIZE";
    assert!(state.contains(shown_maximized), "a hidden window shown while maximized is shown, then maximized again");
    let maximized_once_visible = "&& new.contains(WindowFlags::VISIBLE)\n            && !diff.contains(WindowFlags::VISIBLE)\n        {";
    assert!(state.contains(maximized_once_visible), "maximizing a hidden window shows it again");
}

/// Regression test: the vendored winit reads the Windows IME cursor only when the composition reports it.
#[test]
fn vendor_provenance_winit_reads_the_windows_ime_cursor_only_when_it_is_reported() {
    // winit 0.30.13 reads `GCS_CURSORPOS` for every composition without a target clause, whether
    // or not `WM_IME_COMPOSITION` says the IME set it. The Microsoft Korean IME never sets it, so
    // the composition's cursor read as 0, before the syllable being composed. vendor/winit puts it
    // at the end of the composition instead (rust-windowing/winit#4746). A re-vendored copy without
    // the patch would silently bring the bug back: re-apply the patch, or drop the copy once a winit
    // 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let windows = root.join("vendor/winit/src/platform_impl/windows");
    let ime = std::fs::read_to_string(windows.join("ime.rs")).unwrap();
    assert!(ime.contains("if composition_flags & GCS_CURSORPOS != 0 {"), "vendor/winit reads GCS_CURSORPOS unconditionally again");
    let event_loop = std::fs::read_to_string(windows.join("event_loop.rs")).unwrap();
    assert!(event_loop.contains("get_composing_text_and_cursor(lparam as u32)"), "WM_IME_COMPOSITION no longer passes its flags on");
}

/// Regression test: the vendored winit keeps the X11 server-DPI fallback and the desktop file does not
/// override scaling.
#[test]
fn vendor_provenance_winit_carries_the_x11_server_dpi_fallback() {
    // The behavior tests live beside the policy in winit (util::randr::tests).
    // This guards NanoPDF's vendored copy, which workspace tests do not test itself.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let randr = std::fs::read_to_string(root.join("vendor/winit/src/platform_impl/linux/x11/util/randr.rs")).unwrap();
    assert!(randr.contains("let screen = self.default_root();"));
    assert!(randr.contains("default_dpi_factor(\n                    self.get_xft_dpi(),"));
    assert!(randr.contains("screen.width_in_millimeters.into()"));
    assert!(randr.contains("calc_dpi_factor(screen_pixels, screen_mm)"));
    assert!(randr.contains("server_dpi_wins_over_the_panels_physical_density"));
    let desktop = std::fs::read_to_string(root.join("packaging/linux/com.nanopdf.NanoPDF.desktop")).unwrap();
    assert!(!desktop.contains("WINIT_X11_SCALE_FACTOR"));
}

/// Regression test: the vendored winit focuses the X11 input context it replaces.
#[test]
fn vendor_provenance_winit_focuses_the_x11_input_context_it_replaces() {
    // egui allows IME when a text field gains focus and disallows it when the field loses focus.
    // On X11, winit 0.30.13 replaces the window's input context each time and leaves focusing the
    // new one to the next focus event, which never comes while NanoPDF's window keeps the focus:
    // the input method doesn't follow the field that has it. vendor/winit focuses the replacement
    // once the queued requests are handled (rust-windowing/winit#4727). A re-vendored copy without
    // the patch would silently bring the bug back: re-apply the patch, or drop the copy once a winit
    // 0.30 release has the fix.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let x11 = root.join("vendor/winit/src/platform_impl/linux/x11");
    let ime = std::fs::read_to_string(x11.join("ime/mod.rs")).unwrap();
    let set_ime_allowed = "allowed: bool,\n    ) -> Result<bool, ImeContextCreationError> {";
    assert!(ime.contains(set_ime_allowed), "set_ime_allowed no longer says whether it replaced the context");
    let events = std::fs::read_to_string(x11.join("event_processor.rs")).unwrap();
    assert!(events.contains("Ok(true) => ime_focus = Some(window_id),"), "a replaced input context is not focused");
    assert!(events.contains("let _ = ime.get_mut().focus(window_id);"), "a replaced input context is not focused");
}
