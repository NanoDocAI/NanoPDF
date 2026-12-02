//! OAuth-backed account credentials. Secrets never enter diagnostics.
use crate::{Error, NanoDocSettings};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub struct NanoDocAccount {
    pub display_name: String,
    settings: NanoDocSettings,
    auth: Option<Arc<crate::NanoDocAuth>>,
    cache_scope: Option<String>,
}

impl std::fmt::Debug for NanoDocAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NanoDocAccount { [redacted] }")
    }
}

impl NanoDocAccount {
    pub(crate) fn from_auth(display_name: String, auth: Arc<crate::NanoDocAuth>) -> Self {
        Self {
            display_name,
            settings: NanoDocSettings { base_url: auth.base_url(), access_token: crate::OAUTH_SESSION_BEARER.to_owned() },
            auth: Some(auth),
            cache_scope: None,
        }
    }

    pub(crate) fn from_profile(display_name: String, subject: Option<&str>, auth: Arc<crate::NanoDocAuth>) -> Result<Self, Error> {
        let cache_scope = match subject {
            Some(subject) => {
                if subject.is_empty() || subject.len() > 1024 || subject.trim() != subject || subject.chars().any(char::is_control) {
                    return Err(Error::Login("the NanoDoc account identity is invalid"));
                }
                // Only the authenticated profile subject identifies an account. Names and
                // rotating tokens must never allow two accounts to share cached text.
                let identity = format!("nanodoc-account-v1\n{}\n{subject}", auth.base_url());
                Some(Sha256::digest(identity.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect())
            }
            None => None,
        };
        let mut account = Self::from_auth(display_name, auth);
        account.cache_scope = cache_scope;
        Ok(account)
    }

    /// Opaque identity from the authenticated profile, stable across fresh logins.
    /// Older gateways without a subject require a random namespace saved with the session.
    pub fn cache_scope(&self) -> Option<&str> {
        self.cache_scope.as_deref()
    }

    pub fn from_refresh_token(display_name: String, base_url: &str, refresh_token: &str) -> Result<Self, Error> {
        let display_name = display_name.chars().filter(|ch| !ch.is_control()).take(80).collect();
        Ok(Self::from_auth(display_name, crate::NanoDocAuth::from_refresh_token(base_url, refresh_token)?))
    }

    pub fn auth(&self) -> Option<Arc<crate::NanoDocAuth>> {
        self.auth.clone()
    }

    /// For the parser only. Do not persist or return credentials through automation.
    pub fn settings(&self) -> NanoDocSettings {
        self.settings.clone()
    }
}

#[cfg(test)]
mod tests;
