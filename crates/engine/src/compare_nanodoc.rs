//! NanoDoc cloud comparison resolution, coordinate mapping, annotation marking, and reporting.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use nanodoc_client::{
    DiffCategory, DiffFilterGroup, NanoDocAnchor, NanoDocDiffData, NanoDocDiffElement, NanoDocDiffId, NanoDocDiffItem, NanoDocDiffRange,
    NanoDocPageLocation, NanoDocRangeGeometry, diff_type_label,
};
use nanopdf_render::{PageInfo, PageRenderer, PageText, RenderConfig, RequestKind};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::nanodoc::PageTransform;
use crate::{Document, Edit, EditError, Markup, NewAnnotation, NoteIcon, Rgb, Session, Shape};

/// A 0-based page and PDF user-space bounding box `[x0, y0, x1, y1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBox {
    pub page: usize,
    pub rect: [f64; 4],
}

/// Diagnostic explaining why exact character highlighting could not be drawn on one side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HighlightDiagnostic {
    #[default]
    Ok,
    NoTextLayer,
    SourceMismatch,
    WhitespaceOnly,
    NoUsableText,
    NoTextContent,
    AnchorNotFound(String),
}

/// Resolved geometry and text for one side (`left` or `right`) of a NanoDoc diff item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedSide {
    /// 0-based pages referenced by elements or anchors, in reading order.
    pub pages: Vec<usize>,
    /// Paragraph / cell / region boxes in PDF user space.
    pub block_boxes: Vec<PageBox>,
    /// Character / range highlight boxes in PDF user space.
    pub span_boxes: Vec<PageBox>,
    /// Missing-side anchor boxes in PDF user space.
    pub anchor_boxes: Vec<PageBox>,
    /// Display text from `ranges[].text` or `source_text`.
    pub display_text: String,
    /// Diagnostic if exact character highlighting could not be computed.
    pub diagnostic: HighlightDiagnostic,
}

impl ResolvedSide {
    /// Primary navigation target box on this side (`span_boxes` -> `block_boxes` -> `anchor_boxes`).
    pub fn primary_target(&self) -> Option<PageBox> {
        self.span_boxes.first().or_else(|| self.block_boxes.first()).or_else(|| self.anchor_boxes.first()).copied()
    }

    /// Primary 0-based page on this side.
    pub fn primary_page(&self) -> Option<usize> {
        self.primary_target().map(|b| b.page).or_else(|| self.pages.first().copied())
    }
}

/// One resolved NanoDoc comparison difference ready for UI rendering, marking, and reporting.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedNanoDocDiffItem {
    pub id: NanoDocDiffId,
    pub main_type: String,
    pub sub_type: Vec<String>,
    pub category: DiffCategory,
    pub group: DiffFilterGroup,
    pub left: ResolvedSide,
    pub right: ResolvedSide,
}

/// Full resolved NanoDoc cloud comparison result.
#[derive(Clone, Debug)]
pub struct NanoDocComparison {
    pub raw: Arc<NanoDocDiffData>,
    pub items: Vec<ResolvedNanoDocDiffItem>,
    /// Per-page clockwise view deskew rotation (degrees) derived from `page_info.rotation`.
    pub left_view_rotations: BTreeMap<usize, f32>,
    pub right_view_rotations: BTreeMap<usize, f32>,
}

impl NanoDocComparison {
    pub fn identical(&self) -> bool {
        self.items.iter().all(|item| item.category == DiffCategory::Equal)
    }

    pub fn count_by_category(&self, category: DiffCategory) -> usize {
        self.items.iter().filter(|item| item.category == category).count()
    }
}

/// Unified result model across local fast comparison and NanoDoc cloud comparison.
#[derive(Clone, Debug)]
pub enum CompareOutcome {
    Local { comparison: nanopdf_compare::Comparison, visual: Vec<(usize, [f64; 4])> },
    NanoDoc(NanoDocComparison),
}

/// Colour for a NanoDoc difference category in shading and PDF annotations.
pub fn nanodoc_colour(category: DiffCategory) -> Rgb {
    match category {
        DiffCategory::Insert => [0.2, 0.75, 0.3],
        DiffCategory::Delete => [0.9, 0.25, 0.25],
        DiffCategory::Replace => [0.2, 0.45, 0.95],
        DiffCategory::Faulty => [0.92, 0.62, 0.12],
        DiffCategory::Format => [0.45, 0.35, 0.88],
        DiffCategory::Equal => [0.25, 0.55, 0.9],
    }
}

/// Convert a NanoDoc top-left-origin rectangle `[x0, y0, x1, y1]` to page view space,
/// accounting for optional OCR deskew `page_rotation`.
fn nanodoc_rect_to_view(info: &PageInfo, rect: [f64; 4], allow_thin: bool, page_rotation: f32) -> Option<[f32; 4]> {
    if !rect.iter().all(|v| v.is_finite() && v.abs() <= 1_000_000.0) {
        return None;
    }
    let [x0, y0, x1, y1] = [rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32];
    if x1 < x0 || y1 < y0 || (!allow_thin && (x1 <= x0 || y1 <= y0)) {
        return None;
    }
    let transform = PageTransform::new(info, page_rotation).ok()?;
    let p0 = transform.point([x0, y0]);
    let p1 = transform.point([x1, y1]);
    if !p0.iter().chain(p1.iter()).all(|v| v.is_finite() && v.abs() <= 1_000_000_000.0) {
        return None;
    }
    let vx0 = p0[0].min(p1[0]);
    let vy0 = p0[1].min(p1[1]);
    let vx1 = p0[0].max(p1[0]);
    let vy1 = p0[1].max(p1[1]);
    (vx1 >= 0.0 && vy1 >= 0.0 && vx0 <= info.width && vy0 <= info.height).then_some([vx0, vy0, vx1, vy1])
}

/// Convert a page view-space rectangle to PDF user space.
fn view_rect_to_user(info: &PageInfo, rect: [f32; 4]) -> [f64; 4] {
    let a = info.view_to_user(rect[0], rect[1]);
    let b = info.view_to_user(rect[2], rect[3]);
    [a[0].min(b[0]) as f64, a[1].min(b[1]) as f64, a[0].max(b[0]) as f64, a[1].max(b[1]) as f64]
}

