//! Background auto-update, modeled on Warp's updater (see dev/warp
//! app/src/autoupdate) but deliberately smaller:
//!
//!   check `latest.json` → compare versions → download the platform asset →
//!   apply (macOS: atomic bundle swap now, new version on next launch;
//!          Windows: stage the Inno Setup installer, run it silently when the
//!          person clicks "Restart to update", and relaunch).
//!
//! Manifest URL resolution (same pattern as `api::backend_url`):
//!   1. `DRAGENT_UPDATE_MANIFEST_URL` (runtime env — dev/testing)
//!   2. `DRAGENT_UPDATE_MANIFEST_URL_DEFAULT` (baked by release CI)
//!   3. none → updater disabled.
//!
//! Safety rails: disabled in debug builds unless the runtime env var is set,
//! disabled entirely by `DRAGENT_NO_AUTOUPDATE=1`, and macOS only applies when
//! the app actually runs from a writable `.app` bundle (so `cargo run` and
//! translocated/quarantined copies are never touched).

#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(target_os = "macos", windows, test))]
mod signature;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_authenticode;

#[cfg(windows)]
pub use windows::apply_pending_on_startup;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use parking_lot::Mutex;

mod state;
pub use state::{short_version, tooltip, CheckError, UpdateState, UPDATED_FADE, UPDATED_SHOW};

/// Checked again this often while the app runs.
const CHECK_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);
/// The first check runs as soon as the app is up…
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(0);
/// …unless this run is the first on a new version: then a little later,
/// so the "updated" confirmation isn't replaced straight away.
const FIRST_CHECK_DELAY_AFTER_UPDATE: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// How long "Restart to update" spends looking for something newer than
/// the staged version before it restarts.
const SUPERSEDE_TIMEOUT: Duration = Duration::from_secs(2);

static MACHINE: Lazy<Mutex<state::Machine>> = Lazy::new(|| Mutex::new(state::Machine::default()));
static CHECK_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

/// What the update control shows now.
pub fn update_state() -> UpdateState {
    MACHINE.lock().snapshot(Instant::now())
}

/// Changes whenever the update control's look changes, so a window can
/// redraw only then.
pub fn generation() -> u64 {
    MACHINE.lock().generation()
}

/// How long the "updated" confirmation has shown, while it shows.
pub fn updated_elapsed() -> Option<Duration> {
    MACHINE.lock().updated_elapsed(Instant::now())
}

/// What a check started by hand found, for the notice it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Nothing newer than the running version.
    UpToDate(String),
    /// No connection.
    Offline,
    /// Updates are off in this build or on this computer (why).
    Disabled(String),
    /// A version is already downloaded and waits for a restart.
    Staged(String),
    /// A check is already running.
    Busy,
    /// A newer version was found and is downloading.
    Found(String),
    /// The check failed (the control shows the error too).
    Failed(String),
}

impl CheckOutcome {
    /// The notice for a check started by hand: a title and a line, or
    /// nothing when the update control already shows the result.
    pub fn words(&self) -> Option<(String, String)> {
        Some(match self {
            CheckOutcome::UpToDate(version) => (
                crate::i18n::translate("autoupdate.check.up-to-date", "You're up to date!"),
                crate::i18n::translate_fmt("autoupdate.check.latest-version", "Version {version} is the latest version.", &[("version", version)]),
            ),
            CheckOutcome::Offline => (
                crate::i18n::translate("autoupdate.check.offline-title", "No internet connection"),
                crate::i18n::translate("autoupdate.check.offline-line", "Unable to check for updates. Please check your internet connection."),
            ),
            CheckOutcome::Disabled(reason) => (crate::i18n::translate("autoupdate.check.disabled-title", "Updates are off"), reason.clone()),
            CheckOutcome::Staged(version) => (
                crate::i18n::translate("autoupdate.check.staged-title", "An update is ready to install"),
                crate::i18n::translate_fmt("autoupdate.check.staged-line", "Version {version} installs when you restart from the update button.", &[("version", version)]),
            ),
            CheckOutcome::Busy => (
                crate::i18n::translate("autoupdate.check.busy-title", "Already checking for updates"),
                crate::i18n::translate("autoupdate.check.busy-line", "The result shows in the rail when it's in."),
            ),
            CheckOutcome::Found(_) => return None,
            CheckOutcome::Failed(_) => (
                crate::i18n::translate("autoupdate.check.failed-title", "Failed to check for updates"),
                crate::i18n::translate("autoupdate.check.failed-line", "Please try again later."),
            ),
        })
    }

