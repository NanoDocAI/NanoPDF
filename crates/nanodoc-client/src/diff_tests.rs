use super::*;
use crate::{DiffCache, DiffProgress, DiffStage, NanoDocCache, ParseErrorKind};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let name: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = std::env::temp_dir().join(format!("nanodoc-diff-cache-{name}"));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn diff_payload() -> serde_json::Value {
    serde_json::json!({
        "diffs": [{
            "id": 0,
            "main_type": "chars_replace",
            "sub_type": [],
            "left": [{
                "page": 0,
                "location": [10.0, 20.0, 100.0, 40.0],
                "source_text": "old text",
                "ranges": [{"start": 0, "end": 3, "text": "old"}]
            }],
            "right": [{
                "page": 0,
                "location": [10.0, 20.0, 100.0, 40.0],
                "source_text": "new text",
                "ranges": [{"start": 0, "end": 3, "text": "new"}]
            }]
        }]
    })
}

#[test]
fn diff_round_trip_uploads_left_and_right_polls_stages_and_downloads_json() {
    let server = Server::new(vec![
        json(serde_json::json!({"job_id": 42, "status": "parsing", "left_job_id": 101, "right_job_id": 102})),
        json(serde_json::json!({"job_id": 42, "status": "diff_processing"})),
        json(serde_json::json!({"job_id": 42, "status": "completed"})),
        json(diff_payload()),
    ]);
    let left = Arc::new(b"%PDF-1.7\nleft snapshot\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nright snapshot\n%%EOF".to_vec());
    let progress = DiffProgress::default();
    let result = server
        .client()
        .compare_snapshots_detailed_blocking(left.clone(), "/secret/dir/old.pdf", right.clone(), "C:\\hidden\\new.pdf", &progress, None)
        .unwrap()
        .data;
    assert_eq!(progress.stage(), DiffStage::Downloading);
    assert_eq!(result.diffs.len(), 1);
    assert_eq!(result.diffs[0].main_type, "chars_replace");

    let upload = server.requests.recv().unwrap();
    let upload_text = String::from_utf8_lossy(&upload);
    assert!(upload_text.starts_with("POST /nanodoc/web/diff HTTP/1.1"));
    assert!(upload_text.contains(&format!("authorization: Bearer {TEST_KEY}")));
    assert!(upload_text.contains("name=\"left\"; filename=\"old.pdf\""));
    assert!(upload_text.contains("name=\"right\"; filename=\"new.pdf\""));
    assert!(!upload_text.contains("/secret/"));
    assert!(!upload_text.contains("hidden"));
    assert!(upload.windows(left.len()).any(|bytes| bytes == left.as_slice()));
    assert!(upload.windows(right.len()).any(|bytes| bytes == right.as_slice()));

    let poll1 = String::from_utf8_lossy(&server.requests.recv().unwrap()).into_owned();
    assert!(poll1.starts_with("GET /nanodoc/web/diff/42?wait_seconds=1 "));
    let poll2 = String::from_utf8_lossy(&server.requests.recv().unwrap()).into_owned();
    assert!(poll2.starts_with("GET /nanodoc/web/diff/42?wait_seconds=1 "));
    let download = String::from_utf8_lossy(&server.requests.recv().unwrap()).into_owned();
    assert!(download.starts_with("GET /nanodoc/web/diff/42/result "));
}

