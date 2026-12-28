//! Small, UI-agnostic NanoDoc API client. Keep credentials outside source code.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(not(target_arch = "wasm32"))]
mod client;
#[cfg(not(target_arch = "wasm32"))]
pub use client::{Error, MAX_UPLOAD_BYTES, NanoDocClient, ParseError, ParseErrorKind, ParseJob, ParseProgress, ParseStage};
#[cfg(not(target_arch = "wasm32"))]
mod cache;
#[cfg(not(target_arch = "wasm32"))]
pub use cache::{CachedParse, NanoDocCache};
#[cfg(not(target_arch = "wasm32"))]
mod diff_client;
#[cfg(not(target_arch = "wasm32"))]
pub use diff_client::{DiffDownload, DiffError, DiffJob, DiffJobStatus, DiffProgress, DiffSideStatus, DiffStage};
#[cfg(not(target_arch = "wasm32"))]
mod diff_cache;
#[cfg(not(target_arch = "wasm32"))]
pub use diff_cache::{CachedDiff, DiffCache};
#[cfg(not(target_arch = "wasm32"))]
mod auth;
#[cfg(not(target_arch = "wasm32"))]
pub use auth::NanoDocAccount;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_auth;
#[cfg(not(target_arch = "wasm32"))]
pub use desktop_auth::{NanoDocAuth, NanoDocDesktopLogin, NanoDocLoginStart, RefreshTokenStore, canonical_base_url};
/// Non-secret gate; desktop requests obtain their bearer from NanoDocAuth.
#[cfg(not(target_arch = "wasm32"))]
pub const OAUTH_SESSION_BEARER: &str = "nanodoc-oauth-session";
#[cfg(not(target_arch = "wasm32"))]
mod login_selection;
#[cfg(not(target_arch = "wasm32"))]
pub use login_selection::{IpRegionClient, LoginSelection, NanoDocLoginMethod, NanoDocSite, RegionLookupError};

mod config;
pub use config::{DOMESTIC_BASE_URL, INTERNATIONAL_BASE_URL};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ParseResult {
    pub markdown: String,
    pub result_json: Option<serde_json::Value>,
}

/// Gate for complete-element copying and reading correction.
/// Native PDF text selection remains active in both states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnhancementMode {
    Disabled,
    Enabled,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct NanoDocSettings {
    pub base_url: String,
    /// Session-only OAuth access token, or OAUTH_SESSION_BEARER for an account
    /// backed by NanoDocAuth. Never persisted with preferences.
    pub access_token: String,
}

impl std::fmt::Debug for NanoDocSettings {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("NanoDocSettings").field("base_url", &self.base_url).field("access_token", &"[redacted]").finish()
    }
}

impl NanoDocSettings {
    /// Default for headless parsing and the domestic login branch.
    /// New desktop logins select their site after region discovery; saved accounts keep theirs.
    pub const DEFAULT_BASE_URL: &'static str = DOMESTIC_BASE_URL;

    pub fn from_env() -> Self {
        Self {
            base_url: std::env::var("NANODOC_API_BASE").unwrap_or_else(|_| Self::DEFAULT_BASE_URL.into()),
            access_token: std::env::var("NANO_DOC_ACCESS_TOKEN").unwrap_or_default(),
        }
    }

    pub fn enhancement_mode(&self) -> EnhancementMode {
        if self.access_token.trim().is_empty() { EnhancementMode::Disabled } else { EnhancementMode::Enabled }
    }

    pub fn is_enabled(&self) -> bool {
        self.enhancement_mode() == EnhancementMode::Enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enhancement_is_disabled_without_credentials() {
        let settings = NanoDocSettings { base_url: "https://example.test".into(), access_token: String::new() };
        assert_eq!(settings.enhancement_mode(), EnhancementMode::Disabled);
    }
    #[test]
    fn default_gateway_uses_domestic_configuration() {
        assert_eq!(NanoDocSettings::DEFAULT_BASE_URL, DOMESTIC_BASE_URL);
    }
    #[test]
    fn enhancement_is_enabled_with_session_credentials() {
        let settings = NanoDocSettings { base_url: String::new(), access_token: "oat_synthetic".into() };
        assert!(settings.is_enabled());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn environment_uses_access_tokens_and_ignores_api_keys() {
        // A child process isolates environment changes from concurrent tests
        // without unsafe process-wide mutation.
        const CASE: &str = "NANOPDF_TEST_OAUTH_ENV_CASE";
        if let Ok(case) = std::env::var(CASE) {
            let settings = NanoDocSettings::from_env();
            assert_eq!(settings.base_url, "https://example.test/nanodoc");
            assert_eq!(settings.access_token, if case == "token" { "oat_synthetic" } else { "" });
            return;
        }
        for case in ["token", "legacy-only"] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args(["--exact", "tests::environment_uses_access_tokens_and_ignores_api_keys"]);
            command.env(CASE, case).env("NANODOC_API_BASE", "https://example.test/nanodoc").env("NANO_DOC_API_KEY", "ak-legacy");
            if case == "token" {
                command.env("NANO_DOC_ACCESS_TOKEN", "oat_synthetic");
            } else {
                command.env_remove("NANO_DOC_ACCESS_TOKEN");
            }
            assert!(command.output().unwrap().status.success(), "isolated credential environment case: {case}");
        }
    }
}

pub mod diff;
pub use diff::{
    DiffCategory, DiffFilterGroup, NanoDocAnchor, NanoDocDiffData, NanoDocDiffElement, NanoDocDiffId, NanoDocDiffItem, NanoDocDiffRange,
    NanoDocGeometrySpan, NanoDocPageLocation, NanoDocRangeGeometry, diff_type_label,
};

pub mod selection;
pub use selection::{SelectionDocument, TableRegion, markdown_to_clipboard};
