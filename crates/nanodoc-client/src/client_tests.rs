use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use zip::write::SimpleFileOptions;

#[path = "cache_tests.rs"]
mod cache;
#[path = "diff_tests.rs"]
mod diff_tests;

const TEST_KEY: &str = "oat_local-test-not-a-credential";

struct Server {
    base: String,
    requests: mpsc::Receiver<Vec<u8>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(replies: Vec<Vec<u8>>) -> Self {
        Self::with_reader(replies, read_request)
    }

    fn with_reader(replies: Vec<Vec<u8>>, read: fn(&mut TcpStream) -> Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}/nanodoc", listener.local_addr().unwrap());
        let (sender, requests) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for reply in replies {
                let deadline = std::time::Instant::now() + Duration::from_secs(4);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                sender.send(read(&mut socket)).unwrap();
                let _ = socket.write_all(&reply);
            }
        });
        Self { base, requests, thread: Some(thread) }
    }

    fn client(&self) -> NanoDocClient {
        NanoDocClient::new(&self.base, TEST_KEY).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            // A failed request already fails its test; never double-panic in Drop.
            let _ = thread.join();
        }
    }
}

fn read_request(socket: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    loop {
        let mut buffer = [0u8; 4096];
        let size = socket.read(&mut buffer).unwrap();
        if size == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..size]);
        assert!(request.len() < 2 * MIB);
        if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
            let length = headers.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok()).unwrap_or(0);
            if request.len() >= end + 4 + length {
                break;
            }
        }
    }
    request
}

fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n", body.len()).into_bytes();
    response.extend_from_slice(body);
    response
}

fn json(body: serde_json::Value) -> Vec<u8> {
    response("200 OK", "Content-Type: application/json\r\n", body.to_string().as_bytes())
}

fn snapshot() -> Arc<Vec<u8>> {
    Arc::new(b"%PDF-1.7\nexact reader snapshot\n%%EOF".to_vec())
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

#[test]
fn snapshot_round_trip_uses_bearer_file_field_and_sanitized_name() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"{\"items\":[]}").unwrap();
    let zip = zip.finish().unwrap().into_inner();
    let server = Server::new(vec![json(serde_json::json!({"job_id":7,"status":"completed"})), response("200 OK", "", &zip)]);
    let original = snapshot();
    let result = server.client().parse_snapshot_blocking(original.clone(), "/private/directory/report.pdf").unwrap();
    assert!(result.result_json.is_some());
    let upload = server.requests.recv().unwrap();
    let text = String::from_utf8_lossy(&upload);
    assert!(text.starts_with("POST /nanodoc/web/parse HTTP/1.1"));
    assert!(text.contains(&format!("authorization: Bearer {TEST_KEY}")));
    assert_eq!(text.matches("; name=\"").count(), 1, "Web uploads contain only the file field");
    assert!(text.contains("name=\"file\"; filename=\"report.pdf\""));
    assert!(!text.contains("/private/"));
    assert!(upload.windows(original.len()).any(|bytes| bytes == original.as_slice()));
    assert!(String::from_utf8_lossy(&server.requests.recv().unwrap()).starts_with("GET /nanodoc/web/parse/7/result "));
}

// Drain large bodies instead of keeping another PDF-sized allocation in the mock.
fn read_web_limit_request(socket: &mut TcpStream) -> Vec<u8> {
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        socket.read_exact(&mut byte).unwrap();
        headers.push(byte[0]);
        assert!(headers.len() < 16 * 1024);
    }
    let text = String::from_utf8_lossy(&headers).to_ascii_lowercase();
    let length = text.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<u64>().ok()).unwrap_or(0);
    if text.starts_with("post ") {
        assert!(text.starts_with("post /nanodoc/web/parse "));
        assert!(length > 200 * MIB as u64 && length < 201 * MIB as u64, "multipart includes the full 200 MiB PDF plus framing");
    }
    assert_eq!(std::io::copy(&mut socket.take(length), &mut std::io::sink()).unwrap(), length);
    headers
}

