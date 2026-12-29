use super::*;
use nanodoc_client::{NanoDocSettings, ParseResult};
use nanopdf_engine::Edit;
use nanopdf_render::{PageText, TextGlyph};
use std::sync::Arc;

fn native_text(text: &str) -> Arc<PageText> {
    Arc::new(PageText {
        glyphs: vec![TextGlyph {
            text: text.to_owned(),
            rect: [10.0, 10.0, 50.0, 20.0],
            quad: [[10.0, 10.0], [50.0, 10.0], [50.0, 20.0], [10.0, 20.0]],
            direction: [1.0, 0.0],
        }],
        line_of: vec![0],
        space_before: vec![false],
    })
}

fn app(access_token: &str) -> NanoPdfApp {
    let mut app = NanoPdfApp::new();
    app.system_clipboard = false;
    app.set_nanodoc_settings(NanoDocSettings { base_url: "http://127.0.0.1:1".to_owned(), access_token: access_token.to_owned() });
    app.create_blank();
    app.views[0].texts.insert(0, native_text("native"));
    app.views[0].select_text(0, 0, 0);
    app
}

fn result() -> ParseResult {
    ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "text":"OCR"
        }]})),
    }
}

#[test]
fn nanodoc_failure_stays_on_toolbar_until_success_and_is_scoped_to_the_document() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = app("oat_synthetic");
    app.set_option("language", "en").unwrap();
    let id = app.views[0].id;
    let bytes = app.session.get(id).unwrap().bytes.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
    sender
        .send(Err(nanodoc_client::ParseError {
            stage: nanodoc_client::ParseStage::Parsing,
            kind: nanodoc_client::ParseErrorKind::Http(502),
            message: "NanoDoc returned HTTP 502 Bad Gateway".into(),
        }))
        .unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(3);
    // The transient notification is gone; the icon must still explain recovery.
    h.state_mut().toast = None;
    h.get_by_label("NanoDoc: parsing failed");
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("Parsing failed (HTTP 502); right-click to retry");
    if let Some(path) = std::env::var_os("NANOPDF_FAILURE_QA_IMAGE") {
        h.render().unwrap().save(path).unwrap();
    }
    h.state_mut().create_blank();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Parsing failed (HTTP 502)").is_none(), "another tab must not inherit this failure");
    h.state_mut().active = Some(0);
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label_contains("Parsing failed (HTTP 502)");
    assert!(h.state_mut().apply_nanodoc_result(id, &result()));
    h.run_steps(3);
    assert!(h.query_by_label_contains("Parsing failed (HTTP 502)").is_none(), "success clears the persistent warning");
    h.state_mut().mark_nanodoc_parse_failed(id);
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("NanoDoc: parsing failed");
    h.get_by_label("Parsing failed; previous enhancement kept, right-click to retry");
    h.state_mut().views[0].select_all();
    assert_eq!(copy(h.state_mut()).as_deref(), Some("native"));
    h.state_mut().close_tab(0);
    assert!(!h.state().nanodoc_failures.contains_key(&id));
}

