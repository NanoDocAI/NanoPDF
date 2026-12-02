//! First-party browser sign-in for the NanoDoc desktop app.
//!
//! The app opens the gateway's OAuth authorization page in the system browser and
//! receives the one-time code on an ephemeral `127.0.0.1` callback. Access tokens
//! stay in memory; refresh tokens are handed to an owner-only local store.
use crate::client::{gateway_url, read_body};
use crate::{Error, NanoDocAccount};
use base64::Engine;
use reqwest::{Client, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{
    Arc, Mutex as StdMutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

mod callback;
use callback::{keep_available, read_callback, respond};

const CLIENT_ID: &str = "nanodoc-desktop";
const CALLBACK_PATH: &str = "/oauth/callback";
const LOGIN_LIFETIME: Duration = Duration::from_secs(5 * 60);
const REFRESH_LEAD_SECONDS: i64 = 10 * 60;
const MAX_JSON: usize = 64 * 1024;
const MAX_TOKEN_BYTES: usize = 512;

pub fn canonical_base_url(input: &str) -> Result<String, Error> {
    let (base, _) = gateway_url(input)?;
    Ok(base.to_string())
}

/// The account file holds only the rotating refresh token.
pub trait RefreshTokenStore: Send + Sync {
    fn save_refresh_token(&self, refresh_token: &str) -> Result<(), String>;
    fn delete_refresh_token(&self) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone)]
pub struct NanoDocLoginStart {
    pub browser_url: String,
    pub expires_at: i64,
}

impl std::fmt::Debug for NanoDocLoginStart {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("NanoDocLoginStart").field("browser_url", &"[redacted]").field("expires_at", &self.expires_at).finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct TokenState {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) expires_at: i64,
}

impl TokenState {
    fn fresh(&self) -> bool {
        !self.access_token.is_empty() && self.expires_at.saturating_sub(unix_now()) > REFRESH_LEAD_SECONDS
    }
}

pub struct NanoDocAuth {
    base: Url,
    http: Client,
    state: StdMutex<TokenState>,
    refresh_lock: Mutex<()>,
    store: StdMutex<Option<Arc<dyn RefreshTokenStore>>>,
    store_error: StdMutex<Option<String>>,
    revoked: AtomicBool,
    sign_in_required: AtomicBool,
}

impl std::fmt::Debug for NanoDocAuth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("NanoDocAuth { [redacted] }")
    }
}

impl NanoDocAuth {
    pub(crate) fn new(base_url: &str, state: TokenState) -> Result<Arc<Self>, Error> {
        let (base, loopback) = gateway_url(base_url)?;
        Ok(Arc::new(Self {
            base,
            http: http_client(loopback)?,
            state: StdMutex::new(state),
            refresh_lock: Mutex::new(()),
            store: StdMutex::new(None),
            store_error: StdMutex::new(None),
            revoked: AtomicBool::new(false),
            sign_in_required: AtomicBool::new(false),
        }))
    }

    pub(crate) fn from_refresh_token(base_url: &str, refresh_token: &str) -> Result<Arc<Self>, Error> {
        validate_token(refresh_token, "refresh token")?;
        Self::new(base_url, TokenState { access_token: String::new(), refresh_token: refresh_token.trim().to_owned(), expires_at: 0 })
    }

    pub fn set_refresh_store(&self, store: Arc<dyn RefreshTokenStore>) {
        if let Ok(mut slot) = self.store.lock() {
            *slot = Some(store);
        }
    }

    pub fn take_store_error(&self) -> Option<String> {
        self.store_error.lock().ok()?.take()
    }

    pub fn sign_in_required(&self) -> bool {
        self.sign_in_required.load(Ordering::SeqCst)
    }

    pub fn refresh_token(&self) -> String {
        self.state.lock().map(|state| state.refresh_token.clone()).unwrap_or_default()
    }

    pub(crate) fn base_url(&self) -> String {
        self.base.to_string()
    }

