use super::{Arc, DocInfo, DocView, Edit, HashMap, PageText, Pos2, Range, Rect, comments, pos2};
use nanopdf_engine::text_selection::{DocumentSelection, PageGlyphPosition, PageGlyphRange};

/// The copy's selection identity, including cancellation even if endpoints are later reused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SelectionIdentity {
    epoch: u64,
    page: Option<Selection>,
    document: Option<DocumentSelection>,
    all: bool,
}

/// A text selection on one page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Selection {
    pub(super) page: usize,
    pub(super) span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Span {
    /// Reading order, between two glyph indices.
    Run { anchor: usize, head: usize },
    /// Column select (#740): the glyphs inside a rectangle in page view space, drawn from the
    /// corner the drag started at (`rect[0..2]`) to the pointer (`rect[2..4]`).
    Column { rect: [f32; 4] },
}

impl Selection {
    pub(super) fn run(page: usize, anchor: usize, head: usize) -> Self {
        Self { page, span: Span::Run { anchor, head } }
    }

    fn range(anchor: usize, head: usize) -> Range<usize> {
        anchor.min(head)..anchor.max(head).saturating_add(1)
    }

    pub(super) fn glyph_indices(&self, text: &PageText) -> Vec<usize> {
        match self.span {
            Span::Run { anchor, head } => {
                let range = Self::range(anchor, head);
                (range.start.min(text.glyphs.len())..range.end.min(text.glyphs.len())).collect()
            }
            Span::Column { rect } => text.glyphs_in(rect),
        }
    }

    /// One rectangle per selected piece of a line, in view space (highlighting, markup quads).
    pub(super) fn rects(&self, text: &PageText) -> Vec<[f32; 4]> {
        // Single-page runs and rectangular selections use the same pieces as
        // cross-page highlights, leaving wide gaps between table cells clear.
        text.glyph_rects(&self.glyph_indices(text))
    }

    /// The selected text, as Copy puts it on the clipboard.
    pub(super) fn text(&self, text: &PageText) -> String {
        match self.span {
            Span::Run { anchor, head } => text.text_of(Self::range(anchor, head)),
            Span::Column { rect } => text.column_text(&text.glyphs_in(rect)),
        }
    }
}

/// The glyphs `clicks` quick clicks select around glyph `a`: two the word, three the line, more
/// the page.
pub(super) fn click_unit(text: &PageText, clicks: u32, a: usize) -> Option<(usize, usize)> {
    match clicks {
        2 => text.word_at(a),
        3 => text.line_at(a),
        _ => text.glyphs.len().checked_sub(1).map(|last| (0, last)),
    }
}

/// Only omitted ranges are cached, rather than a second full document text layer.
/// Page arrivals, replacement, eviction and selection page-span changes invalidate it.
pub(super) struct RunningSelection {
    key: (u64, usize, usize),
    excluded: HashMap<usize, Vec<Range<usize>>>,
}

impl DocView {
    pub(super) fn multi_page_selection(&self) -> bool {
        self.all_text && self.page_count > 1 || self.document_selection.is_some_and(|s| s.anchor.page != s.focus.page)
    }

    fn running_selection_key(&self) -> Option<(u64, usize, usize)> {
        if !self.multi_page_selection() {
            return None;
        }
        let (start, end) = self
            .document_selection
            .map(|s| {
                let (a, b) = s.ordered();
                (a.page, b.page)
            })
            .unwrap_or((0, self.page_count.saturating_sub(1)));
        Some((self.texts.revision(), start, end))
    }

    pub(crate) fn refresh_running_selection(&mut self, info: &DocInfo) {
        let Some(key @ (_, start, end)) = self.running_selection_key() else {
            self.running_selection = None;
            return;
        };
        if self.running_selection.as_ref().is_some_and(|cached| cached.key == key) {
            return;
        }
        let mut pages: Vec<_> = self.texts.keys().copied().filter(|page| (start..=end).contains(page)).collect();
        pages.sort_unstable();
        let mut filter = nanopdf_engine::text_selection::CrossPageCopyFilter::default();
        for &page in &pages {
            let (Some(text), Some(page_info)) = (self.texts.get(&page), info.pages.get(page)) else { continue };
            filter.observe(page, text, page_info.height);
        }
        let mut excluded = HashMap::new();
        for page in pages {
            let (Some(text), Some(page_info)) = (self.texts.get(&page), info.pages.get(page)) else { continue };
            let indices = filter.indices(text, page_info.height, 0..text.glyphs.len());
            let mut omitted = Vec::new();
            let mut next = 0usize;
            for index in indices {
                if index > next {
                    omitted.push(next..index);
                }
                next = index.saturating_add(1);
            }
            if next < text.glyphs.len() {
                omitted.push(next..text.glyphs.len());
            }
            if !omitted.is_empty() {
                excluded.insert(page, omitted);
            }
        }
        self.running_selection = Some(RunningSelection { key, excluded });
    }

