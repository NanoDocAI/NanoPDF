use super::*;

#[test]
fn snapshots_enforce_aggregate_budgets_across_extensions() {
    let snapshot = ClipboardSelection::default().extend(vec![ClipboardFragment::Text("a".repeat(MAX_FORMAT_BYTES - 2))]).unwrap();
    assert!(matches!(snapshot.extend(vec![ClipboardFragment::Text("bb".into())]), Err(ClipboardError::ByteLimit { .. })));
    let snapshot = ClipboardSelection::default().extend(vec![ClipboardFragment::Table(vec![vec!["a".into()]; MAX_ROWS])]).unwrap();
    assert!(matches!(snapshot.extend(vec![ClipboardFragment::Table(vec![vec!["b".into()]])]), Err(ClipboardError::StructureLimit)));
    let snapshot = ClipboardSelection::default()
        .extend(vec![ClipboardFragment::Text("first".into())])
        .unwrap()
        .extend(vec![ClipboardFragment::Text(String::new()), ClipboardFragment::Text("last".into())])
        .unwrap();
    assert_eq!(snapshot.build().unwrap().payload.plain_text, "first\nlast");
}

#[test]
fn cross_page_table_fragments_keep_fixed_column_boundaries() {
    let fragments = [
        ClipboardFragment::Table(vec![vec!["Unlimited A shares".into(), "143,611,939".into(), "71.66%".into()]]),
        ClipboardFragment::Table(vec![
            vec!["Limited A shares".into(), "56,783,183".into(), "28.34%".into()],
            vec!["Total shares".into(), "200,395,122".into(), "100.00%".into()],
        ]),
    ];
    let built = build(&fragments).unwrap();
    let html = built.payload.html.unwrap();
    assert_eq!(html.matches("table-layout:fixed").count(), 2, "content must not resize page fragments independently");
    assert_eq!(html.matches("width=\"600\"").count(), 2);
    assert_eq!(html.matches("<col width=\"200\"").count(), 6, "both page fragments must specify the same three column widths");
    assert_eq!(html.matches("<td width=\"200\"").count(), 9, "WPS requires widths on the cells as well as the column definitions");
    assert_eq!(nanodoc_client::selection::table_rows(&html).len(), 3);
    let rtf = built.payload.rtf.unwrap();
    assert_eq!(rtf.matches("\\trautofit0").count(), 3, "receivers must not autofit rows to their text");
    for boundary in [3000, 6000, 9000] {
        assert_eq!(rtf.matches(&format!("\\cellx{boundary}")).count(), 3);
    }
}

#[test]
fn ordinary_text_needs_no_nanodoc_layer() {
    let built = build(&[ClipboardFragment::Text("Hello <world>\n中😀".into())]).unwrap();
    assert_eq!(built.payload.plain_text, "Hello <world>\n中😀");
    assert_eq!(built.payload.html.as_deref(), Some("<p style=\"white-space:pre-wrap\">Hello &lt;world&gt;<br>中😀</p>"));
    assert_eq!(built.payload.tsv.as_deref(), Some("\"Hello <world>\n中😀\""));
    assert!(built.payload.rtf.as_ref().unwrap().contains("\\u-10179?\\u-8704?"));
    assert!(built.diagnostics.is_empty());
}

#[test]
fn mixed_fragments_preserve_content_order_and_empty_cells() {
    let fragments = vec![
        ClipboardFragment::Text("Before <&".into()),
        ClipboardFragment::Table(vec![vec!["Selected".into(), String::new()], vec![String::new(), "中\t\"\n😀\\{}".into()]]),
        ClipboardFragment::Text("After".into()),
    ];
    let original = fragments.clone();
    let built = build(&fragments).unwrap();
    assert_eq!(fragments, original, "serializers borrow the same immutable snapshot");
    assert_eq!(built.payload.plain_text, "Before <&\nSelected\t\n\t中\t\"\n😀\\{}\nAfter");
    assert_eq!(built.payload.tsv.as_deref(), Some("Before <&\nSelected\t\n\t\"中\t\"\"\n😀\\{}\"\nAfter"));
    let html = built.payload.html.unwrap();
    assert!(html.starts_with("<p style=\"white-space:pre-wrap\">Before &lt;&amp;</p><table"));
    assert!(html.contains("中\t&quot;<br style=\"mso-data-placement:same-cell\">😀\\{}</td>"));
    assert_eq!(nanodoc_client::selection::table_rows(&html), vec![vec!["Selected", ""], vec!["", "中\t\"\n😀\\{}"]]);
    assert!(html.ends_with("</table><p style=\"white-space:pre-wrap\">After</p>"));
    let rtf = built.payload.rtf.unwrap();
    assert!(rtf.contains("\\tab "));
    assert!(rtf.contains("\\\\\\{\\}"));
    assert!(built.diagnostics.is_empty());
}

