//! Compare files: local word/visual comparison and NanoDoc cloud semantic comparison,
//! with a 3-column workspace (left PDF | diff rail | right PDF), leader lines, and virtual-scrolled drawer.

use egui::{Align, Color32, Layout, Rect, Stroke, vec2};
use nanopdf_engine::DocId;
use nanopdf_engine::compare::{CompareOutcome, Kind};
use nanopdf_engine::nanodoc::DiffCategory;

use crate::NanoPdfApp;
use crate::theme::Tokens;

#[path = "compare_ui/dialog.rs"]
mod dialog;
#[path = "compare_ui/panel.rs"]
mod panel;
#[path = "compare_ui/rail.rs"]
mod rail;
#[path = "compare_ui/worker.rs"]
mod worker;

pub use dialog::{CompareDialogDraft, CompareSource};
#[cfg(not(target_arch = "wasm32"))]
pub use worker::{CompareError, PendingCompare};

/// Visual differences are shaded orange.
pub const VISUAL: Color32 = Color32::from_rgb(0xF0, 0x8C, 0x1A);

/// One side of a compare leader polyline (rail icon edge -> bend near icon -> bend at page edge ->
/// highlighted document rect edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeaderSegment {
    pub from: egui::Pos2,
    pub to: egui::Pos2,
    pub bend_icon_x: f32,
    pub bend_doc_x: f32,
    pub color: Color32,
}

/// Smoothly animates compare leader polylines when switching selected diff items while tracking
/// scroll immediately once settled.
#[derive(Clone, Copy, Debug, Default)]
pub struct LeaderAnimState {
    pub active_item: Option<usize>,
    pub left: Option<LeaderSegment>,
    pub right: Option<LeaderSegment>,
    pub start_left: Option<LeaderSegment>,
    pub start_right: Option<LeaderSegment>,
    pub transition_start: Option<f64>,
}

impl LeaderAnimState {
    /// Reset any retained leader segments and in-flight transition.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// A non-tab companion document opened solely for an active comparison session
/// (when the user picked a local file via `Browse…` instead of an open tab).
pub struct CompareCompanion {
    pub doc_id: DocId,
    pub view: crate::canvas::DocView,
    pub path: Option<String>,
    pub name: String,
}

/// Active comparison workspace slots for the host tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CompareWorkspace {
    pub(crate) left: Option<crate::canvas::ViewSlot>,
    pub(crate) right: crate::canvas::ViewSlot,
}

/// One active, pending, or failed comparison session anchored to a host tab (`host_id`).
pub struct CompareSession {
    pub host_id: DocId,
    pub old_id: DocId,
    pub new_id: DocId,
    pub state: Option<CompareState>,
    pub companion: Option<CompareCompanion>,
    #[cfg(not(target_arch = "wasm32"))]
    pub pending: Option<PendingCompare>,
    #[cfg(not(target_arch = "wasm32"))]
    pub error: Option<CompareError>,
    pub drawer_open: bool,
    pub nanodoc_enabled: bool,
    pub pending_login_enable: bool,
}

impl CompareSession {
    pub fn new(host_id: DocId, old_id: DocId, new_id: DocId) -> Self {
        Self {
            host_id,
            old_id,
            new_id,
            state: None,
            companion: None,
            #[cfg(not(target_arch = "wasm32"))]
            pending: None,
            #[cfg(not(target_arch = "wasm32"))]
            error: None,
            drawer_open: true,
            nanodoc_enabled: false,
            pending_login_enable: false,
        }
    }

    /// Whether `id` participates in this comparison session as its host, either compared side,
    /// companion document, pending cloud job, or retained error pair.
    pub fn involves(&self, id: DocId) -> bool {
        let state_match = self.state.as_ref().is_some_and(|s| s.old == id || s.new == id);
        let comp_match = self.companion.as_ref().is_some_and(|c| c.doc_id == id);
        #[cfg(not(target_arch = "wasm32"))]
        let pending_or_err = self.pending.as_ref().is_some_and(|p| p.old_id == id || p.new_id == id)
            || self.error.as_ref().is_some_and(|e| e.old == id || e.new == id);
        #[cfg(target_arch = "wasm32")]
        let pending_or_err = false;
        self.host_id == id || self.old_id == id || self.new_id == id || state_match || comp_match || pending_or_err
    }
}

