//! NanoDoc cloud PDF comparison HTTP client (`/web/diff`).

use crate::client::{
    DOWNLOAD_TIMEOUT, JOB_TIMEOUT, MAX_RESULT_JSON, QUERY_TIMEOUT, Snapshot, UPLOAD_TIMEOUT, deserialize_job_id, read_json, read_response,
    read_upload_json, sanitize_filename, valid_job_id, validate_upload_size,
};
use crate::{Error, NanoDocClient, NanoDocDiffData, ParseErrorKind};
use reqwest::{StatusCode, multipart};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

/// Observable progress stages for a NanoDoc cloud comparison task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DiffStage {
    Preparing = 0,
    Uploading = 1,
    Parsing = 2,
    Diffing = 3,
    Downloading = 4,
}

/// Non-blocking stage snapshot shared between a diff worker and the UI.
#[derive(Clone, Default)]
pub struct DiffProgress(Arc<AtomicU8>);

impl DiffProgress {
    /// Construct a progress handle initialized at `stage` (useful for tests).
    pub fn with_stage(stage: DiffStage) -> Self {
        Self(Arc::new(AtomicU8::new(stage as u8)))
    }

    pub fn stage(&self) -> DiffStage {
        match self.0.load(Ordering::Relaxed) {
            1 => DiffStage::Uploading,
            2 => DiffStage::Parsing,
            3 => DiffStage::Diffing,
            4 => DiffStage::Downloading,
            _ => DiffStage::Preparing,
        }
    }

    pub(crate) fn set(&self, stage: DiffStage) {
        self.0.store(stage as u8, Ordering::Relaxed);
    }
}

/// Structured diff failure preserving stage and error classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffError {
    pub stage: DiffStage,
    pub kind: ParseErrorKind,
    pub message: String,
}

impl DiffError {
    pub fn from_client(stage: DiffStage, error: &Error, message: impl Into<String>) -> Self {
        let parse = crate::ParseError::from_client(crate::ParseStage::Preparing, error, message);
        Self { stage, kind: parse.kind, message: parse.message }
    }

    pub fn cache(message: impl Into<String>) -> Self {
        Self { stage: DiffStage::Preparing, kind: ParseErrorKind::Cache, message: message.into() }
    }
}

impl std::fmt::Display for DiffError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for DiffError {}

fn deserialize_opt_job_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(value) = value else { return Ok(None) };
    match value {
        serde_json::Value::Null => Ok(None),
        other => deserialize_job_id(other).map(Some).map_err(serde::de::Error::custom),
    }
}

/// Initial response from `POST /web/diff`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiffJob {
    #[serde(deserialize_with = "deserialize_job_id")]
    pub job_id: String,
    pub status: String,
    #[serde(default, deserialize_with = "deserialize_opt_job_id")]
    pub left_job_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_job_id")]
    pub right_job_id: Option<String>,
}

/// Per-source parse status returned inside [`DiffJobStatus`].
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiffSideStatus {
    #[serde(default, deserialize_with = "deserialize_opt_job_id")]
    pub job_id: Option<String>,
    pub status: String,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub page_count: Option<i64>,
    #[serde(default)]
    pub file_name: String,
}

/// Downloaded comparison result alongside per-side OCR deskew rotations (`page_info.rotation`),
/// keyed by 0-based page index.
#[derive(Clone, Debug, Default)]
pub struct DiffDownload {
    pub data: NanoDocDiffData,
    pub left_rotations: std::collections::BTreeMap<usize, f32>,
    pub right_rotations: std::collections::BTreeMap<usize, f32>,
}

/// Status response from `GET /web/diff/{job_id}`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiffJobStatus {
    #[serde(deserialize_with = "deserialize_job_id")]
    pub job_id: String,
    pub status: String,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_job_id")]
    pub left_job_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_job_id")]
    pub right_job_id: Option<String>,
    #[serde(default)]
    pub left: Option<DiffSideStatus>,
    #[serde(default)]
    pub right: Option<DiffSideStatus>,
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), Error> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// Abort pending HTTP promptly (including mid-upload `send().await`) when `cancel` is set.
async fn cancellable<T>(cancel: Option<&AtomicBool>, future: impl std::future::Future<Output = Result<T, Error>>) -> Result<T, Error> {
    let mut future = std::pin::pin!(future);
    loop {
        check_cancelled(cancel)?;
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(50), &mut future).await {
            check_cancelled(cancel)?;
            return result;
        }
    }
}