#[test]
fn html_cell_breaks_keep_spreadsheet_rows_and_do_not_change_prose_breaks() {
    let rows = vec![
        vec!["ID".into(), "Item".into(), "Qty".into(), "Note".into()],
        vec!["A1".into(), "Apple".into(), "12".into(), "中文😀".into()],
        vec!["B2".into(), "Banana".into(), String::new(), "line one\nline two".into()],
        vec!["C3".into(), "Cherry".into(), "7".into(), "<tag> & \"Q\"".into()],
        vec!["D4".into(), "Date".into(), "3".into(), "END_TABLE".into()],
    ];
    let fragments =
        [ClipboardFragment::Text("Before\ncontinued".into()), ClipboardFragment::Table(rows.clone()), ClipboardFragment::Text("After".into())];
    let built = build(&fragments).unwrap();
    let html = built.payload.html.as_deref().unwrap();
    assert!(html.contains("<p style=\"white-space:pre-wrap\">Before<br>continued</p>"));
    assert!(
        html.contains("line one<br style=\"mso-data-placement:same-cell\">line two</td>"),
        "ordinary HTML br creates an extra Excel row and merges the other columns"
    );
    assert_eq!(html.matches("<tr>").count(), 5);
    assert_eq!(html.matches("<td ").count(), 20);
    assert!(!html.contains("rowspan") && !html.contains("colspan"));
    assert_eq!(nanodoc_client::selection::table_rows(html), rows);
    assert!(built.payload.tsv.as_deref().unwrap().contains("B2\tBanana\t\t\"line one\nline two\""));
    assert_eq!(built.payload.rtf.as_deref().unwrap().matches("\\cell ").count(), 20);
    assert!(markup(&fragments).unwrap().contains("line one<br style=\"mso-data-placement:same-cell\">line two"));
}

#[test]
fn html_failure_keeps_complete_text_rtf_and_tsv() {
    let text = "&".repeat(40);
    let built = build_with_limit(&[ClipboardFragment::Text(text.clone())], 128).unwrap();
    assert_eq!(built.payload.plain_text, text);
    assert!(built.payload.html.is_none());
    assert!(built.payload.rtf.is_some());
    assert_eq!(built.payload.tsv.as_deref(), Some(text.as_str()));
    assert_eq!(built.diagnostics, vec![ClipboardDiagnostic { format: ClipboardFormat::Html, error: ClipboardError::ByteLimit { limit: 128 } }]);
}

#[test]
fn rtf_failure_keeps_complete_text_html_and_tsv() {
    let text = "中".repeat(20);
    let built = build_with_limit(&[ClipboardFragment::Text(text.clone())], 128).unwrap();
    assert_eq!(built.payload.plain_text, text);
    assert!(built.payload.html.is_some());
    assert!(built.payload.rtf.is_none());
    assert_eq!(built.payload.tsv.as_deref(), Some(text.as_str()));
    assert_eq!(built.diagnostics, vec![ClipboardDiagnostic { format: ClipboardFormat::Rtf, error: ClipboardError::ByteLimit { limit: 128 } }]);
}

