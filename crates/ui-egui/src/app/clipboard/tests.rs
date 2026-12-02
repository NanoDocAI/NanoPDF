use super::*;
use nanopdf_engine::clipboard::{self, ClipboardFragment};
use std::sync::{Arc, atomic::AtomicBool, mpsc};

fn app() -> NanoPdfApp {
    let mut app = NanoPdfApp::new();
    app.system_clipboard = false;
    app.create_blank();
    app
}

fn text(value: &str) -> Arc<nanopdf_render::PageText> {
    Arc::new(nanopdf_render::PageText {
        glyphs: value
            .chars()
            .map(|ch| nanopdf_render::TextGlyph { text: ch.into(), rect: [0.0, 0.0, 10.0, 10.0], quad: [[0.0, 0.0]; 4], direction: [1.0, 0.0] })
            .collect(),
        line_of: value.chars().map(|_| 0).collect(),
        space_before: value.chars().map(|_| false).collect(),
    })
}

fn pending(app: &mut NanoPdfApp) -> Arc<AtomicBool> {
    let id = app.views[0].id;
    let (tx, rx) = mpsc::channel();
    tx.send(Ok(clipboard::build(&[ClipboardFragment::Text("OLD".into())]).unwrap())).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    app.document_copy = Some(DocumentCopy {
        doc: id,
        rx,
        bytes: app.session.get(id).unwrap().bytes.clone(),
        selection: app.views[0].selection_identity(),
        cancel: cancel.clone(),
    });
    cancel
}

fn commands(ctx: &egui::Context, action: impl FnOnce(&egui::Context)) -> Vec<egui::OutputCommand> {
    let mut action = Some(action);
    let mut output = ctx.run_ui(Default::default(), |ui| {
        if let Some(action) = action.take() {
            action(ui.ctx());
        }
    });
    output.textures_delta.clear();
    output.platform_output.commands
}

#[test]
fn newer_copy_replaces_queued_commands_and_cancels_ready_old_result() {
    let mut app = app();
    let ctx = egui::Context::default();
    let cancel = pending(&mut app);
    app.views[0].texts.insert(0, text("fresh <body>"));
    app.views[0].select_text(0, 0, usize::MAX);
    let output = commands(&ctx, |ctx| {
        ctx.copy_text("queued stale".into());
        assert!(app.copy_selected_text(0, ctx));
        app.finish_document_copy(ctx);
    });
    assert_eq!(output, vec![egui::OutputCommand::CopyText("fresh <body>".into())]);
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.document_copy.is_none());
}

#[test]
fn ready_copy_is_discarded_after_edit_close_or_new_text_field_copy() {
    for change in ["edit", "close", "field"] {
        let mut app = app();
        let ctx = egui::Context::default();
        let cancel = pending(&mut app);
        let id = app.views[0].id;
        if change == "edit" {
            app.session.apply(id, nanopdf_engine::Edit::RotatePages { pages: vec![0], degrees: 90 }).unwrap();
        } else if change == "close" {
            app.session.close(id);
        }
        let output = commands(&ctx, |ctx| {
            if change == "field" {
                ctx.copy_text("new field".into());
            }
            app.finish_document_copy(ctx);
        });
        assert!(app.document_copy.is_none());
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        let expected = if change == "field" { vec![egui::OutputCommand::CopyText("new field".into())] } else { vec![] };
        assert_eq!(output, expected, "{change}");
    }
}

#[test]
fn cross_page_copy_is_discarded_after_cancel_reselect_tool_or_credentials_change() {
    use nanopdf_engine::text_selection::PageGlyphPosition;
    for action in ["cancel", "reselect", "tool", "credentials", "disable"] {
        let mut app = app();
        let id = app.views[0].id;
        app.session.apply(id, nanopdf_engine::Edit::InsertBlankPage { at: 1, width: 300.0, height: 400.0 }).unwrap();
        app.views[0].document_changed(&app.session.get(id).unwrap().info);
        app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "ak-test".into(), base_url: "http://127.0.0.1:1".into() });
        let anchor = PageGlyphPosition { page: 0, glyph: 1 };
        let focus = PageGlyphPosition { page: 1, glyph: 1 };
        assert!(app.views[0].select_document_text(anchor, focus));
        let cancel = pending(&mut app);
        match action {
            "cancel" => app.views[0].clear_selection(),
            "reselect" => {
                assert!(app.views[0].select_document_text(anchor, focus));
            }
            "tool" => app.quick_tool = QuickTool::Hand,
            "credentials" => {
                app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { access_token: "ak-new".into(), base_url: "http://127.0.0.1:1".into() })
            }
            "disable" => app.set_nanodoc_settings(Default::default()),
            _ => panic!("unexpected action {action}"),
        }
        let output = commands(&egui::Context::default(), |ctx| app.finish_document_copy(ctx));
        assert!(output.is_empty(), "{action}");
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed), "{action}");
    }
}

