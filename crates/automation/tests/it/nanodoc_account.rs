//! Public-tool OAuth login → Web parse → independent native selection without credential arguments.
#[path = "../../../nanodoc-client/tests/support/auth_gateway.rs"]
mod gateway;
use gateway::{ACCESS_TOKEN, AuthGateway};
use nanopdf_automation::{Automation, Content};
use nanopdf_engine::nanodoc::{IpRegionClient, NanoDocLoginConfig, NanoDocSettings};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::atomic::Ordering;

fn config(gateway: &AuthGateway) -> NanoDocLoginConfig {
    NanoDocLoginConfig::new(
        IpRegionClient::with_endpoint(&format!("{}/region", gateway.base), std::time::Duration::from_secs(2)).unwrap(),
        gateway.base.clone(),
        "https://international.example.test/nanodoc".into(),
    )
    .unwrap()
}

#[test]
fn website_tool_resolves_current_region_and_refuses_failures_without_login() {
    let gateway = AuthGateway::new(Vec::new());
    let mut automation = Automation::new().with_nanodoc_login_config(config(&gateway));
    assert!(automation.call("nanodoc_website", &json!({})).is_err());
    assert!(automation.call("nanodoc_website", &json!({"accept_network":false})).is_err());
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 0);
    for (country, expected) in [
        ("CN", "https://nanodoc.paodingai.com"),
        ("US", "https://nanodoc.ai/"),
        ("HK", "https://nanodoc.ai/"),
        ("CN", "https://nanodoc.paodingai.com"),
    ] {
        *gateway.region_country.lock().unwrap() = country.into();
        let response = automation.call("nanodoc_website", &json!({"accept_network":true})).unwrap();
        assert!(matches!(response.first(), Some(Content::Json(value)) if value["url"] == expected));
    }
    gateway.region_status.store(503, Ordering::Relaxed);
    assert!(automation.call("nanodoc_website", &json!({"accept_network":true})).is_err());
    gateway.region_status.store(200, Ordering::Relaxed);
    *gateway.region_country.lock().unwrap() = "invalid".into();
    assert!(automation.call("nanodoc_website", &json!({"accept_network":true})).is_err());
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 6);
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
    assert_eq!(call(&mut automation, "status")["signed_in"], false);
}

fn call(a: &mut Automation, action: &str) -> Value {
    a.call("nanodoc_account", &json!({"action":action}))
        .unwrap()
        .into_iter()
        .find_map(|c| if let Content::Json(v) = c { Some(v) } else { None })
        .unwrap()
}

