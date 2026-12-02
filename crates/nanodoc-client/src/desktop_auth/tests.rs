use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::thread;

struct Reply {
    status: u16,
    headers: &'static str,
    body: Vec<u8>,
    wait: Option<std::sync::mpsc::Receiver<()>>,
}

impl Reply {
    fn json(value: serde_json::Value) -> Self {
        Self { status: 200, headers: "Content-Type: application/json\r\n", body: value.to_string().into_bytes(), wait: None }
    }

    fn empty(status: u16) -> Self {
        Self { status, headers: "", body: Vec::new(), wait: None }
    }
}

struct Gateway {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Gateway {
    fn new(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}/nanodoc", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            for reply in replies {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut socket = loop {
                    if stopped.load(Ordering::Relaxed) || Instant::now() >= deadline {
                        return;
                    }
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                socket.set_nonblocking(false).unwrap();
                let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
                let request = read_request(&mut socket);
                captured.lock().unwrap().push(request);
                if let Some(wait) = reply.wait {
                    wait.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                let _ = write!(
                    socket,
                    "HTTP/1.1 {} Test\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.status,
                    reply.headers,
                    reply.body.len()
                );
                let _ = socket.write_all(&reply.body);
            }
        });
        Self { base, requests, stop, thread: Some(thread) }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().iter().map(|request| request.to_ascii_lowercase()).collect()
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read_request(socket: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let count = socket.read(&mut buffer).unwrap();
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(head_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&bytes[..head_end]).to_ascii_lowercase();
            let length =
                head.lines().find_map(|line| line.strip_prefix("content-length: ").and_then(|value| value.parse::<usize>().ok())).unwrap_or(0);
            if bytes.len() >= head_end + 4 + length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn token_reply() -> Reply {
    Reply::json(serde_json::json!({
        "access_token": "oat-test",
        "token_type": "Bearer",
        "expires_in": 3600,
        "refresh_token": "ort-test",
        "scope": "offline_access"
    }))
}

fn start_login(login: &mut NanoDocDesktopLogin) -> (String, String, String) {
    let start = login.begin_blocking().unwrap();
    let url = Url::parse(&start.browser_url).unwrap();
    let query = url.query_pairs().into_owned().collect::<std::collections::HashMap<_, _>>();
    (query.get("redirect_uri").unwrap().clone(), query.get("state").unwrap().clone(), query.get("code_challenge").unwrap().clone())
}

fn callback(redirect_uri: &str, state: &str, code: &str) -> String {
    let url = Url::parse(redirect_uri).unwrap();
    let mut socket = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut query = url.clone();
    query.query_pairs_mut().append_pair("code", code);
    query.query_pairs_mut().append_pair("state", state);
    write!(socket, "GET {}?{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", url.path(), query.query().unwrap(), url.authority()).unwrap();
    let mut response = String::new();
    let _ = socket.read_to_string(&mut response);
    response
}

fn poll_account(login: &mut NanoDocDesktopLogin) -> Result<NanoDocAccount, Error> {
    for _ in 0..200 {
        if let Some(account) = login.poll_blocking()? {
            return Ok(account);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err(Error::Login("test timed out waiting for the callback"))
}

#[test]
fn browser_login_exchanges_code_and_reads_the_profile() {
    let gateway = Gateway::new(vec![token_reply(), Reply::json(serde_json::json!({"name": "Synthetic account", "subject":"synthetic-account-1"}))]);
    let mut login = NanoDocDesktopLogin::new(&gateway.base).unwrap();
    let (redirect_uri, state, challenge) = start_login(&mut login);
    assert!(redirect_uri.starts_with("http://127.0.0.1:"));
    assert!(challenge.len() >= 43);
    let redirect = redirect_uri.clone();
    let callback_state = state.clone();
    let browser = thread::spawn(move || callback(&redirect, &callback_state, "oac-test"));
    let account = poll_account(&mut login).unwrap();
    assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
    assert_eq!(account.display_name, "Synthetic account");
    assert_eq!(account.cache_scope().unwrap().len(), 64);
    assert_eq!(account.settings().access_token, crate::OAUTH_SESSION_BEARER);
    assert_eq!(account.auth().unwrap().refresh_token(), "ort-test");
    assert!(!format!("{account:?}").contains("oat-test"));

    let requests = gateway.requests();
    assert!(requests[0].starts_with("post /nanodoc/oauth/token"));
    assert!(requests[0].contains("grant_type=authorization_code"));
    assert!(requests[0].contains("redirect_uri=http%3a%2f%2f127.0.0.1"));
    assert!(requests[0].contains("code_verifier="));
    assert!(requests[0].contains("code=oac-test"));
    assert!(requests[1].starts_with("get /nanodoc/web/me"));
    assert!(requests[1].contains("authorization: bearer oat-test"));
    assert!(!requests[0].contains(&state));
}

#[test]
fn browser_gets_a_receipt_before_the_gateway_finishes_and_can_retry_after_login_is_dropped() {
    let (release, wait) = std::sync::mpsc::channel();
    let mut tokens = token_reply();
    tokens.wait = Some(wait);
    let gateway = Gateway::new(vec![tokens, Reply::json(serde_json::json!({"name":"Synthetic account"}))]);
    let mut login = NanoDocDesktopLogin::new(&gateway.base).unwrap();
    let (redirect, state, _) = start_login(&mut login);
    let worker = thread::spawn(move || poll_account(&mut login));
    let receipt = callback(&redirect, &state, "oac-test");
    let pending_retry = if receipt.starts_with("HTTP/1.1 200") { callback(&redirect, &state, "oac-test") } else { String::new() };
    // Always release the synthetic gateway and join the worker, including with the old code.
    release.send(()).unwrap();
    let account = worker.join().unwrap().unwrap();
    assert_eq!(account.display_name, "Synthetic account");
    assert!(receipt.starts_with("HTTP/1.1 200"), "browser must not wait for the token exchange: {receipt:?}");
    assert!(receipt.contains("response received"));
    assert!(pending_retry.contains("response received"));
    let completed = callback(&redirect, &state, "oac-test");
    assert!(completed.starts_with("HTTP/1.1 200"));
    assert!(completed.contains("sign-in complete"));
    assert_eq!(gateway.requests().len(), 2, "a browser retry must not exchange the one-time code again");
}

#[test]
fn completed_login_still_serves_the_browser_callback_without_redeeming_the_code_again() {
    let gateway = Gateway::new(vec![token_reply(), Reply::json(serde_json::json!({"name":"Synthetic account"}))]);
    let mut login = NanoDocDesktopLogin::new(&gateway.base).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    login.set_cancel(cancel.clone());
    let (redirect, state, _) = start_login(&mut login);
    let browser_redirect = redirect.clone();
    let browser_state = state.clone();
    let browser = thread::spawn(move || callback(&browser_redirect, &browser_state, "oac-test"));
    poll_account(&mut login).unwrap();
    assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
    cancel.store(true, Ordering::Relaxed);
    drop(login);
    assert!(callback(&redirect, &state, "oac-test").contains("sign-in complete"));
    assert!(callback(&redirect, "stale-state", "oac-test").starts_with("HTTP/1.1 400"));
    assert!(callback(&redirect, &state, "different-code").starts_with("HTTP/1.1 400"));
    assert_eq!(gateway.requests().len(), 2);
}

#[test]
fn callback_request_headers_can_arrive_across_read_timeouts() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let redirect = format!("http://{address}/oauth/callback");
    let (ready, started) = std::sync::mpsc::channel();
    let reader = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        ready.send(()).unwrap();
        callback::read_callback(&mut socket, &redirect, "test-state")
    });
    let mut browser = TcpStream::connect(address).unwrap();
    browser.write_all(b"GET /oauth/callback?code=oac-test&state=test-state HTTP/1.1\r\n").unwrap();
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    thread::sleep(Duration::from_millis(180));
    let write_result = write!(browser, "Host: {address}\r\n\r\n");
    let result = reader.join().unwrap();
    write_result.unwrap();
    assert_eq!(result.unwrap().as_deref(), Some("oac-test"));
}

