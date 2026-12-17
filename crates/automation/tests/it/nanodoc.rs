//! Public-tool end-to-end coverage, with an original PDF and a loopback-only gateway.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nanopdf_automation::{Automation, Content};
use nanopdf_engine::nanodoc::NanoDocSettings;
use serde_json::{Value, json};

const TEST_KEY: &str = "oat_loopback-not-a-credential";

fn call(a: &mut Automation, tool: &str, args: Value) -> Value {
    a.call(tool, &args)
        .unwrap()
        .into_iter()
        .find_map(|c| match c {
            Content::Json(v) => Some(v),
            _ => None,
        })
        .unwrap()
}

fn fixture() -> Vec<u8> {
    let mut session = nanopdf_engine::Session::new();
    let bytes = session.create_blank(400.0, 300.0, 2).unwrap();
    let id = session.open("original.pdf", None, bytes, None).unwrap();
    session
        .apply(
            id,
            nanopdf_engine::Edit::AddText {
                page: 0,
                text: nanopdf_engine::AddedText { text: "Native text".into(), rect: [20.0, 60.0, 240.0, 100.0], size: 18.0, ..Default::default() },
            },
        )
        .unwrap();
    session.save_bytes(id).unwrap().as_ref().clone()
}

fn geometry() -> Value {
    let mut cells = serde_json::Map::new();
    for (row, col, word, x, y) in [(0, 0, "Name", 10, 10), (0, 1, "Qty", 110, 10), (1, 0, "Apple", 10, 40), (1, 1, "12", 110, 40)] {
        let chars: Vec<_> = word.chars().enumerate().map(|(i, ch)| json!({"text":ch.to_string(),"box":[x+i*8,y,x+(i+1)*8,y+12]})).collect();
        cells.insert(format!("{row}-{col}"), json!({"box":[x,y,x+80,y+20],"lines":[{"page":1,"text":word,"chars":chars}]}));
    }
    json!({"page_info":{"1":{"rotation":0}},"items":[{
        "type":"table","locations":[{"page":1,"box":[0,0,200,70]}],"table_body":"UNSELECTED PAYLOAD MUST NOT APPEAR","cells":cells
    }]})
}

#[test]
fn nanodoc_parse_reports_classified_result_failures_and_retains_native_selection() {
    let mut nested = json!(null);
    for _ in 0..66 {
        nested = json!({"child":nested});
    }
    for (result, category) in [
        (json!({"locations":[{"page":1,"rotation":90}]}), "NanoDoc data error:"),
        (nested, "NanoDoc quantity or structure limit exceeded:"),
        (json!(vec![0; 500_001]), "NanoDoc computation limit exceeded:"),
    ] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
        let gateway = Gateway::new(result);
        let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
        let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
        let error = a.call("nanodoc_parse", &json!({"doc":doc,"accept_upload":true})).unwrap_err().to_string();
        assert!(error.contains(category), "{error}");
        assert_eq!(call(&mut a, "nanodoc_status", json!({"doc":doc}))["mode"], "native");
    }
}

#[test]
fn nanodoc_lazy_tables_load_beyond_copy_capacity_and_report_errors_only_on_copy() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let payload = format!("|{}|\n", vec!["x"; 40].join("|")).repeat(512);
    let gateway = Gateway::new(json!({"items":[
        {"type":"table","table_body":payload,"locations":[{"page":1,"box":[0,0,100,100]},{"page":2,"box":[0,0,100,100]}]},
        {"type":"table","cells":{"0-0":{"text":"first"},"4095-4095":{"text":"far corner"}},"locations":[{"page":1,"box":[100,100,200,200]}]},
        {"type":"paragraph","text":"Still readable","locations":[{"page":1,"box":[0,200,100,220]}]}
    ]}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    let status = call(&mut a, "nanodoc_status", json!({"doc":doc}));
    assert_eq!(status["mode"], "nanodoc");
    assert_eq!(status["tables"], 3);
    assert!(status["retained_bytes"].as_u64().unwrap() < 200_000);
    for element in [1, 3] {
        let copy = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":element}));
        if element == 1 {
            assert_eq!(copy["tsv"].as_str().unwrap().lines().count(), 512);
        } else {
            assert_eq!(copy["plain_text"], "Still readable");
        }
    }
    for (tool, args) in [("nanodoc_copy_element", json!({"doc":doc,"element":2})), ("nanodoc_copy_table", json!({"doc":doc,"table":3}))] {
        let error = a.call(tool, &args).unwrap_err().to_string();
        assert!(error.contains("32768 cells"), "{error}");
        assert_eq!(call(&mut a, "nanodoc_status", json!({"doc":doc})), status);
    }
    let native = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1,"from":1,"to":6}));
    assert_eq!(native["plain_text"], "Native");
    assert!(matches!(a.call("page_render", &json!({"doc":doc,"page":1,"dpi":36})).unwrap().first(), Some(Content::Png { .. })));
}