#[test]
fn browser_retries_receive_a_page_after_the_account_tool_finishes_login() {
    let gateway = AuthGateway::new(Vec::new());
    let mut a = Automation::new().with_nanodoc_login_config(config(&gateway));
    a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).unwrap();
    let url = browser_url(&mut a, "browser");
    let mut browser = authorize_callback(&url, None);
    // A second browser connection can already be queued while the first callback
    // is redeemed. Both it and a fresh retry after login must receive a page.
    let mut queued = authorize_callback(&url, None);
    assert_eq!(call(&mut a, "poll")["signed_in"], true);
    let mut receipt = String::new();
    browser.read_to_string(&mut receipt).unwrap();
    assert!(receipt.starts_with("HTTP/1.1 200"));
    assert!(receipt.contains("response received"));
    assert!(!receipt.contains("sign-in complete"), "receipt does not claim success before token/profile validation");
    let mut queued_response = String::new();
    queued.read_to_string(&mut queued_response).unwrap();
    assert!(queued_response.starts_with("HTTP/1.1 200"));
    let mut retry = authorize_callback(&url, None);
    let mut completed = String::new();
    retry.read_to_string(&mut completed).unwrap();
    assert!(completed.starts_with("HTTP/1.1 200"));
    assert!(completed.contains("sign-in complete"));
    assert!(!completed.contains("oac-mock"));
    assert!(!completed.contains("oat_mock"));
    let requests = gateway.requests.lock().unwrap();
    assert_eq!(requests.iter().filter(|r| r.starts_with("POST /nanodoc/oauth/token ")).count(), 1);
    assert_eq!(requests.iter().filter(|r| r.starts_with("GET /nanodoc/web/me ")).count(), 1);
}
#[test]
fn nanodoc_account_tool_requires_consent_uses_browser_oauth_and_toggles_enhancement() {
    let geometry = json!({"items":[{"type":"paragraph","locations":[{"page":1,"box":[10,10,30,20]}],"text":"OK"}]});
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(geometry.to_string().as_bytes()).unwrap();
    let gateway = AuthGateway::new(zip.finish().unwrap().into_inner());
    let root = tempfile::tempdir().unwrap();
    let engine = nanopdf_engine::Session::new();
    std::fs::write(root.path().join("original.pdf"), engine.create_blank(300.0, 200.0, 1).unwrap().as_ref()).unwrap();
    let mut a = Automation::new()
        .with_root(root.path())
        .unwrap()
        .with_nanodoc_login_config(config(&gateway))
        .with_nanodoc_settings(NanoDocSettings { base_url: "https://previous.example.test/nanodoc".into(), access_token: String::new() });
    assert_eq!(call(&mut a, "status")["signed_in"], false);
    assert!(a.call("nanodoc_account", &json!({"action":"login"})).is_err());
    assert!(a.call("nanodoc_account", &json!({"action":"enable"})).is_err());
    assert!(a.call("nanodoc_account", &json!({"action":"login","accept_network":true,"api_key":"not-allowed"})).is_err());
    assert!(gateway.requests.lock().unwrap().is_empty());
    let out = a
        .call("nanodoc_account", &json!({"action":"login","accept_network":true}))
        .unwrap_or_else(|e| panic!("login failed: {e:?}; requests: {:?}", gateway.requests.lock().unwrap()));
    assert!(!out.iter().any(|v| matches!(v, Content::Png { .. })));
    assert!(a.call("nanodoc_account", &json!({"action":"browser"})).is_err());
    assert!(a.call("nanodoc_account", &json!({"action":"google","accept_network":true})).is_err());
    let url = browser_url(&mut a, "browser");
    assert_eq!(call(&mut a, "poll")["enabled"], false, "pending is a normal result");
    let _browser = authorize_callback(&url, None);
    let status = call(&mut a, "poll");
    assert_eq!(status["signed_in"], true);
    assert_eq!(status["enabled"], true);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1);
    assert!(a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).is_err());
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1, "signed-in accounts never query or switch sites");
    assert!(!status.to_string().contains(ACCESS_TOKEN));
    assert!(!status.to_string().contains("ort_mock_0"));
    let doc = a
        .call("doc_open", &json!({"path":"original.pdf"}))
        .unwrap()
        .into_iter()
        .find_map(|c| if let Content::Json(v) = c { v["doc"].as_u64() } else { None })
        .unwrap();
    assert!(
        !gateway.requests.lock().unwrap().iter().any(|req| req.starts_with("POST /nanodoc/web/parse ")),
        "login alone does not upload in automation"
    );
    let parsed = a.call("nanodoc_parse", &json!({"doc":doc,"accept_upload":true})).unwrap();
    assert!(parsed.iter().any(|c| matches!(c,Content::Json(v) if v["mode"]=="nanodoc")));
    let upload = gateway.requests.lock().unwrap().iter().find(|req| req.starts_with("POST /nanodoc/web/parse ")).unwrap().to_ascii_lowercase();
    assert!(upload.contains("authorization: bearer oat_mock_0"));
    let fields: Vec<_> = upload.split("; name=\"").skip(1).filter_map(|part| part.split('"').next()).collect();
    assert_eq!(fields, ["file"]);
    assert!(!upload.contains("cookie:"), "Web parsing receives only the OAuth access token");
    assert_eq!(call(&mut a, "disable")["enabled"], false);
    let native = a.call("nanodoc_status", &json!({"doc":doc})).unwrap();
    assert!(native.iter().any(|c| matches!(c,Content::Json(v) if v["mode"]=="native")));
    assert_eq!(call(&mut a, "enable")["enabled"], true);
    assert_eq!(call(&mut a, "logout")["signed_in"], false);
    assert!(a.call("nanodoc_account", &json!({"action":"enable"})).is_err());
    let requests = gateway.requests.lock().unwrap();
    assert_eq!(requests.iter().filter(|req| req.starts_with("POST /nanodoc/oauth/revoke")).count(), 2);
    assert!(requests.iter().all(|req| !req.contains("/wechat/") && !req.contains("/api-keys") && !req.contains("/oauth/register")));
    assert!(!a.session().get(nanopdf_engine::DocId(doc)).unwrap().dirty);
}