/// Convert a NanoDoc top-left-origin rectangle `[x0, y0, x1, y1]` to PDF user space using `page_rotation`.
pub fn nanodoc_rect_to_user_with_rotation(info: &PageInfo, rect: [f64; 4], allow_thin: bool, page_rotation: f32) -> Option<[f64; 4]> {
    let view = nanodoc_rect_to_view(info, rect, allow_thin, page_rotation)?;
    Some(view_rect_to_user(info, view))
}

struct LazyPageText<'a> {
    doc: &'a Document,
    renderer: Option<PageRenderer>,
    cache: HashMap<usize, Option<Arc<PageText>>>,
}

impl<'a> LazyPageText<'a> {
    fn new(doc: &'a Document) -> Self {
        Self { doc, renderer: None, cache: HashMap::new() }
    }

    fn page(&mut self, page: usize) -> Option<&PageText> {
        if !self.cache.contains_key(&page) {
            if page >= self.doc.info.pages.len() {
                self.cache.insert(page, None);
            } else {
                let renderer = self.renderer.get_or_insert_with(|| {
                    let config = RenderConfig { password: self.doc.password.as_deref().map(Arc::from), ..Default::default() };
                    PageRenderer::new(self.doc.bytes.clone(), config)
                });
                let res = renderer.render(nanopdf_render::RenderRequest { page, kind: RequestKind::Text, scale: 1.0, ..Default::default() });
                self.cache.insert(page, res.text);
            }
        }
        self.cache.get(&page).and_then(|opt| opt.as_deref())
    }
}

fn push_unique_box(out: &mut Vec<PageBox>, seen: &mut BTreeSet<(usize, [i64; 4])>, item: PageBox) {
    let key = (item.page, item.rect.map(|v| (v * 1000.0).round() as i64));
    if seen.insert(key) {
        out.push(item);
    }
}

fn push_unique_page(pages: &mut Vec<usize>, page: usize) {
    if !pages.contains(&page) {
        pages.push(page);
    }
}

fn decode_entity_token(rest: &str) -> Option<(usize, &'static str)> {
    if rest.starts_with("&nbsp;") {
        Some((6, ""))
    } else if rest.starts_with("&lt;") {
        Some((4, "<"))
    } else if rest.starts_with("&gt;") {
        Some((4, ">"))
    } else if rest.starts_with("&amp;") {
        Some((5, "&"))
    } else if rest.starts_with("&quot;") {
        Some((6, "\""))
    } else if rest.starts_with("&apos;") {
        Some((6, "'"))
    } else {
        None
    }
}

fn push_nfkc_grapheme(grapheme: &str, first_unit: usize, last_unit: usize, norm: &mut String, spans: &mut Vec<(usize, usize)>) {
    for ch in grapheme.nfkc() {
        if !ch.is_whitespace() && ch != '\u{00A0}' && ch != '\u{200B}' {
            norm.push(ch);
            spans.push((first_unit, last_unit));
        }
    }
}

fn normalize_text_with_spans(text: &str) -> (String, Vec<(usize, usize)>) {
    let mut norm = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let mut byte_idx = 0usize;
    let mut scalar_idx = 0usize;
    let mut plain_start_byte = 0usize;
    let mut plain_start_scalar = 0usize;

    let flush_plain = |chunk: &str, mut start_scalar: usize, norm: &mut String, spans: &mut Vec<(usize, usize)>| {
        for g in chunk.graphemes(true) {
            let count = g.chars().count();
            if count > 0 {
                let first = start_scalar;
                let last = start_scalar + count - 1;
                push_nfkc_grapheme(g, first, last, norm, spans);
                start_scalar += count;
            }
        }
    };

    while byte_idx < text.len() {
        if let Some(rest) = text.get(byte_idx..)
            && let Some((token_chars, decoded)) = decode_entity_token(rest)
        {
            if let Some(plain) = text.get(plain_start_byte..byte_idx)
                && !plain.is_empty()
            {
                flush_plain(plain, plain_start_scalar, &mut norm, &mut spans);
            }
            let first = scalar_idx;
            let last = scalar_idx + token_chars - 1;
            if !decoded.is_empty() {
                push_nfkc_grapheme(decoded, first, last, &mut norm, &mut spans);
            }
            byte_idx += rest.chars().take(token_chars).map(char::len_utf8).sum::<usize>();
            scalar_idx += token_chars;
            plain_start_byte = byte_idx;
            plain_start_scalar = scalar_idx;
            continue;
        }
        if let Some(ch) = text.get(byte_idx..).and_then(|s| s.chars().next()) {
            byte_idx += ch.len_utf8();
            scalar_idx += 1;
        } else {
            break;
        }
    }
    if let Some(plain) = text.get(plain_start_byte..)
        && !plain.is_empty()
    {
        flush_plain(plain, plain_start_scalar, &mut norm, &mut spans);
    }
    (norm, spans)
}

fn decode_basic_entities(text: &str) -> String {
    text.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&").replace("&quot;", "\"").replace("&apos;", "'")
}

fn merge_view_glyph_rects(page_text: &PageText, glyph_indices: &[usize]) -> Vec<[f32; 4]> {
    let mut out: Vec<[f32; 4]> = Vec::new();
    let mut last_line: Option<u32> = None;
    for &idx in glyph_indices {
        let Some(glyph) = page_text.glyphs.get(idx) else { continue };
        let r = glyph.rect;
        if !r.iter().all(|v| v.is_finite()) || r[2] <= r[0] || r[3] <= r[1] {
            continue;
        }
        let line = page_text.line_of.get(idx).copied();
        match out.last_mut() {
            Some(prev) if last_line == line && (r[0] - prev[2]).abs() < (r[3] - r[1]).max(4.0) * 2.5 => {
                prev[0] = prev[0].min(r[0]);
                prev[1] = prev[1].min(r[1]);
                prev[2] = prev[2].max(r[2]);
                prev[3] = prev[3].max(r[3]);
            }
            _ => {
                out.push(r);
                last_line = line;
            }
        }
    }
    out
}

