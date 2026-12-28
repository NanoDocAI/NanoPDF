//! GUI-independent NanoDoc account and enhancement state.
use nanodoc_client::{Error, IpRegionClient, LoginSelection, NanoDocAccount, NanoDocSettings, NanoDocSite, RegionLookupError};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, atomic::AtomicBool};

const MAX_SAVED_ACCOUNT_BYTES: usize = 16 * 1024;

/// Host configuration, never supplied by a document or a tool argument.
/// Region discovery has a separate, credential-free HTTP transport.
#[derive(Clone)]
pub struct NanoDocLoginConfig {
    region: IpRegionClient,
    domestic: String,
    international: String,
}

impl NanoDocLoginConfig {
    pub fn new(region: IpRegionClient, domestic: String, international: String) -> Result<Self, Error> {
        // Validate both sites before any lookup or credential-bearing request.
        nanodoc_client::canonical_base_url(&domestic)?;
        nanodoc_client::canonical_base_url(&international)?;
        Ok(Self { region, domestic, international })
    }

    pub fn default_sites() -> Result<Self, String> {
        Self::new(
            IpRegionClient::new().map_err(|error| error.to_string())?,
            NanoDocSettings::DEFAULT_BASE_URL.into(),
            nanodoc_client::INTERNATIONAL_BASE_URL.into(),
        )
        .map_err(|error| error.to_string())
    }

    pub fn lookup_blocking(&self) -> Result<LoginSelection, RegionLookupError> {
        self.region.lookup_blocking()
    }

    pub fn base_url(&self, selection: &LoginSelection) -> &str {
        match selection.site() {
            NanoDocSite::Domestic => &self.domestic,
            NanoDocSite::International => &self.international,
        }
    }

    /// Check a remembered deployment without region discovery or credential-bearing requests.
    /// Either configured site is valid; a change of region must not invalidate an account.
    pub fn accepts_base_url(&self, base_url: &str) -> Result<bool, Error> {
        let saved = nanodoc_client::canonical_base_url(base_url)?;
        Ok(saved == nanodoc_client::canonical_base_url(&self.domestic)? || saved == nanodoc_client::canonical_base_url(&self.international)?)
    }
}

/// Secret persistence payload handed only to the desktop credential-store adapter.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NanoDocSavedAccount {
    /// Stable profile/gateway hash, or a saved random namespace for gateways without a subject.
    #[serde(default)]
    pub cache_scope: String,
    pub base_url: String,
    pub refresh_token: String,
    pub display_name: String,
    pub enabled: bool,
}

impl NanoDocSavedAccount {
    /// Encode for the protected local account file. The result contains secrets; never log it.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|_| "the NanoDoc sign-in could not be encoded".to_owned())?;
        if bytes.is_empty() || bytes.len() > MAX_SAVED_ACCOUNT_BYTES {
            return Err("the NanoDoc sign-in data has an invalid size".to_owned());
        }
        Ok(bytes)
    }

    /// Decode a local account-file entry without accepting unbounded data.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_SAVED_ACCOUNT_BYTES {
            return Err("the saved NanoDoc sign-in has an invalid size".to_owned());
        }
        serde_json::from_slice(bytes).map_err(|_| "the saved NanoDoc sign-in is invalid".to_owned())
    }
}

impl std::fmt::Debug for NanoDocSavedAccount {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NanoDocSavedAccount")
            .field("base_url", &self.base_url)
            .field("display_name", &self.display_name)
            .field("enabled", &self.enabled)
            .finish()
    }
}

pub struct NanoDocAccountSession {
    cache_scope: String,
    base_url: String,
    desktop_login: Option<nanodoc_client::NanoDocDesktopLogin>,
    account: Option<NanoDocAccount>,
    enabled: bool,
    selection: Option<LoginSelection>,
}

