use super::*;
use nanopdf_platform::credentials::CredentialStore;
use std::sync::Mutex;

#[derive(Clone, Default)]
struct MemoryCredentialStore {
    secret: Arc<Mutex<Option<Vec<u8>>>>,
    fail_save: bool,
    fail_delete: bool,
}

impl MemoryCredentialStore {
    fn with_account(account: NanoDocSavedAccount) -> Self {
        Self { secret: Arc::new(Mutex::new(Some(account.to_bytes().unwrap()))), ..Default::default() }
    }

    fn saved_account(&self) -> Option<NanoDocSavedAccount> {
        self.secret.lock().unwrap().as_deref().and_then(|bytes| NanoDocSavedAccount::from_bytes(bytes).ok())
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(self.secret.lock().unwrap().clone())
    }

    fn save(&self, secret: &[u8]) -> Result<(), String> {
        if self.fail_save {
            return Err("synthetic credential store failure".into());
        }
        *self.secret.lock().unwrap() = Some(secret.to_vec());
        Ok(())
    }

    fn delete(&self) -> Result<(), String> {
        if self.fail_delete {
            return Err("synthetic credential deletion failure".into());
        }
        *self.secret.lock().unwrap() = None;
        Ok(())
    }
}

fn saved_account(enabled: bool) -> NanoDocSavedAccount {
    NanoDocSavedAccount {
        cache_scope: String::new(),
        refresh_token: "ort_remembered-ui-test".into(),
        base_url: "https://example.test/nanodoc".into(),
        display_name: "Synthetic account".into(),
        enabled,
    }
}

fn test_app() -> NanoPdfApp {
    let mut app = NanoPdfApp::new();
    app.set_nanodoc_login_config(
        NanoDocLoginConfig::new(
            nanodoc_client::IpRegionClient::new().unwrap(),
            "https://example.test/nanodoc".into(),
            "https://international.example.test/nanodoc".into(),
        )
        .unwrap(),
    );
    app
}

#[test]
fn cancelling_login_drops_old_events_and_never_enables_late_results() {
    let mut app = test_app();
    let (sender, receiver) = mpsc::channel();
    app.nanodoc_account_ui.open = true;
    app.nanodoc_account_ui.receiver = Some(receiver);
    let cancelled = app.nanodoc_account_ui.cancel.clone();
    app.set_option("nanodoc", "cancel").unwrap();
    assert!(cancelled.load(Ordering::Relaxed));
    assert!(sender.send(LoginEvent::Error("old attempt".into())).is_err());
    app.poll_nanodoc_login(&egui::Context::default());
    assert!(!app.nanodoc_login_open());
    assert!(!app.nanodoc_account_ui.signed_in());
    assert!(!app.nanodoc_settings.is_enabled());
    assert!(app.set_option("nanodoc", "on").is_err());
}

#[test]
fn desktop_starts_with_the_configured_gateway_and_no_access_token() {
    let app = NanoPdfApp::new();
    assert_eq!(app.nanodoc_settings.base_url, nanodoc_client::NanoDocSettings::DEFAULT_BASE_URL);
    assert!(!app.nanodoc_settings.is_enabled());
    assert!(!app.nanodoc_account_ui.signed_in());
}

#[test]
fn disabling_nanodoc_cancels_login_and_restores_native_layers() {
    let mut app = test_app();
    app.set_nanodoc_settings(nanodoc_client::NanoDocSettings {
        base_url: "https://example.test/nanodoc".into(),
        access_token: "oat_ui-synthetic".into(),
    });
    app.nanodoc_account_ui.open = true;
    app.set_option("nanodoc", "off").unwrap();
    assert!(!app.nanodoc_settings.is_enabled());
    assert!(!app.nanodoc_login_open());
    assert!(app.pending_nanodoc.is_empty());
    assert!(!app.persist().contains("oat_ui-synthetic"));
}

#[test]
fn successful_login_is_saved_and_a_restart_restores_it_without_a_scan() {
    let store = MemoryCredentialStore::default();
    let mut app = test_app();
    app.restore_nanodoc_account(Arc::new(store.clone())).unwrap();
    let account = NanoDocAccountSession::from_saved(saved_account(true)).unwrap();
    let (sender, receiver) = mpsc::channel();
    app.nanodoc_account_ui.open = true;
    app.nanodoc_account_ui.receiver = Some(receiver);
    sender.send(LoginEvent::SignedIn(Box::new(account))).unwrap();
    app.poll_nanodoc_login(&egui::Context::default());

    assert!(app.nanodoc_account_ui.signed_in());
    assert_eq!(app.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Enabled);
    assert!(store.saved_account().is_some_and(|saved| saved.enabled));
    assert!(!app.persist().contains("ort_remembered-ui-test"));

    let mut restarted = test_app();
    restarted.restore_nanodoc_account(Arc::new(store)).unwrap();
    assert!(restarted.nanodoc_account_ui.signed_in());
    assert_eq!(restarted.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Enabled);
}

#[test]
fn google_completion_restores_window_and_focus_but_restoration_and_cancelled_results_do_not() {
    let saved = || {
        let mut saved = saved_account(true);
        saved.refresh_token = "ort_focus".into();
        saved
    };
    let ctx = egui::Context::default();
    let mut app = test_app();
    let (sender, receiver) = mpsc::channel();
    app.nanodoc_account_ui.open = true;
    app.nanodoc_account_ui.receiver = Some(receiver);
    sender.send(LoginEvent::SignedIn(Box::new(NanoDocAccountSession::from_saved(saved()).unwrap()))).unwrap();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.poll_nanodoc_login(ui.ctx()));
    output.textures_delta.clear();
    let commands: Vec<_> = output.viewport_output.values().flat_map(|viewport| viewport.commands.clone()).collect();
    assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
    assert!(commands.contains(&egui::ViewportCommand::Focus));
    assert!(app.nanodoc_account_ui.signed_in());
    assert!(!app.nanodoc_account_ui.open);

    for restore in [true, false] {
        let mut app = test_app();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            if restore {
                app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved()))).unwrap();
            } else {
                let (sender, receiver) = mpsc::channel();
                app.nanodoc_account_ui.open = true;
                app.nanodoc_account_ui.receiver = Some(receiver);
                sender.send(LoginEvent::SignedIn(Box::new(NanoDocAccountSession::from_saved(saved()).unwrap()))).unwrap();
                app.nanodoc_account_ui.cancel_login();
            }
            app.poll_nanodoc_login(ui.ctx());
        });
        output.textures_delta.clear();
        assert!(!output.viewport_output.values().any(|viewport| viewport.commands.contains(&egui::ViewportCommand::Focus)));
    }
}

#[test]
fn remembered_account_respects_the_saved_on_off_choice() {
    let store = MemoryCredentialStore::with_account(saved_account(false));
    let mut app = test_app();
    app.restore_nanodoc_account(Arc::new(store.clone())).unwrap();
    assert!(app.nanodoc_account_ui.signed_in());
    assert_eq!(app.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Disabled);

    app.set_option("nanodoc", "on").unwrap();
    assert_eq!(app.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Enabled);
    assert!(store.saved_account().is_some_and(|saved| saved.enabled));

    app.set_option("nanodoc", "off").unwrap();
    assert_eq!(app.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Disabled);
    assert!(store.saved_account().is_some_and(|saved| !saved.enabled));
}

#[test]
fn signing_out_removes_the_saved_account_but_a_store_failure_keeps_this_session_usable() {
    let store = MemoryCredentialStore::with_account(saved_account(true));
    let mut app = test_app();
    app.restore_nanodoc_account(Arc::new(store.clone())).unwrap();
    app.set_option("nanodoc", "logout").unwrap();
    assert!(!app.nanodoc_account_ui.signed_in());
    assert!(store.saved_account().is_none());
    assert!(app.set_option("nanodoc", "on").is_err());
    assert_eq!(app.toast.as_ref().map(|(t, _)| t.as_str()), Some("Signed out of NanoDoc. Page enhancement is off."));

    let delete_failing =
        MemoryCredentialStore { secret: MemoryCredentialStore::with_account(saved_account(true)).secret, fail_save: false, fail_delete: true };
    let mut app_delete_fail = test_app();
    app_delete_fail.restore_nanodoc_account(Arc::new(delete_failing)).unwrap();
    app_delete_fail.set_option("nanodoc", "logout").unwrap();
    assert!(!app_delete_fail.nanodoc_account_ui.signed_in());
    assert_eq!(
        app_delete_fail.toast.as_ref().map(|(t, _)| t.as_str()),
        Some("Signed out for this session, but couldn't remove the saved NanoDoc sign-in: synthetic credential deletion failure")
    );

    let failing = MemoryCredentialStore { fail_save: true, ..Default::default() };
    let account = NanoDocAccountSession::from_saved(saved_account(true)).unwrap();
    let (sender, receiver) = mpsc::channel();
    let mut app = test_app();
    app.restore_nanodoc_account(Arc::new(failing.clone())).unwrap();
    app.nanodoc_account_ui.open = true;
    app.nanodoc_account_ui.receiver = Some(receiver);
    sender.send(LoginEvent::SignedIn(Box::new(account))).unwrap();
    app.poll_nanodoc_login(&egui::Context::default());
    assert!(app.nanodoc_account_ui.signed_in());
    assert_eq!(app.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Enabled);
    assert!(failing.saved_account().is_none());
}

