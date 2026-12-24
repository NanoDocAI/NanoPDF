//! Compare files in the real shell (egui_kittest): the dialog, the Compare panel, marks and
//! the report.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use nanopdf_engine::Session;
use nanopdf_ui_egui::{NanoPdfApp, RightPanel};

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{prefix}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_local_compare(h: &mut Harness<'static, NanoPdfApp>) {
    crate::support::wait_until(h, "local comparison", |app| {
        app.active_compare_session().is_some_and(|s| s.pending_local.is_none())
            && app.active_compare().is_some_and(|c| matches!(c.outcome, nanopdf_engine::compare::CompareOutcome::Local { .. }))
    });
}

#[test]
fn compare_two_versions() {
    let s = Session::new();
    let v1 = s.create_from_text("t", "Delivery within five days. Returns accepted.").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Delivery within three days. Returns accepted for a week.").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_label("Compare Files");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    assert_eq!(h.state().right, Some(RightPanel::Compare));
    assert_eq!(h.state().toast.clone().unwrap().0, "2 differences found");
    h.get_by_label("2 Replaced");
    h.get_by_label("\"five\" → \"three\"").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));
    let i = h.state().active_ids().unwrap().0;
    assert_eq!(h.state().views[i].compare_marks.len(), 2);
    // Side by side only: the old file's half shades its side of the changes and keeps zoom
    // synchronized across both panes; Side by side / New file only / Mark as comments are omitted.
    assert!(h.state().active_compare().unwrap().side_by_side, "compare always displays side by side");
    assert!(h.query_by_label("Side by side").is_none());
    assert!(h.query_by_label("New file only").is_none());
    assert!(h.query_by_label("Mark as comments").is_none());
    let old_i = h.state().views.iter().position(|v| v.id == h.state().active_compare().unwrap().old).unwrap();
    assert_eq!(h.state().views[old_i].compare_marks.len(), 2, "replaced words shaded on the old file too");
    assert!(h.state().views[old_i].flash.is_some(), "the old half jumped to the change");
    h.state_mut().views[i].set_zoom(1.5);
    h.run_steps(3);
    assert!((h.state().views[old_i].zoom - 1.5).abs() < 0.01, "zooming the new half syncs the old half");
    h.state_mut().views[old_i].set_zoom(2.0);
    h.run_steps(2);
    assert!((h.state().views[i].zoom - 2.0).abs() < 0.01, "zooming the old half syncs the new half");
    h.get_by_label("Report…").click();
    h.run_steps(3);
    assert_eq!(h.state().session.get(h.state().active_ids().unwrap().1).unwrap().name, "Compare Report.pdf");
}

/// Two versions compared side by side (old `v1.pdf` left, new `v2.pdf` right).
fn side_by_side() -> Harness<'static, NanoPdfApp> {
    let s = Session::new();
    let v1 = s.create_from_text("t", "Delivery within five days. Returns accepted.").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Delivery within three days. Returns accepted for a week.").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    assert!(h.state().active_compare().unwrap().side_by_side);
    h
}

/// #3915: a half that closes its own tab while it draws (its snapshot bar's Close sets
/// `close_requested`) must not leave the frame indexing the closed tab, and must exit compare cleanly.
#[test]
fn closing_either_half_of_a_side_by_side_comparison_keeps_the_app_running() {
    for (half, name) in [(1, "v2.pdf"), (0, "v1.pdf")] {
        let mut h = side_by_side();
        let c = h.state().active_compare().unwrap();
        let id = if half == 1 { c.new } else { c.old };
        let i = h.state().views.iter().position(|v| v.id == id).unwrap();
        h.state_mut().views[i].close_requested = true;
        h.run_steps(3);
        let s = h.state();
        assert_eq!(s.views.len(), 1, "the {name} tab closed");
        assert!(s.views.iter().all(|v| v.id != id));
        assert!(s.compare_sessions.is_empty(), "closing {name} exits compare");
        assert!(s.right.is_none(), "closing {name} closes the Compare right panel");
        assert!(s.views[0].compare_marks.is_empty(), "surviving tab clears compare overlays");
    }
}

/// Two versions whose differences are of both kinds: a replaced word (text) and a rectangle
/// drawn far below the text (visual only, no text change explains it).
fn text_and_visual_versions() -> (Vec<u8>, Vec<u8>) {
    let mut s = Session::new();
    let v1 = s.create_from_text("t", "Delivery within five days. Returns accepted.").unwrap().to_vec();
    let text = s.create_from_text("t", "Delivery within three days. Returns accepted.").unwrap();
    let id = s.open("v2.pdf", None, text, None).unwrap();
    let square = nanopdf_engine::Shape::Rectangle { rect: [100.0, 80.0, 300.0, 200.0] };
    let style = nanopdf_engine::Style::default_for(&square);
    let new = nanopdf_engine::NewAnnotation { page: 0, shape: square, style, contents: String::new(), author: "Ada".into() };
    s.apply(id, nanopdf_engine::Edit::AddAnnotation(new)).unwrap();
    (v1, s.save_bytes(id).unwrap().to_vec())
}

/// The Compare panel's Show: Text / Visual filter, on both halves: Text takes the text changes
/// out of the list and the shading, Visual takes the visual differences (counted, never listed)
/// out of the shading, and each brings them back.
#[test]
fn compare_filters_hide_text_or_visual_changes() {
    let (v1, v2) = text_and_visual_versions();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    h.state_mut().compare_old = h.state().views.first().map(|v| v.id);
    h.state_mut().run_compare();
    h.run_steps(3);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    let new_i = h.state().active_ids().unwrap().0;
    let old_i = h.state().views.iter().position(|v| v.id == h.state().active_compare().unwrap().old).unwrap();
    // Visual differences are shaded orange (compare_ui::VISUAL), text changes in their kind's colour.
    let visual = egui::Color32::from_rgb(0xF0, 0x8C, 0x1A);
    let kinds = |h: &Harness<'_, NanoPdfApp>, i: usize| {
        let marks = &h.state().views[i].compare_marks;
        (marks.iter().filter(|m| m.2 != visual).count(), marks.iter().filter(|m| m.2 == visual).count())
    };
    let (text_new, visual_new) = kinds(&h, new_i);
    let (text_old, visual_old) = kinds(&h, old_i);
    assert!(text_new > 0 && visual_new > 0, "the fixture has both kinds on the new file: {text_new} text, {visual_new} visual");
    assert!(text_old > 0 && visual_old > 0, "and on the old file: {text_old} text, {visual_old} visual");
    h.get_by_label("\"five\" → \"three\"");

    h.get_by_label("Text").click();
    h.run_steps(2);
    assert!(h.query_by_label("\"five\" → \"three\"").is_none(), "text changes leave the list");
    assert_eq!(kinds(&h, new_i), (0, visual_new), "and the new file's shading");
    assert_eq!(kinds(&h, old_i), (0, visual_old), "and the old file's");

    h.get_by_label("Visual").click();
    h.run_steps(2);
    assert_eq!(kinds(&h, new_i), (0, 0));
    assert_eq!(kinds(&h, old_i), (0, 0));

    h.get_by_label("Text").click();
    h.run_steps(2);
    h.get_by_label("\"five\" → \"three\"");
    assert_eq!(kinds(&h, new_i), (text_new, 0), "text back, visual still hidden");
    assert_eq!(kinds(&h, old_i), (text_old, 0));
}

/// Writes a screenshot of the Compare panel when NANOPDF_SHOT is set (for review).
#[test]
fn compare_panel_screenshot() {
    let Ok(out) = std::env::var("NANOPDF_SHOT") else { return };
    let _gpu = crate::gpu();
    let s = Session::new();
    let v1 = s.create_from_text("t", "Delivery within five days. Returns accepted.").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Delivery within three days. Returns accepted for a week.").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    h.state_mut().compare_old = h.state().views.first().map(|v| v.id);
    h.state_mut().run_compare();
    for _ in 0..20 {
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    h.render().unwrap().save(out).unwrap();
}

#[test]
fn pdfa_dialog_verifies_and_converts() {
    let doc = Session::new().create_from_text("t", "Keep forever").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("keep.pdf", None, doc.clone()).unwrap();
        app
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("standards.pdfa"));
    h.run_steps(2);
    h.get_by_label("Declared conformance: none");
    assert!(h.query_by_label("Remove PDF/A identification").is_none(), "nothing to remove yet");
    h.get_by_label("Verify").click();
    h.run_steps(3);
    h.get_by_label("The document has no XMP metadata");
    h.get_by_label("Save as PDF/A").click();
    h.run_steps(3);
    h.get_by_label("Declared conformance: PDF/A-2b");
    let issues = h.state().pdfa.issues.clone().unwrap();
    assert!(issues.iter().all(|i| !i.fixable), "{issues:?}");
    let id = h.state().active_ids().unwrap().1;
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Save as PDF/A-2b"));
    h.get_by_label("Remove PDF/A identification").click();
    h.run_steps(3);
    h.get_by_label("Declared conformance: none");
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Remove PDF/A identification"));
}

/// A one-page PDF whose XMP declares the given `pdfaid`/`pdfuaid` attributes.
fn declaring(ids: &str) -> Vec<u8> {
    let xmp = format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
         xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\" {ids}/></rdf:RDF>"
    );
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Resources << >> >>".to_string(),
        format!("<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream", xmp.len()),
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
    for o in offsets {
        pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    pdf
}

#[test]
fn pdfa_dialog_shows_a_declared_pdfua() {
    // The dialog read only the PDF/A identification, so a PDF/UA-1 document showed "none" (#1309).
    for (ids, shown) in [
        ("pdfuaid:part=\"1\"", "Declared conformance: PDF/UA-1"),
        ("pdfaid:part=\"2\" pdfaid:conformance=\"B\" pdfuaid:part=\"1\"", "Declared conformance: PDF/A-2b, PDF/UA-1"),
    ] {
        let doc = declaring(ids);
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.open_bytes("ua.pdf", None, doc.clone()).unwrap();
            app
        });
        h.run_steps(4);
        assert!(h.state_mut().execute("standards.pdfa"));
        h.run_steps(2);
        h.get_by_label(shown);
    }
}

#[test]
fn export_to_word_html_and_rtf() {
    let doc = Session::new().create_from_text("t", "Exported words").unwrap().to_vec();
    let dir = std::env::temp_dir().join(format!("nanopdf-office-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = NanoPdfApp::new();
    app.set_option("language", "en").unwrap();
    app.open_bytes("e.pdf", None, doc).unwrap();
    for ext in ["docx", "pptx", "html", "rtf"] {
        let out = dir.join(format!("e.{ext}"));
        app.save_override = Some(out.to_string_lossy().into_owned());
        assert!(app.execute(&format!("export.{ext}")));
        assert!(std::fs::metadata(&out).unwrap().len() > 40, "{ext}");
    }
    assert!(std::fs::read_to_string(dir.join("e.html")).unwrap().contains("Exported words"));
}

#[test]
fn compare_dialog_supports_swap_single_tab_disk_path_and_nanodoc_login_gate() {
    let s = Session::new();
    let v1 = s.create_from_text("t", "Baseline document text").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Revised document text").unwrap().to_vec();
    let dir = TempDir::new("nanopdf-compare-disk");
    let disk_old = dir.0.join("disk-old.pdf");
    std::fs::write(&disk_old, &v1).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        // Only one tab open initially.
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_label("Compare Files");

    // Pick old file from disk via CompareSource::Path and test Swap button.
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_old.clone()));
    h.run_steps(2);
    let old_before = h.state().compare_draft.old.clone();
    let new_before = h.state().compare_draft.new.clone();
    h.get_by_label("Swap old and new files").click();
    h.run_steps(2);
    assert_eq!(h.state().compare_draft.old, new_before);
    assert_eq!(h.state().compare_draft.new, old_before);
    // Swap back so disk_old is old and v2.pdf is new.
    h.get_by_label("Swap old and new files").click();
    h.run_steps(2);

    // In the Compare Files dialog, the NanoDoc badge is a non-interactive always-lit feature intro
    // (defaulting NanoDoc on), rather than a toggle switch.
    assert!(h.state().compare_draft.nanodoc_enabled);
    h.get_by_label("NanoDoc Cloud Comparison");
    h.get_by_label("Semantic paragraph, table, header/footer, and typo comparison via NanoDoc.");
    assert!(h.query_by_label("Local Fast Comparison").is_none());
    assert!(h.query_by_label("NanoDoc cloud comparison").is_none());

    // Clicking Compare loads disk-old.pdf internally, automatically prompts NanoDoc login while signed out,
    // and cancelling keeps the local compare workspace active.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(h.state().compare_draft.pending_login_enable);
    h.get_by_label("Sign in to NanoDoc");
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    assert!(h.query_by_label("Sign in to NanoDoc").is_none());
    assert!(!h.state().compare_draft.pending_login_enable);
    assert_eq!(h.state().views.len(), 1);
    let old_doc_id = h.state().active_compare().unwrap().old;
    assert!(h.state().session.get(old_doc_id).is_some());
    assert!(h.state().active_compare().unwrap().side_by_side);
    assert_eq!(h.state().toast.clone().unwrap().0, "1 difference found");
    // Side-by-side compare hides the floating quick bars and exposes "Exit compare" in the top bar.
    assert!(h.query_by_label("Hand (H)").is_none());
    let host_doc_id = h.state().views[0].id;
    h.get_by_label("Exit compare").click();
    h.run_steps(2);
    assert!(h.state().active_compare().is_none());
    assert!(h.state().right.is_none());
    assert!(h.state().views.is_empty(), "Exit compare closes the comparison window instead of switching to single-doc view");
    assert!(h.state().session.get(old_doc_id).is_none(), "companion document closes on Exit compare");
    assert!(h.state().session.get(host_doc_id).is_none(), "comparison host tab closes on Exit compare");
    h.get_by_label_contains("Welcome to NanoPDF");
}

