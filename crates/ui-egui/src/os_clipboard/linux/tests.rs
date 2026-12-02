use super::*;
use std::time::{Duration, Instant};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{self, AtomEnum, ConnectionExt, EventMask, Property, Window},
    },
    rust_connection::RustConnection,
};

struct Reader {
    connection: RustConnection,
    window: Window,
}

impl Reader {
    fn new() -> Self {
        let (connection, screen) = x11rb::connect(None).unwrap();
        let root = connection.setup().roots.get(screen).unwrap().root;
        let window = connection.generate_id().unwrap();
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                0,
                &xproto::CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .unwrap()
            .check()
            .unwrap();
        Self { connection, window }
    }
    fn atom(&self, name: &str) -> u32 {
        self.connection.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom
    }
    fn event(&self) -> Event {
        let start = Instant::now();
        loop {
            if let Some(event) = self.connection.poll_for_event().unwrap() {
                return event;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "clipboard response timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn read(&self, target: &str) -> Option<Vec<u8>> {
        let property = self.atom("NANOPDF_TEST_RESULT");
        self.connection
            .convert_selection(self.window, self.atom("CLIPBOARD"), self.atom(target), property, x11rb::CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
        loop {
            if let Event::SelectionNotify(event) = self.event() {
                if event.property == x11rb::NONE {
                    return None;
                }
                break;
            }
        }
        let reply = self.connection.get_property(false, self.window, property, AtomEnum::ANY, 0, 8 * 1024 * 1024).unwrap().reply().unwrap();
        self.connection.delete_property(self.window, property).unwrap().check().unwrap();
        if reply.type_ != self.atom("INCR") {
            assert!(reply.value.len() <= 64 * 1024, "large data must use the INCR transfer path");
            return Some(reply.value);
        }
        let mut data = Vec::new();
        loop {
            if let Event::PropertyNotify(event) = self.event() {
                if event.atom != property || event.state != Property::NEW_VALUE {
                    continue;
                }
                let reply = self.connection.get_property(true, self.window, property, AtomEnum::ANY, 0, 8 * 1024 * 1024).unwrap().reply().unwrap();
                assert_eq!(reply.type_, self.atom(target));
                if reply.value.is_empty() {
                    break;
                }
                data.extend_from_slice(&reply.value);
                assert!(data.len() <= 8 * 1024 * 1024);
            }
        }
        Some(data)
    }
    fn owner(&self) -> Window {
        self.connection.get_selection_owner(self.atom("CLIPBOARD")).unwrap().reply().unwrap().owner
    }
}

fn selection() -> ClipboardPayload {
    use nanopdf_engine::clipboard::{ClipboardFragment, build};
    build(&[ClipboardFragment::Text("正文🙂".into()), ClipboardFragment::Table(vec![vec!["a".into(), "b".into()]])]).unwrap().payload
}

fn large_selection() -> ClipboardPayload {
    use nanopdf_engine::clipboard::{ClipboardFragment, build};
    build(&[ClipboardFragment::Text("大内容🙂\t".repeat(100_000))]).unwrap().payload
}

#[test]
fn mime_bundle_has_readable_plain_and_exactly_the_successful_rich_formats() {
    let copy = selection();
    let data = bundle(&copy);
    for (kind, expected) in [
        ("text/plain;charset=utf-8", copy.plain_text.as_str()),
        ("text/html", copy.html.as_deref().unwrap()),
        ("text/rtf", copy.rtf.as_deref().unwrap()),
        ("text/tab-separated-values", copy.tsv.as_deref().unwrap()),
    ] {
        assert_eq!(data.iter().find(|(name, _)| *name == kind).unwrap().1.as_ref(), expected.as_bytes());
    }
    let plain = ClipboardPayload { plain_text: "FRESH".into(), html: None, rtf: None, tsv: None };
    assert_eq!(bundle(&plain).len(), 4);
    assert!(bundle(&plain).iter().all(|(_, bytes)| bytes.as_ref() == b"FRESH"));
}

#[test]
#[ignore = "requires a dedicated X11 display; replaces its clipboard"]
fn x11_targets_readback_replacement_large_transfer_and_owner_lifetime() {
    let reader = Reader::new();
    let mut copy = selection();
    let mut initial_owner = None;
    assert!(write(&mut initial_owner, &copy).unwrap().failures.is_empty());
    std::thread::sleep(Duration::from_millis(100));
    for (name, expected) in bundle(&copy) {
        assert_eq!(reader.read(name).unwrap(), expected.as_ref());
    }
    assert_eq!(reader.read("text/rtf").unwrap(), copy.rtf.as_ref().unwrap().as_bytes());
    assert_eq!(reader.read("text/tab-separated-values").unwrap(), copy.tsv.as_ref().unwrap().as_bytes());
    let targets = reader.read("TARGETS").unwrap();
    let atoms: Vec<_> = targets.as_chunks::<4>().0.iter().map(|bytes| u32::from_ne_bytes(*bytes)).collect();
    for (name, _) in bundle(&copy) {
        assert!(atoms.contains(&reader.atom(name)));
    }
    assert!(reader.read("application/not-supported").is_none());
    // Goes well beyond the protocol's single-request size, including UTF-8 boundaries.
    copy = large_selection();
    let mut large_owner = None;
    assert!(write(&mut large_owner, &copy).unwrap().failures.is_empty());
    drop(initial_owner);
    assert_ne!(reader.owner(), x11rb::NONE);
    assert_eq!(reader.read("text/plain;charset=utf-8").unwrap(), copy.plain_text.as_bytes());
    assert_eq!(reader.read("text/html").unwrap(), copy.html.as_ref().unwrap().as_bytes());
    let plain = ClipboardPayload { plain_text: "FRESH".into(), html: None, rtf: None, tsv: None };
    let previous = reader.owner();
    let mut plain_owner = None;
    assert!(write(&mut plain_owner, &plain).unwrap().failures.is_empty());
    drop(large_owner);
    assert_ne!(reader.owner(), previous);
    assert_eq!(reader.read("text/plain;charset=utf-8").unwrap(), b"FRESH");
    for name in ["text/html", "text/rtf", "text/tab-separated-values"] {
        assert!(reader.read(name).is_none(), "{name}");
    }
    drop(plain_owner);
    let start = Instant::now();
    while reader.owner() != x11rb::NONE {
        assert!(start.elapsed() < Duration::from_secs(2), "dropped owner still serves the clipboard");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "requires a dedicated Wayland compositor with data-control; replaces its clipboard"]
fn wayland_mime_readback_replacement_and_large_transfer() {
    use std::io::Read;
    use wl_clipboard_rs::paste::{self, ClipboardType, MimeType, Seat};
    let read = |name| {
        let (pipe, _) = paste::get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Specific(name)).unwrap();
        let mut bytes = Vec::new();
        pipe.take(8 * 1024 * 1024).read_to_end(&mut bytes).unwrap();
        bytes
    };
    let mut copy = selection();
    let mut owner = None;
    assert!(write(&mut owner, &copy).unwrap().failures.is_empty());
    std::thread::sleep(Duration::from_millis(100));
    for (name, expected) in bundle(&copy) {
        assert_eq!(read(name), expected.as_ref());
    }
    assert_eq!(read("text/rtf"), copy.rtf.as_ref().unwrap().as_bytes());
    assert_eq!(read("text/tab-separated-values"), copy.tsv.as_ref().unwrap().as_bytes());
    copy = large_selection();
    assert!(write(&mut owner, &copy).unwrap().failures.is_empty());
    assert_eq!(read("text/plain;charset=utf-8"), copy.plain_text.as_bytes());
    let plain = ClipboardPayload { plain_text: "FRESH".into(), html: None, rtf: None, tsv: None };
    assert!(write(&mut owner, &plain).unwrap().failures.is_empty());
    assert_eq!(read("text/plain;charset=utf-8"), b"FRESH");
    let types = paste::get_mime_types(ClipboardType::Regular, Seat::Unspecified).unwrap();
    for name in ["text/html", "text/rtf", "text/tab-separated-values"] {
        assert!(!types.contains(name), "{name}");
    }
}

// Separate process: the owner thread must outlive a completed copy call, and the
// compositor must see its source disappear at process exit when no manager saves it.
#[test]
#[ignore = "helper for the dedicated Wayland process-lifetime test"]
fn wayland_owner_child() {
    if std::env::var_os("NANOPDF_CLIPBOARD_TEST_CHILD").is_none() {
        return;
    }
    use std::io::{Read, Write};
    let mut owner = None;
    assert!(write(&mut owner, &selection()).unwrap().failures.is_empty());
    println!("CLIPBOARD_READY");
    std::io::stdout().flush().unwrap();
    let mut stop = [0];
    std::io::stdin().read_exact(&mut stop).unwrap();
}

#[test]
#[ignore = "requires a dedicated Wayland compositor without a clipboard manager"]
fn wayland_source_survives_copy_and_disappears_after_process_exit_without_a_manager() {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        process::{Command, Stdio},
    };
    use wl_clipboard_rs::paste::{self, ClipboardType, MimeType, Seat};
    let module = module_path!().split_once("::").unwrap().1;
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", &format!("{module}::wayland_owner_child"), "--nocapture"])
        .env("NANOPDF_CLIPBOARD_TEST_CHILD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    loop {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0, "owner exited before publishing");
        if line.contains("CLIPBOARD_READY") {
            break;
        }
    }
    std::thread::sleep(Duration::from_millis(100));
    let (mut pipe, _) = paste::get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Specific("text/rtf")).unwrap();
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, selection().rtf.unwrap().as_bytes());
    child.stdin.take().unwrap().write_all(b"x").unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(3), "clipboard provider did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(paste::get_mime_types(ClipboardType::Regular, Seat::Unspecified).is_err());
}
