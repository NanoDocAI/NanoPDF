#![cfg(not(target_arch = "wasm32"))]
use nanodoc_client::{IpRegionClient, NanoDocAccount, NanoDocLoginMethod, NanoDocSettings, NanoDocSite, RegionLookupError};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct Reply {
    head: Vec<u8>,
    body: Vec<u8>,
    before_headers: Duration,
    before_body: Duration,
}

impl Reply {
    fn json(body: &str) -> Self {
        Self::http("200 OK", "", body)
    }

    fn http(status: &str, headers: &str, body: &str) -> Self {
        Self {
            head: format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
                body.len()
            )
            .into_bytes(),
            body: body.as_bytes().to_vec(),
            before_headers: Duration::ZERO,
            before_body: Duration::ZERO,
        }
    }
}

struct Server {
    endpoint: String,
    requests: mpsc::Receiver<String>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/country", listener.local_addr().unwrap());
        let (sender, requests) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for reply in replies {
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                socket.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut bytes = Vec::new();
                while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    let mut buffer = [0; 1024];
                    let size = socket.read(&mut buffer).unwrap();
                    assert!(size > 0 && bytes.len() < 8192);
                    bytes.extend_from_slice(&buffer[..size]);
                }
                sender.send(String::from_utf8(bytes).unwrap()).unwrap();
                std::thread::sleep(reply.before_headers);
                let _ = socket.write_all(&reply.head);
                std::thread::sleep(reply.before_body);
                let _ = socket.write_all(&reply.body);
            }
        });
        Self { endpoint, requests, thread: Some(thread) }
    }

    fn client(&self) -> IpRegionClient {
        IpRegionClient::with_endpoint(&self.endpoint, Duration::from_secs(2)).unwrap()
    }

    /// Each connection represents one egress route. Reusing it keeps the old country.
    fn country_per_connection() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/country", listener.local_addr().unwrap());
        let (sender, requests) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for country in ["CN", "US"] {
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                socket.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
                loop {
                    let mut bytes = Vec::new();
                    while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                        let mut buffer = [0; 1024];
                        match socket.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(size) => bytes.extend_from_slice(&buffer[..size]),
                            Err(_) => return,
                        }
                        assert!(bytes.len() <= 8192);
                    }
                    if bytes.is_empty() {
                        break;
                    }
                    assert!(bytes.ends_with(b"\r\n\r\n"));
                    sender.send(String::from_utf8(bytes).unwrap()).unwrap();
                    let body = serde_json::json!({"country":country}).to_string();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                        body.len()
                    );
                    if socket.write_all(head.as_bytes()).and_then(|()| socket.write_all(body.as_bytes())).is_err() {
                        return;
                    }
                }
            }
        });
        Self { endpoint, requests, thread: Some(thread) }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            // A test failure must not become a second panic during cleanup.
            let _ = thread.join();
        }
    }
}

#[test]
fn cn_selects_domestic_wechat_and_other_countries_select_international_google() {
    for (country, site, method) in [
        ("CN", NanoDocSite::Domestic, NanoDocLoginMethod::Wechat),
        (" cn ", NanoDocSite::Domestic, NanoDocLoginMethod::Wechat),
        ("US", NanoDocSite::International, NanoDocLoginMethod::Google),
        ("de", NanoDocSite::International, NanoDocLoginMethod::Google),
        ("HK", NanoDocSite::International, NanoDocLoginMethod::Google),
        ("MO", NanoDocSite::International, NanoDocLoginMethod::Google),
        ("TW", NanoDocSite::International, NanoDocLoginMethod::Google),
    ] {
        let server = Server::new(vec![Reply::json(&serde_json::json!({"ip":"192.0.2.1", "country":country}).to_string())]);
        let selection = server.client().lookup_blocking().unwrap();
        assert_eq!(selection.country_code(), country.trim().to_ascii_uppercase());
        assert_eq!(selection.site(), site);
        assert_eq!(selection.login_method(), method);
        let request = server.requests.recv_timeout(Duration::from_secs(1)).unwrap().to_ascii_lowercase();
        assert!(request.starts_with("get /country http/1.1\r\n"));
        assert!(request.contains("accept: application/json\r\n"));
        assert!(!request.contains("authorization:") && !request.contains("cookie:"));
    }
}

#[test]
fn invalid_responses_never_default_to_an_international_site() {
    for body in [
        "",
        "not JSON",
        "<html>unavailable</html>",
        "null",
        "[]",
        "{}",
        r#"{"country":null}"#,
        r#"{"country":42}"#,
        r#"{"country":""}"#,
        r#"{"country":"  "}"#,
        r#"{"country":"CHN"}"#,
        r#"{"country":"ZZ"}"#,
        r#"{"country":"XX"}"#,
        r#"{"country":"C1"}"#,
        r#"{"country":"中国"}"#,
        r#"{"country":"ＣＮ"}"#,
        r#"{"country":"CN","country":"US"}"#,
    ] {
        let server = Server::new(vec![Reply::json(body)]);
        assert!(matches!(server.client().lookup_blocking(), Err(RegionLookupError::InvalidResponse)), "{body}");
    }
}