    /// The notice is good news, bad news, or neither.
    pub fn tone(&self) -> NoticeTone {
        match self {
            CheckOutcome::UpToDate(_) | CheckOutcome::Staged(_) | CheckOutcome::Found(_) => {
                NoticeTone::Good
            }
            CheckOutcome::Offline | CheckOutcome::Failed(_) => NoticeTone::Bad,
            CheckOutcome::Disabled(_) | CheckOutcome::Busy => NoticeTone::Neutral,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    Good,
    Bad,
    Neutral,
}

/// Why this build never checks, if it doesn't.
fn disabled_reason() -> Option<String> {
    if std::env::var_os("DRAGENT_NO_AUTOUPDATE").is_some() {
        return Some(crate::i18n::translate("autoupdate.disabled.env-off", "Updates are turned off by DRAGENT_NO_AUTOUPDATE."));
    }
    if cfg!(debug_assertions) && std::env::var_os("DRAGENT_UPDATE_MANIFEST_URL").is_none() {
        return Some(crate::i18n::translate("autoupdate.disabled.dev-off", "Updates are off in development builds."));
    }
    if !cfg!(any(target_os = "macos", windows)) {
        return Some(crate::i18n::translate("autoupdate.disabled.platform-off", "Updates install on macOS and Windows only for now."));
    }
    if manifest_url().is_none() {
        return Some(crate::i18n::translate("autoupdate.disabled.no-source", "This build has no update source."));
    }
    None
}

/// Check now, quietly: the control shows what it finds. The normal
/// background loop still checks on its own schedule.
pub fn request_check() {
    if CHECK_IN_PROGRESS.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        if disabled_reason().is_none() {
            if let Some(url) = manifest_url() {
                let _ = run_check(&url, false, &mut |_| {});
            }
        }
        CHECK_IN_PROGRESS.store(false, Ordering::Release);
    });
}

/// "Check for updates" chosen by hand: check now and say what was found.
pub fn check_interactive() -> futures::channel::oneshot::Receiver<CheckOutcome> {
    let (sender, receiver) = futures::channel::oneshot::channel();
    if let Some(reason) = disabled_reason() {
        let _ = sender.send(CheckOutcome::Disabled(reason));
        return receiver;
    }
    if let UpdateState::Ready(version) | UpdateState::Installing(version) = update_state() {
        let _ = sender.send(CheckOutcome::Staged(version));
        return receiver;
    }
    if CHECK_IN_PROGRESS.swap(true, Ordering::AcqRel) {
        let _ = sender.send(CheckOutcome::Busy);
        return receiver;
    }
    std::thread::spawn(move || {
        let mut sender = Some(sender);
        let result = match manifest_url() {
            Some(url) => run_check(&url, true, &mut |version| {
                if let Some(sender) = sender.take() {
                    let _ = sender.send(CheckOutcome::Found(version.to_string()));
                }
            }),
            None => Err(CheckError::other(&crate::i18n::translate("autoupdate.disabled.no-source-short", "This build has no update source"))),
        };
        CHECK_IN_PROGRESS.store(false, Ordering::Release);
        if let Some(sender) = sender.take() {
            let _ = sender.send(match result {
                Ok(None) => CheckOutcome::UpToDate(env!("CARGO_PKG_VERSION").to_string()),
                Ok(Some(version)) => CheckOutcome::Staged(version),
                Err(error) if error.offline => CheckOutcome::Offline,
                Err(error) => CheckOutcome::Failed(error.message),
            });
        }
    });
    receiver
}