#[test]
fn multiple_failed_formats_have_separate_diagnostics() {
    let text = "\"".repeat(100);
    let built = build_with_limit(&[ClipboardFragment::Text(text.clone())], 128).unwrap();
    assert_eq!(built.payload.plain_text, text);
    assert!(built.payload.html.is_none());
    assert!(built.payload.rtf.is_some());
    assert!(built.payload.tsv.is_none());
    assert_eq!(
        built.diagnostics,
        vec![
            ClipboardDiagnostic { format: ClipboardFormat::Html, error: ClipboardError::ByteLimit { limit: 128 } },
            ClipboardDiagnostic { format: ClipboardFormat::Tsv, error: ClipboardError::ByteLimit { limit: 128 } },
        ]
    );
}

#[test]
fn text_limit_counts_delimiters_and_never_returns_a_partial_selection() {
    assert_eq!(build_with_limit(&[ClipboardFragment::Text("a".repeat(129))], 128), Err(ClipboardError::ByteLimit { limit: 128 }));
    let fragments = [ClipboardFragment::Table(vec![vec!["a".repeat(64), "b".repeat(64)]])];
    assert_eq!(build_with_limit(&fragments, 128), Err(ClipboardError::ByteLimit { limit: 128 }));
    let built = build_with_limit(&[ClipboardFragment::Text("中".repeat(4))], 12).unwrap();
    assert_eq!(built.payload.plain_text.len(), 12, "the exact byte limit includes complete UTF-8 characters");
    assert!(built.payload.html.is_none());
    assert!(built.payload.rtf.is_none());
    assert!(built.payload.tsv.is_some());
}

#[test]
fn empty_and_excessive_structure_are_actionable_errors() {
    assert_eq!(build(&[]), Err(ClipboardError::EmptySelection));
    assert_eq!(build(&[ClipboardFragment::Text(String::new()), ClipboardFragment::Table(vec![])]), Err(ClipboardError::EmptySelection));
    assert_eq!(build(&vec![ClipboardFragment::Text(String::new()); MAX_FRAGMENTS + 1]), Err(ClipboardError::StructureLimit));
    assert_eq!(build(&[ClipboardFragment::Table(vec![vec![]; MAX_ROWS + 1])]), Err(ClipboardError::StructureLimit));
    assert_eq!(build(&[ClipboardFragment::Table(vec![vec![String::new(); MAX_CELLS + 1]])]), Err(ClipboardError::StructureLimit));
}

#[test]
fn empty_fragments_add_no_phantom_paragraphs_and_whitespace_is_preserved() {
    let built = build(&[ClipboardFragment::Text(String::new()), ClipboardFragment::Table(vec![]), ClipboardFragment::Text(" \t\n ".into())]).unwrap();
    assert_eq!(built.payload.plain_text, " \t\n ");
    assert_eq!(built.payload.html.as_deref(), Some("<p style=\"white-space:pre-wrap\"> \t<br> </p>"));
}

#[test]
fn later_build_has_no_formats_or_diagnostics_from_an_earlier_selection() {
    let first = build_with_limit(&[ClipboardFragment::Text("&".repeat(40))], 128).unwrap();
    assert!(!first.diagnostics.is_empty());
    let next = build(&[ClipboardFragment::Text("fresh".into())]).unwrap();
    assert_eq!(next.payload.plain_text, "fresh");
    assert!(!next.payload.html.unwrap().contains('&'));
    assert!(next.diagnostics.is_empty());
}

#[test]
fn rtf_keeps_cell_tabs_and_line_breaks_distinct_from_table_structure() {
    let built = build(&[
        ClipboardFragment::Text("Before".into()),
        ClipboardFragment::Table(vec![vec!["A\tB".into(), "one\ntwo".into()], vec!["中😀\\{}".into(), String::new()]]),
        ClipboardFragment::Text("After".into()),
    ])
    .unwrap();
    let rtf = built.payload.rtf.unwrap();
    assert_eq!(rtf.matches("\\trowd").count(), 2);
    assert_eq!(rtf.matches("\\cell ").count(), 4);
    assert_eq!(rtf.matches("\\row").count(), 2);
    assert!(rtf.contains("A\\tab B"), "a tab inside a cell cannot become a column boundary");
    assert!(rtf.contains("one\\line\ntwo"), "a cell line break cannot become a table row");
    assert!(rtf.rfind("\\pard After").unwrap() > rtf.rfind("\\row").unwrap(), "trailing prose leaves table mode");
}

