//! Three-column compare workspace: top bar, filter popover, middle diff rail, leader lines, and side-by-side canvases.

use std::collections::BTreeMap;

use egui::{Align, Color32, CornerRadius, Layout, Rect, Stroke, pos2, vec2};
use nanopdf_engine::compare::{CompareOutcome, ResolvedNanoDocDiffItem};
use nanopdf_engine::nanodoc::{DiffCategory, DiffFilterGroup, diff_type_label};

use super::{LeaderSegment, PanelAction, side_page_bar_update};
use crate::theme::Tokens;
use crate::{NanoPdfApp, RightPanel, widgets};

pub(crate) fn is_zh() -> bool {
    crate::i18n::current().code().starts_with("zh")
}

/// Web-aligned diff-rail badge style (`.diff-icon` in `@paoding/calliper-compare-sdk`),
/// using Lucide glyphs inside a solid rounded square (`18×18`, `rx = 2..3`).
pub(crate) fn rail_style(category: DiffCategory) -> (&'static str, Color32) {
    match category {
        DiffCategory::Insert => ("plus", Color32::from_rgb(0xDB, 0x16, 0x16)),
        DiffCategory::Delete => ("minus", Color32::from_rgb(0xDB, 0x16, 0x16)),
        DiffCategory::Replace => ("pencil", Color32::from_rgb(0xDB, 0x16, 0x16)),
        DiffCategory::Faulty => ("triangle-alert", Color32::from_rgb(0xF6, 0xAB, 0x2F)),
        DiffCategory::Format => ("type", Color32::from_rgb(0x65, 0x76, 0xDB)),
        DiffCategory::Equal => ("check", Color32::from_rgb(0x40, 0x9D, 0xFF)),
    }
}

/// Draw the web-aligned filled rounded-square diff badge with a white Lucide glyph inside.
pub(crate) fn paint_diff_badge(ui: &egui::Ui, rect: Rect, icon: &str, bg: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(3), bg);
    let glyph_size = (rect.width().min(rect.height()) * 0.68).round().max(10.0);
    widgets::icons::paint(ui, rect, icon, glyph_size, Color32::WHITE);
}

const LEADER_ANIM_SECS: f64 = 0.16;

fn nanodoc_leader_color(category: DiffCategory) -> Color32 {
    match category {
        DiffCategory::Equal => Color32::from_rgb(0x3F, 0x6F, 0xB5),
        DiffCategory::Faulty => Color32::from_rgb(0xF6, 0xAB, 0x2F),
        DiffCategory::Format => Color32::from_rgb(0x65, 0x76, 0xDB),
        DiffCategory::Insert | DiffCategory::Delete | DiffCategory::Replace => Color32::from_rgb(0xF3, 0xA4, 0x96),
    }
}

/// Paint a Web-aligned 1 px 4-point polyline (`from` -> icon-side bend -> page-edge bend -> `to`)
/// without an endpoint dot or extra frame (Web SDK 0.2.18).
fn draw_leader_polyline(painter: &egui::Painter, seg: LeaderSegment) {
    let points = vec![seg.from, pos2(seg.bend_icon_x, seg.from.y), pos2(seg.bend_doc_x, seg.to.y), seg.to];
    painter.add(egui::Shape::line(points, Stroke::new(1.0, seg.color)));
}

fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let blend = |x: u8, y: u8| -> u8 { (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round().clamp(0.0, 255.0) as u8 };
    Color32::from_rgba_unmultiplied(blend(a.r(), b.r()), blend(a.g(), b.g()), blend(a.b(), b.b()), blend(a.a(), b.a()))
}

fn interpolate_segment(start: Option<LeaderSegment>, target: Option<LeaderSegment>, ease: f32) -> Option<LeaderSegment> {
    match (start, target) {
        (Some(s), Some(t)) => Some(LeaderSegment {
            from: s.from.lerp(t.from, ease),
            to: s.to.lerp(t.to, ease),
            bend_icon_x: lerp_f32(s.bend_icon_x, t.bend_icon_x, ease),
            bend_doc_x: lerp_f32(s.bend_doc_x, t.bend_doc_x, ease),
            color: lerp_color(s.color, t.color, ease),
        }),
        (None, Some(t)) => Some(LeaderSegment {
            from: t.from,
            to: t.from.lerp(t.to, ease),
            bend_icon_x: lerp_f32(t.from.x, t.bend_icon_x, ease),
            bend_doc_x: lerp_f32(t.from.x, t.bend_doc_x, ease),
            color: t.color.gamma_multiply(ease),
        }),
        (Some(s), None) if ease < 1.0 => Some(LeaderSegment {
            from: s.from,
            to: s.to.lerp(s.from, ease),
            bend_icon_x: lerp_f32(s.bend_icon_x, s.from.x, ease),
            bend_doc_x: lerp_f32(s.bend_doc_x, s.from.x, ease),
            color: s.color.gamma_multiply(1.0 - ease),
        }),
        _ => None,
    }
}

type SideTarget = Option<(usize, [f64; 4])>;