#[test]
fn restoring_an_account_discards_pending_events_and_keeps_its_saved_site() {
    let store = MemoryCredentialStore::with_account(saved_account(false));
    let mut app = test_app();
    // Match the disabled saved settings: restoration must cancel even when the
    // general settings setter would see no change and return early.
    app.set_nanodoc_settings(nanodoc_client::NanoDocSettings { base_url: "https://example.test/nanodoc".into(), access_token: String::new() });
    let (sender, receiver) = mpsc::channel();
    app.nanodoc_account_ui.open = true;
    app.nanodoc_account_ui.receiver = Some(receiver);
    let cancelled = app.nanodoc_account_ui.cancel.clone();
    let mut other = saved_account(true);
    other.base_url = "https://other.example.test/nanodoc".into();
    sender.send(LoginEvent::SignedIn(Box::new(NanoDocAccountSession::from_saved(other).unwrap()))).unwrap();
    app.restore_nanodoc_account(Arc::new(store.clone())).unwrap();
    assert!(cancelled.load(Ordering::Relaxed));
    assert!(sender.send(LoginEvent::Error("late result".into())).is_err());
    app.poll_nanodoc_login(&egui::Context::default());
    let generation = app.nanodoc_account_ui.generation;
    app.start_nanodoc_login();
    assert_eq!(app.nanodoc_account_ui.generation, generation, "signed-in attempts never start discovery");
    assert!(!app.nanodoc_account_ui.open);
    assert_eq!(app.nanodoc_settings.base_url, "https://example.test/nanodoc");
    assert_eq!(app.nanodoc_enhancement_mode(), nanodoc_client::EnhancementMode::Disabled);
    assert_eq!(store.saved_account().unwrap().refresh_token, "ort_remembered-ui-test");
}

#[test]
fn obsolete_deployment_is_disabled_even_if_credential_deletion_fails() {
    for enabled in [false, true] {
        for fail_delete in [false, true] {
            let mut saved = saved_account(enabled);
            saved.base_url = "https://previous.example.test/nanodoc".into();
            let account = NanoDocAccountSession::from_saved(saved).unwrap();
            let store = MemoryCredentialStore { fail_delete, ..MemoryCredentialStore::with_account(account.saved_account().unwrap()) };
            let mut app = test_app();
            // Also cover replacing an already enabled session and discarding pending login events.
            app.set_nanodoc_settings(account.settings());
            app.nanodoc_account_ui.account = Some(account);
            let (sender, receiver) = mpsc::channel();
            app.nanodoc_account_ui.receiver = Some(receiver);
            app.nanodoc_account_ui.open = true;
            let error = app.restore_nanodoc_account(Arc::new(store.clone())).unwrap_err();
            assert!(error.contains("service has changed"));
            assert!(!error.contains("ort_remembered-ui-test"));
            assert!(!app.nanodoc_account_ui.signed_in());
            assert!(!app.nanodoc_login_open());
            assert!(!app.nanodoc_settings.is_enabled());
            assert!(app.nanodoc_account_ui.account.is_none());
            assert!(app.set_option("nanodoc", "on").is_err());
            assert!(sender.send(LoginEvent::Error("late result".into())).is_err());
            assert_eq!(store.saved_account().is_some(), fail_delete);
            let mut restarted = test_app();
            assert_eq!(restarted.restore_nanodoc_account(Arc::new(store)).is_err(), fail_delete);
            assert!(!restarted.nanodoc_account_ui.signed_in());
        }
    }
}

#[test]
fn either_current_site_restores_without_region_discovery_and_preserves_toggle() {
    for base in [nanodoc_client::DOMESTIC_BASE_URL.trim_end_matches('/'), nanodoc_client::INTERNATIONAL_BASE_URL] {
        for enabled in [false, true] {
            let mut saved = saved_account(enabled);
            saved.base_url = format!("{base}/");
            let store = MemoryCredentialStore::with_account(saved);
            let mut app = NanoPdfApp::new();
            app.restore_nanodoc_account(Arc::new(store.clone())).unwrap();
            assert!(app.nanodoc_account_ui.signed_in());
            assert_eq!(app.nanodoc_settings.is_enabled(), enabled);
            assert_eq!(store.saved_account().unwrap().enabled, enabled);
        }
    }
}

#[test]
fn invalid_saved_account_is_rejected_without_changing_storage_or_disclosing_credentials() {
    let invalid = br#"{"base_url":"https://example.test/nanodoc","refresh_token":"ort_secret","api_key":"unsupported-secret","display_name":"Tester","enabled":false}"#;
    let store = MemoryCredentialStore { secret: Arc::new(Mutex::new(Some(invalid.to_vec()))), ..Default::default() };
    let mut app = test_app();
    let error = app.restore_nanodoc_account(Arc::new(store.clone())).unwrap_err();
    assert_eq!(error, "the saved NanoDoc sign-in is invalid");
    assert!(!error.contains("unsupported-secret"));
    assert!(!error.contains("ort_secret"));
    assert!(!app.nanodoc_account_ui.signed_in());
    assert!(!app.nanodoc_settings.is_enabled());
    assert!(app.pending_nanodoc.is_empty());
    assert_eq!(store.load().unwrap().as_deref(), Some(invalid.as_slice()));
    let mut saved = saved_account(true);
    saved.refresh_token = "ort_secret".into();
    assert!(!format!("{saved:?}").contains("ort_secret"));
    let restored = NanoDocAccountSession::from_saved(saved).unwrap();
    assert!(restored.signed_in());
    assert_eq!(restored.saved_account().unwrap().refresh_token, "ort_secret");
}

#[test]
fn deployment_change_notifications_follow_the_saved_ui_language_before_the_first_frame() {
    let previous = crate::i18n::current();
    crate::i18n::set_current(crate::i18n::Lang::EN);
    for (code, cleared, failed) in [
        (
            "en",
            "the NanoDoc service has changed; the previous saved sign-in was cleared",
            "the NanoDoc service has changed, but the previous saved sign-in could not be removed",
        ),
        ("zh-hans", "NanoDoc 服务环境已变更，原登录状态已清除", "NanoDoc 服务环境已变更，但无法清除原来保存的登录信息"),
        ("zh-hant", "NanoDoc 服務環境已變更，原登入狀態已清除", "NanoDoc 服務環境已變更，但無法清除原來儲存的登入資訊"),
    ] {
        for fail_delete in [false, true] {
            let mut saved = saved_account(true);
            saved.base_url = "https://previous.example.test/nanodoc".into();
            let store = MemoryCredentialStore { fail_delete, ..MemoryCredentialStore::with_account(saved) };
            let mut app = test_app();
            app.set_option("language", code).unwrap();
            let error = app.restore_nanodoc_account(Arc::new(store)).unwrap_err();
            assert_eq!(error, if fail_delete { failed } else { cleared });
            let template = "Couldn't restore the saved NanoDoc sign-in: {e}. Sign in again to continue.";
            let message = crate::i18n::fmt(crate::i18n::tr(crate::i18n::Lang::from_pref(&app.language), template), &[("e", &error)]);
            if code == "en" {
                assert_eq!(message, format!("Couldn't restore the saved NanoDoc sign-in: {error}. Sign in again to continue."));
            } else {
                assert!(!message.contains("Couldn't") && !message.contains("Sign in again"));
                assert!(message.contains(if code == "zh-hans" { "请重新登录后继续。" } else { "請重新登入後繼續。" }));
            }
        }
    }
    crate::i18n::set_current(previous);
}

#[test]
fn google_account_status_and_browser_wait_have_chinese_translations() {
    assert_eq!(crate::i18n::tr(crate::i18n::Lang::from_code("zh-hans").unwrap(), "Signed in with Google"), "已通过 Google 登录");
    assert_eq!(crate::i18n::tr(crate::i18n::Lang::from_code("zh-hans").unwrap(), "Waiting for browser authorization…"), "正在等待浏览器授权…");
    assert_eq!(crate::i18n::tr(crate::i18n::Lang::from_code("zh-hant").unwrap(), "Signed in with Google"), "已透過 Google 登入");
}

#[test]
fn desktop_refresh_store_preserves_toggle_and_never_overwrites_a_replacement_account() {
    use nanodoc_client::RefreshTokenStore as _;
    let mut saved = saved_account(false);
    saved.refresh_token = "ort-original".into();
    let store = MemoryCredentialStore::with_account(saved);
    let adapter = SavedRefreshTokenStore {
        store: Arc::new(store.clone()),
        base_url: "https://example.test/nanodoc".into(),
        expected: std::sync::Mutex::new("ort-original".into()),
    };
    adapter.save_refresh_token("ort-rotated").unwrap();
    let saved = store.saved_account().unwrap();
    assert_eq!(saved.refresh_token, "ort-rotated");
    assert!(!saved.enabled);
    adapter.save_refresh_token("ort-rotated-again").unwrap();
    let mut replacement = store.saved_account().unwrap();
    replacement.refresh_token = "ort-new-login".into();
    store.save(&replacement.to_bytes().unwrap()).unwrap();
    adapter.save_refresh_token("ort-stale-worker").unwrap();
    adapter.delete_refresh_token().unwrap();
    assert_eq!(store.saved_account().unwrap().refresh_token, "ort-new-login");
}