/// The active comparison state.
pub struct CompareState {
    pub old: DocId,
    pub new: DocId,
    pub outcome: CompareOutcome,
    pub selected: Option<usize>,
    /// Side by side: the old file on the left, the new on the right, with zoom synced.
    pub side_by_side: bool,
    /// Horizontal left/right pane split fraction (`0.2..=0.8`, default `0.5`), adjusted by dragging the middle rail.
    pub split_ratio: f32,
    /// Optional synchronised scrolling between left and right halves (off by default to match web).
    pub sync_scroll: bool,
    /// Zoom/fit state remembered for `Side by side` vs `New file only` so `New file only` zoom does
    /// not alter `Side by side`.
    pub side_by_side_old_zoom: Option<(crate::canvas::Fit, f32)>,
    pub side_by_side_zoom: Option<(crate::canvas::Fit, f32)>,
    pub new_file_only_zoom: Option<(crate::canvas::Fit, f32)>,
    /// Pre-compare single-file `(Fit, zoom)` captured on entry so entering comparison can
    /// start cleanly at `Fit::Width` and restore single-file zooms on `Exit compare`.
    pub pre_compare_old_zoom: Option<(crate::canvas::Fit, f32)>,
    pub pre_compare_new_zoom: Option<(crate::canvas::Fit, f32)>,
    /// Skip follow-sync for a couple frames right after an anchor jump (`Select` / `SelectFromRail`).
    pub anchor_jump_frames: u8,
    /// Nudge left/right pane scroll once after a jump settles so each highlight top aligns with the active rail icon (SDK 0.2.12).
    pub align_after_jump: bool,
    /// Suppress rail feedback for a couple frames after middle-rail or post-jump scroll adjustments.
    pub rail_driven_frames: u8,
    /// Last scroll offset used to keep the middle diff rail synchronized with the left document.
    pub prev_rail_scroll: f32,
    pub prev_old_scroll: f32,
    /// Last laid-out content heights `[old_h, new_h]` used to detect reflow/scale changes (Web SDK 0.2.16).
    pub prev_pane_heights: [f32; 2],
    /// Whether the horizontal split handle is actively being dragged (re-align once drag settles).
    pub split_drag_active: bool,
    /// Which half leads the other (the one the pointer was over last): 0 old, 1 new.
    pub leader: usize,
    /// Each half's scroll offset last frame, to tell which one moved.
    pub prev_scroll: [egui::Vec2; 2],
    /// Each half's `(fit, zoom)` last frame, to keep zoom in sync while `sync_scroll` is active.
    pub prev_zoom: [(crate::canvas::Fit, f32); 2],
    /// Smooth leader-line endpoint interpolation across selected diff switches.
    pub leader_anim: LeaderAnimState,
    /// Cached card heights & width for dynamic-height virtualized drawer scrolling.
    pub drawer_heights: Vec<f32>,
    pub drawer_last_width: f32,
    pub drawer_scroll_y: f32,
    /// Local mode: whether text changes and visual differences are shown.
    pub show_text: bool,
    pub show_visual: bool,
    /// NanoDoc mode: selected `main_type` filter (`None` = all).
    pub selected_types: Option<Vec<String>>,
    /// Whether the top-bar filter popover is open.
    pub filter_open: bool,
    /// Editable `[ index ] / total` text in the diff rail.
    pub index_input: String,
    /// Editable page inputs in the left/right bottom bars.
    pub left_page_input: String,
    pub right_page_input: String,
    /// Trigger direct centering of the right drawer on `selected` (Web SDK 0.2.19).
    pub scroll_drawer_to_selected: bool,
    /// Filtered list index currently being centered in the right drawer.
    pub drawer_scroll_target: Option<usize>,
    pub was_drawer_open: bool,
    /// Whether the cloud result came from the disk cache.
    pub is_nanodoc_cache: bool,
    /// Document edit generations captured when this comparison was produced.
    pub old_generation: u64,
    pub new_generation: u64,
}

/// Whether either compared document changed after the current comparison snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CompareFreshness {
    pub stale: bool,
    pub dirty_for_cloud: bool,
}

/// View context passed into the Compare right panel.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ComparePanelCtx<'a> {
    pub id: DocId,
    pub host: Option<DocId>,
    pub host_name: Option<&'a str>,
    pub freshness: CompareFreshness,
    pub pending: bool,
}

impl CompareState {
    pub fn new(old: DocId, new: DocId, outcome: CompareOutcome, side_by_side: bool, is_nanodoc_cache: bool) -> Self {
        Self {
            old,
            new,
            outcome,
            selected: None,
            side_by_side,
            split_ratio: 0.5,
            sync_scroll: false,
            side_by_side_old_zoom: None,
            side_by_side_zoom: None,
            new_file_only_zoom: None,
            pre_compare_old_zoom: None,
            pre_compare_new_zoom: None,
            anchor_jump_frames: 0,
            align_after_jump: false,
            rail_driven_frames: 0,
            prev_rail_scroll: 0.0,
            prev_old_scroll: 0.0,
            prev_pane_heights: [0.0, 0.0],
            split_drag_active: false,
            leader: 1,
            prev_scroll: [egui::Vec2::ZERO; 2],
            prev_zoom: [(crate::canvas::Fit::Width, 1.0); 2],
            leader_anim: LeaderAnimState::default(),
            drawer_heights: Vec::new(),
            drawer_last_width: 0.0,
            drawer_scroll_y: 0.0,
            show_text: true,
            show_visual: true,
            selected_types: None,
            filter_open: false,
            index_input: "0".to_owned(),
            left_page_input: "1".to_owned(),
            right_page_input: "1".to_owned(),
            scroll_drawer_to_selected: false,
            drawer_scroll_target: None,
            was_drawer_open: false,
            is_nanodoc_cache,
            old_generation: 0,
            new_generation: 0,
        }
    }

    pub fn with_generations(mut self, old_generation: u64, new_generation: u64) -> Self {
        self.old_generation = old_generation;
        self.new_generation = new_generation;
        self
    }

