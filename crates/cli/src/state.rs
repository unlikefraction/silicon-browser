//! Owner-only CLI state. The public library never reads this file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const STATE_FILE: &str = "state.json";
const SETTINGS_FILE: &str = "settings.json";
const MAX_STATE_BYTES: u64 = 1024 * 1024;

/// What `browser config` saves for every later command. Sign-ins are kept apart, by backend.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_backend_url: Option<String>,
}

impl Settings {
    pub fn load(root: &Path) -> io::Result<Self> {
        let Some(bytes) = read_private(root, SETTINGS_FILE)? else { return Ok(Self::default()) };
        serde_json::from_slice(&bytes).map_err(|error| {
            let path = root.join(SETTINGS_FILE);
            io::Error::new(io::ErrorKind::InvalidData, format!("{} cannot be read: {error}", path.display()))
        })
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        secure_home(root, true)?;
        write_private(root, SETTINGS_FILE, &serde_json::to_vec_pretty(self).map_err(io::Error::other)?)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default = "default_backend")]
    pub backend_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_id: Option<String>,
    /// A local login generation changes on setup, but survives ordinary refresh rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_generation: Option<String>,
    /// Services advertised by the backend when this credential was exchanged or refreshed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<String>,
}

impl State {
    pub fn load(home: &Path) -> io::Result<Self> {
        let Some(bytes) = read_private(home, STATE_FILE)? else { return Ok(Self::new_default()) };
        let mut state: Self =
            serde_json::from_slice(&bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        // Credentials from the previous identity service cannot be used with Accounts.
        if state.access_token.as_deref().is_some_and(|token| !silicon_browser::shared::accounts_access_token(token))
            || state.refresh_token.as_deref().is_some_and(|token| !token.starts_with("sar_"))
        {
            state.access_token = None;
            state.refresh_token = None;
            state.token_expires_at = None;
            state.identity_id = None;
            state.credential_generation = None;
            state.services.clear();
        }
        Ok(state)
    }

    fn new_default() -> Self {
        Self { backend_url: default_backend(), ..Self::default() }
    }

    /// Apply a field-level update to the latest state under an exclusive lock.
    ///
    /// Callers deliberately do not save a previously loaded `State` wholesale: another process
    /// may have rotated the refresh token since that snapshot was read.
    pub fn update(home: &Path, update: impl FnOnce(&mut Self)) -> io::Result<Self> {
        secure_home(home, true)?;
        let lock_path = home.join("state.lock");
        let lock = open_lock_file(&lock_path)?;
        lock.lock_exclusive()?;
        let result = (|| {
            let mut latest = Self::load(home)?;
            update(&mut latest);
            latest.write_atomic(home)?;
            Ok(latest)
        })();
        let _ = FileExt::unlock(&lock);
        result
    }

    fn write_atomic(&self, home: &Path) -> io::Result<()> {
        write_private(home, STATE_FILE, &serde_json::to_vec_pretty(self).map_err(io::Error::other)?)
    }

    pub fn token(&self) -> Option<String> {
        std::env::var("SB_AUTHTOKEN")
            .ok()
            .filter(|value| !value.trim().is_empty() && silicon_browser::shared::accounts_access_token(value))
            .or_else(|| self.access_token.clone())
    }

    pub fn stored_token(&self) -> Option<&str> {
        self.access_token.as_deref()
    }

    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_deref()
    }

    pub fn set_tokens(&mut self, access: String, refresh: Option<String>, expires_at: Option<String>) {
        self.access_token = Some(access);
        self.refresh_token = refresh;
        self.token_expires_at = expires_at;
    }

    pub fn clear_login(&mut self) {
        self.access_token = None;
        self.refresh_token = None;
        self.token_expires_at = None;
        self.identity_id = None;
        self.credential_generation = None;
        self.services.clear();
    }

    pub fn consume_refresh_token(&mut self) {
        self.refresh_token = None;
    }

    pub fn has_environment_access_token() -> bool {
        std::env::var("SB_AUTHTOKEN")
            .is_ok_and(|value| !value.trim().is_empty() && silicon_browser::shared::accounts_access_token(&value))
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("State")
            .field("backend_url", &self.backend_url)
            .field("access_token", &self.access_token.as_ref().map(|_| "[REDACTED]"))
            .field("refresh_token", &self.refresh_token.as_ref().map(|_| "[REDACTED]"))
            .field("token_expires_at", &self.token_expires_at)
            .field("identity_id", &self.identity_id)
            .field("services", &self.services)
            .finish()
    }
}

