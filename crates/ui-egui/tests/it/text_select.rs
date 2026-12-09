//! Issue #295: quick clicks on text widen the selection, as in Acrobat: two clicks select a
//! word, three the line, four all the text on the page.

use egui::{Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, TouchPhase};
use egui_kittest::Harness;
use nanopdf_ui_egui::NanoPdfApp;

/// One 300×200 page with two lines of Helvetica text.
fn two_lines() -> Vec<u8> {
    text_pdf("BT /F1 14 Tf 20 150 Td (The quick brown fox) Tj 0 -24 Td (jumps over the dog) Tj ET")
}

fn text_pdf(content: &str) -> Vec<u8> {
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    )
    .into_bytes()
}

/// The page on screen and the pointer over the "u" of "quick". Frames are 1/60 s: a click takes
/// two frames (press, release), and egui counts a double-click only within 0.3 s.
fn harness(setup: impl FnOnce(&mut NanoPdfApp) + 'static) -> (Harness<'static, NanoPdfApp>, Pos2) {
    harness_with(two_lines(), setup)
}

/// `harness` with another document; the pointer ends over glyph 5 of its first page.
fn harness_with(pdf: Vec<u8>, setup: impl FnOnce(&mut NanoPdfApp) + 'static) -> (Harness<'static, NanoPdfApp>, Pos2) {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.set_option("language", "en").unwrap();
        app.open_bytes("lines.pdf", None, pdf).expect("opens");
        app.set_option("left", "closed").unwrap();
        app.set_option("author", "Tester").unwrap();
        setup(&mut app);
        app
    });
    // Wait for the text layer itself (#1277), not for a fixed second.
    crate::support::wait_until(&mut h, "the page's text layer", |app| app.views[0].glyph_screen_pos(0, 5).is_some() && !app.render_pending());
    let at = h.state().views[0].glyph_screen_pos(0, 5).expect("text layer loaded");
    h.hover_at(at);
    h.run_steps(1);
    (h, at)
}

fn html_table_harness() -> Harness<'static, NanoPdfApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(|_cc| {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.set_option("language", "en").unwrap();
        app.open_bytes("table.pdf", None, two_lines()).expect("opens");
        app.set_option("left", "closed").unwrap();
        app.set_option("author", "Tester").unwrap();
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_ui-synthetic".into(), ..Default::default() });
        let result = nanodoc_client::ParseResult {
            markdown: String::new(),
            result_json: Some(serde_json::json!({"items":[{
                "type":"table","locations":[{"page":1,"box":[10,10,200,100]}],
                "table_body":"<table><tr><td>Name</td><td>Qty</td></tr><tr><td>Apple</td><td>12</td></tr></table>"
            }]})),
        };
        assert!(app.apply_nanodoc_result(app.views[0].id, &result));
        app
    });
    crate::support::wait_until(&mut h, "the native text retained for HTML-only tables", |app| {
        app.views[0].glyph_screen_pos(0, 0).is_some() && app.views[0].glyph_screen_pos(0, 1).is_some() && !app.render_pending()
    });
    h
}

fn table_only_geometry_harness() -> Harness<'static, NanoPdfApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(|_cc| {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.set_option("language", "en").unwrap();
        app.open_bytes("native-with-table.pdf", None, two_lines()).expect("opens");
        app.set_option("left", "closed").unwrap();
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { base_url: "http://127.0.0.1:1".into(), access_token: "oat_ui-synthetic".into() });
        let result = nanodoc_client::ParseResult {
            markdown: String::new(),
            result_json: Some(serde_json::json!({"items":[{
                "type":"table","locations":[{"page":1,"box":[10,100,200,180]}],
                "table_body":"<table><tr><td>Name</td><td>Qty</td></tr></table>",
                "lines":[{"page":1,"text":"Name Qty","chars":[
                    {"text":"Name","box":[20,120,60,136]},
                    {"text":"Qty","box":[140,120,170,136]}
                ]}]
            }]})),
        };
        assert!(app.apply_nanodoc_result(app.views[0].id, &result));
        app
    });
    crate::support::wait_until(&mut h, "native prose beside service table geometry", |app| {
        app.views[0].glyph_screen_pos(0, 0).is_some() && !app.render_pending()
    });
    h
}

/// Press and release without moving or leaving the page.
fn click(h: &mut Harness<'static, NanoPdfApp>, pos: Pos2) {
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(1);
}

#[test]
fn nanodoc_table_only_geometry_keeps_native_prose_draggable_and_copyable() {
    let mut h = table_only_geometry_harness();
    let from = h.state().views[0].glyph_screen_pos(0, 0).expect("first prose glyph");
    let to = h.state().views[0].glyph_screen_pos(0, 2).expect("end of first word");
    drag(&mut h, from - egui::vec2(5.0, 0.0), to + egui::vec2(5.0, 0.0));
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The"));
    h.event(Event::Copy);
    h.step();
    assert!(copied(&h, "The"));
}

#[test]
fn nanodoc_credential_switch_preserves_native_drag_selection_and_copy() {
    use nanodoc_client::{EnhancementMode, NanoDocSettings, ParseResult};

    let parsed = ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "locations":[{"page":1,"box":[20,40,50,54]}],
            "lines":[{"text":"OCR","chars":[
                {"text":"O","box":[20,40,30,54]},
                {"text":"C","box":[30,40,40,54]},
                {"text":"R","box":[40,40,50,54]}
            ]}]
        }]})),
    };
    let (mut h, _) = harness(|app| app.set_nanodoc_settings(NanoDocSettings::default()));
    let id = h.state().views[0].id;
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(!h.state_mut().apply_nanodoc_result(id, &parsed));

    for (enabled, first, last, expected) in [(false, 4, 14, "quick brown"), (true, 0, 2, "The"), (false, 4, 14, "quick brown")] {
        if enabled {
            // This document has no disk path: the injected service result needs no network.
            h.state_mut()
                .set_nanodoc_settings(NanoDocSettings { base_url: "http://127.0.0.1:1".to_owned(), access_token: "oat_ui-synthetic".to_owned() });
            assert!(h.state_mut().apply_nanodoc_result(id, &parsed));
        } else {
            h.state_mut().set_nanodoc_settings(NanoDocSettings::default());
        }
        h.run_steps(20);
        let view = &h.state().views[0];
        let from = view.glyph_screen_pos(0, first).expect("first glyph is visible");
        let to = view.glyph_screen_pos(0, last).expect("last glyph is visible");
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        h.hover_at(from + (to - from) * 0.5);
        h.run_steps(1);
        h.hover_at(to);
        h.run_steps(2);
        h.drop_at(to);
        h.run_steps(2);
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected));
        h.event(Event::Copy);
        h.step();
        assert!(copied(&h, expected), "clipboard always follows native PDF selection");
    }
}

#[test]
fn quick_clicks_select_a_word_then_the_line_then_the_page() {
    let (mut h, at) = harness(|_| {});
    let page = "The quick brown fox\njumps over the dog";
    for (n, want) in [None, Some("quick"), Some("The quick brown fox"), Some(page), Some(page)].into_iter().enumerate() {
        click(&mut h, at);
        assert_eq!(h.state().views[0].selected_text().as_deref(), want, "after {} clicks", n + 1);
    }
    // A pause ends the run: the next double-click selects a word again.
    h.run_steps(60);
    click(&mut h, at);
    click(&mut h, at);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"));
}

#[test]
fn quick_clicks_with_the_highlighter_mark_only_the_word() {
    let (mut h, at) = harness(|app| assert!(app.execute("comment.highlight")));
    for _ in 0..4 {
        click(&mut h, at);
        // The double-click's highlight re-renders the page; give its text layer up to 8 frames
        // to come back (still well inside egui's 0.3 s multi-click window at 1/60 s a frame), so
        // a loaded machine doesn't make the later clicks land on a page with no text yet.
        for _ in 0..8 {
            if !h.state().render_pending() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
    }
    h.run_steps(3);
    // Under load the mark can land later; wait for it (egui's clock is fixed per frame, so
    // waiting can't turn the clicks into a different run). By state, not for a fixed second
    // (#1277).
    crate::support::wait_until(&mut h, "the highlight and the page after it", |app| {
        app.session.get(app.views[0].id).is_some_and(|d| !d.info.annotations.is_empty()) && !app.render_pending()
    });
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let marks: Vec<(&str, usize)> = doc.info.annotations.iter().map(|a| (a.subtype.as_str(), a.quads.len())).collect();
    assert_eq!(marks, [("Highlight", 1)], "one highlight, on the double-clicked word");
    assert!(app.views[0].selected_text().is_none());
}

/// Press at `from`, move to `to` and release there.
fn drag(h: &mut Harness<'static, NanoPdfApp>, from: Pos2, to: Pos2) {
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for k in 1..=4 {
        h.hover_at(from + (to - from) * (k as f32 / 4.0));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

#[test]
fn native_dense_table_drag_selects_rows_in_both_directions() {
    let mut content = String::from("BT /F1 8 Tf ");
    for (column, cells) in [
        ["Assets", "Cash", "Stock", "Total"],
        ["2021A", "2035", "463", "5812"],
        ["2022A", "2514", "671", "6719"],
        ["Profit", "Sales", "Costs", "Income"],
        ["2021A", "4022", "965", "864"],
        ["2022A", "5014", "1243", "1050"],
    ]
    .iter()
    .enumerate()
    {
        for (row, cell) in cells.iter().enumerate() {
            content.push_str(&format!("1 0 0 1 {} {} Tm ({cell}) Tj ", 15 + column * 45, 174 - row * 14));
        }
    }
    content.push_str("ET");
    let (mut h, _) = harness_with(text_pdf(&content), |app| app.set_option("zoom", "200").unwrap());
    let xf = h.state().views[0].page_xform(0).unwrap();
    // Physical points, independent of the inferred reading order: first A to C in Costs.
    let from = xf.norm_to_screen(16.0 / 300.0, 22.0 / 200.0);
    let to = xf.norm_to_screen(151.0 / 300.0, 50.0 / 200.0);
    let expected = "Assets 2021A 2022A Profit 2021A 2022A\nCash 2035 2514 Sales 4022 5014\nStock 463 671 C";
    for (from, to) in [(from, to), (to, from)] {
        h.key_press(egui::Key::Escape);
        h.run_steps(60);
        drag(&mut h, from, to);
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected));
        h.event(Event::Copy);
        h.step();
        assert!(copied(&h, expected));
    }
}

#[test]
fn a_short_drag_in_a_table_gap_does_not_select_distant_rows() {
    // A producer leaves an isolated space between tables, after drawing all their
    // cells. Its geometry is in the gap but its glyph index follows the lower rows.
    let pdf = text_pdf("BT /F1 8 Tf 1 0 0 1 20 170 Tm (Upper table) Tj 1 0 0 1 20 100 Tm (Lower table) Tj 1 0 0 1 100 140 Tm ( ) Tj ET");
    let (mut h, _) = harness_with(pdf, |app| app.set_option("zoom", "200").unwrap());
    let xf = h.state().views[0].page_xform(0).unwrap();
    let from = xf.norm_to_screen(100.5 / 300.0, 56.0 / 200.0);
    let to = xf.norm_to_screen(103.0 / 300.0, 56.0 / 200.0);
    for (from, to) in [(from, to), (to, from), (from, to)] {
        h.state_mut().views[0].select_text(0, 0, 5);
        drag(&mut h, from, to);
        assert!(h.state().views[0].selected_text().is_none(), "repeated blank-space drags must clear old selections without taking unrelated rows");
    }
}

#[test]
fn a_drag_from_blank_space_starts_at_the_first_text_it_crosses() {
    let pdf = text_pdf("BT /F1 8 Tf 1 0 0 1 20 170 Tm (ABCDE) Tj 1 0 0 1 20 100 Tm (FGHIJ) Tj ET");
    for layout in ["single", "continuous"] {
        let (mut h, _) = harness_with(pdf.clone(), move |app| {
            app.set_option("layout", layout).unwrap();
            app.set_option("zoom", "200").unwrap();
        });
        let xf = h.state().views[0].page_xform(0).unwrap();
        let point = |x: f32, y: f32| xf.norm_to_screen(x / 300.0, y / 200.0);
        for (from, to, expected) in [
            (point(1.0, 26.0), point(33.0, 26.0), "ABC"),
            (point(90.0, 26.0), point(33.0, 26.0), "CDE"),
            (point(22.0, 50.0), point(22.0, 96.0), "F"),
            (point(22.0, 130.0), point(22.0, 26.0), "ABCDE\nF"),
        ] {
            h.key_press(egui::Key::Escape);
            h.run_steps(60);
            drag(&mut h, from, to);
            assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected), "layout={layout}, {from:?} -> {to:?}");
        }
        h.key_press(egui::Key::Escape);
        h.run_steps(60);
        // A single input frame can cross an entire line and finish back in blank space.
        let from = point(1.0, 26.0);
        let to = point(90.0, 26.0);
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        h.hover_at(to);
        h.run_steps(1);
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ABCDE"));
        for _ in 0..2 {
            drag(&mut h, from, point(33.0, 26.0));
            assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ABC"), "quick repeated blank starts must not become word/page clicks");
        }
    }
}