fn classify_failed_diff(status: &DiffJobStatus) -> Error {
    let codes = [
        status.error_code.as_deref(),
        status.left.as_ref().and_then(|side| side.error_code.as_deref()),
        status.right.as_ref().and_then(|side| side.error_code.as_deref()),
    ];
    for code in codes.into_iter().flatten() {
        match code {
            "ENCRYPTED_DOCUMENT" => return Error::EncryptedDocument,
            "INVALID_REQUEST" | "INVALID_DOCUMENT" => return Error::InvalidDocument,
            "RATE_LIMITED" => return Error::RateLimited,
            _ => {}
        }
    }
    Error::JobFailed
}

async fn sleep_with_cancel(duration: Duration, cancel: Option<&AtomicBool>) -> Result<(), Error> {
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        check_cancelled(cancel)?;
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Ok(());
        }
        let step = (deadline - now).min(Duration::from_millis(100));
        tokio::time::sleep(step).await;
    }
}

const MAX_POLL_TRANSIENT_RETRIES: usize = 5;
const MAX_DOWNLOAD_TRANSIENT_RETRIES: usize = 3;

fn is_transient_diff_error(error: &Error) -> bool {
    match error {
        Error::Request(_) | Error::Timeout => true,
        Error::Http(status) => status.is_server_error() || matches!(*status, StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS),
        _ => false,
    }
}

fn transient_retry_delay(attempt: usize) -> Duration {
    Duration::from_secs(1u64.checked_shl(attempt.min(4) as u32).unwrap_or(16).min(10))
}

