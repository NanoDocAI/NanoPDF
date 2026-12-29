//! Region-selected desktop login and account switch. Browser sign-in uses a temporary loopback callback.
use crate::NanoPdfApp;
use nanopdf_engine::nanodoc::{NanoDocAccountSession, NanoDocLoginConfig, NanoDocSavedAccount};
use nanopdf_platform::credentials::CredentialStore;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

struct SavedRefreshTokenStore {
    store: Arc<dyn CredentialStore>,
    base_url: String,
    expected: std::sync::Mutex<String>,
}

impl nanodoc_client::RefreshTokenStore for SavedRefreshTokenStore {
    fn save_refresh_token(&self, refresh_token: &str) -> Result<(), String> {
        // Match the account as well as its deployment so a late refresh cannot overwrite
        // a different login. Sign-out removes the file before remote revocation.
        let Some(bytes) = self.store.load()? else {
            return Ok(());
        };
        let mut saved = NanoDocSavedAccount::from_bytes(&bytes)?;
        let mut expected = self.expected.lock().map_err(|_| "saved sign-in state is unavailable".to_owned())?;
        if saved.refresh_token != *expected || saved.base_url != self.base_url {
            return Ok(());
        }
        saved.refresh_token = refresh_token.to_owned();
        let mut bytes = saved.to_bytes()?;
        let result = self.store.save(&bytes);
        bytes.fill(0);
        if result.is_ok() {
            *expected = refresh_token.to_owned();
        }
        result
    }
    fn delete_refresh_token(&self) -> Result<(), String> {
        if let Some(bytes) = self.store.load()? {
            let saved = NanoDocSavedAccount::from_bytes(&bytes)?;
            let expected = self.expected.lock().map_err(|_| "saved sign-in state is unavailable".to_owned())?;
            if saved.refresh_token == *expected && saved.base_url == self.base_url {
                return self.store.delete();
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum NanoDocContextMenu {
    PageEnhancement,
    Compare,
}

enum LoginEvent {
    Selected(nanodoc_client::LoginSelection),
    Browser(String),
    SignedIn(Box<NanoDocAccountSession>),
    Error(String),
}

pub(crate) struct AccountUi {
    pub(crate) account: Option<NanoDocAccountSession>,
    pub(crate) open: bool,
    pub(crate) generation: u64,
    receiver: Option<mpsc::Receiver<LoginEvent>>,
    browser_url: Option<String>,
    cancel: Arc<AtomicBool>,
    selection: Option<nanodoc_client::LoginSelection>,
    login_config: Option<NanoDocLoginConfig>,
    error: Option<String>,
    credential_store: Option<Arc<dyn CredentialStore>>,
}

impl Default for AccountUi {
    fn default() -> Self {
        Self {
            account: None,
            open: false,
            generation: 0,
            receiver: None,
            browser_url: None,
            cancel: Arc::new(AtomicBool::new(false)),
            selection: None,
            login_config: None,
            error: None,
            credential_store: None,
        }
    }
}

impl AccountUi {
    fn install_refresh_store(&self) {
        if let (Some(store), Some(account)) = (&self.credential_store, &self.account)
            && let Some(saved) = account.saved_account()
            && !saved.refresh_token.is_empty()
        {
            account.set_refresh_store(Arc::new(SavedRefreshTokenStore {
                store: store.clone(),
                base_url: saved.base_url,
                expected: std::sync::Mutex::new(saved.refresh_token),
            }));
        }
    }

    pub(crate) fn cancel_login(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.receiver = None;
        self.browser_url = None;
        self.error = None;
        self.selection = None;
        self.open = false;
        self.generation = self.generation.saturating_add(1);
    }
    pub(crate) fn signed_in(&self) -> bool {
        self.account.as_ref().is_some_and(NanoDocAccountSession::signed_in)
    }

    pub(crate) fn save_account(&self) -> Result<(), String> {
        let Some(store) = &self.credential_store else {
            return Ok(());
        };
        let Some(saved) = self.account.as_ref().and_then(NanoDocAccountSession::saved_account) else {
            return Ok(());
        };
        let mut bytes = saved.to_bytes()?;
        let result = store.save(&bytes);
        bytes.fill(0);
        result
    }

    pub(crate) fn delete_saved_account(&self) -> Result<(), String> {
        match &self.credential_store {
            Some(store) => store.delete(),
            None => Ok(()),
        }
    }
}

impl Drop for AccountUi {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl NanoPdfApp {
    pub(super) fn nanodoc_website_config(&self) -> Result<NanoDocLoginConfig, String> {
        self.nanodoc_account_ui.login_config.clone().map(Ok).unwrap_or_else(NanoDocLoginConfig::default_sites)
    }

    /// Override discovery and both trusted sites for a host or isolated integration test.
    /// Configure before restoring an account; restoration accepts only these sites.
    pub fn set_nanodoc_login_config(&mut self, config: NanoDocLoginConfig) {
        self.nanodoc_account_ui.cancel_login();
        self.nanodoc_account_ui.login_config = Some(config);
    }

    /// Restore the opt-in desktop account from NanoPDF's local account file.
    ///
    /// This is called only by the native host, after preferences have loaded. Tests inject an
    /// in-memory store, so constructing or testing [`NanoPdfApp`] never reads the user's account.
    pub fn restore_nanodoc_account(&mut self, store: Arc<dyn CredentialStore>) -> Result<(), String> {
        self.nanodoc_account_ui.credential_store = Some(store.clone());
        let Some(bytes) = store.load()? else {
            return Ok(());
        };
        let saved = NanoDocSavedAccount::from_bytes(&bytes)?;
        let config = self.nanodoc_website_config()?;
        if !config.accepts_base_url(&saved.base_url).map_err(|error| error.to_string())? {
            // Discard locally before attempting storage cleanup. Never refresh or revoke an
            // obsolete deployment's credentials, even when its account file cannot be removed.
            self.nanodoc_account_ui.cancel_login();
            self.nanodoc_account_ui.account = None;
            let mut settings = self.nanodoc_settings.clone();
            settings.access_token.clear();
            self.set_nanodoc_settings(settings);
            // Restoration precedes the first UI frame; use the saved preference directly.
            let lang = crate::i18n::Lang::from_pref(&self.language);
            store.delete().map_err(|_| {
                crate::i18n::tr(lang, "the NanoDoc service has changed, but the previous saved sign-in could not be removed").to_owned()
            })?;
            return Err(crate::i18n::tr(lang, "the NanoDoc service has changed; the previous saved sign-in was cleared").to_owned());
        }
        let account = NanoDocAccountSession::from_saved(saved).map_err(|error| error.to_string())?;
        let settings = account.settings();
        self.nanodoc_account_ui.cancel_login();
        self.nanodoc_account_ui.account = Some(account);
        // Persist the cache namespace when migrating an older account file, before uploads.
        if let Err(error) = self.nanodoc_account_ui.save_account() {
            self.notify_fmt("Couldn't update the saved NanoDoc sign-in: {e}. Page enhancement still works for this session.", &[("e", &error)]);
        }
        self.nanodoc_account_ui.install_refresh_store();
        // A remembered account that was switched off stays off and keeps native selection. This
        // still replaces a launch-environment access token with the account's saved deployment.
        self.set_nanodoc_settings(settings);
        Ok(())
    }

    pub(crate) fn nanodoc_toolbar_button(&mut self, ui: &mut egui::Ui) {
        let signed_in = self.nanodoc_account_ui.signed_in();
        let active = self.active_ids();
        let enabled = match active {
            Some((_, id)) => self.nanodoc_enabled_for(id),
            None => self.nanodoc_settings.is_enabled(),
        };
        let failure = active.map(|(_, id)| id).and_then(|id| self.nanodoc_failure(id)).cloned();
        let enhanced = active.is_some_and(|(index, id)| {
            self.views.get(index).is_some_and(|view| self.nanodoc_document(id).is_some_and(|layer| !layer.layout_regions(view.current).is_empty()))
        });
        let native = enabled && active.is_some() && !enhanced;
        let unsaved = native && active.is_some_and(|(index, _)| self.has_unsaved_work(index));
        let processing = enabled && active.is_some_and(|(_, id)| self.pending_nanodoc.iter().any(|job| job.id == id));
        let reparse_needed = native && !unsaved && !processing && active.is_some_and(|(_, id)| self.nanodoc_reparse_needed(id));
        let tip: std::borrow::Cow<'_, str> = if let Some(kind) = &failure {
            kind.hover_text(enhanced).into()
        } else if !signed_in {
            tl!("NanoDoc: sign in for block copying").into()
        } else if unsaved {
            tl!("File content changed; save, then right-click NanoDoc to reparse").into()
        } else if processing {
            if enhanced { tl!("Reparsing; previous enhancement kept").into() } else { tl!("NanoDoc is processing…").into() }
        } else if reparse_needed {
            tl!("File content changed; right-click NanoDoc to reparse").into()
        } else if native {
            tl!("No enhancement on this page; right-click to reparse").into()
        } else if enabled {
            tl!("NanoDoc is on (click to turn off, right-click for menu)").into()
        } else {
            tl!("NanoDoc is off (click to turn on, right-click for menu)").into()
        };
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(32.0), egui::Sense::click());
        let tokens = crate::theme::Tokens::get(ui.ctx());
        let press = crate::theme::Press::track(ui, &response);
        press.wash(ui, rect, tokens.radius, enabled);
        if enabled {
            ui.painter().rect_stroke(rect.shrink(0.5), tokens.radius, egui::Stroke::new(1.0, tokens.accent), egui::StrokeKind::Inside);
        }
        crate::brand::image(22.0).paint_at(ui, egui::Rect::from_center_size(rect.center() + press.offset(), egui::Vec2::splat(22.0)));
        // Shape and colour both convey status; keep the main button's switch semantics.
        let badge = if let Some(kind) = &failure {
            Some(kind.badge(ui, enhanced))
        } else if !signed_in || !enabled {
            None
        } else if unsaved {
            Some(("save", ui.visuals().warn_fg_color, tl!("NanoDoc: file content changed (unsaved)")))
        } else if processing {
            Some(("clock", tokens.accent, tl!("NanoDoc: enhancement processing")))
        } else if reparse_needed {
            Some(("rotate-cw", ui.visuals().warn_fg_color, tl!("NanoDoc: file content changed")))
        } else if native {
            Some(("circle-help", ui.visuals().warn_fg_color, tl!("NanoDoc: enhancement unavailable")))
        } else {
            None
        };
        if let Some((icon, color, label)) = badge {
            let badge = egui::Rect::from_center_size(rect.right_top() + egui::vec2(-5.0, 5.0), egui::Vec2::splat(14.0));
            ui.painter().circle_filled(badge.center(), 8.0, tokens.panel);
            crate::widgets::icons::paint(ui, badge, icon, 14.0, color);
            ui.interact(badge, response.id.with("status"), egui::Sense::hover())
                .on_hover_text(tip.as_ref())
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
        }
        let response = crate::theme::hand(response).on_hover_text(tip.as_ref());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, enabled, tl!("NanoDoc page enhancement")));
        if response.clicked() {
            self.toggle_nanodoc();
        }
        self.nanodoc_context_menu(&response, NanoDocContextMenu::PageEnhancement);
    }

    pub(crate) fn nanodoc_context_menu(&mut self, response: &egui::Response, mode: NanoDocContextMenu) {
        let mut sign_in = false;
        let mut sign_out = false;
        let mut clear_cache = false;
        let mut retry = false;
        let mut reparse = false;
        let mut recompare = false;
        #[cfg(not(target_arch = "wasm32"))]
        let can_retry =
            self.active_ids().is_some_and(|(_, id)| self.nanodoc_failure(id).is_some_and(crate::app::nanodoc::NanoDocFailureKind::can_retry));
        #[cfg(target_arch = "wasm32")]
        let can_retry = false;
        response.context_menu(|ui| {
            if let Some(name) = self.nanodoc_account_ui.account.as_ref().and_then(NanoDocAccountSession::display_name) {
                let label = match name {
                    "Signed in with Google" => tl!("Signed in with Google"),
                    "NanoDoc account" => tl!("NanoDoc account"),
                    other => other,
                };
                ui.label(label);
                ui.separator();
            }
            if self.nanodoc_account_ui.signed_in() {
                match mode {
                    NanoDocContextMenu::PageEnhancement => {
                        if can_retry && ui.button(tl!("Retry")).clicked() {
                            retry = true;
                            ui.close();
                        }
                        if ui.add_enabled(self.active_ids().is_some(), egui::Button::new(tl!("Reparse current file (creates a new task)"))).clicked()
                        {
                            reparse = true;
                            ui.close();
                        }
                    }
                    NanoDocContextMenu::Compare => {
                        if self.active_compare().is_some() && ui.button(tl!("Recompare")).clicked() {
                            recompare = true;
                            ui.close();
                        }
                    }
                }
                if ui.button(tl!("Sign out of NanoDoc")).clicked() {
                    sign_out = true;
                    ui.close();
                }
            } else if ui.button(tl!("Sign in to NanoDoc")).clicked() {
                sign_in = true;
                ui.close();
            }
            ui.separator();
            if ui.button(tl!("Clear NanoDoc cached results")).clicked() {
                clear_cache = true;
                ui.close();
            }
        });
        if sign_in {
            match mode {
                NanoDocContextMenu::PageEnhancement => {
                    if let Some((index, _)) = self.active_ids()
                        && let Some(view) = self.views.get_mut(index)
                    {
                        view.pending_nanodoc_login_enable = true;
                    }
                }
                NanoDocContextMenu::Compare => {
                    if let Some(sess) = self.active_compare_session_mut() {
                        sess.pending_login_enable = true;
                    }
                    self.compare_draft.pending_login_enable = true;
                }
            }
            self.start_nanodoc_login();
        }
        if sign_out {
            self.sign_out_nanodoc();
        }
        if clear_cache {
            let target = match mode {
                NanoDocContextMenu::PageEnhancement => self
                    .active_ids()
                    .map_or(crate::app::nanodoc::ClearCacheTarget::All, |(_, id)| crate::app::nanodoc::ClearCacheTarget::Document(id)),
                NanoDocContextMenu::Compare => self.active_compare_session().map_or(crate::app::nanodoc::ClearCacheTarget::All, |sess| {
                    crate::app::nanodoc::ClearCacheTarget::Compare { host_id: sess.host_id }
                }),
            };
            self.clear_nanodoc_cache_for(target);
        }
        if retry && let Err(error) = self.retry_nanodoc_current_file() {
            self.notify(error);
        }
        if reparse && let Err(error) = self.reparse_nanodoc_current_file() {
            self.notify(error);
        }
        if recompare {
            self.recompare_nanodoc_current();
        }
    }

    pub(crate) fn recompare_nanodoc_current(&mut self) {
        let Some((host, old, new)) = self.active_compare_session().map(|session| {
            let (old, new) = session.state.as_ref().map_or((session.old_id, session.new_id), |cmp| (cmp.old, cmp.new));
            (session.host_id, old, new)
        }) else {
            return;
        };
        if !self.nanodoc_settings.is_enabled() {
            self.enable_signed_in_nanodoc_account();
        }
        if let Some(sess) = self.active_compare_session_mut() {
            sess.nanodoc_enabled = true;
        }
        self.recompare_pair_for(host, old, new);
    }

    pub(crate) fn enable_signed_in_nanodoc_account(&mut self) -> bool {
        let Some(account) = self.nanodoc_account_ui.account.as_mut().filter(|account| account.signed_in()) else {
            return false;
        };
        if account.set_enabled(true).is_err() {
            return false;
        }
        let mut settings = account.settings();
        settings.access_token = settings.access_token.trim().to_owned();
        self.nanodoc_settings = settings;
        self.persist_nanodoc_account();
        self.nanodoc_settings.is_enabled()
    }

    pub(crate) fn toggle_nanodoc(&mut self) {
        if self.nanodoc_account_ui.account.as_ref().is_some_and(NanoDocAccountSession::reauthentication_required) {
            let active = self.active_ids();
            self.sign_out_nanodoc();
            if let Some((index, _)) = active
                && let Some(view) = self.views.get_mut(index)
            {
                view.pending_nanodoc_login_enable = true;
            }
            self.start_nanodoc_login();
            return;
        }
        if let Some((index, id)) = self.active_ids() {
            if self.nanodoc_enabled_for(id) {
                if let Some(view) = self.views.get_mut(index) {
                    view.nanodoc_enabled = false;
                    view.nanodoc_overlay = false;
                }
                self.clear_nanodoc_layer(id);
            } else if self.nanodoc_settings.is_enabled() {
                if let Some(view) = self.views.get_mut(index) {
                    view.nanodoc_enabled = true;
                }
                if let Some(path) = self.session.get(id).and_then(|doc| doc.path.clone()) {
                    self.start_nanodoc_parse(id, &path);
                }
            } else if self.enable_signed_in_nanodoc_account() {
                if let Some(view) = self.views.get_mut(index) {
                    view.nanodoc_enabled = self.nanodoc_settings.is_enabled();
                }
                if let Some(path) = self.session.get(id).and_then(|doc| doc.path.clone()) {
                    self.start_nanodoc_parse(id, &path);
                }
            } else {
                if let Some(view) = self.views.get_mut(index) {
                    view.pending_nanodoc_login_enable = true;
                }
                self.start_nanodoc_login();
            }
            return;
        }
        if self.nanodoc_settings.is_enabled() {
            self.disable_nanodoc();
        } else if let Some(account) = self.nanodoc_account_ui.account.as_mut().filter(|account| account.signed_in()) {
            if account.set_enabled(true).is_ok() {
                let settings = account.settings();
                self.set_nanodoc_settings(settings);
                self.persist_nanodoc_account();
            }
        } else {
            self.start_nanodoc_login();
        }
    }

    pub(crate) fn disable_nanodoc(&mut self) {
        self.nanodoc_account_ui.cancel_login();
        let signed_in = self.nanodoc_account_ui.signed_in();
        if let Some(account) = &mut self.nanodoc_account_ui.account {
            let _ = account.set_enabled(false);
        }
        let mut settings = self.nanodoc_settings.clone();
        settings.access_token.clear();
        self.set_nanodoc_settings(settings);
        if signed_in {
            self.persist_nanodoc_account();
        }
    }

    fn can_auto_enhance_on_open(&self, id: nanopdf_engine::DocId) -> bool {
        let Some(source) = self.session.get(id) else {
            return false;
        };
        source.path.is_some()
            && !source.dirty
            && source.security_summary().is_none()
            && source.xfa.is_none()
            && !source.bytes.is_empty()
            && source.bytes.len() <= nanodoc_client::MAX_UPLOAD_BYTES
    }

    /// When global auto-enable is on and the user is not signed in, prompt for NanoDoc sign-in
    /// after opening an eligible document and enhance that document once sign-in finishes.
    pub fn maybe_prompt_nanodoc_login_on_open(&mut self, id: nanopdf_engine::DocId) {
        if !self.nanodoc_auto_enable
            || self.modal_open()
            || self.pickers.pending()
            || self.pending_full_screen.is_some()
            || self.views.iter().all(|view| view.id != id)
            || !self.can_auto_enhance_on_open(id)
        {
            return;
        }
        let needs_reauth = self.nanodoc_account_ui.account.as_ref().is_some_and(NanoDocAccountSession::reauthentication_required);
        let signed_in = !needs_reauth && (self.nanodoc_account_ui.signed_in() || self.nanodoc_settings.is_enabled());
        if signed_in {
            return;
        }
        if needs_reauth {
            self.sign_out_nanodoc();
        }
        if let Some(view) = self.views.iter_mut().find(|view| view.id == id) {
            view.pending_nanodoc_login_enable = true;
        }
        self.start_nanodoc_login();
    }

    pub(crate) fn start_nanodoc_login(&mut self) {
        self.start_nanodoc_login_attempt(false);
    }

    pub fn cancel_nanodoc_login(&mut self) {
        for view in &mut self.views {
            view.pending_nanodoc_login_enable = false;
        }
        self.compare_draft.pending_login_enable = false;
        for sess in &mut self.compare_sessions {
            sess.pending_login_enable = false;
        }
        self.nanodoc_account_ui.cancel_login();
    }

    pub(crate) fn start_nanodoc_google_login(&mut self) {
        // Compatibility alias: a provider-specific control action must never change sites.
        if self.nanodoc_account_ui.selection.as_ref().is_some_and(|selection| selection.login_method() == nanodoc_client::NanoDocLoginMethod::Google)
        {
            self.start_nanodoc_browser_login();
        }
    }

    pub(crate) fn start_nanodoc_browser_login(&mut self) {
        self.start_nanodoc_login_attempt(true);
    }

    fn start_nanodoc_login_attempt(&mut self, browser: bool) {
        let selected = if browser {
            let Some(selection) = self.nanodoc_account_ui.selection.clone() else {
                return;
            };
            Some(selection)
        } else {
            None
        };
        if self.nanodoc_account_ui.signed_in() {
            return;
        }
        let mut settings = self.nanodoc_settings.clone();
        settings.access_token.clear();
        self.set_nanodoc_settings(settings);
        self.nanodoc_account_ui.cancel_login();
        self.nanodoc_account_ui.open = true;
        self.nanodoc_account_ui.selection = selected.clone();
        self.nanodoc_account_ui.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.nanodoc_account_ui.cancel.clone();
        let config = self.nanodoc_account_ui.login_config.clone();
        let base = self.nanodoc_settings.base_url.clone();
        let ctx = self.ctx.clone();
        let (sender, receiver) = mpsc::channel::<LoginEvent>();
        self.nanodoc_account_ui.receiver = Some(receiver);
        let spawned = std::thread::Builder::new().name("nanodoc-login".into()).spawn(move || {
            let send = |event| {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                let sent = sender.send(event).is_ok();
                if let Some(ctx) = &ctx {
                    ctx.request_repaint();
                }
                sent
            };
            let mut session = NanoDocAccountSession::new(base);
            let result: Result<bool, String> = (|| {
                let config = match config {
                    Some(config) => config,
                    None => NanoDocLoginConfig::default_sites()?,
                };
                let selection = match selected {
                    Some(selection) => selection,
                    None => {
                        let selection = config.lookup_blocking().map_err(|error| error.to_string())?;
                        send(LoginEvent::Selected(selection));
                        return Ok(false);
                    }
                };
                if cancel.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                session.begin_selected_login(&config, selection).map_err(|error| error.to_string())?;
                let url = session.begin_browser_login(cancel.clone()).map_err(|error| error.to_string())?;
                if !send(LoginEvent::Browser(url)) {
                    return Ok(false);
                }
                loop {
                    // Cancellation is checked while waiting, and before/after each bounded request.
                    let next = Instant::now() + Duration::from_millis(100);
                    while Instant::now() < next {
                        if cancel.load(Ordering::Relaxed) {
                            return Ok(false);
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    if session.poll_login().map_err(|error| error.to_string())? {
                        return Ok(true);
                    }
                }
            })();
            match result {
                Ok(true) => {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = session.discard_unclaimed_login();
                    } else if let Err(mpsc::SendError(LoginEvent::SignedIn(mut account))) = sender.send(LoginEvent::SignedIn(Box::new(session))) {
                        let _ = account.discard_unclaimed_login();
                    }
                    if let Some(ctx) = &ctx {
                        ctx.request_repaint();
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    send(LoginEvent::Error(error.to_string()));
                }
            }
        });
        if spawned.is_err() {
            self.nanodoc_account_ui.receiver = None;
            self.nanodoc_account_ui.error = Some(tl!("Could not start NanoDoc login. Please try again.").to_owned());
        }
    }

    pub(crate) fn poll_nanodoc_login(&mut self, ctx: &egui::Context) {
        let refresh_store_error = self.nanodoc_account_ui.account.as_ref().and_then(NanoDocAccountSession::take_refresh_store_error);
        if self.nanodoc_account_ui.account.as_ref().and_then(NanoDocAccountSession::auth).is_some_and(|auth| auth.sign_in_required()) {
            let delete_error = self.sign_out_nanodoc_inner();
            match delete_error.or(refresh_store_error) {
                Some(error) => self.notify_fmt(
                    "NanoDoc authorization expired, and the saved sign-in could not be removed: {e}. Click the NanoDoc icon to sign in again.",
                    &[("e", &error)],
                ),
                None => self.notify_tr("NanoDoc authorization expired. Click the NanoDoc icon to sign in again."),
            }
        } else if let Some(error) = refresh_store_error {
            self.notify_fmt("Couldn't update the saved NanoDoc sign-in: {e}. Page enhancement still works for this session.", &[("e", &error)]);
        }
        loop {
            let event = self.nanodoc_account_ui.receiver.as_ref().map(|receiver| receiver.try_recv());
            match event {
                Some(Ok(LoginEvent::Selected(selection))) if self.nanodoc_account_ui.open && !self.nanodoc_account_ui.signed_in() => {
                    self.nanodoc_account_ui.selection = Some(selection);
                    self.nanodoc_account_ui.receiver = None;
                    break;
                }
                Some(Ok(LoginEvent::Browser(url))) if self.nanodoc_account_ui.open && !self.nanodoc_account_ui.signed_in() => {
                    self.open_url(&url);
                    self.nanodoc_account_ui.browser_url = Some(url);
                }
                Some(Ok(LoginEvent::SignedIn(account))) if self.nanodoc_account_ui.open && !self.nanodoc_account_ui.signed_in() => {
                    let browser_login = account.auth().is_some();
                    let mut settings = account.settings();
                    settings.access_token = settings.access_token.trim().to_owned();
                    let mut pending_doc_ids: Vec<nanopdf_engine::DocId> = Vec::new();
                    for view in &mut self.views {
                        if std::mem::take(&mut view.pending_nanodoc_login_enable) {
                            pending_doc_ids.push(view.id);
                        }
                    }
                    let mut pending_hosts: Vec<(nanopdf_engine::DocId, nanopdf_engine::DocId, nanopdf_engine::DocId)> = Vec::new();
                    for sess in &mut self.compare_sessions {
                        if sess.pending_login_enable {
                            sess.pending_login_enable = false;
                            sess.nanodoc_enabled = true;
                            let (old, new) = sess.state.as_ref().map_or((sess.old_id, sess.new_id), |c| (c.old, c.new));
                            pending_hosts.push((sess.host_id, old, new));
                        }
                    }
                    if self.compare_draft.pending_login_enable {
                        self.compare_draft.pending_login_enable = false;
                        self.compare_draft.nanodoc_enabled = true;
                    }
                    self.nanodoc_account_ui.cancel_login();
                    self.nanodoc_account_ui.account = Some(*account);
                    if pending_doc_ids.is_empty() && pending_hosts.is_empty() {
                        self.set_nanodoc_settings(settings);
                    } else {
                        self.nanodoc_settings = settings;
                        for id in pending_doc_ids {
                            if let Some(view) = self.views.iter_mut().find(|view| view.id == id) {
                                view.nanodoc_enabled = self.nanodoc_settings.is_enabled();
                            }
                            if let Some(path) = self.session.get(id).and_then(|doc| doc.path.clone()) {
                                self.start_nanodoc_parse(id, &path);
                            }
                        }
                    }
                    self.persist_nanodoc_account();
                    self.nanodoc_account_ui.install_refresh_store();
                    for (host, old, new) in pending_hosts {
                        self.run_compare_pair_for(host, old, new);
                    }
                    self.notify_tr("Signed in to NanoDoc. Page enhancement is on.");
                    if browser_login {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    break;
                }
                Some(Ok(LoginEvent::Error(error))) => {
                    self.nanodoc_account_ui.receiver = None;
                    self.nanodoc_account_ui.error = Some(error);
                    break;
                }
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.nanodoc_account_ui.receiver = None;
                    self.nanodoc_account_ui.error = Some(tl!("NanoDoc login stopped. Refresh to try again.").to_owned());
                    break;
                }
                _ => break,
            }
        }
        if self.nanodoc_account_ui.open {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn sign_out_nanodoc_inner(&mut self) -> Option<String> {
        self.nanodoc_account_ui.cancel_login();
        let delete_error = self.nanodoc_account_ui.delete_saved_account().err();
        if let Some(mut account) = self.nanodoc_account_ui.account.take() {
            // Local sign-out takes effect before the optional remote revocation; never blocks UI.
            let _ = std::thread::Builder::new().name("nanodoc-logout".into()).spawn(move || {
                let _ = account.sign_out();
            });
        }
        let mut settings = self.nanodoc_settings.clone();
        settings.access_token.clear();
        self.set_nanodoc_settings(settings);
        // `set_nanodoc_settings` returns early if enhancement was already off (`access_token` empty),
        // so still fall back any active NanoDoc comparison when signing out.
        self.fallback_compare_after_nanodoc_sign_out();
        delete_error
    }

    pub(crate) fn sign_out_nanodoc(&mut self) {
        match self.sign_out_nanodoc_inner() {
            Some(error) => self.notify_fmt("Signed out for this session, but couldn't remove the saved NanoDoc sign-in: {e}", &[("e", &error)]),
            None => self.notify_tr("Signed out of NanoDoc. Page enhancement is off."),
        }
    }

    fn persist_nanodoc_account(&mut self) {
        if let Err(error) = self.nanodoc_account_ui.save_account() {
            self.notify_fmt("Couldn't update the saved NanoDoc sign-in: {e}. Page enhancement still works for this session.", &[("e", &error)]);
        }
    }

    pub(crate) fn nanodoc_login_dialog(&mut self, ctx: &egui::Context) {
        if !self.nanodoc_account_ui.open {
            return;
        }
        let mut refresh = false;
        let mut browser = false;
        let mut reopen_browser = false;
        let mut cancel = false;
        let modal = crate::widgets::show_modal(ctx, "nanodoc-login", |ui| {
            ui.set_width(350.0);
            ui.horizontal(|ui| {
                ui.add(crate::brand::image(28.0));
                ui.heading(tl!("Sign in to NanoDoc"));
            });
            ui.add_space(10.0);

            ui.label(tl!("After sign-in, saved PDFs are sent to NanoDoc for complete paragraph and table copying using your account. Native selection remains available."));
            ui.add_space(12.0);
            let state = &self.nanodoc_account_ui;
            ui.vertical_centered(|ui| {
                if state.selection.is_none() && state.error.is_none() {
                    ui.spinner();
                    ui.label(tl!("Checking your region…"));
                } else if let Some(error) = &state.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                } else if state.receiver.is_some() {
                    ui.spinner();
                    ui.label(tl!("Waiting for browser authorization…"));
                } else if let Some(selection) = &state.selection {
                    ui.label(tl!("Continue sign-in in your web browser"));
                    let label = match selection.login_method() {
                        nanodoc_client::NanoDocLoginMethod::Wechat => tl!("Sign in with WeChat"),
                        nanodoc_client::NanoDocLoginMethod::Google => tl!("Sign in with Google"),
                    };
                    browser = ui.button(label).clicked();
                }
            });
            ui.add_space(10.0);
            ui.small(tl!(
                "Your NanoDoc sign-in is stored only in NanoPDF's local data folder. Click the NanoDoc icon again to disable enhancement. Native selection remains available."
            ));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let refresh_label = if state.error.is_some() { tl!("Retry") } else { tl!("Refresh login") };
                if state.browser_url.is_some() && state.receiver.is_some() && state.error.is_none() {
                    reopen_browser = ui.button(tl!("Open browser again")).clicked();
                }
                refresh = ui.button(refresh_label).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
        });
        // Clicking the backdrop must never dismiss the sign-in dialog; Cancel and Escape still do.
        let dismiss = modal.should_close() && !modal.backdrop_response.clicked();
        if cancel || dismiss {
            self.cancel_nanodoc_login();
        } else if browser {
            self.start_nanodoc_browser_login();
        } else if reopen_browser && let Some(url) = self.nanodoc_account_ui.browser_url.clone() {
            self.open_url(&url);
        } else if refresh {
            self.start_nanodoc_login();
        }
    }
}

#[cfg(test)]
mod tests;
