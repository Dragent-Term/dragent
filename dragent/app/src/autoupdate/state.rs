//! The updater's state, as the UI sees it, and the rules that move it.
//!
//! Kept free of I/O so every transition is unit-tested on every platform;
//! `mod.rs` drives it from the real checks and downloads, and previews
//! build snapshots directly.

use std::time::{Duration, Instant};

/// How long the "updated" confirmation shows after starting on a new
/// version, before it fades.
pub const UPDATED_SHOW: Duration = Duration::from_millis(5_000);
/// The confirmation's fade-out, after [`UPDATED_SHOW`].
pub const UPDATED_FADE: Duration = Duration::from_millis(450);
/// Download progress reaches the UI at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(500);

/// What the update control shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    /// Nothing to show: no check running, or everything is current.
    Idle,
    /// A check is running (nothing is shown for it).
    Checking,
    /// A newer version is downloading; `percent` is unknown until the
    /// first progress report.
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    /// A newer version is downloaded and verified; restarting uses it.
    Ready(String),
    /// "Restart to update" was clicked and the app is on its way out.
    Installing(String),
    /// This run is the first on a new version (shown briefly).
    Updated(String),
    /// The last check failed in a way the person should see.
    Error(String),
}

impl UpdateState {
    /// The control is on screen (idle and checking show nothing).
    pub fn visible(&self) -> bool {
        !matches!(self, UpdateState::Idle | UpdateState::Checking)
    }

    /// States whose look moves on its own (spinner, ring, countdown), so
    /// the window has to redraw while they last.
    pub fn animated(&self) -> bool {
        matches!(
            self,
            UpdateState::Checking
                | UpdateState::Downloading { .. }
                | UpdateState::Installing(_)
                | UpdateState::Updated(_)
        )
    }
}

/// Whole percent downloaded, floored (never shows 100 before it's done).
pub fn percent(transferred: u64, total: u64) -> Option<u8> {
    (total > 0).then(|| ((transferred.min(total) * 100) / total) as u8)
}

/// A failed check or download, and whether to stay quiet about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckError {
    pub message: String,
    /// No connection (DNS, refused, reset, timeout): the person is
    /// offline, so a manual check says so and a background one waits.
    pub offline: bool,
    /// The release server answered 5xx: wait for the next check.
    pub server: bool,
}

impl CheckError {
    pub fn other(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            offline: false,
            server: false,
        }
    }

    /// Background checks drop these silently and try again later.
    pub fn transient(&self) -> bool {
        self.offline || self.server
    }
}

/// The updater's state machine.
#[derive(Debug, Default)]
pub struct Machine {
    status: Status,
    /// A version downloaded and staged in this run; it keeps the control
    /// on "ready" through later checks and failures.
    staged: Option<String>,
    updated: Option<(String, Instant)>,
    last_progress: Option<Instant>,
    /// Bumped on every visible change, so the UI knows to redraw.
    generation: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum Status {
    #[default]
    Idle,
    Checking,
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    Installing(String),
    Error(String),
}

impl Machine {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn staged(&self) -> Option<&str> {
        self.staged.as_deref()
    }

    fn set(&mut self, status: Status) {
        if self.status != status {
            self.status = status;
            self.generation += 1;
        }
    }

    /// A check starts. An install in progress is left alone.
    pub fn begin_check(&mut self) {
        if !matches!(self.status, Status::Installing(_)) {
            self.set(Status::Checking);
        }
    }

    /// The check found nothing newer.
    pub fn up_to_date(&mut self) {
        self.set(Status::Idle);
    }

    /// A newer version was accepted and its download starts.
    pub fn downloading(&mut self, version: &str) {
        self.last_progress = None;
        self.set(Status::Downloading {
            version: version.to_string(),
            percent: None,
        });
    }

    /// Bytes arrived. Returns whether the UI was told (at most twice a
    /// second, and only when the whole percent moved).
    pub fn progress(&mut self, transferred: u64, total: u64, now: Instant) -> bool {
        let Status::Downloading {
            version,
            percent: shown,
        } = &self.status
        else {
            return false;
        };
        let next = percent(transferred, total);
        if next == *shown {
            return false;
        }
        let due = self
            .last_progress
            .is_none_or(|at| now.duration_since(at) >= PROGRESS_EVERY);
        if !due {
            return false;
        }
        self.last_progress = Some(now);
        let version = version.clone();
        self.set(Status::Downloading {
            version,
            percent: next,
        });
        true
    }

    /// The download is verified and staged.
    pub fn ready(&mut self, version: &str) {
        self.staged = Some(version.to_string());
        self.set(Status::Idle);
        self.generation += 1;
    }

