//! Compare Files dialog: dual-side tab/disk file selection, swap, and NanoDoc cloud toggle.

use std::path::PathBuf;

use egui::{Align, Layout};
use nanopdf_engine::DocId;

use crate::theme::{self, Tokens};
use crate::{NanoPdfApp, widgets};

/// Either an already-open tab or a local PDF path chosen with `Browse…`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompareSource {
    Tab(DocId),
    Path(PathBuf),
}

/// Persistent draft for the Compare Files dialog.
#[derive(Clone, Debug, Default)]
pub struct CompareDialogDraft {
    pub old: Option<CompareSource>,
    pub new: Option<CompareSource>,
    pub nanodoc_enabled: bool,
    pub pending_login_enable: bool,
}

impl CompareDialogDraft {
    /// Reset tab-backed selections if they point to closed tabs; seed defaults from open views.
    pub(crate) fn sync_defaults(&mut self, active_id: Option<DocId>, compare_old: Option<DocId>, open_ids: &[DocId], busy_ids: &[DocId]) {
        let tab_exists = |id: DocId| open_ids.contains(&id);

        if let Some(CompareSource::Tab(id)) = self.new
            && !tab_exists(id)
        {
            self.new = None;
        }
        let mut defaulted_new = false;
        if self.new.is_none()
            && let Some(id) = active_id
        {
            self.new = Some(CompareSource::Tab(id));
            defaulted_new = true;
        }

        if let Some(CompareSource::Tab(id)) = self.old
            && !tab_exists(id)
        {
            self.old = None;
        }
        if defaulted_new && self.old == self.new {
            self.old = None;
        }
        if let Some(id) = compare_old
            && tab_exists(id)
            && self.old.is_none()
            && self.new.as_ref() != Some(&CompareSource::Tab(id))
            && !busy_ids.contains(&id)
        {
            self.old = Some(CompareSource::Tab(id));
        }
        if self.old.is_none() {
            let new_tab = match &self.new {
                Some(CompareSource::Tab(id)) => Some(*id),
                _ => None,
            };
            if open_ids.len() == 2
                && let Some(&other) = open_ids.iter().find(|&&id| Some(id) != new_tab && !busy_ids.contains(&id))
            {
                self.old = Some(CompareSource::Tab(other));
            }
        }
    }
}

impl NanoPdfApp {
    fn compare_source_matches_doc(&self, source: Option<&CompareSource>, doc_id: DocId) -> bool {
        match source {
            Some(CompareSource::Tab(id)) => *id == doc_id,
            Some(CompareSource::Path(path)) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let path_str = path.to_string_lossy();
                    self.session.get(doc_id).and_then(|d| d.path.as_deref()).is_some_and(|p| crate::same_file(p, &path_str))
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = path;
                    false
                }
            }
            None => false,
        }
    }

    /// Open the Compare Files dialog, resetting stale file selections from an earlier comparison
    /// when the user invokes compare from a different document.
    pub(crate) fn open_compare_dialog(&mut self) {
        self.compare_draft.nanodoc_enabled = true;
        if let Some((_, active_id)) = self.active_ids() {
            let had_draft = self.compare_draft.old.is_some() || self.compare_draft.new.is_some();
            let active_in_draft = self.compare_source_matches_doc(self.compare_draft.old.as_ref(), active_id)
                || self.compare_source_matches_doc(self.compare_draft.new.as_ref(), active_id);
            if had_draft && !active_in_draft {
                self.compare_draft.old = None;
                self.compare_draft.new = Some(CompareSource::Tab(active_id));
                self.compare_old = None;
            }
        }
        self.dialog = Some(crate::Dialog::CompareFiles);
    }
}

pub(crate) fn sync_compare_draft(app: &mut NanoPdfApp) {
    let active_id = app.active_ids().map(|(_, id)| id);
    let open_ids: Vec<DocId> = app.views.iter().filter(|v| app.session.get(v.id).is_some()).map(|v| v.id).collect();
    let busy_ids: Vec<DocId> = open_ids.iter().copied().filter(|&id| active_id != Some(id) && app.compare_session_for_doc(id).is_some()).collect();
    app.compare_draft.sync_defaults(active_id, app.compare_old, &open_ids, &busy_ids);
}