    /// Freeze the recognized omissions for loaded pages, matching the visible selection.
    pub(crate) fn selection_exclusions(&self) -> Option<HashMap<usize, Vec<Range<usize>>>> {
        let key = self.running_selection_key()?;
        self.running_selection.as_ref().filter(|cached| cached.key == key).map(|cached| cached.excluded.clone())
    }

    pub(super) fn selection_indices_on_page(&self, page: usize, text: &PageText) -> Vec<usize> {
        if let Some(range) = self.copy_page_range(page) {
            let range = range.resolve(text.glyphs.len());
            let omitted = self
                .running_selection
                .as_ref()
                .filter(|_| self.multi_page_selection())
                .and_then(|cached| cached.excluded.get(&page))
                .map_or(&[][..], Vec::as_slice);
            return nanopdf_engine::text_selection::filter_indices(range, omitted);
        }
        self.selection.filter(|s| s.page == page).map_or_else(Vec::new, |selection| selection.glyph_indices(text))
    }

    /// Selection state only: permission checks can precede all text extraction.
    pub(crate) fn has_text_selection(&self) -> bool {
        self.all_text || self.selection.is_some() || self.document_selection.is_some()
    }

    /// The text selection as markup quadrilaterals in user space: (page, quads).
    pub(crate) fn selection_quads(&self, info: &DocInfo) -> Option<(usize, Vec<[f64; 8]>)> {
        let s = self.selection?;
        let text = self.texts.get(&s.page)?;
        let page = info.pages.get(s.page)?;
        let quads: Vec<[f64; 8]> = s.rects(text).into_iter().map(|r| page.view_rect_to_quad(r)).collect();
        (!quads.is_empty()).then_some((s.page, quads))
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selection = None;
        self.document_selection = None;
        self.running_selection = None;
        self.pending_selection_focus = None;
        self.selection_drag = false;
        self.all_text = false;
        self.selection_epoch = self.selection_epoch.wrapping_add(1);
        self.actions_dismissed = None;
    }

    pub(crate) fn selection_identity(&self) -> SelectionIdentity {
        SelectionIdentity { epoch: self.selection_epoch, page: self.selection, document: self.document_selection, all: self.all_text }
    }

    pub(super) fn selection_on_page(&self, page: usize) -> Option<Selection> {
        if let Some(selection) = self.document_selection {
            let text = self.texts.get(&page)?;
            let range = selection.page_range(page)?.resolve(text.glyphs.len());
            return (!range.is_empty()).then(|| Selection::run(page, range.start, range.end.saturating_sub(1)));
        }
        self.selection.filter(|selection| selection.page == page)
    }

    pub(crate) fn copy_page_range(&self, page: usize) -> Option<PageGlyphRange> {
        if self.all_text {
            return Some(PageGlyphRange { start: 0, end: None });
        }
        self.document_selection?.page_range(page)
    }

    /// Document endpoints in effective glyph order (zero-based, inclusive).
    pub fn select_document_text(&mut self, anchor: PageGlyphPosition, focus: PageGlyphPosition) -> bool {
        self.clear_selection();
        if anchor.page >= self.page_count || focus.page >= self.page_count {
            return false;
        }
        self.document_selection = Some(DocumentSelection { anchor, focus });
        true
    }

    pub(crate) fn selection_is_loading(&self) -> bool {
        self.pending_selection_focus.is_some()
    }

    /// Select text on `page` from glyph `from` to glyph `to` (tests and automation).
    pub fn select_text(&mut self, page: usize, from: usize, to: usize) {
        self.clear_selection();
        self.selection = Some(Selection::run(page, from, to));
    }

    /// Screen position of the centre of glyph `glyph` on `page`, if that page is on screen and its
    /// text layer is loaded (used by UI tests and automation to aim pointer input).
    pub fn glyph_screen_pos(&self, page: usize, glyph: usize) -> Option<Pos2> {
        let (_, xf) = self.screen_xforms.iter().find(|(p, _)| *p == page)?;
        let g = self.texts.get(&page)?.glyphs.get(glyph)?;
        Some(xf.view_rect(g.rect).center())
    }

