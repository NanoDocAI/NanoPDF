use crate::ParseResult;
use reqwest::{Client, RequestBuilder, Response, Url, header, multipart};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use thiserror::Error;

const MIB: usize = 1024 * 1024;
// Match nanodoc-web's upload.max_size_bytes default and deployment configurations.
const MAX_UPLOAD: usize = 200 * MIB;
pub const MAX_UPLOAD_BYTES: usize = MAX_UPLOAD;
pub(crate) const MAX_JOB_JSON: usize = MIB;
const MAX_ERROR_JSON: usize = 64 * 1024;
const MAX_ARCHIVE: usize = 32 * MIB;
pub(crate) const MAX_RESULT_JSON: usize = 48 * MIB;
const MAX_MARKDOWN: usize = 8 * MIB;
const MAX_UNCOMPRESSED: u64 = 64 * MIB as u64;
const MAX_ENTRIES: usize = 4096;
pub(crate) const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
pub(crate) const JOB_TIMEOUT: Duration = Duration::from_secs(3600);
pub(crate) const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
pub(crate) const QUERY_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) const UPLOAD_SIZE_LIMIT: &str = "PDF upload must be between 1 byte and 200 MiB";

pub(crate) fn validate_upload_size(size: usize) -> Result<(), Error> {
    if size == 0 || size > MAX_UPLOAD {
        return Err(Error::Limit(UPLOAD_SIZE_LIMIT));
    }
    Ok(())
}

/// Observable work only; completion/errors are delivered through the parse result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ParseStage {
    Preparing,
    Uploading,
    Parsing,
    Downloading,
}

/// A bounded, nonblocking stage snapshot shared with a worker's host.
#[derive(Clone, Default)]
pub struct ParseProgress(Arc<AtomicU8>);

impl ParseProgress {
    pub fn stage(&self) -> ParseStage {
        match self.0.load(Ordering::Relaxed) {
            1 => ParseStage::Uploading,
            2 => ParseStage::Parsing,
            3 => ParseStage::Downloading,
            _ => ParseStage::Preparing,
        }
    }

    fn set(&self, stage: ParseStage) {
        self.0.store(stage as u8, Ordering::Relaxed);
    }
}