#[test]
fn web_upload_limit_accepts_200_mib_for_parse_submit_and_cache() {
    let bytes = Arc::new(vec![0; 200 * MIB]);
    let job = || json(serde_json::json!({"job_id":7,"status":"completed"}));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(br#"{"items":[]}"#).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let result = || response("200 OK", "", &archive);
    let server = Server::with_reader(vec![job(), result(), job(), job(), result()], read_web_limit_request);
    let client = server.client();
    assert!(client.parse_snapshot_blocking(bytes.clone(), "large.pdf").unwrap().result_json.is_some());
    assert_eq!(client.submit_snapshot_blocking(bytes.clone(), "large.pdf").unwrap().id(), "7");
    let cache = crate::NanoDocCache::default();
    assert_eq!(cache.parse(&client, bytes.clone(), "large.pdf", "account", false).unwrap().source, "uploaded");
    assert_eq!(cache.parse(&client, bytes, "large.pdf", "account", false).unwrap().source, "cache");
    assert_eq!(server.requests.try_iter().filter(|request| request.starts_with(b"POST ")).count(), 3);
}

#[test]
fn web_upload_limit_rejects_empty_and_over_200_mib_before_network() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let client = NanoDocClient::new(format!("http://{}", listener.local_addr().unwrap()), TEST_KEY).unwrap();
    let cache = crate::NanoDocCache::default();
    for bytes in [Arc::new(Vec::new()), Arc::new(vec![0; 200 * MIB + 1])] {
        let error = client.parse_snapshot_blocking(bytes.clone(), "invalid.pdf").unwrap_err();
        assert!(matches!(error, Error::Limit(_)) && error.to_string().contains("200 MiB"));
        let error = client.submit_snapshot_blocking(bytes.clone(), "invalid.pdf").err().unwrap();
        assert!(matches!(error, Error::Limit(_)) && error.to_string().contains("200 MiB"));
        let error = cache.parse(&client, bytes, "invalid.pdf", "account", false).err().unwrap();
        assert!(error.contains("200 MiB"));
    }
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn redirects_are_not_followed_with_credentials_or_pdf_data() {
    let server = Server::new(vec![response("307 Temporary Redirect", "Location: /must-not-follow\r\n", b"")]);
    assert!(matches!(server.client().parse_snapshot_blocking(snapshot(), "document.pdf"), Err(Error::Http(status)) if status.as_u16() == 307));
    assert!(server.requests.recv().is_ok());
    assert!(server.requests.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn api_keys_require_browser_sign_in_before_any_network_request() {
    let error = NanoDocClient::new("http://127.0.0.1:1/nanodoc", "ak-legacy-secret").err().unwrap();
    assert!(error.to_string().contains("sign in"));
    assert!(!format!("{error} {error:?}").contains("ak-legacy-secret"));
}

#[test]
fn expired_host_access_token_does_not_fall_back_to_the_public_api() {
    let server = Server::new(vec![response("401 Unauthorized", "", TEST_KEY.as_bytes())]);
    let error = server.client().parse_snapshot_blocking(snapshot(), "synthetic.pdf").unwrap_err();
    assert!(error.to_string().contains("sign in again"));
    assert!(!format!("{error} {error:?}").contains(TEST_KEY));
    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with(b"POST /nanodoc/web/parse "));
}

#[test]
fn existing_jobs_resume_through_web_without_uploading() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"{\"items\":[]}").unwrap();
    let archive = zip.finish().unwrap().into_inner();
    // Web replies are plain JSON, whereas the old public API used an envelope.
    let server = Server::new(vec![json(serde_json::json!({"job_id":7,"status":"completed"})), response("200 OK", "", &archive)]);
    assert!(runtime().block_on(server.client().resume_job("7")).unwrap().result_json.is_some());
    let requests: Vec<_> = server.requests.try_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].starts_with("GET /nanodoc/web/parse/7?wait_seconds=1 "));
    assert!(requests[1].starts_with("GET /nanodoc/web/parse/7/result "));
    assert!(requests.iter().all(|r| r.contains(&format!("authorization: Bearer {TEST_KEY}")) && r.starts_with("GET /nanodoc/web/parse/")));
}

#[test]
fn malicious_job_ids_and_error_messages_are_never_followed_or_echoed() {
    for job in [
        serde_json::json!({"job_id":"../../other","status":"completed"}),
        serde_json::json!({"job_id":-1,"status":"completed"}),
        serde_json::json!({"job_id":1,"status":"failed","error_message":TEST_KEY}),
        serde_json::json!({"job_id":1,"status":TEST_KEY}),
        serde_json::json!({"job_id":1,"status":{"secret":TEST_KEY}}),
    ] {
        let server = Server::new(vec![json(job)]);
        let error = server.client().parse_snapshot_blocking(snapshot(), "document.pdf").unwrap_err();
        assert!(!format!("{error} {error:?}").contains(TEST_KEY));
    }
}

