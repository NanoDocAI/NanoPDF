//! Document reading-order selections, shared by desktop and headless callers.
use std::ops::{Range, RangeInclusive};

mod copy_filter;
pub use copy_filter::CrossPageCopyFilter;

/// Reconstruct prose in source reading order from ascending selected glyph indexes.
/// Skipped lines add no placeholder text; source glyph indexes remain unchanged.
pub fn selected_text(text: &nanopdf_render::PageText, indices: &[usize]) -> String {
    let mut out = String::new();
    let mut previous = None;
    for &index in indices {
        let Some(glyph) = text.glyphs.get(index) else { continue };
        if let Some(prior) = previous {
            if text.line_of.get(prior) != text.line_of.get(index) {
                out.push('\n');
            } else if text.space_before.get(index).copied().unwrap_or(false) {
                out.push(' ');
            }
        }
        out.push_str(&glyph.text);
        previous = Some(index);
    }
    out
}

/// Apply already recognized omissions to an ascending source range. `excluded`
/// contains sorted, disjoint half-open ranges from the selection snapshot.
pub fn filter_indices(range: Range<usize>, excluded: &[Range<usize>]) -> Vec<usize> {
    let mut omitted = excluded.iter().peekable();
    range
        .filter(|index| {
            while omitted.peek().is_some_and(|range| range.end <= *index) {
                omitted.next();
            }
            !omitted.peek().is_some_and(|range| range.contains(index))
        })
        .collect()
}

/// Serialize a finalized selection. No running-matter recognition occurs here;
/// native prose consumes exactly the selected source indexes.
pub fn selected_fragments(
    text: &nanopdf_render::PageText,
    indices: &[usize],
) -> Result<Vec<crate::clipboard::ClipboardFragment>, crate::clipboard::ClipboardError> {
    Ok(vec![crate::clipboard::ClipboardFragment::Text(selected_text(text, indices))])
}

/// Zero-based position in a page's native reading-order glyph layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PageGlyphPosition {
    pub page: usize,
    pub glyph: usize,
}

/// Inclusive user endpoints; direction never changes the order of copied pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentSelection {
    pub anchor: PageGlyphPosition,
    pub focus: PageGlyphPosition,
}

/// A half-open page range. `end == None` means through the end of the native layer,
/// including pages whose text has not been loaded yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageGlyphRange {
    pub start: usize,
    pub end: Option<usize>,
}

impl PageGlyphRange {
    pub fn resolve(self, glyph_count: usize) -> Range<usize> {
        let end = self.end.unwrap_or(glyph_count).min(glyph_count);
        self.start.min(end)..end
    }
}

impl DocumentSelection {
    pub fn ordered(self) -> (PageGlyphPosition, PageGlyphPosition) {
        (self.anchor.min(self.focus), self.anchor.max(self.focus))
    }

    pub fn pages(self) -> RangeInclusive<usize> {
        let (start, end) = self.ordered();
        start.page..=end.page
    }

    pub fn page_range(self, page: usize) -> Option<PageGlyphRange> {
        let (start, end) = self.ordered();
        self.pages().contains(&page).then_some(PageGlyphRange {
            start: if page == start.page { start.glyph } else { 0 },
            end: (page == end.page).then_some(end.glyph.saturating_add(1)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_endpoints_and_full_middle_pages_are_direction_independent() {
        let anchor = PageGlyphPosition { page: 1, glyph: 3 };
        let focus = PageGlyphPosition { page: 5, glyph: 2 };
        for selection in [DocumentSelection { anchor, focus }, DocumentSelection { anchor: focus, focus: anchor }] {
            assert_eq!(selection.pages().collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
            assert_eq!(selection.page_range(0), None);
            assert_eq!(selection.page_range(6), None);
            assert_eq!(selection.page_range(1).unwrap().resolve(10), 3..10);
            for page in 2..5 {
                assert_eq!(selection.page_range(page).unwrap().resolve(10), 0..10);
            }
            assert_eq!(selection.page_range(5).unwrap().resolve(10), 0..3);
        }
    }

    #[test]
    fn same_page_empty_and_hostile_counts_are_bounded() {
        let selection = DocumentSelection { anchor: PageGlyphPosition { page: 0, glyph: 8 }, focus: PageGlyphPosition { page: 0, glyph: 2 } };
        let range = selection.page_range(0).unwrap();
        assert_eq!(range.resolve(10), 2..9);
        assert_eq!(range.resolve(0), 0..0);
        assert_eq!(range.resolve(4), 2..4);
        let max = DocumentSelection {
            anchor: PageGlyphPosition { page: usize::MAX, glyph: usize::MAX },
            focus: PageGlyphPosition { page: usize::MAX, glyph: usize::MAX },
        };
        assert_eq!(max.page_range(usize::MAX).unwrap().resolve(3), 3..3);
    }
}
