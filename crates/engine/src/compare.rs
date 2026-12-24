//! Compare files: the text differences between two open documents, a report, and the
//! differences marked as comments in the newer one.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nanopdf_cos::ObjRef;

pub use nanopdf_compare::{Change, Comparison, Kind, Side};
// How far Office export reads into form XObjects; `OfficeExport::truncated_pages` lists the pages
// that draw more.
pub use nanopdf_edit::{MAX_FORM_DEPTH, MAX_FORM_VISITS};

#[path = "compare_nanodoc.rs"]
mod nanodoc;
#[path = "compare_report.rs"]
mod report;
pub use nanodoc::{
    CompareOutcome, HighlightDiagnostic, NanoDocComparison, PageBox, ResolvedNanoDocDiffItem, ResolvedSide, nanodoc_colour, resolve_nanodoc_diff,
    resolve_nanodoc_diff_with_rotations,
};

use crate::{DocId, Edit, EditError, Markup, NewAnnotation, NoteIcon, Session, Shape};

/// Most bytes of encoded pictures one Office export prepares, counting each image object once
/// (the Word and PowerPoint writers keep at most 512 MiB of them as well).
pub const MAX_EXPORT_IMAGE_BYTES: usize = 512 << 20;

/// Acrobat's compare colours: replaced blue, inserted green, deleted red.
pub fn colour(kind: Kind) -> crate::Rgb {
    match kind {
        Kind::Replaced => [0.2, 0.45, 0.95],
        Kind::Inserted => [0.2, 0.75, 0.3],
        Kind::Deleted => [0.9, 0.25, 0.25],
    }
}

/// Snapshot of two open documents for running local text + visual comparison off the UI thread.
#[derive(Clone)]
pub struct LocalCompareJob {
    pub old_bytes: Arc<Vec<u8>>,
    pub old_password: Option<String>,
    pub old_info: nanopdf_render::DocInfo,
    pub old_generation: u64,
    pub new_bytes: Arc<Vec<u8>>,
    pub new_password: Option<String>,
    pub new_info: nanopdf_render::DocInfo,
    pub new_generation: u64,
}

/// Result of a completed [`LocalCompareJob`].
#[derive(Clone, Debug)]
pub struct LocalCompareOutput {
    pub comparison: Comparison,
    pub visual: Vec<(usize, [f64; 4])>,
    pub old_generation: u64,
    pub new_generation: u64,
}

struct SnapshotRef<'a> {
    bytes: Arc<Vec<u8>>,
    password: Option<&'a str>,
    info: &'a nanopdf_render::DocInfo,
}

fn words_from_snapshot(side: SnapshotRef<'_>, cancel: Option<&AtomicBool>, mut on_page: impl FnMut()) -> Option<Vec<nanopdf_compare::Word>> {
    let config = nanopdf_render::RenderConfig { password: side.password.map(Arc::from), ..Default::default() };
    let mut r = nanopdf_render::PageRenderer::new(side.bytes, config);
    let mut out = Vec::new();
    for (page, info) in side.info.pages.iter().enumerate() {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return None;
        }
        let res = r.render(nanopdf_render::RenderRequest { page, kind: nanopdf_render::RequestKind::Text, scale: 1.0, ..Default::default() });
        if let Some(t) = res.text {
            out.extend(crate::js::page_words(&t, info).into_iter().map(|(text, rect)| nanopdf_compare::Word { text, page, rect }));
        }
        on_page();
    }
    Some(out)
}

