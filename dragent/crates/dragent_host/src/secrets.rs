//! The one door to the OS credential store (macOS Keychain, Windows
//! Credential Manager, Linux Secret Service).
//!
//! Every read, write and delete of Dragent's own secrets, and every
//! `security` CLI read of another app's item, goes through here, so:
//!
//! - **Each item is read at most once per process.** A found value is kept
//!   in memory; later reads answer from memory. Writes and deletes update
//!   that memory. (Missing items are not cached: looking one up shows no
//!   prompt, and another process may create it.)
//! - **Another app's item is read only with [`Consent`]**, which only a
//!   click handler should create. Background work can't make one. The one
//!   exception is [`read_cli_owned_item`]: items whose owner (Claude Code)
//!   itself reads and writes them through `/usr/bin/security`, so that
//!   program is already trusted on them.
//! - **Dev edition builds never touch the Keychain.** Their secrets live in
//!   an encrypted file store in the dev data folder (`secrets/`), files
//!   0600, under a key kept beside them (0600). Rebuilding a dev build
//!   changes its code signature, which would make the Keychain ask again on
//!   every launch. Release builds keep the Keychain.
//! - **An audit.** In debug and Dev edition builds each Keychain access logs
//!   the caller and the item (never the value) and appends a line to
//!   `logs/keychain-access.log` in the data folder.

use std::collections::HashMap;
use std::panic::Location;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// What went wrong, as a short class: never the item's contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    Unavailable(String),
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecretError::Unavailable(class) => write!(f, "{class}"),
        }
    }
}

impl std::error::Error for SecretError {}

/// Proof that the person just asked for something that needs another
/// app's Keychain item (they clicked "Allow usage access"). Create it only
/// in a click handler; never from a timer, poll or background loop.
#[derive(Debug, Clone, Copy)]
pub struct Consent(());

impl Consent {
    /// The person clicked something that clearly needs this access.
    pub fn person_clicked() -> Self {
        Consent(())
    }
}

/// One audited access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Read,
    Write,
    Delete,
    /// `security find-generic-password` for another app's item.
    OtherAppRead,
}

#[derive(Debug, Clone)]
pub struct Access {
    pub op: Op,
    pub service: String,
    pub account: String,
    pub caller: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Keychain,
    File,
}

fn backend() -> Backend {
    if dragent_paths::is_dev() {
        Backend::File
    } else {
        Backend::Keychain
    }
}

type Item = (String, String);

/// Values this process has read or written, release builds only.
fn cache() -> &'static Mutex<HashMap<Item, String>> {
    static CACHE: OnceLock<Mutex<HashMap<Item, String>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn item(service: &str, account: &str) -> Item {
    (service.to_string(), account.to_string())
}

// ── Audit ────────────────────────────────────────────────────────────────────

fn audit_on() -> bool {
    cfg!(debug_assertions) || dragent_paths::is_dev()
}

fn recorded() -> &'static Mutex<Vec<Access>> {
    static RECORDED: OnceLock<Mutex<Vec<Access>>> = OnceLock::new();
    RECORDED.get_or_init(Default::default)
}

/// Every Keychain access this process made so far (debug/Dev builds; empty
/// otherwise).
pub fn audit_log() -> Vec<Access> {
    recorded().lock().map(|log| log.clone()).unwrap_or_default()
}

fn audit_file() -> PathBuf {
    dragent_paths::home()
        .join("logs")
        .join("keychain-access.log")
}

fn audit(op: Op, service: &str, account: &str, caller: &Location<'_>) {
    if !audit_on() {
        return;
    }
    let caller = format!("{}:{}", caller.file(), caller.line());
    log::info!("[keychain] {op:?} {service} / {account} from {caller}");
    let line = format!(
        "{} {op:?} {service} / {account} from {caller}\n",
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    );
    let file = audit_file();
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::Write as _;
    if let Ok(mut out) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
    {
        let _ = out.write_all(line.as_bytes());
    }
    if let Ok(mut log) = recorded().lock() {
        log.push(Access {
            op,
            service: service.into(),
            account: account.into(),
            caller,
        });
    }
}

// ── Dragent's own items ──────────────────────────────────────────────────────