#[test]
fn swapped_disk_compare_keeps_host_tab_handles_new_file_only_and_promotes_only_on_mark() {
    let s = Session::new();
    let v_a = s.create_from_text("t", "Baseline version text").unwrap().to_vec();
    let v_b = s.create_from_text("t", "Revised version text").unwrap().to_vec();
    let dir = TempDir::new("nanopdf-compare-swap");
    let disk_b = dir.0.join("disk-b.pdf");
    std::fs::write(&disk_b, &v_b).unwrap();

    let v_a_init = v_a.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("doc-a.pdf", None, v_a_init.clone()).unwrap();
        app
    });
    h.run_steps(4);
    let doc_a_id = h.state().views[0].id;
    h.state_mut().views[0].set_zoom(1.5);
    h.run_steps(2);

    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_b.clone()));
    h.run_steps(2);
    h.get_by_label("Swap old and new files").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);

    // Host tab remains doc-a.pdf with no extra tab added.
    assert_eq!(h.state().views.len(), 1);
    assert_eq!(h.state().active_ids().map(|(_, id)| id), Some(doc_a_id));
    let (old_id, new_id) = {
        let cmp = h.state().active_compare().unwrap();
        (cmp.old, cmp.new)
    };
    assert_eq!(old_id, doc_a_id);
    assert_ne!(new_id, doc_a_id);

    // Swapped disk compare always opens side by side without Side by side / New file only / Mark as comments.
    assert!(h.state().active_compare().unwrap().side_by_side);
    assert!(h.query_by_label("New file only").is_none());
    assert!(h.query_by_label("Side by side").is_none());
    assert!(h.query_by_label("Mark as comments").is_none());

    // Exiting compare closes the comparison window (host tab + companion) instead of leaving single-doc view.
    h.get_by_label("Exit compare").click();
    h.run_steps(2);
    assert!(h.state().views.is_empty());
    assert!(h.state().compare_sessions.is_empty());
    assert!(h.state().right.is_none());
    assert!(h.state().session.get(new_id).is_none());
    assert!(h.state().session.get(doc_a_id).is_none());

    // Re-open doc-a.pdf, start swapped compare again, and verify closing the host tab exits compare cleanly.
    h.state_mut().open_bytes("doc-a.pdf", None, v_a).unwrap();
    h.run_steps(2);
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_b));
    h.run_steps(2);
    h.get_by_label("Swap old and new files").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    let new_id_2 = h.state().active_compare().unwrap().new;
    assert_eq!(h.state().views.len(), 1);
    assert!(h.state().session.get(new_id_2).is_some());

    h.state_mut().close_tab(0);
    h.run_steps(2);
    assert!(h.state().compare_sessions.is_empty());
    assert!(h.state().right.is_none());
    assert!(h.state().session.get(new_id_2).is_none());
}

#[test]
fn closing_host_tab_cleans_up_internal_companion_and_exits_compare() {
    let s = Session::new();
    let v1 = s.create_from_text("t", "Baseline text").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Updated text").unwrap().to_vec();
    let dir = TempDir::new("nanopdf-compare-close-host");
    let disk_old = dir.0.join("disk-old.pdf");
    std::fs::write(&disk_old, &v1).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_old.clone()));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    wait_local_compare(&mut h);

    let comp_id = h.state().active_compare().unwrap().old;
    assert_eq!(h.state().views.len(), 1);
    assert!(h.state().session.get(comp_id).is_some());

    h.state_mut().close_tab(0);
    h.run_steps(2);
    assert!(h.state().views.is_empty());
    assert!(h.state().compare_sessions.is_empty());
    assert!(h.state().right.is_none());
    assert!(h.state().session.get(comp_id).is_none());
}

#[test]
fn open_partner_tab_panel_offers_return_to_compare_and_keeps_quick_bar() {
    let mut h = side_by_side();
    let old_id = h.state().active_compare().unwrap().old;
    let new_id = h.state().active_compare().unwrap().new;
    let old_idx = h.state().views.iter().position(|v| v.id == old_id).unwrap();
    h.state_mut().active = Some(old_idx);
    h.run_steps(2);

    // Viewing the non-host partner tab restores its single-document quick bar and offers Return to compare.
    h.get_by_label("Hand (H)");
    h.get_by_label("Return to compare").click();
    h.run_steps(2);
    assert_eq!(h.state().active_ids().map(|(_, id)| id), Some(new_id));
    h.get_by_label("Exit compare");
}

#[test]
fn nanodoc_compare_rail_filter_drawer_marking_and_report() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Original clause").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Updated clause").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    // Verify reading order, no diagnostic parentheses in drawer, and 0.2.11 category-header "All N" layout.
    let long_clause = "This is a deliberately long paragraph difference snippet exceeding forty eight characters without truncation";
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {
                "id": 1,
                "main_type": "faulty_wording",
                "left": [{
                    "page": 0,
                    "location": [40.0, 100.0, 200.0, 120.0],
                    "source_text": "clause"
                }],
                "right": [{
                    "page": 0,
                    "location": [40.0, 100.0, 200.0, 120.0],
                    "source_text": "claues",
                    "ranges": [{"start": 0, "end": 6, "text": "claues", "geometry": {"spans": [{"page": 0, "box": [40.0, 100.0, 90.0, 116.0]}]}}]
                }]
            },
            {
                "id": 0,
                "main_type": "chars_replace",
                "left": [{
                    "page": 0,
                    "location": [40.0, 60.0, 200.0, 80.0],
                    "source_text": "Original",
                    "ranges": [{"start": 0, "end": 8, "text": "Original", "geometry": {"spans": [{"page": 0, "box": [40.0, 60.0, 100.0, 76.0]}]}}]
                }],
                "right": [{
                    "page": 0,
                    "location": [40.0, 60.0, 200.0, 80.0],
                    "source_text": "Updated",
                    "ranges": [{"start": 0, "end": 7, "text": "Updated", "geometry": {"spans": [{"page": 0, "box": [40.0, 60.0, 100.0, 76.0]}]}}]
                }]
            },
            {
                "id": 2,
                "main_type": "para_delete",
                "left": [{
                    "page": 0,
                    "location": [40.0, 140.0, 200.0, 160.0],
                    "source_text": long_clause
                }],
                "right": []
            }
        ]
    }))
    .unwrap();

    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        let mut cmp = nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false);
        cmp.selected = Some(0);
        app.set_compare_state(cmp);
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);
    assert!(h.query_by_label("Hand (H)").is_none());
    h.get_by_label("Exit compare");
    h.get_by_label("Differences");
    h.get_by_label("1 Changed");
    h.get_by_label("0 Added");
    h.get_by_label("1 Removed");
    h.get_by_label("1 Typo");
    h.get_by_label("1. Paragraph text changed");
    h.get_by_label("Left: Original");
    h.get_by_label("Right: Updated");
    h.get_by_label("2. Typo");
    h.get_by_label("3. Paragraph removed");
    h.get_by_label(&format!("Left: {long_clause}"));
    // SDK 0.2.10: drawer does not append parenthetical diagnostic notes like `(Source text does not match...)`.
    assert!(h.query_by_label("Source text does not match the document; cannot highlight precisely").is_none());

    // Filter popover opens from top bar, shows "All  2" for Paragraph differences, and filters to faulty_wording.
    h.get_by_label("All differences (3)").click();
    h.run_steps(2);
    h.get_by_label("Click a number to filter what is shown");
    h.get_by_label("Paragraph differences");
    h.get_by_label("All  2");
    h.get_by_label("Paragraph text changed  1");
    h.get_by_label("Paragraph removed  1");
    h.get_by_label("Typo  1").click();
    h.run_steps(4);
    assert_eq!(h.state().active_compare().unwrap().filtered_indices(), vec![1]);
    // Switching to a filter that excludes the previous item auto-selects item 1 (`index 1`) and keeps leader lines active.
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));
    assert_eq!(h.state().active_compare().unwrap().index_input, "1");
    assert!(h.state().active_compare().unwrap().leader_anim.left.is_some());
    assert!(h.state().active_compare().unwrap().leader_anim.right.is_some());

    // Reset filter via drawer's "Show all" keeps current selected item (index 1, now 2 / 3).
    h.get_by_label("Show all").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().filtered_indices(), vec![0, 1, 2]);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));
    assert_eq!(h.state().active_compare().unwrap().index_input, "2");

    // Stepper Previous difference returns to 0 and Next moves back to 1.
    // Like Web, NanoDoc mode highlights only the active item with soft fills (no border stroke/flash).
    h.get_by_label("Previous difference").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));
    assert!(h.state().views[0].flash.is_none());
    assert!(h.state().views[1].flash.is_none());
    assert_eq!(h.state().views[1].compare_marks.len(), 1);
    h.get_by_label("Next difference").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));
    assert_eq!(h.state().views[1].compare_marks.len(), 1);
    assert_eq!(h.state().views[1].compare_marks[0].2, egui::Color32::from_rgb(0xFF, 0x00, 0x00));
    assert_eq!(h.state().views[1].compare_blocks[0].2, egui::Color32::from_rgb(0xE6, 0x49, 0x2D));
    h.get_by_label("Previous difference").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));

    // Independent scrolling is default; the top-bar "Sync scroll" toggle enables/disables it.
    assert!(!h.state().active_compare().unwrap().sync_scroll);
    h.get_by_label("Sync scroll").click();
    h.run_steps(2);
    assert!(h.state().active_compare().unwrap().sync_scroll);
    h.get_by_label("Sync scroll").click();
    h.run_steps(2);
    assert!(!h.state().active_compare().unwrap().sync_scroll);

    // Report works for NanoDoc comparison, while Mark as comments is not shown in the UI.
    assert!(h.query_by_label("Mark as comments").is_none());
    let _ = new_id;
    h.get_by_label("Report…").click();
    h.run_steps(2);
    assert_eq!(h.state().session.get(h.state().active_ids().unwrap().1).unwrap().name, "Compare Report.pdf");
}

#[test]
fn nanodoc_filter_popover_expands_to_show_all_groups_after_smaller_popover() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Old").unwrap().to_vec();
    let v2 = s.create_from_text("t", "New").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 860.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;

    // 1. First open the filter popover on a single-group comparison (Paragraph only),
    // seeding a compact cached Area size, then close it.
    let small_payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": "Old"}],
            "right": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": "New"}]
        }]
    }))
    .unwrap();
    let resolved_small = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(small_payload))
    };
    h.state_mut().set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(
        old_id,
        new_id,
        CompareOutcome::NanoDoc(resolved_small),
        true,
        false,
    ));
    h.run_steps(2);
    h.get_by_label("All differences (1)").click();
    h.run_steps(2);
    h.get_by_label("Paragraph differences");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "1").click();
    h.run_steps(2);

    // 2. Now load a multi-group comparison (Paragraph + Table + ChapterTitle + HeaderFooter + Faulty + Format).
    // Reopening the filter popover must expand to display every group without clipping to the old cached height
    // or forcing a 340px scroll cutoff when the window has room below.
    let multi_payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {"id": 1, "main_type": "chars_replace", "left": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0]}], "right": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0]}]},
            {"id": 2, "main_type": "para_insert", "left": [], "right": [{"page": 0, "location": [40.0, 90.0, 200.0, 110.0]}]},
            {"id": 3, "main_type": "para_delete", "left": [{"page": 0, "location": [40.0, 120.0, 200.0, 140.0]}], "right": []},
            {"id": 4, "main_type": "table_insert", "left": [], "right": [{"page": 0, "location": [40.0, 150.0, 200.0, 170.0]}]},
            {"id": 5, "main_type": "table_delete", "left": [{"page": 0, "location": [40.0, 180.0, 200.0, 200.0]}], "right": []},
            {"id": 6, "main_type": "line_insert", "left": [], "right": [{"page": 0, "location": [40.0, 210.0, 200.0, 230.0]}]},
            {"id": 7, "main_type": "line_delete", "left": [{"page": 0, "location": [40.0, 240.0, 200.0, 260.0]}], "right": []},
            {"id": 8, "main_type": "cells_replace", "left": [{"page": 0, "location": [40.0, 270.0, 200.0, 290.0]}], "right": [{"page": 0, "location": [40.0, 270.0, 200.0, 290.0]}]},
            {"id": 9, "main_type": "chapter_title_replace", "left": [{"page": 0, "location": [40.0, 300.0, 200.0, 320.0]}], "right": [{"page": 0, "location": [40.0, 300.0, 200.0, 320.0]}]},
            {"id": 10, "main_type": "page_header_change", "left": [{"page": 0, "location": [40.0, 330.0, 200.0, 350.0]}], "right": [{"page": 0, "location": [40.0, 330.0, 200.0, 350.0]}]},
            {"id": 11, "main_type": "faulty_wording", "left": [{"page": 0, "location": [40.0, 360.0, 200.0, 380.0]}], "right": [{"page": 0, "location": [40.0, 360.0, 200.0, 380.0]}]},
            {"id": 12, "main_type": "format_check", "left": [{"page": 0, "location": [40.0, 390.0, 200.0, 410.0]}], "right": [{"page": 0, "location": [40.0, 390.0, 200.0, 410.0]}]}
        ]
    }))
    .unwrap();
    let resolved_multi = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(multi_payload))
    };
    h.state_mut().set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(
        old_id,
        new_id,
        CompareOutcome::NanoDoc(resolved_multi),
        true,
        false,
    ));
    h.run_steps(2);

    h.get_by_label("All differences (12)").click();
    h.run_steps(3);

    // Every category down to the bottom must be unclipped (non-zero visible rect inside window) and clickable.
    let table_heading = h.get_by_label("Table differences");
    let format_chip = h.get_by_label("Format check  1");
    assert!(
        table_heading.rect().height() > 0.0 && format_chip.rect().bottom() < 860.0,
        "expected full popover without clipping, got table={:?}, format={:?}",
        table_heading.rect(),
        format_chip.rect()
    );
    // Verify the bottom-most chip is actually inside the popover's visible clip area and clickable without scrolling.
    format_chip.click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().filtered_indices(), vec![11]);
}