/// Click at `pos` with Shift held.
fn shift_click(h: &mut Harness<'static, NanoPdfApp>, pos: Pos2) {
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT });
    }
    h.run_steps(1);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(1);
}

/// Issue #527: ⇧-click extends the text selection to the click, keeping its anchor.
#[test]
fn shift_click_extends_the_selection_from_its_anchor() {
    let (mut h, _) = harness(|_| {});
    let glyph = |h: &Harness<'static, NanoPdfApp>, g: usize| h.state().views[0].glyph_screen_pos(0, g).expect("glyph on screen");
    // Drag over "quick" (glyphs 4..=8).
    let (q, k) = (glyph(&h, 4), glyph(&h, 8));
    drag(&mut h, q, k);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"));
    h.run_steps(60);
    // ⇧-click on the "n" of "brown": the selection runs from the anchor to it.
    let n = glyph(&h, 14);
    shift_click(&mut h, n);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick brown"));
    h.run_steps(60);
    // ⇧-click before the anchor: the anchor stays, the selection now runs back to the click.
    let t = glyph(&h, 0);
    shift_click(&mut h, t);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The q"));
    h.run_steps(60);
    // A plain click still clears it.
    click(&mut h, n);
    assert_eq!(h.state().views[0].selected_text(), None);
    h.run_steps(60);
    // ⇧-click with nothing selected selects nothing.
    shift_click(&mut h, n);
    assert_eq!(h.state().views[0].selected_text(), None);
}

/// Issue #1024: multi-click selection triggers immediately on pointer press, before release.
#[test]
fn multiclick_selects_on_pointer_press_before_release() {
    let (mut h, at) = harness(|_| {});
    // First click: press and release.
    click(&mut h, at);
    // Second click: press and HOLD (do not release).
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"), "word highlights on press");
    // Release the second click: still selected.
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"), "word stays selected on release");

    // Third click: press and HOLD.
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The quick brown fox"), "line highlights on press");
    // Release third click.
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The quick brown fox"), "line stays selected on release");
}

// Issue #1225: page-text Copy belongs in both menus and observes PDF permissions.
fn copied(h: &Harness<'static, NanoPdfApp>, want: &str) -> bool {
    h.output().platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == want))
}

/// Check that both the Edit menu and the context menu copy the selected page text.
#[test]
fn selected_text_copy_edit_and_context_menus() {
    use egui_kittest::kittest::Queryable;
    let (mut h, at) = harness(|_| {});
    click(&mut h, at);
    click(&mut h, at);
    h.state_mut().quick_tool = nanopdf_ui_egui::QuickTool::Hand;
    h.run_steps(2); // Hide floating Copy so this test can only reach menu entries.
    crate::support::open_menu(&mut h, "Edit");
    crate::support::menu_row(&h, "Copy").click();
    let mut did_copy = false;
    for _ in 0..4 {
        h.step();
        did_copy |= copied(&h, "quick");
    }
    assert!(did_copy, "Edit Copy emits the selected text");
    h.state_mut().quick_tool = nanopdf_ui_egui::QuickTool::Hand;
    h.run_steps(2); // Hide the floating bar: the remaining Copy must be in the context menu.
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    h.get_by_label_contains("Copy").click();
    let mut did_copy = false;
    for _ in 0..4 {
        h.step();
        did_copy |= copied(&h, "quick");
    }
    assert!(did_copy, "context Copy emits the selected text");
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"));
}

#[test]
fn escape_closes_an_open_menu_before_it_clears_the_selection() {
    // #3535: one Escape closed the menu and dropped the selection with it.
    let (mut h, at) = harness(|_| {});
    click(&mut h, at);
    click(&mut h, at);
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"));
    crate::support::open_menu(&mut h, "View");
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu is open");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!egui::Popup::is_any_open(&h.ctx), "Escape closes the menu");
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"), "and keeps the selection");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text(), None, "a second Escape clears it");
}

#[test]
fn selected_text_copy_command_requires_selection() {
    let (mut h, at) = harness(|_| {});
    assert!(!h.state_mut().execute("edit.copy"));
    click(&mut h, at);
    click(&mut h, at);
    assert!(h.state_mut().execute("edit.copy"));
    h.step();
    assert!(copied(&h, "quick"));
    let mut app = NanoPdfApp::new();
    assert!(!app.execute("edit.copy"));
}

#[test]
fn selected_text_copy_floating_button_honours_permissions() {
    use egui_kittest::kittest::Queryable;
    for password in ["pw", "owner"] {
        let mut doc = nanopdf_cos::Document::open(std::sync::Arc::new(two_lines())).unwrap();
        doc.set_encryption(&nanopdf_cos::NewEncryption {
            algorithm: nanopdf_cos::Algorithm::Aes256,
            user_password: "pw",
            owner_password: "owner",
            permissions: -1 ^ 0b1_0000,
            encrypt_metadata: true,
            seed: [4; 32],
        })
        .unwrap();
        let bytes = nanopdf_cos::write_full(&doc, &Default::default()).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.open_bytes("no-copy.pdf", None, bytes).unwrap();
            app.system_clipboard = false;
            app.submit_password(Some(password.into()));
            app.set_option("left", "closed").unwrap();
            app
        });
        let mut loaded = false;
        for _ in 0..200 {
            h.run_steps(2);
            if h.state_mut().views[0].select_all() {
                loaded = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(loaded);
        h.run_steps(2);
        h.get_by_label("Copy").click();
        let mut did_copy = false;
        for _ in 0..4 {
            h.step();
            did_copy |= copied(&h, "The quick brown fox\njumps over the dog");
        }
        assert_eq!(did_copy, password == "owner", "floating Copy with {password} password");
        assert_eq!(h.state_mut().execute("edit.copy"), password == "owner");
    }
}

#[test]
fn selected_text_copy_preserves_unicode_and_page_clipboard() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(|_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.system_clipboard = false;
        app.open_bytes("unicode.pdf", None, text_pdf(r"BT /F1 14 Tf 20 150 Td (caf\351) Tj ET")).unwrap();
        app
    });
    let mut loaded = false;
    for _ in 0..200 {
        h.run_steps(2);
        if h.state_mut().views[0].select_all() {
            loaded = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(loaded);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("café"));
    assert!(h.state_mut().execute("edit.copy"));
    h.step();
    assert!(copied(&h, "café"));
    assert!(h.state().page_clipboard.is_none());
    assert!(h.state_mut().execute("page.organize"));
    h.run_steps(2);
    assert!(!h.state_mut().execute("edit.copy"), "Organize retains page clipboard ownership");
    assert!(h.state_mut().execute("page.copy"));
    assert_eq!(h.state().page_clipboard.as_ref().map(|c| c.pages.clone()), Some(vec![0]));
}

/// Check that a focused search input owns Copy and the selected page text does not also consume it.
#[test]
fn selected_text_copy_keeps_focused_input_clipboard_ownership() {
    let (mut h, at) = harness(|_| {});
    click(&mut h, at);
    click(&mut h, at);
    h.state_mut().views[0].open_find();
    h.state_mut().views[0].find.as_mut().unwrap().query = "widget café".into();
    h.run_steps(3);
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("find-input")));
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(Event::Copy);
    let mut widget_copy = false;
    let mut page_copy = false;
    for _ in 0..4 {
        h.step();
        widget_copy |= copied(&h, "widget café");
        page_copy |= copied(&h, "quick");
    }
    assert!(widget_copy, "the focused text input copies its selected text");
    assert!(!page_copy, "page text must not also consume the Copy event");
}

