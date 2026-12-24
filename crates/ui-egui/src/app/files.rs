use super::*;

/// Whether `a` and `b` name the same file: equal, or equal once made absolute against the
/// current directory (links are not resolved, as in `last_session`).
pub(crate) fn same_file(a: &str, b: &str) -> bool {
    a == b || matches!((std::path::absolute(a), std::path::absolute(b)), (Ok(x), Ok(y)) if x == y)
}

impl NanoPdfApp {
    /// Open a document the way it asks to be opened: navigation panel, layout, magnification,
    /// page and the place on it (Document Properties ▸ Initial View, `/OpenAction`). With Always
    /// use my default zoom and page layout on, the layout and magnification stay at the defaults
    /// the view opened with, and the view goes to the opening page's top.
    fn apply_initial_view(&mut self, index: usize, v: &nanopdf_engine::InitialView) {
        use nanopdf_engine::{InitialLayout as L, Magnification as M, Navigation as N};
        let pages = self.session.get(self.views[index].id).map_or(0, |d| d.info.pages.len());
        // A right panel the user closed stays closed, whatever the document asks for (#2884).
        // A document that asks for full screen gets the panel it names for outside it
        // (`/NonFullScreenPageMode`, Table 147), there when the prompt is declined or full
        // screen is left.
        let navigation = if v.full_screen { v.non_full_screen } else { v.navigation };
        if self.active == Some(index) && !self.right_panel_closed {
            match navigation {
                N::PageOnly => {}
                N::Bookmarks => self.right = Some(RightPanel::Bookmarks),
                N::Pages => self.right = Some(RightPanel::Pages),
                N::Attachments => self.right = Some(RightPanel::Attachments),
                N::Layers => self.right = Some(RightPanel::Layers),
            }
        }
        let view = &mut self.views[index];
        if !self.always_default_view {
            match v.layout {
                // The view opened in Default page display already.
                L::Default => {}
                L::SinglePage => (view.layout, view.continuous) = (canvas::PageLayout::Single, false),
                L::SinglePageContinuous => (view.layout, view.continuous) = (canvas::PageLayout::Single, true),
                L::TwoUp => (view.layout, view.continuous) = (canvas::PageLayout::TwoUp, false),
                L::TwoUpContinuous => (view.layout, view.continuous) = (canvas::PageLayout::TwoUp, true),
                L::TwoUpCoverPage => {
                    (view.layout, view.continuous, view.cover) = (canvas::PageLayout::TwoUp, false, true);
                }
                L::TwoUpContinuousCoverPage => {
                    (view.layout, view.continuous, view.cover) = (canvas::PageLayout::TwoUp, true, true);
                }
            }
            match v.magnification {
                // The view opened at the default zoom already.
                M::Default => {}
                M::ActualSize => view.set_zoom(1.0),
                M::Percent(p) => view.set_zoom((p / 100.0) as f32),
                M::FitPage | M::FitVisible => view.fit = canvas::Fit::Page,
                M::FitWidth => view.fit = canvas::Fit::Width,
                M::FitHeight => view.fit = canvas::Fit::Height,
            }
        }
        // The opening destination (`/OpenAction`, named destinations resolved): its page, and
        // where on it and how large, as a bookmark or link to it would (ISO 32000-2 Table 149).
        // With the default view kept, only the page.
        let info = self.session.get(view.id).map(|d| &d.info);
        match info.and_then(|i| i.open_dest.filter(|(page, _)| *page < pages).map(|d| (i, d))) {
            Some((info, (page, dest))) if !self.always_default_view => view.go_to_dest(page, dest, info),
            Some((_, (page, _))) if page > 0 => view.go_to_page(page),
            None if v.page > 0 && v.page < pages => view.go_to_page(v.page),
            _ => {}
        }
    }

    /// Open a document and make it the active tab. Encrypted files raise the password prompt.
    pub fn open_bytes(&mut self, name: &str, path: Option<String>, bytes: Vec<u8>) -> Result<(), String> {
        self.startup_superseded = true;
        self.open_bytes_with_focus(name, path, bytes, true)
    }

    pub(crate) fn open_bytes_with_focus(&mut self, name: &str, path: Option<String>, bytes: Vec<u8>, activate: bool) -> Result<(), String> {
        let prompt_login = self.ctx.is_some() && activate && path.is_some();
        self.open_bytes_inner(name, path, bytes, activate, prompt_login)
    }