#[test]
fn nanodoc_page_render_can_turn_a_page_upright_without_editing_the_pdf() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(json!({"page_info":{"1":{"rotation":90},"2":{"rotation":0}}}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    let before = call(&mut a, "doc_info", json!({"doc":doc}));
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    assert_eq!(
        call(&mut a, "nanodoc_status", json!({"doc":doc}))["view_rotations"],
        json!([
            {"page":1,"clockwise_degrees":270.0},{"page":2,"clockwise_degrees":0.0}
        ])
    );
    let image = a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72,"nanodoc_upright":true})).unwrap();
    assert!(matches!(image.first(), Some(Content::Png { width: 300, height: 400, .. })), "{image:?}");
    let unchanged = a.call("page_render", &json!({"doc":doc,"page":2,"dpi":72,"nanodoc_upright":true})).unwrap();
    assert!(matches!(unchanged.first(), Some(Content::Png { width: 400, height: 300, .. })));
    assert_eq!(call(&mut a, "doc_info", json!({"doc":doc})), before);
    let native = a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72})).unwrap();
    assert!(matches!(native.first(), Some(Content::Png { width: 400, height: 300, .. })));
    call(&mut a, "page_rotate", json!({"doc":doc,"pages":[2],"degrees":90}));
    let stale = a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72,"nanodoc_upright":true})).unwrap();
    assert_eq!(stale, native, "a document edit invalidates orientation with the rest of the result");
}

#[test]
fn nanodoc_page_render_honors_a_fractional_rotation() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(json!({"page_info":{"1":{"rotation":13.25}}}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    let before = call(&mut a, "doc_info", json!({"doc":doc}));
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    assert_eq!(
        call(&mut a, "nanodoc_status", json!({"doc":doc}))["view_rotations"],
        json!([
            {"page":1,"clockwise_degrees":346.75}
        ])
    );
    let content = a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72,"nanodoc_upright":true})).unwrap();
    let Some(Content::Png { data, width, height }) = content.first() else { panic!("missing page image") };
    assert_eq!((*width, *height), (400, 300), "fractional deskew retains the paper dimensions");
    let image = image::load_from_memory(data).unwrap().to_rgba8();
    assert_eq!(image.get_pixel(0, 0).0, [255; 4], "uncovered corners remain white paper");
    assert_eq!(image.get_pixel(*width / 2, *height / 2)[3], 255);
    assert_eq!(call(&mut a, "doc_info", json!({"doc":doc})), before);
}

struct Gateway {
    settings: NanoDocSettings,
    requests: mpsc::Receiver<Vec<u8>>,
    stop: mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Gateway {
    fn new(result: Value) -> Self {
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
        archive.write_all(result.to_string().as_bytes()).unwrap();
        let archive = archive.finish().unwrap().into_inner();
        Self::with_replies(vec![json!({"job_id":7,"status":"completed"}).to_string().into_bytes(), archive])
    }

    fn with_replies(replies: Vec<Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base_url = format!("http://{}/nanodoc", listener.local_addr().unwrap());
        let (send, requests) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for reply in replies {
                let deadline = Instant::now() + Duration::from_secs(8);
                let mut socket = loop {
                    if stopped.try_recv().is_ok() || Instant::now() >= deadline {
                        return;
                    }
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                        Err(_) => return,
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                send.send(request(&mut socket)).unwrap();
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len()).unwrap();
                socket.write_all(&reply).unwrap();
            }
        });
        Self { settings: NanoDocSettings { base_url, access_token: TEST_KEY.into() }, requests, stop, thread: Some(thread) }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn request(socket: &mut TcpStream) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let mut buffer = [0; 4096];
        let len = socket.read(&mut buffer).unwrap();
        if len == 0 {
            break;
        }
        out.extend_from_slice(&buffer[..len]);
        assert!(out.len() < 2 * 1024 * 1024);
        if let Some(end) = out.windows(4).position(|b| b == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&out[..end]).to_lowercase();
            let length = headers.lines().find_map(|s| s.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
            if out.len() >= end + 4 + length {
                break;
            }
        }
    }
    out
}

fn assert_selected_table_rtf(rtf: &str, expected: &str) {
    assert!(rtf.starts_with("{\\rtf1"));
    assert_eq!(rtf.matches("\\trowd").count(), expected.split('\n').count(), "RTF keeps only selected rows");
    assert_eq!(
        rtf.matches("\\cell ").count(),
        expected.split('\n').map(|row| row.split('\t').count()).sum::<usize>(),
        "RTF keeps only selected cells"
    );
}