#[test]
fn public_api_envelope_and_poll_identity_change_are_rejected() {
    let server = Server::new(vec![json(serde_json::json!({"code":500,"data":{"job_id":1,"status":"completed"}}))]);
    assert!(matches!(server.client().parse_snapshot_blocking(snapshot(), "document.pdf"), Err(Error::Json)));
    let server =
        Server::new(vec![json(serde_json::json!({"job_id":1,"status":"queued"})), json(serde_json::json!({"job_id":2,"status":"completed"}))]);
    assert!(matches!(server.client().parse_snapshot_blocking(snapshot(), "document.pdf"), Err(Error::Protocol(_))));
    assert!(String::from_utf8_lossy(&server.requests.recv().unwrap()).starts_with("POST "));
    assert!(String::from_utf8_lossy(&server.requests.recv().unwrap()).starts_with("GET /nanodoc/web/parse/1?wait_seconds=1 "));
}

#[test]
fn response_budget_checks_declared_and_chunked_actual_lengths() {
    for reply in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\n12345\r\n5\r\n67890\r\n0\r\n\r\n".to_vec(),
    ] {
        let server = Server::new(vec![reply]);
        let error = runtime().block_on(async {
            let response = server.client().http.get(&server.base).send().await.unwrap();
            read_response(response, 8).await.unwrap_err()
        });
        assert!(matches!(error, Error::Limit(_)));
    }
}

#[test]
fn parsing_deadline_covers_polling() {
    let server = Server::new(vec![json(serde_json::json!({"job_id":1,"status":"queued"}))]);
    let error = runtime().block_on(server.client().parse_snapshot_with_deadline(snapshot(), "document.pdf", Duration::from_millis(50))).unwrap_err();
    assert!(matches!(error, Error::Timeout));
}

#[test]
fn missing_key_and_unsafe_gateway_configuration_fail_before_network() {
    for url in [
        "file:///private/document",
        "http://example.com",
        "https://user:password@example.com",
        "https://example.com?key=secret",
        "https://example.com/#secret",
    ] {
        assert!(NanoDocClient::new(url, TEST_KEY).is_err());
    }
    for key in ["", " \t\n", "key\r\nheader", "ak-\u{7f}"] {
        assert!(NanoDocClient::new("https://example.test/nanodoc", key).is_err());
    }
    assert!(NanoDocClient::new("http://127.0.0.1:1", TEST_KEY).is_ok());
    assert!(NanoDocClient::new("http://[::1]:1", TEST_KEY).is_ok());
}

#[test]
fn desktop_auth_retries_upload_poll_and_download_once_with_rotated_tokens() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"{\"items\":[]}").unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let tokens =
        |version| json(serde_json::json!({"access_token":format!("oat-{version}"),"refresh_token":format!("ort-{version}"),"expires_in":3600}));
    let job = |status| json(serde_json::json!({"job_id":7,"status":status}));
    let denied = || response("401 Unauthorized", "", b"");
    for stage in ["upload", "poll", "download"] {
        let mut replies = vec![tokens(0)];
        if stage == "upload" {
            replies.extend([denied(), tokens(1)]);
        }
        replies.push(job(if stage == "poll" { "queued" } else { "completed" }));
        if stage == "poll" {
            replies.extend([denied(), tokens(1), job("completed")]);
        }
        if stage == "download" {
            replies.extend([denied(), tokens(1)]);
        }
        replies.push(response("200 OK", "", &archive));
        let server = Server::new(replies);
        let auth = crate::NanoDocAuth::from_refresh_token(&server.base, "ort-saved").unwrap();
        let client = NanoDocClient::new_with_auth(&server.base, auth.clone()).unwrap();
        assert!(client.parse_snapshot_blocking(snapshot(), "synthetic.pdf").unwrap().result_json.is_some());
        assert_eq!(auth.refresh_token(), "ort-1");
        let requests: Vec<_> = server.requests.try_iter().map(|r| String::from_utf8_lossy(&r).into_owned()).collect();
        assert!(requests.iter().all(|r| {
            let allowed =
                r.starts_with("POST /nanodoc/oauth/token ") || r.starts_with("POST /nanodoc/web/parse ") || r.starts_with("GET /nanodoc/web/parse/");
            allowed && (!r.starts_with("POST /nanodoc/web/parse ") || r.matches("; name=\"").count() == 1 && r.contains("; name=\"file\""))
        }));
        let token_requests: Vec<_> = requests.iter().filter(|r| r.starts_with("POST /nanodoc/oauth/token")).collect();
        assert_eq!(token_requests.len(), 2);
        assert!(token_requests.iter().all(|r| r.contains("client_id=nanodoc-desktop") && !r.contains("resource=")));
        assert!(requests.iter().all(|r| !r.contains(crate::OAUTH_SESSION_BEARER) && !r.to_ascii_lowercase().contains("cookie:")));
        assert!(requests.last().unwrap().contains("authorization: Bearer oat-1"));
        if stage == "upload" {
            let uploads: Vec<_> = requests.iter().filter(|r| r.starts_with("POST /nanodoc/web/parse ")).collect();
            assert_eq!(uploads.len(), 2);
            assert!(uploads.iter().all(|r| r.contains("exact reader snapshot")));
        }
    }
}