/// The bytes of an owner-only file, or `None` when there is none.
fn read_private(home: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
    let mut file = match secure_home(home, false).and_then(|_| open_existing_state(&home.join(name))) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if file.metadata()?.len() > MAX_STATE_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "CLI state exceeds 1 MiB"));
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file).take(MAX_STATE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "CLI state exceeds 1 MiB"));
    }
    Ok(Some(bytes))
}

/// Replace an owner-only file as a whole, so another process never reads half of it.
fn write_private(home: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let (temporary, mut file) = create_temporary_state(home)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        let target = home.join(name);
        reject_symlink_or_special_target(&target)?;
        fs::rename(&temporary, target)?;
        sync_directory(home)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn default_home() -> PathBuf {
    std::env::var_os("SB_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("SILICON_HOME").map(|home| PathBuf::from(home).join(".silicon-browser")))
        .or_else(|| dirs::home_dir().map(|home| home.join(".silicon-browser")))
        .unwrap_or_else(|| PathBuf::from(".silicon-browser"))
}

/// Partition credentials and refresh locks by the normalized API base URL.
/// Legacy credentials are copied once, only into their own issuer's partition. The legacy
/// file is retained for rollback; an existing partition always wins, including a signed-out one.
pub fn home_for_backend(root: &Path, backend: &str) -> io::Result<PathBuf> {
    let normalize = |value: &str| silicon_browser::normalize_backend_url(value).map_err(io::Error::other);
    let backend = normalize(backend)?;
    let hash: String = Sha256::digest(backend.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    secure_home(root, true)?;
    let partitions = root.join("backends");
    secure_home(&partitions, true)?;
    let home = partitions.join(hash);
    secure_home(&home, true)?;
    let lock = open_lock_file(&root.join("migration.lock"))?;
    lock.lock_exclusive()?;
    let result = (|| {
        if fs::symlink_metadata(home.join(STATE_FILE)).is_ok() {
            let existing = State::load(&home)?;
            if normalize(&existing.backend_url)? != backend {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "stored credentials belong to another backend"));
            }
        } else {
            let mut initial = State { backend_url: backend.clone(), ..State::default() };
            if fs::symlink_metadata(root.join(STATE_FILE)).is_ok() {
                let legacy = State::load(root)?;
                if normalize(&legacy.backend_url).is_ok_and(|value| value == backend) {
                    initial = legacy;
                    initial.backend_url.clone_from(&backend);
                }
            }
            // Use the partition's ordinary state lock too, so migration cannot race setup.
            State::update(&home, |state| *state = initial)?;
        }
        Ok(home)
    })();
    let _ = FileExt::unlock(&lock);
    result
}

/// A distinct lock keeps refresh-token rotation single-flight across simultaneous CLI calls.
pub fn refresh_lock(home: &Path) -> io::Result<File> {
    secure_home(home, true)?;
    let file = open_lock_file(&home.join("refresh.lock"))?;
    file.lock_exclusive()?;
    Ok(file)
}

fn default_backend() -> String {
    silicon_browser::DEFAULT_BACKEND_URL.into()
}

pub(crate) fn secure_home(path: &Path, create: bool) -> io::Result<File> {
    if path.as_os_str().is_empty()
        || path.file_name().is_none()
        || matches!(path.file_name(), Some(name) if name == "." || name == "..")
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "SB_HOME must name a dedicated directory"));
    }
    match open_directory_no_follow(path) {
        Ok(directory) => return validate_home_directory(directory),
        Err(error) if error.kind() != io::ErrorKind::NotFound || !create => return Err(error),
        Err(_) => {}
    }
    #[cfg(windows)]
    let created = windows::create_directory(path);
    #[cfg(not(windows))]
    let created = {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(path)
    };
    match created {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    validate_home_directory(open_directory_no_follow(path)?)
}

fn open_directory_no_follow(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS opens directories; OPEN_REPARSE_POINT avoids junctions.
        options.custom_flags(0x02000000 | 0x00200000);
    }
    #[cfg(not(any(unix, windows)))]
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "SB_HOME must not be a symlink"));
    }
    options.open(path)
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    let _directory = secure_home(path, false)?;
    // Windows does not support FlushFileBuffers on directory handles. File contents are
    // flushed before atomic replacement on every platform.
    #[cfg(unix)]
    _directory.sync_all()?;
    Ok(())
}