    /// Selected text, if any (⌘C).
    /// The selected text: of the pages read so far, after Select All of the document (Copy reads
    /// the others on its worker).
    pub fn selected_text(&self) -> Option<String> {
        if self.all_text {
            return Some(self.whole_text(&HashMap::new())).filter(|x| !x.is_empty());
        }
        if let Some(selection) = self.document_selection {
            let mut out = Vec::new();
            for page in selection.pages().take(self.page_count) {
                let text = self.texts.get(&page)?;
                let selected = nanopdf_engine::text_selection::selected_text(text, &self.selection_indices_on_page(page, text));
                if !selected.is_empty() {
                    out.push(selected);
                }
            }
            return Some(out.join("\n")).filter(|text| !text.is_empty());
        }
        let s = self.selection?;
        let t = self.texts.get(&s.page)?;
        Some(s.text(t)).filter(|x| !x.is_empty())
    }

    /// Select every page without navigating; shared by Organize and the Pages sidebar.
    pub fn select_all_pages(&mut self) -> bool {
        self.selected = (0..self.page_count).collect();
        self.select_anchor = (self.page_count > 0).then_some(self.current);
        !self.selected.is_empty()
    }

    /// Select all words on the current page, or every page in Organize.
    pub fn select_all(&mut self) -> bool {
        if self.organize {
            return self.select_all_pages();
        }
        self.clear_selection();
        // Scrolling continuously, Select All takes the whole document's text (#2639); one page at
        // a time, the page shown.
        // Like the page's, true once some text is selected: the pages whose text isn't read yet are
        // read when the selection is copied.
        if self.continuous && self.page_count > 1 {
            self.selection = None;
            self.all_text = true;
            return self.selected_text().is_some();
        }
        self.all_text = false;
        let page = self.current;
        let Some(t) = self.texts.get(&page) else { return false };
        if t.glyphs.is_empty() {
            return false;
        }
        self.selection = Some(Selection::run(page, 0, t.glyphs.len() - 1));
        true
    }

    /// Pages whose text [`DocView::whole_text`] still needs: not read yet, nor failed.
    #[cfg(test)]
    pub(crate) fn pages_without_text(&self) -> Vec<usize> {
        (0..self.page_count).filter(|p| !self.texts.contains_key(p) && !self.text_failed.contains(p)).collect()
    }

    /// The whole document's text in page order, one page after another on new lines, from the
    /// pages' text read so far and `more` (pages read for this, keyed by page).
    pub(crate) fn whole_text(&self, more: &HashMap<usize, Arc<PageText>>) -> String {
        let mut out = String::new();
        for p in 0..self.page_count {
            let Some(t) = self.texts.get(&p).or_else(|| more.get(&p)) else { continue };
            let text = if self.multi_page_selection() {
                nanopdf_engine::text_selection::selected_text(t, &self.selection_indices_on_page(p, t))
            } else {
                t.text_of(0..t.glyphs.len())
            };
            if text.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&text);
        }
        out
    }
}

impl crate::NanoPdfApp {
    /// The tool is shared by tabs; cancel captured reading selections in every view together.
    pub(crate) fn cancel_document_selection_for_tool(&mut self) {
        if self.quick_tool == crate::QuickTool::Select {
            return;
        }
        for view in self.views.iter_mut().chain(self.compare_sessions.iter_mut().filter_map(|s| s.companion.as_mut()).map(|c| &mut c.view)) {
            if view.document_selection.is_some() {
                view.clear_selection();
                self.document_copy = None;
            }
        }
    }
}