#[test]
fn diff_error_codes_and_cancellation_keep_receipt_for_resume() {
    let dir = TempDir::new();
    let cache = DiffCache::persistent(dir.0.join("diff"));
    let parse_cache = NanoDocCache::persistent(dir.0.clone());

    let left = Arc::new(b"%PDF-1.7\nleft-a\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nright-b\n%%EOF".to_vec());

    // First attempt: uploaded, cancelled during polling -> keeps job receipt, does not re-upload on resume.
    let cancel = Arc::new(AtomicBool::new(false));
    let server = Server::new(vec![
        json(serde_json::json!({"job_id": 88, "status": "parsing"})),
        json(serde_json::json!({"job_id": 88, "status": "completed"})),
        json(diff_payload()),
    ]);
    let client = server.client();
    let progress = DiffProgress::default();
    let cancel_thread = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        })
    };
    let err = cache
        .compare_detailed(&client, left.clone(), "left.pdf", right.clone(), "right.pdf", "acct-1", false, &progress, Some(&cancel))
        .err()
        .unwrap();
    cancel_thread.join().unwrap();
    assert_eq!(err.kind, ParseErrorKind::Cancelled);

    // Ensure NanoDocCache sweep in parent dir does not interfere with diff/ subdir.
    let _ = parse_cache.status().unwrap();

    // Second attempt without cancel resumes job 88 directly without POSTing again.
    let resumed = cache.compare_detailed(&client, left.clone(), "left.pdf", right.clone(), "right.pdf", "acct-1", false, &progress, None).unwrap();
    assert_eq!(resumed.source, "resumed");
    assert_eq!(resumed.data.diffs.len(), 1);

    // Third attempt hits disk cache directly.
    let cached = cache.compare_detailed(&client, left.clone(), "left.pdf", right.clone(), "right.pdf", "acct-1", false, &progress, None).unwrap();
    assert_eq!(cached.source, "cache");

    // Reversed pair must miss cache because order (old vs new) matters.
    let reverse_server = Server::new(vec![json(serde_json::json!({"job_id": 89, "status": "completed"})), json(diff_payload())]);
    let reversed = cache.compare_detailed(&reverse_server.client(), right, "right.pdf", left, "left.pdf", "acct-1", false, &progress, None).unwrap();
    assert_eq!(reversed.source, "uploaded");
}

#[test]
fn diff_upload_and_side_error_codes_are_classified() {
    let server = Server::new(vec![
        response(
            "400 Bad Request",
            "Content-Type: application/json\r\n",
            serde_json::json!({"error":{"code":"ENCRYPTED_DOCUMENT","message":TEST_KEY}}).to_string().as_bytes(),
        ),
        json(serde_json::json!({"job_id": 91, "status": "diff_processing"})),
        json(serde_json::json!({
            "job_id": 91,
            "status": "failed",
            "left": {"status": "failed", "error_code": "INVALID_REQUEST", "file_name": "left.pdf"}
        })),
    ]);
    let left = Arc::new(b"%PDF-1.7\na\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nb\n%%EOF".to_vec());
    let progress = DiffProgress::default();

    let err1 = server.client().compare_snapshots_detailed_blocking(left.clone(), "a.pdf", right.clone(), "b.pdf", &progress, None).unwrap_err();
    assert!(matches!(err1, Error::EncryptedDocument));
    assert!(!err1.to_string().contains(TEST_KEY));

    let err2 = server.client().compare_snapshots_detailed_blocking(left, "a.pdf", right, "b.pdf", &progress, None).unwrap_err();
    assert!(matches!(err2, Error::InvalidDocument));
}

#[test]
fn diff_cache_fetches_and_persists_side_page_rotations() {
    let dir = TempDir::new();
    let cache = DiffCache::persistent(dir.0.join("diff"));
    let left = Arc::new(b"%PDF-1.7\nrot-left\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nrot-right\n%%EOF".to_vec());

    let server = Server::new(vec![
        json(serde_json::json!({"job_id": 95, "status": "completed", "left_job_id": 201, "right_job_id": 202})),
        json(diff_payload()),
        json(serde_json::json!({"page_info": {"1": {"rotation": 90}}})),
        json(serde_json::json!({"page_info": {"1": {"rotation": 270}}})),
    ]);
    let progress = DiffProgress::default();
    let uploaded =
        cache.compare_detailed(&server.client(), left.clone(), "left.pdf", right.clone(), "right.pdf", "acct-rot", false, &progress, None).unwrap();
    assert_eq!(uploaded.source, "uploaded");
    assert_eq!(uploaded.left_rotations.get(&0), Some(&90.0));
    assert_eq!(uploaded.right_rotations.get(&0), Some(&270.0));

    let cached = cache.compare_detailed(&server.client(), left, "left.pdf", right, "right.pdf", "acct-rot", false, &progress, None).unwrap();
    assert_eq!(cached.source, "cache");
    assert_eq!(cached.left_rotations.get(&0), Some(&90.0));
    assert_eq!(cached.right_rotations.get(&0), Some(&270.0));
}