#[test]
fn nanodoc_compare_progress_cancel_and_error_fallback() {
    use nanopdf_engine::nanodoc::DiffProgress;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Baseline version").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Changed version").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let (_tx, rx) = mpsc::channel();
    let progress = DiffProgress::default();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let app = h.state_mut();
        app.set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
            old_id,
            new_id,
            old_bytes: app.session.get(old_id).unwrap().bytes.clone(),
            new_bytes: app.session.get(new_id).unwrap().bytes.clone(),
            receiver: rx,
            progress: progress.clone(),
            cancel: cancel.clone(),
            force: false,
        });
    }
    h.run_steps(2);
    h.get_by_label("Uploading files…");
    let bars: Vec<_> = h.query_all_by_role(egui::accesskit::Role::ProgressIndicator).collect();
    let bar = bars.iter().find(|n| n.accesskit_node().numeric_value() == Some(25.0)).expect("determinate progress bar with 25% value");
    assert!((bar.rect().height() - 6.0).abs() < 0.5, "expected sleek 6px progress bar, got {}", bar.rect().height());
    h.get_by_label("25%");
    h.get_by_label("Cancel").click();
    wait_local_compare(&mut h);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(h.state().active_compare_session().is_some_and(|s| !s.nanodoc_enabled));
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(nanopdf_engine::compare::CompareOutcome::Local { .. })));

    // Simulate a cloud compare failure before any CompareState exists on a fresh tab and verify fallback works.
    let v3_bytes = h.state().session.get(new_id).unwrap().bytes.as_ref().clone();
    h.state_mut().open_bytes("v3.pdf", None, v3_bytes).unwrap();
    let v3_id = h.state().views.last().unwrap().id;
    {
        let app = h.state_mut();
        app.compare_draft.nanodoc_enabled = true;
        app.set_compare_error(nanopdf_ui_egui::compare_ui::CompareError {
            old: old_id,
            new: v3_id,
            message: "Cloud comparison timed out; you can retry or use local fast comparison.".to_owned(),
        });
    }
    h.run_steps(2);
    h.get_by_label("Cloud comparison timed out; you can retry or use local fast comparison.");
    h.get_by_label("Use local comparison").click();
    wait_local_compare(&mut h);
    assert!(!h.state().active_compare_session().unwrap().nanodoc_enabled);
    assert!(h.state().active_compare_session().unwrap().error.is_none());
    assert!(h.state().active_compare().is_some());
}

#[test]
fn recompare_detects_modified_document_and_refreshes_snapshot() {
    use nanopdf_engine::{Edit, NewAnnotation, Shape, Style};

    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause one unchanged").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two unchanged").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    // Add an annotation while comparing side by side; both the drawer and topbar report staleness.
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);

    let new_id = h.state().views[1].id;
    let initial_gen = h.state().session.get(new_id).unwrap().edit_generation();
    assert_eq!(h.state().active_compare().unwrap().new_generation, initial_gen);
    assert!(h.query_by_label("Document changed since last comparison.").is_none());

    {
        let app = h.state_mut();
        let rect_shape = Shape::Rectangle { rect: [100.0, 80.0, 300.0, 200.0] };
        let style = Style::default_for(&rect_shape);
        let edit = Edit::AddAnnotation(NewAnnotation { page: 0, shape: rect_shape, style, contents: String::new(), author: "Ada".into() });
        app.session.apply(new_id, edit).unwrap();
    }
    h.run_steps(2);
    h.get_by_label("Document changed since last comparison.");
    h.get_by_label("Document modified");

    // Clicking Recompare updates the comparison generation and clears the stale notice.
    h.get_by_label("Recompare").click();
    crate::support::wait_until(&mut h, "refreshed local comparison", |app| {
        app.active_compare_session().is_some_and(|s| s.pending_local.is_none())
            && app.active_compare().is_some_and(|c| c.new_generation > initial_gen)
    });
    let updated_gen = h.state().session.get(new_id).unwrap().edit_generation();
    assert!(updated_gen > initial_gen);
    assert_eq!(h.state().active_compare().unwrap().new_generation, updated_gen);
    assert!(h.query_by_label("Document changed since last comparison.").is_none());
    assert!(h.query_by_label("Document modified").is_none());
    // Visual difference of the new annotation is picked up in the refreshed local comparison.
    if let nanopdf_engine::compare::CompareOutcome::Local { visual, .. } = &h.state().active_compare().unwrap().outcome {
        assert!(!visual.is_empty());
    } else {
        panic!("expected local comparison outcome");
    }
}

#[test]
fn diff_rail_positions_icons_at_page_coordinates_and_syncs_rail_scroll() {
    use nanopdf_engine::Edit;
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let mut s = Session::new();
    let base1 = s.create_from_text("t", "Page zero item and page two item").unwrap();
    let id1 = s.open("v1.pdf", None, base1, None).unwrap();
    s.apply(id1, Edit::InsertBlankPage { at: 1, width: 595.0, height: 842.0 }).unwrap();
    s.apply(id1, Edit::InsertBlankPage { at: 2, width: 595.0, height: 842.0 }).unwrap();
    let v1 = s.save_bytes(id1).unwrap().to_vec();

    let base2 = s.create_from_text("t", "Page zero item and page two item").unwrap();
    let id2 = s.open("v2.pdf", None, base2, None).unwrap();
    s.apply(id2, Edit::InsertBlankPage { at: 1, width: 595.0, height: 842.0 }).unwrap();
    s.apply(id2, Edit::InsertBlankPage { at: 2, width: 595.0, height: 842.0 }).unwrap();
    let v2 = s.save_bytes(id2).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {
                "id": 0,
                "main_type": "chars_replace",
                "left": [{"page": 0, "location": [60.0, 80.0, 220.0, 100.0], "source_text": "Page zero"}],
                "right": [{"page": 0, "location": [60.0, 80.0, 220.0, 100.0], "source_text": "Page zero"}]
            },
            {
                "id": 1,
                "main_type": "para_insert",
                "left": [{"page": 2, "location": [60.0, 620.0, 220.0, 660.0], "source_text": "Page two"}],
                "right": [{"page": 2, "location": [60.0, 620.0, 220.0, 660.0], "source_text": "Page two"}]
            }
        ]
    }))
    .unwrap();

    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);
    let scroll_at_top = h.state().active_compare().unwrap().prev_rail_scroll;
    assert!(scroll_at_top < 50.0, "rail starts near top: {scroll_at_top}");

    // Jump to item 1 (on page 2): both the anchor view and the rail scroll down to match page 2's coordinate.
    h.get_by_label("Next difference").click();
    h.run_steps(2);
    h.get_by_label("Next difference").click();
    h.run_steps(4);
    let cmp = h.state().active_compare().unwrap();
    let scroll_on_page2 = cmp.prev_rail_scroll;
    assert!(scroll_on_page2 > 100.0, "rail should scroll down to match page 2 position, got {scroll_on_page2}");
    assert!(
        (scroll_on_page2 - cmp.prev_old_scroll).abs() < 60.0,
        "rail scroll {scroll_on_page2} stays aligned near left scroll {}",
        cmp.prev_old_scroll
    );

    // Stepping back to item 0 returns the rail scroll toward page 0.
    h.get_by_label("Previous difference").click();
    h.run_steps(4);
    let scroll_back_page0 = h.state().active_compare().unwrap().prev_rail_scroll;
    assert!(scroll_back_page0 < scroll_on_page2, "rail should scroll back up to page 0");

    // Web SDK 3-column scroll rules: scrolling left moves left + middle rail (not right);
    // scrolling right moves only right (not left or middle rail).
    let right_before_left_scroll = h.state().active_compare().unwrap().prev_scroll[1].y;
    h.state_mut().views[0].go_to_page(2);
    h.run_steps(6);
    let cmp_after_left = h.state().active_compare().unwrap();
    let right_after_left_scroll = cmp_after_left.prev_scroll[1].y;
    assert!(cmp_after_left.prev_old_scroll > 100.0);
    assert!(
        (cmp_after_left.prev_rail_scroll - cmp_after_left.prev_old_scroll).abs() < 1.0,
        "left scroll must sync middle rail ({} vs {})",
        cmp_after_left.prev_rail_scroll,
        cmp_after_left.prev_old_scroll
    );
    assert!((right_after_left_scroll - right_before_left_scroll).abs() < 1.0, "left scroll must not move right pane");

    let left_before_right_scroll = cmp_after_left.prev_old_scroll;
    let rail_before_right_scroll = cmp_after_left.prev_rail_scroll;
    h.state_mut().views[1].go_to_page(2);
    h.run_steps(6);
    let cmp_after_right = h.state().active_compare().unwrap();
    let right_after_right_scroll = cmp_after_right.prev_scroll[1].y;
    assert!(right_after_right_scroll > 100.0);
    assert!((cmp_after_right.prev_rail_scroll - rail_before_right_scroll).abs() < 1.0, "right scroll must not move middle rail");
    assert!((cmp_after_right.prev_old_scroll - left_before_right_scroll).abs() < 1.0, "right scroll must not move left pane");
}

#[test]
fn leader_lines_switch_smoothly_across_diff_selection_and_respect_motion_setting() {
    use nanopdf_engine::Edit;
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let mut s = Session::new();
    let base1 = s.create_from_text("t", "Clause alpha and beta").unwrap();
    let id1 = s.open("v1.pdf", None, base1, None).unwrap();
    s.apply(id1, Edit::InsertBlankPage { at: 1, width: 595.0, height: 842.0 }).unwrap();
    s.apply(id1, Edit::InsertBlankPage { at: 2, width: 595.0, height: 842.0 }).unwrap();
    let v1 = s.save_bytes(id1).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.set_option("animation_effects", "on").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v1.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {
                "id": 0,
                "main_type": "chars_replace",
                "left": [{"page": 0, "location": [60.0, 80.0, 220.0, 100.0], "source_text": "Clause alpha"}],
                "right": [{"page": 0, "location": [60.0, 80.0, 220.0, 100.0], "source_text": "Clause alpha"}]
            },
            {
                "id": 1,
                "main_type": "para_insert",
                "left": [{"page": 1, "location": [60.0, 500.0, 220.0, 540.0], "source_text": "Clause beta"}],
                "right": [{"page": 2, "location": [60.0, 760.0, 220.0, 800.0], "source_text": "Clause beta"}]
            }
        ]
    }))
    .unwrap();

    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);

    // Select item 0: leader segments populate cleanly.
    h.get_by_label("Next difference").click();
    h.run_steps(4);
    let seg0 = h.state().active_compare().unwrap().leader_anim;
    assert_eq!(seg0.active_item, Some(0));
    let left0 = seg0.left.expect("item 0 left leader segment");
    let right0 = seg0.right.expect("item 0 right leader segment");
    assert!(left0.from.x > left0.to.x);
    assert!(right0.to.x > right0.from.x);

    // Switch to item 1: wait for pending scroll + post-jump alignment + 160ms easing to settle cleanly.
    h.get_by_label("Next difference").click();
    h.run_steps(20);
    let seg1 = h.state().active_compare().unwrap().leader_anim;
    assert_eq!(seg1.active_item, Some(1));
    assert!(seg1.transition_start.is_none());
    let left1 = seg1.left.expect("item 1 left leader segment");
    let right1 = seg1.right.expect("item 1 right leader segment");
    assert!((left1.from - left0.from).length() > 1.0 || (left1.to - left0.to).length() > 1.0);
    // SDK 0.2.12 post-jump alignment aligns the left highlight top edge close to the centered icon,
    // while the right side near the bottom of page 2 clamps and keeps a visible chamfer.
    assert!(
        (left1.from.y - left1.to.y).abs() < 6.0,
        "aligned left highlight should sit level with icon: from.y={}, to.y={}",
        left1.from.y,
        left1.to.y
    );
    assert!(
        (right1.from.y - right1.to.y).abs() > 5.0,
        "clamped bottom-of-page right highlight should produce a visible chamfer: from.y={}, to.y={}",
        right1.from.y,
        right1.to.y
    );

    // With animation_effects disabled, switching completes without an active transition.
    h.state_mut().set_option("animation_effects", "off").unwrap();
    h.get_by_label("Previous difference").click();
    h.run_steps(3);
    let seg_off = h.state().active_compare().unwrap().leader_anim;
    assert_eq!(seg_off.active_item, Some(0));
    assert!(seg_off.transition_start.is_none());
    assert!(seg_off.left.is_some());
    assert!(seg_off.right.is_some());
}

#[test]
fn removed_diff_renders_leader_line_to_right_element_anchor() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause one unchanged").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two unchanged").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {
                "id": 0,
                "main_type": "para_delete",
                "left": [{
                    "page": 0,
                    "location": [60.0, 120.0, 240.0, 145.0],
                    "source_text": "Removed paragraph"
                }],
                "right": [],
                "right_anchors": [{
                    "kind": "element",
                    "element_index": 2,
                    "page": 0,
                    "location": [60.0, 120.0, 240.0, 120.0]
                }]
            }
        ]
    }))
    .unwrap();

    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(2);
    h.get_by_label("Next difference").click();
    h.run_steps(4);

    let seg = h.state().active_compare().unwrap().leader_anim;
    assert_eq!(seg.active_item, Some(0));
    assert!(seg.left.is_some(), "removed diff must connect left leader line");
    assert!(seg.right.is_some(), "removed diff must connect right leader line to zero-height element anchor");
    assert!(!h.state().views[1].compare_anchor_lines.is_empty());
    h.get_by_label("Left: Removed paragraph");
}

