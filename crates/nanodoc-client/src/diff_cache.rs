//! Content-addressed, bounded cache for NanoDoc cloud comparison results (`diff-v1-*`).
//!
//! Store this in its own directory (for example a `diff/` subdirectory) so [`crate::NanoDocCache`]'s
//! obsolete-file sweep does not remove `diff-v1-*` entries.

use crate::cache::{
    DISK_BUDGET, MAX_KEYS, MAX_RESULT, MEMORY_BUDGET, digest, json_checksum, prepare_directory, private_options, reject_link, result_size,
};
use crate::client::{JOB_TIMEOUT, UPLOAD_TIMEOUT, valid_job_id, validate_upload_size};
use crate::{DiffDownload, DiffError, DiffProgress, DiffStage, NanoDocClient, NanoDocDiffData};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_ROTATIONS: u64 = 256 * 1024;
const MAX_DIFF_FILES: usize = MAX_KEYS * 3 + 128;

#[derive(Clone)]
pub struct CachedDiff {
    pub data: Arc<NanoDocDiffData>,
    pub left_rotations: BTreeMap<usize, f32>,
    pub right_rotations: BTreeMap<usize, f32>,
    /// `cache`, `uploaded`, or `resumed`.
    pub source: &'static str,
    pub warning: Option<String>,
}

#[derive(Default)]
struct Entry {
    job_id: Option<String>,
    result: Option<Arc<NanoDocDiffData>>,
    left_rotations: BTreeMap<usize, f32>,
    right_rotations: BTreeMap<usize, f32>,
    bytes: u64,
    used: i64,
}