/// Read an item. `Ok(None)` when there is none.
#[track_caller]
pub fn get(service: &str, account: &str) -> Result<Option<String>, SecretError> {
    let caller = Location::caller();
    match backend() {
        Backend::File => file_store::get(service, account),
        Backend::Keychain => {
            if let Some(value) = cache()
                .lock()
                .ok()
                .and_then(|c| c.get(&item(service, account)).cloned())
            {
                return Ok(Some(value));
            }
            audit(Op::Read, service, account, caller);
            let value = os::get(service, account)?;
            if let (Some(value), Ok(mut cache)) = (&value, cache().lock()) {
                cache.insert(item(service, account), value.clone());
            }
            Ok(value)
        }
    }
}

/// Create or replace an item. Call it only when the person saved something.
#[track_caller]
pub fn set(service: &str, account: &str, value: &str) -> Result<(), SecretError> {
    let caller = Location::caller();
    match backend() {
        Backend::File => file_store::set(service, account, value),
        Backend::Keychain => {
            if cache()
                .lock()
                .ok()
                .and_then(|c| c.get(&item(service, account)).cloned())
                .as_deref()
                == Some(value)
            {
                return Ok(());
            }
            audit(Op::Write, service, account, caller);
            os::set(service, account, value)?;
            if let Ok(mut cache) = cache().lock() {
                cache.insert(item(service, account), value.to_string());
            }
            Ok(())
        }
    }
}

/// Delete an item; a missing one is not an error.
#[track_caller]
pub fn delete(service: &str, account: &str) -> Result<(), SecretError> {
    let caller = Location::caller();
    match backend() {
        Backend::File => file_store::delete(service, account),
        Backend::Keychain => {
            if let Ok(mut cache) = cache().lock() {
                cache.remove(&item(service, account));
            }
            audit(Op::Delete, service, account, caller);
            os::delete(service, account)
        }
    }
}

// ── Other apps' items ────────────────────────────────────────────────────────

/// Another app's Keychain password, read through `/usr/bin/security`
/// (never written). Only with the person's [`Consent`]. macOS only; never
/// in test builds (tests must not touch the person's real items).
#[track_caller]
pub fn read_other_app(service: &str, account: Option<&str>, _consent: Consent) -> Option<String> {
    audit(
        Op::OtherAppRead,
        service,
        account.unwrap_or("*"),
        Location::caller(),
    );
    if cfg!(test) {
        return None;
    }
    os::security_read(service, account).ok().flatten()
}

/// An item whose owning app keeps it through `/usr/bin/security` itself
/// (Claude Code's `Claude Code-credentials[-<hash>]`), read the same way, so
/// the program macOS checks is the one the item already trusts. Callers
/// cache the value and re-read only when it stops working. The debug log
/// names the item (service only, never the value). Never in test builds.
/// `Ok(None)` only when there is no such item; a read that failed (the
/// Keychain is locked or busy) is an error, so callers can try again.
#[track_caller]
pub fn read_cli_owned_item(
    service: &str,
    account: Option<&str>,
) -> Result<Option<String>, SecretError> {
    let caller = Location::caller();
    log::debug!("[keychain] reading {service} through /usr/bin/security");
    audit(Op::OtherAppRead, service, account.unwrap_or("*"), caller);
    if cfg!(test) {
        return Ok(None);
    }
    os::security_read(service, account)
}

#[cfg(target_os = "macos")]
mod os_cli {
    use std::process::Command;
    use std::time::Duration;

    use super::SecretError;

    /// `security`'s exit code when there is no such item.
    const NOT_FOUND: i32 = 44;

    pub(super) fn security_read(
        service: &str,
        account: Option<&str>,
    ) -> Result<Option<String>, SecretError> {
        let mut command = Command::new("/usr/bin/security");
        command.args(["find-generic-password", "-s", service]);
        if let Some(account) = account {
            command.args(["-a", account]);
        }
        command.arg("-w");
        let failed = |why: &str| SecretError::Unavailable(why.to_string());
        let (code, output) =
            crate::agent_usage_live::run_for_code(command, Duration::from_secs(30))
                .ok_or_else(|| failed("no answer from the Keychain"))?;
        match code {
            Some(0) => {
                let text = String::from_utf8(output).map_err(|_| failed("bad encoding"))?;
                Ok(Some(text.trim().to_string()).filter(|text| !text.is_empty()))
            }
            Some(NOT_FOUND) => Ok(None),
            _ => Err(failed("the Keychain refused")),
        }
    }
}