#[test]
fn toolbar_explains_native_selection_after_edits_and_for_uncovered_pages() {
    use egui_kittest::{Harness, kittest::Queryable};

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    let bytes = app.session.create_blank(300.0, 400.0, 2).unwrap();
    app.open_bytes("tooltip.pdf", None, bytes.as_ref().clone()).unwrap();
    let id = app.views[0].id;
    let parsed = nanodoc_client::ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "lines":[{"text":"OCR", "chars":[
                {"text":"O","box":[10,10,20,20]},
                {"text":"C","box":[20,10,30,20]},
                {"text":"R","box":[30,10,40,20]}
            ]}]
        }]})),
    };
    assert!(app.apply_nanodoc_result(id, &parsed));
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(3);
    assert!(h.query_by_label("NanoDoc: enhancement unavailable").is_none());
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("NanoDoc is on (click to turn off, right-click for menu)");

    // Reparsing is visible even when the current enhancement remains usable.
    let (reparse_sender, receiver) = mpsc::channel();
    let bytes = h.state().session.get(id).unwrap().bytes.clone();
    h.state_mut().pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
    h.run_steps(3);
    h.get_by_label("NanoDoc: enhancement processing");
    h.get_by_label("NanoDoc: block copying available");
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("Reparsing; previous enhancement kept");
    h.state_mut().pending_nanodoc.clear();
    drop(reparse_sender);

    assert!(h.state_mut().apply_edit(nanopdf_engine::Edit::AddText {
        page: 0,
        text: nanopdf_engine::AddedText { text: "Edited text".into(), rect: [40.0, 100.0, 180.0, 125.0], ..Default::default() },
    }));
    assert_eq!(h.state().toast.as_ref().map(|(msg, _)| msg.as_str()), Some("File content changed; save, then right-click NanoDoc to reparse"));
    h.run_steps(3);
    h.get_by_label("NanoDoc: native text selection");
    assert!(h.query_all_by_label("File content changed; save, then right-click NanoDoc to reparse").count() >= 1);
    // The overlay itself also exposes the explanation without stealing button clicks.
    h.get_by_label("NanoDoc: file content changed (unsaved)").hover();
    h.run_steps(90);
    assert!(h.query_all_by_label("File content changed; save, then right-click NanoDoc to reparse").count() >= 2);
    if let Some(path) = std::env::var_os("NANOPDF_NATIVE_TOOLTIP_QA_IMAGE") {
        h.render().unwrap().save(path).unwrap();
    }
    // A saved revision is no longer blocked by unsaved changes, and keeps the unified content-changed prompt.
    let bytes = h.state_mut().session.save_bytes(id).unwrap();
    h.state_mut().session.mark_saved(id, bytes.clone(), None).unwrap();
    h.state_mut().mark_nanodoc_reparse_needed(id);
    h.run_steps(3);
    h.get_by_label("NanoDoc: file content changed");
    assert!(h.query_all_by_label("File content changed; right-click NanoDoc to reparse").count() >= 1);
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    assert_eq!(h.query_all_by_label("File content changed; right-click NanoDoc to reparse").count(), 2);

    let (sender, receiver) = mpsc::channel();
    h.state_mut().pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
    h.run_steps(3);
    h.get_by_label("NanoDoc: enhancement processing");
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("NanoDoc is processing…");
    if let Some(path) = std::env::var_os("NANOPDF_NATIVE_TOOLTIP_QA_IMAGE") {
        h.render().unwrap().save(std::path::Path::new(&path).with_extension("processing.png")).unwrap();
    }
    sender.send(Ok(parsed.into())).unwrap();
    h.run_steps(3);
    h.get_by_label("NanoDoc: block copying available");
    assert!(h.query_by_label("NanoDoc: enhancement processing").is_none());
    assert!(h.query_by_label("NanoDoc: enhancement unavailable").is_none());
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("NanoDoc is on (click to turn off, right-click for menu)");

    h.state_mut().views[0].go_to_page(1);
    h.run_steps(3);
    h.get_by_label("NanoDoc: native text selection");
    h.get_by_label("NanoDoc: enhancement unavailable");
    if let Some(path) = std::env::var_os("NANOPDF_NATIVE_TOOLTIP_QA_IMAGE") {
        h.render().unwrap().save(std::path::Path::new(&path).with_extension("unavailable.png")).unwrap();
    }
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("No enhancement on this page; right-click to reparse");
    h.state_mut().set_option("nanodoc", "off").unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("NanoDoc: enhancement off").is_none());
    assert!(h.query_by_label("NanoDoc: enhancement unavailable").is_none());
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("NanoDoc is off (click to turn on, right-click for menu)");
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(3);
    assert!(h.state().nanodoc_settings.is_enabled());
    h.get_by_label("NanoDoc: enhancement unavailable");
    h.state_mut().sign_out_nanodoc();
    h.run_steps(3);
    assert!(h.query_by_label("NanoDoc: sign-in required").is_none());
    assert!(h.query_by_label("NanoDoc: enhancement unavailable").is_none());
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    h.get_by_label("NanoDoc: sign in for block copying");
}

#[test]
fn disk_reload_notifies_and_explains_that_file_content_changed() {
    use egui_kittest::{Harness, kittest::Queryable};
    use std::time::{Duration, SystemTime};

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = std::env::temp_dir().join(format!("nanopdf-nanodoc-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = TempDir(dir.clone());
    let path = dir.join("doc.pdf");

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.run_inline = true;
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    let first = app.session.create_blank(300.0, 400.0, 1).unwrap();
    let second = app.session.create_blank(300.0, 400.0, 2).unwrap();
    std::fs::write(&path, first.as_ref()).unwrap();
    let path_str = path.to_string_lossy().into_owned();
    app.open_path(&path_str);
    app.pending_nanodoc.clear();
    app.toast = None;

    let parsed = nanodoc_client::ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "lines":[{"text":"OCR", "chars":[
                {"text":"O","box":[10,10,20,20]},
                {"text":"C","box":[20,10,30,20]},
                {"text":"R","box":[30,10,40,20]}
            ]}]
        }]})),
    };
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(4);
    let id = h.state().views[0].id;
    h.state_mut().pending_nanodoc.clear();
    h.state_mut().toast = None;
    assert!(h.state_mut().apply_nanodoc_result(id, &parsed));
    h.run_steps(2);
    h.get_by_label("NanoDoc: block copying available");

    // External save on disk while unfocused triggers in-place reload without auto-uploading to NanoDoc,
    // and defers the reload toast until the window regains focus.
    h.input_mut().focused = false;
    std::fs::write(&path, second.as_ref()).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
    h.run_steps(3);

    assert_eq!(h.state().session.get(id).unwrap().info.pages.len(), 2);
    assert!(h.state().pending_nanodoc.is_empty(), "disk reload must not auto-upload for reparse");
    assert!(h.state().nanodoc_document(id).is_none());
    assert!(h.state().toast.is_none(), "toast waits while window is unfocused");
    h.input_mut().time = Some(10.0);
    h.run_steps(2);
    assert!(h.state().toast.is_none());
    h.input_mut().time = None;

    h.input_mut().focused = true;
    h.run_steps(2);
    assert_eq!(
        h.state().toast.as_ref().map(|(msg, _)| msg.as_str()),
        Some("“doc.pdf” changed on disk and was reloaded. Right-click NanoDoc to reparse.")
    );
    h.get_by_label("NanoDoc: file content changed");
    h.get_by_label("File content changed; right-click NanoDoc to reparse");
    assert!(h.query_by_label("NanoDoc: enhancement unavailable").is_none());
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    assert_eq!(h.query_all_by_label("File content changed; right-click NanoDoc to reparse").count(), 2);

    // Starting and completing a reparse clears the content-changed badge.
    let (sender, receiver) = mpsc::channel();
    let bytes = h.state().session.get(id).unwrap().bytes.clone();
    h.state_mut().nanodoc_reparse_needed.remove(&id);
    h.state_mut().pending_nanodoc.push(crate::PendingNanoDoc { id, bytes, receiver, progress: Default::default(), retrying: false });
    h.run_steps(2);
    assert!(h.query_by_label("NanoDoc: file content changed").is_none());
    h.get_by_label("NanoDoc: enhancement processing");
    sender.send(Ok(parsed.into())).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("NanoDoc: file content changed").is_none());
    h.get_by_label("NanoDoc: block copying available");

    // Turning NanoDoc off still notifies on disk reload, without the NanoDoc reparse hint.
    h.state_mut().set_option("nanodoc", "off").unwrap();
    h.state_mut().toast = None;
    let third = h.state_mut().session.create_blank(300.0, 400.0, 3).unwrap();
    std::fs::write(&path, third.as_ref()).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(120)).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.get(id).unwrap().info.pages.len(), 3);
    assert_eq!(h.state().toast.as_ref().map(|(msg, _)| msg.as_str()), Some("“doc.pdf” changed on disk and was reloaded."));
    assert!(h.query_by_label("File content changed; right-click NanoDoc to reparse").is_none());

    // Chinese UI catalogs include all new strings.
    let zh_hans = crate::i18n::Lang::from_code("zh-hans").unwrap();
    let zh_hant = crate::i18n::Lang::from_code("zh-hant").unwrap();
    for key in [
        "“{name}” changed on disk and was reloaded. Right-click NanoDoc to reparse.",
        "“{name}” changed on disk and was reloaded.",
        "Saved “{name}”. File content changed; right-click NanoDoc to reparse.",
        "File content changed; right-click NanoDoc to reparse",
        "File content changed; save, then right-click NanoDoc to reparse",
        "NanoDoc: file content changed",
        "NanoDoc: file content changed (unsaved)",
    ] {
        assert_ne!(crate::i18n::tr(zh_hans, key), key, "missing zh-hans translation for {key:?}");
        assert_ne!(crate::i18n::tr(zh_hant, key), key, "missing zh-hant translation for {key:?}");
    }
}

