//! Home tab: recommended tools, open card, pinned folders and recent files (local only, never
//! another app's list).

use egui::{Align2, CornerRadius, Rect, Sense, Stroke, vec2};
use nanopdf_engine::catalog;

use crate::theme::{self, Tokens};
use crate::{NanoPdfApp, icons, panels::human_size, widgets};

pub mod folders_ui;

const RECOMMENDED: [&str; 5] = ["organize", "comment", "form", "edit", "protect"];
const NANODOC_COMPARE_HUE: [u8; 3] = [0xD6, 0x3B, 0x8F];

enum CardOutcome {
    None,
    Clicked,
    Unpinned,
}

/// A soft shadow that rises on hover and settles when the card is pressed.
pub(crate) fn card_lift(ui: &egui::Ui, t: &Tokens, rect: Rect, press: theme::Press) {
    let lift = press.hover * (1.0 - press.down);
    if lift > 0.04 {
        let shadow = egui::Shadow { offset: [0, 3], blur: (14.0 * lift) as u8, spread: 0, color: t.page_shadow.gamma_multiply(0.85 * lift) };
        ui.painter().add(shadow.as_shape(rect, CornerRadius::same(10)));
    }
}

/// Render a card with the standard lift, styling, icon, title, description, and action.
/// If `allow_unpin` is true, an unpin button is always accessible in the top right corner.
#[allow(clippy::too_many_arguments)]
fn paint_tool_card(
    ui: &mut egui::Ui,
    t: &Tokens,
    id: &str,
    icon: &str,
    hue: [u8; 3],
    title_text: &str,
    blurb: &str,
    allow_unpin: bool,
) -> CardOutcome {
    let (rect, resp) = ui.allocate_exact_size(vec2(190.0, 104.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title_text));
    let press = theme::Press::track(ui, &resp);
    card_lift(ui, t, rect, press);
    let fill = press.fill(t.card, t.hover, t.pressed);
    ui.painter().rect(rect, CornerRadius::same(10), fill, Stroke::new(1.0, t.divider), egui::StrokeKind::Inside);
    let body = rect.translate(press.offset());
    let color = egui::Color32::from_rgb(hue[0], hue[1], hue[2]);
    icons::paint(ui, Rect::from_min_size(body.min + vec2(14.0, 14.0), vec2(22.0, 22.0)), icon, 21.0, color);

    let mut unpin_clicked = false;
    if allow_unpin {
        let unpin_rect = Rect::from_center_size(body.right_top() + vec2(-18.0, 18.0), vec2(22.0, 22.0));
        let unpin_resp = ui.interact(unpin_rect, ui.scope_id().with(("unpin_card_btn", id)), Sense::click());
        unpin_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Unpin tool")));
        if unpin_resp.hovered() {
            ui.painter().rect_filled(unpin_rect, CornerRadius::same(4), t.pressed);
        }
        icons::paint(ui, unpin_rect.shrink(4.0), "x", 14.0, t.icon);
        if unpin_resp.on_hover_text(tl!("Unpin from Home")).clicked() {
            unpin_clicked = true;
        }
    }

    let mut title_job = egui::text::LayoutJob::simple_singleline(title_text.to_owned(), theme::semibold(13.5), t.text);
    title_job.wrap = egui::text::TextWrapping { max_width: body.width() - 58.0, max_rows: 1, break_anywhere: true, ..Default::default() };
    let title = ui.fonts_mut(|f| f.layout_job(title_job));
    let title_elided = title.elided;
    ui.painter().galley(body.min + vec2(44.0, 25.0 - title.size().y * 0.5), title, t.text);
    // Fixed-height cards must leave room for their action in every language.
    let mut job = egui::text::LayoutJob::simple(blurb.to_owned(), theme::regular(11.5), t.text_muted, body.width() - 28.0);
    job.wrap.max_rows = 2;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let blurb_elided = galley.elided;
    ui.painter().galley(body.min + vec2(14.0, 46.0), galley, t.text_muted);
    ui.painter().text(body.left_bottom() + vec2(14.0, -14.0), Align2::LEFT_CENTER, tl!("Use now"), theme::medium(12.0), t.accent_text);
    let resp = if title_elided || blurb_elided { resp.on_hover_text(format!("{title_text}\n{blurb}")) } else { resp };
    if unpin_clicked {
        CardOutcome::Unpinned
    } else if theme::hand(resp).clicked() {
        CardOutcome::Clicked
    } else {
        CardOutcome::None
    }
}