fn diff_targets(s: &super::CompareState, idx: usize) -> (SideTarget, SideTarget) {
    match &s.outcome {
        CompareOutcome::Local { comparison, .. } => {
            if let Some(ch) = comparison.changes.get(idx) {
                let lt = ch.old.rects.first().copied().or(ch.old.near).map(|r| (ch.old.page, r));
                let rt = ch.new.rects.first().copied().or(ch.new.near).map(|r| (ch.new.page, r));
                (lt, rt)
            } else {
                (None, None)
            }
        }
        CompareOutcome::NanoDoc(nd) => {
            if let Some(item) = nd.items.get(idx) {
                (super::side_union_target(&item.left), super::side_union_target(&item.right))
            } else {
                (None, None)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_side_leader(
    view: &crate::canvas::DocView,
    info: &nanopdf_render::DocInfo,
    page: usize,
    user_rect: [f64; 4],
    ppp: f32,
    icon_rect: Rect,
    left_side: bool,
    color: Color32,
) -> Option<LeaderSegment> {
    let vp = view.viewport_rect();
    if !vp.is_positive() {
        return None;
    }
    let (sr, page_rect) = view.compare_target_and_page_screen_rects(info, page, user_rect, ppp)?;
    let (from, to_x, bend_icon_x, bend_doc_x) = if left_side {
        let from = icon_rect.left_center();
        let to_x = sr.right().clamp(vp.left(), vp.right());
        if from.x <= to_x {
            return None;
        }
        let page_edge_x = page_rect.right();
        let viewer_edge_x = vp.right();
        let (bend_doc_x, bend_icon_x) = if viewer_edge_x > page_edge_x {
            (page_edge_x.clamp(to_x, from.x), (page_edge_x + (viewer_edge_x - page_edge_x) * 0.5).clamp(to_x, from.x))
        } else {
            let dx = from.x - to_x;
            (to_x + dx * 0.6, from.x - dx * 0.2)
        };
        (from, to_x, bend_icon_x, bend_doc_x)
    } else {
        let from = icon_rect.right_center();
        let to_x = sr.left().clamp(vp.left(), vp.right());
        if to_x <= from.x {
            return None;
        }
        let page_edge_x = page_rect.left();
        let viewer_edge_x = vp.left();
        let (bend_icon_x, bend_doc_x) = if page_edge_x > viewer_edge_x {
            ((viewer_edge_x + (page_edge_x - viewer_edge_x) * 0.5).clamp(from.x, to_x), page_edge_x.clamp(from.x, to_x))
        } else {
            let dx = to_x - from.x;
            (from.x + dx * 0.2, to_x - dx * 0.6)
        };
        (from, to_x, bend_icon_x, bend_doc_x)
    };
    // SDK 0.2.18: keep target Y unclipped so off-screen highlights continue angling toward the source box.
    Some(LeaderSegment { from, to: pos2(to_x, sr.center().y), bend_icon_x, bend_doc_x, color })
}

fn compute_leader_targets(
    app: &NanoPdfApp,
    icon_rect: Rect,
    sel_idx: usize,
    ids: [nanopdf_engine::DocId; 2],
    views: [crate::canvas::ViewSlot; 2],
    ppp: f32,
    t: &Tokens,
) -> (Option<LeaderSegment>, Option<LeaderSegment>) {
    let (Some(s), Some(old_doc), Some(new_doc), Some(old_view), Some(new_view)) =
        (app.active_compare(), app.session.get(ids[0]), app.session.get(ids[1]), app.view(views[0]), app.view(views[1]))
    else {
        return (None, None);
    };
    let (left_target, right_target) = diff_targets(s, sel_idx);
    let line_color = match &s.outcome {
        CompareOutcome::Local { comparison, .. } => comparison.changes.get(sel_idx).map_or(t.accent, |ch| super::colour(ch.kind)),
        CompareOutcome::NanoDoc(nd) => nd.items.get(sel_idx).map_or(t.accent, |it| nanodoc_leader_color(it.category)),
    };
    let left_seg = left_target.and_then(|(lp, lr)| build_side_leader(old_view, &old_doc.info, lp, lr, ppp, icon_rect, true, line_color));
    let right_seg = right_target.and_then(|(rp, rr)| build_side_leader(new_view, &new_doc.info, rp, rr, ppp, icon_rect, false, line_color));
    (left_seg, right_seg)
}

fn draw_animated_leaders(
    app: &mut NanoPdfApp,
    ids: [nanopdf_engine::DocId; 2],
    views: [crate::canvas::ViewSlot; 2],
    selected_icon_rect: Option<Rect>,
    clip_rect: Rect,
    ui: &egui::Ui,
    t: &Tokens,
) {
    let Some(sel) = app.active_compare().and_then(|s| s.selected) else {
        if let Some(s) = app.active_compare_mut() {
            s.leader_anim.clear();
        }
        return;
    };

    let pending_scroll = app.view(views[0]).is_some_and(crate::canvas::DocView::has_pending_goto)
        || app.view(views[1]).is_some_and(crate::canvas::DocView::has_pending_goto);
    let jump_in_flight = app.active_compare().is_some_and(|c| c.anchor_jump_frames > 0);
    if pending_scroll || (selected_icon_rect.is_none() && jump_in_flight) {
        if let Some(anim) = app.active_compare().map(|c| c.leader_anim) {
            let painter = ui.painter().with_clip_rect(clip_rect);
            if let Some(seg) = anim.left {
                draw_leader_polyline(&painter, seg);
            }
            if let Some(seg) = anim.right {
                draw_leader_polyline(&painter, seg);
            }
            if anim.left.is_some() || anim.right.is_some() {
                ui.ctx().request_repaint();
            }
        }
        return;
    }

    let ppp = ui.ctx().pixels_per_point();
    let (target_left, target_right) = match selected_icon_rect {
        Some(icon_rect) => compute_leader_targets(app, icon_rect, sel, ids, views, ppp, t),
        None => (None, None),
    };

    let animated = crate::motion::animated(ui.ctx());
    let now = ui.input(|i| i.time);
    let mut needs_repaint = false;
    let (draw_left, draw_right) = if let Some(s) = app.active_compare_mut() {
        if s.leader_anim.active_item != Some(sel) {
            s.leader_anim.active_item = Some(sel);
            if animated && (s.leader_anim.left.is_some() || s.leader_anim.right.is_some()) {
                s.leader_anim.start_left = s.leader_anim.left;
                s.leader_anim.start_right = s.leader_anim.right;
                s.leader_anim.transition_start = Some(now);
            } else {
                s.leader_anim.start_left = None;
                s.leader_anim.start_right = None;
                s.leader_anim.transition_start = None;
            }
        }
        let (cur_left, cur_right) = if animated && let Some(t0) = s.leader_anim.transition_start {
            let progress = ((now - t0) / LEADER_ANIM_SECS).clamp(0.0, 1.0) as f32;
            let ease = 1.0 - (1.0 - progress).powi(3);
            let dl = interpolate_segment(s.leader_anim.start_left, target_left, ease);
            let dr = interpolate_segment(s.leader_anim.start_right, target_right, ease);
            if progress < 1.0 {
                needs_repaint = true;
            } else {
                s.leader_anim.start_left = None;
                s.leader_anim.start_right = None;
                s.leader_anim.transition_start = None;
            }
            (dl, dr)
        } else {
            s.leader_anim.start_left = None;
            s.leader_anim.start_right = None;
            s.leader_anim.transition_start = None;
            (target_left, target_right)
        };
        s.leader_anim.left = cur_left;
        s.leader_anim.right = cur_right;
        (cur_left, cur_right)
    } else {
        (None, None)
    };

    let painter = ui.painter().with_clip_rect(clip_rect);
    if let Some(seg) = draw_left {
        draw_leader_polyline(&painter, seg);
    }
    if let Some(seg) = draw_right {
        draw_leader_polyline(&painter, seg);
    }
    if needs_repaint {
        ui.ctx().request_repaint();
    }
}

fn filter_button_label(app: &NanoPdfApp) -> String {
    let Some(s) = app.active_compare() else {
        return tl!("All differences").to_owned();
    };
    let total = s.filtered_indices().len();
    match &s.outcome {
        CompareOutcome::Local { .. } => crate::i18n::fmt(tl!("All differences ({n})"), &[("n", &total.to_string())]),
        CompareOutcome::NanoDoc(nd) => {
            let Some(selected_types) = &s.selected_types else {
                return crate::i18n::fmt(tl!("All differences ({n})"), &[("n", &total.to_string())]);
            };
            let zh = is_zh();
            if selected_types.len() == 1 {
                let label = diff_type_label(&selected_types[0], zh);
                return format!("{label} ({total})");
            }
            // Check if all selected types belong to one group.
            if let Some(first) = nd.items.iter().find(|it| selected_types.contains(&it.main_type)) {
                let group = first.group;
                let group_types: Vec<&str> = nd.items.iter().filter(|it| it.group == group).map(|it| it.main_type.as_str()).collect();
                if group_types.iter().all(|t| selected_types.iter().any(|s| s == t)) {
                    return format!("{} ({total})", group.label(zh));
                }
            }
            crate::i18n::fmt(tl!("Filter ({n})"), &[("n", &total.to_string())])
        }
    }
}

fn filter_chip_button(ui: &mut egui::Ui, label: &str, active: bool, t: &Tokens, dark: bool) -> egui::Response {
    let (fill, border, text_col) = if active {
        if dark {
            (t.accent.gamma_multiply(0.22), t.accent, Color32::WHITE)
        } else {
            (Color32::from_rgb(0xEC, 0xF5, 0xFF), Color32::from_rgb(0x40, 0x9D, 0xFF), Color32::from_rgb(0x16, 0x84, 0xD9))
        }
    } else if dark {
        (t.panel, t.border, t.text)
    } else {
        (Color32::WHITE, Color32::from_rgb(0xDC, 0xDF, 0xE6), Color32::from_rgb(0x60, 0x62, 0x66))
    };
    let resp = ui.add(
        egui::Button::new(egui::RichText::new(label).font(crate::theme::regular(12.5)).color(text_col))
            .fill(fill)
            .stroke(Stroke::new(1.0, border))
            .corner_radius(CornerRadius::same(4))
            .min_size(vec2(0.0, 26.0)),
    );
    crate::theme::hand(resp)
}

fn draw_nanodoc_filter_popover(ctx: &egui::Context, app: &mut NanoPdfApp, anchor: Rect, t: &Tokens) {
    let Some(s) = app.active_compare() else { return };
    if !s.filter_open {
        return;
    }
    let CompareOutcome::NanoDoc(nd) = &s.outcome else { return };
    let zh = is_zh();

    let mut groups: BTreeMap<DiffFilterGroup, BTreeMap<String, usize>> = BTreeMap::new();
    for item in &nd.items {
        *groups.entry(item.group).or_default().entry(item.main_type.clone()).or_insert(0) += 1;
    }
    let total_all = nd.items.len();
    let current_selection = s.selected_types.clone();

    let mut next_selection: Option<Option<Vec<String>>> = None;
    let mut close_popover = false;

    let area_id = egui::Id::unique("compare-filter-popover");
    let layer_id = egui::LayerId::new(egui::Order::Foreground, area_id);
    let was_visible = ctx.memory(|m| m.areas().visible_last_frame(&layer_id));
    let popup_top = anchor.bottom() + 4.0;
    let available_popup_h = (ctx.content_rect().bottom() - popup_top - 16.0).max(200.0);
    let max_body_h = (available_popup_h - 110.0).max(120.0);
    let max_popup_w = (ctx.content_rect().width() - 48.0).clamp(320.0, 420.0);
    let fixed_x = anchor.left().min((ctx.content_rect().right() - max_popup_w - 16.0).max(12.0)).max(12.0);
    let area_resp = egui::Area::new(area_id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(fixed_x, popup_top))
        .default_size(vec2(max_popup_w + 28.0, available_popup_h))
        .sizing_pass(!was_visible)
        .show(ctx, |ui| {
            let dark = ui.visuals().dark_mode;
            let popup_bg = if dark { t.panel } else { Color32::WHITE };
            let popup_border = if dark { t.border } else { Color32::from_rgb(0xDC, 0xDF, 0xE6) };
            let row_divider = if dark { t.border.gamma_multiply(0.45) } else { Color32::from_rgb(0xEB, 0xEE, 0xF5) };
            let cat_color = if dark { t.text_muted } else { Color32::from_rgb(0x60, 0x62, 0x66) };
            let hint_color = if dark { t.text_muted } else { Color32::from_rgb(0x90, 0x93, 0x99) };

            egui::Frame::popup(ui.style())
                .fill(popup_bg)
                .stroke(Stroke::new(1.0, popup_border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(max_popup_w);
                    ui.spacing_mut().button_padding = vec2(8.0, 4.0);

                    let label_font = crate::theme::regular(12.5);
                    let labeled_groups: Vec<_> = groups
                        .iter()
                        .map(|(group, counts)| {
                            let group_label: std::borrow::Cow<'_, str> = if *group == DiffFilterGroup::Other
                                && counts.len() == 1
                                && let Some(only_ty) = counts.keys().next()
                            {
                                diff_type_label(only_ty, zh)
                            } else {
                                std::borrow::Cow::Borrowed(group.label(zh))
                            };
                            (*group, counts, group_label)
                        })
                        .collect();

                    ui.label(egui::RichText::new(tl!("Click a number to filter what is shown")).font(crate::theme::regular(12.0)).color(hint_color));
                    ui.add_space(10.0);

                    // Top "All differences" category header row (left title + right count button, matching SDK 0.2.11).
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(tl!("All differences")).font(label_font.clone()).color(cat_color));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let all_active = current_selection.is_none();
                            if filter_chip_button(ui, &total_all.to_string(), all_active, t, dark).clicked() {
                                next_selection = Some(None);
                                close_popover = true;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    let (div_rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(240.0), 1.0), egui::Sense::hover());
                    ui.painter().hline(div_rect.x_range(), div_rect.center().y, Stroke::new(1.0, row_divider));
                    ui.add_space(6.0);

                    egui::ScrollArea::vertical().max_height(max_body_h).auto_shrink([false, true]).show(ui, |ui| {
                        for (idx_row, (_, counts, group_label)) in labeled_groups.iter().enumerate() {
                            let group_total: usize = counts.values().sum();
                            let group_types: Vec<String> = counts.keys().cloned().collect();
                            ui.add_space(6.0);
                            // Category header row: left category label + right "All N" button (when > 1 type).
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(group_label.as_ref()).font(label_font.clone()).color(cat_color));
                                if group_types.len() > 1 {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let active = current_selection
                                            .as_ref()
                                            .is_some_and(|sel| sel.len() == group_types.len() && group_types.iter().all(|gt| sel.contains(gt)));
                                        let all_label = if zh { format!("全部  {group_total}") } else { format!("All  {group_total}") };
                                        if filter_chip_button(ui, &all_label, active, t, dark).clicked() {
                                            next_selection = Some(Some(group_types.clone()));
                                            close_popover = true;
                                        }
                                    });
                                }
                            });
                            ui.add_space(6.0);
                            // Wrapped type chips below the category header.
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                                for (ty, count) in *counts {
                                    let active = current_selection.as_ref().is_some_and(|sel| sel.len() == 1 && sel[0] == *ty);
                                    let chip = format!("{}  {count}", diff_type_label(ty, zh));
                                    if filter_chip_button(ui, &chip, active, t, dark).clicked() {
                                        next_selection = Some(Some(vec![ty.clone()]));
                                        close_popover = true;
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            if idx_row + 1 < labeled_groups.len() {
                                let (sub_div, _) = ui.allocate_exact_size(vec2(ui.available_width().max(240.0), 1.0), egui::Sense::hover());
                                ui.painter().hline(sub_div.x_range(), sub_div.center().y, Stroke::new(1.0, row_divider));
                            }
                        }
                    });
                });
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape))
        || (ctx.input(|i| i.pointer.any_click())
            && !area_resp.response.rect.contains(ctx.input(|i| i.pointer.interact_pos().unwrap_or_default()))
            && !anchor.contains(ctx.input(|i| i.pointer.interact_pos().unwrap_or_default())))
    {
        close_popover = true;
    }

    if let Some(sel) = next_selection {
        app.compare_action(PanelAction::FilterTypes(sel));
    }
    if close_popover && let Some(s) = app.active_compare_mut() {
        s.filter_open = false;
    }
}