#[test]
fn in_client_annotation_and_save_unify_content_changed_prompts() {
    use egui_kittest::{Harness, kittest::Queryable};

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = std::env::temp_dir().join(format!("nanopdf-nanodoc-local-edit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = TempDir(dir.clone());
    let path = dir.join("annotated.pdf");

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    let bytes = app.session.create_blank(300.0, 400.0, 1).unwrap();
    std::fs::write(&path, bytes.as_ref()).unwrap();
    app.open_path(&path.to_string_lossy());
    app.pending_nanodoc.clear();
    app.toast = None;

    let parsed = nanodoc_client::ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "lines":[{"text":"OCR", "chars":[
                {"text":"O","box":[10,10,20,20]},
                {"text":"C","box":[20,10,30,20]},
                {"text":"R","box":[30,10,40,20]}
            ]}]
        }]})),
    };
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(4);
    let id = h.state().views[0].id;
    h.state_mut().pending_nanodoc.clear();
    h.state_mut().toast = None;
    assert!(h.state_mut().apply_nanodoc_result(id, &parsed));
    h.run_steps(2);

    // Annotating inside NanoPDF notifies once and shows the unified unsaved content-changed prompt.
    let highlight = nanopdf_engine::Shape::TextMarkup {
        kind: nanopdf_engine::Markup::Highlight,
        quads: vec![nanopdf_engine::rect_quad([10.0, 10.0, 40.0, 20.0])],
    };
    assert!(h.state_mut().apply_edit(nanopdf_engine::Edit::AddAnnotation(nanopdf_engine::NewAnnotation {
        page: 0,
        style: nanopdf_engine::Style::default_for(&highlight),
        shape: highlight,
        contents: "note".into(),
        author: String::new(),
    })));
    assert_eq!(h.state().toast.as_ref().map(|(msg, _)| msg.as_str()), Some("File content changed; save, then right-click NanoDoc to reparse"));
    h.state_mut().toast = None;
    // Further edits while already dirty do not spam repeated toasts.
    let underline = nanopdf_engine::Shape::TextMarkup {
        kind: nanopdf_engine::Markup::Underline,
        quads: vec![nanopdf_engine::rect_quad([10.0, 30.0, 40.0, 40.0])],
    };
    assert!(h.state_mut().apply_edit(nanopdf_engine::Edit::AddAnnotation(nanopdf_engine::NewAnnotation {
        page: 0,
        style: nanopdf_engine::Style::default_for(&underline),
        shape: underline,
        contents: "second".into(),
        author: String::new(),
    })));
    assert!(h.state().toast.is_none());

    h.run_steps(2);
    h.get_by_label("NanoDoc: file content changed (unsaved)");
    h.get_by_label("File content changed; save, then right-click NanoDoc to reparse");
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    assert_eq!(h.query_all_by_label("File content changed; save, then right-click NanoDoc to reparse").count(), 2);

    // Saving in place transitions to the exact same saved content-changed state as external disk reloads.
    assert!(h.state_mut().save_active(crate::SaveTarget::InPlace));
    assert_eq!(
        h.state().toast.as_ref().map(|(msg, _)| msg.as_str()),
        Some("Saved “annotated.pdf”. File content changed; right-click NanoDoc to reparse.")
    );
    h.run_steps(2);
    h.get_by_label("NanoDoc: file content changed");
    assert!(h.query_all_by_label("File content changed; right-click NanoDoc to reparse").count() >= 1);
    h.get_by_label("NanoDoc page enhancement").hover();
    h.run_steps(90);
    assert!(h.query_all_by_label("File content changed; right-click NanoDoc to reparse").count() >= 2);
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{prefix}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_local_compare(h: &mut egui_kittest::Harness<'_, NanoPdfApp>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        h.run_steps(2);
        let ready = h.state().active_compare_session().is_some_and(|s| s.pending_local.is_none())
            && h.state().active_compare().is_some_and(|c| matches!(c.outcome, nanopdf_engine::compare::CompareOutcome::Local { .. }));
        if ready {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("timed out waiting for local compare");
}

#[test]
fn signing_out_in_compare_returns_both_sides_to_native_and_runs_local_compare() {
    use egui_kittest::{Harness, kittest::Queryable};
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{CachedDiff, DiffProgress, NanoDocDiffData};

    let dir = TempDir::new("nanopdf-compare-logout");

    let s = nanopdf_engine::Session::new();
    let old_bytes = s.create_from_text("t", "Original clause alpha").unwrap().to_vec();
    let new_bytes = s.create_from_text("t", "Revised clause beta").unwrap().to_vec();
    let old_path = dir.0.join("scan_A_original.pdf");
    std::fs::write(&old_path, &old_bytes).unwrap();

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    app.open_bytes("scan_B_revised.pdf", None, new_bytes).unwrap();
    let new_id = app.views[0].id;
    app.compare_draft.old = Some(crate::compare_ui::CompareSource::Path(old_path));
    app.compare_draft.new = Some(crate::compare_ui::CompareSource::Tab(new_id));
    app.compare_draft.nanodoc_enabled = true;
    app.run_compare();
    // Replace the real network worker with a deterministic synthetic NanoDoc result that rotates both sides.
    let pending = app.active_compare_session_mut().unwrap().pending.take().expect("NanoDoc compare job started");
    pending.cancel.store(true, Ordering::Relaxed);
    let old_id = pending.old_id;
    let (tx, rx) = mpsc::channel();
    app.set_pending_compare(crate::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: pending.old_bytes,
        new_bytes: pending.new_bytes,
        receiver: rx,
        progress: DiffProgress::default(),
        cancel: Arc::new(AtomicBool::new(false)),
        force: false,
    });
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Original clause alpha"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Revised clause beta"}]
        }]
    }))
    .unwrap();
    tx.send(Ok(CachedDiff {
        data: Arc::new(payload),
        left_rotations: [(0, 270.0)].into(),
        right_rotations: [(0, 90.0)].into(),
        source: "cache",
        warning: None,
    }))
    .unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(4);

    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::NanoDoc(_))));
    assert_eq!(h.state().active_compare_session().unwrap().companion.as_ref().unwrap().view.page_xform(0).unwrap().rot, 90.0);
    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 270.0);
    h.get_by_label("Next difference");

    // Disabling page enhancement alone (while still signed in) keeps the active NanoDoc comparison intact.
    h.state_mut().set_option("nanodoc", "off").unwrap();
    h.run_steps(3);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::NanoDoc(_))));
    assert_eq!(h.state().active_compare_session().unwrap().companion.as_ref().unwrap().view.page_xform(0).unwrap().rot, 90.0);
    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 270.0);

    // Signing out of NanoDoc (even after enhancement was already toggled off) must return BOTH
    // companion left and tab right views to native orientation and switch to local fast comparison.
    h.state_mut().set_option("nanodoc", "logout").unwrap();
    wait_local_compare(&mut h);

    assert!(!h.state().nanodoc_account_ui.signed_in());
    assert!(!h.state().nanodoc_signed_in_for_compare());
    assert!(!h.state().compare_draft.nanodoc_enabled);
    assert!(h.state().active_compare_session().unwrap().pending.is_none());
    assert!(h.state().active_compare_session().unwrap().error.is_none());
    assert_eq!(h.state().active_compare_session().unwrap().companion.as_ref().unwrap().view.page_xform(0).unwrap().rot, 0.0);
    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 0.0);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::Local { .. })));
    assert!(h.query_by_label("Next difference").is_none());
    assert!(h.query_by_label("Cached").is_none());
    h.get_by_label("2 Replaced");
    assert!(h.state().active_compare_session().unwrap().companion.as_ref().unwrap().view.compare_blocks.is_empty());
    assert!(h.state().views[0].compare_blocks.is_empty());
    assert!(!h.state().active_compare_session().unwrap().companion.as_ref().unwrap().view.compare_marks.is_empty());
    assert!(!h.state().views[0].compare_marks.is_empty());
}

#[test]
fn signing_out_while_cloud_compare_is_pending_cancels_and_falls_back_to_local() {
    use egui_kittest::{Harness, kittest::Queryable};
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::DiffProgress;

    let s = nanopdf_engine::Session::new();
    let v1 = s.create_from_text("t", "Baseline version text").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Updated version text").unwrap().to_vec();

    let mut app = test_app();
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    app.open_bytes("v1.pdf", None, v1).unwrap();
    app.open_bytes("v2.pdf", None, v2).unwrap();
    let old_id = app.views[0].id;
    let new_id = app.views[1].id;
    let (_tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.compare_draft.nanodoc_enabled = true;
    app.set_pending_compare(crate::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: app.session.get(old_id).unwrap().bytes.clone(),
        new_bytes: app.session.get(new_id).unwrap().bytes.clone(),
        receiver: rx,
        progress: DiffProgress::default(),
        cancel: cancel.clone(),
        force: false,
    });
    app.right = Some(crate::RightPanel::Compare);

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(2);
    h.get_by_label("Uploading files…");

    h.state_mut().sign_out_nanodoc();
    wait_local_compare(&mut h);

    assert!(cancel.load(Ordering::Relaxed));
    assert!(h.state().active_compare_session().unwrap().pending.is_none());
    assert!(!h.state().compare_draft.nanodoc_enabled);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::Local { .. })));
    h.get_by_label("1 Replaced");
}