struct CandidateGlyph {
    page: usize,
    glyph_idx: usize,
    text: String,
}

fn normalize_candidate_glyphs(glyphs: &[CandidateGlyph]) -> (String, Vec<(usize, usize)>) {
    let mut raw = String::new();
    let mut scalar_to_cand = Vec::new();
    for (cand_idx, g) in glyphs.iter().enumerate() {
        for ch in g.text.chars() {
            raw.push(ch);
            scalar_to_cand.push(cand_idx);
        }
    }
    let (norm, scalar_spans) = normalize_text_with_spans(&raw);
    let cand_spans = scalar_spans
        .into_iter()
        .filter_map(|(s_first, s_last)| {
            let first = *scalar_to_cand.get(s_first)?;
            let last = *scalar_to_cand.get(s_last)?;
            Some((first, last))
        })
        .collect();
    (norm, cand_spans)
}

fn collect_region_glyphs(
    frags: &[NanoDocPageLocation],
    rotations: &BTreeMap<usize, f32>,
    doc: &Document,
    text_cache: &mut LazyPageText<'_>,
) -> (Vec<CandidateGlyph>, bool) {
    let mut candidate_glyphs = Vec::new();
    let mut any_text_on_page = false;

    for frag in frags {
        let Some(info) = doc.info.pages.get(frag.page) else { continue };
        let Some(page_text) = text_cache.page(frag.page) else { continue };
        if !page_text.is_empty() {
            any_text_on_page = true;
        }
        let rot = rotations.get(&frag.page).copied().unwrap_or(0.0);
        let Some(view_box) = nanodoc_rect_to_view(info, frag.location, false, rot) else { continue };
        let expanded = [view_box[0] - 2.0, view_box[1] - 2.0, view_box[2] + 2.0, view_box[3] + 2.0];
        let indices = page_text.glyphs_in(expanded);
        for g_idx in indices {
            if let Some(glyph) = page_text.glyphs.get(g_idx)
                && !glyph.text.is_empty()
            {
                candidate_glyphs.push(CandidateGlyph { page: frag.page, glyph_idx: g_idx, text: glyph.text.clone() });
            }
        }
    }

    (candidate_glyphs, any_text_on_page)
}

fn find_unique_substring(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let pos = haystack.find(needle)?;
    if haystack.get(pos + needle.len()..)?.contains(needle) {
        return None;
    }
    Some(pos)
}

fn push_glyph_span_boxes(
    slice: impl Iterator<Item = (usize, usize)>,
    doc: &Document,
    text_cache: &mut LazyPageText<'_>,
    out_spans: &mut Vec<PageBox>,
    seen_spans: &mut BTreeSet<(usize, [i64; 4])>,
) -> bool {
    let mut by_page: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut any = false;
    for (p, g) in slice {
        any = true;
        by_page.entry(p).or_default().push(g);
    }
    if !any {
        return false;
    }
    for (p, g_list) in by_page {
        if let (Some(info), Some(page_text)) = (doc.info.pages.get(p), text_cache.page(p)) {
            for view_r in merge_view_glyph_rects(page_text, &g_list) {
                push_unique_box(out_spans, seen_spans, PageBox { page: p, rect: view_rect_to_user(info, view_r) });
            }
        }
    }
    true
}

fn valid_range_geometry(
    geom: &NanoDocRangeGeometry,
    range: &NanoDocDiffRange,
    rotations: &BTreeMap<usize, f32>,
    doc: &Document,
) -> Option<Vec<PageBox>> {
    if let Some(cs) = geom.coordinate_space.as_deref()
        && cs != "pdf-page-top-left-pt"
    {
        return None;
    }
    if let Some(src) = geom.source.as_deref()
        && src != "nanodoc"
    {
        return None;
    }
    if geom.complete == Some(false) || geom.spans.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(geom.spans.len());
    for span in &geom.spans {
        if span.start.is_some() || span.end.is_some() {
            let (Some(s_start), Some(s_end)) = (span.start, span.end) else { return None };
            if s_end <= s_start || range.start.is_some_and(|rs| s_start < rs) || range.end.is_some_and(|re| s_end > re) {
                return None;
            }
        }
        let info = doc.info.pages.get(span.page)?;
        let rot = rotations.get(&span.page).copied().unwrap_or(0.0);
        let rect = nanodoc_rect_to_user_with_rotation(info, span.rect, false, rot)?;
        out.push(PageBox { page: span.page, rect });
    }
    Some(out)
}

fn fallback_range_spans(
    element: &NanoDocDiffElement,
    range: &NanoDocDiffRange,
    rotations: &BTreeMap<usize, f32>,
    doc: &Document,
    text_cache: &mut LazyPageText<'_>,
    out_spans: &mut Vec<PageBox>,
    seen_spans: &mut BTreeSet<(usize, [i64; 4])>,
) -> HighlightDiagnostic {
    // Match Web Calliper SDK (`ts` + `Ye`): prefer `range.location` (e.g. specific table cell)
    // when provided, rather than searching across the entire row/element.
    let frags = if let Some(cell_loc) = range.location {
        vec![NanoDocPageLocation { page: element.page, location: cell_loc }]
    } else {
        element.resolved_locations()
    };
    let (candidate_glyphs, any_text_on_page) = collect_region_glyphs(&frags, rotations, doc, text_cache);

    if !any_text_on_page {
        return HighlightDiagnostic::NoTextLayer;
    }
    if candidate_glyphs.is_empty() {
        return HighlightDiagnostic::NoUsableText;
    }

    let (glyph_norm, glyph_cand_spans) = normalize_candidate_glyphs(&candidate_glyphs);

    if let Some(source_text) = element.source_text.as_deref()
        && !source_text.trim().is_empty()
        && let (Some(start), Some(end)) = (range.start, range.end)
    {
        let (src_norm, src_spans) = normalize_text_with_spans(source_text);
        if let Some(base_byte) = find_unique_substring(&glyph_norm, &src_norm)
            && let Some(prefix) = glyph_norm.get(..base_byte)
        {
            let base_char = prefix.chars().count();
            let iter = src_spans
                .iter()
                .enumerate()
                .filter(|&(_, &(first_s, last_s))| last_s >= start && first_s < end)
                .filter_map(|(norm_off, _)| glyph_cand_spans.get(base_char + norm_off))
                .flat_map(|&(gf, gl)| (gf..=gl).filter_map(|idx| candidate_glyphs.get(idx).map(|g| (g.page, g.glyph_idx))));
            if push_glyph_span_boxes(iter, doc, text_cache, out_spans, seen_spans) {
                return HighlightDiagnostic::Ok;
            }
        }
    }

    // Fallback: match range.text directly inside the region glyphs.
    let (needle, _) = normalize_text_with_spans(&range.text);
    if !needle.is_empty()
        && let Some(byte_pos) = find_unique_substring(&glyph_norm, &needle)
        && let Some(prefix) = glyph_norm.get(..byte_pos)
    {
        let start_char = prefix.chars().count();
        let count = needle.chars().count();
        if let Some(span_slice) = glyph_cand_spans.get(start_char..start_char + count) {
            let iter = span_slice.iter().flat_map(|&(gf, gl)| (gf..=gl).filter_map(|idx| candidate_glyphs.get(idx).map(|g| (g.page, g.glyph_idx))));
            if push_glyph_span_boxes(iter, doc, text_cache, out_spans, seen_spans) {
                return HighlightDiagnostic::Ok;
            }
        }
    }

    HighlightDiagnostic::SourceMismatch
}