    /// A check or download failed. Background checks stay quiet about
    /// transient failures; a manual check that found the person offline
    /// says so itself, without the error state.
    pub fn failed(&mut self, error: &CheckError, manual: bool) {
        if error.transient() && (!manual || error.offline) {
            self.set(Status::Idle);
        } else {
            self.set(Status::Error(error.message.clone()));
        }
    }

    /// "Restart to update" clicked: the staged version, if the control is
    /// on ready and not already installing (a second click does nothing).
    pub fn begin_install(&mut self) -> Option<String> {
        if matches!(
            self.status,
            Status::Installing(_) | Status::Downloading { .. }
        ) {
            return None;
        }
        let version = self.staged.clone()?;
        self.set(Status::Installing(version.clone()));
        Some(version)
    }

    /// The install couldn't go ahead (or a newer version superseded the
    /// staged one, whose download now shows instead).
    pub fn install_stopped(&mut self) {
        if matches!(self.status, Status::Installing(_)) {
            self.set(Status::Idle);
        }
    }

    /// This run is the first on `version`.
    pub fn updated(&mut self, version: &str, now: Instant) {
        self.updated = Some((version.to_string(), now));
        self.generation += 1;
    }

    /// How long the "updated" confirmation has been showing.
    pub fn updated_elapsed(&self, now: Instant) -> Option<Duration> {
        let (_, at) = self.updated.as_ref()?;
        let elapsed = now.saturating_duration_since(*at);
        (elapsed < UPDATED_SHOW + UPDATED_FADE).then_some(elapsed)
    }

    /// What the control shows now.
    pub fn snapshot(&self, now: Instant) -> UpdateState {
        match &self.status {
            Status::Installing(version) => return UpdateState::Installing(version.clone()),
            Status::Downloading { version, percent } => {
                return UpdateState::Downloading {
                    version: version.clone(),
                    percent: *percent,
                }
            }
            _ => {}
        }
        if let Some(version) = &self.staged {
            return UpdateState::Ready(version.clone());
        }
        if let Status::Error(message) = &self.status {
            return UpdateState::Error(message.clone());
        }
        if let (Some((version, _)), Some(_)) = (&self.updated, self.updated_elapsed(now)) {
            return UpdateState::Updated(version.clone());
        }
        match self.status {
            Status::Checking => UpdateState::Checking,
            _ => UpdateState::Idle,
        }
    }
}

/// The tooltip for each visible state.
pub fn tooltip(state: &UpdateState) -> String {
    match state {
        UpdateState::Idle | UpdateState::Checking => String::new(),
        UpdateState::Downloading { version, .. } if !version.is_empty() => {
            crate::i18n::translate_fmt("autoupdate.state.downloading-version", "Downloading v{version}", &[("version", &short_version(version))])
        }
        UpdateState::Downloading { .. } => crate::i18n::translate("autoupdate.state.downloading", "Downloading update"),
        UpdateState::Ready(version) => {
            crate::i18n::translate_fmt("autoupdate.state.install-version", "Install v{version}. Sessions keep running", &[("version", &short_version(version))])
        }
        UpdateState::Installing(_) => crate::i18n::translate("autoupdate.state.installing", "Installing update…"),
        UpdateState::Updated(version) => crate::i18n::translate_fmt("autoupdate.state.updated-to", "Updated to v{version}", &[("version", &short_version(version))]),
        UpdateState::Error(message) => {
            let message = message.trim().trim_end_matches('.');
            crate::i18n::translate_fmt("autoupdate.state.error-retry", "{message}. Click to retry", &[("message", message)])
        }
    }
}

/// A version short enough for small labels: a long pre-release suffix
/// (a build stamp) is cut to two characters; `-rc.3` stays whole.
pub fn short_version(version: &str) -> String {
    let version = version.trim().trim_start_matches('v');
    match version.split_once('-') {
        Some((core, pre)) if pre.len() > 6 => {
            let cut: String = pre.chars().take(2).collect();
            format!("{core}-{cut}")
        }
        _ => version.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64, start: Instant) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_check_that_finds_an_update_downloads_then_is_ready() {
        let now = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.snapshot(now), UpdateState::Idle);
        m.begin_check();
        assert_eq!(m.snapshot(now), UpdateState::Checking);
        assert!(!m.snapshot(now).visible());
        m.downloading("1.2.0");
        assert_eq!(
            m.snapshot(now),
            UpdateState::Downloading {
                version: "1.2.0".into(),
                percent: None
            }
        );
        assert!(m.progress(42, 100, now));
        assert_eq!(
            m.snapshot(now),
            UpdateState::Downloading {
                version: "1.2.0".into(),
                percent: Some(42)
            }
        );
        m.ready("1.2.0");
        assert_eq!(m.snapshot(now), UpdateState::Ready("1.2.0".into()));
    }

