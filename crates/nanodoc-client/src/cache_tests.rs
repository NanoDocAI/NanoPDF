use super::*;
use crate::NanoDocCache;
use std::fs::OpenOptions;
use std::path::PathBuf;

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let name: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = std::env::temp_dir().join(format!("nanodoc-cache-{name}"));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn cache(&self) -> NanoDocCache {
        NanoDocCache::persistent(self.0.clone())
    }
    fn file(&self, ext: &str) -> PathBuf {
        std::fs::read_dir(&self.0).unwrap().map(|item| item.unwrap().path()).find(|path| path.extension().is_some_and(|value| value == ext)).unwrap()
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn archive() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("result.json", SimpleFileOptions::default()).unwrap();
    zip.write_all(br#"{"items":[{"type":"paragraph","text":"synthetic"}]}"#).unwrap();
    zip.finish().unwrap().into_inner()
}
fn completed() -> Vec<u8> {
    json(serde_json::json!({"job_id":7,"status":"completed"}))
}
fn result() -> Vec<u8> {
    response("200 OK", "", &archive())
}
fn uploads(requests: &[Vec<u8>]) -> usize {
    requests.iter().filter(|request| request.starts_with(b"POST ")).count()
}

#[test]
fn reopens_renames_and_restarts_reuse_one_upload_but_content_account_and_force_create_jobs() {
    let directory = Directory::new();
    let server = Server::new((0..4).flat_map(|_| [completed(), result()]).collect());
    let client = server.client();
    let cache = directory.cache();
    let first = cache.parse(&client, snapshot(), "first.pdf", "account-a", false).unwrap();
    assert_eq!(first.source, "uploaded");
    let reopened = cache.parse(&client, snapshot(), "renamed.pdf", "account-a", false).unwrap();
    assert_eq!(reopened.source, "cache");
    let restarted = directory.cache().parse(&client, snapshot(), "moved.pdf", "account-a", false).unwrap();
    assert_eq!(restarted.source, "cache");
    assert_eq!(first.result.result_json, restarted.result.result_json);
    assert_eq!(cache.parse(&client, Arc::new(b"changed saved PDF".to_vec()), "first.pdf", "account-a", false).unwrap().source, "uploaded");
    assert_eq!(cache.parse(&client, snapshot(), "first.pdf", "account-b", false).unwrap().source, "uploaded");
    assert_eq!(cache.parse(&client, snapshot(), "first.pdf", "account-a", true).unwrap().source, "uploaded");
    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(requests.len(), 8);
    assert_eq!(uploads(&requests), 4, "reopen, rename and restart must never upload again");
    assert_eq!(cache.status().unwrap()["task_receipts"], 3);
    let receipt = std::fs::read_to_string(directory.file("job")).unwrap();
    assert!(!receipt.contains(TEST_KEY));
    assert!(!receipt.contains("account-a"));
    assert!(!receipt.contains("first.pdf"));
}

#[test]
fn concurrent_tabs_and_independent_cache_instances_share_one_remote_job() {
    let directory = Directory::new();
    let server = Server::new(vec![completed(), result()]);
    let start = Arc::new(std::sync::Barrier::new(4));
    let cache = directory.cache();
    let mut threads = Vec::new();
    for index in 0..4 {
        let cache = if index % 2 == 0 { cache.clone() } else { directory.cache() };
        let client = server.client();
        let start = start.clone();
        threads.push(std::thread::spawn(move || {
            start.wait();
            cache.parse(&client, snapshot(), "parallel.pdf", "account", false).unwrap().source
        }));
    }
    let sources: Vec<_> = threads.into_iter().map(|thread| thread.join().unwrap()).collect();
    assert_eq!(sources.iter().filter(|source| **source == "uploaded").count(), 1);
    assert_eq!(sources.iter().filter(|source| **source == "cache").count(), 3);
    assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 1);
}

#[test]
fn independent_deployments_do_not_share_results_and_memory_cache_reports_usage() {
    let cache = NanoDocCache::default();
    let first = Server::new(vec![completed(), result()]);
    let second = Server::new(vec![completed(), result()]);
    assert_eq!(cache.parse(&first.client(), snapshot(), "same.pdf", "account", false).unwrap().source, "uploaded");
    assert_eq!(cache.parse(&second.client(), snapshot(), "same.pdf", "account", false).unwrap().source, "uploaded");
    assert_eq!(cache.parse(&first.client(), snapshot(), "moved.pdf", "account", false).unwrap().source, "cache");
    let status = cache.status().unwrap();
    assert_eq!(status["results"], 2);
    assert_eq!(status["task_receipts"], 2);
    assert!(status["bytes"].as_u64().unwrap() > 0);
    assert_eq!(uploads(&first.requests.try_iter().collect::<Vec<_>>()), 1);
    assert_eq!(uploads(&second.requests.try_iter().collect::<Vec<_>>()), 1);
}

