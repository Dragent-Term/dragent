use std::path::Path;

/// Determines if the current path is inside a git repository
pub fn is_git_repo(cwd: &Path) -> bool {
    if crate::remote_fs::is_remote(cwd) {
        return remote_git_repo(cwd);
    }
    let mut current = Some(cwd);
    while let Some(path) = current {
        if path.join(".git").exists() {
            return true;
        }
        current = path.parent();
    }
    false
}

/// Determines if the current path is a Rust project. Remote folders are
/// answered from the cached background stat, never the local stand-in and
/// never by waiting on SSH (render paths ask every frame).
pub fn is_rust_project(cwd: &Path) -> bool {
    if crate::remote_fs::is_remote(cwd) {
        return crate::remote_probe::exists_cached(&cwd.join("Cargo.toml"));
    }
    cwd.join("Cargo.toml").exists()
}

/// Determines if the current path is a Python project (remote folders:
/// cached background stats, like [`is_rust_project`]).
pub fn is_python_project(cwd: &Path) -> bool {
    if crate::remote_fs::is_remote(cwd) {
        return crate::remote_probe::exists_cached(&cwd.join("requirements.txt"))
            || crate::remote_probe::exists_cached(&cwd.join("pyproject.toml"))
            || crate::remote_probe::exists_cached(&cwd.join("Pipfile"));
    }
    cwd.join("requirements.txt").exists()
        || cwd.join("pyproject.toml").exists()
        || cwd.join("Pipfile").exists()
}

/// Remote answers are a git round trip over SSH, and render paths ask on
/// every frame: remember each folder's answer. Callers never wait on the
/// network — a cold folder starts a background probe and answers `false`
/// until it lands, refreshed in the background when older than
/// `REMOTE_GIT_TTL`.
fn remote_git_repo(cwd: &Path) -> bool {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    const REMOTE_GIT_TTL: Duration = Duration::from_secs(30);
    // (answer, when it was read, a refresh is running)
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (bool, Instant, bool)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);

    fn probe(cwd: &Path) -> bool {
        crate::git_cmd::GitCommand::new()
            .args(["rev-parse", "--is-inside-work-tree"])
            .current_dir(cwd)
            .output()
            .is_ok_and(|output| output.status.success())
    }

    let key = cwd.to_path_buf();
    {
        let mut entries = cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((answer, read_at, refreshing)) = entries.get_mut(&key) {
            if read_at.elapsed() >= REMOTE_GIT_TTL && !*refreshing {
                *refreshing = true;
                let key = key.clone();
                std::thread::spawn(move || {
                    let answer = probe(&key);
                    cache
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(key, (answer, Instant::now(), false));
                });
            }
            return *answer;
        }
        // Cold: probe in the background rather than stalling the caller
        // (render paths reach here) on an SSH round trip.
        entries.insert(key.clone(), (false, Instant::now(), true));
    }
    std::thread::spawn(move || {
        let answer = probe(&key);
        cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, (answer, Instant::now(), false));
    });
    false
}