/// "Restart to update": only from ready, once (`None` otherwise). Looks
/// briefly for a version newer than the staged one first; if there is one
/// it downloads that instead (the control shows the download, then ready
/// again) and the answer is `false`. `true`: call [`restart_to_update`]
/// now, from the main thread.
pub fn install() -> Option<futures::channel::oneshot::Receiver<bool>> {
    let staged = MACHINE.lock().begin_install()?;
    let (sender, receiver) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let superseded = manifest_url().and_then(|url| newer_than(&url, &staged));
        if let Some(newer) = &superseded {
            log::info!(
                "[autoupdate] {newer} is out, newer than the staged {staged}; getting it first"
            );
            MACHINE.lock().install_stopped();
            request_check();
        } else {
            log::info!("[autoupdate] restarting into {staged}");
        }
        if sender.send(superseded.is_none()).is_err() {
            MACHINE.lock().install_stopped();
        }
    });
    Some(receiver)
}

/// The restart didn't happen (it couldn't start): back to ready.
pub fn install_failed() {
    MACHINE.lock().install_stopped();
}

/// A version newer than `staged` in the manifest, found within
/// [`SUPERSEDE_TIMEOUT`]; `None` on any failure (the staged one installs).
#[cfg_attr(not(any(target_os = "macos", windows)), allow(unused_variables))]
fn newer_than(url: &str, staged: &str) -> Option<String> {
    #[cfg(any(target_os = "macos", windows))]
    {
        let body = ureq::get(url)
            .timeout(SUPERSEDE_TIMEOUT)
            .set("Cache-Control", "no-cache")
            .call()
            .ok()?
            .into_string()
            .ok()?;
        let release = signature::verify_manifest(&body).ok()?;
        (parse_version(&release.version)? > parse_version(staged)?).then_some(release.version)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    None
}

/// One check, driving the state; the found version is passed to
/// `on_found` as its download starts.
fn run_check(
    url: &str,
    manual: bool,
    on_found: &mut dyn FnMut(&str),
) -> Result<Option<String>, CheckError> {
    MACHINE.lock().begin_check();
    #[cfg(any(target_os = "macos", windows))]
    let result = check_once(url, on_found);
    #[cfg(not(any(target_os = "macos", windows)))]
    let result: Result<Option<String>, CheckError> = {
        let _ = (url, on_found);
        Err(CheckError::other(
            &crate::i18n::translate("autoupdate.disabled.platform-off-short", "Updates install on macOS and Windows only for now"),
        ))
    };
    match &result {
        Ok(_) => {}
        Err(error) => MACHINE.lock().failed(error, manual),
    }
    result
}

/// Passed by "Restart to update" to the restarted app on Windows: only that
/// start installs the staged update (see `windows::apply_pending_on_startup`).
pub const INSTALL_UPDATE_ARG: &str = "--dragent-install-update";

/// Relaunch the application after the current process has terminated.
///
/// The short-lived helper is intentional: on Windows the new process must not
/// start until the old process has released the install lock, and on macOS it
/// avoids launching two copies while the old app is still shutting down.
pub fn restart_to_update() {
    let Ok(executable) = std::env::current_exe() else {
        log::error!("[autoupdate] unable to resolve current executable for restart");
        return;
    };

    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "sleep 1; exec \"$1\"",
            "dragent-restart",
            &executable.to_string_lossy(),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();

    #[cfg(windows)]
    let spawned = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Handed to cmd.exe exactly as written. Passed as an ordinary
        // argument, Rust escapes its quotes the C way (\"), which cmd.exe
        // doesn't read: `start` then took `\\` as the program and Windows
        // said it "cannot find '\\'", and the update never installed.
        std::process::Command::new("cmd.exe")
            .raw_arg(windows_restart_command_line(&executable.to_string_lossy()))
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };

    #[cfg(not(any(target_os = "macos", windows)))]
    let spawned: Result<std::process::Child, std::io::Error> = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "automatic restart is only supported on macOS and Windows",
    ));

    match spawned {
        Ok(_) => {
            log::info!("[autoupdate] relaunch helper started; exiting current process");
            std::process::exit(0);
        }
        Err(error) => log::error!("[autoupdate] failed to start relaunch helper: {error}"),
    }
}

