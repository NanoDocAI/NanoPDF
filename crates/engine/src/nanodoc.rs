//! Snapshot-bound NanoDoc element blocks. Native PDF selection stays independent.
use crate::{Document, Session};
pub use nanodoc_client::{EnhancementMode, NanoDocSettings, ParseResult, SelectionDocument};
use nanopdf_render::PageText;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
mod account;
mod error;
mod geometry;
mod reading;
mod table_rows;
#[cfg(not(target_arch = "wasm32"))]
pub use account::{NanoDocAccountSession, NanoDocLoginConfig, NanoDocSavedAccount};
pub use error::SelectionFailure;
pub(crate) use geometry::PageTransform;
#[cfg(not(target_arch = "wasm32"))]
pub use nanodoc_client::{
    CachedDiff, CachedParse, DiffCache, DiffError, DiffProgress, DiffStage, IpRegionClient, NanoDocCache, NanoDocLoginMethod, NanoDocSite,
};
pub use nanodoc_client::{DiffCategory, DiffFilterGroup, NanoDocDiffData, NanoDocDiffId, NanoDocDiffItem, diff_type_label};
pub const MAX_DOCUMENT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_SESSION_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct NanoDocTable {
    pub index: usize,
    pub page: usize,
    pub rect: [f32; 4],
    pub can_copy_whole: bool,
}
/// A complete service element. Locations on different pages share `element`.
#[derive(Clone, Debug, PartialEq)]
pub struct NanoDocLayoutRegion {
    pub element: usize,
    pub order: usize,
    pub kind: String,
    pub rect: [f32; 4],
    pub quad: [[f32; 2]; 4],
    pub text: Arc<str>,
    pub table: Option<usize>,
}
/// Native PDF text selection, in displayed points or zero-based glyph indexes.
#[derive(Clone, Copy, Debug)]
pub enum TextSelection {
    Run { from: usize, to: usize },
    Rect([f32; 4]),
}

impl TextSelection {
    pub fn indices(self, text: &PageText) -> Vec<usize> {
        match self {
            Self::Run { from, to } => (from.min(to)..from.max(to).saturating_add(1).min(text.glyphs.len())).collect(),
            Self::Rect(rect) => {
                if rect.iter().all(|v| v.is_finite()) && rect[0] != rect[2] && rect[1] != rect[3] {
                    text.glyphs_in(rect)
                } else {
                    Vec::new()
                }
            }
        }
    }

    pub fn text(self, text: &PageText) -> String {
        match self {
            Self::Run { from, to } => text.text_of(from.min(to)..from.max(to).saturating_add(1)),
            Self::Rect(_) => text.column_text(&self.indices(text)),
        }
    }
}