fn expand_collapsed_nanodoc_rect(rect: [f64; 4]) -> [f64; 4] {
    let dx = if (rect[0] - rect[2]).abs() < f64::EPSILON { 1.0 } else { 0.0 };
    let dy = if (rect[1] - rect[3]).abs() < f64::EPSILON { 1.0 } else { 0.0 };
    [rect[0] - dx, rect[1] - dy, rect[2] + dx, rect[3] + dy]
}

fn resolve_side(
    main_type: &str,
    elements: &[NanoDocDiffElement],
    anchors: &[NanoDocAnchor],
    rotations: &BTreeMap<usize, f32>,
    doc: &Document,
    text_cache: &mut LazyPageText<'_>,
) -> ResolvedSide {
    let mut side = ResolvedSide::default();
    let mut seen_blocks = BTreeSet::new();
    let mut seen_spans = BTreeSet::new();
    let mut text_parts = Vec::new();
    let mut worst_diag = HighlightDiagnostic::Ok;

    for el in elements {
        if let Some(txt) = el.display_text() {
            text_parts.push(txt);
        }
        let use_single_block = matches!(main_type, "table_insert" | "table_delete") || el.ranges.iter().any(|r| r.location.is_some());
        let block_frags = if use_single_block { vec![NanoDocPageLocation { page: el.page, location: el.location }] } else { el.resolved_locations() };
        for frag in block_frags {
            let rot = rotations.get(&frag.page).copied().unwrap_or(0.0);
            if let Some(info) = doc.info.pages.get(frag.page)
                && let Some(user_rect) = nanodoc_rect_to_user_with_rotation(info, frag.location, false, rot)
            {
                push_unique_page(&mut side.pages, frag.page);
                push_unique_box(&mut side.block_boxes, &mut seen_blocks, PageBox { page: frag.page, rect: user_rect });
            }
        }

        let mut had_non_ws_range = false;
        for range in &el.ranges {
            if decode_basic_entities(&range.text).trim().is_empty() {
                continue;
            }
            had_non_ws_range = true;
            if let Some(valid_spans) = range.geometry.as_ref().and_then(|g| valid_range_geometry(g, range, rotations, doc)) {
                for b in valid_spans {
                    push_unique_page(&mut side.pages, b.page);
                    push_unique_box(&mut side.span_boxes, &mut seen_spans, b);
                }
            } else {
                let diag = fallback_range_spans(el, range, rotations, doc, text_cache, &mut side.span_boxes, &mut seen_spans);
                if diag != HighlightDiagnostic::Ok && worst_diag == HighlightDiagnostic::Ok {
                    worst_diag = diag;
                }
            }
        }

        if !el.ranges.is_empty() && !had_non_ws_range && worst_diag == HighlightDiagnostic::Ok {
            worst_diag = HighlightDiagnostic::WhitespaceOnly;
        } else if el.ranges.is_empty() && el.source_text.as_deref().is_none_or(|s| s.trim().is_empty()) && worst_diag == HighlightDiagnostic::Ok {
            worst_diag = HighlightDiagnostic::NoTextContent;
        }
    }

    if !anchors.is_empty() {
        let mut seen_anchors = BTreeSet::new();
        for anchor in anchors {
            match anchor {
                NanoDocAnchor::Element { page, location, .. } => {
                    let rot = rotations.get(page).copied().unwrap_or(0.0);
                    let expanded = expand_collapsed_nanodoc_rect(*location);
                    if let Some(info) = doc.info.pages.get(*page)
                        && let Some(user_rect) = nanodoc_rect_to_user_with_rotation(info, expanded, true, rot)
                    {
                        push_unique_page(&mut side.pages, *page);
                        let b = PageBox { page: *page, rect: user_rect };
                        push_unique_box(&mut side.anchor_boxes, &mut seen_anchors, b);
                    } else if worst_diag == HighlightDiagnostic::Ok {
                        worst_diag = HighlightDiagnostic::AnchorNotFound(String::new());
                    }
                }
                NanoDocAnchor::Text { context, locations, .. } => {
                    // Match Web SDK 0.2.13: draw empty-side text anchors as visible block boxes
                    // (`role: "block"`) across their `locations`, rather than a 2pt vertical caret.
                    let mut placed = false;
                    for loc in locations {
                        let rot = rotations.get(&loc.page).copied().unwrap_or(0.0);
                        let expanded = expand_collapsed_nanodoc_rect(loc.location);
                        if let Some(info) = doc.info.pages.get(loc.page)
                            && let Some(user_rect) = nanodoc_rect_to_user_with_rotation(info, expanded, true, rot)
                        {
                            push_unique_page(&mut side.pages, loc.page);
                            push_unique_box(&mut side.block_boxes, &mut seen_blocks, PageBox { page: loc.page, rect: user_rect });
                            placed = true;
                        }
                    }
                    if !placed && worst_diag == HighlightDiagnostic::Ok {
                        worst_diag = HighlightDiagnostic::AnchorNotFound(context.clone());
                    }
                }
            }
        }
    }

    side.display_text = text_parts.join(" … ").replace("&nbsp;", " ");
    side.diagnostic = worst_diag;
    side
}

