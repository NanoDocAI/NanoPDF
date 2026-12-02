//! Native toolbar-to-browser-to-account switching, using the real HTTP client against loopback.
#[path = "../../../nanodoc-client/tests/support/auth_gateway.rs"]
pub(super) mod gateway;
use egui_kittest::{Harness, kittest::Queryable};
use gateway::AuthGateway;
use nanodoc_client::{EnhancementMode, NanoDocSettings};
use nanopdf_engine::nanodoc::{IpRegionClient, NanoDocLoginConfig, NanoDocSavedAccount};
use nanopdf_platform::credentials::CredentialStore;
use nanopdf_ui_egui::NanoPdfApp;
use std::sync::{Arc, Mutex, atomic::Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct MemoryCredentialStore {
    secret: Arc<Mutex<Option<Vec<u8>>>>,
}

impl MemoryCredentialStore {
    fn saved_account(&self) -> Option<NanoDocSavedAccount> {
        self.secret.lock().ok()?.as_deref().and_then(|bytes| NanoDocSavedAccount::from_bytes(bytes).ok())
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        self.secret.lock().map(|secret| secret.clone()).map_err(|_| "memory credential store lock poisoned".into())
    }

    fn save(&self, secret: &[u8]) -> Result<(), String> {
        *self.secret.lock().map_err(|_| "memory credential store lock poisoned".to_owned())? = Some(secret.to_vec());
        Ok(())
    }

    fn delete(&self) -> Result<(), String> {
        *self.secret.lock().map_err(|_| "memory credential store lock poisoned".to_owned())? = None;
        Ok(())
    }
}

fn gateway() -> AuthGateway {
    AuthGateway::new(Vec::new())
}
fn harness(base: String) -> Harness<'static, NanoPdfApp> {
    harness_with_store(base, MemoryCredentialStore::default())
}

fn harness_with_store(base: String, store: MemoryCredentialStore) -> Harness<'static, NanoPdfApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 850.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        assert!(app.execute("create.blank"));
        app.set_nanodoc_settings(NanoDocSettings { base_url: "https://previous.example.test/nanodoc".into(), access_token: String::new() });
        app.set_nanodoc_login_config(
            NanoDocLoginConfig::new(
                IpRegionClient::with_endpoint(&format!("{base}/region"), Duration::from_secs(2)).unwrap(),
                base.clone(),
                base.clone(),
            )
            .unwrap(),
        );
        app.restore_nanodoc_account(Arc::new(store)).unwrap();
        app
    });
    h.run_steps(8);
    h
}
fn wait(h: &mut Harness<'static, NanoPdfApp>, condition: impl Fn(&Harness<'static, NanoPdfApp>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition(h) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        h.run_steps(2);
    }
    // A changed modal height is recentered on the following frame. Settle that
    // layout before a caller clicks the new state's button coordinates.
    if condition(h) {
        h.run_steps(3);
    }
    assert!(
        condition(h),
        "native login did not reach expected state: {:?}",
        h.query_all_by(|_| true).filter_map(|node| node.value()).collect::<Vec<_>>()
    );
}
#[test]
fn toolbar_wechat_browser_login_uses_oauth_toggles_native_and_keeps_secrets_out_of_preferences() {
    let gateway = gateway();
    let mut h = harness(gateway.base.clone());
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(gateway.requests.lock().unwrap().is_empty());
    let select = h.get_by_label("Select (V)").rect();
    let icon = h.get_by_label("NanoDoc page enhancement").rect();
    let hand = h.get_by_label("Hand (H)").rect();
    assert!((select.center().x - icon.center().x).abs() < 2.0 && select.center().y < icon.center().y && icon.center().y < hand.center().y);
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    assert!(h.query_by_label("WeChat login QR code").is_none());
    assert!(gateway.requests.lock().unwrap().iter().all(|r| r.starts_with("GET /nanodoc/region ")));
    screenshot(&mut h, "wechat-login.png");
    let url = click_provider(&mut h, "Sign in with WeChat");
    wait(&mut h, |h| h.query_by_label("Waiting for browser authorization…").is_some());
    screenshot(&mut h, "wechat-waiting.png");
    assert_eq!(click_provider(&mut h, "Open browser again"), url);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1);
    let _browser = browser_callback(&url);
    wait(&mut h, |h| h.state().nanodoc_enhancement_mode() == EnhancementMode::Enabled);
    assert!(h.query_by_label("Sign in to NanoDoc").is_none());
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(2);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(2);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Enabled);
    assert!(!h.state().persist().contains("ort_mock") && !h.state().persist().contains("oat_mock"));
    assert!(h.query_all_by(|node| node.label().is_some_and(|v| v.contains("ort_mock") || v.contains("oat_mock"))).next().is_none());
    h.state_mut().set_option("nanodoc", "logout").unwrap();
    h.run_steps(3);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(h.state_mut().set_option("nanodoc", "on").is_err());
    wait(&mut h, |_| gateway.requests.lock().unwrap().iter().filter(|r| r.starts_with("POST /nanodoc/oauth/revoke")).count() == 2);
    assert!(gateway.requests.lock().unwrap().iter().all(|r| !r.contains("/wechat/") && !r.contains("/api-keys") && !r.contains("/oauth/register")));
}