#[test]
fn interrupted_poll_is_resumed_after_restart_without_uploading() {
    use crate::{ParseProgress, ParseStage};
    let directory = Directory::new();
    let server =
        Server::new(vec![json(serde_json::json!({"job_id":7,"status":"queued"})), response("503 Unavailable", "", b""), completed(), result()]);
    let progress = ParseProgress::default();
    let client = server.client().with_progress(progress.clone());
    assert!(directory.cache().parse(&client, snapshot(), "pending.pdf", "account", false).is_err());
    assert_eq!(progress.stage(), ParseStage::Parsing);
    assert!(directory.file("job").exists());
    let resumed = directory.cache().parse(&client, snapshot(), "pending.pdf", "account", false).unwrap();
    assert_eq!(resumed.source, "resumed");
    assert_eq!(progress.stage(), ParseStage::Downloading);
    let cached = directory.cache().parse(&client, snapshot(), "pending.pdf", "account", false).unwrap();
    assert_eq!(cached.source, "cache");
    assert_eq!(progress.stage(), ParseStage::Preparing, "a cache hit never claims to upload or parse");
    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(requests.len(), 4);
    assert_eq!(uploads(&requests), 1);
}

#[test]
fn failed_submissions_are_retried_on_the_next_parse_in_memory_and_after_restart() {
    for persistent in [false, true] {
        let directory = Directory::new();
        let cache = if persistent { directory.cache() } else { NanoDocCache::default() };
        let server = Server::new(vec![json(serde_json::json!({"job_id":7,"status":"failed"})), completed(), result()]);
        let client = server.client();
        assert!(cache.parse(&client, snapshot(), "failed.pdf", "account", false).is_err());
        assert_eq!(cache.status().unwrap()["task_receipts"], 0, "terminal failures cannot be resumed");
        let reopened = if persistent { directory.cache() } else { cache.clone() };
        assert_eq!(reopened.parse(&client, snapshot(), "failed.pdf", "account", false).unwrap().source, "uploaded");
        assert_eq!(reopened.parse(&client, snapshot(), "failed.pdf", "account", false).unwrap().source, "cache");
        assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 2);
    }
}

#[test]
fn retained_receipts_that_report_terminal_failure_are_replaced_once() {
    for status in ["failed", "failure", "cancelled", "canceled"] {
        let directory = Directory::new();
        let server = Server::new(vec![
            json(serde_json::json!({"job_id":7,"status":"queued"})),
            response("503 Unavailable", "", b""),
            json(serde_json::json!({"job_id":7,"status":status})),
            completed(),
            result(),
        ]);
        let client = server.client();
        assert!(directory.cache().parse(&client, snapshot(), "failed.pdf", "account", false).is_err());
        assert_eq!(directory.cache().status().unwrap()["task_receipts"], 1, "an interrupted task remains resumable");
        let recovered = directory.cache().parse(&client, snapshot(), "failed.pdf", "account", false).unwrap();
        assert_eq!(recovered.source, "uploaded");
        assert_eq!(directory.cache().parse(&client, snapshot(), "failed.pdf", "account", false).unwrap().source, "cache");
        assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 2);
    }
}

#[test]
fn missing_remote_tasks_are_reuploaded_on_reopen_and_restart() {
    for persistent in [false, true] {
        for status in ["404 Not Found", "410 Gone"] {
            for missing_result in [false, true] {
                let directory = Directory::new();
                let cache = if persistent { directory.cache() } else { NanoDocCache::default() };
                let mut replies = vec![json(serde_json::json!({"job_id":7,"status":"queued"})), response("503 Unavailable", "", b"")];
                if missing_result {
                    replies.push(completed());
                }
                replies.extend([response(status, "", b""), json(serde_json::json!({"job_id":8,"status":"completed"})), result()]);
                let server = Server::new(replies);
                let client = server.client();
                assert!(cache.parse(&client, snapshot(), "cancelled.pdf", "account", false).is_err());
                let reopened = if persistent { directory.cache() } else { cache.clone() };
                assert_eq!(reopened.parse(&client, snapshot(), "cancelled.pdf", "account", false).unwrap().source, "uploaded");
                assert_eq!(reopened.parse(&client, snapshot(), "cancelled.pdf", "account", false).unwrap().source, "cache");
                let requests: Vec<_> = server.requests.try_iter().collect();
                assert_eq!(uploads(&requests), 2);
                assert!(requests.last().unwrap().starts_with(b"GET /nanodoc/web/parse/8/result "));
                if persistent {
                    let receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(directory.file("job")).unwrap()).unwrap();
                    assert_eq!(receipt["job_id"], "8");
                }
            }
        }
    }
}