fn assert_selected_table_copy(result: &Value, expected: &str) {
    assert_eq!(result["scope"], "whole_element");
    assert_eq!(result["plain_text"], expected);
    assert_eq!(result["text"], expected);
    assert_eq!(result["tsv"], expected);
    let rows: Vec<Vec<_>> = expected.split('\n').map(|row| row.split('\t').map(str::to_owned).collect()).collect();
    let html = result["html"].as_str().unwrap();
    assert_eq!(nanodoc_client::selection::table_rows(html), rows);
    assert!(html.contains("table-layout:fixed"));
    assert_selected_table_rtf(result["rtf"].as_str().unwrap(), expected);
    assert_eq!(result["markup"], result["html"]);
    assert!(result.get("html").is_some(), "table selections expose rich HTML and plain TSV");
}

#[test]
fn native_selection_exposes_all_formats_and_whole_document_snapshot() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let mut a = Automation::new().with_root(root.path()).unwrap();
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    let selected = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1,"from":1,"to":6}));
    assert_eq!(selected["plain_text"], "Native");
    assert_eq!(selected["text"], selected["plain_text"]);
    assert_eq!(selected["tsv"], "Native");
    assert!(selected["html"].as_str().unwrap().contains(">Native</p>"));
    assert!(selected["rtf"].as_str().unwrap().contains("\\pard Native"));
    assert_eq!(selected["diagnostics"], json!([]));
    let all = call(&mut a, "nanodoc_select", json!({"doc":doc,"all_pages":true}));
    assert_eq!(all["plain_text"], "Native text");
    assert_eq!(all["scope"], "whole_document");
    for args in [json!({"doc":doc}), json!({"doc":doc,"all_pages":true,"page":1}), json!({"doc":doc,"all_pages":true,"from":1,"to":3})] {
        assert!(a.call("nanodoc_select", &args).is_err());
    }
    let empty = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":2}));
    assert_eq!(empty["text"], "");
}