#[test]
fn recompare_in_nanodoc_mode_forces_cache_bypass() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause one unchanged").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two unchanged").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.set_nanodoc_settings(nanopdf_engine::nanodoc::NanoDocSettings {
            base_url: "https://example.test/nanodoc".into(),
            access_token: "oat_synthetic".into(),
        });
        app.compare_draft.nanodoc_enabled = true;
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;

    // Initial pair comparison preserves cache lookup (`force == false`).
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(old_id));
    h.state_mut().compare_draft.new = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(new_id));
    h.state_mut().run_compare();
    let initial = h.state_mut().active_compare_session_mut().unwrap().pending.take().expect("initial NanoDoc compare should start");
    assert!(!initial.force);
    initial.cancel.store(true, std::sync::atomic::Ordering::Relaxed);

    // Explicit Recompare on an active NanoDoc comparison forces fresh upload/cache bypass (`force == true`),
    // even when neither document has been modified.
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({ "diffs": [] })).unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, true));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(2);
    h.get_by_label("Recompare").click();
    h.run_steps(4);
    assert!(
        h.state().active_compare_session().is_some_and(|s| s.pending.as_ref().is_some_and(|p| p.force) || s.error.is_some()),
        "Recompare should trigger a fresh NanoDoc network job even with unchanged bytes"
    );
    if let Some(pending) = h.state_mut().active_compare_session_mut().and_then(|s| s.pending.take()) {
        pending.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[test]
fn middle_rail_scroll_moves_both_panes_and_text_anchor_caret_connects_leader() {
    use nanopdf_engine::Edit;
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let mut s = Session::new();
    let page1_left = s.create_from_text("t", "Clause one deleted").unwrap();
    let id1 = s.open("v1.pdf", None, page1_left, None).unwrap();
    s.apply(id1, Edit::InsertBlankPage { at: 0, width: 595.0, height: 842.0 }).unwrap();
    s.apply(id1, Edit::InsertBlankPage { at: 2, width: 595.0, height: 842.0 }).unwrap();
    let v1 = s.save_bytes(id1).unwrap().to_vec();

    let mut s2 = Session::new();
    let page1_right = s2.create_from_text("t", "Clause one").unwrap();
    let id2 = s2.open("v2.pdf", None, page1_right, None).unwrap();
    s2.apply(id2, Edit::InsertBlankPage { at: 0, width: 595.0, height: 842.0 }).unwrap();
    s2.apply(id2, Edit::InsertBlankPage { at: 2, width: 595.0, height: 842.0 }).unwrap();
    let v2 = s2.save_bytes(id2).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {
                "id": 0,
                "main_type": "para_delete",
                "left": [{
                    "page": 1,
                    "location": [40.0, 40.0, 260.0, 75.0],
                    "source_text": "Clause one deleted"
                }],
                "right": [],
                "right_anchors": [{
                    "kind": "text",
                    "element_index": 0,
                    "offset": 10,
                    "context_start": 0,
                    "context": "Clause one",
                    "source_text": "Clause one",
                    "locations": [{"page": 1, "location": [0.0, 0.0, 590.0, 790.0]}]
                }]
            }
        ]
    }))
    .unwrap();

    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);
    h.get_by_label("Next difference").click();
    h.run_steps(8);

    // Right side text anchor resolves to a visible block box on page 1 (Web SDK 0.2.13) and receives a leader line.
    assert!(h.state().views[1].compare_blocks.iter().any(|(page, _, _)| *page == 1));
    assert!(h.state().active_compare().unwrap().leader_anim.right.is_some());

    // Hover the middle rail below the sticky stepper buttons and scroll down.
    let cmp_before = h.state().active_compare().unwrap();
    let left_before = cmp_before.prev_old_scroll;
    let right_before = cmp_before.prev_scroll[1].y;
    let rail_before = cmp_before.prev_rail_scroll;
    let next_btn_rect = h.get_by_label("Next difference").rect();
    let rail_pos = egui::pos2(next_btn_rect.left() - 4.0, next_btn_rect.bottom() + 80.0);
    h.event(egui::Event::PointerMoved(rail_pos));
    for _ in 0..4 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -80.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(4);
    }

    let cmp_after = h.state().active_compare().unwrap();
    let rail_after = cmp_after.prev_rail_scroll;
    let left_after = cmp_after.prev_old_scroll;
    let right_after = cmp_after.prev_scroll[1].y;
    assert!(rail_after > rail_before + 10.0, "rail should scroll down: before={rail_before}, after={rail_after}");
    assert!(left_after > left_before + 10.0, "left pane should follow middle rail: before={left_before}, after={left_after}");
    assert!(right_after > right_before + 10.0, "right pane should also follow middle rail: before={right_before}, after={right_after}");
}

#[test]
fn middle_rail_scroll_keeps_driving_panes_after_active_icon_scrolls_offscreen() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let b1 = s.create_blank(595.0, 842.0, 8).unwrap().to_vec();
    let b2 = s.create_blank(595.0, 842.0, 8).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 260.0, 75.0], "source_text": "Old header"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 260.0, 75.0], "source_text": "New header"}]
        }]
    }))
    .unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);
    h.state_mut().views[0].set_zoom(1.0);
    h.run_steps(3);
    h.get_by_label("Next difference").click();
    h.run_steps(6);

    let cmp_start = h.state().active_compare().unwrap();
    let rail_start = cmp_start.prev_rail_scroll;
    let left_start = cmp_start.prev_old_scroll;
    let right_start = cmp_start.prev_scroll[1].y;

    // Scroll the middle rail down far enough that item 0's icon leaves the top of the rail viewport;
    // both left and right panes must keep scrolling together (Web SDK 0.2.18/0.2.19).
    let next_btn_rect = h.get_by_label("Next difference").rect();
    let rail_pos = egui::pos2(next_btn_rect.left() - 4.0, next_btn_rect.bottom() + 80.0);
    h.event(egui::Event::PointerMoved(rail_pos));
    for _ in 0..8 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -160.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(4);
    }

    let cmp_end = h.state().active_compare().unwrap();
    let right_end = cmp_end.prev_scroll[1].y;
    assert!(cmp_end.prev_rail_scroll > rail_start + 300.0, "rail should scroll far down: {} -> {}", rail_start, cmp_end.prev_rail_scroll);
    assert!(
        cmp_end.prev_old_scroll > left_start + 300.0,
        "left pane must continue moving off-screen icon: {} -> {}",
        left_start,
        cmp_end.prev_old_scroll
    );
    assert!(right_end > right_start + 300.0, "right pane must continue moving off-screen icon: {right_start} -> {right_end}");
    assert!(cmp_end.leader_anim.left.is_none() && cmp_end.leader_anim.right.is_none(), "off-screen icon clears leaders");
}

#[test]
fn middle_rail_split_handle_drags_ratio_between_20_and_80_percent() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Left baseline text").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Right updated text").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({ "diffs": [] })).unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = None;
    }
    h.run_steps(3);
    assert!((h.state().active_compare().unwrap().split_ratio - 0.5).abs() < 1e-4);

    // Drag the empty rail area below the header rightward by +180 px -> left pane widens cleanly.
    let next_rect = h.get_by_label("Next difference").rect();
    let from = egui::pos2(next_rect.left() - 4.0, next_rect.bottom() + 80.0);
    let to_right = from + egui::vec2(180.0, 0.0);
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to_right));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: to_right, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);

    let widened = h.state().active_compare().unwrap().split_ratio;
    assert!(widened > 0.58 && widened <= 0.8, "expected split_ratio > 0.58 after dragging right, got {widened}");
    let shifted_next = h.get_by_label("Next difference").rect();
    assert!(shifted_next.left() > next_rect.left() + 80.0, "rail header should move right with split handle");

    // Drag far to the left edge -> clamps at 0.20 minimum.
    let drag_left_start = egui::pos2(shifted_next.left() - 4.0, shifted_next.bottom() + 80.0);
    let drag_left_end = egui::pos2(20.0, drag_left_start.y);
    h.event(egui::Event::PointerMoved(drag_left_start));
    h.event(egui::Event::PointerButton {
        pos: drag_left_start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(drag_left_end));
    h.run_steps(2);
    h.event(egui::Event::PointerButton {
        pos: drag_left_end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);

    let clamped = h.state().active_compare().unwrap().split_ratio;
    assert!((clamped - 0.2).abs() < 1e-4, "split_ratio must clamp at 0.2, got {clamped}");

    // Double-click the empty rail area -> resets back to 0.50.
    let settled_next = h.get_by_label("Next difference").rect();
    let dbl_pos = egui::pos2(settled_next.left() - 4.0, settled_next.bottom() + 80.0);
    crate::support::input::double_click(&mut h, dbl_pos);
    h.run_steps(2);
    assert!((h.state().active_compare().unwrap().split_ratio - 0.5).abs() < 1e-4);
}

#[test]
fn local_compare_omits_middle_rail_supports_split_drag_and_keeps_topbar_in_new_file_only() {
    let mut h = side_by_side();

    // Local mode keeps the compare topbar and draggable split divider, without the 80px NanoDoc rail.
    assert!(h.query_by_label("Next difference").is_none(), "Local mode must not show the NanoDoc middle diff rail");
    assert!(h.query_by_label("Previous difference").is_none());
    assert!(h.query_by_label("Clear").is_none(), "redundant Clear button removed in favor of Exit compare");
    h.get_by_label("Exit compare");
    h.get_by_label("Sync scroll");

    let divider = h.get_by_label("Drag to resize panes").rect();
    assert!(divider.width() < 12.0, "expected thin split divider instead of 80px rail, got width={}", divider.width());
    let drag_start = divider.center();
    let drag_end = drag_start + egui::vec2(160.0, 0.0);
    h.event(egui::Event::PointerMoved(drag_start));
    h.event(egui::Event::PointerButton { pos: drag_start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(drag_end));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: drag_end, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    let widened = h.state().active_compare().unwrap().split_ratio;
    assert!(widened > 0.56 && widened <= 0.8, "Local split divider drag should adjust split_ratio, got {widened}");

    let moved_divider = h.get_by_label("Drag to resize panes").rect().center();
    crate::support::input::double_click(&mut h, moved_divider);
    h.run_steps(2);
    assert!((h.state().active_compare().unwrap().split_ratio - 0.5).abs() < 1e-4);

    // Close the right drawer: compare topbar retains Recompare, Report…, Sync scroll, and Exit compare
    // without Side by side / New file only / Mark as comments.
    h.get_by_label("Differences").click();
    h.run_steps(2);
    assert!(h.state().right.is_none());
    assert!(h.state().active_compare().unwrap().side_by_side);

    h.get_by_label("Sync scroll");
    h.get_by_label("Recompare");
    h.get_by_label("Report…");
    assert!(h.query_by_label("Side by side").is_none());
    assert!(h.query_by_label("New file only").is_none());
    assert!(h.query_by_label("Mark as comments").is_none());

    h.get_by_label("Exit compare").click();
    h.run_steps(2);
    assert!(h.state().active_compare().is_none());
}

#[test]
fn nanodoc_compare_shows_cached_badge_and_stays_side_by_side() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause A").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause B").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 1,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause A"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause B"}]
        }]
    }))
    .unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), false, true));
        app.right = None;
    }
    h.run_steps(3);

    // Side-by-side is always enforced; topbar renders Cached, filter dropdown, Recompare, Report…, and Exit compare.
    assert!(h.state().active_compare().unwrap().side_by_side);
    h.get_by_label("Cached");
    h.get_by_label("All differences (1)");
    h.get_by_label("Exit compare");
    h.get_by_label("Next difference");
    assert!(h.query_by_label("Side by side").is_none());
    assert!(h.query_by_label("New file only").is_none());
    assert!(h.query_by_label("Mark as comments").is_none());
}

#[test]
fn leader_persists_clamped_when_document_scrolls_off_screen_and_rail_hides_unlocated_items() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let b1 = s.create_blank(595.0, 842.0, 5).unwrap().to_vec();
    let b2 = s.create_blank(595.0, 842.0, 5).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [
            {
                "id": 0,
                "main_type": "chars_replace",
                "left": [{"page": 0, "location": [40.0, 60.0, 200.0, 90.0], "source_text": "Located diff"}],
                "right": [{"page": 0, "location": [40.0, 60.0, 200.0, 90.0], "source_text": "Located diff new"}]
            },
            {
                "id": 1,
                "main_type": "document_catalog_page",
                "left": [],
                "right": []
            }
        ]
    }))
    .unwrap();

    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(2);

    // Coordinate-less item is still listed in Differences, but hidden on the middle rail (only 1 button).
    h.get_by_label("2. Table of contents difference");
    h.get_by_label("Next difference").click();
    h.run_steps(6);

    assert!(h.state().active_compare().unwrap().leader_anim.right.is_some());

    // Scroll right document far down so page 0 goes off-screen vertically; active icon stays in rail,
    // so right leader polyline keeps extending unclipped toward the off-screen page-0 target and
    // bends at the PDF page edge per SDK 0.2.18.
    let right_vp = h.state().views[1].viewport_rect();
    h.state_mut().views[1].go_to_page(4);
    h.run_steps(8);
    let right_seg = h.state().active_compare().unwrap().leader_anim.right.expect("off-screen leader must remain visible");
    assert!(right_seg.to.y < right_vp.top() - 10.0, "expected unclipped target Y above viewport top {}, got {}", right_vp.top(), right_seg.to.y);
    assert!(right_seg.from.x < right_seg.bend_icon_x);
    assert!(right_seg.bend_icon_x < right_seg.bend_doc_x);
    assert!(right_seg.bend_doc_x <= right_seg.to.x);
}

#[test]
fn narrow_window_still_opens_side_by_side_and_omits_removed_buttons() {
    let s = Session::new();
    let b1 = s.create_from_text("t", "Baseline document").unwrap().to_vec();
    let b2 = s.create_from_text("t", "Updated document").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(820.0, 640.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);

    assert!(h.state().active_compare().unwrap().side_by_side, "compare must open side by side even in narrow windows");
    assert!(h.query_by_label("Side by side").is_none());
    assert!(h.query_by_label("New file only").is_none());
    assert!(h.query_by_label("Mark as comments").is_none());
}

#[test]
fn pre_compare_single_file_zoom_starts_compare_at_fit_width_and_restores_on_exit() {
    let s = Session::new();
    let b1 = s.create_from_text("t", "Old contract text").unwrap().to_vec();
    let b2 = s.create_from_text("t", "New contract text").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    // Simulate user zooming both documents individually before entering compare mode.
    h.state_mut().views[0].set_zoom(1.6);
    h.state_mut().views[1].set_zoom(2.25);
    h.run_steps(2);
    assert_eq!(h.state().views[0].fit, nanopdf_ui_egui::canvas::Fit::None);
    assert_eq!(h.state().views[1].fit, nanopdf_ui_egui::canvas::Fit::None);

    // Entering Side by side comparison resets both panes to Fit::Width for full overview.
    let old_id = h.state().views[0].id;
    h.state_mut().compare_old = Some(old_id);
    h.state_mut().run_compare();
    h.run_steps(4);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    assert_eq!(h.state().views[0].fit, nanopdf_ui_egui::canvas::Fit::Width);
    assert_eq!(h.state().views[1].fit, nanopdf_ui_egui::canvas::Fit::Width);

    // Exiting comparison closes the comparison host tab and restores the surviving tab's prior zoom.
    h.get_by_label("Exit compare").click();
    h.run_steps(3);
    assert_eq!(h.state().views.len(), 1);
    assert_eq!(h.state().views[0].fit, nanopdf_ui_egui::canvas::Fit::None);
    assert!((h.state().views[0].zoom - 1.6).abs() < 0.01);
}