fn source_label(app: &NanoPdfApp, source: Option<&CompareSource>, empty: &str) -> String {
    match source {
        Some(CompareSource::Tab(id)) => app.session.get(*id).map(|d| d.name.clone()).unwrap_or_else(|| empty.to_owned()),
        Some(CompareSource::Path(path)) => {
            path.file_name().and_then(|n| n.to_str()).map(str::to_owned).unwrap_or_else(|| path.to_string_lossy().into_owned())
        }
        None => empty.to_owned(),
    }
}

fn preflight_cloud_error(app: &NanoPdfApp, source: Option<&CompareSource>) -> Option<String> {
    let Some(CompareSource::Tab(id)) = source else {
        return None;
    };
    let doc = app.session.get(*id)?;
    if doc.dirty {
        return Some(crate::i18n::fmt(tl!("Save \"{name}\" before sending it to NanoDoc, or use local comparison."), &[("name", &doc.name)]));
    }
    if doc.security_summary().is_some() || doc.xfa.is_some() {
        return Some(crate::i18n::fmt(tl!("\"{name}\" is encrypted or dynamic XFA and cannot be uploaded to NanoDoc."), &[("name", &doc.name)]));
    }
    if doc.check_copying().is_err() {
        return Some(crate::i18n::fmt(tl!("\"{name}\" does not permit copying text."), &[("name", &doc.name)]));
    }
    None
}

fn browse_pdf(app: &mut NanoPdfApp, is_old: bool) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dialog = rfd::AsyncFileDialog::new().add_filter("PDF", &["pdf"]);
        app.ask_or_focus(crate::pickers::Ask::File(dialog), None, move |app, paths| {
            if let Some(path) = paths.into_iter().next() {
                if is_old {
                    app.compare_draft.old = Some(CompareSource::Path(path));
                } else {
                    app.compare_draft.new = Some(CompareSource::Path(path));
                }
            }
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, is_old);
    }
}

/// Non-interactive, always-lit NanoDoc badge used as the feature introduction in the Compare Files dialog.
fn nanodoc_intro_badge(ui: &mut egui::Ui, t: &Tokens) {
    let size = 32.0;
    let icon_size = 22.0;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    ui.painter().rect_filled(rect, t.radius, t.accent_soft);
    ui.painter().rect_stroke(rect.shrink(0.5), t.radius, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    crate::brand::image(icon_size).paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(icon_size)));
}

pub(crate) fn nanodoc_compare_switch(ui: &mut egui::Ui, app: &mut NanoPdfApp, t: &Tokens) {
    let signed_in = app.nanodoc_signed_in_for_compare();
    let enabled = signed_in && app.active_compare_session().is_some_and(|s| s.nanodoc_enabled);
    let tip = if !signed_in {
        tl!("NanoDoc: sign in for cloud semantic comparison")
    } else if enabled {
        tl!("NanoDoc cloud comparison is on (click to switch to local)")
    } else {
        tl!("NanoDoc cloud comparison is off (click to enable)")
    };

    let size = 26.0;
    let icon_size = 18.0;
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
    let press = theme::Press::track(ui, &response);
    press.wash(ui, rect, t.radius, enabled);
    if enabled {
        ui.painter().rect_stroke(rect.shrink(0.5), t.radius, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    crate::brand::image(icon_size).paint_at(ui, egui::Rect::from_center_size(rect.center() + press.offset(), egui::Vec2::splat(icon_size)));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let active_session = app.active_compare_session();
        let badge = if active_session.is_some_and(|s| s.error.is_some()) {
            Some(("triangle-alert", ui.visuals().error_fg_color))
        } else if active_session.is_some_and(|s| s.pending.is_some()) {
            Some(("clock", t.accent))
        } else {
            None
        };
        if let Some((icon, color)) = badge {
            let bsize = 10.0;
            let badge_rect = egui::Rect::from_center_size(rect.right_top() + egui::vec2(-4.0, 4.0), egui::Vec2::splat(bsize));
            ui.painter().circle_filled(badge_rect.center(), bsize * 0.5 + 1.0, t.panel);
            widgets::icons::paint(ui, badge_rect, icon, bsize, color);
        }
    }
    let response = theme::hand(response).on_hover_text(tip);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, enabled, tl!("NanoDoc cloud comparison")));
    if response.clicked() {
        app.toggle_compare_nanodoc();
    }
    #[cfg(not(target_arch = "wasm32"))]
    app.nanodoc_context_menu(&response, crate::app::nanodoc_account::NanoDocContextMenu::Compare);
}