#[test]
fn cross_page_copy_excludes_running_matter_but_keeps_single_page_and_body_text() {
    let root = tempfile::tempdir().unwrap();
    let mut session = nanopdf_engine::Session::new();
    let bytes = session.create_blank(400.0, 600.0, 3).unwrap();
    let id = session.open("running.pdf", None, bytes, None).unwrap();
    for page in 0..3 {
        for (value, y) in [
            ("Report".to_owned(), 15.0),
            (format!("Body {}", page + 1), 150.0),
            ("Confidential".to_owned(), 550.0),
            (format!("- {} -", page + 1), 575.0),
        ] {
            session
                .apply(
                    id,
                    nanopdf_engine::Edit::AddText {
                        page,
                        text: nanopdf_engine::AddedText {
                            text: value,
                            rect: [30.0, 600.0 - y - 16.0, 350.0, 600.0 - y],
                            size: 12.0,
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
        }
    }
    std::fs::write(root.path().join("input.pdf"), session.save_bytes(id).unwrap().as_ref()).unwrap();
    // The enhanced page has differently named, explicitly classified running matter.
    let mut items = Vec::new();
    for (kind, word, y) in
        [("page_header", "Service heading", 15), ("paragraph", "Body 2", 150), ("page_footer", "Service footer", 550), ("page_number", "ii", 575)]
    {
        items.push(json!({"type":kind,"locations":[{"page":2,"box":[30,y,350,y+16]}],
            "lines":[{"text":word,"chars":word.chars().enumerate().map(|(i,ch)|
                json!({"text":ch.to_string(),"box":[30+i*7,y,37+i*7,y+12]})).collect::<Vec<_>>()}]}));
    }
    let gateway = Gateway::new(json!({"items":items}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    for enhanced in [false, true] {
        if enhanced {
            call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
        }
        let single = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1}));
        assert!(single["text"].as_str().unwrap().contains("Report"));
        let all = call(&mut a, "nanodoc_select", json!({"doc":doc,"all_pages":true}));
        assert_eq!(all["plain_text"], "Body 1\nBody 2\nBody 3");
        for (fp, f, tp, t) in [(1, 9, 3, 10), (3, 10, 1, 9)] {
            let copy = call(&mut a, "nanodoc_select", json!({"doc":doc,"from_page":fp,"from":f,"to_page":tp,"to":t}));
            assert_eq!(copy["plain_text"], "dy 1\nBody 2\nBody");
            for format in ["html", "rtf", "tsv", "markup"] {
                let value = copy[format].as_str().unwrap();
                for excluded in ["Report", "Confidential", "Service heading", "Service footer"] {
                    assert!(!value.contains(excluded), "{format}: {value}");
                }
            }
        }
    }
}

#[test]
fn whole_table_rtf_failure_keeps_other_formats_and_reports_reason() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let cells = (0..64).map(|i| format!("<td>C{i}</td>")).collect::<String>();
    let gateway = Gateway::new(json!({"items":[{"type":"table","locations":[{"page":1,"box":[10,10,300,70]}],
        "table_body":format!("<table><tr>{cells}</tr></table>")}]}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    let copy = call(&mut a, "nanodoc_copy_table", json!({"doc":doc,"table":1}));
    assert_eq!(copy["plain_text"].as_str().unwrap().split('\t').count(), 64);
    assert!(copy["html"].is_string());
    assert!(copy["tsv"].is_string());
    assert!(copy["rtf"].is_null());
    assert_eq!(copy["diagnostics"][0]["format"], "rtf");
    assert!(copy["diagnostics"][0]["reason"].as_str().unwrap().contains("63"));
}

#[test]
fn nanodoc_html_only_tables_keep_native_selection_and_whole_copy() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(json!({"items":[{
        "type":"table", "locations":[{"page":1,"box":[10,10,200,70]}],
        "table_body":"<table><tr><td>Name</td><td>Qty</td></tr><tr><td>Apple</td><td>12</td></tr></table>"
    }]}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].as_u64().unwrap();
    let native = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1}));
    let status = call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    assert_eq!(status["table_regions"][0]["can_copy_whole"], true);
    let selected = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1}));
    assert_eq!(selected, native, "HTML-only service data must not replace native selection geometry");
    let copied = call(&mut a, "nanodoc_copy_table", json!({"doc":doc,"table":1}));
    assert_eq!(copied["plain_text"], "Name\tQty\nApple\t12");
    assert_eq!(copied["text"], copied["plain_text"]);
    assert_eq!(copied["tsv"], copied["plain_text"]);
    assert_eq!(copied["markup"], copied["html"]);
    assert_eq!(copied["scope"], "whole_table");
    assert!(a.call("nanodoc_copy_table", &json!({"doc":doc,"table":0})).is_err());
    assert!(a.call("nanodoc_copy_table", &json!({"doc":doc,"table":2})).is_err());
    a = a.with_nanodoc_settings(NanoDocSettings::default());
    assert!(a.call("nanodoc_copy_table", &json!({"doc":doc,"table":1})).is_err());
    assert_eq!(call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1})), native);
}

#[test]
fn nanodoc_tools_invalidate_results_after_edit_or_key_clear_and_keep_fallback_on_bad_geometry() {
    for change in ["edit", "clear_key", "bad_geometry"] {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
        let gateway = Gateway::new(if change == "bad_geometry" { json!({"items":[]}) } else { geometry() });
        let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
        let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].as_u64().unwrap();
        let parsed = a.call("nanodoc_parse", &json!({"doc":doc,"accept_upload":true}));
        if change == "bad_geometry" {
            assert!(parsed.is_err());
        } else {
            assert!(parsed.is_ok());
        }
        match change {
            "edit" => {
                call(&mut a, "page_rotate", json!({"doc":doc,"pages":[1],"degrees":90}));
            }
            "clear_key" => {
                a = a.with_nanodoc_settings(NanoDocSettings::default());
            }
            _ => {}
        }
        let status = call(&mut a, "nanodoc_status", json!({"doc":doc}));
        assert_eq!(status["mode"], "native");
        assert_eq!(status["retained_bytes"], 0);
        assert_eq!(call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1}))["text"], "Native text");
        assert!(a.call("nanodoc_select", &json!({"doc":doc,"page":0})).is_err());
        assert!(a.call("nanodoc_select", &json!({"doc":doc,"page":1,"from":1})).is_err());
    }
}

#[test]
fn account_status_does_not_replace_explicit_headless_host_credentials_when_parsing() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(geometry());
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    assert_eq!(call(&mut a, "nanodoc_account", json!({"action":"status"}))["signed_in"], false);
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    assert_eq!(call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}))["mode"], "nanodoc");
}

