//! Content-addressed, bounded parse cache. Job receipts outlive result eviction.
use crate::{NanoDocClient, ParseError, ParseResult, ParseStage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const MAX_RESULT: u64 = 64 * 1024 * 1024;
pub(crate) const MEMORY_BUDGET: u64 = 64 * 1024 * 1024;
pub(crate) const DISK_BUDGET: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_KEYS: usize = 4096;
pub(crate) const MAX_FILES: usize = MAX_KEYS * 2 + 128;

#[derive(Clone)]
pub struct CachedParse {
    pub result: Arc<ParseResult>,
    /// `cache`, `uploaded`, or `resumed`.
    pub source: &'static str,
    pub warning: Option<String>,
    rejection: Option<CacheRejection>,
}

#[derive(Clone)]
struct CacheRejection {
    cache: NanoDocCache,
    key: String,
    checksum: String,
    job_id: Option<String>,
}

impl CachedParse {
    /// Discard a result the host could not use, including its non-resumable task.
    /// Compare both identities under the parse locks so a late rejection cannot
    /// remove a replacement produced by another tab or process.
    pub fn reject(&self) -> Result<(), String> {
        let Some(rejection) = &self.rejection else { return Ok(()) };
        let cache = &rejection.cache;
        let slot = cache.entries.lock().map_err(|_| "NanoDoc cache state is unavailable")?.get(&rejection.key).cloned();
        let Some(slot) = slot else { return Ok(()) };
        // Hosts can reject on their UI thread; never wait for an active upload.
        let mut entry = slot.try_lock().map_err(|_| "NanoDoc cached task is busy or unavailable; retry later")?;
        let _file_lock = if cache.directory.is_some() {
            Some(cache.try_file_lock(&rejection.key)?.ok_or("NanoDoc cached task is busy; retry later")?)
        } else {
            None
        };
        if let Some(data) = cache.read(&rejection.key, "json", MAX_RESULT)? {
            let saved: ResultFile = serde_json::from_slice(&data).map_err(|_| "NanoDoc cached result is invalid")?;
            if saved.key != rejection.key || saved.checksum != rejection.checksum {
                return Ok(());
            }
        } else if entry.result.as_ref().is_some_and(|result| !Arc::ptr_eq(result, &self.result)) {
            return Ok(());
        }
        if let Some(data) = cache.read(&rejection.key, "job", 1024)? {
            let receipt: Receipt = serde_json::from_slice(&data).map_err(|_| "NanoDoc task receipt is invalid")?;
            if receipt.key != rejection.key || Some(&receipt.job_id) != rejection.job_id.as_ref() {
                return Ok(());
            }
        } else if entry.job_id != rejection.job_id {
            return Ok(());
        }
        cache.discard_task(&rejection.key, &mut entry)
    }
}

impl From<ParseResult> for CachedParse {
    fn from(result: ParseResult) -> Self {
        Self { result: Arc::new(result), source: "uploaded", warning: None, rejection: None }
    }
}

#[derive(Default)]
struct Entry {
    job_id: Option<String>,
    result: Option<Arc<ParseResult>>,
    bytes: u64,
    used: i64,
}

#[derive(Clone, Default)]
pub struct NanoDocCache {
    directory: Option<PathBuf>,
    entries: Arc<Mutex<BTreeMap<String, Arc<Mutex<Entry>>>>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    key: String,
    job_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultFile {
    key: String,
    checksum: String,
    result: ParseResult,
}

impl NanoDocCache {
    /// Construction performs no I/O. Hosts choose the directory; documents never do.
    pub fn persistent(directory: PathBuf) -> Self {
        Self { directory: Some(directory), ..Self::default() }
    }

    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    /// Non-reversible namespace for headless access-token hosts. Never store the token.
    pub fn credential_scope(key: &str) -> String {
        let trimmed = key.trim();
        if trimmed.is_empty() { String::new() } else { digest(trimmed.as_bytes()) }
    }

    /// Compute the deterministic block-cache key for a gateway URL, PDF snapshot, and account scope.
    pub fn cache_key_for_base(base_url: &str, bytes: &[u8], scope: &str) -> Result<String, String> {
        let (normalized, _) = crate::client::gateway_url(base_url).map_err(|error| error.to_string())?;
        Ok(Self::key_for_normalized(normalized.as_str(), bytes, scope))
    }

    fn key_for_normalized(base_url: &str, bytes: &[u8], scope: &str) -> String {
        format!("blocks-v1-{}", digest(format!("{}\n{}\n{}", base_url, digest(scope.as_bytes()), digest(bytes)).as_bytes()))
    }

    fn key(client: &NanoDocClient, bytes: &[u8], scope: &str) -> String {
        Self::key_for_normalized(client.cache_base(), bytes, scope)
    }

    /// Old character results and receipts are deleted, never read or migrated.
    fn discard_obsolete(&self) -> Result<(), String> {
        for (path, _, _) in self.files()? {
            let Some(key) = path.file_stem().and_then(|name| name.to_str()).filter(|key| !key.starts_with("blocks-v1-")) else { continue };
            let Some(_guard) = self.try_file_lock(key)? else {
                return Err("Old NanoDoc cache is busy; close the older app and retry".into());
            };
            self.remove(key, "json")?;
            self.remove(key, "job")?;
        }
        Ok(())
    }

    /// Run on a worker. The keyed mutex and OS file lock coalesce tabs and processes.
    /// A receiver can be dropped without cancelling the upload or its cache write.
    pub fn parse(&self, client: &NanoDocClient, bytes: Arc<Vec<u8>>, filename: &str, scope: &str, force: bool) -> Result<CachedParse, String> {
        self.parse_detailed(client, bytes, filename, scope, force).map_err(|error| error.message)
    }

    /// Variant of [`Self::parse`] that preserves the stage and structured failure kind.
    pub fn parse_detailed(
        &self,
        client: &NanoDocClient,
        bytes: Arc<Vec<u8>>,
        filename: &str,
        scope: &str,
        force: bool,
    ) -> Result<CachedParse, ParseError> {
        client.preparing();
        crate::client::validate_upload_size(bytes.len())
            .map_err(|error| ParseError::from_client(ParseStage::Preparing, &error, error.to_string()))?;
        if scope.is_empty() {
            return Err(ParseError::cache("NanoDoc requires an account cache scope"));
        }
        self.discard_obsolete().map_err(ParseError::cache)?;
        let key = Self::key(client, &bytes, scope);
        let slot = {
            let mut entries = self.entries.lock().map_err(|_| ParseError::cache("NanoDoc cache state is unavailable"))?;
            if entries.len() >= MAX_KEYS && !entries.contains_key(&key) {
                return Err(ParseError::cache("NanoDoc cache has too many task receipts; use another cache directory"));
            }
            entries.entry(key.clone()).or_default().clone()
        };
        let mut entry = slot.lock().map_err(|_| ParseError::cache("NanoDoc cached task is unavailable"))?;
        let file_lock = self.lock(&key).map_err(ParseError::cache)?;
        entry.used = chrono::Utc::now().timestamp_millis();
        let mut warning = None;
        if force {
            self.discard_task(&key, &mut entry).map_err(ParseError::cache)?;
        } else {
            if self.directory.is_none()
                && let Some(result) = &entry.result
            {
                let rejection = self.rejection(&key, result_checksum(result).map_err(ParseError::cache)?, &entry);
                return Ok(CachedParse { result: result.clone(), source: "cache", warning: None, rejection: Some(rejection) });
            }
            if let Some(data) = self.read(&key, "job", 1024).map_err(ParseError::cache)? {
                let receipt: Receipt = serde_json::from_slice(&data)
                    .map_err(|_| ParseError::cache("NanoDoc task receipt is invalid; explicitly reparse this file to retry"))?;
                if receipt.key != key || !crate::client::valid_job_id(&receipt.job_id) {
                    return Err(ParseError::cache("NanoDoc task receipt is invalid; explicitly reparse this file to retry"));
                }
                entry.job_id = Some(receipt.job_id);
            } else if self.directory.is_some() && entry.result.is_none() {
                // Observe rejections/force actions by another cache instance.
                entry.job_id = None;
            }
            if let Some(data) = self.read(&key, "json", MAX_RESULT).map_err(ParseError::cache)? {
                match serde_json::from_slice::<ResultFile>(&data) {
                    Ok(saved) if saved.key == key && result_checksum(&saved.result).is_ok_and(|hash| hash == saved.checksum) => {
                        let rejection = self.rejection(&key, saved.checksum, &entry);
                        let result = Arc::new(saved.result);
                        // Persistent results are read from disk to observe other processes'
                        // force/clear actions; do not retain a second JSON object graph.
                        entry.result = None;
                        entry.bytes = 0;
                        warning = self.touch(&key).err();
                        drop(entry);
                        self.trim_memory().map_err(ParseError::cache)?;
                        return Ok(CachedParse { result, source: "cache", warning, rejection: Some(rejection) });
                    }
                    _ => {
                        self.remove(&key, "json").map_err(ParseError::cache)?;
                        warning = Some("NanoDoc cached result was damaged; the existing task result will be downloaded again".into());
                    }
                }
            }
        }
        let resumed = if let Some(id) = &entry.job_id {
            match client.resume_job_blocking(id) {
                Ok(result) => Some(result),
                Err(error) if client.task_is_unusable(&error) => {
                    self.discard_task(&key, &mut entry).map_err(ParseError::cache)?;
                    None
                }
                Err(error) => {
                    return Err(ParseError::from_client(
                        client.stage(),
                        &error,
                        format!("{error}; the task receipt is retained, retry to resume or explicitly reparse"),
                    ));
                }
            }
        } else {
            None
        };
        let (result, source) = if let Some(result) = resumed {
            (result, "resumed")
        } else {
            self.check_receipt_limit().map_err(ParseError::cache)?;
            let job = client
                .submit_snapshot_blocking(bytes, filename)
                .map_err(|error| ParseError::from_client(client.stage(), &error, error.to_string()))?;
            entry.job_id = Some(job.id().to_owned());
            let receipt = Receipt { key: key.clone(), job_id: job.id().to_owned() };
            if let Err(error) = self.write(&key, "job", &receipt, 1024) {
                warning = Some(format!("{error}; task reuse is available only in this session"));
            }
            let result = match client.complete_job_blocking(job) {
                Ok(result) => result,
                Err(error) if client.task_is_unusable(&error) => {
                    self.discard_task(&key, &mut entry).map_err(ParseError::cache)?;
                    return Err(ParseError::from_client(client.stage(), &error, format!("{error}; retry to submit a new parsing task")));
                }
                Err(error) => {
                    return Err(ParseError::from_client(client.stage(), &error, format!("{error}; retry to resume the existing task")));
                }
            };
            (result, "uploaded")
        };
        let checksum = result_checksum(&result).map_err(ParseError::cache)?;
        let rejection = self.rejection(&key, checksum.clone(), &entry);
        let saved = ResultFile { key: key.clone(), checksum, result };
        let (size, persisted) = match self.write(&key, "json", &saved, MAX_RESULT) {
            Ok(size) => (size, self.directory.is_some()),
            Err(error) => {
                warning = Some(format!("{error}; the result remains usable in this session"));
                (MAX_RESULT, false)
            }
        };
        let result = Arc::new(saved.result);
        entry.result = (!persisted).then(|| result.clone());
        // Conservatively account for serde_json's tree overhead, not just its wire bytes.
        entry.bytes = if persisted { 0 } else { size.saturating_mul(8) };
        drop(entry);
        self.trim_memory().map_err(ParseError::cache)?;
        drop(file_lock);
        // Eviction skips active tasks; receipts are never evicted.
        if let Err(error) = self.evict(DISK_BUDGET) {
            warning = Some(error);
        }
        Ok(CachedParse { result, source, warning, rejection: Some(rejection) })
    }

    fn rejection(&self, key: &str, checksum: String, entry: &Entry) -> CacheRejection {
        CacheRejection { cache: self.clone(), key: key.to_owned(), checksum, job_id: entry.job_id.clone() }
    }

    fn discard_task(&self, key: &str, entry: &mut Entry) -> Result<(), String> {
        self.remove(key, "json")?;
        self.remove(key, "job")?;
        *entry = Entry { used: entry.used, ..Entry::default() };
        Ok(())
    }

    fn trim_memory(&self) -> Result<(), String> {
        let entries = self.entries.lock().map_err(|_| "NanoDoc cache state is unavailable")?;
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

    /// Clear the cached result and task receipt for one document snapshot.
    /// Returns `1` if the task is currently busy and was retained; `0` otherwise.
    pub fn clear_entry(&self, base_url: &str, bytes: &[u8], scope: &str) -> Result<usize, String> {
        if scope.is_empty() {
            return Ok(0);
        }
        let key = Self::cache_key_for_base(base_url, bytes, scope)?;
        {
            let entries = self.entries.lock().map_err(|_| "NanoDoc cache state is unavailable")?;
            if let Some(slot) = entries.get(&key) {
                if let Ok(mut entry) = slot.try_lock() {
                    entry.result = None;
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
        Ok(0)
    }

    /// Clear completed results and task receipts.
    /// Busy tasks are retained and reported; no remote request is sent.
    pub fn clear(&self) -> Result<usize, String> {
        let mut busy = 0usize;
        {
            let entries = self.entries.lock().map_err(|_| "NanoDoc cache state is unavailable")?;
            for slot in entries.values() {
                if let Ok(mut entry) = slot.try_lock() {
                    entry.result = None;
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
        self.discard_obsolete()?;
        self.clear_disk()
    }

    pub fn status(&self) -> Result<serde_json::Value, String> {
        if self.directory.is_none() {
            let entries = self.entries.lock().map_err(|_| "NanoDoc cache state is unavailable")?;
            let (mut bytes, mut results, mut receipts) = (0u64, 0usize, 0usize);
            for slot in entries.values() {
                if let Ok(entry) = slot.try_lock() {
                    bytes = bytes.saturating_add(entry.bytes);
                    results = results.saturating_add(usize::from(entry.result.is_some()));
                    receipts = receipts.saturating_add(usize::from(entry.job_id.is_some()));
                }
            }
            return Ok(serde_json::json!({"persistent":false,"bytes":bytes,"max_bytes":MEMORY_BUDGET,"results":results,"task_receipts":receipts}));
        }
        self.discard_obsolete()?;
        let files = self.files()?;
        let bytes = files.iter().filter(|(_, _, ext)| ext == "json").fold(0u64, |n, (_, m, _)| n.saturating_add(m.len()));
        Ok(serde_json::json!({"persistent":self.directory.is_some(),"bytes":bytes,"max_bytes":DISK_BUDGET,
            "results":files.iter().filter(|(_,_,ext)|ext=="json").count(),"task_receipts":files.iter().filter(|(_,_,ext)|ext=="job").count()}))
    }

    fn check_receipt_limit(&self) -> Result<(), String> {
        if self.files()?.iter().filter(|(_, _, ext)| ext == "job").count() >= MAX_KEYS {
            return Err("NanoDoc cache has too many task receipts; use another cache directory".into());
        }
        Ok(())
    }

    fn files(&self) -> Result<Vec<(PathBuf, std::fs::Metadata, String)>, String> {
        let Some(directory) = &self.directory else { return Ok(Vec::new()) };
        let dir = match std::fs::read_dir(directory) {
            Ok(dir) => dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err("NanoDoc cache directory could not be read".into()),
        };
        let mut files = Vec::new();
        for (index, item) in dir.enumerate() {
            if index >= MAX_FILES {
                return Err("NanoDoc cache contains too many files".into());
            }
            let item = item.map_err(|_| "NanoDoc cache entry could not be read")?;
            let path = item.path();
            let stem = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
            let ext = path.extension().and_then(|name| name.to_str()).unwrap_or_default();
            let hash = stem.strip_prefix("blocks-v1-").unwrap_or(stem);
            if hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_hexdigit()) || !matches!(ext, "json" | "job") {
                continue;
            }
            let metadata = path.symlink_metadata().map_err(|_| "NanoDoc cache entry could not be inspected")?;
            if !metadata.is_file() {
                return Err("NanoDoc cache entries must be regular files, not links".into());
            }
            files.push((path.clone(), metadata, ext.to_owned()));
        }
        Ok(files)
    }

    fn clear_disk(&self) -> Result<usize, String> {
        let mut keys = BTreeMap::<String, (bool, bool)>::new();
        for (path, _, ext) in self.files()? {
            let Some(key) = path.file_stem().and_then(|name| name.to_str()) else { continue };
            let entry = keys.entry(key.to_owned()).or_default();
            if ext == "json" {
                entry.0 = true;
            } else if ext == "job" {
                entry.1 = true;
            }
        }
        let mut busy = 0usize;
        for (key, (has_result, has_receipt)) in keys {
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
                Err(_) => return Err("NanoDoc cached result could not be removed".into()),
            }
        }
        Ok(busy)
    }

    fn lock(&self, key: &str) -> Result<Option<File>, String> {
        if self.directory.is_none() {
            return Ok(None);
        }
        // A competing process may still be uploading or waiting for the same job.
        let deadline = Instant::now() + crate::client::UPLOAD_TIMEOUT + crate::client::JOB_TIMEOUT + Duration::from_secs(10);
        loop {
            if let Some(file) = self.try_file_lock(key)? {
                return Ok(Some(file));
            }
            if Instant::now() >= deadline {
                return Err("NanoDoc cached task is busy; retry later".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn try_file_lock(&self, key: &str) -> Result<Option<File>, String> {
        let Some(directory) = &self.directory else { return Ok(None) };
        prepare_directory(directory)?;
        // Fixed shards keep lock files bounded and stable across eviction and processes.
        let shard = key.strip_prefix("blocks-v1-").unwrap_or(key).bytes().take(2).fold(0u8, |n, ch| n.wrapping_add(ch)) % 64;
        let path = directory.join(format!("lock-{shard}"));
        reject_link(&path)?;
        let file = private_options().create(true).truncate(false).open(path).map_err(|_| "NanoDoc cache lock could not be opened")?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(_) => Err("NanoDoc cache lock is unavailable; native selection remains available".into()),
        }
    }

    fn read(&self, key: &str, extension: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
        let Some(directory) = &self.directory else { return Ok(None) };
        let path = directory.join(format!("{key}.{extension}"));
        reject_link(&path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("NanoDoc cache entry could not be read".into()),
        };
        let metadata = file.metadata().map_err(|_| "NanoDoc cache entry could not be inspected")?;
        if !metadata.is_file() || metadata.len() > limit {
            return Err("NanoDoc cache entry exceeds its size limit or is not a regular file".into());
        }
        let mut data = Vec::new();
        file.take(limit.saturating_add(1)).read_to_end(&mut data).map_err(|_| "NanoDoc cache entry could not be read")?;
        if data.len() as u64 > limit {
            return Err("NanoDoc cache entry exceeds its size limit".into());
        }
        Ok(Some(data))
    }

    fn write(&self, key: &str, extension: &str, value: &impl Serialize, limit: u64) -> Result<u64, String> {
        let Some(directory) = &self.directory else { return result_size(value, limit) };
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "NanoDoc cache staging name could not be generated")?;
        let staging = directory.join(format!(".{}.tmp", digest(&random)));
        let target = directory.join(format!("{key}.{extension}"));
        reject_link(&target)?;
        let result = (|| {
            let file = private_options().create_new(true).open(&staging).map_err(|_| "NanoDoc cache staging file could not be created")?;
            let mut writer = LimitedWriter { inner: std::io::BufWriter::new(file), count: 0, limit };
            serde_json::to_writer(&mut writer, value).map_err(|_| "NanoDoc cache could not be written within its size limit")?;
            writer.flush().map_err(|_| "NanoDoc cache could not be flushed")?;
            writer.inner.get_ref().sync_all().map_err(|_| "NanoDoc cache could not be flushed")?;
            let size = writer.count;
            drop(writer);
            std::fs::rename(&staging, &target).map_err(|_| "NanoDoc cache could not be replaced atomically")?;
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
                Err(_) => return Err("NanoDoc cache entry could not be removed".into()),
            }
        }
        Ok(())
    }

    fn touch(&self, key: &str) -> Result<(), String> {
        if let Some(directory) = &self.directory {
            let file = private_options().open(directory.join(format!("{key}.json"))).map_err(|_| "NanoDoc cache access could not be recorded")?;
            file.set_modified(std::time::SystemTime::now()).map_err(|_| "NanoDoc cache access could not be recorded")?;
        }
        Ok(())
    }
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn result_checksum(result: &ParseResult) -> Result<String, String> {
    json_checksum(result)
}

pub(crate) fn json_checksum(value: &impl Serialize) -> Result<String, String> {
    struct HashWriter(Sha256);
    impl Write for HashWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = LimitedWriter { inner: HashWriter(Sha256::new()), count: 0, limit: MAX_RESULT };
    serde_json::to_writer(&mut writer, value).map_err(|_| "NanoDoc result exceeds the cache size limit")?;
    Ok(hex(&writer.inner.0.finalize()))
}

pub(crate) fn result_size(value: &impl Serialize, limit: u64) -> Result<u64, String> {
    let mut writer = LimitedWriter { inner: std::io::sink(), count: 0, limit };
    serde_json::to_writer(&mut writer, value).map_err(|_| "NanoDoc result exceeds the cache size limit")?;
    Ok(writer.count)
}

pub(crate) struct LimitedWriter<W> {
    pub(crate) inner: W,
    pub(crate) count: u64,
    pub(crate) limit: u64,
}
impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if (bytes.len() as u64) > self.limit.saturating_sub(self.count) {
            return Err(std::io::Error::other("cache size limit"));
        }
        let written = self.inner.write(bytes)?;
        self.count = self.count.saturating_add(written as u64);
        Ok(written)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

pub(crate) fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

pub(crate) fn reject_link(path: &Path) -> Result<(), String> {
    match path.symlink_metadata() {
        Ok(metadata) if !metadata.is_file() => Err("NanoDoc cache entry must be a regular file, not a link".into()),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("NanoDoc cache entry could not be inspected".into()),
    }
}

pub(crate) fn prepare_directory(path: &Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| "NanoDoc cache directory could not be created")?;
    if !path.symlink_metadata().is_ok_and(|metadata| metadata.is_dir()) {
        return Err("NanoDoc cache directory must not be a link".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_cache_identity_has_no_character_parameter_and_is_account_scoped() {
        let client = NanoDocClient::new("https://example.test/nanodoc", "oat_synthetic").unwrap();
        // Current block payloads use a separate versioned cache identity.
        assert_eq!(
            NanoDocCache::key(&client, b"synthetic-pdf", "account-a"),
            "blocks-v1-5f78fcaf6a2f5126a9f91176b4ef141a3ae24e759650de3c159b5c59727f288a"
        );
    }

    #[test]
    fn eviction_uses_last_access_skips_active_shards_and_keeps_receipts() {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).unwrap();
        let directory = std::env::temp_dir().join(format!("nanodoc-eviction-{}", digest(&random)));
        prepare_directory(&directory).unwrap();
        let cache = NanoDocCache::persistent(directory.clone());
        let keys: Vec<_> = (0..3).map(|index| format!("blocks-v1-{}", digest(format!("file-{index}").as_bytes()))).collect();
        for (index, key) in keys.iter().enumerate() {
            cache.write(key, "json", &"synthetic cached payload", 1024).unwrap();
            cache.write(key, "job", &Receipt { key: key.clone(), job_id: "7".into() }, 1024).unwrap();
            let file = private_options().open(directory.join(format!("{key}.json"))).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(index as u64)).unwrap();
        }
        let status = cache.status().unwrap();
        let size = status["bytes"].as_u64().unwrap();
        cache.evict(size * 2 / 3).unwrap();
        assert!(!directory.join(format!("{}.json", keys[0])).exists(), "oldest payload is evicted first");
        assert!(directory.join(format!("{}.job", keys[0])).exists(), "eviction keeps receipts");
        assert!(directory.join(format!("{}.json", keys[2])).exists());
        let guard = cache.lock(&keys[2]).unwrap();
        assert!(cache.clear().unwrap() >= 1);
        assert!(directory.join(format!("{}.json", keys[2])).exists(), "active shard must survive clear");
        assert!(directory.join(format!("{}.job", keys[2])).exists(), "active shard receipt must survive clear");
        assert!(!directory.join(format!("{}.job", keys[0])).exists(), "evicted key receipt must be removed by clear");
        drop(guard);
        assert_eq!(cache.clear().unwrap(), 0);
        assert_eq!(cache.status().unwrap()["results"], 0);
        assert_eq!(cache.status().unwrap()["task_receipts"], 0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failed_bounded_write_preserves_previous_result_and_removes_staging_file() {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).unwrap();
        let directory = std::env::temp_dir().join(format!("nanodoc-atomic-{}", digest(&random)));
        prepare_directory(&directory).unwrap();
        let cache = NanoDocCache::persistent(directory.clone());
        let key = digest(b"synthetic");
        cache.write(&key, "json", &"old", 128).unwrap();
        assert!(cache.write(&key, "json", &"this exceeds the permitted size", 4).is_err());
        assert_eq!(cache.read(&key, "json", 128).unwrap().unwrap(), br#""old""#);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn clear_entry_removes_only_the_targeted_document_and_retains_other_entries() {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).unwrap();
        let directory = std::env::temp_dir().join(format!("nanodoc-clear-entry-{}", digest(&random)));
        prepare_directory(&directory).unwrap();
        let cache = NanoDocCache::persistent(directory.clone());
        let base_url = "https://example.test/nanodoc";
        let key_a = NanoDocCache::cache_key_for_base(base_url, b"doc-a", "account-a").unwrap();
        let key_b = NanoDocCache::cache_key_for_base(base_url, b"doc-b", "account-a").unwrap();
        for key in [&key_a, &key_b] {
            cache.write(key, "json", &"synthetic cached payload", 1024).unwrap();
            cache.write(key, "job", &Receipt { key: key.clone(), job_id: "7".into() }, 1024).unwrap();
        }
        assert_eq!(cache.clear_entry(base_url, b"doc-a", "account-a").unwrap(), 0);
        assert!(!directory.join(format!("{key_a}.json")).exists());
        assert!(!directory.join(format!("{key_a}.job")).exists());
        assert!(directory.join(format!("{key_b}.json")).exists());
        assert!(directory.join(format!("{key_b}.job")).exists());

        let guard = cache.lock(&key_b).unwrap();
        assert_eq!(cache.clear_entry(base_url, b"doc-b", "account-a").unwrap(), 1);
        assert!(directory.join(format!("{key_b}.json")).exists());
        drop(guard);
        assert_eq!(cache.clear_entry(base_url, b"doc-b", "account-a").unwrap(), 0);
        assert!(!directory.join(format!("{key_b}.json")).exists());
        assert!(!directory.join(format!("{key_b}.job")).exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn blank_credential_scope_is_empty() {
        assert_eq!(NanoDocCache::credential_scope(""), "");
        assert_eq!(NanoDocCache::credential_scope("   "), "");
        assert!(!NanoDocCache::credential_scope("token").is_empty());
    }
}
