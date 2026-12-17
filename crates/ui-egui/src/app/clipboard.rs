use super::*;

/// Why nothing can be copied out of the document: its security doesn't allow it (Table 22,
/// bit 5; #568).
pub(crate) fn copy_refused() -> &'static str {
    tl!("The document's security settings don't allow copying text and images")
}

pub(crate) fn print_refused() -> &'static str {
    tl!("The document's security settings don't allow printing")
}

enum ClipboardPaste {
    Text,
    Image(std::sync::Arc<egui::ColorImage>),
}

impl NanoPdfApp {
    /// Whether text and images may be copied out of document `id`; says why not when they may
    /// not. Reading aloud and accessibility tools don't ask (assistive technology may read
    /// anything, §7.6.4.2).
    pub(crate) fn may_copy(&mut self, id: DocId) -> bool {
        if self.session.get(id).is_none_or(nanopdf_engine::Document::allows_copying) {
            return true;
        }
        self.notify(copy_refused().to_string());
        false
    }

    /// ⌘C / ⌘X / ⌘V copy, cut and paste text or images on canvas (unless a text field has focus).
    pub(super) fn clipboard_keys(&mut self, i: usize, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let pastes: Vec<_> = ctx.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Paste(_) => Some(ClipboardPaste::Text),
                    egui::Event::PasteImage(image) => Some(ClipboardPaste::Image(image.clone())),
                    _ => None,
                })
                .collect()
        });
        let free = self.dialog.is_none() && !self.palette_open && !ctx.egui_wants_keyboard_input() && !self.is_preparing();
        if !free || self.views.get(i).is_some_and(|v| v.forms.focus.is_some() || v.organize) {
            self.receive_pastes(i, pastes, false);
            return;
        }
        let copy = ctx.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::Copy)))
            || ctx.input_mut(|input| input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::C)));
        let cut = ctx.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::Cut)))
            || ctx.input_mut(|input| input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::X)));
        let paste = ctx.input_mut(|input| input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::V)));

        if copy {
            let copied_tab = self.copy_selected_text(i, ctx);
            if !copied_tab && !self.views.get(i).is_some_and(|view| view.has_text_selection()) {
                if let Some(sel) = self.views.get(i).and_then(|v| v.image_selection.clone())
                    && let Some(id) = self.views.get(i).map(|v| v.id)
                    && self.may_copy(id)
                {
                    self.copy_page_image(sel.page, sel.index);
                } else if let Some(comp_slot) = compare_ui::visible_companion_slot(self, i)
                    && !self.copy_selected_text_slot(comp_slot, ctx)
                    && let Some(comp_view) = self.view(comp_slot)
                    && !comp_view.has_text_selection()
                    && let Some(sel) = comp_view.image_selection.clone()
                {
                    let comp_id = comp_view.id;
                    self.copy_page_image_for(comp_id, sel.page, sel.index);
                }
            }
        }
        if cut
            && let Some(sel) = self.views.get(i).and_then(|v| v.image_selection.clone())
            && let Some(id) = self.views.get(i).map(|v| v.id)
            && self.may_copy(id)
        {
            self.cut_page_image(sel.page, sel.index);
        }
        if !pastes.is_empty() {
            self.receive_pastes(i, pastes, true);
            return;
        }
        if paste {
            let has_override_image = matches!(self.clipboard_override, Some(crate::create_ui::Clip::Image { .. }));
            #[cfg(not(target_arch = "wasm32"))]
            let system_has_text = if !has_override_image && self.system_clipboard { crate::os_clipboard::has_text() } else { false };
            #[cfg(target_arch = "wasm32")]
            let system_has_text = false;

            if !has_override_image && system_has_text {
                self.last_copied_image = None;
                self.last_copied_file = None;
                return;
            }

            let page = self.views.get(i).map_or(0, |v| v.current);
            self.paste_image(page, None);
        }
    }

    fn receive_pastes(&mut self, view: usize, pastes: Vec<ClipboardPaste>, images_allowed: bool) {
        let page = self.views.get(view).map_or(0, |view| view.current);
        for paste in pastes {
            match paste {
                ClipboardPaste::Text => {
                    // Text fields may own the paste; the canvas cache still observes its contents.
                    self.last_copied_image = None;
                    self.last_copied_file = None;
                }
                ClipboardPaste::Image(image) if images_allowed => {
                    self.paste_received_image(page, &image);
                }
                ClipboardPaste::Image(_) => {}
            }
        }
    }

    /// Permission is checked before extracting any selected glyphs or starting a worker.
    pub(crate) fn copy_selected_text(&mut self, i: usize, ctx: &egui::Context) -> bool {
        self.copy_selected_text_slot(crate::canvas::ViewSlot::Tab(i), ctx)
    }

    pub(crate) fn copy_selected_text_slot(&mut self, slot: crate::canvas::ViewSlot, ctx: &egui::Context) -> bool {
        self.document_copy = None;
        let Some(view) = self.view(slot).filter(|view| view.has_text_selection()) else { return false };
        let (id, document_scope) = (view.id, view.all_text || view.document_selection.is_some());
        if view.selection_is_loading() {
            self.notify_tr("Text is still loading; copy again when it is ready");
            return false;
        }
        if !self.may_copy(id) {
            return false;
        }
        if document_scope {
            let Some(doc) = self.session.get(id) else { return false };
            let view = match slot {
                crate::canvas::ViewSlot::Tab(i) => match self.views.get_mut(i) {
                    Some(v) => v,
                    None => return false,
                },
                crate::canvas::ViewSlot::CompareCompanion(comp_id) => {
                    match self.compare_sessions.iter_mut().filter_map(|s| s.companion.as_mut()).find(|c| c.doc_id == comp_id) {
                        Some(c) => &mut c.view,
                        None => return false,
                    }
                }
            };
            view.refresh_running_selection(&doc.info);
            let job = DocumentCopyJob::of(view, doc);
            if job.needs_reading() {
                match DocumentCopy::start(id, job, ctx) {
                    Ok(copy) => self.document_copy = Some(copy),
                    Err(error) => self.notify_error(error),
                }
                return true;
            }
            return job.clipboard(&std::sync::atomic::AtomicBool::new(false)).is_some_and(|result| self.publish_copy_result(result, ctx));
        }
        let fragments = match self.selected_clipboard_fragments_slot(slot) {
            Ok(Some(fragments)) => fragments,
            Ok(None) => return false,
            Err(error) => return self.publish_copy_result(Err(error), ctx),
        };
        self.publish_copy_result(nanopdf_engine::clipboard::build(&fragments).map_err(|error| error.to_string()), ctx)
    }

    /// Called only after the copy gate. The selected glyphs, not a whole table's stored
    /// payload, supply every representation of a partial or mixed selection.
    fn selected_clipboard_fragments_slot(
        &self,
        slot: crate::canvas::ViewSlot,
    ) -> Result<Option<Vec<nanopdf_engine::clipboard::ClipboardFragment>>, String> {
        let Some(view) = self.view(slot) else { return Ok(None) };
        Ok(view.selected_text().map(|text| vec![nanopdf_engine::clipboard::ClipboardFragment::Text(text)]))
    }

    pub(crate) fn publish_copy_result(&mut self, result: Result<nanopdf_engine::clipboard::ClipboardBuild, String>, ctx: &egui::Context) -> bool {
        let built = match result {
            Ok(built) => built,
            Err(error) => {
                self.notify_fmt("Could not copy: {reason}", &[("reason", &error)]);
                return false;
            }
        };
        self.document_copy = None;
        // This newer copy wins over earlier egui copies queued in the same frame. Do not
        // queue a second plain-text write after a successful native multi-format write.
        ctx.output_mut(|output| {
            output.commands.retain(|command| !matches!(command, egui::OutputCommand::CopyText(_) | egui::OutputCommand::CopyImage(_)))
        });
        let failures: Vec<_> = built.diagnostics.iter().map(|diagnostic| format!("{}: {}", diagnostic.format.name(), diagnostic.error)).collect();
        #[cfg(not(target_arch = "wasm32"))]
        let mut failures = failures;
        #[cfg(not(target_arch = "wasm32"))]
        if self.system_clipboard {
            match crate::os_clipboard::set_payload(&mut self.rich_clipboard, &built.payload) {
                Ok(report) => failures.extend(report.failures.into_iter().map(|(format, error)| format!("{format}: {error}"))),
                Err(error) => {
                    self.notify_fmt("Could not copy: {reason}", &[("reason", &error.to_string())]);
                    return false;
                }
            }
        } else {
            ctx.copy_text(built.payload.plain_text);
        }
        #[cfg(target_arch = "wasm32")]
        ctx.copy_text(built.payload.plain_text);
        self.last_copied_image = None;
        self.last_copied_file = None;
        if !failures.is_empty() {
            let reason = failures.join("; ");
            log::warn!("clipboard formats omitted: {reason}");
            self.notify_fmt("Copied with reduced formatting: {reason}", &[("reason", &reason)]);
        }
        true
    }

    /// A job owns its receiver and immutable PDF snapshot. New copies drop the receiver;
    /// edits, closure and later egui copies invalidate it before a result can be published.
    pub(crate) fn finish_document_copy(&mut self, ctx: &egui::Context) {
        self.cancel_document_selection_for_tool();
        let Some(copy) = &self.document_copy else { return };
        let copied = ctx.output(|output| {
            output.commands.iter().any(|command| matches!(command, egui::OutputCommand::CopyText(_) | egui::OutputCommand::CopyImage(_)))
        });
        let current = self.session.get(copy.doc).is_some_and(|doc| std::sync::Arc::ptr_eq(&doc.bytes, &copy.bytes) && doc.allows_copying());
        let selection_current =
            self.views.iter().chain(self.compare_sessions.iter().filter_map(|s| s.companion.as_ref()).map(|c| &c.view)).any(|view| {
                view.id == copy.doc
                    && !view.selection_is_loading()
                    && view.selection_identity() == copy.selection
                    && (view.document_selection.is_none() || self.quick_tool == QuickTool::Select)
            });
        if copied || !current || !selection_current {
            self.document_copy = None;
            return;
        }
        match copy.rx.try_recv() {
            Ok(result) => {
                self.document_copy = None;
                self.publish_copy_result(result, ctx);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.document_copy = None;
                self.notify_tr("Copy interrupted; copy again");
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod review_tests {
    use super::*;
    fn delivered() -> egui::Event {
        egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::GREEN)))
    }

    fn key(pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers }
    }

    fn image_app() -> NanoPdfApp {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.create_blank();
        app.clipboard_override = Some(crate::create_ui::Clip::Image { width: 1, height: 1, rgba: vec![255, 0, 0, 255] });
        app
    }

    fn frame(app: &mut NanoPdfApp, ctx: &egui::Context, time: f64, events: Vec<egui::Event>) -> usize {
        ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| app.clipboard_keys(0, ui.ctx()))
            .drop_without_applying_deltas();
        app.session.get(app.views[0].id).unwrap().page_images(0).len()
    }

    #[test]
    fn delivered_image_pastes_for_either_modifier_release_order() {
        for command_first in [true, false] {
            let mut app = image_app();
            let ctx = egui::Context::default();
            frame(&mut app, &ctx, 1.0, vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND)]);
            let releases = if command_first {
                vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), key(false, egui::Modifiers::NONE)]
            } else {
                vec![key(false, egui::Modifiers::COMMAND), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]
            };
            assert_eq!(frame(&mut app, &ctx, 1.1, releases), 0, "key release is not a delivered paste");
            assert_eq!(frame(&mut app, &ctx, 1.2, vec![delivered()]), 1, "asynchronous pixels identify the actual paste");
            assert_eq!(frame(&mut app, &ctx, 1.25, vec![key(false, egui::Modifiers::NONE)]), 1);
        }
    }

    #[test]
    fn clipboard_history_after_a_completed_paste_does_not_paste_on_open() {
        for explicit_press in [false, true] {
            let mut app = image_app();
            let ctx = egui::Context::default();
            let mut first = vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND), delivered()];
            if explicit_press {
                first.push(key(true, egui::Modifiers::COMMAND));
            }
            first.push(key(false, egui::Modifiers::COMMAND));
            assert_eq!(frame(&mut app, &ctx, 1.0, first), 1);
            // The integration drops Windows-key identity; Win+V can leave only this release.
            assert_eq!(
                frame(&mut app, &ctx, 1.1, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), key(false, egui::Modifiers::NONE)]),
                1,
                "opening history must not paste"
            );
            assert_eq!(
                frame(&mut app, &ctx, 1.2, vec![delivered(), key(true, egui::Modifiers::COMMAND), key(false, egui::Modifiers::COMMAND)]),
                2,
                "choosing an item produces exactly one intentional paste"
            );
        }
    }

    #[test]
    fn clipboard_history_and_plain_v_after_an_unrelated_shortcut_do_nothing() {
        let mut app = image_app();
        let ctx = egui::Context::default();
        let copy = egui::Event::Key { key: egui::Key::C, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        frame(&mut app, &ctx, 1.0, vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND), copy]);
        assert_eq!(frame(&mut app, &ctx, 1.1, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), key(false, egui::Modifiers::NONE)]), 0);
        assert_eq!(frame(&mut app, &ctx, 1.2, vec![key(true, egui::Modifiers::NONE), key(false, egui::Modifiers::NONE)]), 0);
        assert_eq!(frame(&mut app, &ctx, 10.0, vec![key(false, egui::Modifiers::NONE)]), 0);
    }

    #[test]
    fn delivered_image_is_authoritative_and_not_duplicated_by_keys() {
        let mut app = image_app();
        app.system_clipboard = true;
        app.clipboard_override = Some(crate::create_ui::Clip::Text("newer OS contents".into()));
        let ctx = egui::Context::default();
        assert_eq!(frame(&mut app, &ctx, 1.0, vec![delivered(), key(true, egui::Modifiers::COMMAND), key(false, egui::Modifiers::COMMAND)]), 1);
        assert_eq!(app.last_copied_image.as_ref().unwrap().2, vec![0, 255, 0, 255]);
    }

    #[test]
    fn text_then_image_batch_pastes_image_and_keeps_its_cache() {
        let mut app = image_app();
        let ctx = egui::Context::default();
        assert_eq!(frame(&mut app, &ctx, 1.0, vec![egui::Event::Paste("text".into()), delivered()]), 1);
        assert_eq!(app.last_copied_image.unwrap().2, vec![0, 255, 0, 255]);
    }

    #[test]
    fn image_then_text_batch_pastes_image_and_leaves_text_authoritative() {
        let mut app = image_app();
        let ctx = egui::Context::default();
        assert_eq!(frame(&mut app, &ctx, 1.0, vec![delivered(), egui::Event::Paste("text".into())]), 1);
        assert!(app.last_copied_image.is_none());
        assert!(app.last_copied_file.is_none());
    }

    #[test]
    fn separate_delivered_images_in_one_batch_each_paste_once() {
        let mut app = image_app();
        let ctx = egui::Context::default();
        assert_eq!(
            frame(&mut app, &ctx, 1.0, vec![delivered(), delivered(), key(true, egui::Modifiers::COMMAND), key(false, egui::Modifiers::COMMAND)]),
            2
        );
    }

    #[test]
    fn explicit_control_shortcut_still_pastes_once_without_an_image_event() {
        let mut app = image_app();
        let ctx = egui::Context::default();
        assert_eq!(frame(&mut app, &ctx, 1.0, vec![key(true, egui::Modifiers::COMMAND)]), 1);
        assert_eq!(frame(&mut app, &ctx, 1.1, vec![key(false, egui::Modifiers::COMMAND)]), 1);
    }

    #[test]
    fn delivered_image_obeys_focus_modal_and_permission_guards() {
        let ctx = egui::Context::default();
        let mut app = image_app();
        app.palette_open = true;
        assert_eq!(frame(&mut app, &ctx, 1.0, vec![delivered()]), 0);
        app.palette_open = false;
        app.views[0].organize = true;
        assert_eq!(frame(&mut app, &ctx, 2.0, vec![delivered()]), 0);
        app.views[0].organize = false;
        app.apply_edit(nanopdf_engine::Edit::Protect(nanopdf_engine::Protection {
            permissions_password: Some("owner".into()),
            ..Default::default()
        }));
        let bytes = app.session.save_bytes(app.views[0].id).unwrap();
        let mut restricted = NanoPdfApp::new();
        restricted.open_bytes("restricted.pdf", None, bytes.as_ref().clone()).unwrap();
        assert!(!restricted.session.get(restricted.views[0].id).unwrap().allows_modification());
        assert_eq!(frame(&mut restricted, &ctx, 3.0, vec![delivered()]), 0);
    }

    #[test]
    fn review_an_image_less_release_is_silent_but_explicit_paste_explains() {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.create_blank();
        app.toast = None;
        let ctx = egui::Context::default();
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::V,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| app.clipboard_keys(0, ui.ctx()),
        )
        .drop_without_applying_deltas();
        assert!(app.toast.is_none());
        assert!(!app.paste_image(0, None));
        assert!(app.toast.is_some(), "an explicit menu action still explains why there is no image");
    }

    #[test]
    fn review_text_paste_release_is_silent_and_later_image_paste_still_works() {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.create_blank();
        app.last_copied_image = Some((1, 1, vec![255, 0, 0, 255]));
        app.palette_open = true; // A text field owns the first event.
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput { events: vec![egui::Event::Paste("text".into())], ..Default::default() }, |ui| app.clipboard_keys(0, ui.ctx()))
            .drop_without_applying_deltas();
        assert!(app.last_copied_image.is_none());
        app.palette_open = false;
        app.toast = None;
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::V,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| app.clipboard_keys(0, ui.ctx()),
        )
        .drop_without_applying_deltas();
        assert!(app.toast.is_none(), "the text gesture's key release must be silent");
        app.clipboard_override = None;
        let delivered = egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::GREEN)));
        ctx.run_ui(egui::RawInput { events: vec![delivered], ..Default::default() }, |ui| app.clipboard_keys(0, ui.ctx()))
            .drop_without_applying_deltas();
        let id = app.active_ids().unwrap().1;
        assert_eq!(app.session.get(id).unwrap().page_images(0).len(), 1, "a later real image shortcut still works");
    }

    #[test]
    fn review_failed_keyboard_cut_keeps_the_image_selection() {
        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.create_blank();
        app.views[0].image_selection = Some(crate::edit_text_ui::ImageSelection::at(0, 0));
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput { events: vec![egui::Event::Cut], ..Default::default() }, |ui| app.clipboard_keys(0, ui.ctx()))
            .drop_without_applying_deltas();
        assert!(app.views[0].image_selection.is_some());
    }
}