/// Render a single catalog tool card. Returns `Some(g.id)` when unpinned.
fn tool_card(app: &mut NanoPdfApp, ui: &mut egui::Ui, t: &Tokens, g: &'static catalog::ToolGroup, allow_unpin: bool) -> Option<&'static str> {
    let blurb = g.sections.first().map(|s| s.items.iter().take(3).map(|i| tl!(i.label)).collect::<Vec<_>>().join(" · ")).unwrap_or_default();
    match paint_tool_card(ui, t, g.id, g.icon, g.hue, tl!(g.label), &blurb, allow_unpin) {
        CardOutcome::Unpinned => Some(g.id),
        CardOutcome::Clicked => {
            app.select_tool(g.id);
            None
        }
        CardOutcome::None => None,
    }
}

/// Render the NanoDoc Document Compare card that opens the Compare Files dialog.
fn nanodoc_compare_card(app: &mut NanoPdfApp, ui: &mut egui::Ui, t: &Tokens) {
    if matches!(
        paint_tool_card(
            ui,
            t,
            "nanodoc_compare",
            "git-compare",
            NANODOC_COMPARE_HUE,
            tl!("NanoDoc Document Compare"),
            tl!("Highlight differences between two documents"),
            false,
        ),
        CardOutcome::Clicked
    ) {
        app.open_compare_dialog();
    }
}

/// Draw the Home page with the welcome text, community card and recent documents.
pub fn show(app: &mut NanoPdfApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin { left: 36, right: 36, top: 28, bottom: 28 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(crate::brand::image(42.0));
                ui.label(egui::RichText::new(tl!("Welcome to NanoPDF")).font(theme::semibold(24.0)));
            });
            ui.label(
                egui::RichText::new(tl!("An open-source PDF workbench — local, private, and scriptable."))
                    .color(t.text_muted)
                    .font(theme::regular(14.0)),
            );
            ui.add_space(14.0);
            if !app.community_card_closed {
                egui::Frame::NONE
                    .fill(t.card)
                    .stroke(Stroke::new(1.0, t.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(tl!("NanoDoc resources")).font(theme::semibold(15.0)));
                                ui.label(
                                    egui::RichText::new(tl!("NanoDoc service documentation and the upstream open-source community."))
                                        .color(t.text_muted),
                                );
                            });
                            // Closed for this run only: the card is back on the next launch.
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                if icons::button(ui, "x", 24.0, false, tl!("Close")).clicked() {
                                    app.community_card_closed = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        if let Some(cmd) = widgets::community_links(ui) {
                            app.execute(cmd);
                        }
                    });
                ui.add_space(22.0);
            }

            egui::Frame::NONE
                .fill(t.card)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new(tl!("Recommended tools")).font(theme::semibold(15.0)));
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                        nanodoc_compare_card(app, ui, &t);
                        for id in RECOMMENDED {
                            if app.is_tool_pinned(id) {
                                continue;
                            }
                            let Some(g) = catalog::group(id) else { continue };
                            tool_card(app, ui, &t, g, false);
                        }
                        let (rect, resp) = ui.allocate_exact_size(vec2(170.0, 104.0), Sense::click());
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Open file")));
                        let press = theme::Press::track(ui, &resp);
                        card_lift(ui, &t, rect, press);
                        ui.painter().rect(
                            rect,
                            CornerRadius::same(10),
                            press.fill(t.pasteboard, t.hover, t.pressed),
                            Stroke::new(1.0, t.divider),
                            egui::StrokeKind::Inside,
                        );
                        let body = rect.translate(press.offset());
                        icons::paint(ui, Rect::from_center_size(body.center() - vec2(0.0, 16.0), vec2(28.0, 28.0)), "folder-open", 26.0, t.icon);
                        ui.painter().text(body.center() + vec2(0.0, 22.0), Align2::CENTER_CENTER, tl!("Open file"), theme::semibold(13.0), t.text);
                        if theme::hand(resp).clicked() {
                            app.open_dialog();
                        }
                    });
                });

            ui.add_space(26.0);
            let mut unpin_tool = None;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tl!("Pinned Tools")).font(theme::semibold(17.0)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::ghost_button(ui, "pin", tl!("Pin a tool…")).clicked() {
                        app.dialog = Some(crate::Dialog::PinTool);
                    }
                });
            });
            ui.add_space(4.0);
            if app.pinned_tools.is_empty() {
                ui.label(egui::RichText::new(tl!("Pin your favorite tools here for quick access.")).color(t.text_muted));
            } else {
                ui.add_space(6.0);
                let pinned = app.pinned_tools.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                    for id in &pinned {
                        let Some(g) = catalog::group(id) else { continue };
                        if let Some(to_unpin) = tool_card(app, ui, &t, g, true) {
                            unpin_tool = Some(to_unpin);
                        }
                    }
                });
            }
            if let Some(id) = unpin_tool {
                app.unpin_tool(id);
            }

            #[cfg(not(target_arch = "wasm32"))]
            {
                ui.add_space(26.0);
                crate::folders_ui::section(app, ui);
            }

            let mut clear = false;
            let has_recent = !app.recent.is_empty() || !app.recent_compares.is_empty();
            // Preferences can turn the list off (#5572).
            if app.recent_limit > 0 {
                ui.add_space(26.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tl!("Recent")).font(theme::semibold(17.0)));
                    if has_recent {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let resp = widgets::ghost_button(ui, "trash-2", tl!("Clear"));
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Clear Recent Files")));
                            clear = resp.on_hover_text(tl!("Clear Recent Files")).clicked();
                        });
                    }
                });
                ui.add_space(8.0);
                if !has_recent {
                    ui.label(egui::RichText::new(tl!("Files you open in NanoPDF appear here. Drop a PDF anywhere to open it.")).color(t.text_muted));
                }
            }
            enum HomeRecentEntry<'a> {
                File { file: &'a crate::RecentFile, ts: i64, seq: usize },
                Compare { cmp: &'a crate::RecentCompare, ts: i64, seq: usize },
            }
            let mut entries: Vec<HomeRecentEntry<'_>> = Vec::with_capacity(app.recent.len() + app.recent_compares.len());
            for (i, c) in app.recent_compares.iter().enumerate() {
                entries.push(HomeRecentEntry::Compare { cmp: c, ts: c.timestamp_ms, seq: i });
            }
            let file_offset = app.recent_compares.len();
            for (i, r) in app.recent.iter().enumerate() {
                let ts = app.recent_timestamps.get(&r.path).copied().unwrap_or(0);
                entries.push(HomeRecentEntry::File { file: r, ts, seq: file_offset + i });
            }
            entries.sort_by_key(|e| match e {
                HomeRecentEntry::File { ts, seq, .. } | HomeRecentEntry::Compare { ts, seq, .. } => (std::cmp::Reverse(*ts), *seq),
            });

            let mut open_file = None;
            let mut remove_file = None;
            let mut open_compare = None;
            let mut remove_compare = None;
            for entry in entries.into_iter().take(app.recent_limit) {
                let (title, subtitle, tooltip, icon_name, icon_color, detail_text, remove_salt): (
                    String,
                    String,
                    String,
                    &'static str,
                    egui::Color32,
                    String,
                    egui::Id,
                ) = match entry {
                    HomeRecentEntry::File { file: r, .. } => (
                        r.name.clone(),
                        r.path.clone(),
                        r.path.clone(),
                        "file-text",
                        egui::Color32::from_rgb(0xE0, 0x3E, 0x3E),
                        format!("{}  ·  {}", crate::i18n::trn(crate::i18n::current(), r.pages as u64, "{n} page", "{n} pages"), human_size(r.size)),
                        ui.scope_id().with(("remove-recent", &r.path)),
                    ),
                    HomeRecentEntry::Compare { cmp: c, .. } => {
                        let prefix = if c.nanodoc { tl!("NanoDoc Document Compare") } else { tl!("Document Compare") };
                        let detail = match c.diff_count {
                            Some(0) => format!("{prefix}  ·  {}", tl!("No differences")),
                            Some(n) => {
                                let count_text = crate::i18n::trn(crate::i18n::current(), n as u64, "{n} difference", "{n} differences");
                                format!("{prefix}  ·  {count_text}")
                            }
                            None => prefix.to_owned(),
                        };
                        (
                            c.label(),
                            format!("{}  ·  {}", c.old_path, c.new_path),
                            format!("{}\n{}", c.old_path, c.new_path),
                            "git-compare",
                            egui::Color32::from_rgb(0xD6, 0x3B, 0x8F),
                            detail,
                            ui.scope_id().with(("remove-recent-compare", &c.old_path, &c.new_path)),
                        )
                    }
                };
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &title));
                let press = theme::Press::track(ui, &resp);
                // The row, not its response: the pointer stays "in" the row over its remove button.
                let hovered = ui.rect_contains_pointer(rect);
                if hovered && press.hover < 0.04 && press.down < 0.04 {
                    // The remove button sits in the row, so the row response may not be hovered.
                    ui.painter().rect_filled(rect, CornerRadius::same(8), t.hover);
                } else {
                    press.wash(ui, rect, 8, false);
                }
                if hovered {
                    // Remove just this entry from the list (#430); files themselves are untouched.
                    let x_rect = Rect::from_center_size(rect.right_center() - vec2(26.0, 0.0), vec2(28.0, 28.0));
                    let x = ui.interact(x_rect, remove_salt, Sense::click());
                    let label = crate::i18n::fmt(tl!("Remove {name} from Recent"), &[("name", &title)]);
                    x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                    if x.hovered() {
                        ui.painter().rect_filled(x_rect, CornerRadius::same(6), t.pressed);
                    }
                    icons::paint(ui, x_rect.shrink(6.0), "x", 16.0, t.icon);
                    if x.on_hover_text(tl!("Remove from Recent")).clicked() {
                        match entry {
                            HomeRecentEntry::File { file: r, .. } => remove_file = Some(r.path.clone()),
                            HomeRecentEntry::Compare { cmp: c, .. } => remove_compare = Some((c.old_path.clone(), c.new_path.clone())),
                        }
                    }
                }
                let body = rect.translate(press.offset());
                icons::paint(ui, Rect::from_min_size(body.min + vec2(10.0, 11.0), vec2(24.0, 24.0)), icon_name, 22.0, icon_color);
                // Room on the right for the remove button.
                let detail =
                    ui.painter().text(body.right_center() - vec2(48.0, 0.0), Align2::RIGHT_CENTER, detail_text, theme::regular(12.0), t.text_muted);
                // The name and path stop short of the detail text; hovering shows the full path(s).
                let width = detail.left() - 16.0 - (body.left() + 46.0);
                widgets::row_text(ui, body.min + vec2(46.0, 15.0), title.as_str(), theme::medium(13.5), t.text, width);
                widgets::row_text(ui, body.min + vec2(46.0, 32.0), subtitle.as_str(), theme::regular(11.0), t.text_faint, width);
                if theme::hand(resp).on_hover_text(&tooltip).clicked() {
                    match entry {
                        HomeRecentEntry::File { file: r, .. } => open_file = Some(r.path.clone()),
                        HomeRecentEntry::Compare { cmp: c, .. } => open_compare = Some(c.clone()),
                    }
                }
            }
            if let Some(p) = open_file {
                app.open_recent(&p);
            }
            if let Some(cmp) = open_compare {
                app.open_recent_compare(&cmp);
            }
            if let Some(p) = remove_file {
                app.recent.retain(|r| r.path != p);
                app.recent_timestamps.remove(&p);
            }
            if let Some((old_p, new_p)) = remove_compare {
                app.recent_compares.retain(|c| !c.matches_pair(&old_p, &new_p));
            }
            if clear {
                app.execute("file.clear_recent");
            }
            ui.add_space(20.0);
            widgets::section_title(ui, tl!("Privacy"));
            ui.label(
                egui::RichText::new(tl!("NanoPDF works offline. No telemetry, no account, and no cloud processing unless you add a provider."))
                    .color(t.text_muted),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review_home_harness() -> egui_kittest::Harness<'static, NanoPdfApp> {
        crate::i18n::set_current(crate::i18n::Lang::EN);
        let mut app = NanoPdfApp::new();
        app.pinned_tools = vec!["edit".into()];
        let mut fonts = false;
        egui_kittest::Harness::builder().with_size(vec2(1500.0, 1200.0)).build_ui_state(
            move |ui, app| {
                if !fonts {
                    ui.ctx().set_fonts(theme::font_definitions());
                    fonts = true;
                }
                show(app, ui);
            },
            app,
        )
    }

    #[test]
    fn review_pinned_recommended_tools_appear_once() {
        use egui_kittest::kittest::Queryable;
        let mut h = review_home_harness();
        h.run_steps(3);
        assert_eq!(h.get_all_by_label("Edit a PDF").count(), 1);
    }

    #[test]
    fn review_a_pinned_tool_can_be_unpinned_without_hover() {
        use egui_kittest::kittest::Queryable;
        let mut h = review_home_harness();
        h.run_steps(3);
        h.get_by_label("Unpin tool").click();
        h.run_steps(2);
        assert!(h.state().pinned_tools.is_empty());
    }

    #[test]
    fn translated_card_description_leaves_room_for_the_action() {
        let de = crate::i18n::Lang::from_code("de").unwrap();
        crate::i18n::set_current(de);
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::font_definitions());
        let mut app = NanoPdfApp::new();
        let blurb = catalog::group("form")
            .unwrap()
            .sections
            .first()
            .unwrap()
            .items
            .iter()
            .take(3)
            .map(|item| crate::i18n::tr(de, item.label))
            .collect::<Vec<_>>()
            .join(" · ");
        let output = ctx
            .run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() }, |ui| {
                show(&mut app, ui)
            });
        crate::i18n::set_current(crate::i18n::Lang::EN);
        let text_shapes: Vec<_> =
            output.shapes.iter().filter_map(|shape| if let egui::Shape::Text(text) = &shape.shape { Some(text) } else { None }).collect();
        let description = text_shapes.iter().find(|text| text.galley.job.text == blurb).unwrap();
        let action = text_shapes
            .iter()
            .find(|text| text.galley.job.text == crate::i18n::tr(de, "Use now") && (text.pos.x - description.pos.x).abs() < 0.1)
            .unwrap();
        assert!(description.galley.rows.len() <= 2);
        assert!(
            description.pos.y + description.galley.size().y + 4.0 <= action.pos.y,
            "the translated description must leave a visible gap before its action"
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn nanodoc_compare_card_is_first_in_recommended_tools() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut h = review_home_harness();
        h.run_steps(3);
        let compare_node = h.get_by_label("NanoDoc Document Compare");
        let organize_node = h.get_by_label("Organize pages");
        let compare_rect = compare_node.accesskit_node().raw_bounds().unwrap();
        let organize_rect = organize_node.accesskit_node().raw_bounds().unwrap();
        assert!(compare_rect.x1 <= organize_rect.x0, "NanoDoc Document Compare must appear before Organize pages");

        let zh = crate::i18n::Lang::from_code("zh-hans").unwrap();
        crate::i18n::set_current(zh);
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::font_definitions());
        let mut app = NanoPdfApp::new();
        let output = ctx
            .run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() }, |ui| {
                show(&mut app, ui)
            });
        crate::i18n::set_current(crate::i18n::Lang::EN);
        let texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|shape| if let egui::Shape::Text(text) = &shape.shape { Some(text.galley.job.text.clone()) } else { None })
            .collect();
        assert!(texts.iter().any(|s| s == "NanoDoc 文档对比"));
        assert!(texts.iter().any(|s| s == "高亮展示两份文档差异"));
        output.drop_without_applying_deltas();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn nanodoc_compare_card_opens_compare_dialog_and_compares() {
        use egui_kittest::kittest::{NodeT, Queryable};

        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDir(std::env::temp_dir().join(format!("nanopdf-home-compare-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).unwrap();
        let s = nanopdf_engine::Session::new();
        let v1 = s.create_from_text("t", "Clause one baseline").unwrap().to_vec();
        let v2 = s.create_from_text("t", "Clause one updated").unwrap().to_vec();
        let old_path = dir.0.join("old.pdf");
        let new_path = dir.0.join("new.pdf");
        std::fs::write(&old_path, &v1).unwrap();
        std::fs::write(&new_path, &v2).unwrap();

        let mut h = egui_kittest::Harness::builder().with_size(vec2(1400.0, 1600.0)).build_eframe(move |_| {
            let mut app = NanoPdfApp::new();
            app.set_option("language", "en").unwrap();
            app
        });
        h.run_steps(3);
        let home_card = h
            .query_all_by_label("NanoDoc Document Compare")
            .max_by_key(|n| n.accesskit_node().raw_bounds().unwrap().x0 as i32)
            .expect("Home NanoDoc Document Compare card");
        home_card.click();
        h.run_steps(3);

        assert_eq!(h.state().dialog, Some(crate::Dialog::CompareFiles), "must open the Compare Files dialog first");
        assert!(h.state().compare_draft.nanodoc_enabled);
        h.get_by_label("Compare Files");
        h.get_by_label("Old file:");
        h.get_by_label("New file:");

        h.state_mut().compare_draft.old = Some(crate::compare_ui::CompareSource::Path(old_path));
        h.state_mut().compare_draft.new = Some(crate::compare_ui::CompareSource::Path(new_path));
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
        for _ in 0..80 {
            h.run_steps(1);
            if h.state().dialog.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(h.state().dialog.is_none());
        assert!(h.state().nanodoc_login_open(), "signed-out compare must automatically open NanoDoc sign-in");
        assert!(h.state().active_compare_session().is_some_and(|s| s.pending_login_enable));
        h.state_mut().cancel_nanodoc_login();
        for _ in 0..80 {
            h.run_steps(1);
            if h.state().active_compare_session().is_some_and(|s| s.pending_local.is_none() && s.state.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(h.state().right, Some(crate::RightPanel::Compare));
        assert!(h.state().active_compare().is_some());
        assert!(!h.state().views[0].compare_marks.is_empty());

        h.get_by_label("Exit compare").click();
        h.run_steps(3);
        assert!(h.state().views.is_empty(), "Exit compare must close the comparison window and return to Home");
        assert!(h.state().active.is_none());
        assert!(h.state().compare_sessions.is_empty());
        assert!(h.state().right.is_none());
        assert!(h.state().recent.is_empty(), "comparing disk files must not clutter standalone Recent files");
        assert_eq!(h.state().recent_compares.len(), 1);
        assert_eq!(h.state().recent_compares[0].label(), "old.pdf → new.pdf");
        h.get_by_label_contains("Welcome to NanoPDF");

        // Clicking the comparison record in Recent enters the dual-document compare view directly.
        h.get_by_label("old.pdf → new.pdf").click();
        for _ in 0..80 {
            h.run_steps(1);
            if h.state().active_compare_session().is_some_and(|s| s.pending_local.is_none() && s.state.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(h.state().dialog.is_none(), "opening a recent compare record must skip file selection dialog");
        assert_eq!(h.state().views.len(), 1);
        assert_eq!(h.state().right, Some(crate::RightPanel::Compare));
        assert!(h.state().active_compare().is_some_and(|c| c.side_by_side));
        assert!(!h.state().views[0].compare_marks.is_empty());
        assert!(h.state().recent.is_empty());
    }
}