#[test]
fn newly_submitted_missing_tasks_stop_and_drop_their_receipts() {
    for status in ["404 Not Found", "410 Gone"] {
        for missing_result in [false, true] {
            let directory = Directory::new();
            let initial = json(serde_json::json!({"job_id":7,"status":if missing_result {"completed"} else {"queued"}}));
            let server = Server::new(vec![initial, response(status, "", b""), completed(), result()]);
            let client = server.client();
            assert!(directory.cache().parse(&client, snapshot(), "cancelled.pdf", "account", false).is_err());
            assert_eq!(directory.cache().status().unwrap()["task_receipts"], 0);
            assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 1, "a fresh task failure must stop without looping");
            assert_eq!(directory.cache().parse(&client, snapshot(), "cancelled.pdf", "account", false).unwrap().source, "uploaded");
            assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 1);
        }
    }
}

#[test]
fn missing_replacements_stop_after_one_new_upload() {
    for status in ["404 Not Found", "410 Gone"] {
        let directory = Directory::new();
        let server = Server::new(vec![
            json(serde_json::json!({"job_id":7,"status":"queued"})),
            response("503 Unavailable", "", b""),
            response(status, "", b""),
            json(serde_json::json!({"job_id":8,"status":"completed"})),
            response(status, "", b""),
        ]);
        let client = server.client();
        assert!(directory.cache().parse(&client, snapshot(), "cancelled.pdf", "account", false).is_err());
        assert!(directory.cache().parse(&client, snapshot(), "cancelled.pdf", "account", false).is_err());
        assert_eq!(directory.cache().status().unwrap()["task_receipts"], 0);
        assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 2);
    }
}

#[test]
fn authorization_and_temporary_errors_keep_existing_tasks_resumable() {
    for status in ["401 Unauthorized", "403 Forbidden", "429 Too Many Requests", "503 Unavailable"] {
        for downloading in [false, true] {
            let directory = Directory::new();
            let initial = json(serde_json::json!({"job_id":7,"status":if downloading {"completed"} else {"queued"}}));
            let server = Server::new(vec![initial, response(status, "", b""), completed(), result()]);
            let client = server.client();
            assert!(directory.cache().parse(&client, snapshot(), "interrupted.pdf", "account", false).is_err());
            assert_eq!(directory.cache().status().unwrap()["task_receipts"], 1);
            assert_eq!(directory.cache().parse(&client, snapshot(), "interrupted.pdf", "account", false).unwrap().source, "resumed");
            assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 1);
        }
    }
}

#[test]
fn a_failed_replacement_does_not_loop_or_retain_the_failed_task() {
    let directory = Directory::new();
    let failed = || json(serde_json::json!({"job_id":7,"status":"failed"}));
    let server = Server::new(vec![json(serde_json::json!({"job_id":7,"status":"queued"})), response("503 Unavailable", "", b""), failed(), failed()]);
    let client = server.client();
    assert!(directory.cache().parse(&client, snapshot(), "failed.pdf", "account", false).is_err());
    assert!(directory.cache().parse(&client, snapshot(), "failed.pdf", "account", false).is_err());
    assert_eq!(directory.cache().status().unwrap()["task_receipts"], 0);
    assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 2);
}