#[test]
fn compare_page_nanodoc_switch_exposes_context_menu_for_account_and_cache_actions() {
    use egui_kittest::{Harness, kittest::Queryable};
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{CachedDiff, DiffProgress, NanoDocDiffData};

    let s = nanopdf_engine::Session::new();
    let v1 = s.create_from_text("t", "Clause one unchanged").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two unchanged").unwrap().to_vec();

    let mut app = test_app();
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    app.open_bytes("v1.pdf", None, v1).unwrap();
    app.open_bytes("v2.pdf", None, v2).unwrap();
    let old_id = app.views[0].id;
    let new_id = app.views[1].id;
    let (tx, rx) = mpsc::channel();
    app.compare_draft.nanodoc_enabled = true;
    app.set_pending_compare(crate::compare_ui::PendingCompare {
        old_id,
        new_id,
        old_bytes: app.session.get(old_id).unwrap().bytes.clone(),
        new_bytes: app.session.get(new_id).unwrap().bytes.clone(),
        receiver: rx,
        progress: DiffProgress::default(),
        cancel: Arc::new(AtomicBool::new(false)),
        force: false,
    });
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause one unchanged"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause two unchanged"}]
        }]
    }))
    .unwrap();
    tx.send(Ok(CachedDiff {
        data: Arc::new(payload),
        left_rotations: [(0, 90.0)].into(),
        right_rotations: [(0, 270.0)].into(),
        source: "cache",
        warning: None,
    }))
    .unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(4);

    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 270.0);
    assert_eq!(h.state().views[1].page_xform(0).unwrap().rot, 90.0);

    // Right-clicking the NanoDoc switch in the Compare topbar opens the NanoDoc context menu.
    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    h.get_by_label("Synthetic account");
    assert_eq!(h.query_all_by_label("Recompare").count(), 2);
    h.get_by_label("Clear NanoDoc cached results");
    h.get_by_label("Sign out of NanoDoc").click();
    wait_local_compare(&mut h);

    assert!(!h.state().nanodoc_account_ui.signed_in());
    assert_eq!(h.state().views[0].page_xform(0).unwrap().rot, 0.0);
    assert_eq!(h.state().views[1].page_xform(0).unwrap().rot, 0.0);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::Local { .. })));

    // While signed out, right-clicking offers Sign in to NanoDoc and Clear NanoDoc cached results.
    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    h.get_by_label("Clear NanoDoc cached results");
    h.get_by_label("Sign in to NanoDoc").click();
    h.run_steps(2);
    assert!(h.state().compare_draft.pending_login_enable);
    assert!(h.state().nanodoc_login_open());
}

#[test]
fn single_document_nanodoc_enhancement_and_overlay_toggle_only_affect_active_tab() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();

    let b1 = app.session.create_blank(300.0, 400.0, 1).unwrap().as_ref().clone();
    let b2 = app.session.create_blank(300.0, 400.0, 1).unwrap().as_ref().clone();
    let b3 = app.session.create_blank(300.0, 400.0, 1).unwrap().as_ref().clone();
    app.open_bytes("doc1.pdf", None, b1).unwrap();
    app.open_bytes("doc2.pdf", None, b2).unwrap();
    let id1 = app.views[0].id;
    let id2 = app.views[1].id;

    let parsed = nanodoc_client::ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "lines":[{"text":"OCR", "chars":[
                {"text":"O","box":[10,10,20,20]},
                {"text":"C","box":[20,10,30,20]},
                {"text":"R","box":[30,10,40,20]}
            ]}]
        }]})),
    };
    assert!(app.apply_nanodoc_result(id1, &parsed));
    assert!(app.apply_nanodoc_result(id2, &parsed));

    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(3);

    // Active tab is doc2 (index 1). Toggle its layout blocks overlay on without affecting doc1.
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_label("Show NanoDoc layout blocks").click();
    h.run_steps(2);
    assert!(h.state().views[1].nanodoc_overlay);
    assert!(!h.state().views[0].nanodoc_overlay);

    // Turn off NanoDoc enhancement on doc2; doc1 stays enhanced and toggled on.
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(3);
    assert!(!h.state().nanodoc_enabled_for(id2));
    assert!(h.state().nanodoc_document(id2).is_none());
    assert!(!h.state().views[1].nanodoc_overlay);
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
    h.get_by_label("NanoDoc: native text selection");
    assert!(h.query_by_label("Show NanoDoc layout blocks").is_none());

    assert!(h.state().nanodoc_enabled_for(id1));
    assert!(h.state().nanodoc_document(id1).is_some());

    // Switch back to doc1: toolbar toggle, block copying, and layout checkbox remain independent.
    h.state_mut().active = Some(0);
    h.run_steps(3);
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_label("NanoDoc: block copying available");
    assert_eq!(h.get_by_label("Show NanoDoc layout blocks").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));

    // Opening a new doc3 starts with enhancement enabled while doc2 remains off.
    h.state_mut().open_bytes("doc3.pdf", None, b3).unwrap();
    h.run_steps(2);
    let id3 = h.state().views[2].id;
    assert!(h.state().nanodoc_enabled_for(id3));
    assert!(!h.state().nanodoc_enabled_for(id2));
    assert!(h.state().nanodoc_enabled_for(id1));

    // Re-enabling doc2 only turns doc2 back on.
    h.state_mut().active = Some(1);
    h.run_steps(2);
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(2);
    assert!(h.state().nanodoc_enabled_for(id2));
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    assert!(h.state().nanodoc_enabled_for(id1));
    assert!(h.state().nanodoc_enabled_for(id3));
}