    pub fn is_stale(&self, old_generation: Option<u64>, new_generation: Option<u64>) -> bool {
        old_generation.is_some_and(|g| g != self.old_generation) || new_generation.is_some_and(|g| g != self.new_generation)
    }

    pub fn item_count(&self) -> usize {
        match &self.outcome {
            CompareOutcome::Local { comparison, .. } => comparison.changes.len(),
            CompareOutcome::NanoDoc(nd) => nd.items.len(),
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        match &self.outcome {
            CompareOutcome::Local { comparison, .. } => {
                if self.show_text {
                    (0..comparison.changes.len()).collect()
                } else {
                    Vec::new()
                }
            }
            CompareOutcome::NanoDoc(nd) => nd
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| match &self.selected_types {
                    Some(types) => types.contains(&item.main_type),
                    None => true,
                })
                .map(|(idx, _)| idx)
                .collect(),
        }
    }
}

/// Actions emitted by the Compare drawer, top bar, or diff rail.
pub enum PanelAction {
    Select(usize),
    SelectFromRail(usize),
    Mark,
    Report,
    Recompare,
    Clear,
    FocusHost,
    SideBySide(bool),
    SyncScroll(bool),
    Show { text: bool, visual: bool },
    FilterTypes(Option<Vec<String>>),
}

pub fn colour(kind: Kind) -> Color32 {
    rgb_to_color32(nanopdf_engine::compare::colour(kind))
}

fn rgb_to_color32(rgb: [f64; 3]) -> Color32 {
    Color32::from_rgb((rgb[0] * 255.0) as u8, (rgb[1] * 255.0) as u8, (rgb[2] * 255.0) as u8)
}

pub(super) fn restore_view_zoom(view: &mut crate::canvas::DocView, fit: crate::canvas::Fit, zoom: f32) {
    match fit {
        crate::canvas::Fit::None => view.set_zoom(zoom),
        other => {
            if view.fit != other {
                view.set_fit(other);
            }
        }
    }
}

pub(crate) fn body(ui: &mut egui::Ui, app: &mut NanoPdfApp, t: &Tokens) -> (bool, bool) {
    dialog::body(ui, app, t)
}

pub(crate) fn panel(ui: &mut egui::Ui, t: &Tokens, state: &mut Option<CompareState>, ctx: ComparePanelCtx<'_>) -> Option<PanelAction> {
    panel::panel(ui, t, state, ctx)
}

pub(crate) fn compare_area(app: &mut NanoPdfApp, ws: CompareWorkspace, ui: &mut egui::Ui) {
    rail::compare_area(app, ws, ui);
}

pub(crate) fn status_banner(app: &mut NanoPdfApp, view_idx: usize, ui: &mut egui::Ui) {
    rail::status_banner(app, view_idx, ui);
}

pub(crate) fn side_page_bar_update(
    app: &mut NanoPdfApp,
    slot: crate::canvas::ViewSlot,
    is_left: bool,
    file_name: &str,
    footer: Rect,
    ui: &mut egui::Ui,
    t: &Tokens,
) {
    let Some(view_id) = app.view(slot).map(|v| v.id) else { return };
    let total = app.session.get(view_id).map_or(1, |d| d.info.pages.len().max(1));
    let current_one = app.view(slot).map_or(1, |v| v.current.saturating_add(1).min(total));
    let input_id = egui::Id::unique(("compare-footer-page", is_left, view_id.0));
    let focused = ui.memory(|m| m.has_focus(input_id));

    ui.painter().rect_filled(footer, 0.0, t.panel);
    ui.painter().hline(footer.x_range(), footer.top(), Stroke::new(1.0, t.border));

    let Some(cmp) = app.active_compare_mut() else { return };
    let buf = if is_left { &mut cmp.left_page_input } else { &mut cmp.right_page_input };
    if !focused {
        *buf = current_one.to_string();
    }

    let mut jump_to: Option<usize> = None;
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(footer).id_salt(("compare-footer-ui", is_left, view_id.0)));
    bar.set_clip_rect(footer);
    bar.horizontal(|ui| {
        ui.add_space(8.0);
        ui.add(egui::Label::new(egui::RichText::new(file_name).small().color(t.text_muted)).truncate());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(format!("/ {total}")).small().color(t.text_muted));
            let resp = ui
                .add_sized(vec2(36.0, 18.0), egui::TextEdit::singleline(buf).id(input_id).align(egui::Align2::CENTER_CENTER))
                .accessible_name(format!("{}: {file_name}", tl!("Current page")));
            if resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && let Ok(p) = buf.trim().parse::<usize>()
                && p >= 1
                && p <= total
            {
                jump_to = Some(p - 1);
            }
        });
    });

    if let Some(page) = jump_to
        && let Some(view) = app.view_mut(slot)
    {
        view.go_to_page(page);
    }
}

impl NanoPdfApp {
    pub fn compare_session_for_host(&self, host_id: DocId) -> Option<&CompareSession> {
        self.compare_sessions.iter().find(|s| s.host_id == host_id)
    }

    pub fn compare_session_for_host_mut(&mut self, host_id: DocId) -> Option<&mut CompareSession> {
        self.compare_sessions.iter_mut().find(|s| s.host_id == host_id)
    }

