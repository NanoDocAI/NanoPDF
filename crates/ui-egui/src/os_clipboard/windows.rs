//! One OpenClipboard/EmptyClipboard/CloseClipboard transaction, through safe wrappers.

use super::{WriteReport, windows_format};
use nanopdf_engine::clipboard::ClipboardPayload;

fn error(error: impl std::fmt::Display) -> arboard::Error {
    arboard::Error::Unknown { description: error.to_string() }
}

pub(super) fn write(copy: &ClipboardPayload) -> Result<WriteReport, arboard::Error> {
    // Prepare bytes before opening the clipboard. Windows owns each allocation after set.
    let wide = windows_format::text(&copy.plain_text);
    let unicode: Vec<u8> = wide.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let ansi = ansi_text(&wide);
    let html = copy.html.as_deref().map(windows_format::html);
    let _clipboard = clipboard_win::Clipboard::new_attempts(10).map_err(error)?;
    clipboard_win::empty().map_err(error)?;
    clipboard_win::raw::set_without_clear(clipboard_win::formats::CF_UNICODETEXT, &unicode).map_err(error)?;
    let mut failures = Vec::new();
    match ansi {
        Ok(bytes) => {
            if let Err(error) = clipboard_win::raw::set_without_clear(clipboard_win::formats::CF_TEXT, &bytes) {
                failures.push(("CF_TEXT", error.to_string()));
            }
        }
        Err(error) => failures.push(("CF_TEXT", error.to_string())),
    }
    for (name, data) in [
        ("HTML Format", html),
        ("Rich Text Format", copy.rtf.as_ref().map(|value| terminated(value))),
        ("text/tab-separated-values", copy.tsv.as_ref().map(|value| terminated(value))),
    ] {
        let Some(data) = data else { continue };
        match clipboard_win::register_format(name) {
            Some(format) => {
                if let Err(error) = clipboard_win::raw::set_without_clear(format.get(), &data) {
                    failures.push((name, error.to_string()));
                }
            }
            None => failures.push((name, "RegisterClipboardFormat failed".into())),
        }
    }
    Ok(WriteReport { failures })
}

fn terminated(value: &str) -> Vec<u8> {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

fn ansi_text(wide: &[u16]) -> winsafe::SysResult<Vec<u8>> {
    winsafe::WideCharToMultiByte(winsafe::co::CP::ACP, winsafe::co::WC::NoValue, wide, None, None).or_else(|error| {
        // Windows' optional UTF-8 system locale forbids lpDefaultChar. The safe
        // wrapper supplies that pointer, so confirm ACP is UTF-8 through the inverse
        // API before using UTF-8 bytes. Never mislabel UTF-8 on a legacy ANSI locale.
        let probe = "é中🙂";
        let utf8_acp = winsafe::MultiByteToWideChar(winsafe::co::CP::ACP, winsafe::co::MBC::NoValue, probe.as_bytes())
            .is_ok_and(|decoded| decoded.into_iter().eq(probe.encode_utf16()));
        if utf8_acp { Ok(String::from_utf16_lossy(wide).into_bytes()) } else { Err(error) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Explicit opt-in: these tests replace the real desktop clipboard.
    #[test]
    #[ignore = "requires an interactive Windows desktop; replaces the system clipboard"]
    fn system_api_reads_every_format_and_replacement_removes_old_formats() {
        let _turn = super::super::LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let copy = nanopdf_engine::clipboard::build(&[
            nanopdf_engine::clipboard::ClipboardFragment::Text("正文🙂".into()),
            nanopdf_engine::clipboard::ClipboardFragment::Table(vec![vec!["a".into(), String::new(), "line one\n中🙂\t\"two\"".into()]]),
        ])
        .unwrap()
        .payload;
        assert!(write(&copy).unwrap().failures.is_empty());
        {
            let _clipboard = clipboard_win::Clipboard::new_attempts(10).unwrap();
            let wide = windows_format::text(&copy.plain_text);
            for (format, expected) in [
                (clipboard_win::formats::CF_UNICODETEXT, wide.iter().flat_map(|unit| unit.to_le_bytes()).collect::<Vec<_>>()),
                (clipboard_win::formats::CF_TEXT, ansi_text(&wide).unwrap()),
            ] {
                let mut bytes = Vec::new();
                clipboard_win::raw::get_vec(format, &mut bytes).unwrap();
                assert_eq!(bytes.get(..expected.len()), Some(expected.as_slice()));
            }
            for (name, expected) in [
                ("HTML Format", windows_format::html(copy.html.as_ref().unwrap())),
                ("Rich Text Format", terminated(copy.rtf.as_ref().unwrap())),
                ("text/tab-separated-values", terminated(copy.tsv.as_ref().unwrap())),
            ] {
                let mut bytes = Vec::new();
                clipboard_win::raw::get_vec(clipboard_win::register_format(name).unwrap().get(), &mut bytes).unwrap();
                assert_eq!(bytes.get(..expected.len()), Some(expected.as_slice()));
            }
        }
        let plain = ClipboardPayload { plain_text: "FRESH".into(), html: None, rtf: None, tsv: None };
        write(&plain).unwrap();
        let _clipboard = clipboard_win::Clipboard::new_attempts(10).unwrap();
        assert_eq!(clipboard_win::get::<String, _>(clipboard_win::formats::Unicode).unwrap(), "FRESH");
        for name in ["HTML Format", "Rich Text Format", "text/tab-separated-values"] {
            assert!(!clipboard_win::is_format_avail(clipboard_win::register_format(name).unwrap().get()));
        }
    }
}
