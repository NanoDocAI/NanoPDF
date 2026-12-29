use super::{DocId, NanoPdfApp};

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NanoDocFailureStage {
    Preparing,
    Uploading,
    Parsing,
    Downloading,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClearCacheTarget {
    Document(DocId),
    Compare { host_id: DocId },
    All,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct PendingNanoDocCacheClear {
    pub(crate) target: ClearCacheTarget,
    pub(crate) receiver: std::sync::mpsc::Receiver<Result<usize, String>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl From<nanodoc_client::ParseStage> for NanoDocFailureStage {
    fn from(stage: nanodoc_client::ParseStage) -> Self {
        match stage {
            nanodoc_client::ParseStage::Preparing => Self::Preparing,
            nanodoc_client::ParseStage::Uploading => Self::Uploading,
            nanodoc_client::ParseStage::Parsing => Self::Parsing,
            nanodoc_client::ParseStage::Downloading => Self::Downloading,
        }
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NanoDocFailureKind {
    UnsupportedDocument,
    InvalidDocument,
    EncryptedDocument,
    RateLimited,
    FileTooLarge,
    ServerFileTooLarge,
    AccessDenied,
    AuthExpired,
    Network(NanoDocFailureStage),
    Http(NanoDocFailureStage, u16),
    Timeout,
    Stage(NanoDocFailureStage),
    UnusableResult(Option<&'static str>),
    ResultLimitExceeded(&'static str),
    Stopped,
}

pub(crate) struct NanoDocFailure {
    bytes: std::sync::Weak<Vec<u8>>,
    kind: NanoDocFailureKind,
}

impl NanoDocFailureKind {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn from_parse_error(error: &nanodoc_client::ParseError) -> Self {
        use nanodoc_client::ParseErrorKind;
        let stage = NanoDocFailureStage::from(error.stage);
        let remote_stage = match stage {
            NanoDocFailureStage::Preparing => NanoDocFailureStage::Parsing,
            other => other,
        };
        match error.kind {
            ParseErrorKind::UploadSizeLimit => Self::FileTooLarge,
            ParseErrorKind::ResultLimit(reason) => Self::ResultLimitExceeded(reason),
            ParseErrorKind::InvalidDocument => Self::InvalidDocument,
            ParseErrorKind::EncryptedDocument => Self::EncryptedDocument,
            ParseErrorKind::RateLimited | ParseErrorKind::Http(429) => Self::RateLimited,
            ParseErrorKind::Http(413) => Self::ServerFileTooLarge,
            ParseErrorKind::Http(403) => Self::AccessDenied,
            ParseErrorKind::Http(401) | ParseErrorKind::AuthExpired => Self::AuthExpired,
            ParseErrorKind::Http(400) if remote_stage == NanoDocFailureStage::Uploading => Self::InvalidDocument,
            ParseErrorKind::Http(408 | 504) | ParseErrorKind::Timeout => Self::Timeout,
            ParseErrorKind::Http(code) => Self::Http(remote_stage, code),
            ParseErrorKind::Network => Self::Network(remote_stage),
            ParseErrorKind::JobFailed => Self::Stage(NanoDocFailureStage::Parsing),
            ParseErrorKind::InvalidResponse => match stage {
                NanoDocFailureStage::Downloading => Self::UnusableResult(None),
                _ => Self::Stage(remote_stage),
            },
            ParseErrorKind::WorkerPanicked | ParseErrorKind::Cancelled => Self::Stopped,
            ParseErrorKind::Cache | ParseErrorKind::Configuration(_) | ParseErrorKind::Io | ParseErrorKind::Runtime => Self::Stage(stage),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn from_selection_failure(error: nanopdf_engine::nanodoc::SelectionFailure) -> Self {
        use nanopdf_engine::nanodoc::SelectionFailure;
        match error {
            SelectionFailure::Data(reason) | SelectionFailure::PageGeometry(reason) => Self::UnusableResult(Some(reason)),
            SelectionFailure::StructureLimit(reason) | SelectionFailure::WorkLimit(reason) | SelectionFailure::MemoryLimit(reason) => {
                Self::ResultLimitExceeded(reason)
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn can_retry(&self) -> bool {
        !matches!(
            self,
            Self::UnsupportedDocument
                | Self::InvalidDocument
                | Self::EncryptedDocument
                | Self::FileTooLarge
                | Self::ServerFileTooLarge
                | Self::AccessDenied
                | Self::AuthExpired
                | Self::ResultLimitExceeded(_)
        )
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn core_message(&self) -> String {
        let fmt_code = |template: &str, code: u16| crate::i18n::fmt(tl!(template), &[("code", &code.to_string())]);
        let fmt_reason = |template: &str, reason: &str| crate::i18n::fmt(tl!(template), &[("reason", tl!(reason))]);
        match self {
            Self::UnsupportedDocument => tl!("Encrypted or dynamic form PDFs are not supported").to_owned(),
            Self::InvalidDocument => tl!("Sorry, your document format appears to be invalid").to_owned(),
            Self::EncryptedDocument => tl!("Document is encrypted or password-protected").to_owned(),
            Self::RateLimited => tl!("Upload limit reached; try again later").to_owned(),
            Self::FileTooLarge => tl!("File exceeds the 200 MiB limit").to_owned(),
            Self::ServerFileTooLarge => tl!("File exceeds the server's upload limit").to_owned(),
            Self::AccessDenied => tl!("Access denied; check account or quota").to_owned(),
            Self::AuthExpired => tl!("Sign-in expired").to_owned(),
            Self::Network(NanoDocFailureStage::Uploading) => tl!("Upload failed (network error)").to_owned(),
            Self::Network(NanoDocFailureStage::Downloading) => tl!("Download failed (network error)").to_owned(),
            Self::Network(_) => tl!("Parsing failed (network error)").to_owned(),
            Self::Http(NanoDocFailureStage::Uploading, code) => fmt_code("Upload failed (HTTP {code})", *code),
            Self::Http(NanoDocFailureStage::Downloading, code) => fmt_code("Download failed (HTTP {code})", *code),
            Self::Http(_, code) => fmt_code("Parsing failed (HTTP {code})", *code),
            Self::Timeout => tl!("Parsing timed out").to_owned(),
            Self::Stage(NanoDocFailureStage::Preparing) => tl!("Could not prepare task").to_owned(),
            Self::Stage(NanoDocFailureStage::Uploading) => tl!("Upload failed").to_owned(),
            Self::Stage(NanoDocFailureStage::Downloading) => tl!("Download failed").to_owned(),
            Self::Stage(NanoDocFailureStage::Parsing) => tl!("Parsing failed").to_owned(),
            Self::UnusableResult(Some(reason)) => fmt_reason("Results unusable ({reason})", reason),
            Self::UnusableResult(None) => tl!("Empty or invalid results").to_owned(),
            Self::ResultLimitExceeded(reason) => fmt_reason("Results exceed limits ({reason})", reason),
            Self::Stopped => tl!("Processing stopped").to_owned(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn badge(&self, ui: &egui::Ui, enhanced: bool) -> (&'static str, egui::Color32, &'static str) {
        let color = if enhanced { ui.visuals().warn_fg_color } else { ui.visuals().error_fg_color };
        match self {
            Self::UnsupportedDocument => ("circle-help", ui.visuals().warn_fg_color, tl!("NanoDoc: unsupported")),
            Self::InvalidDocument => ("triangle-alert", color, tl!("NanoDoc: invalid document")),
            Self::EncryptedDocument => ("circle-help", ui.visuals().warn_fg_color, tl!("NanoDoc: encrypted document")),
            Self::RateLimited => ("triangle-alert", color, tl!("NanoDoc: upload limit reached")),
            Self::FileTooLarge | Self::ServerFileTooLarge => ("triangle-alert", ui.visuals().warn_fg_color, tl!("NanoDoc: file too large")),
            Self::AccessDenied => ("triangle-alert", color, tl!("NanoDoc: access denied")),
            Self::AuthExpired => ("triangle-alert", color, tl!("NanoDoc: sign-in expired")),
            Self::Network(NanoDocFailureStage::Uploading)
            | Self::Http(NanoDocFailureStage::Uploading, _)
            | Self::Stage(NanoDocFailureStage::Uploading) => ("triangle-alert", color, tl!("NanoDoc: upload failed")),
            Self::Network(NanoDocFailureStage::Downloading)
            | Self::Http(NanoDocFailureStage::Downloading, _)
            | Self::Stage(NanoDocFailureStage::Downloading) => ("triangle-alert", color, tl!("NanoDoc: download failed")),
            Self::Timeout => ("triangle-alert", color, tl!("NanoDoc: timed out")),
            Self::UnusableResult(_) => ("triangle-alert", color, tl!("NanoDoc: invalid results")),
            Self::ResultLimitExceeded(_) => ("triangle-alert", ui.visuals().warn_fg_color, tl!("NanoDoc: size limit exceeded")),
            Self::Stopped => ("triangle-alert", color, tl!("NanoDoc: stopped")),
            Self::Stage(NanoDocFailureStage::Preparing) => ("triangle-alert", color, tl!("NanoDoc: enhancement unavailable")),
            Self::Network(_) | Self::Http(_, _) | Self::Stage(NanoDocFailureStage::Parsing) => {
                ("triangle-alert", color, tl!("NanoDoc: parsing failed"))
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn hover_text(&self, enhanced: bool) -> String {
        let msg = self.core_message();
        let template = if matches!(self, Self::AuthExpired) {
            if enhanced { "{msg}; previous enhancement kept. Sign out and sign in again" } else { "{msg}; right-click to sign out and re-sign in" }
        } else {
            match (enhanced, self.can_retry()) {
                (true, true) => "{msg}; previous enhancement kept, right-click to retry",
                (true, false) => "{msg}; previous enhancement kept",
                (false, true) => "{msg}; right-click to retry",
                (false, false) => return msg,
            }
        };
        crate::i18n::fmt(tl!(template), &[("msg", &msg)])
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn toast_text(&self, has_previous: bool) -> String {
        let msg = self.core_message();
        let template = if matches!(self, Self::AuthExpired) && !has_previous {
            "NanoDoc: {msg}; sign out and sign in again"
        } else if has_previous {
            "NanoDoc: {msg} (previous enhancement kept)"
        } else {
            "NanoDoc: {msg}"
        };
        crate::i18n::fmt(tl!(template), &[("msg", &msg)])
    }
}

impl NanoPdfApp {
    pub(crate) fn nanodoc_enabled_for(&self, id: DocId) -> bool {
        self.nanodoc_settings.is_enabled() && self.views.iter().any(|view| view.id == id && view.nanodoc_enabled)
    }

    pub(crate) fn nanodoc_failure(&self, id: DocId) -> Option<&NanoDocFailureKind> {
        if !self.nanodoc_enabled_for(id) {
            return None;
        }
        let failure = self.nanodoc_failures.get(&id)?;
        let bytes = failure.bytes.upgrade()?;
        let source = self.session.get(id)?;
        std::sync::Arc::ptr_eq(&source.bytes, &bytes).then_some(&failure.kind)
    }

    pub(crate) fn nanodoc_parse_failed(&self, id: DocId) -> bool {
        self.nanodoc_failure(id).is_some()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn nanodoc_reparse_needed(&self, id: DocId) -> bool {
        if !self.nanodoc_enabled_for(id) {
            return false;
        }
        let Some(bytes) = self.nanodoc_reparse_needed.get(&id).and_then(std::sync::Weak::upgrade) else {
            return false;
        };
        let Some(source) = self.session.get(id) else { return false };
        std::sync::Arc::ptr_eq(&source.bytes, &bytes)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark_nanodoc_reparse_needed(&mut self, id: DocId) {
        if let Some(source) = self.session.get(id)
            && source.security_summary().is_none()
            && source.xfa.is_none()
        {
            self.nanodoc_reparse_needed.insert(id, std::sync::Arc::downgrade(&source.bytes));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark_nanodoc_failed(&mut self, id: DocId, kind: NanoDocFailureKind) {
        if let Some(source) = self.session.get(id) {
            self.nanodoc_failures.insert(id, NanoDocFailure { bytes: std::sync::Arc::downgrade(&source.bytes), kind });
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn mark_nanodoc_parse_failed(&mut self, id: DocId) {
        self.mark_nanodoc_failed(id, NanoDocFailureKind::Stage(NanoDocFailureStage::Parsing));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_nanodoc_current_file(&mut self, force: bool) -> Result<(), String> {
        let (index, id) = self.active_ids().ok_or_else(|| tl!("Open a PDF first.").to_owned())?;
        let signed_in = self.nanodoc_account_ui.signed_in();
        if !self.nanodoc_settings.is_enabled() && !signed_in {
            return Err(tl!("Enable NanoDoc enhancement first.").to_owned());
        }
        let source = self.session.get(id).ok_or_else(|| tl!("The current PDF is unavailable.").to_owned())?;
        if source.dirty {
            return Err(tl!("Save the current file before reparsing with NanoDoc.").to_owned());
        }
        if !self.nanodoc_settings.is_enabled() && !self.enable_signed_in_nanodoc_account() {
            return Err(tl!("Enable NanoDoc enhancement first.").to_owned());
        }
        if let Some(view) = self.views.get_mut(index) {
            view.nanodoc_enabled = true;
        }
        self.start_nanodoc_parse_cached(id, force);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn reparse_nanodoc_current_file(&mut self) -> Result<(), String> {
        let id = self.active_ids().map(|(_, id)| id);
        let resume_failed = id.is_some_and(|id| {
            self.nanodoc_failure(id).is_some_and(NanoDocFailureKind::can_retry) && self.session.get(id).is_some_and(|source| !source.dirty)
        });
        self.run_nanodoc_current_file(!resume_failed)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn retry_nanodoc_current_file(&mut self) -> Result<(), String> {
        self.run_nanodoc_current_file(false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_nanodoc_cache_directory(&mut self, directory: std::path::PathBuf) {
        self.nanodoc_diff_cache = nanopdf_engine::nanodoc::DiffCache::persistent(directory.join("diff"));
        self.nanodoc_cache = nanodoc_client::NanoDocCache::persistent(directory);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn clear_nanodoc_cache_for(&mut self, target: ClearCacheTarget) {
        if self.nanodoc_cache_action.is_some() {
            return;
        }
        let (base_url, scope) = self
            .nanodoc_account_ui
            .account
            .as_ref()
            .filter(|account| account.signed_in() && !account.cache_scope().is_empty())
            .map(|account| (account.compare_settings().base_url, account.cache_scope().to_owned()))
            .unwrap_or_else(|| {
                (self.nanodoc_settings.base_url.clone(), nanodoc_client::NanoDocCache::credential_scope(&self.nanodoc_settings.access_token))
            });
        let has_scope = !scope.is_empty();
        let cache = self.nanodoc_cache.clone();
        let diff_cache = self.nanodoc_diff_cache.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let doc_bytes = match target {
            ClearCacheTarget::Document(id) if has_scope => self.session.get(id).map(|doc| doc.bytes.clone()),
            _ => None,
        };
        let compare_bytes = match target {
            ClearCacheTarget::Compare { host_id } if has_scope => self.compare_session_for_host(host_id).and_then(|sess| {
                let (old_id, new_id) = sess.state.as_ref().map_or((sess.old_id, sess.new_id), |c| (c.old, c.new));
                Some((self.session.get(old_id)?.bytes.clone(), self.session.get(new_id)?.bytes.clone()))
            }),
            _ => None,
        };
        let actual_target = match target {
            ClearCacheTarget::Document(_) if doc_bytes.is_some() => target,
            ClearCacheTarget::Compare { .. } if compare_bytes.is_some() => target,
            _ => ClearCacheTarget::All,
        };
        match actual_target {
            ClearCacheTarget::Compare { host_id } => {
                if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                    sess.failed_resumable = None;
                    for pending in sess.detached_pending.drain(..) {
                        pending.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                if let Some((old_bytes, new_bytes)) = &compare_bytes {
                    self.cancel_orphaned_compare_for_bytes(old_bytes, new_bytes);
                }
            }
            ClearCacheTarget::All => {
                for sess in &mut self.compare_sessions {
                    sess.failed_resumable = None;
                    for pending in sess.detached_pending.drain(..) {
                        pending.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                for pending in self.orphaned_compare_jobs.drain(..) {
                    pending.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            ClearCacheTarget::Document(_) => {}
        }
        match std::thread::Builder::new().name("nanodoc-cache-clear".into()).spawn(move || {
            let res = if let Some(bytes) = doc_bytes {
                cache.clear_entry(&base_url, &bytes, &scope)
            } else if let Some((old_bytes, new_bytes)) = compare_bytes {
                diff_cache.clear_entry(&base_url, &old_bytes, &new_bytes, &scope)
            } else {
                cache.clear().and_then(|busy| Ok(busy.saturating_add(diff_cache.clear()?)))
            };
            let _ = sender.send(res);
        }) {
            Ok(_) => self.nanodoc_cache_action = Some(PendingNanoDocCacheClear { target: actual_target, receiver }),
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
        match self.active_ids() {
            Some((_, id)) => {
                if self.nanodoc_enabled_for(id) {
                    nanodoc_client::EnhancementMode::Enabled
                } else {
                    nanodoc_client::EnhancementMode::Disabled
                }
            }
            None => self.nanodoc_settings.enhancement_mode(),
        }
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
        let enabled = settings.is_enabled();
        self.nanodoc_settings = settings;
        self.nanodoc_layers.clear();
        self.nanodoc_failures.clear();
        self.document_copy = None;
        if self.toast_doc.is_some() {
            self.toast = None;
            self.toast_doc = None;
        }
        for view in &mut self.views {
            view.nanodoc_enabled = self.nanodoc_auto_enable && enabled;
            view.nanodoc_overlay = false;
            view.clear_nanodoc_view();
        }
        for session in &mut self.compare_sessions {
            if let Some(companion) = &mut session.companion {
                companion.view.clear_nanodoc_view();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.pending_nanodoc.clear();
            self.nanodoc_cache_sources.clear();
            self.nanodoc_reparse_needed.clear();
            if self.nanodoc_settings.is_enabled() {
                let files: Vec<_> = self.views.iter().filter_map(|view| Some((view.id, self.session.get(view.id)?.path.clone()?))).collect();
                for (id, path) in files {
                    self.start_nanodoc_parse(id, &path);
                }
            }
        }
        if self.nanodoc_signed_in_for_compare() {
            let pairs: Vec<_> = self
                .compare_sessions
                .iter()
                .filter_map(|s| {
                    let c = s.state.as_ref()?;
                    match &c.outcome {
                        nanopdf_engine::compare::CompareOutcome::NanoDoc(nd) => {
                            Some((c.old, c.new, nd.left_view_rotations.clone(), nd.right_view_rotations.clone()))
                        }
                        nanopdf_engine::compare::CompareOutcome::Local { .. } => None,
                    }
                })
                .collect();
            for (old, new, left_rots, right_rots) in pairs {
                for (doc_id, rots) in [(old, left_rots), (new, right_rots)] {
                    if !rots.is_empty()
                        && self.nanodoc_document(doc_id).is_none()
                        && let Some(slot) = self.view_slot_for(doc_id)
                        && let Some(view) = self.view_mut(slot)
                    {
                        view.set_nanodoc_rotations(rots);
                    }
                }
            }
        } else {
            self.fallback_compare_after_nanodoc_sign_out();
        }
    }

    pub fn clear_nanodoc_layer(&mut self, id: DocId) {
        self.nanodoc_layers.remove(&id);
        self.nanodoc_failures.remove(&id);
        #[cfg(not(target_arch = "wasm32"))]
        self.nanodoc_reparse_needed.remove(&id);
        if self.toast_doc == Some(id) {
            self.toast = None;
            self.toast_doc = None;
        }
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
        self.apply_nanodoc_result_detailed(id, result).is_ok()
    }

    pub(crate) fn apply_nanodoc_result_detailed(
        &mut self,
        id: DocId,
        result: &nanodoc_client::ParseResult,
    ) -> Result<(), Option<nanopdf_engine::nanodoc::SelectionFailure>> {
        if !self.nanodoc_enabled_for(id) {
            return Err(None);
        }
        let Some(source) = self.session.get(id) else { return Err(None) };
        let prepared = nanopdf_engine::nanodoc::NanoDocSelection::from_result(source, result);
        self.install_nanodoc_selection(id, prepared)
    }

    fn install_nanodoc_selection(
        &mut self,
        id: DocId,
        prepared: Result<nanopdf_engine::nanodoc::NanoDocSelection, nanopdf_engine::nanodoc::SelectionFailure>,
    ) -> Result<(), Option<nanopdf_engine::nanodoc::SelectionFailure>> {
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                if self.active_ids().is_some_and(|(_, active)| active == id) {
                    self.notify_nanodoc_selection_failure(error.clone());
                    self.toast_doc = Some(id);
                }
                return Err(Some(error));
            }
        };
        let used = self
            .nanodoc_layers
            .iter()
            .filter(|(other, _)| **other != id)
            .fold(0usize, |bytes, (_, layer)| bytes.saturating_add(layer.retained_bytes()));
        if used.saturating_add(prepared.retained_bytes()) > nanopdf_engine::nanodoc::MAX_SESSION_BYTES {
            let error = nanopdf_engine::nanodoc::SelectionFailure::MemoryLimit("64 MiB per session");
            if self.active_ids().is_some_and(|(_, active)| active == id) {
                self.notify_nanodoc_selection_failure(error.clone());
                self.toast_doc = Some(id);
            }
            return Err(Some(error));
        }
        let Some(view) = self.views.iter_mut().find(|view| view.id == id) else { return Err(None) };
        view.clear_nanodoc_view();
        view.set_nanodoc_rotations(prepared.view_rotations().clone());
        self.nanodoc_layers.insert(id, std::sync::Arc::new(prepared));
        self.nanodoc_failures.remove(&id);
        #[cfg(not(target_arch = "wasm32"))]
        self.nanodoc_reparse_needed.remove(&id);
        if self.toast_doc == Some(id) {
            self.toast = None;
            self.toast_doc = None;
        }
        Ok(())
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
        if !self.nanodoc_enabled_for(id) {
            return None;
        }
        let layer = self.nanodoc_layers.get(&id)?;
        let source = self.session.get(id)?;
        layer.is_current(source).then_some(layer)
    }

    #[cfg(test)]
    pub(crate) fn copy_nanodoc_element(&mut self, view: usize, element: usize, ctx: &egui::Context) -> bool {
        self.copy_nanodoc_element_slot(crate::canvas::ViewSlot::Tab(view), element, ctx)
    }

    pub(crate) fn copy_nanodoc_element_slot(&mut self, slot: crate::canvas::ViewSlot, element: usize, ctx: &egui::Context) -> bool {
        self.document_copy = None;
        let Some(id) = self.view(slot).map(|view| view.id) else { return false };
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
    pub(crate) fn nanodoc_selection_bar_slot(&mut self, slot: crate::canvas::ViewSlot, ui: &mut egui::Ui) {
        self.hide_nanodoc_layout_while_editing();
        if self.full_screen
            || crate::compare_ui::is_side_by_side_half_slot(self, slot)
            || matches!(slot, crate::canvas::ViewSlot::CompareCompanion(_))
        {
            return;
        }
        let crate::canvas::ViewSlot::Tab(index) = slot else { return };
        let Some(view) = self.views.get(index) else { return };
        let (id, page, mut overlay) = (view.id, view.current, view.nanodoc_overlay);
        let enabled = self.nanodoc_enabled_for(id);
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
        #[cfg(not(target_arch = "wasm32"))]
        let changed_hint = if !enhanced && processing.is_none() && enabled && self.nanodoc_account_ui.signed_in() {
            if self.has_unsaved_work(index) && self.session.get(id).is_some_and(|doc| doc.security_summary().is_none() && doc.xfa.is_none()) {
                Some(tl!("File content changed; save, then right-click NanoDoc to reparse"))
            } else if self.nanodoc_reparse_needed(id) {
                Some(tl!("File content changed; right-click NanoDoc to reparse"))
            } else {
                None
            }
        } else {
            None
        };
        #[cfg(target_arch = "wasm32")]
        let changed_hint: Option<&str> = None;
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
                } else if let Some(hint) = changed_hint {
                    ui.label(hint);
                }
                if enabled
                    && ui.add_enabled(blocks > 0, crate::widgets::checkbox(&mut overlay, tl!("Show NanoDoc layout blocks"))).changed()
                    && let Some(view) = self.views.get_mut(index)
                {
                    view.nanodoc_overlay = overlay;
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
        if !editing {
            return;
        }
        let Some((index, _)) = self.active_ids() else { return };
        if let Some(view) = self.views.get_mut(index)
            && view.nanodoc_overlay
        {
            view.nanodoc_overlay = false;
            self.notify_tr("NanoDoc layout blocks were hidden for PDF editing.");
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