impl NanoDocAccountSession {
    pub fn new(base_url: String) -> Self {
        Self { cache_scope: String::new(), base_url, desktop_login: None, account: None, enabled: false, selection: None }
    }

    /// Restore an OAuth account from its saved refresh credentials.
    pub fn from_saved(saved: NanoDocSavedAccount) -> Result<Self, Error> {
        let mut session = Self::new(saved.base_url);
        session.cache_scope = if saved.cache_scope.is_empty() { new_cache_scope()? } else { saved.cache_scope };
        if session.cache_scope.len() != 64 || !session.cache_scope.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(Error::Login("saved account cache scope is invalid"));
        }
        session.account = Some(NanoDocAccount::from_refresh_token(saved.display_name, &session.base_url, &saved.refresh_token)?);
        session.enabled = saved.enabled;
        Ok(session)
    }

    /// Secret payload for the local account file, never for preferences or diagnostics.
    pub fn saved_account(&self) -> Option<NanoDocSavedAccount> {
        if !self.signed_in() {
            return None;
        }
        Some(NanoDocSavedAccount {
            cache_scope: self.cache_scope.clone(),
            base_url: self.base_url.clone(),
            refresh_token: self.auth().map(|auth| auth.refresh_token()).unwrap_or_default(),
            display_name: self.display_name().unwrap_or_default().to_owned(),
            enabled: self.enabled,
        })
    }

    pub fn signed_in(&self) -> bool {
        self.account.as_ref().is_some_and(|account| account.auth().is_none_or(|auth| !auth.sign_in_required()))
    }
    pub fn cache_scope(&self) -> &str {
        &self.cache_scope
    }
    pub fn enabled(&self) -> bool {
        self.enabled && self.signed_in()
    }
    pub fn login_pending(&self) -> bool {
        self.desktop_login.is_some() && !self.signed_in()
    }
    pub fn login_selection(&self) -> Option<&LoginSelection> {
        self.selection.as_ref()
    }

    /// Choose a trusted site without starting authentication. Both providers use browser OAuth.
    pub fn begin_selected_login(&mut self, config: &NanoDocLoginConfig, selection: LoginSelection) -> Result<(), Error> {
        if self.signed_in() {
            return Err(Error::Login("sign out before switching accounts"));
        }
        self.cancel_login();
        self.base_url = config.base_url(&selection).to_owned();
        self.selection = Some(selection);
        Ok(())
    }
    pub fn display_name(&self) -> Option<&str> {
        self.account.as_ref().map(|account| account.display_name.as_str())
    }

    pub fn settings(&self) -> NanoDocSettings {
        if self.enabled()
            && let Some(account) = &self.account
        {
            return account.settings();
        }
        NanoDocSettings { base_url: self.base_url.clone(), access_token: String::new() }
    }

    /// Settings for Compare cloud diff: uses the signed-in account regardless of single-doc enhancement state.
    pub fn compare_settings(&self) -> NanoDocSettings {
        if self.signed_in()
            && let Some(account) = &self.account
        {
            return account.settings();
        }
        NanoDocSettings { base_url: self.base_url.clone(), access_token: String::new() }
    }

    /// Publish a completed login and enable enhancement together.
    pub fn poll_login(&mut self) -> Result<bool, Error> {
        if let Some(login) = &mut self.desktop_login {
            return match login.poll_blocking() {
                Ok(Some(account)) => {
                    self.cache_scope = match account.cache_scope() {
                        Some(scope) => scope.to_owned(),
                        None => new_cache_scope()?,
                    };
                    self.desktop_login = None;
                    self.account = Some(account);
                    self.enabled = true;
                    Ok(true)
                }
                Ok(None) => Ok(false),
                Err(error) => {
                    self.desktop_login = None;
                    Err(error)
                }
            };
        }
        Err(Error::Login("start a browser login first"))
    }

    /// First-party browser authorization with the fixed desktop client and PKCE.
    pub fn begin_browser_login(&mut self, cancel: Arc<AtomicBool>) -> Result<String, Error> {
        if self.signed_in() || self.selection.is_none() {
            return Err(Error::Login("select a sign-in site first"));
        }
        self.desktop_login = None;
        let mut login = nanodoc_client::NanoDocDesktopLogin::new(&self.base_url)?;
        login.set_cancel(cancel);
        let start = login.begin_blocking()?;
        self.desktop_login = Some(login);
        Ok(start.browser_url)
    }

    pub fn auth(&self) -> Option<Arc<nanodoc_client::NanoDocAuth>> {
        self.account.as_ref().and_then(NanoDocAccount::auth)
    }

    pub fn set_refresh_store(&self, store: Arc<dyn nanodoc_client::RefreshTokenStore>) {
        if let Some(auth) = self.auth() {
            auth.set_refresh_store(store);
        }
    }

    pub fn take_refresh_store_error(&self) -> Option<String> {
        self.auth().and_then(|auth| auth.take_store_error())
    }

    pub fn reauthentication_required(&self) -> bool {
        self.auth().is_some_and(|auth| auth.sign_in_required())
    }

    /// Retain the account on network failure; rejected credentials require another sign-in.
    pub fn refresh_oauth(&mut self) -> Result<bool, Error> {
        let Some(auth) = self.auth() else {
            return Ok(false);
        };
        let previous = auth.refresh_token();
        auth.access_token_blocking()?;
        Ok(auth.refresh_token() != previous)
    }

    pub fn cancel_login(&mut self) {
        self.desktop_login = None;
        if !self.signed_in() {
            self.selection = None;
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), Error> {
        if enabled && self.reauthentication_required() {
            return Err(Error::OAuthInvalidGrant);
        }
        if enabled && !self.signed_in() {
            return Err(Error::Login("sign in before enabling NanoDoc"));
        }
        self.enabled = enabled;
        if !enabled {
            self.cancel_login();
        }
        Ok(())
    }

    /// Revoke credentials if a completed login is no longer claimed by its caller.
    pub fn discard_unclaimed_login(&mut self) -> Result<(), Error> {
        self.sign_out()
    }

    /// Local credentials are cleared even if the remote session cannot be revoked offline.
    pub fn sign_out(&mut self) -> Result<(), Error> {
        let auth = self.auth();
        self.account = None;
        self.desktop_login = None;
        self.enabled = false;
        self.cache_scope.clear();
        self.selection = None;
        if let Some(auth) = auth {
            auth.revoke_blocking();
        }
        Ok(())
    }
}

