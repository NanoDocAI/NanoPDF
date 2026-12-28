//! Visual, card-based PDF comparison report builder with embedded Unicode (`Inter` + `CRAFT_FONTS`) support.

use std::fmt::Write as FmtWrite;
use std::io::Write as IoWrite;

use nanopdf_cos::{Dict, Document, Object, PdfString, Stream};
use nanopdf_fonts::pdf::Metrics;

use crate::{EditError, Rgb};

const PAGE_W: f64 = 612.0;
const PAGE_H: f64 = 792.0;
const MARGIN_X: f64 = 42.0;
const CONTENT_W: f64 = PAGE_W - 2.0 * MARGIN_X;
const TOP_Y_FIRST: f64 = 752.0;
const TOP_Y_CONT: f64 = 736.0;
const BOTTOM_Y: f64 = 54.0;

pub(crate) struct ReportBadge {
    pub(crate) label: String,
    pub(crate) count: usize,
    pub(crate) color: Rgb,
}

pub(crate) struct ReportCard {
    pub(crate) number: usize,
    pub(crate) kind_label: String,
    pub(crate) pages_label: String,
    pub(crate) color: Rgb,
    pub(crate) left_text: Option<String>,
    pub(crate) right_text: Option<String>,
}

pub(crate) struct CompareReportSpec {
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) old_name: String,
    pub(crate) new_name: String,
    pub(crate) summary_headline: String,
    pub(crate) badges: Vec<ReportBadge>,
    pub(crate) cards: Vec<ReportCard>,
    pub(crate) zh: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FontSlot {
    Regular,
    Bold,
    Extra(usize),
}

struct EmbeddedFont {
    tag: String,
    bytes: &'static [u8],
    metrics: Metrics,
}

struct ReportFonts {
    regular: EmbeddedFont,
    bold: EmbeddedFont,
    extras: Vec<EmbeddedFont>,
    resources: Dict,
    escaped_count: usize,
}

impl ReportFonts {
    fn prepare(doc: &mut Document, all_text: &str, zh: bool) -> Result<Self, EditError> {
        let regular_face =
            nanopdf_fonts::document_latin_fonts(false).into_iter().next().ok_or_else(|| EditError::Invalid("missing Inter Regular font".into()))?;
        let bold_face =
            nanopdf_fonts::document_latin_fonts(true).into_iter().next().ok_or_else(|| EditError::Invalid("missing Inter SemiBold font".into()))?;
        let cjk_faces = nanopdf_fonts::ui_cjk_fonts(zh);

        let mut reg_chars = String::from("0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz.,:;!?()[]{}-_+/|\\'\"<> ");
        let mut bold_chars = reg_chars.clone();
        let mut extra_buckets: Vec<(&nanopdf_fonts::CraftFont, String)> = cjk_faces.into_iter().map(|f| (f, String::new())).collect();
        let mut escaped_count = 0usize;

        for ch in all_text.chars() {
            if matches!(ch, '\n' | '\r' | '\t') {
                continue;
            }
            if nanopdf_fonts::embedding::has_glyph(regular_face.bytes, ch) {
                reg_chars.push(ch);
                if nanopdf_fonts::embedding::has_glyph(bold_face.bytes, ch) {
                    bold_chars.push(ch);
                }
            } else if let Some((_, bucket)) = extra_buckets.iter_mut().find(|(face, _)| nanopdf_fonts::embedding::has_glyph(face.bytes, ch)) {
                bucket.push(ch);
            } else {
                escaped_count = escaped_count.saturating_add(1);
            }
        }

        let mut resources = Dict::new();
        let regular = embed_one(doc, &mut resources, regular_face.bytes, "Inter-Regular", &reg_chars)?;
        let bold = embed_one(doc, &mut resources, bold_face.bytes, "Inter-SemiBold", &bold_chars)?;

        let mut extras = Vec::new();
        for (face, chars) in extra_buckets {
            if chars.is_empty() {
                continue;
            }
            if let Ok(embedded) = embed_one(doc, &mut resources, face.bytes, &face.name(), &chars) {
                extras.push(embedded);
            }
        }

        Ok(Self { regular, bold, extras, resources, escaped_count })
    }

    fn font_for_slot(&self, slot: FontSlot) -> &EmbeddedFont {
        match slot {
            FontSlot::Regular => &self.regular,
            FontSlot::Bold => &self.bold,
            FontSlot::Extra(i) => self.extras.get(i).unwrap_or(&self.regular),
        }
    }