#[derive(Debug, Error)]
pub enum Error {
    // Do not display URLs, response bodies or server messages: they can echo credentials.
    #[error("NanoDoc request failed; check the gateway, network and proxy")]
    Request(#[source] reqwest::Error),
    #[error("file read failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("NanoDoc returned HTTP {0}; if unauthorized, sign in again or supply a valid OAuth access token")]
    Http(reqwest::StatusCode),
    #[error("NanoDoc rejected the document as malformed or unsupported")]
    InvalidDocument,
    #[error("NanoDoc cannot process encrypted or password-protected documents")]
    EncryptedDocument,
    #[error("NanoDoc upload limit or rate limit reached; try again later")]
    RateLimited,
    #[error("invalid NanoDoc JSON response")]
    Json,
    #[error("invalid NanoDoc result archive")]
    Archive(#[from] zip::result::ZipError),
    #[error("result archive has no markdown or result.json")]
    EmptyResult,
    #[error("NanoDoc response did not include a valid job id")]
    MissingJobId,
    #[error("NanoDoc job failed; retry or check the gateway")]
    JobFailed,
    #[error("NanoDoc job exceeded the one-hour deadline")]
    Timeout,
    #[error("NanoDoc runtime could not start")]
    Runtime(#[source] std::io::Error),
    #[error("invalid NanoDoc configuration: {0}")]
    Configuration(&'static str),
    #[error("NanoDoc limit exceeded: {0}")]
    Limit(&'static str),
    #[error("invalid NanoDoc response: {0}")]
    Protocol(&'static str),
    #[error("NanoDoc login: {0}")]
    Login(&'static str),
    #[error("NanoDoc authorization expired or was cancelled; try signing in again")]
    OAuthExpired,
    #[error("NanoDoc authorization was declined")]
    OAuthDenied,
    #[error("NanoDoc authorization is no longer valid; sign in again")]
    OAuthInvalidGrant,
    #[error("NanoDoc request was cancelled")]
    Cancelled,
}

/// Structured parse failure classification preserved across cache and worker boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseErrorKind {
    UploadSizeLimit,
    ResultLimit(&'static str),
    InvalidDocument,
    EncryptedDocument,
    RateLimited,
    Http(u16),
    Network,
    Timeout,
    AuthExpired,
    JobFailed,
    InvalidResponse,
    Configuration(&'static str),
    Io,
    Runtime,
    Cache,
    WorkerPanicked,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub stage: ParseStage,
    pub kind: ParseErrorKind,
    pub message: String,
}

impl ParseError {
    pub fn from_client(stage: ParseStage, error: &Error, message: impl Into<String>) -> Self {
        let kind = match error {
            Error::Limit(reason) if *reason == UPLOAD_SIZE_LIMIT => ParseErrorKind::UploadSizeLimit,
            Error::Limit(reason) => ParseErrorKind::ResultLimit(reason),
            Error::InvalidDocument => ParseErrorKind::InvalidDocument,
            Error::EncryptedDocument => ParseErrorKind::EncryptedDocument,
            Error::RateLimited => ParseErrorKind::RateLimited,
            Error::Http(status) => ParseErrorKind::Http(status.as_u16()),
            Error::Request(_) => ParseErrorKind::Network,
            Error::Timeout => ParseErrorKind::Timeout,
            Error::OAuthExpired | Error::OAuthDenied | Error::OAuthInvalidGrant => ParseErrorKind::AuthExpired,
            Error::JobFailed => ParseErrorKind::JobFailed,
            Error::Json | Error::Archive(_) | Error::EmptyResult | Error::MissingJobId | Error::Protocol(_) => ParseErrorKind::InvalidResponse,
            Error::Configuration(reason) | Error::Login(reason) => ParseErrorKind::Configuration(reason),
            Error::Io(_) => ParseErrorKind::Io,
            Error::Runtime(_) => ParseErrorKind::Runtime,
            Error::Cancelled => ParseErrorKind::Cancelled,
        };
        Self { stage, kind, message: message.into() }
    }

    pub fn cache(message: impl Into<String>) -> Self {
        Self { stage: ParseStage::Preparing, kind: ParseErrorKind::Cache, message: message.into() }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() { Self::Timeout } else { Self::Request(error.without_url()) }
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Json
    }
}

#[derive(Clone)]
pub struct NanoDocClient {
    base_url: Url,
    http: Client,
    auth: Option<Arc<crate::NanoDocAuth>>,
    progress: ParseProgress,
}

#[derive(Deserialize)]
pub struct ParseJob {
    #[serde(deserialize_with = "deserialize_job_id")]
    job_id: String,
    status: String,
}

type Job = ParseJob;

impl ParseJob {
    pub fn id(&self) -> &str {
        &self.job_id
    }
}

pub(crate) fn deserialize_job_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let id = match value {
        serde_json::Value::String(value) => value,
        serde_json::Value::Number(value) if value.is_u64() => value.to_string(),
        _ => return Err(serde::de::Error::custom("job_id must be a string or unsigned integer")),
    };
    if !valid_job_id(&id) {
        return Err(serde::de::Error::custom("invalid job_id"));
    }
    Ok(id)
}

pub(crate) fn valid_job_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
}

pub(crate) fn sanitize_filename<'a>(filename: &'a str, fallback: &'a str) -> &'a str {
    let name = filename.rsplit(['/', '\\']).next().unwrap_or(fallback);
    if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) { fallback } else { name }
}

// Bytes owns the Arc, so uploading the reader's exact snapshot needs no second PDF-sized copy.
pub(crate) struct Snapshot(pub(crate) Arc<Vec<u8>>);
impl AsRef<[u8]> for Snapshot {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

pub(crate) fn gateway_url(input: &str) -> Result<(Url, bool), Error> {
    let input = input.trim();
    if input.len() > 2048 || input.chars().any(char::is_control) {
        return Err(Error::Configuration("invalid gateway URL"));
    }
    let mut base_url = Url::parse(input).map_err(|_| Error::Configuration("invalid gateway URL"))?;
    let loopback = base_url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost") || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
    });
    if base_url.scheme() != "https" && !(base_url.scheme() == "http" && loopback) {
        return Err(Error::Configuration("use HTTPS (HTTP is allowed only on loopback)"));
    }
    if !base_url.username().is_empty() || base_url.password().is_some() || base_url.query().is_some() || base_url.fragment().is_some() {
        return Err(Error::Configuration("gateway URL must not contain credentials, a query or a fragment"));
    }
    if !base_url.path().ends_with('/') {
        base_url.set_path(&format!("{}/", base_url.path()));
    }
    Ok((base_url, loopback))
}

impl NanoDocClient {
    /// Attach a fresh progress snapshot per parse, including cache and resumed jobs.
    pub fn with_progress(mut self, progress: ParseProgress) -> Self {
        self.progress = progress;
        self
    }

    pub(crate) fn preparing(&self) {
        self.progress.set(ParseStage::Preparing);
    }

    pub fn stage(&self) -> ParseStage {
        self.progress.stage()
    }

    pub(crate) fn task_is_unusable(&self, error: &Error) -> bool {
        matches!(error, Error::JobFailed)
            // Web cancellation/deletion can remove the task instead of returning
            // a terminal status. Only task GETs qualify, never upload failures.
            || (matches!(self.progress.stage(), ParseStage::Parsing | ParseStage::Downloading)
                && matches!(error, Error::Http(reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE)))
            || (self.progress.stage() == ParseStage::Downloading
                && matches!(error, Error::Json | Error::Archive(_) | Error::EmptyResult | Error::Limit(_) | Error::Protocol(_) | Error::Io(_)))
    }
    pub(crate) fn cache_base(&self) -> &str {
        self.base_url.as_str()
    }
    /// Use a session-only OAuth access token. For automatic refresh use `new_with_auth`.
    pub fn new(base_url: impl AsRef<str>, access_token: impl AsRef<str>) -> Result<Self, Error> {
        let (base_url, loopback) = gateway_url(base_url.as_ref())?;
        let key = access_token.as_ref().trim();
        if key.starts_with("ak-") {
            return Err(Error::Configuration("API keys cannot access NanoDoc Web; sign in again using browser OAuth"));
        }
        if key == crate::OAUTH_SESSION_BEARER {
            return Err(Error::Configuration("desktop OAuth requires an authenticated client"));
        }
        if key.is_empty() || key.len() > 512 || key.bytes().any(|ch| !ch.is_ascii_graphic()) {
            return Err(Error::Configuration("supply a non-empty OAuth access token without whitespace"));
        }
        let mut authorization =
            header::HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| Error::Configuration("invalid OAuth access token"))?;
        authorization.set_sensitive(true);
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, authorization);
        let mut builder = Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(QUERY_TIMEOUT);
        if loopback {
            builder = builder.no_proxy();
        }
        Ok(Self { base_url, http: builder.build()?, auth: None, progress: ParseProgress::default() })
    }

    pub fn new_with_auth(base_url: impl AsRef<str>, auth: Arc<crate::NanoDocAuth>) -> Result<Self, Error> {
        if crate::canonical_base_url(base_url.as_ref())? != auth.base_url() {
            return Err(Error::Configuration("sign-in belongs to a different deployment"));
        }
        let (base_url, loopback) = gateway_url(base_url.as_ref())?;
        let mut builder =
            Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10)).timeout(QUERY_TIMEOUT);
        if loopback {
            builder = builder.no_proxy();
        }
        Ok(Self { base_url, http: builder.build()?, auth: Some(auth), progress: ParseProgress::default() })
    }