#[test]
fn region_login_selects_google_retries_failure_and_never_falls_back_to_wechat() {
    let gateway = AuthGateway::new(Vec::new());
    *gateway.region_country.lock().unwrap() = "HK".into();
    let mut a = Automation::new()
        .with_nanodoc_settings(NanoDocSettings { base_url: gateway.base.clone(), access_token: String::new() })
        .with_nanodoc_login_config(config(&gateway));
    assert!(a.call("nanodoc_account", &json!({"action":"login"})).is_err());
    call(&mut a, "status");
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 0);
    let out = a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).unwrap();
    let status = out.iter().find_map(|c| if let Content::Json(v) = c { Some(v) } else { None }).unwrap();
    assert_eq!(status["country_code"], "HK");
    assert_eq!(status["site"], "international");
    assert_eq!(status["login_method"], "google");
    assert_eq!(status["login_available"], true);
    assert_eq!(status["signed_in"], false);
    assert_eq!(status["enabled"], false);
    assert_eq!(status["login_pending"], false);
    assert!(!out.iter().any(|c| matches!(c, Content::Png { .. })));
    assert!(a.call("nanodoc_account", &json!({"action":"poll"})).is_err());
    gateway.region_status.store(503, Ordering::Relaxed);
    assert!(a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).is_err());
    assert!(call(&mut a, "status")["login_method"].is_null(), "failed retry discards the previous branch");
    gateway.region_status.store(200, Ordering::Relaxed);
    *gateway.region_country.lock().unwrap() = "TW".into();
    a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).unwrap();
    assert_eq!(call(&mut a, "status")["country_code"], "TW");
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 3);
    assert!(gateway.requests.lock().unwrap().iter().all(|request| {
        request.starts_with("GET /nanodoc/region ")
            && !request.to_ascii_lowercase().contains("authorization:")
            && !request.to_ascii_lowercase().contains("cookie:")
    }));
    assert!(call(&mut a, "cancel")["login_method"].is_null());
}

#[test]
fn selected_session_binds_the_site_and_preserves_restored_accounts() {
    use nanopdf_engine::nanodoc::{NanoDocAccountSession, NanoDocSavedAccount};
    let gateway = AuthGateway::new(Vec::new());
    *gateway.region_country.lock().unwrap() = "DE".into();
    let config = config(&gateway);
    let selection = config.lookup_blocking().unwrap();
    let mut session = NanoDocAccountSession::new("https://previous.example.test/nanodoc".into());
    session.begin_selected_login(&config, selection.clone()).unwrap();
    assert_eq!(session.settings().base_url, "https://international.example.test/nanodoc");
    assert!(session.settings().access_token.is_empty());
    assert!(!session.signed_in());
    assert!(session.saved_account().is_none());
    session.cancel_login();
    assert!(session.login_selection().is_none());
    let saved = NanoDocSavedAccount {
        cache_scope: String::new(),
        refresh_token: "ort_saved-only".into(),
        base_url: "https://saved.example.test/nanodoc".into(),
        display_name: "Saved account".into(),
        enabled: false,
    };
    let mut restored = NanoDocAccountSession::from_saved(saved).unwrap();
    assert!(restored.begin_selected_login(&config, selection).is_err());
    restored.set_enabled(true).unwrap();
    assert_eq!(restored.settings().base_url, "https://saved.example.test/nanodoc/");
    assert!(restored.auth().is_some());
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1);
}

