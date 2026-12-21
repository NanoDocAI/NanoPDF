//! Asynchronous NanoDoc cloud comparison worker and source resolution.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Error from a NanoDoc cloud comparison attempt, retaining the document pair for retry or local fallback.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareError {
    pub old: DocId,
    pub new: DocId,
    pub message: String,
}

enum ResolvedCompareTarget {
    Tab(DocId),
    Disk(std::path::PathBuf),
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
        ParseErrorKind::Timeout => tl!("Cloud comparison timed out; you can retry or use local fast comparison.").to_owned(),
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
            .map(|prev| (prev.pre_compare_old_zoom, prev.pre_compare_new_zoom));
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
        self.run_compare_pair_for(host_id, old_id, new_id);
        self.prompt_nanodoc_login_for_compare(Some(host_id));
    }

    pub(crate) fn run_compare_pair_for(&mut self, host_id: DocId, old: DocId, new: DocId) {
        self.run_compare_pair_with_force(host_id, old, new, false);
    }

    pub(crate) fn recompare_pair_for(&mut self, host_id: DocId, old: DocId, new: DocId) {
        self.run_compare_pair_with_force(host_id, old, new, true);
    }

    fn run_compare_pair_with_force(&mut self, host_id: DocId, old: DocId, new: DocId, force: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
            sess.error = None;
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

    pub(crate) fn run_local_compare_for(&mut self, host_id: DocId, old: DocId, new: DocId) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.cancel_pending_compare_for(host_id);
            if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                sess.error = None;
            }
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
        match self.session.compare(old, new) {
            Ok(comparison) => {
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
                let visual = self.session.compare_visual(old, new, 72.0).unwrap_or_default();
                let n = comparison.changes.len();
                let side_by_side = self.view_slot_for(old).is_some() && self.view_slot_for(new).is_some();
                let old_gen = self.session.get(old).map_or(0, |d| d.edit_generation());
                let new_gen = self.session.get(new).map_or(0, |d| d.edit_generation());
                let state = super::CompareState::new(old, new, CompareOutcome::Local { comparison, visual }, side_by_side, false)
                    .with_generations(old_gen, new_gen);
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
                self.notify(if n == 0 {
                    tl!("The text is the same").to_string()
                } else if n == 1 {
                    tl!("1 difference found").to_string()
                } else {
                    crate::i18n::fmt(tl!("{n} differences found"), &[("n", &n.to_string())])
                });
            }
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
        self.notify(if count == 0 {
            tl!("The text is the same").to_string()
        } else if count == 1 {
            tl!("1 difference found").to_string()
        } else {
            crate::i18n::fmt(tl!("{n} differences found"), &[("n", &count.to_string())])
        });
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
        self.cancel_pending_compare_for(host_id);
        if self.compare_session_for_host(host_id).is_none() {
            self.compare_sessions.push(super::CompareSession::new(host_id, old, new));
        }
        if !force && self.try_restore_nanodoc_compare_from_cache(host_id, old, new) {
            return;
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

        for view in &mut self.views {
            view.clear_nanodoc_view();
        }
        for session in &mut self.compare_sessions {
            session.nanodoc_enabled = false;
            session.pending_login_enable = false;
            if let Some(companion) = &mut session.companion {
                companion.view.clear_nanodoc_view();
            }
        }

        let host_ids: Vec<DocId> = self.compare_sessions.iter().map(|s| s.host_id).collect();
        for host_id in host_ids {
            #[cfg(not(target_arch = "wasm32"))]
            let pending_pair = self.compare_session_for_host_mut(host_id).and_then(|s| s.pending.take()).map(|pending| {
                pending.cancel.store(true, Ordering::Relaxed);
                (pending.old_id, pending.new_id)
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
    pub(crate) fn cancel_pending_compare_for(&mut self, host_id: DocId) {
        if let Some(sess) = self.compare_session_for_host_mut(host_id)
            && let Some(pending) = sess.pending.take()
        {
            pending.cancel.store(true, Ordering::Relaxed);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_pending_compare(&mut self, ctx: &egui::Context) {
        let mut in_flight: Vec<(DocId, PendingCompare)> = Vec::new();
        for sess in &mut self.compare_sessions {
            if let Some(pending) = sess.pending.take() {
                in_flight.push((sess.host_id, pending));
            }
        }
        for (host_id, pending) in in_flight {
            let docs_unchanged = self.session.get(pending.old_id).is_some_and(|d| Arc::ptr_eq(&d.bytes, &pending.old_bytes))
                && self.session.get(pending.new_id).is_some_and(|d| Arc::ptr_eq(&d.bytes, &pending.new_bytes))
                && self.view_slot_for(pending.old_id).is_some()
                && self.view_slot_for(pending.new_id).is_some();
            if !docs_unchanged {
                pending.cancel.store(true, Ordering::Relaxed);
                let should_drop = self.compare_session_for_host(host_id).is_some_and(|s| s.state.is_none() && s.error.is_none());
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
                        }
                        self.notify(msg);
                    }
                }
                Ok(Err(err)) => {
                    if err.kind != nanodoc_client::ParseErrorKind::Cancelled {
                        let msg = friendly_diff_error(&err);
                        if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                            sess.error = Some(CompareError { old: pending.old_id, new: pending.new_id, message: msg.clone() });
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
                    }
                    self.notify(msg);
                }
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
}