#[test]
fn nanodoc_failure_distinguishes_upload_download_auth_and_unsupported_messages() {
    use egui_kittest::{Harness, kittest::Queryable};
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    // 1. Real upload HTTP 502 end-to-end: must report upload failure (not parsing failure).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("mock accept: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut request = Vec::new();
        loop {
            let mut buf = [0u8; 8192];
            let read = socket.read(&mut buf).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buf[..read]);
            if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        assert!(request.starts_with(b"POST "));
        socket.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });

    let mut app_upload = app("");
    app_upload.set_option("language", "zh-hans").unwrap();
    let previous = crate::i18n::current();
    crate::i18n::set_current(crate::i18n::Lang::from_code("zh-hans").unwrap());
    app_upload.close_tab(0);
    let snapshot = app_upload.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
    app_upload.open_bytes("upload-fail.pdf", Some("/synthetic/upload-fail.pdf".into()), snapshot).unwrap();
    app_upload.set_nanodoc_settings(NanoDocSettings { base_url, access_token: "oat_upload-fail".into() });
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app_upload);
    let deadline = Instant::now() + Duration::from_secs(8);
    while !h.state().pending_nanodoc.is_empty() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    assert!(h.state().pending_nanodoc.is_empty());
    let toast = h.state().toast.as_ref().map(|(text, _)| text.clone()).unwrap_or_default();
    assert_eq!(toast, "NanoDoc：上传失败（HTTP 502）");
    h.state_mut().toast = None;
    h.get_by_label("NanoDoc：上传失败");
    h.get_by_label("NanoDoc 页面增强").hover();
    h.run_steps(90);
    h.get_by_label("上传失败（HTTP 502），右键重试");
    drop(h);

    // 2. Real download HTTP 502 end-to-end: must report download failure.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (index, reply) in
            [("200 OK", br#"{"job_id":7,"status":"completed"}"#.as_slice()), ("502 Bad Gateway", b"".as_slice())].into_iter().enumerate()
        {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("mock accept: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = Vec::new();
            loop {
                let mut buf = [0u8; 8192];
                let read = socket.read(&mut buf).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            assert_eq!(request.starts_with(b"POST "), index == 0);
            write!(socket, "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.0, reply.1.len()).unwrap();
            socket.write_all(reply.1).unwrap();
        }
    });
    let mut app_dl = app("");
    app_dl.set_option("language", "en").unwrap();
    crate::i18n::set_current(crate::i18n::Lang::EN);
    app_dl.close_tab(0);
    let snapshot = app_dl.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
    app_dl.open_bytes("dl-fail.pdf", Some("/synthetic/dl-fail.pdf".into()), snapshot).unwrap();
    app_dl.set_nanodoc_settings(NanoDocSettings { base_url, access_token: "oat_dl-fail".into() });
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app_dl);
    let deadline = Instant::now() + Duration::from_secs(8);
    while !h.state().pending_nanodoc.is_empty() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    assert_eq!(h.state().toast.as_ref().map(|(t, _)| t.as_str()), Some("NanoDoc: Download failed (HTTP 502)"));
    h.state_mut().toast = None;
    h.get_by_label("NanoDoc: download failed");
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("Download failed (HTTP 502); right-click to retry");
    drop(h);

    // 3. Classifier & localized copy checks across all remaining failure kinds,
    //    including HTTP 413 vs 200 MiB, result limits, and has_previous toast consistency.
    let cases = [
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::Network,
                message: "NanoDoc request failed; check the gateway, network and proxy".into(),
            },
            false,
            "NanoDoc：上传失败",
            "上传失败（网络异常），右键重试",
            "NanoDoc：上传失败（网络异常）",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::Network,
                message: "NanoDoc request failed; check the gateway, network and proxy".into(),
            },
            true,
            "NanoDoc：上传失败",
            "上传失败（网络异常），原增强可用，右键重试",
            "NanoDoc：上传失败（网络异常）（已保留原增强）",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Preparing,
                kind: nanodoc_client::ParseErrorKind::UploadSizeLimit,
                message: "NanoDoc limit exceeded: PDF upload must be between 1 byte and 200 MiB".into(),
            },
            false,
            "NanoDoc：文件过大",
            "文件超过 200 MiB 上限",
            "NanoDoc：文件超过 200 MiB 上限",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::Http(413),
                message: "NanoDoc returned HTTP 413 Payload Too Large".into(),
            },
            false,
            "NanoDoc：文件过大",
            "文件超过服务允许大小",
            "NanoDoc：文件超过服务允许大小",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Downloading,
                kind: nanodoc_client::ParseErrorKind::ResultLimit("ZIP download exceeds 32 MiB"),
                message: "NanoDoc limit exceeded: ZIP download exceeds 32 MiB".into(),
            },
            false,
            "NanoDoc：内容超限",
            "结果超限（结果包超过 32 MiB）",
            "NanoDoc：结果超限（结果包超过 32 MiB）",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Downloading,
                kind: nanodoc_client::ParseErrorKind::ResultLimit("result payload exceeds its byte budget"),
                message: "NanoDoc limit exceeded: result payload exceeds its byte budget".into(),
            },
            true,
            "NanoDoc：内容超限",
            "结果超限（解析结果数据超过大小上限），原增强可用",
            "NanoDoc：结果超限（解析结果数据超过大小上限）（已保留原增强）",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::Http(403),
                message: "NanoDoc returned HTTP 403 Forbidden".into(),
            },
            false,
            "NanoDoc：无访问权限",
            "无访问权限，请检查账号或额度",
            "NanoDoc：无访问权限，请检查账号或额度",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Parsing,
                kind: nanodoc_client::ParseErrorKind::Http(401),
                message: "NanoDoc returned HTTP 401 Unauthorized".into(),
            },
            false,
            "NanoDoc：登录已失效",
            "登录已失效，请右键退出并重新登录",
            "NanoDoc：登录已失效，请退出后重新登录",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Parsing,
                kind: nanodoc_client::ParseErrorKind::Timeout,
                message: "NanoDoc job exceeded the one-hour deadline".into(),
            },
            false,
            "NanoDoc：解析超时",
            "解析超时，右键重试",
            "NanoDoc：解析超时",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Downloading,
                kind: nanodoc_client::ParseErrorKind::InvalidResponse,
                message: "invalid NanoDoc result archive".into(),
            },
            false,
            "NanoDoc：结果不可用",
            "返回结果为空或无效，右键重试",
            "NanoDoc：返回结果为空或无效",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::InvalidDocument,
                message: "NanoDoc rejected the document as malformed or unsupported".into(),
            },
            false,
            "NanoDoc：文档格式有误",
            "抱歉，您的文档格式似乎有误",
            "NanoDoc：抱歉，您的文档格式似乎有误",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::InvalidDocument,
                message: "NanoDoc rejected the document as malformed or unsupported".into(),
            },
            true,
            "NanoDoc：文档格式有误",
            "抱歉，您的文档格式似乎有误，原增强可用",
            "NanoDoc：抱歉，您的文档格式似乎有误（已保留原增强）",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::Http(400),
                message: "NanoDoc returned HTTP 400 Bad Request".into(),
            },
            false,
            "NanoDoc：文档格式有误",
            "抱歉，您的文档格式似乎有误",
            "NanoDoc：抱歉，您的文档格式似乎有误",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::EncryptedDocument,
                message: "NanoDoc cannot process encrypted or password-protected documents".into(),
            },
            false,
            "NanoDoc：文档已加密",
            "文档已加密或设置了密码",
            "NanoDoc：文档已加密或设置了密码",
        ),
        (
            nanodoc_client::ParseError {
                stage: nanodoc_client::ParseStage::Uploading,
                kind: nanodoc_client::ParseErrorKind::RateLimited,
                message: "NanoDoc upload limit or rate limit reached; try again later".into(),
            },
            false,
            "NanoDoc：上传次数受限",
            "已达到上传次数上限，请稍后再试，右键重试",
            "NanoDoc：已达到上传次数上限，请稍后再试",
        ),
    ];
    crate::i18n::set_current(crate::i18n::Lang::from_code("zh-hans").unwrap());
    let ctx = egui::Context::default();
    for (error, has_previous, expected_badge, expected_hover, expected_toast) in cases {
        let kind = NanoDocFailureKind::from_parse_error(&error);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let (_, _, label) = kind.badge(ui, has_previous);
            assert_eq!(label, expected_badge, "{error}");
        });
        out.textures_delta.clear();
        assert_eq!(kind.hover_text(has_previous), expected_hover, "{error}");
        assert_eq!(kind.toast_text(has_previous), expected_toast, "{error}");
    }

    // 4. Encrypted document reports unsupported (no reparse hint) and clears cleanly.
    let mut restricted = app("");
    let rid = restricted.views[0].id;
    restricted
        .session
        .apply(rid, Edit::Protect(nanopdf_engine::Protection { permissions_password: Some("owner".into()), copy: false, ..Default::default() }))
        .unwrap();
    let protected_bytes = restricted.session.save_bytes(rid).unwrap();
    restricted.close_tab(0);
    restricted.open_bytes("restricted.pdf", Some("/synthetic/restricted.pdf".into()), protected_bytes.as_ref().clone()).unwrap();
    restricted.set_option("language", "zh-hans").unwrap();
    restricted.set_nanodoc_settings(NanoDocSettings { base_url: "http://127.0.0.1:1".into(), access_token: "oat_encrypted".into() });
    assert_eq!(restricted.toast.as_ref().map(|(t, _)| t.as_str()), Some("NanoDoc：不支持加密或动态表单文档"));
    let mut hr = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| restricted);
    hr.run_steps(2);
    hr.get_by_label("NanoDoc：不支持此文档");
    hr.get_by_label("NanoDoc 页面增强").hover();
    hr.run_steps(90);
    hr.get_by_label("不支持加密或动态表单文档");
    drop(hr);

    // 5. Real upload HTTP 400 INVALID_REQUEST end-to-end: shows web-aligned invalid document prompt.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("mock accept: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut request = Vec::new();
        loop {
            let mut buf = [0u8; 8192];
            let read = socket.read(&mut buf).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buf[..read]);
            if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        assert!(request.starts_with(b"POST "));
        let body = br#"{"error":{"code":"INVALID_REQUEST","message":"The uploaded file 'bad.pdf' is not a valid PDF."}}"#;
        write!(socket, "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
            .unwrap();
        socket.write_all(body).unwrap();
    });
    let mut app_invalid = app("");
    app_invalid.set_option("language", "zh-hans").unwrap();
    crate::i18n::set_current(crate::i18n::Lang::from_code("zh-hans").unwrap());
    app_invalid.close_tab(0);
    let snapshot = app_invalid.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
    app_invalid.open_bytes("bad.pdf", Some("/synthetic/bad.pdf".into()), snapshot).unwrap();
    app_invalid.set_nanodoc_settings(NanoDocSettings { base_url, access_token: "oat_bad-doc".into() });
    let mut hi = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app_invalid);
    let deadline = Instant::now() + Duration::from_secs(8);
    while !hi.state().pending_nanodoc.is_empty() && Instant::now() < deadline {
        hi.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    assert_eq!(hi.state().toast.as_ref().map(|(t, _)| t.as_str()), Some("NanoDoc：抱歉，您的文档格式似乎有误"));
    hi.state_mut().toast = None;
    hi.get_by_label("NanoDoc：文档格式有误");
    hi.get_by_label("NanoDoc 页面增强").hover();
    hi.run_steps(90);
    hi.get_by_label("抱歉，您的文档格式似乎有误");
    crate::i18n::set_current(previous);
}

#[test]
fn nanodoc_failure_handles_empty_results_worker_exit_and_reparse_cleanup() {
    for disconnected in [false, true] {
        let mut app = app("oat_synthetic");
        let id = app.views[0].id;
        let bytes = app.session.get(id).unwrap().bytes.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        app.pending_nanodoc.push(crate::PendingNanoDoc { id, bytes: bytes.clone(), receiver, progress: Default::default(), retrying: false });
        if !disconnected {
            sender.send(Ok(ParseResult { markdown: String::new(), result_json: None }.into())).unwrap();
        }
        drop(sender);
        app.poll_pending_nanodoc(&egui::Context::default());
        assert!(app.nanodoc_parse_failed(id));
        assert_eq!(crate::control::Host::state(&app)["active"]["nanodoc_parse_failed"], true);
        assert_eq!(copy(&mut app).as_deref(), Some("native"));
        assert!(app.set_option("nanodoc", "reparse").is_err(), "unsaved edits must not be uploaded");
        assert!(app.nanodoc_parse_failed(id));
        app.session.mark_saved(id, bytes, None).unwrap();
        app.set_option("nanodoc", "reparse").unwrap();
        assert!(!app.nanodoc_parse_failed(id), "starting another attempt clears the old warning");
        app.mark_nanodoc_parse_failed(id);
        app.session.apply(id, Edit::RotatePages { pages: vec![0], degrees: 90 }).unwrap();
        assert!(!app.nanodoc_parse_failed(id), "a changed snapshot must not inherit the failure");
        app.mark_nanodoc_parse_failed(id);
        app.set_option("nanodoc", "off").unwrap();
        assert!(app.nanodoc_failures.is_empty());
        assert!(!app.nanodoc_parse_failed(id));
    }
}

