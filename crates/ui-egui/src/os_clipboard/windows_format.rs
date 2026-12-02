//! Wire encodings, kept independent of Win32 so byte offsets are tested on every host.

/// CF_HTML offsets count UTF-8 bytes from the beginning of the complete header.
pub(super) fn html(fragment: &str) -> Vec<u8> {
    const PREFIX: &str = "<html><head><meta charset=\"utf-8\"></head><body><!--StartFragment-->";
    const SUFFIX: &str = "<!--EndFragment--></body></html>";
    fn header(start: usize, end: usize, fragment_start: usize, fragment_end: usize) -> String {
        format!(
            "Version:1.0\r\nStartHTML:{start:010}\r\nEndHTML:{end:010}\r\nStartFragment:{fragment_start:010}\r\nEndFragment:{fragment_end:010}\r\n"
        )
    }
    // Payload generation caps a representation at 8 MiB, far below ten decimal digits.
    let start = header(0, 0, 0, 0).len();
    let fragment_start = start.saturating_add(PREFIX.len());
    let fragment_end = fragment_start.saturating_add(fragment.len());
    let end = fragment_end.saturating_add(SUFFIX.len());
    let mut data = header(start, end, fragment_start, fragment_end).into_bytes();
    data.extend_from_slice(PREFIX.as_bytes());
    data.extend_from_slice(fragment.as_bytes());
    data.extend_from_slice(SUFFIX.as_bytes());
    data.push(0);
    data
}

/// Windows text uses CRLF and a terminating UTF-16 NUL (including for empty text).
pub(super) fn text(value: &str) -> Vec<u16> {
    let mut result = Vec::new();
    let mut previous = None;
    for ch in value.chars() {
        if ch == '\n' && previous != Some('\r') {
            result.push(u16::from(b'\r'));
        }
        let mut units = [0; 2];
        result.extend_from_slice(ch.encode_utf16(&mut units));
        previous = Some(ch);
    }
    result.push(0);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_offsets_enclose_exact_unicode_fragment_and_exclude_nul() {
        let fragment = "<p>中文🙂</p><table><tr><td>é</td></tr></table>";
        let data = html(fragment);
        let value = std::str::from_utf8(&data).unwrap();
        let offset = |name| value.lines().find_map(|line| line.strip_prefix(name)).unwrap().parse::<usize>().unwrap();
        let start = offset("StartHTML:");
        let end = offset("EndHTML:");
        assert_eq!(data.get(offset("StartFragment:")..offset("EndFragment:")), Some(fragment.as_bytes()));
        assert!(value.get(start..end).unwrap().starts_with("<html>"));
        assert!(value.get(start..end).unwrap().ends_with("</html>"));
        assert_eq!(end, data.len() - 1);
        assert_eq!(data.last(), Some(&0));
    }

    #[test]
    fn windows_text_terminates_and_normalizes_newlines_without_doubling_cr() {
        assert_eq!(String::from_utf16(&text("正文🙂\na\r\nb\t1")).unwrap(), "正文🙂\r\na\r\nb\t1\0");
        assert_eq!(text(""), vec![0]);
    }
}