#[test]
fn desktop_auth_never_sends_credentials_to_a_different_deployment() {
    let auth = crate::NanoDocAuth::from_refresh_token("https://account.example.test/nanodoc", "ort-synthetic").unwrap();
    assert!(NanoDocClient::new_with_auth("https://other.example.test/nanodoc", auth.clone()).is_err());
    assert!(NanoDocClient::new_with_auth("https://account.example.test/other", auth.clone()).is_err());
    assert!(NanoDocClient::new_with_auth("https://account.example.test/nanodoc/", auth).is_ok());
    assert!(NanoDocClient::new("https://account.example.test/nanodoc", crate::OAUTH_SESSION_BEARER).is_err());
}

#[test]
fn web_upload_error_codes_classify_without_echoing_server_messages() {
    let server = Server::new(vec![
        response(
            "400 Bad Request",
            "Content-Type: application/json\r\n",
            serde_json::json!({"error":{"code":"INVALID_REQUEST","message":TEST_KEY}}).to_string().as_bytes(),
        ),
        response(
            "400 Bad Request",
            "Content-Type: application/json\r\n",
            serde_json::json!({"error":{"code":"ENCRYPTED_DOCUMENT","message":TEST_KEY}}).to_string().as_bytes(),
        ),
        response(
            "429 Too Many Requests",
            "Content-Type: application/json\r\n",
            serde_json::json!({"error":{"code":"RATE_LIMITED","message":TEST_KEY}}).to_string().as_bytes(),
        ),
        response(
            "400 Bad Request",
            "Content-Type: application/json\r\n",
            serde_json::json!({"error":{"code":TEST_KEY,"message":TEST_KEY}}).to_string().as_bytes(),
        ),
        response("400 Bad Request", "", TEST_KEY.as_bytes()),
    ]);
    let client = server.client();
    let cache = crate::NanoDocCache::default();

    let invalid = cache.parse_detailed(&client, snapshot(), "bad.pdf", "account", false).err().unwrap();
    assert_eq!(invalid.stage, ParseStage::Uploading);
    assert_eq!(invalid.kind, ParseErrorKind::InvalidDocument);
    assert!(!invalid.message.contains(TEST_KEY));

    let encrypted = cache.parse_detailed(&client, snapshot(), "enc.pdf", "account", false).err().unwrap();
    assert_eq!(encrypted.stage, ParseStage::Uploading);
    assert_eq!(encrypted.kind, ParseErrorKind::EncryptedDocument);
    assert!(!encrypted.message.contains(TEST_KEY));

    let rate_limited = cache.parse_detailed(&client, snapshot(), "rate.pdf", "account", false).err().unwrap();
    assert_eq!(rate_limited.stage, ParseStage::Uploading);
    assert_eq!(rate_limited.kind, ParseErrorKind::RateLimited);
    assert!(!rate_limited.message.contains(TEST_KEY));

    for filename in ["unknown-code.pdf", "non-json.pdf"] {
        let error = client.parse_snapshot_blocking(snapshot(), filename).unwrap_err();
        assert!(matches!(error, Error::Http(status) if status.as_u16() == 400), "{error:?}");
        assert!(!format!("{error} {error:?}").contains(TEST_KEY));
    }
}