    /// Parse the exact document currently held by the reader, not a later disk revision.
    pub async fn parse_snapshot(&self, bytes: Arc<Vec<u8>>, filename: &str) -> Result<ParseResult, Error> {
        validate_upload_size(bytes.len())?;
        self.parse_snapshot_with_deadline(bytes, filename, JOB_TIMEOUT).await
    }

    async fn parse_snapshot_with_deadline(&self, bytes: Arc<Vec<u8>>, filename: &str, deadline: Duration) -> Result<ParseResult, Error> {
        let state = self.submit_job(bytes, filename).await?;
        // Upload has its own request budget; parsing/download starts after submission.
        tokio::time::timeout(deadline, self.finish_job(state)).await.map_err(|_| Error::Timeout)?
    }

    /// Submit once; callers can persist the returned ID before polling or downloading.
    pub async fn submit_snapshot(&self, bytes: Arc<Vec<u8>>, filename: &str) -> Result<ParseJob, Error> {
        validate_upload_size(bytes.len())?;
        self.submit_job(bytes, filename).await
    }

    async fn submit_job(&self, bytes: Arc<Vec<u8>>, filename: &str) -> Result<Job, Error> {
        self.progress.set(ParseStage::Uploading);
        // The name is metadata only; never send a local directory or a control character.
        let name = sanitize_filename(filename, "document.pdf");
        let length = bytes.len() as u64;
        let mut upload = None;
        for attempt in 0..2 {
            let body = reqwest::Body::from(bytes::Bytes::from_owner(Snapshot(bytes.clone())));
            let part = multipart::Part::stream_with_length(body, length).file_name(name.to_owned()).mime_str("application/pdf")?;
            // Upload only the file; block copying uses complete result elements.
            let form = multipart::Form::new().part("file", part);
            let request = self.authorized(self.http.post(self.endpoint("web/parse")?)).await?;
            let response = request.timeout(UPLOAD_TIMEOUT).multipart(form).send().await?;
            if response.status() == reqwest::StatusCode::UNAUTHORIZED
                && attempt == 0
                && let Some(auth) = &self.auth
            {
                auth.refresh(true).await?;
                continue;
            }
            upload = Some(response);
            break;
        }
        let upload = upload.ok_or(Error::Http(reqwest::StatusCode::UNAUTHORIZED))?;
        read_upload_job(upload).await
    }

