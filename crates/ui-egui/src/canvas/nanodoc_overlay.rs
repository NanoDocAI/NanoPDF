//! Service block display and an explicit copy button. Block bodies never capture input.
use super::{Align2, Color32, PageXform, Rect, Stroke};
use crate::{
    page_cursor::Layer,
    page_router::{Hit, Owner},
};
use nanopdf_engine::nanodoc::{NanoDocLayoutRegion, NanoDocSelection};

// The middle violet stop of the original NanoDoc logo (assets/app-icon/nanopdf.svg).
pub(crate) const LAYOUT_COLOR: Color32 = Color32::from_rgb(0x67, 0x63, 0xF6);
const MAX_VISIBLE_BOXES: usize = 20_000;
const MAX_LABELS: usize = 500;
const BUTTON_SIZE: f32 = 28.0;
const BUTTON_GAP: f32 = 4.0;

pub(super) fn paint(painter: &egui::Painter, layer: &NanoDocSelection, page: usize, xf: &PageXform, hovered: Option<(usize, usize)>) {
    let clip = painter.clip_rect().intersect(xf.rect);
    if !clip.is_positive() {
        return;
    }
    let painter = painter.with_clip_rect(clip);
    let mut visible = layer.layout_regions(page).iter().enumerate().filter(|(_, block)| xf.view_rect(block.rect).intersects(clip));
    for (index, (region, block)) in visible.by_ref().take(MAX_VISIBLE_BOXES).enumerate() {
        let points = screen_quad(xf, block.quad);
        painter.add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.5, LAYOUT_COLOR)));
        if index < MAX_LABELS && hovered != Some((page, region)) {
            let bounds = Rect::from_points(&points).intersect(clip);
            let label = format!("{} {}", block.order.saturating_add(1), block.kind);
            let galley = painter.layout_no_wrap(label, egui::FontId::proportional(11.0), Color32::WHITE);
            let at = egui::pos2(bounds.left(), (bounds.top() - galley.size().y - 2.0).max(clip.top()));
            painter.rect_filled(Rect::from_min_size(at, galley.size() + egui::vec2(6.0, 2.0)), 2, LAYOUT_COLOR);
            painter.galley(at + egui::vec2(3.0, 1.0), galley, Color32::WHITE);
        }
    }
    if visible.next().is_some() {
        painter.text(
            clip.left_bottom() + egui::vec2(8.0, -8.0),
            Align2::LEFT_BOTTOM,
            tl!("Overlay display limit reached; zoom in to inspect fewer boxes."),
            egui::FontId::proportional(12.0),
            LAYOUT_COLOR,
        );
    }
}

pub(crate) fn button_rect(block: &NanoDocLayoutRegion, xf: &PageXform, clip: Rect) -> Option<Rect> {
    let bounds = Rect::from_points(&screen_quad(xf, block.quad));
    if !bounds.intersect(clip.intersect(xf.rect)).is_positive() || clip.width() < BUTTON_SIZE || clip.height() < BUTTON_SIZE {
        return None;
    }
    let x = (bounds.right() - BUTTON_SIZE).clamp(clip.left(), clip.right() - BUTTON_SIZE);
    let y = bounds.top().clamp(clip.top(), clip.bottom() - BUTTON_SIZE);
    // Keep the button screen-sized in the reading viewport, even outside a tiny PDF page.
    // Prefer an outer edge; a block covering the viewport still keeps an accessible button.
    [
        egui::pos2(bounds.right() + BUTTON_GAP, y),
        egui::pos2(bounds.left() - BUTTON_GAP - BUTTON_SIZE, y),
        egui::pos2(x, bounds.top() - BUTTON_GAP - BUTTON_SIZE),
        egui::pos2(x, bounds.bottom() + BUTTON_GAP),
    ]
    .into_iter()
    .map(|at| Rect::from_min_size(at, egui::Vec2::splat(BUTTON_SIZE)))
    .find(|rect| clip.contains_rect(*rect))
    .or_else(|| {
        Some(Rect::from_min_size(
            egui::pos2((bounds.right() + BUTTON_GAP).clamp(clip.left(), clip.right() - BUTTON_SIZE), y),
            egui::Vec2::splat(BUTTON_SIZE),
        ))
    })
}

