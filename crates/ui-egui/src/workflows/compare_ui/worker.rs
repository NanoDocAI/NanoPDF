//! Asynchronous NanoDoc cloud comparison worker and source resolution.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;

use nanopdf_engine::DocId;
use nanopdf_engine::compare::CompareOutcome;

use super::CompareSource;
use crate::{NanoPdfApp, RightPanel};

/// Background NanoDoc cloud diff task in flight.
#[cfg(not(target_arch = "wasm32"))]
pub struct PendingCompare {
    pub old_id: DocId,
    pub new_id: DocId,
    pub old_bytes: Arc<Vec<u8>>,
    pub new_bytes: Arc<Vec<u8>>,
    pub receiver: mpsc::Receiver<Result<nanopdf_engine::nanodoc::CachedDiff, nanopdf_engine::nanodoc::DiffError>>,
    pub progress: nanopdf_engine::nanodoc::DiffProgress,
    pub cancel: Arc<AtomicBool>,
    pub force: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl PendingCompare {
    /// Whether files have finished uploading and entered remote queuing, parsing, diffing, or download.
    pub(crate) fn has_uploaded(&self) -> bool {
        matches!(
            self.progress.stage(),
            nanopdf_engine::nanodoc::DiffStage::Parsing
                | nanopdf_engine::nanodoc::DiffStage::Diffing
                | nanopdf_engine::nanodoc::DiffStage::Downloading
        )
    }
}

/// Background local word + visual comparison task in flight.
#[cfg(not(target_arch = "wasm32"))]
pub struct PendingLocalCompare {
    pub old_id: DocId,
    pub new_id: DocId,
    pub old_bytes: Arc<Vec<u8>>,
    pub new_bytes: Arc<Vec<u8>>,
    pub receiver: mpsc::Receiver<Result<nanopdf_engine::compare::LocalCompareOutput, nanopdf_engine::EditError>>,
    pub done: Arc<AtomicUsize>,
    pub total: usize,
    pub cancel: Arc<AtomicBool>,
}

/// Error from a NanoDoc cloud comparison attempt, retaining the document pair for retry or local fallback.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareError {
    pub old: DocId,
    pub new: DocId,
    pub message: String,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) enum PreparedCompareSide {
    Tab { id: DocId, bytes: Arc<Vec<u8>> },
    Prepared { name: String, path: String, prepared: Box<nanopdf_engine::PreparedDocument>, bytes: Arc<Vec<u8>> },
}