#[test]
fn clearing_cache_in_single_doc_or_compare_removes_only_current_entry_and_keeps_active_state() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::time::{Duration, Instant};

    let _guard = TempDir::new("nanopdf-clear-scoped");
    let dir = &_guard.0;
    std::fs::create_dir_all(dir.join("diff")).unwrap();

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.set_nanodoc_cache_directory(dir.clone());
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    let account = app.nanodoc_account_ui.account.as_ref().unwrap();
    let scope = account.cache_scope().to_owned();
    let base_url = account.settings().base_url;

    // Two single-doc tabs, each with a disk cache entry and active in-memory enhancement.
    let d1_bytes = app.session.create_from_text("t", "Document one").unwrap().to_vec();
    let d2_bytes = app.session.create_from_text("t", "Document two").unwrap().to_vec();
    app.open_bytes("doc1.pdf", None, d1_bytes.clone()).unwrap();
    app.open_bytes("doc2.pdf", None, d2_bytes.clone()).unwrap();
    let id1 = app.views[0].id;
    let id2 = app.views[1].id;
    let parsed = nanodoc_client::ParseResult {
        markdown: String::new(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph", "locations":[{"page":1,"box":[10,10,40,20]}],
            "lines":[{"text":"OCR", "chars":[
                {"text":"O","box":[10,10,20,20]},
                {"text":"C","box":[20,10,30,20]},
                {"text":"R","box":[30,10,40,20]}
            ]}]
        }]})),
    };
    assert!(app.apply_nanodoc_result(id1, &parsed));
    assert!(app.apply_nanodoc_result(id2, &parsed));
    app.nanodoc_cache_sources.insert(id1, "cache");
    app.nanodoc_cache_sources.insert(id2, "cache");

    let doc_key1 = nanodoc_client::NanoDocCache::cache_key_for_base(&base_url, &d1_bytes, &scope).unwrap();
    let doc_key2 = nanodoc_client::NanoDocCache::cache_key_for_base(&base_url, &d2_bytes, &scope).unwrap();
    std::fs::write(dir.join(format!("{doc_key1}.json")), br"{}").unwrap();
    std::fs::write(dir.join(format!("{doc_key2}.json")), br"{}").unwrap();

    // Two comparisons, each with a DiffCache entry and Cached badge.
    let a_old = app.session.create_from_text("t", "Alpha old").unwrap().to_vec();
    let a_new = app.session.create_from_text("t", "Alpha new").unwrap().to_vec();
    let b_old = app.session.create_from_text("t", "Beta old").unwrap().to_vec();
    let b_new = app.session.create_from_text("t", "Beta new").unwrap().to_vec();
    app.open_bytes("a_old.pdf", None, a_old.clone()).unwrap();
    app.open_bytes("a_new.pdf", None, a_new.clone()).unwrap();
    app.open_bytes("b_old.pdf", None, b_old.clone()).unwrap();
    app.open_bytes("b_new.pdf", None, b_new.clone()).unwrap();
    let (a_old_id, a_new_id, b_old_id, b_new_id) = (app.views[2].id, app.views[3].id, app.views[4].id, app.views[5].id);

    let payload_a: NanoDocDiffData = serde_json::from_value(serde_json::json!({"diffs": []})).unwrap();
    let payload_b: NanoDocDiffData = serde_json::from_value(serde_json::json!({"diffs": []})).unwrap();
    let resolved_a = app.session.resolve_nanodoc_diff(a_old_id, a_new_id, Arc::new(payload_a)).unwrap();
    let resolved_b = app.session.resolve_nanodoc_diff(b_old_id, b_new_id, Arc::new(payload_b)).unwrap();
    app.set_compare_state(crate::compare_ui::CompareState::new(a_old_id, a_new_id, CompareOutcome::NanoDoc(resolved_a), true, true));
    app.set_compare_state(crate::compare_ui::CompareState::new(b_old_id, b_new_id, CompareOutcome::NanoDoc(resolved_b), true, true));

    let diff_key_a = nanodoc_client::DiffCache::cache_key_for_base(&base_url, &a_old, &a_new, &scope).unwrap();
    let diff_key_b = nanodoc_client::DiffCache::cache_key_for_base(&base_url, &b_old, &b_new, &scope).unwrap();
    std::fs::write(dir.join("diff").join(format!("{diff_key_a}.json")), br"{}").unwrap();
    std::fs::write(dir.join("diff").join(format!("{diff_key_b}.json")), br"{}").unwrap();

    // Active tab starts on doc2 (index 1).
    app.active = Some(1);
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(3);
    h.get_by_label("NanoDoc: block copying available (cached)");

    // Clear cache on doc2 via context menu: keeps doc2 enhanced, removes doc2 disk cache & cached label, leaves doc1 & diffs intact.
    h.get_by_label("NanoDoc page enhancement").click_secondary();
    h.run_steps(2);
    h.get_by_label("Clear NanoDoc cached results").click();
    h.run_steps(2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().nanodoc_cache_action.is_some() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(h.state().nanodoc_cache_action.is_none());
    assert_eq!(
        h.state().toast.as_ref().map(|(m, _)| m.as_str()),
        Some("Cleared NanoDoc cache for this document. Reopening or reparsing will upload again.")
    );
    assert!(!dir.join(format!("{doc_key2}.json")).exists());
    assert!(dir.join(format!("{doc_key1}.json")).exists());
    assert!(h.state().nanodoc_enabled_for(id2));
    assert!(h.state().nanodoc_document(id2).is_some());
    assert_eq!(h.state().nanodoc_cache_sources.get(&id1), Some(&"cache"));
    assert_eq!(h.state().nanodoc_cache_sources.get(&id2), None);
    h.get_by_label("NanoDoc: block copying available");

    // Switch to comparison B (b_new_id at index 5) and clear its cache: removes only diff_key_b and B's Cached badge.
    h.state_mut().active = Some(5);
    h.run_steps(3);
    h.get_by_label("Cached");
    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    h.get_by_label("Clear NanoDoc cached results").click();
    h.run_steps(2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().nanodoc_cache_action.is_some() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(h.state().nanodoc_cache_action.is_none());
    assert_eq!(
        h.state().toast.as_ref().map(|(m, _)| m.as_str()),
        Some("Cleared NanoDoc cache for this comparison. Reopening or recomparing will upload again.")
    );
    assert!(!dir.join("diff").join(format!("{diff_key_b}.json")).exists());
    assert!(dir.join("diff").join(format!("{diff_key_a}.json")).exists());
    assert!(dir.join(format!("{doc_key1}.json")).exists());
    assert!(!h.state().compare_for(b_new_id).unwrap().is_nanodoc_cache);
    assert!(h.state().compare_session_for_host(b_new_id).unwrap().nanodoc_enabled);
    assert!(matches!(h.state().compare_for(b_new_id).unwrap().outcome, CompareOutcome::NanoDoc(_)));
    assert!(h.query_by_label("Cached").is_none());
    assert!(h.state().compare_for(a_new_id).unwrap().is_nanodoc_cache);
}

#[test]
fn preferences_nanodoc_auto_enable_and_clear_all_cache_work_end_to_end() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::time::{Duration, Instant};

    let _guard = TempDir::new("nanopdf-prefs-nanodoc");
    let dir = &_guard.0;
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(cache_dir.join("diff")).unwrap();

    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.set_nanodoc_cache_directory(cache_dir.clone());
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(true)))).unwrap();
    assert!(app.nanodoc_auto_enable);

    // Open an existing doc while auto-enable is true (default).
    let d1_bytes = app.session.create_from_text("t", "Existing doc").unwrap().to_vec();
    app.open_bytes("existing.pdf", None, d1_bytes.clone()).unwrap();
    let id1 = app.views[0].id;
    assert!(app.nanodoc_enabled_for(id1));
    app.nanodoc_cache_sources.insert(id1, "cache");

    // Seed both a single-doc cache file and a diff cache file on disk.
    let doc_key = nanodoc_client::NanoDocCache::cache_key_for_base(&app.nanodoc_settings.base_url, &d1_bytes, "scope-a").unwrap();
    let diff_key = nanodoc_client::DiffCache::cache_key_for_base(&app.nanodoc_settings.base_url, &d1_bytes, b"other", "scope-a").unwrap();
    std::fs::write(cache_dir.join(format!("{doc_key}.json")), br"{}").unwrap();
    std::fs::write(cache_dir.join("diff").join(format!("{diff_key}.json")), br"{}").unwrap();

    // Write a second PDF on disk to test opening a file after disabling auto-enable.
    let d2_bytes = app.session.create_from_text("t", "Opened later").unwrap().to_vec();
    let d2_path = dir.join("opened_later.pdf");
    std::fs::write(&d2_path, &d2_bytes).unwrap();

    app.set_option("dialog", "preferences").unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(4);

    // Scroll to the NanoDoc controls in General & Interface and verify default is Yes.
    h.get_by_label("Auto-enable NanoDoc enhancement: Yes").scroll_to_me();
    h.run_steps(5);
    assert_eq!(h.get_by_label("Auto-enable NanoDoc enhancement: Yes").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    assert_eq!(h.get_by_label("Auto-enable NanoDoc enhancement: No").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));

    // Switch auto-enable to No and verify persistence roundtrip.
    h.get_by_label("Auto-enable NanoDoc enhancement: No").click();
    h.run_steps(2);
    assert!(!h.state().nanodoc_auto_enable);
    let saved = h.state().persist();
    let mut restarted = test_app();
    restarted.restore(&saved);
    assert!(!restarted.nanodoc_auto_enable);

    // Clear all caches from Preferences and verify toast + disk cleanup.
    h.get_by_label("Clear all NanoDoc cached results").scroll_to_me();
    h.run_steps(5);
    h.get_by_label("Clear all NanoDoc cached results").click();
    h.run_steps(2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().nanodoc_cache_action.is_some() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(h.state().nanodoc_cache_action.is_none());
    assert!(!cache_dir.join(format!("{doc_key}.json")).exists());
    assert!(!cache_dir.join("diff").join(format!("{diff_key}.json")).exists());
    assert!(h.state().nanodoc_cache_sources.is_empty());
    assert_eq!(h.state().toast.as_ref().map(|(m, _)| m.as_str()), Some("NanoDoc cached results and task receipts cleared"));

    // Close Preferences and open a new document from disk: it must NOT auto-enable or auto-parse.
    h.get_by_label("OK").click();
    h.run_steps(3);
    h.state_mut().open_bytes("opened_later.pdf", Some(d2_path.to_string_lossy().into_owned()), d2_bytes).unwrap();
    h.run_steps(3);
    let id2 = h.state().views[1].id;
    assert!(!h.state().nanodoc_enabled_for(id2));
    assert!(h.state().pending_nanodoc.is_empty(), "auto-enable off must not start upload on open");
    assert!(h.state().nanodoc_enabled_for(id1), "already-open doc remains enabled");
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));

    // User can still manually enable enhancement on the newly opened tab.
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(2);
    assert!(h.state().nanodoc_enabled_for(id2));
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.state_mut().pending_nanodoc.clear();
}

#[test]
fn compare_while_signed_out_prompts_login_and_runs_nanodoc_after_signin() {
    use egui_kittest::{Harness, kittest::Queryable};

    let s = nanopdf_engine::Session::new();
    let v1 = s.create_from_text("t", "Baseline clause one").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Revised clause two").unwrap().to_vec();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| {
        let mut app = test_app();
        app.set_option("language", "en").unwrap();
        app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
        app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
        app
    });
    h.run_steps(4);

    assert!(h.state_mut().execute("doc.compare"));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Compare").click();
    h.run_steps(3);

    // Signed-out compare opens the workspace and automatically prompts NanoDoc login.
    assert!(h.state().nanodoc_login_open());
    h.get_by_label("Sign in to NanoDoc");
    assert!(h.state().compare_draft.pending_login_enable);
    assert!(h.state().active_compare_session().is_some_and(|sess| sess.pending_login_enable));

    // Completing sign-in closes the login modal and automatically starts NanoDoc comparison.
    let (sender, receiver) = mpsc::channel();
    {
        let app = h.state_mut();
        app.nanodoc_account_ui.cancel.store(true, Ordering::Relaxed);
        app.nanodoc_account_ui.cancel = Arc::new(AtomicBool::new(false));
        app.nanodoc_account_ui.receiver = Some(receiver);
    }
    sender.send(LoginEvent::SignedIn(Box::new(NanoDocAccountSession::from_saved(saved_account(true)).unwrap()))).unwrap();
    h.run_steps(3);

    assert!(!h.state().nanodoc_login_open());
    assert!(h.state().nanodoc_account_ui.signed_in());
    assert!(h.state().compare_draft.nanodoc_enabled);
    let sess = h.state_mut().active_compare_session_mut().expect("active compare session");
    assert!(sess.nanodoc_enabled);
    assert!(!sess.pending_login_enable);
    let pending = sess.pending.take().expect("NanoDoc compare started automatically after sign-in");
    pending.cancel.store(true, Ordering::Relaxed);
}

