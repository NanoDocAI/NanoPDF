//! The one way to the operating system's clipboard.
//!
//! The system clipboard is a single process-wide resource: on Windows, two threads that
//! open it at once can corrupt the heap. Every access goes through [`with`], which holds a
//! lock across the whole open, use and close, so parallel callers (test threads, workers)
//! take turns instead of racing.

use std::sync::{Mutex, PoisonError};

static LOCK: Mutex<()> = Mutex::new(());

/// Opens the system clipboard, runs `f` on it and closes it, with no other thread inside.
pub(crate) fn with<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, arboard::Error> {
    let _turn = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    // Declared after the guard, so it's closed before the lock is released.
    let mut clipboard = arboard::Clipboard::new()?;
    f(&mut clipboard)
}

/// Nonempty text supersedes the app's cached image, even if another clipboard format also exists.
pub(crate) fn has_text() -> bool {
    with(|cb| cb.get_text()).is_ok_and(|text| !text.is_empty())
}

/// Format-specific write failures, including formats a backend cannot publish yet.
pub(crate) struct WriteReport {
    pub(crate) failures: Vec<(&'static str, String)>,
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(any(windows, test))]
mod windows_format;

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) type Owner = linux::Owner;
#[cfg(not(all(unix, not(target_os = "macos"))))]
pub(crate) type Owner = arboard::Clipboard;

/// Replace clipboard contents once with successful representations of this selection.
/// The owner remains alive on Linux, including when this payload has only plain text.
pub(crate) fn set_payload(owner: &mut Option<Owner>, copy: &nanopdf_engine::clipboard::ClipboardPayload) -> Result<WriteReport, arboard::Error> {
    let _turn = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    #[cfg(target_os = "macos")]
    {
        let _ = owner;
        guarded_write(|| macos::write(&objc2_app_kit::NSPasteboard::generalPasteboard(), copy))
    }
    #[cfg(windows)]
    {
        let _ = owner;
        windows::write(copy)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::write(owner, copy).map_err(|description| arboard::Error::Unknown { description })
    }
    #[cfg(not(any(unix, windows)))]
    {
        use nanopdf_engine::clipboard::ClipboardFormat;
        let clipboard = match owner {
            Some(clipboard) => clipboard,
            None => owner.insert(arboard::Clipboard::new()?),
        };
        let mut failures = Vec::new();
        if let Some(html) = &copy.html {
            if let Err(error) = clipboard.set_html(html, Some(&copy.plain_text)) {
                clipboard.set_text(&copy.plain_text)?;
                failures.push((ClipboardFormat::Html.name(), error.to_string()));
            }
        } else {
            clipboard.set_text(&copy.plain_text)?;
        }
        for (format, present) in [(ClipboardFormat::Rtf, copy.rtf.is_some()), (ClipboardFormat::Tsv, copy.tsv.is_some())] {
            if present {
                failures.push((format.name(), "this platform's clipboard backend does not yet publish this format".into()));
            }
        }
        Ok(WriteReport { failures })
    }
}