#[derive(Clone, Default)]
pub struct DiffCache {
    directory: Option<PathBuf>,
    entries: Arc<Mutex<BTreeMap<String, Arc<Mutex<Entry>>>>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffReceipt {
    key: String,
    job_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffResultFile {
    key: String,
    checksum: String,
    result: NanoDocDiffData,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffRotationsFile {
    key: String,
    checksum: String,
    left: BTreeMap<usize, f32>,
    right: BTreeMap<usize, f32>,
}

impl DiffCache {
    /// Construction performs no I/O. Hosts should supply a dedicated directory (not shared with `blocks-v1-*`).
    pub fn persistent(directory: PathBuf) -> Self {
        Self { directory: Some(directory), ..Self::default() }
    }

    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    pub fn cache_key_for_base(base_url: &str, left_bytes: &[u8], right_bytes: &[u8], scope: &str) -> Result<String, String> {
        let (normalized, _) = crate::client::gateway_url(base_url).map_err(|error| error.to_string())?;
        Ok(Self::key_for_normalized(normalized.as_str(), left_bytes, right_bytes, scope))
    }

    fn key_for_normalized(base_url: &str, left_bytes: &[u8], right_bytes: &[u8], scope: &str) -> String {
        format!(
            "diff-v1-{}",
            digest(format!("{}\n{}\n{}\n{}", base_url, digest(scope.as_bytes()), digest(left_bytes), digest(right_bytes)).as_bytes())
        )
    }

    pub fn cache_key(client: &NanoDocClient, left_bytes: &[u8], right_bytes: &[u8], scope: &str) -> String {
        Self::key_for_normalized(client.cache_base(), left_bytes, right_bytes, scope)
    }

    /// Compare two PDF snapshots, reusing cached results or resuming pending jobs when available.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_detailed(
        &self,
        client: &NanoDocClient,
        left_bytes: Arc<Vec<u8>>,
        left_name: &str,
        right_bytes: Arc<Vec<u8>>,
        right_name: &str,
        scope: &str,
        force: bool,
        progress: &DiffProgress,
        cancel: Option<&AtomicBool>,
    ) -> Result<CachedDiff, DiffError> {
        progress.set(DiffStage::Preparing);
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(DiffError::from_client(DiffStage::Preparing, &crate::Error::Cancelled, crate::Error::Cancelled.to_string()));
        }
        validate_upload_size(left_bytes.len()).map_err(|error| DiffError::from_client(DiffStage::Preparing, &error, error.to_string()))?;
        validate_upload_size(right_bytes.len()).map_err(|error| DiffError::from_client(DiffStage::Preparing, &error, error.to_string()))?;
        if scope.is_empty() {
            return Err(DiffError::cache("NanoDoc requires an account cache scope"));
        }

        let key = Self::cache_key(client, &left_bytes, &right_bytes, scope);
        let slot = {
            let mut entries = self.entries.lock().map_err(|_| DiffError::cache("NanoDoc diff cache state is unavailable"))?;
            if entries.len() >= MAX_KEYS && !entries.contains_key(&key) {
                return Err(DiffError::cache("NanoDoc diff cache has too many task receipts; use another cache directory"));
            }
            entries.entry(key.clone()).or_default().clone()
        };
        let mut entry = slot.lock().map_err(|_| DiffError::cache("NanoDoc diff cached task is unavailable"))?;
        let file_lock = self.lock(&key).map_err(DiffError::cache)?;
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(DiffError::from_client(DiffStage::Preparing, &crate::Error::Cancelled, crate::Error::Cancelled.to_string()));
        }
        entry.used = chrono::Utc::now().timestamp_millis();
        let mut warning = None;

        if force {
            self.discard_task(&key, &mut entry).map_err(DiffError::cache)?;
        } else {
            if self.directory.is_none()
                && let Some(data) = &entry.result
            {
                return Ok(CachedDiff {
                    data: data.clone(),
                    left_rotations: entry.left_rotations.clone(),
                    right_rotations: entry.right_rotations.clone(),
                    source: "cache",
                    warning: None,
                });
            }
            if let Some(data) = self.read(&key, "job", 1024).map_err(DiffError::cache)? {
                let receipt: DiffReceipt = serde_json::from_slice(&data)
                    .map_err(|_| DiffError::cache("NanoDoc diff task receipt is invalid; retry to start a new comparison"))?;
                if receipt.key != key || !valid_job_id(&receipt.job_id) {
                    return Err(DiffError::cache("NanoDoc diff task receipt is invalid; retry to start a new comparison"));
                }
                entry.job_id = Some(receipt.job_id);
            } else if self.directory.is_some() && entry.result.is_none() {
                entry.job_id = None;
            }
            let (hit, dmg) = self.read_disk_cached(&key).map_err(DiffError::cache)?;
            if let Some(cached) = hit {
                entry.result = None;
                entry.left_rotations.clear();
                entry.right_rotations.clear();
                entry.bytes = 0;
                drop(entry);
                self.trim_memory().map_err(DiffError::cache)?;
                return Ok(cached);
            }
            warning = dmg;
        }

        let resumed = if let Some(id) = &entry.job_id {
            match client.resume_diff_detailed_blocking(id, progress, cancel) {
                Ok(download) => Some(download),
                Err(error) if NanoDocClient::diff_task_is_unusable(progress.stage(), &error) => {
                    self.discard_task(&key, &mut entry).map_err(DiffError::cache)?;
                    None
                }
                Err(error) => {
                    return Err(DiffError::from_client(progress.stage(), &error, error.to_string()));
                }
            }
        } else {
            None
        };

        let (download, source): (DiffDownload, &'static str) = if let Some(download) = resumed {
            (download, "resumed")
        } else {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(DiffError::from_client(DiffStage::Preparing, &crate::Error::Cancelled, crate::Error::Cancelled.to_string()));
            }
            self.check_receipt_limit().map_err(DiffError::cache)?;
            let job = client
                .submit_diff_blocking(left_bytes, left_name, right_bytes, right_name, progress, cancel)
                .map_err(|error| DiffError::from_client(progress.stage(), &error, error.to_string()))?;
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(DiffError::from_client(DiffStage::Uploading, &crate::Error::Cancelled, crate::Error::Cancelled.to_string()));
            }
            progress.set(DiffStage::Parsing);
            entry.job_id = Some(job.job_id.clone());
            let receipt = DiffReceipt { key: key.clone(), job_id: job.job_id.clone() };
            if let Err(error) = self.write(&key, "job", &receipt, 1024) {
                warning = Some(format!("{error}; task reuse is available only in this session"));
            }
            let download = match client.complete_diff_job_detailed_blocking(&job, progress, cancel) {
                Ok(download) => download,
                Err(error) if NanoDocClient::diff_task_is_unusable(progress.stage(), &error) => {
                    self.discard_task(&key, &mut entry).map_err(DiffError::cache)?;
                    return Err(DiffError::from_client(progress.stage(), &error, error.to_string()));
                }
                Err(error) => {
                    return Err(DiffError::from_client(progress.stage(), &error, error.to_string()));
                }
            };
            (download, "uploaded")
        };

        let checksum = json_checksum(&download.data).map_err(DiffError::cache)?;
        let saved = DiffResultFile { key: key.clone(), checksum: checksum.clone(), result: download.data };
        let (size, persisted) = match self.write(&key, "json", &saved, MAX_RESULT) {
            Ok(size) => (size, self.directory.is_some()),
            Err(error) => {
                warning = Some(format!("{error}; the comparison remains usable in this session"));
                (MAX_RESULT, false)
            }
        };
        if persisted && (!download.left_rotations.is_empty() || !download.right_rotations.is_empty()) {
            let rot_file =
                DiffRotationsFile { key: key.clone(), checksum, left: download.left_rotations.clone(), right: download.right_rotations.clone() };
            let _ = self.write(&key, "rot", &rot_file, MAX_ROTATIONS);
        } else if persisted {
            let _ = self.remove(&key, "rot");
        }
        let data = Arc::new(saved.result);
        entry.result = (!persisted).then(|| data.clone());
        entry.left_rotations = if persisted { BTreeMap::new() } else { download.left_rotations.clone() };
        entry.right_rotations = if persisted { BTreeMap::new() } else { download.right_rotations.clone() };
        entry.bytes = if persisted { 0 } else { size.saturating_mul(8) };
        drop(entry);
        self.trim_memory().map_err(DiffError::cache)?;
        drop(file_lock);
        if let Err(error) = self.evict(DISK_BUDGET) {
            warning = Some(error);
        }
        Ok(CachedDiff { data, left_rotations: download.left_rotations, right_rotations: download.right_rotations, source, warning })
    }

    /// Look up an already-cached diff result (in memory or on disk) without contacting NanoDoc.
    pub fn try_read_cached(&self, base_url: &str, left_bytes: &[u8], right_bytes: &[u8], scope: &str) -> Result<Option<CachedDiff>, String> {
        if scope.is_empty() {
            return Ok(None);
        }
        let key = Self::cache_key_for_base(base_url, left_bytes, right_bytes, scope)?;
        if self.directory.is_none() {
            let slot = {
                let entries = self.entries.lock().map_err(|_| "NanoDoc diff cache state is unavailable".to_owned())?;
                entries.get(&key).cloned()
            };
            let Some(slot) = slot else { return Ok(None) };
            let mut entry = slot.lock().map_err(|_| "NanoDoc diff cached task is unavailable".to_owned())?;
            let Some(data) = entry.result.clone() else { return Ok(None) };
            entry.used = chrono::Utc::now().timestamp_millis();
            return Ok(Some(CachedDiff {
                data,
                left_rotations: entry.left_rotations.clone(),
                right_rotations: entry.right_rotations.clone(),
                source: "cache",
                warning: None,
            }));
        }
        let Some(_guard) = self.try_file_lock(&key)? else {
            return Ok(None);
        };
        let (hit, _) = self.read_disk_cached(&key)?;
        Ok(hit)
    }

    /// Persist a precomputed diff result under the normalized cache key (used in tests and offline seeding).
    pub fn seed_cached(&self, base_url: &str, left_bytes: &[u8], right_bytes: &[u8], scope: &str, data: NanoDocDiffData) -> Result<(), String> {
        if scope.is_empty() {
            return Err("NanoDoc requires an account cache scope".into());
        }
        let key = Self::cache_key_for_base(base_url, left_bytes, right_bytes, scope)?;
        let slot = {
            let mut entries = self.entries.lock().map_err(|_| "NanoDoc diff cache state is unavailable".to_owned())?;
            entries.entry(key.clone()).or_default().clone()
        };
        let mut entry = slot.lock().map_err(|_| "NanoDoc diff cached task is unavailable".to_owned())?;
        let _guard = self.lock(&key)?;
        if let Some(directory) = &self.directory {
            prepare_directory(directory)?;
        }
        let checksum = json_checksum(&data)?;
        let saved = DiffResultFile { key: key.clone(), checksum, result: data };
        let size = self.write(&key, "json", &saved, MAX_RESULT)?;
        let persisted = self.directory.is_some();
        entry.result = (!persisted).then(|| Arc::new(saved.result));
        entry.left_rotations.clear();
        entry.right_rotations.clear();
        entry.bytes = if persisted { 0 } else { size.saturating_mul(8) };
        entry.used = chrono::Utc::now().timestamp_millis();
        Ok(())
    }

    fn read_disk_cached(&self, key: &str) -> Result<(Option<CachedDiff>, Option<String>), String> {
        let Some(data) = self.read(key, "json", MAX_RESULT)? else {
            return Ok((None, None));
        };
        match serde_json::from_slice::<DiffResultFile>(&data) {
            Ok(saved) if saved.key == key && json_checksum(&saved.result).is_ok_and(|hash| hash == saved.checksum) => {
                let data = Arc::new(saved.result);
                let (left_rotations, right_rotations) = self.read_rotations(key, &saved.checksum);
                let warning = self.touch(key).err();
                Ok((Some(CachedDiff { data, left_rotations, right_rotations, source: "cache", warning }), None))
            }
            _ => {
                self.remove(key, "json")?;
                let _ = self.remove(key, "rot");
                Ok((None, Some("NanoDoc cached comparison result was damaged; downloading again".into())))
            }
        }
    }

    /// Clear the cached diff result, task receipt, and rotation sidecar for one document pair.
    /// Returns `1` if the task is currently busy and was retained; `0` otherwise.
    pub fn clear_entry(&self, base_url: &str, left_bytes: &[u8], right_bytes: &[u8], scope: &str) -> Result<usize, String> {
        if scope.is_empty() {
            return Ok(0);
        }
        let key = Self::cache_key_for_base(base_url, left_bytes, right_bytes, scope)?;
        {
            let entries = self.entries.lock().map_err(|_| "NanoDoc diff cache state is unavailable")?;
            if let Some(slot) = entries.get(&key) {
                if let Ok(mut entry) = slot.try_lock() {
                    entry.result = None;
                    entry.left_rotations.clear();
                    entry.right_rotations.clear();
                    entry.bytes = 0;
                    entry.job_id = None;
                } else if self.directory.is_none() {
                    return Ok(1);
                }
            }
        }
        if self.directory.as_ref().is_none_or(|dir| !dir.exists()) {
            return Ok(0);
        }
        let Some(_guard) = self.try_file_lock(&key)? else {
            return Ok(1);
        };
        self.remove(&key, "json")?;
        self.remove(&key, "job")?;
        self.remove(&key, "rot")?;
        Ok(0)
    }

    pub fn clear(&self) -> Result<usize, String> {
        let mut busy = 0usize;
        {
            let entries = self.entries.lock().map_err(|_| "NanoDoc diff cache state is unavailable")?;
            for slot in entries.values() {
                if let Ok(mut entry) = slot.try_lock() {
                    entry.result = None;
                    entry.left_rotations.clear();
                    entry.right_rotations.clear();
                    entry.bytes = 0;
                    entry.job_id = None;
                } else if self.directory.is_none() {
                    busy = busy.saturating_add(1);
                }
            }
        }
        if self.directory.is_none() {
            return Ok(busy);
        }
        self.clear_disk()
    }

    fn discard_task(&self, key: &str, entry: &mut Entry) -> Result<(), String> {
        self.remove(key, "json")?;
        self.remove(key, "job")?;
        self.remove(key, "rot")?;
        *entry = Entry { used: entry.used, ..Entry::default() };
        Ok(())
    }

    fn read_rotations(&self, key: &str, expected_checksum: &str) -> (BTreeMap<usize, f32>, BTreeMap<usize, f32>) {
        let Ok(Some(bytes)) = self.read(key, "rot", MAX_ROTATIONS) else {
            return (BTreeMap::new(), BTreeMap::new());
        };
        let Ok(saved) = serde_json::from_slice::<DiffRotationsFile>(&bytes) else {
            let _ = self.remove(key, "rot");
            return (BTreeMap::new(), BTreeMap::new());
        };
        if saved.key != key || saved.checksum != expected_checksum {
            let _ = self.remove(key, "rot");
            return (BTreeMap::new(), BTreeMap::new());
        }
        (saved.left, saved.right)
    }

    fn trim_memory(&self) -> Result<(), String> {
        let entries = self.entries.lock().map_err(|_| "NanoDoc diff cache state is unavailable")?;
        let mut retained = Vec::new();
        let mut total = 0u64;
        for (key, slot) in entries.iter() {
            if let Ok(entry) = slot.try_lock() {
                total = total.saturating_add(entry.bytes);
                retained.push((entry.used, key));
            }
        }
        retained.sort_unstable();
        for (_, key) in retained {
            if total <= MEMORY_BUDGET {
                break;
            }
            if let Some(slot) = entries.get(key)
                && let Ok(mut entry) = slot.try_lock()
            {
                total = total.saturating_sub(entry.bytes);
                entry.result = None;
                entry.bytes = 0;
            }
        }
        Ok(())
    }

    fn check_receipt_limit(&self) -> Result<(), String> {
        if self.files()?.iter().filter(|(_, _, ext)| ext == "job").count() >= MAX_KEYS {
            return Err("NanoDoc diff cache has too many task receipts; use another cache directory".into());
        }
        Ok(())
    }

    fn files(&self) -> Result<Vec<(PathBuf, std::fs::Metadata, String)>, String> {
        let Some(directory) = &self.directory else { return Ok(Vec::new()) };
        let dir = match std::fs::read_dir(directory) {
            Ok(dir) => dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err("NanoDoc diff cache directory could not be read".into()),
        };
        let mut files = Vec::new();
        for (index, item) in dir.enumerate() {
            if index >= MAX_DIFF_FILES {
                return Err("NanoDoc diff cache contains too many files".into());
            }
            let item = item.map_err(|_| "NanoDoc diff cache entry could not be read")?;
            let path = item.path();
            let stem = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
            let ext = path.extension().and_then(|name| name.to_str()).unwrap_or_default();
            let Some(hash) = stem.strip_prefix("diff-v1-") else {
                continue;
            };
            if hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_hexdigit()) || !matches!(ext, "json" | "job" | "rot") {
                continue;
            }
            let metadata = path.symlink_metadata().map_err(|_| "NanoDoc diff cache entry could not be inspected")?;
            if !metadata.is_file() {
                return Err("NanoDoc diff cache entries must be regular files, not links".into());
            }
            let ext = ext.to_owned();
            files.push((path, metadata, ext));
        }
        Ok(files)
    }

    fn clear_disk(&self) -> Result<usize, String> {
        let mut keys = BTreeMap::<String, (bool, bool, bool)>::new();
        for (path, _, ext) in self.files()? {
            let Some(key) = path.file_stem().and_then(|name| name.to_str()) else { continue };
            let entry = keys.entry(key.to_owned()).or_default();
            if ext == "json" {
                entry.0 = true;
            } else if ext == "job" {
                entry.1 = true;
            } else if ext == "rot" {
                entry.2 = true;
            }
        }
        let mut busy = 0usize;
        for (key, (has_result, has_receipt, has_rot)) in keys {
            let Some(_guard) = self.try_file_lock(&key)? else {
                busy = busy.saturating_add(1);
                continue;
            };
            if has_result {
                self.remove(&key, "json")?;
            }
            if has_receipt {
                self.remove(&key, "job")?;
            }
            if has_rot {
                self.remove(&key, "rot")?;
            }
        }
        Ok(busy)
    }

    fn evict(&self, budget: u64) -> Result<usize, String> {
        let mut files: Vec<_> = self.files()?.into_iter().filter(|(_, _, ext)| ext == "json").collect();
        let mut bytes = files.iter().fold(0u64, |n, (_, m, _)| n.saturating_add(m.len()));
        files.sort_by_key(|(_, metadata, _)| metadata.modified().ok());
        let mut busy = 0usize;
        for (path, metadata, _) in files {
            if bytes <= budget {
                break;
            }
            let Some(key) = path.file_stem().and_then(|name| name.to_str()) else { continue };
            let Some(_guard) = self.try_file_lock(key)? else {
                busy = busy.saturating_add(1);
                continue;
            };
            match std::fs::remove_file(&path) {
                Ok(()) => bytes = bytes.saturating_sub(metadata.len()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("NanoDoc cached comparison could not be removed".into()),
            }
        }
        Ok(busy)
    }

    fn lock(&self, key: &str) -> Result<Option<File>, String> {
        if self.directory.is_none() {
            return Ok(None);
        }
        let deadline = Instant::now() + UPLOAD_TIMEOUT.saturating_mul(2) + JOB_TIMEOUT + Duration::from_secs(10);
        loop {
            if let Some(file) = self.try_file_lock(key)? {
                return Ok(Some(file));
            }
            if Instant::now() >= deadline {
                return Err("NanoDoc cached diff task is busy; retry later".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn try_file_lock(&self, key: &str) -> Result<Option<File>, String> {
        let Some(directory) = &self.directory else { return Ok(None) };
        prepare_directory(directory)?;
        let shard = key.strip_prefix("diff-v1-").unwrap_or(key).bytes().take(2).fold(0u8, |n, ch| n.wrapping_add(ch)) % 64;
        let path = directory.join(format!("lock-{shard}"));
        reject_link(&path)?;
        let file = private_options().create(true).truncate(false).open(path).map_err(|_| "NanoDoc diff cache lock could not be opened")?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(_) => Err("NanoDoc diff cache lock is unavailable".into()),
        }
    }

    fn read(&self, key: &str, extension: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
        let Some(directory) = &self.directory else { return Ok(None) };
        let path = directory.join(format!("{key}.{extension}"));
        reject_link(&path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("NanoDoc diff cache entry could not be read".into()),
        };
        let metadata = file.metadata().map_err(|_| "NanoDoc diff cache entry could not be inspected")?;
        if !metadata.is_file() || metadata.len() > limit {
            return Err("NanoDoc diff cache entry exceeds its size limit or is not a regular file".into());
        }
        let mut data = Vec::new();
        file.take(limit.saturating_add(1)).read_to_end(&mut data).map_err(|_| "NanoDoc diff cache entry could not be read")?;
        if data.len() as u64 > limit {
            return Err("NanoDoc diff cache entry exceeds its size limit".into());
        }
        Ok(Some(data))
    }

    fn write(&self, key: &str, extension: &str, value: &impl Serialize, limit: u64) -> Result<u64, String> {
        let Some(directory) = &self.directory else { return result_size(value, limit) };
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "NanoDoc diff cache staging name could not be generated")?;
        let staging = directory.join(format!(".{}.tmp", digest(&random)));
        let target = directory.join(format!("{key}.{extension}"));
        reject_link(&target)?;
        let result = (|| {
            let file = private_options().create_new(true).open(&staging).map_err(|_| "NanoDoc diff cache staging file could not be created")?;
            let mut writer = crate::cache::LimitedWriter { inner: std::io::BufWriter::new(file), count: 0, limit };
            serde_json::to_writer(&mut writer, value).map_err(|_| "NanoDoc diff cache could not be written within its size limit")?;
            writer.flush().map_err(|_| "NanoDoc diff cache could not be flushed")?;
            writer.inner.get_ref().sync_all().map_err(|_| "NanoDoc diff cache could not be flushed")?;
            let size = writer.count;
            drop(writer);
            std::fs::rename(&staging, &target).map_err(|_| "NanoDoc diff cache could not be replaced atomically")?;
            Ok(size)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(staging);
        }
        result
    }

    fn remove(&self, key: &str, extension: &str) -> Result<(), String> {
        if let Some(directory) = &self.directory {
            match std::fs::remove_file(directory.join(format!("{key}.{extension}"))) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("NanoDoc diff cache entry could not be removed".into()),
            }
        }
        Ok(())
    }

    fn touch(&self, key: &str) -> Result<(), String> {
        if let Some(directory) = &self.directory {
            let file =
                private_options().open(directory.join(format!("{key}.json"))).map_err(|_| "NanoDoc diff cache access could not be recorded")?;
            file.set_modified(std::time::SystemTime::now()).map_err(|_| "NanoDoc diff cache access could not be recorded")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_entry_removes_only_targeted_diff_pair_and_retains_other_entries() {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).unwrap();
        let directory = std::env::temp_dir().join(format!("nanodoc-diff-clear-entry-{}", digest(&random)));
        prepare_directory(&directory).unwrap();
        let cache = DiffCache::persistent(directory.clone());
        let base_url = "https://example.test/nanodoc";
        let key_a = DiffCache::cache_key_for_base(base_url, b"old-a", b"new-a", "account-a").unwrap();
        let key_b = DiffCache::cache_key_for_base(base_url, b"old-b", b"new-b", "account-a").unwrap();
        for key in [&key_a, &key_b] {
            cache.write(key, "json", &"diff-json", 1024).unwrap();
            cache.write(key, "job", &DiffReceipt { key: key.clone(), job_id: "9".into() }, 1024).unwrap();
            cache
                .write(
                    key,
                    "rot",
                    &DiffRotationsFile { key: key.clone(), checksum: "sum".into(), left: BTreeMap::new(), right: BTreeMap::new() },
                    1024,
                )
                .unwrap();
        }
        assert_eq!(cache.clear_entry(base_url, b"old-a", b"new-a", "account-a").unwrap(), 0);
        assert!(!directory.join(format!("{key_a}.json")).exists());
        assert!(!directory.join(format!("{key_a}.job")).exists());
        assert!(!directory.join(format!("{key_a}.rot")).exists());
        assert!(directory.join(format!("{key_b}.json")).exists());
        assert!(directory.join(format!("{key_b}.job")).exists());
        assert!(directory.join(format!("{key_b}.rot")).exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn try_read_cached_returns_valid_disk_entry_and_rotations_without_client() {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).unwrap();
        let directory = std::env::temp_dir().join(format!("nanodoc-diff-read-cached-{}", digest(&random)));
        prepare_directory(&directory).unwrap();
        let cache = DiffCache::persistent(directory.clone());
        let base_url = "https://example.test/nanodoc";
        let scope = "account-a";
        let key = DiffCache::cache_key_for_base(base_url, b"old-pdf", b"new-pdf", scope).unwrap();
        let data: NanoDocDiffData = serde_json::from_value(serde_json::json!({ "diffs": [] })).unwrap();
        let checksum = json_checksum(&data).unwrap();
        cache.write(&key, "json", &DiffResultFile { key: key.clone(), checksum: checksum.clone(), result: data }, 4096).unwrap();
        cache
            .write(
                &key,
                "rot",
                &DiffRotationsFile { key: key.clone(), checksum, left: BTreeMap::from([(0, 90.0)]), right: BTreeMap::from([(1, 180.0)]) },
                1024,
            )
            .unwrap();

        let hit = cache.try_read_cached(base_url, b"old-pdf", b"new-pdf", scope).unwrap().expect("cached diff hit");
        assert_eq!(hit.source, "cache");
        assert_eq!(hit.left_rotations, BTreeMap::from([(0, 90.0)]));
        assert_eq!(hit.right_rotations, BTreeMap::from([(1, 180.0)]));
        assert!(cache.try_read_cached(base_url, b"other", b"new-pdf", scope).unwrap().is_none());
        assert!(cache.try_read_cached(base_url, b"old-pdf", b"new-pdf", "").unwrap().is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