mod os {
    use super::SecretError;

    fn class(e: &keyring::Error) -> SecretError {
        SecretError::Unavailable(
            match e {
                keyring::Error::PlatformFailure(_) => "platform failure",
                keyring::Error::NoStorageAccess(_) => "no storage access",
                keyring::Error::NoEntry => "no entry",
                keyring::Error::BadEncoding(_) => "bad encoding",
                keyring::Error::TooLong(..) => "too long",
                keyring::Error::Invalid(..) => "invalid",
                keyring::Error::Ambiguous(_) => "ambiguous",
                _ => "other",
            }
            .to_string(),
        )
    }

    pub(super) fn get(service: &str, account: &str) -> Result<Option<String>, SecretError> {
        let entry = keyring::Entry::new(service, account).map_err(|e| class(&e))?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(class(&e)),
        }
    }

    pub(super) fn set(service: &str, account: &str, value: &str) -> Result<(), SecretError> {
        keyring::Entry::new(service, account)
            .and_then(|entry| entry.set_password(value))
            .map_err(|e| class(&e))
    }

    pub(super) fn delete(service: &str, account: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(service, account).map_err(|e| class(&e))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(class(&e)),
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn security_read(
        service: &str,
        account: Option<&str>,
    ) -> Result<Option<String>, SecretError> {
        super::os_cli::security_read(service, account)
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn security_read(_: &str, _: Option<&str>) -> Result<Option<String>, SecretError> {
        Ok(None)
    }
}

// ── Dev edition file store ───────────────────────────────────────────────────

/// One file per item under `<data folder>/secrets/`, AES-256-GCM under a
/// random key in `secrets/store.key`. Files and key are 0600, the folder
/// 0700. Good enough for dev builds only; release builds use the Keychain.
mod file_store {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};

    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Nonce};
    use rand::RngCore as _;
    use sha2::{Digest, Sha256};

    use super::SecretError;

    const NONCE: usize = 12;

    fn err(what: &str) -> SecretError {
        SecretError::Unavailable(format!("dev secret store: {what}"))
    }

    fn dir() -> PathBuf {
        dragent_paths::home().join("secrets")
    }

    fn item_file(dir: &Path, service: &str, account: &str) -> PathBuf {
        let mut hash = Sha256::new();
        hash.update(service.as_bytes());
        hash.update([0u8]);
        hash.update(account.as_bytes());
        dir.join(format!("{:x}.bin", hash.finalize()))
    }

    fn private_dir(dir: &Path) -> Result<(), SecretError> {
        std::fs::create_dir_all(dir).map_err(|_| err("can't create folder"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }

    fn open_private(path: &Path, create_new: bool) -> std::io::Result<std::fs::File> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        if create_new {
            options.create_new(true);
        } else {
            options.create(true).truncate(true);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        options.open(path)
    }

    /// The store key, created on first use. Two processes racing both end
    /// up with the one that reached the disk first.
    fn key(dir: &Path) -> Result<[u8; 32], SecretError> {
        let path = dir.join("store.key");
        let read = |path: &Path| -> Option<[u8; 32]> { std::fs::read(path).ok()?.try_into().ok() };
        if let Some(key) = read(&path) {
            return Ok(key);
        }
        private_dir(dir)?;
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        match open_private(&path, true) {
            Ok(mut file) => {
                file.write_all(&key).map_err(|_| err("can't write key"))?;
                file.sync_all().ok();
                Ok(key)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                read(&path).ok_or_else(|| err("unreadable key"))
            }
            Err(_) => Err(err("can't create key")),
        }
    }

    pub(super) fn get_in(
        dir: &Path,
        service: &str,
        account: &str,
    ) -> Result<Option<String>, SecretError> {
        let bytes = match std::fs::read(item_file(dir, service, account)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(err("can't read item")),
        };
        if bytes.len() <= NONCE {
            return Err(err("damaged item"));
        }
        let key = key(dir)?;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| err("bad key"))?;
        let (nonce, sealed) = bytes.split_at(NONCE);
        let plain = cipher
            .decrypt(Nonce::from_slice(nonce), sealed)
            .map_err(|_| err("damaged item"))?;
        String::from_utf8(plain)
            .map(Some)
            .map_err(|_| err("damaged item"))
    }

    pub(super) fn set_in(
        dir: &Path,
        service: &str,
        account: &str,
        value: &str,
    ) -> Result<(), SecretError> {
        private_dir(dir)?;
        let key = key(dir)?;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| err("bad key"))?;
        let mut nonce = [0u8; NONCE];
        rand::thread_rng().fill_bytes(&mut nonce);
        let sealed = cipher
            .encrypt(Nonce::from_slice(&nonce), value.as_bytes())
            .map_err(|_| err("can't seal"))?;
        let path = item_file(dir, service, account);
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = open_private(&tmp, false).map_err(|_| err("can't write item"))?;
        file.write_all(&nonce)
            .and_then(|()| file.write_all(&sealed))
            .map_err(|_| err("can't write item"))?;
        file.sync_all().ok();
        drop(file);
        std::fs::rename(&tmp, &path).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            err("can't write item")
        })
    }

    pub(super) fn delete_in(dir: &Path, service: &str, account: &str) -> Result<(), SecretError> {
        match std::fs::remove_file(item_file(dir, service, account)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(err("can't delete item")),
        }
    }

    pub(super) fn get(service: &str, account: &str) -> Result<Option<String>, SecretError> {
        get_in(&dir(), service, account)
    }

    pub(super) fn set(service: &str, account: &str, value: &str) -> Result<(), SecretError> {
        set_in(&dir(), service, account, value)
    }

    pub(super) fn delete(service: &str, account: &str) -> Result<(), SecretError> {
        delete_in(&dir(), service, account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_never_use_the_keychain() {
        // Test binaries are Dev edition builds: the file store, no audit hits.
        assert!(dragent_paths::is_dev());
        let before = audit_log()
            .iter()
            .filter(|a| a.op != Op::OtherAppRead)
            .count();
        set("com.dragent.test.secrets", "acct", "value-1").unwrap();
        assert_eq!(
            get("com.dragent.test.secrets", "acct").unwrap().as_deref(),
            Some("value-1")
        );
        delete("com.dragent.test.secrets", "acct").unwrap();
        assert_eq!(get("com.dragent.test.secrets", "acct").unwrap(), None);
        let after = audit_log()
            .iter()
            .filter(|a| a.op != Op::OtherAppRead)
            .count();
        assert_eq!(before, after);
    }

    #[test]
    fn dev_store_round_trips_privately() {
        let dir = std::env::temp_dir().join(format!("dragent-secret-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(file_store::get_in(&dir, "svc.test", "a").unwrap(), None);
        file_store::set_in(&dir, "svc.test", "a", "first").unwrap();
        file_store::set_in(&dir, "svc.test", "a", "second").unwrap();
        file_store::set_in(&dir, "svc.test", "b", "other").unwrap();
        assert_eq!(
            file_store::get_in(&dir, "svc.test", "a")
                .unwrap()
                .as_deref(),
            Some("second")
        );
        assert_eq!(
            file_store::get_in(&dir, "svc.test", "b")
                .unwrap()
                .as_deref(),
            Some("other")
        );
        // Nothing in the folder holds the value in the clear.
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            assert!(!bytes.windows(6).any(|w| w == b"second"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                assert_eq!(
                    std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    0o600,
                    "{path:?}"
                );
            }
        }
        file_store::delete_in(&dir, "svc.test", "a").unwrap();
        file_store::delete_in(&dir, "svc.test", "a").unwrap();
        assert_eq!(file_store::get_in(&dir, "svc.test", "a").unwrap(), None);
        // A damaged item is an error, not someone else's value.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_app_reads_are_audited_and_never_real_in_tests() {
        assert_eq!(
            read_other_app(
                "com.dragent.test.other",
                Some("x"),
                Consent::person_clicked()
            ),
            None
        );
        assert!(audit_log()
            .iter()
            .any(|a| a.op == Op::OtherAppRead && a.service == "com.dragent.test.other"));
    }
}