/// `n` pages of 300×200, each ending with one line of Helvetica text near its bottom edge.
fn bottom_lines(n: usize) -> Vec<u8> {
    let mut objects = String::new();
    let mut kids = Vec::new();
    for k in 0..n {
        let (page, contents) = (4 + 2 * k, 5 + 2 * k);
        kids.push(format!("{page} 0 R"));
        let content = format!("BT /F1 14 Tf 20 20 Td (Page {} ends with this line) Tj ET", k + 1);
        objects.push_str(&format!(
            "{page} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents {contents} 0 R /Resources << /Font << /F1 3 0 R >> >> >> endobj\n\
             {contents} 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n",
            content.len()
        ));
    }
    format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [{}] /Count {n} >> endobj\n\
         3 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n{objects}trailer << /Root 1 0 R >>\n%%EOF",
        kids.join(" ")
    )
    .into_bytes()
}

/// Press at `from` and move to `to`, keeping the button down.
fn press_and_move(h: &mut Harness<'static, NanoPdfApp>, from: Pos2, to: Pos2) {
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for k in 1..=4 {
        h.hover_at(from + (to - from) * (k as f32 / 4.0));
        h.run_steps(1);
    }
}

/// One wheel event, with time to scroll (egui spreads a wheel line over a few frames).
fn wheel(h: &mut Harness<'static, NanoPdfApp>, unit: MouseWheelUnit, dy: f32) {
    h.event(Event::MouseWheel {
        unit,
        delta: egui::vec2(0.0, dy),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
    });
    h.run_steps(10);
}

/// The top edge of `page` on screen.
fn page_top(h: &Harness<'static, NanoPdfApp>, page: usize) -> f32 {
    h.state().views[0].page_screen_rect(page).expect("page on screen").min.y
}

#[test]
fn continuous_drag_selects_partial_endpoints_in_page_order_in_both_directions() {
    for (last, reverse, layout, rotation) in [
        (1, false, "continuous", "0"),
        (2, true, "continuous", "0"),
        (4, false, "continuous", "0"),
        (4, true, "continuous", "0"),
        (4, true, "two-up", "0"),
        (2, false, "continuous", "90"),
    ] {
        let (mut h, _) = harness_with(bottom_lines(last + 1), move |app| {
            app.set_option("layout", layout).unwrap();
            app.set_option("rotate", rotation).unwrap();
            app.set_option("zoom", "35").unwrap();
        });
        crate::support::wait_until(&mut h, "all endpoint text layers", |app| {
            app.views[0].glyph_screen_pos(last, 10).is_some() && !app.render_pending()
        });
        let from = h.state().views[0].glyph_screen_pos(0, 7).unwrap();
        let to = h.state().views[0].glyph_screen_pos(last, 10).unwrap();
        let (from, to) = if reverse { (to, from) } else { (from, to) };
        drag(&mut h, from, to);
        let mut expected = vec!["ends with this line".to_owned()];
        expected.extend((1..last).map(|page| format!("Page {} ends with this line", page + 1)));
        expected.push(format!("Page {} ends", last + 1));
        let expected = expected.join("\n");
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected.as_str()), "last={last}, reverse={reverse}");
        h.event(Event::Copy);
        h.step();
        assert!(copied(&h, &expected));
    }
}

#[test]
fn a_blank_press_can_enter_text_on_a_later_page() {
    let (mut h, _) = harness_with(bottom_lines(2), |app| app.set_option("zoom", "50").unwrap());
    crate::support::wait_until(&mut h, "both text layers", |app| app.views[0].glyph_screen_pos(1, 0).is_some() && !app.render_pending());
    let xf = h.state().views[0].page_xform(0).unwrap();
    let from = xf.norm_to_screen(22.0 / 300.0, 190.0 / 200.0);
    let to = h.state().views[0].glyph_screen_pos(1, 0).unwrap();
    drag(&mut h, from, to);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("P"));
}

#[test]
fn cross_page_drag_shrinks_and_crosses_back_over_its_anchor() {
    let (mut h, _) = harness_with(bottom_lines(3), |app| {
        app.set_option("zoom", "50").unwrap();
    });
    crate::support::wait_until(&mut h, "three text layers", |app| app.views[0].glyph_screen_pos(2, 10).is_some());
    let at = |h: &Harness<'static, NanoPdfApp>, page, glyph| h.state().views[0].glyph_screen_pos(page, glyph).unwrap();
    let origin = at(&h, 1, 7);
    let end = at(&h, 2, 10);
    press_and_move(&mut h, origin, end);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ends with this line\nPage 3 ends"));
    let end = at(&h, 1, 10);
    h.hover_at(end);
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ends"));
    let end = at(&h, 0, 7);
    h.hover_at(end);
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ends with this line\nPage 2 e"));
}

#[test]
fn cross_page_floating_copy_keeps_the_selection_and_copies_every_selected_page() {
    use egui_kittest::kittest::Queryable;
    let (mut h, _) = harness_with(bottom_lines(3), |app| {
        app.set_option("zoom", "50").unwrap();
    });
    crate::support::wait_until(&mut h, "last page text", |app| app.views[0].glyph_screen_pos(2, 10).is_some());
    let from = h.state().views[0].glyph_screen_pos(0, 7).unwrap();
    let to = h.state().views[0].glyph_screen_pos(2, 10).unwrap();
    drag(&mut h, from, to);
    h.run_steps(2);
    h.get_by_label("Copy").click();
    let expected = "ends with this line\nPage 2 ends with this line\nPage 3 ends";
    let mut did_copy = false;
    for _ in 0..4 {
        h.step();
        did_copy |= copied(&h, expected);
    }
    assert!(did_copy);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected));
}

#[test]
fn stationary_edge_drag_extends_across_three_pages_in_both_directions() {
    for reverse in [false, true] {
        let (mut h, _) = harness_with(bottom_lines(3), |app| {
            app.set_option("layout", "continuous").unwrap();
            app.set_option("zoom", "200").unwrap();
        });
        if reverse {
            h.state_mut().views[0].go_to_page(2);
            crate::support::wait_until(&mut h, "last page", |app| app.views[0].glyph_screen_pos(2, 10).is_some());
        }
        let page = if reverse { 2 } else { 0 };
        let view = &h.state().views[0];
        let from = view.glyph_screen_pos(page, if reverse { 10 } else { 7 }).unwrap();
        let to = view.glyph_screen_pos(page, if reverse { 7 } else { 10 }).unwrap();
        let viewport = view.viewport_rect();
        press_and_move(&mut h, from, to);
        let edge = egui::pos2(to.x, if reverse { viewport.top() + 2.0 } else { viewport.bottom() - 2.0 });
        h.hover_at(edge);
        h.run_steps(600);
        let expected = if reverse {
            "Page 1 ends with this line\nPage 2 ends with this line\nPage 3 ends"
        } else {
            "ends with this line\nPage 2 ends with this line\nPage 3 ends with this line"
        };
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected), "reverse={reverse}");
        h.event(Event::PointerButton { pos: edge, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        h.event(Event::Copy);
        h.step();
        assert!(copied(&h, expected));
    }
}

#[test]
fn cross_page_selection_clears_on_document_actions_and_survives_nanodoc_settings() {
    for action in ["escape", "tool", "edit", "credentials", "disable", "click", "close"] {
        let (mut h, _) = harness_with(bottom_lines(2), |app| {
            app.set_option("zoom", "50").unwrap();
            app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_synthetic".into(), base_url: "http://127.0.0.1:1".into() });
        });
        crate::support::wait_until(&mut h, "second page text", |app| app.views[0].glyph_screen_pos(1, 10).is_some());
        let from = h.state().views[0].glyph_screen_pos(0, 7).unwrap();
        let to = h.state().views[0].glyph_screen_pos(1, 10).unwrap();
        drag(&mut h, from, to);
        assert!(h.state().views[0].selected_text().unwrap().contains('\n'));
        match action {
            "escape" => h.key_press(egui::Key::Escape),
            "tool" => {
                h.state_mut().set_option("quick", "hand").unwrap();
            }
            "edit" => {
                h.state_mut().run_command("page.rotate");
            }
            "credentials" => h.state_mut().set_nanodoc_settings(nanodoc_client::NanoDocSettings {
                access_token: "oat_replacement".into(),
                base_url: "http://127.0.0.1:1".into(),
            }),
            "disable" => h.state_mut().set_nanodoc_settings(Default::default()),
            "click" => click(&mut h, to),
            "close" => h.state_mut().run_command("file.close"),
            _ => panic!("unexpected action {action}"),
        }
        h.run_steps(3);
        if matches!(action, "credentials" | "disable") {
            assert!(h.state().views[0].selected_text().unwrap().contains('\n'), "{action}");
        } else {
            assert!(h.state().views.iter().all(|view| view.selected_text().is_none()), "{action}");
        }
    }
}

/// Issue #721: selecting near the bottom of a page with the button held, the wheel keeps
/// scrolling while the pointer crosses the gap onto the next page and extends the selection.
#[test]
fn a_selection_drag_keeps_scrolling_over_the_gap_and_the_next_page() {
    let (mut h, _) = harness_with(bottom_lines(3), |app| {
        app.set_option("layout", "continuous").unwrap();
        app.set_option("zoom", "200").unwrap();
    });
    let glyph = |h: &Harness<'static, NanoPdfApp>, g: usize| h.state().views[0].glyph_screen_pos(0, g).expect("glyph on screen");
    // "ends" (glyphs 7..=10) in "Page 1 ends with this line".
    let (from, to) = (glyph(&h, 7), glyph(&h, 10));
    press_and_move(&mut h, from, to);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ends"));
    let (mut over_gap, mut over_next) = (false, false);
    for _ in 0..100 {
        let before = page_top(&h, 0);
        wheel(&mut h, MouseWheelUnit::Line, -0.1);
        assert!(page_top(&h, 0) < before - 0.5, "the wheel scrolls during the drag (over the gap yet: {over_gap})");
        let view = &h.state().views[0];
        let on = |page| view.page_screen_rect(page).is_some_and(|r| r.contains(to));
        over_gap |= !on(0) && !on(1);
        over_next = on(1);
        if over_next {
            break;
        }
    }
    assert!(over_gap && over_next, "the pointer crossed the gap ({over_gap}) onto the next page ({over_next})");
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("ends with this line"), "entering the paper margin has not crossed its text");
    for _ in 0..100 {
        wheel(&mut h, MouseWheelUnit::Line, -1.0);
        if h.state().views[0].selected_text().is_some_and(|text| text.starts_with("ends with this line\nPage 2")) {
            break;
        }
    }
    let held = h.state().views[0].selected_text().expect("still selected");
    assert!(held.starts_with("ends with this line\nPage 2"), "the selection reaches page 2: {held:?}");
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text(), Some(held), "releasing keeps the selection");
}

