//! NanoDoc resource links in the home screen, About dialog and Help menu.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use nanopdf_engine::links;
use nanopdf_ui_egui::{Dialog, NanoPdfApp};

fn harness(setup: impl FnOnce(&mut NanoPdfApp) + 'static) -> Harness<'static, NanoPdfApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = NanoPdfApp::new();
        app.set_option("language", "en").unwrap();
        setup(&mut app);
        app
    });
    h.run_steps(4);
    h
}

#[test]
fn home_screen_links() {
    let h = harness(|_| {});
    h.get_by_label("NanoDoc resources");
    h.get_by_label("NanoDoc website");
    h.get_by_label("GitHub");
    assert!(h.query_by_label("Join our Discord").is_none());
    assert!(h.query_by_label("Upstream source (PdfCraft)").is_none());
    assert!(h.query_by_label("NanoPDF web page").is_none());
}

#[test]
fn home_community_card_closes_for_this_run() {
    let mut h = harness(|_| {});
    h.get_by_label("NanoDoc resources");
    h.get_by_label("Close").click();
    h.run_steps(2);
    assert!(h.state().community_card_closed);
    assert!(h.query_by_label("NanoDoc resources").is_none());
    assert!(h.query_by_label("NanoDoc website").is_none());
    assert!(h.query_by_label("GitHub").is_none());
    // Not remembered: a fresh app shows the card again.
    assert!(!NanoPdfApp::new().community_card_closed);
}

#[test]
fn about_dialog_identifies_the_fork_without_upstream_brand_assets() {
    let pdf = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF";
    // With a document open, so the home screen's own links are not on screen.
    let h = harness(move |app| {
        app.open_bytes("one.pdf", None, pdf.to_vec()).unwrap();
        app.dialog = Some(Dialog::About);
    });
    h.get_by_role_and_label(egui::accesskit::Role::Label, "NanoPDF");
    h.get_by_label("Based on PdfCraft by the ArtCraft Team and contributors.");
    assert!(h.query_by_label("NanoPDF web page").is_none());
    h.get_by_label("NanoDoc website");
    h.get_by_label("GitHub");
    assert!(h.query_by_label("Join our Discord").is_none());
    assert!(h.query_by_label("Upstream source (PdfCraft)").is_none());
    assert!(h.query_by_label("ArtCraft").is_none(), "the upstream mark and wordmark must not appear in this fork");
}

#[test]
fn help_menu_keeps_website_without_duplicate_web_page() {
    let h = harness(|_| {});
    let bar = h.state().menu_bar(&egui::Context::default());
    assert!(bar.find(&craft_menu::CommandRef::new("help.app_page")).is_none());
    assert!(bar.find(&craft_menu::CommandRef::new("help.website")).is_some());
    assert!(bar.find(&craft_menu::CommandRef::new("help.github")).is_some());
    assert_eq!(nanopdf_engine::commands::command("help.website").unwrap().menu, Some("Help"));
    assert_eq!(nanopdf_engine::commands::command("help.github").unwrap().menu, Some("Help"));
}

#[test]
fn github_button_and_help_command_open_repository_url() {
    let mut h = harness(|_| {});
    let website = h.get_by_label("NanoDoc website").rect();
    let github = h.get_by_label("GitHub").rect();
    assert!(github.left() > website.right(), "GitHub button should sit beside NanoDoc website");
    assert!((github.center().y - website.center().y).abs() < 2.0, "GitHub button should align with NanoDoc website");

    h.get_by_label("GitHub").click();
    h.run_steps(2);
    assert_eq!(h.state().last_opened_url.as_deref(), Some("https://github.com/NanoDocAI/NanoPDF"));

    h.state_mut().last_opened_url = None;
    assert!(h.state_mut().execute("help.github"));
    assert_eq!(h.state().last_opened_url.as_deref(), Some("https://github.com/NanoDocAI/NanoPDF"));
}