#[test]
fn selected_page_failure_aborts_cross_page_copy_but_unselected_pages_are_not_read() {
    use nanopdf_engine::text_selection::PageGlyphPosition;
    let mut app = app();
    let id = app.views[0].id;
    for at in 1..4 {
        app.session.apply(id, nanopdf_engine::Edit::InsertBlankPage { at, width: 300.0, height: 400.0 }).unwrap();
    }
    app.views[0].document_changed(&app.session.get(id).unwrap().info);
    app.views[0].texts.insert(1, text("start"));
    app.views[0].texts.insert(2, text("finish"));
    app.views[0].text_failed.extend([0, 3]);
    assert!(app.views[0].select_document_text(PageGlyphPosition { page: 1, glyph: 2 }, PageGlyphPosition { page: 2, glyph: 2 }));
    let job = DocumentCopyJob::of(&app.views[0], app.session.get(id).unwrap());
    assert!(!job.needs_reading());
    assert_eq!(job.clipboard(&AtomicBool::new(false)).unwrap().unwrap().payload.plain_text, "art\nfin");
    app.views[0].texts.remove(&2);
    app.views[0].text_failed.insert(2);
    assert!(app.views[0].selected_text().is_none());
    assert!(app.command_enabled(nanopdf_engine::commands::command("edit.copy").unwrap()), "uncached ranges remain copyable through menus/control");
    let result = DocumentCopyJob::of(&app.views[0], app.session.get(id).unwrap()).clipboard(&AtomicBool::new(false)).unwrap();
    assert!(result.unwrap_err().contains("page 3"));
}

#[test]
fn optional_rtf_failure_still_copies_text_and_explains_the_missing_format() {
    let mut app = app();
    let built = clipboard::build(&[ClipboardFragment::Table(vec![vec!["selected".into(); 64]])]).unwrap();
    assert!(built.payload.rtf.is_none());
    let expected = built.payload.plain_text.clone();
    let output = commands(&egui::Context::default(), |ctx| assert!(app.publish_copy_result(Ok(built), ctx)));
    assert_eq!(output, vec![egui::OutputCommand::CopyText(expected)]);
    let toast = &app.toast.as_ref().unwrap().0;
    assert!(toast.contains("rtf") && toast.contains("63"), "{toast}");
}

#[test]
fn failed_page_aborts_whole_document_without_publishing_a_prefix() {
    let mut app = app();
    let id = app.views[0].id;
    app.session.apply(id, nanopdf_engine::Edit::InsertBlankPage { at: 1, width: 300.0, height: 400.0 }).unwrap();
    app.views[0].document_changed(&app.session.get(id).unwrap().info);
    app.views[0].texts.insert(0, text("prefix must not be published"));
    app.views[0].text_failed.insert(1);
    let job = DocumentCopyJob::of(&app.views[0], app.session.get(id).unwrap());
    let result = job.clipboard(&AtomicBool::new(false)).unwrap();
    assert!(result.as_ref().unwrap_err().contains("page 2"));
    let output = commands(&egui::Context::default(), |ctx| assert!(!app.publish_copy_result(result, ctx)));
    assert!(output.is_empty());
}

#[test]
fn denied_copy_checks_permission_before_starting_uncached_page_extraction() {
    let mut source = app();
    let id = source.views[0].id;
    source.session.apply(id, nanopdf_engine::Edit::InsertBlankPage { at: 1, width: 300.0, height: 400.0 }).unwrap();
    source
        .session
        .apply(
            id,
            nanopdf_engine::Edit::Protect(nanopdf_engine::Protection {
                permissions_password: Some("owner".into()),
                copy: false,
                ..Default::default()
            }),
        )
        .unwrap();
    let bytes = source.session.save_bytes(id).unwrap();
    let mut restricted = NanoPdfApp::new();
    restricted.system_clipboard = false;
    restricted.open_bytes("restricted.pdf", None, bytes.as_ref().clone()).unwrap();
    assert!(!restricted.session.get(restricted.views[0].id).unwrap().allows_copying());
    restricted.views[0].select_all();
    let output = commands(&egui::Context::default(), |ctx| assert!(!restricted.copy_selected_text(0, ctx)));
    assert!(output.is_empty());
    assert!(restricted.document_copy.is_none(), "denied before the copy worker starts");
    assert!(restricted.toast.is_some());
}

