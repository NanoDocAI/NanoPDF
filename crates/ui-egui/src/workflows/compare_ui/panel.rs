//! Right-hand Compare drawer with dynamic-height virtual scrolling for both Local and NanoDoc diff modes.

use egui::{CornerRadius, ScrollArea};
use nanopdf_engine::compare::{CompareOutcome, Kind};
use nanopdf_engine::nanodoc::{DiffCategory, diff_type_label};

use super::rail::{is_zh, paint_diff_badge, rail_style};
use super::{ComparePanelCtx, CompareState, PanelAction, VISUAL, colour};
use crate::theme::Tokens;
use crate::widgets;

/// The Compare right panel.
pub(crate) fn panel(ui: &mut egui::Ui, t: &Tokens, state: &mut Option<CompareState>, ctx: ComparePanelCtx<'_>) -> Option<PanelAction> {
    let ComparePanelCtx { id, host, host_name, freshness, pending } = ctx;
    let Some(s) = state.as_mut() else {
        if pending {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new(tl!("Comparing document differences…")).color(t.text_muted));
            });
        } else {
            ui.label(egui::RichText::new(tl!("Compare this file with an older version: Compare files… in All tools.")).color(t.text_muted));
        }
        return None;
    };
    let host_id = host.unwrap_or(s.new);
    if host_id != id {
        if s.old == id || s.new == id {
            let label = match host_name {
                Some(name) => crate::i18n::fmt(tl!("Currently comparing with \"{name}\"."), &[("name", name)]),
                None => tl!("Currently participating in an active comparison.").to_string(),
            };
            ui.label(egui::RichText::new(label).color(t.text_muted));
            ui.add_space(6.0);
            let mut act = None;
            ui.horizontal_wrapped(|ui| {
                if widgets::pill_button(ui, tl!("Return to compare"), true).clicked() {
                    act = Some(PanelAction::FocusHost);
                }
                if ui.button(tl!("Exit compare")).clicked() {
                    act = Some(PanelAction::Clear);
                }
            });
            return act;
        }
        ui.label(egui::RichText::new(tl!("Compare this file with an older version: Compare files… in All tools.")).color(t.text_muted));
        return None;
    }

    let mut action = None;
    let zh = is_zh();

    match &s.outcome {
        CompareOutcome::Local { comparison, visual } => {
            if comparison.identical() {
                ui.label(tl!("No differences in the text."));
            }
            ui.horizontal_wrapped(|ui| {
                for k in [Kind::Replaced, Kind::Inserted, Kind::Deleted] {
                    let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(dot, CornerRadius::same(2), colour(k));
                    ui.label(crate::i18n::fmt(tl!("{n} {kind}"), &[("n", &comparison.count(k).to_string()), ("kind", tl!(k.label()))]));
                }
                let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().rect_filled(dot, CornerRadius::same(2), VISUAL);
                ui.label(crate::i18n::fmt(tl!("{n} {kind}"), &[("n", &visual.len().to_string()), ("kind", tl!("Visual"))]));
            });
            ui.horizontal(|ui| {
                ui.label(tl!("Show:"));
                let (mut text, mut visual_on) = (s.show_text, s.show_visual);
                let text_changed = ui.add(widgets::checkbox(&mut text, tl!("Text"))).changed();
                if ui.add(widgets::checkbox(&mut visual_on, tl!("Visual"))).changed() || text_changed {
                    action = Some(PanelAction::Show { text, visual: visual_on });
                }
            });
        }
        CompareOutcome::NanoDoc(nd) => {
            let active_total = nd.items.iter().filter(|it| it.category != DiffCategory::Equal).count();
            if active_total == 0 {
                ui.label(tl!("No differences in the text."));
            }
            ui.horizontal_wrapped(|ui| {
                let summary = [
                    (DiffCategory::Replace, "Changed", egui::Color32::from_rgb(0x33, 0x73, 0xF2)),
                    (DiffCategory::Insert, "Added", egui::Color32::from_rgb(0x33, 0xBF, 0x4D)),
                    (DiffCategory::Delete, "Removed", egui::Color32::from_rgb(0xE6, 0x40, 0x40)),
                    (DiffCategory::Faulty, "Typo", egui::Color32::from_rgb(0xE5, 0x94, 0x18)),
                    (DiffCategory::Format, "Format", egui::Color32::from_rgb(0x6D, 0x5B, 0xD0)),
                ];
                for (cat, label, color) in summary {
                    let count = nd.count_by_category(cat);
                    if count > 0 || matches!(cat, DiffCategory::Replace | DiffCategory::Insert | DiffCategory::Delete) {
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        ui.painter().rect_filled(dot, CornerRadius::same(2), color);
                        ui.label(crate::i18n::fmt(tl!("{n} {kind}"), &[("n", &count.to_string()), ("kind", tl!(label))]));
                    }
                }
            });
            if s.selected_types.is_some() {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tl!("Filter active")).small().color(t.accent_text));
                    if ui.small_button(tl!("Show all")).clicked() {
                        action = Some(PanelAction::FilterTypes(None));
                    }
                });
            }
        }
    }

    ui.add_space(6.0);
    if freshness.stale {
        let notice = if freshness.dirty_for_cloud {
            tl!("Document changed — save before NanoDoc recompare.")
        } else {
            tl!("Document changed since last comparison.")
        };
        ui.colored_label(ui.visuals().warn_fg_color, egui::RichText::new(notice).small());
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        if widgets::pill_button(ui, tl!("Side by side"), s.side_by_side).clicked() {
            action = Some(PanelAction::SideBySide(true));
        }
        if widgets::pill_button(ui, tl!("New file only"), !s.side_by_side).clicked() {
            action = Some(PanelAction::SideBySide(false));
        }
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let recompare_clicked =
            if freshness.stale { widgets::pill_button(ui, tl!("Recompare"), true).clicked() } else { ui.button(tl!("Recompare")).clicked() };
        if recompare_clicked {
            action = Some(PanelAction::Recompare);
        }
        if ui.button(tl!("Mark as comments")).clicked() {
            action = Some(PanelAction::Mark);
        }
        if ui.button(tl!("Report…")).clicked() {
            action = Some(PanelAction::Report);
        }
    });
    ui.separator();

    let filtered = s.filtered_indices();
    if filtered.is_empty() {
        ui.label(egui::RichText::new(tl!("No matching differences.")).color(t.text_muted));
        return action;
    }

    let is_nanodoc = matches!(s.outcome, CompareOutcome::NanoDoc(_));
    let default_row_h = if is_nanodoc { 104.0 } else { 52.0 };
    let avail_w = ui.available_width().max(1.0);
    if s.drawer_heights.len() != filtered.len() || (avail_w - s.drawer_last_width).abs() > 4.0 {
        s.drawer_heights = vec![default_row_h; filtered.len()];
        s.drawer_last_width = avail_w;
    }
    let mut offsets = Vec::with_capacity(filtered.len() + 1);
    offsets.push(0.0_f32);
    for &h in &s.drawer_heights {
        offsets.push(offsets.last().copied().unwrap_or(0.0) + h.max(24.0));
    }
    let total_h = offsets.last().copied().unwrap_or(0.0);

    let selected_pos = s.selected.and_then(|sel| filtered.iter().position(|&idx| idx == sel));
    let drawer_avail_h = ui.available_height().max(0.0);
    let bottom_buffer = (drawer_avail_h * 0.5).max(0.0);
    let max_scroll_y = ((total_h + bottom_buffer) - drawer_avail_h).max(0.0);

    let list_rect = ui.available_rect_before_wrap();
    let pointer_wheel = ui.rect_contains_pointer(list_rect)
        && ui.input(|i| i.smooth_scroll_delta.y.abs() > 0.5 || i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })));
    let pointer_drag = ui.rect_contains_pointer(list_rect) && ui.input(|i| i.pointer.primary_down() && i.pointer.delta().length() > 1.0);
    if pointer_wheel || pointer_drag {
        s.drawer_scroll_target = None;
        s.scroll_drawer_to_selected = false;
    } else if s.scroll_drawer_to_selected {
        s.scroll_drawer_to_selected = false;
        s.drawer_scroll_target = selected_pos;
    }

    let mut scroll = ScrollArea::vertical().id_salt(("compare-drawer-list", id.0)).auto_shrink([false, false]);
    let mut reached_target = false;
    if let Some(pos) = s.drawer_scroll_target {
        if selected_pos == Some(pos) && pos < filtered.len() {
            let top = offsets.get(pos).copied().unwrap_or(0.0);
            let item_h = s.drawer_heights.get(pos).copied().unwrap_or(default_row_h);
            let view_h = drawer_avail_h.max(item_h);
            let target_y = (top - (view_h - item_h) * 0.5).clamp(0.0, max_scroll_y);
            scroll = scroll.vertical_scroll_offset(target_y);
            reached_target = true;
        } else {
            s.drawer_scroll_target = None;
        }
    }

    let mut measured: Vec<(usize, f32)> = Vec::new();
    let selected_idx = s.selected;
    let outcome = &s.outcome;

    let scroll_out = scroll.show_viewport(ui, |ui, viewport| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let start = offsets.partition_point(|&off| off <= viewport.min.y).saturating_sub(3);
        let end = (offsets.partition_point(|&off| off < viewport.max.y) + 3).min(filtered.len());

        let top_pad = offsets.get(start).copied().unwrap_or(0.0);
        if top_pad > 0.0 {
            ui.allocate_space(egui::vec2(1.0, top_pad));
        }

        for pos in start..end {
            let Some(&idx) = filtered.get(pos) else { continue };
            let selected = selected_idx == Some(idx);
            let card_h = match outcome {
                CompareOutcome::Local { comparison, .. } => {
                    let Some(ch) = comparison.changes.get(idx) else { continue };
                    let text = match ch.kind {
                        Kind::Replaced => format!("\"{}\" → \"{}\"", ch.old.text, ch.new.text),
                        Kind::Inserted => format!("+ \"{}\"", ch.new.text),
                        Kind::Deleted => format!("− \"{}\"", ch.old.text),
                    };
                    let r = ui.push_id(idx, |ui| {
                        ui.horizontal(|ui| {
                            let (bar, _) = ui.allocate_exact_size(egui::vec2(4.0, 34.0), egui::Sense::hover());
                            ui.painter().rect_filled(bar, CornerRadius::same(2), colour(ch.kind));
                            ui.vertical(|ui| {
                                ui.label(
                                    egui::RichText::new(crate::i18n::fmt(
                                        tl!("{kind} · page {p}"),
                                        &[("kind", tl!(ch.kind.label())), ("p", &(ch.new.page + 1).to_string())],
                                    ))
                                    .small()
                                    .color(t.text_muted),
                                );
                                ui.selectable_label(selected, text)
                            })
                            .inner
                        })
                        .inner
                    });
                    if r.inner.clicked() {
                        action = Some(PanelAction::Select(idx));
                    }
                    r.response.rect.height()
                }
                CompareOutcome::NanoDoc(nd) => {
                    let Some(item) = nd.items.get(idx) else { continue };
                    let (icon, color) = rail_style(item.category);
                    let label = diff_type_label(&item.main_type, zh);
                    let lp = item.left.primary_page().map(|p| format!("{}", p + 1)).unwrap_or_else(|| "-".to_owned());
                    let rp = item.right.primary_page().map(|p| format!("{}", p + 1)).unwrap_or_else(|| "-".to_owned());
                    let pages_text = if zh { format!("第{lp}页 | 第{rp}页") } else { format!("p.{lp} | p.{rp}") };
                    let left_text = (!item.left.display_text.is_empty()).then_some(item.left.display_text.as_str());
                    let right_text = (!item.right.display_text.is_empty()).then_some(item.right.display_text.as_str());
                    let left_prefix = if zh { "左：" } else { "Left: " };
                    let right_prefix = if zh { "右：" } else { "Right: " };

                    let r = ui.push_id(idx, |ui| {
                        let frame = egui::Frame::NONE
                            .fill(if selected { color.gamma_multiply(0.10) } else { egui::Color32::TRANSPARENT })
                            .stroke(if selected { egui::Stroke::new(1.0, color) } else { egui::Stroke::new(1.0, t.border.gamma_multiply(0.4)) })
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(8, 6));
                        frame
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                                    paint_diff_badge(ui, icon_rect, icon, color);
                                    ui.label(egui::RichText::new(format!("{}. {}", pos + 1, label.as_ref())).strong().small());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(egui::RichText::new(pages_text).small().color(t.text_muted));
                                    });
                                });
                                if let Some(lt) = left_text {
                                    ui.add(egui::Label::new(egui::RichText::new(format!("{left_prefix}{lt}")).small().color(t.text_muted)).wrap());
                                }
                                if let Some(rt) = right_text {
                                    ui.add(egui::Label::new(egui::RichText::new(format!("{right_prefix}{rt}")).small()).wrap());
                                }
                                if left_text.is_none() && right_text.is_none() {
                                    let empty_msg = if zh {
                                        "无文字内容，请查看文档高亮区域"
                                    } else {
                                        "No text; see highlighted regions in the document"
                                    };
                                    ui.add(egui::Label::new(egui::RichText::new(empty_msg).small().color(t.text_muted)).wrap());
                                }
                            })
                            .response
                            .interact(egui::Sense::click())
                    });
                    if r.inner.clicked() {
                        action = Some(PanelAction::Select(idx));
                    }
                    r.response.rect.height()
                }
            };
            let row_gap = 8.0;
            measured.push((pos, card_h + row_gap));
            ui.add_space(row_gap);
        }

        let bottom_pad = (total_h - offsets.get(end).copied().unwrap_or(total_h)).max(0.0) + bottom_buffer;
        if bottom_pad > 0.0 {
            ui.allocate_space(egui::vec2(1.0, bottom_pad));
        }
    });
    s.drawer_scroll_y = scroll_out.state.clamped_offset().y;

    let mut height_changed = false;
    for (pos, h) in measured {
        if let Some(slot) = s.drawer_heights.get_mut(pos)
            && (h - *slot).abs() > 0.5
        {
            *slot = h;
            height_changed = true;
        }
    }
    if reached_target && !height_changed {
        s.drawer_scroll_target = None;
    }
    if height_changed {
        ui.ctx().request_repaint();
    }

    action
}