#[cfg(not(target_arch = "wasm32"))]
impl PreparedCompareSide {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Tab { bytes, .. } | Self::Prepared { bytes, .. } => bytes.as_slice(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct PreparedCompareOpen {
    old: PreparedCompareSide,
    new: PreparedCompareSide,
    host_is_old: bool,
    pre_cached: Option<nanopdf_engine::nanodoc::CachedDiff>,
}

/// Background file-reading and PDF-parsing task started when clicking `Compare` with disk PDFs.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct PendingCompareOpen {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) receiver: mpsc::Receiver<Result<PreparedCompareOpen, String>>,
}

#[derive(Clone)]
enum ResolvedCompareTarget {
    Tab(DocId),
    Disk(std::path::PathBuf),
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare_compare_side(
    open_ctx: &nanopdf_engine::OpenContext,
    target: &ResolvedCompareTarget,
    tab_bytes: Option<Arc<Vec<u8>>>,
    cancel: &AtomicBool,
) -> Result<PreparedCompareSide, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(String::new());
    }
    match target {
        ResolvedCompareTarget::Tab(id) => {
            let bytes = tab_bytes.ok_or_else(|| tl!("The selected document tab is no longer open.").to_owned())?;
            Ok(PreparedCompareSide::Tab { id: *id, bytes })
        }
        ResolvedCompareTarget::Disk(path) => {
            let path_str = path.to_string_lossy().into_owned();
            let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            if cancel.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            let bytes = Arc::new(raw);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("document.pdf").to_owned();
            let prepared = open_ctx.prepare_open(&name, Some(path_str.clone()), bytes.clone(), None).map_err(|e| e.to_string())?;
            Ok(PreparedCompareSide::Prepared { name, path: path_str, prepared: Box::new(prepared), bytes })
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare_compare_open(
    open_ctx: &nanopdf_engine::OpenContext,
    old_target: (&ResolvedCompareTarget, Option<Arc<Vec<u8>>>),
    new_target: (&ResolvedCompareTarget, Option<Arc<Vec<u8>>>),
    host_is_old: bool,
    cancel: &AtomicBool,
) -> Result<PreparedCompareOpen, String> {
    let old = prepare_compare_side(open_ctx, old_target.0, old_target.1, cancel)?;
    let new = prepare_compare_side(open_ctx, new_target.0, new_target.1, cancel)?;
    Ok(PreparedCompareOpen { old, new, host_is_old, pre_cached: None })
}

#[cfg(not(target_arch = "wasm32"))]
fn friendly_diff_error(error: &nanopdf_engine::nanodoc::DiffError) -> String {
    use nanodoc_client::ParseErrorKind;
    match error.kind {
        ParseErrorKind::UploadSizeLimit => tl!("File exceeds the 200 MiB upload limit.").to_owned(),
        ParseErrorKind::Http(413) => tl!("File exceeds the server upload limit.").to_owned(),
        ParseErrorKind::EncryptedDocument => tl!("Encrypted or password-protected documents cannot be uploaded to NanoDoc.").to_owned(),
        ParseErrorKind::InvalidDocument => tl!("One of the selected PDFs could not be accepted by NanoDoc.").to_owned(),
        ParseErrorKind::RateLimited | ParseErrorKind::Http(429) => tl!("Upload quota or rate limit reached; try again later.").to_owned(),
        ParseErrorKind::AuthExpired | ParseErrorKind::Http(401) => tl!("NanoDoc sign-in expired; please sign in again.").to_owned(),
        ParseErrorKind::Http(403) => tl!("Access denied; check your NanoDoc account or quota.").to_owned(),
        ParseErrorKind::Timeout | ParseErrorKind::Http(408 | 504) => {
            tl!("Cloud comparison timed out; you can retry or use local fast comparison.").to_owned()
        }
        ParseErrorKind::Network => {
            tl!("Network error while communicating with NanoDoc; check your connection or switch to local comparison.").to_owned()
        }
        ParseErrorKind::Cancelled => tl!("Comparison cancelled.").to_owned(),
        ParseErrorKind::ResultLimit(_) | ParseErrorKind::InvalidResponse => {
            tl!("Could not read the comparison result from NanoDoc; please retry or use local comparison.").to_owned()
        }
        _ => tl!("Cloud comparison failed; please retry or switch to local fast comparison.").to_owned(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_resumable_diff_error(error: &nanopdf_engine::nanodoc::DiffError) -> bool {
    use nanodoc_client::ParseErrorKind;
    !matches!(
        error.kind,
        ParseErrorKind::UploadSizeLimit
            | ParseErrorKind::EncryptedDocument
            | ParseErrorKind::InvalidDocument
            | ParseErrorKind::JobFailed
            | ParseErrorKind::ResultLimit(_)
            | ParseErrorKind::InvalidResponse
            | ParseErrorKind::Cancelled
    )
}

impl NanoPdfApp {
    /// Ensure fresh comparison entry starts `Side by side` at `Fit::Width` regardless of prior
    /// single-document zoom, while preserving pre-compare zooms to restore on `Exit compare`.
    fn install_compare_state_for(&mut self, host_id: DocId, old: DocId, new: DocId, mut state: super::CompareState) {
        let old_slot = self.view_slot_for(old);
        let new_slot = self.view_slot_for(new);
        let new_cur = new_slot.and_then(|ns| self.view(ns)).map(|v| (v.fit, v.zoom));
        let old_cur = old_slot.and_then(|os| self.view(os)).map(|v| (v.fit, v.zoom));
        let existing_prev = self
            .compare_session_for_host(host_id)
            .and_then(|s| s.state.as_ref())
            .filter(|c| c.old == old && c.new == new)
            .map(|prev| (prev.pre_compare_old_zoom, prev.pre_compare_new_zoom))
            .or_else(|| self.compare_session_for_host(host_id).and_then(|s| s.pre_compare_zoom));
        if let Some((pre_old, pre_new)) = existing_prev {
            state.pre_compare_old_zoom = pre_old;
            state.pre_compare_new_zoom = pre_new;
        } else {
            state.pre_compare_old_zoom = old_cur;
            state.pre_compare_new_zoom = new_cur;
            if state.side_by_side {
                if let Some(ns) = new_slot
                    && let Some(nv) = self.view_mut(ns)
                {
                    super::restore_view_zoom(nv, crate::canvas::Fit::Width, 1.0);
                }
                if let Some(os) = old_slot
                    && let Some(ov) = self.view_mut(os)
                {
                    super::restore_view_zoom(ov, crate::canvas::Fit::Width, 1.0);
                }
            }
        }
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.old_id = old;
            sess.new_id = new;
            sess.pre_compare_zoom = None;
            sess.state = Some(state);
        } else {
            let mut sess = super::CompareSession::new(host_id, old, new);
            sess.state = Some(state);
            self.compare_sessions.push(sess);
        }
    }

    pub(crate) fn nanodoc_signed_in_for_compare(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.nanodoc_account_ui.signed_in() || self.nanodoc_settings.is_enabled()
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.nanodoc_settings.is_enabled()
        }
    }

    /// If NanoDoc is not signed in (or requires reauthentication), mark `host_id`'s session and
    /// the dialog draft so sign-in completion automatically triggers NanoDoc cloud comparison, then
    /// open the login dialog. Returns `true` when sign-in is required.
    fn prompt_nanodoc_login_for_compare(&mut self, host_id: Option<DocId>) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let needs_reauth =
            self.nanodoc_account_ui.account.as_ref().is_some_and(nanopdf_engine::nanodoc::NanoDocAccountSession::reauthentication_required);
        #[cfg(target_arch = "wasm32")]
        let needs_reauth = false;

        if !needs_reauth && self.nanodoc_signed_in_for_compare() {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if needs_reauth {
            self.sign_out_nanodoc();
        }
        if let Some(id) = host_id
            && let Some(sess) = self.compare_session_for_host_mut(id)
        {
            sess.pending_login_enable = true;
        }
        self.compare_draft.pending_login_enable = true;
        #[cfg(not(target_arch = "wasm32"))]
        self.start_nanodoc_login();
        true
    }

    pub(crate) fn toggle_compare_nanodoc(&mut self) {
        let host_id = self.active_compare_session().map(|s| s.host_id);
        if self.prompt_nanodoc_login_for_compare(host_id) {
            return;
        }
        let target = self.active_compare_session_mut().and_then(|sess| {
            sess.nanodoc_enabled = !sess.nanodoc_enabled;
            let pair = sess.state.as_ref().map(|c| (c.old, c.new)).or(Some((sess.old_id, sess.new_id)));
            pair.map(|(old, new)| (sess.host_id, old, new))
        });
        if let Some((host, old, new)) = target {
            self.run_compare_pair_for(host, old, new);
        }
    }

    fn resolve_compare_target(&self, source: CompareSource) -> Result<ResolvedCompareTarget, String> {
        match source {
            CompareSource::Tab(id) => {
                if self.session.get(id).is_some() && self.views.iter().any(|v| v.id == id) {
                    Ok(ResolvedCompareTarget::Tab(id))
                } else {
                    Err(tl!("The selected document tab is no longer open.").to_owned())
                }
            }
            CompareSource::Path(path) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let path_str = path.to_string_lossy().into_owned();
                    if let Some(existing_id) = self.views.iter().find_map(|v| {
                        let doc = self.session.get(v.id)?;
                        doc.path.as_deref().filter(|p| crate::same_file(p, &path_str)).map(|_| v.id)
                    }) {
                        return Ok(ResolvedCompareTarget::Tab(existing_id));
                    }
                }
                Ok(ResolvedCompareTarget::Disk(path))
            }
        }
    }

    fn open_compare_companion_path(&mut self, path: &std::path::Path) -> Result<super::CompareCompanion, String> {
        let path_str = path.to_string_lossy().into_owned();
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("document.pdf").to_owned();
        self.open_compare_companion_bytes(&name, Some(path_str), bytes)
    }

    fn open_compare_companion_bytes(&mut self, name: &str, path: Option<String>, bytes: Vec<u8>) -> Result<super::CompareCompanion, String> {
        let prepared = self.session.prepare_open(name, path.clone(), std::sync::Arc::new(bytes), None).map_err(|e| e.to_string())?;
        self.commit_compare_companion_prepared(name, path, prepared)
    }

    fn commit_compare_companion_prepared(
        &mut self,
        name: &str,
        path: Option<String>,
        prepared: nanopdf_engine::PreparedDocument,
    ) -> Result<super::CompareCompanion, String> {
        let doc_id = self.session.commit_open(prepared);
        self.session.set_reading_colors(doc_id, self.reading_colors);
        let doc = self.session.get(doc_id).ok_or_else(|| tl!("Could not open the selected PDF file.").to_owned())?;
        let view = crate::canvas::DocView::new(doc_id, &doc.info, self.view_defaults);
        Ok(super::CompareCompanion { doc_id, view, path, name: name.to_owned() })
    }

    fn record_recent_compare(&mut self, old_id: DocId, new_id: DocId, nanodoc: bool, diff_count: usize) {
        if self.recent_limit == 0 {
            return;
        }
        let (Some(old_doc), Some(new_doc)) = (self.session.get(old_id), self.session.get(new_id)) else {
            return;
        };
        let (Some(old_path), Some(new_path)) = (old_doc.path.clone(), new_doc.path.clone()) else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if crate::same_file(&old_path, &new_path) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if old_path == new_path {
            return;
        }
        let old_name = old_doc.name.clone();
        let new_name = new_doc.name.clone();
        self.recent_compares.retain(|c| !c.matches_pair(&old_path, &new_path));
        self.recent_check.opened(&old_path);
        self.recent_check.opened(&new_path);
        let timestamp_ms = self.next_recent_timestamp();
        self.recent_compares
            .insert(0, crate::RecentCompare { old_name, old_path, new_name, new_path, nanodoc, diff_count: Some(diff_count), timestamp_ms });
        self.recent_compares.truncate(self.recent_limit);
    }

    fn bump_recent_compare(&mut self, old_path: &str, new_path: &str) {
        let Some(pos) = self.recent_compares.iter().position(|c| c.matches_pair(old_path, new_path)) else {
            return;
        };
        let ts = self.next_recent_timestamp();
        let mut entry = self.recent_compares.remove(pos);
        entry.timestamp_ms = ts;
        self.recent_compares.insert(0, entry);
        self.recent_compares.truncate(self.recent_limit);
    }

    /// Re-open a documented comparison record directly into the dual-document comparison view.
    /// Restores cached NanoDoc diff results synchronously without re-uploading files whenever present.
    pub fn open_recent_compare(&mut self, entry: &crate::RecentCompare) {
        // Focus an already-open comparison workspace for the exact pair if still active.
        let active_host = self.compare_sessions.iter().find_map(|sess| {
            let (oid, nid) = sess.state.as_ref().map_or((sess.old_id, sess.new_id), |s| (s.old, s.new));
            let old_path = self.session.get(oid)?.path.as_deref()?;
            let new_path = self.session.get(nid)?.path.as_deref()?;
            entry.matches_pair(old_path, new_path).then_some(sess.host_id)
        });
        if let Some(host_id) = active_host
            && let Some(hi) = self.views.iter().position(|v| v.id == host_id)
        {
            self.active = Some(hi);
            self.all_tools_full = false;
            self.right = Some(RightPanel::Compare);
            self.bump_recent_compare(&entry.old_path, &entry.new_path);
            return;
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            if crate::same_file(&entry.old_path, &entry.new_path) {
                self.notify_tr("Choose two different files to compare.");
                return;
            }
            let find_unbusy_tab = |app: &Self, target: &str, exclude: Option<DocId>| -> Option<DocId> {
                app.views.iter().find_map(|v| {
                    if Some(v.id) == exclude || app.compare_session_for_doc(v.id).is_some() {
                        return None;
                    }
                    let path = app.session.get(v.id)?.path.as_deref()?;
                    crate::same_file(path, target).then_some(v.id)
                })
            };
            let new_tab = find_unbusy_tab(self, &entry.new_path, None);
            let old_tab = find_unbusy_tab(self, &entry.old_path, new_tab);

            let new_bytes = if new_tab.is_none() {
                match std::fs::read(&entry.new_path) {
                    Ok(bytes) => Some(bytes),
                    Err(e) => {
                        self.notify(format!("{}: {e}", entry.new_path));
                        return;
                    }
                }
            } else {
                None
            };
            let old_bytes = if old_tab.is_none() {
                match std::fs::read(&entry.old_path) {
                    Ok(bytes) => Some(bytes),
                    Err(e) => {
                        self.notify(format!("{}: {e}", entry.old_path));
                        return;
                    }
                }
            } else {
                None
            };

            let (host_id, new_id, opened_new_tab) = match new_tab {
                Some(nid) => (nid, nid, false),
                None => {
                    let Some(bytes) = new_bytes else { return };
                    match self.open_compare_host_bytes(&entry.new_name, Some(entry.new_path.clone()), bytes) {
                        Ok(nid) => (nid, nid, true),
                        Err(err) => {
                            self.notify(err);
                            return;
                        }
                    }
                }
            };
            let (old_id, companion) = match old_tab {
                Some(oid) => (oid, None),
                None => {
                    let Some(bytes) = old_bytes else { return };
                    match self.open_compare_companion_bytes(&entry.old_name, Some(entry.old_path.clone()), bytes) {
                        Ok(comp) => (comp.doc_id, Some(comp)),
                        Err(err) => {
                            if opened_new_tab && let Some(hi) = self.views.iter().position(|v| v.id == host_id) {
                                self.close_tab(hi);
                            }
                            self.notify(err);
                            return;
                        }
                    }
                }
            };

            let mut session = super::CompareSession::new(host_id, old_id, new_id);
            session.companion = companion;
            session.nanodoc_enabled = entry.nanodoc;
            self.compare_sessions.push(session);
            if let Some(hi) = self.views.iter().position(|v| v.id == host_id) {
                self.active = Some(hi);
            }
            self.all_tools_full = false;
            self.compare_panel_tab = Some(host_id);
            self.compare_old = Some(old_id);
            self.bump_recent_compare(&entry.old_path, &entry.new_path);

            if entry.nanodoc {
                if !self.try_restore_nanodoc_compare_from_cache(host_id, old_id, new_id) {
                    self.run_compare_pair_for(host_id, old_id, new_id);
                    self.prompt_nanodoc_login_for_compare(Some(host_id));
                }
            } else {
                self.run_local_compare_for(host_id, old_id, new_id);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = entry;
        }
    }

    /// Compare the chosen documents (from `compare_draft` or fallback `compare_old` + active tab).
    pub fn run_compare(&mut self) {
        super::dialog::sync_compare_draft(self);
        let caller_active = self.active_ids().map(|(_, id)| id);
        let (old_id, new_id, host_id, new_companion) = match (self.compare_draft.old.clone(), self.compare_draft.new.clone()) {
            (Some(old_src), Some(new_src)) => {
                let old_res = match self.resolve_compare_target(old_src) {
                    Ok(res) => res,
                    Err(err) => {
                        self.notify(err);
                        return;
                    }
                };
                let new_res = match self.resolve_compare_target(new_src) {
                    Ok(res) => res,
                    Err(err) => {
                        self.notify(err);
                        return;
                    }
                };
                match (old_res, new_res) {
                    (ResolvedCompareTarget::Tab(oid), ResolvedCompareTarget::Tab(nid)) => {
                        if oid == nid {
                            self.notify_tr("Choose two different files to compare.");
                            return;
                        }
                        let host = caller_active.filter(|&id| id == oid || id == nid).unwrap_or(nid);
                        (oid, nid, host, None)
                    }
                    (ResolvedCompareTarget::Disk(old_path), ResolvedCompareTarget::Tab(nid)) => {
                        let comp = match self.open_compare_companion_path(&old_path) {
                            Ok(c) => c,
                            Err(err) => {
                                self.notify(err);
                                return;
                            }
                        };
                        let oid = comp.doc_id;
                        (oid, nid, nid, Some(comp))
                    }
                    (ResolvedCompareTarget::Tab(oid), ResolvedCompareTarget::Disk(new_path)) => {
                        let comp = match self.open_compare_companion_path(&new_path) {
                            Ok(c) => c,
                            Err(err) => {
                                self.notify(err);
                                return;
                            }
                        };
                        let nid = comp.doc_id;
                        (oid, nid, oid, Some(comp))
                    }
                    (ResolvedCompareTarget::Disk(old_path), ResolvedCompareTarget::Disk(new_path)) => {
                        #[cfg(not(target_arch = "wasm32"))]
                        if crate::same_file(&old_path.to_string_lossy(), &new_path.to_string_lossy()) {
                            self.notify_tr("Choose two different files to compare.");
                            return;
                        }
                        let new_path_str = new_path.to_string_lossy().into_owned();
                        let bytes = match std::fs::read(&new_path) {
                            Ok(b) => b,
                            Err(e) => {
                                self.notify(format!("{}: {e}", new_path.display()));
                                return;
                            }
                        };
                        let name = new_path.file_name().and_then(|n| n.to_str()).unwrap_or("document.pdf").to_owned();
                        let nid = match self.open_compare_host_bytes(&name, Some(new_path_str), bytes) {
                            Ok(id) => id,
                            Err(err) => {
                                self.notify(err);
                                return;
                            }
                        };
                        let comp = match self.open_compare_companion_path(&old_path) {
                            Ok(c) => c,
                            Err(err) => {
                                if let Some(hi) = self.views.iter().position(|v| v.id == nid) {
                                    self.close_tab(hi);
                                }
                                self.notify(err);
                                return;
                            }
                        };
                        let oid = comp.doc_id;
                        (oid, nid, nid, Some(comp))
                    }
                }
            }
            _ => {
                let Some((_, new)) = self.active_ids() else { return };
                let Some(old) = self.compare_old else { return };
                if old == new {
                    self.notify_tr("Choose two different files to compare.");
                    return;
                }
                (old, new, new, None)
            }
        };

        // Close only existing comparison sessions that conflict with the newly selected pair/host;
        // unrelated open comparisons remain intact.
        self.launch_compare_session(
            host_id,
            old_id,
            new_id,
            new_companion,
            #[cfg(not(target_arch = "wasm32"))]
            None,
        );
    }

    fn launch_compare_session(
        &mut self,
        host_id: DocId,
        old_id: DocId,
        new_id: DocId,
        new_companion: Option<super::CompareCompanion>,
        #[cfg(not(target_arch = "wasm32"))] pre_cached: Option<nanopdf_engine::nanodoc::CachedDiff>,
    ) {
        let conflicting: Vec<DocId> = self
            .compare_sessions
            .iter()
            .filter(|s| s.host_id == host_id || s.involves(old_id) || s.involves(new_id) || s.involves(host_id))
            .map(|s| s.host_id)
            .collect();
        for ch in conflicting {
            self.clear_compare_session(ch);
        }

        self.compare_draft.nanodoc_enabled = true;
        let mut session = super::CompareSession::new(host_id, old_id, new_id);
        session.companion = new_companion;
        session.nanodoc_enabled = true;
        self.compare_sessions.push(session);
        if let Some(hi) = self.views.iter().position(|v| v.id == host_id) {
            self.active = Some(hi);
        }
        self.compare_panel_tab = self.active_ids().map(|(_, id)| id);
        self.compare_old = Some(old_id);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(cached) = pre_cached
            && self.nanodoc_signed_in_for_compare()
            && self.finish_nanodoc_compare_for(host_id, old_id, new_id, cached).is_ok()
        {
            return;
        }
        self.run_compare_pair_for(host_id, old_id, new_id);
        self.prompt_nanodoc_login_for_compare(Some(host_id));
    }

    /// Whether disk PDFs chosen in the `Compare Files` dialog are currently being read and parsed.
    pub(crate) fn is_preparing_compare(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.pending_compare_open.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Abort any in-flight file preparation started from `Dialog::CompareFiles`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancel_pending_compare_open(&mut self) {
        if let Some(pending) = self.pending_compare_open.take() {
            pending.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Trigger comparison from `Dialog::CompareFiles`, reading and parsing any disk files off the
    /// UI thread so large PDFs show a loading indicator on the `Compare` button instead of freezing.
    pub(crate) fn start_compare_from_dialog(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            self.dialog = None;
            self.run_compare();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.is_preparing_compare() {
                return;
            }
            super::dialog::sync_compare_draft(self);
            let (Some(old_src), Some(new_src)) = (self.compare_draft.old.clone(), self.compare_draft.new.clone()) else {
                self.dialog = None;
                self.run_compare();
                return;
            };
            let old_res = match self.resolve_compare_target(old_src) {
                Ok(res) => res,
                Err(err) => return self.notify(err),
            };
            let new_res = match self.resolve_compare_target(new_src) {
                Ok(res) => res,
                Err(err) => return self.notify(err),
            };
            let has_disk = matches!(old_res, ResolvedCompareTarget::Disk(_)) || matches!(new_res, ResolvedCompareTarget::Disk(_));
            if !has_disk || self.run_inline {
                self.dialog = None;
                self.run_compare();
                return;
            }
            if let (ResolvedCompareTarget::Disk(old_p), ResolvedCompareTarget::Disk(new_p)) = (&old_res, &new_res)
                && crate::same_file(&old_p.to_string_lossy(), &new_p.to_string_lossy())
            {
                self.notify_tr("Choose two different files to compare.");
                return;
            }
            self.spawn_compare_open_worker(old_res, new_res);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn spawn_compare_open_worker(&mut self, old_res: ResolvedCompareTarget, new_res: ResolvedCompareTarget) {
        let open_ctx = self.session.open_context();
        let tab_bytes = |res: &ResolvedCompareTarget| -> Option<Arc<Vec<u8>>> {
            let ResolvedCompareTarget::Tab(id) = res else { return None };
            self.session.get(*id).map(|d| d.bytes.clone())
        };
        let old_tab_bytes = tab_bytes(&old_res);
        let new_tab_bytes = tab_bytes(&new_res);
        let host_is_old = matches!((&old_res, &new_res), (ResolvedCompareTarget::Tab(_), ResolvedCompareTarget::Disk(_)));
        let signed_in = self.nanodoc_signed_in_for_compare();
        let (settings, scope) = self.nanodoc_compare_settings_and_scope();
        let cache = self.nanodoc_diff_cache.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let ctx = self.ctx.clone();
        let (tx, rx) = mpsc::channel();

        let spawned = std::thread::Builder::new().name("compare-open".to_owned()).spawn(move || {
            let res =
                prepare_compare_open(&open_ctx, (&old_res, old_tab_bytes), (&new_res, new_tab_bytes), host_is_old, &worker_cancel).map(|mut out| {
                    if !worker_cancel.load(Ordering::Relaxed)
                        && signed_in
                        && !scope.is_empty()
                        && let Ok(hit) = cache.try_read_cached(&settings.base_url, out.old.bytes(), out.new.bytes(), &scope)
                    {
                        out.pre_cached = hit;
                    }
                    out
                });
            let _ = tx.send(res);
            if let Some(ctx) = &ctx {
                ctx.request_repaint();
            }
        });
        if spawned.is_err() {
            self.dialog = None;
            self.run_compare();
            return;
        }
        self.pending_compare_open = Some(PendingCompareOpen { cancel, receiver: rx });
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn commit_prepared_compare_open(&mut self, prepared: PreparedCompareOpen) {
        let host_is_old = prepared.host_is_old;
        let pre_cached = prepared.pre_cached;
        let (old_id, new_id, host_id, companion) = match (prepared.old, prepared.new) {
            (PreparedCompareSide::Tab { id: oid, .. }, PreparedCompareSide::Prepared { name, path, prepared: p, .. }) => {
                if self.session.get(oid).is_none() || self.view_slot_for(oid).is_none() {
                    self.notify_tr("The selected document tab is no longer open.");
                    return;
                }
                match self.commit_compare_companion_prepared(&name, Some(path), *p) {
                    Ok(c) => {
                        let nid = c.doc_id;
                        (oid, nid, if host_is_old { oid } else { nid }, Some(c))
                    }
                    Err(e) => return self.notify(e),
                }
            }
            (PreparedCompareSide::Prepared { name, path, prepared: p, .. }, PreparedCompareSide::Tab { id: nid, .. }) => {
                if self.session.get(nid).is_none() || self.view_slot_for(nid).is_none() {
                    self.notify_tr("The selected document tab is no longer open.");
                    return;
                }
                match self.commit_compare_companion_prepared(&name, Some(path), *p) {
                    Ok(c) => (c.doc_id, nid, nid, Some(c)),
                    Err(e) => return self.notify(e),
                }
            }
            (
                PreparedCompareSide::Prepared { name: old_name, path: old_path, prepared: old_p, .. },
                PreparedCompareSide::Prepared { path: new_path, prepared: new_p, .. },
            ) => {
                let nid = match self.commit_compare_host_prepared(Some(new_path), *new_p) {
                    Ok(id) => id,
                    Err(e) => return self.notify(e),
                };
                match self.commit_compare_companion_prepared(&old_name, Some(old_path), *old_p) {
                    Ok(c) => (c.doc_id, nid, nid, Some(c)),
                    Err(e) => {
                        if let Some(hi) = self.views.iter().position(|v| v.id == nid) {
                            self.close_tab(hi);
                        }
                        return self.notify(e);
                    }
                }
            }
            (PreparedCompareSide::Tab { id: oid, .. }, PreparedCompareSide::Tab { id: nid, .. }) => (oid, nid, nid, None),
        };
        self.launch_compare_session(host_id, old_id, new_id, companion, pre_cached);
    }

    pub(crate) fn run_compare_pair_for(&mut self, host_id: DocId, old: DocId, new: DocId) {
        self.run_compare_pair_with_force(host_id, old, new, false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn can_resume_failed_compare_for(&self, host_id: DocId, old: DocId, new: DocId) -> bool {
        let Some(sess) = self.compare_session_for_host(host_id) else {
            return false;
        };
        if !sess.error.as_ref().is_some_and(|e| e.old == old && e.new == new) {
            return false;
        }
        let Some(failed) = &sess.failed_resumable else {
            return false;
        };
        if failed.old != old || failed.new != new {
            return false;
        }
        let (Some(old_doc), Some(new_doc)) = (self.session.get(old), self.session.get(new)) else {
            return false;
        };
        if old_doc.dirty || new_doc.dirty {
            return false;
        }
        failed.old_bytes.upgrade().is_some_and(|bytes| Arc::ptr_eq(&old_doc.bytes, &bytes))
            && failed.new_bytes.upgrade().is_some_and(|bytes| Arc::ptr_eq(&new_doc.bytes, &bytes))
    }

    pub(crate) fn recompare_pair_for(&mut self, host_id: DocId, old: DocId, new: DocId) {
        #[cfg(not(target_arch = "wasm32"))]
        let resume_failed = self.can_resume_failed_compare_for(host_id, old, new);
        #[cfg(target_arch = "wasm32")]
        let resume_failed = false;
        self.run_compare_pair_with_force(host_id, old, new, !resume_failed);
    }

    fn run_compare_pair_with_force(&mut self, host_id: DocId, old: DocId, new: DocId, force: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.error = None;
            sess.failed_resumable = None;
        }
        if self.compare_for(host_id).is_some_and(|c| c.old != old || c.new != new) {
            self.clear_compare_results_for(host_id);
        }
        if self.compare_session_for_host(host_id).is_none() {
            let mut sess = super::CompareSession::new(host_id, old, new);
            sess.nanodoc_enabled = self.compare_draft.nanodoc_enabled;
            self.compare_sessions.push(sess);
        }
        let session_nanodoc = self.compare_session_for_host(host_id).is_some_and(|s| s.nanodoc_enabled);
        if session_nanodoc && self.nanodoc_signed_in_for_compare() {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.start_nanodoc_compare_for(host_id, old, new, force);
                return;
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = force;
        self.run_local_compare_for(host_id, old, new);
    }

    fn reset_compare_views(&mut self, old: DocId, new: DocId) {
        for doc_id in [old, new] {
            let clear_rots = self.nanodoc_document(doc_id).is_none();
            if let Some(slot) = self.view_slot_for(doc_id)
                && let Some(view) = self.view_mut(slot)
            {
                view.clear_compare_overlays();
                view.flash = None;
                if clear_rots {
                    view.set_nanodoc_rotations(Default::default());
                }
            }
        }
    }

    fn notify_compare_diff_count(&mut self, count: usize) {
        self.notify(if count == 0 {
            tl!("The text is the same").to_string()
        } else if count == 1 {
            tl!("1 difference found").to_string()
        } else {
            crate::i18n::fmt(tl!("{n} differences found"), &[("n", &count.to_string())])
        });
    }

    fn clear_nanodoc_overlays_for_local(&mut self, host_id: DocId, old: DocId, new: DocId) {
        self.reset_compare_views(old, new);
        if let Some(sess) = self.compare_session_for_host_mut(host_id)
            && sess.state.as_ref().is_some_and(|s| matches!(s.outcome, CompareOutcome::NanoDoc(_)) || s.old != old || s.new != new)
            && let Some(prev) = sess.state.take()
        {
            sess.pre_compare_zoom = Some((prev.pre_compare_old_zoom, prev.pre_compare_new_zoom));
        }
    }

    fn finish_local_compare_for(&mut self, host_id: DocId, old: DocId, new: DocId, output: nanopdf_engine::compare::LocalCompareOutput) {
        self.reset_compare_views(old, new);
        let n = output.comparison.changes.len();
        let side_by_side = self.view_slot_for(old).is_some() && self.view_slot_for(new).is_some();
        let state =
            super::CompareState::new(old, new, CompareOutcome::Local { comparison: output.comparison, visual: output.visual }, side_by_side, false)
                .with_generations(output.old_generation, output.new_generation);
        self.install_compare_state_for(host_id, old, new, state);
        self.shade_compare_for(host_id);
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.drawer_open = true;
            sess.nanodoc_enabled = false;
        }
        if self.active_ids().is_some_and(|(_, id)| id == host_id) {
            self.right = Some(RightPanel::Compare);
        }
        self.record_recent_compare(old, new, false, n);
        self.notify_compare_diff_count(n);
    }

    pub(crate) fn run_local_compare_for(&mut self, host_id: DocId, old: DocId, new: DocId) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.cancel_pending_local_compare_for(host_id);
            self.release_pending_cloud_compare_for(host_id);
        }
        if self.compare_for(host_id).is_some_and(|c| c.old != old || c.new != new) {
            self.clear_compare_results_for(host_id);
        }
        if self.views.iter().all(|v| v.id != host_id) {
            return;
        }
        if self.compare_session_for_host(host_id).is_none() {
            self.compare_sessions.push(super::CompareSession::new(host_id, old, new));
        }
        // Immediately clear NanoDoc compare overlays, rotations, and stale NanoDoc diff state
        // so disabling NanoDoc compare updates the UI on this exact frame without waiting for
        // local page rendering to finish.
        self.clear_nanodoc_overlays_for_local(host_id, old, new);

        let job = match self.session.local_compare_job(old, new) {
            Ok(job) => job,
            Err(e) => {
                self.notify_error(e);
                return;
            }
        };

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(ctx) = self.ctx.clone() {
            let total = job.total_steps().max(1);
            let done = Arc::new(AtomicUsize::new(0));
            let cancel = Arc::new(AtomicBool::new(false));
            let (sender, receiver) = mpsc::channel();
            let worker_done = done.clone();
            let worker_cancel = cancel.clone();
            let worker_ctx = ctx.clone();
            let old_bytes = job.old_bytes.clone();
            let new_bytes = job.new_bytes.clone();
            let worker_job = job.clone();
            let spawned = std::thread::Builder::new().name("local-compare".to_owned()).spawn(move || {
                let result = worker_job.run_with_progress(Some(&worker_cancel), |completed, _| {
                    worker_done.store(completed, Ordering::Relaxed);
                    worker_ctx.request_repaint();
                });
                let _ = sender.send(result);
                worker_ctx.request_repaint();
            });
            if spawned.is_ok() {
                if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                    sess.pending_local = Some(PendingLocalCompare { old_id: old, new_id: new, old_bytes, new_bytes, receiver, done, total, cancel });
                    sess.drawer_open = true;
                    sess.nanodoc_enabled = false;
                }
                if self.active_ids().is_some_and(|(_, id)| id == host_id) {
                    self.right = Some(RightPanel::Compare);
                }
                ctx.request_repaint();
                return;
            }
        }

        match job.run_with_progress(None, |_, _| {}) {
            Ok(output) => self.finish_local_compare_for(host_id, old, new, output),
            Err(e) => self.notify_error(e),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn nanodoc_compare_settings_and_scope(&self) -> (nanopdf_engine::nanodoc::NanoDocSettings, String) {
        let acct = self.nanodoc_account_ui.account.as_ref().filter(|acct| acct.signed_in());
        let settings = acct.map(nanopdf_engine::nanodoc::NanoDocAccountSession::compare_settings).unwrap_or_else(|| self.nanodoc_settings.clone());
        let scope =
            acct.map(|acct| acct.cache_scope().to_owned()).unwrap_or_else(|| nanodoc_client::NanoDocCache::credential_scope(&settings.access_token));
        (settings, scope)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish_nanodoc_compare_for(
        &mut self,
        host_id: DocId,
        old_id: DocId,
        new_id: DocId,
        cached: nanopdf_engine::nanodoc::CachedDiff,
    ) -> Result<(), String> {
        let fallback_rotations = |app: &Self, doc_id: DocId| -> std::collections::BTreeMap<usize, f32> {
            app.nanodoc_document(doc_id)
                .map(|layer| layer.view_rotations().iter().map(|(&p, &v)| (p, (-v).rem_euclid(360.0))).collect())
                .unwrap_or_default()
        };
        let left_rots = if cached.left_rotations.is_empty() { fallback_rotations(self, old_id) } else { cached.left_rotations };
        let right_rots = if cached.right_rotations.is_empty() { fallback_rotations(self, new_id) } else { cached.right_rotations };
        let resolved =
            self.session.resolve_nanodoc_diff_with_rotations(old_id, new_id, cached.data, &left_rots, &right_rots).map_err(|e| e.to_string())?;
        let left_view_rots = resolved.left_view_rotations.clone();
        let right_view_rots = resolved.right_view_rotations.clone();
        if !left_view_rots.is_empty()
            && self.nanodoc_document(old_id).is_none()
            && let Some(old_slot) = self.view_slot_for(old_id)
            && let Some(ov) = self.view_mut(old_slot)
        {
            ov.set_nanodoc_rotations(left_view_rots);
        }
        if !right_view_rots.is_empty()
            && self.nanodoc_document(new_id).is_none()
            && let Some(new_slot) = self.view_slot_for(new_id)
            && let Some(nv) = self.view_mut(new_slot)
        {
            nv.set_nanodoc_rotations(right_view_rots);
        }
        let count = resolved.items.iter().filter(|it| it.category != nanodoc_client::DiffCategory::Equal).count();
        let side_by_side = self.view_slot_for(old_id).is_some() && self.view_slot_for(new_id).is_some();
        let old_gen = self.session.get(old_id).map_or(0, |d| d.edit_generation());
        let new_gen = self.session.get(new_id).map_or(0, |d| d.edit_generation());
        let mut state = super::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), side_by_side, cached.source == "cache")
            .with_generations(old_gen, new_gen);
        if count > 0 {
            state.selected = Some(0);
        }
        if self.views.iter().any(|v| v.id == host_id) {
            self.install_compare_state_for(host_id, old_id, new_id, state);
            if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                sess.error = None;
                sess.failed_resumable = None;
                sess.drawer_open = true;
                sess.nanodoc_enabled = true;
            }
            self.shade_compare_for(host_id);
            if count > 0 {
                let old_slot = self.view_slot_for(old_id);
                let new_slot = self.view_slot_for(new_id);
                self.compare_select(host_id, 0, old_id, new_id, old_slot, new_slot);
            }
        } else if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.state = Some(state);
            sess.error = None;
            sess.drawer_open = true;
            sess.nanodoc_enabled = true;
        }
        if self.active_ids().is_some_and(|(_, id)| id == host_id) {
            self.right = Some(RightPanel::Compare);
        }
        self.record_recent_compare(old_id, new_id, true, count);
        self.notify_compare_diff_count(count);
        if let Some(warning) = cached.warning {
            self.notify(warning);
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn try_restore_nanodoc_compare_from_cache(&mut self, host_id: DocId, old_id: DocId, new_id: DocId) -> bool {
        if !self.nanodoc_signed_in_for_compare() {
            return false;
        }
        let (settings, scope) = self.nanodoc_compare_settings_and_scope();
        if self.session.nanodoc_diff_job(old_id, new_id, settings.clone()).is_err() {
            return false;
        }
        let (Some(old_doc), Some(new_doc)) = (self.session.get(old_id), self.session.get(new_id)) else {
            return false;
        };
        let Ok(Some(cached)) = self.nanodoc_diff_cache.try_read_cached(&settings.base_url, &old_doc.bytes, &new_doc.bytes, &scope) else {
            return false;
        };
        self.finish_nanodoc_compare_for(host_id, old_id, new_id, cached).is_ok()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_nanodoc_compare_for(&mut self, host_id: DocId, old: DocId, new: DocId, force: bool) {
        self.cancel_pending_local_compare_for(host_id);
        if force {
            self.cancel_pending_compare_for(host_id);
            if let Some((old_bytes, new_bytes)) = self.session.get(old).zip(self.session.get(new)).map(|(o, n)| (o.bytes.clone(), n.bytes.clone())) {
                self.cancel_orphaned_compare_for_bytes(&old_bytes, &new_bytes);
            }
        } else if let Some(sess) = self.compare_session_for_host_mut(host_id)
            && let Some(pending) = sess.pending.take()
        {
            pending.cancel.store(true, Ordering::Relaxed);
        }
        if self.compare_session_for_host(host_id).is_none() {
            self.compare_sessions.push(super::CompareSession::new(host_id, old, new));
        }
        if !force
            && let Some((old_bytes, new_bytes)) = self.session.get(old).zip(self.session.get(new)).map(|(o, n)| (o.bytes.len(), n.bytes.len()))
            && old_bytes.saturating_add(new_bytes) <= 8 * 1024 * 1024
            && self.try_restore_nanodoc_compare_from_cache(host_id, old, new)
        {
            return;
        }
        if !force
            && let Some((old_bytes, new_bytes)) = self.session.get(old).zip(self.session.get(new)).map(|(o, n)| (o.bytes.clone(), n.bytes.clone()))
        {
            let reattached = self
                .compare_session_for_host_mut(host_id)
                .and_then(|sess| {
                    let idx = sess.detached_pending.iter().position(|p| {
                        p.old_id == old
                            && p.new_id == new
                            && Arc::ptr_eq(&p.old_bytes, &old_bytes)
                            && Arc::ptr_eq(&p.new_bytes, &new_bytes)
                            && !p.cancel.load(Ordering::Relaxed)
                    })?;
                    Some(sess.detached_pending.remove(idx))
                })
                .or_else(|| {
                    let idx = self.orphaned_compare_jobs.iter().position(|p| {
                        p.old_bytes.as_slice() == old_bytes.as_slice()
                            && p.new_bytes.as_slice() == new_bytes.as_slice()
                            && !p.cancel.load(Ordering::Relaxed)
                    })?;
                    let mut p = self.orphaned_compare_jobs.remove(idx);
                    p.old_id = old;
                    p.new_id = new;
                    p.old_bytes = old_bytes;
                    p.new_bytes = new_bytes;
                    Some(p)
                });
            if let Some(reattached) = reattached
                && let Some(sess) = self.compare_session_for_host_mut(host_id)
            {
                sess.pending = Some(reattached);
                sess.error = None;
                sess.drawer_open = true;
                sess.nanodoc_enabled = true;
                if let Some(ctx) = &self.ctx {
                    ctx.request_repaint();
                }
                if self.active_ids().is_some_and(|(_, id)| id == host_id) {
                    self.right = Some(RightPanel::Compare);
                }
                return;
            }
        }
        let (settings, scope) = self.nanodoc_compare_settings_and_scope();

        let (Some(old_doc), Some(new_doc)) = (self.session.get(old), self.session.get(new)) else {
            self.notify_tr("The selected documents are unavailable.");
            return;
        };
        let old_bytes = old_doc.bytes.clone();
        let new_bytes = new_doc.bytes.clone();

        let job = match self.session.nanodoc_diff_job(old, new, settings) {
            Ok(job) => job
                .with_auth(self.nanodoc_account_ui.account.as_ref().and_then(nanopdf_engine::nanodoc::NanoDocAccountSession::auth))
                .with_cache(self.nanodoc_diff_cache.clone(), scope, force),
            Err(err) => {
                if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                    sess.error = Some(CompareError { old, new, message: err.clone() });
                }
                self.notify(err);
                return;
            }
        };

        let (sender, receiver) = mpsc::channel();
        let progress = nanopdf_engine::nanodoc::DiffProgress::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_progress = progress.clone();
        let worker_cancel = cancel.clone();
        let ctx = self.ctx.clone();

        let spawned = std::thread::Builder::new().name("nanodoc-diff".to_owned()).spawn(move || {
            let result = job.run_cached_detailed_with_progress(worker_progress, Some(worker_cancel));
            let _ = sender.send(result);
            if let Some(ctx) = &ctx {
                ctx.request_repaint();
            }
        });
        if spawned.is_err() {
            let msg = tl!("Could not start NanoDoc cloud comparison.").to_owned();
            if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                sess.error = Some(CompareError { old, new, message: msg.clone() });
            }
            self.notify(msg);
            return;
        }

        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.pending = Some(PendingCompare { old_id: old, new_id: new, old_bytes, new_bytes, receiver, progress, cancel, force });
            sess.drawer_open = true;
            sess.nanodoc_enabled = true;
        }
        if self.active_ids().is_some_and(|(_, id)| id == host_id) {
            self.right = Some(RightPanel::Compare);
        }
    }

    /// Return all active or pending NanoDoc comparisons to native views and local fast comparison
    /// when NanoDoc credentials are cleared or signed out.
    pub(crate) fn fallback_compare_after_nanodoc_sign_out(&mut self) {
        self.compare_draft.nanodoc_enabled = false;
        self.compare_draft.pending_login_enable = false;

        #[cfg(not(target_arch = "wasm32"))]
        for pending in self.orphaned_compare_jobs.drain(..) {
            pending.cancel.store(true, Ordering::Relaxed);
        }

        for view in &mut self.views {
            view.clear_nanodoc_view();
        }
        for session in &mut self.compare_sessions {
            session.nanodoc_enabled = false;
            session.pending_login_enable = false;
            #[cfg(not(target_arch = "wasm32"))]
            {
                session.failed_resumable = None;
            }
            if let Some(companion) = &mut session.companion {
                companion.view.clear_nanodoc_view();
            }
        }

        let host_ids: Vec<DocId> = self.compare_sessions.iter().map(|s| s.host_id).collect();
        for host_id in host_ids {
            #[cfg(not(target_arch = "wasm32"))]
            let pending_pair = self.compare_session_for_host_mut(host_id).and_then(|s| {
                for p in s.detached_pending.drain(..) {
                    p.cancel.store(true, Ordering::Relaxed);
                }
                s.pending.take().map(|pending| {
                    pending.cancel.store(true, Ordering::Relaxed);
                    (pending.old_id, pending.new_id)
                })
            });
            #[cfg(target_arch = "wasm32")]
            let pending_pair: Option<(DocId, DocId)> = None;

            #[cfg(not(target_arch = "wasm32"))]
            let error_pair = self.compare_session_for_host_mut(host_id).and_then(|s| s.error.take()).map(|err| (err.old, err.new));
            #[cfg(target_arch = "wasm32")]
            let error_pair: Option<(DocId, DocId)> = None;

            let (has_state, active_nanodoc_pair) = self
                .compare_session_for_host(host_id)
                .map(|s| {
                    let nd = s.state.as_ref().filter(|c| matches!(c.outcome, CompareOutcome::NanoDoc(_))).map(|c| (c.old, c.new));
                    (s.state.is_some(), nd)
                })
                .unwrap_or((false, None));

            let fallback_pair = active_nanodoc_pair.or_else(|| (!has_state).then_some(pending_pair.or(error_pair)).flatten());
            if let Some((old, new)) = fallback_pair {
                let prev_right = self.right;
                let on_compare_host = self.active_ids().is_some_and(|(_, id)| id == host_id);
                self.run_local_compare_for(host_id, old, new);
                if !on_compare_host && prev_right != Some(RightPanel::Compare) {
                    self.right = prev_right;
                }
                if self.compare_for(host_id).is_some_and(|c| matches!(c.outcome, CompareOutcome::NanoDoc(_))) {
                    self.clear_compare_results_for(host_id);
                    if on_compare_host && self.right == Some(RightPanel::Compare) {
                        self.right = None;
                    }
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancel_pending_local_compare_for(&mut self, host_id: DocId) {
        if let Some(sess) = self.compare_session_for_host_mut(host_id)
            && let Some(local) = sess.pending_local.take()
        {
            local.cancel.store(true, Ordering::Relaxed);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn take_or_detach_pending_cloud(&mut self, host_id: DocId, disable_nanodoc: bool) {
        let signed_in = self.nanodoc_signed_in_for_compare();
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            if let Some(pending) = sess.pending.take() {
                if signed_in && pending.has_uploaded() {
                    sess.detached_pending.push(pending);
                } else {
                    pending.cancel.store(true, Ordering::Relaxed);
                }
            }
            if disable_nanodoc {
                sess.error = None;
                sess.failed_resumable = None;
                sess.nanodoc_enabled = false;
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn release_pending_cloud_compare_for(&mut self, host_id: DocId) {
        self.take_or_detach_pending_cloud(host_id, true);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn detach_uploaded_recompare_for(&mut self, host_id: DocId) {
        self.take_or_detach_pending_cloud(host_id, false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn orphan_pending_cloud_compares_for(&mut self, host_id: DocId) {
        let signed_in = self.nanodoc_signed_in_for_compare();
        let mut keep = Vec::new();
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            for pending in sess.pending.take().into_iter().chain(sess.detached_pending.drain(..)) {
                if signed_in && !pending.cancel.load(Ordering::Relaxed) {
                    keep.push(pending);
                } else {
                    pending.cancel.store(true, Ordering::Relaxed);
                }
            }
        }
        self.orphaned_compare_jobs.extend(keep);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancel_orphaned_compare_for_bytes(&mut self, old_bytes: &[u8], new_bytes: &[u8]) {
        let jobs = std::mem::take(&mut self.orphaned_compare_jobs);
        for pending in jobs {
            if pending.old_bytes.as_slice() == old_bytes && pending.new_bytes.as_slice() == new_bytes {
                pending.cancel.store(true, Ordering::Relaxed);
            } else {
                self.orphaned_compare_jobs.push(pending);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancel_pending_compare_for(&mut self, host_id: DocId) {
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.failed_resumable = None;
            if let Some(pending) = sess.pending.take() {
                pending.cancel.store(true, Ordering::Relaxed);
            }
            for pending in sess.detached_pending.drain(..) {
                pending.cancel.store(true, Ordering::Relaxed);
            }
            if let Some(local) = sess.pending_local.take() {
                local.cancel.store(true, Ordering::Relaxed);
            }
            if sess.state.as_ref().is_none_or(|c| matches!(c.outcome, CompareOutcome::Local { .. })) {
                sess.nanodoc_enabled = false;
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn compare_docs_unchanged(&self, old_id: DocId, new_id: DocId, old_bytes: &Arc<Vec<u8>>, new_bytes: &Arc<Vec<u8>>) -> bool {
        self.session.get(old_id).is_some_and(|d| Arc::ptr_eq(&d.bytes, old_bytes))
            && self.session.get(new_id).is_some_and(|d| Arc::ptr_eq(&d.bytes, new_bytes))
            && self.view_slot_for(old_id).is_some()
            && self.view_slot_for(new_id).is_some()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_pending_compare_open(&mut self, ctx: &egui::Context) {
        let Some(open) = self.pending_compare_open.take() else {
            return;
        };
        if self.dialog != Some(crate::Dialog::CompareFiles) {
            open.cancel.store(true, Ordering::Relaxed);
            return;
        }
        match open.receiver.try_recv() {
            Ok(Ok(prepared)) => {
                self.dialog = None;
                self.commit_prepared_compare_open(prepared);
            }
            Ok(Err(err)) => self.notify(err),
            Err(mpsc::TryRecvError::Empty) => {
                self.pending_compare_open = Some(open);
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            Err(mpsc::TryRecvError::Disconnected) => self.notify_tr("Could not open the selected PDF file."),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_pending_compare(&mut self, ctx: &egui::Context) {
        self.poll_pending_compare_open(ctx);
        let mut in_flight: Vec<(DocId, PendingCompare)> = Vec::new();
        let mut in_flight_local: Vec<(DocId, PendingLocalCompare)> = Vec::new();
        let mut detached: Vec<(DocId, PendingCompare)> = Vec::new();
        for sess in &mut self.compare_sessions {
            if let Some(pending) = sess.pending.take() {
                in_flight.push((sess.host_id, pending));
            }
            if let Some(local) = sess.pending_local.take() {
                in_flight_local.push((sess.host_id, local));
            }
            for pending in sess.detached_pending.drain(..) {
                detached.push((sess.host_id, pending));
            }
        }
        let signed_in = self.nanodoc_signed_in_for_compare();
        for (host_id, pending) in detached {
            if !signed_in || !self.compare_docs_unchanged(pending.old_id, pending.new_id, &pending.old_bytes, &pending.new_bytes) {
                pending.cancel.store(true, Ordering::Relaxed);
                continue;
            }
            if matches!(pending.receiver.try_recv(), Err(mpsc::TryRecvError::Empty))
                && let Some(sess) = self.compare_session_for_host_mut(host_id)
            {
                sess.detached_pending.push(pending);
            }
        }
        let orphaned = std::mem::take(&mut self.orphaned_compare_jobs);
        for pending in orphaned {
            if !signed_in {
                pending.cancel.store(true, Ordering::Relaxed);
                continue;
            }
            if matches!(pending.receiver.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                self.orphaned_compare_jobs.push(pending);
            }
        }
        for (host_id, pending) in in_flight {
            if !self.compare_docs_unchanged(pending.old_id, pending.new_id, &pending.old_bytes, &pending.new_bytes) {
                pending.cancel.store(true, Ordering::Relaxed);
                let should_drop =
                    self.compare_session_for_host(host_id).is_some_and(|s| s.state.is_none() && s.error.is_none() && s.pending_local.is_none());
                if should_drop {
                    self.clear_compare_session(host_id);
                }
                continue;
            }

            match pending.receiver.try_recv() {
                Ok(Ok(cached)) => {
                    if let Err(msg) = self.finish_nanodoc_compare_for(host_id, pending.old_id, pending.new_id, cached) {
                        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                            sess.error = Some(CompareError { old: pending.old_id, new: pending.new_id, message: msg.clone() });
                            sess.failed_resumable = None;
                        }
                        self.notify(msg);
                    }
                }
                Ok(Err(err)) => {
                    if err.kind != nanodoc_client::ParseErrorKind::Cancelled {
                        let msg = friendly_diff_error(&err);
                        let resumable = is_resumable_diff_error(&err).then(|| super::ResumableCompareFailure {
                            old: pending.old_id,
                            new: pending.new_id,
                            old_bytes: Arc::downgrade(&pending.old_bytes),
                            new_bytes: Arc::downgrade(&pending.new_bytes),
                        });
                        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                            sess.error = Some(CompareError { old: pending.old_id, new: pending.new_id, message: msg.clone() });
                            sess.failed_resumable = resumable;
                        }
                        self.notify(msg);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                        sess.pending = Some(pending);
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    let msg = tl!("Cloud comparison stopped unexpectedly.").to_owned();
                    if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                        sess.error = Some(CompareError { old: pending.old_id, new: pending.new_id, message: msg.clone() });
                        sess.failed_resumable = Some(super::ResumableCompareFailure {
                            old: pending.old_id,
                            new: pending.new_id,
                            old_bytes: Arc::downgrade(&pending.old_bytes),
                            new_bytes: Arc::downgrade(&pending.new_bytes),
                        });
                    }
                    self.notify(msg);
                }
            }
        }
        for (host_id, local) in in_flight_local {
            if !self.compare_docs_unchanged(local.old_id, local.new_id, &local.old_bytes, &local.new_bytes) {
                local.cancel.store(true, Ordering::Relaxed);
                let should_drop =
                    self.compare_session_for_host(host_id).is_some_and(|s| s.state.is_none() && s.error.is_none() && s.pending.is_none());
                if should_drop {
                    self.clear_compare_session(host_id);
                }
                continue;
            }
            match local.receiver.try_recv() {
                Ok(Ok(output)) => self.finish_local_compare_for(host_id, local.old_id, local.new_id, output),
                Ok(Err(nanopdf_engine::EditError::Cancelled)) => {}
                Ok(Err(err)) => self.notify_error(err),
                Err(mpsc::TryRecvError::Empty) => {
                    if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                        sess.pending_local = Some(local);
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn recompare_sets_force_while_initial_compare_allows_cache() {
        let s = nanopdf_engine::Session::new();
        let v1 = s.create_from_text("t", "Clause one").unwrap().to_vec();
        let v2 = s.create_from_text("t", "Clause two").unwrap().to_vec();

        let mut app = NanoPdfApp::new();
        app.set_nanodoc_settings(nanopdf_engine::nanodoc::NanoDocSettings {
            base_url: "https://example.test/nanodoc".into(),
            access_token: "oat_synthetic".into(),
        });
        app.compare_draft.nanodoc_enabled = true;
        app.open_bytes("v1.pdf", None, v1).unwrap();
        app.open_bytes("v2.pdf", None, v2).unwrap();
        let old_id = app.views[0].id;
        let new_id = app.views[1].id;

        app.run_compare_pair_for(new_id, old_id, new_id);
        let first = app.compare_session_for_host_mut(new_id).unwrap().pending.take().expect("initial compare spawns job");
        assert!(!first.force, "initial compare should preserve cache lookup");
        first.cancel.store(true, Ordering::Relaxed);

        let empty_resolved = nanopdf_engine::compare::resolve_nanodoc_diff(
            app.session.get(old_id).unwrap(),
            app.session.get(new_id).unwrap(),
            Arc::new(nanopdf_engine::nanodoc::NanoDocDiffData::default()),
        );
        app.set_compare_state(super::super::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(empty_resolved), true, true));
        app.compare_action(super::super::PanelAction::Recompare);
        let second = app.compare_session_for_host_mut(new_id).unwrap().pending.take().expect("recompare spawns job");
        assert!(second.force, "Recompare must force cache bypass and fresh upload");
        second.cancel.store(true, Ordering::Relaxed);
    }

    #[test]
    fn companion_pane_text_selection_is_copyable_via_edit_copy() {
        let s = nanopdf_engine::Session::new();
        let v1 = s.create_from_text("t", "Companion text").unwrap().to_vec();
        let v2 = s.create_from_text("t", "Host text").unwrap().to_vec();
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDir(std::env::temp_dir().join(format!("nanopdf-compare-copy-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).unwrap();
        let disk_old = dir.0.join("old.pdf");
        std::fs::write(&disk_old, &v1).unwrap();

        let mut app = NanoPdfApp::new();
        app.system_clipboard = false;
        app.open_bytes("host.pdf", None, v2).unwrap();
        app.compare_draft.old = Some(CompareSource::Path(disk_old));
        app.run_compare();

        assert_eq!(app.views.len(), 1);
        let comp = app.active_compare_session_mut().and_then(|s| s.companion.as_mut()).expect("companion opened without extra tab");
        let text = Arc::new(nanopdf_render::PageText {
            glyphs: "Companion text"
                .chars()
                .enumerate()
                .map(|(i, c)| nanopdf_render::TextGlyph {
                    text: c.into(),
                    rect: [10.0 + i as f32 * 6.0, 700.0, 16.0 + i as f32 * 6.0, 712.0],
                    quad: [[0.0, 0.0]; 4],
                    direction: [1.0, 0.0],
                })
                .collect(),
            line_of: "Companion text".chars().map(|_| 0).collect(),
            space_before: "Companion text".chars().map(|_| false).collect(),
        });
        comp.view.texts.insert(0, text);
        comp.view.select_text(0, 0, 8);

        let ctx = egui::Context::default();
        app.ctx = Some(ctx.clone());
        let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {
            assert!(app.execute("edit.copy"));
        });
        out.textures_delta.clear();
        let copied_text = out.platform_output.commands.iter().find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        });
        assert_eq!(copied_text.as_deref(), Some("Companion"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn compare_dialog_shows_loading_state_while_disk_files_are_preparing_and_allows_cancel() {
        use egui_kittest::kittest::{NodeT, Queryable};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc;

        let s = nanopdf_engine::Session::new();
        let v1 = s.create_from_text("t", "Clause one baseline").unwrap().to_vec();
        let disk_old = std::env::temp_dir().join(format!("nanopdf-compare-open-loading-{}.pdf", std::process::id()));
        std::fs::write(&disk_old, &v1).unwrap();

        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
            let mut app = crate::NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.open_bytes("new.pdf", None, v1.clone()).unwrap();
            app
        });
        h.run_steps(3);
        assert!(h.state_mut().execute("doc.compare"));
        h.run_steps(2);
        h.state_mut().compare_draft.old = Some(crate::workflows::compare_ui::CompareSource::Path(disk_old.clone()));
        h.run_steps(2);

        // Hold `pending_compare_open` open to deterministically verify the loading state and Cancel.
        let cancel_open = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel();
        {
            let app = h.state_mut();
            app.pending_compare_open = Some(PendingCompareOpen { cancel: cancel_open.clone(), receiver: rx });
        }
        h.run_steps(2);

        assert_eq!(h.state().dialog, Some(crate::Dialog::CompareFiles));
        let compare_btn = h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare");
        assert!(compare_btn.accesskit_node().is_disabled(), "Compare button must be disabled with loading spinner while preparing files");

        h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
        h.run_steps(2);
        assert!(cancel_open.load(Ordering::Relaxed), "Cancel must abort pending file preparation");
        assert!(h.state().dialog.is_none());
        assert!(h.state().pending_compare_open.is_none());

        let _ = std::fs::remove_file(&disk_old);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn friendly_diff_error_treats_gateway_and_request_timeouts_as_timeout() {
        use nanodoc_client::{DiffError, DiffStage, ParseErrorKind};
        for kind in [ParseErrorKind::Timeout, ParseErrorKind::Http(504), ParseErrorKind::Http(408)] {
            let err = DiffError { stage: DiffStage::Diffing, kind, message: "timeout".into() };
            let msg = friendly_diff_error(&err);
            assert!(msg.contains("timed out") || msg.contains("超时"), "unexpected message for timeout error: {msg}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn recompare_resumes_only_after_resumable_failure_on_unmodified_docs() {
        use nanodoc_client::{DiffError, DiffStage, ParseErrorKind};

        let s = nanopdf_engine::Session::new();
        let v1 = s.create_from_text("t", "Clause one").unwrap().to_vec();
        let v2 = s.create_from_text("t", "Clause two").unwrap().to_vec();

        let mut app = NanoPdfApp::new();
        app.set_nanodoc_settings(nanopdf_engine::nanodoc::NanoDocSettings {
            base_url: "https://example.test/nanodoc".into(),
            access_token: "oat_synthetic".into(),
        });
        app.compare_draft.nanodoc_enabled = true;
        app.open_bytes("v1.pdf", None, v1).unwrap();
        app.open_bytes("v2.pdf", None, v2).unwrap();
        let old_id = app.views[0].id;
        let new_id = app.views[1].id;
        let ctx = egui::Context::default();

        // 1. Timeout failure on unmodified docs: Recompare resumes (force == false).
        app.run_compare_pair_for(new_id, old_id, new_id);
        let (tx, rx) = mpsc::channel();
        app.compare_session_for_host_mut(new_id).unwrap().pending.as_mut().unwrap().receiver = rx;
        tx.send(Err(DiffError { stage: DiffStage::Diffing, kind: ParseErrorKind::Timeout, message: "timed out".into() })).unwrap();
        app.poll_pending_compare(&ctx);
        assert!(app.compare_session_for_host(new_id).unwrap().failed_resumable.is_some());

        app.recompare_pair_for(new_id, old_id, new_id);
        let resumed = app.compare_session_for_host_mut(new_id).unwrap().pending.take().expect("recompare after timeout starts job");
        assert!(!resumed.force, "recompare after timeout on unmodified docs must resume existing job");
        resumed.cancel.store(true, Ordering::Relaxed);

        // 2. Non-resumable failure (JobFailed): Recompare must force fresh upload (force == true).
        app.run_compare_pair_for(new_id, old_id, new_id);
        let (tx, rx) = mpsc::channel();
        app.compare_session_for_host_mut(new_id).unwrap().pending.as_mut().unwrap().receiver = rx;
        tx.send(Err(DiffError { stage: DiffStage::Diffing, kind: ParseErrorKind::JobFailed, message: "failed".into() })).unwrap();
        app.poll_pending_compare(&ctx);
        assert!(app.compare_session_for_host(new_id).unwrap().failed_resumable.is_none());

        app.recompare_pair_for(new_id, old_id, new_id);
        let forced = app.compare_session_for_host_mut(new_id).unwrap().pending.take().expect("recompare after JobFailed starts job");
        assert!(forced.force, "recompare after terminal JobFailed must upload fresh");
        forced.cancel.store(true, Ordering::Relaxed);

        // 3. Timeout followed by modifying & saving one doc: Recompare must force fresh upload (force == true).
        app.run_compare_pair_for(new_id, old_id, new_id);
        let (tx, rx) = mpsc::channel();
        app.compare_session_for_host_mut(new_id).unwrap().pending.as_mut().unwrap().receiver = rx;
        tx.send(Err(DiffError { stage: DiffStage::Diffing, kind: ParseErrorKind::Http(504), message: "gateway timeout".into() })).unwrap();
        app.poll_pending_compare(&ctx);
        assert!(app.compare_session_for_host(new_id).unwrap().failed_resumable.is_some());

        app.session
            .apply(
                new_id,
                nanopdf_engine::Edit::AddText {
                    page: 0,
                    text: nanopdf_engine::AddedText { text: "Edited".into(), rect: [20.0, 20.0, 80.0, 34.0], size: 10.0, ..Default::default() },
                },
            )
            .unwrap();
        let saved = app.session.save_bytes(new_id).unwrap();
        app.session.mark_saved(new_id, saved, None).unwrap();

        app.recompare_pair_for(new_id, old_id, new_id);
        let modified = app.compare_session_for_host_mut(new_id).unwrap().pending.take().expect("recompare after edit starts job");
        assert!(modified.force, "recompare after modifying and saving doc must upload fresh");
        modified.cancel.store(true, Ordering::Relaxed);
    }
}