    pub fn access_token_blocking(&self) -> Result<String, Error> {
        block_on(self.access_token())
    }

    pub(crate) async fn access_token(&self) -> Result<String, Error> {
        if self.revoked.load(Ordering::SeqCst) || self.sign_in_required() {
            return Err(Error::OAuthInvalidGrant);
        }
        let fresh = self.state.lock().map(|state| state.fresh()).unwrap_or(false);
        if !fresh {
            self.refresh(false).await?;
        }
        self.state.lock().map(|state| state.access_token.clone()).map_err(|_| Error::Login("sign-in state is unavailable"))
    }

    pub(crate) async fn refresh(&self, force: bool) -> Result<(), Error> {
        let _guard = self.refresh_lock.lock().await;
        if self.revoked.load(Ordering::SeqCst) || self.sign_in_required() {
            return Err(Error::OAuthInvalidGrant);
        }
        let (fresh, refresh_token) =
            self.state.lock().map(|state| (state.fresh(), state.refresh_token.clone())).map_err(|_| Error::Login("sign-in state is unavailable"))?;
        if fresh && !force {
            return Ok(());
        }
        if refresh_token.is_empty() {
            return Err(Error::OAuthInvalidGrant);
        }
        let response = self
            .http
            .post(self.endpoint("oauth/token")?)
            .form(&[("grant_type", "refresh_token"), ("client_id", CLIENT_ID), ("refresh_token", refresh_token.as_str())])
            .send()
            .await?;
        if matches!(response.status().as_u16(), 400 | 401) {
            if let Ok(mut state) = self.state.lock() {
                state.access_token.clear();
                state.refresh_token.clear();
                state.expires_at = 0;
            }
            self.sign_in_required.store(true, Ordering::SeqCst);
            let store = self.store.lock().ok().and_then(|slot| slot.clone());
            if let Some(store) = store
                && let Err(error) = store.delete_refresh_token()
                && let Ok(mut slot) = self.store_error.lock()
            {
                *slot = Some(error);
            }
            return Err(Error::OAuthInvalidGrant);
        }
        if !response.status().is_success() {
            return Err(Error::Http(response.status()));
        }
        let tokens = read_tokens(response).await?;
        let next = state_from_response(tokens);
        *self.state.lock().map_err(|_| Error::Login("sign-in state is unavailable"))? = next.clone();
        let store = self.store.lock().ok().and_then(|slot| slot.clone());
        if let Some(store) = store
            && let Err(error) = store.save_refresh_token(&next.refresh_token)
            && let Ok(mut slot) = self.store_error.lock()
        {
            *slot = Some(error);
        }
        Ok(())
    }

    pub fn revoke_blocking(&self) {
        let _ = block_on(self.revoke());
    }

    async fn revoke(&self) -> Result<(), Error> {
        if self.revoked.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let (access, refresh) = self.state.lock().map(|state| (state.access_token.clone(), state.refresh_token.clone())).unwrap_or_default();
        for token in [access, refresh] {
            if token.is_empty() {
                continue;
            }
            let Ok(endpoint) = self.endpoint("oauth/revoke") else {
                continue;
            };
            let _ = self.http.post(endpoint).form(&[("token", token.as_str())]).send().await;
        }
        Ok(())
    }

    fn endpoint(&self, path: &str) -> Result<Url, Error> {
        self.base.join(path).map_err(|_| Error::Configuration("invalid product endpoint"))
    }
}

pub struct NanoDocDesktopLogin {
    base: Url,
    http: Client,
    listener: Option<TcpListener>,
    verifier: String,
    state: String,
    redirect_uri: String,
    deadline: Option<Instant>,
    cancel: Arc<AtomicBool>,
}