#[test]
fn nanodoc_cache_tools_reuse_reopened_and_restarted_files_and_confine_cache_paths() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let bytes = fixture();
    std::fs::write(root.path().join("original.pdf"), &bytes).unwrap();
    std::fs::write(root.path().join("renamed.pdf"), &bytes).unwrap();
    let gateway = Gateway::new(geometry());
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"original.pdf"}))["doc"].clone();
    let before = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1}));
    assert_eq!(call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}))["result_source"], "uploaded");
    call(&mut a, "doc_close", json!({"doc":doc}));
    let doc = call(&mut a, "doc_open", json!({"path":"renamed.pdf"}))["doc"].clone();
    assert_eq!(call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}))["result_source"], "cache");
    assert_selected_table_copy(&call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":1})), "Name\tQty\nApple\t12");
    let rendered = a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72})).unwrap();
    assert!(rendered.iter().any(|content| matches!(content, Content::Png { .. })));
    let mut restarted = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut restarted, "doc_open", json!({"path":"original.pdf"}))["doc"].clone();
    assert_eq!(call(&mut restarted, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}))["result_source"], "cache");
    let status = call(&mut restarted, "nanodoc_cache", json!({"action":"status"}));
    assert_eq!(status["results"], 1);
    assert_eq!(status["task_receipts"], 1);
    let path = outside.path().join("forbidden-cache");
    assert!(restarted.call("nanodoc_cache", &json!({"action":"configure","path":path})).is_err());
    assert!(!path.exists());
    assert!(restarted.call("nanodoc_cache", &json!({"action":"status","path":"ignored"})).is_err());
    let cleared = call(&mut restarted, "nanodoc_cache", json!({"action":"clear"}));
    assert_eq!(cleared["results"], 0);
    assert_eq!(cleared["task_receipts"], 0);
    call(&mut restarted, "nanodoc_clear", json!({"doc":doc}));
    assert_eq!(call(&mut restarted, "nanodoc_select", json!({"doc":doc,"page":1})), before);
    let requests: Vec<_> = gateway.requests.try_iter().collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests.iter().filter(|request| request.starts_with(b"POST ")).count(), 1);
}

#[test]
fn nanodoc_tools_reparse_rejected_and_legacy_cached_results_without_force() {
    for seed_cache in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let bytes = fixture();
        std::fs::write(root.path().join("input.pdf"), &bytes).unwrap();
        let archive = |value: Value| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(value.to_string().as_bytes()).unwrap();
            zip.finish().unwrap().into_inner()
        };
        let completed = json!({"job_id":7,"status":"completed"}).to_string().into_bytes();
        let gateway = Gateway::with_replies(vec![completed.clone(), archive(json!({"items":[]})), completed, archive(geometry())]);
        if seed_cache {
            let client = nanodoc_client::NanoDocClient::new(&gateway.settings.base_url, TEST_KEY).unwrap();
            let cache = nanodoc_client::NanoDocCache::persistent(root.path().join(".nanodoc-cache"));
            cache
                .parse(&client, std::sync::Arc::new(bytes.clone()), "input.pdf", &nanodoc_client::NanoDocCache::credential_scope(TEST_KEY), false)
                .unwrap();
        }
        let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
        let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
        if !seed_cache {
            assert!(a.call("nanodoc_parse", &json!({"doc":doc,"accept_upload":true})).is_err());
            let status = call(&mut a, "nanodoc_cache", json!({"action":"status"}));
            assert_eq!(status["results"], 0);
            assert_eq!(status["task_receipts"], 0);
            drop(a);
            a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
        }
        let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
        let recovered = call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
        assert_eq!(recovered["result_source"], "uploaded");
        assert_eq!(recovered["mode"], "nanodoc");
        assert_selected_table_copy(&call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":1})), "Name\tQty\nApple\t12");
        assert!(matches!(a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72})).unwrap().first(), Some(Content::Png { .. })));
        assert_eq!(call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}))["result_source"], "cache");
        assert_eq!(std::fs::read(root.path().join("input.pdf")).unwrap(), bytes);
        assert_eq!(gateway.requests.try_iter().filter(|request| request.starts_with(b"POST ")).count(), 2);
    }
}

