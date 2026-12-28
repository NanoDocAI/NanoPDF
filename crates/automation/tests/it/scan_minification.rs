//! Viewer-quality minification through the public tool, without editing the document.

use nanopdf_automation::{Automation, Content};
use serde_json::json;

fn fixture(stencil: bool) -> Vec<u8> {
    let image: String = (0..256 * 256).map(|i| if i % 256 == 64 { "00" } else { "ff" }).collect();
    let image = if stencil { (0..256 * 32).map(|i| if i % 32 == 8 { "7f" } else { "ff" }).collect::<String>() } else { image };
    let sampling = if stencil { "/ImageMask true /BitsPerComponent 1" } else { "/ColorSpace /DeviceGray /BitsPerComponent 8" };
    let content = "q 128 0 0 128 0 0 cm /Im0 Do Q";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 128 128] /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >> stream\n{content}\nendstream", content.len()),
        format!(
            "<< /Type /XObject /Subtype /Image /Width 256 /Height 256 {sampling} /Filter /ASCIIHexDecode /Length {} >> stream\n{image}>\nendstream",
            image.len() + 1
        ),
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer << /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    bytes
}

fn rendered(auto: &mut Automation, args: serde_json::Value) -> Vec<u8> {
    let content = auto.call("page_render", &args).unwrap();
    let Content::Png { data, width, height } = &content[0] else { panic!("expected PNG") };
    assert_eq!((*width, *height), (128, 128));
    let mut reader = png::Decoder::new(std::io::Cursor::new(data)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert!(matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba));
    let channels = info.color_type.samples();
    pixels.truncate(info.buffer_size());
    pixels.chunks_exact(channels).flat_map(|px| [px[0], px[1], px[2], px.get(3).copied().unwrap_or(255)]).collect()
}

#[test]
fn page_render_can_preview_scan_smoothing_without_changing_output_or_document() {
    preview_scan(false);
}

#[test]
fn page_render_can_preview_stencil_smoothing_without_changing_output_or_document() {
    preview_scan(true);
}

fn preview_scan(stencil: bool) {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(stencil);
    std::fs::write(dir.path().join("scan.pdf"), &source).unwrap();
    let mut auto = Automation::new().with_root(dir.path()).unwrap();
    let opened = auto.call("doc_open", &json!({"path": "scan.pdf"})).unwrap();
    let Content::Json(info) = &opened[0] else { panic!("expected doc id") };
    let doc = info["doc"].as_u64().unwrap();
    let args = json!({"doc": doc, "page": 1, "dpi": 72});
    let before = rendered(&mut auto, args.clone());
    let smooth = rendered(&mut auto, json!({"doc": doc, "page": 1, "dpi": 72, "smooth_images": true}));
    let stroke = (64 * 128 + 32) * 4;
    assert_eq!(before[stroke], 255);
    assert!((64..=220).contains(&smooth[stroke]), "the half-pixel stroke was lost: {}", smooth[stroke]);
    assert_eq!(rendered(&mut auto, args), before, "preview policy leaked into the cached output renderer");
    assert_eq!(rendered(&mut auto, json!({"doc": doc, "page": 1, "dpi": 72, "smooth_images": false})), before);
    let inspected = auto.call("doc_list", &json!({})).unwrap();
    let Content::Json(info) = &inspected[0] else { panic!("expected doc info") };
    assert_eq!(info["documents"][0]["dirty"], false);
    assert_eq!(std::fs::read(dir.path().join("scan.pdf")).unwrap(), source);
    for incompatible in ["hide_text_block", "hide_added_text"] {
        let mut args = json!({"doc": doc, "page": 1, "smooth_images": true});
        args[incompatible] = json!(1);
        let error = auto.call("page_render", &args).unwrap_err().to_string();
        assert!(error.contains("cannot be combined"), "{error}");
    }
}