/// cmd.exe's whole command line for restarting into the installer: wait a
/// second for this app to exit, then start it again with the install flag
/// (`start ""` gives the window an empty title, so the quoted path is the
/// program). `/S /C "…"`: cmd removes only the outer pair of quotes and
/// runs the rest as typed.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_restart_command_line(executable: &str) -> String {
    format!("/D /S /C \"timeout /t 1 /nobreak >NUL & start \"\" \"{executable}\" {INSTALL_UPDATE_ARG}\"")
}

// ── Manifest ──────────────────────────────────────────────────────────────────

fn manifest_url() -> Option<String> {
    std::env::var("DRAGENT_UPDATE_MANIFEST_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| option_env!("DRAGENT_UPDATE_MANIFEST_URL_DEFAULT").map(str::to_string))
}

/// Key into the manifest's `platforms` map for this build.
fn platform_key() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    return "darwin-aarch64";
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    return "darwin-x86_64";
    #[cfg(all(windows, target_arch = "x86_64"))]
    return "windows-x86_64";
    #[cfg(all(windows, target_arch = "aarch64"))]
    return "windows-aarch64";
    #[allow(unreachable_code)]
    "unsupported"
}

/// A release version, ordered as semantic versions are: `0.2.9-rc.1` <
/// `0.2.9-rc.2` < `0.2.9-rc.10` < `0.2.9`. A pre-release (`-rc.N`) is older
/// than the release it leads to, so a release candidate's testers move on
/// to each later candidate and then to the release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppVersion {
    core: (u64, u64, u64),
    /// Dot-separated pre-release identifiers; empty for a release.
    pre: Vec<String>,
}