#[test]
fn reparsing_when_nanodoc_switch_is_off_enables_and_applies_enhancement() {
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use nanodoc_client::ParseResult;

    let mut source = nanopdf_engine::Session::new();
    let blank = source.create_blank(400.0, 300.0, 1).unwrap();
    let source_id = source.open("reparse-off.pdf", None, blank, None).unwrap();
    source
        .apply(
            source_id,
            nanopdf_engine::Edit::AddText {
                page: 0,
                text: nanopdf_engine::AddedText { text: "OCR".into(), rect: [10.0, 280.0, 40.0, 290.0], size: 10.0, ..Default::default() },
            },
        )
        .unwrap();
    let doc_bytes = source.save_bytes(source_id).unwrap();

    // Start signed in with NanoDoc switch OFF (`saved_account(false)`).
    let mut app = test_app();
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(false)))).unwrap();
    app.open_bytes("reparse-off.pdf", None, doc_bytes.to_vec()).unwrap();
    let id = app.views[0].id;
    assert!(!app.nanodoc_enabled_for(id));

    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_| app);
    h.run_steps(3);
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));

    // Unsaved edits must still refuse reparse without flipping NanoDoc on.
    assert!(h.state_mut().apply_edit(nanopdf_engine::Edit::AddText {
        page: 0,
        text: nanopdf_engine::AddedText { text: "Draft".into(), rect: [40.0, 100.0, 120.0, 120.0], ..Default::default() },
    }));
    h.get_by_label("NanoDoc page enhancement").click_secondary();
    h.run_steps(2);
    let reparse_btn = h.get_by_label("Reparse current file (creates a new task)");
    assert!(!reparse_btn.accesskit_node().is_disabled(), "Reparse must not be grayed out when NanoDoc switch is off");
    reparse_btn.click();
    h.run_steps(2);
    assert!(!h.state().nanodoc_enabled_for(id));
    assert!(h.state().pending_nanodoc.is_empty());
    assert_eq!(h.state().toast.as_ref().map(|(m, _)| m.as_str()), Some("Save the current file before reparsing with NanoDoc."));

    // Mark saved, then click Reparse from context menu while NanoDoc switch is still off.
    let saved = h.state_mut().session.save_bytes(id).unwrap();
    h.state_mut().session.mark_saved(id, saved.clone(), None).unwrap();
    h.run_steps(2);
    h.get_by_label("NanoDoc page enhancement").click_secondary();
    h.run_steps(2);
    let reparse_btn = h.get_by_label("Reparse current file (creates a new task)");
    assert!(!reparse_btn.accesskit_node().is_disabled());
    reparse_btn.click();
    h.run_steps(2);

    assert!(h.state().nanodoc_enabled_for(id));
    assert_eq!(h.get_by_label("NanoDoc page enhancement").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    assert_eq!(h.state().pending_nanodoc.len(), 1);

    // Replace the real network worker channel with a deterministic synthetic parse completion.
    let (sender, receiver) = mpsc::channel();
    h.state_mut().pending_nanodoc[0].receiver = receiver;
    let parsed = ParseResult {
        markdown: "OCR".into(),
        result_json: Some(serde_json::json!({"items":[{
            "type":"paragraph",
            "locations":[{"page":1,"box":[10,10,40,20]}],
            "lines":[{"text":"OCR","chars":[
                {"text":"O","box":[10,10,20,20]},
                {"text":"C","box":[20,10,30,20]},
                {"text":"R","box":[30,10,40,20]}
            ]}]
        }]})),
    };
    sender.send(Ok(parsed.into())).unwrap();
    h.run_steps(3);

    assert!(h.state().nanodoc_enabled_for(id));
    assert!(h.state().nanodoc_document(id).is_some());
    h.get_by_label("NanoDoc: block copying available");

    // Also verify when global settings are enabled but ONLY this tab's switch was turned off.
    h.get_by_label("NanoDoc page enhancement").click();
    h.run_steps(2);
    assert!(!h.state().nanodoc_enabled_for(id));
    assert!(h.state().nanodoc_document(id).is_none());

    h.get_by_label("NanoDoc page enhancement").click_secondary();
    h.run_steps(2);
    let reparse_btn = h.get_by_label("Reparse current file (creates a new task)");
    assert!(!reparse_btn.accesskit_node().is_disabled());
    reparse_btn.click();
    h.run_steps(2);
    assert!(h.state().nanodoc_enabled_for(id));
    assert_eq!(h.state().pending_nanodoc.len(), 1);
    h.state_mut().pending_nanodoc.clear();
}

#[test]
fn recompare_from_context_menu_when_nanodoc_switch_is_off_enables_and_applies_nanodoc_compare() {
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::{CachedDiff, NanoDocDiffData};

    let s = nanopdf_engine::Session::new();
    let v1 = s.create_from_text("t", "Clause one baseline").unwrap().to_vec();
    let v2 = s.create_from_text("t", "Clause two revised").unwrap().to_vec();

    // Start signed in with NanoDoc switch OFF (`saved_account(false)`) and an active local comparison.
    let mut app = test_app();
    app.set_option("language", "en").unwrap();
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_account(false)))).unwrap();
    app.open_bytes("v1.pdf", None, v1.clone()).unwrap();
    app.open_bytes("v2.pdf", None, v2.clone()).unwrap();
    let old_id = app.views[0].id;
    let new_id = app.views[1].id;
    let comparison = app.session.compare(old_id, new_id).unwrap();
    let state = crate::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::Local { comparison, visual: Vec::new() }, true, false);
    app.set_compare_state(state);
    app.right = Some(crate::RightPanel::Compare);

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(3);
    assert!(!h.state().active_compare_session().unwrap().nanodoc_enabled);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));

    // Right-click the NanoDoc compare switch: Recompare in the context menu is NOT grayed out.
    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    let menu_recompare =
        h.query_all_by_label("Recompare").min_by_key(|n| n.rect().left().round() as i32).expect("Recompare button in NanoDoc context menu");
    assert!(!menu_recompare.accesskit_node().is_disabled(), "Recompare must not be grayed out when NanoDoc switch is off");
    menu_recompare.click();
    h.run_steps(2);

    assert!(h.state().nanodoc_settings.is_enabled());
    assert!(h.state().active_compare_session().unwrap().nanodoc_enabled);
    assert_eq!(h.get_by_label("NanoDoc cloud comparison").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    let (sender, receiver) = mpsc::channel();
    {
        let sess = h.state_mut().active_compare_session_mut().unwrap();
        let pending = sess.pending.as_mut().expect("forced NanoDoc compare job started");
        assert!(pending.force, "context-menu Recompare must bypass diff cache");
        pending.receiver = receiver;
    }

    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "left": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause one baseline"}],
            "right": [{"page": 0, "location": [40.0, 40.0, 200.0, 60.0], "source_text": "Clause two revised"}]
        }]
    }))
    .unwrap();
    sender
        .send(Ok(CachedDiff {
            data: Arc::new(payload),
            left_rotations: Default::default(),
            right_rotations: Default::default(),
            source: "uploaded",
            warning: None,
        }))
        .unwrap();
    h.run_steps(3);

    assert!(h.state().active_compare_session().unwrap().nanodoc_enabled);
    assert!(matches!(h.state().active_compare().map(|c| &c.outcome), Some(CompareOutcome::NanoDoc(_))));
    h.get_by_label("Next difference");

    // Also verify when global settings are enabled, switching back to local and clicking context-menu Recompare re-enables NanoDoc.
    h.get_by_label("NanoDoc cloud comparison").click();
    wait_local_compare(&mut h);
    assert!(!h.state().active_compare_session().unwrap().nanodoc_enabled);

    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    let menu_recompare =
        h.query_all_by_label("Recompare").min_by_key(|n| n.rect().left().round() as i32).expect("Recompare button in NanoDoc context menu");
    assert!(!menu_recompare.accesskit_node().is_disabled());
    menu_recompare.click();
    h.run_steps(2);
    assert!(h.state().active_compare_session().unwrap().nanodoc_enabled);
    let pending = h.state_mut().active_compare_session_mut().unwrap().pending.take().expect("NanoDoc compare job started");
    pending.cancel.store(true, Ordering::Relaxed);
}