#[test]
fn rejected_results_drop_payload_and_receipt_without_deleting_a_later_replacement() {
    for persistent in [false, true] {
        let directory = Directory::new();
        let cache = if persistent { directory.cache() } else { NanoDocCache::default() };
        let server =
            Server::new(vec![completed(), result(), completed(), result(), json(serde_json::json!({"job_id":8,"status":"completed"})), result()]);
        let client = server.client();
        let rejected = cache.parse(&client, snapshot(), "bad.pdf", "account", false).unwrap();
        let peer = if persistent { directory.cache() } else { cache.clone() };
        let cached = peer.parse(&client, snapshot(), "bad.pdf", "account", false).unwrap();
        cache.clear().unwrap();
        cached.reject().unwrap();
        let status = cache.status().unwrap();
        assert_eq!(status["results"], 0);
        assert_eq!(status["task_receipts"], 0);
        assert_eq!(cache.parse(&client, snapshot(), "bad.pdf", "account", false).unwrap().source, "uploaded");
        let replacement = cache.parse(&client, snapshot(), "bad.pdf", "account", true).unwrap();
        rejected.reject().unwrap();
        assert_eq!(cache.parse(&client, snapshot(), "bad.pdf", "account", false).unwrap().source, "cache");
        assert_eq!(cache.status().unwrap()["task_receipts"], 1);
        replacement.reject().unwrap();
        assert_eq!(cache.status().unwrap()["task_receipts"], 0);
        assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 3);
    }
}

#[test]
fn unusable_result_archives_are_reparsed_instead_of_repeatedly_downloaded() {
    for body in [b"not a ZIP".as_slice(), b""] {
        let directory = Directory::new();
        let server = Server::new(vec![completed(), response("200 OK", "", body), completed(), result()]);
        let client = server.client();
        assert!(directory.cache().parse(&client, snapshot(), "bad.pdf", "account", false).is_err());
        assert_eq!(directory.cache().status().unwrap()["task_receipts"], 0);
        assert_eq!(directory.cache().parse(&client, snapshot(), "bad.pdf", "account", false).unwrap().source, "uploaded");
        assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 2);
    }
}

#[test]
fn damaged_results_redownload_existing_task_and_cache_clear_drops_receipts() {
    let directory = Directory::new();
    let server = Server::new(vec![completed(), result(), completed(), result(), completed(), result(), completed(), result()]);
    let client = server.client();
    directory.cache().parse(&client, snapshot(), "cached.pdf", "account", false).unwrap();
    std::fs::write(directory.file("json"), b"{broken").unwrap();
    let cache = directory.cache();
    let recovered = cache.parse(&client, snapshot(), "cached.pdf", "account", false).unwrap();
    assert_eq!(recovered.source, "resumed");
    assert!(recovered.warning.is_some());
    let path = directory.file("json");
    let mut tampered: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    tampered["result"]["markdown"] = serde_json::json!("corrupted, otherwise valid JSON");
    std::fs::write(&path, serde_json::to_vec(&tampered).unwrap()).unwrap();
    let recovered = directory.cache().parse(&client, snapshot(), "cached.pdf", "account", false).unwrap();
    assert_eq!(recovered.source, "resumed");
    assert!(recovered.warning.is_some());
    assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 1);
    assert_eq!(cache.clear().unwrap(), 0);
    assert_eq!(cache.status().unwrap()["results"], 0);
    assert_eq!(cache.status().unwrap()["task_receipts"], 0);
    assert_eq!(cache.parse(&client, snapshot(), "cached.pdf", "account", false).unwrap().source, "uploaded");
    assert_eq!(uploads(&server.requests.try_iter().collect::<Vec<_>>()), 1);

    let memory = NanoDocCache::default();
    let mem_server = Server::new(vec![completed(), result(), completed(), result()]);
    let mem_client = mem_server.client();
    assert_eq!(memory.parse(&mem_client, snapshot(), "cached.pdf", "account", false).unwrap().source, "uploaded");
    assert_eq!(memory.clear().unwrap(), 0);
    assert_eq!(memory.status().unwrap()["results"], 0);
    assert_eq!(memory.status().unwrap()["task_receipts"], 0);
    assert_eq!(memory.parse(&mem_client, snapshot(), "cached.pdf", "account", false).unwrap().source, "uploaded");
    assert_eq!(uploads(&mem_server.requests.try_iter().collect::<Vec<_>>()), 2);
}