fn draw_compare_topbar(app: &mut NanoPdfApp, ui: &mut egui::Ui, t: &Tokens) -> Option<Rect> {
    let mut filter_anchor = None;
    let mut pending_action = None;
    let drawer_open = app.right == Some(RightPanel::Compare);
    let freshness = app.compare_freshness();

    egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            super::dialog::nanodoc_compare_switch(ui, app, t);
            ui.separator();

            let is_nanodoc = app.active_compare().is_some_and(|s| matches!(s.outcome, CompareOutcome::NanoDoc(_)));
            let label = filter_button_label(app);
            if is_nanodoc {
                let resp = ui.add(egui::Button::image_and_text(crate::icons::image("chevron-down", 13.0, t.text_muted), label));
                filter_anchor = Some(resp.rect);
                if resp.clicked()
                    && let Some(s) = app.active_compare_mut()
                {
                    s.filter_open = !s.filter_open;
                }
            } else {
                ui.label(egui::RichText::new(label).color(t.text_muted));
            }
            if app.active_compare().is_some_and(|s| s.is_nanodoc_cache) {
                ui.label(egui::RichText::new(tl!("Cached")).small().color(t.text_muted));
            }
            let side_by_side_on = app.active_compare().is_some_and(|s| s.side_by_side && app.view_slot_for(s.old).is_some());
            if side_by_side_on {
                let sync_on = app.active_compare().is_some_and(|s| s.sync_scroll);
                if ui.selectable_label(sync_on, tl!("Sync scroll")).clicked() {
                    pending_action = Some(PanelAction::SyncScroll(!sync_on));
                }
            }
            if freshness.stale {
                ui.label(egui::RichText::new(tl!("Document modified")).small().color(ui.visuals().warn_fg_color));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::image_and_text(crate::icons::image("x", 13.0, t.text_muted), tl!("Exit compare"))).clicked() {
                    pending_action = Some(PanelAction::Clear);
                }
                if ui.selectable_label(drawer_open, tl!("Differences")).clicked() {
                    app.right = if drawer_open { None } else { Some(RightPanel::Compare) };
                    if let Some(session) = app.active_compare_session_mut() {
                        session.drawer_open = !drawer_open;
                    }
                }
                // When the right Compare drawer is closed, keep the primary actions reachable in the top bar
                // without duplicating identical button labels while the drawer is open.
                if !drawer_open {
                    if ui.button(tl!("Report…")).clicked() {
                        pending_action = Some(PanelAction::Report);
                    }
                    if ui.button(tl!("Recompare")).clicked() {
                        pending_action = Some(PanelAction::Recompare);
                    }
                }
            });
        });
    });

    if let Some(action) = pending_action {
        app.compare_action(action);
    }
    filter_anchor
}