fn visual_from_snapshot(
    old: SnapshotRef<'_>,
    new: SnapshotRef<'_>,
    dpi: f32,
    cancel: Option<&AtomicBool>,
    mut on_page: impl FnMut(),
) -> Option<Vec<(usize, [f64; 4])>> {
    let make_renderer = |side: &SnapshotRef<'_>| {
        nanopdf_render::PageRenderer::new(
            side.bytes.clone(),
            nanopdf_render::RenderConfig { password: side.password.map(Arc::from), ..Default::default() },
        )
    };
    let (mut ra, mut rb) = (make_renderer(&old), make_renderer(&new));
    let scale = dpi.clamp(18.0, 150.0) / 72.0;
    let mut out = Vec::new();
    for (page, info) in new.info.pages.iter().enumerate().take(old.info.pages.len()) {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return None;
        }
        let req = nanopdf_render::RenderRequest { page, scale, ..Default::default() };
        let (x, y) = (ra.render(req), rb.render(req));
        if x.error.is_none() && y.error.is_none() {
            let s = y.width as f32 / info.width.max(1e-3);
            for r in nanopdf_compare::visual_regions((&y.rgba, y.width, y.height), (&x.rgba, x.width, x.height), 24) {
                let p = info.view_to_user(r[0] as f32 / s, r[1] as f32 / s);
                let q = info.view_to_user(r[2] as f32 / s, r[3] as f32 / s);
                out.push((page, [p[0].min(q[0]) as f64, p[1].min(q[1]) as f64, p[0].max(q[0]) as f64, p[1].max(q[1]) as f64]));
            }
        }
        on_page();
    }
    Some(out)
}

impl LocalCompareJob {
    /// Total page work units across text extraction and visual rendering.
    pub fn total_steps(&self) -> usize {
        let old_pages = self.old_info.pages.len();
        let new_pages = self.new_info.pages.len();
        old_pages + new_pages + old_pages.min(new_pages)
    }

    /// Run word diff and 72-DPI visual diff, checking `cancel` between pages and reporting progress.
    pub fn run_with_progress(&self, cancel: Option<&AtomicBool>, mut on_progress: impl FnMut(usize, usize)) -> Result<LocalCompareOutput, EditError> {
        let total = self.total_steps().max(1);
        let mut done = 0usize;
        let run = || -> Result<LocalCompareOutput, EditError> {
            let old_words = words_from_snapshot(
                SnapshotRef { bytes: self.old_bytes.clone(), password: self.old_password.as_deref(), info: &self.old_info },
                cancel,
                || {
                    done += 1;
                    on_progress(done, total);
                },
            )
            .ok_or(EditError::Cancelled)?;
            let new_words = words_from_snapshot(
                SnapshotRef { bytes: self.new_bytes.clone(), password: self.new_password.as_deref(), info: &self.new_info },
                cancel,
                || {
                    done += 1;
                    on_progress(done, total);
                },
            )
            .ok_or(EditError::Cancelled)?;
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(EditError::Cancelled);
            }
            let comparison = nanopdf_compare::compare(&old_words, &new_words);
            let visual = visual_from_snapshot(
                SnapshotRef { bytes: self.old_bytes.clone(), password: self.old_password.as_deref(), info: &self.old_info },
                SnapshotRef { bytes: self.new_bytes.clone(), password: self.new_password.as_deref(), info: &self.new_info },
                72.0,
                cancel,
                || {
                    done += 1;
                    on_progress(done, total);
                },
            )
            .ok_or(EditError::Cancelled)?;
            Ok(LocalCompareOutput { comparison, visual, old_generation: self.old_generation, new_generation: self.new_generation })
        };
        crate::guard(run).map_err(EditError::Invalid)?
    }
}

impl crate::Document {
    /// Standards ▸ Verify PDF/A: the rules the document breaks for `level`.
    pub fn pdfa_verify(&self, level: nanopdf_preflight::Level) -> Vec<nanopdf_preflight::Issue> {
        self.editor.as_ref().map(|e| nanopdf_preflight::verify(&e.cos, level)).unwrap_or_default()
    }

    /// The standards the document declares (Standards panel).
    pub fn standards(&self) -> nanopdf_preflight::Declared {
        self.editor.as_ref().map(|e| nanopdf_preflight::declared(&e.cos)).unwrap_or_default()
    }

    /// Every word of the document in reading order, with page and box.
    pub fn words(&self) -> Vec<nanopdf_compare::Word> {
        words_from_snapshot(SnapshotRef { bytes: self.bytes.clone(), password: self.password.as_deref(), info: &self.info }, None, || {})
            .unwrap_or_default()
    }
}