/// Snapshot-bound service blocks and logical tables.
pub struct NanoDocSelection {
    bytes: Arc<Vec<u8>>,
    layout: BTreeMap<usize, Vec<NanoDocLayoutRegion>>,
    tables: Vec<nanodoc_client::TableRegion>,
    elements: BTreeMap<usize, (usize, usize)>,
    copyable_tables: BTreeSet<usize>,
    transforms: BTreeMap<usize, PageTransform>,
    view_rotations: BTreeMap<usize, f32>,
    retained_bytes: usize,
}
impl NanoDocSelection {
    pub fn from_result(source: &Document, result: &ParseResult) -> Result<Self, SelectionFailure> {
        let json = result.result_json.as_ref().ok_or(SelectionFailure::Data("missing result.json"))?;
        let parsed = SelectionDocument::try_from_result_json(json)?.ok_or(SelectionFailure::Data("no usable page-linked text or layout"))?;
        Self::prepare(source, parsed)
    }
    pub fn prepare(source: &Document, parsed: SelectionDocument) -> Result<Self, SelectionFailure> {
        if parsed.tables.len() > 4096 || parsed.page_rotations.len() > 4096 || parsed.layout.len() > 50_000 {
            return Err(SelectionFailure::StructureLimit("4096 pages or tables / 50000 layout regions"));
        }
        let mut out = Self {
            bytes: source.bytes.clone(),
            layout: BTreeMap::new(),
            tables: Vec::new(),
            elements: BTreeMap::new(),
            copyable_tables: BTreeSet::new(),
            transforms: BTreeMap::new(),
            view_rotations: BTreeMap::new(),
            retained_bytes: 0,
        };
        for (&page, &angle) in &parsed.page_rotations {
            let Some(info) = source.info.pages.get(page) else { continue };
            PageTransform::new(info, angle)?;
            out.charge(64)?;
            out.view_rotations.insert(page, (-angle).rem_euclid(360.0));
        }
        let mut text_storage = BTreeSet::new();
        for (order, block) in parsed.layout.into_iter().enumerate() {
            let Some(info) = source.info.pages.get(block.page) else { continue };
            let transform = PageTransform::new(info, parsed.page_rotations.get(&block.page).copied().unwrap_or(0.0))?;
            let Some((rect, quad)) = transform.glyph(block.rect) else { continue };
            if !out.layout.contains_key(&block.page) && out.layout.len() >= 4096 {
                return Err(SelectionFailure::StructureLimit("4096 layout pages"));
            }
            let text_bytes = if text_storage.insert(Arc::as_ptr(&block.text)) { block.text.len() } else { 0 };
            out.charge(2 * std::mem::size_of::<NanoDocLayoutRegion>() + block.kind.len() + text_bytes + 256)?;
            let blocks = out.layout.entry(block.page).or_default();
            out.elements.entry(block.element).or_insert((block.page, blocks.len()));
            blocks.push(NanoDocLayoutRegion { element: block.element, order, kind: block.kind, rect, quad, text: block.text, table: block.table });
        }
        let mut table_storage = BTreeSet::new();
        for table in parsed.tables {
            let Some(info) = source.info.pages.get(table.page) else { continue };
            let transform = PageTransform::new(info, parsed.page_rotations.get(&table.page).copied().unwrap_or(0.0))?;
            if transform.glyph(table.rect).is_none() {
                continue;
            }
            out.charge(2 * std::mem::size_of::<nanodoc_client::TableRegion>() + 256)?;
            if table_storage.insert(Arc::as_ptr(&table.source)) {
                out.charge(table.source.retained_bytes().saturating_mul(2))?;
                if table.source.has_content(None) {
                    out.copyable_tables.insert(table.source.id);
                }
            }
            out.transforms.insert(table.page, transform);
            out.tables.push(table);
        }
        Ok(out)
    }
    fn charge(&mut self, bytes: usize) -> Result<(), SelectionFailure> {
        self.retained_bytes = self.retained_bytes.saturating_add(bytes);
        if self.retained_bytes > MAX_DOCUMENT_BYTES {
            return Err(SelectionFailure::MemoryLimit("32 MiB per document"));
        }
        Ok(())
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }
    pub fn is_current(&self, source: &Document) -> bool {
        Arc::ptr_eq(&self.bytes, &source.bytes)
    }
    pub fn view_rotations(&self) -> &BTreeMap<usize, f32> {
        &self.view_rotations
    }
    pub fn upright_render(&self, page: usize, rendered: nanopdf_render::RenderedPage) -> Result<nanopdf_render::RenderedPage, String> {
        reading::rotate(rendered, self.view_rotations.get(&page).copied().unwrap_or(0.0))
    }
    pub fn layout_regions(&self, page: usize) -> &[NanoDocLayoutRegion] {
        self.layout.get(&page).map(Vec::as_slice).unwrap_or_default()
    }
    pub fn layout_pages(&self) -> impl Iterator<Item = (usize, &[NanoDocLayoutRegion])> {
        self.layout.iter().map(|(page, blocks)| (*page, blocks.as_slice()))
    }
    pub fn element(&self, element: usize) -> Option<&NanoDocLayoutRegion> {
        let (page, index) = self.elements.get(&element)?;
        self.layout.get(page)?.get(*index)
    }
    pub fn can_copy_element(&self, element: usize) -> bool {
        self.element(element).is_some_and(|block| match block.table {
            Some(id) => self.copyable_tables.contains(&id),
            None => !block.text.trim().is_empty(),
        })
    }
    /// Full logical element only. Explicit source IDs join table continuations.
    pub fn whole_element_fragments(&self, element: usize) -> Result<Vec<crate::clipboard::ClipboardFragment>, crate::clipboard::ClipboardError> {
        let block = self.element(element).ok_or(crate::clipboard::ClipboardError::EmptySelection)?;
        if let Some(id) = block.table {
            let tables: Vec<_> = self.tables.iter().filter(|table| table.source.id == id).collect();
            let source = &tables.first().ok_or(crate::clipboard::ClipboardError::EmptySelection)?.source;
            let pages: Vec<_> = tables.iter().map(|table| table.page).collect();
            return table_rows::whole(source, &pages);
        }
        if block.text.trim().is_empty() {
            return Err(crate::clipboard::ClipboardError::EmptySelection);
        }
        if crate::clipboard::math::is_formula_kind(&block.kind) {
            let segments = crate::clipboard::math::normalize_formula_block(&block.text);
            return Ok(vec![crate::clipboard::ClipboardFragment::Rich(segments)]);
        }
        if crate::clipboard::math::has_inline_math(&block.text) {
            let segments = crate::clipboard::math::split_inline_math(&block.text);
            return Ok(vec![crate::clipboard::ClipboardFragment::Rich(segments)]);
        }
        Ok(vec![crate::clipboard::ClipboardFragment::Text(block.text.to_string())])
    }
    pub fn table_count(&self) -> usize {
        self.tables.len()
    }
    pub fn tables(&self) -> impl Iterator<Item = NanoDocTable> + '_ {
        self.tables.iter().enumerate().filter_map(|(index, table)| {
            let (rect, _) = self.transforms.get(&table.page)?.glyph(table.rect)?;
            Some(NanoDocTable { index, page: table.page, rect, can_copy_whole: table.source.has_content(Some(table.page)) })
        })
    }
    pub fn whole_table_fragment(&self, index: usize) -> Result<crate::clipboard::ClipboardFragment, crate::clipboard::ClipboardError> {
        let table = self.tables.get(index).ok_or(crate::clipboard::ClipboardError::EmptySelection)?;
        table_rows::whole(&table.source, &[table.page])?.into_iter().next().ok_or(crate::clipboard::ClipboardError::EmptySelection)
    }
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct NanoDocJob {
    bytes: Arc<Vec<u8>>,
    filename: String,
    settings: NanoDocSettings,
    auth: Option<Arc<nanodoc_client::NanoDocAuth>>,
    cache: Option<(NanoDocCache, String, bool)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl NanoDocJob {
    pub fn with_cache(mut self, cache: NanoDocCache, scope: String, force: bool) -> Self {
        self.cache = Some((cache, scope, force));
        self
    }
    pub fn with_auth(mut self, auth: Option<Arc<nanodoc_client::NanoDocAuth>>) -> Self {
        self.auth = auth;
        self
    }

    pub fn run(self) -> Result<ParseResult, String> {
        self.run_cached().map(|cached| (*cached.result).clone())
    }

    pub fn run_cached(self) -> Result<CachedParse, String> {
        self.run_cached_with_progress(nanodoc_client::ParseProgress::default())
    }

    /// Run on a worker while the host observes cache/upload/parse/download stages.
    pub fn run_cached_with_progress(self, progress: nanodoc_client::ParseProgress) -> Result<CachedParse, String> {
        self.run_cached_detailed_with_progress(progress).map_err(|error| error.message)
    }

    /// Variant of [`Self::run_cached_with_progress`] preserving structured failure details.
    pub fn run_cached_detailed_with_progress(self, progress: nanodoc_client::ParseProgress) -> Result<CachedParse, nanodoc_client::ParseError> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let client = if let Some(auth) = self.auth {
                nanodoc_client::NanoDocClient::new_with_auth(&self.settings.base_url, auth)
            } else {
                nanodoc_client::NanoDocClient::new(self.settings.base_url, self.settings.access_token)
            };
            let client = client
                .map_err(|error| nanodoc_client::ParseError::from_client(nanodoc_client::ParseStage::Preparing, &error, error.to_string()))?
                .with_progress(progress);
            if let Some((cache, scope, force)) = self.cache {
                cache.parse_detailed(&client, self.bytes, &self.filename, &scope, force)
            } else {
                client
                    .parse_snapshot_blocking(self.bytes, &self.filename)
                    .map(CachedParse::from)
                    .map_err(|error| nanodoc_client::ParseError::from_client(client.stage(), &error, error.to_string()))
            }
        }))
        .unwrap_or_else(|_| {
            Err(nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Preparing,
                kind: nanodoc_client::ParseErrorKind::WorkerPanicked,
                message: "NanoDoc worker failed; native selection is retained".into(),
            })
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct NanoDocDiffJob {
    left_bytes: Arc<Vec<u8>>,
    left_name: String,
    right_bytes: Arc<Vec<u8>>,
    right_name: String,
    settings: NanoDocSettings,
    auth: Option<Arc<nanodoc_client::NanoDocAuth>>,
    cache: Option<(DiffCache, String, bool)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl NanoDocDiffJob {
    pub fn with_cache(mut self, cache: DiffCache, scope: String, force: bool) -> Self {
        self.cache = Some((cache, scope, force));
        self
    }

    pub fn with_auth(mut self, auth: Option<Arc<nanodoc_client::NanoDocAuth>>) -> Self {
        self.auth = auth;
        self
    }

    /// Run on a worker thread while the host observes upload/parse/diff/download stages and cancel flags.
    pub fn run_cached_detailed_with_progress(
        self,
        progress: DiffProgress,
        cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<CachedDiff, DiffError> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let client = if let Some(auth) = self.auth {
                nanodoc_client::NanoDocClient::new_with_auth(&self.settings.base_url, auth)
            } else {
                nanodoc_client::NanoDocClient::new(self.settings.base_url, self.settings.access_token)
            };
            let client = client.map_err(|error| DiffError::from_client(DiffStage::Preparing, &error, error.to_string()))?;
            if let Some((cache, scope, force)) = self.cache {
                cache.compare_detailed(
                    &client,
                    self.left_bytes,
                    &self.left_name,
                    self.right_bytes,
                    &self.right_name,
                    &scope,
                    force,
                    &progress,
                    cancel.as_deref(),
                )
            } else {
                client
                    .compare_snapshots_detailed_blocking(
                        self.left_bytes,
                        &self.left_name,
                        self.right_bytes,
                        &self.right_name,
                        &progress,
                        cancel.as_deref(),
                    )
                    .map(|download| CachedDiff {
                        data: Arc::new(download.data),
                        left_rotations: download.left_rotations,
                        right_rotations: download.right_rotations,
                        source: "uploaded",
                        warning: None,
                    })
                    .map_err(|error| DiffError::from_client(progress.stage(), &error, error.to_string()))
            }
        }))
        .unwrap_or_else(|_| {
            Err(DiffError {
                stage: DiffStage::Preparing,
                kind: nanodoc_client::ParseErrorKind::WorkerPanicked,
                message: "NanoDoc diff worker failed".into(),
            })
        })
    }
}