impl Ord for AppVersion {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for AppVersion {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Parse "1.2.3", "v1.2.3" or "1.2.3-rc.4" (build metadata after `+` is
/// ignored).
fn parse_version(v: &str) -> Option<AppVersion> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next()?;
    let (core, pre) = match v.split_once('-') {
        Some((_, "")) => return None,
        Some((core, pre)) => (core, pre),
        None => (v, ""),
    };
    let mut it = core.splitn(3, '.');
    let maj = it.next()?.parse().ok()?;
    let min = it.next()?.parse().ok()?;
    let patch = it.next().unwrap_or("0").parse().ok()?;
    let pre: Vec<String> = if pre.is_empty() {
        Vec::new()
    } else {
        pre.split('.').map(str::to_string).collect()
    };
    if pre.iter().any(|id| id.is_empty()) {
        return None;
    }
    Some(AppVersion {
        core: (maj, min, patch),
        pre,
    })
}

fn updates_dir() -> PathBuf {
    dragent_paths::home().join("cache").join("updates")
}

// ── Engine ────────────────────────────────────────────────────────────────────

/// Entry point: spawn from `main` on a background thread.
pub fn start_background() {
    let just_updated = !cfg!(debug_assertions) && note_launch();
    if let Some(reason) = disabled_reason() {
        log::info!("[autoupdate] off: {reason}");
        return;
    }
    remove_installed_downloads(&updates_dir(), env!("CARGO_PKG_VERSION"));
    let Some(url) = manifest_url() else {
        return;
    };
    std::thread::sleep(if just_updated {
        FIRST_CHECK_DELAY_AFTER_UPDATE
    } else {
        FIRST_CHECK_DELAY
    });
    loop {
        if !CHECK_IN_PROGRESS.swap(true, Ordering::AcqRel) {
            let _ = run_check(&url, false, &mut |_| {});
            CHECK_IN_PROGRESS.store(false, Ordering::Release);
        }
        std::thread::sleep(CHECK_INTERVAL);
    }
}

/// Where the version of the last run is kept.
fn last_run_file() -> PathBuf {
    dragent_paths::home().join("last-run-version")
}

/// Record this run's version; true when the last run was on another one
/// (then the control shows the "updated" confirmation).
fn note_launch() -> bool {
    let path = last_run_file();
    let current = env!("CARGO_PKG_VERSION");
    let previous = std::fs::read_to_string(&path)
        .ok()
        .map(|text| text.trim().to_string());
    if previous.as_deref() != Some(current) {
        if let Err(error) = std::fs::write(&path, current) {
            log::warn!("[autoupdate] couldn't record the running version: {error}");
        }
    }
    let updated = is_update(previous.as_deref(), current);
    if updated {
        MACHINE.lock().updated(current, Instant::now());
    }
    updated
}

/// A first run on `current` after running another version (a first ever
/// run isn't an update).
fn is_update(previous: Option<&str>, current: &str) -> bool {
    previous.is_some_and(|previous| previous != current && parse_version(previous).is_some())
}

/// A request failure, in words for the person (the detail goes to the log),
/// and whether it was the connection or the server.
#[cfg(any(target_os = "macos", windows))]
fn request_error(words: &str, error: ureq::Error) -> CheckError {
    log::warn!("[autoupdate] {words}: {error}");
    match error {
        ureq::Error::Status(code, _) => CheckError {
            message: words.to_string(),
            offline: false,
            server: code >= 500,
        },
        ureq::Error::Transport(transport) => {
            let text = transport.to_string().to_ascii_lowercase();
            // A certificate problem doesn't fix itself: show it.
            let certificate = text.contains("certificate") || text.contains("tls");
            let offline = !certificate
                && matches!(
                    transport.kind(),
                    ureq::ErrorKind::Dns
                        | ureq::ErrorKind::ConnectionFailed
                        | ureq::ErrorKind::Io
                        | ureq::ErrorKind::ProxyConnect
                );
            CheckError {
                message: words.to_string(),
                offline,
                server: false,
            }
        }
    }
}

/// Some other failure, in words for the person; the detail is logged.
#[cfg(any(target_os = "macos", windows))]
fn failure(words: &str, detail: impl std::fmt::Display) -> CheckError {
    log::warn!("[autoupdate] {words}: {detail}");
    CheckError::other(words)
}

/// `Ok(Some(version))` once a newer version is staged, `Ok(None)` when up
/// to date.
#[cfg(any(target_os = "macos", windows))]
fn check_once(
    manifest_url: &str,
    on_found: &mut dyn FnMut(&str),
) -> Result<Option<String>, CheckError> {
    let current = env!("CARGO_PKG_VERSION");
    let body = ureq::get(manifest_url)
        .timeout(Duration::from_secs(30))
        .set("Cache-Control", "no-cache")
        .call()
        .map_err(|e| request_error(&crate::i18n::translate("autoupdate.failure.check", "Couldn't check for updates"), e))?
        .into_string()
        .map_err(|e| {
            CheckError {
                message: crate::i18n::translate("autoupdate.failure.check", "Couldn't check for updates"),
                offline: true,
                server: false,
            }
            .logged(&e)
        })?;
    let release = signature::verify_manifest(&body)
        .map_err(|e| failure(&crate::i18n::translate("autoupdate.failure.verify-list", "The update list didn't pass verification"), e))?;

    let (Some(latest), Some(cur)) = (parse_version(&release.version), parse_version(current))
    else {
        return Err(failure(
            &crate::i18n::translate("autoupdate.failure.read-version", "Couldn't read the update's version"),
            format!("latest={} current={current}", release.version),
        ));
    };
    if latest <= cur {
        MACHINE.lock().up_to_date();
        log::info!(
            "[autoupdate] up to date (current {current}, latest {})",
            release.version
        );
        return Ok(None);
    }
    // Already downloaded and staged this version in this run.
    if MACHINE.lock().staged() == Some(release.version.as_str()) {
        MACHINE.lock().up_to_date();
        return Ok(Some(release.version));
    }

    let key = platform_key();
    let Some(asset) = release.platforms.get(key) else {
        return Err(failure(
            &crate::i18n::translate("autoupdate.failure.no-download", "This release has no download for this computer"),
            key,
        ));
    };
    if !asset.url.starts_with("https://") {
        return Err(failure(&crate::i18n::translate("autoupdate.failure.insecure-address", "The update's address isn't secure"), &asset.url));
    }

    log::info!(
        "[autoupdate] update available: {current} → {} — downloading {}",
        release.version,
        asset.url
    );
    MACHINE.lock().downloading(&release.version);
    on_found(&release.version);
    let staged = (|| {
        let downloaded = download(&asset.url, &release.version)?;
        let file = std::fs::File::open(&downloaded)
            .map_err(|e| failure(&crate::i18n::translate("autoupdate.failure.open-download", "Couldn't open the downloaded update"), e))?;
        signature::verify_artifact(file, &asset.sha256)
            .map_err(|e| failure(&crate::i18n::translate("autoupdate.failure.verify-download", "The download didn't pass verification"), e))?;
        #[cfg(target_os = "macos")]
        mac::apply(&downloaded, &release.version)
            .map_err(|e| failure(&crate::i18n::translate("autoupdate.failure.install", "Couldn't install the update"), e))?;
        #[cfg(windows)]
        windows::stage(&downloaded, &release.version, &body)
            .map_err(|e| failure(&crate::i18n::translate("autoupdate.failure.get-ready", "Couldn't get the update ready"), e))?;
        Ok::<(), CheckError>(())
    })();
    if let Err(error) = staged {
        // Start the next attempt clean, so a bad file can't fail forever.
        if !error.transient() {
            let _ = std::fs::remove_dir_all(updates_dir().join(&release.version));
        }
        return Err(error);
    }

    MACHINE.lock().ready(&release.version);
    log::info!(
        "[autoupdate] version {} ready — takes effect after Restart to update",
        release.version
    );
    Ok(Some(release.version))
}

#[cfg(any(target_os = "macos", windows))]
impl CheckError {
    fn logged(self, detail: &dyn std::fmt::Display) -> Self {
        log::warn!("[autoupdate] {}: {detail}", self.message);
        self
    }
}

/// Download the asset into the per-version updates dir, reporting
/// progress; resumes nothing, but reuses an existing complete-looking
/// file from an earlier attempt.
#[cfg(any(target_os = "macos", windows))]
fn download(url: &str, version: &str) -> Result<PathBuf, CheckError> {
    use std::io::{Read, Write};

    let words = &crate::i18n::translate("autoupdate.failure.download", "Couldn't download the update");
    let file_name = url.rsplit('/').next().unwrap_or("update.bin");
    let dir = updates_dir().join(version);
    std::fs::create_dir_all(&dir)
        .map_err(|e| failure(words, format!("create {}: {e}", dir.display())))?;
    let dest = dir.join(file_name);

    let resp = ureq::get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .call()
        .map_err(|e| request_error(words, e))?;
    let expected: Option<u64> = resp.header("Content-Length").and_then(|v| v.parse().ok());
    if let (Some(len), Ok(meta)) = (expected, std::fs::metadata(&dest)) {
        if meta.len() == len {
            log::info!("[autoupdate] reusing already-downloaded {}", dest.display());
            MACHINE.lock().progress(len, len, Instant::now());
            return Ok(dest);
        }
    }

    let tmp = dest.with_extension("part");
    {
        let mut reader = resp.into_reader();
        let mut file =
            std::fs::File::create(&tmp).map_err(|e| failure(words, format!("create tmp: {e}")))?;
        let mut buffer = vec![0u8; 64 * 1024];
        let mut transferred = 0u64;
        loop {
            let read = reader.read(&mut buffer).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                CheckError {
                    message: words.to_string(),
                    offline: true,
                    server: false,
                }
                .logged(&e)
            })?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])
                .map_err(|e| failure(words, format!("write: {e}")))?;
            transferred += read as u64;
            if let Some(total) = expected {
                MACHINE.lock().progress(transferred, total, Instant::now());
            }
        }
    }
    if let (Some(len), Ok(meta)) = (expected, std::fs::metadata(&tmp)) {
        if meta.len() != len {
            let _ = std::fs::remove_file(&tmp);
            return Err(CheckError {
                message: words.to_string(),
                offline: true,
                server: false,
            }
            .logged(&format!(
                "truncated download: {} of {len} bytes",
                meta.len()
            )));
        }
    }
    std::fs::rename(&tmp, &dest).map_err(|e| failure(words, format!("finalize download: {e}")))?;
    Ok(dest)
}