pub(super) fn update_hover(view: &mut super::DocView, frame: &super::PageFrame<'_>, clip: Rect) {
    let previous = view.nanodoc_hover;
    view.nanodoc_hover = frame
        .env
        .nanodoc
        .filter(|_| matches!(frame.env.tool, crate::QuickTool::Select | crate::QuickTool::ColumnSelect) && frame.env.unobstructed)
        .and_then(|layer| {
            if let Some((page, _)) = previous
                && let Some(Owner::NanoDocCopy { element, region }) = view.router.owner(page)
                && layer.layout_regions(page).get(region).is_some_and(|block| block.element == element)
            {
                return Some((page, region));
            }
            // The previous page goes first so moving onto its button outside the paper
            // keeps that target, including when the button extends over another page.
            previous.map(|(page, _)| page).into_iter().chain(frame.env.visible_pages.iter().copied()).find_map(|page| {
                let info = frame.env.info.pages.get(page)?;
                let rect = super::snap_to_pixels(frame.env.rects.get(page)?.translate(frame.origin.to_vec2()), frame.env.ppp);
                let clip = clip.intersect(frame.visible);
                let xf = PageXform { rect, rot: view.page_rotation(page), pw: info.width.max(1.0), ph: info.height.max(1.0) };
                hover(layer, page, &xf, clip, frame.ptr.pos, previous).map(|region| (page, region))
            })
        });
}

/// Hover is display state only. Retain the old target while moving onto its button.
pub(super) fn hover(
    layer: &NanoDocSelection,
    page: usize,
    xf: &PageXform,
    clip: Rect,
    pointer: Option<egui::Pos2>,
    previous: Option<(usize, usize)>,
) -> Option<usize> {
    let p = pointer.filter(|p| clip.contains(*p))?;
    if let Some((old_page, region)) = previous.filter(|(old_page, _)| *old_page == page)
        && let Some(block) = layer.layout_regions(old_page).get(region)
        && layer.can_copy_element(block.element)
        && button_rect(block, xf, clip).is_some_and(|rect| rect.expand(BUTTON_GAP).contains(p))
    {
        return Some(region);
    }
    if !xf.rect.contains(p) {
        return None;
    }
    layer.layout_regions(page).iter().enumerate().rev().find(|(_, block)| contains(&screen_quad(xf, block.quad), p)).map(|(region, _)| region)
}

/// Only the button is a routing target. Native text, links, comments and fields keep their layers.
pub(super) fn hit(layer: &NanoDocSelection, page: usize, xf: &PageXform, clip: Rect, hovered: Option<(usize, usize)>, p: egui::Pos2) -> Option<Hit> {
    let (_, region) = hovered.filter(|(on_page, _)| *on_page == page)?;
    let block = layer.layout_regions(page).get(region)?;
    if !layer.can_copy_element(block.element) || !button_rect(block, xf, clip)?.contains(p) {
        return None;
    }
    // Painted after page content: its cursor and press must win over the content underneath.
    let mut hit = Hit::new(Owner::NanoDocCopy { element: block.element, region }, Layer::Overlay, egui::CursorIcon::PointingHand);
    hit.tip = Some(copy_label(block).to_owned());
    Some(hit)
}