impl Session {
    /// Prepare a self-contained snapshot job for running local comparison off the UI thread.
    pub fn local_compare_job(&self, old: DocId, new: DocId) -> Result<LocalCompareJob, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        a.check_copying()?;
        b.check_copying()?;
        Ok(LocalCompareJob {
            old_bytes: a.bytes.clone(),
            old_password: a.password.clone(),
            old_info: a.info.clone(),
            old_generation: a.edit_generation(),
            new_bytes: b.bytes.clone(),
            new_password: b.password.clone(),
            new_info: b.info.clone(),
            new_generation: b.edit_generation(),
        })
    }

    /// Compare files: the text differences from document `old` to document `new`. The result
    /// carries both documents' text, so both must allow copying it.
    pub fn compare(&self, old: DocId, new: DocId) -> Result<Comparison, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        a.check_copying()?;
        b.check_copying()?;
        Ok(nanopdf_compare::compare(&a.words(), &b.words()))
    }

    /// Visual compare: regions where page n of `new` looks different from page n of `old`
    /// (rendered at `dpi`), as (page, user-space box in `new`).
    pub fn compare_visual(&self, old: DocId, new: DocId, dpi: f32) -> Result<Vec<(usize, [f64; 4])>, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        Ok(visual_from_snapshot(
            SnapshotRef { bytes: a.bytes.clone(), password: a.password.as_deref(), info: &a.info },
            SnapshotRef { bytes: b.bytes.clone(), password: b.password.as_deref(), info: &b.info },
            dpi,
            None,
            || {},
        )
        .unwrap_or_default())
    }

    /// The compare report as a new PDF (not opened).
    pub fn compare_report(&self, old: DocId, new: DocId) -> Result<Arc<Vec<u8>>, EditError> {
        let c = self.compare(old, new)?;
        let name = |id| self.get(id).map(|d| d.name.clone()).unwrap_or_default();
        let doc = report::build_local_compare_report(&c, &name(old), &name(new))?;
        self.write_new(&doc)
    }

    /// Mark the differences in `new` as comments: highlights over replaced and inserted text
    /// (blue, green) and a note where text was deleted (red), authored "Compare". One undoable
    /// step; returns how many comments were added.
    pub fn mark_differences(&mut self, old: DocId, new: DocId) -> Result<usize, EditError> {
        let c = self.compare(old, new)?;
        let mut edits = Vec::new();
        for ch in &c.changes {
            let color = colour(ch.kind);
            let contents = match ch.kind {
                Kind::Replaced => format!("Replaced: \"{}\" with \"{}\"", ch.old.text, ch.new.text),
                Kind::Inserted => format!("Inserted: \"{}\"", ch.new.text),
                Kind::Deleted => format!("Deleted: \"{}\"", ch.old.text),
            };
            let shape = if ch.new.rects.is_empty() {
                let Some(r) = ch.new.near else { continue };
                Shape::Note { at: [r[0], r[3]], icon: NoteIcon::Note }
            } else {
                Shape::TextMarkup {
                    kind: Markup::Highlight,
                    quads: ch.new.rects.iter().map(|r| [r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]).collect(),
                }
            };
            let mut style = crate::Style::default_for(&shape);
            style.color = color;
            edits.push(Edit::AddAnnotation(NewAnnotation { page: ch.new.page, shape, style, contents, author: "Compare".into() }));
        }
        let n = edits.len();
        if n > 0 {
            self.apply(new, Edit::Batch { label: "Mark differences".into(), edits })?;
        }
        Ok(n)
    }
}

/// Export a PDF ▸ Word, PowerPoint, HTML or RTF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeFormat {
    Docx,
    Pptx,
    Html,
    Rtf,
    Markdown,
}