/// Draw the progress or error banner when a NanoDoc cloud comparison for the active tab is in flight or failed.
pub(crate) fn status_banner(app: &mut NanoPdfApp, view_idx: usize, ui: &mut egui::Ui) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, view_idx, ui);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(active_id) = app.views.get(view_idx).map(|v| v.id) else { return };
        let t = Tokens::get(ui.ctx());
        let progress_info = app.compare_session_for_host(active_id).and_then(|s| {
            let has_state = s.state.is_some();
            let is_local_state = s.state.as_ref().is_some_and(|c| matches!(c.outcome, CompareOutcome::Local { .. }));
            if let Some(p) = &s.pending {
                let (stage_msg, fraction) = match p.progress.stage() {
                    nanopdf_engine::nanodoc::DiffStage::Preparing | nanopdf_engine::nanodoc::DiffStage::Uploading => (tl!("Uploading files…"), 0.25),
                    nanopdf_engine::nanodoc::DiffStage::Parsing => (tl!("Parsing document content…"), 0.50),
                    nanopdf_engine::nanodoc::DiffStage::Diffing => (tl!("Comparing document differences…"), 0.75),
                    nanopdf_engine::nanodoc::DiffStage::Downloading => (tl!("Fetching comparison results…"), 0.95),
                };
                Some((stage_msg, fraction, has_state, true, is_local_state, (p.old_id, p.new_id)))
            } else if let Some(local) = &s.pending_local {
                let done = local.done.load(std::sync::atomic::Ordering::Relaxed);
                let fraction = (done as f32 / local.total.max(1) as f32).clamp(0.05, 0.99);
                Some((tl!("Comparing documents locally…"), fraction, has_state, false, is_local_state, (local.old_id, local.new_id)))
            } else {
                None
            }
        });
        let error_info = app.compare_session_for_host(active_id).and_then(|s| s.error.clone().map(|e| (e, s.state.is_some())));
        if let Some((stage_msg, fraction, has_state, is_cloud, is_local_state, pair)) = progress_info {
            let mut cancel_now = false;
            egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(stage_msg);
                    let bar_id = egui::Id::unique(("compare-status-progress", active_id.0));
                    let shown = widgets::animated_progress(ui.ctx(), bar_id, fraction);
                    widgets::paint_progress_bar(ui, fraction, shown, 140.0, t.text.gamma_multiply(0.14));
                    ui.label(egui::RichText::new(format!("{:.0}%", shown * 100.0)).font(crate::theme::medium(12.0)).color(t.text_muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(tl!("Cancel")).clicked() {
                            cancel_now = true;
                        }
                    });
                });
            });
            if cancel_now {
                if !is_cloud {
                    if !has_state {
                        app.clear_compare_session(active_id);
                    } else {
                        app.cancel_pending_local_compare_for(active_id);
                    }
                } else if !has_state {
                    app.release_pending_cloud_compare_for(active_id);
                    app.run_local_compare_for(active_id, pair.0, pair.1);
                } else if is_local_state {
                    app.release_pending_cloud_compare_for(active_id);
                } else {
                    app.detach_uploaded_recompare_for(active_id);
                }
            }
        } else if let Some((err, has_state)) = error_info {
            let mut retry = false;
            let mut switch_local = false;
            let mut dismiss = false;
            egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, ui.visuals().error_fg_color)).inner_margin(egui::Margin::symmetric(12, 8)).show(
                ui,
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(ui.visuals().error_fg_color, err.message);
                        if ui.button(tl!("Retry")).clicked() {
                            retry = true;
                        }
                        if ui.button(tl!("Use local comparison")).clicked() {
                            switch_local = true;
                        }
                        if widgets::icons::button(ui, "x", 22.0, false, tl!("Close")).clicked() {
                            dismiss = true;
                        }
                    });
                },
            );
            if retry {
                app.run_compare_pair_for(active_id, err.old, err.new);
            } else if switch_local {
                if let Some(sess) = app.compare_session_for_host_mut(active_id) {
                    sess.nanodoc_enabled = false;
                }
                app.run_local_compare_for(active_id, err.old, err.new);
            } else if dismiss {
                if !has_state {
                    app.clear_compare_session(active_id);
                } else if let Some(sess) = app.compare_session_for_host_mut(active_id) {
                    sess.error = None;
                    sess.failed_resumable = None;
                }
            }
        }
    }
}

fn handle_split_drag(ui: &egui::Ui, s: &mut super::CompareState, split_resp: &egui::Response, usable_w: f32) {
    if split_resp.hovered() || split_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if split_resp.double_clicked() {
        s.split_ratio = 0.5;
        ui.ctx().request_repaint();
    } else if split_resp.dragged() {
        let dx = split_resp.drag_delta().x;
        if dx.abs() > 0.0 {
            s.split_ratio = (s.split_ratio + dx / usable_w.max(1.0)).clamp(0.2, 0.8);
            ui.ctx().request_repaint();
        }
    }
}

fn draw_local_split_divider(app: &mut NanoPdfApp, divider_rect: Rect, usable_w: f32, ui: &mut egui::Ui, t: &Tokens) {
    let split_resp = ui.interact(divider_rect, egui::Id::unique("compare-local-split-handle"), egui::Sense::click_and_drag());
    split_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Drag to resize panes")));
    let active = split_resp.hovered() || split_resp.dragged();
    if active {
        ui.painter().rect_filled(divider_rect, 0.0, t.hover);
    }
    let line_col = if active { t.accent } else { t.border };
    ui.painter().vline(divider_rect.center().x, divider_rect.y_range(), Stroke::new(1.0, line_col));
    if let Some(s) = app.active_compare_mut() {
        handle_split_drag(ui, s, &split_resp, usable_w);
    }
}

fn zoom_state_matches(a: (crate::canvas::Fit, f32), b: (crate::canvas::Fit, f32)) -> bool {
    a.0 == b.0 && (a.1 - b.1).abs() <= 1e-3
}