#[test]
fn rail_tooltip_does_not_flicker_and_cursor_is_stable_around_icon() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let b1 = s.create_from_text("t", "Left text").unwrap().to_vec();
    let b2 = s.create_from_text("t", "Right text").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 70.0], "source_text": "Left text"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 70.0], "source_text": "Right text"}]
        }]
    }))
    .unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = None;
    }
    h.run_steps(2);
    h.get_by_label("Next difference").click();
    h.run_steps(6);

    let seg = h.state().active_compare().unwrap().leader_anim;
    let icon_center = egui::pos2((seg.left.unwrap().from.x + seg.right.unwrap().from.x) * 0.5, seg.left.unwrap().from.y);

    // Hover the empty rail space to the right of the icon: cursor stays ResizeHorizontal without flickering.
    let right_margin_pos = icon_center + egui::vec2(24.0, 0.0);
    h.hover_at(right_margin_pos);
    for _ in 0..5 {
        h.run_steps(1);
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
    }

    // Hover the diff icon itself (and near its right edge where the tooltip starts):
    // cursor stays PointingHand and tooltip remains visible across consecutive frames without flickering.
    for hover_pos in [icon_center, icon_center + egui::vec2(10.0, 0.0)] {
        h.hover_at(hover_pos);
        h.run_steps(1);
        for _ in 0..5 {
            h.run_steps(1);
            assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::PointingHand);
            h.get_by_label("Paragraph text changed  p.1 | p.1");
        }
    }
}

#[test]
fn nanodoc_drawer_centers_active_item_without_following_rail_scroll() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let b1 = s.create_blank(595.0, 842.0, 8).unwrap().to_vec();
    let b2 = s.create_blank(595.0, 842.0, 8).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 720.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let diffs: Vec<_> = (0..12)
        .map(|i| {
            let page = i / 2;
            let y0 = if i % 2 == 0 { 80.0 } else { 480.0 };
            serde_json::json!({
                "id": i,
                "main_type": "chars_replace",
                "left": [{"page": page, "location": [40.0, y0, 260.0, y0 + 24.0], "source_text": format!("Left item {i} sample text")}],
                "right": [{"page": page, "location": [40.0, y0, 260.0, y0 + 24.0], "source_text": format!("Right item {i} sample text")}]
            })
        })
        .collect();
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({ "diffs": diffs })).unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(old_id).unwrap(), state.session.get(new_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(4);

    // Select item 0: drawer starts at top.
    h.get_by_label("Next difference").click();
    h.run_steps(8);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));
    let scroll_at_0 = h.state().active_compare().unwrap().drawer_scroll_y;
    assert!(scroll_at_0 < 5.0, "expected drawer at top for item 0, got {scroll_at_0}");

    // Scrolling the middle rail down leaves the drawer on its own scroll per SDK 0.2.18.
    let rail_before = h.state().active_compare().unwrap().prev_rail_scroll;
    let next_btn_rect = h.get_by_label("Next difference").rect();
    let rail_pos = egui::pos2(next_btn_rect.left() - 4.0, next_btn_rect.bottom() + 80.0);
    h.event(egui::Event::PointerMoved(rail_pos));
    for _ in 0..4 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -120.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(4);
    }
    assert!(h.state().active_compare().unwrap().prev_rail_scroll > rail_before + 10.0, "rail should have scrolled");
    let scroll_after_rail = h.state().active_compare().unwrap().drawer_scroll_y;
    assert!((scroll_after_rail - scroll_at_0).abs() < 1.0, "drawer must not follow rail scroll ({scroll_at_0} -> {scroll_after_rail})");

    // Closing the drawer, advancing to item 10 via the rail stepper, and reopening jumps directly to center item 10 (Web SDK 0.2.19).
    h.state_mut().right = None;
    h.run_steps(2);
    for _ in 0..10 {
        h.get_by_label("Next difference").click();
        h.run_steps(1);
    }
    assert_eq!(h.state().active_compare().unwrap().selected, Some(10));
    h.state_mut().right = Some(RightPanel::Compare);
    h.run_steps(4);
    let scroll_at_10 = h.state().active_compare().unwrap().drawer_scroll_y;
    assert!(scroll_at_10 > 200.0, "reopening drawer should directly center active item 10, got {scroll_at_10}");
}

#[test]
fn side_by_side_always_syncs_zoom_and_fit_and_keeps_sync_scroll_aligned() {
    let s = Session::new();
    let b1 = s.create_blank(595.0, 842.0, 5).unwrap().to_vec();
    let b2 = s.create_blank(595.0, 842.0, 5).unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    h.state_mut().compare_old = Some(old_id);
    h.state_mut().run_compare();
    h.run_steps(4);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    assert!(!h.state().active_compare().unwrap().sync_scroll);

    // 1. Even with Sync scroll off, pinch/zoom gesture on the left pane syncs zoom to the right pane.
    let left_vp = h.state().views[0].viewport_rect();
    let initial_zoom = h.state().views[0].zoom;
    h.event(egui::Event::PointerMoved(left_vp.center()));
    h.run_steps(2);
    h.event(egui::Event::Zoom(1.25));
    h.run_steps(4);
    let expected_zoom = initial_zoom * 1.25;
    assert_eq!(h.state().views[0].fit, nanopdf_ui_egui::canvas::Fit::None);
    assert_eq!(h.state().views[1].fit, nanopdf_ui_egui::canvas::Fit::None);
    assert!((h.state().views[0].zoom - expected_zoom).abs() < 0.02);
    assert!((h.state().views[1].zoom - expected_zoom).abs() < 0.02);

    // Right-pane zoom & fit changes also sync to the left pane without Sync scroll.
    h.state_mut().views[1].set_fit(nanopdf_ui_egui::canvas::Fit::Page);
    h.run_steps(3);
    assert_eq!(h.state().views[0].fit, nanopdf_ui_egui::canvas::Fit::Page);
    assert_eq!(h.state().views[1].fit, nanopdf_ui_egui::canvas::Fit::Page);
    assert!((h.state().views[0].zoom - h.state().views[1].zoom).abs() < 0.01);

    h.state_mut().views[1].set_zoom(1.4);
    h.run_steps(3);
    assert_eq!(h.state().views[0].fit, nanopdf_ui_egui::canvas::Fit::None);
    assert!((h.state().views[0].zoom - 1.4).abs() < 0.01);

    // 2. Enabling Sync scroll keeps the shared 140% zoom without resetting or showing a mismatch toast,
    // and scrolling either pane mirrors to the other.
    h.state_mut().toast = None;
    h.get_by_label("Sync scroll").click();
    h.run_steps(3);
    assert!(h.state().active_compare().unwrap().sync_scroll);
    assert!((h.state().views[0].zoom - 1.4).abs() < 0.01);
    assert!((h.state().views[1].zoom - 1.4).abs() < 0.01);
    assert!(h.state().toast.is_none(), "shared zoom must not show reset notice: {:?}", h.state().toast);

    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -240.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
    });
    h.run_steps(6);
    let [left_scroll, right_scroll] = h.state().active_compare().unwrap().prev_scroll;
    assert!(left_scroll.y > 50.0, "left pane should scroll, got {}", left_scroll.y);
    assert!((left_scroll.y - right_scroll.y).abs() < 1.0, "right pane should sync scroll ({} vs {})", left_scroll.y, right_scroll.y);

    // 3. Turning Sync scroll off keeps zoom synchronized while decoupling scroll.
    h.get_by_label("Sync scroll").click();
    h.run_steps(2);
    assert!(!h.state().active_compare().unwrap().sync_scroll);
    h.state_mut().views[0].set_zoom(1.8);
    h.run_steps(3);
    assert!((h.state().views[0].zoom - 1.8).abs() < 0.01);
    assert!((h.state().views[1].zoom - 1.8).abs() < 0.01);
}

#[test]
fn opening_compare_on_new_files_resets_stale_draft_and_clears_previous_results_while_pending() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let a1 = s.create_from_text("t", "First report quarter one").unwrap().to_vec();
    let a2 = s.create_from_text("t", "First report quarter two").unwrap().to_vec();
    let b1 = s.create_from_text("t", "Second contract alpha").unwrap().to_vec();
    let b2 = s.create_from_text("t", "Second contract beta").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.set_nanodoc_settings(nanopdf_engine::nanodoc::NanoDocSettings {
            base_url: "https://example.test/nanodoc".into(),
            access_token: "oat_synthetic".into(),
        });
        app.open_bytes("q1.pdf", None, a1.clone()).unwrap();
        app.open_bytes("q2.pdf", None, a2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let q1_id = h.state().views[0].id;
    let q2_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Quarter 1 old text"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Quarter 2 new text"}]
        }]
    }))
    .unwrap();
    let resolved = {
        let state = h.state();
        resolve_nanodoc_diff(state.session.get(q1_id).unwrap(), state.session.get(q2_id).unwrap(), Arc::new(payload))
    };
    {
        let app = h.state_mut();
        app.compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(q1_id));
        app.compare_draft.new = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(q2_id));
        app.compare_draft.nanodoc_enabled = true;
        app.compare_old = Some(q1_id);
        let mut cmp = nanopdf_ui_egui::compare_ui::CompareState::new(q1_id, q2_id, CompareOutcome::NanoDoc(resolved), true, true);
        cmp.selected = Some(0);
        app.set_compare_state(cmp);
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);
    h.get_by_label("All differences (1)");
    h.get_by_label("Left: Quarter 1 old text");
    // Select the diff in the drawer so overlays are painted onto q1/q2 views too.
    h.get_by_label("Left: Quarter 1 old text").click();
    h.run_steps(2);
    assert!(!h.state().views[0].compare_marks.is_empty() || !h.state().views[0].compare_blocks.is_empty());

    // Open two new documents without exiting the previous comparison.
    h.state_mut().open_bytes("contract-v1.pdf", None, b1).unwrap();
    let c1_id = h.state().views[2].id;
    h.state_mut().open_bytes("contract-v2.pdf", None, b2).unwrap();
    let c2_id = h.state().views[3].id;
    h.run_steps(3);

    // Opening unrelated contract-v2.pdf must not leak the previous comparison's Compare panel.
    assert!(h.state().right.is_none());

    // Opening Compare Files on the new active document resets the stale (q1, q2) draft.
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    assert_eq!(h.state().compare_draft.new, Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(c2_id)));
    assert!(
        h.state().compare_draft.old.is_none(),
        "stale previous old file must not remain selected on a new document, got {:?}",
        h.state().compare_draft.old
    );

    // Pick the new old file and start cloud comparison; while waiting for results,
    // the previous comparison's topbar, rail, panes, and drawer items must not bleed into c2,
    // while the previous (q1, q2) comparison stays intact on q2.
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(c1_id));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    h.run_steps(1);

    assert!(h.state().active_compare().is_none(), "c2 is pending and has no CompareState yet");
    assert!(h.state().compare_for(q2_id).is_some(), "unrelated (q1, q2) comparison must stay open");
    assert!(!h.state().views[0].compare_marks.is_empty() || !h.state().views[0].compare_blocks.is_empty());

    // Hold the pending channel open deterministically so the waiting-for-results frame renders reliably offline.
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel();
    let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let app = h.state_mut();
        if let Some(prev) = app.compare_session_for_host_mut(c2_id).and_then(|s| s.pending.take()) {
            prev.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(sess) = app.compare_session_for_host_mut(c2_id) {
            sess.error = None;
        }
        app.set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
            old_id: c1_id,
            new_id: c2_id,
            old_bytes: app.session.get(c1_id).unwrap().bytes.clone(),
            new_bytes: app.session.get(c2_id).unwrap().bytes.clone(),
            receiver: hold_rx,
            progress: nanopdf_engine::nanodoc::DiffProgress::default(),
            cancel: cancel_flag.clone(),
            force: false,
        });
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(2);

    assert!(h.query_by_label("All differences (1)").is_none(), "stale topbar must not show while pending");
    assert!(h.query_by_label("Cached").is_none(), "stale Cached badge must not show while pending");
    assert!(h.query_by_label("Left: Quarter 1 old text").is_none(), "stale diff drawer must not show while pending");
    assert!(h.query_by_label("Next difference").is_none(), "stale middle diff rail must not show while pending");
    h.get_by_label("Uploading files…");
    h.get_by_label("Comparing document differences…");

    // Cancel aborts c2's upload and falls back to local compare without closing (q1, q2);
    // clicking Exit compare afterwards closes c2 cleanly.
    h.get_by_label("Cancel").click();
    wait_local_compare(&mut h);
    assert!(cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    assert!(h.state().active_compare_session().is_some_and(|s| !s.nanodoc_enabled));
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::Local { .. })));
    h.get_by_label("Exit compare").click();
    h.run_steps(2);
    assert!(h.state().active_compare_session().is_none());
    assert!(h.state().right.is_none());
    assert!(h.state().compare_for(q2_id).is_some(), "(q1, q2) comparison remains open after exiting c2");

    // Disk-path selections from an earlier comparison also clear when opening Compare on another file.
    let active_after_exit = h.state().views[h.state().active.unwrap()].id;
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(std::path::PathBuf::from("/tmp/prev-old.pdf")));
    h.state_mut().compare_draft.new = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(std::path::PathBuf::from("/tmp/prev-new.pdf")));
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    assert_eq!(h.state().compare_draft.new, Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(active_after_exit)));
    assert!(h.state().compare_draft.old.is_none());
}

