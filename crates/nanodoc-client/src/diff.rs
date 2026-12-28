//! NanoDoc cloud diff result schema, classification, and filter grouping.

use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::fmt;

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Identifier of a single diff item (`string | number` in the backend schema).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NanoDocDiffId {
    Int(i64),
    Text(String),
}

impl fmt::Display for NanoDocDiffId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(id) => write!(formatter, "{id}"),
            Self::Text(id) => formatter.write_str(id),
        }
    }
}

/// Character-level bounding box inside `ranges[].geometry.spans`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NanoDocGeometrySpan {
    #[serde(default)]
    pub start: Option<usize>,
    #[serde(default)]
    pub end: Option<usize>,
    pub page: usize,
    #[serde(rename = "box")]
    pub rect: [f64; 4],
}

/// Optional character-box geometry attached to a diff range.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NanoDocRangeGeometry {
    #[serde(default)]
    pub coordinate_space: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub complete: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub spans: Vec<NanoDocGeometrySpan>,
}

/// Unicode scalar half-open range `[start, end)` relative to `source_text`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NanoDocDiffRange {
    #[serde(default)]
    pub start: Option<usize>,
    #[serde(default)]
    pub end: Option<usize>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub location: Option<[f64; 4]>,
    #[serde(default)]
    pub geometry: Option<NanoDocRangeGeometry>,
}

/// Page and top-left-origin bounding box in PDF points (`0`-based page index).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NanoDocPageLocation {
    pub page: usize,
    pub location: [f64; 4],
}

/// One side's matched element (paragraph, table cell, header/footer, etc.).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NanoDocDiffElement {
    #[serde(default)]
    pub element_index: Option<usize>,
    pub page: usize,
    pub location: [f64; 4],
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub locations: Vec<NanoDocPageLocation>,
    #[serde(default)]
    pub source_text: Option<String>,
    #[serde(default)]
    pub row: Option<usize>,
    #[serde(default)]
    pub col: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ranges: Vec<NanoDocDiffRange>,
}

impl NanoDocDiffElement {
    /// Reading-order page fragments, falling back to `(page, location)` when `locations` is empty.
    pub fn resolved_locations(&self) -> Vec<NanoDocPageLocation> {
        if self.locations.is_empty() { vec![NanoDocPageLocation { page: self.page, location: self.location }] } else { self.locations.clone() }
    }

    /// Best display text from `ranges[].text` (joined with `" … "`) or `source_text`, matching Web Calliper SDK.
    pub fn display_text(&self) -> Option<String> {
        if !self.ranges.is_empty() {
            let joined: String =
                self.ranges.iter().map(|range| range.text.replace("&nbsp;", " ")).filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" … ");
            if !joined.is_empty() {
                return Some(joined);
            }
        }
        self.source_text.as_deref().map(|text| text.replace("&nbsp;", " ")).filter(|text| !text.is_empty())
    }
}

/// Position anchor on the missing side when a diff item is one-sided.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NanoDocAnchor {
    Text {
        element_index: usize,
        #[serde(default)]
        row: Option<usize>,
        #[serde(default)]
        col: Option<usize>,
        offset: usize,
        context_start: usize,
        #[serde(default)]
        context: String,
        #[serde(default)]
        source_text: Option<String>,
        #[serde(default, deserialize_with = "deserialize_null_default")]
        locations: Vec<NanoDocPageLocation>,
    },
    Element {
        element_index: usize,
        page: usize,
        location: [f64; 4],
    },
}

impl NanoDocAnchor {
    /// First `0`-based page referenced by this anchor, if any.
    pub fn page(&self) -> Option<usize> {
        match self {
            Self::Text { locations, .. } => locations.first().map(|loc| loc.page),
            Self::Element { page, .. } => Some(*page),
        }
    }

    /// Primary bounding box for fallback/anchor line positioning.
    pub fn location(&self) -> Option<[f64; 4]> {
        match self {
            Self::Text { locations, .. } => locations.first().map(|loc| loc.location),
            Self::Element { location, .. } => Some(*location),
        }
    }
}

/// One comparison difference returned by NanoDoc cloud diff.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NanoDocDiffItem {
    pub id: NanoDocDiffId,
    pub main_type: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub sub_type: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub left: Vec<NanoDocDiffElement>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub right: Vec<NanoDocDiffElement>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub left_anchors: Vec<NanoDocAnchor>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub right_anchors: Vec<NanoDocAnchor>,
}