impl OfficeFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OfficeFormat::Docx => "docx",
            OfficeFormat::Pptx => "pptx",
            OfficeFormat::Html => "html",
            OfficeFormat::Rtf => "rtf",
            OfficeFormat::Markdown => "md",
        }
    }

    pub fn from_extension(ext: &str) -> Option<OfficeFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "docx" => Some(OfficeFormat::Docx),
            "pptx" => Some(OfficeFormat::Pptx),
            "html" | "htm" => Some(OfficeFormat::Html),
            "rtf" => Some(OfficeFormat::Rtf),
            "md" | "markdown" => Some(OfficeFormat::Markdown),
            _ => None,
        }
    }
}

/// A Word, PowerPoint, HTML, RTF or Markdown export ([`crate::Document::export_office_checked`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfficeExport {
    /// The exported file.
    pub bytes: Vec<u8>,
    /// Pages (0-based) that draw forms nested deeper than [`MAX_FORM_DEPTH`] or more of them
    /// than [`MAX_FORM_VISITS`], or pictures past [`MAX_EXPORT_IMAGE_BYTES`] or past what one export
    /// may decode: export stops reading there to stay bounded on hostile files, so the text and images of those forms, or
    /// those pictures, are missing from `bytes`.
    pub truncated_pages: Vec<usize>,
}