fn copy_label(block: &NanoDocLayoutRegion) -> &'static str {
    // Table metadata also covers service types that carry a table_body under another name.
    if block.table.is_some() {
        return tl!("Copy entire table");
    }
    match block.kind.to_ascii_lowercase().as_str() {
        "table" => tl!("Copy entire table"),
        "paragraph" | "text" => tl!("Copy entire paragraph"),
        "formula" | "equation" | "display_formula" | "inline_formula" | "interline_equation" | "isolated_formula" => tl!("Copy entire formula"),
        "title" | "heading" => tl!("Copy entire heading"),
        "list" => tl!("Copy entire list"),
        "figure" | "image" => tl!("Copy entire figure"),
        "caption" => tl!("Copy entire caption"),
        "code" => tl!("Copy entire code snippet"),
        "footnote" => tl!("Copy entire footnote"),
        "header" => tl!("Copy entire header"),
        "footer" => tl!("Copy entire footer"),
        _ => tl!("Copy all content"),
    }
}

pub(super) fn input(view: &mut super::DocView, frame: &super::PageFrame<'_>, page: usize, xf: &PageXform, clip: Rect) -> bool {
    let Some(Owner::NanoDocCopy { element, region }) = view.router.owner(page) else { return false };
    if frame.resp.clicked()
        && frame.env.nanodoc.is_some_and(|layer| {
            layer.layout_regions(page).get(region).is_some_and(|block| block.element == element && release_inside(block, xf, clip, frame.ptr.pos))
        })
    {
        view.pending_nanodoc_copy = Some(element);
    }
    true
}

/// A captured button activates only when released inside its current visible bounds.
fn release_inside(block: &NanoDocLayoutRegion, xf: &PageXform, clip: Rect, pointer: Option<egui::Pos2>) -> bool {
    pointer.is_some_and(|point| button_rect(block, xf, clip).is_some_and(|rect| rect.contains(point)))
}