#[test]
fn successful_wechat_browser_login_restores_refresh_token_without_another_region_lookup() {
    let gateway = gateway();
    let store = MemoryCredentialStore::default();
    let mut h = harness_with_store(gateway.base.clone(), store.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    let url = click_provider(&mut h, "Sign in with WeChat");
    let _browser = browser_callback(&url);
    wait(&mut h, |h| h.state().nanodoc_enhancement_mode() == EnhancementMode::Enabled);
    let saved = store.saved_account().unwrap();
    assert_eq!(saved.refresh_token, "ort_mock_0");
    assert!(!String::from_utf8(saved.to_bytes().unwrap()).unwrap().contains("oat_mock"));
    let queries = gateway.region_queries.load(Ordering::Relaxed);
    drop(h);
    let restarted = harness_with_store(gateway.base.clone(), store);
    assert_eq!(restarted.state().nanodoc_enhancement_mode(), EnhancementMode::Enabled);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), queries);
    assert!(restarted.query_by_label("Sign in to NanoDoc").is_none());
    assert!(gateway.requests.lock().unwrap().iter().all(|r| !r.contains("/wechat/") && !r.contains("/api-keys")));
}

#[test]
fn changed_deployment_discards_saved_login_without_contacting_either_gateway() {
    let previous = gateway();
    let current = gateway();
    let store = MemoryCredentialStore::default();
    store
        .save(
            &NanoDocSavedAccount {
                cache_scope: String::new(),
                base_url: previous.base.clone(),
                refresh_token: "ort_previous-deployment".into(),
                display_name: "Synthetic previous account".into(),
                enabled: true,
            }
            .to_bytes()
            .unwrap(),
        )
        .unwrap();
    let stored = store.clone();
    let base = current.base.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 850.0)).build_eframe(move |_| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        app.set_nanodoc_login_config(
            NanoDocLoginConfig::new(IpRegionClient::with_endpoint(&format!("{base}/region"), Duration::from_secs(2)).unwrap(), base.clone(), base)
                .unwrap(),
        );
        let error = app.restore_nanodoc_account(Arc::new(stored)).unwrap_err();
        assert!(!error.contains("ort_previous-deployment"));
        assert!(app.execute("create.blank"));
        app
    });
    h.run_steps(3);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(h.state_mut().set_option("nanodoc", "on").is_err());
    assert!(store.saved_account().is_none());
    assert!(previous.requests.lock().unwrap().is_empty());
    assert!(current.requests.lock().unwrap().is_empty());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    let authorization = click_provider(&mut h, "Sign in with WeChat");
    assert!(authorization.starts_with(&current.base));
    let _browser = browser_callback(&authorization);
    wait(&mut h, |h| h.state().nanodoc_enhancement_mode() == EnhancementMode::Enabled);
    assert_eq!(store.saved_account().unwrap().base_url, current.base);
    assert!(previous.requests.lock().unwrap().is_empty());
}