fn new_cache_scope() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Login("account cache scope could not be generated"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_deployment_must_match_a_current_site_after_url_normalization() {
        let config = NanoDocLoginConfig::new(
            IpRegionClient::new().unwrap(),
            "https://domestic.example.test/nanodoc/".into(),
            "https://international.example.test/nanodoc".into(),
        )
        .unwrap();
        for base in
            ["https://domestic.example.test/nanodoc", "https://DOMESTIC.example.test:443/nanodoc/", "https://international.example.test/nanodoc/"]
        {
            assert!(config.accepts_base_url(base).unwrap(), "{base}");
        }
        for base in [
            "https://previous.example.test/nanodoc",
            "https://domestic.example.test/test",
            "https://domestic.example.test:8443/nanodoc",
            "https://domestic.example.test.attacker.test/nanodoc",
        ] {
            assert!(!config.accepts_base_url(base).unwrap(), "{base}");
        }
        assert!(config.accepts_base_url("invalid").is_err());
        assert!(config.accepts_base_url("https://domestic.example.test/nanodoc?token=secret").is_err());
    }

    #[test]
    fn account_requires_login_and_never_enables_a_host_access_token() {
        let mut session = NanoDocAccountSession::new("https://example.test/nanodoc".into());
        assert!(!session.signed_in());
        assert!(!session.enabled());
        assert!(!session.login_pending());
        assert!(session.set_enabled(true).is_err());
        assert!(session.settings().access_token.is_empty());
        assert!(session.poll_login().is_err());
        session.set_enabled(false).unwrap();
        session.sign_out().unwrap();
        assert!(!session.enabled());
    }

    #[test]
    fn remembered_account_keeps_enhancement_off_without_exposing_credentials_in_debug() {
        let saved = NanoDocSavedAccount {
            cache_scope: String::new(),
            refresh_token: "ort_remembered-test".into(),
            base_url: "https://example.test/nanodoc".into(),
            display_name: "Synthetic account".into(),
            enabled: false,
        };
        let session = NanoDocAccountSession::from_saved(saved).unwrap();
        assert!(session.signed_in());
        assert!(!session.enabled());
        assert!(session.settings().access_token.is_empty());
        let saved = session.saved_account().unwrap();
        assert_eq!(saved.refresh_token, "ort_remembered-test");
        assert!(!format!("{saved:?}").contains("ort_remembered-test"));
    }

    #[test]
    fn saved_account_json_round_trips_and_rejects_hostile_payloads() {
        let saved = NanoDocSavedAccount {
            cache_scope: String::new(),
            refresh_token: "ort_remembered-test".into(),
            base_url: "https://example.test/nanodoc".into(),
            display_name: "Synthetic account".into(),
            enabled: true,
        };
        let bytes = saved.to_bytes().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(json.get("api_key").is_none(), "OAuth account files omit obsolete API-key fields");
        assert!(json.get("access_token").is_none(), "access tokens are session-only");
        let decoded = NanoDocSavedAccount::from_bytes(&bytes).unwrap();
        assert_eq!(decoded.base_url, saved.base_url);
        assert_eq!(decoded.display_name, saved.display_name);
        assert!(decoded.enabled);

        assert!(NanoDocSavedAccount::from_bytes(&[]).is_err());
        let oversized = vec![b' '; MAX_SAVED_ACCOUNT_BYTES + 1];
        assert!(NanoDocSavedAccount::from_bytes(&oversized).is_err());
        assert!(NanoDocSavedAccount::from_bytes(br#"{"api_key":"must-not-appear"}"#).is_err());
        for field in ["api_key", "legacy_api_key", "unknown"] {
            let mut invalid = json.clone();
            invalid[field] = serde_json::json!("unsupported-secret");
            let error = NanoDocSavedAccount::from_bytes(&serde_json::to_vec(&invalid).unwrap()).err().unwrap();
            assert_eq!(error, "the saved NanoDoc sign-in is invalid");
            assert!(!error.contains("unsupported-secret"));
        }
        let mut missing_refresh = json;
        missing_refresh.as_object_mut().unwrap().remove("refresh_token");
        assert!(NanoDocSavedAccount::from_bytes(&serde_json::to_vec(&missing_refresh).unwrap()).is_err());
    }

    #[test]
    fn account_cache_scope_survives_save_restore_and_ignores_token_rotation() {
        let legacy = NanoDocSavedAccount {
            cache_scope: String::new(),
            refresh_token: "ort_cache-test".into(),
            base_url: "https://example.test/nanodoc".into(),
            display_name: "Synthetic account".into(),
            enabled: true,
        };
        let session = NanoDocAccountSession::from_saved(legacy).unwrap();
        assert_eq!(session.cache_scope().len(), 64);
        let scope = session.cache_scope().to_owned();
        let mut saved = session.saved_account().unwrap();
        saved.refresh_token = "ort_rotated-test".into();
        let restored = NanoDocAccountSession::from_saved(saved).unwrap();
        assert_eq!(restored.cache_scope(), scope);
        let mut other = restored.saved_account().unwrap();
        other.cache_scope.clear();
        assert_ne!(NanoDocAccountSession::from_saved(other).unwrap().cache_scope(), scope);
    }
}