    /// Resume an existing job without uploading another copy of the PDF.
    pub async fn resume_job(&self, job_id: &str) -> Result<ParseResult, Error> {
        if !valid_job_id(job_id) {
            return Err(Error::MissingJobId);
        }
        self.progress.set(ParseStage::Parsing);
        tokio::time::timeout(JOB_TIMEOUT, async {
            let response = self.get_authorized(self.endpoint(&format!("web/parse/{job_id}"))?, &[("wait_seconds", "1")], QUERY_TIMEOUT).await?;
            let state = read_job(response).await?;
            if state.job_id != job_id {
                return Err(Error::Protocol("poll response changed the job id"));
            }
            self.finish_job(state).await
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    async fn finish_job(&self, mut state: Job) -> Result<ParseResult, Error> {
        self.progress.set(ParseStage::Parsing);
        let job_id = state.job_id.clone();
        loop {
            match state.status.to_ascii_lowercase().as_str() {
                "completed" | "succeeded" | "success" => break,
                "failed" | "failure" | "cancelled" | "canceled" => return Err(Error::JobFailed),
                "pending" | "queued" | "processing" | "running" | "created" | "submitted" | "parsing" => {}
                _ => return Err(Error::Protocol("unrecognized job status")),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            let response = self.get_authorized(self.endpoint(&format!("web/parse/{job_id}"))?, &[("wait_seconds", "1")], QUERY_TIMEOUT).await?;
            state = read_job(response).await?;
            if state.job_id != job_id {
                return Err(Error::Protocol("poll response changed the job id"));
            }
        }
        self.progress.set(ParseStage::Downloading);
        let response = self.get_authorized(self.endpoint(&format!("web/parse/{job_id}/result"))?, &[], DOWNLOAD_TIMEOUT).await?;
        Self::read_archive(&read_response(response, MAX_ARCHIVE).await?)
    }

    pub(crate) async fn authorized(&self, request: RequestBuilder) -> Result<RequestBuilder, Error> {
        if let Some(auth) = &self.auth { Ok(request.bearer_auth(auth.access_token().await?)) } else { Ok(request) }
    }

    pub(crate) async fn get_authorized(&self, url: Url, query: &[(&str, &str)], timeout: Duration) -> Result<Response, Error> {
        for attempt in 0..2 {
            let request = self.authorized(self.http.get(url.clone())).await?;
            let response = request.timeout(timeout).query(query).send().await?;
            if response.status() == reqwest::StatusCode::UNAUTHORIZED
                && attempt == 0
                && let Some(auth) = &self.auth
            {
                auth.refresh(true).await?;
                continue;
            }
            return Ok(response);
        }
        Err(Error::Http(reqwest::StatusCode::UNAUTHORIZED))
    }

    pub(crate) fn endpoint(&self, relative: &str) -> Result<Url, Error> {
        self.base_url.join(relative).map_err(|_| Error::Configuration("invalid gateway endpoint"))
    }

    pub(crate) fn http(&self) -> &Client {
        &self.http
    }

    pub(crate) fn auth(&self) -> Option<&Arc<crate::NanoDocAuth>> {
        self.auth.as_ref()
    }

    pub fn parse_snapshot_blocking(&self, bytes: Arc<Vec<u8>>, filename: &str) -> Result<ParseResult, Error> {
        Self::block_on(self.parse_snapshot(bytes, filename))
    }

    pub fn submit_snapshot_blocking(&self, bytes: Arc<Vec<u8>>, filename: &str) -> Result<ParseJob, Error> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Runtime)?;
        runtime.block_on(self.submit_snapshot(bytes, filename))
    }

    pub fn complete_job_blocking(&self, job: ParseJob) -> Result<ParseResult, Error> {
        Self::block_on(async { tokio::time::timeout(JOB_TIMEOUT, self.finish_job(job)).await.map_err(|_| Error::Timeout)? })
    }

    pub fn resume_job_blocking(&self, job_id: &str) -> Result<ParseResult, Error> {
        Self::block_on(self.resume_job(job_id))
    }

    fn block_on(future: impl std::future::Future<Output = Result<ParseResult, Error>>) -> Result<ParseResult, Error> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Runtime)?;
        runtime.block_on(future)
    }