#[test]
fn cancelled_or_refreshed_wechat_browser_cannot_enable_enhancement_in_the_background() {
    let gateway = gateway();
    let store = MemoryCredentialStore::default();
    let mut h = harness_with_store(gateway.base.clone(), store.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    let old = click_provider(&mut h, "Sign in with WeChat");
    wait(&mut h, |h| h.query_by_label("Waiting for browser authorization…").is_some());
    h.get_by_label("Refresh login").click();
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    let params: std::collections::HashMap<_, _> = url::Url::parse(&old).unwrap().query_pairs().into_owned().collect();
    let callback = url::Url::parse(&params["redirect_uri"]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while std::net::TcpStream::connect(callback.authority()).is_ok() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(std::net::TcpStream::connect(callback.authority()).is_err());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(store.saved_account().is_none());
    assert!(gateway.requests.lock().unwrap().iter().all(|r| r.starts_with("GET /nanodoc/region ")));
}

#[test]
fn region_refresh_switches_google_to_wechat_without_starting_authentication() {
    let gateway = gateway();
    *gateway.region_country.lock().unwrap() = "US".into();
    gateway.region_blocked.store(true, Ordering::Release);
    let mut h = harness(gateway.base.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(3);
    h.get_by_label("Checking your region…");
    gateway.region_blocked.store(false, Ordering::Release);
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    h.get_by_label("Sign in with Google");
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
    *gateway.region_country.lock().unwrap() = "CN".into();
    h.get_by_label("Refresh login").click();
    h.run_steps(3);
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    assert!(h.query_by_label("Sign in with Google").is_none());
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
}

#[test]
fn lookup_failure_retries_and_refresh_discards_the_old_browser_selection() {
    let gateway = gateway();
    gateway.region_status.store(503, Ordering::Relaxed);
    let mut h = harness(gateway.base.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(3);
    wait(&mut h, |h| h.query_by_label("Retry").is_some());
    assert!(h.query_by_label("Sign in with WeChat").is_none());
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
    gateway.region_status.store(200, Ordering::Relaxed);
    h.get_by_label("Retry").click();
    h.run_steps(3);
    wait(&mut h, |h| h.query_by_label("Sign in with WeChat").is_some());
    *gateway.region_country.lock().unwrap() = "JP".into();
    h.get_by_label("Refresh login").click();
    h.run_steps(3);
    assert!(h.query_by_label("Sign in with WeChat").is_none());
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    std::thread::sleep(Duration::from_millis(2200));
    h.run_steps(3);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(!gateway.requests.lock().unwrap().iter().any(|request| request.starts_with("GET /nanodoc/web/me")));
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 3);
}

#[test]
fn refresh_while_discovery_is_in_flight_discards_the_old_country_result() {
    let gateway = gateway();
    gateway.region_blocked.store(true, Ordering::Release);
    let mut h = harness(gateway.base.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(3);
    wait(&mut h, |_| gateway.region_queries.load(Ordering::Acquire) == 1);
    h.get_by_label("Checking your region…");
    *gateway.region_country.lock().unwrap() = "US".into();
    h.get_by_label("Refresh login").click();
    h.run_steps(3);
    gateway.region_blocked.store(false, Ordering::Release);
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 2);
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.query_by_label("Sign in to NanoDoc").is_none());
}

#[test]
fn cancelling_during_discovery_never_requests_a_qr_or_saves_an_account() {
    let gateway = gateway();
    gateway.region_blocked.store(true, Ordering::Release);
    let store = MemoryCredentialStore::default();
    let mut h = harness_with_store(gateway.base.clone(), store.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(3);
    wait(&mut h, |_| gateway.region_queries.load(Ordering::Acquire) == 1);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    gateway.region_blocked.store(false, Ordering::Release);
    std::thread::sleep(Duration::from_millis(500));
    h.run_steps(3);
    assert!(h.query_by_label("Sign in to NanoDoc").is_none());
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(store.saved_account().is_none());
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
}

fn click_google(h: &mut Harness<'static, NanoPdfApp>) -> String {
    click_provider(h, "Sign in with Google")
}

fn click_provider(h: &mut Harness<'static, NanoPdfApp>, label: &str) -> String {
    h.get_by_label(label).click();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.run_steps(1);
        if let Some(url) = h.output().platform_output.commands.iter().find_map(|command| match command {
            egui::OutputCommand::OpenUrl(url) => Some(url),
            _ => None,
        }) {
            return url.url.clone();
        }
        assert!(Instant::now() < deadline, "sign-in must request the system browser");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn browser_callback(authorization_url: &str) -> std::net::TcpStream {
    use std::io::Write;
    let authorization = url::Url::parse(authorization_url).unwrap();
    let params: std::collections::HashMap<_, _> = authorization.query_pairs().into_owned().collect();
    assert_eq!(params["client_id"], "nanodoc-desktop");
    assert_eq!(params["code_challenge_method"], "S256");
    assert_eq!(authorization.path(), "/nanodoc/oauth/authorize");
    let redirect = url::Url::parse(&params["redirect_uri"]).unwrap();
    let host = format!("127.0.0.1:{}", redirect.port().unwrap());
    let mut socket = std::net::TcpStream::connect(&host).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(socket, "GET {}?state={}&code=oac-mock HTTP/1.1\r\nHost: {host}\r\n\r\n", redirect.path(), params["state"]).unwrap();
    socket
}

fn screenshot(h: &mut Harness<'static, NanoPdfApp>, name: &str) {
    if let Ok(dir) = std::env::var("NANOPDF_ACCOUNT_SHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(std::path::Path::new(&dir).join(name)).unwrap();
    }
}

#[test]
fn google_browser_login_restores_refresh_token_without_cookie_or_region_lookup() {
    let gateway = gateway();
    *gateway.region_country.lock().unwrap() = "US".into();
    let store = MemoryCredentialStore::default();
    let mut h = harness_with_store(gateway.base.clone(), store.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    screenshot(&mut h, "google-login.png");
    let authorization = click_google(&mut h);
    wait(&mut h, |h| h.query_by_label("Waiting for browser authorization…").is_some());
    screenshot(&mut h, "google-waiting.png");
    let _browser = browser_callback(&authorization);
    wait(&mut h, |h| h.state().nanodoc_enhancement_mode() == EnhancementMode::Enabled);
    let saved = store.saved_account().unwrap();
    assert_eq!(saved.display_name, "Synthetic NanoDoc account");
    assert_eq!(saved.refresh_token, "ort_mock_0");
    assert!(!String::from_utf8(saved.to_bytes().unwrap()).unwrap().contains("oat_mock"));
    assert!(!h.state().persist().contains("ort_mock"));
    h.state_mut().set_option("nanodoc", "off").unwrap();
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(!store.saved_account().unwrap().enabled);
    h.state_mut().set_option("nanodoc", "on").unwrap();
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Enabled);
    assert_eq!(store.saved_account().unwrap().refresh_token, "ort_mock_0");
    *gateway.region_country.lock().unwrap() = "CN".into();
    drop(h);
    store.save(&saved.to_bytes().unwrap()).unwrap();
    let mut h = harness_with_store(gateway.base.clone(), store.clone());
    h.run_steps(3);
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Enabled);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1);
    assert_eq!(store.saved_account().unwrap().base_url, gateway.base);
    assert!(gateway.requests.lock().unwrap().iter().all(|r| !r.contains("cookie:") && !r.contains("/oauth/register") && !r.contains("/wechat/")));
    h.state_mut().set_option("nanodoc", "logout").unwrap();
    assert!(store.saved_account().is_none());
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    // Restoring never persisted an access token, so logout revokes the saved refresh token.
    wait(&mut h, |_| gateway.requests.lock().unwrap().iter().filter(|r| r.starts_with("POST /nanodoc/oauth/revoke")).count() == 1);
}

#[test]
fn google_callback_survives_browser_focus_changes_and_clicking_the_modal_backdrop() {
    use std::io::Read;
    let gateway = gateway();
    *gateway.region_country.lock().unwrap() = "US".into();
    let mut h = harness(gateway.base.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    let authorization = click_google(&mut h);
    wait(&mut h, |h| h.query_by_label("Waiting for browser authorization…").is_some());
    h.input_mut().focused = false;
    h.run_steps(3);
    h.input_mut().focused = true;
    h.run_steps(3);
    // Returning from the browser by clicking the desktop window must not cancel
    // the listener merely because the click is outside the login card.
    let backdrop = egui::pos2(1100.0, 750.0);
    h.hover_at(backdrop);
    h.run_steps(1);
    h.drag_at(backdrop);
    h.run_steps(1);
    h.drop_at(backdrop);
    h.run_steps(3);
    assert!(h.query_by_label("Waiting for browser authorization…").is_some());
    let mut browser = browser_callback(&authorization);
    wait(&mut h, |h| h.state().nanodoc_enhancement_mode() == EnhancementMode::Enabled);
    let mut response = String::new();
    browser.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
}

#[test]
fn cancelled_google_browser_cannot_enable_a_new_login_attempt() {
    let gateway = gateway();
    *gateway.region_country.lock().unwrap() = "GB".into();
    let store = MemoryCredentialStore::default();
    let mut h = harness_with_store(gateway.base.clone(), store.clone());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    let old = click_google(&mut h);
    wait(&mut h, |h| h.query_by_label("Waiting for browser authorization…").is_some());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    // If the callback reached accept just before cancellation, its result is still discarded.
    let params: std::collections::HashMap<_, _> = url::Url::parse(&old).unwrap().query_pairs().into_owned().collect();
    let redirect = url::Url::parse(&params["redirect_uri"]).unwrap();
    let addr = format!("127.0.0.1:{}", redirect.port().unwrap());
    let deadline = Instant::now() + Duration::from_secs(2);
    while std::net::TcpStream::connect(&addr).is_ok() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(std::net::TcpStream::connect(&addr).is_err());
    h.get_by_label("NanoDoc page enhancement").click();
    wait(&mut h, |h| h.query_by_label("Sign in with Google").is_some());
    assert_eq!(h.state().nanodoc_enhancement_mode(), EnhancementMode::Disabled);
    assert!(store.saved_account().is_none());
    assert!(!gateway.requests.lock().unwrap().iter().any(|r| r.starts_with("POST /nanodoc/oauth/token")));
}