/// Keep both side-by-side panes at the same zoom/fit mode so zoom changes from either pane,
/// toolbars, or menus always stay synchronized; when `sync_scroll` is on, also align scroll.
fn sync_compare_zoom(app: &mut NanoPdfApp, old: crate::canvas::ViewSlot, new: crate::canvas::ViewSlot, pre_draw: bool, ctx: &egui::Context) {
    let (Some(ov), Some(nv)) = (app.view(old), app.view(new)) else { return };
    let cur = [(ov.fit, ov.zoom), (nv.fit, nv.zoom)];
    let Some(c) = app.active_compare_mut() else { return };
    let old_changed = !zoom_state_matches(cur[0], c.prev_zoom[0]);
    let new_changed = !zoom_state_matches(cur[1], c.prev_zoom[1]);
    let target = match (old_changed, new_changed) {
        (true, false) => Some((0usize, 1usize)),
        (false, true) => Some((1usize, 0usize)),
        (true, true) if cur[0].0 != cur[1].0 => {
            let lead = usize::from(c.leader != 0);
            Some((lead, 1 - lead))
        }
        _ => None,
    };
    let Some((lead_k, follow_k)) = target else {
        c.prev_zoom = cur;
        return;
    };
    let (lead_fit, lead_zoom) = cur[lead_k];
    let (follow_fit, follow_zoom) = cur[follow_k];
    let already_synced = if lead_fit == crate::canvas::Fit::None {
        follow_fit == crate::canvas::Fit::None && (lead_zoom - follow_zoom).abs() <= 1e-3
    } else {
        follow_fit == lead_fit
    };
    if already_synced {
        c.prev_zoom = cur;
        return;
    }
    let follow_slot = if follow_k == 0 { old } else { new };
    let lead_slot = if lead_k == 0 { old } else { new };
    let sync_scroll = c.sync_scroll;
    let lead_scroll = (!pre_draw && sync_scroll).then(|| app.view(lead_slot).map(|v| v.last_scroll)).flatten();
    if let Some(c) = app.active_compare_mut() {
        c.prev_zoom = [cur[lead_k], cur[lead_k]];
        if !pre_draw && sync_scroll {
            c.anchor_jump_frames = c.anchor_jump_frames.max(2);
        }
    }
    if !pre_draw {
        ctx.request_repaint();
    }
    if let Some(fv) = app.view_mut(follow_slot) {
        fv.sync_zoom(lead_fit, lead_zoom, lead_scroll);
    }
}