/// Update the captured text drag once per frame, after every visible page has registered its
/// input. Hit the actual page rectangles rather than the page marked current by navigation.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_document_drag(
    ui: &egui::Ui,
    view: &mut DocView,
    ptr: &super::PagePointer,
    response: &egui::Response,
    rects: &[Rect],
    origin: Pos2,
    info: &DocInfo,
    viewport: Rect,
) {
    let before = view.selection_identity();
    let dragging = response.dragged_by(egui::PointerButton::Primary) || response.drag_stopped_by(egui::PointerButton::Primary);
    let column = ui.input(|input| input.modifiers.alt) || view.selection.is_some_and(|s| matches!(s.span, Span::Column { .. }));
    if dragging
        && !column
        && let Some(pointer) = ptr.pos
    {
        // A blank press remains available until its path reaches visible text, including
        // a fast first move onto another page. Compare entries in screen-segment order.
        if (response.drag_started() || (!view.selection_drag && view.selection.is_none()))
            && view.document_selection.is_none()
            && let Some(start) = ptr.origin
            && rects.iter().any(|rect| rect.translate(origin.to_vec2()).contains(start))
        {
            let pointer = viewport.clamp(pointer);
            let swept = Rect::from_two_pos(start, pointer);
            let first = rects
                .iter()
                .enumerate()
                .filter(|(_, rect)| rect.translate(origin.to_vec2()).intersects(swept))
                .filter_map(|(page, rect)| {
                    let page_info = info.pages.get(page)?;
                    let text = view.texts.get(&page)?;
                    let xf = super::PageXform {
                        rect: rect.translate(origin.to_vec2()),
                        rot: view.page_rotation(page),
                        pw: page_info.width.max(1.0),
                        ph: page_info.height.max(1.0),
                    };
                    let (ox, oy) = xf.screen_to_view(start);
                    let (x, y) = xf.screen_to_view(pointer);
                    let near_start = xf.contains(start).then(|| text.selection_anchor(ox, oy)).flatten().map(|glyph| (glyph, 0.0));
                    let (anchor, entry) = near_start.or_else(|| text.selection_entry([ox, oy], [x, y]))?;
                    let head = if xf.contains(pointer) { text.nearest(x, y).unwrap_or(anchor) } else { anchor };
                    Some((Selection::run(page, anchor, head), entry))
                })
                .min_by(|(_, a), (_, b)| a.total_cmp(b));
            view.selection = first.map(|(selection, _)| selection);
            view.selection_drag = view.selection.is_some();
        }
        let anchor = view.document_selection.map(|s| s.anchor).or_else(|| {
            let selection = view.selection?;
            let Span::Run { anchor, .. } = selection.span else { return None };
            Some(PageGlyphPosition { page: selection.page, glyph: anchor })
        });
        if view.selection_drag
            && let Some(anchor) = anchor
        {
            let pointer = viewport.clamp(pointer);
            let candidate = rects
                .iter()
                .enumerate()
                .map(|(page, rect)| (page, rect.translate(origin.to_vec2())))
                .filter(|(_, rect)| rect.intersects(viewport))
                .min_by(|(_, a), (_, b)| a.distance_sq_to_pos(pointer).total_cmp(&b.distance_sq_to_pos(pointer)));
            if let Some((page, rect)) = candidate
                && let Some(page_info) = info.pages.get(page)
            {
                let xf = super::PageXform { rect, rot: view.page_rotation(page), pw: page_info.width.max(1.0), ph: page_info.height.max(1.0) };
                let (x, y) = xf.screen_to_view(rect.clamp(pointer));
                if page != anchor.page || view.document_selection.is_some() {
                    view.document_selection.get_or_insert(DocumentSelection { anchor, focus: anchor });
                    view.selection = None;
                    view.pending_selection_focus = Some((page, x, y));
                }
            }
        }
    }
    if view.pending_selection_focus.is_some_and(|(page, _, _)| view.text_failed.contains(&page) && !view.texts.contains_key(&page)) {
        view.clear_selection();
    }
    let focus = view.pending_selection_focus.and_then(|(page, x, y)| {
        let text = view.texts.get(&page)?;
        let anchor = view.document_selection?.anchor;
        // Entering the next paper's leading margin has not crossed its text yet.
        // Keep the complete previous page, independent of the pointer's x position.
        let boundary = match text.selection_edge(x, y) {
            Some(std::cmp::Ordering::Less) if page > anchor.page => page.checked_sub(1).and_then(|page| {
                let glyph = view.texts.get(&page)?.glyphs.iter().rposition(|glyph| !glyph.text.trim().is_empty())?;
                Some(PageGlyphPosition { page, glyph })
            }),
            Some(std::cmp::Ordering::Greater) if page < anchor.page => page.checked_add(1).and_then(|page| {
                let glyph = view.texts.get(&page)?.glyphs.iter().position(|glyph| !glyph.text.trim().is_empty())?;
                Some(PageGlyphPosition { page, glyph })
            }),
            _ => None,
        };
        boundary.or_else(|| text.nearest(x, y).map(|glyph| PageGlyphPosition { page, glyph }))
    });
    if let Some(focus) = focus
        && let Some(selection) = view.document_selection.as_mut()
    {
        selection.focus = focus;
        view.pending_selection_focus = None;
    }
    if before != view.selection_identity() {
        view.actions_dismissed = None;
        ui.ctx().request_repaint();
    }
}