/// Remove downloads of `current` and older versions: this app is already
/// running from one. A newer one may still be waiting to install.
fn remove_installed_downloads(dir: &std::path::Path, current: &str) {
    let Some(current) = parse_version(current) else { return };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let version = parse_version(&entry.file_name().to_string_lossy());
        if version.is_some_and(|version| version <= current) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Best-effort cleanup of updates for other/older versions.
#[cfg(any(target_os = "macos", windows))]
fn cleanup_other_versions(keep: &str) {
    let dir = updates_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy() != keep {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_windows_restart_line_is_read_by_cmd_as_written() {
        let line = windows_restart_command_line(r"C:\Program Files\Dragent\Dragent.exe");
        assert_eq!(
            line,
            r#"/D /S /C "timeout /t 1 /nobreak >NUL & start "" "C:\Program Files\Dragent\Dragent.exe" --dragent-install-update""#
        );
        // cmd's own quoting only: no C-style escaped quotes, which cmd
        // passes through and `start` read as a program called `\\`.
        assert!(!line.contains(r#"\""#));
    }

    use super::*;

    #[test]
    fn version_parsing_and_ordering() {
        let v = |s| parse_version(s).unwrap();
        assert_eq!(v("1.2.3"), v("v1.2.3"));
        assert!(v("0.2.0") > v("0.1.9"));
        assert!(parse_version("garbage").is_none());
        assert!(parse_version("1.2.3-").is_none());
        // Release candidates: each later one, then the release.
        assert!(v("0.2.9-rc.1") < v("0.2.9-rc.2"));
        assert!(v("0.2.9-rc.9") < v("0.2.9-rc.10"));
        assert!(v("0.2.9-rc.10") < v("0.2.9"));
        assert!(v("0.2.8") < v("0.2.9-rc.1"));
        assert!(v("0.2.9") < v("0.2.10-rc.1"));
        assert_eq!(v("0.2.9-rc.1+build.5"), v("0.2.9-rc.1"));
    }

    #[test]
    fn an_installed_versions_download_goes_and_a_waiting_one_stays() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["0.2.8", "0.2.9-rc.27", "0.2.9", "0.3.0", "old-executables"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        remove_installed_downloads(dir.path(), "0.2.9");
        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["0.3.0", "old-executables"]);
    }

    #[test]
    fn a_new_version_after_another_is_an_update() {
        assert!(is_update(Some("0.3.0"), "0.3.1"));
        assert!(!is_update(Some("0.3.1"), "0.3.1"));
        // A first ever run, or an unreadable record, is not.
        assert!(!is_update(None, "0.3.1"));
        assert!(!is_update(Some("garbage"), "0.3.1"));
    }
}
