use super::*;
use crate::clipboard::{ClipboardFragment, ClipboardTable, build, markup};

#[test]
fn inline_math_splitter_keeps_currency_literal_and_extracts_latex() {
    let currency = "The price rose from $100 to $200, and \\$50 tax applied.";
    assert!(!has_inline_math(currency));
    assert_eq!(split_inline_math(currency), vec![RichSegment::Text(currency.to_owned())]);

    let prose = r"The AKLT model retains $SU(2)$ symmetry: $H_{\text{AKLT}} = \sum_i \frac{1}{2} \mathbf{S}_i \cdot \mathbf{S}_{i+1}$.";
    let segments = split_inline_math(prose);
    assert_eq!(
        segments,
        vec![
            RichSegment::Text("The AKLT model retains ".into()),
            RichSegment::Math { latex: "SU(2)".into(), display: false },
            RichSegment::Text(" symmetry: ".into()),
            RichSegment::Math { latex: r"H_{\text{AKLT}} = \sum_i \frac{1}{2} \mathbf{S}_i \cdot \mathbf{S}_{i+1}".into(), display: false },
            RichSegment::Text(".".into()),
        ]
    );
}

#[test]
fn formula_block_unwraps_delimiters_and_preserves_equation_number() {
    let raw = r"$$ \hat{O}_{\text{string}} = \lim_{|i-j|\to\infty} \langle S_i^z \rangle $$ (3)";
    let segments = normalize_formula_block(raw);
    assert_eq!(
        segments,
        vec![
            RichSegment::Math { latex: r"\hat{O}_{\text{string}} = \lim_{|i-j|\to\infty} \langle S_i^z \rangle".into(), display: true },
            RichSegment::Text(" (3)".into()),
        ]
    );
}

#[test]
fn unicode_math_rendering_is_readable_for_real_paper_equations() {
    let aklt = r"H_{\text{AKLT}} = \sum_i \left[ \frac{1}{2} \mathbf{S}_i \cdot \mathbf{S}_{i+1} + \frac{1}{6} (\mathbf{S}_i \cdot \mathbf{S}_{i+1})^2 + \frac{1}{3} \right]";
    let rendered = to_unicode(aklt);
    assert!(rendered.contains("H_AKLT = ∑ᵢ"), "got: {rendered}");
    assert!(rendered.contains("1/2"), "got: {rendered}");
    assert!(rendered.contains("Sᵢ · Sᵢ₊₁"), "got: {rendered}");
    assert!(rendered.contains("²"), "got: {rendered}");
    assert!(!rendered.contains("\\frac") && !rendered.contains("\\sum"), "got: {rendered}");

    let string_order = r"\hat{O}_{\text{string}} = \lim_{|i-j|\to\infty} \langle S_i^z [\Pi_{k=i+1}^{j-1} e^{i\pi S_k^z}] S_j^z \rangle";
    let rendered = to_unicode(string_order);
    assert!(rendered.contains("O\u{0302}_string = lim_{|i-j|→∞} ⟨"), "got: {rendered}");
    assert!(rendered.contains("Πₖ₌ᵢ₊₁^(j-1)"), "got: {rendered}");

    let scale = r"\epsilon_0 = 10^{-4} n^{11} \hbar s^{-1} \times \mu m^6 / R^6";
    let rendered = to_unicode(scale);
    assert_eq!(rendered, "ϵ₀ = 10⁻⁴ n¹¹ ℏs⁻¹ × μm⁶/R⁶");

    let neel = r"\psi_{\text{N\'eel}} = |1\rangle \otimes |-1\rangle \otimes \mathbb{Z}_2";
    let rendered = to_unicode(neel);
    assert_eq!(rendered, "ψ_Néel = |1⟩ ⊗ |-1⟩ ⊗ ℤ₂");
}

#[test]
fn matrix_sqrt_and_radicals_render_cleanly_in_all_formats() {
    let latex = r"A^1 = \begin{pmatrix} 0 & 0 \\ -\frac{1}{\sqrt{2}} & 0 \end{pmatrix} + \sqrt[3]{x}";
    let unicode = to_unicode(latex);
    assert!(unicode.contains("-1/√2"), "got: {unicode}");
    assert!(unicode.contains("∛x"), "got: {unicode}");

    let html = to_html_equation(latex, true, false).unwrap();
    assert!(html.contains("<!--[if gte msEquation 12]><m:oMathPara"));
    assert!(html.contains("<m:m><m:mr><m:e>"));
    assert!(html.contains("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>"));
    assert!(html.contains("<m:rad><m:deg><m:r><m:t>3</m:t></m:r></m:deg><m:e>"));
    assert!(html.contains("<!--[if !msEquation]><!--><math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\">"));
    assert!(html.contains("<mtable>"));
    assert!(html.contains("<mroot>"));
    assert!(html.contains("<msqrt>"));
}

