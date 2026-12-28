use super::*;
use serde_json::json;

fn document() -> (Session, crate::DocId) {
    let mut session = Session::new();
    let bytes = session.create_blank(200.0, 200.0, 2).unwrap();
    let id = session.open("blocks.pdf", None, bytes, None).unwrap();
    (session, id)
}
fn prepare(json: serde_json::Value) -> NanoDocSelection {
    let (session, id) = document();
    NanoDocSelection::from_result(session.get(id).unwrap(), &ParseResult { markdown: String::new(), result_json: Some(json) }).unwrap()
}
#[test]
fn complete_paragraph_copy_uses_service_content_without_characters() {
    let layer = prepare(json!({"items":[{"type":"paragraph","text":"完整段落 😀\nsecond line", "locations":[{"page":1,"box":[10,20,190,80]}]}]}));
    let block = &layer.layout_regions(0)[0];
    assert_eq!(block.rect, [10., 20., 190., 80.]);
    assert!(layer.can_copy_element(block.element));
    let copy = crate::clipboard::build(&layer.whole_element_fragments(block.element).unwrap()).unwrap();
    assert_eq!(copy.payload.plain_text, "完整段落 😀\nsecond line");
    assert!(copy.payload.html.unwrap().contains("完整段落"));
}
#[test]
fn complete_table_copy_keeps_spans_blanks_and_source_widths() {
    let layer = prepare(json!({"items":[{"type":"table", "locations":[{"page":1,"box":[0,10,180,100]}],
        "grid":{"columns":[60,120]}, "merged":[[[0,0],[0,1]]],
        "cells":{"0-0":{"box":[0,10,120,50],"text":"Merged"},"0-2":{"box":[120,10,180,50],"text":"C"},
        "1-0":{"box":[0,50,60,100],"text":"A"},"1-1":{"box":[60,50,120,100],"text":""},"1-2":{"box":[120,50,180,100],"text":"B"}}}]}));
    let block = &layer.layout_regions(0)[0];
    let copy = crate::clipboard::build(&layer.whole_element_fragments(block.element).unwrap()).unwrap();
    assert_eq!(copy.payload.plain_text, "Merged\t\tC\nA\t\tB");
    assert!(copy.payload.html.unwrap().contains("colspan=\"2\""));
    assert!(copy.payload.rtf.is_some());
}
#[test]
fn whole_element_copies_explicit_cross_page_table_continuations() {
    let layer = prepare(json!({"items":[{"type":"table", "locations":[{"page":1,"box":[0,0,100,100]},{"page":2,"box":[0,0,100,100]}],
        "cells":{"0-0":{"page":1,"box":[0,0,100,100],"text":"First"},"1-0":{"page":2,"box":[0,0,100,100],"text":"Second"}}}]}));
    assert_eq!(layer.layout_regions(0)[0].element, layer.layout_regions(1)[0].element);
    let copy = crate::clipboard::ClipboardSelection::default().extend(layer.whole_element_fragments(0).unwrap()).unwrap().build().unwrap();
    assert_eq!(copy.payload.plain_text, "First\nSecond");
    assert_eq!(copy.payload.html.unwrap().matches("<table").count(), 1);
}
#[test]
fn absent_content_and_invalid_element_cannot_copy() {
    let layer = prepare(json!({"items":[{"type":"figure","locations":[{"page":1,"box":[10,10,20,20]}]}]}));
    assert!(!layer.can_copy_element(0));
    assert!(layer.whole_element_fragments(0).is_err());
    assert!(layer.whole_element_fragments(usize::MAX).is_err());
}
#[test]
fn block_geometry_follows_user_unit_and_reading_correction() {
    let (mut session, id) = document();
    let source = session.docs.iter_mut().find(|doc| doc.id == id).unwrap();
    source.info.pages[0].width = 400.;
    source.info.pages[0].height = 400.;
    let parsed = SelectionDocument::from_result_json(
        &json!({"page_info":{"1":{"rotation":90}},"items":[{"type":"text","text":"full", "locations":[{"page":1,"box":[10,20,30,40]}]}]}),
    )
    .unwrap();
    let layer = NanoDocSelection::prepare(source, parsed).unwrap();
    assert_eq!(layer.view_rotations().get(&0), Some(&270.));
    let block = &layer.layout_regions(0)[0];
    for (actual, expected) in block.rect.iter().zip([320., 20., 360., 60.]) {
        assert!((actual - expected).abs() < 0.001);
    }
    assert!(layer.is_current(source));
    assert!(layer.retained_bytes() > block.text.len());
}
#[test]
fn malformed_and_oversized_results_fail_atomically() {
    let (session, id) = document();
    let source = session.get(id).unwrap();
    let bad = ParseResult { markdown: String::new(), result_json: Some(json!({"page_info":{"1":{"rotation":"bad"}}})) };
    assert!(matches!(NanoDocSelection::from_result(source, &bad), Err(SelectionFailure::Data(_))));
    let block = nanodoc_client::selection::LayoutRegion {
        element: 0,
        page: 0,
        kind: "text".into(),
        rect: [1., 1., 20., 20.],
        text: Arc::from("x"),
        table: None,
    };
    let parsed = SelectionDocument { layout: vec![block; 50_001], ..Default::default() };
    assert!(matches!(NanoDocSelection::prepare(source, parsed), Err(SelectionFailure::StructureLimit(_))));
}