/// Draw the comparison workspace: topbar always when a comparison is active, dual-pane view
/// with a draggable 1px divider for Local mode, or the 80px diff rail + leader lines for NanoDoc mode.
pub(crate) fn compare_area(app: &mut NanoPdfApp, ws: super::CompareWorkspace, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    let Some(host_index) = app.active else { return };
    status_banner(app, host_index, ui);

    let drawer_open = app.right == Some(RightPanel::Compare);
    if let Some(s) = app.active_compare_mut() {
        if drawer_open && !s.was_drawer_open && s.selected.is_some() {
            s.scroll_drawer_to_selected = true;
        }
        s.was_drawer_open = drawer_open;
    }

    #[cfg(not(target_arch = "wasm32"))]
    let show_topbar = app.active_compare_session().is_some_and(|s| s.state.is_some() || s.pending_local.is_some());
    #[cfg(target_arch = "wasm32")]
    let show_topbar = app.active_compare().is_some();
    if show_topbar && let Some(filter_anchor) = draw_compare_topbar(app, ui, &t) {
        draw_nanodoc_filter_popover(ui.ctx(), app, filter_anchor, &t);
    }

    // While a first-run cloud compare is pending or if the left pane is unavailable, draw the single canvas.
    let Some(old) = ws.left else {
        crate::canvas::document_area_slot(app, ws.right, ui);
        return;
    };

    let has_rail = app.active_compare().is_some_and(|c| matches!(c.outcome, CompareOutcome::NanoDoc(_)));
    let rect = ui.available_rect_before_wrap();
    let rail_w = if has_rail { 80.0 } else { 5.0 };
    let usable_w = (rect.width() - rail_w).max(2.0);
    let split_ratio = app.active_compare().map_or(0.5, |c| c.split_ratio.clamp(0.2, 0.8));
    let left_w = (usable_w * split_ratio).max(1.0);
    let right_w = (usable_w - left_w).max(1.0);
    let caption_h = 24.0;
    let footer_h = 26.0;

    let left = Rect::from_min_size(rect.min, vec2(left_w, rect.height()));
    let rail_rect = Rect::from_min_size(pos2(rect.min.x + left_w, rect.min.y), vec2(rail_w, rect.height()));
    let right = Rect::from_min_size(pos2(rect.min.x + left_w + rail_w, rect.min.y), vec2(right_w, rect.height()));

    // Track which half is under the pointer for Sync scroll and zoom mirroring.
    if let Some(p) = ui.input(|i| i.pointer.hover_pos())
        && let Some(c) = app.active_compare_mut()
    {
        if left.contains(p) {
            c.leader = 0;
        } else if right.contains(p) {
            c.leader = 1;
        }
    }
    let leader = app.active_compare().map_or(1, |c| c.leader);

    let (Some(old_id), Some(new_id)) = (app.view(old).map(|v| v.id), app.view(ws.right).map(|v| v.id)) else { return };
    let ids = [old_id, new_id];
    let names = ids.map(|id| app.session.get(id).map(|d| d.name.clone()).unwrap_or_default());

    sync_compare_zoom(app, old, ws.right, true, ui.ctx());

    for (k, r) in [(0usize, left), (1usize, right)] {
        let Some(slot_now) = app.view_slot_for(ids[k]) else { return };
        if app.view_slot_for(ids[1 - k]).is_none() {
            return;
        }
        let caption = Rect::from_min_size(r.min, vec2(r.width(), caption_h));
        ui.painter().rect_filled(caption, 0.0, t.panel);
        let label = crate::i18n::fmt(if k == 0 { tl!("Old file: {name}") } else { tl!("New file: {name}") }, &[("name", &names[k])]);
        ui.painter().text(
            pos2(caption.min.x + 10.0, caption.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.0),
            t.text_muted,
        );
        let body = Rect::from_min_max(pos2(r.min.x, r.min.y + caption_h), pos2(r.max.x, (r.max.y - footer_h).max(r.min.y + caption_h + 1.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(("compare-half", k, ids[k].0)));
        child.set_clip_rect(body);
        crate::canvas::document_area_slot(app, slot_now, &mut child);

        // Independent footer page bar for this half.
        let footer = Rect::from_min_max(pos2(r.min.x, r.max.y - footer_h), r.max);
        let Some(slot_after) = app.view_slot_for(ids[k]) else { continue };
        side_page_bar_update(app, slot_after, k == 0, &names[k], footer, ui, &t);
    }

    // Middle column: 80px diff rail + leader lines in NanoDoc mode, or draggable 1px split line in Local mode.
    let (Some(old_slot), Some(new_slot)) = (app.view_slot_for(ids[0]), app.view_slot_for(ids[1])) else { return };
    if has_rail {
        let selected_icon_rect = draw_diff_rail(app, old_slot, new_slot, rect.min.y + caption_h, footer_h, usable_w, rail_rect, ui, &t);
        let leader_clip =
            Rect::from_min_max(pos2(rect.min.x, rect.min.y + caption_h), pos2(rect.max.x, (rect.max.y - footer_h).max(rect.min.y + caption_h + 1.0)));
        draw_animated_leaders(app, ids, [old_slot, new_slot], selected_icon_rect, leader_clip, ui, &t);
    } else {
        draw_local_split_divider(app, rail_rect, usable_w, ui, &t);
    }

    // After both drew: when Sync scroll is enabled, mirror zoom changes and the leader's scroll movement to the follower.
    let (Some(old_slot), Some(new_slot)) = (app.view_slot_for(ids[0]), app.view_slot_for(ids[1])) else { return };
    sync_compare_zoom(app, old_slot, new_slot, false, ui.ctx());
    let follow = if leader == 0 { new_slot } else { old_slot };
    let (Some(ov), Some(nv)) = (app.view(old_slot), app.view(new_slot)) else { return };
    let offsets = [ov.last_scroll, nv.last_scroll];
    let mut sync_target = None;
    if let Some(c) = app.active_compare_mut() {
        if c.anchor_jump_frames > 0 {
            c.anchor_jump_frames -= 1;
        } else if c.rail_driven_frames == 0 && c.sync_scroll {
            let lead_k = if leader == 0 { 0 } else { 1 };
            if (offsets[lead_k] - c.prev_scroll[lead_k]).length() > 0.5 && (offsets[1 - lead_k] - offsets[lead_k]).length() > 0.5 {
                sync_target = Some(offsets[lead_k]);
                ui.ctx().request_repaint();
            }
        }
        c.prev_scroll = offsets;
    }
    if let Some(scroll) = sync_target
        && let Some(fv) = app.view_mut(follow)
    {
        fv.sync_scroll = Some(scroll);
    }
}

fn format_tooltip(item: &ResolvedNanoDocDiffItem, zh: bool) -> String {
    let label = diff_type_label(&item.main_type, zh);
    let lp = item.left.primary_page().map(|p| p + 1);
    let rp = item.right.primary_page().map(|p| p + 1);
    if zh {
        let l = lp.map(|p| format!("第{p}页")).unwrap_or_else(|| "-".to_owned());
        let r = rp.map(|p| format!("第{p}页")).unwrap_or_else(|| "-".to_owned());
        format!("{label}  {l} | {r}")
    } else {
        let l = lp.map(|p| format!("p.{p}")).unwrap_or_else(|| "-".to_owned());
        let r = rp.map(|p| format!("p.{p}")).unwrap_or_else(|| "-".to_owned());
        format!("{label}  {l} | {r}")
    }
}

struct RailEntry {
    idx: usize,
    y: f32,
    icon: &'static str,
    color: Color32,
    tip: String,
}

fn stepper_arrow_button(ui: &mut egui::Ui, enabled: bool, icon: &str, tooltip: &str, t: &Tokens, dark: bool) -> egui::Response {
    let blue = if dark { t.accent } else { Color32::from_rgb(0x40, 0x9D, 0xFF) };
    let soft = if dark { t.accent_soft } else { Color32::from_rgb(0xDF, 0xEA, 0xF9) };
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let hovered = enabled && resp.hovered();
    let (fill, stroke_col, icon_col) = if !enabled {
        (soft.gamma_multiply(0.45), blue.gamma_multiply(0.45), blue.gamma_multiply(0.45))
    } else if hovered {
        (blue, blue, Color32::WHITE)
    } else {
        (soft, blue, blue)
    };
    ui.painter().rect(rect, CornerRadius::same(3), fill, Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    widgets::icons::paint(ui, rect, icon, 14.0, icon_col);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));
    let resp = if enabled { crate::theme::hand(resp) } else { resp };
    resp.on_hover_text(tooltip)
}

#[allow(clippy::too_many_arguments)]
fn collect_rail_items(
    outcome: &CompareOutcome,
    filtered: &[usize],
    old_view: &crate::canvas::DocView,
    new_view: &crate::canvas::DocView,
    old_doc: Option<&nanopdf_engine::Document>,
    new_doc: Option<&nanopdf_engine::Document>,
    old_rects: &[Rect],
    new_rects: &[Rect],
    header_delta: f32,
    zh: bool,
) -> Vec<RailEntry> {
    let mut entries: Vec<(RailEntry, Option<f32>)> = Vec::with_capacity(filtered.len());
    let content_y = |left: Option<(usize, [f64; 4])>, right: Option<(usize, [f64; 4])>| -> Option<f32> {
        if let Some((lp, lr)) = left
            && let Some(d) = old_doc
            && let Some(y) = old_view.compare_content_y(&d.info, old_rects, lp, lr)
        {
            return Some(y);
        }
        if let Some((rp, rr)) = right
            && let Some(d) = new_doc
            && let Some(y) = new_view.compare_content_y(&d.info, new_rects, rp, rr)
        {
            return Some(y);
        }
        None
    };
    match outcome {
        CompareOutcome::Local { comparison, .. } => {
            for &idx in filtered {
                if let Some(ch) = comparison.changes.get(idx) {
                    let cat = match ch.kind {
                        nanopdf_engine::compare::Kind::Inserted => DiffCategory::Insert,
                        nanopdf_engine::compare::Kind::Deleted => DiffCategory::Delete,
                        nanopdf_engine::compare::Kind::Replaced => DiffCategory::Replace,
                    };
                    let (icon, color) = rail_style(cat);
                    let tip = format!("{}  p.{} | p.{}", ch.kind.label(), ch.old.page + 1, ch.new.page + 1);
                    let lt = (ch.kind != nanopdf_engine::compare::Kind::Inserted)
                        .then(|| ch.old.rects.first().copied().or(ch.old.near).map(|r| (ch.old.page, r)))
                        .flatten();
                    let rt = ch.new.rects.first().copied().or(ch.new.near).map(|r| (ch.new.page, r));
                    let raw_y = content_y(lt, rt);
                    entries.push((RailEntry { idx, y: 0.0, icon, color, tip }, raw_y));
                }
            }
        }
        CompareOutcome::NanoDoc(nd) => {
            for &idx in filtered {
                if let Some(item) = nd.items.get(idx) {
                    let (icon, color) = rail_style(item.category);
                    let tip = format_tooltip(item, zh);
                    let lt = item.left.primary_target().map(|b| (b.page, b.rect));
                    let rt = item.right.primary_target().map(|b| (b.page, b.rect));
                    let raw_y = content_y(lt, rt);
                    entries.push((RailEntry { idx, y: 0.0, icon, color, tip }, raw_y));
                }
            }
        }
    }

    // Place icons strictly in filtered list order (Web SDK 0.2.13) with >= 24 px vertical spacing,
    // omitting coordinate-less diffs from the middle rail while retaining them in the drawer.
    let mut items: Vec<RailEntry> = Vec::with_capacity(entries.len());
    let mut prev_y: Option<f32> = None;
    for (mut entry, raw) in entries {
        let Some(raw_y) = raw else {
            continue;
        };
        let base_y = (raw_y - header_delta).max(12.0);
        let y = match prev_y {
            Some(p) => base_y.max(p + 24.0),
            None => base_y,
        };
        entry.y = y;
        prev_y = Some(y);
        items.push(entry);
    }
    items
}

#[allow(clippy::too_many_arguments)]
fn draw_diff_rail(
    app: &mut NanoPdfApp,
    old_slot: crate::canvas::ViewSlot,
    new_slot: crate::canvas::ViewSlot,
    body_top: f32,
    footer_h: f32,
    usable_w: f32,
    rail_rect: Rect,
    ui: &mut egui::Ui,
    t: &Tokens,
) -> Option<Rect> {
    let mut selected_icon_rect = None;
    let mut next_action = None;

    // Interact on the rail background before child widgets so buttons/inputs sit on top while
    // empty rail areas act as a horizontal pane-ratio split handle (20%–80%, matching Web SDK).
    let split_resp = ui.interact(rail_rect, egui::Id::unique("compare-split-handle"), egui::Sense::click_and_drag());
    split_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Drag to resize panes")));

    let dark = ui.visuals().dark_mode;
    let rail_bg = if split_resp.dragged() {
        if dark { t.accent_soft } else { Color32::from_rgb(0xE8, 0xF3, 0xFF) }
    } else if dark {
        t.panel
    } else {
        Color32::from_rgb(0xF7, 0xFB, 0xFE)
    };
    let rail_border = if dark { t.border } else { Color32::from_rgb(0xDF, 0xEA, 0xF9) };
    ui.painter().rect_filled(rail_rect, 0.0, rail_bg);
    ui.painter().vline(rail_rect.left(), rail_rect.y_range(), Stroke::new(1.0, rail_border));
    ui.painter().vline(rail_rect.right(), rail_rect.y_range(), Stroke::new(1.0, rail_border));

    let ppp = ui.ctx().pixels_per_point();
    let old_view = app.view(old_slot)?;
    let new_view = app.view(new_slot)?;
    let old_id = old_view.id;
    let new_id = new_view.id;
    let old_doc = app.session.get(old_id);
    let new_doc = app.session.get(new_id);
    let (old_rects, old_h) = old_doc.map(|d| old_view.compare_layout(&d.info, ppp)).unwrap_or_default();
    let (new_rects, new_h) = new_doc.map(|d| new_view.compare_layout(&d.info, ppp)).unwrap_or_default();
    let old_scroll_y = old_view.compare_global_scroll_y(&old_rects);
    let pending_goto = old_view.has_pending_goto() || new_view.has_pending_goto();

    let mut rail_ui = ui.new_child(egui::UiBuilder::new().max_rect(rail_rect).id_salt("compare-diff-rail-container"));
    rail_ui.set_clip_rect(rail_rect);

    let (filtered, rail_view_rect) = {
        let s = app.active_compare_mut()?;
        handle_split_drag(ui, s, &split_resp, usable_w);
        let filtered = s.filtered_indices();
        let total = filtered.len();
        let current_pos = s.selected.and_then(|sel| filtered.iter().position(|&idx| idx == sel));

        // Sticky web-aligned stepper header: single-line `[ cur ] / total` counter + two blue square arrow buttons.
        if let Some(pos) = current_pos {
            let expected = (pos + 1).to_string();
            if !rail_ui.memory(|m| m.has_focus(egui::Id::unique("compare-rail-index"))) {
                s.index_input = expected;
            }
        } else if !rail_ui.memory(|m| m.has_focus(egui::Id::unique("compare-rail-index"))) {
            s.index_input = "0".to_owned();
        }

        rail_ui.add_space(10.0);
        let total_str = total.to_string();
        let counter_font = crate::theme::regular(12.5);
        let input_w = widgets::counter_input_width(&rail_ui, total, &s.index_input, &counter_font, 12.0, 28.0);
        let slash_w = widgets::text_width(&rail_ui, "/", &counter_font);
        let total_w = widgets::text_width(&rail_ui, &total_str, &counter_font);
        let gap = 4.0;
        let row_w = input_w + gap + slash_w + gap + total_w;
        let left_pad = ((rail_rect.width() - row_w) * 0.5).max(4.0);
        rail_ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(left_pad);
            let resp = ui
                .add_sized(
                    vec2(input_w, 20.0),
                    egui::TextEdit::singleline(&mut s.index_input)
                        .id(egui::Id::unique("compare-rail-index"))
                        .font(counter_font.clone())
                        .margin(egui::Margin::symmetric(2, 2))
                        .align(egui::Align2::CENTER_CENTER),
                )
                .accessible_name(format!("{} / {total}", tl!("Differences")));
            if resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && total > 0
                && let Ok(one_based) = s.index_input.trim().parse::<usize>()
                && one_based >= 1
                && one_based <= total
                && let Some(&target_idx) = filtered.get(one_based - 1)
            {
                next_action = Some(PanelAction::SelectFromRail(target_idx));
            }
            ui.label(egui::RichText::new("/").font(counter_font.clone()).color(t.text_muted));
            ui.label(egui::RichText::new(total_str).font(counter_font).color(t.text));
        });

        rail_ui.add_space(8.0);
        let arrows_w = 26.0 * 2.0 + 8.0;
        let arrows_pad = ((rail_rect.width() - arrows_w) * 0.5).max(4.0);
        rail_ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(arrows_pad);
            let can_prev = total > 0 && current_pos.is_some_and(|p| p > 0);
            let can_next = total > 0 && current_pos.is_none_or(|p| p + 1 < total);
            if stepper_arrow_button(ui, can_prev, "chevron-left", tl!("Previous difference"), t, dark).clicked() {
                let target_pos = current_pos.map_or(0, |p| p.saturating_sub(1));
                if let Some(&idx) = filtered.get(target_pos) {
                    next_action = Some(PanelAction::SelectFromRail(idx));
                }
            }
            if stepper_arrow_button(ui, can_next, "chevron-right", tl!("Next difference"), t, dark).clicked() {
                let target_pos = current_pos.map_or(0, |p| (p + 1).min(total.saturating_sub(1)));
                if let Some(&idx) = filtered.get(target_pos) {
                    next_action = Some(PanelAction::SelectFromRail(idx));
                }
            }
        });
        rail_ui.add_space(8.0);
        let div_y = rail_ui.cursor().top();
        rail_ui.painter().hline(rail_rect.x_range(), div_y, Stroke::new(1.0, rail_border));
        rail_ui.add_space(1.0);

        let scroll_avail = rail_ui.available_rect_before_wrap();
        let rvr = Rect::from_min_max(scroll_avail.min, pos2(rail_rect.right(), (rail_rect.bottom() - footer_h).max(scroll_avail.top() + 1.0)));
        (filtered, rvr)
    };
    let header_delta = (rail_view_rect.top() - body_top).max(0.0);
    let zh = is_zh();

    // Collect filtered items and compute their Y coordinates inside the anchor document's scroll canvas.
    let items = {
        let old_view = app.view(old_slot)?;
        let new_view = app.view(new_slot)?;
        let old_doc = app.session.get(old_id);
        let new_doc = app.session.get(new_id);
        let s = app.active_compare()?;
        collect_rail_items(&s.outcome, &filtered, old_view, new_view, old_doc, new_doc, &old_rects, &new_rects, header_delta, zh)
    };

    let s = app.active_compare_mut()?;

    let max_icon_y = items.last().map_or(0.0, |it| it.y);
    let total_rail_h = (old_h.max(new_h) - header_delta).max(max_icon_y + 24.0).max(rail_view_rect.height());

    // Reflow re-alignment (Web SDK 0.2.16): once pane widths/scales finish changing (split drag
    // settled, drawer toggled, zoom changed), re-center the active icon and re-align both panes.
    let split_dragging = split_resp.dragged();
    let height_changed =
        s.prev_pane_heights[0] > 0.0 && ((old_h - s.prev_pane_heights[0]).abs() > 2.0 || (new_h - s.prev_pane_heights[1]).abs() > 2.0);
    let drag_settled = s.split_drag_active && !split_dragging;
    if !split_dragging && !pending_goto && s.anchor_jump_frames == 0 && s.selected.is_some() && (drag_settled || height_changed) {
        s.anchor_jump_frames = 1;
        s.align_after_jump = true;
    }
    s.split_drag_active = split_dragging;
    if !split_dragging {
        s.prev_pane_heights = [old_h, new_h];
    }

    // Scroll model (Web SDK 0.2.18/0.2.19):
    // - On jump: center/reveal the active icon in the rail viewport, then nudge left/right highlights so their top aligns with the icon top.
    // - Left document scroll: middle rail follows the left document's scrollTop and redraws leaders (right pane stays independent unless Sync scroll is on).
    // - Right document scroll: moves only the right pane and redraws leaders (middle rail stays still; left follows only when Sync scroll is on).
    // - Middle rail scroll: moves BOTH left and right documents together to keep their highlights aligned with the icon (even after the active icon scrolls off-screen).
    let sel = s.selected;
    let jumping = s.anchor_jump_frames > 0;
    let rail_suppress = jumping || s.rail_driven_frames > 0;
    let left_drove_rail = !rail_suppress && (old_scroll_y - s.prev_old_scroll).abs() > 0.5;
    let max_rail_scroll = (total_rail_h - rail_view_rect.height()).max(0.0);

    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("compare-rail-icons", old_id.0, new_id.0))
        .animated(false)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    let sel_item_y = sel.and_then(|sel_idx| items.iter().find(|it| it.idx == sel_idx)).map(|it| it.y);
    if jumping && let Some(sy) = sel_item_y {
        scroll = scroll.vertical_scroll_offset((sy - rail_view_rect.height() * 0.5).clamp(0.0, max_rail_scroll));
    } else if left_drove_rail {
        scroll = scroll.vertical_scroll_offset(old_scroll_y.clamp(0.0, max_rail_scroll));
    }

    let mut icon_hovered = false;
    let mut scroll_ui = rail_ui.new_child(egui::UiBuilder::new().max_rect(rail_view_rect).id_salt("compare-rail-viewport"));
    scroll_ui.set_clip_rect(rail_view_rect);
    let out = scroll.show(&mut scroll_ui, |ui| {
        let (canvas_rect, _) = ui.allocate_exact_size(vec2(rail_view_rect.width().max(26.0), total_rail_h), egui::Sense::empty());
        let visible_top = rail_view_rect.top() - 32.0;
        let visible_bottom = rail_view_rect.bottom() + 32.0;
        let start = items.partition_point(|it| canvas_rect.top() + it.y < visible_top);
        for item in &items[start..] {
            let cy = canvas_rect.top() + item.y;
            if cy > visible_bottom {
                break;
            }
            let is_selected = sel == Some(item.idx);
            let row_rect = Rect::from_center_size(pos2(canvas_rect.center().x, cy), vec2(canvas_rect.width(), 22.0));
            let badge_rect = Rect::from_center_size(row_rect.center(), vec2(18.0, 18.0));
            let hit_rect = badge_rect.expand(3.0);
            let resp = crate::theme::hand(ui.interact(hit_rect, ui.scope_id().with(("compare-rail-item", item.idx)), egui::Sense::click()));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("#{} {}", item.idx + 1, item.tip)));
            if is_selected {
                ui.painter().rect_filled(row_rect, 0.0, item.color.gamma_multiply(0.12));
                if rail_view_rect.intersects(badge_rect) {
                    selected_icon_rect = Some(badge_rect);
                }
            } else if resp.hovered() {
                ui.painter().rect_filled(row_rect, 0.0, t.hover);
            }
            paint_diff_badge(ui, badge_rect, item.icon, item.color);

            if resp.hovered() {
                icon_hovered = true;
                let tip_id = egui::Id::unique(("compare-rail-tip", item.idx));
                egui::Area::new(tip_id)
                    .order(egui::Order::Tooltip)
                    .interactable(false)
                    .pivot(egui::Align2::LEFT_CENTER)
                    .fixed_pos(pos2(badge_rect.right() + 10.0, badge_rect.center().y))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::NONE
                            .fill(Color32::from_rgb(0x1E, 0x29, 0x3B))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(&item.tip).color(Color32::from_rgb(0xF8, 0xFA, 0xFC)).small());
                            });
                    });
            }
            if resp.clicked() && !is_selected {
                next_action = Some(PanelAction::SelectFromRail(item.idx));
            }
        }
    });
    if !icon_hovered && scroll_ui.rect_contains_pointer(rail_view_rect) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    let new_rail_scroll = out.state.clamped_offset().y;
    let rail_delta = new_rail_scroll - s.prev_rail_scroll;
    let rail_scrolled_by_user = !rail_suppress && !left_drove_rail && rail_delta.abs() > 0.5;
    s.prev_rail_scroll = new_rail_scroll;
    s.prev_old_scroll = old_scroll_y;
    if s.rail_driven_frames > 0 {
        s.rail_driven_frames -= 1;
    }

    let unclipped_sel_icon_rect = sel_item_y.map(|sy| {
        let cy = rail_view_rect.top() - new_rail_scroll + sy;
        Rect::from_center_size(pos2(rail_rect.center().x, cy), vec2(18.0, 18.0))
    });
    let do_post_jump_align = !pending_goto && app.active_compare().is_some_and(|c| c.align_after_jump) && selected_icon_rect.is_some();
    let sync_icon_rect = if rail_scrolled_by_user { unclipped_sel_icon_rect.or(selected_icon_rect) } else { selected_icon_rect };

    if do_post_jump_align || rail_scrolled_by_user {
        sync_views_from_rail(
            app,
            [old_slot, new_slot],
            [old_id, new_id],
            [old_h, new_h],
            ppp,
            sel,
            sync_icon_rect,
            rail_delta,
            do_post_jump_align,
            rail_scrolled_by_user,
            ui.ctx(),
        );
    }

    if let Some(action) = next_action {
        app.compare_action(action);
        ui.ctx().request_repaint();
        return None;
    }
    selected_icon_rect
}