#[test]
fn running_matter_is_filtered_in_cached_and_uncached_cross_page_copies() {
    use nanopdf_engine::text_selection::PageGlyphPosition;
    for cached_pages in [0, 1, 2] {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        let bytes = app.session.create_blank(595.0, 842.0, 2).unwrap();
        app.open_bytes("running.pdf", None, bytes.as_ref().clone()).unwrap();
        let id = app.views[0].id;
        for page in 0..2 {
            for (value, y) in
                [("Header".to_owned(), 800.0), (format!("Body {}", page + 1), 600.0), ("Footer".to_owned(), 30.0), (format!("{}", page + 1), 10.0)]
            {
                app.session
                    .apply(
                        id,
                        nanopdf_engine::Edit::AddText {
                            page,
                            text: nanopdf_engine::AddedText { text: value, rect: [20.0, y, 300.0, y + 14.0], size: 12.0, ..Default::default() },
                        },
                    )
                    .unwrap();
            }
        }
        let doc = app.session.get(id).unwrap();
        app.views[0].document_changed(&doc.info);
        if cached_pages > 0 {
            let mut renderer = nanopdf_render::PageRenderer::new(doc.bytes.clone(), Default::default());
            for page in 0..cached_pages {
                let output = renderer.render(nanopdf_render::RenderRequest {
                    page,
                    kind: nanopdf_render::RequestKind::Text,
                    tile: None,
                    scale: 1.0,
                    tag: 0,
                    preview: false,
                });
                app.views[0].texts.insert(page, output.text.unwrap());
            }
        }
        for reverse in [false, true] {
            let a = PageGlyphPosition { page: 0, glyph: 8 };
            let b = PageGlyphPosition { page: 1, glyph: 9 };
            app.views[0].document_selection =
                Some(nanopdf_engine::text_selection::DocumentSelection { anchor: if reverse { b } else { a }, focus: if reverse { a } else { b } });
            let info = app.session.get(id).unwrap().info.clone();
            app.views[0].refresh_running_selection(&info);
            let job = DocumentCopyJob::of(&app.views[0], app.session.get(id).unwrap());
            let copy = job.clipboard(&AtomicBool::new(false)).unwrap().unwrap().payload;
            assert_eq!(copy.plain_text, "dy 1\nBody", "cached_pages={cached_pages}, reverse={reverse}");
            assert!(!copy.html.unwrap().contains("Footer"));
        }
    }
}

#[test]
fn running_selection_cache_tracks_arrivals_replacements_and_single_page() {
    use nanopdf_engine::text_selection::PageGlyphPosition;
    let mut app = app();
    let id = app.views[0].id;
    app.session.apply(id, nanopdf_engine::Edit::InsertBlankPage { at: 1, width: 595.0, height: 842.0 }).unwrap();
    let info = app.session.get(id).unwrap().info.clone();
    app.views[0].document_changed(&info);
    let layer = |header: &str| {
        let mut value = (*text(&format!("{header}Body"))).clone();
        for (i, glyph) in value.glyphs.iter_mut().enumerate() {
            let y = if i < header.len() { 10.0 } else { 150.0 };
            glyph.rect = [10.0, y, 20.0, y + 10.0];
            value.line_of[i] = u32::from(i >= header.len());
        }
        Arc::new(value)
    };
    app.views[0].texts.insert(0, layer("Header"));
    app.views[0].select_document_text(PageGlyphPosition { page: 0, glyph: 0 }, PageGlyphPosition { page: 1, glyph: 9 });
    app.views[0].refresh_running_selection(&info);
    // A unique title is kept until a second page establishes the repetition.
    assert!(app.views[0].selected_text().is_none());
    app.views[0].texts.insert(1, layer("Header"));
    app.views[0].refresh_running_selection(&info);
    assert_eq!(app.views[0].selected_text().as_deref(), Some("Body\nBody"));
    app.views[0].texts.insert(1, layer("Unique"));
    app.views[0].refresh_running_selection(&info);
    assert_eq!(app.views[0].selected_text().as_deref(), Some("Header\nBody\nUnique\nBody"));
    app.views[0].select_text(0, 0, 5);
    app.views[0].refresh_running_selection(&info);
    assert_eq!(app.views[0].selected_text().as_deref(), Some("Header"));
}
