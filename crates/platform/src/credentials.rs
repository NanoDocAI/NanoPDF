//! Owner-only local storage for opt-in remembered sign-ins.

use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

const MAX_SECRET: usize = 16 * 1024;
const STAGING_ATTEMPTS: usize = 16;

/// A small injectable boundary so UI tests never touch the user's real account file.
pub trait CredentialStore: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, String>;
    fn save(&self, secret: &[u8]) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// A bounded account file in NanoPDF's data directory, replaced atomically.
///
/// On Unix a newly written file is created with mode `0600`; on Windows it inherits the
/// per-user data directory's ACL. The file is deliberately not routed through Keychain,
/// Credential Manager or Secret Service, so launching NanoPDF never asks for keychain access.
pub struct FileCredentialStore {
    path: PathBuf,
}

impl FileCredentialStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl CredentialStore for FileCredentialStore {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("the saved NanoDoc sign-in could not be read: {error}")),
        };
        let metadata = file.metadata().map_err(|error| format!("the saved NanoDoc sign-in could not be inspected: {error}"))?;
        if !metadata.is_file() {
            return Err("the saved NanoDoc sign-in is not a regular file".into());
        }
        if metadata.len() == 0 {
            return Err("the saved NanoDoc sign-in is empty".into());
        }
        if metadata.len() > MAX_SECRET as u64 {
            return Err("the saved NanoDoc sign-in is too large".into());
        }
        let mut secret = Vec::with_capacity(metadata.len() as usize);
        file.take(MAX_SECRET as u64 + 1).read_to_end(&mut secret).map_err(|error| format!("the saved NanoDoc sign-in could not be read: {error}"))?;
        if secret.is_empty() {
            return Err("the saved NanoDoc sign-in is empty".into());
        }
        if secret.len() > MAX_SECRET {
            return Err("the saved NanoDoc sign-in is too large".into());
        }
        Ok(Some(secret))
    }

    fn save(&self, secret: &[u8]) -> Result<(), String> {
        if secret.is_empty() || secret.len() > MAX_SECRET {
            return Err("the NanoDoc sign-in data has an invalid size".into());
        }
        let directory = self.path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
        create_private_directory(directory).map_err(|error| format!("the NanoDoc sign-in folder could not be prepared: {error}"))?;

        let random = std::hash::RandomState::new();
        for index in 0..STAGING_ATTEMPTS {
            let suffix = std::hash::BuildHasher::hash_one(&random, index);
            let mut name = OsString::from(".");
            name.push(self.path.file_name().unwrap_or_else(|| std::ffi::OsStr::new("nanodoc-account")));
            name.push(format!(".{suffix:016x}.nanopdf-tmp"));
            let staging = self.path.with_file_name(name);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            let mut file = match options.open(&staging) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied && staging.symlink_metadata().is_ok() => continue,
                Err(error) => return Err(format!("the NanoDoc sign-in could not be prepared for saving: {error}")),
            };
            let result = file.write_all(secret).and_then(|()| file.sync_all());
            drop(file);
            let result = result.and_then(|()| std::fs::rename(&staging, &self.path));
            if result.is_err() {
                let _ = std::fs::remove_file(&staging);
            }
            return result.map_err(|error| format!("the NanoDoc sign-in could not be saved: {error}"));
        }
        Err("the NanoDoc sign-in could not be saved: no free temporary file name".into())
    }

    fn delete(&self) -> Result<(), String> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("the saved NanoDoc sign-in could not be removed: {error}")),
        }
    }
}

fn create_private_directory(directory: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(test: &str) -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let directory = std::env::temp_dir().join(format!("nanopdf-credentials-{}-{id}-{test}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).unwrap();
            Self(directory)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn account_round_trips_without_leaving_a_staging_file() {
        let fixture = Fixture::new("round-trip");
        let directory = fixture.0.join("settings");
        let path = directory.join("nanodoc-account.json");
        let store = FileCredentialStore::new(path.clone());
        assert_eq!(store.load().unwrap(), None);

        store.save(br#"{"refresh_token":"ort_synthetic"}"#).unwrap();
        assert_eq!(store.load().unwrap().unwrap(), br#"{"refresh_token":"ort_synthetic"}"#);
        let names: Vec<_> = std::fs::read_dir(&directory).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["nanodoc-account.json"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777, 0o700);
        }

        store.delete().unwrap();
        assert_eq!(store.load().unwrap(), None);
        store.delete().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn replacing_an_account_file_restores_owner_only_permissions_and_does_not_follow_links() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let fixture = Fixture::new("permissions");
        let directory = fixture.0.join("settings");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("nanodoc-account.json");
        let victim = fixture.0.join("do-not-change");
        std::fs::write(&victim, b"ORIGINAL").unwrap();
        symlink(&victim, &path).unwrap();

        let store = FileCredentialStore::new(path.clone());
        store.save(b"NEW CREDENTIAL").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"ORIGINAL");
        assert_eq!(std::fs::read(&path).unwrap(), b"NEW CREDENTIAL");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        store.save(b"REPLACED").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn hostile_sizes_are_refused_before_reading_or_writing() {
        let fixture = Fixture::new("bounds");
        let path = fixture.0.join("nanodoc-account.json");
        let store = FileCredentialStore::new(path.clone());

        assert!(store.save(&[]).is_err());
        assert!(store.save(&vec![b'x'; MAX_SECRET + 1]).is_err());
        assert!(!path.exists(), "invalid data creates no account file");

        std::fs::write(&path, vec![b'x'; MAX_SECRET + 1]).unwrap();
        assert!(store.load().unwrap_err().contains("too large"));
        std::fs::write(&path, []).unwrap();
        assert!(store.load().unwrap_err().contains("empty"));
    }
}