fn validate_home_directory(directory: File) -> io::Result<File> {
    let metadata = directory.metadata()?;
    reject_reparse_point(&metadata)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "SB_HOME must be a directory"));
    }
    #[cfg(windows)]
    windows::validate_private(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "SB_HOME must be owned by the current user"));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SB_HOME permissions must be 0700 or stricter",
            ));
        }
    }
    Ok(directory)
}

pub(crate) fn open_existing_state(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    add_no_follow_flags(&mut options);
    let file = options.open(path)?;
    validate_private_regular_file(&file, "state file")?;
    Ok(file)
}

pub(crate) fn open_lock_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    add_no_follow_flags(&mut options);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    validate_private_regular_file(&file, "lock file")?;
    Ok(file)
}

fn create_temporary_state(home: &Path) -> io::Result<(PathBuf, File)> {
    for _ in 0..4 {
        let path = home.join(format!(".{STATE_FILE}.{}.tmp", uuid::Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.create_new(true).read(true).write(true);
        add_no_follow_flags(&mut options);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => {
                validate_private_regular_file(&file, "temporary state file")?;
                return Ok((path, file));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "could not allocate a unique state file"))
}

pub(crate) fn reject_symlink_or_special_target(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "state target must be a regular non-symlink file"))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn add_no_follow_flags(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
}

fn reject_reparse_point(_metadata: &fs::Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if _metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "private state must not be a reparse point"));
        }
    }
    Ok(())
}

pub(crate) fn validate_private_regular_file(file: &File, label: &str) -> io::Result<()> {
    let metadata = file.metadata()?;
    reject_reparse_point(&metadata)?;
    if !metadata.is_file() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{label} must be a regular file")));
    }
    #[cfg(windows)]
    windows::validate_private(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.uid() != unsafe { libc::geteuid() } || metadata.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{label} must be owned by the current user and not hard-linked"),
            ));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{label} must be owner-only")));
        }
    }
    Ok(())
}

#[cfg(windows)]
#[path = "state_windows.rs"]
mod windows;

#[cfg(test)]
mod tests {
    use super::*;

    /// Test group: issuer partitioning never sends a different server's saved credentials.
    #[test]
    fn settings_are_private_and_damage_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sb");
        assert_eq!(Settings::load(&root).unwrap(), Settings::default());
        assert!(!root.exists(), "reading creates nothing");
        let saved = Settings { browser_backend_url: Some("https://backend.example".into()) };
        saved.save(&root).unwrap();
        assert_eq!(Settings::load(&root).unwrap(), saved);
        let text = fs::read_to_string(root.join(SETTINGS_FILE)).unwrap();
        assert!(text.contains(r#""browser-backend-url": "https://backend.example""#), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(root.join(SETTINGS_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        for damaged in ["not json", r#"{"browser-backend-ulr":"https://typo.example"}"#] {
            fs::write(root.join(SETTINGS_FILE), damaged).unwrap();
            let error = Settings::load(&root).unwrap_err().to_string();
            assert!(error.contains("settings.json"), "{error}");
        }
    }