    fn read_archive(bytes: &[u8]) -> Result<ParseResult, Error> {
        Self::read_archive_with_limits(bytes, MAX_RESULT_JSON, MAX_MARKDOWN, MAX_UNCOMPRESSED)
    }

    fn read_archive_with_limits(bytes: &[u8], max_json: usize, max_markdown: usize, max_total: u64) -> Result<ParseResult, Error> {
        if bytes.len() > MAX_ARCHIVE {
            return Err(Error::Limit("ZIP download exceeds 32 MiB"));
        }
        check_directory_budget(bytes)?;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        if archive.len() > MAX_ENTRIES {
            return Err(Error::Limit("ZIP contains too many entries"));
        }
        let mut markdown = String::new();
        let mut result_json = None;
        let mut total = 0u64;
        let mut names = std::collections::HashSet::new();
        for index in 0..archive.len() {
            let mut file = archive.by_index(index)?;
            let name = file.name()?.into_owned();
            let kind = file.unix_mode().unwrap_or(0) & 0o170000;
            if name.len() > 1024
                || file.enclosed_name().is_none()
                || name.contains(['\\', ':'])
                || name.chars().any(char::is_control)
                || name.trim_end_matches('/').split('/').any(|part| matches!(part, "" | "." | ".."))
                || file.is_symlink()
                || !matches!(kind, 0 | 0o100000 | 0o040000)
                || !names.insert(name.clone())
            {
                return Err(Error::Protocol("ZIP contains an unsafe path, type or duplicate entry"));
            }
            total = total.checked_add(file.size()).ok_or(Error::Limit("ZIP size overflow"))?;
            if total > max_total {
                return Err(Error::Limit("ZIP expands beyond the uncompressed budget"));
            }
            if file.is_dir() {
                continue;
            }
            let is_json = name.rsplit('/').next() == Some("result.json");
            let is_markdown = name.ends_with(".md");
            if !is_json && !is_markdown {
                continue;
            }
            if is_json && result_json.is_some() {
                return Err(Error::Protocol("ZIP contains multiple result.json payloads"));
            }
            let limit = if is_json { max_json } else { max_markdown.saturating_sub(markdown.len()) };
            if file.size() > limit as u64 {
                return Err(Error::Limit("result payload exceeds its byte budget"));
            }
            let mut content = Vec::new();
            (&mut file).take(limit as u64 + 1).read_to_end(&mut content)?;
            if content.len() > limit {
                return Err(Error::Limit("result payload exceeds its byte budget"));
            }
            if is_json {
                result_json = Some(serde_json::from_slice(&content)?);
            } else {
                let content = std::str::from_utf8(&content).map_err(|_| Error::Protocol("markdown must be UTF-8"))?;
                markdown.push_str(content);
            }
        }
        if markdown.is_empty() && result_json.is_none() {
            return Err(Error::EmptyResult);
        }
        Ok(ParseResult { markdown, result_json })
    }
}

pub(crate) async fn read_json<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    Ok(serde_json::from_slice(&read_response(response, MAX_JOB_JSON).await?)?)
}

async fn read_job(response: Response) -> Result<Job, Error> {
    read_json(response).await
}

#[derive(Deserialize)]
struct UploadErrorCode {
    error: Option<UploadErrorDetail>,
    error_code: Option<String>,
    code: Option<String>,
}

#[derive(Deserialize)]
struct UploadErrorDetail {
    code: Option<String>,
}

pub(crate) async fn read_upload_json<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    let status = response.status();
    if status.is_success() {
        return Ok(serde_json::from_slice(&read_body(response, MAX_JOB_JSON).await?)?);
    }
    Err(classify_upload_http_error(status, response).await)
}

async fn read_upload_job(response: Response) -> Result<Job, Error> {
    read_upload_json(response).await
}