    #[test]
    fn progress_is_throttled_and_floored() {
        let start = Instant::now();
        let mut m = Machine::default();
        m.downloading("1.2.0");
        assert!(m.progress(10, 100, start));
        // Too soon after the last report.
        assert!(!m.progress(20, 100, at(100, start)));
        assert!(m.progress(299, 300, at(600, start)));
        assert_eq!(
            m.snapshot(start),
            UpdateState::Downloading {
                version: "1.2.0".into(),
                percent: Some(99)
            }
        );
        assert_eq!(percent(5, 0), None);
        assert_eq!(percent(150, 100), Some(100));
    }

    #[test]
    fn up_to_date_goes_back_to_nothing() {
        let now = Instant::now();
        let mut m = Machine::default();
        m.begin_check();
        m.up_to_date();
        assert_eq!(m.snapshot(now), UpdateState::Idle);
    }

    #[test]
    fn transient_background_failures_stay_quiet() {
        let now = Instant::now();
        let mut m = Machine::default();
        m.begin_check();
        let offline = CheckError {
            message: "dns".into(),
            offline: true,
            server: false,
        };
        m.failed(&offline, false);
        assert_eq!(m.snapshot(now), UpdateState::Idle);
        let server = CheckError {
            message: "503".into(),
            offline: false,
            server: true,
        };
        m.failed(&server, false);
        assert_eq!(m.snapshot(now), UpdateState::Idle);
        // A manual check reports a server failure; offline it says itself.
        m.failed(&server, true);
        assert_eq!(m.snapshot(now), UpdateState::Error("503".into()));
        m.failed(&offline, true);
        assert_eq!(m.snapshot(now), UpdateState::Idle);
    }

    #[test]
    fn real_failures_show_the_error_and_a_retry_clears_it() {
        let now = Instant::now();
        let mut m = Machine::default();
        m.failed(&CheckError::other("Bad signature"), false);
        assert_eq!(m.snapshot(now), UpdateState::Error("Bad signature".into()));
        assert_eq!(tooltip(&m.snapshot(now)), "Bad signature. Click to retry");
        m.begin_check();
        assert_eq!(m.snapshot(now), UpdateState::Checking);
    }

    #[test]
    fn a_staged_update_survives_later_failures() {
        let now = Instant::now();
        let mut m = Machine::default();
        m.ready("1.2.0");
        m.begin_check();
        m.failed(&CheckError::other("boom"), false);
        assert_eq!(m.snapshot(now), UpdateState::Ready("1.2.0".into()));
    }

    #[test]
    fn install_only_from_ready_and_only_once() {
        let now = Instant::now();
        let mut m = Machine::default();
        assert_eq!(m.begin_install(), None);
        m.ready("1.2.0");
        assert_eq!(m.begin_install(), Some("1.2.0".into()));
        assert_eq!(m.snapshot(now), UpdateState::Installing("1.2.0".into()));
        assert_eq!(m.begin_install(), None);
        m.install_stopped();
        assert_eq!(m.snapshot(now), UpdateState::Ready("1.2.0".into()));
    }

    #[test]
    fn the_updated_confirmation_shows_then_goes() {
        let start = Instant::now();
        let mut m = Machine::default();
        m.updated("1.2.0", start);
        assert_eq!(
            m.snapshot(at(1_000, start)),
            UpdateState::Updated("1.2.0".into())
        );
        assert_eq!(
            m.snapshot(at(5_300, start)),
            UpdateState::Updated("1.2.0".into())
        );
        assert_eq!(m.snapshot(at(5_500, start)), UpdateState::Idle);
        assert_eq!(
            tooltip(&UpdateState::Updated("1.2.0".into())),
            "Updated to v1.2.0"
        );
    }

    #[test]
    fn tooltips_use_the_active_language() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("de");
        let ready = tooltip(&UpdateState::Ready("1.2.0".into()));
        let error = tooltip(&UpdateState::Error("Bad signature".into()));
        crate::i18n::set_main_ui_language("en");
        assert_eq!(ready, "v1.2.0 installieren. Sitzungen laufen weiter");
        assert!(error.starts_with("Bad signature") && !error.contains("Click"), "{error}");
    }

    #[test]
    fn tooltips_and_short_versions() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("en");
        assert_eq!(
            tooltip(&UpdateState::Ready("0.3.0".into())),
            "Install v0.3.0. Sessions keep running"
        );
        assert_eq!(
            tooltip(&UpdateState::Downloading {
                version: String::new(),
                percent: None
            }),
            "Downloading update"
        );
        assert_eq!(short_version("0.3.0-rc.2"), "0.3.0-rc.2");
        assert_eq!(short_version("v0.3.0-20261211093000"), "0.3.0-20");
    }
}