#[test]
fn receipt_listener_stops_when_the_exchange_owner_disappears_or_its_deadline_expires() {
    for disconnect in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let owner = callback::keep_available(
            listener,
            format!("http://{address}/oauth/callback"),
            "state".into(),
            "code".into(),
            Instant::now() + if disconnect { Duration::from_secs(10) } else { Duration::from_millis(60) },
        )
        .unwrap();
        let _owner = if disconnect { None } else { Some(owner.clone()) };
        drop(owner);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if TcpStream::connect(address).is_err() {
                break;
            }
            assert!(Instant::now() < deadline, "receipt listener did not shut down");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn profile_identity_is_optional_for_older_gateways_but_invalid_values_revoke_login() {
    for (profile, valid) in [
        (serde_json::json!({"data":{"name":"Legacy account"}}), true),
        (serde_json::json!({"name":"Account", "subject":"private-id\n"}), false),
        (serde_json::json!({"name":"Account", "subject":17}), false),
    ] {
        let gateway = Gateway::new(vec![token_reply(), Reply::json(profile), Reply::empty(200), Reply::empty(200)]);
        let mut login = NanoDocDesktopLogin::new(&gateway.base).unwrap();
        let (redirect, state, _) = start_login(&mut login);
        let browser_redirect = redirect.clone();
        let browser_state = state.clone();
        let browser = thread::spawn(move || callback(&browser_redirect, &browser_state, "oac-test"));
        let result = poll_account(&mut login);
        if valid {
            assert!(result.unwrap().cache_scope().is_none());
            assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
            assert_eq!(gateway.requests().len(), 2);
        } else {
            assert!(result.is_err());
            assert!(!result.unwrap_err().to_string().contains("private-id"));
            assert!(browser.join().unwrap().contains("response received"));
            assert!(callback(&redirect, &state, "oac-test").starts_with("HTTP/1.1 502"));
            assert_eq!(gateway.requests().iter().filter(|req| req.starts_with("post /nanodoc/oauth/revoke")).count(), 2);
        }
    }
}

#[test]
fn stale_duplicate_host_path_and_denial_callbacks_are_checked_before_token_exchange() {
    let mut login = NanoDocDesktopLogin::new("https://example.test/nanodoc").unwrap();
    let (redirect, state, _) = start_login(&mut login);
    let redirect = Url::parse(&redirect).unwrap();
    let host = redirect.authority();
    let parse_callback = |bytes: &[u8]| callback::parse_callback(bytes, &login.redirect_uri, &login.state);
    let request = |path: &str, query: &str, host: &str| format!("GET {path}?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    for query in [
        "code=code&state=stale".to_owned(),
        format!("code=a&code=b&state={state}"),
        format!("code=a&state={state}&state={state}"),
        "error=access_denied&state=stale".to_owned(),
        format!("error=access_denied&error=other&state={state}"),
        format!("error=denied&code=a&state={state}"),
    ] {
        assert!(parse_callback(request("/oauth/callback", &query, host).as_bytes()).unwrap().is_none());
    }
    let query = format!("code=code&state={state}");
    assert!(parse_callback(request("/favicon.ico", &query, host).as_bytes()).unwrap().is_none());
    assert!(parse_callback(request("/oauth/callback", &query, "evil.example").as_bytes()).unwrap().is_none());
    assert_eq!(parse_callback(request("/oauth/callback", &query, host).as_bytes()).unwrap(), Some("code".into()));
    assert!(matches!(
        parse_callback(request("/oauth/callback", &format!("error=access_denied&state={state}"), host).as_bytes()),
        Err(Error::OAuthDenied)
    ));
}

#[test]
fn expired_login_is_bounded_and_errors_do_not_echo_secrets() {
    let mut login = NanoDocDesktopLogin::new("https://example.test/nanodoc").unwrap();
    start_login(&mut login);
    login.deadline = Some(Instant::now() - Duration::from_secs(1));
    assert!(matches!(login.poll_blocking(), Err(Error::OAuthExpired)));
    assert!(login.listener.is_none());
    for url in ["http://remote.example/nanodoc", "https://user:private@example.test/nanodoc"] {
        let error = NanoDocDesktopLogin::new(url).err().unwrap().to_string();
        assert!(!error.contains("private"));
        assert!(!error.contains("user"));
    }
}

#[test]
fn intl_gateway_builds_the_same_native_authorize_request() {
    let mut login = NanoDocDesktopLogin::new("https://nanodoc.ai/nanodoc").unwrap();
    let start = login.begin_blocking().unwrap();
    let url = Url::parse(&start.browser_url).unwrap();
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.host_str(), Some("nanodoc.ai"));
    assert_eq!(url.path(), "/nanodoc/oauth/authorize");
    assert_eq!(
        url.query_pairs().into_owned().collect::<std::collections::HashMap<_, _>>().get("client_id").map(String::as_str),
        Some("nanodoc-desktop")
    );
}