    #[test]
    fn backend_partitions_normalize_and_migrate_only_the_matching_issuer() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sb");
        State::update(&root, |state| {
            state.backend_url = "https://ONE.example:443/".into();
            state.set_tokens("jwt.legacy.signature".into(), Some("sar_legacy".into()), None);
        })
        .unwrap();
        let other = home_for_backend(&root, "https://two.example").unwrap();
        assert!(State::load(&other).unwrap().stored_token().is_none());
        let matching = home_for_backend(&root, "https://one.example").unwrap();
        assert_ne!(other, matching);
        assert_eq!(matching, home_for_backend(&root, "https://ONE.example:443/").unwrap());
        assert_eq!(State::load(&matching).unwrap().stored_token(), Some("jwt.legacy.signature"));
        State::update(&matching, |state| {
            state.access_token = None;
            state.refresh_token = None;
        })
        .unwrap();
        home_for_backend(&root, "https://one.example").unwrap();
        assert!(State::load(&matching).unwrap().stored_token().is_none());
        assert!(home_for_backend(&root, "https://user:secret@one.example").is_err());
        assert!(home_for_backend(&root, "http://public.example").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn backend_partition_refuses_a_symlinked_parent() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("sb");
        secure_home(&root, true).unwrap();
        std::os::unix::fs::symlink(directory.path(), root.join("backends")).unwrap();
        assert!(home_for_backend(&root, "https://one.example").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn junction_home_is_rejected_without_touching_its_target() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        let junction = directory.path().join("junction");
        fs::create_dir(&target).unwrap();
        assert!(
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&junction)
                .arg(&target)
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(State::load(&junction).is_err());
        assert!(State::update(&junction, |_| {}).is_err());
        assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn windows_state_rejects_broad_access_and_hard_links() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("sb");
        State::update(&home, |_| {}).unwrap();
        let state = home.join(STATE_FILE);
        let link = directory.path().join("linked-state");
        fs::hard_link(&state, &link).unwrap();
        assert!(State::load(&home).is_err());
        fs::remove_file(link).unwrap();
        let icacls = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/icacls.exe");
        assert!(
            std::process::Command::new(icacls)
                .arg(&state)
                .args(["/grant", "*S-1-1-0:F"])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(State::load(&home).is_err());
    }

    /// Test group: CLI state is atomic, reloadable, and owner-only.
    #[test]
    fn state_round_trips_without_broad_permissions() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("sb");
        let mut state = State { backend_url: "http://127.0.0.1:8080".into(), ..State::default() };
        state.set_tokens("jwt.secret.signature".into(), Some("sar_secret".into()), None);
        State::update(&home, |saved| *saved = state.clone()).unwrap();
        let loaded = State::load(&home).unwrap();
        assert_eq!(loaded.stored_token(), Some("jwt.secret.signature"));
        assert_eq!(loaded.refresh_token(), Some("sar_secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(home.join(STATE_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn legacy_workspace_metadata_does_not_discard_a_valid_login() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("state");
        State::update(&home, |state| {
            state.set_tokens(
                "jwt.persisted.signature".into(),
                Some("sar_persisted".into()),
                Some("2099-01-01T00:00:00Z".into()),
            );
            state.identity_id = Some("11111111-1111-4111-8111-111111111111".into());
            state.credential_generation = Some("existing-login".into());
        })
        .unwrap();
        let path = home.join(STATE_FILE);
        let mut legacy: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        legacy["org_id"] = serde_json::json!("browser");
        legacy["last_command"] = serde_json::json!("private activity");
        legacy["last_session_id"] = serde_json::json!("session-old");
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let loaded = State::update(&home, |_| {}).unwrap();
        assert_eq!(loaded.stored_token(), Some("jwt.persisted.signature"));
        assert_eq!(loaded.refresh_token(), Some("sar_persisted"));
        assert_eq!(loaded.credential_generation.as_deref(), Some("existing-login"));
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(saved.get("org_id").is_none());
        assert!(saved.get("last_command").is_none());
        assert!(saved.get("last_session_id").is_none());
    }

    /// Test group: no state operation follows an attacker-controlled SB_HOME symlink.
    #[cfg(unix)]
    #[test]
    fn symlinked_home_is_rejected() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let directory = tempfile::tempdir().unwrap();
        let real_home = directory.path().join("real-home");
        fs::create_dir(&real_home).unwrap();
        fs::set_permissions(&real_home, fs::Permissions::from_mode(0o700)).unwrap();
        let linked_home = directory.path().join("linked-home");
        symlink(&real_home, &linked_home).unwrap();
        assert!(State::load(&linked_home).is_err());
        assert!(State::update(&linked_home, |_| {}).is_err());
        assert!(!real_home.join(STATE_FILE).exists());
    }

    /// Test group: state and lock files are opened without following symlinks, leaving the
    /// symlink target byte-for-byte untouched.
    #[cfg(unix)]
    #[test]
    fn symlinked_state_and_lock_files_cannot_be_clobbered() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("sb");
        let victim = directory.path().join("victim");
        fs::write(&victim, b"do not change").unwrap();

        State::update(&home, |_| {}).unwrap();
        fs::remove_file(home.join(STATE_FILE)).unwrap();
        symlink(&victim, home.join(STATE_FILE)).unwrap();
        assert!(State::load(&home).is_err());
        assert!(State::update(&home, |_| {}).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"do not change");

        fs::remove_file(home.join(STATE_FILE)).unwrap();
        fs::remove_file(home.join("state.lock")).unwrap();
        symlink(&victim, home.join("state.lock")).unwrap();
        assert!(State::update(&home, |_| {}).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"do not change");
    }

    /// Test group: refresh serialization uses the same no-follow lock policy as state updates.
    #[cfg(unix)]
    #[test]
    fn symlinked_refresh_lock_is_rejected() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("sb");
        State::update(&home, |_| {}).unwrap();
        let victim = directory.path().join("victim");
        fs::write(&victim, b"do not change").unwrap();
        symlink(&victim, home.join("refresh.lock")).unwrap();
        assert!(refresh_lock(&home).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"do not change");
    }
}