#[test]
fn shared_complete_html_table_is_copied_once_from_any_page_location() {
    let layer = prepare(json!({"items":[{"type":"table", "locations":[{"page":1,"box":[0,0,100,100]},{"page":2,"box":[0,0,100,100]}],
        "table_body":"<table><tr><td>Name</td><td>Qty</td></tr><tr><td>Apple</td><td>12</td></tr></table>"}]}));
    for page in 0..2 {
        let element = layer.layout_regions(page)[0].element;
        let copy = crate::clipboard::build(&layer.whole_element_fragments(element).unwrap()).unwrap();
        assert_eq!(copy.payload.plain_text, "Name\tQty\nApple\t12");
        assert_eq!(copy.payload.html.unwrap().matches("<table").count(), 1);
    }
}

fn repeated_table(rows: usize, columns: usize) -> String {
    let row = format!("|{}|\n", vec!["x"; columns].join("|"));
    row.repeat(rows)
}

#[test]
fn independent_tables_do_not_share_a_document_cell_limit() {
    let payload = repeated_table(32, 32);
    let items: Vec<_> = (0..33).map(|_| json!({"type":"table","table_body":payload,"locations":[{"page":1,"box":[0,0,100,100]}]})).collect();
    let layer = prepare(json!({"items":items}));
    assert_eq!(layer.table_count(), 33);
    let copy = crate::clipboard::build(&layer.whole_element_fragments(32).unwrap()).unwrap();
    assert_eq!(copy.payload.tsv.unwrap().lines().count(), 32);
}

#[test]
fn full_cross_page_table_is_retained_once_and_expanded_only_for_copy() {
    let payload = repeated_table(512, 40);
    let layer = prepare(json!({"items":[{"type":"table","table_body":payload,
        "locations":[{"page":1,"box":[0,0,100,100]},{"page":2,"box":[0,0,100,100]}]}]}));
    assert_eq!(layer.table_count(), 2);
    assert!(layer.retained_bytes() < 200_000, "empty grid slots must not be retained");
    let copy = crate::clipboard::build(&layer.whole_element_fragments(0).unwrap()).unwrap();
    assert_eq!(copy.payload.tsv.unwrap().lines().count(), 512);
}

#[test]
fn oversized_sparse_table_fails_only_its_copy_and_keeps_other_blocks() {
    let layer = prepare(json!({"items":[
        {"type":"paragraph","text":"Still readable","locations":[{"page":1,"box":[0,0,100,10]}]},
        {"type":"table","cells":{"0-0":{"text":"first"},"4095-4095":{"text":"far corner"}},"locations":[{"page":1,"box":[0,20,100,100]}]}
    ]}));
    assert!(layer.can_copy_element(1));
    assert!(matches!(layer.whole_element_fragments(1), Err(crate::clipboard::ClipboardError::StructureLimit)));
    let copy = crate::clipboard::build(&layer.whole_element_fragments(0).unwrap()).unwrap();
    assert_eq!(copy.payload.plain_text, "Still readable");
    assert!(layer.retained_bytes() < 10_000);
}

#[test]
fn formula_and_inline_math_blocks_copy_as_readable_unicode_and_office_equations() {
    let layer = prepare(json!({"items":[
        {"type":"formula","text":r"$$\hat{O}_{\text{string}} = \lim_{|i-j|\to\infty} \langle S_i^z \rangle$$","locations":[{"page":1,"box":[10,10,190,40]}]},
        {"type":"paragraph","text":r"The AKLT model retains $SU(2)$ symmetry and $10^{-4}$ coupling.","locations":[{"page":1,"box":[10,50,190,80]}]}
    ]}));

    let formula_copy = crate::clipboard::build(&layer.whole_element_fragments(0).unwrap()).unwrap();
    assert_eq!(formula_copy.payload.plain_text, "O\u{0302}_string = lim_{|i-j|→∞} ⟨Sᵢ^z⟩");
    let formula_html = formula_copy.payload.html.unwrap();
    assert!(formula_html.contains("O\u{0302}<sub>string</sub> = lim<sub>|i-j|→∞</sub> ⟨S<sub>i</sub><sup>z</sup>⟩"), "got: {formula_html}");
    let formula_rtf = formula_copy.payload.rtf.unwrap();
    assert!(formula_rtf.contains("{\\sub string}") && formula_rtf.contains("{\\sub i}{\\super z}"), "got: {formula_rtf}");
    assert!(formula_copy.diagnostics.is_empty());

    let para_copy = crate::clipboard::build(&layer.whole_element_fragments(1).unwrap()).unwrap();
    assert_eq!(para_copy.payload.plain_text, "The AKLT model retains SU(2) symmetry and 10⁻⁴ coupling.");
    let para_html = para_copy.payload.html.unwrap();
    assert!(para_html.contains("The AKLT model retains SU(2) symmetry and 10<sup>-4</sup> coupling."), "got: {para_html}");
    assert!(para_copy.payload.rtf.as_deref().unwrap().contains("10{\\super -4}"));
    assert!(para_copy.diagnostics.is_empty());
}