#[test]
fn http_failures_and_redirects_are_reported_without_server_messages() {
    for status in ["302 Found", "400 Bad Request", "429 Too Many Requests", "503 Service Unavailable"] {
        let server = Server::new(vec![Reply::http(status, "Location: /must-not-follow\r\n", r#"{"country":"CN","error":"secret-from-server"}"#)]);
        let error = server.client().lookup_blocking().unwrap_err();
        assert!(matches!(error, RegionLookupError::Http(code) if code.as_str() == status.split_whitespace().next().unwrap()));
        assert!(!format!("{error} {error:?}").contains("secret-from-server"));
    }
}

#[test]
fn timeouts_cover_both_headers_and_body() {
    for body_delay in [false, true] {
        let mut reply = Reply::json(r#"{"country":"CN"}"#);
        if body_delay {
            reply.before_body = Duration::from_millis(400);
        } else {
            reply.before_headers = Duration::from_millis(400);
        }
        let server = Server::new(vec![reply]);
        let client = IpRegionClient::with_endpoint(&server.endpoint, Duration::from_millis(100)).unwrap();
        let start = Instant::now();
        assert!(matches!(client.lookup_blocking(), Err(RegionLookupError::Timeout)));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}

#[test]
fn transport_failure_is_actionable_and_does_not_echo_the_url() {
    let server = Server::new(vec![Reply { head: Vec::new(), body: Vec::new(), before_headers: Duration::ZERO, before_body: Duration::ZERO }]);
    let error = server.client().lookup_blocking().unwrap_err();
    assert!(matches!(error, RegionLookupError::Request(_)));
    assert!(!format!("{error} {error:?}").contains(&server.endpoint));
}

#[test]
fn bounds_apply_to_declared_and_streamed_response_sizes() {
    for chunked in [false, true] {
        let mut reply = Reply::json(&"x".repeat(4097));
        if chunked {
            reply.head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
            reply.body = format!("1001\r\n{}\r\n0\r\n\r\n", "x".repeat(4097)).into_bytes();
        }
        let server = Server::new(vec![reply]);
        assert!(matches!(server.client().lookup_blocking(), Err(RegionLookupError::ResponseTooLarge)));
    }
}

#[test]
fn attempts_are_fresh_do_not_keep_cookies_and_leave_existing_credentials_unchanged() {
    let account = NanoDocAccount::from_refresh_token("Existing account".into(), NanoDocSettings::DEFAULT_BASE_URL, "ort_existing-mock-only").unwrap();
    let before = account.settings();
    let server = Server::new(vec![
        Reply::http("200 OK", "Set-Cookie: region_session=mock-only; Path=/\r\n", r#"{"country":"CN"}"#),
        Reply::json(r#"{"country":"US"}"#),
        Reply::json("{}"),
    ]);
    let client = server.client();
    let first = client.lookup_blocking().unwrap();
    let second = client.lookup_blocking().unwrap();
    assert!(matches!(client.lookup_blocking(), Err(RegionLookupError::InvalidResponse)));
    assert_eq!(first.site(), NanoDocSite::Domestic);
    assert_eq!(second.site(), NanoDocSite::International);
    assert_eq!(account.settings(), before);
    assert_eq!(account.display_name, "Existing account");
    for _ in 0..3 {
        let request = server.requests.recv_timeout(Duration::from_secs(1)).unwrap().to_ascii_lowercase();
        assert!(!request.contains("authorization:") && !request.contains("cookie:") && !request.contains("ak-existing"));
    }
}

#[test]
fn repeated_async_lookups_do_not_reuse_the_previous_egress_connection() {
    let server = Server::country_per_connection();
    let client = server.client();
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        assert_eq!(client.lookup().await.unwrap().site(), NanoDocSite::Domestic);
        assert_eq!(client.lookup().await.unwrap().site(), NanoDocSite::International);
    });
    for _ in 0..2 {
        let request = server.requests.recv_timeout(Duration::from_secs(1)).unwrap().to_ascii_lowercase();
        assert!(!request.contains("authorization:") && !request.contains("cookie:"));
    }
}

#[test]
fn async_entry_point_and_blocking_misuse_return_without_panicking() {
    let server = Server::new(vec![Reply::json(r#"{"country":"JP"}"#)]);
    let client = server.client();
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        assert!(matches!(client.lookup_blocking(), Err(RegionLookupError::Configuration(_))));
        assert_eq!(client.lookup().await.unwrap().login_method(), NanoDocLoginMethod::Google);
    });
}

#[test]
fn invalid_configuration_is_rejected_before_any_request() {
    assert_eq!(IpRegionClient::DEFAULT_ENDPOINT, option_env!("NANODOC_BUILD_REGION_ENDPOINT").unwrap_or("https://api.country.is/"));
    assert_eq!(IpRegionClient::DEFAULT_TIMEOUT, Duration::from_secs(5));
    // Constructing a default client must not contact the service.
    assert!(IpRegionClient::new().is_ok());
    for url in [
        "",
        "not a URL",
        "http://example.com",
        "ftp://localhost/",
        "https://user:secret@example.com/",
        "https://example.com/?key=secret",
        "https://example.com/#fragment",
        "https://example.com/\n",
    ] {
        assert!(matches!(IpRegionClient::with_endpoint(url, Duration::from_secs(1)), Err(RegionLookupError::Configuration(_))));
    }
    for timeout in [Duration::ZERO, Duration::from_secs(61), Duration::MAX] {
        assert!(matches!(IpRegionClient::with_endpoint("https://example.com/", timeout), Err(RegionLookupError::Configuration(_))));
    }
}