fn reading_sort_key(item: &NanoDocDiffItem) -> (usize, f64, f64) {
    let first_side = |elements: &[NanoDocDiffElement], anchors: &[NanoDocAnchor]| -> Option<(usize, [f64; 4])> {
        if let Some(el) = elements.first() {
            if let Some(loc) = el.locations.first() {
                return Some((loc.page, loc.location));
            }
            return Some((el.page, el.location));
        }
        anchors.first().and_then(|a| Some((a.page()?, a.location()?)))
    };
    match first_side(&item.left, &item.left_anchors).or_else(|| first_side(&item.right, &item.right_anchors)) {
        Some((page, loc)) => (page, loc[1], loc[0]),
        None => (usize::MAX, f64::INFINITY, f64::INFINITY),
    }
}

/// Resolve raw [`NanoDocDiffData`] coordinates and glyph fallbacks against `old` (`left`) and `new` (`right`),
/// sorted into reading order `(page, top, left)` matching Web Calliper SDK (`0.2.10+`).
pub fn resolve_nanodoc_diff(old_doc: &Document, new_doc: &Document, data: Arc<NanoDocDiffData>) -> NanoDocComparison {
    resolve_nanodoc_diff_with_rotations(old_doc, new_doc, data, &BTreeMap::new(), &BTreeMap::new())
}

/// Resolve raw [`NanoDocDiffData`] with optional per-page OCR deskew rotations (`page_info.rotation`)
/// for `old` (`left`) and `new` (`right`), matching Web Calliper SDK (`0.2.13` / `0.2.17`).
pub fn resolve_nanodoc_diff_with_rotations(
    old_doc: &Document,
    new_doc: &Document,
    data: Arc<NanoDocDiffData>,
    left_rotations: &BTreeMap<usize, f32>,
    right_rotations: &BTreeMap<usize, f32>,
) -> NanoDocComparison {
    let mut left_text = LazyPageText::new(old_doc);
    let mut right_text = LazyPageText::new(new_doc);
    let mut keyed: Vec<((usize, f64, f64), ResolvedNanoDocDiffItem)> = data
        .diffs
        .iter()
        .map(|item| {
            let main_type = if item.sub_type.iter().any(|st| st == "document_catalog_level") {
                "document_catalog_level".to_owned()
            } else {
                item.main_type.clone()
            };
            let category = DiffCategory::from_type(&main_type);
            let group = DiffFilterGroup::from_type(&main_type);
            let left = resolve_side(&main_type, &item.left, &item.left_anchors, left_rotations, old_doc, &mut left_text);
            let right = resolve_side(&main_type, &item.right, &item.right_anchors, right_rotations, new_doc, &mut right_text);
            let resolved = ResolvedNanoDocDiffItem { id: item.id.clone(), main_type, sub_type: item.sub_type.clone(), category, group, left, right };
            (reading_sort_key(item), resolved)
        })
        .collect();
    keyed.sort_by(|(ka, _), (kb, _)| ka.0.cmp(&kb.0).then_with(|| ka.1.total_cmp(&kb.1)).then_with(|| ka.2.total_cmp(&kb.2)));
    let items = keyed.into_iter().map(|(_, item)| item).collect();
    let left_view_rotations = left_rotations.iter().map(|(&p, &a)| (p, (-a).rem_euclid(360.0))).collect();
    let right_view_rotations = right_rotations.iter().map(|(&p, &a)| (p, (-a).rem_euclid(360.0))).collect();
    NanoDocComparison { raw: data, items, left_view_rotations, right_view_rotations }
}

impl Session {
    /// Resolve a NanoDoc cloud diff payload against two open documents (`old` and `new`).
    pub fn resolve_nanodoc_diff(&self, old: crate::DocId, new: crate::DocId, data: Arc<NanoDocDiffData>) -> Result<NanoDocComparison, EditError> {
        self.resolve_nanodoc_diff_with_rotations(old, new, data, &BTreeMap::new(), &BTreeMap::new())
    }

