//! Shared selection/copy exclusions; source glyph positions and the PDF remain unchanged.
use std::collections::BTreeMap;
use std::ops::Range;

use nanopdf_render::PageText;

/// Observe complete selected pages before copying their partial glyph ranges.
/// Only repeated lines in the outer 10% and recognizable margin page numbers are
/// inferred. NanoDoc block results never change these native selection rules.
/// Bounded metadata avoids retaining another document's worth of text.
#[derive(Default)]
pub struct CrossPageCopyFilter {
    signatures: BTreeMap<(bool, String), (usize, bool)>,
}

impl CrossPageCopyFilter {
    pub fn observe(&mut self, page: usize, text: &PageText, height: f32) {
        for range in lines(text) {
            if protected(text, range.clone()) {
                continue;
            }
            let Some(key) = margin_line(text, range, height) else { continue };
            if let Some((first, repeated)) = self.signatures.get_mut(&key) {
                *repeated |= *first != page;
            } else if self.signatures.len() < 4096 {
                self.signatures.insert(key, (page, false));
            }
        }
    }

    /// Ascending selected source indexes, excluding running matter without renumbering glyphs.
    pub fn indices(&self, text: &PageText, height: f32, range: Range<usize>) -> Vec<usize> {
        let mut indices = Vec::new();
        for line in lines(text) {
            let inferred = !protected(text, line.clone())
                && margin_line(text, line.clone(), height)
                    .is_some_and(|key| page_number(&key.1) || self.signatures.get(&key).is_some_and(|(_, repeated)| *repeated));
            if inferred {
                continue;
            }
            for index in line.start.max(range.start)..line.end.min(range.end) {
                indices.push(index);
            }
        }
        indices
    }
}

fn lines(text: &PageText) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= text.glyphs.len() {
            return None;
        }
        let mut end = start.saturating_add(1);
        while end < text.glyphs.len() && text.line_of.get(end) == text.line_of.get(start) {
            end = end.saturating_add(1);
        }
        let range = start..end;
        start = end;
        Some(range)
    })
}

fn protected(text: &PageText, range: Range<usize>) -> bool {
    text.glyphs.get(range).is_none_or(|glyphs| glyphs.iter().any(|glyph| !glyph.rect.iter().all(|v| v.is_finite())))
}

fn margin_line(text: &PageText, range: Range<usize>, height: f32) -> Option<(bool, String)> {
    if !height.is_finite() || height <= 0.0 {
        return None;
    }
    let glyphs = text.glyphs.get(range.clone())?;
    let top = glyphs.iter().map(|g| g.rect[1]).fold(f32::INFINITY, f32::min);
    let bottom = glyphs.iter().map(|g| g.rect[3]).fold(f32::NEG_INFINITY, f32::max);
    let footer = if top >= 0.0 && bottom <= height * 0.1 {
        false
    } else if top >= height * 0.9 && bottom <= height {
        true
    } else {
        return None;
    };
    let mut key = String::new();
    let mut digit = false;
    for glyph in glyphs {
        for ch in glyph.text.chars().filter(|ch| !ch.is_whitespace()) {
            if ch.is_ascii_digit() {
                if !digit {
                    key.push('#');
                }
                digit = true;
            } else {
                key.extend(ch.to_lowercase());
                digit = false;
            }
            if key.len() > 512 {
                return None;
            }
        }
    }
    (!key.is_empty()).then_some((footer, key))
}