    fn slot_for_char(&self, ch: char, bold: bool) -> Option<FontSlot> {
        let primary = if bold { &self.bold } else { &self.regular };
        if nanopdf_fonts::embedding::has_glyph(primary.bytes, ch) {
            return Some(if bold { FontSlot::Bold } else { FontSlot::Regular });
        }
        if bold && nanopdf_fonts::embedding::has_glyph(self.regular.bytes, ch) {
            return Some(FontSlot::Regular);
        }
        for (idx, extra) in self.extras.iter().enumerate() {
            if nanopdf_fonts::embedding::has_glyph(extra.bytes, ch) {
                return Some(FontSlot::Extra(idx));
            }
        }
        None
    }

    /// Normalize `\t` -> 4 spaces, replace `\r` and unrenderable chars cleanly, and return segments `(FontSlot, String)`.
    fn segment_runs(&self, text: &str, bold: bool) -> Vec<(FontSlot, String)> {
        let mut runs: Vec<(FontSlot, String)> = Vec::new();
        let normalized = text.replace("\r\n", "\n").replace(['\r', '\t'], " ");
        for ch in normalized.chars() {
            if ch == '\n' {
                continue;
            }
            match self.slot_for_char(ch, bold) {
                Some(slot) => push_char_run(&mut runs, slot, ch),
                None => {
                    let fallback = format!("[U+{:04X}]", u32::from(ch));
                    for fc in fallback.chars() {
                        push_char_run(&mut runs, FontSlot::Regular, fc);
                    }
                }
            }
        }
        runs
    }

    fn measure_char(&self, ch: char, size: f64, bold: bool) -> f64 {
        match self.slot_for_char(ch, bold) {
            Some(slot) => measure_encoded(&self.font_for_slot(slot).metrics, ch.encode_utf8(&mut [0; 4]), size),
            None => {
                let code = format!("[U+{:04X}]", u32::from(ch));
                measure_encoded(&self.regular.metrics, &code, size)
            }
        }
    }

    fn measure_text(&self, text: &str, size: f64, bold: bool) -> f64 {
        text.chars().filter(|&c| c != '\n' && c != '\r').map(|c| self.measure_char(c, size, bold)).sum()
    }

    fn wrap_text(&self, text: &str, size: f64, max_w: f64, bold: bool) -> Vec<String> {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        let max_w = max_w.max(size.max(12.0));
        let mut out = Vec::new();
        for para in normalized.split('\n') {
            if para.is_empty() {
                out.push(String::new());
                continue;
            }
            let mut line = String::new();
            let mut line_w = 0.0_f64;
            let mut word = String::new();
            let mut word_w = 0.0_f64;

            let flush_word = |word: &mut String, word_w: &mut f64, line: &mut String, line_w: &mut f64, out: &mut Vec<String>| {
                if word.is_empty() {
                    return;
                }
                if !line.is_empty() && *line_w + *word_w > max_w {
                    out.push(std::mem::take(line));
                    *line_w = 0.0;
                }
                if *word_w <= max_w {
                    line.push_str(word);
                    *line_w += *word_w;
                } else {
                    for ch in word.chars() {
                        let cw = self.measure_char(ch, size, bold);
                        if !line.is_empty() && *line_w + cw > max_w {
                            out.push(std::mem::take(line));
                            *line_w = 0.0;
                        }
                        line.push(ch);
                        *line_w += cw;
                    }
                }
                word.clear();
                *word_w = 0.0;
            };

            for ch in para.chars() {
                if ch == ' ' {
                    flush_word(&mut word, &mut word_w, &mut line, &mut line_w, &mut out);
                    let sw = self.measure_char(' ', size, bold);
                    if !line.is_empty() {
                        if line_w + sw > max_w {
                            out.push(std::mem::take(&mut line));
                            line_w = 0.0;
                        } else {
                            line.push(' ');
                            line_w += sw;
                        }
                    }
                } else if is_break_unit(ch) {
                    flush_word(&mut word, &mut word_w, &mut line, &mut line_w, &mut out);
                    let cw = self.measure_char(ch, size, bold);
                    if !line.is_empty() && line_w + cw > max_w {
                        out.push(std::mem::take(&mut line));
                        line_w = 0.0;
                    }
                    line.push(ch);
                    line_w += cw;
                } else {
                    word.push(ch);
                    word_w += self.measure_char(ch, size, bold);
                }
            }
            flush_word(&mut word, &mut word_w, &mut line, &mut line_w, &mut out);
            out.push(line);
        }
        if out.is_empty() {
            out.push(String::new());
        }
        out
    }
}