#[test]
fn clearing_nanodoc_credentials_during_compare_returns_both_tabs_to_native_and_local_compare() {
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{CachedDiff, DiffProgress, NanoDocDiffData, NanoDocSettings};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, mpsc};

    let s = Session::new();
    let v1 = s.create_from_text("t", "Delivery within five days.").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Delivery within three days.").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.set_nanodoc_settings(NanoDocSettings { base_url: "https://example.test/nanodoc".into(), access_token: "oat_synthetic".into() });
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Delivery within five days."}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Delivery within three days."}]
        }]
    }))
    .unwrap();
    let (tx, rx) = mpsc::channel();
    {
        let app = h.state_mut();
        app.compare_draft.nanodoc_enabled = true;
        app.set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
            old_id,
            new_id,
            old_bytes: app.session.get(old_id).unwrap().bytes.clone(),
            new_bytes: app.session.get(new_id).unwrap().bytes.clone(),
            receiver: rx,
            progress: DiffProgress::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            force: false,
        });
    }
    tx.send(Ok(CachedDiff {
        data: Arc::new(payload),
        left_rotations: [(0, 90.0)].into(),
        right_rotations: [(0, 270.0)].into(),
        source: "cache",
        warning: None,
    }))
    .unwrap();
    h.run_steps(4);

    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 270.0);
    assert_eq!(h.state().views[1].page_xform(0).unwrap().rot, 90.0);
    h.get_by_label("Next difference");
    h.get_by_label("Cached");

    h.state_mut().set_nanodoc_settings(NanoDocSettings::default());
    wait_local_compare(&mut h);

    assert!(!h.state().compare_draft.nanodoc_enabled);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::Local { .. })));
    assert!(h.query_by_label("Next difference").is_none());
    assert!(h.query_by_label("Cached").is_none());
    h.get_by_label("1 Replaced");
    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 0.0);
    assert_eq!(h.state().views[1].page_xform(0).unwrap().rot, 0.0);
    assert!(h.state().views[0].compare_blocks.is_empty());
    assert!(h.state().views[1].compare_blocks.is_empty());
    assert!(!h.state().views[0].compare_marks.is_empty());
    assert!(!h.state().views[1].compare_marks.is_empty());
}

#[test]
fn new_comparison_on_unrelated_document_keeps_previous_comparison_open_and_hides_stale_panel() {
    let s = Session::new();
    let a_old = s.create_from_text("t", "Scan alpha baseline").unwrap().to_vec();
    let a_new = s.create_from_text("t", "Scan alpha revised").unwrap().to_vec();
    let b_old = s.create_from_text("t", "Contract beta original").unwrap().to_vec();
    let b_new = s.create_from_text("t", "Contract beta amended").unwrap().to_vec();

    let dir = TempDir::new("nanopdf-multi-compare");
    let disk_a_old = dir.0.join("scan_old.pdf");
    let disk_b_old = dir.0.join("contract_old.pdf");
    std::fs::write(&disk_a_old, &a_old).unwrap();
    std::fs::write(&disk_b_old, &b_old).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("scan_revised.pdf", None, a_new.clone()).unwrap();
        app
    });
    h.run_steps(4);
    let scan_id = h.state().views[0].id;

    // 1. Start comparison A (scan_revised.pdf vs disk scan_old.pdf).
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_a_old));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    assert_eq!(h.state().right, Some(RightPanel::Compare));
    let scan_comp_id = h.state().compare_session_for_host(scan_id).unwrap().companion.as_ref().unwrap().doc_id;
    h.get_by_label("\"baseline\" → \"revised\"");

    // 2. Open an unrelated document B: the Compare right panel must not leak onto it.
    h.state_mut().open_bytes("contract.pdf", None, b_new).unwrap();
    let contract_id = h.state().views[1].id;
    h.run_steps(3);
    assert!(h.state().right.is_none(), "unrelated tab must not inherit Compare right panel");
    assert!(h.query_by_label("Compare this file with an older version: Compare files… in All tools.").is_none());

    // 3. Start comparison B (contract.pdf vs disk contract_old.pdf).
    // Even with 2 tabs open, Compare dialog must not auto-pick scan_revised.pdf because it is already comparing.
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    assert_eq!(h.state().compare_draft.new, Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(contract_id)));
    assert!(h.state().compare_draft.old.is_none());
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_b_old));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);

    // Both comparisons exist simultaneously without closing the previous one.
    assert_eq!(h.state().compare_sessions.len(), 2);
    assert!(h.state().compare_for(scan_id).is_some());
    assert!(h.state().compare_for(contract_id).is_some());
    let contract_comp_id = h.state().compare_session_for_host(contract_id).unwrap().companion.as_ref().unwrap().doc_id;
    h.get_by_label("\"original\" → \"amended\"");
    assert!(h.query_by_label("\"baseline\" → \"revised\"").is_none());

    // 4. Switching back to scan_revised.pdf restores comparison A intact, with its overlays and drawer.
    h.state_mut().active = Some(0);
    h.run_steps(3);
    assert_eq!(h.state().right, Some(RightPanel::Compare));
    h.get_by_label("\"baseline\" → \"revised\"");
    assert!(!h.state().views[0].compare_marks.is_empty());

    // Closing the Compare drawer on scan_revised.pdf is remembered per-session across tab switches.
    h.get_by_label("Differences").click();
    h.run_steps(2);
    assert!(h.state().right.is_none());
    h.state_mut().active = Some(1);
    h.run_steps(2);
    assert_eq!(h.state().right, Some(RightPanel::Compare));
    h.get_by_label("\"original\" → \"amended\"");
    h.state_mut().active = Some(0);
    h.run_steps(2);
    assert!(h.state().right.is_none());

    // 5. Exiting comparison B closes comparison B's host tab + companion, leaves comparison A open,
    // and returns focus to comparison A rather than showing contract.pdf as a single document.
    h.state_mut().active = Some(1);
    h.run_steps(2);
    h.get_by_label("Exit compare").click();
    h.run_steps(3);
    assert_eq!(h.state().compare_sessions.len(), 1);
    assert_eq!(h.state().views.len(), 1);
    assert_eq!(h.state().active_ids().map(|(_, id)| id), Some(scan_id));
    assert!(h.state().session.get(contract_id).is_none());
    assert!(h.state().session.get(contract_comp_id).is_none());
    assert!(h.state().compare_for(scan_id).is_some());
    assert!(h.state().session.get(scan_comp_id).is_some());

    assert!(!h.state().views[0].compare_marks.is_empty());
    h.get_by_label("Exit compare");
}

#[test]
fn two_tab_comparison_stays_open_when_starting_another_and_closing_tab_only_exits_its_own() {
    let s = Session::new();
    let a1 = s.create_from_text("t", "First version alpha").unwrap().to_vec();
    let a2 = s.create_from_text("t", "First version omega").unwrap().to_vec();
    let b1 = s.create_from_text("t", "Second version one").unwrap().to_vec();
    let b2 = s.create_from_text("t", "Second version two").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("a1.pdf", None, a1.clone()).unwrap();
        app.open_bytes("a2.pdf", None, a2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    let a1_id = h.state().views[0].id;
    let a2_id = h.state().views[1].id;

    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);
    h.get_by_label("\"alpha\" → \"omega\"");

    // Open two more unrelated documents and run a second two-tab comparison.
    h.state_mut().open_bytes("b1.pdf", None, b1).unwrap();
    let b1_id = h.state().views[2].id;
    h.state_mut().open_bytes("b2.pdf", None, b2).unwrap();
    let b2_id = h.state().views[3].id;
    h.run_steps(3);

    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(b1_id));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(2);
    h.state_mut().cancel_nanodoc_login();
    wait_local_compare(&mut h);

    assert_eq!(h.state().compare_sessions.len(), 2);
    assert!(h.state().compare_for(a2_id).is_some());
    assert!(h.state().compare_for(b2_id).is_some());
    h.get_by_label("\"one\" → \"two\"");

    // Closing b2 closes only the (b1, b2) comparison and leaves (a1, a2) intact.
    h.state_mut().close_tab(3);
    h.run_steps(3);
    assert_eq!(h.state().compare_sessions.len(), 1);
    assert!(h.state().compare_for(a2_id).is_some());
    assert!(h.state().views.iter().find(|v| v.id == a1_id).is_some_and(|v| !v.compare_marks.is_empty()));
    assert!(h.state().views.iter().find(|v| v.id == a2_id).is_some_and(|v| !v.compare_marks.is_empty()));
}

#[test]
fn toggling_nanodoc_switch_in_one_comparison_does_not_affect_other_comparisons() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::{NanoDocDiffData, NanoDocSettings};
    use std::sync::Arc;

    let s = Session::new();
    let a1 = s.create_from_text("t", "Contract alpha one").unwrap().to_vec();
    let a2 = s.create_from_text("t", "Contract alpha two").unwrap().to_vec();
    let b1 = s.create_from_text("t", "Report beta one").unwrap().to_vec();
    let b2 = s.create_from_text("t", "Report beta two").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.set_nanodoc_settings(NanoDocSettings { base_url: "https://example.test/nanodoc".into(), access_token: "oat_synthetic".into() });
        app.open_bytes("a1.pdf", None, a1.clone()).unwrap();
        app.open_bytes("a2.pdf", None, a2.clone()).unwrap();
        app.open_bytes("b1.pdf", None, b1.clone()).unwrap();
        app.open_bytes("b2.pdf", None, b2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    let a1_id = h.state().views[0].id;
    let a2_id = h.state().views[1].id;
    let b1_id = h.state().views[2].id;
    let b2_id = h.state().views[3].id;

    let make_payload = |left: &str, right: &str| -> NanoDocDiffData {
        serde_json::from_value(serde_json::json!({
            "diffs": [{
                "id": 0,
                "main_type": "chars_replace",
                "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": left}],
                "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": right}]
            }]
        }))
        .unwrap()
    };

    let resolved_a = {
        let state = h.state();
        resolve_nanodoc_diff(
            state.session.get(a1_id).unwrap(),
            state.session.get(a2_id).unwrap(),
            Arc::new(make_payload("Contract alpha one", "Contract alpha two")),
        )
    };
    let resolved_b = {
        let state = h.state();
        resolve_nanodoc_diff(
            state.session.get(b1_id).unwrap(),
            state.session.get(b2_id).unwrap(),
            Arc::new(make_payload("Report beta one", "Report beta two")),
        )
    };

    {
        let app = h.state_mut();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(a1_id, a2_id, CompareOutcome::NanoDoc(resolved_a), true, true));
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(b1_id, b2_id, CompareOutcome::NanoDoc(resolved_b), true, false));
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);

    // On b2, NanoDoc switch is toggled on.
    assert!(h.state().compare_session_for_host(b2_id).unwrap().nanodoc_enabled);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));

    // Click NanoDoc switch on b2 to turn off enhancement ONLY for b2.
    // The UI turns off NanoDoc enhancement, clears NanoDoc rail/overlays, and switches immediately on the first step
    // while local comparison runs asynchronously in the background.
    h.get_by_label("NanoDoc cloud comparison").click();
    h.run_steps(2);
    assert!(!h.state().compare_session_for_host(b2_id).unwrap().nanodoc_enabled);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
    assert!(h.query_by_label("Next difference").is_none());
    assert!(h.state().views[2].compare_blocks.is_empty());
    assert!(h.state().views[3].compare_blocks.is_empty());

    wait_local_compare(&mut h);

    assert!(!h.state().compare_session_for_host(b2_id).unwrap().nanodoc_enabled);
    assert!(matches!(h.state().compare_for(b2_id).unwrap().outcome, CompareOutcome::Local { .. }));
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
    h.get_by_label("1 Replaced");

    // Switching back to a2: a2's NanoDoc switch remains checked AND its data/recompare remain NanoDoc!
    h.state_mut().active = Some(1);
    h.run_steps(3);

    assert!(h.state().compare_session_for_host(a2_id).unwrap().nanodoc_enabled);
    assert!(matches!(h.state().compare_for(a2_id).unwrap().outcome, CompareOutcome::NanoDoc(_)));
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_label("Next difference");
    h.get_by_label("Cached");

    // Recompare on a2 still runs in NanoDoc cloud mode (does not downgrade to local).
    h.get_by_label("Recompare").click();
    h.run_steps(2);
    assert!(
        h.state().compare_session_for_host(a2_id).is_some_and(|s| s.pending.is_some() || s.error.is_some()),
        "a2 Recompare must still use NanoDoc cloud mode"
    );
    if let Some(p) = h.state_mut().compare_session_for_host_mut(a2_id).and_then(|s| s.pending.take()) {
        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[test]
fn side_by_side_footer_and_rail_inputs_have_accessible_names() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    // Local side-by-side workspace: both pane footer page inputs pass accessibility check.
    let local_h = side_by_side();
    local_h.check_accessibility();

    // NanoDoc side-by-side workspace: footer page inputs, rail counter input, and rail badges pass.
    let s = Session::new();
    let v1 = s.create_from_text("t", "First line old.").unwrap().to_vec();
    let v2 = s.create_from_text("t", "First line new.").unwrap().to_vec();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);
    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "First line old."}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "First line new."}]
        }]
    }))
    .unwrap();
    let resolved = resolve_nanodoc_diff(h.state().session.get(old_id).unwrap(), h.state().session.get(new_id).unwrap(), Arc::new(payload));
    {
        let app = h.state_mut();
        let mut cmp = nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false);
        cmp.selected = Some(0);
        app.set_compare_state(cmp);
        app.right = Some(RightPanel::Compare);
    }
    h.run_steps(3);
    h.check_accessibility();
}