pub(super) fn paint_hover(
    ui: &mut egui::Ui,
    layer: &NanoDocSelection,
    page: usize,
    xf: &PageXform,
    hovered: Option<(usize, usize)>,
    can_copy: bool,
    show_layout: bool,
) {
    let Some((active_page, region)) = hovered else { return };
    let Some(anchor) = layer.layout_regions(active_page).get(region) else { return };
    let clip = ui.clip_rect().intersect(xf.rect);
    if !clip.is_positive() {
        return;
    }
    let painter = ui.painter().with_clip_rect(clip);
    // The same logical table ID drives whole-element copying. Independent tables stay separate.
    for block in
        layer.layout_regions(page).iter().filter(|block| block.element == anchor.element || anchor.table.is_some_and(|id| block.table == Some(id)))
    {
        let points = screen_quad(xf, block.quad);
        if Rect::from_points(&points).intersects(clip) {
            painter.add(egui::Shape::convex_polygon(points.to_vec(), LAYOUT_COLOR.gamma_multiply(0.09), Stroke::new(1.5, LAYOUT_COLOR)));
        }
    }
    // One copy button follows the exact hovered location, even when it has several siblings.
    if active_page != page {
        return;
    }
    let block = anchor;
    let points = screen_quad(xf, block.quad);
    let bounds = Rect::from_points(&points);
    let text = if show_layout { format!("{} {}", block.order.saturating_add(1), block.kind) } else { block.kind.clone() };
    let mut label = egui::text::LayoutJob::simple(text, egui::FontId::proportional(11.0), Color32::WHITE, f32::INFINITY);
    label.wrap = egui::text::TextWrapping { max_width: (clip.width() - 6.0).max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    let galley = painter.layout_job(label);
    let size = (galley.size() + egui::vec2(6.0, 4.0)).min(clip.size());
    let at =
        egui::pos2(bounds.left().clamp(clip.left(), clip.right() - size.x), (bounds.top() - size.y - 2.0).clamp(clip.top(), clip.bottom() - size.y));
    // Display only: the type badge never takes a native text-selection press.
    painter.rect_filled(Rect::from_min_size(at, size), 2, LAYOUT_COLOR);
    painter.galley(at + egui::vec2(3.0, 2.0), galley, Color32::WHITE);
    // Block geometry stays clipped to the paper; the button uses the reading viewport.
    let button_clip = ui.clip_rect();
    if layer.can_copy_element(anchor.element)
        && let Some(rect) = button_rect(block, xf, button_clip)
    {
        ui.painter().rect_filled(rect, 4, if can_copy { LAYOUT_COLOR } else { Color32::GRAY });
        // Existing licensed Lucide asset, painted without allocating an input widget.
        let mut icon_ui = ui.new_child(egui::UiBuilder::new().max_rect(button_clip));
        icon_ui.set_clip_rect(button_clip);
        crate::icons::paint(&icon_ui, rect, "copy", 16.0, Color32::WHITE);
    }
}

fn screen_quad(xf: &PageXform, quad: [[f32; 2]; 4]) -> [egui::Pos2; 4] {
    quad.map(|[x, y]| xf.norm_to_screen(x / xf.pw.max(1.0), y / xf.ph.max(1.0)))
}
fn contains(points: &[egui::Pos2; 4], p: egui::Pos2) -> bool {
    let mut sign = 0.0f32;
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)).take(4) {
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross.abs() <= 0.001 {
            continue;
        }
        if sign != 0.0 && cross.signum() != sign {
            return false;
        }
        sign = cross.signum();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use nanopdf_engine::{Session, nanodoc::ParseResult};
    fn layer() -> NanoDocSelection {
        let mut session = Session::new();
        let bytes = session.create_blank(200., 200., 1).unwrap();
        let id = session.open("hover.pdf", None, bytes, None).unwrap();
        NanoDocSelection::from_result(
            session.get(id).unwrap(),
            &ParseResult {
                markdown: String::new(),
                result_json: Some(
                    serde_json::json!({"items":[{"type":"paragraph","text":"Complete paragraph","locations":[{"page":1,"box":[20,40,180,60]}]}]}),
                ),
            },
        )
        .unwrap()
    }
    fn table_layer() -> NanoDocSelection {
        let mut session = Session::new();
        let bytes = session.create_blank(200., 200., 3).unwrap();
        let id = session.open("table-parts.pdf", None, bytes, None).unwrap();
        NanoDocSelection::from_result(
            session.get(id).unwrap(),
            &ParseResult {
                markdown: String::new(),
                result_json: Some(serde_json::json!({"items":[
                    {"type":"table","table_body":"<table><tr><td>Full table</td></tr></table>","locations":[
                        {"page":1,"box":[20,30,120,60]}, {"page":1,"box":[20,90,120,120]}, {"page":2,"box":[20,30,120,60]}
                    ]},
                    {"type":"table","table_body":"<table><tr><td>Other table</td></tr></table>","locations":[{"page":1,"box":[140,30,170,60]}]}
                ]})),
            },
        )
        .unwrap()
    }
    #[test]
    fn whole_table_hover_paints_every_copy_location_and_only_one_button() {
        let layer = table_layer();
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        for hovered in [Some((0, 0)), Some((0, 1)), Some((1, 0))] {
            for (page, expected) in [(0, 2), (1, 1), (2, 0)] {
                let mut output = egui::Context::default().run_ui(Default::default(), |ui| paint_hover(ui, &layer, page, &xf, hovered, true, false));
                output.textures_delta.clear();
                let blocks: Vec<_> = output
                    .shapes
                    .iter()
                    .filter(|shape| matches!(&shape.shape, egui::Shape::Path(path) if path.fill == LAYOUT_COLOR.gamma_multiply(0.09)))
                    .collect();
                assert_eq!(blocks.len(), expected, "page={page}, hovered={hovered:?}");
                let buttons: Vec<_> = output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == LAYOUT_COLOR && (rect.rect.size() - egui::Vec2::splat(BUTTON_SIZE)).length() < 0.01)).collect();
                assert_eq!(
                    buttons.len(),
                    usize::from(hovered.is_some_and(|(active_page, _)| active_page == page)),
                    "page={page}, hovered={hovered:?}"
                );
            }
        }
        let copy = nanopdf_engine::clipboard::build(&layer.whole_element_fragments(0).unwrap()).unwrap();
        assert_eq!(copy.payload.plain_text, "Full table");
    }
    #[test]
    fn whole_table_hover_keeps_the_button_at_the_pointed_location() {
        let layer = table_layer();
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        let second = &layer.layout_regions(0)[1];
        let body = xf.norm_to_screen(0.3, 0.5);
        assert_eq!(hover(&layer, 0, &xf, xf.rect, Some(body), None), Some(1));
        let button = button_rect(second, &xf, xf.rect).unwrap();
        assert!(hit(&layer, 0, &xf, xf.rect, Some((0, 1)), button.center()).is_some());
        assert!(hit(&layer, 0, &xf, xf.rect, Some((1, 0)), button.center()).is_none());
    }
    #[test]
    fn copy_button_cursor_and_press_win_over_page_content() {
        let layer = layer();
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        let button = button_rect(&layer.layout_regions(0)[0], &xf, xf.rect).unwrap();
        let button_hit = hit(&layer, 0, &xf, xf.rect, Some((0, 0)), button.center()).unwrap();
        for tool in [crate::QuickTool::Select, crate::QuickTool::ColumnSelect] {
            for content_layer in [Layer::Text, Layer::Link, Layer::Comment, Layer::Field, Layer::Placed, Layer::Handle, Layer::Editor] {
                let underneath = Hit::new(Owner::Link { index: 0 }, content_layer, egui::CursorIcon::Text);
                let mut router = crate::page_router::PageRouter::default();
                router.press(0, [button_hit.clone(), underneath.clone()], tool);
                assert_eq!(router.owner(0), Some(button_hit.owner), "{tool:?}: {content_layer:?}");
                let ctx = egui::Context::default();
                let mut cursor = crate::page_cursor::PageCursor::default();
                cursor.claim_with_tip(button_hit.layer, button_hit.icon, button_hit.tip.clone());
                cursor.claim(underneath.layer, underneath.icon);
                let mut tip = None;
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| tip = cursor.resolve(ui.ctx(), tool));
                // No renderer consumes the font texture in this cursor-only test.
                output.textures_delta.clear();
                assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::PointingHand, "{tool:?}: {content_layer:?}");
                assert_eq!(tip, button_hit.tip);
            }
        }
    }

    #[test]
    fn hover_buttons_follow_rotation_zoom_and_clip_without_capturing_block_bodies() {
        let layer = layer();
        let block = &layer.layout_regions(0)[0];
        for rot in [0., 30., 90., 180., 270.] {
            for scale in [0.5, 1., 2.] {
                let xf = PageXform { rect: Rect::from_min_size(egui::pos2(50., 50.), egui::Vec2::splat(200. * scale)), rot, pw: 200., ph: 200. };
                let clip = xf.rect.shrink(5.);
                let button = button_rect(block, &xf, clip).unwrap();
                assert_eq!(button.size(), egui::Vec2::splat(BUTTON_SIZE));
                assert!(clip.contains_rect(button));
                let body = [0.2, 0.5, 0.8].into_iter().map(|x| xf.norm_to_screen(x, 0.25)).find(|point| !button.contains(*point)).unwrap();
                assert_eq!(hover(&layer, 0, &xf, clip, Some(body), None), Some(0));
                assert_eq!(hover(&layer, 0, &xf, clip, Some(button.center()), Some((0, 0))), Some(0));
                assert!(hit(&layer, 0, &xf, clip, Some((0, 0)), body).is_none());
                assert_eq!(hit(&layer, 0, &xf, clip, Some((0, 0)), button.center()).unwrap().owner, Owner::NanoDocCopy { element: 0, region: 0 });
                assert!(hit(&layer, 0, &xf, clip, None, button.center()).is_none());
                assert_eq!(hover(&layer, 0, &xf, clip, Some(xf.rect.min), Some((0, 0))), None);
            }
        }
    }
    #[test]
    fn zoomed_out_copy_button_uses_the_reading_area_outside_the_page() {
        let layer = layer();
        let block = &layer.layout_regions(0)[0];
        let clip = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 400.));
        for scale in [0.2, 0.05] {
            let xf = PageXform { rect: Rect::from_min_size(egui::pos2(200., 100.), egui::Vec2::splat(200. * scale)), rot: 0., pw: 200., ph: 200. };
            let bounds = Rect::from_points(&screen_quad(&xf, block.quad));
            let button = button_rect(block, &xf, clip).expect("a visible block must keep a copy button at low zoom");
            assert_eq!(button.left(), bounds.right() + BUTTON_GAP);
            assert_eq!(button.top(), bounds.top());
            assert_eq!(button.size(), egui::Vec2::splat(BUTTON_SIZE));
            assert!(clip.contains_rect(button));
            assert!(!xf.rect.contains(button.center()));
            assert_eq!(hover(&layer, 0, &xf, clip, Some(button.center()), Some((0, 0))), Some(0));
            assert!(hit(&layer, 0, &xf, clip, Some((0, 0)), button.center()).is_some());
        }
    }
    #[test]
    fn copy_button_stays_outside_the_block_and_hover_survives_the_gap() {
        let layer = layer();
        let block = &layer.layout_regions(0)[0];
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        let button = button_rect(block, &xf, xf.rect).unwrap();
        let bounds = Rect::from_points(&screen_quad(&xf, block.quad));
        assert!(!button.intersects(bounds), "copy button must not cover element content");
        assert_eq!(button.left(), bounds.right() + BUTTON_GAP);
        assert_eq!(button.top(), bounds.top());
        let gap = egui::pos2((button.left() + bounds.right()) * 0.5, button.center().y);
        assert_eq!(hover(&layer, 0, &xf, xf.rect, Some(gap), Some((0, 0))), Some(0));
        assert!(hit(&layer, 0, &xf, xf.rect, Some((0, 0)), gap).is_none(), "gap is hover-only");
        let clipped = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(bounds.right(), 400.));
        let fallback = button_rect(block, &xf, clipped).unwrap();
        assert!(!fallback.intersects(bounds));
        assert!(clipped.contains_rect(fallback));
        assert!(fallback.right() < bounds.left(), "use the left outer edge when the right edge is clipped");
        let viewport = bounds.shrink(1.);
        let fallback = button_rect(block, &xf, viewport).expect("a block covering the viewport still offers copy");
        assert!(viewport.contains_rect(fallback));
    }
    #[test]
    fn hovered_block_displays_its_service_type_without_enabling_diagnostics() {
        let layer = layer();
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        for hovered in [None, Some((0, 0))] {
            let mut output = egui::Context::default().run_ui(Default::default(), |ui| paint_hover(ui, &layer, 0, &xf, hovered, true, false));
            output.textures_delta.clear();
            let labels: Vec<_> =
                output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "paragraph")).collect();
            assert_eq!(labels.len(), usize::from(hovered.is_some()));
            assert!(labels.iter().all(|shape| xf.rect.contains_rect(shape.clip_rect)));
        }
    }
    #[test]
    fn overlay_painting_clips_and_caps_service_boxes_with_an_explicit_notice() {
        let mut session = Session::new();
        let bytes = session.create_blank(100., 100., 1).unwrap();
        let id = session.open("synthetic-layout.pdf", None, bytes, None).unwrap();
        let parsed = nanodoc_client::SelectionDocument {
            layout: vec![
                nanodoc_client::selection::LayoutRegion {
                    element: 0,
                    page: 0,
                    kind: "figure".into(),
                    rect: [10., 10., 90., 90.],
                    text: "".into(),
                    table: None
                };
                MAX_VISIBLE_BOXES + 1
            ],
            ..Default::default()
        };
        let layer = NanoDocSelection::prepare(session.get(id).unwrap(), parsed).unwrap();
        let xf = PageXform { rect: Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(100., 100.)), rot: 0., pw: 100., ph: 100. };
        let mut output = egui::Context::default().run_ui(Default::default(), |ui| paint(ui.painter(), &layer, 0, &xf, None));
        output.textures_delta.clear();
        let paths: Vec<_> = output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Path(_))).collect();
        assert_eq!(paths.len(), MAX_VISIBLE_BOXES);
        assert!(paths.iter().all(|shape| xf.rect.contains_rect(shape.clip_rect)));
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text().starts_with("Overlay display limit")))
        );
    }
    #[test]
    fn too_small_or_hidden_page_has_no_copy_button() {
        let layer = layer();
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(200.)), rot: 0., pw: 200., ph: 200. };
        for clip in [Rect::NOTHING, Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20., 200.))] {
            assert!(button_rect(&layer.layout_regions(0)[0], &xf, clip).is_none());
        }
    }
    #[test]
    fn non_copyable_block_hides_copy_button_and_does_not_retain_button_hover() {
        let mut session = Session::new();
        let bytes = session.create_blank(200., 200., 1).unwrap();
        let id = session.open("non-copyable.pdf", None, bytes, None).unwrap();
        let layer = NanoDocSelection::from_result(
            session.get(id).unwrap(),
            &ParseResult {
                markdown: String::new(),
                result_json: Some(serde_json::json!({"items":[
                    {"type":"figure","locations":[{"page":1,"box":[20,40,120,100]}]}
                ]})),
            },
        )
        .unwrap();
        let block = &layer.layout_regions(0)[0];
        assert!(!layer.can_copy_element(block.element));
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        let button = button_rect(block, &xf, xf.rect).unwrap();

        let mut output = egui::Context::default().run_ui(Default::default(), |ui| paint_hover(ui, &layer, 0, &xf, Some((0, 0)), true, false));
        output.textures_delta.clear();
        let copy_buttons: Vec<_> = output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(
                    &shape.shape,
                    egui::Shape::Rect(rect) if (rect.rect.size() - egui::Vec2::splat(BUTTON_SIZE)).length() < 0.01
                )
            })
            .collect();
        assert!(copy_buttons.is_empty(), "non-copyable block must not paint a copy button");
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "figure")),
            "hovering a non-copyable block still displays its type badge"
        );
        assert!(hit(&layer, 0, &xf, xf.rect, Some((0, 0)), button.center()).is_none());
        assert_eq!(hover(&layer, 0, &xf, xf.rect, Some(button.center()), Some((0, 0))), None);
    }
    #[test]
    fn layout_overlay_skips_hovered_label_and_hover_displays_numbered_label() {
        let layer = table_layer();
        let xf = PageXform { rect: Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(400.)), rot: 0., pw: 200., ph: 200. };
        let mut output = egui::Context::default().run_ui(Default::default(), |ui| {
            paint(ui.painter(), &layer, 0, &xf, Some((0, 0)));
            paint_hover(ui, &layer, 0, &xf, Some((0, 0)), true, true);
        });
        output.textures_delta.clear();
        let labels: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert_eq!(labels.iter().filter(|text| text.as_str() == "1 table").count(), 1, "hovered region shows '1 table' once: {labels:?}");
        assert_eq!(labels.iter().filter(|text| text.as_str() == "2 table").count(), 1, "sibling region keeps '2 table': {labels:?}");
        assert_eq!(labels.iter().filter(|text| text.as_str() == "4 table").count(), 1, "unrelated region keeps '4 table': {labels:?}");
        assert!(!labels.iter().any(|text| text.as_str() == "table"), "no duplicate unnumbered hover label: {labels:?}");
    }
}