    /// Resolve a NanoDoc cloud diff payload with optional per-page OCR deskew rotations (`page_info.rotation`).
    pub fn resolve_nanodoc_diff_with_rotations(
        &self,
        old: crate::DocId,
        new: crate::DocId,
        data: Arc<NanoDocDiffData>,
        left_rotations: &BTreeMap<usize, f32>,
        right_rotations: &BTreeMap<usize, f32>,
    ) -> Result<NanoDocComparison, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        a.check_copying()?;
        b.check_copying()?;
        Ok(resolve_nanodoc_diff_with_rotations(a, b, data, left_rotations, right_rotations))
    }

    /// Generate a summary PDF report from a resolved NanoDoc cloud comparison.
    pub fn compare_nanodoc_report(
        &self,
        old: crate::DocId,
        new: crate::DocId,
        diff: &NanoDocComparison,
        zh: bool,
    ) -> Result<Arc<Vec<u8>>, EditError> {
        let old_name = self.get(old).map(|d| d.name.clone()).unwrap_or_default();
        let new_name = self.get(new).map(|d| d.name.clone()).unwrap_or_default();
        let doc = super::report::build_nanodoc_compare_report(diff, &old_name, &new_name, zh)?;
        self.write_new(&doc)
    }

    /// Write NanoDoc comparison differences onto `new` as undoable PDF comments (`"Compare"`).
    pub fn mark_nanodoc_differences(&mut self, new: crate::DocId, diff: &NanoDocComparison, zh: bool) -> Result<usize, EditError> {
        let mut edits = Vec::new();
        for item in &diff.items {
            if item.category == DiffCategory::Equal {
                continue;
            }
            let color = nanodoc_colour(item.category);
            let label = diff_type_label(&item.main_type, zh);
            let contents = match (item.left.display_text.is_empty(), item.right.display_text.is_empty()) {
                (false, false) => format!("[{label}] \"{}\" -> \"{}\"", item.left.display_text, item.right.display_text),
                (true, false) => format!("[{label}] + \"{}\"", item.right.display_text),
                (false, true) => format!("[{label}] - \"{}\"", item.left.display_text),
                (true, true) => format!("[{label}]"),
            };

            let boxes = if !item.right.span_boxes.is_empty() { &item.right.span_boxes } else { &item.right.block_boxes };
            if !boxes.is_empty() {
                let mut by_page: BTreeMap<usize, Vec<[f64; 8]>> = BTreeMap::new();
                for b in boxes {
                    let r = b.rect;
                    by_page.entry(b.page).or_default().push([r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]);
                }
                for (page, quads) in by_page {
                    let shape = Shape::TextMarkup { kind: Markup::Highlight, quads };
                    let mut style = crate::Style::default_for(&shape);
                    style.color = color;
                    edits.push(Edit::AddAnnotation(NewAnnotation { page, shape, style, contents: contents.clone(), author: "Compare".into() }));
                }
            } else if let Some(anchor) = item.right.anchor_boxes.first() {
                let shape = Shape::Note { at: [anchor.rect[0], anchor.rect[3]], icon: NoteIcon::Note };
                let mut style = crate::Style::default_for(&shape);
                style.color = color;
                edits.push(Edit::AddAnnotation(NewAnnotation { page: anchor.page, shape, style, contents, author: "Compare".into() }));
            }
        }
        let n = edits.len();
        if n > 0 {
            self.apply(new, Edit::Batch { label: "Mark differences".into(), edits })?;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make_text_doc(session: &mut Session, name: &str, text: &str) -> crate::DocId {
        let bytes = if text.is_empty() { session.create_blank(595.0, 842.0, 2).unwrap() } else { session.create_from_text("t", text).unwrap() };
        session.open(name, None, bytes, None).unwrap()
    }

    #[test]
    fn resolves_spans_anchors_and_user_space_coordinates() {
        let mut session = Session::new();
        let old = make_text_doc(&mut session, "old.pdf", "");
        let new = make_text_doc(&mut session, "new.pdf", "");

        let payload: NanoDocDiffData = serde_json::from_value(json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "chars_replace",
                    "sub_type": [],
                    "left": [{
                        "page": 0,
                        "location": [100.0, 100.0, 300.0, 120.0],
                        "locations": [{"page": 0, "location": [100.0, 100.0, 300.0, 120.0]}],
                        "source_text": "Date: 2026-12-07",
                        "ranges": [{
                            "start": 6,
                            "end": 16,
                            "text": "2026-12-07",
                            "geometry": {
                                "spans": [{"page": 0, "box": [140.0, 102.0, 210.0, 118.0]}]
                            }
                        }]
                    }],
                    "right": [{
                        "page": 0,
                        "location": [100.0, 100.0, 300.0, 120.0],
                        "source_text": "Date: 2026-12-09",
                        "ranges": [{
                            "start": 6,
                            "end": 16,
                            "text": "2026-12-09",
                            "geometry": {
                                "spans": [{"page": 0, "box": [140.0, 102.0, 210.0, 118.0]}]
                            }
                        }]
                    }]
                },
                {
                    "id": 1,
                    "main_type": "para_insert",
                    "left": [],
                    "right": [{
                        "page": 1,
                        "location": [50.0, 80.0, 250.0, 100.0],
                        "source_text": "Added clause"
                    }],
                    "left_anchors": [{
                        "kind": "element",
                        "element_index": 2,
                        "page": 1,
                        "location": [50.0, 80.0, 250.0, 80.0]
                    }]
                }
            ]
        }))
        .unwrap();

        let resolved = session.resolve_nanodoc_diff(old, new, Arc::new(payload)).unwrap();
        assert_eq!(resolved.items.len(), 2);

        let first = &resolved.items[0];
        assert_eq!(first.category, DiffCategory::Replace);
        assert_eq!(first.left.span_boxes.len(), 1);
        // Page height is 842; top-left y=[102, 118] maps to user-space y=[724, 740].
        let rect = first.left.span_boxes[0].rect;
        assert!((rect[0] - 140.0).abs() < 0.01);
        assert!((rect[1] - 724.0).abs() < 0.01);
        assert!((rect[2] - 210.0).abs() < 0.01);
        assert!((rect[3] - 740.0).abs() < 0.01);

        let second = &resolved.items[1];
        assert_eq!(second.category, DiffCategory::Insert);
        assert_eq!(second.left.anchor_boxes.len(), 1);
        assert_eq!(second.left.anchor_boxes[0].page, 1);
        assert!((second.left.anchor_boxes[0].rect[1] - 761.0).abs() < 0.01);
        assert!((second.left.anchor_boxes[0].rect[3] - 763.0).abs() < 0.01);
    }

    #[test]
    fn glyph_fallback_highlights_matching_text_and_reports_diagnostics() {
        let mut session = Session::new();
        let old = make_text_doc(&mut session, "old.pdf", "Signed on 2026-12-07");
        let new = make_text_doc(&mut session, "new.pdf", "");

        let payload: NanoDocDiffData = serde_json::from_value(json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "chars_replace",
                    "left": [{
                        "page": 0,
                        "location": [0.0, 0.0, 590.0, 790.0],
                        "source_text": "Signed on 2026-12-07",
                        "ranges": [{"start": 10, "end": 20, "text": "2026-12-07"}]
                    }],
                    "right": [{
                        "page": 0,
                        "location": [0.0, 0.0, 590.0, 790.0],
                        "source_text": "Signed on 2026-12-09",
                        "ranges": [{"start": 10, "end": 20, "text": "2026-12-09"}]
                    }]
                },
                {
                    "id": 1,
                    "main_type": "chars_replace",
                    "left": [{
                        "page": 0,
                        "location": [0.0, 0.0, 590.0, 790.0],
                        "source_text": "Missing text",
                        "ranges": [{"start": 0, "end": 7, "text": "Missing"}]
                    }],
                    "right": [{
                        "page": 0,
                        "location": [0.0, 0.0, 590.0, 790.0],
                        "source_text": "   ",
                        "ranges": [{"start": 0, "end": 3, "text": "   "}]
                    }]
                }
            ]
        }))
        .unwrap();

        let resolved = session.resolve_nanodoc_diff(old, new, Arc::new(payload)).unwrap();
        assert!(!resolved.items[0].left.span_boxes.is_empty(), "glyph fallback should locate '2026-12-07'");
        assert_eq!(resolved.items[0].left.diagnostic, HighlightDiagnostic::Ok);
        assert_eq!(resolved.items[0].right.diagnostic, HighlightDiagnostic::NoTextLayer);

        assert_eq!(resolved.items[1].left.diagnostic, HighlightDiagnostic::SourceMismatch);
        assert_eq!(resolved.items[1].right.diagnostic, HighlightDiagnostic::WhitespaceOnly);
    }

    #[test]
    fn marks_nanodoc_differences_as_undoable_comments_and_builds_report() {
        let mut session = Session::new();
        let old = make_text_doc(&mut session, "old.pdf", "");
        let new = make_text_doc(&mut session, "new.pdf", "");

        let payload: NanoDocDiffData = serde_json::from_value(json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "faulty_wording",
                    "left": [{
                        "page": 0,
                        "location": [50.0, 50.0, 200.0, 70.0],
                        "source_text": "correct"
                    }],
                    "right": [{
                        "page": 0,
                        "location": [50.0, 50.0, 200.0, 70.0],
                        "source_text": "typo",
                        "ranges": [{
                            "start": 0,
                            "end": 4,
                            "text": "typo",
                            "geometry": { "spans": [{"page": 0, "box": [50.0, 50.0, 90.0, 66.0]}] }
                        }]
                    }]
                },
                {
                    "id": 1,
                    "main_type": "para_delete",
                    "left": [{
                        "page": 0,
                        "location": [50.0, 90.0, 200.0, 110.0],
                        "source_text": "removed paragraph"
                    }],
                    "right": [],
                    "right_anchors": [{
                        "kind": "element",
                        "element_index": 3,
                        "page": 0,
                        "location": [50.0, 90.0, 200.0, 90.0]
                    }]
                }
            ]
        }))
        .unwrap();

        let resolved = session.resolve_nanodoc_diff(old, new, Arc::new(payload)).unwrap();
        let added = session.mark_nanodoc_differences(new, &resolved, true).unwrap();
        assert_eq!(added, 2);
        assert_eq!(session.get(new).unwrap().info.annotations.len(), 2);

        session.undo(new).unwrap();
        assert_eq!(session.get(new).unwrap().info.annotations.len(), 0);

        let pdf = session.compare_nanodoc_report(old, new, &resolved, true).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn nanodoc_diff_job_rejects_dirty_and_disabled_documents() {
        let mut session = Session::new();
        let bytes = session.create_blank(200.0, 200.0, 1).unwrap();
        let old = session.open("old.pdf", None, bytes.clone(), None).unwrap();
        let new = session.open("new.pdf", None, bytes, None).unwrap();

        let disabled = crate::nanodoc::NanoDocSettings::default();
        assert!(session.nanodoc_diff_job(old, new, disabled).is_err());

        let enabled = crate::nanodoc::NanoDocSettings { base_url: "https://example.test/nanodoc".into(), access_token: "oat_synthetic".into() };
        assert!(session.nanodoc_diff_job(old, new, enabled.clone()).is_ok());

        session.docs.iter_mut().find(|d| d.id == new).unwrap().dirty = true;
        let err = session.nanodoc_diff_job(old, new, enabled).err().unwrap();
        assert!(err.contains("save"));
    }

    #[test]
    fn sorts_nanodoc_diffs_in_reading_order_and_joins_ranges_cleanly() {
        let mut session = Session::new();
        let old = make_text_doc(&mut session, "old.pdf", "");
        let new = make_text_doc(&mut session, "new.pdf", "");

        let payload: NanoDocDiffData = serde_json::from_value(json!({
            "diffs": [
                {
                    "id": 10,
                    "main_type": "para_delete",
                    "left": [{
                        "page": 1,
                        "location": [40.0, 200.0, 200.0, 230.0],
                        "source_text": "Page 2 lower"
                    }],
                    "right": []
                },
                {
                    "id": 20,
                    "main_type": "chars_replace",
                    "left": [{
                        "page": 0,
                        "location": [40.0, 120.0, 300.0, 140.0],
                        "source_text": "Alpha&nbsp;Beta Gamma",
                        "ranges": [
                            {"start": 0, "end": 5, "text": "Alpha&nbsp;"},
                            {"start": 16, "end": 21, "text": "Gamma"}
                        ]
                    }],
                    "right": []
                },
                {
                    "id": 30,
                    "main_type": "para_insert",
                    "left": [],
                    "right": [{
                        "page": 0,
                        "location": [40.0, 50.0, 200.0, 70.0],
                        "source_text": "Page 1 upper"
                    }]
                }
            ]
        }))
        .unwrap();

        let resolved = session.resolve_nanodoc_diff(old, new, Arc::new(payload)).unwrap();
        let ids: Vec<_> = resolved.items.iter().map(|it| it.id.clone()).collect();
        assert_eq!(ids, vec![NanoDocDiffId::Int(30), NanoDocDiffId::Int(20), NanoDocDiffId::Int(10)]);
        assert_eq!(resolved.items[1].left.display_text, "Alpha  … Gamma");
    }

    #[test]
    fn resolves_text_anchor_caret_and_table_cell_fallback() {
        let mut session = Session::new();
        let old = make_text_doc(&mut session, "old.pdf", "Hello world cellA");
        let new = make_text_doc(&mut session, "new.pdf", "Hello world");

        let payload: NanoDocDiffData = serde_json::from_value(json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "para_delete",
                    "left": [{
                        "page": 0,
                        "location": [0.0, 0.0, 590.0, 790.0],
                        "source_text": "Hello world cellA",
                        "ranges": [
                            {
                                "start": 0,
                                "end": 5,
                                "text": "Hello",
                                "geometry": {"spans": [{"page": 0, "box": [40.0, 40.0, 80.0, 56.0]}]}
                            },
                            {
                                "start": 12,
                                "end": 17,
                                "text": "cellA",
                                "location": [0.0, 0.0, 590.0, 790.0]
                            }
                        ]
                    }],
                    "right": [],
                    "right_anchors": [{
                        "kind": "text",
                        "element_index": 1,
                        "offset": 6,
                        "context_start": 0,
                        "context": "Hello world",
                        "source_text": "Hello world",
                        "locations": [{"page": 0, "location": [0.0, 0.0, 590.0, 790.0]}]
                    }]
                }
            ]
        }))
        .unwrap();

        let resolved = session.resolve_nanodoc_diff(old, new, Arc::new(payload)).unwrap();
        let item = &resolved.items[0];
        // Both range 0 (valid geometry) and range 1 (cell location fallback) resolve to span boxes.
        assert!(item.left.span_boxes.len() >= 2, "expected mixed geometry + range.location fallback spans");
        // Right side text anchor resolves to a visible block box on page 0 (Web SDK 0.2.13).
        assert_eq!(item.right.block_boxes.len(), 1);
        let blk = item.right.block_boxes[0].rect;
        assert!(blk[2] > blk[0] && blk[3] > blk[1]);
    }

    #[test]
    fn resolves_nfkc_ligature_fallback_and_ocr_page_rotation() {
        let (norm, spans) = normalize_text_with_spans("Check ﬁle ²");
        assert_eq!(norm, "Checkfile2");
        assert_eq!(spans.len(), "Checkfile2".len());

        let mut session = Session::new();
        // `²` (U+00B2) is valid in WinAnsi Helvetica and NFKC-normalizes to `'2'`.
        let old = make_text_doc(&mut session, "old.pdf", "Check x² details");
        let new = make_text_doc(&mut session, "new.pdf", "");

        let payload: NanoDocDiffData = serde_json::from_value(json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "chars_replace",
                    "left": [{
                        "page": 0,
                        "location": [0.0, 0.0, 590.0, 790.0],
                        "source_text": "Check x2 details",
                        "ranges": [{"start": 6, "end": 8, "text": "x2"}]
                    }],
                    "right": [{
                        "page": 0,
                        "location": [10.0, 20.0, 30.0, 40.0],
                        "source_text": "rotated",
                        "ranges": [{
                            "start": 0,
                            "end": 7,
                            "text": "rotated",
                            "geometry": {"spans": [{"page": 0, "box": [10.0, 20.0, 30.0, 40.0]}]}
                        }]
                    }]
                }
            ]
        }))
        .unwrap();

        let mut right_rots = BTreeMap::new();
        right_rots.insert(0usize, 90.0_f32);
        let resolved = session.resolve_nanodoc_diff_with_rotations(old, new, Arc::new(payload), &BTreeMap::new(), &right_rots).unwrap();
        assert!(!resolved.items[0].left.span_boxes.is_empty(), "NFKC should match 'x²' in PDF to 'x2'");
        assert_eq!(resolved.right_view_rotations.get(&0), Some(&270.0));
        // Upright [10, 20, 30, 40] rotated by 90 deg CW around 595x842 center should map into valid PDF user space.
        assert_eq!(resolved.items[0].right.span_boxes.len(), 1);
    }

    #[test]
    fn nanodoc_compare_report_paginates_cards_and_extracts_text() {
        let mut session = Session::new();
        let old = make_text_doc(&mut session, "contract_v1.pdf", "Old");
        let new = make_text_doc(&mut session, "contract_v2.pdf", "New");

        let mut diffs = Vec::new();
        for i in 0..10usize {
            let (left_text, right_text, main_type) = if i == 0 {
                ("   ", "Updated clause headline", "chars_replace")
            } else {
                (
                    "Original paragraph line that wraps across multiple lines inside the structured card.",
                    "Revised paragraph line with clear replacements for side-by-side comparison.",
                    if i % 3 == 0 { "para_insert" } else { "chars_replace" },
                )
            };
            diffs.push(json!({
                "id": i,
                "main_type": main_type,
                "left": if main_type == "para_insert" {
                    json!([])
                } else {
                    json!([{
                        "page": i / 3,
                        "location": [40.0, 60.0, 260.0, 90.0],
                        "source_text": left_text
                    }])
                },
                "right": [{
                    "page": i / 3,
                    "location": [40.0, 60.0, 260.0, 90.0],
                    "source_text": right_text
                }]
            }));
        }
        let payload: NanoDocDiffData = serde_json::from_value(json!({ "diffs": diffs })).unwrap();
        let resolved = session.resolve_nanodoc_diff(old, new, Arc::new(payload)).unwrap();

        let pdf = session.compare_nanodoc_report(old, new, &resolved, false).unwrap();
        let rid = session.open("Compare Report.pdf", None, pdf, None).unwrap();
        let report_doc = session.get(rid).unwrap();
        let page_count = report_doc.info.pages.len();
        assert!(page_count >= 2, "10 wrapped cards should paginate across at least 2 pages, got {page_count}");

        let mut renderer = nanopdf_render::PageRenderer::new(report_doc.bytes.clone(), nanopdf_render::RenderConfig::default());
        let pages: Vec<String> = (0..page_count)
            .map(|p| {
                let req = nanopdf_render::RenderRequest { page: p, kind: nanopdf_render::RequestKind::Text, scale: 1.0, ..Default::default() };
                renderer.render(req).text.map(|t| t.plain_text()).unwrap_or_default()
            })
            .collect();
        let joined = pages.join("\n");
        assert!(joined.contains("Compare Report"), "missing report title in: {joined}");
        assert!(joined.contains("contract_v1.pdf") && joined.contains("contract_v2.pdf"));
        assert!(joined.contains("10 differences found"), "missing summary headline in: {joined}");
        assert!(joined.contains("(whitespace)"), "missing whitespace placeholder in: {joined}");
        assert!(joined.contains(&format!("Page 1 of {page_count}")), "missing footer pagination on page 1");
        assert!(pages.last().unwrap().contains(&format!("Page {page_count} of {page_count}")));
    }
}