    pub fn compare_session_for_doc(&self, id: DocId) -> Option<&CompareSession> {
        self.compare_sessions.iter().find(|s| s.host_id == id).or_else(|| self.compare_sessions.iter().find(|s| s.involves(id)))
    }

    pub fn active_compare_session(&self) -> Option<&CompareSession> {
        self.active_ids().and_then(|(_, id)| self.compare_session_for_host(id))
    }

    pub fn active_compare_session_mut(&mut self) -> Option<&mut CompareSession> {
        let id = self.active_ids().map(|(_, id)| id)?;
        self.compare_session_for_host_mut(id)
    }

    pub fn active_compare(&self) -> Option<&CompareState> {
        self.active_compare_session().and_then(|s| s.state.as_ref())
    }

    pub fn active_compare_mut(&mut self) -> Option<&mut CompareState> {
        self.active_compare_session_mut().and_then(|s| s.state.as_mut())
    }

    pub fn compare_for(&self, host_id: DocId) -> Option<&CompareState> {
        self.compare_session_for_host(host_id).and_then(|s| s.state.as_ref())
    }

    pub fn compare_for_mut(&mut self, host_id: DocId) -> Option<&mut CompareState> {
        self.compare_session_for_host_mut(host_id).and_then(|s| s.state.as_mut())
    }