#[test]
fn native_numbered_table_selection_keeps_each_number_with_its_row() {
    let root = tempfile::tempdir().unwrap();
    let mut session = nanopdf_engine::Session::new();
    let bytes = session.create_blank(300.0, 400.0, 1).unwrap();
    let id = session.open("numbered.pdf", None, bytes, None).unwrap();
    for column in 0..2 {
        for number in 14..=22 {
            let text = if column == 0 { number.to_string() } else { format!("Bank{number}") };
            let x = if column == 0 { 40.0 } else { 170.0 };
            let y = 330.0 - (number - 14) as f64 * 20.0;
            session
                .apply(
                    id,
                    nanopdf_engine::Edit::AddText {
                        page: 0,
                        text: nanopdf_engine::AddedText { text, rect: [x, y, x + 100.0, y + 14.0], size: 12.0, ..Default::default() },
                    },
                )
                .unwrap();
        }
    }
    let bytes = session.save_bytes(id).unwrap();
    std::fs::write(root.path().join("numbered.pdf"), bytes.as_ref()).unwrap();
    let mut renderer = nanopdf_render::PageRenderer::new(bytes, Default::default());
    let text = renderer
        .render(nanopdf_render::RenderRequest { page: 0, kind: nanopdf_render::RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false })
        .text
        .unwrap();
    let start = text.find("18").first().unwrap().start + 1;
    let end = text.find("Bank22").first().unwrap().end;
    let mut a = Automation::new().with_root(root.path()).unwrap();
    let doc = call(&mut a, "doc_open", json!({"path":"numbered.pdf"}))["doc"].clone();
    for (from, to) in [(start, end), (end, start)] {
        let copy = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1,"from":from,"to":to}));
        assert_eq!(copy["plain_text"], (18..=22).map(|n| format!("{n} Bank{n}")).collect::<Vec<_>>().join("\n"));
        assert!(!copy["html"].as_str().unwrap().contains("Bank17"));
    }
}

#[test]
fn native_text_only_table_selection_follows_visual_rows() {
    let root = tempfile::tempdir().unwrap();
    let mut session = nanopdf_engine::Session::new();
    let bytes = session.create_blank(400.0, 300.0, 1).unwrap();
    let id = session.open("text-table.pdf", None, bytes, None).unwrap();
    for (x, cells) in [
        (20.0, ["Above", "Agreement", "Rules", "Logistics", "Below"]),
        (150.0, ["means"; 5]),
        (230.0, ["Earlier", "First", "Second", "Third", "Later"]),
    ] {
        for (row, value) in cells.iter().enumerate() {
            let y = 250.0 - row as f64 * 30.0;
            session
                .apply(
                    id,
                    nanopdf_engine::Edit::AddText {
                        page: 0,
                        text: nanopdf_engine::AddedText {
                            text: (*value).into(),
                            rect: [x, y, x + 110.0, y + 14.0],
                            size: 12.0,
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
        }
    }
    let bytes = session.save_bytes(id).unwrap();
    std::fs::write(root.path().join("text-table.pdf"), bytes.as_ref()).unwrap();
    let mut renderer = nanopdf_render::PageRenderer::new(bytes, Default::default());
    let text = renderer
        .render(nanopdf_render::RenderRequest { page: 0, kind: nanopdf_render::RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false })
        .text
        .unwrap();
    let start = text.find("Agreement")[0].start + 1;
    let end = text.find("Logistics")[0].end;
    let mut automation = Automation::new().with_root(root.path()).unwrap();
    let doc = call(&mut automation, "doc_open", json!({"path":"text-table.pdf"}))["doc"].clone();
    let extracted = call(&mut automation, "text_extract", json!({"doc":doc,"pages":[1]}));
    assert_eq!(
        extracted["pages"][0]["text"],
        "Above means Earlier\nAgreement means First\nRules means Second\nLogistics means Third\nBelow means Later"
    );
    for (from, to) in [(start, end), (end, start)] {
        let copied = call(&mut automation, "nanodoc_select", json!({"doc":doc,"page":1,"from":from,"to":to}));
        assert_eq!(copied["plain_text"], "Agreement means First\nRules means Second\nLogistics");
        for excluded in ["Above", "Below", "Third", "Later"] {
            assert!(!copied["html"].as_str().unwrap().contains(excluded));
        }
    }
}

#[test]
fn nanodoc_element_tools_copy_full_blocks_and_leave_native_ranges_unchanged() {
    let root = tempfile::tempdir().unwrap();
    let bytes = fixture();
    std::fs::write(root.path().join("input.pdf"), &bytes).unwrap();
    let gateway = Gateway::new(json!({"items":[
        {"type":"paragraph","text":"完整段落 😀\nsecond line","locations":[{"page":1,"box":[10,80,200,130]}]},
        {"type":"table","table_body":"<table><tr><td>A</td><td></td></tr><tr><td>B</td><td>C</td></tr></table>","locations":[{"page":1,"box":[10,140,200,200]}]}
    ]}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    let native = call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1,"from":1,"to":3}));
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    assert_eq!(call(&mut a, "nanodoc_select", json!({"doc":doc,"page":1,"from":1,"to":3})), native);
    let layout = call(&mut a, "nanodoc_layout", json!({"doc":doc,"page":1,"limit":1}));
    assert_eq!(layout["total"], 2);
    assert_eq!(layout["next_offset"], 1);
    assert_eq!(layout["boxes"][0]["text"], "完整段落 😀\nsecond line");
    assert!(layout.get("character_count").is_none());
    assert_eq!(layout["boxes"][0]["element"], 1);
    let paragraph = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":1}));
    assert_eq!(paragraph["plain_text"], "完整段落 😀\nsecond line");
    assert_eq!(paragraph["scope"], "whole_element");
    let table = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":2}));
    assert_eq!(table["plain_text"], "A\t\nB\tC");
    assert!(table["html"].as_str().unwrap().contains("<table"));
    assert!(a.call("nanodoc_copy_element", &json!({"doc":doc,"element":0})).is_err());
    assert!(a.call("nanodoc_copy_element", &json!({"doc":doc,"element":99})).is_err());
    let upload = gateway.requests.recv().unwrap();
    let upload = String::from_utf8_lossy(&upload);
    assert_eq!(upload.matches("; name=\"").count(), 1);
    assert!(upload.contains("; name=\"file\""));
    call(&mut a, "nanodoc_clear", json!({"doc":doc}));
    assert!(a.call("nanodoc_copy_element", &json!({"doc":doc,"element":1})).is_err());
    assert_eq!(std::fs::read(root.path().join("input.pdf")).unwrap(), bytes);
}
#[test]
fn nanodoc_element_copy_joins_explicit_cross_page_table_parts() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(json!({"items":[{"type":"table","locations":[{"page":1,"box":[0,0,100,100]},{"page":2,"box":[0,0,100,100]}],
        "cells":{"0-0":{"page":1,"box":[0,0,100,100],"text":"First"},"1-0":{"page":2,"box":[0,0,100,100],"text":"Second"}}}]}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    let copied = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":1}));
    assert_eq!(copied["plain_text"], "First\nSecond");
    assert_eq!(copied["html"].as_str().unwrap().matches("<table").count(), 1);
    assert_eq!(call(&mut a, "nanodoc_layout", json!({"doc":doc,"page":2}))["boxes"][0]["element"], 1);
}

#[test]
fn whole_element_copy_does_not_repeat_one_html_payload_at_multiple_locations() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(
        json!({"items":[{"type":"table","table_body":"<table><tr><td>A</td><td>B</td></tr></table>","locations":[{"page":1,"box":[0,0,100,100]},{"page":2,"box":[0,0,100,100]}]}]}),
    );
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));
    for page in 1..=2 {
        let layout = call(&mut a, "nanodoc_layout", json!({"doc":doc,"page":page}));
        let copy = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":layout["boxes"][0]["element"]}));
        assert_eq!(copy["plain_text"], "A\tB");
        assert_eq!(copy["html"].as_str().unwrap().matches("<table").count(), 1);
    }
}