/// One 300×600 page with a line of Helvetica text at its top and another at its bottom.
fn tall_page() -> Vec<u8> {
    let content = "BT /F1 14 Tf 20 570 Td (Top line) Tj 0 -550 Td (Bottom line) Tj ET";
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 600] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    )
    .into_bytes()
}

/// Issue #1670: holding a selection drag at the bottom edge of the view scrolls it, and the
/// selection follows the pointer down to text that was off screen.
#[test]
fn a_selection_drag_held_at_the_bottom_edge_scrolls_the_view() {
    let (mut h, _) = harness_with(tall_page(), |app| {
        app.set_option("layout", "continuous").unwrap();
        app.set_option("zoom", "200").unwrap();
    });
    let view = &h.state().views[0];
    let viewport = view.viewport_rect();
    assert!(view.page_screen_rect(0).expect("page on screen").bottom() > viewport.bottom() + 100.0, "the page must not fit");
    // "Top" (glyphs 0..=2).
    let (from, to) = (view.glyph_screen_pos(0, 0).expect("glyph on screen"), view.glyph_screen_pos(0, 2).expect("glyph on screen"));
    press_and_move(&mut h, from, to);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("Top"));
    let edge = egui::pos2(to.x, viewport.bottom() - 2.0);
    let before = page_top(&h, 0);
    h.hover_at(edge);
    h.run_steps(120);
    assert!(page_top(&h, 0) < before - 100.0, "the view scrolls while the pointer rests at its edge ({before} -> {})", page_top(&h, 0));
    let held = h.state().views[0].selected_text().expect("still selected");
    // The pointer has passed the bottom baseline, so the complete row remains selected.
    assert_eq!(held, "Top line\nBottom line", "the selection reaches the complete bottom line");
    h.event(Event::PointerButton { pos: edge, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text(), Some(held), "releasing keeps the selection");
}

/// Click at `at`, then press there again and drag to `to` before releasing: a double-click drag.
fn double_click_drag(h: &mut Harness<'static, NanoPdfApp>, at: Pos2, to: Pos2) {
    click(h, at);
    press_and_move(h, at, to);
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Issue #1685: dragging after a double-click extends the selection a word at a time, and the
/// double-clicked word stays selected whichever way the drag goes.
#[test]
fn a_double_click_drag_extends_by_whole_words_both_ways() {
    let (mut h, _) = harness(|_| {});
    let glyph = |h: &Harness<'static, NanoPdfApp>, g: usize| h.state().views[0].glyph_screen_pos(0, g).expect("glyph on screen");
    // "The quick brown fox": the "u" of "quick" is glyph 5, the "o" of "brown" glyph 12.
    let (u, o) = (glyph(&h, 5), glyph(&h, 12));
    double_click_drag(&mut h, u, o);
    let right = h.state().views[0].selected_text();
    h.run_steps(60);
    double_click_drag(&mut h, o, u);
    let left = h.state().views[0].selected_text();
    assert_eq!([right.as_deref(), left.as_deref()], [Some("quick brown"); 2], "dragging right, then left");
}

/// Issue #1685: after a triple-click the drag extends a whole line at a time.
#[test]
fn a_triple_click_drag_extends_by_whole_lines() {
    let (mut h, at) = harness(|_| {});
    // A glyph inside "jumps over the dog", on the second line.
    let below = h.state().views[0].glyph_screen_pos(0, 23).expect("glyph on screen");
    click(&mut h, at);
    double_click_drag(&mut h, at, below);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The quick brown fox\njumps over the dog"));
}

/// Coalesced down/up keeps the same word/line selection as separate press and release passes.
#[test]
fn coalesced_primary_clicks_select_line_then_spaced_click_clears() {
    for coalesced in [true, false] {
        let (mut h, at) = harness(|_| {});
        h.ctx.options_mut(|o| o.max_passes = 1.try_into().unwrap());
        let id = h.state().views[0].id;
        let saved = h.state().session.get(id).unwrap().saved_bytes();
        assert!(h.state().views[0].selected_text().is_none());
        assert!(!h.state().session.get(id).unwrap().dirty);
        for want in [None, Some("quick"), Some("The quick brown fox")] {
            if coalesced {
                // Harness::event steps each queued event separately; RawInput keeps this pair together.
                h.input_mut().events.extend([true, false].map(|pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }));
                h.step();
            } else {
                click(&mut h, at);
            }
            assert_eq!(h.state().views[0].selected_text().as_deref(), want, "coalesced={coalesced}");
        }
        h.run_steps(60);
        if coalesced {
            h.input_mut().events.extend([true, false].map(|pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }));
            h.step();
        } else {
            click(&mut h, at);
        }
        assert_eq!(h.state().views[0].selected_text(), None, "a spaced click clears either gesture path");
        assert_eq!(h.state().views[0].id, id);
        let doc = h.state().session.get(id).unwrap();
        assert!(!doc.dirty);
        assert_eq!((doc.can_undo(), doc.can_redo()), (None, None));
        assert_eq!(doc.saved_bytes(), saved);
    }
}

/// Review on #2070: a click on the page in full screen waits out the double-click time before
/// it turns the page, and a link clicked meanwhile used to leave that turn pending: the link
/// jumped to page 3, then the page moved on to page 4.
#[test]
fn full_screen_link_click_cancels_the_pending_page_turn() {
    let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>";
    let four_pages = String::from_utf8(two_lines())
        .unwrap()
        .replace("/Kids [3 0 R] /Count 1", "/Kids [3 0 R 6 0 R 7 0 R 8 0 R] /Count 4")
        .replace("/Contents 4 0 R /Resources", "/Annots [9 0 R] /Contents 4 0 R /Resources")
        .replace(
            "trailer",
            &format!(
                "6 0 obj {page} endobj\n7 0 obj {page} endobj\n8 0 obj {page} endobj\n9 0 obj << /Type /Annot /Subtype /Link /Rect [200 20 280 60] /Border [0 0 0] /Dest [7 0 R /Fit] >> endobj\ntrailer"
            ),
        )
        .into_bytes();
    let (mut h, _) = harness_with(four_pages, |_| {});
    h.state_mut().apply_full_screen(true);
    crate::support::wait_until(&mut h, "the page in full screen", |app| app.views[0].glyph_screen_pos(0, 5).is_some() && !app.render_pending());
    let r = h.state().views[0].page_screen_rect(0).expect("page 1 on screen");
    let at = |x: f32, y: f32| egui::pos2(r.left() + x / 300.0 * r.width(), r.top() + (200.0 - y) / 200.0 * r.height());
    // A click on blank page area, then, within the double-click time, a click on the link.
    h.hover_at(at(150.0, 90.0));
    h.run_steps(1);
    click(&mut h, at(150.0, 90.0));
    h.run_steps(3);
    h.hover_at(at(240.0, 40.0));
    h.run_steps(1);
    click(&mut h, at(240.0, 40.0));
    h.run_steps(30);
    assert_eq!(h.state().views[0].current, 2, "the link's page, and no turn after it");
}

/// Review on #2070: in full screen a click goes forward a page, but a double-click selects the
/// word and stays: the click waits out the double-click time before turning. Turning on the first
/// click's release had sent the second click to the next page. Leaving full screen meanwhile
/// drops the pending turn.
#[test]
fn full_screen_double_click_selects_a_word_and_stays_on_the_page() {
    // The same page twice.
    let two_pages = String::from_utf8(two_lines())
        .unwrap()
        .replace("/Kids [3 0 R] /Count 1", "/Kids [3 0 R 6 0 R] /Count 2")
        .replace(
            "trailer",
            "6 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\ntrailer",
        )
        .into_bytes();
    let (mut h, _) = harness_with(two_pages, |_| {});
    h.state_mut().apply_full_screen(true);
    crate::support::wait_until(&mut h, "the page in full screen", |app| app.views[0].glyph_screen_pos(0, 5).is_some() && !app.render_pending());
    let at = h.state().views[0].glyph_screen_pos(0, 5).expect("text layer");
    h.hover_at(at);
    h.run_steps(1);

    // A double-click selects "quick" and stays on page 1, also once the double-click time is over.
    click(&mut h, at);
    click(&mut h, at);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("quick"));
    h.run_steps(30);
    assert_eq!(h.state().views[0].current, 0, "the double-click didn't turn the page");

    // A single click turns it once the double-click time is over.
    // Entering full screen again clears the selection.
    h.state_mut().apply_full_screen(false);
    h.state_mut().apply_full_screen(true);
    h.run_steps(30);
    click(&mut h, at);
    h.run_steps(30);
    assert_eq!(h.state().views[0].current, 1, "a click goes forward");

    // A click right before leaving full screen doesn't turn the page after it.
    h.state_mut().views[0].go_to_page(0);
    h.run_steps(30);
    click(&mut h, at);
    h.state_mut().apply_full_screen(false);
    h.run_steps(30);
    assert_eq!(h.state().views[0].current, 0, "no page turn after leaving");
}

fn running_matter_pages() -> Vec<u8> {
    let mut objects = String::new();
    for page in 0..2 {
        let number = 4 + page * 2;
        let body =
            format!("BT /F1 12 Tf 20 380 Td (Header) Tj 0 -180 Td (Body {}) Tj 0 -175 Td (Footer) Tj 100 -15 Td (1-1-{}) Tj ET", page + 1, page + 5);
        objects.push_str(&format!("{number} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >> endobj\n{} 0 obj << /Length {} >> stream\n{body}\nendstream endobj\n",number+1,number+1,body.len()));
    }
    format!("%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >> endobj\n3 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n{objects}trailer << /Root 1 0 R >>\n%%EOF").into_bytes()
}

fn selected_paint_at(h: &Harness<'static, NanoPdfApp>, pos: Pos2) -> bool {
    let fill = egui::Color32::from_rgba_unmultiplied(0x3A, 0x7B, 0xF0, 70);
    h.output().shapes.iter().any(|shape| match &shape.shape {
        egui::Shape::Rect(rect) => rect.fill == fill && rect.rect.contains(pos),
        egui::Shape::Path(path) => path.fill == fill && shape.shape.visual_bounding_rect().contains(pos),
        _ => false,
    })
}