#[test]
fn signing_out_then_clearing_cache_removes_entries_for_relogin_in_single_doc_and_compare() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use nanopdf_engine::compare::CompareOutcome;
    use nanopdf_engine::nanodoc::NanoDocDiffData;
    use std::time::{Duration, Instant};

    let _guard = TempDir::new("nanopdf-signout-clear-relogin");
    let dir = &_guard.0;
    std::fs::create_dir_all(dir.join("diff")).unwrap();

    // Deterministic subject-backed scope reused when the same account signs back in.
    let scope = "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2".to_owned();
    let base_url = "https://example.test/nanodoc".to_owned();
    let saved_with_scope = |enabled| NanoDocSavedAccount { cache_scope: scope.clone(), ..saved_account(enabled) };

    // Part 1: Single document flow (signed in -> sign out -> clear cache -> sign back in).
    let mut app = test_app();
    app.system_clipboard = false;
    app.set_option("language", "en").unwrap();
    app.set_nanodoc_cache_directory(dir.clone());
    app.restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_with_scope(true)))).unwrap();

    let doc_bytes = app.session.create_from_text("t", "Single document body").unwrap().to_vec();
    app.open_bytes("single.pdf", None, doc_bytes.clone()).unwrap();
    let doc_id = app.views[0].id;
    let doc_key = nanodoc_client::NanoDocCache::cache_key_for_base(&base_url, &doc_bytes, &scope).unwrap();
    std::fs::write(dir.join(format!("{doc_key}.json")), br"{}").unwrap();
    std::fs::write(dir.join(format!("{doc_key}.job")), br"{}").unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_| app);
    h.run_steps(3);

    h.get_by_label("NanoDoc page enhancement").click_secondary();
    h.run_steps(2);
    h.get_by_label("Sign out of NanoDoc").click();
    h.run_steps(3);
    assert!(!h.state().nanodoc_account_ui.signed_in());

    h.get_by_label("NanoDoc page enhancement").click_secondary();
    h.run_steps(2);
    h.get_by_label("Clear NanoDoc cached results").click();
    h.run_steps(2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().nanodoc_cache_action.is_some() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(h.state().nanodoc_cache_action.is_none());
    assert!(!dir.join(format!("{doc_key}.json")).exists(), "single-doc cache must be cleared after sign-out");
    assert!(!dir.join(format!("{doc_key}.job")).exists(), "single-doc receipt must be cleared after sign-out");
    let _ = doc_id;

    // Sign back in with the same account scope: no stale cache remains.
    h.state_mut().restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_with_scope(true)))).unwrap();
    assert!(!dir.join(format!("{doc_key}.json")).exists());

    // Part 2: Compare flow (signed in -> sign out -> clear cache -> sign back in).
    let old_bytes = h.state().session.create_from_text("t", "Compare old").unwrap().to_vec();
    let new_bytes = h.state().session.create_from_text("t", "Compare new").unwrap().to_vec();
    h.state_mut().open_bytes("old.pdf", None, old_bytes.clone()).unwrap();
    h.state_mut().open_bytes("new.pdf", None, new_bytes.clone()).unwrap();
    let old_id = h.state().views[1].id;
    let new_id = h.state().views[2].id;
    let payload: NanoDocDiffData = serde_json::from_value(serde_json::json!({"diffs": []})).unwrap();
    let resolved = h.state().session.resolve_nanodoc_diff(old_id, new_id, Arc::new(payload)).unwrap();
    h.state_mut().set_compare_state(crate::compare_ui::CompareState::new(old_id, new_id, CompareOutcome::NanoDoc(resolved), true, true));
    h.state_mut().right = Some(crate::RightPanel::Compare);
    h.state_mut().active = Some(2);
    h.run_steps(3);

    let diff_key = nanodoc_client::DiffCache::cache_key_for_base(&base_url, &old_bytes, &new_bytes, &scope).unwrap();
    std::fs::write(dir.join("diff").join(format!("{diff_key}.json")), br"{}").unwrap();
    std::fs::write(dir.join("diff").join(format!("{diff_key}.rot")), br"{}").unwrap();

    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    h.get_by_label("Sign out of NanoDoc").click();
    wait_local_compare(&mut h);
    assert!(!h.state().nanodoc_account_ui.signed_in());

    h.get_by_label("NanoDoc cloud comparison").click_secondary();
    h.run_steps(2);
    h.get_by_label("Clear NanoDoc cached results").click();
    h.run_steps(2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().nanodoc_cache_action.is_some() && Instant::now() < deadline {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert!(h.state().nanodoc_cache_action.is_none());
    assert!(!dir.join("diff").join(format!("{diff_key}.json")).exists(), "compare cache must be cleared after sign-out");
    assert!(!dir.join("diff").join(format!("{diff_key}.rot")).exists(), "compare rotation sidecar must be cleared after sign-out");

    // Sign back in with the same account scope: `try_read_cached` finds no stale cached diff.
    h.state_mut().restore_nanodoc_account(Arc::new(MemoryCredentialStore::with_account(saved_with_scope(true)))).unwrap();
    assert!(h.state().nanodoc_diff_cache.try_read_cached(&base_url, &old_bytes, &new_bytes, &scope).unwrap().is_none());
}

#[test]
fn opening_file_while_auto_enable_on_and_signed_out_prompts_login_and_parses_after_signin() {
    use egui_kittest::{Harness, kittest::Queryable};
    use std::time::{Duration, Instant};

    let _guard = TempDir::new("nanopdf-auto-login-on-open");
    let dir = &_guard.0;
    let s = nanopdf_engine::Session::new();
    let pdf1 = s.create_from_text("t", "First file").unwrap().to_vec();
    let pdf2 = s.create_from_text("t", "Second file").unwrap().to_vec();
    let pdf3 = s.create_from_text("t", "Third file").unwrap().to_vec();
    let path1 = dir.join("first.pdf");
    let path2 = dir.join("second.pdf");
    let path3 = dir.join("third.pdf");
    std::fs::write(&path1, &pdf1).unwrap();
    std::fs::write(&path2, &pdf2).unwrap();
    std::fs::write(&path3, &pdf3).unwrap();

    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(|_| {
        let mut app = test_app();
        app.system_clipboard = false;
        app.set_option("language", "en").unwrap();
        app.nanodoc_auto_enable = false;
        app
    });
    h.run_steps(3);

    // 1. Auto-enable OFF while signed out: opening a file does NOT prompt login.
    h.state_mut().pick_override = Some(vec![path1.to_string_lossy().into_owned()]);
    assert!(h.state_mut().execute("file.open"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().views.is_empty() && Instant::now() < deadline {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert_eq!(h.state().views.len(), 1);
    assert!(!h.state().nanodoc_login_open(), "auto-enable OFF must not prompt NanoDoc login on open");
    assert!(h.query_by_label("Sign in to NanoDoc").is_none());

    // 2. Auto-enable ON while signed out: opening a new file automatically prompts NanoDoc login.
    h.state_mut().nanodoc_auto_enable = true;
    h.state_mut().pick_override = Some(vec![path2.to_string_lossy().into_owned()]);
    assert!(h.state_mut().execute("file.open"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().views.len() < 2 && Instant::now() < deadline {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(3);
    assert_eq!(h.state().views.len(), 2);
    let doc2_id = h.state().views[1].id;
    assert!(h.state().nanodoc_login_open(), "auto-enable ON while signed out must prompt NanoDoc login");
    h.get_by_label("Sign in to NanoDoc");
    assert!(h.state().views[1].pending_nanodoc_login_enable);

    // 3. Completing login closes the modal, enables NanoDoc, and starts parsing the opened file.
    let (sender, receiver) = mpsc::channel();
    {
        let app = h.state_mut();
        app.nanodoc_account_ui.cancel.store(true, Ordering::Relaxed);
        app.nanodoc_account_ui.cancel = Arc::new(AtomicBool::new(false));
        app.nanodoc_account_ui.receiver = Some(receiver);
    }
    sender.send(LoginEvent::SignedIn(Box::new(NanoDocAccountSession::from_saved(saved_account(true)).unwrap()))).unwrap();
    h.run_steps(3);

    assert!(!h.state().nanodoc_login_open());
    assert!(h.state().nanodoc_enabled_for(doc2_id));
    assert!(h.state().pending_nanodoc.iter().any(|job| job.id == doc2_id), "newly opened file must auto-parse after sign-in");
    h.state_mut().pending_nanodoc.clear();

    // 4. Opening another file while already signed in does not prompt login again.
    h.state_mut().pick_override = Some(vec![path3.to_string_lossy().into_owned()]);
    assert!(h.state_mut().execute("file.open"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state().views.len() < 3 && Instant::now() < deadline {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(2);
    assert_eq!(h.state().views.len(), 3);
    assert!(!h.state().nanodoc_login_open());
    h.state_mut().pending_nanodoc.clear();
}

#[test]
fn clicking_login_backdrop_never_closes_modal_while_cancel_and_escape_do() {
    use egui_kittest::{Harness, kittest::Queryable};

    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|_| {
        let mut app = test_app();
        app.set_option("language", "en").unwrap();
        let (_tx, rx) = mpsc::channel();
        app.nanodoc_account_ui.open = true;
        app.nanodoc_account_ui.receiver = Some(rx);
        app
    });
    h.run_steps(3);
    h.get_by_label("Sign in to NanoDoc");

    // 1. Clicking blank backdrop while region lookup / waiting does not close the login modal.
    let backdrop = egui::pos2(40.0, 40.0);
    h.hover_at(backdrop);
    h.run_steps(1);
    h.drag_at(backdrop);
    h.run_steps(1);
    h.drop_at(backdrop);
    h.run_steps(2);
    assert!(h.state().nanodoc_login_open(), "clicking backdrop while loading must not close login dialog");
    h.get_by_label("Sign in to NanoDoc");

    // 2. Clicking blank backdrop while selection / retry error is shown also keeps the modal open.
    {
        let app = h.state_mut();
        app.nanodoc_account_ui.receiver = None;
        app.nanodoc_account_ui.error = Some("Synthetic lookup error".into());
    }
    h.run_steps(2);
    h.hover_at(backdrop);
    h.run_steps(1);
    h.drag_at(backdrop);
    h.run_steps(1);
    h.drop_at(backdrop);
    h.run_steps(2);
    assert!(h.state().nanodoc_login_open(), "clicking backdrop while error/selection is shown must not close login dialog");
    h.get_by_label("Sign in to NanoDoc");

    // 3. Cancel button still closes it cleanly.
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(!h.state().nanodoc_login_open());
    assert!(h.query_by_label("Sign in to NanoDoc").is_none());

    // 4. Re-open and verify Escape still closes it cleanly.
    h.state_mut().nanodoc_account_ui.open = true;
    h.run_steps(3);
    h.get_by_label("Sign in to NanoDoc");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!h.state().nanodoc_login_open());
}