fn push_char_run(runs: &mut Vec<(FontSlot, String)>, slot: FontSlot, ch: char) {
    if let Some((last_slot, buf)) = runs.last_mut()
        && *last_slot == slot
    {
        buf.push(ch);
    } else {
        let mut s = String::new();
        s.push(ch);
        runs.push((slot, s));
    }
}

fn is_break_unit(ch: char) -> bool {
    matches!(
        ch,
        '\u{2E80}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}'
    )
}

fn embed_one(doc: &mut Document, resources: &mut Dict, bytes: &'static [u8], family: &str, chars: &str) -> Result<EmbeddedFont, EditError> {
    let tag = nanopdf_fonts::embedding::embed_chars(doc, resources, bytes, family, chars).map_err(EditError::Invalid)?;
    let font_dict = resources
        .get(tag.as_bytes())
        .map(|o| doc.resolve(o))
        .and_then(|o| o.as_dict().cloned())
        .ok_or_else(|| EditError::Invalid(format!("embedded font dictionary {tag} not found")))?;
    let metrics = Metrics::from_dict(doc, &font_dict);
    Ok(EmbeddedFont { tag, bytes, metrics })
}

fn measure_encoded(metrics: &Metrics, text: &str, size: f64) -> f64 {
    let Some(encoded) = metrics.encode(text) else {
        return text.chars().count() as f64 * size * 0.55;
    };
    metrics.codes(&encoded).into_iter().map(|(code, _)| metrics.width(code) * size).sum()
}

fn encode_hex_tj(metrics: &Metrics, text: &str) -> Option<String> {
    let bytes = metrics.encode(text)?;
    let mut hex = String::with_capacity(bytes.len() * 2 + 2);
    hex.push('<');
    for b in bytes {
        let _ = FmtWrite::write_fmt(&mut hex, format_args!("{b:02X}"));
    }
    hex.push('>');
    Some(hex)
}

fn rounded_rect_path(buf: &mut Vec<u8>, x: f64, y_top: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let yb = y_top - h;
    if r <= 0.05 {
        let _ = IoWrite::write_fmt(buf, format_args!("{x:.2} {yb:.2} {w:.2} {h:.2} re\n"));
        return;
    }
    let k = r * 0.552_284_75;
    let x1 = x + w;
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} m\n", x + r, y_top));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} l\n", x1 - r, y_top));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n", x1 - r + k, y_top, x1, y_top - r + k, x1, y_top - r));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} l\n", x1, yb + r));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n", x1, yb + r - k, x1 - r + k, yb, x1 - r, yb));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} l\n", x + r, yb));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n", x + r - k, yb, x, yb + r - k, x, yb + r));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} l\n", x, y_top - r));
    let _ = IoWrite::write_fmt(buf, format_args!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n", x, y_top - r + k, x + r - k, y_top, x + r, y_top));
    buf.extend_from_slice(b"h\n");
}

#[derive(Clone, Copy)]
struct TextStyle {
    size: f64,
    color: Rgb,
    bold: bool,
}

impl TextStyle {
    const fn new(size: f64, color: Rgb, bold: bool) -> Self {
        Self { size, color, bold }
    }
}

fn draw_box(buf: &mut Vec<u8>, rect: [f64; 4], radius: f64, fill: Option<Rgb>, stroke: Option<(f64, Rgb)>) {
    let [x, y_top, w, h] = rect;
    buf.extend_from_slice(b"q\n");
    if let Some([fr, fg, fb]) = fill {
        let _ = IoWrite::write_fmt(buf, format_args!("{fr:.3} {fg:.3} {fb:.3} rg\n"));
    }
    if let Some((sw, [sr, sg, sb])) = stroke {
        let _ = IoWrite::write_fmt(buf, format_args!("{sw:.2} w {sr:.3} {sg:.3} {sb:.3} RG\n"));
    }
    rounded_rect_path(buf, x, y_top, w, h, radius);
    match (fill.is_some(), stroke.is_some()) {
        (true, true) => buf.extend_from_slice(b"B\n"),
        (true, false) => buf.extend_from_slice(b"f\n"),
        (false, true) => buf.extend_from_slice(b"S\n"),
        (false, false) => buf.extend_from_slice(b"n\n"),
    }
    buf.extend_from_slice(b"Q\n");
}

fn draw_hline(buf: &mut Vec<u8>, x1: f64, x2: f64, y: f64, width: f64, color: Rgb) {
    let [r, g, b] = color;
    let _ = IoWrite::write_fmt(buf, format_args!("q {width:.2} w {r:.3} {g:.3} {b:.3} RG {x1:.2} {y:.2} m {x2:.2} {y:.2} l S Q\n"));
}

