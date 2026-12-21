//! Cached login-shell environment (`PATH`/`HOME` from `shell -l`).
//!
//! A GUI-launched daemon inherits a stripped `PATH`, so spawning a shell
//! used to synchronously run `shell -l -c 'printf …'` on EVERY spawn —
//! tens of milliseconds of process spawn before the PTY even exists.
//! The probe result is now captured once per (shell, HOME), served from
//! memory, and refreshed on a background thread after [`LOGIN_ENV_TTL`],
//! serving the stale value while the refresh runs. The first capture
//! starts at daemon startup via [`prewarm_login_environment`], so the
//! common case never probes at all. A spawn that beats the first capture
//! simply gets no override: the shell is still spawned as a login shell
//! (`-l`), so its own profile completes the job.

// The cache and its probe run only off Windows, where a login shell sets
// PATH/HOME; on Windows the public functions below are no-ops.
#[cfg(not(windows))]
use std::collections::{HashMap, HashSet};
#[cfg(not(windows))]
use std::sync::{Mutex, OnceLock};
#[cfg(not(windows))]
use std::time::{Duration, Instant};

/// How long a captured login environment is served before a background
/// re-capture replaces it. Long enough that a profile edit is picked up
/// within minutes; short enough that a stale PATH never lingers a session.
#[cfg(not(windows))]
pub const LOGIN_ENV_TTL: Duration = Duration::from_secs(10 * 60);
/// After a failed probe, wait this long before trying again (the stale
/// value, if any, keeps serving meanwhile).
#[cfg(not(windows))]
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(60);

#[cfg(not(windows))]
#[derive(Clone)]
struct Entry {
    vars: Vec<(String, String)>,
    captured_at: Instant,
    failed_at: Option<Instant>,
}

#[cfg(not(windows))]
impl Entry {
    fn fresh(&self) -> bool {
        self.failed_at.is_none() && self.captured_at.elapsed() < LOGIN_ENV_TTL
    }
    fn retry_due(&self) -> bool {
        self.failed_at
            .is_none_or(|at| at.elapsed() >= RETRY_AFTER_FAILURE)
    }
}

#[cfg(not(windows))]
#[derive(Default)]
struct Cache {
    entries: HashMap<(String, String), Entry>,
    in_flight: HashSet<(String, String)>,
}

#[cfg(not(windows))]
fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

#[cfg(not(windows))]
fn home_key() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// Start a background capture for `(shell, HOME)` unless one is already
/// running. Caller must have decided a capture is due.
#[cfg(not(windows))]
fn spawn_capture(key: (String, String), shell: String) {
    std::thread::Builder::new()
        .name("dragent-login-env".into())
        .spawn(move || {
            let vars = probe_login_environment(&shell);
            let mut cache = cache().lock().unwrap_or_else(|p| p.into_inner());
            cache.in_flight.remove(&key);
            if vars.is_empty() {
                // Keep any stale value; just back off the retry.
                let entry = cache.entries.entry(key).or_insert_with(|| Entry {
                    vars: Vec::new(),
                    captured_at: Instant::now(),
                    failed_at: Some(Instant::now()),
                });
                entry.failed_at = Some(Instant::now());
            } else {
                cache.entries.insert(
                    key,
                    Entry {
                        vars,
                        captured_at: Instant::now(),
                        failed_at: None,
                    },
                );
            }
        })
        .ok();
}

/// The login environment for `shell`, from cache. Never blocks on a probe:
/// a miss or a stale entry returns what is known (possibly nothing) while
/// a background capture fills or refreshes it.
#[cfg(not(windows))]
pub fn login_environment_for_shell(shell: &str) -> Vec<(String, String)> {
    use crate::shell_env::ShellFamily;
    if ShellFamily::from_program(shell) == ShellFamily::Other {
        return Vec::new();
    }
    let key = (shell.to_string(), home_key());
    let mut cache = cache().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = cache.entries.get(&key) {
        if entry.fresh() {
            return entry.vars.clone();
        }
        let vars = entry.vars.clone();
        if !cache.in_flight.contains(&key) && entry.retry_due() {
            cache.in_flight.insert(key.clone());
            drop(cache);
            spawn_capture(key, shell.to_string());
        }
        return vars;
    }
    if !cache.in_flight.contains(&key) {
        cache.in_flight.insert(key.clone());
        drop(cache);
        spawn_capture(key, shell.to_string());
    }
    Vec::new()
}