    /// Install a `CompareState` directly for `state.new` as host (primarily used by tests).
    pub fn set_compare_state(&mut self, state: CompareState) {
        let host_id = state.new;
        let old_id = state.old;
        let new_id = state.new;
        let nanodoc_enabled = matches!(state.outcome, CompareOutcome::NanoDoc(_));
        let conflicting: Vec<DocId> = self
            .compare_sessions
            .iter()
            .filter(|s| s.host_id != host_id && (s.involves(old_id) || s.involves(new_id) || s.involves(host_id)))
            .map(|s| s.host_id)
            .collect();
        for ch in conflicting {
            self.clear_compare_session(ch);
        }
        if let Some(session) = self.compare_session_for_host_mut(host_id) {
            session.old_id = old_id;
            session.new_id = new_id;
            session.nanodoc_enabled = nanodoc_enabled;
            session.state = Some(state);
        } else {
            let mut session = CompareSession::new(host_id, old_id, new_id);
            session.nanodoc_enabled = nanodoc_enabled;
            session.state = Some(state);
            self.compare_sessions.push(session);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_pending_compare(&mut self, pending: PendingCompare) {
        let host_id =
            self.compare_sessions.iter().find(|s| s.involves(pending.old_id) && s.involves(pending.new_id)).map_or(pending.new_id, |s| s.host_id);
        let conflicting: Vec<DocId> = self
            .compare_sessions
            .iter()
            .filter(|s| s.host_id != host_id && (s.involves(pending.old_id) || s.involves(pending.new_id) || s.involves(host_id)))
            .map(|s| s.host_id)
            .collect();
        for ch in conflicting {
            self.clear_compare_session(ch);
        }
        if let Some(session) = self.compare_session_for_host_mut(host_id) {
            session.old_id = pending.old_id;
            session.new_id = pending.new_id;
            session.nanodoc_enabled = true;
            session.pending = Some(pending);
        } else {
            let mut session = CompareSession::new(host_id, pending.old_id, pending.new_id);
            session.nanodoc_enabled = true;
            session.pending = Some(pending);
            self.compare_sessions.push(session);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_compare_error(&mut self, error: CompareError) {
        let host_id = self.compare_sessions.iter().find(|s| s.involves(error.old) && s.involves(error.new)).map_or(error.new, |s| s.host_id);
        if let Some(session) = self.compare_session_for_host_mut(host_id) {
            session.nanodoc_enabled = true;
            session.error = Some(error);
        } else {
            let mut session = CompareSession::new(host_id, error.old, error.new);
            session.nanodoc_enabled = true;
            session.error = Some(error);
            self.compare_sessions.push(session);
        }
    }

    pub(crate) fn sync_compare_right_panel(&mut self) {
        let current_doc = self.active_ids().map(|(_, id)| id);
        if current_doc == self.compare_panel_tab {
            return;
        }
        let prev_doc = self.compare_panel_tab;
        let prev_host = prev_doc.and_then(|id| self.compare_session_for_doc(id)).map(|s| s.host_id);
        let next_host = current_doc.and_then(|id| self.compare_session_for_doc(id)).map(|s| s.host_id);
        if prev_host != next_host
            && let Some(ph) = prev_host
        {
            let drawer_open = self.right == Some(crate::RightPanel::Compare);
            if let Some(prev_sess) = self.compare_session_for_host_mut(ph) {
                prev_sess.drawer_open = drawer_open;
            }
        }
        if let Some(nh) = next_host {
            if prev_host != Some(nh) {
                let open = self.compare_session_for_host(nh).is_some_and(|s| s.drawer_open);
                if open {
                    self.right = Some(crate::RightPanel::Compare);
                } else if self.right == Some(crate::RightPanel::Compare) {
                    self.right = None;
                }
            }
        } else if self.right == Some(crate::RightPanel::Compare) {
            self.right = None;
        }
        self.compare_panel_tab = current_doc;
    }

    pub(crate) fn compare_freshness(&self) -> CompareFreshness {
        let Some((_, active_id)) = self.active_ids() else {
            return CompareFreshness::default();
        };
        self.compare_freshness_for(active_id)
    }

    pub(crate) fn compare_freshness_for(&self, host_id: DocId) -> CompareFreshness {
        let Some(s) = self.compare_for(host_id) else {
            return CompareFreshness::default();
        };
        let old_doc = self.session.get(s.old);
        let new_doc = self.session.get(s.new);
        let stale = s.is_stale(old_doc.map(|d| d.edit_generation()), new_doc.map(|d| d.edit_generation()));
        let cloud = self.compare_session_for_host(host_id).is_some_and(|sess| sess.nanodoc_enabled) && self.nanodoc_signed_in_for_compare();
        let dirty_for_cloud = cloud && (old_doc.is_some_and(|d| d.dirty) || new_doc.is_some_and(|d| d.dirty));
        CompareFreshness { stale, dirty_for_cloud }
    }

    /// Set gaps for the active document and both visible comparison panes, leaving other tabs alone.
    pub(crate) fn set_active_page_gaps(&mut self, show: bool) {
        let Some((index, id)) = self.active_ids() else { return };
        let partner = side_by_side_slots(self, index).map(|(old, _)| old);
        for view in &mut self.views {
            if view.id == id {
                view.set_page_gaps(show);
            }
        }
        if let Some(slot) = partner
            && let Some(view) = self.view_mut(slot)
        {
            view.set_page_gaps(show);
        }
    }

    pub(crate) fn compare_action(&mut self, a: PanelAction) {
        let Some(active_id) = self.active_ids().map(|(_, id)| id) else { return };
        let Some((host_id, old, new)) = self.compare_session_for_doc(active_id).map(|s| {
            let (old, new) = s.state.as_ref().map_or((s.old_id, s.new_id), |st| (st.old, st.new));
            (s.host_id, old, new)
        }) else {
            return;
        };
        let old_slot = self.view_slot_for(old);
        let new_slot = self.view_slot_for(new);
        match a {
            PanelAction::Select(i) | PanelAction::SelectFromRail(i) => self.compare_select(host_id, i, old, new, old_slot, new_slot),
            PanelAction::SideBySide(on) => self.compare_side_by_side(host_id, on, old_slot, new_slot),
            PanelAction::SyncScroll(on) => {
                let old_scroll = old_slot.and_then(|os| self.view(os)).map_or(egui::Vec2::ZERO, |v| v.last_scroll);
                let new_scroll = new_slot.and_then(|ns| self.view(ns)).map_or(egui::Vec2::ZERO, |v| v.last_scroll);
                if let Some(s) = self.compare_for_mut(host_id) {
                    s.sync_scroll = on;
                    s.prev_scroll = [old_scroll, new_scroll];
                }
            }
            PanelAction::Show { text, visual } => {
                if let Some(s) = self.compare_for_mut(host_id) {
                    s.show_text = text;
                    s.show_visual = visual;
                }
                self.shade_compare_for(host_id);
            }
            PanelAction::FilterTypes(types) => {
                let Some(s) = self.compare_for_mut(host_id) else { return };
                s.selected_types = types;
                s.drawer_heights.clear();
                s.drawer_scroll_target = None;
                let filtered = s.filtered_indices();
                let keep_selected = s.selected.is_some_and(|sel| filtered.contains(&sel));
                if !keep_selected {
                    if let Some(&first) = filtered.first() {
                        self.compare_action(PanelAction::Select(first));
                        if let Some(cmp) = self.compare_for_mut(host_id) {
                            cmp.scroll_drawer_to_selected = true;
                        }
                        return;
                    }
                    s.selected = None;
                    s.leader_anim.clear();
                } else {
                    s.scroll_drawer_to_selected = true;
                }
                self.shade_compare_for(host_id);
            }
            PanelAction::Mark => self.compare_mark(host_id, old, new, new_slot),
            PanelAction::Report => {
                let Some(s) = self.compare_for(host_id) else { return };
                let res = match &s.outcome {
                    CompareOutcome::Local { .. } => self.session.compare_report(old, new),
                    CompareOutcome::NanoDoc(nd) => {
                        let nd = nd.clone();
                        self.session.compare_nanodoc_report(old, new, &nd, rail::is_zh())
                    }
                };
                match res {
                    Ok(bytes) => {
                        if let Err(e) = self.open_bytes("Compare Report.pdf", None, bytes.to_vec()) {
                            self.notify_error(e);
                        }
                    }
                    Err(e) => self.notify_error(e),
                }
            }
            PanelAction::Recompare => self.recompare_pair_for(host_id, old, new),
            PanelAction::FocusHost => {
                if let Some(hi) = self.views.iter().position(|v| v.id == host_id) {
                    self.active = Some(hi);
                }
            }
            PanelAction::Clear => self.clear_compare_session(host_id),
        }
    }

    fn compare_select(
        &mut self,
        host_id: DocId,
        i: usize,
        old: DocId,
        new: DocId,
        old_slot: Option<crate::canvas::ViewSlot>,
        new_slot: Option<crate::canvas::ViewSlot>,
    ) {
        let Some(s) = self.compare_for_mut(host_id) else { return };
        // If an external jump selects a filtered-out item, restore all types.
        if let CompareOutcome::NanoDoc(nd) = &s.outcome
            && let Some(item) = nd.items.get(i)
            && s.selected_types.as_ref().is_some_and(|types| !types.contains(&item.main_type))
        {
            s.selected_types = None;
        }
        s.selected = Some(i);
        s.anchor_jump_frames = 2;
        s.align_after_jump = true;
        s.scroll_drawer_to_selected = true;
        let (is_local, old_target, new_target) = match &s.outcome {
            CompareOutcome::Local { comparison, .. } => {
                let Some(ch) = comparison.changes.get(i) else { return };
                let old_t = ch.old.rects.first().copied().or(ch.old.near).map(|r| (ch.old.page, r));
                let new_t = ch.new.rects.first().copied().or(ch.new.near).map(|r| (ch.new.page, r));
                (true, old_t, new_t)
            }
            CompareOutcome::NanoDoc(nd) => {
                let Some(item) = nd.items.get(i) else { return };
                (false, side_union_target(&item.left), side_union_target(&item.right))
            }
        };
        self.shade_compare_for(host_id);
        for (doc_id, slot_opt, target) in [(new, new_slot, new_target), (old, old_slot, old_target)] {
            let Some(slot) = slot_opt else { continue };
            let info = self.session.get(doc_id).map(|d| d.info.clone());
            let Some(view) = self.view_mut(slot) else { continue };
            if let Some((page, rect)) = target {
                let rect32 = rect.map(|x| x as f32);
                if let Some(info) = info.as_ref() {
                    view.reveal_rect(page, rect32, info);
                } else {
                    view.go_to_page(page);
                }
                view.flash = is_local.then_some((page, rect32, 0.0));
            } else {
                view.flash = None;
            }
        }
    }

    fn compare_side_by_side(
        &mut self,
        host_id: DocId,
        on: bool,
        old_slot: Option<crate::canvas::ViewSlot>,
        new_slot: Option<crate::canvas::ViewSlot>,
    ) {
        if self.compare_for(host_id).is_none_or(|s| s.side_by_side == on) {
            return;
        }
        let cur_view = new_slot.and_then(|ns| self.view(ns)).map(|v| (v.fit, v.zoom));
        let old_cur = old_slot.and_then(|os| self.view(os)).map(|v| (v.fit, v.zoom));
        let Some(s) = self.compare_for_mut(host_id) else { return };
        if on {
            if let Some(cv) = cur_view {
                s.new_file_only_zoom = Some(cv);
            }
            let (target_fit, target_zoom) = s.side_by_side_zoom.unwrap_or((crate::canvas::Fit::Width, 1.0));
            let (old_fit, old_zoom) = s.side_by_side_old_zoom.unwrap_or((crate::canvas::Fit::Width, 1.0));
            s.side_by_side = true;
            s.leader = 1;
            if let Some(ns) = new_slot
                && let Some(nv) = self.view_mut(ns)
            {
                restore_view_zoom(nv, target_fit, target_zoom);
            }
            if let Some(os) = old_slot
                && let Some(ov) = self.view_mut(os)
            {
                restore_view_zoom(ov, old_fit, old_zoom);
            }
            if let (Some(os), Some(ns)) = (old_slot, new_slot) {
                let old_zoom = self.view(os).map(|ov| (ov.fit, ov.zoom));
                let new_zoom = self.view(ns).map(|nv| (nv.fit, nv.zoom));
                if let (Some(oz), Some(nz), Some(s)) = (old_zoom, new_zoom, self.compare_for_mut(host_id)) {
                    s.prev_zoom = [oz, nz];
                }
            }
        } else {
            if let Some(cv) = cur_view {
                s.side_by_side_zoom = Some(cv);
            }
            s.side_by_side_old_zoom = old_cur;
            let next_nf = s.new_file_only_zoom;
            s.side_by_side = false;
            s.leader = 1;
            s.leader_anim.clear();
            if let Some((target_fit, target_zoom)) = next_nf
                && let Some(ns) = new_slot
                && let Some(nv) = self.view_mut(ns)
            {
                restore_view_zoom(nv, target_fit, target_zoom);
            }
        }
    }

    fn compare_mark(&mut self, host_id: DocId, old: DocId, new: DocId, new_slot: Option<crate::canvas::ViewSlot>) {
        let Some(s) = self.compare_for(host_id) else { return };
        let res = match &s.outcome {
            CompareOutcome::Local { .. } => self.session.mark_differences(old, new),
            CompareOutcome::NanoDoc(nd) => {
                let nd = nd.clone();
                self.session.mark_nanodoc_differences(new, &nd, rail::is_zh())
            }
        };
        match res {
            Ok(n) => {
                if let Some(d) = self.session.get(new) {
                    let info = d.info.clone();
                    let new_gen = d.edit_generation();
                    if let Some(cmp) = self.compare_for_mut(host_id) {
                        cmp.new_generation = new_gen;
                    }
                    let promoted = self
                        .compare_session_for_host_mut(host_id)
                        .and_then(|sess| sess.companion.as_ref().is_some_and(|c| c.doc_id == new).then(|| sess.companion.take()).flatten());
                    if let Some(mut comp) = promoted {
                        comp.view.nanodoc_enabled = self.nanodoc_auto_enable && self.nanodoc_settings.is_enabled();
                        comp.view.document_changed(&info);
                        self.views.push(comp.view);
                    } else if let Some(ns) = new_slot
                        && let Some(nv) = self.view_mut(ns)
                    {
                        nv.document_changed(&info);
                    }
                }
                self.shade_compare_for(host_id);
                self.notify(if n == 1 {
                    tl!("Added 1 comment").to_string()
                } else {
                    crate::i18n::fmt(tl!("Added {n} comments"), &[("n", &n.to_string())])
                });
            }
            Err(e) => self.notify_error(e),
        }
    }

    /// Clear active comparison results, overlays, and restored pre-compare zooms on open tabs
    /// for `host_id` without closing its companion document or removing its session.
    pub(super) fn clear_compare_results_for(&mut self, host_id: DocId) {
        let state = self.compare_session_for_host_mut(host_id).and_then(|s| s.state.take());
        if let Some(s) = state {
            let restore_new = (s.side_by_side || host_id != s.new).then_some(s.pre_compare_new_zoom).flatten();
            let restore_old = s.pre_compare_old_zoom;
            for (doc_id, restore) in [(s.new, restore_new), (s.old, restore_old)] {
                let clear_rots = self.nanodoc_document(doc_id).is_none();
                if let Some(slot) = self.view_slot_for(doc_id)
                    && let Some(view) = self.view_mut(slot)
                {
                    view.clear_compare_overlays();
                    view.flash = None;
                    if let Some((fit, zoom)) = restore {
                        restore_view_zoom(view, fit, zoom);
                    }
                    if clear_rots {
                        view.set_nanodoc_rotations(Default::default());
                    }
                }
            }
        }
    }

    /// Exit one comparison session completely: cancel its pending cloud compare, clear overlays,
    /// restore pre-compare zooms on its open tabs, close its companion document, and close the
    /// Compare right panel if it belongs to this session.
    pub(crate) fn clear_compare_session(&mut self, host_id: DocId) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.cancel_pending_compare_for(host_id);
            if let Some(sess) = self.compare_session_for_host_mut(host_id) {
                sess.error = None;
            }
        }
        self.clear_compare_results_for(host_id);
        let Some(pos) = self.compare_sessions.iter().position(|s| s.host_id == host_id) else {
            return;
        };
        let session = self.compare_sessions.remove(pos);
        let touches_active = self.active_ids().is_some_and(|(_, active)| active == host_id || session.involves(active));
        if let Some(comp) = session.companion {
            if self.compare_old == Some(comp.doc_id) {
                self.compare_old = None;
            }
            self.session.close(comp.doc_id);
        }
        if touches_active && self.right == Some(crate::RightPanel::Compare) {
            self.right = None;
        }
    }

    /// Shade the comparison for `host_id` on both the old and new views with the active filter.
    pub(crate) fn shade_compare_for(&mut self, host_id: DocId) {
        let Some(s) = self.compare_for(host_id) else { return };
        let old = s.old;
        let new = s.new;
        let old_ov = shading(s, true);
        let new_ov = shading(s, false);
        if let Some(ns) = self.view_slot_for(new)
            && let Some(v) = self.view_mut(ns)
        {
            v.compare_blocks = new_ov.blocks;
            v.compare_marks = new_ov.marks;
            v.compare_anchor_lines = new_ov.anchor_lines;
        }
        if let Some(os) = self.view_slot_for(old)
            && let Some(v) = self.view_mut(os)
        {
            v.compare_blocks = old_ov.blocks;
            v.compare_marks = old_ov.marks;
            v.compare_anchor_lines = old_ov.anchor_lines;
        }
    }
}

struct ShadingOverlays {
    blocks: Vec<(usize, [f32; 4], Color32)>,
    marks: Vec<(usize, [f32; 4], Color32)>,
    anchor_lines: Vec<(usize, [f32; 4], Color32)>,
}

fn shading(s: &CompareState, old: bool) -> ShadingOverlays {
    let mut blocks = Vec::new();
    let mut marks = Vec::new();
    let mut anchor_lines = Vec::new();

    match &s.outcome {
        CompareOutcome::Local { comparison, visual } => {
            let overlaps = |p: usize, r: [f32; 4], list: &[(usize, [f32; 4], Color32)]| {
                list.iter().any(|(mp, m, _)| *mp == p && m[0] <= r[2] && r[0] <= m[2] && m[1] <= r[3] && r[1] <= m[3])
            };
            let mut text = Vec::new();
            for ch in comparison.changes.iter().filter(|ch| !(old && ch.kind == Kind::Inserted)) {
                let side = if old { &ch.old } else { &ch.new };
                text.extend(side.rects.iter().map(|r| (side.page, r.map(|v| v as f32), colour(ch.kind))));
            }
            let mut vis = Vec::new();
            for (p, r) in visual {
                let r = r.map(|v| v as f32);
                if !(overlaps(*p, r, &text) || old && overlaps(*p, r, &vis)) {
                    vis.push((*p, r, VISUAL));
                }
            }
            if s.show_text {
                marks.extend(text);
            }
            if s.show_visual {
                marks.extend(vis);
            }
        }
        CompareOutcome::NanoDoc(nd) => {
            if let Some(sel) = s.selected
                && s.filtered_indices().contains(&sel)
                && let Some(item) = nd.items.get(sel)
                && item.category != DiffCategory::Equal
            {
                // Web SDK style.css: uniform block fill `#e6492d1a`, character highlight `#f003`, anchor `#f3a496a6`.
                let block_color = Color32::from_rgb(0xE6, 0x49, 0x2D);
                let mark_color = Color32::from_rgb(0xFF, 0x00, 0x00);
                let anchor_color = Color32::from_rgb(0xF3, 0xA4, 0x96);
                let side = if old { &item.left } else { &item.right };
                for b in &side.block_boxes {
                    blocks.push((b.page, b.rect.map(|v| v as f32), block_color));
                }
                if !side.span_boxes.is_empty() {
                    for sp in &side.span_boxes {
                        marks.push((sp.page, sp.rect.map(|v| v as f32), mark_color));
                    }
                } else {
                    for ab in &side.anchor_boxes {
                        anchor_lines.push((ab.page, ab.rect.map(|v| v as f32), anchor_color));
                    }
                }
            }
        }
    }

    ShadingOverlays { blocks, marks, anchor_lines }
}

/// Union bounding box on the primary page of `side`, matching Web's `getRegionsRect` target.
pub(crate) fn side_union_target(side: &nanopdf_engine::compare::ResolvedSide) -> Option<(usize, [f64; 4])> {
    let list = if !side.span_boxes.is_empty() {
        &side.span_boxes
    } else if !side.block_boxes.is_empty() {
        &side.block_boxes
    } else {
        &side.anchor_boxes
    };
    let first = list.first()?;
    let page = first.page;
    let mut u = first.rect;
    for b in list.iter().skip(1) {
        if b.page == page {
            u[0] = u[0].min(b.rect[0]);
            u[1] = u[1].min(b.rect[1]);
            u[2] = u[2].max(b.rect[2]);
            u[3] = u[3].max(b.rect[3]);
        }
    }
    Some((page, u))
}

/// Index of the comparison session in `app.compare_sessions` relevant to `id`
/// (preferring a session hosted by `id`, then any session `id` participates in).
pub(crate) fn session_index_for_doc(app: &NanoPdfApp, id: DocId) -> Option<usize> {
    app.compare_sessions.iter().position(|s| s.host_id == id).or_else(|| app.compare_sessions.iter().position(|s| s.involves(id)))
}

/// The two halves of a side-by-side comparison, as `(old_slot, new_slot)`, when `index` is
/// the host tab of a side-by-side comparison (or pending cloud compare) and both sides exist.
pub(crate) fn side_by_side_slots(app: &NanoPdfApp, index: usize) -> Option<(crate::canvas::ViewSlot, crate::canvas::ViewSlot)> {
    let host_view = app.views.get(index)?;
    let session = app.compare_session_for_host(host_view.id)?;
    if let Some(c) = session.state.as_ref().filter(|c| c.side_by_side) {
        let old = app.view_slot_for(c.old)?;
        let new = app.view_slot_for(c.new)?;
        return (old != new).then_some((old, new));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(pending) = session.pending.as_ref() {
        let old = app.view_slot_for(pending.old_id)?;
        let new = app.view_slot_for(pending.new_id)?;
        return (old != new).then_some((old, new));
    }
    None
}

/// Active comparison workspace for host tab `index`.
pub(crate) fn compare_workspace(app: &NanoPdfApp, index: usize) -> Option<CompareWorkspace> {
    if let Some((left, right)) = side_by_side_slots(app, index) {
        return Some(CompareWorkspace { left: Some(left), right });
    }
    let view = app.views.get(index)?;
    let session = app.compare_session_for_host(view.id)?;
    let c = session.state.as_ref()?;
    let right = app.view_slot_for(c.new)?;
    Some(CompareWorkspace { left: None, right })
}

/// All view slots actively displayed by the comparison workspace when tab `index` is active.
pub(crate) fn visible_compare_slots(app: &NanoPdfApp, index: usize) -> Vec<crate::canvas::ViewSlot> {
    match compare_workspace(app, index) {
        Some(ws) => ws.left.into_iter().chain(std::iter::once(ws.right)).collect(),
        None => Vec::new(),
    }
}

/// The non-tab companion view slot actively displayed for tab `index`, if any.
pub(crate) fn visible_companion_slot(app: &NanoPdfApp, index: usize) -> Option<crate::canvas::ViewSlot> {
    visible_compare_slots(app, index).into_iter().find(|s| matches!(s, crate::canvas::ViewSlot::CompareCompanion(_)))
}

/// Whether `slot` is currently shown inside the active two-pane side-by-side comparison workspace.
pub(crate) fn is_side_by_side_half_slot(app: &NanoPdfApp, slot: crate::canvas::ViewSlot) -> bool {
    let Some(active) = app.active else { return false };
    let Some((left, right)) = side_by_side_slots(app, active) else { return false };
    slot == left || slot == right
}