#[test]
fn recent_nanodoc_compare_record_persists_and_reopens_without_uploading() {
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{DiffCache, NanoDocCache, NanoDocDiffData, NanoDocSettings};

    let dir = TempDir::new("nanopdf-recent-nanodoc-compare");
    let cache_dir = dir.0.join("cache");
    std::fs::create_dir_all(cache_dir.join("diff")).unwrap();

    let s = Session::new();
    let v1 = s.create_from_text("t", "Baseline agreement text").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Updated agreement text").unwrap().to_vec();
    let old_path = dir.0.join("old.pdf");
    let new_path = dir.0.join("new.pdf");
    std::fs::write(&old_path, &v1).unwrap();
    std::fs::write(&new_path, &v2).unwrap();

    // Unreachable gateway URL guarantees that any network upload attempt would fail.
    let base_url = "https://unreachable.example.test/nanodoc";
    let token = "oat_recent_compare_cache_test";
    let scope = NanoDocCache::credential_scope(token);
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Baseline agreement text"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Updated agreement text"}]
        }]
    }))
    .unwrap();
    DiffCache::persistent(cache_dir.join("diff")).seed_cached(base_url, &v1, &v2, &scope, payload).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1600.0)).build_eframe({
        let cache_dir = cache_dir.clone();
        move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.set_nanodoc_cache_directory(cache_dir.clone());
            app.set_nanodoc_settings(NanoDocSettings { base_url: base_url.into(), access_token: token.into() });
            app
        }
    });
    h.run_steps(3);

    let home_card = h
        .query_all_by_label("NanoDoc Document Compare")
        .max_by_key(|n| n.accesskit_node().raw_bounds().unwrap().x0 as i32)
        .expect("Home NanoDoc Document Compare card");
    home_card.click();
    h.run_steps(2);
    {
        let app = h.state_mut();
        app.compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(old_path.clone()));
        app.compare_draft.new = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(new_path.clone()));
        app.compare_draft.nanodoc_enabled = true;
    }
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(3);

    assert!(h.state().compare_session_for_host(h.state().views[0].id).is_some_and(|sess| sess.pending.is_none()));
    assert!(matches!(h.state().active_compare().unwrap().outcome, CompareOutcome::NanoDoc(_)));
    assert!(h.state().active_compare().unwrap().is_nanodoc_cache);
    assert!(h.state().active_compare().unwrap().side_by_side);
    assert_eq!(h.state().recent_compares.len(), 1);
    assert_eq!(h.state().recent_compares[0].diff_count, Some(1));
    assert!(h.state().recent_compares[0].nanodoc);
    assert!(h.state().recent.is_empty());

    // Close the compare window and serialize settings as across an app restart.
    h.get_by_label("Exit compare").click();
    h.run_steps(3);
    assert!(h.state().views.is_empty());
    h.get_by_label("old.pdf → new.pdf");
    let persisted = h.state().persist();

    // Restart into a brand-new NanoPdfApp using the same persisted state and disk diff cache.
    let mut h2 = Harness::builder().with_size(egui::vec2(1400.0, 1600.0)).build_eframe({
        let cache_dir = cache_dir.clone();
        move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.restore(&persisted);
            app.set_nanodoc_cache_directory(cache_dir.clone());
            app.set_nanodoc_settings(NanoDocSettings { base_url: base_url.into(), access_token: token.into() });
            app
        }
    });
    h2.run_steps(3);

    // Click the comparison record directly in Recent: enters dual-document NanoDoc view with zero uploads.
    h2.get_by_label("old.pdf → new.pdf").click();
    h2.run_steps(3);

    assert_eq!(h2.state().views.len(), 1);
    let host_id = h2.state().views[0].id;
    let sess = h2.state().compare_session_for_host(host_id).expect("compare session active");
    assert!(sess.pending.is_none(), "must restore from DiffCache synchronously without uploading");
    assert!(sess.error.is_none());
    assert!(sess.companion.as_ref().is_some_and(|c| c.name == "old.pdf"));
    let cmp = h2.state().active_compare().expect("compare state installed");
    assert!(cmp.side_by_side);
    assert!(cmp.is_nanodoc_cache);
    assert!(matches!(cmp.outcome, CompareOutcome::NanoDoc(_)));
    assert_eq!(h2.state().right, Some(RightPanel::Compare));
    h2.get_by_label("Cached");
    h2.get_by_label("Next difference");

    // Exit compare returns to Home, where hovering lets the user remove the comparison record.
    h2.get_by_label("Exit compare").click();
    h2.run_steps(3);
    assert!(h2.state().views.is_empty());
    h2.get_by_label("old.pdf → new.pdf").hover();
    h2.run_steps(2);
    h2.get_by_label("Remove old.pdf → new.pdf from Recent").click();
    h2.run_steps(2);
    assert!(h2.state().recent_compares.is_empty());
    h2.get_by_label_contains("Files you open in NanoPDF appear here");
}

fn blank_pages_pdf(count: usize) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::with_capacity(2 + count);
    offsets.push(out.len());
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let kids: String = (0..count).map(|i| format!("{} 0 R", i + 3)).collect::<Vec<_>>().join(" ");
    offsets.push(out.len());
    out.extend_from_slice(format!("2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {count} >>\nendobj\n").as_bytes());
    for i in 0..count {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>\nendobj\n", i + 3).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", count + 3).as_bytes());
    out
}

#[test]
fn side_page_footer_fits_three_digit_pages_and_long_filenames() {
    let old_pdf = blank_pages_pdf(125);
    let new_pdf = blank_pages_pdf(125);
    let long_old = "LongCompanyName2023AnnualAuditReport_ExtraSuffix_ArchiveCopy.pdf";
    let long_new = "LongCompanyName2024AnnualAuditReport_ExtraSuffix_ArchiveCopy.pdf";
    let mut h = Harness::builder().with_size(egui::vec2(1024.0, 600.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes(long_old, None, old_pdf.clone()).unwrap();
        app.open_bytes(long_new, None, new_pdf.clone()).unwrap();
        let old_id = app.views[0].id;
        let new_id = app.views[1].id;
        let comparison = app.session.compare(old_id, new_id).unwrap();
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(
            old_id,
            new_id,
            nanopdf_engine::compare::CompareOutcome::Local { comparison, visual: Vec::new() },
            true,
            false,
        ));
        app.right = Some(RightPanel::Compare);
        app
    });
    h.run_steps(2);

    for v in &mut h.state_mut().views {
        v.go_to_page(121);
    }
    h.run_steps(4);

    let inputs = [h.get_by_label(&format!("Current page: {long_old}")).rect(), h.get_by_label(&format!("Current page: {long_new}")).rect()];
    let totals: Vec<_> = h.query_all_by_label("/ 125").map(|n| n.rect()).collect();
    assert_eq!(totals.len(), 2, "both compare panes show / 125: {totals:?}");

    // The page input must grow to fit 3 digits + internal padding (wider than the fixed 36 px
    // box), stay inside the 26 px footer, and leave room after the truncated filename.
    for (input, total) in inputs.iter().zip(totals.iter()) {
        assert!(input.width() >= 38.0, "3-digit page input too narrow: {input:?}");
        assert!(input.bottom() <= 600.0, "page input extends past footer bottom: {input:?}");
        assert!(total.right() < 1024.0, "footer total clipped off-screen: {total:?}");
        assert!(input.right() < total.left(), "input {input:?} overlaps total {total:?}");
    }
}

#[test]
fn disabling_or_cancelling_in_flight_cloud_compare_unselects_switch_and_preserves_cache() {
    use egui::accesskit::Toggled;
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{CachedDiff, DiffProgress, DiffStage, NanoDocDiffData, NanoDocSettings};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let cache_dir = TempDir::new("nanopdf-detach-cloud-compare");
    std::fs::create_dir_all(cache_dir.0.join("diff")).unwrap();

    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause one baseline").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two revised").unwrap().to_vec();
    let base_url = "https://example.test/nanodoc";
    let token = "oat_synthetic";
    let scope = nanodoc_client::NanoDocCache::credential_scope(token);

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe({
        let cache_dir = cache_dir.0.clone();
        let v1 = v1.clone();
        let v2 = v2.clone();
        move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.set_nanodoc_cache_directory(cache_dir);
            app.set_nanodoc_settings(NanoDocSettings { base_url: base_url.into(), access_token: token.into() });
            app.open_bytes("v1.pdf", None, v1).unwrap();
            app.open_bytes("v2.pdf", None, v2).unwrap();
            let old_id = app.views[0].id;
            let new_id = app.views[1].id;
            let comparison = app.session.compare(old_id, new_id).unwrap();
            app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(
                old_id,
                new_id,
                CompareOutcome::Local { comparison, visual: Vec::new() },
                true,
                false,
            ));
            app.right = Some(RightPanel::Compare);
            app
        }
    });
    h.run_steps(3);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::False));

    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let old_arc = h.state().session.get(old_id).unwrap().bytes.clone();
    let new_arc = h.state().session.get(new_id).unwrap().bytes.clone();

    // 1. Not uploaded yet (`Uploading`): clicking Cancel on the banner aborts the upload AND unselects the switch.
    let cancel_upload = Arc::new(AtomicBool::new(false));
    let (_tx_u, rx_u) = mpsc::channel();
    h.state_mut().set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: old_arc.clone(),
        new_bytes: new_arc.clone(),
        receiver: rx_u,
        progress: DiffProgress::with_stage(DiffStage::Uploading),
        cancel: cancel_upload.clone(),
        force: false,
    });
    h.run_steps(2);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::False));
    assert!(cancel_upload.load(Ordering::Relaxed), "upload not yet completed must be cancelled");

    // 2. Already uploaded (`Parsing` / queued): clicking Cancel detaches without cancelling so it finishes into cache.
    let cancel_a = Arc::new(AtomicBool::new(false));
    let (tx_a, rx_a) = mpsc::channel();
    h.state_mut().set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: old_arc.clone(),
        new_bytes: new_arc.clone(),
        receiver: rx_a,
        progress: DiffProgress::with_stage(DiffStage::Parsing),
        cancel: cancel_a.clone(),
        force: false,
    });
    h.run_steps(2);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::True));

    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::False));
    assert!(!cancel_a.load(Ordering::Relaxed), "already-uploaded cloud job continues to populate cache");
    assert!(h.state().active_compare_session().is_some_and(|sess| !sess.nanodoc_enabled && sess.pending.is_none()));

    // Background job finishes and persists to DiffCache without pulling the UI out of Local Compare.
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause one baseline"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause two revised"}]
        }]
    }))
    .unwrap();
    nanopdf_engine::nanodoc::DiffCache::persistent(cache_dir.0.join("diff")).seed_cached(base_url, &v1, &v2, &scope, payload.clone()).unwrap();
    tx_a.send(Ok(CachedDiff {
        data: Arc::new(payload),
        left_rotations: Default::default(),
        right_rotations: Default::default(),
        source: "uploaded",
        warning: None,
    }))
    .unwrap();
    h.run_steps(2);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::Local { .. })));

    // Re-enabling NanoDoc cloud comparison immediately uses the cached result (and switch toggles back on).
    h.get_by_label("NanoDoc cloud comparison").click();
    h.run_steps(3);
    assert!(h.state().active_compare().is_some_and(|c| matches!(c.outcome, CompareOutcome::NanoDoc(_)) && c.is_nanodoc_cache));
    h.get_by_label("Cached");

    // 3. Turning OFF via the switch itself during `Parsing` also detaches without cancelling, while `Uploading` cancels.
    h.get_by_label("NanoDoc cloud comparison").click();
    wait_local_compare(&mut h);
    let cancel_b = Arc::new(AtomicBool::new(false));
    let (_tx_b, rx_b) = mpsc::channel();
    h.state_mut().set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: old_arc,
        new_bytes: new_arc,
        receiver: rx_b,
        progress: DiffProgress::with_stage(DiffStage::Parsing),
        cancel: cancel_b.clone(),
        force: false,
    });
    h.run_steps(2);
    h.get_by_label("NanoDoc cloud comparison").click();
    wait_local_compare(&mut h);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::False));
    assert!(!cancel_b.load(Ordering::Relaxed), "toggling switch off after upload detaches rather than aborting in-flight job");
}

#[test]
fn clicking_already_selected_middle_rail_diff_does_nothing() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Page one old\x0cPage two old").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Page one new\x0cPage two new").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("old.pdf", None, v1.clone()).unwrap();
        app.open_bytes("new.pdf", None, v2.clone()).unwrap();
        let old_id = app.views[0].id;
        let new_id = app.views[1].id;
        let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "chars_replace",
                    "left": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": "Page one old"}],
                    "right": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": "Page one new"}]
                },
                {
                    "id": 1,
                    "main_type": "chars_replace",
                    "left": [{"page": 1, "location": [40.0, 500.0, 200.0, 540.0], "source_text": "Page two old"}],
                    "right": [{"page": 1, "location": [40.0, 500.0, 200.0, 540.0], "source_text": "Page two new"}]
                }
            ]
        }))
        .unwrap();
        let resolved = resolve_nanodoc_diff(app.session.get(old_id).unwrap(), app.session.get(new_id).unwrap(), Arc::new(payload));
        let mut cmp = nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false);
        cmp.selected = Some(0);
        app.set_compare_state(cmp);
        app.right = Some(RightPanel::Compare);
        app
    });
    h.run_steps(6);

    // Let any initial jump/alignment settle completely.
    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));
    assert_eq!(h.state().active_compare().unwrap().anchor_jump_frames, 0);
    assert!(!h.state().active_compare().unwrap().align_after_jump);

    // Click the already-selected middle rail icon (#1): must be a complete no-op (no re-jump / no align).
    let icon_1 = h.get_by_label_contains("#1 ");
    icon_1.click();
    // Run a single frame so `compare_action` would have set `anchor_jump_frames` / `align_after_jump` if triggered.
    h.run_steps(1);

    let cmp = h.state().active_compare().unwrap();
    assert_eq!(cmp.selected, Some(0));
    assert_eq!(cmp.anchor_jump_frames, 0, "re-clicking selected rail icon must not trigger a page jump");
    assert!(!cmp.align_after_jump, "re-clicking selected rail icon must not re-align panes");
    assert!(h.state().views[0].goto.is_none() && h.state().views[1].goto.is_none());

    // Clicking a different rail icon (#2) still selects and jumps normally.
    h.get_by_label_contains("#2 ").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));
}