#[test]
fn cancelling_during_diff_upload_aborts_http_request_and_skips_receipt() {
    let dir = TempDir::new();
    let cache = DiffCache::persistent(dir.0.join("diff"));
    let left = Arc::new(b"%PDF-1.7\nleft-upload-cancel\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nright-upload-cancel\n%%EOF".to_vec());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (closed_tx, closed_rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        let _ = started_tx.send(());
        loop {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => {
                    let _ = closed_tx.send(());
                    break;
                }
                Ok(_) => {}
            }
        }
    });

    let client = NanoDocClient::new(format!("http://{addr}/nanodoc"), TEST_KEY).unwrap();
    let progress = Arc::new(DiffProgress::default());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker_progress = Arc::clone(&progress);
    let worker_cancel = Arc::clone(&cancel);
    let started_at = std::time::Instant::now();
    let worker = std::thread::spawn(move || {
        cache.compare_detailed(&client, left, "left.pdf", right, "right.pdf", "acct-upload-cancel", false, &worker_progress, Some(&worker_cancel))
    });

    started_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(progress.stage(), DiffStage::Uploading);
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);

    let result = worker.join().unwrap();
    let Err(err) = result else {
        panic!("expected cancelled upload to fail");
    };
    assert_eq!(err.kind, ParseErrorKind::Cancelled);
    assert!(started_at.elapsed() < std::time::Duration::from_secs(2), "upload cancel waited too long: {:?}", started_at.elapsed());

    closed_rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    server.join().unwrap();

    if let Ok(entries) = std::fs::read_dir(dir.0.join("diff")) {
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|s| s.to_str());
            assert!(!matches!(ext, Some("job" | "json")), "cancelled upload left cache artifact: {}", path.display());
        }
    }
}

#[test]
fn poll_and_download_recover_from_transient_gateway_errors_without_reuploading() {
    let dir = TempDir::new();
    let cache = DiffCache::persistent(dir.0.join("diff"));
    let left = Arc::new(b"%PDF-1.7\nleft-retry\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nright-retry\n%%EOF".to_vec());
    let server = Server::new(vec![
        json(serde_json::json!({"job_id": 61, "status": "parsing"})),
        response("504 Gateway Timeout", "", b""),
        response("502 Bad Gateway", "", b""),
        json(serde_json::json!({"job_id": 61, "status": "completed"})),
        response("503 Service Unavailable", "", b""),
        json(diff_payload()),
    ]);
    let progress = DiffProgress::default();
    let result = cache.compare_detailed(&server.client(), left, "left.pdf", right, "right.pdf", "acct-retry", false, &progress, None).unwrap();
    assert_eq!(result.source, "uploaded");
    assert_eq!(result.data.diffs.len(), 1);
    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(requests.iter().filter(|r| r.starts_with(b"POST ")).count(), 1);
}

#[test]
fn force_recompare_always_uploads_new_job_while_non_force_resumes_receipt() {
    let dir = TempDir::new();
    let cache = DiffCache::persistent(dir.0.join("diff"));
    let left = Arc::new(b"%PDF-1.7\nleft-recompare\n%%EOF".to_vec());
    let right = Arc::new(b"%PDF-1.7\nright-recompare\n%%EOF".to_vec());
    let cancel = Arc::new(AtomicBool::new(false));
    let server = Server::new(vec![
        json(serde_json::json!({"job_id": 62, "status": "parsing"})),
        json(serde_json::json!({"job_id": 63, "status": "completed"})),
        json(diff_payload()),
    ]);
    let client = server.client();
    let progress = DiffProgress::default();
    let cancel_thread = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        })
    };
    let err = cache
        .compare_detailed(&client, left.clone(), "left.pdf", right.clone(), "right.pdf", "acct-recompare", false, &progress, Some(&cancel))
        .err()
        .unwrap();
    cancel_thread.join().unwrap();
    assert_eq!(err.kind, ParseErrorKind::Cancelled);

    // Explicit `force = true` (normal Recompare after cancel/eviction) discards the receipt and uploads fresh.
    let refreshed = cache.compare_detailed(&client, left, "left.pdf", right, "right.pdf", "acct-recompare", true, &progress, None).unwrap();
    assert_eq!(refreshed.source, "uploaded");

    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(requests.iter().filter(|r| r.starts_with(b"POST ")).count(), 2);
}