#[derive(Clone, Copy)]
enum SelectionAction {
    Note,
    Markup(comments::CommentTool),
    Replace,
    Copy,
}

/// Actions on an existing text selection, next to the selected words.
pub(super) fn selection_actions(
    ui: &mut egui::Ui,
    viewport: Rect,
    view: &mut DocView,
    info: &DocInfo,
    prefs: &comments::CommentPrefs,
    can_comment: bool,
    can_copy: bool,
) -> bool {
    if ui.input(|input| input.pointer.is_decidedly_dragging()) {
        return false;
    }
    let cross_page = view.document_selection.is_some();
    let Some(selection) = view.selection.or_else(|| view.document_selection.map(|s| Selection::run(s.focus.page, s.focus.glyph, s.focus.glyph)))
    else {
        view.actions_dismissed = None;
        return false;
    };
    if view.actions_dismissed == Some(selection) {
        return false;
    }
    let Some(text) = view.texts.get(&selection.page) else { return false };
    let Some(xf) = view.page_xform(selection.page) else { return false };
    let Some(last) = selection.rects(text).last().copied() else { return false };
    let selected = selection.text(text);
    if selected.is_empty() {
        return false;
    }
    let rect = xf.view_rect(last);
    if !viewport.intersects(rect) {
        return false;
    }
    let width = if cross_page { 80.0 } else { 520.0 };
    let x = rect.left().clamp(viewport.left() + 8.0, (viewport.right() - width).max(viewport.left() + 8.0));
    let y = if rect.bottom() + 48.0 < viewport.bottom() { rect.bottom() + 6.0 } else { (rect.top() - 44.0).max(viewport.top() + 6.0) };
    let mut chosen = None;
    egui::Area::new(egui::Id::unique(("text-selection-actions", view.id.0))).order(egui::Order::Foreground).fixed_pos(pos2(x, y)).show(
        ui.ctx(),
        |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (label, action) in [
                        (tl!("Add comment"), SelectionAction::Note),
                        (tl!("Highlight"), SelectionAction::Markup(comments::CommentTool::Highlight)),
                        (tl!("Underline"), SelectionAction::Markup(comments::CommentTool::Underline)),
                        (tl!("Strikethrough"), SelectionAction::Markup(comments::CommentTool::StrikeOut)),
                        (tl!("Replace text"), SelectionAction::Replace),
                    ] {
                        if cross_page {
                            continue;
                        }
                        if ui.add_enabled(can_comment, egui::Button::new(label)).clicked() {
                            chosen = Some(action);
                        }
                    }
                    if ui.add_enabled(can_copy, egui::Button::new(tl!("Copy"))).clicked() {
                        chosen = Some(SelectionAction::Copy);
                    }
                });
            });
        },
    );
    let Some(action) = chosen else { return false };
    if let SelectionAction::Copy = action {
        // Copying closes the bar but keeps the words selected, for ⌘C or a second action.
        view.actions_dismissed = Some(selection);
        return true;
    }
    let Some((page, quads)) = view.selection_quads(info) else { return false };
    let last = quads.last().copied().unwrap_or_default();
    let at = [last[2].max(last[6]), last[1].max(last[3])];
    view.clear_selection();
    match action {
        SelectionAction::Note | SelectionAction::Replace => {
            if matches!(action, SelectionAction::Replace) {
                view.comments.replace = Some(quads);
            }
            view.comments.composer = Some(comments::Composer {
                page,
                at,
                kind: if matches!(action, SelectionAction::Replace) { comments::ComposerKind::Replace } else { comments::ComposerKind::Note },
                text: String::new(),
                focus: true,
            });
        }
        SelectionAction::Markup(tool) => {
            // Every markup button carries a markup tool; anything else adds nothing.
            let Some(kind) = tool.markup() else { return false };
            view.pending_edit = Some(Edit::AddAnnotation(nanopdf_engine::NewAnnotation {
                page,
                shape: nanopdf_engine::Shape::TextMarkup { kind, quads },
                style: prefs.style(tool),
                contents: String::new(),
                author: prefs.author.clone(),
            }));
        }
        // Copy is dispatched through the app after the view borrow ends.
        SelectionAction::Copy => {}
    }
    false
}