/// An image object prepared for Office export: its file extension and encoded bytes, or why it is
/// left out (`Err(true)`: past [`MAX_EXPORT_IMAGE_BYTES`], or what the export may decode;
/// `Err(false)`: it can't be encoded).
type PreparedImage = Result<(&'static str, Arc<[u8]>), bool>;

impl crate::Document {
    /// The pages as paragraphs and images (for Word, HTML and RTF export), including what
    /// form XObjects draw.
    pub fn export_pages(&self) -> Vec<nanopdf_export::Page> {
        self.export_pages_checked(true, MAX_EXPORT_IMAGE_BYTES).0
    }

    /// [`Self::export_pages`], and the pages whose forms were left partly unread or whose
    /// pictures went past `image_budget` bytes ([`OfficeExport::truncated_pages`]). Without
    /// `images` no picture is prepared.
    pub(crate) fn export_pages_checked(&self, images: bool, image_budget: usize) -> (Vec<nanopdf_export::Page>, Vec<usize>) {
        let Some(editor) = self.editor.as_ref() else { return (Vec::new(), Vec::new()) };
        self.export_pages_within(images, image_budget, &mut nanopdf_cos::ImageBudget::new(&editor.cos))
    }

    /// [`Self::export_pages_checked`], its pictures decoded within `image_work`, which is shared
    /// by the whole export: a picture past it is left out like one past `image_budget`.
    pub(crate) fn export_pages_within(
        &self,
        images: bool,
        image_budget: usize,
        image_work: &mut nanopdf_cos::ImageBudget,
    ) -> (Vec<nanopdf_export::Page>, Vec<usize>) {
        let Some(cos) = self.editor.as_ref().map(|e| &e.cos) else { return (Vec::new(), Vec::new()) };
        let mut truncated = Vec::new();
        // Each image object is encoded once and shared by every place that draws it.
        let mut encoded: HashMap<ObjRef, PreparedImage> = HashMap::new();
        let mut image_bytes = image_budget;
        let pages = self
            .info
            .pages
            .iter()
            .enumerate()
            .map(|(i, info)| {
                // Export uses the visible page in points, y up. Raw PDF coordinates include
                // CropBox offsets and precede /Rotate and /UserUnit.
                let visible_rect = |r: [f64; 4]| {
                    let a = info.user_to_view(r[0] as f32, r[1] as f32);
                    let b = info.user_to_view(r[2] as f32, r[3] as f32);
                    [a[0].min(b[0]) as f64, (info.height - a[1].max(b[1])) as f64, a[0].max(b[0]) as f64, (info.height - a[1].min(b[1])) as f64]
                };
                let crop_width = f64::from(info.crop[2] - info.crop[0]);
                let display_width = f64::from(if info.rotation % 180 == 0 { info.width } else { info.height });
                let unit = if crop_width > 0.0 && crop_width.is_finite() && display_width.is_finite() { display_width / crop_width } else { 1.0 };
                let reading = nanopdf_edit::reading_blocks_checked(cos, i).unwrap_or_default();
                let forms_unread = reading.truncated;
                let blocks = reading
                    .blocks
                    .into_iter()
                    .filter(|b| !b.text.trim().is_empty())
                    .map(|b| {
                        let f = b.base_font.to_ascii_lowercase();
                        // `text` is trimmed; the editor text keeps the source's own spaces.
                        let space_around = [b.editor_text.starts_with(char::is_whitespace), b.editor_text.ends_with(char::is_whitespace)];
                        nanopdf_export::Block {
                            space_around,
                            text: b.text,
                            rect: visible_rect(b.rect),
                            size: b.size * unit,
                            bold: f.contains("bold") || f.contains("black") || f.contains("heavy"),
                            italic: f.contains("italic") || f.contains("oblique"),
                            color: b.color,
                            rotation: b.rotation - f64::from(info.rotation),
                        }
                    })
                    .collect();
                let placed = if images { nanopdf_edit::reading_images(cos, i).unwrap_or_default() } else { Vec::new() };
                let mut over_budget = false;
                let images = placed
                    .iter()
                    .filter_map(|im| {
                        let object = im.object?;
                        let prepared = encoded.entry(object).or_insert_with(|| {
                            let refused = image_work.refused();
                            let (ext, bytes) =
                                nanopdf_create::image_file_within(cos, object, &mut *image_work).map_err(|_| image_work.refused() > refused)?;
                            image_bytes = image_bytes.checked_sub(bytes.len()).ok_or(true)?;
                            Ok((if ext == "jpg" { "jpg" } else { "png" }, Arc::from(bytes)))
                        });
                        over_budget |= matches!(prepared, Err(true));
                        let (ext, bytes) = prepared.clone().ok()?;
                        Some(nanopdf_export::Image {
                            ext,
                            bytes,
                            rect: visible_rect(im.rect),
                            size: [im.matrix[0].hypot(im.matrix[1]) * unit, im.matrix[2].hypot(im.matrix[3]) * unit],
                            rotation: im.matrix[1].atan2(im.matrix[0]).to_degrees() - f64::from(info.rotation),
                        })
                    })
                    .collect();
                if forms_unread || over_budget {
                    truncated.push(i);
                }
                // The page colour (Edit a PDF ▸ Background, a producer's page fill) for formats that keep one.
                let background = nanopdf_edit::page_background(cos, i).ok().flatten();
                nanopdf_export::Page { width: info.width as f64, height: info.height as f64, blocks, images, background }
            })
            .collect();
        (pages, truncated)
    }

    /// The document as a Word, PowerPoint, HTML or RTF file.
    pub fn export_office(&self, format: OfficeFormat) -> Vec<u8> {
        self.export_office_checked(format).bytes
    }

    /// [`Self::export_office`], and the pages whose text it had to leave out
    /// ([`OfficeExport::truncated_pages`]).
    pub fn export_office_checked(&self, format: OfficeFormat) -> OfficeExport {
        // RTF and Markdown leave pictures out.
        let (pages, truncated_pages) =
            self.export_pages_checked(!matches!(format, OfficeFormat::Rtf | OfficeFormat::Markdown), MAX_EXPORT_IMAGE_BYTES);
        let title = self.info.title.clone().unwrap_or_else(|| self.name.trim_end_matches(".pdf").to_string());
        let bytes = match format {
            OfficeFormat::Docx => nanopdf_export::docx(&pages, &title),
            OfficeFormat::Pptx => nanopdf_export::pptx(&pages, &title),
            OfficeFormat::Html => nanopdf_export::html(&pages, &title).into_bytes(),
            OfficeFormat::Rtf => nanopdf_export::rtf(&pages).into_bytes(),
            OfficeFormat::Markdown => nanopdf_export::markdown(&pages).into_bytes(),
        };
        OfficeExport { bytes, truncated_pages }
    }
}