impl NanoDocClient {
    async fn poll_diff_resilient(&self, job_id: &str, cancel: Option<&AtomicBool>) -> Result<DiffJobStatus, Error> {
        let mut attempt = 0usize;
        loop {
            match cancellable(cancel, self.poll_diff(job_id, 1)).await {
                Ok(status) => return Ok(status),
                Err(error) if is_transient_diff_error(&error) && attempt < MAX_POLL_TRANSIENT_RETRIES => {
                    sleep_with_cancel(transient_retry_delay(attempt), cancel).await?;
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    async fn download_diff_result_resilient(&self, job_id: &str, cancel: Option<&AtomicBool>) -> Result<NanoDocDiffData, Error> {
        let mut attempt = 0usize;
        loop {
            match cancellable(cancel, self.download_diff_result(job_id)).await {
                Ok(data) => return Ok(data),
                Err(error) if is_transient_diff_error(&error) && attempt < MAX_DOWNLOAD_TRANSIENT_RETRIES => {
                    sleep_with_cancel(transient_retry_delay(attempt), cancel).await?;
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub(crate) async fn submit_diff_with_progress(
        &self,
        left_bytes: Arc<Vec<u8>>,
        left_name: &str,
        right_bytes: Arc<Vec<u8>>,
        right_name: &str,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<DiffJob, Error> {
        validate_upload_size(left_bytes.len())?;
        validate_upload_size(right_bytes.len())?;
        check_cancelled(cancel)?;
        progress.set(DiffStage::Uploading);

        let left_clean = sanitize_filename(left_name, "left.pdf");
        let right_clean = sanitize_filename(right_name, "right.pdf");
        let left_len = left_bytes.len() as u64;
        let right_len = right_bytes.len() as u64;
        let timeout = UPLOAD_TIMEOUT.saturating_mul(2);

        cancellable(cancel, async {
            let mut upload = None;
            for attempt in 0..2 {
                check_cancelled(cancel)?;
                let left_body = reqwest::Body::from(bytes::Bytes::from_owner(Snapshot(left_bytes.clone())));
                let right_body = reqwest::Body::from(bytes::Bytes::from_owner(Snapshot(right_bytes.clone())));
                let left_part =
                    multipart::Part::stream_with_length(left_body, left_len).file_name(left_clean.to_owned()).mime_str("application/pdf")?;
                let right_part =
                    multipart::Part::stream_with_length(right_body, right_len).file_name(right_clean.to_owned()).mime_str("application/pdf")?;
                let form = multipart::Form::new().part("left", left_part).part("right", right_part);
                let request = self.authorized(self.http().post(self.endpoint("web/diff")?)).await?;
                let response = request.timeout(timeout).multipart(form).send().await?;
                if response.status() == StatusCode::UNAUTHORIZED
                    && attempt == 0
                    && let Some(auth) = self.auth()
                {
                    auth.refresh(true).await?;
                    continue;
                }
                upload = Some(response);
                break;
            }
            let upload = upload.ok_or(Error::Http(StatusCode::UNAUTHORIZED))?;
            read_upload_json(upload).await
        })
        .await
    }

    /// Poll a comparison job status once (`GET /web/diff/{job_id}?wait_seconds=...`).
    pub async fn poll_diff(&self, job_id: &str, wait_seconds: u32) -> Result<DiffJobStatus, Error> {
        if !valid_job_id(job_id) {
            return Err(Error::MissingJobId);
        }
        let wait = wait_seconds.to_string();
        let response = self.get_authorized(self.endpoint(&format!("web/diff/{job_id}"))?, &[("wait_seconds", &wait)], QUERY_TIMEOUT).await?;
        let status: DiffJobStatus = read_json(response).await?;
        if status.job_id != job_id {
            return Err(Error::Protocol("poll response changed the job id"));
        }
        Ok(status)
    }

    /// Download raw `diff_result.json` once the diff job is completed (`GET /web/diff/{job_id}/result`).
    pub async fn download_diff_result(&self, job_id: &str) -> Result<NanoDocDiffData, Error> {
        if !valid_job_id(job_id) {
            return Err(Error::MissingJobId);
        }
        let response = self.get_authorized(self.endpoint(&format!("web/diff/{job_id}/result"))?, &[], DOWNLOAD_TIMEOUT).await?;
        let bytes = read_response(response, MAX_RESULT_JSON).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Best-effort fetch of per-page OCR deskew rotations (`page_info.rotation`) from `GET /web/parse/{job_id}/preview`.
    pub async fn download_parse_preview_rotations(&self, parse_job_id: &str) -> std::collections::BTreeMap<usize, f32> {
        if !valid_job_id(parse_job_id) {
            return std::collections::BTreeMap::new();
        }
        let Ok(url) = self.endpoint(&format!("web/parse/{parse_job_id}/preview")) else {
            return std::collections::BTreeMap::new();
        };
        let Ok(response) = self.get_authorized(url, &[], QUERY_TIMEOUT).await else {
            return std::collections::BTreeMap::new();
        };
        let Ok(bytes) = read_response(response, MAX_RESULT_JSON).await else {
            return std::collections::BTreeMap::new();
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return std::collections::BTreeMap::new();
        };
        crate::selection::parse_page_rotations(&value).unwrap_or_default()
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_diff_job_with_sides(
        &self,
        job_id: &str,
        initial_status: &str,
        initial_left_job_id: Option<&str>,
        initial_right_job_id: Option<&str>,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<DiffDownload, Error> {
        let mut status_text = initial_status.to_owned();
        let mut failed_detail: Option<DiffJobStatus> = None;
        loop {
            check_cancelled(cancel)?;
            match status_text.to_ascii_lowercase().as_str() {
                "completed" | "succeeded" | "success" => break,
                "failed" | "failure" | "cancelled" | "canceled" => {
                    return Err(failed_detail.as_ref().map_or(Error::JobFailed, classify_failed_diff));
                }
                "awaiting_upload" | "queued" | "pending" | "parsing" => {
                    progress.set(DiffStage::Parsing);
                }
                "diff_queued" | "diff_processing" | "processing" | "running" | "created" | "submitted" => {
                    progress.set(DiffStage::Diffing);
                }
                _ => return Err(Error::Protocol("unrecognized diff job status")),
            }
            sleep_with_cancel(Duration::from_secs(1), cancel).await?;
            let polled = self.poll_diff_resilient(job_id, cancel).await?;
            status_text = polled.status.clone();
            failed_detail = Some(polled);
        }
        check_cancelled(cancel)?;
        progress.set(DiffStage::Downloading);
        let data = self.download_diff_result_resilient(job_id, cancel).await?;
        let left_job = failed_detail
            .as_ref()
            .and_then(|s| s.left.as_ref().and_then(|side| side.job_id.as_deref()).or(s.left_job_id.as_deref()))
            .or(initial_left_job_id);
        let right_job = failed_detail
            .as_ref()
            .and_then(|s| s.right.as_ref().and_then(|side| side.job_id.as_deref()).or(s.right_job_id.as_deref()))
            .or(initial_right_job_id);
        let left_rotations = match left_job {
            Some(id) => cancellable(cancel, async { Ok(self.download_parse_preview_rotations(id).await) }).await?,
            None => std::collections::BTreeMap::new(),
        };
        let right_rotations = match right_job {
            Some(id) => cancellable(cancel, async { Ok(self.download_parse_preview_rotations(id).await) }).await?,
            None => std::collections::BTreeMap::new(),
        };
        Ok(DiffDownload { data, left_rotations, right_rotations })
    }

    /// Resume polling and downloading an existing diff job alongside per-page OCR deskew rotations.
    pub async fn resume_diff_detailed(&self, job_id: &str, progress: &DiffProgress, cancel: Option<&AtomicBool>) -> Result<DiffDownload, Error> {
        if !valid_job_id(job_id) {
            return Err(Error::MissingJobId);
        }
        check_cancelled(cancel)?;
        progress.set(DiffStage::Parsing);
        tokio::time::timeout(JOB_TIMEOUT, async {
            let status = self.poll_diff_resilient(job_id, cancel).await?;
            let left_job = status.left.as_ref().and_then(|s| s.job_id.as_deref()).or(status.left_job_id.as_deref());
            let right_job = status.right.as_ref().and_then(|s| s.job_id.as_deref()).or(status.right_job_id.as_deref());
            self.finish_diff_job_with_sides(job_id, &status.status, left_job, right_job, progress, cancel).await
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    /// Full upload, polling, and result download workflow including per-page OCR deskew rotations.
    pub async fn compare_snapshots_detailed(
        &self,
        left_bytes: Arc<Vec<u8>>,
        left_name: &str,
        right_bytes: Arc<Vec<u8>>,
        right_name: &str,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<DiffDownload, Error> {
        let job = self.submit_diff_with_progress(left_bytes, left_name, right_bytes, right_name, progress, cancel).await?;
        tokio::time::timeout(
            JOB_TIMEOUT,
            self.finish_diff_job_with_sides(&job.job_id, &job.status, job.left_job_id.as_deref(), job.right_job_id.as_deref(), progress, cancel),
        )
        .await
        .map_err(|_| Error::Timeout)?
    }

    pub fn submit_diff_blocking(
        &self,
        left_bytes: Arc<Vec<u8>>,
        left_name: &str,
        right_bytes: Arc<Vec<u8>>,
        right_name: &str,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<DiffJob, Error> {
        block_on_diff(self.submit_diff_with_progress(left_bytes, left_name, right_bytes, right_name, progress, cancel))
    }

    pub fn complete_diff_job_detailed_blocking(
        &self,
        job: &DiffJob,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<DiffDownload, Error> {
        block_on_diff(async {
            tokio::time::timeout(
                JOB_TIMEOUT,
                self.finish_diff_job_with_sides(&job.job_id, &job.status, job.left_job_id.as_deref(), job.right_job_id.as_deref(), progress, cancel),
            )
            .await
            .map_err(|_| Error::Timeout)?
        })
    }

    pub fn resume_diff_detailed_blocking(&self, job_id: &str, progress: &DiffProgress, cancel: Option<&AtomicBool>) -> Result<DiffDownload, Error> {
        block_on_diff(self.resume_diff_detailed(job_id, progress, cancel))
    }

    pub fn compare_snapshots_detailed_blocking(
        &self,
        left_bytes: Arc<Vec<u8>>,
        left_name: &str,
        right_bytes: Arc<Vec<u8>>,
        right_name: &str,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<DiffDownload, Error> {
        block_on_diff(self.compare_snapshots_detailed(left_bytes, left_name, right_bytes, right_name, progress, cancel))
    }

    pub(crate) fn diff_task_is_unusable(stage: DiffStage, error: &Error) -> bool {
        matches!(error, Error::JobFailed | Error::EncryptedDocument | Error::InvalidDocument)
            || (matches!(stage, DiffStage::Parsing | DiffStage::Diffing | DiffStage::Downloading)
                && matches!(error, Error::Http(StatusCode::NOT_FOUND | StatusCode::GONE)))
            || (stage == DiffStage::Downloading
                && matches!(error, Error::Json | Error::EmptyResult | Error::Limit(_) | Error::Protocol(_) | Error::Io(_)))
    }
}

fn block_on_diff<T>(future: impl std::future::Future<Output = Result<T, Error>>) -> Result<T, Error> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Runtime)?;
    runtime.block_on(future)
}