#[test]
fn cross_page_highlights_and_selected_text_omit_running_matter() {
    use nanopdf_engine::text_selection::PageGlyphPosition;
    for rotation in ["0", "3"] {
        let (mut h, _) = harness_with(running_matter_pages(), move |app| {
            app.set_option("layout", "continuous").unwrap();
            app.set_option("zoom", "60").unwrap();
            if rotation == "3" {
                app.set_nanodoc_settings(nanodoc_client::NanoDocSettings {
                    access_token: "oat-synthetic".into(),
                    base_url: "http://127.0.0.1:1".into(),
                });
                assert!(app.apply_nanodoc_result(
                    app.views[0].id,
                    &nanodoc_client::ParseResult {
                        markdown: String::new(),
                        result_json: Some(serde_json::json!({"page_info":{"1":{"rotation":357},"2":{"rotation":357}}}))
                    }
                ));
            }
        });
        crate::support::wait_until(&mut h, "both running-matter layers", |app| {
            app.views[0].glyph_screen_pos(1, 16).is_some() && !app.render_pending()
        });
        let header = h.state().views[0].glyph_screen_pos(1, 0).unwrap();
        let footer = h.state().views[0].glyph_screen_pos(0, 12).unwrap();
        let number = h.state().views[0].glyph_screen_pos(0, 18).unwrap();
        let body = h.state().views[0].glyph_screen_pos(0, 6).unwrap();
        for reverse in [false, true] {
            let a = PageGlyphPosition { page: 0, glyph: 6 };
            let b = PageGlyphPosition { page: 1, glyph: 11 };
            h.state_mut().views[0].select_document_text(if reverse { b } else { a }, if reverse { a } else { b });
            h.run_steps(3);
            assert!(!selected_paint_at(&h, header), "cross-page header is still highlighted");
            assert!(!selected_paint_at(&h, footer), "cross-page footer is still highlighted");
            assert!(!selected_paint_at(&h, number), "chapter-style page number is still highlighted");
            assert!(selected_paint_at(&h, body), "body selection must remain visible");
            assert_eq!(h.state().views[0].selected_text().as_deref(), Some("Body 1\nBody 2"));
            h.event(Event::Copy);
            h.step();
            assert!(copied(&h, "Body 1\nBody 2"));
        }
        h.state_mut().views[0].select_all();
        h.run_steps(3);
        assert!(!selected_paint_at(&h, header));
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some("Body 1\nBody 2"));
        h.state_mut().views[0].select_text(1, 0, 5);
        h.run_steps(3);
        assert!(selected_paint_at(&h, header), "explicit single-page header selection remains available");
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some("Header"));
    }
}

#[test]
#[ignore = "read-only local document acceptance; set NANOPDF_RUNNING_MATTER_PDF; no screenshot or fixture is saved"]
fn supplied_document_cross_page_highlights_exclude_headers_and_page_numbers() {
    use nanopdf_engine::text_selection::PageGlyphPosition;
    use std::sync::Arc;
    let path = std::env::var_os("NANOPDF_RUNNING_MATTER_PDF").expect("set NANOPDF_RUNNING_MATTER_PDF");
    let bytes = Arc::new(std::fs::read(&path).unwrap());
    let mut renderer = nanopdf_render::PageRenderer::new(bytes.clone(), Default::default());
    let mut layers = Vec::new();
    for page in [4, 5] {
        layers.push(
            renderer
                .render(nanopdf_render::RenderRequest {
                    page,
                    kind: nanopdf_render::RequestKind::Text,
                    tile: None,
                    scale: 1.0,
                    tag: 0,
                    preview: false,
                })
                .text
                .unwrap(),
        );
    }
    let first = layers.first().unwrap();
    let second = layers.get(1).unwrap();
    let footer = first.find("1-1-5").first().unwrap().start;
    let header = second.find("募集说明书").first().unwrap().start;
    let body_first = first.find("2,991.36").first().unwrap().start;
    let body_second = second.find("920.52").first().unwrap().start;
    let original = bytes.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.open_bytes("local-acceptance.pdf", None, bytes.as_ref().clone()).unwrap();
        app.set_option("left", "closed").unwrap();
        app.set_option("layout", "continuous").unwrap();
        app.set_option("zoom", "40").unwrap();
        app.set_option("page", "5").unwrap();
        app
    });
    crate::support::wait_until(&mut h, "both supplied-document text layers", |app| {
        app.views[0].glyph_screen_pos(5, body_second).is_some() && app.views[0].glyph_screen_pos(4, footer).is_some() && !app.render_pending()
    });
    for reverse in [false, true] {
        let a = PageGlyphPosition { page: 4, glyph: body_first };
        let b = PageGlyphPosition { page: 5, glyph: body_second.saturating_add(5) };
        h.state_mut().views[0].select_document_text(if reverse { b } else { a }, if reverse { a } else { b });
        h.run_steps(3);
        let view = &h.state().views[0];
        for (page, glyph) in [(4, footer), (5, header)] {
            assert!(!selected_paint_at(&h, view.glyph_screen_pos(page, glyph).unwrap()), "running matter remains highlighted on page {}", page + 1);
        }
        for (page, glyph) in [(4, body_first), (5, body_second)] {
            assert!(selected_paint_at(&h, view.glyph_screen_pos(page, glyph).unwrap()), "table text must remain highlighted");
        }
        let selected = view.selected_text().unwrap();
        for omitted in ["募集说明书", "江苏广信感光新材料股份有限公司", "1-1-5", "1-1-6"] {
            assert!(!selected.contains(omitted));
        }
        assert!(selected.contains("2,991.36") && selected.contains("920.52"));
        h.event(Event::Copy);
        h.step();
        assert!(h.output().platform_output.commands.iter().any(|command| matches!(command,egui::OutputCommand::CopyText(text) if !text.contains("1-1-5") && !text.contains("募集说明书") && text.contains("920.52"))));
    }
    assert_eq!(std::fs::read(path).unwrap(), original.as_ref().clone());
}

fn numbered_columns_pdf() -> Vec<u8> {
    let mut objects = String::new();
    for page in 0..2 {
        let object = 4 + page * 2;
        let mut body = String::from("BT /F1 12 Tf ");
        let start = if page == 0 { 14 } else { 23 };
        let count = if page == 0 { 9 } else { 6 };
        let top = if page == 0 { 20 } else { 100 };
        for (x, column) in [(40, 0), (170, 1)] {
            let title = if column == 0 { "Number" } else { "Bank" };
            body.push_str(&format!("1 0 0 1 {x} {} Tm ({title}) Tj ", 400 - top));
            for row in 0..count {
                let value = start + row;
                let value = if column == 0 { value.to_string() } else { format!("Bank{value}") };
                body.push_str(&format!("1 0 0 1 {x} {} Tm ({value}) Tj ", 400 - top - (row + 1) * 20));
            }
        }
        if page == 1 {
            body.push_str("1 0 0 1 20 100 Tm (Paragraph after table) Tj ");
        }
        body.push_str("ET");
        objects.push_str(&format!("{object} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >> endobj\n{} 0 obj << /Length {} >> stream\n{body}\nendstream endobj\n",object+1,object+1,body.len()));
    }
    format!("%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >> endobj\n3 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n{objects}trailer << /Root 1 0 R >>\n%%EOF").into_bytes()
}

#[test]
fn table_drag_into_next_page_margin_selects_complete_passed_rows() {
    use std::sync::Arc;
    let pdf = numbered_columns_pdf();
    let mut renderer = nanopdf_render::PageRenderer::new(Arc::new(pdf.clone()), Default::default());
    let first = renderer
        .render(nanopdf_render::RenderRequest { page: 0, kind: nanopdf_render::RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false })
        .text
        .unwrap();
    let index = first.find("18").first().unwrap().start;
    let glyph = &first.glyphs[index];
    let y = (glyph.rect[1] + glyph.rect[3]) * 0.5;
    for right in [130.0, 190.0] {
        let (mut h, _) = harness_with(pdf.clone(), |app| {
            app.set_option("layout", "continuous").unwrap();
            app.set_option("zoom", "60").unwrap();
        });
        crate::support::wait_until(&mut h, "both table pages", |app| app.views[0].glyph_screen_pos(1, 10).is_some() && !app.render_pending());
        let from = h.state().views[0].page_xform(0).unwrap().norm_to_screen(25.0 / 300.0, y / 400.0);
        let to = h.state().views[0].page_xform(1).unwrap().norm_to_screen(right / 300.0, 40.0 / 400.0);
        let expected = (18..=22).map(|row| format!("{row} Bank{row}")).collect::<Vec<_>>().join("\n");
        drag(&mut h, from, to);
        h.run_steps(3);
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected.as_str()), "right={right}");
        let above = h.state().views[0].glyph_screen_pos(0, first.find("Bank17").first().unwrap().start).unwrap();
        assert!(!selected_paint_at(&h, above));
        for word in ["18", "Bank18", "22", "Bank22"] {
            let pos = h.state().views[0].glyph_screen_pos(0, first.find(word).first().unwrap().start).unwrap();
            assert!(selected_paint_at(&h, pos), "{word} must be selected");
        }
        let next = h.state().views[0].glyph_screen_pos(1, 0).unwrap();
        assert!(!selected_paint_at(&h, next));
        h.event(Event::Copy);
        h.step();
        assert!(copied(&h, &expected));
    }
}