fn draw_text_line(buf: &mut Vec<u8>, fonts: &ReportFonts, at: [f64; 2], style: TextStyle, text: &str) {
    let [x, baseline_y] = at;
    let [r, g, b] = style.color;
    let runs = fonts.segment_runs(text, style.bold);
    if runs.is_empty() {
        return;
    }
    let mut cx = x;
    let _ = IoWrite::write_fmt(buf, format_args!("q {r:.3} {g:.3} {b:.3} rg\n"));
    for (slot, chunk) in runs {
        let f = fonts.font_for_slot(slot);
        if let Some(hex) = encode_hex_tj(&f.metrics, &chunk) {
            let _ = IoWrite::write_fmt(buf, format_args!("BT /{} {:.2} Tf {cx:.2} {baseline_y:.2} Td {hex} Tj ET\n", f.tag, style.size));
        }
        cx += measure_encoded(&f.metrics, &chunk, style.size);
    }
    buf.extend_from_slice(b"Q\n");
}

fn normalize_side_snippet(raw: &str, zh: bool) -> String {
    if raw.trim().is_empty() { if zh { "(空白字符 / 缩进)".to_owned() } else { "(whitespace)".to_owned() } } else { raw.to_owned() }
}

fn cap_lines(mut lines: Vec<String>, max_lines: usize) -> Vec<String> {
    if lines.len() <= max_lines {
        return lines;
    }
    lines.truncate(max_lines);
    if let Some(last) = lines.last_mut()
        && !last.ends_with('…')
    {
        last.push('…');
    }
    lines
}

struct PreparedSide {
    tag: &'static str,
    tag_color: Rgb,
    text_color: Rgb,
    lines: Vec<String>,
}

struct PreparedCard {
    number: usize,
    kind_label: String,
    pages_label: String,
    color: Rgb,
    sides: Vec<PreparedSide>,
    empty_note: Option<&'static str>,
    height: f64,
}

fn prepare_card(card: &ReportCard, fonts: &ReportFonts, zh: bool) -> PreparedCard {
    let inner_w = CONTENT_W - 26.0;
    let body_line_h = 13.5;
    let max_lines_per_side = 14;
    let tag_col_w = if zh { 56.0 } else { 42.0 };
    let text_w = (inner_w - tag_col_w).max(120.0);

    let mut sides = Vec::new();
    if let Some(raw_left) = card.left_text.as_deref() {
        let shown = normalize_side_snippet(raw_left, zh);
        let lines = cap_lines(fonts.wrap_text(&shown, 9.2, text_w, false), max_lines_per_side);
        sides.push(PreparedSide { tag: if zh { "基准" } else { "Left" }, tag_color: [0.78, 0.16, 0.16], text_color: [0.22, 0.25, 0.32], lines });
    }
    if let Some(raw_right) = card.right_text.as_deref() {
        let shown = normalize_side_snippet(raw_right, zh);
        let lines = cap_lines(fonts.wrap_text(&shown, 9.2, text_w, false), max_lines_per_side);
        sides.push(PreparedSide { tag: if zh { "对比" } else { "Right" }, tag_color: [0.11, 0.35, 0.85], text_color: [0.06, 0.09, 0.16], lines });
    }

    let header_h = 25.0;
    let pad_v = 8.0;
    let empty_note = if sides.is_empty() {
        Some(if zh { "无文字内容，请查看文档高亮区域" } else { "No text; see highlighted regions in the document" })
    } else {
        None
    };

    let mut body_h = pad_v * 2.0;
    if sides.is_empty() {
        body_h += body_line_h;
    } else {
        for (i, side) in sides.iter().enumerate() {
            if i > 0 {
                body_h += 6.0;
            }
            body_h += side.lines.len().max(1) as f64 * body_line_h;
        }
    }

    PreparedCard {
        number: card.number,
        kind_label: card.kind_label.clone(),
        pages_label: card.pages_label.clone(),
        color: card.color,
        sides,
        empty_note,
        height: header_h + body_h,
    }
}