impl Session {
    /// Explicit opt-in only. Upload the opened, saved snapshot, not a re-read disk path.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn nanodoc_job(&self, id: crate::DocId, settings: NanoDocSettings) -> Result<NanoDocJob, String> {
        if !settings.is_enabled() {
            return Err("sign in to NanoDoc or configure an OAuth access token first; native selection is active".into());
        }
        let source = self.get(id).ok_or("no such document")?;
        if source.dirty {
            return Err("save this document before sending it to NanoDoc".into());
        }
        if source.security_summary().is_some() || source.xfa.is_some() {
            return Err("NanoDoc block copying is unavailable for encrypted or dynamic XFA documents; native selection is retained".into());
        }
        Ok(NanoDocJob { bytes: source.bytes.clone(), filename: source.name.clone(), settings, auth: None, cache: None })
    }

    /// Prepare a cloud comparison job for two saved, copy-permitted, unencrypted PDFs.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn nanodoc_diff_job(&self, old: crate::DocId, new: crate::DocId, settings: NanoDocSettings) -> Result<NanoDocDiffJob, String> {
        if !settings.is_enabled() {
            return Err("sign in to NanoDoc or configure an OAuth access token first".into());
        }
        let left = self.get(old).ok_or("no such document")?;
        let right = self.get(new).ok_or("no such document")?;
        left.check_copying().map_err(|error| error.to_string())?;
        right.check_copying().map_err(|error| error.to_string())?;
        if left.dirty || right.dirty {
            return Err("save both documents before sending them to NanoDoc".into());
        }
        if left.security_summary().is_some() || right.security_summary().is_some() || left.xfa.is_some() || right.xfa.is_some() {
            return Err("NanoDoc comparison is unavailable for encrypted or dynamic XFA documents".into());
        }
        Ok(NanoDocDiffJob {
            left_bytes: left.bytes.clone(),
            left_name: left.name.clone(),
            right_bytes: right.bytes.clone(),
            right_name: right.name.clone(),
            settings,
            auth: None,
            cache: None,
        })
    }
}

#[cfg(test)]
mod tests;