#[test]
fn nanodoc_rotation_turns_only_its_page_and_clearing_restores_the_view() {
    let mut source = nanopdf_engine::Session::new();
    let bytes = source.create_blank(400.0, 300.0, 2).unwrap();
    let source_id = source.open("orientation.pdf", None, bytes, None).unwrap();
    source
        .apply(
            source_id,
            Edit::AddText {
                page: 0,
                text: nanopdf_engine::AddedText { text: "OCR".into(), rect: [10.0, 280.0, 40.0, 290.0], size: 10.0, ..Default::default() },
            },
        )
        .unwrap();
    source.apply(source_id, Edit::RotatePages { pages: vec![0], degrees: 90 }).unwrap();
    let mut app = NanoPdfApp::new();
    app.system_clipboard = false;
    app.set_nanodoc_settings(NanoDocSettings { access_token: "oat_synthetic".into(), ..Default::default() });
    let save_path = std::env::temp_dir().join(format!("nanopdf-block-save-{}.pdf", std::process::id()));
    let snapshot = source.save_bytes(source_id).unwrap();
    std::fs::write(&save_path, snapshot.as_slice()).unwrap();
    app.open_bytes("orientation.pdf", Some(save_path.to_str().unwrap().to_owned()), snapshot.as_ref().clone()).unwrap();
    let id = app.views[0].id;
    let mut parsed = result();
    parsed.result_json.as_mut().unwrap()["page_info"] = serde_json::json!({"1":{"rotation":90}});
    assert!(app.apply_nanodoc_result(id, &parsed));
    let bytes = app.session.get(id).unwrap().bytes.clone();
    let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 1600.0)).build_eframe(move |_| app);
    harness.run_steps(4);
    // Native text is prepared asynchronously, independently of NanoDoc block installation.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while harness.state().views[0].texts.get(&0).is_none_or(|text| text.glyphs.is_empty()) && std::time::Instant::now() < deadline {
        harness.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        harness.state().views[0].texts.get(&0).is_some_and(|text| !text.glyphs.is_empty()),
        "native text must be ready before testing its rotation"
    );
    let first = harness.state().views[0].page_xform(0).unwrap();
    assert_eq!(first.rot, 270.0, "undo the service's clockwise mapping back to the source page");
    assert!(first.rect.width() > first.rect.height());
    let page = &harness.state().session.get(id).unwrap().info.pages[0];
    assert_eq!(harness.state().views[0].thumbnail_size(0, page), egui::vec2(400.0, 300.0));
    let glyph = &harness.state().views[0].texts.get(&0).unwrap().glyphs[0];
    let point = |p: [f32; 2]| first.norm_to_screen(p[0] / first.pw, p[1] / first.ph);
    let (start, end) = (point(glyph.quad[0]), point(glyph.quad[1]));
    assert!(end.x > start.x && (end.y - start.y).abs() < 0.01, "the same rotation makes OCR boxes upright");
    harness.state_mut().views[0].rotate_view(true);
    harness.run_steps(4);
    assert_eq!(harness.state().views[0].page_xform(0).unwrap().rot, 0.0, "manual rotation composes with NanoDoc");
    harness.state_mut().views[0].rotate_view(false);
    harness.state_mut().views[0].go_to_page(1);
    harness.run_steps(4);
    assert_eq!(harness.state().views[0].page_xform(1).unwrap().rot, 0.0);
    harness.state_mut().save_override = Some(save_path.to_str().unwrap().to_owned());
    assert!(harness.state_mut().save_active(crate::editing::SaveTarget::InPlace));
    harness.state_mut().views[0].go_to_page(0);
    harness.run_steps(4);
    assert_eq!(harness.state().views[0].page_xform(0).unwrap().rot, 270.0, "unchanged save retains reading correction");
    assert!(harness.state().nanodoc_document(id).is_some());
    std::fs::remove_file(save_path).unwrap();
    harness.state_mut().clear_nanodoc_layer(id);
    harness.state_mut().views[0].go_to_page(0);
    harness.run_steps(4);
    assert_eq!(harness.state().views[0].page_xform(0).unwrap().rot, 0.0);
    assert!(Arc::ptr_eq(&bytes, &harness.state().session.get(id).unwrap().bytes));
    assert!(harness.state_mut().apply_nanodoc_result(id, &parsed));
    harness.state_mut().set_nanodoc_settings(NanoDocSettings::default());
    harness.run_steps(4);
    assert_eq!(harness.state().views[0].page_xform(0).unwrap().rot, 0.0, "disabling enhancement restores orientation");
    harness.state_mut().set_nanodoc_settings(NanoDocSettings { access_token: "oat_synthetic".into(), ..Default::default() });
    assert!(harness.state_mut().apply_nanodoc_result(id, &parsed));
    assert!(harness.state_mut().apply_edit(Edit::AddText {
        page: 1,
        text: nanopdf_engine::AddedText { text: "edit".into(), rect: [10.0, 10.0, 50.0, 30.0], ..Default::default() },
    }));
    harness.run_steps(4);
    assert_eq!(harness.state().views[0].page_xform(0).unwrap().rot, 0.0, "even an edit on another page invalidates the snapshot's orientation");
}

fn copy(app: &mut NanoPdfApp) -> Option<String> {
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(Default::default(), |ui| {
        app.copy_selected_text(0, ui.ctx());
    });
    out.textures_delta.clear();
    out.platform_output.commands.into_iter().find_map(|command| match command {
        egui::OutputCommand::CopyText(text) => Some(text),
        _ => None,
    })
}

#[test]
fn nanodoc_classified_failure_messages_are_localized() {
    use nanopdf_engine::nanodoc::SelectionFailure;
    let mut app = app("oat_synthetic");
    app.set_option("language", "zh-hans").unwrap();
    let previous_language = crate::i18n::current();
    crate::i18n::set_current(crate::i18n::Lang::from_code("zh-hans").unwrap());
    for (error, message) in [
        (SelectionFailure::StructureLimit("50000 layout regions"), "数量或结构超限：最多 50000 个布局块"),
        (SelectionFailure::WorkLimit("500000 geometry nodes"), "计算工作量超限：最多遍历 500000 个几何节点"),
        (SelectionFailure::MemoryLimit("32 MiB per document"), "内存超限：每份文档上限为 32 MiB"),
        (SelectionFailure::PageGeometry("invalid CropBox dimensions"), "页面几何异常：CropBox 尺寸无效"),
        (SelectionFailure::Data("unsupported per-location rotation"), "数据有误：不支持块级旋转数据"),
    ] {
        app.notify_nanodoc_selection_failure(error);
        let toast = &app.toast.as_ref().unwrap().0;
        assert!(toast.contains(message), "{toast}");
        assert!(toast.ends_with("保留现有阅读数据。"), "{toast}");
    }
    crate::i18n::set_current(previous_language);
    if let Some(path) = std::env::var_os("NANOPDF_ERROR_QA_IMAGE") {
        app.set_option("language", "en").unwrap();
        crate::i18n::set_current(crate::i18n::Lang::from_code("en").unwrap());
        app.notify_nanodoc_selection_failure(SelectionFailure::MemoryLimit("32 MiB per document"));
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
        h.run_steps(3);
        h.render().unwrap().save(path).unwrap();
        crate::i18n::set_current(previous_language);
    }
}

