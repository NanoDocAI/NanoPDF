use super::*;
use std::io::Write;
use zip::write::SimpleFileOptions;

fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in entries {
        writer.start_file(*name, SimpleFileOptions::default()).unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn archive_rejects_traversal_absolute_paths_and_payload_suffixes() {
    for name in ["../result.json", "/result.json", "a/../../result.json", "not-result.json"] {
        assert!(NanoDocClient::read_archive(&archive(&[(name, "{}")])).is_err(), "must reject {name}");
    }
}

#[test]
fn archive_rejects_symbolic_link_payload() {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer.add_symlink("result.json", "{}", SimpleFileOptions::default()).unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    assert!(NanoDocClient::read_archive(&bytes).is_err());
}

#[test]
fn archive_rejects_ambiguous_duplicate_result_payloads() {
    let bytes = archive(&[("a/result.json", "{}"), ("b/result.json", "{}")]);
    assert!(NanoDocClient::read_archive(&bytes).is_err());
}

#[test]
fn archive_accepts_one_nested_result_and_markdown() {
    let result = NanoDocClient::read_archive(&archive(&[("job/result.json", "{\"items\":[]}"), ("job/result.md", "test")])).unwrap();
    assert_eq!(result.markdown, "test");
    assert_eq!(result.result_json, Some(serde_json::json!({"items":[]})));
}

#[test]
fn archive_bounds_each_payload_and_total_expansion() {
    let json = archive(&[("result.json", "{\"items\":[]}")]);
    assert!(matches!(NanoDocClient::read_archive_with_limits(&json, 3, 8, 1024), Err(Error::Limit(_))));
    let markdown = archive(&[("a.md", "12345"), ("b.md", "67890")]);
    assert!(matches!(NanoDocClient::read_archive_with_limits(&markdown, 1024, 8, 1024), Err(Error::Limit(_))));
    let unused = archive(&[("image.png", "1234567890"), ("result.json", "{}")]);
    assert!(matches!(NanoDocClient::read_archive_with_limits(&unused, 1024, 1024, 8), Err(Error::Limit(_))));
}

#[test]
fn archive_bounds_entry_count_before_allocating_the_directory() {
    let mut bytes = archive(&[("result.json", "{}")]);
    let offset = bytes.windows(4).rposition(|part| part == b"PK\x05\x06").unwrap();
    for start in [offset + 8, offset + 10] {
        bytes[start..start + 2].copy_from_slice(&4097u16.to_le_bytes());
    }
    assert!(matches!(NanoDocClient::read_archive(&bytes), Err(Error::Limit(_))));
}

#[test]
fn archive_rejects_a_mismatched_directory_count_and_truncated_headers() {
    let original = archive(&[("a/result.json", "{}"), ("b/data.bin", "1")]);
    let mut forged = original.clone();
    let offset = forged.windows(4).rposition(|part| part == b"PK\x05\x06").unwrap();
    for start in [offset + 8, offset + 10] {
        forged[start..start + 2].copy_from_slice(&1u16.to_le_bytes());
    }
    assert!(NanoDocClient::read_archive(&forged).is_err());
    for length in 0..original.len() {
        assert!(NanoDocClient::read_archive(&original[..length]).is_err());
    }
}

#[test]
fn archive_accepts_multibyte_entry_names_at_windows_prefix_boundary() {
    // Regression test for zip 9.1.x Windows reserved-name validation slicing at byte 3 inside '环'.
    let bytes = archive(&[("21环球01-5-6/result.json", "{\"items\":[]}"), ("21环球01-5-6.md", "正文")]);
    let result = NanoDocClient::read_archive(&bytes).unwrap();
    assert_eq!(result.markdown, "正文");
    assert_eq!(result.result_json, Some(serde_json::json!({"items":[]})));
}