#[allow(clippy::too_many_arguments)]
fn sync_views_from_rail(
    app: &mut NanoPdfApp,
    views: [crate::canvas::ViewSlot; 2],
    ids: [nanopdf_engine::DocId; 2],
    pane_heights: [f32; 2],
    ppp: f32,
    sel: Option<usize>,
    selected_icon_rect: Option<Rect>,
    rail_delta: f32,
    do_post_jump_align: bool,
    rail_scrolled_by_user: bool,
    ctx: &egui::Context,
) {
    let targets = sel.and_then(|sel_idx| app.active_compare().map(|c| diff_targets(c, sel_idx)));
    let mut applied_scroll = false;

    if let (Some(_), Some(icon_r), Some((lt, rt))) = (sel, selected_icon_rect, targets)
        && (lt.is_some() || rt.is_some())
    {
        let icon_top = icon_r.top();
        for ((view_slot, doc_id, side_target), pane_h) in [(views[0], ids[0], lt), (views[1], ids[1], rt)].into_iter().zip(pane_heights) {
            let Some(v) = app.view(view_slot) else { continue };
            if !v.continuous {
                continue;
            }
            // Web SDK 0.2.13: when a diff is selected, only align a pane if that side has a valid
            // resolved target; never overwrite a missing/unaligned side with rail scrollTop.
            let (Some(doc), Some((pg, rect))) = (app.session.get(doc_id), side_target) else {
                continue;
            };
            let Some(sr) = v.compare_target_screen_rect(&doc.info, pg, rect, ppp) else {
                continue;
            };
            let nudge = sr.top() - icon_top;
            let vp = v.viewport_rect();
            let cur = v.last_scroll;
            let max_scroll_y = (pane_h - vp.height()).max(0.0);
            let new_scroll_y = (cur.y + nudge).clamp(0.0, max_scroll_y);
            let actual_shift = new_scroll_y - cur.y;
            let pred_top = sr.top() - actual_shift;
            let pred_bottom = sr.bottom() - actual_shift;
            let in_viewport = vp.is_positive() && pred_bottom > vp.top() + 2.0 && pred_top < vp.bottom() - 2.0;

            let info = doc.info.clone();
            if do_post_jump_align && !in_viewport {
                if let Some(vm) = app.view_mut(view_slot) {
                    vm.reveal_rect(pg, rect.map(|x| x as f32), &info);
                    applied_scroll = true;
                }
            } else if nudge.abs() > 1.5
                && let Some(vm) = app.view_mut(view_slot)
            {
                vm.sync_scroll = Some(vec2(cur.x, new_scroll_y));
                applied_scroll = true;
            }
        }
    } else if rail_scrolled_by_user {
        for view_slot in views {
            if let Some(vm) = app.view_mut(view_slot)
                && vm.continuous
            {
                let cur = vm.last_scroll;
                vm.sync_scroll = Some(vec2(cur.x, (cur.y + rail_delta).max(0.0)));
                applied_scroll = true;
            }
        }
    }

    if let Some(c) = app.active_compare_mut() {
        if do_post_jump_align {
            c.align_after_jump = false;
        }
        if applied_scroll {
            c.rail_driven_frames = 2;
            ctx.request_repaint();
        }
    }
}