// objc2's non-null AppKit accessor panics when the pasteboard service is unavailable
// (for example in a restricted desktop session). Keep that platform failure local.
#[cfg(target_os = "macos")]
fn guarded_write(write: impl FnOnce() -> Result<WriteReport, arboard::Error>) -> Result<WriteReport, arboard::Error> {
    nanopdf_engine::guard(write).unwrap_or(Err(arboard::Error::ClipboardNotSupported))
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn unavailable_platform_service_returns_an_error_instead_of_escaping_a_panic() {
    assert!(guarded_write(|| panic!("synthetic unavailable pasteboard service")).is_err());
}

#[cfg(target_os = "macos")]
mod macos {
    use super::WriteReport;
    use nanopdf_engine::clipboard::{ClipboardFormat, ClipboardPayload};
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString};

    fn html_document(fragment: &str) -> String {
        format!("<html><head><meta charset=\"utf-8\"></head><body>{fragment}</body></html>")
    }

    pub(super) fn write(board: &NSPasteboard, copy: &ClipboardPayload) -> Result<WriteReport, arboard::Error> {
        // Prepare a single item before replacing clipboard contents. A failed rich format
        // cannot abort the plain-text representation or retain an old selection's type.
        let item = NSPasteboardItem::new();
        if !item.setString_forType(&NSString::from_str(&copy.plain_text), &NSString::from_str("public.utf8-plain-text")) {
            return Err(arboard::Error::ConversionFailure);
        }
        let html = copy.html.as_deref().map(html_document);
        let mut failures = Vec::new();
        for (format, kind, value) in [
            (ClipboardFormat::Html, "public.html", html.as_deref()),
            (ClipboardFormat::Rtf, "public.rtf", copy.rtf.as_deref()),
            (ClipboardFormat::Tsv, "public.utf8-tab-separated-values-text", copy.tsv.as_deref()),
        ] {
            if let Some(value) = value
                && !item.setString_forType(&NSString::from_str(value), &NSString::from_str(kind))
            {
                failures.push((format.name(), "the pasteboard rejected this representation".into()));
            }
        }
        let writer: &ProtocolObject<dyn NSPasteboardWriting> = ProtocolObject::from_ref(&*item);
        let items = NSArray::from_slice(&[writer]);
        board.clearContents();
        if board.writeObjects(&items) { Ok(WriteReport { failures }) } else { Err(arboard::Error::ClipboardNotSupported) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn rich_selection_formats_are_written_together_to_a_private_pasteboard() {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let copy =
                nanopdf_engine::clipboard::build(&[nanopdf_engine::clipboard::ClipboardFragment::Table(vec![vec!["a".into()]])]).unwrap().payload;
            write(&board, &copy).unwrap();
            let expected_html = copy.html.as_deref().map(html_document);
            for (kind, expected) in [
                ("public.utf8-plain-text", Some(copy.plain_text.as_str())),
                ("public.html", expected_html.as_deref()),
                ("public.rtf", copy.rtf.as_deref()),
                ("public.utf8-tab-separated-values-text", copy.tsv.as_deref()),
            ] {
                assert_eq!(board.stringForType(&NSString::from_str(kind)).unwrap().to_string(), expected.unwrap());
            }
        }

        #[test]
        fn repeated_copy_removes_omitted_formats_and_old_selection() {
            use nanopdf_engine::clipboard::{ClipboardFragment, build};
            let board = NSPasteboard::pasteboardWithUniqueName();
            let old = build(&[ClipboardFragment::Table(vec![vec!["OLD".into()]])]).unwrap();
            write(&board, &old.payload).unwrap();
            let next = build(&[ClipboardFragment::Table(vec![vec!["FRESH".into(); 64]])]).unwrap();
            assert!(next.payload.rtf.is_none());
            assert!(write(&board, &next.payload).unwrap().failures.is_empty());
            assert!(board.stringForType(&NSString::from_str("public.rtf")).is_none());
            for kind in ["public.utf8-plain-text", "public.html", "public.utf8-tab-separated-values-text"] {
                let value = board.stringForType(&NSString::from_str(kind)).unwrap().to_string();
                assert!(value.contains("FRESH") && !value.contains("OLD"));
            }
            let plain = ClipboardPayload { plain_text: "BODY".into(), html: None, rtf: None, tsv: None };
            write(&board, &plain).unwrap();
            for kind in ["public.html", "public.rtf", "public.utf8-tab-separated-values-text"] {
                assert!(board.stringForType(&NSString::from_str(kind)).is_none(), "{kind}");
            }
            assert_eq!(board.stringForType(&NSString::from_str("public.utf8-plain-text")).unwrap().to_string(), "BODY");
        }
    }
}

/// The system clipboard as image paste sees it; text takes precedence over a cached image.
pub(crate) fn for_image_paste() -> Option<crate::create_ui::Clip> {
    if has_text() { Some(crate::create_ui::Clip::Text(String::new())) } else { crate::create_ui::read_clipboard() }
}
