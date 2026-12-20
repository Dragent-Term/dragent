//! Non-blocking cached probes for remote paths.
//!
//! Render and event paths ask about remote folders constantly (is this a
//! Rust project? what's the branch?), and every answer lives behind an SSH
//! round trip. These caches follow the `dir_context` pattern: a cold ask
//! starts the probe on a background thread and answers with the fallback
//! immediately; a stale ask returns the remembered answer while a refresh
//! runs. Callers must only ask about remote paths ([`crate::remote_fs::is_remote`]);
//! local paths keep their direct filesystem answers elsewhere.
//!
//! Answers are forgotten whenever [`crate::remote_fs::forget_cached`] runs
//! (terminal finished, machine connected or gone), so a reconnect never
//! serves a previous connection's answers.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a probe answer is trusted before a background refresh.
const TTL: Duration = Duration::from_secs(60);
const BRANCH_TTL: Duration = Duration::from_secs(30);

/// A per-path answer remembered from a background probe:
/// `(answer, when it was read, a refresh is running)`.
pub(crate) struct ProbeCache<T> {
    entries: Mutex<HashMap<PathBuf, (T, Instant, bool)>>,
}

impl<T: Clone + Default> ProbeCache<T> {
    pub(crate) fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The remembered answer for `key`, refreshing in the background when
    /// stale. `None` only on the very first ask (the probe was just
    /// started); every later ask returns the remembered answer, including
    /// while its probe is still running.
    pub(crate) fn peek(
        &'static self,
        key: &Path,
        ttl: Duration,
        probe: impl FnOnce(PathBuf) -> T + Send + 'static,
    ) -> Option<T>
    where
        T: Send,
    {
        let key = key.to_path_buf();
        {
            let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            if let Some((answer, read_at, refreshing)) = entries.get_mut(&key) {
                if read_at.elapsed() >= ttl && !*refreshing {
                    *refreshing = true;
                    let probe_key = key.clone();
                    std::thread::spawn(move || {
                        let answer = probe(probe_key.clone());
                        self.insert(probe_key, answer);
                    });
                }
                return Some(answer.clone());
            }
            entries.insert(key.clone(), (T::default(), Instant::now(), true));
        }
        std::thread::spawn(move || {
            let answer = probe(key.clone());
            self.insert(key, answer);
        });
        None
    }

    pub(crate) fn insert(&self, key: PathBuf, value: T) {
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, (value, Instant::now(), false));
    }

    pub(crate) fn forget(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }
}

static EXISTS: std::sync::LazyLock<ProbeCache<bool>> =
    std::sync::LazyLock::new(ProbeCache::new);
static TEXT: std::sync::LazyLock<ProbeCache<Option<String>>> =
    std::sync::LazyLock::new(ProbeCache::new);
static GIT_ROOT: std::sync::LazyLock<ProbeCache<Option<PathBuf>>> =
    std::sync::LazyLock::new(ProbeCache::new);
static BRANCHES: std::sync::LazyLock<ProbeCache<Vec<String>>> =
    std::sync::LazyLock::new(ProbeCache::new);

/// Forget every remembered probe answer (see the module docs).
pub fn forget() {
    EXISTS.forget();
    TEXT.forget();
    GIT_ROOT.forget();
    BRANCHES.forget();
}

/// Whether remote `path` exists, remembered. Cold asks answer `false`
/// until the background stat lands; never blocks.
pub fn exists_cached(path: &Path) -> bool {
    EXISTS
        .peek(path, TTL, |probe| crate::remote_fs::exists(&probe))
        .unwrap_or(false)
}

/// Remote file text, remembered: `None` while the first probe runs,
/// `Some(None)` when the file is known missing, `Some(Some(text))` when
/// read. Never blocks.
pub fn text_peek(path: &Path) -> Option<Option<String>> {
    TEXT.peek(path, TTL, |probe| crate::remote_fs::read_to_string(&probe))
}

/// The git root containing remote `path`, remembered like [`text_peek`].
/// Never blocks.
pub fn git_root_peek(path: &Path) -> Option<Option<PathBuf>> {
    GIT_ROOT.peek(path, TTL, |probe| crate::remote_fs::git_root(&probe))
}

/// Local branch names at remote `path`, remembered. Cold asks answer empty
/// until the background `git branch` lands; never blocks.
pub fn branches_cached(path: &Path) -> Vec<String> {
    BRANCHES
        .peek(path, BRANCH_TTL, |probe| {
            let output = crate::git_cmd::GitCommand::new()
                .args(["branch", "--format=%(refname:short)"])
                .current_dir(&probe)
                .output();
            match output {
                Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            }
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_ask_probes_in_background_and_stale_asks_refresh() {
        static CACHE: std::sync::LazyLock<ProbeCache<u32>> =
            std::sync::LazyLock::new(ProbeCache::new);
        let key = Path::new("/probe-cache-test/key");
        // Cold: no answer yet, and the probe runs elsewhere.
        assert_eq!(CACHE.peek(key, TTL, |_| 7), None);
        // The probe lands quickly; after it, the answer is remembered.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if CACHE.peek(key, TTL, |_| 9) == Some(7) {
                break;
            }
            assert!(Instant::now() < deadline, "probe never landed");
            std::thread::sleep(Duration::from_millis(5));
        }
        CACHE.forget();
        assert_eq!(CACHE.peek(key, TTL, |_| 7), None);
    }

    #[test]
    fn insert_replaces_remembered_answers() {
        static CACHE: std::sync::LazyLock<ProbeCache<Option<String>>> =
            std::sync::LazyLock::new(ProbeCache::new);
        let key = PathBuf::from("/probe-cache-test/insert");
        CACHE.insert(key.clone(), Some("one".into()));
        assert_eq!(CACHE.peek(&key, TTL, |_| None), Some(Some("one".into())));
        CACHE.insert(key.clone(), None);
        assert_eq!(CACHE.peek(&key, TTL, |_| None), Some(None));
        CACHE.forget();
        assert_eq!(CACHE.entries.lock().unwrap().len(), 0);
    }
}