fn draw_card(buf: &mut Vec<u8>, card: &PreparedCard, y_top: f64, fonts: &ReportFonts) {
    let header_h = 25.0;
    let border: Rgb = [0.83, 0.86, 0.90];
    let bg_card: Rgb = [1.0, 1.0, 1.0];
    let bg_hdr: Rgb = [0.97, 0.98, 0.99];
    let text_dark: Rgb = [0.06, 0.09, 0.16];
    let text_muted: Rgb = [0.40, 0.45, 0.53];
    let pill_bg: Rgb = [0.92, 0.94, 0.97];

    // Outer card + header background + left category accent stripe.
    draw_box(buf, [MARGIN_X, y_top, CONTENT_W, card.height], 4.0, Some(bg_card), Some((0.65, border)));
    draw_box(buf, [MARGIN_X + 0.6, y_top - 0.6, CONTENT_W - 1.2, header_h], 0.0, Some(bg_hdr), None);
    draw_box(buf, [MARGIN_X, y_top, 3.5, card.height], 1.5, Some(card.color), None);
    draw_hline(buf, MARGIN_X + 3.5, MARGIN_X + CONTENT_W, y_top - header_h, 0.5, border);

    // Header title + page pill.
    let title_str = format!("#{}  {}", card.number, card.kind_label);
    draw_text_line(buf, fonts, [MARGIN_X + 12.0, y_top - 16.5], TextStyle::new(10.0, text_dark, true), &title_str);

    let page_w = fonts.measure_text(&card.pages_label, 8.2, false) + 14.0;
    let pill_x = MARGIN_X + CONTENT_W - 10.0 - page_w;
    draw_box(buf, [pill_x, y_top - 5.0, page_w, 15.0], 3.0, Some(pill_bg), None);
    draw_text_line(buf, fonts, [pill_x + 7.0, y_top - 15.5], TextStyle::new(8.2, text_muted, false), &card.pages_label);

    // Body sides.
    let mut cy = y_top - header_h - 8.0;
    let line_h = 13.5;
    let tag_x = MARGIN_X + 14.0;
    let text_x = if card.sides.first().is_some_and(|s| s.tag == "基准") { MARGIN_X + 54.0 } else { MARGIN_X + 50.0 };

    if let Some(empty) = card.empty_note {
        draw_text_line(buf, fonts, [tag_x, cy - 10.0], TextStyle::new(9.0, text_muted, false), empty);
        return;
    }

    for (idx, side) in card.sides.iter().enumerate() {
        if idx > 0 {
            draw_hline(buf, tag_x, MARGIN_X + CONTENT_W - 12.0, cy + 2.0, 0.4, [0.91, 0.93, 0.95]);
            cy -= 6.0;
        }
        draw_text_line(buf, fonts, [tag_x, cy - 9.8], TextStyle::new(8.5, side.tag_color, true), side.tag);
        for line in &side.lines {
            draw_text_line(buf, fonts, [text_x, cy - 9.8], TextStyle::new(9.2, side.text_color, false), line);
            cy -= line_h;
        }
    }
}

fn collect_all_report_text(spec: &CompareReportSpec) -> String {
    let mut buf = String::new();
    let _ = FmtWrite::write_fmt(
        &mut buf,
        format_args!("{}\n{}\n{}\n{}\n{}\n", spec.title, spec.subtitle, spec.old_name, spec.new_name, spec.summary_headline),
    );
    if spec.zh {
        buf.push_str("基准文件对比文件第页共总计无文字内容，请查看文档高亮区域空白字符缩进\n");
    } else {
        buf.push_str("Old file New Page of NanoPDF Compare Report Left Right No text; see highlighted regions in the document whitespace\n");
    }
    for b in &spec.badges {
        let _ = FmtWrite::write_fmt(&mut buf, format_args!("{} {}\n", b.count, b.label));
    }
    for c in &spec.cards {
        let _ = FmtWrite::write_fmt(&mut buf, format_args!("{} {}\n", c.kind_label, c.pages_label));
        if let Some(l) = &c.left_text {
            let _ = FmtWrite::write_fmt(&mut buf, format_args!("{l}\n"));
        }
        if let Some(r) = &c.right_text {
            let _ = FmtWrite::write_fmt(&mut buf, format_args!("{r}\n"));
        }
    }
    buf
}

fn add_page_chrome(buf: &mut Vec<u8>, fonts: &ReportFonts, spec: &CompareReportSpec, page_idx: usize, page_count: usize) {
    let rule: Rgb = [0.85, 0.88, 0.92];
    let muted: Rgb = [0.45, 0.50, 0.58];
    if page_idx > 0 {
        draw_text_line(buf, fonts, [MARGIN_X, PAGE_H - 34.0], TextStyle::new(8.5, muted, false), &spec.title);
        draw_hline(buf, MARGIN_X, MARGIN_X + CONTENT_W, PAGE_H - 42.0, 0.5, rule);
    }
    draw_hline(buf, MARGIN_X, MARGIN_X + CONTENT_W, 40.0, 0.5, rule);
    draw_text_line(buf, fonts, [MARGIN_X, 26.0], TextStyle::new(8.0, [0.58, 0.63, 0.70], false), "NanoPDF");
    let page_str =
        if spec.zh { format!("第 {} 页 / 共 {} 页", page_idx + 1, page_count) } else { format!("Page {} of {}", page_idx + 1, page_count) };
    let pw = fonts.measure_text(&page_str, 8.2, false);
    draw_text_line(buf, fonts, [MARGIN_X + CONTENT_W - pw, 26.0], TextStyle::new(8.2, muted, false), &page_str);
}