#[test]
#[ignore = "read-only local bank document acceptance; set NANOPDF_BANK_SELECTION_PDF; saves no raster"]
fn supplied_bank_table_drag_stops_before_next_page_text_and_keeps_both_columns() {
    use std::sync::Arc;
    let path = std::env::var_os("NANOPDF_BANK_SELECTION_PDF").expect("set NANOPDF_BANK_SELECTION_PDF");
    let bytes = Arc::new(std::fs::read(&path).unwrap());
    let mut renderer = nanopdf_render::PageRenderer::new(bytes.clone(), Default::default());
    let layers: Vec<_> = (0..2)
        .map(|page| {
            renderer
                .render(nanopdf_render::RenderRequest {
                    page,
                    kind: nanopdf_render::RequestKind::Text,
                    tile: None,
                    scale: 1.0,
                    tag: 0,
                    preview: false,
                })
                .text
                .unwrap()
        })
        .collect();
    let index = layers[0].find("18").first().unwrap().start;
    let g = &layers[0].glyphs[index];
    let (x, y) = (g.rect[0] - (g.rect[3] - g.rect[1]), (g.rect[1] + g.rect[3]) * 0.5);
    let leading = layers[1].glyphs.iter().filter(|g| !g.text.trim().is_empty()).map(|g| g.rect[1]).fold(f32::INFINITY, f32::min) * 0.5;
    let original = bytes.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1400.0)).with_step_dt(1.0 / 60.0).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.open_bytes("bank-local-acceptance.pdf", None, bytes.as_ref().clone()).unwrap();
        app.set_option("layout", "continuous").unwrap();
        app.set_option("zoom", "60").unwrap();
        app.set_option("left", "closed").unwrap();
        app
    });
    crate::support::wait_until(&mut h, "bank document text", |app| app.views[0].glyph_screen_pos(1, 10).is_some() && !app.render_pending());
    let info = h.state().session.get(h.state().views[0].id).unwrap().info.clone();
    let from = h.state().views[0].page_xform(0).unwrap().norm_to_screen(x / info.pages[0].width, y / info.pages[0].height);
    let to = h.state().views[0].page_xform(1).unwrap().norm_to_screen(220.0 / info.pages[1].width, leading / info.pages[1].height);
    drag(&mut h, from, to);
    h.run_steps(3);
    let selected = h.state().views[0].selected_text().unwrap();
    let expected = [
        "18 上海银行股份有限公司",
        "19 江苏银行股份有限公司",
        "20 南京银行股份有限公司",
        "21 宁波银行股份有限公司",
        "22 重庆农村商业银行股份有限公司",
    ]
    .join("\n");
    let normalized = selected.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n");
    assert_eq!(normalized, expected);
    for word in ["北京银行股份有限公司", "杭州银行股份有限公司", "存款合同", "序号"] {
        assert!(!selected.contains(word));
    }
    for word in ["上海银行股份有限公司", "重庆农村商业银行股份有限公司"] {
        let glyph = layers[0].find(word).first().unwrap().start;
        assert!(selected_paint_at(&h, h.state().views[0].glyph_screen_pos(0, glyph).unwrap()));
    }
    for (row, name) in [
        (18, "上海银行股份有限公司"),
        (19, "江苏银行股份有限公司"),
        (20, "南京银行股份有限公司"),
        (21, "宁波银行股份有限公司"),
        (22, "重庆农村商业银行股份有限公司"),
    ] {
        let number = layers[0].find(&row.to_string())[0].clone();
        let name = layers[0].find(name)[0].start;
        let left = &layers[0].glyphs[number.end - 1];
        let right = &layers[0].glyphs[name];
        let gap = h.state().views[0]
            .page_xform(0)
            .unwrap()
            .norm_to_screen((left.rect[2] + right.rect[0]) * 0.5 / info.pages[0].width, (left.rect[1] + left.rect[3]) * 0.5 / info.pages[0].height);
        assert!(!selected_paint_at(&h, gap), "bank row {row} inter-cell gap");
    }
    for (page, word) in [(0, "北京银行股份有限公司"), (1, "序号"), (1, "存款合同")] {
        let glyph = layers[page].find(word).first().unwrap().start;
        assert!(!selected_paint_at(&h, h.state().views[0].glyph_screen_pos(page, glyph).unwrap()));
    }
    h.event(Event::Copy);
    h.step();
    assert!(copied(&h, &selected));
    assert_eq!(std::fs::read(path).unwrap(), *original);
}

#[test]
fn unnumbered_wrapped_table_drag_and_copy_follow_visual_rows_in_both_directions() {
    use std::sync::Arc;
    let mut content = String::from("BT /F1 10 Tf ");
    for (x, cells) in [
        (10, vec![(180, "Above"), (150, "Agreement"), (120, "Rules"), (90, "Logistics"), (60, "Below")]),
        (120, vec![(180, "means"), (150, "means"), (120, "means"), (90, "means"), (60, "means")]),
        (200, vec![(180, "Earlier"), (150, "First part"), (136, "continued"), (120, "Second"), (90, "Third"), (60, "Later")]),
    ] {
        for (y, text) in cells {
            content.push_str(&format!("1 0 0 1 {x} {y} Tm ({text}) Tj "));
        }
    }
    content.push_str("ET");
    let pdf = text_pdf(&content);
    let mut renderer = nanopdf_render::PageRenderer::new(Arc::new(pdf.clone()), Default::default());
    let text = renderer
        .render(nanopdf_render::RenderRequest { page: 0, kind: nanopdf_render::RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false })
        .text
        .unwrap();
    let expected = "Agreement means First part\ncontinued\nRules means Second\nLogistics";
    for reverse in [false, true] {
        let (mut h, _) = harness_with(pdf.clone(), |app| {
            app.set_option("zoom", "150").unwrap();
        });
        let start = text.find("Agreement")[0].start;
        let end = text.find("Logistics")[0].end - 1;
        let from = h.state().views[0].glyph_screen_pos(0, start).unwrap();
        let glyph = &text.glyphs[end];
        let to =
            h.state().views[0].page_xform(0).unwrap().norm_to_screen((glyph.rect[2] + 2.0) / 300.0, (glyph.rect[1] + glyph.rect[3]) * 0.5 / 200.0);
        let (from, to) = if reverse { (to, from) } else { (from, to) };
        drag(&mut h, from, to);
        h.run_steps(3);
        assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected), "reverse={reverse}");
        for word in ["Above", "Below", "Third", "Later"] {
            let at = h.state().views[0].glyph_screen_pos(0, text.find(word)[0].start).unwrap();
            assert!(!selected_paint_at(&h, at), "{word}");
        }
        for word in ["Agreement", "First part", "continued", "Rules", "Second", "Logistics"] {
            let at = h.state().views[0].glyph_screen_pos(0, text.find(word)[0].start).unwrap();
            assert!(selected_paint_at(&h, at), "{word}");
        }
        h.event(Event::Copy);
        h.step();
        assert!(copied(&h, expected));
    }
}

#[test]
#[ignore = "read-only local table acceptance; set NANOPDF_LARGE_TABLE_PDF and NANOPDF_RUNNING_MATTER_PDF; saves no raster"]
fn supplied_text_tables_drag_in_visual_order_without_other_rows() {
    use std::sync::Arc;
    for (key, page, start_word, end_word, included, excluded) in [
        (
            "NANOPDF_LARGE_TABLE_PDF",
            9,
            "受托管理协议",
            "盐田港物流公司",
            vec!["债券持有人会议规则", "深圳市盐田港股份有限公司", "深圳市盐田港保税区投资开发有限公司", "深圳梧桐山隧道有限公司"],
            vec!["天职国际会计师事务所", "债券登记机构", "盐田港资本公司", "盐田港加油站公司", "深圳市盐田港物流有限公司"],
        ),
        (
            "NANOPDF_RUNNING_MATTER_PDF",
            4,
            "序号",
            "万元",
            vec!["亏损原因", "对利润表的影响", "2,991.36", "2,568.46", "1,344.31", "减少净利润"],
            vec!["董事会第十二次会议", "二、公司的主要风险提示"],
        ),
    ] {
        let path = std::env::var_os(key).expect(key);
        let bytes = Arc::new(std::fs::read(&path).unwrap());
        let original = bytes.clone();
        let mut renderer = nanopdf_render::PageRenderer::new(bytes.clone(), Default::default());
        let text = renderer
            .render(nanopdf_render::RenderRequest { page, kind: nanopdf_render::RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false })
            .text
            .unwrap();
        // Every emitted visual line advances downwards, even in wrapped text-only tables.
        let mut bands = std::collections::BTreeMap::<u32, (f32, usize)>::new();
        for (g, line) in text.glyphs.iter().zip(&text.line_of).filter(|(g, _)| !g.text.trim().is_empty()) {
            let value = bands.entry(*line).or_default();
            value.0 += (g.rect[1] + g.rect[3]) * 0.5;
            value.1 += 1;
        }
        let ys: Vec<_> = bands.values().map(|(y, n)| *y / *n as f32).collect();
        assert!(ys.windows(2).all(|pair| pair[1] >= pair[0]), "{key}");
        let first = text.find(start_word).first().unwrap().start;
        let last = text.find(end_word).last().unwrap().end - 1;
        let expected = text.text_of(first..last + 1);
        for word in &included {
            assert!(expected.contains(word), "{key}: missing {word}: {expected}");
        }
        for word in &excluded {
            assert!(!expected.contains(word), "{key}: unexpected {word}: {expected}");
        }
        for reverse in [false, true] {
            let pdf = bytes.clone();
            let mut h =
                Harness::builder().allow_missing_glyphs().with_size(egui::vec2(1400.0, 1400.0)).with_step_dt(1.0 / 60.0).build_eframe(move |_cc| {
                    // Kittest overrides the desktop's default replacement-box policy
                    // with a font assertion. Match desktop behavior for private PDF
                    // comments using characters outside the test machine's UI faces.
                    let mut app = NanoPdfApp::new();
                    app.system_clipboard = false;
                    app.set_option("language", "en").unwrap();
                    app.open_bytes("local-table-acceptance.pdf", None, pdf.as_ref().clone()).unwrap();
                    app.set_option("left", "closed").unwrap();
                    app.set_option("zoom", "80").unwrap();
                    app.set_option("page", &(page + 1).to_string()).unwrap();
                    app
                });
            crate::support::wait_until(&mut h, "local table layer", |app| {
                app.views[0].glyph_screen_pos(page, last).is_some() && !app.render_pending()
            });
            let from = h.state().views[0].glyph_screen_pos(page, first).unwrap();
            let to = h.state().views[0].glyph_screen_pos(page, last).unwrap();
            let (from, to) = if reverse { (to, from) } else { (from, to) };
            drag(&mut h, from, to);
            h.run_steps(3);
            assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected.as_str()), "{key} reverse={reverse}");
            for word in &excluded {
                if let Some(range) = text.find(word).first() {
                    let pos = h.state().views[0].glyph_screen_pos(page, range.start).unwrap();
                    assert!(!selected_paint_at(&h, pos), "{key}: {word}");
                }
            }
            h.event(Event::Copy);
            h.step();
            assert!(copied(&h, &expected));
        }
        assert_eq!(std::fs::read(path).unwrap(), *original);
    }
}