#[test]
fn clicking_already_selected_right_panel_diff_does_nothing() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    // 1. NanoDoc mode: clicking the selected card in the right panel does nothing.
    let s = Session::new();
    let v1 = s.create_from_text("t", "Page one old\x0cPage two old").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Page one new\x0cPage two new").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe({
        let v1 = v1.clone();
        let v2 = v2.clone();
        move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.open_bytes("old.pdf", None, v1.clone()).unwrap();
            app.open_bytes("new.pdf", None, v2.clone()).unwrap();
            let old_id = app.views[0].id;
            let new_id = app.views[1].id;
            let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
                "diffs": [
                    {
                        "id": 0,
                        "main_type": "chars_replace",
                        "left": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": "Page one old"}],
                        "right": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": "Page one new"}]
                    },
                    {
                        "id": 1,
                        "main_type": "chars_replace",
                        "left": [{"page": 1, "location": [40.0, 500.0, 200.0, 540.0], "source_text": "Page two old"}],
                        "right": [{"page": 1, "location": [40.0, 500.0, 200.0, 540.0], "source_text": "Page two new"}]
                    }
                ]
            }))
            .unwrap();
            let resolved = resolve_nanodoc_diff(app.session.get(old_id).unwrap(), app.session.get(new_id).unwrap(), Arc::new(payload));
            let mut cmp = nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false);
            cmp.selected = Some(0);
            app.set_compare_state(cmp);
            app.right = Some(RightPanel::Compare);
            app
        }
    });
    h.run_steps(6);

    assert_eq!(h.state().active_compare().unwrap().selected, Some(0));
    assert_eq!(h.state().active_compare().unwrap().anchor_jump_frames, 0);
    assert!(!h.state().active_compare().unwrap().align_after_jump);

    // Click the already-selected card (#1) in the right panel: must be a complete no-op.
    let card_1 = h.get_by_label_contains("1. Paragraph text changed");
    card_1.click();
    h.run_steps(1);

    let cmp = h.state().active_compare().unwrap();
    assert_eq!(cmp.selected, Some(0));
    assert_eq!(cmp.anchor_jump_frames, 0, "re-clicking selected right-panel card must not trigger a jump");
    assert!(!cmp.align_after_jump, "re-clicking selected right-panel card must not re-align panes");
    assert!(!cmp.scroll_drawer_to_selected, "re-clicking selected right-panel card must not scroll drawer");
    assert!(h.state().views[0].goto.is_none() && h.state().views[1].goto.is_none());

    // Clicking a different card (#2) selects it normally.
    h.get_by_label_contains("2. Paragraph text changed").click();
    h.run_steps(2);
    assert_eq!(h.state().active_compare().unwrap().selected, Some(1));

    // 2. Local compare mode: click once to select, then re-clicking the already-selected item does nothing.
    let mut h_local = side_by_side();
    h_local.get_by_label("\"five\" → \"three\"").click();
    for _ in 0..20 {
        h_local.run_steps(1);
        let cmp = h_local.state().active_compare().unwrap();
        if cmp.selected == Some(0) && cmp.anchor_jump_frames == 0 {
            break;
        }
    }
    assert_eq!(h_local.state().active_compare().unwrap().selected, Some(0));
    assert_eq!(h_local.state().active_compare().unwrap().anchor_jump_frames, 0);
    h_local.state_mut().active_compare_mut().unwrap().align_after_jump = false;

    h_local.get_by_label("\"five\" → \"three\"").click();
    h_local.run_steps(1);

    let cmp_local = h_local.state().active_compare().unwrap();
    assert_eq!(cmp_local.selected, Some(0));
    assert_eq!(cmp_local.anchor_jump_frames, 0, "re-clicking selected local diff must not jump");
    assert!(!cmp_local.align_after_jump, "re-clicking selected local diff must not align panes");
    assert!(!cmp_local.scroll_drawer_to_selected);
    assert!(h_local.state().views[0].goto.is_none() && h_local.state().views[1].goto.is_none());
}

#[test]
fn resizing_compare_drawer_does_not_flicker_bottom_items() {
    use nanopdf_engine::compare::{CompareOutcome, resolve_nanodoc_diff};
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::sync::Arc;

    let s = Session::new();
    let v1 = s.create_from_text("t", "Baseline").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Revised").unwrap().to_vec();
    let diffs: Vec<_> = (1..=13)
        .map(|n| {
            serde_json::json!({
                "id": n - 1,
                "main_type": "chars_replace",
                "left": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": format!("Old {n}")}],
                "right": [{"page": 0, "location": [40.0, 60.0, 200.0, 80.0], "source_text": format!("Item {n}")}]
            })
        })
        .collect();
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({ "diffs": diffs })).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1050.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("old.pdf", None, v1.clone()).unwrap();
        app.open_bytes("new.pdf", None, v2.clone()).unwrap();
        let old_id = app.views[0].id;
        let new_id = app.views[1].id;
        let resolved = resolve_nanodoc_diff(app.session.get(old_id).unwrap(), app.session.get(new_id).unwrap(), Arc::new(payload));
        app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, false));
        app.right = Some(RightPanel::Compare);
        app
    });
    h.run_steps(4);

    // Cards 12 and 13 fit near the bottom of the drawer after measurement (~65 px per short card).
    assert!(h.query_by_label("Right: Item 12").is_some(), "item 12 should be visible before resizing");
    assert!(h.query_by_label("Right: Item 13").is_some(), "item 13 should be visible before resizing");

    // Drag-resizing the right drawer wider/narrower must keep cards 12 and 13 visible on every frame
    // instead of resetting measured heights to 104 px and culling them out for one frame per step.
    for step in 0..4 {
        h.state_mut().side_panels.side_width += if step < 2 { 16.0 } else { -16.0 };
        h.run_steps(1);
        assert!(h.query_by_label("Right: Item 12").is_some(), "item 12 flickered away on resize step {step}");
        assert!(h.query_by_label("Right: Item 13").is_some(), "item 13 flickered away on resize step {step}");
    }
}

#[test]
fn closing_compare_tab_or_exiting_compare_keeps_in_flight_job_for_cache() {
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{CachedDiff, DiffProgress, DiffStage, NanoDocDiffData, NanoDocSettings};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let cache_dir = TempDir::new("nanopdf-exit-keeps-compare-job");
    std::fs::create_dir_all(cache_dir.0.join("diff")).unwrap();

    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause one original").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two updated").unwrap().to_vec();
    let base_url = "https://example.test/nanodoc";
    let token = "oat_synthetic";
    let scope = nanodoc_client::NanoDocCache::credential_scope(token);

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe({
        let cache_dir = cache_dir.0.clone();
        let v1 = v1.clone();
        let v2 = v2.clone();
        move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.set_nanodoc_cache_directory(cache_dir);
            app.set_nanodoc_settings(NanoDocSettings { base_url: base_url.into(), access_token: token.into() });
            app.open_bytes("v1.pdf", None, v1).unwrap();
            app.open_bytes("v2.pdf", None, v2).unwrap();
            let old_id = app.views[0].id;
            let new_id = app.views[1].id;
            let comparison = app.session.compare(old_id, new_id).unwrap();
            app.set_compare_state(nanopdf_ui_egui::compare_ui::CompareState::new(
                old_id,
                new_id,
                CompareOutcome::Local { comparison, visual: Vec::new() },
                true,
                false,
            ));
            app.right = Some(RightPanel::Compare);
            app
        }
    });
    h.run_steps(3);

    // 1. Click "Exit compare" while a cloud compare task is in flight: must NOT interrupt it.
    let old_id = h.state().views[0].id;
    let new_id = h.state().views[1].id;
    let old_arc = h.state().session.get(old_id).unwrap().bytes.clone();
    let new_arc = h.state().session.get(new_id).unwrap().bytes.clone();
    let cancel_exit = Arc::new(AtomicBool::new(false));
    let (tx_exit, rx_exit) = mpsc::channel();
    h.state_mut().set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: old_arc.clone(),
        new_bytes: new_arc.clone(),
        receiver: rx_exit,
        progress: DiffProgress::with_stage(DiffStage::Uploading),
        cancel: cancel_exit.clone(),
        force: false,
    });
    h.run_steps(2);
    h.get_by_label("Exit compare").click();
    h.run_steps(3);
    assert!(!cancel_exit.load(Ordering::Relaxed), "Exit compare must keep in-flight job running");

    // Reopen Compare on the same files while still running: reattaches instead of restarting.
    h.state_mut().open_bytes("v1.pdf", None, v1.clone()).unwrap();
    h.state_mut().open_bytes("v2.pdf", None, v2.clone()).unwrap();
    let old_2 = h.state().views[h.state().views.len() - 2].id;
    let new_2 = h.state().views[h.state().views.len() - 1].id;
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    {
        let app = h.state_mut();
        app.compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(old_2));
        app.compare_draft.new = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(new_2));
        app.compare_draft.nanodoc_enabled = true;
    }
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    h.run_steps(2);
    assert!(
        h.state().compare_session_for_host(new_2).and_then(|s| s.pending.as_ref()).is_some_and(|p| Arc::ptr_eq(&p.cancel, &cancel_exit)),
        "reopening compare while background task is running must reattach it"
    );

    // 2. Close the compare tab directly while in flight: must NOT interrupt either; once finished
    // and cached, reopening Compare loads straight from cache.
    let active_idx = h.state().active.unwrap();
    h.state_mut().close_tab(active_idx);
    h.run_steps(2);
    assert!(!cancel_exit.load(Ordering::Relaxed), "closing compare tab must keep in-flight job running");

    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause one original"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause two updated"}]
        }]
    }))
    .unwrap();
    nanopdf_engine::nanodoc::DiffCache::persistent(cache_dir.0.join("diff")).seed_cached(base_url, &v1, &v2, &scope, payload.clone()).unwrap();
    tx_exit
        .send(Ok(CachedDiff {
            data: Arc::new(payload),
            left_rotations: Default::default(),
            right_rotations: Default::default(),
            source: "uploaded",
            warning: None,
        }))
        .unwrap();
    h.run_steps(2);

    h.state_mut().open_bytes("v1.pdf", None, v1).unwrap();
    h.state_mut().open_bytes("v2.pdf", None, v2).unwrap();
    let old_3 = h.state().views[h.state().views.len() - 2].id;
    let new_3 = h.state().views[h.state().views.len() - 1].id;
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    {
        let app = h.state_mut();
        app.compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(old_3));
        app.compare_draft.new = Some(nanopdf_ui_egui::compare_ui::CompareSource::Tab(new_3));
        app.compare_draft.nanodoc_enabled = true;
    }
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    h.run_steps(3);
    assert!(h.state().compare_for(new_3).is_some_and(|c| matches!(c.outcome, CompareOutcome::NanoDoc(_)) && c.is_nanodoc_cache));
    h.get_by_label("Cached");
}

#[test]
fn cancelling_initial_cloud_compare_during_upload_keeps_side_by_side_and_runs_local_compare() {
    use egui::accesskit::Toggled;
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{DiffProgress, DiffStage, NanoDocSettings};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let dir = TempDir::new("nanopdf-cancel-initial-upload");
    let s = Session::new();
    let v1 = s.create_from_text("t", "Clause one baseline").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two revised").unwrap().to_vec();
    let disk_old = dir.0.join("old.pdf");
    std::fs::write(&disk_old, &v1).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe({
        let v2 = v2.clone();
        move |_cc| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.set_nanodoc_settings(NanoDocSettings { base_url: "https://example.test/nanodoc".into(), access_token: "oat_synthetic".into() });
            app.open_bytes("new.pdf", None, v2).unwrap();
            app
        }
    });
    h.run_steps(3);

    // Start a fresh disk-companion vs tab comparison (only 1 tab open, 1 companion doc).
    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.state_mut().compare_draft.old = Some(nanopdf_ui_egui::compare_ui::CompareSource::Path(disk_old));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    for _ in 0..80 {
        h.run_steps(1);
        if h.state().dialog.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.state().dialog.is_none(), "Compare Files dialog should finish preparing disk file");

    let host_id = h.state().views[0].id;
    let (old_id, new_id, old_arc, new_arc) = {
        let app = h.state_mut();
        let sess = app.compare_session_for_host_mut(host_id).expect("compare session created");
        let prev = sess.pending.take().expect("initial compare starts cloud job");
        prev.cancel.store(true, Ordering::Relaxed);
        (prev.old_id, prev.new_id, prev.old_bytes, prev.new_bytes)
    };

    let cancel_upload = Arc::new(AtomicBool::new(false));
    let (_tx, rx) = mpsc::channel();
    h.state_mut().set_pending_compare(nanopdf_ui_egui::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: old_arc,
        new_bytes: new_arc,
        receiver: rx,
        progress: DiffProgress::with_stage(DiffStage::Uploading),
        cancel: cancel_upload.clone(),
        force: false,
    });
    h.run_steps(2);
    h.get_by_label("Uploading files…");

    // Clicking Cancel during initial upload aborts the upload AND runs local side-by-side compare
    // instead of closing the companion document back into a single-document view.
    h.get_by_label("Cancel").click();
    wait_local_compare(&mut h);

    assert!(cancel_upload.load(Ordering::Relaxed), "upload not yet completed must be aborted");
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(Toggled::False));
    let sess = h.state().active_compare_session().expect("compare session must remain active");
    assert!(sess.companion.is_some(), "companion file must remain open for side-by-side view");
    assert!(sess.state.as_ref().is_some_and(|c| c.side_by_side && matches!(c.outcome, CompareOutcome::Local { .. })));
    h.get_by_label("Exit compare");
}

#[test]
fn home_all_tools_compare_opens_compare_files_dialog_instead_of_single_file_picker() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app
    });
    h.run_steps(3);
    assert!(h.state().active.is_none());

    // Enter Compare from the left All tools sidebar on Home.
    let compare_nodes: Vec<_> = h.query_all_by_label("NanoDoc Document Compare").collect();
    let sidebar_compare = compare_nodes.into_iter().min_by_key(|n| n.accesskit_node().raw_bounds().unwrap().x0 as i32).expect("sidebar compare tool");
    sidebar_compare.click();
    h.run_steps(2);

    h.state_mut().pick_override = Some(vec![]);
    h.get_by_label("Select files to compare").click();
    h.run_steps(2);

    assert_eq!(h.state().dialog, Some(nanopdf_ui_egui::Dialog::CompareFiles));
    h.get_by_label("Compare Files");
    h.get_by_label("Old file:");
    h.get_by_label("New file:");
}