#[test]
fn nanodoc_formula_copy_produces_readable_unicode_math_and_wps_compatible_html() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("input.pdf"), fixture()).unwrap();
    let gateway = Gateway::new(json!({"items":[
        {"type":"formula","latex":r"$$H_{\text{AKLT}} = \sum_i \frac{1}{2} \mathbf{S}_i \cdot \mathbf{S}_{i+1}$$","locations":[{"page":1,"box":[10,10,180,40]}]},
        {"type":"paragraph","text":r"Spin-$1$ chain with $10^{-4}$ perturbation and $100 to $200 price.","locations":[{"page":1,"box":[10,50,180,80]}]}
    ]}));
    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let doc = call(&mut a, "doc_open", json!({"path":"input.pdf"}))["doc"].clone();
    call(&mut a, "nanodoc_parse", json!({"doc":doc,"accept_upload":true}));

    let formula = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":1}));
    assert_eq!(formula["plain_text"], "H_AKLT = ∑ᵢ 1/2 Sᵢ · Sᵢ₊₁");
    assert!(formula["html"].as_str().unwrap().contains("H<sub>AKLT</sub> = ∑<sub>i</sub> 1/2 <b>S</b><sub>i</sub> · <b>S</b><sub>i+1</sub>"));
    assert!(formula["rtf"].as_str().unwrap().contains("{\\b S}{\\sub i}"));
    assert!(formula["markup"].as_str().unwrap().starts_with("<math "));
    assert_eq!(formula["diagnostics"], json!([]));

    let paragraph = call(&mut a, "nanodoc_copy_element", json!({"doc":doc,"element":2}));
    assert_eq!(paragraph["plain_text"], "Spin-1 chain with 10⁻⁴ perturbation and $100 to $200 price.");
    assert!(paragraph["html"].as_str().unwrap().contains("10<sup>-4</sup> perturbation and $100 to $200 price."));
}