#[test]
fn hostile_task_receipts_and_oversized_cache_do_not_send_network_requests() {
    let directory = Directory::new();
    let server = Server::new(vec![completed(), result()]);
    let client = server.client();
    directory.cache().parse(&client, snapshot(), "safe.pdf", "account", false).unwrap();
    let path = directory.file("job");
    let mut receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    receipt["job_id"] = serde_json::json!("../../must-not-request");
    std::fs::write(&path, serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert!(directory.cache().parse(&client, snapshot(), "safe.pdf", "account", false).is_err());
    assert_eq!(server.requests.try_iter().count(), 2);
    std::fs::remove_file(&path).unwrap();
    let file = OpenOptions::new().write(true).open(directory.file("json")).unwrap();
    file.set_len(64 * 1024 * 1024 + 1).unwrap();
    assert!(directory.cache().parse(&client, snapshot(), "safe.pdf", "account", false).is_err());
    assert!(server.requests.try_recv().is_err());
}

#[test]
fn unreadable_cache_directory_returns_an_error_without_uploading() {
    let directory = Directory::new();
    let file = directory.0.join("file");
    std::fs::write(&file, b"not a directory").unwrap();
    let server = Server::new(Vec::new());
    assert!(NanoDocCache::persistent(file).parse(&server.client(), snapshot(), "safe.pdf", "account", false).is_err());
    assert!(server.requests.try_recv().is_err());
}

#[cfg(unix)]
#[test]
fn cache_is_owner_only_and_rejects_symlink_receipts() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;
    let directory = Directory::new();
    let cache_dir = directory.0.join("private");
    let cache = NanoDocCache::persistent(cache_dir.clone());
    let server = Server::new(vec![completed(), result()]);
    let client = server.client();
    cache.parse(&client, snapshot(), "safe.pdf", "account", false).unwrap();
    assert_eq!(std::fs::metadata(&cache_dir).unwrap().permissions().mode() & 0o777, 0o700);
    for item in std::fs::read_dir(&cache_dir).unwrap() {
        let path = item.unwrap().path();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        if path.extension().is_some_and(|ext| ext == "job") {
            std::fs::remove_file(&path).unwrap();
            symlink(Path::new("/must-not-follow"), path).unwrap();
        }
    }
    assert!(NanoDocCache::persistent(cache_dir).parse(&client, snapshot(), "safe.pdf", "account", false).is_err());
    assert_eq!(server.requests.try_iter().count(), 2);
}

#[test]
fn obsolete_character_cache_and_task_receipts_are_deleted_without_reading_or_resuming() {
    let directory = Directory::new();
    let stem = "a".repeat(64);
    let old_result = directory.0.join(format!("{stem}.json"));
    let old_receipt = directory.0.join(format!("{stem}.job"));
    std::fs::write(&old_result, b"invalid old character result").unwrap();
    std::fs::write(&old_receipt, b"invalid old task receipt").unwrap();
    let server = Server::new(vec![completed(), result()]);
    let cache = directory.cache();
    assert_eq!(cache.parse(&server.client(), snapshot(), "input.pdf", "account", false).unwrap().source, "uploaded");
    assert!(!old_result.exists());
    assert!(!old_receipt.exists());
    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(uploads(&requests), 1);
    let upload = String::from_utf8_lossy(&requests[0]);
    assert_eq!(upload.matches("; name=\"").count(), 1);
    assert!(upload.contains("; name=\"file\""));
    assert!(directory.file("json").file_stem().unwrap().to_string_lossy().starts_with("blocks-v1-"));
}

#[test]
fn retry_after_504_resumes_without_reuploading_while_force_creates_new_upload() {
    let directory = Directory::new();
    let server = Server::new(vec![
        json(serde_json::json!({"job_id": 77, "status": "queued"})),
        response("504 Gateway Timeout", "", b""),
        json(serde_json::json!({"job_id": 77, "status": "completed"})),
        result(),
        json(serde_json::json!({"job_id": 78, "status": "completed"})),
        result(),
    ]);
    let client = server.client();
    let cache = directory.cache();
    assert!(cache.parse(&client, snapshot(), "resume.pdf", "account", false).is_err());
    assert!(directory.file("job").exists());
    assert_eq!(cache.status().unwrap()["results"], 0);

    // Non-forced retry (`force = false`) resumes job 77 without re-uploading.
    let resumed = cache.parse(&client, snapshot(), "resume.pdf", "account", false).unwrap();
    assert_eq!(resumed.source, "resumed");
    assert!(directory.file("json").exists());

    // Forced reparse (`force = true`) always starts a fresh upload.
    let refreshed = cache.parse(&client, snapshot(), "resume.pdf", "account", true).unwrap();
    assert_eq!(refreshed.source, "uploaded");

    let requests: Vec<_> = server.requests.try_iter().collect();
    assert_eq!(uploads(&requests), 2);
}
