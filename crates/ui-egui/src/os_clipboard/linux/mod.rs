//! A bundle is immutable for the lifetime of its owner. Replacing it replaces every target.

use super::WriteReport;
use nanopdf_engine::clipboard::ClipboardPayload;
use std::sync::Arc;

mod x11;

type Bundle = Vec<(&'static str, Arc<[u8]>)>;

pub(crate) enum Owner {
    X11 { _owner: x11::Owner },
    // wl-clipboard-rs serves on its own thread until compositor cancellation or process exit.
    // Dropping a window-side handle must not terminate that server before the app exits.
    Wayland,
}

fn bundle(copy: &ClipboardPayload) -> Bundle {
    let plain: Arc<[u8]> = Arc::from(copy.plain_text.as_bytes());
    let mut bundle = vec![
        ("text/plain;charset=utf-8", Arc::clone(&plain)),
        ("text/plain", Arc::clone(&plain)),
        ("UTF8_STRING", Arc::clone(&plain)),
        ("TEXT", plain),
    ];
    for (name, value) in [("text/html", &copy.html), ("text/rtf", &copy.rtf), ("text/tab-separated-values", &copy.tsv)] {
        if let Some(value) = value {
            bundle.push((name, Arc::from(value.as_bytes())));
        }
    }
    bundle
}

pub(super) fn write(owner: &mut Option<Owner>, copy: &ClipboardPayload) -> Result<WriteReport, String> {
    let data = bundle(copy);
    let next = publish(data.clone());
    match next {
        Ok(next) => {
            *owner = Some(next);
            Ok(WriteReport { failures: Vec::new() })
        }
        Err(reason) => {
            // A source/format-specific failure must still leave readable text. No rich
            // representation from a previous selection is kept in the fallback bundle.
            let plain: Bundle = data.into_iter().take(4).collect();
            *owner = Some(publish(plain)?);
            let failures = [("html", &copy.html), ("rtf", &copy.rtf), ("tsv", &copy.tsv)]
                .into_iter()
                .filter(|(_, value)| value.is_some())
                .map(|(name, _)| (name, reason.clone()))
                .collect();
            Ok(WriteReport { failures })
        }
    }
}

fn publish(data: Bundle) -> Result<Owner, String> {
    // Match arboard's backend preference for all other app clipboard operations. On
    // compositors without data-control, XWayland is the available clipboard bridge.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        match wayland(data.clone()) {
            Ok(()) => return Ok(Owner::Wayland),
            Err(error) if std::env::var_os("DISPLAY").is_some() => {
                log::debug!("Wayland clipboard unavailable; using X11 bridge: {error}");
            }
            Err(error) => return Err(error),
        }
    }
    x11::Owner::start(data).map(|owner| Owner::X11 { _owner: owner })
}

fn wayland(data: Bundle) -> Result<(), String> {
    use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};
    let sources = data
        .into_iter()
        .map(|(name, bytes)| MimeSource { source: Source::Bytes(bytes.as_ref().into()), mime_type: MimeType::Specific(name.into()) })
        .collect();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("clipboard-wayland".into())
        .spawn(move || {
            let result = nanopdf_engine::guard(|| {
                let mut options = Options::new();
                // Preparing in foreground mode avoids the library's unguarded spawned
                // thread. This worker owns the prepared source for its entire lifetime.
                options.foreground(true).omit_additional_text_mime_types(true);
                match options.prepare_copy_multi(sources) {
                    Ok(prepared) => {
                        if tx.send(Ok(())).is_ok() {
                            prepared.serve().map_err(|error| error.to_string())?;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error.to_string()));
                    }
                }
                Ok::<(), String>(())
            });
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => log::warn!("Wayland clipboard owner stopped: {error}"),
                Err(error) => log::warn!("Wayland clipboard owner failed: {error}"),
            }
        })
        .map_err(|error| error.to_string())?;
    rx.recv_timeout(std::time::Duration::from_secs(3)).map_err(|error| format!("Wayland clipboard owner did not start: {error}"))?
}

#[cfg(test)]
mod tests;