#[test]
fn omml_nary_captures_summand_and_avoids_empty_placeholder_box() {
    let with_body = to_html_equation(r"\sum_{i=1}^{N} x_i + c", true, false).unwrap();
    assert!(with_body.contains("<m:nary>"));
    assert!(!with_body.contains("<m:e/>"));

    let trailing_nary = to_html_equation(r"\sum_i", false, false).unwrap();
    assert!(!trailing_nary.contains("<m:e/>"));
    assert!(trailing_nary.contains("<m:limLow>"));
}

#[test]
fn clipboard_build_emits_unicode_text_rich_html_and_rtf_for_wps_word_and_excel() {
    let built = build(&[ClipboardFragment::Rich(normalize_formula_block(r"$$\frac{a+b}{c} = \alpha_i^2$$"))]).unwrap();
    assert_eq!(built.payload.plain_text, "(a + b)/c = αᵢ²");
    let html = built.payload.html.as_deref().unwrap();
    assert!(html.contains("(a + b)/c = α<sub>i</sub><sup>2</sup>"), "got: {html}");
    assert!(!html.contains("msEquation") && !html.contains("<math"), "clipboard HTML must stay readable in WPS/Excel: {html}");
    let rtf = built.payload.rtf.as_deref().unwrap();
    assert!(rtf.contains("{\\sub i}{\\super 2}"), "got: {rtf}");
    assert!(built.diagnostics.is_empty());

    let exported = markup(&[ClipboardFragment::Rich(normalize_formula_block(r"$$x^2$$"))]).unwrap();
    assert!(exported.starts_with("<math xmlns=\"http://www.w3.org/1998/Math/MathML\""));
    assert!(!exported.contains("msEquation"));
}

#[test]
fn structured_table_cells_with_inline_math_convert_plain_text_html_and_rtf() {
    let table = ClipboardFragment::StructuredTable(ClipboardTable {
        rows: vec![vec!["Phase".into(), "Order".into()], vec!["Haldane".into(), r"$\hat{O}_{\text{string}} \neq 0$".into()]],
        spans: Vec::new(),
        column_widths: Vec::new(),
        source: None,
    });
    let built = build(&[table]).unwrap();
    assert_eq!(built.payload.plain_text, "Phase\tOrder\nHaldane\tO\u{0302}_string ≠ 0");
    assert_eq!(built.payload.tsv.as_deref(), Some("Phase\tOrder\nHaldane\tO\u{0302}_string ≠ 0"));
    let html = built.payload.html.unwrap();
    assert!(html.contains("O\u{0302}<sub>string</sub> ≠ 0"), "got: {html}");
    let rtf = built.payload.rtf.unwrap();
    assert!(rtf.contains("{\\sub string}"), "got: {rtf}");
    assert!(built.diagnostics.is_empty());
}

#[test]
fn malformed_deep_and_oversized_latex_never_panics_and_falls_back() {
    let deep = "{".repeat(128) + "x" + &"}".repeat(128);
    assert!(matches!(parser::parse(&deep), Err(MathError::DepthLimit)));
    assert_eq!(to_unicode(&deep), deep);

    let deep_sqrt = r"\sqrt[".repeat(128) + "x" + &"]".repeat(128);
    assert!(matches!(parser::parse(&deep_sqrt), Err(MathError::DepthLimit)));
    assert_eq!(to_unicode(&deep_sqrt), deep_sqrt);

    let oversized = "x+".repeat(MAX_LATEX_BYTES);
    assert!(matches!(parser::parse(&oversized), Err(MathError::TooLarge)));
    assert!(to_html_equation(&oversized, false, false).is_none());

    for edge in ["", "   ", r"\frac", r"\frac{", r"\left(", r"\begin{pmatrix} a &", r"\sqrt[", r"中文_{测试}"] {
        let _ = to_unicode(edge);
        let _ = to_html_equation(edge, false, false);
    }
}