#[test]
fn failed_region_login_clears_the_host_token_and_never_starts_browser_oauth() {
    let gateway = AuthGateway::new(Vec::new());
    gateway.region_status.store(503, Ordering::Relaxed);
    let mut a = Automation::new()
        .with_nanodoc_settings(NanoDocSettings { base_url: gateway.base.clone(), access_token: "oat_host-synthetic".into() })
        .with_nanodoc_login_config(config(&gateway));
    let doc = a
        .call("doc_create", &json!({"from":"blank"}))
        .unwrap()
        .into_iter()
        .find_map(|c| if let Content::Json(v) = c { v["doc"].as_u64() } else { None })
        .unwrap();
    let configured = |a: &mut Automation| {
        a.call("nanodoc_status", &json!({"doc":doc}))
            .unwrap()
            .into_iter()
            .find_map(|c| if let Content::Json(v) = c { v["configured"].as_bool() } else { None })
            .unwrap()
    };
    assert!(configured(&mut a));
    assert!(a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).is_err());
    assert!(!configured(&mut a));
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
}

fn google_config(gateway: &AuthGateway) -> NanoDocLoginConfig {
    NanoDocLoginConfig::new(
        IpRegionClient::with_endpoint(&format!("{}/region", gateway.base), std::time::Duration::from_secs(2)).unwrap(),
        "https://domestic.example.test/nanodoc".into(),
        gateway.base.clone(),
    )
    .unwrap()
}

fn google_url(a: &mut Automation) -> String {
    browser_url(a, "google")
}

#[test]
fn account_relogin_reuses_disk_cache_and_receipts_but_isolates_other_accounts() {
    let geometry = json!({"items":[{"type":"paragraph","locations":[{"page":1,"box":[10,10,30,20]}],"text":"OK"}]});
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(geometry.to_string().as_bytes()).unwrap();
    let gateway = AuthGateway::new(zip.finish().unwrap().into_inner());
    let root = tempfile::tempdir().unwrap();
    let bytes = nanopdf_engine::Session::new().create_blank(300.0, 200.0, 1).unwrap();
    std::fs::write(root.path().join("synthetic.pdf"), bytes.as_ref()).unwrap();
    let parse = |a: &mut Automation| {
        a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).unwrap();
        let url = browser_url(a, "browser");
        let _browser = authorize_callback(&url, None);
        assert_eq!(call(a, "poll")["signed_in"], true);
        let doc = a
            .call("doc_open", &json!({"path":"synthetic.pdf"}))
            .unwrap()
            .into_iter()
            .find_map(|c| if let Content::Json(v) = c { v["doc"].as_u64() } else { None })
            .unwrap();
        let result = a.call("nanodoc_parse", &json!({"doc":doc,"accept_upload":true})).unwrap();
        a.call("page_render", &json!({"doc":doc,"page":1,"dpi":72})).unwrap();
        let source =
            result.into_iter().find_map(|c| if let Content::Json(v) = c { v["result_source"].as_str().map(str::to_owned) } else { None }).unwrap();
        call(a, "logout");
        source
    };
    let new_host = || Automation::new().with_root(root.path()).unwrap().with_nanodoc_login_config(config(&gateway));
    let mut a = new_host();
    assert_eq!(parse(&mut a), "uploaded");
    assert_eq!(parse(&mut a), "cache", "same account after logout must reuse the result");
    drop(a);
    let mut restarted = new_host();
    assert_eq!(parse(&mut restarted), "cache", "relogin after restart must preserve identity");
    // The display name and credentials deliberately stay identical for both accounts.
    *gateway.account_subject.lock().unwrap() = "synthetic-account-2".into();
    assert_eq!(parse(&mut restarted), "uploaded", "different account must have its own entry");
    *gateway.account_subject.lock().unwrap() = "synthetic-account-1".into();
    restarted.call("nanodoc_cache", &json!({"action":"clear"})).unwrap();
    assert_eq!(parse(&mut restarted), "resumed", "clearing payloads must retain this account's task receipt");
    let requests = gateway.requests.lock().unwrap();
    assert_eq!(requests.iter().filter(|req| req.starts_with("POST /nanodoc/web/parse ")).count(), 2);
}