impl NanoDocDesktopLogin {
    pub fn new(base_url: &str) -> Result<Self, Error> {
        let (base, loopback) = gateway_url(base_url)?;
        Ok(Self {
            base,
            http: http_client(loopback)?,
            listener: None,
            verifier: String::new(),
            state: String::new(),
            redirect_uri: String::new(),
            deadline: None,
            cancel: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        self.cancel = cancel;
    }

    pub fn begin_blocking(&mut self) -> Result<NanoDocLoginStart, Error> {
        self.listener = None;
        self.deadline = None;
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::OAuthExpired);
        }
        self.verifier = random_urlsafe(32)?;
        self.state = random_urlsafe(32)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| Error::Login("could not open the local sign-in callback"))?;
        listener.set_nonblocking(true).map_err(|_| Error::Login("could not configure the local sign-in callback"))?;
        let port = listener.local_addr().map_err(|_| Error::Login("could not read the local sign-in callback"))?.port();
        self.redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let challenge = challenge(&self.verifier);
        let mut url = self.endpoint("oauth/authorize")?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", CLIENT_ID)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", "offline_access")
            .append_pair("state", &self.state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        self.listener = Some(listener);
        self.deadline = Some(Instant::now() + LOGIN_LIFETIME);
        Ok(NanoDocLoginStart { browser_url: url.into(), expires_at: unix_now() + LOGIN_LIFETIME.as_secs() as i64 })
    }

    pub fn poll_blocking(&mut self) -> Result<Option<NanoDocAccount>, Error> {
        block_on(self.poll())
    }

    async fn poll(&mut self) -> Result<Option<NanoDocAccount>, Error> {
        if self.cancel.load(Ordering::Relaxed) || self.deadline.is_none_or(|deadline| Instant::now() >= deadline) {
            self.listener = None;
            return Err(Error::OAuthExpired);
        }
        let listener = self.listener.as_ref().ok_or(Error::OAuthExpired)?;
        let (mut socket, peer) = match listener.accept() {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
            Err(error) => {
                self.listener = None;
                return Err(error.into());
            }
        };
        if !peer.ip().is_loopback() {
            return Ok(None);
        }
        let code = match read_callback(&mut socket, &self.redirect_uri, &self.state) {
            Ok(Some(code)) => code,
            Err(Error::OAuthDenied) => {
                self.listener = None;
                respond(&mut socket, 400, "NanoDoc sign-in was declined.");
                return Err(Error::OAuthDenied);
            }
            _ => {
                respond(&mut socket, 400, "Invalid sign-in callback.");
                return Ok(None);
            }
        };
        let deadline = self.deadline.ok_or(Error::OAuthExpired)?;
        let listener = self.listener.take().ok_or(Error::OAuthExpired)?;
        let completion = keep_available(listener, self.redirect_uri.clone(), self.state.clone(), code.clone(), deadline)?;
        // Acknowledge receipt before remote calls: their latency must not keep the
        // browser waiting. This is not a claim that authentication has succeeded.
        respond(&mut socket, 200, callback::RECEIVED);
        drop(socket);
        let result = cancellable(
            async {
                let response = self
                    .http
                    .post(self.endpoint("oauth/token")?)
                    .form(&[
                        ("grant_type", "authorization_code"),
                        ("client_id", CLIENT_ID),
                        ("code", code.as_str()),
                        ("redirect_uri", self.redirect_uri.as_str()),
                        ("code_verifier", self.verifier.as_str()),
                    ])
                    .send()
                    .await?;
                if !response.status().is_success() {
                    return Err(Error::Http(response.status()));
                }
                let tokens = read_tokens(response).await?;
                let access = tokens.access_token.clone();
                let auth = NanoDocAuth::new(self.base.as_str(), state_from_response(tokens))?;
                match self.profile(&access).await.and_then(|profile| {
                    NanoDocAccount::from_profile(
                        clean_display_name(profile.name.as_deref().unwrap_or("NanoDoc account")),
                        profile.subject.as_deref(),
                        auth.clone(),
                    )
                }) {
                    Ok(account) => Ok(account),
                    Err(error) => {
                        let _ = auth.revoke().await;
                        Err(error)
                    }
                }
            },
            &self.cancel,
            deadline,
        )
        .await;
        // Browser disconnects never roll back a valid account. The short-lived
        // responder can deliver the final result on a retry without redeeming again.
        let _ = completion.send(result.is_ok());
        result.map(Some)
    }

    async fn profile(&self, access_token: &str) -> Result<Profile, Error> {
        let response = self.http.get(self.endpoint("web/me")?).bearer_auth(access_token).send().await?;
        if !response.status().is_success() {
            return Err(Error::Http(response.status()));
        }
        let bytes = read_body(response, MAX_JSON).await?;
        if bytes.len() > MAX_JSON {
            return Err(Error::Limit("sign-in profile exceeds 64 KiB"));
        }
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| Error::Json)?;
        if value.get("error").is_none()
            && let Some(data) = value.get_mut("data")
        {
            value = data.take();
        }
        serde_json::from_value(value).map_err(Into::into)
    }

    fn endpoint(&self, path: &str) -> Result<Url, Error> {
        self.base.join(path).map_err(|_| Error::Configuration("invalid product endpoint"))
    }
}