#[test]
fn single_and_cross_page_table_highlights_leave_cell_gaps_clear() {
    use std::sync::Arc;
    let pdf = numbered_columns_pdf();
    let mut renderer = nanopdf_render::PageRenderer::new(Arc::new(pdf.clone()), Default::default());
    let texts: Vec<_> = (0..2)
        .map(|page| {
            renderer
                .render(nanopdf_render::RenderRequest {
                    page,
                    kind: nanopdf_render::RequestKind::Text,
                    tile: None,
                    scale: 1.0,
                    tag: 0,
                    preview: false,
                })
                .text
                .unwrap()
        })
        .collect();
    for cross_page in [false, true] {
        for reverse in [false, true] {
            for rotation in [0, 90] {
                let (mut h, _) = harness_with(pdf.clone(), move |app| {
                    app.set_option("layout", "continuous").unwrap();
                    app.set_option("zoom", "50").unwrap();
                    app.views[0].rotation = rotation;
                });
                crate::support::wait_until(&mut h, "both table layers", |app| {
                    app.views[0].glyph_screen_pos(1, 10).is_some() && !app.render_pending()
                });
                let last_page = usize::from(cross_page);
                let start = texts[0].find("18")[0].start;
                let end = texts[last_page].find(if cross_page { "Bank26" } else { "Bank22" })[0].end - 1;
                let from = h.state().views[0].glyph_screen_pos(0, start).unwrap();
                let to = h.state().views[0].glyph_screen_pos(last_page, end).unwrap();
                let (from, to) = if reverse { (to, from) } else { (from, to) };
                drag(&mut h, from, to);
                h.run_steps(3);
                let mut expected = (18..=22).map(|row| format!("{row} Bank{row}")).collect::<Vec<_>>();
                if cross_page {
                    expected.push("Number Bank".into());
                    expected.extend((23..=26).map(|row| format!("{row} Bank{row}")));
                }
                let expected = expected.join("\n");
                assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected.as_str()));
                for (page, rows) in [(0, 18..=22), (1, 23..=26)] {
                    if page > last_page {
                        continue;
                    }
                    for row in rows {
                        let number = texts[page].find(&row.to_string())[0].start;
                        let name = texts[page].find(&format!("Bank{row}"))[0].start;
                        let glyph = &texts[page].glyphs[number];
                        let gap =
                            h.state().views[0].page_xform(page).unwrap().norm_to_screen(110.0 / 300.0, (glyph.rect[1] + glyph.rect[3]) * 0.5 / 400.0);
                        assert!(selected_paint_at(&h, h.state().views[0].glyph_screen_pos(page, number).unwrap()));
                        assert!(selected_paint_at(&h, h.state().views[0].glyph_screen_pos(page, name).unwrap()));
                        assert!(
                            !selected_paint_at(&h, gap),
                            "cell gap: page={page} row={row} cross={cross_page} reverse={reverse} rotation={rotation}"
                        );
                    }
                }
                h.event(Event::Copy);
                h.step();
                assert!(copied(&h, &expected));
            }
        }
    }
}

#[test]
#[ignore = "read-only local financial-table acceptance; set NANOPDF_FINANCIAL_PDF and NANOPDF_FINANCIAL_CACHE; saves no raster"]
fn supplied_financial_tables_drag_in_visual_order_with_and_without_enhancement() {
    use std::sync::Arc;
    let path = std::env::var_os("NANOPDF_FINANCIAL_PDF").expect("NANOPDF_FINANCIAL_PDF");
    let cache = std::env::var_os("NANOPDF_FINANCIAL_CACHE").expect("NANOPDF_FINANCIAL_CACHE");
    let bytes = Arc::new(std::fs::read(&path).unwrap());
    let cached: serde_json::Value = serde_json::from_slice(&std::fs::read(cache).unwrap()).unwrap();
    let parsed = nanodoc_client::ParseResult { markdown: String::new(), result_json: Some(cached["result"]["result_json"].clone()) };
    let mut session = nanopdf_engine::Session::new();
    let id = session.open("local-financial.pdf", None, bytes.clone(), None).unwrap();
    let _layer = nanopdf_engine::nanodoc::NanoDocSelection::from_result(session.get(id).unwrap(), &parsed).unwrap();
    let mut renderer = nanopdf_render::PageRenderer::new(bytes.clone(), Default::default());
    let native = renderer
        .render(nanopdf_render::RenderRequest { page: 5, kind: nanopdf_render::RequestKind::Text, tile: None, scale: 1., tag: 0, preview: false })
        .text
        .unwrap();
    for enhanced in [false, true] {
        let text = native.clone();
        let first = text.nearest(36., 77.).unwrap();
        let last = text.nearest(235., 218.).unwrap();
        let expected = text.text_of(first.min(last)..first.max(last) + 1);
        assert!(expected.contains("资产负债表"), "enhanced={enhanced}: {expected}");
        assert!(expected.ends_with("96"), "enhanced={enhanced}: {expected}");
        assert!(expected.contains("利润表"), "the right table above the endpoint is included");
        for excluded in ["流动负债", "EBITDA", "现金流量表"] {
            assert!(!expected.contains(excluded), "enhanced={enhanced}: {excluded}");
        }
        for reverse in [false, true] {
            let pdf = bytes.clone();
            let result = parsed.clone();
            let mut h =
                Harness::builder().allow_missing_glyphs().with_size(egui::vec2(1400., 1400.)).with_step_dt(1. / 60.).build_eframe(move |_cc| {
                    let mut app = NanoPdfApp::new();
                    app.system_clipboard = false;
                    app.set_option("language", "en").unwrap();
                    app.open_bytes("local-financial.pdf", None, pdf.as_ref().clone()).unwrap();
                    app.set_option("left", "closed").unwrap();
                    app.set_option("zoom", "100").unwrap();
                    app.set_option("page", "6").unwrap();
                    if enhanced {
                        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat-synthetic".into(), ..Default::default() });
                        assert!(app.apply_nanodoc_result(app.views[0].id, &result));
                    }
                    app
                });
            crate::support::wait_until(&mut h, "financial text layer", |app| {
                app.views[0].glyph_screen_pos(5, last).is_some() && !app.render_pending()
            });
            let a = h.state().views[0].glyph_screen_pos(5, first).unwrap();
            let b = h.state().views[0].glyph_screen_pos(5, last).unwrap();
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            drag(&mut h, a, b);
            h.run_steps(3);
            assert_eq!(h.state().views[0].selected_text().as_deref(), Some(expected.as_str()), "enhanced={enhanced} reverse={reverse}");
            for word in ["流动负债", "EBITDA", "现金流量表"] {
                let glyph = text.find(word).first().unwrap().start;
                let at = h.state().views[0].glyph_screen_pos(5, glyph).unwrap();
                assert!(!selected_paint_at(&h, at), "{word} highlighted; enhanced={enhanced} reverse={reverse}");
            }
            h.event(Event::Copy);
            h.step();
            if enhanced {
                // The engine/tool regressions assert rich table shape; here the
                // real pointer path and displayed quads must match the endpoints.
                assert!(!h.state().views[0].selected_text().unwrap().contains("流动负债"));
            } else {
                assert!(copied(&h, &expected));
            }
        }
    }
    assert_eq!(std::fs::read(path).unwrap(), bytes.as_ref().clone());
}

/// The overlay button covers native glyphs but keeps its own cursor and press.
#[test]
fn nanodoc_copy_button_keeps_its_hand_over_native_text() {
    for tool in ["select", "column-select"] {
        let (mut h, _) = harness(move |app| {
            app.set_option("zoom", "100").unwrap();
            app.set_option("quick", tool).unwrap();
            app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_ui-synthetic".into(), ..Default::default() });
            assert!(app.apply_nanodoc_result(
                app.views[0].id,
                &nanodoc_client::ParseResult {
                    markdown: String::new(),
                    result_json: Some(serde_json::json!({"items":[{
                        "type":"paragraph","text":"Entire recognized paragraph", "locations":[{"page":1,"box":[10,40,20,90]}]
                    }]})),
                }
            ));
        });
        let xf = h.state().views[0].page_xform(0).unwrap();
        h.hover_at(xf.norm_to_screen(15. / 300., 70. / 200.));
        h.run_steps(1);
        let on_text = h.state().views[0].glyph_screen_pos(0, 2).unwrap();
        let violet = egui::Color32::from_rgb(0x67, 0x63, 0xF6);
        assert!(
            h.output()
                .shapes
                .iter()
                .any(|shape| { matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == violet && rect.rect.contains(on_text)) }),
            "fixture must place the copy button over native text"
        );
        h.hover_at(on_text);
        h.run_steps(1);
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::PointingHand, "{tool}");
        if tool == "select"
            && let Some(path) = std::env::var_os("NANOPDF_COPY_CURSOR_QA_IMAGE")
        {
            let _gpu = crate::gpu();
            h.render().unwrap().save(path).unwrap();
        }
        click(&mut h, on_text);
        assert!(copied(&h, "Entire recognized paragraph"));
        assert!(h.state().views[0].selected_text().is_none());
        h.state_mut().set_nanodoc_settings(nanodoc_client::NanoDocSettings::default());
        h.hover_at(on_text);
        h.run_steps(2);
        assert_eq!(h.output().platform_output.cursor_icon, if tool == "select" { egui::CursorIcon::Text } else { egui::CursorIcon::Crosshair });
    }
}