fn browser_url(a: &mut Automation, action: &str) -> String {
    let out = a.call("nanodoc_account", &json!({"action":action,"accept_network":true})).unwrap();
    out.iter().find_map(|c| if let Content::Json(v) = c { v["authorization_url"].as_str().map(str::to_owned) } else { None }).unwrap()
}

fn authorize_callback(url: &str, state_override: Option<&str>) -> std::net::TcpStream {
    let params: std::collections::HashMap<_, _> =
        url::Url::parse(url).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    let redirect = url::Url::parse(&params["redirect_uri"]).unwrap();
    let host = format!("127.0.0.1:{}", redirect.port().unwrap());
    let mut socket = std::net::TcpStream::connect(&host).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
    write!(socket, "GET {}?code=oac-mock&state={} HTTP/1.1\r\nHost: {host}\r\n\r\n", redirect.path(), state_override.unwrap_or(&params["state"]))
        .unwrap();
    socket
}

#[test]
fn google_desktop_oauth_tool_callback_parse_and_logout_use_the_selected_site() {
    let geometry = json!({"items":[{"type":"paragraph","locations":[{"page":1,"box":[10,10,30,20]}],"text":"OK"}]});
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(geometry.to_string().as_bytes()).unwrap();
    let gateway = AuthGateway::new(zip.finish().unwrap().into_inner());
    *gateway.region_country.lock().unwrap() = "US".into();
    gateway.oauth_expires_in.store(30, Ordering::Relaxed);
    let mut a = Automation::new().with_nanodoc_login_config(google_config(&gateway));
    a.call("nanodoc_account", &json!({"action":"login","accept_network":true})).unwrap();
    assert!(a.call("nanodoc_account", &json!({"action":"google"})).is_err());
    let first = google_url(&mut a);
    assert!(call(&mut a, "status")["login_pending"].as_bool().unwrap());
    let _bad = authorize_callback(&first, Some("old-state"));
    assert_eq!(call(&mut a, "poll")["signed_in"], false);
    let _browser = authorize_callback(&first, None);
    let signed_in = call(&mut a, "poll");
    assert_eq!(signed_in["signed_in"], true);
    assert_eq!(signed_in["display_name"], "Synthetic NanoDoc account");
    assert!(!signed_in.to_string().contains("ort_mock_0"));
    *gateway.region_country.lock().unwrap() = "CN".into();
    let doc = a
        .call("doc_create", &json!({"from":"blank"}))
        .unwrap()
        .iter()
        .find_map(|c| if let Content::Json(v) = c { v["doc"].as_u64() } else { None })
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    a.call("doc_save", &json!({"doc":doc,"path":root.path().join("synthetic.pdf")})).unwrap();
    gateway.oauth_expires_in.store(3600, Ordering::Relaxed);
    a.call("nanodoc_parse", &json!({"doc":doc,"accept_upload":true})).unwrap();
    assert!(a.call("page_render", &json!({"doc":doc,"page":1,"dpi":96})).unwrap().iter().any(|c| matches!(c, Content::Png { .. })));
    assert_eq!(gateway.oauth_refreshes.load(Ordering::Relaxed), 1);
    let requests = gateway.requests.lock().unwrap().clone();
    let upload = requests.iter().find(|r| r.starts_with("POST /nanodoc/web/parse ")).unwrap().to_ascii_lowercase();
    assert!(upload.contains("authorization: bearer oat_mock_1"));
    let product_requests: Vec<_> = requests.iter().filter(|r| r.contains(" /nanodoc/web/parse")).collect();
    assert_eq!(product_requests.len(), 2, "upload and result download");
    assert!(product_requests.iter().all(|r| r.to_ascii_lowercase().contains("authorization: bearer oat_mock_1")));
    assert!(requests.iter().all(|r| !r.to_ascii_lowercase().contains("cookie:") && !r.contains("/wechat/") && !r.contains("/oauth/register")));
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1);
    call(&mut a, "logout");
    assert_eq!(call(&mut a, "status")["signed_in"], false);
    assert!(a.call("nanodoc_account", &json!({"action":"enable"})).is_err());
    assert_eq!(gateway.requests.lock().unwrap().iter().filter(|r| r.starts_with("POST /nanodoc/oauth/revoke")).count(), 2);
    assert!(a.call("nanodoc_select", &json!({"doc":doc,"page":1})).unwrap().iter().any(|c| matches!(c,Content::Json(v) if v["text"]=="")));
}