#[derive(Deserialize)]
struct Profile {
    name: Option<String>,
    subject: Option<String>,
}

fn http_client(loopback: bool) -> Result<Client, Error> {
    let mut builder =
        Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(20));
    if loopback {
        builder = builder.no_proxy();
    }
    builder.build().map_err(Into::into)
}

fn block_on<T>(future: impl std::future::Future<Output = Result<T, Error>>) -> Result<T, Error> {
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err(Error::Configuration("run blocking OAuth calls outside an async runtime"));
    }
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Runtime)?.block_on(future)
}

/// Abort pending HTTP promptly, including token exchange.
async fn cancellable<T>(future: impl std::future::Future<Output = Result<T, Error>>, cancel: &AtomicBool, deadline: Instant) -> Result<T, Error> {
    let mut future = std::pin::pin!(future);
    loop {
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            return Err(Error::OAuthExpired);
        }
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(100), &mut future).await {
            return result;
        }
    }
}

fn random_urlsafe(bytes: usize) -> Result<String, Error> {
    let mut value = vec![0_u8; bytes];
    getrandom::fill(&mut value).map_err(|_| Error::Login("secure randomness is unavailable"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value))
}

fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

async fn read_tokens(response: reqwest::Response) -> Result<TokenResponse, Error> {
    let bytes = read_body(response, MAX_JSON).await?;
    if bytes.len() > MAX_JSON {
        return Err(Error::Limit("sign-in response exceeds 64 KiB"));
    }
    let tokens: TokenResponse = serde_json::from_slice(&bytes).map_err(|_| Error::Json)?;
    validate_token(&tokens.access_token, "access token")?;
    validate_token(&tokens.refresh_token, "refresh token")?;
    if tokens.expires_in <= 0 || tokens.expires_in > 7 * 24 * 60 * 60 {
        return Err(Error::Protocol("invalid access-token lifetime"));
    }
    Ok(tokens)
}

fn validate_token(value: &str, name: &str) -> Result<(), Error> {
    if value.is_empty() || value.len() > MAX_TOKEN_BYTES || value.bytes().any(|byte| !byte.is_ascii_graphic()) {
        return Err(Error::Login(match name {
            "access token" => "invalid access token",
            "refresh token" => "invalid refresh token",
            _ => "invalid sign-in token",
        }));
    }
    Ok(())
}

fn state_from_response(tokens: TokenResponse) -> TokenState {
    TokenState { access_token: tokens.access_token, refresh_token: tokens.refresh_token, expires_at: unix_now().saturating_add(tokens.expires_in) }
}

fn clean_display_name(value: &str) -> String {
    let name = value.chars().filter(|ch| !ch.is_control()).take(80).collect::<String>();
    if name.trim().is_empty() { "NanoDoc account".to_owned() } else { name }
}

fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests;
