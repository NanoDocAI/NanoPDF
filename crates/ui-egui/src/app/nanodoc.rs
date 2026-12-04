use super::{DocId, NanoPdfApp};

impl NanoPdfApp {
    pub(crate) fn nanodoc_parse_failed(&self, id: DocId) -> bool {
        self.nanodoc_settings.is_enabled()
            && self
                .nanodoc_failures
                .get(&id)
                .and_then(std::sync::Weak::upgrade)
                .is_some_and(|bytes| self.session.get(id).is_some_and(|source| std::sync::Arc::ptr_eq(&source.bytes, &bytes)))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark_nanodoc_parse_failed(&mut self, id: DocId) {
        if let Some(source) = self.session.get(id) {
            self.nanodoc_failures.insert(id, std::sync::Arc::downgrade(&source.bytes));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn reparse_nanodoc_current_file(&mut self) -> Result<(), String> {
        if !self.nanodoc_settings.is_enabled() {
            return Err("Enable NanoDoc enhancement before reparsing".into());
        }
        let (_, id) = self.active_ids().ok_or("Open a PDF before reparsing")?;
        let source = self.session.get(id).ok_or("The current PDF is unavailable")?;
        if source.dirty {
            return Err(tl!("Save the current file before reparsing with NanoDoc.").to_owned());
        }
        self.start_nanodoc_parse_cached(id, true);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_nanodoc_cache_directory(&mut self, directory: std::path::PathBuf) {
        self.nanodoc_cache = nanodoc_client::NanoDocCache::persistent(directory);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn clear_nanodoc_cache(&mut self) {
        if self.nanodoc_cache_action.is_some() {
            return;
        }
        let cache = self.nanodoc_cache.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        match std::thread::Builder::new().name("nanodoc-cache-clear".into()).spawn(move || {
            let _ = sender.send(cache.clear());
        }) {
            Ok(_) => self.nanodoc_cache_action = Some(receiver),
            Err(_) => self.notify_tr("NanoDoc cache cleanup could not start"),
        }
    }
    pub(crate) fn nanodoc_login_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.nanodoc_account_ui.open
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    pub fn nanodoc_enhancement_mode(&self) -> nanodoc_client::EnhancementMode {
        self.nanodoc_settings.enhancement_mode()
    }

    /// Credentials enter this in-memory setting from the account gate or a headless host. The
    /// desktop remembers the account only in its local account file, never in app preferences.
    /// Clearing credentials hides blocks and ignores late results; native selection stays active.
    pub fn set_nanodoc_settings(&mut self, mut settings: nanodoc_client::NanoDocSettings) {
        settings.access_token = settings.access_token.trim().to_owned();
        if settings == self.nanodoc_settings {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.nanodoc_account_ui.cancel_login();
        self.nanodoc_settings = settings;
        self.nanodoc_overlay = false;
        self.nanodoc_layers.clear();
        self.nanodoc_failures.clear();
        self.document_copy = None;
        for view in &mut self.views {
            view.clear_nanodoc_view();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.pending_nanodoc.clear();
            self.nanodoc_cache_sources.clear();
            if self.nanodoc_settings.is_enabled() {
                let files: Vec<_> = self.views.iter().filter_map(|view| Some((view.id, self.session.get(view.id)?.path.clone()?))).collect();
                for (id, path) in files {
                    self.start_nanodoc_parse(id, &path);
                }
            }
        }
    }

    pub fn clear_nanodoc_layer(&mut self, id: DocId) {
        self.nanodoc_layers.remove(&id);
        self.nanodoc_failures.remove(&id);
        self.document_copy = None;
        if let Some(view) = self.views.iter_mut().find(|view| view.id == id) {
            view.clear_nanodoc_view();
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.pending_nanodoc.retain(|job| job.id != id);
    }

    /// Missing credentials are checked here too: even an injected or late result
    /// must not replace native selection while optimization is disabled.
    pub fn apply_nanodoc_result(&mut self, id: DocId, result: &nanodoc_client::ParseResult) -> bool {
        if !self.nanodoc_settings.is_enabled() {
            return false;
        }
        let Some(source) = self.session.get(id) else { return false };
        let prepared = nanopdf_engine::nanodoc::NanoDocSelection::from_result(source, result);
        self.install_nanodoc_selection(id, prepared)
    }

    fn install_nanodoc_selection(
        &mut self,
        id: DocId,
        prepared: Result<nanopdf_engine::nanodoc::NanoDocSelection, nanopdf_engine::nanodoc::SelectionFailure>,
    ) -> bool {
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.notify_nanodoc_selection_failure(error);
                return false;
            }
        };
        let used = self
            .nanodoc_layers
            .iter()
            .filter(|(other, _)| **other != id)
            .fold(0usize, |bytes, (_, layer)| bytes.saturating_add(layer.retained_bytes()));
        if used.saturating_add(prepared.retained_bytes()) > nanopdf_engine::nanodoc::MAX_SESSION_BYTES {
            self.notify_nanodoc_selection_failure(nanopdf_engine::nanodoc::SelectionFailure::MemoryLimit("64 MiB per session"));
            return false;
        }
        let Some(view) = self.views.iter_mut().find(|view| view.id == id) else { return false };
        view.clear_nanodoc_view();
        view.set_nanodoc_rotations(prepared.view_rotations().clone());
        self.nanodoc_layers.insert(id, std::sync::Arc::new(prepared));
        self.nanodoc_failures.remove(&id);
        true
    }

    fn notify_nanodoc_selection_failure(&mut self, error: nanopdf_engine::nanodoc::SelectionFailure) {
        use nanopdf_engine::nanodoc::SelectionFailure;
        let (template, reason) = match error {
            SelectionFailure::Data(reason) => ("NanoDoc data error: {reason}. Existing reading data is retained.", reason),
            SelectionFailure::StructureLimit(reason) => {
                ("NanoDoc quantity or structure limit exceeded: {reason}. Existing reading data is retained.", reason)
            }
            SelectionFailure::WorkLimit(reason) => ("NanoDoc computation limit exceeded: {reason}. Existing reading data is retained.", reason),
            SelectionFailure::MemoryLimit(reason) => ("NanoDoc memory limit exceeded: {reason}. Existing reading data is retained.", reason),
            SelectionFailure::PageGeometry(reason) => ("PDF page geometry error: {reason}. Existing reading data is retained.", reason),
        };
        self.notify_fmt(template, &[("reason", tl!(reason))]);
    }

    pub(crate) fn nanodoc_document(&self, id: DocId) -> Option<&std::sync::Arc<nanopdf_engine::nanodoc::NanoDocSelection>> {
        if !self.nanodoc_settings.is_enabled() {
            return None;
        }
        let layer = self.nanodoc_layers.get(&id)?;
        let source = self.session.get(id)?;
        layer.is_current(source).then_some(layer)
    }

    pub(crate) fn copy_nanodoc_element(&mut self, view: usize, element: usize, ctx: &egui::Context) -> bool {
        self.document_copy = None;
        let Some(id) = self.views.get(view).map(|view| view.id) else { return false };
        if !self.may_copy(id) {
            return false;
        }
        let Some(layer) = self.nanodoc_document(id) else { return false };
        let result = layer
            .whole_element_fragments(element)
            .and_then(|fragments| nanopdf_engine::clipboard::build(&fragments))
            .map_err(|error| error.to_string());
        let copied = self.publish_copy_result(result, ctx);
        if copied {
            self.notify_tr("Copied");
        }
        copied
    }

    /// Block copying supplements native selection on every page.
    pub(crate) fn nanodoc_selection_bar(&mut self, index: usize, ui: &mut egui::Ui) {
        self.hide_nanodoc_layout_while_editing();
        if self.full_screen {
            return;
        }
        let Some(view) = self.views.get(index) else { return };
        let (id, page) = (view.id, view.current);
        let layer = self.nanodoc_document(id);
        let blocks = layer.map_or(0, |layer| layer.layout_regions(page).len());
        let enhanced = blocks > 0;
        #[cfg(not(target_arch = "wasm32"))]
        let processing = self.pending_nanodoc.iter().find(|job| job.id == id).map(|job| match job.progress.stage() {
            nanodoc_client::ParseStage::Preparing => tl!("NanoDoc: preparing enhancement…"),
            nanodoc_client::ParseStage::Uploading => tl!("NanoDoc: uploading…"),
            nanodoc_client::ParseStage::Parsing => tl!("NanoDoc: parsing…"),
            nanodoc_client::ParseStage::Downloading => tl!("NanoDoc: downloading results…"),
        });
        #[cfg(target_arch = "wasm32")]
        let processing: Option<&str> = None;
        let status = if enhanced {
            #[cfg(not(target_arch = "wasm32"))]
            let cached = self.nanodoc_cache_sources.get(&id) == Some(&"cache");
            #[cfg(target_arch = "wasm32")]
            let cached = false;
            if cached { tl!("NanoDoc: block copying available (cached)") } else { tl!("NanoDoc: block copying available") }
        } else {
            tl!("NanoDoc: native text selection")
        };
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(14, 5)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(status);
                if let Some(processing) = processing {
                    ui.spinner();
                    ui.label(processing);
                }
                if self.nanodoc_settings.is_enabled() {
                    ui.add_enabled(blocks > 0, crate::widgets::checkbox(&mut self.nanodoc_overlay, "Show NanoDoc layout blocks"));
                }
            });
        });
        // A checkbox click cannot restore diagnostics over the active PDF editor.
        self.hide_nanodoc_layout_while_editing();
    }

    /// Keep layout diagnostics out of PDF editing; enhancement and its blocks stay available.
    pub(crate) fn hide_nanodoc_layout_while_editing(&mut self) {
        let editing = self.mode == crate::Mode::Edit
            || self.left_open && self.left == crate::LeftPanel::Tool("edit")
            || matches!(self.quick_tool, crate::QuickTool::EditText | crate::QuickTool::AddText);
        if self.nanodoc_overlay && editing {
            self.nanodoc_overlay = false;
            self.notify_tr("NanoDoc layout blocks were hidden for PDF editing.");
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