#[test]
fn unrepresentable_rtf_tables_keep_the_other_formats_with_a_diagnostic() {
    let widest = build(&[ClipboardFragment::Table(vec![vec!["x".to_owned(); 63]])]).unwrap();
    assert_eq!(widest.payload.rtf.unwrap().matches("\\cell ").count(), 63);
    assert!(widest.diagnostics.is_empty());
    for rows in [vec![vec!["x".to_owned(); 64]], vec![vec!["x".to_owned()], vec![]]] {
        let built = build(&[ClipboardFragment::Table(rows)]).unwrap();
        assert!(!built.payload.plain_text.is_empty());
        assert!(built.payload.html.is_some());
        assert!(built.payload.tsv.is_some());
        assert!(built.payload.rtf.is_none());
        assert_eq!(built.diagnostics.len(), 1);
        assert_eq!(built.diagnostics[0].format, ClipboardFormat::Rtf);
        assert!(built.diagnostics[0].error.to_string().contains("63"));
    }
}

#[cfg(target_os = "macos")]
fn platform_html(rtf: &str) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new("/usr/bin/textutil")
        .args(["-convert", "html", "-format", "rtf", "-stdin", "-stdout"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(rtf.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    // Cocoa pretty-prints between HTML tags and after <br>. Remove that indentation;
    // explicit <br> still preserves cell line breaks for the HTML table reader.
    String::from_utf8(output.stdout).unwrap().lines().map(str::trim).collect()
}

#[cfg(target_os = "macos")]
#[test]
fn platform_reader_recovers_rtf_table_cells_and_surrounding_prose() {
    let rows = vec![vec!["中😀\\{}".into(), "one\ntwo".into()], vec![String::new(), "<&".into()]];
    let built =
        build(&[ClipboardFragment::Text("Before".into()), ClipboardFragment::Table(rows.clone()), ClipboardFragment::Text("After".into())]).unwrap();
    let html = platform_html(built.payload.rtf.as_ref().unwrap());
    assert_eq!(nanodoc_client::selection::table_rows(&html), rows);
    assert_eq!(html.matches("<table ").count(), 1);
    assert!(html.find("Before").unwrap() < html.find("<table ").unwrap());
    assert!(html.find("</table>").unwrap() < html.find("After").unwrap());
}

#[cfg(target_os = "macos")]
#[test]
fn platform_reader_keeps_adjacent_tables_separate_and_ragged_rows_intact() {
    let built =
        build(&[ClipboardFragment::Table(vec![vec!["A".into(), "B".into()], vec!["C".into()]]), ClipboardFragment::Table(vec![vec!["D".into()]])])
            .unwrap();
    let html = platform_html(built.payload.rtf.as_ref().unwrap());
    assert_eq!(html.matches("<table ").count(), 2);
    assert_eq!(nanodoc_client::selection::table_rows(&html), vec![vec!["A", "B"], vec!["C"], vec!["D"]]);
}

#[test]
fn merged_ranges_reject_overlap_overflow_and_hidden_continuation_text() {
    let span = ClipboardTableSpan { row: 0, column: 0, row_span: 2, column_span: 2 };
    for (rows, spans) in [
        (vec![vec!["A".into(), String::new()]; 2], vec![span.clone()]),
        (vec![vec!["A".into(), String::new()], vec![String::new(); 2]], vec![span.clone(), span.clone()]),
        (vec![vec![String::new(); 2]; 2], vec![ClipboardTableSpan { row: usize::MAX, ..span.clone() }]),
        (vec![vec![String::new(); 2]; 2], vec![ClipboardTableSpan { row_span: 0, ..span.clone() }]),
        (vec![vec![String::new(); 2], vec![String::new()]], vec![span]),
    ] {
        assert_eq!(build(&[ClipboardFragment::SpannedTable { rows, spans }]), Err(ClipboardError::TableSpanShape));
    }
}

#[test]
fn two_dimensional_merge_has_one_html_anchor_and_matching_rtf_continuations() {
    let built = build(&[ClipboardFragment::SpannedTable {
        rows: vec![vec!["中<&😀".into(), String::new(), "R1".into()], vec![String::new(), String::new(), "R2".into()]],
        spans: vec![ClipboardTableSpan { row: 0, column: 0, row_span: 2, column_span: 2 }],
    }])
    .unwrap();
    assert_eq!(built.payload.plain_text, "中<&😀\t\tR1\n\t\tR2");
    let html = built.payload.html.unwrap();
    assert!(html.contains("<td width=\"400\" style=\"width:300.00pt;border:1px solid #000\" rowspan=\"2\" colspan=\"2\">中&lt;&amp;😀</td>"));
    assert_eq!(html.matches("<td ").count(), 3);
    assert_eq!(nanodoc_client::selection::table_rows(&html), vec![vec!["中<&😀", "", "R1"], vec!["", "", "R2"]]);
    let rtf = built.payload.rtf.unwrap();
    assert_eq!(rtf.matches("\\clmgf").count(), 2);
    assert_eq!(rtf.matches("\\clmrg").count(), 2);
    assert_eq!(rtf.matches("\\clvmgf").count(), 2);
    assert_eq!(rtf.matches("\\clvmrg").count(), 2);
    assert_eq!(rtf.matches("\\cell ").count(), 6);
    assert!(rtf.contains("\\u-10179?\\u-8704?"));
}

#[test]
fn table_html_and_rtf_emit_explicit_cell_borders_for_office_word() {
    let table = ClipboardFragment::StructuredTable(ClipboardTable {
        rows: vec![
            vec!["序号".into(), "名称".into(), "备注".into()],
            vec!["海上升压站".into(), String::new(), String::new()],
            vec!["1".into(), "主变压器".into(), String::new()],
        ],
        spans: vec![ClipboardTableSpan { row: 1, column: 0, row_span: 1, column_span: 3 }],
        column_widths: vec![1, 3, 2],
        source: None,
    });
    let built = build(&[table]).unwrap();
    let html = built.payload.html.as_deref().unwrap();
    assert!(html.contains("border=\"1\""), "HTML table fallback border attribute: {html}");
    assert!(html.contains("border-collapse:collapse;border:1px solid #000"), "HTML table collapsed border: {html}");
    assert_eq!(html.matches(";border:1px solid #000\"").count(), 7, "every td carries an explicit cell border: {html}");
    assert!(!html.contains("<col width=\"100\" style=\"width:75.00pt;border"), "<col> must not carry cell border: {html}");

    let rtf = built.payload.rtf.as_deref().unwrap();
    assert!(rtf.contains("{\\colortbl;\\red0\\green0\\blue0;}"), "RTF table needs explicit black color table: {rtf}");
    for row_edge in ["\\trbrdrt", "\\trbrdrl", "\\trbrdrb", "\\trbrdrr", "\\trbrdrh", "\\trbrdrv"] {
        assert_eq!(rtf.matches(row_edge).count(), 3, "missing row border {row_edge}: {rtf}");
    }
    for cell_edge in ["\\clbrdrt", "\\clbrdrl", "\\clbrdrb", "\\clbrdrr"] {
        assert_eq!(rtf.matches(cell_edge).count(), 9, "missing cell border {cell_edge}: {rtf}");
    }
    assert_eq!(rtf.matches("\\brdrs\\brdrw10\\brdrcf1").count(), 3 * 6 + 9 * 4);

    let plain_only = build(&[ClipboardFragment::Text("plain".into())]).unwrap();
    assert!(!plain_only.payload.rtf.unwrap().contains("\\colortbl"));

    #[cfg(target_os = "macos")]
    {
        let converted = platform_html(rtf);
        assert!(converted.contains("#000000"), "platform RTF reader should decode black borders: {converted}");
        assert!(converted.contains("colspan=\"3\""), "platform RTF reader should keep merged spans: {converted}");
        assert_eq!(
            nanodoc_client::selection::table_rows(&converted),
            vec![vec!["序号", "名称", "备注"], vec!["海上升压站", "", ""], vec!["1", "主变压器", ""],]
        );
    }
}