fn draw_first_page_header(buf: &mut Vec<u8>, fonts: &ReportFonts, spec: &CompareReportSpec) -> f64 {
    let mut y = TOP_Y_FIRST;
    let text_dark: Rgb = [0.06, 0.09, 0.16];
    let text_muted: Rgb = [0.39, 0.45, 0.54];
    let accent: Rgb = [0.15, 0.39, 0.92];

    // Title block with left accent bar.
    draw_box(buf, [MARGIN_X, y, 4.0, 32.0], 1.5, Some(accent), None);
    draw_text_line(buf, fonts, [MARGIN_X + 12.0, y - 14.0], TextStyle::new(17.0, text_dark, true), &spec.title);
    draw_text_line(buf, fonts, [MARGIN_X + 12.0, y - 29.0], TextStyle::new(9.2, text_muted, false), &spec.subtitle);
    y -= 44.0;

    // Metadata box (Old file / New file).
    let label_old = if spec.zh { "基准文件 (Old)" } else { "Old file" };
    let label_new = if spec.zh { "对比文件 (New)" } else { "New file" };
    let label_col_w = if spec.zh { 90.0 } else { 62.0 };
    let name_w = (CONTENT_W - label_col_w - 24.0).max(160.0);
    let old_lines = cap_lines(fonts.wrap_text(&spec.old_name, 9.2, name_w, false), 4);
    let new_lines = cap_lines(fonts.wrap_text(&spec.new_name, 9.2, name_w, false), 4);
    let line_h = 13.0;
    let row1_h = old_lines.len().max(1) as f64 * line_h + 12.0;
    let row2_h = new_lines.len().max(1) as f64 * line_h + 12.0;
    let meta_h = row1_h + row2_h;

    draw_box(buf, [MARGIN_X, y, CONTENT_W, meta_h], 5.0, Some([0.97, 0.98, 0.99]), Some((0.65, [0.82, 0.85, 0.90])));
    draw_text_line(buf, fonts, [MARGIN_X + 12.0, y - 15.0], TextStyle::new(8.8, text_muted, true), label_old);
    for (idx, line) in old_lines.iter().enumerate() {
        draw_text_line(buf, fonts, [MARGIN_X + 12.0 + label_col_w, y - 15.0 - idx as f64 * line_h], TextStyle::new(9.2, text_dark, false), line);
    }
    let mid_y = y - row1_h;
    draw_hline(buf, MARGIN_X + 10.0, MARGIN_X + CONTENT_W - 10.0, mid_y, 0.5, [0.88, 0.91, 0.94]);
    draw_text_line(buf, fonts, [MARGIN_X + 12.0, mid_y - 15.0], TextStyle::new(8.8, text_muted, true), label_new);
    for (idx, line) in new_lines.iter().enumerate() {
        draw_text_line(buf, fonts, [MARGIN_X + 12.0 + label_col_w, mid_y - 15.0 - idx as f64 * line_h], TextStyle::new(9.2, text_dark, false), line);
    }
    y -= meta_h + 12.0;

    // Missing CJK notice (kept in ASCII/English so it is always readable even without CRAFT_FONTS_DIR).
    if fonts.escaped_count > 0 {
        let notice = "Note: This build has no embedded CJK font (CRAFT_FONTS_DIR unset); non-Latin characters appear as [U+XXXX].";
        let notice_lines = fonts.wrap_text(notice, 8.4, CONTENT_W - 24.0, false);
        let nh = notice_lines.len().max(1) as f64 * 11.5 + 10.0;
        draw_box(buf, [MARGIN_X, y, CONTENT_W, nh], 4.0, Some([1.0, 0.98, 0.92]), Some((0.6, [0.95, 0.72, 0.25])));
        for (idx, line) in notice_lines.iter().enumerate() {
            draw_text_line(buf, fonts, [MARGIN_X + 10.0, y - 13.0 - idx as f64 * 11.5], TextStyle::new(8.4, [0.55, 0.34, 0.04], false), line);
        }
        y -= nh + 10.0;
    }

    // Summary headline + colored category badges.
    draw_text_line(buf, fonts, [MARGIN_X, y - 11.0], TextStyle::new(11.0, text_dark, true), &spec.summary_headline);
    y -= 22.0;

    if !spec.badges.is_empty() {
        let mut bx = MARGIN_X;
        let mut by = y;
        let pill_h = 18.0;
        for badge in &spec.badges {
            let txt = format!("{} {}", badge.count, badge.label);
            let pw = fonts.measure_text(&txt, 8.5, false) + 22.0;
            if bx + pw > MARGIN_X + CONTENT_W && bx > MARGIN_X {
                bx = MARGIN_X;
                by -= pill_h + 6.0;
            }
            let bg = [0.96 + badge.color[0] * 0.04, 0.96 + badge.color[1] * 0.04, 0.96 + badge.color[2] * 0.04];
            draw_box(buf, [bx, by, pw, pill_h], 4.0, Some(bg), Some((0.5, [0.85, 0.88, 0.92])));
            draw_box(buf, [bx + 6.0, by - 5.5, 6.0, 6.0], 1.5, Some(badge.color), None);
            draw_text_line(buf, fonts, [bx + 15.0, by - 12.2], TextStyle::new(8.5, text_dark, false), &txt);
            bx += pw + 8.0;
        }
        y = by - pill_h - 12.0;
    }

    draw_hline(buf, MARGIN_X, MARGIN_X + CONTENT_W, y + 4.0, 0.75, [0.85, 0.88, 0.92]);
    y - 8.0
}