#[test]
fn refresh_is_single_flight_and_persists_the_rotated_token() {
    let gateway = Gateway::new(vec![token_reply(), token_reply()]);
    let auth = NanoDocAuth::new(&gateway.base, TokenState { access_token: String::new(), refresh_token: "ort-old".into(), expires_at: 0 }).unwrap();
    struct Store(Arc<Mutex<Vec<String>>>);
    impl RefreshTokenStore for Store {
        fn save_refresh_token(&self, refresh_token: &str) -> Result<(), String> {
            self.0.lock().unwrap().push(refresh_token.to_owned());
            Ok(())
        }
    }
    let saved = Arc::new(Mutex::new(Vec::new()));
    auth.set_refresh_store(Arc::new(Store(saved.clone())));
    let first = auth.clone();
    let second = auth.clone();
    let one = thread::spawn(move || first.access_token_blocking().unwrap());
    let two = thread::spawn(move || second.access_token_blocking().unwrap());
    assert_eq!(one.join().unwrap(), "oat-test");
    assert_eq!(two.join().unwrap(), "oat-test");
    assert_eq!(saved.lock().unwrap().as_slice(), ["ort-test"]);
    assert_eq!(gateway.requests().len(), 1);
}

#[test]
fn refused_refresh_requires_sign_in_again_without_echoing_the_token() {
    let gateway = Gateway::new(vec![Reply::empty(401)]);
    struct Store(Arc<Mutex<usize>>);
    impl RefreshTokenStore for Store {
        fn save_refresh_token(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete_refresh_token(&self) -> Result<(), String> {
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
    }
    let auth =
        NanoDocAuth::new(&gateway.base, TokenState { access_token: String::new(), refresh_token: "ort-private".into(), expires_at: 0 }).unwrap();
    let deleted = Arc::new(Mutex::new(0));
    auth.set_refresh_store(Arc::new(Store(deleted.clone())));
    let error = auth.access_token_blocking().err().unwrap();
    assert!(matches!(error, Error::OAuthInvalidGrant));
    assert!(auth.sign_in_required());
    assert_eq!(*deleted.lock().unwrap(), 1);
    assert!(!error.to_string().contains("ort-private"));
    assert!(!format!("{auth:?}").contains("ort-private"));
}

#[test]
fn token_and_lifetime_validation_is_bounded() {
    assert!(validate_token("oat-ok", "access token").is_ok());
    assert!(validate_token("", "access token").is_err());
    assert!(validate_token(&"x".repeat(MAX_TOKEN_BYTES + 1), "refresh token").is_err());
    assert!(validate_token("has space", "refresh token").is_err());
    assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
}

#[test]
fn revoked_credentials_are_not_sent_twice() {
    let counter = Arc::new(AtomicUsize::new(0));
    struct Counted(Arc<AtomicUsize>);
    impl RefreshTokenStore for Counted {
        fn save_refresh_token(&self, _: &str) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    let gateway = Gateway::new(vec![Reply::empty(200), Reply::empty(200)]);
    let auth = NanoDocAuth::new(
        &gateway.base,
        TokenState { access_token: "oat-test".into(), refresh_token: "ort-test".into(), expires_at: unix_now() + 3600 },
    )
    .unwrap();
    auth.set_refresh_store(Arc::new(Counted(counter.clone())));
    auth.revoke_blocking();
    auth.revoke_blocking();
    let requests = gateway.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request.starts_with("post /nanodoc/oauth/revoke")));
}

#[test]
fn transient_refresh_and_persistence_failure_keep_the_account_usable() {
    struct FailingStore;
    impl RefreshTokenStore for FailingStore {
        fn save_refresh_token(&self, _: &str) -> Result<(), String> {
            Err("synthetic write failure".into())
        }
    }
    let gateway = Gateway::new(vec![Reply::empty(503), token_reply()]);
    let auth = NanoDocAuth::from_refresh_token(&gateway.base, "ort-old").unwrap();
    auth.set_refresh_store(Arc::new(FailingStore));
    assert!(matches!(auth.access_token_blocking(), Err(Error::Http(status)) if status.as_u16() == 503));
    assert_eq!(auth.refresh_token(), "ort-old");
    assert!(!auth.sign_in_required());
    assert_eq!(auth.access_token_blocking().unwrap(), "oat-test");
    assert_eq!(auth.refresh_token(), "ort-test");
    assert_eq!(auth.take_store_error().as_deref(), Some("synthetic write failure"));
    assert!(auth.take_store_error().is_none());
}