#[test]
fn editing_pdf_closes_nanodoc_layout_with_a_notice() {
    for (key, value) in [("mode", "edit"), ("tool", "edit"), ("quick", "edit-text"), ("quick", "add-text")] {
        let mut app = app("oat_synthetic");
        assert!(app.apply_nanodoc_result(app.views[0].id, &result()));
        app.set_option("nanodoc-overlay", "on").unwrap();
        app.set_option(key, value).unwrap();
        assert!(!app.views[0].nanodoc_overlay, "{key}={value} must hide layout blocks");
        assert!(app.toast.as_ref().is_some_and(|(text, _)| text.contains("PDF editing")), "{key}={value} must explain why");
        assert!(app.nanodoc_settings.is_enabled(), "enhancement stays enabled");
        assert!(app.nanodoc_document(app.views[0].id).is_some(), "entering Edit keeps recognized blocks");
    }
    for command in ["edit.edit_text", "edit.text"] {
        let mut app = app("oat_synthetic");
        app.set_option("nanodoc-overlay", "on").unwrap();
        assert!(app.execute(command));
        assert!(!app.views[0].nanodoc_overlay, "{command} must hide layout blocks");
        assert!(app.toast.as_ref().is_some_and(|(text, _)| text.contains("PDF editing")), "{command} must retain the notice");
        app.toast = None;
        assert!(app.execute(command));
        assert!(app.toast.as_ref().is_none_or(|(text, _)| !text.contains("PDF editing")), "already hidden needs no repeated notice");
    }
}

#[test]
fn edit_tab_closes_layout_checkbox_and_shows_the_notice() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = app("oat_synthetic");
    app.set_option("language", "en").unwrap();
    assert!(app.apply_nanodoc_result(app.views[0].id, &result()));
    app.set_option("nanodoc-overlay", "on").unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Edit").click();
    h.run_steps(3);
    assert!(!h.state().views[0].nanodoc_overlay);
    h.get_by_label("NanoDoc layout blocks were hidden for PDF editing.");
    h.state_mut().toast = None;
    h.get_by_label("Show NanoDoc layout blocks").click();
    h.run_steps(3);
    assert!(!h.state().views[0].nanodoc_overlay, "the checkbox cannot enable diagnostics while editing");
    h.get_by_label("NanoDoc layout blocks were hidden for PDF editing.");
    if let Some(path) = std::env::var_os("NANOPDF_LAYOUT_EDIT_QA_IMAGE") {
        h.render().unwrap().save(path).unwrap();
    }
}

#[test]
fn closing_edit_panel_allows_layout_without_picking_select() {
    use egui_kittest::{Harness, kittest::Queryable};
    for from_tab in [false, true] {
        let mut app = app("oat_synthetic");
        app.set_option("language", "en").unwrap();
        assert!(app.apply_nanodoc_result(app.views[0].id, &result()));
        app.set_option("nanodoc-overlay", "on").unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
        h.run_steps(3);
        if from_tab {
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Edit").click();
        } else {
            assert!(h.state_mut().execute("edit.edit_text"));
        }
        h.run_steps(3);
        assert!(!h.state().views[0].nanodoc_overlay);
        h.get_by_label("Close panel").click();
        h.run_steps(3);
        h.get_by_label("Show NanoDoc layout blocks").click();
        h.run_steps(3);
        assert!(h.state().views[0].nanodoc_overlay, "closing Edit must allow layout without a separate Select click (from_tab={from_tab})");
        assert!(!h.state().left_open);
        assert_eq!(h.state().quick_tool, crate::QuickTool::Select);
        assert_ne!(h.state().mode, crate::Mode::Edit);
        if let Some(path) = std::env::var_os("NANOPDF_LAYOUT_EXIT_QA_IMAGE") {
            h.render().unwrap().save(path).unwrap();
        }
    }
}

#[test]
fn reading_tools_keep_nanodoc_layout_visible_and_editing_cannot_reenable_it() {
    let mut app = app("oat_synthetic");
    app.set_option("nanodoc-overlay", "on").unwrap();
    for tool in ["select", "hand", "column-select"] {
        app.set_option("quick", tool).unwrap();
        assert!(app.views[0].nanodoc_overlay, "reading with {tool} keeps layout blocks");
    }
    assert!(app.execute("edit.edit_text"));
    app.toast = None;
    app.set_option("nanodoc-overlay", "on").unwrap();
    assert!(!app.views[0].nanodoc_overlay, "layout must stay off while editing");
    assert!(app.toast.as_ref().is_some_and(|(text, _)| text.contains("PDF editing")));
    app.set_option("quick", "select").unwrap();
    app.set_option("left", "closed").unwrap();
    app.set_option("nanodoc-overlay", "on").unwrap();
    assert!(app.views[0].nanodoc_overlay, "reading can explicitly reenable layout");
}

#[test]
fn nanodoc_overlay_is_session_only_and_current_snapshot_gated() {
    let mut app = app("oat_synthetic");
    let id = app.views[0].id;
    assert!(!app.views[0].nanodoc_overlay);
    assert!(app.set_option("nanodoc-overlay", "maybe").is_err());
    assert!(app.apply_nanodoc_result(id, &result()));
    app.set_option("nanodoc-overlay", "on").unwrap();
    let saved = app.persist();
    assert!(!saved.contains("nanodoc_overlay") && !saved.contains("nanodoc-overlay"));
    let mut restarted = NanoPdfApp::new();
    restarted.restore(&saved);
    restarted.create_blank();
    assert!(!restarted.views[0].nanodoc_overlay);
    app.session.apply(id, Edit::RotatePages { pages: vec![0], degrees: 90 }).unwrap();
    assert!(app.nanodoc_document(id).is_none(), "stale geometry cannot be painted after an edit");
    app.set_nanodoc_settings(NanoDocSettings::default());
    assert!(!app.views[0].nanodoc_overlay, "clearing credentials resets the inspection switch too");
}

#[test]
fn nanodoc_failed_job_keeps_the_native_selection_and_clipboard() {
    let mut app = app("oat_synthetic");
    let id = app.views[0].id;
    let bytes = app.session.get(id).unwrap().bytes.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
    sender
        .send(Err(nanodoc_client::ParseError {
            stage: nanodoc_client::ParseStage::Parsing,
            kind: nanodoc_client::ParseErrorKind::Http(503),
            message: "HTTP 503".into(),
        }))
        .unwrap();
    app.poll_pending_nanodoc(&egui::Context::default());
    assert!(app.pending_nanodoc.is_empty());
    assert!(app.nanodoc_layers.is_empty());
    assert_eq!(copy(&mut app).as_deref(), Some("native"));
    assert!(app.views[0].select_all());
    assert_eq!(copy(&mut app).as_deref(), Some("native"));
}

#[test]
fn nanodoc_preparing_indicator_clears_after_failure_and_on_disable() {
    use egui_kittest::{Harness, kittest::Queryable};
    for disable in [false, true] {
        let mut app = app("oat_synthetic");
        app.set_option("language", "en").unwrap();
        let id = app.views[0].id;
        let bytes = app.session.get(id).unwrap().bytes.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        app.pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
        h.run_steps(2);
        h.get_by_label("NanoDoc: preparing enhancement…");
        h.get_by_label("NanoDoc: native text selection");
        if disable {
            h.state_mut().set_option("nanodoc", "off").unwrap();
        } else {
            sender
                .send(Err(nanodoc_client::ParseError {
                    stage: nanodoc_client::ParseStage::Parsing,
                    kind: nanodoc_client::ParseErrorKind::Http(503),
                    message: "HTTP 503".into(),
                }))
                .unwrap();
        }
        h.run_steps(3);
        assert!(h.state().pending_nanodoc.is_empty());
        assert!(h.query_by_label("NanoDoc: preparing enhancement…").is_none());
        h.get_by_label("NanoDoc: native text selection");
    }
}