/// Kick off the first capture for the default shell (and `$SHELL` when it
/// differs) so it lands long before the first tab spawns. Cheap no-op
/// when everything is already captured or in flight.
pub fn prewarm_login_environment() {
    #[cfg(not(windows))]
    {
        for shell in [
            Some(crate::shell_env::resolve_shell(None)),
            std::env::var("SHELL").ok().filter(|s| !s.is_empty()),
        ]
        .into_iter()
        .flatten()
        {
            let _ = login_environment_for_shell(&shell);
        }
    }
}

/// Probe the login shell synchronously (`shell -l -c 'printf PATH\0HOME'`).
/// This is the capture the cache runs on its background thread; callers
/// outside the cache (tests) may use it directly. Empty on any failure.
#[cfg(not(windows))]
pub(crate) fn probe_login_environment(shell: &str) -> Vec<(String, String)> {
    use crate::shell_env::ShellFamily;
    use std::process::Command;

    let family = ShellFamily::from_program(shell);
    if family == ShellFamily::Other {
        return Vec::new();
    }

    let script = r#"PATH="$PATH" command printf '%s\0%s\0' "$PATH" "$HOME""#;
    let mut probe = Command::new(shell);
    probe.args(["-l", "-c", script]);
    let output = match probe.output() {
        Ok(output) if output.status.success() => output.stdout,
        Ok(output) => {
            eprintln!(
                "dragent: login shell env probe failed (status {:?})",
                output.status.code()
            );
            return Vec::new();
        }
        Err(err) => {
            eprintln!("dragent: login shell env probe failed: {err:#}");
            return Vec::new();
        }
    };

    let mut parts = output.split(|b| *b == 0).filter(|chunk| !chunk.is_empty());
    let mut vars = Vec::new();
    if let Some(path) = parts.next() {
        if let Ok(path) = std::str::from_utf8(path) {
            if !path.is_empty() {
                vars.push(("PATH".to_string(), path.to_string()));
            }
        }
    }
    if let Some(home) = parts.next() {
        if let Ok(home) = std::str::from_utf8(home) {
            if !home.is_empty() {
                vars.push(("HOME".to_string(), home.to_string()));
            }
        }
    }
    vars
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    use crate::shell_env::ShellFamily;

    fn test_shell() -> Option<String> {
        let shell = crate::shell_env::resolve_shell(None);
        (ShellFamily::from_program(&shell) != ShellFamily::Other).then_some(shell)
    }

    #[test]
    fn cache_serves_probe_result_without_reprobing() {
        let Some(shell) = test_shell() else { return };
        // Capture once, synchronously, then confirm the cache serves the
        // same value: the second answer must not pay another probe.
        let probed = probe_login_environment(&shell);
        assert!(
            probed.iter().any(|(k, v)| k == "PATH" && !v.is_empty()),
            "probe must find PATH"
        );
        // Seed by warming, then wait briefly for the background capture.
        let _ = login_environment_for_shell(&shell);
        let deadline = Instant::now() + Duration::from_secs(10);
        let cached = loop {
            let vars = login_environment_for_shell(&shell);
            if !vars.is_empty() || Instant::now() >= deadline {
                break vars;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(cached, probed, "cache must serve the probed values");

        // 50 cached reads cost a small fraction of one probe: no process
        // is spawned per read. (Generous bound: probes take tens of ms.)
        let started = Instant::now();
        for _ in 0..50 {
            assert_eq!(login_environment_for_shell(&shell), probed);
        }
        let cached_total = started.elapsed();
        let started = Instant::now();
        let _ = probe_login_environment(&shell);
        let probe_time = started.elapsed();
        eprintln!("[login-env] probe={probe_time:?} cached_50={cached_total:?}");
        assert!(
            cached_total < probe_time,
            "50 cached reads ({cached_total:?}) must beat one probe ({probe_time:?})"
        );
    }

    #[test]
    fn other_shells_never_probe() {
        assert!(login_environment_for_shell("/bin/sh").is_empty());
    }

    #[test]
    fn entry_freshness_and_retry_windows() {
        let fresh = Entry {
            vars: vec![("PATH".into(), "/usr/bin".into())],
            captured_at: Instant::now(),
            failed_at: None,
        };
        assert!(fresh.fresh());
        assert!(fresh.retry_due());
        let stale = Entry {
            captured_at: Instant::now() - LOGIN_ENV_TTL - Duration::from_secs(1),
            ..fresh.clone()
        };
        assert!(!stale.fresh());
        let failed = Entry {
            failed_at: Some(Instant::now()),
            ..fresh
        };
        assert!(!failed.fresh());
        assert!(!failed.retry_due(), "a just-failed probe backs off");
    }
}