/// Top-level `diff_result.json` payload.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NanoDocDiffData {
    pub diffs: Vec<NanoDocDiffItem>,
}

/// Broad visual/semantic category of a NanoDoc diff type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffCategory {
    Insert,
    Delete,
    Replace,
    Format,
    Faulty,
    Equal,
}

impl DiffCategory {
    /// Classify a `main_type` key into its visual category.
    pub fn from_type(main_type: &str) -> Self {
        match main_type {
            "equal" => Self::Equal,
            "faulty_wording" => Self::Faulty,
            "format_check" | "font_format" => Self::Format,
            _ if main_type.contains("insert") => Self::Insert,
            _ if main_type.contains("delete") => Self::Delete,
            _ => Self::Replace,
        }
    }
}

/// Top-level filter group for the "All differences" filter popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiffFilterGroup {
    Paragraph,
    Table,
    Similar,
    ChapterTitle,
    HeaderFooter,
    FaultyWording,
    FormatCheck,
    FontFormat,
    CatalogLevel,
    CatalogPage,
    ChapterNumeral,
    ParagraphNumeral,
    ArabicNumeral,
    Punctuation,
    LetterCase,
    Equal,
    Other,
}

impl DiffFilterGroup {
    /// Determine the filter group for a `main_type`.
    pub fn from_type(main_type: &str) -> Self {
        if main_type.starts_with("para_") || main_type.starts_with("chars_") {
            Self::Paragraph
        } else if main_type.starts_with("table_") || main_type.starts_with("line_") || main_type.starts_with("cells_") {
            Self::Table
        } else if main_type.starts_with("similar_") {
            Self::Similar
        } else if main_type.starts_with("chapter_title_") {
            Self::ChapterTitle
        } else if main_type.starts_with("page_header_") || main_type.starts_with("page_footer_") {
            Self::HeaderFooter
        } else {
            match main_type {
                "faulty_wording" => Self::FaultyWording,
                "format_check" => Self::FormatCheck,
                "font_format" => Self::FontFormat,
                "document_catalog_level" => Self::CatalogLevel,
                "document_catalog_page" => Self::CatalogPage,
                "chapter_numeral" => Self::ChapterNumeral,
                "paragraph_numeral" => Self::ParagraphNumeral,
                "arabic_numeral" => Self::ArabicNumeral,
                "punctuation" => Self::Punctuation,
                "letter_case" => Self::LetterCase,
                "equal" => Self::Equal,
                _ => Self::Other,
            }
        }
    }

    /// Display label in Chinese or English (aligned with Web's Calliper SDK).
    pub fn label(self, zh: bool) -> &'static str {
        if zh {
            match self {
                Self::Paragraph => "段落差异",
                Self::Table => "表格差异",
                Self::Similar => "疑似差异",
                Self::ChapterTitle => "章节标题差异",
                Self::HeaderFooter => "页眉页脚差异",
                Self::FaultyWording => "错别字",
                Self::FormatCheck => "格式检查",
                Self::FontFormat => "字体格式差异",
                Self::CatalogLevel => "章节层级差异",
                Self::CatalogPage => "文档目录差异",
                Self::ChapterNumeral => "章节序号差异",
                Self::ParagraphNumeral => "段落序号差异",
                Self::ArabicNumeral => "数字上的差异",
                Self::Punctuation => "标点符号差异",
                Self::LetterCase => "字母大小写差异",
                Self::Equal => "无差异",
                Self::Other => "其他差异",
            }
        } else {
            match self {
                Self::Paragraph => "Paragraph differences",
                Self::Table => "Table differences",
                Self::Similar => "Similar differences",
                Self::ChapterTitle => "Chapter title differences",
                Self::HeaderFooter => "Header and footer differences",
                Self::FaultyWording => "Typo",
                Self::FormatCheck => "Format check",
                Self::FontFormat => "Font format",
                Self::CatalogLevel => "Heading level difference",
                Self::CatalogPage => "Table of contents difference",
                Self::ChapterNumeral => "Chapter number difference",
                Self::ParagraphNumeral => "Paragraph number difference",
                Self::ArabicNumeral => "Numeric difference",
                Self::Punctuation => "Punctuation difference",
                Self::LetterCase => "Letter case difference",
                Self::Equal => "No difference",
                Self::Other => "Other differences",
            }
        }
    }
}