/// The Compare Files dialog: pick old and new documents (tab or disk), swap, and choose local or NanoDoc cloud mode.
pub(crate) fn body(ui: &mut egui::Ui, app: &mut NanoPdfApp, t: &Tokens) -> (bool, bool) {
    ui.label(egui::RichText::new(tl!("Compare Files")).font(theme::semibold(18.0)));
    ui.add_space(8.0);

    sync_compare_draft(app);
    let preparing = app.is_preparing_compare();
    let tabs: Vec<(DocId, String)> = app.views.iter().filter_map(|v| app.session.get(v.id).map(|d| (d.id, d.name.clone()))).collect();

    let mut browse_old = false;
    let mut browse_new = false;
    let mut swap = false;

    ui.add_enabled_ui(!preparing, |ui| {
        egui::Grid::new("compare-files").num_columns(3).spacing([10.0, 10.0]).show(ui, |ui| {
            ui.label(tl!("Old file:"));
            let old_shown = source_label(app, app.compare_draft.old.as_ref(), tl!("Select older PDF…"));
            craft_ui::ComboBox::from_id_salt("compare-old").selected_text(old_shown).width(280.0).show_ui(ui, |ui| {
                for (id, name) in &tabs {
                    let target = Some(CompareSource::Tab(*id));
                    if ui.selectable_label(app.compare_draft.old == target, name).clicked() {
                        app.compare_draft.old = target;
                        app.compare_old = Some(*id);
                    }
                }
                if let Some(CompareSource::Path(path)) = app.compare_draft.old.clone() {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("PDF");
                    let _ = ui.selectable_label(true, name);
                }
            });
            if ui.button(tl!("Browse…")).clicked() {
                browse_old = true;
            }
            ui.end_row();

            ui.label(tl!("New file:"));
            let new_shown = source_label(app, app.compare_draft.new.as_ref(), tl!("Select newer PDF…"));
            craft_ui::ComboBox::from_id_salt("compare-new").selected_text(new_shown).width(280.0).show_ui(ui, |ui| {
                for (id, name) in &tabs {
                    let target = Some(CompareSource::Tab(*id));
                    if ui.selectable_label(app.compare_draft.new == target, name).clicked() {
                        app.compare_draft.new = target;
                    }
                }
                if let Some(CompareSource::Path(path)) = app.compare_draft.new.clone() {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("PDF");
                    let _ = ui.selectable_label(true, name);
                }
            });
            if ui.button(tl!("Browse…")).clicked() {
                browse_new = true;
            }
            ui.end_row();
        });

        if browse_old {
            browse_pdf(app, true);
        }
        if browse_new {
            browse_pdf(app, false);
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(app.compare_draft.old.is_some() || app.compare_draft.new.is_some(), egui::Button::new(tl!("Swap old and new files")))
                .clicked()
            {
                swap = true;
            }
        });
    });
    if swap {
        std::mem::swap(&mut app.compare_draft.old, &mut app.compare_draft.new);
        app.compare_old = match app.compare_draft.old {
            Some(CompareSource::Tab(id)) => Some(id),
            _ => None,
        };
    }

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        nanodoc_intro_badge(ui, t);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(tl!("NanoDoc Cloud Comparison")).strong());
            ui.label(
                egui::RichText::new(tl!("Semantic paragraph, table, header/footer, and typo comparison via NanoDoc.")).small().color(t.text_muted),
            );
        });
    });

    let same_source = app.compare_draft.old.is_some() && app.compare_draft.old == app.compare_draft.new;
    let cloud_active = app.compare_draft.nanodoc_enabled && app.nanodoc_signed_in_for_compare();
    let cloud_err = if cloud_active {
        preflight_cloud_error(app, app.compare_draft.old.as_ref()).or_else(|| preflight_cloud_error(app, app.compare_draft.new.as_ref()))
    } else {
        None
    };

    if same_source {
        ui.add_space(4.0);
        ui.colored_label(ui.visuals().warn_fg_color, tl!("Choose two different files to compare."));
    } else if let Some(err) = &cloud_err {
        ui.add_space(4.0);
        ui.colored_label(ui.visuals().warn_fg_color, err);
    }

    ui.add_space(10.0);
    let can_compare = !preparing && app.compare_draft.old.is_some() && app.compare_draft.new.is_some() && !same_source && cloud_err.is_none();
    let (mut go, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled_ui(can_compare, |ui| widgets::pill_button_loading(ui, tl!("Compare"), true, preparing)).inner.clicked() {
                go = true;
            }
            if widgets::pill_button(ui, tl!("Cancel"), false).clicked() {
                cancel = true;
            }
        });
    });
    (go, cancel)
}