#[test]
fn desktop_saved_refresh_rotates_without_access_token_persistence_and_reports_reauthentication() {
    let gateway = AuthGateway::new(Vec::new());
    let saved = nanopdf_engine::nanodoc::NanoDocSavedAccount {
        cache_scope: String::new(),
        refresh_token: "ort-original".into(),
        base_url: gateway.base.clone(),
        display_name: "Synthetic Google account".into(),
        enabled: true,
    };
    let mut account = nanopdf_engine::nanodoc::NanoDocAccountSession::from_saved(saved).unwrap();
    gateway.oauth_status.store(503, Ordering::Relaxed);
    assert!(account.refresh_oauth().is_err());
    assert!(account.signed_in());
    assert!(!account.reauthentication_required());
    gateway.oauth_status.store(200, Ordering::Relaxed);
    assert!(account.refresh_oauth().unwrap());
    assert!(!account.refresh_oauth().unwrap());
    let saved = account.saved_account().unwrap();
    assert_eq!(saved.refresh_token, "ort_mock_1");
    assert!(!String::from_utf8(saved.to_bytes().unwrap()).unwrap().contains("oat_mock"));
    let mut restarted = nanopdf_engine::nanodoc::NanoDocAccountSession::from_saved(saved).unwrap();
    gateway.oauth_status.store(401, Ordering::Relaxed);
    assert!(restarted.refresh_oauth().is_err());
    assert!(restarted.reauthentication_required());
    assert!(!restarted.signed_in());
    assert!(!restarted.settings().is_enabled());
    assert!(restarted.saved_account().is_none());
}

#[test]
fn both_region_sites_use_first_party_browser_oauth_without_native_wechat_or_api_keys() {
    use nanopdf_engine::nanodoc::NanoDocAccountSession;
    let domestic = AuthGateway::new(Vec::new());
    let international = AuthGateway::new(Vec::new());
    let config = NanoDocLoginConfig::new(
        IpRegionClient::with_endpoint(&format!("{}/region", domestic.base), std::time::Duration::from_secs(2)).unwrap(),
        domestic.base.clone(),
        international.base.clone(),
    )
    .unwrap();
    for (country, expected) in [("CN", &domestic), ("US", &international)] {
        *domestic.region_country.lock().unwrap() = country.into();
        let selected = config.lookup_blocking().unwrap();
        let mut account = NanoDocAccountSession::new("https://previous.example.test/nanodoc".into());
        account.begin_selected_login(&config, selected).unwrap();
        assert!(
            domestic.requests.lock().unwrap().iter().all(|r| r.starts_with("GET /nanodoc/region ")),
            "site selection must never request a native WeChat QR or an API key"
        );
        let url = account.begin_browser_login(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))).unwrap();
        let authorize = url::Url::parse(&url).unwrap();
        assert_eq!(authorize.origin(), url::Url::parse(&expected.base).unwrap().origin());
        let params: std::collections::HashMap<_, _> = authorize.query_pairs().into_owned().collect();
        assert_eq!(params["client_id"], "nanodoc-desktop");
        assert_eq!(params["code_challenge_method"], "S256");
        let _browser = authorize_callback(&url, None);
        assert!(account.poll_login().unwrap());
        let saved = account.saved_account().unwrap();
        assert_eq!(saved.base_url, expected.base);
        assert_eq!(saved.refresh_token, "ort_mock_0");
        assert!(!String::from_utf8(saved.to_bytes().unwrap()).unwrap().contains("oat_mock"));
        account.sign_out().unwrap();
        assert!(
            expected.requests.lock().unwrap().iter().all(|r| !r.contains("/wechat/") && !r.contains("/api-keys") && !r.contains("/oauth/register"))
        );
        // Keep the next attempt's selection-only assertion independent of the prior OAuth exchange.
        domestic.requests.lock().unwrap().clear();
    }
}