/// Hover block copy and native selection coexist on the same text.
#[test]
fn nanodoc_hover_button_copies_the_whole_block_and_native_actions_copy_only_selection() {
    use egui_kittest::kittest::Queryable;
    let (mut h, _) = harness(|app| {
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_ui-synthetic".into(), ..Default::default() });
        let id = app.views[0].id;
        assert!(app.apply_nanodoc_result(
            id,
            &nanodoc_client::ParseResult {
                markdown: String::new(),
                result_json: Some(serde_json::json!({"items":[{
                    "type":"paragraph","text":"Entire recognized paragraph", "locations":[{"page":1,"box":[10,30,280,90]}]
                }]}))
            }
        ));
    });
    let xf = h.state().views[0].page_xform(0).unwrap();
    let body = xf.norm_to_screen(0.2, 0.25);
    h.event(Event::PointerMoved(body));
    h.run_steps(2);
    if let Some(path) = std::env::var_os("NANOPDF_BLOCK_QA_IMAGE") {
        let _gpu = crate::gpu();
        h.render().unwrap().save(path).unwrap();
    }
    let button = xf.norm_to_screen(280. / 300., 30. / 200.) + egui::vec2(18., 14.);
    // The copy button is screen-sized and sits outside the right edge, aligned with the block top.
    let edge = xf.norm_to_screen(280. / 300., 30. / 200.) + egui::vec2(-1., 14.);
    h.hover_at(edge);
    h.run_steps(1);
    h.hover_at(edge + egui::vec2(3., 0.));
    h.run_steps(1);
    h.hover_at(button);
    h.run_steps(1);
    click(&mut h, button);
    assert!(copied(&h, "Entire recognized paragraph"));
    assert!(h.state().views[0].selected_text().is_none(), "button click must not select native text");
    let from = h.state().views[0].glyph_screen_pos(0, 0).unwrap();
    let to = h.state().views[0].glyph_screen_pos(0, 2).unwrap();
    drag(&mut h, from, to);
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The"));
    h.get_by_label("Copy").click();
    h.run_steps(1);
    assert!(copied(&h, "The"));
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The"));
    h.state_mut().set_nanodoc_settings(nanodoc_client::NanoDocSettings::default());
    h.run_steps(2);
    assert_eq!(h.state().views[0].selected_text().as_deref(), Some("The"));
    click(&mut h, button);
    assert!(!copied(&h, "Entire recognized paragraph"));
}
#[test]
fn nanodoc_hover_button_copies_complete_html_table_without_character_data() {
    let mut h = html_table_harness();
    let xf = h.state().views[0].page_xform(0).unwrap();
    h.event(Event::PointerMoved(xf.norm_to_screen(0.2, 0.25)));
    h.run_steps(2);
    // The synthetic table has bounds [10,10,200,70].
    let button = xf.norm_to_screen(200. / 300., 10. / 200.) + egui::vec2(18., 14.);
    click(&mut h, button);
    assert!(copied(&h, "Name\tQty\nApple\t12"));
}

#[test]
fn nanodoc_zoomed_out_button_remains_visible_and_copies_outside_the_page() {
    let (mut h, _) = harness(|app| {
        app.set_option("zoom", "20").unwrap();
        // The floating hotbar otherwise covers most of this tiny first page.
        app.set_option("hotbar-side", "left").unwrap();
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_ui-synthetic".into(), ..Default::default() });
        assert!(app.apply_nanodoc_result(
            app.views[0].id,
            &nanodoc_client::ParseResult {
                markdown: String::new(),
                result_json: Some(serde_json::json!({"items":[{
                    "type":"table", "locations":[{"page":1,"box":[10,10,290,190]}],
                    "table_body":"<table><tr><td>Complete small table</td></tr></table>"
                }]})),
            }
        ));
    });
    for zoom in ["20", "8"] {
        h.state_mut().set_option("zoom", zoom).unwrap();
        h.run_steps(2);
        let xf = h.state().views[0].page_xform(0).unwrap();
        h.hover_at(xf.norm_to_screen(0.5, 0.5));
        h.run_steps(1);
        let button = xf.norm_to_screen(290. / 300., 10. / 200.) + egui::vec2(18., 14.);
        assert!(!xf.rect.contains(button));
        let violet = egui::Color32::from_rgb(0x67, 0x63, 0xF6);
        let visible_button = |h: &Harness<'_, NanoPdfApp>| {
            h.output().shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => rect.fill == violet && rect.rect.contains(button) && shape.clip_rect.contains_rect(rect.rect),
                _ => false,
            })
        };
        assert!(visible_button(&h), "low zoom must not remove or clip the copy button: zoom={zoom}");
        h.hover_at(button);
        h.run_steps(1);
        assert!(visible_button(&h), "moving outside the page onto the button keeps it visible");
        if zoom == "20"
            && let Some(path) = std::env::var_os("NANOPDF_SMALL_BLOCK_QA_IMAGE")
        {
            let _gpu = crate::gpu();
            h.render().unwrap().save(path).unwrap();
        }
        click(&mut h, button);
        assert!(copied(&h, "Complete small table"));
        assert!(h.state().views[0].selected_text().is_none());
    }
}

#[test]
fn nanodoc_whole_table_hover_highlights_all_copy_parts_on_the_first_frame() {
    let (mut h, _) = harness_with(bottom_lines(2), |app| {
        app.set_option("layout", "continuous").unwrap();
        app.set_option("zoom", "100").unwrap();
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_ui-synthetic".into(), ..Default::default() });
        assert!(app.apply_nanodoc_result(
            app.views[0].id,
            &nanodoc_client::ParseResult {
                markdown: String::new(),
                result_json: Some(serde_json::json!({"items":[
                    {"type":"table","locations":[
                        {"page":1,"box":[10,10,150,50]}, {"page":1,"box":[10,80,150,120]}, {"page":2,"box":[10,10,150,50]}
                    ],"table_body":"<table><tr><td>First part</td></tr><tr><td>Second part</td></tr></table>"},
                    {"type":"table","locations":[{"page":1,"box":[210,10,270,50]}],"table_body":"<table><tr><td>Unrelated</td></tr></table>"}
                ]})),
            }
        ));
    });
    let fill = egui::Color32::from_rgb(0x67, 0x63, 0xF6).gamma_multiply(0.09);
    for (page, y) in [(1, 30.), (0, 100.), (0, 30.)] {
        let xf = h.state().views[0].page_xform(page).unwrap();
        h.hover_at(xf.norm_to_screen(0.2, y / 200.));
        h.run_steps(1);
        for (part_page, part_y) in [(0, 30.), (0, 100.), (1, 30.)] {
            let at = h.state().views[0].page_xform(part_page).unwrap().norm_to_screen(0.2, part_y / 200.);
            assert!(
                h.output().shapes.iter().any(
                    |shape| matches!(&shape.shape,egui::Shape::Path(path) if path.fill == fill && shape.shape.visual_bounding_rect().contains(at))
                ),
                "copy part on page {part_page} must highlight when hovering page {page}"
            );
        }
        let other = h.state().views[0].page_xform(0).unwrap().norm_to_screen(0.8, 0.15);
        assert!(
            !h.output().shapes.iter().any(
                |shape| matches!(&shape.shape,egui::Shape::Path(path) if path.fill == fill && shape.shape.visual_bounding_rect().contains(other))
            )
        );
    }
    let second_page = h.state().views[0].page_xform(1).unwrap();
    h.hover_at(second_page.norm_to_screen(0.2, 0.15));
    h.run_steps(1);
    let button = second_page.norm_to_screen(0.5, 0.05) + egui::vec2(18., 14.);
    h.hover_at(button);
    h.event(Event::PointerButton { pos: button, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    let highlighted = h.output().shapes.iter().filter(|shape| matches!(&shape.shape,egui::Shape::Path(path) if path.fill == fill)).count();
    assert_eq!(highlighted, 3, "all copy parts remain highlighted while the later-page button is pressed");
    h.event(Event::PointerButton { pos: button, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(copied(&h, "First part\nSecond part"));
    if let Some(path) = std::env::var_os("NANOPDF_TABLE_SCOPE_QA_IMAGE") {
        let _gpu = crate::gpu();
        h.render().unwrap().save(path).unwrap();
    }
    let xf = h.state().views[0].page_xform(0).unwrap();
    // Hover the second location on this page, and copy through its own adjacent button.
    h.hover_at(xf.norm_to_screen(0.2, 0.5));
    h.run_steps(1);
    let button = xf.norm_to_screen(0.5, 0.4) + egui::vec2(18., 14.);
    click(&mut h, button);
    assert!(copied(&h, "First part\nSecond part"));
    h.hover_at(xf.norm_to_screen(0.8, 0.8));
    h.run_steps(1);
    assert!(!h.output().shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::Path(path) if path.fill == fill)));
}

#[test]
fn nanodoc_layout_overlay_and_hover_labels_do_not_overlap() {
    let (mut h, _) = harness(|app| {
        app.set_option("zoom", "100").unwrap();
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "oat_ui-synthetic".into(), ..Default::default() });
        assert!(app.apply_nanodoc_result(
            app.views[0].id,
            &nanodoc_client::ParseResult {
                markdown: String::new(),
                result_json: Some(serde_json::json!({"items":[
                    {"type":"paragraph","text":"First block","locations":[{"page":1,"box":[10,30,280,80]}]},
                    {"type":"figure","locations":[{"page":1,"box":[10,110,280,160]}]}
                ]})),
            }
        ));
        app.set_option("nanodoc-overlay", "on").unwrap();
    });
    let label_texts = |h: &Harness<'_, NanoPdfApp>| -> Vec<(String, egui::Rect)> {
        h.output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if matches!(text.galley.text(), "1 paragraph" | "2 figure" | "paragraph" | "figure") => {
                    Some((text.galley.text().to_owned(), shape.shape.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect()
    };

    h.hover_at(egui::pos2(0.0, 0.0));
    h.run_steps(1);
    let initial = label_texts(&h);
    assert_eq!(initial.iter().filter(|(t, _)| t == "1 paragraph").count(), 1);
    assert_eq!(initial.iter().filter(|(t, _)| t == "2 figure").count(), 1);
    assert!(initial.iter().all(|(t, _)| t == "1 paragraph" || t == "2 figure"));

    let xf = h.state().views[0].page_xform(0).unwrap();
    h.hover_at(xf.norm_to_screen(0.5, 55. / 200.));
    h.run_steps(1);
    let hovered_first = label_texts(&h);
    assert_eq!(hovered_first.iter().filter(|(t, _)| t == "1 paragraph").count(), 1, "got: {hovered_first:?}");
    assert_eq!(hovered_first.iter().filter(|(t, _)| t == "2 figure").count(), 1, "got: {hovered_first:?}");
    assert!(!hovered_first.iter().any(|(t, _)| t == "paragraph" || t == "figure"), "got: {hovered_first:?}");

    h.hover_at(xf.norm_to_screen(0.5, 135. / 200.));
    h.run_steps(1);
    let hovered_second = label_texts(&h);
    assert_eq!(hovered_second.iter().filter(|(t, _)| t == "1 paragraph").count(), 1, "got: {hovered_second:?}");
    assert_eq!(hovered_second.iter().filter(|(t, _)| t == "2 figure").count(), 1, "got: {hovered_second:?}");
    assert!(!hovered_second.iter().any(|(t, _)| t == "paragraph" || t == "figure"), "got: {hovered_second:?}");

    h.state_mut().set_option("nanodoc-overlay", "off").unwrap();
    h.run_steps(1);
    let hover_only = label_texts(&h);
    assert_eq!(hover_only.iter().filter(|(t, _)| t == "figure").count(), 1, "got: {hover_only:?}");
    assert!(!hover_only.iter().any(|(t, _)| t == "1 paragraph" || t == "2 figure"), "got: {hover_only:?}");
}