#[cfg(not(target_arch = "wasm32"))]
use super::nanodoc_account::gateway;

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn website_button_and_help_command_open_official_site_without_signing_in() {
    use nanodoc_client::IpRegionClient;
    use nanopdf_engine::nanodoc::NanoDocLoginConfig;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let gateway = gateway::AuthGateway::new(Vec::new());
    let config = NanoDocLoginConfig::new(
        IpRegionClient::with_endpoint(&format!("{}/region", gateway.base), Duration::from_secs(2)).unwrap(),
        gateway.base.clone(),
        gateway.base.clone(),
    )
    .unwrap();
    let mut h = harness(move |app| app.set_nanodoc_login_config(config));
    h.get_by_label("NanoDoc website").click();
    h.run_steps(2);
    wait_for_website(&mut h, links::WEBSITE);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 1);

    *gateway.region_country.lock().unwrap() = "US".into();
    assert!(h.state_mut().execute("help.website"));
    // Duplicate requests while pending do not spawn more lookups.
    assert!(h.state_mut().execute("help.website"));
    wait_for_website(&mut h, links::INTERNATIONAL_WEBSITE);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 2);

    gateway.region_status.store(503, Ordering::Relaxed);
    assert!(h.state_mut().execute("help.website"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !h.state().toast.as_ref().is_some_and(|(message, _)| message.contains("Couldn't open the NanoDoc website")) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        h.run_steps(2);
    }
    assert_eq!(h.state().toast.as_ref().unwrap().0, "Couldn't open the NanoDoc website. Please try again.");
    assert_eq!(h.state().last_opened_url.as_deref(), Some(links::INTERNATIONAL_WEBSITE));
    gateway.region_status.store(200, Ordering::Relaxed);
    *gateway.region_country.lock().unwrap() = "CN".into();
    assert!(h.state_mut().execute("help.website"));
    wait_for_website(&mut h, links::WEBSITE);
    assert_eq!(gateway.region_queries.load(Ordering::Relaxed), 4);
    assert!(gateway.requests.lock().unwrap().iter().all(|request| request.starts_with("GET /nanodoc/region ")));
}

#[cfg(not(target_arch = "wasm32"))]
fn wait_for_website(h: &mut Harness<'static, NanoPdfApp>, url: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().last_opened_url.as_deref() != Some(url) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(2);
    }
    assert_eq!(h.state().last_opened_url.as_deref(), Some(url));
}

/// Runs frames until the node labelled `label` exists and has stopped moving, then returns it.
///
/// The About dialog is a modal centred on its own size, and switching tabs changes that size, so
/// for a few frames afterwards the modal grows and recentres and every control in it moves. A
/// fixed number of frames is a guess at how long that takes: it was too few after the 0.5.0
/// contributors refresh (78 names instead of 5) on some machines, the click on Table landed where
/// the button had been, and the table never opened (#671).
fn settled<'a>(h: &'a mut Harness<'static, NanoPdfApp>, label: &'a str) -> egui_kittest::Node<'a> {
    let mut last = None;
    for _ in 0..60 {
        h.run_steps(1);
        let now = h.query_by_label(label).map(|n| n.rect());
        if now.is_some() && now == last {
            return h.get_by_label(label);
        }
        last = now;
    }
    panic!("{label:?} never appeared or never stopped moving");
}

#[test]
fn about_dialog_has_contributors_and_models_tabs() {
    let mut h = harness(|app| app.dialog = Some(Dialog::About));
    settled(&mut h, "Contributors").click();
    // The owner is always in the compiled-in credits (contributors/contributors.json), shown by username.
    settled(&mut h, "@echelon");
    settled(&mut h, "Table").click();
    settled(&mut h, "PRs");
    settled(&mut h, "Display name").click();
    settled(&mut h, "Brandon Thomas");
    settled(&mut h, "Models").click();
    h.run_steps(4);
    assert!(h.query_all_by_label("Anthropic").count() >= 1);
}