pub(crate) fn render_compare_report_doc(spec: &CompareReportSpec) -> Result<Document, EditError> {
    let mut doc = Document::new_empty();
    let all_text = collect_all_report_text(spec);
    let fonts = ReportFonts::prepare(&mut doc, &all_text, spec.zh)?;

    let mut page_streams: Vec<Vec<u8>> = vec![Vec::new()];
    let mut y = {
        let Some(first) = page_streams.first_mut() else {
            return Err(EditError::Invalid("failed to allocate report page".into()));
        };
        draw_first_page_header(first, &fonts, spec)
    };

    let cards: Vec<PreparedCard> = spec.cards.iter().map(|c| prepare_card(c, &fonts, spec.zh)).collect();
    if cards.is_empty() {
        let msg = if spec.zh { "未检测到差异。" } else { "No differences found." };
        if let Some(first) = page_streams.first_mut() {
            draw_text_line(first, &fonts, [MARGIN_X, y - 14.0], TextStyle::new(10.0, [0.40, 0.45, 0.53], false), msg);
        }
    } else {
        for card in &cards {
            if y - card.height < BOTTOM_Y && page_streams.last().is_some_and(|s| !s.is_empty()) {
                page_streams.push(Vec::new());
                y = TOP_Y_CONT;
            }
            if let Some(buf) = page_streams.last_mut() {
                draw_card(buf, card, y, &fonts);
            }
            y -= card.height + 10.0;
        }
    }

    let total_pages = page_streams.len();
    for (idx, buf) in page_streams.iter_mut().enumerate() {
        add_page_chrome(buf, &fonts, spec, idx, total_pages);
    }

    let tree = doc
        .root()
        .and_then(|r| doc.get(r).as_dict().and_then(|d| d.reference(b"Pages")))
        .ok_or_else(|| EditError::Invalid("new report document has no page tree".into()))?;
    let mut page_refs = Vec::with_capacity(total_pages);
    let mut shared_res = Dict::new();
    shared_res.set(b"Font".to_vec(), Object::Dict(fonts.resources.clone()));
    let shared_res_ref = Object::Ref(doc.add(shared_res));

    for stream_bytes in page_streams {
        let content_ref = doc.add(Object::Stream(Stream::flate(Dict::new(), &stream_bytes)));
        let mut page = Dict::new();
        page.set(b"Type".to_vec(), Object::name("Page"));
        page.set(b"Parent".to_vec(), Object::Ref(tree));
        page.set(b"MediaBox".to_vec(), Object::Array(vec![0.into(), 0.into(), Object::Real(PAGE_W), Object::Real(PAGE_H)]));
        page.set(b"Resources".to_vec(), shared_res_ref.clone());
        page.set(b"Contents".to_vec(), Object::Ref(content_ref));
        page_refs.push(Object::Ref(doc.add(page)));
    }
    let count = i64::try_from(page_refs.len()).map_err(|_| EditError::Invalid("too many report pages".into()))?;
    doc.update_dict(tree, |d| {
        d.set(b"Count".to_vec(), Object::Int(count));
        d.set(b"Kids".to_vec(), Object::Array(page_refs));
    })
    .map_err(|e| EditError::Invalid(e.to_string()))?;

    let mut info = Dict::new();
    info.set(b"Title".to_vec(), PdfString::text(&spec.title));
    info.set(b"Producer".to_vec(), PdfString::text("NanoPDF"));
    let info_ref = doc.add(info);
    doc.trailer_mut().set(b"Info".to_vec(), Object::Ref(info_ref));

    Ok(doc)
}