    fn open_bytes_inner(&mut self, name: &str, path: Option<String>, bytes: Vec<u8>, activate: bool, prompt_login: bool) -> Result<(), String> {
        // Images and text files become new, unsaved PDFs (Create a PDF).
        let active = self.active;
        if let Some(r) = self.open_converted(name, &bytes) {
            if !activate {
                self.active = active;
            }
            return r;
        }
        let opened = self.try_open(name, path, std::sync::Arc::new(bytes), None, activate)?;
        #[cfg(not(target_arch = "wasm32"))]
        if prompt_login && let Some(id) = opened {
            self.maybe_prompt_nanodoc_login_on_open(id);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (prompt_login, opened);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn schedule_open(&mut self, request: OpenRequest) -> Result<u64, String> {
        if self.open_worker.is_none() {
            self.open_worker = Some(
                open_worker::OpenWorker::new(
                    #[cfg(test)]
                    self.open_prepare_gate.clone(),
                )
                .map_err(|e| format!("couldn't start the document-open worker: {e}"))?,
            );
        }
        let token = self.next_open_token.wrapping_add(1);
        let worker = self.open_worker.as_ref().ok_or("the document-open worker is unavailable")?;
        if let Some(ctx) = &self.ctx {
            worker.set_context(ctx);
        }
        let receiver =
            worker.submit(token, self.session.open_context(), request.name.clone(), request.path.clone(), request.password, request.input)?;
        self.next_open_token = token;
        self.pending_opens.push(PendingOpen {
            token,
            receiver,
            name: request.name,
            path: request.path,
            stamp: request.stamp,
            activate: request.activate,
            after_open: request.after_open,
            recovered: request.recovered,
            then: request.then,
            display_override: None,
        });
        Ok(token)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_pending_opens(&mut self) {
        let pending_opens = std::mem::take(&mut self.pending_opens);
        let mut remaining = pending_opens.into_iter();
        let mut waiting = Vec::new();
        let mut auto_login_doc = None;
        while let Some(pending) = remaining.next() {
            // A tool, password prompt or file picker belongs to the document just admitted.
            // Keep later replies queued so another open cannot change its recipient.
            if self.modal_open() || self.pickers.pending() {
                waiting.push(pending);
                waiting.extend(remaining);
                break;
            }
            match pending.receiver.try_recv() {
                Ok(result) if result.token == pending.token => {
                    if let Some(id) = self.finish_pending_open(pending, result.kind) {
                        auto_login_doc = Some(id);
                    }
                }
                Ok(_) => waiting.push(pending),
                Err(std::sync::mpsc::TryRecvError::Empty) => waiting.push(pending),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.notify_fmt("Couldn't open {name}: the background worker stopped", &[("name", &pending.name)]);
                }
            }
        }
        // A completion may schedule another open; preserve those requests as well as the
        // earlier waiting replies, without consuming a blocked receiver's result.
        waiting.append(&mut self.pending_opens);
        self.pending_opens = waiting;
        self.settle_launch_layout();
        if self.pending_opens.is_empty()
            && let Some(id) = auto_login_doc
        {
            self.maybe_prompt_nanodoc_login_on_open(id);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish_pending_open(&mut self, pending: PendingOpen, kind: open_worker::ResultKind) -> Option<DocId> {
        match kind {
            open_worker::ResultKind::ReadFailed(reason) => {
                self.notify_fmt("Couldn't read {name}: {e}", &[("name", &pending.name), ("e", &reason)]);
                None
            }
            open_worker::ResultKind::RemoteFailed(reason) => {
                self.notify_fmt("Couldn't follow linked PDF: {reason}", &[("reason", &reason)]);
                None
            }
            open_worker::ResultKind::RecoveryFailed(reason) => {
                self.notify_fmt("Couldn't recover {name}: {e}", &[("name", &pending.name), ("e", &reason)]);
                None
            }
            open_worker::ResultKind::Failed(reason) => {
                self.notify_fmt("Couldn't open {name}: {reason}", &[("name", &pending.name), ("reason", &reason)]);
                None
            }
            open_worker::ResultKind::Conversion(bytes) => {
                match self.open_converted(&pending.name, &bytes) {
                    Some(Ok(())) => {
                        if let Some(command) = pending.then {
                            self.execute(command);
                        }
                    }
                    Some(Err(error)) => self.notify_fmt("Couldn't open {name}: {e}", &[("name", &pending.name), ("e", &error)]),
                    None => {}
                }
                None
            }
            open_worker::ResultKind::Prepared { bytes, result } => match *result {
                Ok(prepared) => match self.finish_open(&pending.name, pending.path.clone(), bytes.len(), prepared, pending.activate) {
                    Ok(id) => {
                        if pending.path.is_some() {
                            self.watch.known_as(id, pending.stamp);
                        }
                        let has_after_open = pending.after_open.is_some();
                        if let Some(destination) = pending.after_open {
                            self.apply_remote_destination(destination);
                        }
                        if let Some((layout, continuous)) = pending.display_override
                            && let Some(view) = self.views.iter_mut().find(|view| view.id == id)
                        {
                            view.set_display(layout, continuous);
                            self.launch_display_target = Some(id);
                        }
                        if let Some(meta) = &pending.recovered {
                            self.finish_recovery(meta);
                        }
                        if let Some(command) = pending.then {
                            self.execute(command);
                        }
                        (pending.activate && pending.path.is_some() && pending.then.is_none() && !has_after_open).then_some(id)
                    }
                    Err(error) => {
                        self.notify_fmt("Couldn't open {name}: {e}", &[("name", &pending.name), ("e", &error)]);
                        None
                    }
                },
                Err(error @ (nanopdf_render::OpenError::NeedsPassword | nanopdf_render::OpenError::WrongPassword)) => {
                    let password_error =
                        matches!(error, nanopdf_render::OpenError::WrongPassword).then(|| "Incorrect password. Try again.".to_string());
                    self.password_prompt = Some(PasswordPrompt {
                        name: pending.name,
                        path: pending.path,
                        bytes,
                        stamp: pending.stamp,
                        input: String::new(),
                        error: password_error,
                        activate: pending.activate,
                        recovered: pending.recovered,
                        then: pending.then,
                        after_open: pending.after_open,
                        display_override: pending.display_override,
                    });
                    None
                }
                Err(error) => {
                    self.notify_fmt("Couldn't open {name}: {e}", &[("name", &pending.name), ("e", &error.to_string())]);
                    None
                }
            },
        }
    }

    fn try_open(
        &mut self,
        name: &str,
        path: Option<String>,
        bytes: std::sync::Arc<Vec<u8>>,
        password: Option<&str>,
        activate: bool,
    ) -> Result<Option<DocId>, String> {
        use nanopdf_render::OpenError;
        let prepared = match self.session.prepare_open(name, path.clone(), bytes.clone(), password) {
            Ok(prepared) => prepared,
            Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword)) => {
                let error = matches!(e, OpenError::WrongPassword).then(|| "Incorrect password. Try again.".to_string());
                #[cfg(not(target_arch = "wasm32"))]
                let stamp = path.as_deref().and_then(file_watch::Stamp::at);
                self.password_prompt = Some(PasswordPrompt {
                    name: name.to_string(),
                    path,
                    bytes,
                    #[cfg(not(target_arch = "wasm32"))]
                    stamp,
                    input: String::new(),
                    error,
                    activate,
                    recovered: None,
                    then: None,
                    after_open: None,
                    display_override: None,
                });
                return Ok(None);
            }
            Err(e) => return Err(e.to_string()),
        };
        self.finish_open(name, path, bytes.len(), prepared, activate).map(Some)
    }

    pub(crate) fn next_recent_timestamp(&mut self) -> i64 {
        let now = chrono::Utc::now().timestamp_millis();
        let next = now.max(self.recent_clock.saturating_add(1)).max(1);
        self.recent_clock = next;
        next
    }

    /// Open a document tab specifically to host a comparison workspace, without polluting
    /// the standalone `recent` files list or triggering a standalone NanoDoc OCR parse upload.
    pub(crate) fn open_compare_host_bytes(&mut self, name: &str, path: Option<String>, bytes: Vec<u8>) -> Result<DocId, String> {
        let prepared = self.session.prepare_open(name, path.clone(), std::sync::Arc::new(bytes), None).map_err(|e| e.to_string())?;
        self.commit_compare_host_prepared(path, prepared)
    }

    pub(crate) fn commit_compare_host_prepared(&mut self, path: Option<String>, prepared: nanopdf_engine::PreparedDocument) -> Result<DocId, String> {
        let id = self.session.commit_open(prepared);
        self.password_prompt = None;
        self.session.set_reading_colors(id, self.reading_colors);
        let doc = self.session.get(id).ok_or("the document could not be opened")?;
        let view = DocView::new(id, &doc.info, self.view_defaults);
        self.views.push(view);
        self.active = Some(self.views.len() - 1);
        self.sync_compare_right_panel();
        self.all_tools_full = false;
        self.apply_open_mode(true);
        if let Some(p) = &path {
            self.recent_check.opened(p);
        }
        self.clear_stale_doc_toast();
        let out = self.session.take_js_output(id);
        self.handle_js(id, out);
        Ok(id)
    }

    fn apply_open_mode(&mut self, activate: bool) {
        if activate && let Some(mode) = self.mode_override {
            // Explicit mode options do not reset independent --tool / --left choices.
            self.mode = mode;
        } else if activate && self.mode != self.default_mode {
            // Switch workspace like the mode bar, but a left panel the user (or `--left closed`)
            // closed stays closed, and an unchanged mode keeps the tool panel the user chose.
            let left_open = self.left_open;
            self.select_mode(self.default_mode);
            self.left_open = left_open;
        }
    }

    fn finish_open(
        &mut self,
        name: &str,
        path: Option<String>,
        size: usize,
        prepared: nanopdf_engine::PreparedDocument,
        activate: bool,
    ) -> Result<DocId, String> {
        let id = self.session.commit_open(prepared);
        self.password_prompt = None;
        // The reading-colours preference is app-wide: a newly opened document starts with it.
        // Idempotent: the engine returns `false` when the document has the setting already.
        self.session.set_reading_colors(id, self.reading_colors);
        let doc = self.session.get(id).ok_or("the document could not be opened")?;
        let pages = doc.info.pages.len();
        let opening_mode = self.mode_override.unwrap_or(self.default_mode);
        let mut view = DocView::new(id, &doc.info, self.view_defaults);
        view.nanodoc_enabled = self.nanodoc_auto_enable && self.nanodoc_settings.is_enabled();
        self.views.push(view);
        if activate {
            self.active = Some(self.views.len() - 1);
            self.sync_compare_right_panel();
        }
        let Some(doc) = self.session.get(id) else { return Err("the document could not be opened".into()) };
        let initial = doc.initial_view();
        if activate && self.right.is_none() && !self.right_panel_closed && opening_mode != Mode::Read {
            self.right = if !doc.info.annotations.is_empty() {
                Some(RightPanel::Comments)
            // A full-screen document names its panel for outside full screen, and with
            // `/NonFullScreenPageMode /UseNone` (the default) no outline is visible (Table 147).
            } else if !doc.info.outline.is_empty() && !initial.full_screen {
                Some(RightPanel::Bookmarks)
            } else {
                None
            };
        }
        self.apply_initial_view(self.views.len() - 1, &initial);
        // Where the reader left off wins over the file's own initial view (#1767).
        self.apply_last_view(self.views.len() - 1);
        // After both, so full screen shows one fitted page and leaving it comes back to them.
        if self.full_screen
            && let Some(view) = self.views.last_mut()
        {
            view.enter_presentation();
        }
        // Full screen is asked for, never taken: a document can't put the app in full screen on
        // its own (the prompt is `dialogs::full_screen_prompt`).
        if activate && initial.full_screen {
            self.pending_full_screen = Some(id);
        }
        if activate
            && self.left_open
            && self.left == LeftPanel::Tool("organize")
            && let Some(view) = self.views.last_mut()
        {
            view.open_organize();
        }
        // The document shows, not the expanded All tools view over it (whichever workspace opens).
        if activate {
            self.all_tools_full = false;
        }
        self.apply_open_mode(activate);
        if let Some(p) = path {
            #[cfg(target_os = "macos")]
            macos_association::repair(std::path::Path::new(&p));
            self.recent.retain(|r| r.path != p);
            self.recent_check.opened(&p);
            self.recent.insert(0, RecentFile { name: name.to_string(), path: p.clone(), pages, size });
            self.recent.truncate(self.recent_limit);
            let ts = self.next_recent_timestamp();
            self.recent_timestamps.insert(p.clone(), ts);
            #[cfg(not(target_arch = "wasm32"))]
            self.start_nanodoc_parse(id, &p);
        }
        // What the form's scripts said while it opened (messages, errors) shows now, not with
        // the next edit.
        // Background documents keep their script output until their tab is selected: a print
        // or save request must never act on the current document instead.
        if activate {
            self.clear_stale_doc_toast();
            let out = self.session.take_js_output(id);
            self.handle_js(id, out);
        }
        Ok(id)
    }

    /// Start NanoDoc's optional OCR/reading-order pass without blocking document opening.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn start_nanodoc_parse(&mut self, id: DocId, _path: &str) {
        self.start_nanodoc_parse_cached(id, false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn start_nanodoc_parse_cached(&mut self, id: DocId, force: bool) {
        self.start_nanodoc_parse_attempt(id, force, false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_nanodoc_parse_attempt(&mut self, id: DocId, force: bool, retrying: bool) {
        if !self.nanodoc_enabled_for(id) {
            return;
        }
        let settings = self.nanodoc_settings.clone();
        let Some(source) = self.session.get(id) else { return };
        // Upload only a saved snapshot. The path is a filename hint, never reopened:
        // a changed/deleted file must not produce boxes for another revision.
        if source.dirty {
            return;
        }
        if source.security_summary().is_some() || source.xfa.is_some() {
            self.pending_nanodoc.retain(|job| job.id != id);
            self.nanodoc_reparse_needed.remove(&id);
            let kind = super::nanodoc::NanoDocFailureKind::UnsupportedDocument;
            self.notify_for_doc(id, kind.toast_text(false));
            self.mark_nanodoc_failed(id, kind);
            return;
        }
        if source.bytes.is_empty() || source.bytes.len() > nanodoc_client::MAX_UPLOAD_BYTES {
            self.pending_nanodoc.retain(|job| job.id != id);
            self.nanodoc_reparse_needed.remove(&id);
            let kind = super::nanodoc::NanoDocFailureKind::FileTooLarge;
            self.notify_for_doc(id, kind.toast_text(false));
            self.mark_nanodoc_failed(id, kind);
            return;
        }
        let bytes = source.bytes.clone();
        self.nanodoc_failures.remove(&id);
        self.nanodoc_reparse_needed.remove(&id);
        let job = match self.session.nanodoc_job(id, settings) {
            Ok(job) => {
                let scope = self
                    .nanodoc_account_ui
                    .account
                    .as_ref()
                    .filter(|account| account.signed_in())
                    .map(|account| account.cache_scope().to_owned())
                    .unwrap_or_else(|| nanodoc_client::NanoDocCache::credential_scope(&self.nanodoc_settings.access_token));
                job.with_auth(self.nanodoc_account_ui.account.as_ref().and_then(nanopdf_engine::nanodoc::NanoDocAccountSession::auth)).with_cache(
                    self.nanodoc_cache.clone(),
                    scope,
                    force,
                )
            }
            Err(_) => {
                let kind = super::nanodoc::NanoDocFailureKind::Stage(super::nanodoc::NanoDocFailureStage::Preparing);
                self.notify_for_doc(id, kind.toast_text(false));
                self.mark_nanodoc_failed(id, kind);
                return;
            }
        };
        self.pending_nanodoc.retain(|job| job.id != id);
        let (sender, receiver) = std::sync::mpsc::channel();
        let progress = nanodoc_client::ParseProgress::default();
        let worker_progress = progress.clone();
        let spawned = std::thread::Builder::new().name("nanodoc-parse".to_owned()).spawn(move || {
            let _ = sender.send(job.run_cached_detailed_with_progress(worker_progress));
        });
        if spawned.is_err() {
            let kind = super::nanodoc::NanoDocFailureKind::Stopped;
            self.notify_for_doc(id, kind.toast_text(false));
            self.mark_nanodoc_failed(id, kind);
            return;
        }
        self.pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress, retrying });
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_pending_nanodoc(&mut self, ctx: &egui::Context) {
        if let Some(action) = &self.nanodoc_cache_action {
            match action.receiver.try_recv() {
                Ok(result) => {
                    let target = action.target;
                    self.nanodoc_cache_action = None;
                    match result {
                        Ok(0) => match target {
                            super::nanodoc::ClearCacheTarget::Document(id) => {
                                self.nanodoc_cache_sources.remove(&id);
                                self.notify_tr("Cleared NanoDoc cache for this document. Reopening or reparsing will upload again.");
                            }
                            super::nanodoc::ClearCacheTarget::Compare { host_id } => {
                                if let Some(cmp) = self.compare_for_mut(host_id) {
                                    cmp.is_nanodoc_cache = false;
                                }
                                self.notify_tr("Cleared NanoDoc cache for this comparison. Reopening or recomparing will upload again.");
                            }
                            super::nanodoc::ClearCacheTarget::All => {
                                self.nanodoc_cache_sources.clear();
                                for sess in &mut self.compare_sessions {
                                    if let Some(cmp) = &mut sess.state {
                                        cmp.is_nanodoc_cache = false;
                                    }
                                }
                                self.notify_tr("NanoDoc cached results and task receipts cleared");
                            }
                        },
                        Ok(_) => self.notify_tr("NanoDoc cached results and task receipts cleared; busy tasks retained"),
                        Err(error) => self.notify(error),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.nanodoc_cache_action = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
        let pending = std::mem::take(&mut self.pending_nanodoc);
        let mut waiting = Vec::with_capacity(pending.len());
        for job in pending {
            if !self.nanodoc_enabled_for(job.id) || !self.session.get(job.id).is_some_and(|source| std::sync::Arc::ptr_eq(&source.bytes, &job.bytes))
            {
                continue;
            }
            match job.receiver.try_recv() {
                Ok(Ok(result)) => {
                    self.nanodoc_cache_sources.insert(job.id, result.source);
                    if let Err(selection_failure) = self.apply_nanodoc_result_detailed(job.id, &result.result) {
                        let session_limit =
                            matches!(selection_failure, Some(nanopdf_engine::nanodoc::SelectionFailure::MemoryLimit("64 MiB per session")));
                        let retry = result.source != "uploaded" && !job.retrying && !session_limit;
                        if retry && self.toast_doc == Some(job.id) {
                            // The processing stage describes recovery; do not leave the
                            // rejected cache's selection error visible after it succeeds.
                            self.toast = None;
                            self.toast_doc = None;
                        }
                        if !session_limit && let Err(error) = result.reject() {
                            self.notify_for_doc(job.id, error);
                        }
                        if retry {
                            // Reject first, then share a replacement produced by another
                            // tab or submit once. Fresh failures never retry in a loop.
                            self.start_nanodoc_parse_attempt(job.id, false, true);
                            continue;
                        }
                        let kind = selection_failure
                            .map(super::nanodoc::NanoDocFailureKind::from_selection_failure)
                            .unwrap_or(super::nanodoc::NanoDocFailureKind::UnusableResult(None));
                        self.mark_nanodoc_failed(job.id, kind);
                    }
                    if let Some(warning) = result.warning {
                        self.notify_for_doc(job.id, warning);
                    }
                }
                Ok(Err(error)) => {
                    let has_previous = self.nanodoc_document(job.id).is_some();
                    let kind = super::nanodoc::NanoDocFailureKind::from_parse_error(&error);
                    self.notify_for_doc(job.id, kind.toast_text(has_previous));
                    self.mark_nanodoc_failed(job.id, kind);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => waiting.push(job),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let has_previous = self.nanodoc_document(job.id).is_some();
                    let kind = super::nanodoc::NanoDocFailureKind::Stopped;
                    self.notify_for_doc(job.id, kind.toast_text(has_previous));
                    self.mark_nanodoc_failed(job.id, kind);
                }
            }
        }
        self.pending_nanodoc.extend(waiting);
        if !self.pending_nanodoc.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Edit ▸ Attach a file…: choose a file, then attach it to the active document and show
    /// the Attachments panel with it.
    pub fn attach_file_dialog(&mut self) {
        if self.active_ids().is_none() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dialog = rfd::AsyncFileDialog::new().set_title(tl!("Attach a file").to_string());
            let target = self.active_ids().map(|(_, id)| id);
            self.ask_one_or_focus(pickers::Ask::File(dialog), target, |app, path| app.attach_file(&path));
        }
        #[cfg(target_arch = "wasm32")]
        self.notify_tr("Attaching files is not available on the web yet");
    }

    /// Attach the file at `path` to the active document (document level: the Attachments
    /// panel, not a paper-clip comment on a page).
    pub fn attach_file(&mut self, path: &std::path::Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                self.notify_fmt("Couldn't read {name}: {e}", &[("name", &name), ("e", &e.to_string())]);
                return;
            }
        };
        let mime = nanopdf_engine::mime_for_name(&name).map(str::to_string);
        if self.apply_edit(nanopdf_engine::Edit::AddAttachment { name, bytes, description: None, mime }) {
            self.choose_right_panel(Some(RightPanel::Attachments));
        }
    }

    /// Save an attachment to disk, or open a PDF attachment in a new tab.
    pub fn attachment_action(&mut self, doc: DocId, index: usize, open: bool) {
        let Some(d) = self.session.get(doc) else { return };
        let Some(att) = d.info.attachments.get(index).cloned() else { return };
        let data = nanopdf_render::attachment_data(&d.bytes, d.password.as_deref(), &att);
        match (data, open) {
            (Err(e), _) => self.notify_fmt("Couldn't read {name}: {e}", &[("name", &att.name), ("e", &e.to_string())]),
            (Ok(bytes), true) => {
                // The tab name later names files written from the tab (Split, Extract pages).
                if let Err(e) = self.open_bytes(&crate::files::attachment_file_name(&att.name), None, bytes) {
                    self.notify_fmt("Couldn't open {name}: {e}", &[("name", &att.name), ("e", &e.to_string())]);
                }
            }
            (Ok(bytes), false) => {
                #[cfg(not(target_arch = "wasm32"))]
                self.ask_one_or_focus(
                    pickers::Ask::Save(rfd::AsyncFileDialog::new().set_file_name(crate::files::attachment_file_name(&att.name))),
                    None,
                    move |app, path| match crate::editing::write_atomically(&path.to_string_lossy(), &bytes) {
                        Ok(()) => app.notify_fmt("Saved {name}", &[("name", &path.display().to_string())]),
                        Err(e) => app.notify_fmt("Couldn't save: {e}", &[("e", &e.to_string())]),
                    },
                );
                #[cfg(target_arch = "wasm32")]
                self.notify_fmt("Downloading attachments on the web arrives with M3.10 ({n} bytes ready)", &[("n", &bytes.len().to_string())]);
            }
        }
    }

    /// [`Self::attachment_action`] for the file of the attachment comment at (page, index).
    pub fn comment_attachment_action(&mut self, doc: DocId, page: usize, index: usize, open: bool) {
        let source = nanopdf_render::AttachmentSource::Annotation { page, index };
        // The menus offer the items only for a listed file, so a miss is a comment gone since.
        if let Some(i) = self.session.get(doc).and_then(|d| d.info.attachments.iter().position(|a| a.source == source)) {
            self.attachment_action(doc, i, open);
        }
    }

    /// Answer the password prompt (`None` cancels).
    pub fn submit_password(&mut self, password: Option<String>) {
        let Some(p) = self.password_prompt.take() else { return };
        let Some(pw) = password else {
            // A cancelled recovery goes back on offer; its snapshot stays in the store and must
            // not attach itself to whatever document is unlocked next (#813).
            if let Some(meta) = p.recovered {
                self.recoverable.push(meta);
            }
            #[cfg(not(target_arch = "wasm32"))]
            self.settle_launch_layout();
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if self.ctx.is_some() && !self.run_inline {
            let result = self.schedule_open(OpenRequest {
                name: p.name.clone(),
                path: p.path.clone(),
                stamp: p.stamp,
                input: open_worker::Input::Bytes(p.bytes.clone()),
                password: Some(pw),
                activate: p.activate,
                after_open: p.after_open.clone(),
                recovered: p.recovered.clone(),
                then: p.then,
            });
            if let Ok(token) = &result
                && let Some(pending) = self.pending_opens.iter_mut().find(|pending| pending.token == *token)
            {
                pending.display_override = p.display_override;
            }
            if let Err(error) = result {
                let mut prompt = p;
                prompt.error = Some(error);
                self.password_prompt = Some(prompt);
            }
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let (path_for_watch, stamp_for_watch) = (p.path.clone(), p.stamp);
        let after_open = p.after_open.clone();
        match self.try_open(&p.name, p.path, p.bytes, Some(&pw), p.activate) {
            Err(e) => self.notify_fmt("Couldn't open {name}: {e}", &[("name", &p.name), ("e", &e.to_string())]),
            // A recovered encrypted document is open once its prompt is gone.
            Ok(_) if self.password_prompt.is_none() => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = path_for_watch.as_deref()
                    && let Some(id) = self
                        .views
                        .iter()
                        .rev()
                        .find_map(|view| self.session.get(view.id).and_then(|doc| (doc.path.as_deref() == Some(path)).then_some(view.id)))
                {
                    self.watch.known_as(id, stamp_for_watch);
                }
                if let Some(destination) = after_open {
                    self.apply_remote_destination(destination);
                }
                if let Some((layout, continuous)) = p.display_override
                    && let Some(view) = self.views.last_mut()
                {
                    view.set_display(layout, continuous);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        self.launch_display_target = Some(view.id);
                    }
                }
                if let Some(meta) = &p.recovered {
                    self.finish_recovery(meta);
                }
                if let Some(command) = p.then {
                    self.execute(command);
                }
            }
            // Wrong password: the new prompt is for the same bytes, so it keeps the snapshot
            // and the tool waiting for it.
            Ok(_) => {
                if let Some(prompt) = self.password_prompt.as_mut() {
                    prompt.recovered = p.recovered;
                    prompt.then = p.then;
                    prompt.after_open = after_open;
                    prompt.display_override = p.display_override;
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.settle_launch_layout();
    }

    /// Ask for the active document's permissions password, then run `then` (if any).
    pub(crate) fn request_unlock(&mut self, then: Option<&'static str>) {
        let Some(doc) = self.active_ids().and_then(|(_, id)| self.session.get(id)) else { return };
        self.unlock_prompt = Some(UnlockPrompt::new(doc, then));
    }

    /// Answer the permissions password prompt (`None` cancels).
    pub fn submit_unlock(&mut self, password: Option<String>) {
        let Some(mut p) = self.unlock_prompt.take() else { return };
        let Some(pw) = password else { return };
        match self.session.unlock(p.doc, &pw) {
            // Carry on with what asked for the password, if its document is still the one shown.
            Ok(()) => match p.then {
                Some(command) if self.active_ids().is_some_and(|(_, id)| id == p.doc) => {
                    self.execute(command);
                }
                _ => self.notify_tr("Restrictions lifted"),
            },
            Err(nanopdf_engine::EditError::WrongPassword) => {
                p.input.clear();
                p.error = Some("Incorrect password. Try again.".to_string());
                self.unlock_prompt = Some(p);
            }
            Err(e) => self.notify_fmt("Couldn't unlock {name}: {e}", &[("name", &p.name), ("e", &e.to_string())]),
        }
    }

    /// The tab already showing the file at `path` (the same path, or one that names the same
    /// file once made absolute).
    pub(crate) fn tab_showing(&self, path: &str) -> Option<usize> {
        self.views.iter().position(|v| self.session.get(v.id).and_then(|d| d.path.as_deref()).is_some_and(|p| same_file(p, path)))
    }

    /// Open a file from a recent list: focus the tab already showing it, else open it (File ▸
    /// Open Recent and the Home view's list share this).
    pub fn open_recent(&mut self, path: &str) {
        if let Some(i) = self.tab_showing(path) {
            self.active = Some(i);
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            self.open_path(path);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = path;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path(&mut self, path: &str) -> OpenOutcome {
        self.open_path_then(path, None)
    }

    /// Keep a chosen tool with its file until preparation and any password entry finish. The
    /// return value is the programmatic open contract (#1620): callers that must know whether
    /// the file opened, focused its tab, was handed to the background worker, or failed.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_path_then(&mut self, path: &str, then: Option<&'static str>) -> OpenOutcome {
        self.open_path_request(path, then, None)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_path_request(&mut self, path: &str, then: Option<&'static str>, display_override: Option<(canvas::PageLayout, bool)>) -> OpenOutcome {
        // One file, one tab (#2166): a file that is open already comes to the front instead,
        // and the tool it was opened for runs on it. One still being opened is left to that.
        if let Some(i) = self.tab_showing(path) {
            self.startup_superseded = true;
            self.active = Some(i);
            if let Some((layout, continuous)) = display_override
                && let Some(view) = self.views.get_mut(i)
            {
                view.set_display(layout, continuous);
                self.launch_display_target = Some(view.id);
            }
            if let Some(command) = then {
                self.execute(command);
            }
            return OpenOutcome::Focused;
        }
        if let Some(pending) = self.pending_opens.iter_mut().find(|p| p.path.as_deref().is_some_and(|p| same_file(p, path))) {
            if display_override.is_some() {
                pending.display_override = display_override;
            }
            return OpenOutcome::Pending;
        }
        if display_override.is_some()
            && let Some(prompt) = self.password_prompt.as_mut().filter(|p| p.path.as_deref().is_some_and(|p| same_file(p, path)))
        {
            prompt.display_override = display_override;
            return OpenOutcome::Pending;
        }
        let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
        // Taken before reading: a build that rewrites the file meanwhile still counts as a change.
        let stamp = file_watch::Stamp::at(path);
        // Before the first frame there is no interaction to keep responsive; this also preserves
        // deterministic inline startup and test flows. Once live, reading and preparation use
        // the bounded worker and commit on the UI thread.
        // Keep flagged launch files behind an existing password prompt or picker.
        if (self.ctx.is_none() || self.run_inline) && !(display_override.is_some() && (self.modal_open() || self.pickers.pending())) {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let before = self.views.len();
                    let previous_prompt = self.password_prompt.as_ref().map(|p| p.bytes.clone());
                    if let Err(error) = self.open_bytes_inner(&name, Some(path.to_string()), bytes, true, false) {
                        self.notify_fmt("Couldn't open {name}: {e}", &[("name", &name), ("e", &error)]);
                        return OpenOutcome::Failed;
                    }
                    if let Some(prompt) = self.password_prompt.as_mut().filter(|p| {
                        p.path.as_deref() == Some(path) && previous_prompt.as_ref().is_none_or(|bytes| !std::sync::Arc::ptr_eq(bytes, &p.bytes))
                    }) {
                        // Encrypted: the tool runs once the password is in.
                        prompt.then = then;
                        prompt.display_override = display_override;
                    } else if self.views.len() > before {
                        if let Some((layout, continuous)) = display_override
                            && let Some(view) = self.views.last_mut()
                        {
                            view.set_display(layout, continuous);
                            self.launch_display_target = Some(view.id);
                        }
                        if let Some(doc) = self.views.last().map(|view| view.id) {
                            self.watch.known_as(doc, stamp);
                        }
                        if let Some(command) = then {
                            self.execute(command);
                        }
                        if self.ctx.is_some()
                            && then.is_none()
                            && let Some(doc) = self.views.last().map(|view| view.id)
                        {
                            self.maybe_prompt_nanodoc_login_on_open(doc);
                        }
                    } else {
                        // Open reported success but added no tab and raised no prompt; the
                        // control channel answers this as a failure to open.
                        return OpenOutcome::Failed;
                    }
                    OpenOutcome::Opened
                }
                Err(error) => {
                    self.notify_fmt("Couldn't read {name}: {e}", &[("name", &name), ("e", &error.to_string())]);
                    OpenOutcome::Failed
                }
            }
        } else {
            self.startup_superseded = true;
            match self.schedule_open(OpenRequest {
                name: name.clone(),
                path: Some(path.to_string()),
                stamp,
                input: open_worker::Input::Path(std::path::PathBuf::from(path)),
                password: None,
                activate: true,
                after_open: None,
                recovered: None,
                then,
            }) {
                Ok(token) => {
                    if let Some(pending) = self.pending_opens.iter_mut().find(|pending| pending.token == token) {
                        pending.display_override = display_override;
                    }
                    OpenOutcome::Pending
                }
                Err(error) => {
                    self.notify_fmt("Couldn't open {name}: {e}", &[("name", &name), ("e", &error)]);
                    OpenOutcome::Failed
                }
            }
        }
    }

    /// Apply an explicit launch layout after the command-line display overrides settle.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_launch_layout(&mut self, value: &str) -> Result<(), String> {
        let (layout, continuous) = canvas::parse_display_token(value).ok_or("layout must be single, continuous, two-up or two-page")?;
        self.launch_layout = Some((layout, continuous));
        self.settle_launch_layout();
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn settle_launch_layout(&mut self) {
        if self.pending_opens.iter().any(|open| open.display_override.is_some())
            || self.password_prompt.as_ref().is_some_and(|prompt| prompt.display_override.is_some())
        {
            return;
        }
        // Follow the existing completion/activation order, not a guessed tab index or path.
        // Failed or cancelled opens cannot cause the layout to land on a restored document.
        if let Some((layout, continuous)) = self.launch_layout.take()
            && let Some(id) = self.launch_display_target
            && let Some(view) = self.views.iter_mut().find(|view| view.id == id)
        {
            view.set_display(layout, continuous);
        }
    }

    /// Open one native file with a transient display override, including after a password prompt.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path_with_display(&mut self, path: &str, layout: canvas::PageLayout, continuous: bool) {
        self.open_path_request(path, None, Some((layout, continuous)));
    }

    /// The File ▸ Open picker: PDFs, and images and text that become PDFs.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn open_picker() -> rfd::AsyncFileDialog {
        rfd::AsyncFileDialog::new().add_filter("PDF", &["pdf"]).add_filter(tl!("Images and text (converted to PDF)"), &create_ui::CONVERTIBLE)
    }

    pub fn open_dialog(&mut self) {
        self.startup_superseded = true;
        #[cfg(not(target_arch = "wasm32"))]
        self.pick(
            pickers::PickFor::Open,
            rfd::AsyncFileDialog::new().add_filter("PDF", &["pdf"]).add_filter(tl!("Images and text (converted to PDF)"), &create_ui::CONVERTIBLE),
            true,
        );
        // Browsers pick files asynchronously; the bytes arrive through `inbox`.
        #[cfg(target_arch = "wasm32")]
        {
            let inbox = self.inbox.clone();
            let ctx = self.ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Some(h) = rfd::AsyncFileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .add_filter(tl!("Images and text"), &create_ui::CONVERTIBLE)
                    .pick_file()
                    .await
                {
                    let bytes = h.read().await;
                    if let Ok(mut q) = inbox.lock() {
                        q.push((h.file_name(), bytes));
                    }
                    // The read may finish while the app is idle: wake it to open the file.
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                }
            });
        }
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.views.len() {
            return;
        }
        self.remember_view(index);
        let id = self.views[index].id;
        let affected_hosts: Vec<DocId> = self.compare_sessions.iter().filter(|s| s.involves(id)).map(|s| s.host_id).collect();
        for host_id in affected_hosts {
            self.clear_compare_session(host_id);
        }
        if self.compare_old == Some(id) {
            self.compare_old = None;
        }
        self.views.remove(index);
        self.nanodoc_layers.remove(&id);
        self.nanodoc_failures.remove(&id);
        #[cfg(not(target_arch = "wasm32"))]
        self.nanodoc_reparse_needed.remove(&id);
        #[cfg(not(target_arch = "wasm32"))]
        self.pending_nanodoc.retain(|job| job.id != id);
        #[cfg(not(target_arch = "wasm32"))]
        self.nanodoc_cache_sources.remove(&id);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self.session.get(id).and_then(|d| d.path.clone()) {
            if self.closed_tabs.len() == 10 {
                self.closed_tabs.remove(0);
            }
            self.closed_tabs.push(path);
        }
        self.forget_recovery(id);
        self.session.close(id);
        self.active = match self.active {
            _ if self.views.is_empty() => None,
            Some(a) if a > index => Some(a - 1),
            Some(a) if a >= self.views.len() => Some(self.views.len() - 1),
            other => other,
        };
        self.sync_compare_right_panel();
        self.clear_stale_doc_toast();
    }

    /// Moves the tab at `from` so it sits at `to` (#1537). The same document stays active
    /// wherever it lands; an index out of range changes nothing.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.views.len() || to >= self.views.len() || from == to {
            return;
        }
        let active = self.active_ids().map(|(_, id)| id);
        let view = self.views.remove(from);
        self.views.insert(to, view);
        if let Some(id) = active {
            self.active = self.views.iter().position(|v| v.id == id);
        }
    }
}