fn page_number(key: &str) -> bool {
    let key = key.trim_matches(['-', '–', '—', '·', '(', ')', '[', ']']);
    key.split('-').count() <= 4 && key.contains('-') && key.split('-').all(|part| part == "#")
        || key == "#"
        || matches!(key, "#/#" | "page#" | "page#of#" | "p.#" | "第#页" | "第#页共#页" | "第#页/共#页")
        || (!key.is_empty() && key.len() <= 12 && key.chars().all(|ch| matches!(ch, 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm')))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nanopdf_render::TextGlyph;

    fn page(lines: &[(&str, f32)]) -> PageText {
        let mut text = PageText::default();
        for (line, &(value, y)) in lines.iter().enumerate() {
            for ch in value.chars() {
                text.glyphs.push(TextGlyph {
                    text: ch.to_string(),
                    rect: [10.0, y, 20.0, y + 10.0],
                    quad: [[10.0, y], [20.0, y], [20.0, y + 10.0], [10.0, y + 10.0]],
                    direction: [1.0, 0.0],
                });
                text.line_of.push(u32::try_from(line).unwrap());
                text.space_before.push(false);
            }
        }
        text
    }

    fn copy(filter: &CrossPageCopyFilter, text: &PageText, height: f32) -> String {
        crate::clipboard::build(&super::super::selected_fragments(text, &filter.indices(text, height, 0..text.glyphs.len())).unwrap())
            .unwrap()
            .payload
            .plain_text
    }

    #[test]
    fn only_repeated_margin_lines_and_page_numbers_are_inferred() {
        let text = page(&[
            ("Running 12", 15.0),
            ("Unique title", 45.0),
            ("Running 12", 150.0),
            ("123", 180.0),
            ("Footnote: keep me", 500.0),
            ("Footer", 550.0),
            ("- 12 -", 575.0),
        ]);
        let other = page(&[("Running 13", 15.0), ("Footer", 550.0), ("- 13 -", 575.0)]);
        let mut filter = CrossPageCopyFilter::default();
        filter.observe(0, &text, 600.0);
        filter.observe(0, &text, 600.0);
        assert!(copy(&filter, &text, 600.0).starts_with("Running 12\nUnique title"), "one page observed twice is not repetition");
        filter.observe(1, &other, 600.0);
        assert_eq!(copy(&filter, &text, 600.0), "Unique title\nRunning 12\n123\nFootnote: keep me");
        assert_eq!(copy(&filter, &text, f32::NAN), text.plain_text());
    }

    #[test]
    #[ignore = "read-only acceptance for an explicitly supplied local PDF; no fixture or raster is saved"]
    fn supplied_document_running_matter_is_excluded_from_pages_five_and_six() {
        use std::sync::Arc;
        let path = std::env::var_os("NANOPDF_RUNNING_MATTER_PDF").expect("set NANOPDF_RUNNING_MATTER_PDF");
        let bytes = Arc::new(std::fs::read(path).unwrap());
        let mut session = crate::Session::new();
        let id = session.open("local-acceptance.pdf", None, bytes.clone(), None).unwrap();
        let source = session.get(id).unwrap();
        let mut renderer = nanopdf_render::PageRenderer::new(bytes, Default::default());
        let mut pages = Vec::new();
        let mut filter = CrossPageCopyFilter::default();
        for page in [4, 5] {
            let output = renderer.render(nanopdf_render::RenderRequest {
                page,
                kind: nanopdf_render::RequestKind::Text,
                tile: None,
                scale: 1.0,
                tag: 0,
                preview: false,
            });
            let text = output.text.unwrap();
            let height = source.info.pages.get(page).unwrap().height;
            filter.observe(page, &text, height);
            pages.push((page, height, text));
        }
        for (page, height, text) in pages {
            let original = text.plain_text();
            assert!(original.contains("募集说明书"));
            assert!(original.contains(&format!("1-1-{}", page + 1)));
            let indices = filter.indices(&text, height, 0..text.glyphs.len());
            let selected = super::super::selected_text(&text, &indices);
            for omitted in ["募集说明书", "江苏广信感光新材料股份有限公司", &format!("1-1-{}", page + 1)] {
                assert!(!selected.contains(omitted), "page {} still includes {omitted}", page + 1);
            }
            let body = if page == 4 { "2,991.36" } else { "920.52" };
            assert!(selected.contains(body), "selected table body must remain");
            println!("page {}: running matter omitted, {} body glyphs retained", page + 1, indices.len());
        }
    }
    #[test]
    fn page_number_patterns_are_precise() {
        for value in ["#", "-#-", "page#of#", "第#页/共#页", "iv", "#/#", "#-#-#"] {
            assert!(page_number(value));
        }
        for value in ["chapter#", "mixing", "total#", "Body"] {
            assert!(!page_number(value));
        }
    }
}