#[test]
fn doc_compare_supports_nanodoc_mode_caching_marking_and_report() {
    let root = tempfile::tempdir().unwrap();
    let v1 = fixture();
    let mut s2 = nanopdf_engine::Session::new();
    let b2 = s2.create_blank(400.0, 300.0, 2).unwrap();
    let id2 = s2.open("revised.pdf", None, b2, None).unwrap();
    s2.apply(
        id2,
        nanopdf_engine::Edit::AddText {
            page: 0,
            text: nanopdf_engine::AddedText { text: "Revised text".into(), rect: [20.0, 60.0, 240.0, 100.0], size: 18.0, ..Default::default() },
        },
    )
    .unwrap();
    let v2 = s2.save_bytes(id2).unwrap().as_ref().clone();

    std::fs::write(root.path().join("old.pdf"), &v1).unwrap();
    std::fs::write(root.path().join("new.pdf"), &v2).unwrap();

    let diff_json = json!({
        "diffs": [
            {
                "id": 0,
                "main_type": "chars_replace",
                "left": [{
                    "page": 0,
                    "location": [20.0, 200.0, 240.0, 240.0],
                    "source_text": "Native text",
                    "ranges": [{
                        "start": 0,
                        "end": 6,
                        "text": "Native",
                        "geometry": { "spans": [{ "page": 0, "box": [20.0, 200.0, 100.0, 230.0] }] }
                    }]
                }],
                "right": [{
                    "page": 0,
                    "location": [20.0, 200.0, 240.0, 240.0],
                    "source_text": "Revised text",
                    "ranges": [{
                        "start": 0,
                        "end": 7,
                        "text": "Revised",
                        "geometry": { "spans": [{ "page": 0, "box": [20.0, 200.0, 110.0, 230.0] }] }
                    }]
                }]
            },
            {
                "id": 1,
                "main_type": "faulty_wording",
                "left": [],
                "right": [{
                    "page": 0,
                    "location": [120.0, 200.0, 180.0, 230.0],
                    "source_text": "typo",
                    "ranges": [{
                        "start": 0,
                        "end": 4,
                        "text": "typo",
                        "geometry": { "spans": [{ "page": 0, "box": [120.0, 200.0, 180.0, 230.0] }] }
                    }]
                }]
            }
        ]
    });

    let gateway = Gateway::with_replies(vec![
        json!({"job_id": 42, "status": "parsing"}).to_string().into_bytes(),
        json!({"job_id": 42, "status": "completed"}).to_string().into_bytes(),
        diff_json.to_string().into_bytes(),
    ]);

    let mut a = Automation::new().with_root(root.path()).unwrap().with_nanodoc_settings(gateway.settings.clone());
    let old = call(&mut a, "doc_open", json!({"path":"old.pdf"}))["doc"].clone();
    let new = call(&mut a, "doc_open", json!({"path":"new.pdf"}))["doc"].clone();

    // Must refuse upload without explicit accept_upload: true.
    assert!(a.call("doc_compare", &json!({"doc":new,"other":old,"mode":"nanodoc"})).is_err());

    let res = call(&mut a, "doc_compare", json!({"doc":new,"other":old,"mode":"nanodoc","accept_upload":true}));
    assert_eq!(res["mode"], "nanodoc");
    assert_eq!(res["result_source"], "uploaded");
    assert_eq!(res["total"], 2);
    assert_eq!(res["replaced"], 1);
    assert_eq!(res["faulty"], 1);
    assert_eq!(res["changes"][0]["main_type"], "chars_replace");
    assert_eq!(res["changes"][0]["new"]["page"], 1);

    // Second call hits DiffCache without contacting gateway again.
    let cached = call(&mut a, "doc_compare", json!({"doc":new,"other":old,"mode":"nanodoc","accept_upload":true}));
    assert_eq!(cached["result_source"], "cache");

    let marked = call(&mut a, "doc_compare_mark", json!({"doc":new,"other":old,"mode":"nanodoc","accept_upload":true}));
    assert_eq!(marked["comments"], 2);

    let report = call(&mut a, "doc_compare_report", json!({"doc":new,"other":old,"mode":"nanodoc","path":"compare-report.pdf","accept_upload":true}));
    assert!(std::fs::read(root.path().join("compare-report.pdf")).unwrap().starts_with(b"%PDF"));
    assert!(report["bytes"].as_u64().unwrap() > 100);

    // Modifying either compared document invalidates the cached NanoDoc comparison.
    call(&mut a, "page_reverse", json!({"doc":new}));
    assert!(a.call("doc_compare_mark", &json!({"doc":new,"other":old,"mode":"nanodoc"})).is_err());
    assert!(a.call("doc_compare_report", &json!({"doc":new,"other":old,"mode":"nanodoc","path":"stale-report.pdf"})).is_err());
}