pub(crate) fn build_local_compare_report(c: &nanopdf_compare::Comparison, old_name: &str, new_name: &str) -> Result<Document, EditError> {
    let summary_headline = format!(
        "{} changes: {} replaced, {} inserted, {} deleted.",
        c.changes.len(),
        c.count(super::Kind::Replaced),
        c.count(super::Kind::Inserted),
        c.count(super::Kind::Deleted),
    );
    let badges = vec![
        ReportBadge { label: "Replaced".to_owned(), count: c.count(super::Kind::Replaced), color: super::colour(super::Kind::Replaced) },
        ReportBadge { label: "Inserted".to_owned(), count: c.count(super::Kind::Inserted), color: super::colour(super::Kind::Inserted) },
        ReportBadge { label: "Deleted".to_owned(), count: c.count(super::Kind::Deleted), color: super::colour(super::Kind::Deleted) },
    ];
    let cards = c
        .changes
        .iter()
        .enumerate()
        .map(|(idx, ch)| ReportCard {
            number: idx + 1,
            kind_label: ch.kind.label().to_owned(),
            pages_label: format!("p.{} | p.{}", ch.old.page + 1, ch.new.page + 1),
            color: super::colour(ch.kind),
            left_text: (!ch.old.text.is_empty()).then(|| ch.old.text.clone()),
            right_text: (!ch.new.text.is_empty()).then(|| ch.new.text.clone()),
        })
        .collect();
    render_compare_report_doc(&CompareReportSpec {
        title: "Compare Report".to_owned(),
        subtitle: "Local Text Comparison".to_owned(),
        old_name: old_name.to_owned(),
        new_name: new_name.to_owned(),
        summary_headline,
        badges,
        cards,
        zh: false,
    })
}

pub(crate) fn build_nanodoc_compare_report(diff: &super::NanoDocComparison, old_name: &str, new_name: &str, zh: bool) -> Result<Document, EditError> {
    use nanodoc_client::{DiffCategory, diff_type_label};

    let active_items: Vec<_> = diff.items.iter().filter(|it| it.category != DiffCategory::Equal).collect();
    let active_count = active_items.len();
    let summary_headline = if zh {
        format!("共发现 {active_count} 处差异")
    } else if active_count == 1 {
        "1 difference found".to_owned()
    } else {
        format!("{active_count} differences found")
    };

    let categories = [
        (DiffCategory::Replace, if zh { "改动" } else { "Changed" }),
        (DiffCategory::Insert, if zh { "新增" } else { "Added" }),
        (DiffCategory::Delete, if zh { "删除" } else { "Removed" }),
        (DiffCategory::Faulty, if zh { "错别字" } else { "Typo" }),
        (DiffCategory::Format, if zh { "格式" } else { "Format" }),
    ];
    let badges = categories
        .into_iter()
        .filter_map(|(cat, label)| {
            let count = diff.count_by_category(cat);
            (count > 0).then(|| ReportBadge { label: label.to_owned(), count, color: super::nanodoc_colour(cat) })
        })
        .collect();

    let cards = active_items
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let lp = item.left.primary_page().map(|p| format!("{}", p + 1)).unwrap_or_else(|| "-".to_owned());
            let rp = item.right.primary_page().map(|p| format!("{}", p + 1)).unwrap_or_else(|| "-".to_owned());
            let pages_label = if zh { format!("第 {lp} 页 | 第 {rp} 页") } else { format!("p.{lp} | p.{rp}") };
            ReportCard {
                number: idx + 1,
                kind_label: diff_type_label(&item.main_type, zh).into_owned(),
                pages_label,
                color: super::nanodoc_colour(item.category),
                left_text: (!item.left.display_text.is_empty()).then(|| item.left.display_text.clone()),
                right_text: (!item.right.display_text.is_empty()).then(|| item.right.display_text.clone()),
            }
        })
        .collect();

    render_compare_report_doc(&CompareReportSpec {
        title: if zh { "文档比对报告" } else { "Compare Report" }.to_owned(),
        subtitle: if zh { "NanoDoc 智能比对" } else { "NanoDoc Semantic Comparison" }.to_owned(),
        old_name: old_name.to_owned(),
        new_name: new_name.to_owned(),
        summary_headline,
        badges,
        cards,
        zh,
    })
}