/// Human-readable label for a specific `main_type` key.
pub fn diff_type_label(main_type: &str, zh: bool) -> Cow<'static, str> {
    if zh {
        let exact = match main_type {
            "equal" => Some("无差异"),
            "similar_chars_diff" => Some("形近字差异"),
            "font_format" => Some("字体格式差异"),
            "chapter_title_insert" => Some("章节新增"),
            "chapter_title_delete" => Some("章节删除"),
            "chapter_title_replace" => Some("章节标题差异"),
            "page_header_insert" => Some("页眉新增"),
            "page_header_delete" => Some("页眉删除"),
            "page_header_change" => Some("页眉改动"),
            "page_footer_insert" => Some("页脚新增"),
            "page_footer_delete" => Some("页脚删除"),
            "page_footer_change" => Some("页脚改动"),
            "faulty_wording" => Some("错别字"),
            "format_check" => Some("格式检查"),
            "document_catalog_level" => Some("章节层级差异"),
            "document_catalog_page" => Some("文档目录差异"),
            "chapter_numeral" => Some("章节序号差异"),
            "paragraph_numeral" => Some("段落序号差异"),
            "arabic_numeral" => Some("数字上的差异"),
            "punctuation" => Some("标点符号差异"),
            "letter_case" => Some("字母大小写差异"),
            _ => None,
        };
        if let Some(label) = exact {
            return Cow::Borrowed(label);
        }
        if let Some((prefix, action)) = main_type.split_once('_') {
            let prefix_zh = match prefix {
                "para" => Some("段落"),
                "chars" => Some("段落文字"),
                "table" => Some("表格"),
                "line" => Some("表格行"),
                "cells" => Some("单元格"),
                _ => None,
            };
            let action_zh = match action {
                "insert" => Some("新增"),
                "delete" => Some("删除"),
                "replace" | "change" => Some("改动"),
                _ => None,
            };
            if let (Some(p), Some(a)) = (prefix_zh, action_zh) {
                return Cow::Owned(format!("{p}{a}"));
            }
        }
        Cow::Owned(main_type.to_owned())
    } else {
        let exact = match main_type {
            "equal" => Some("No difference"),
            "similar_chars_diff" => Some("Similar characters"),
            "font_format" => Some("Font format"),
            "chapter_title_insert" => Some("Chapter added"),
            "chapter_title_delete" => Some("Chapter removed"),
            "chapter_title_replace" => Some("Chapter title change"),
            "page_header_insert" => Some("Header added"),
            "page_header_delete" => Some("Header removed"),
            "page_header_change" => Some("Header changed"),
            "page_footer_insert" => Some("Footer added"),
            "page_footer_delete" => Some("Footer removed"),
            "page_footer_change" => Some("Footer changed"),
            "faulty_wording" => Some("Typo"),
            "format_check" => Some("Format check"),
            "document_catalog_level" => Some("Heading level difference"),
            "document_catalog_page" => Some("Table of contents difference"),
            "chapter_numeral" => Some("Chapter number difference"),
            "paragraph_numeral" => Some("Paragraph number difference"),
            "arabic_numeral" => Some("Numeric difference"),
            "punctuation" => Some("Punctuation difference"),
            "letter_case" => Some("Letter case difference"),
            _ => None,
        };
        if let Some(label) = exact {
            return Cow::Borrowed(label);
        }
        if let Some((prefix, action)) = main_type.split_once('_') {
            let prefix_en = match prefix {
                "para" => Some("Paragraph"),
                "chars" => Some("Paragraph text"),
                "table" => Some("Table"),
                "line" => Some("Table row"),
                "cells" => Some("Cell"),
                _ => None,
            };
            let action_en = match action {
                "insert" => Some("added"),
                "delete" => Some("removed"),
                "replace" | "change" => Some("changed"),
                _ => None,
            };
            if let (Some(p), Some(a)) = (prefix_en, action_en) {
                return Cow::Owned(format!("{p} {a}"));
            }
        }
        Cow::Owned(main_type.replace('_', " "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nanodoc_diff_payload_with_spans_and_anchors() {
        let json = serde_json::json!({
            "diffs": [
                {
                    "id": 0,
                    "main_type": "chars_replace",
                    "sub_type": [],
                    "left": [{
                        "page": 0,
                        "location": [100.0, 200.0, 300.0, 220.0],
                        "locations": [{"page": 0, "location": [100.0, 200.0, 300.0, 220.0]}],
                        "source_text": "Date: 2026-12-07",
                        "ranges": [{
                            "start": 6,
                            "end": 16,
                            "text": "2026-12-07",
                            "geometry": {
                                "spans": [{"page": 0, "box": [140.0, 202.0, 210.0, 218.0]}]
                            }
                        }]
                    }],
                    "right": [{
                        "page": 0,
                        "location": [100.0, 200.0, 300.0, 220.0],
                        "source_text": "Date: 2026-12-09",
                        "ranges": [{
                            "start": 6,
                            "end": 16,
                            "text": "2026-12-09"
                        }]
                    }],
                    "left_anchors": null,
                    "right_anchors": [{
                        "kind": "text",
                        "element_index": 3,
                        "offset": 6,
                        "context_start": 0,
                        "context": "Date: ",
                        "locations": [{"page": 0, "location": [100.0, 200.0, 300.0, 220.0]}]
                    }]
                },
                {
                    "id": "item-2",
                    "main_type": "para_insert",
                    "right": [{
                        "page": 1,
                        "location": [50.0, 60.0, 250.0, 90.0],
                        "source_text": "Added clause"
                    }],
                    "left_anchors": [{
                        "kind": "element",
                        "element_index": 5,
                        "page": 1,
                        "location": [50.0, 58.0, 250.0, 60.0]
                    }]
                }
            ]
        });

        let parsed: NanoDocDiffData = serde_json::from_value(json).unwrap();
        assert_eq!(parsed.diffs.len(), 2);
        assert_eq!(parsed.diffs[0].id, NanoDocDiffId::Int(0));
        assert_eq!(parsed.diffs[0].left[0].ranges[0].geometry.as_ref().unwrap().spans.len(), 1);
        assert!(parsed.diffs[0].left_anchors.is_empty());
        assert!(matches!(parsed.diffs[0].right_anchors[0], NanoDocAnchor::Text { .. }));
        assert_eq!(parsed.diffs[1].id, NanoDocDiffId::Text("item-2".into()));
        assert!(matches!(parsed.diffs[1].left_anchors[0], NanoDocAnchor::Element { page: 1, .. }));
    }

    #[test]
    fn classifies_types_and_groups() {
        assert_eq!(DiffCategory::from_type("para_insert"), DiffCategory::Insert);
        assert_eq!(DiffCategory::from_type("table_delete"), DiffCategory::Delete);
        assert_eq!(DiffCategory::from_type("chars_replace"), DiffCategory::Replace);
        assert_eq!(DiffCategory::from_type("format_check"), DiffCategory::Format);
        assert_eq!(DiffCategory::from_type("faulty_wording"), DiffCategory::Faulty);
        assert_eq!(DiffCategory::from_type("equal"), DiffCategory::Equal);

        assert_eq!(DiffFilterGroup::from_type("chars_replace"), DiffFilterGroup::Paragraph);
        assert_eq!(DiffFilterGroup::from_type("cells_insert"), DiffFilterGroup::Table);
        assert_eq!(DiffFilterGroup::from_type("similar_chars_diff"), DiffFilterGroup::Similar);
        assert_eq!(DiffFilterGroup::from_type("chapter_title_replace"), DiffFilterGroup::ChapterTitle);
        assert_eq!(DiffFilterGroup::from_type("page_footer_change"), DiffFilterGroup::HeaderFooter);
        assert_eq!(DiffFilterGroup::from_type("faulty_wording"), DiffFilterGroup::FaultyWording);

        assert_eq!(diff_type_label("chars_replace", true), "段落文字改动");
        assert_eq!(diff_type_label("faulty_wording", true), "错别字");
        assert_eq!(diff_type_label("table_insert", false), "Table added");
        assert_eq!(diff_type_label("para_delete", false), "Paragraph removed");
        assert_eq!(diff_type_label("chars_replace", false), "Paragraph text changed");
        assert_eq!(diff_type_label("similar_chars_diff", false), "Similar characters");
        assert_eq!(DiffFilterGroup::Similar.label(false), "Similar differences");
        assert_eq!(DiffFilterGroup::HeaderFooter.label(false), "Header and footer differences");
    }

    #[test]
    fn rejects_missing_or_null_top_level_diffs() {
        assert!(serde_json::from_str::<NanoDocDiffData>("{}").is_err());
        assert!(serde_json::from_str::<NanoDocDiffData>(r#"{"error":"boom"}"#).is_err());
        assert!(serde_json::from_str::<NanoDocDiffData>(r#"{"diffs":null}"#).is_err());
        assert!(serde_json::from_str::<NanoDocDiffData>(r#"{"diffs":[]}"#).is_ok());
    }
}