#[test]
fn nanodoc_loading_stages_show_effective_mode_for_enable_open_reparse_and_cache() {
    use egui_kittest::{Harness, kittest::Queryable};
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    fn wait(h: &mut Harness<'static, NanoPdfApp>, condition: impl Fn(&Harness<'static, NanoPdfApp>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !condition(h) && Instant::now() < deadline {
            h.run_steps(2);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(condition(h), "NanoDoc UI did not reach the expected stage");
    }

    for enable_before_open in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let (arrived, requests) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(result().result_json.unwrap().to_string().as_bytes()).unwrap();
            let archive = zip.finish().unwrap().into_inner();
            for _ in 0..2 {
                for (index, response) in
                    [br#"{"job_id":7,"status":"queued"}"#.as_slice(), br#"{"job_id":7,"status":"completed"}"#.as_slice(), archive.as_slice()]
                        .into_iter()
                        .enumerate()
                {
                    let deadline = Instant::now() + Duration::from_secs(8);
                    let mut socket = loop {
                        match listener.accept() {
                            Ok((socket, _)) => break socket,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            Err(error) => panic!("mock accept: {error}"),
                        }
                    };
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut request = Vec::new();
                    loop {
                        let mut buffer = [0u8; 8192];
                        let count = socket.read(&mut buffer).unwrap();
                        assert!(count > 0 && request.len() < 2 * 1024 * 1024);
                        request.extend_from_slice(&buffer[..count]);
                        if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                            let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                            if request.len() >= end + 4 + length {
                                break;
                            }
                        }
                    }
                    assert_eq!(request.starts_with(b"POST "), index == 0);
                    arrived.send(index).unwrap();
                    released.recv_timeout(Duration::from_secs(8)).unwrap();
                    write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", response.len()).unwrap();
                    socket.write_all(response).unwrap();
                }
            }
        });
        let mut app = app("");
        app.set_option("language", "en").unwrap();
        app.close_tab(0);
        let settings = NanoDocSettings { base_url, access_token: "oat_loading-synthetic".into() };
        if enable_before_open {
            app.set_nanodoc_settings(settings.clone());
        }
        let bytes = app.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
        app.open_bytes("loading.pdf", Some("/synthetic/loading.pdf".into()), bytes.clone()).unwrap();
        let id = app.views[0].id;
        if !enable_before_open {
            app.set_nanodoc_settings(settings);
        }
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
        for reparse in [false, true] {
            if reparse {
                h.state_mut().start_nanodoc_parse_cached(id, true);
            }
            for (index, label) in ["NanoDoc: uploading…", "NanoDoc: parsing…", "NanoDoc: downloading results…"].into_iter().enumerate() {
                assert_eq!(requests.recv_timeout(Duration::from_secs(8)).unwrap(), index);
                wait(&mut h, |h| h.query_by_label(label).is_some());
                let mode = if reparse { "NanoDoc: block copying available" } else { "NanoDoc: native text selection" };
                h.get_by_label(mode);
                if reparse {
                    assert!(h.query_by_label("NanoDoc: native text selection").is_none());
                }
                if let Some(directory) = std::env::var_os("NANOPDF_LOADING_QA_DIR") {
                    std::fs::create_dir_all(&directory).unwrap();
                    h.render()
                        .unwrap()
                        .save(std::path::Path::new(&directory).join(format!("loading-{enable_before_open}-{reparse}-{index}.png")))
                        .unwrap();
                }
                release.send(()).unwrap();
            }
            wait(&mut h, |h| h.state().pending_nanodoc.is_empty());
            h.run_steps(2);
            h.get_by_label("NanoDoc: block copying available");
            assert!(h.query_by_label("NanoDoc: downloading results…").is_none());
        }
        server.join().unwrap();
        h.state_mut().open_bytes("cached.pdf", Some("/synthetic/cached.pdf".into()), bytes).unwrap();
        wait(&mut h, |h| h.query_by_label("NanoDoc: block copying available (cached)").is_some());
        h.state_mut().set_option("nanodoc", "off").unwrap();
        h.run_steps(2);
        h.get_by_label("NanoDoc: native text selection");
        assert!(h.query_by_label("NanoDoc: block copying available (cached)").is_none());
    }
}

#[test]
fn nanodoc_settings_never_persist_or_debug_print_access_tokens() {
    let settings = NanoDocSettings { base_url: "https://example.test".to_owned(), access_token: "oat_sensitive-test-secret".to_owned() };
    assert!(!format!("{settings:?}").contains(&settings.access_token));
    let mut app = app("");
    app.set_nanodoc_settings(settings);
    assert!(!app.persist().contains("oat_sensitive-test-secret"));
}