async fn classify_upload_http_error(status: reqwest::StatusCode, response: Response) -> Error {
    if !matches!(status, reqwest::StatusCode::BAD_REQUEST | reqwest::StatusCode::TOO_MANY_REQUESTS) {
        return Error::Http(status);
    }
    let Ok(bytes) = read_body(response, MAX_ERROR_JSON).await else {
        return Error::Http(status);
    };
    let Ok(envelope) = serde_json::from_slice::<UploadErrorCode>(&bytes) else {
        return Error::Http(status);
    };
    let code = envelope.error.and_then(|detail| detail.code).or(envelope.error_code).or(envelope.code);
    // Only allowlisted error codes map to typed variants; raw server messages are never surfaced.
    match (status, code.as_deref()) {
        (reqwest::StatusCode::BAD_REQUEST, Some("ENCRYPTED_DOCUMENT")) => Error::EncryptedDocument,
        (reqwest::StatusCode::BAD_REQUEST, Some("INVALID_REQUEST")) => Error::InvalidDocument,
        (reqwest::StatusCode::TOO_MANY_REQUESTS, Some("RATE_LIMITED")) => Error::RateLimited,
        _ => Error::Http(status),
    }
}

pub(crate) async fn read_response(response: Response, limit: usize) -> Result<Vec<u8>, Error> {
    if !response.status().is_success() {
        return Err(Error::Http(response.status()));
    }
    read_body(response, limit).await
}

pub(crate) async fn read_body(mut response: Response, limit: usize) -> Result<Vec<u8>, Error> {
    if response.content_length().is_some_and(|length| length > limit as u64) {
        return Err(Error::Limit("HTTP response exceeds its byte budget"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(Error::Limit("HTTP response exceeds its byte budget"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Bound central-directory allocation before the ZIP library parses it. Small result
/// packages need neither ZIP64 nor multi-volume archives; reject both, including markers.
fn check_directory_budget(bytes: &[u8]) -> Result<(), Error> {
    let start = bytes.len().saturating_sub(65_557);
    let tail = bytes.get(start..).ok_or(Error::Protocol("invalid ZIP footer"))?;
    let offset = tail.windows(4).rposition(|part| part == b"PK\x05\x06").ok_or(Error::Protocol("missing ZIP footer"))?;
    let footer = tail.get(offset..).ok_or(Error::Protocol("invalid ZIP footer"))?;
    let word = |offset: usize| read_u16(footer, offset);
    let entries = word(10)?;
    if word(4)? != 0 || word(6)? != 0 || word(8)? != entries || entries == u16::MAX || entries as usize > MAX_ENTRIES {
        return Err(Error::Limit("ZIP entry count or volume format is not supported"));
    }
    let footer_position = start.saturating_add(offset);
    if footer.len() != 22usize.saturating_add(word(20)? as usize)
        || bytes.get(footer_position.saturating_sub(20)..footer_position.saturating_sub(16)) == Some(b"PK\x06\x07")
    {
        return Err(Error::Protocol("invalid or ZIP64 footer"));
    }
    let directory_size = read_u32(footer, 12)? as usize;
    let directory_offset = read_u32(footer, 16)? as usize;
    let directory_end = directory_offset.checked_add(directory_size).ok_or(Error::Limit("ZIP directory offset overflow"))?;
    if directory_end != footer_position {
        return Err(Error::Protocol("invalid ZIP directory extent"));
    }
    let mut directory = bytes.get(directory_offset..directory_end).ok_or(Error::Protocol("invalid ZIP directory"))?;
    for _ in 0..entries {
        if directory.get(..4) != Some(b"PK\x01\x02") {
            return Err(Error::Protocol("invalid ZIP directory entry"));
        }
        let length = 46usize + read_u16(directory, 28)? as usize + read_u16(directory, 30)? as usize + read_u16(directory, 32)? as usize;
        directory = directory.get(length..).ok_or(Error::Protocol("truncated ZIP directory entry"))?;
    }
    if !directory.is_empty() {
        return Err(Error::Protocol("ZIP entry count differs from directory"));
    }
    Ok(())
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, Error> {
    let end = offset.checked_add(2).ok_or(Error::Protocol("ZIP offset overflow"))?;
    let value = bytes.get(offset..end).and_then(|bytes| <[u8; 2]>::try_from(bytes).ok()).ok_or(Error::Protocol("truncated ZIP field"))?;
    Ok(u16::from_le_bytes(value))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    let end = offset.checked_add(4).ok_or(Error::Protocol("ZIP offset overflow"))?;
    let value = bytes.get(offset..end).and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()).ok_or(Error::Protocol("truncated ZIP field"))?;
    Ok(u32::from_le_bytes(value))
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod archive_tests;

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