#[test]
fn nanodoc_cache_survives_closing_an_inflight_tab_and_restarting_the_app() {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let (arrived, received) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(result().result_json.unwrap().to_string().as_bytes()).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let responses = [br#"{"job_id":7,"status":"completed"}"#.to_vec(), archive];
        let mut requests = Vec::new();
        for (index, response) in responses.into_iter().enumerate() {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("mock accept: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = Vec::new();
            loop {
                let mut buffer = [0u8; 8192];
                let count = socket.read(&mut buffer).unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                assert!(request.len() < 2 * 1024 * 1024);
                if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            requests.push(request);
            if index == 1 {
                arrived.send(()).unwrap();
                released.recv_timeout(Duration::from_secs(8)).unwrap();
            }
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", response.len()).unwrap();
            socket.write_all(&response).unwrap();
        }
        requests
    });
    let directory = std::env::temp_dir().join(format!("nanopdf-ui-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let settings = NanoDocSettings { base_url, access_token: "oat_ui-cache-fixture".into() };
    let mut app = NanoPdfApp::new();
    app.system_clipboard = false;
    app.set_nanodoc_cache_directory(directory.clone());
    app.set_nanodoc_settings(settings.clone());
    let bytes = app.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
    app.open_bytes("original.pdf", Some("/synthetic/original.pdf".into()), bytes.clone()).unwrap();
    received.recv_timeout(Duration::from_secs(8)).unwrap();
    app.close_tab(0);
    app.open_bytes("renamed.pdf", Some("/synthetic/renamed.pdf".into()), bytes.clone()).unwrap();
    app.open_bytes("copy.pdf", Some("/synthetic/copy.pdf".into()), bytes.clone()).unwrap();
    release.send(()).unwrap();
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !app.pending_nanodoc.is_empty() && Instant::now() < deadline {
        app.poll_pending_nanodoc(&ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.nanodoc_layers.len(), 2);
    assert!(app.nanodoc_cache_sources.values().all(|source| *source == "cache"));
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests.iter().filter(|request| request.starts_with(b"POST ")).count(), 1);
    drop(app);
    let mut restarted = NanoPdfApp::new();
    restarted.set_nanodoc_cache_directory(directory.clone());
    restarted.set_nanodoc_settings(settings);
    restarted.open_bytes("original.pdf", Some("/synthetic/original.pdf".into()), bytes).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !restarted.pending_nanodoc.is_empty() && Instant::now() < deadline {
        restarted.poll_pending_nanodoc(&ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
    let id = restarted.views[0].id;
    assert_eq!(restarted.nanodoc_cache_sources.get(&id), Some(&"cache"));
    assert!(restarted.nanodoc_document(id).is_some());
    // Optional visual acceptance using the real app shell and only synthetic content.
    if let Some(output) = std::env::var_os("NANOPDF_CACHE_QA_PNG") {
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| restarted);
        harness.run_steps(6);
        harness.render().unwrap().save(output).unwrap();
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn nanodoc_failed_cache_reparses_when_enabling_opening_or_restarting() {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    for failure in ["task", "result", "fresh_result"] {
        for trigger in ["enable", "open", "restart"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let settings =
                NanoDocSettings { base_url: format!("http://{}", listener.local_addr().unwrap()), access_token: "oat_retry-synthetic".into() };
            let archive = |json: serde_json::Value| {
                let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(json.to_string().as_bytes()).unwrap();
                zip.finish().unwrap().into_inner()
            };
            let completed = br#"{"job_id":8,"status":"completed"}"#.to_vec();
            let mut replies = if failure == "task" {
                vec![
                    ("200 OK", br#"{"job_id":7,"status":"queued"}"#.to_vec()),
                    ("503 Unavailable", Vec::new()),
                    ("200 OK", br#"{"job_id":7,"status":"failed"}"#.to_vec()),
                ]
            } else {
                vec![("200 OK", completed.clone()), ("200 OK", archive(serde_json::json!({"items":[]})))]
            };
            replies.extend([("200 OK", completed), ("200 OK", archive(result().result_json.unwrap()))]);
            let server = std::thread::spawn(move || {
                let mut requests = Vec::new();
                for (status, reply) in replies {
                    let deadline = Instant::now() + Duration::from_secs(8);
                    let mut socket = loop {
                        match listener.accept() {
                            Ok((socket, _)) => break socket,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            Err(_) => return requests,
                        }
                    };
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut request = Vec::new();
                    loop {
                        let mut buffer = [0u8; 8192];
                        let count = socket.read(&mut buffer).unwrap();
                        assert!(count > 0 && request.len() < 2 * 1024 * 1024);
                        request.extend_from_slice(&buffer[..count]);
                        if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                            let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                            if request.len() >= end + 4 + length {
                                break;
                            }
                        }
                    }
                    requests.push(request);
                    write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len()).unwrap();
                    socket.write_all(&reply).unwrap();
                }
                requests
            });
            let directory = std::env::temp_dir().join(format!("nanopdf-retry-{}-{failure}-{trigger}", std::process::id()));
            std::fs::create_dir(&directory).unwrap();
            let mut app = NanoPdfApp::new();
            app.system_clipboard = false;
            app.set_nanodoc_cache_directory(directory.clone());
            let bytes = app.session.create_blank(200.0, 200.0, 1).unwrap();
            if failure != "fresh_result" {
                // Also seed the receipts/payloads written by older application versions.
                let cache = nanodoc_client::NanoDocCache::persistent(directory.clone());
                let client = nanodoc_client::NanoDocClient::new(&settings.base_url, &settings.access_token).unwrap();
                let seeded =
                    cache.parse(&client, bytes.clone(), "failed.pdf", &nanodoc_client::NanoDocCache::credential_scope(&settings.access_token), false);
                assert_eq!(seeded.is_err(), failure == "task");
            }
            if trigger != "enable" {
                app.set_nanodoc_settings(settings.clone());
            }
            app.open_bytes("failed.pdf", Some("/synthetic/failed.pdf".into()), bytes.as_ref().clone()).unwrap();
            if trigger == "open" && failure == "result" {
                app.open_bytes("parallel.pdf", Some("/synthetic/parallel.pdf".into()), bytes.as_ref().clone()).unwrap();
            }
            if trigger == "enable" {
                app.set_nanodoc_settings(settings.clone());
            }
            let wait = |app: &mut NanoPdfApp| {
                let deadline = Instant::now() + Duration::from_secs(8);
                while !app.pending_nanodoc.is_empty() && Instant::now() < deadline {
                    app.poll_pending_nanodoc(&egui::Context::default());
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(app.pending_nanodoc.is_empty());
            };
            wait(&mut app);
            if failure == "fresh_result" {
                assert!(app.nanodoc_parse_failed(app.views[0].id));
                assert_eq!(app.nanodoc_cache.status().unwrap()["task_receipts"], 0);
                match trigger {
                    "enable" => {
                        app.set_nanodoc_settings(NanoDocSettings::default());
                        app.set_nanodoc_settings(settings.clone());
                    }
                    "open" => {
                        app.close_tab(0);
                        app.open_bytes("reopened.pdf", Some("/synthetic/reopened.pdf".into()), bytes.as_ref().clone()).unwrap();
                    }
                    _ => {
                        drop(app);
                        app = NanoPdfApp::new();
                        app.system_clipboard = false;
                        app.set_nanodoc_cache_directory(directory.clone());
                        app.set_nanodoc_settings(settings.clone());
                        app.open_bytes("restarted.pdf", Some("/synthetic/restarted.pdf".into()), bytes.as_ref().clone()).unwrap();
                    }
                }
                wait(&mut app);
            }
            let id = app.views[0].id;
            assert!(app.nanodoc_document(id).is_some(), "{failure}/{trigger} must recover automatically");
            assert!(!app.nanodoc_parse_failed(id));
            if failure == "result" {
                assert!(!app.toast.as_ref().is_some_and(|(message, _)| message.contains("no usable page-linked text or layout")));
            }
            assert!(app.nanodoc_cache_sources.values().any(|source| *source == "uploaded"));
            for view in &app.views {
                assert!(app.nanodoc_document(view.id).is_some());
                assert!(!app.nanodoc_parse_failed(view.id));
            }
            assert_eq!(app.session.get(id).unwrap().bytes.as_slice(), bytes.as_slice());
            let requests = server.join().unwrap();
            assert_eq!(requests.iter().filter(|request| request.starts_with(b"POST ")).count(), 2);
            std::fs::remove_dir_all(directory).unwrap();
        }
    }
}

#[test]
fn nanodoc_late_results_are_discarded_after_a_credential_change_or_document_edit() {
    for change in ["clear", "replace", "edit"] {
        let mut app = app("oat_synthetic");
        let id = app.views[0].id;
        let bytes = app.session.get(id).unwrap().bytes.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        app.pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
        if change != "edit" {
            let mut settings = NanoDocSettings::default();
            if change == "replace" {
                settings.access_token = "oat_replacement".to_owned();
            }
            app.set_nanodoc_settings(settings);
            let _ = sender.send(Ok(result().into()));
        } else {
            app.session.apply(id, Edit::InsertBlankPage { at: 1, width: 300.0, height: 400.0 }).unwrap();
            sender.send(Ok(result().into())).unwrap();
        }
        app.poll_pending_nanodoc(&egui::Context::default());
        assert!(app.pending_nanodoc.is_empty());
        assert!(app.nanodoc_layers.is_empty());
        app.views[0].select_text(0, 0, 0);
        assert_eq!(copy(&mut app).as_deref(), Some("native"));
    }
}

#[test]
fn nanodoc_uploads_open_snapshot_even_if_disk_file_changed_or_disappeared() {
    use std::io::{Read, Write};
    use std::time::Duration;

    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let directory = std::env::temp_dir().join(format!("nanopdf-upload-snapshot-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let fixture = Fixture(directory);
    let path = fixture.0.join("changed.pdf");
    for exists in [true, false] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (send, received) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => return,
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = Vec::new();
            loop {
                let mut buf = [0; 8192];
                let read = socket.read(&mut buf).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap();
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            send.send(request).unwrap();
        });
        let mut app = app("");
        let id = app.views[0].id;
        let snapshot = app.session.get(id).unwrap().bytes.clone();
        app.session.mark_saved(id, snapshot.clone(), None).unwrap();
        app.set_nanodoc_settings(NanoDocSettings { base_url: format!("http://{address}"), access_token: "oat_local-fixture".into() });
        if exists {
            std::fs::write(&path, b"unrelated disk revision").unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        app.start_nanodoc_parse(id, path.to_str().unwrap());
        let request = received.recv_timeout(Duration::from_secs(6));
        server.join().unwrap();
        let request = request.expect("the open snapshot must upload without rereading the disk file");
        assert!(request.windows(snapshot.len()).any(|part| part == snapshot.as_slice()), "upload must contain the exact opened PDF snapshot");
        assert!(!request.windows(b"unrelated disk revision".len()).any(|part| part == b"unrelated disk revision"));
    }
}

#[test]
fn nanodoc_blocks_preserve_native_selection_find_and_both_copy_paths() {
    let mut app = app("oat_synthetic");
    let id = app.views[0].id;
    let native = app.views[0].page_text(0).unwrap();
    assert!(app.apply_nanodoc_result(id, &result()));
    assert!(Arc::ptr_eq(&native, &app.views[0].page_text(0).unwrap()));
    assert_eq!(app.views[0].selected_text().as_deref(), Some("native"));
    assert_eq!(copy(&mut app).as_deref(), Some("native"));
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(Default::default(), |ui| assert!(app.copy_nanodoc_element(0, 0, ui.ctx())));
    out.textures_delta.clear();
    assert!(out.platform_output.commands.iter().any(|command| matches!(command,egui::OutputCommand::CopyText(text) if text=="OCR")));
    assert_eq!(app.views[0].selected_text().as_deref(), Some("native"));
    app.set_nanodoc_settings(NanoDocSettings::default());
    assert_eq!(app.views[0].selected_text().as_deref(), Some("native"));
    assert_eq!(copy(&mut app).as_deref(), Some("native"));
    assert!(app.nanodoc_document(id).is_none());
}
#[test]
fn nanodoc_blocks_do_not_replace_late_native_text_or_empty_results() {
    let mut app = app("oat_synthetic");
    let id = app.views[0].id;
    assert!(app.apply_nanodoc_result(id, &result()));
    app.views[0].texts.insert(0, native_text("late native"));
    app.views[0].select_text(0, 0, 0);
    assert_eq!(copy(&mut app).as_deref(), Some("late native"));
    assert!(!app.apply_nanodoc_result(id, &ParseResult { markdown: String::new(), result_json: Some(serde_json::json!({"items":[]})) }));
    assert_eq!(copy(&mut app).as_deref(), Some("late native"));
    assert!(app.nanodoc_document(id).unwrap().can_copy_element(0));
}

#[test]
fn nanodoc_block_copy_honours_pdf_copy_permissions() {
    let mut source = app("");
    let id = source.views[0].id;
    source
        .session
        .apply(id, Edit::Protect(nanopdf_engine::Protection { permissions_password: Some("owner".into()), copy: false, ..Default::default() }))
        .unwrap();
    let bytes = source.session.save_bytes(id).unwrap();
    let mut restricted = NanoPdfApp::new();
    restricted.system_clipboard = false;
    restricted.set_nanodoc_settings(NanoDocSettings { access_token: "oat_synthetic".into(), ..Default::default() });
    restricted.open_bytes("restricted.pdf", None, bytes.as_ref().clone()).unwrap();
    assert!(restricted.apply_nanodoc_result(restricted.views[0].id, &result()));
    let mut out = egui::Context::default().run_ui(Default::default(), |ui| assert!(!restricted.copy_nanodoc_element(0, 0, ui.ctx())));
    out.textures_delta.clear();
    assert!(out.platform_output.commands.is_empty());
    assert!(restricted.toast.is_some());
}

#[test]
fn nanodoc_copy_toast_and_layout_checkbox_follow_ui_language() {
    let previous = crate::i18n::current();
    for (code, expected_toast, expected_checkbox) in [
        ("en", "Copied", "Show NanoDoc layout blocks"),
        ("zh-hans", "已复制", "显示 NanoDoc 内容区域"),
        ("zh-hant", "已複製", "顯示 NanoDoc 內容區域"),
    ] {
        let lang = crate::i18n::Lang::from_code(code).unwrap();
        let mut app = app("oat_synthetic");
        app.set_option("language", code).unwrap();
        assert!(app.apply_nanodoc_result(app.views[0].id, &result()));
        crate::i18n::set_current(lang);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| assert!(app.copy_nanodoc_element(0, 0, ui.ctx())));
        out.textures_delta.clear();
        assert_eq!(app.toast.as_ref().map(|(text, _)| text.as_str()), Some(expected_toast), "{code}");

        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
        h.run_steps(2);
        assert!(egui_kittest::kittest::Queryable::query_by_label(&h, expected_checkbox).is_some(), "{code}: missing {expected_checkbox:?}");
    }
    crate::i18n::set_current(previous);
}

fn oversized_valid_pdf() -> Vec<u8> {
    let mut pdf = Vec::with_capacity(nanodoc_client::MAX_UPLOAD_BYTES + 1024);
    pdf.extend_from_slice(b"%PDF-1.4\n%");
    pdf.resize(pdf.len() + nanodoc_client::MAX_UPLOAD_BYTES, b' ');
    pdf.push(b'\n');
    let off1 = pdf.len();
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let off2 = pdf.len();
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    let off3 = pdf.len();
    pdf.extend_from_slice(b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>\nendobj\n");
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!(
            "xref\n0 4\n0000000000 65535 f \n{off1:010} 00000 n \n{off2:010} 00000 n \n{off3:010} 00000 n \ntrailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .as_bytes(),
    );
    assert!(pdf.len() > nanodoc_client::MAX_UPLOAD_BYTES);
    pdf
}

#[test]
fn oversized_document_limit_toast_does_not_bleed_into_subsequent_normal_documents() {
    use egui_kittest::{Harness, kittest::Queryable};
    let previous = crate::i18n::current();
    crate::i18n::set_current(crate::i18n::Lang::EN);

    let mut app = NanoPdfApp::new();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    let settings = NanoDocSettings { base_url: "http://127.0.0.1:1".into(), access_token: "oat_oversized-test".into() };
    app.set_nanodoc_settings(settings.clone());

    // 1. Opening an oversized (> 200 MiB) PDF fails synchronously without spawning a worker
    //    and displays the upload-limit toast while that oversized tab is active.
    app.open_bytes("oversized.pdf", Some("/synthetic/oversized.pdf".into()), oversized_valid_pdf()).unwrap();
    let oversized_id = app.views[0].id;
    assert!(app.pending_nanodoc.is_empty(), "oversized PDF must be rejected before spawning a worker");
    assert_eq!(app.nanodoc_failure(oversized_id), Some(&NanoDocFailureKind::FileTooLarge));
    assert_eq!(app.toast.as_ref().map(|(t, _)| t.as_str()), Some("NanoDoc: File exceeds the 200 MiB limit"));

    // 2. Opening a normal document immediately clears the oversized document's toast
    //    and enhances the normal document independently.
    let normal_bytes = app.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
    app.open_bytes("normal.pdf", Some("/synthetic/normal.pdf".into()), normal_bytes).unwrap();
    let normal_id = app.views[1].id;
    assert_eq!(app.active, Some(1));
    assert!(app.toast.is_none(), "opening a normal tab must clear the previous document's limit toast");
    assert_eq!(app.pending_nanodoc.len(), 1);
    assert_eq!(app.pending_nanodoc[0].id, normal_id);

    // 3. Re-enabling NanoDoc while the oversized tab remains open in the background must not
    //    pop the upload-limit toast over the active normal tab, while preserving the failure badge on tab 0.
    app.set_nanodoc_settings(NanoDocSettings::default());
    app.set_nanodoc_settings(settings.clone());
    assert!(app.toast.is_none(), "background oversized tab must not notify over the active normal tab");
    assert_eq!(app.nanodoc_failure(oversized_id), Some(&NanoDocFailureKind::FileTooLarge));
    assert_eq!(app.pending_nanodoc.len(), 1);
    assert_eq!(app.pending_nanodoc[0].id, normal_id);
    app.pending_nanodoc.clear();
    assert!(app.apply_nanodoc_result(normal_id, &result()));
    assert!(app.nanodoc_document(normal_id).is_some());

    // 4. Switching to the oversized tab shows its persistent toolbar warning badge, and toggling
    //    NanoDoc on while the oversized tab is active pops the toast and clears it upon switching
    //    back to the normal tab in the UI.
    app.active = Some(0);
    app.set_nanodoc_settings(NanoDocSettings::default());
    app.set_nanodoc_settings(settings);
    app.pending_nanodoc.clear();
    assert!(app.apply_nanodoc_result(normal_id, &result()));
    assert_eq!(app.toast.as_ref().map(|(t, _)| t.as_str()), Some("NanoDoc: File exceeds the 200 MiB limit"));
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(2);
    h.get_by_label("NanoDoc: file too large");
    h.state_mut().active = Some(1);
    h.run_steps(2);
    assert!(h.state().toast.is_none());
    h.get_by_label("NanoDoc: block copying available");

    // 5. An asynchronous background-tab failure in poll_pending_nanodoc must also keep its failure
    //    scoped to its own tab without hijacking the active tab's toast.
    let (sender, receiver) = std::sync::mpsc::channel();
    let oversized_bytes = h.state().session.get(oversized_id).unwrap().bytes.clone();
    h.state_mut().pending_nanodoc.push(crate::PendingNanoDoc {
        id: oversized_id,
        bytes: oversized_bytes,
        receiver,
        progress: Default::default(),
        retrying: false,
    });
    sender
        .send(Err(nanodoc_client::ParseError {
            stage: nanodoc_client::ParseStage::Downloading,
            kind: nanodoc_client::ParseErrorKind::ResultLimit("ZIP download exceeds 32 MiB"),
            message: "NanoDoc limit exceeded: ZIP download exceeds 32 MiB".into(),
        }))
        .unwrap();
    h.run_steps(2);
    assert!(h.state().toast.is_none(), "background tab parse error must not overwrite the active normal tab");
    assert_eq!(h.state().nanodoc_failure(oversized_id), Some(&NanoDocFailureKind::ResultLimitExceeded("ZIP download exceeds 32 MiB")));

    crate::i18n::set_current(previous);
}

#[test]
fn session_memory_limit_records_failure_without_retry_loop() {
    let previous = crate::i18n::current();
    crate::i18n::set_current(crate::i18n::Lang::EN);

    let mut app = app("oat_synthetic");
    app.set_option("language", "en").unwrap();
    let make_large_result = |ch: &str| ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "text": ch.repeat(15 * 1024 * 1024)
        }]})),
    };
    for (index, ch) in ["a", "b", "c", "d"].into_iter().enumerate() {
        if index > 0 {
            let bytes = app.session.create_blank(200.0, 200.0, 1).unwrap();
            app.open_bytes(&format!("doc-{index}.pdf"), None, bytes.as_ref().clone()).unwrap();
        }
        assert!(app.apply_nanodoc_result(app.views[index].id, &make_large_result(ch)));
    }

    let fifth_bytes = app.session.create_blank(200.0, 200.0, 1).unwrap();
    app.open_bytes("fifth.pdf", None, fifth_bytes.as_ref().clone()).unwrap();
    let fifth_id = app.views[4].id;
    let fifth_bytes = app.session.get(fifth_id).unwrap().bytes.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_nanodoc.push(crate::PendingNanoDoc { id: fifth_id, bytes: fifth_bytes, receiver, progress: Default::default(), retrying: false });
    sender.send(Ok(make_large_result("e").into())).unwrap();
    app.poll_pending_nanodoc(&egui::Context::default());
    assert!(app.pending_nanodoc.is_empty());
    assert_eq!(app.nanodoc_failure(fifth_id), Some(&NanoDocFailureKind::ResultLimitExceeded("64 MiB per session")));
    assert_eq!(
        app.toast.as_ref().map(|(t, _)| t.as_str()),
        Some("NanoDoc memory limit exceeded: 64 MiB per session. Existing reading data is retained.")
    );

    crate::i18n::set_current(previous);
}

#[test]
fn reparse_resumes_only_after_failure_on_unmodified_file_and_uploads_normally_or_after_edit() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(result().result_json.unwrap().to_string().as_bytes()).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let responses = vec![
        ("200 OK", br#"{"job_id":71,"status":"queued"}"#.to_vec()),
        ("504 Gateway Timeout", Vec::new()),
        ("200 OK", br#"{"job_id":71,"status":"completed"}"#.to_vec()),
        ("200 OK", archive.clone()),
        ("200 OK", br#"{"job_id":72,"status":"completed"}"#.to_vec()),
        ("200 OK", archive.clone()),
        ("200 OK", br#"{"job_id":73,"status":"queued"}"#.to_vec()),
        ("504 Gateway Timeout", Vec::new()),
        ("200 OK", br#"{"job_id":74,"status":"completed"}"#.to_vec()),
        ("200 OK", archive),
    ];

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, body) in responses {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = Vec::new();
            loop {
                let mut buf = [0; 8192];
                let read = socket.read(&mut buf).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            requests.push(request);
            write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            socket.write_all(&body).unwrap();
        }
        requests
    });

    let directory = std::env::temp_dir().join(format!("nanopdf-reparse-boundary-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let mut app = NanoPdfApp::new();
    app.system_clipboard = false;
    app.set_nanodoc_cache_directory(directory.clone());
    app.set_nanodoc_settings(NanoDocSettings { base_url: format!("http://{address}"), access_token: "oat_ui-reparse-boundary".into() });
    let bytes = app.session.create_blank(200.0, 200.0, 1).unwrap().as_ref().clone();
    app.open_bytes("boundary.pdf", Some("/synthetic/boundary.pdf".into()), bytes).unwrap();
    let id = app.views[0].id;
    let ctx = egui::Context::default();
    let wait = |app: &mut NanoPdfApp| {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !app.pending_nanodoc.is_empty() && Instant::now() < deadline {
            app.poll_pending_nanodoc(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.pending_nanodoc.is_empty());
    };

    // 1. Initial attempt fails with 504 -> failure recorded as Timeout.
    wait(&mut app);
    assert_eq!(app.nanodoc_failure(id), Some(&NanoDocFailureKind::Timeout));

    // 2. Reparse after timeout on unmodified file resumes job 71 without uploading.
    app.reparse_nanodoc_current_file().unwrap();
    wait(&mut app);
    assert_eq!(app.nanodoc_cache_sources.get(&id), Some(&"resumed"));
    assert!(app.nanodoc_failure(id).is_none());

    // 3. Normal reparse (no prior failure) uploads a fresh job 72.
    app.reparse_nanodoc_current_file().unwrap();
    wait(&mut app);
    assert_eq!(app.nanodoc_cache_sources.get(&id), Some(&"uploaded"));

    // 4. After a failure, modifying & saving the file forces uploading job 74 instead of resuming job 73.
    app.reparse_nanodoc_current_file().unwrap();
    wait(&mut app);
    assert_eq!(app.nanodoc_failure(id), Some(&NanoDocFailureKind::Timeout));

    app.session
        .apply(
            id,
            nanopdf_engine::Edit::AddText {
                page: 0,
                text: nanopdf_engine::AddedText { text: "Edited".into(), rect: [20.0, 20.0, 80.0, 34.0], size: 10.0, ..Default::default() },
            },
        )
        .unwrap();
    let saved = app.session.save_bytes(id).unwrap();
    app.session.mark_saved(id, saved, None).unwrap();
    assert!(app.nanodoc_failure(id).is_none());

    app.reparse_nanodoc_current_file().unwrap();
    wait(&mut app);
    assert_eq!(app.nanodoc_cache_sources.get(&id), Some(&"uploaded"));

    let requests = server.join().unwrap();
    assert_eq!(requests.iter().filter(|request| request.starts_with(b"POST ")).count(), 4);
    std::fs::remove_dir_all(directory).unwrap();
}
