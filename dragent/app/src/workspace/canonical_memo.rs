//! Short-lived memo of `canonicalize` for render and sidebar-sync paths.
//!
//! The sidebar sync resolves every workspace folder (and the trust store
//! resolves it again for hidden/group lookups) on the main thread, several
//! `realpath` syscalls per workspace per sync. Folder identity rarely changes,
//! so answers are reused for a couple of seconds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use web_time::{Duration, Instant};

/// How long a resolved folder is trusted.
const FRESH_FOR: Duration = Duration::from_secs(2);
/// Past this many folders the memo starts over.
const MAX_ENTRIES: usize = 4096;

/// How long a folder's existence is trusted by render paths.
const IS_DIR_FRESH_FOR: Duration = Duration::from_secs(1);

thread_local! {
    static MEMO: RefCell<HashMap<PathBuf, (Instant, PathBuf)>> = RefCell::new(HashMap::new());
    static IS_DIR: RefCell<HashMap<PathBuf, (Instant, bool)>> = RefCell::new(HashMap::new());
}

/// `path.is_dir()` for render paths, which ask on every frame: one `stat`
/// per folder per second instead of one per folder per frame.
pub(crate) fn is_dir(path: &Path) -> bool {
    let now = Instant::now();
    if let Some(found) = IS_DIR.with(|memo| {
        memo.borrow()
            .get(path)
            .filter(|(at, _)| now.duration_since(*at) < IS_DIR_FRESH_FOR)
            .map(|(_, is_dir)| *is_dir)
    }) {
        return found;
    }
    let is_dir = path.is_dir();
    IS_DIR.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() >= MAX_ENTRIES {
            memo.clear();
        }
        memo.insert(path.to_path_buf(), (now, is_dir));
    });
    is_dir
}

/// `std::fs::canonicalize(path)`, falling back to `path` itself, reused for
/// a couple of seconds.
pub(crate) fn canonical_or_same(path: &Path) -> PathBuf {
    let now = Instant::now();
    if let Some(found) = MEMO.with(|memo| {
        memo.borrow()
            .get(path)
            .filter(|(at, _)| now.duration_since(*at) < FRESH_FOR)
            .map(|(_, resolved)| resolved.clone())
    }) {
        return found;
    }
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() >= MAX_ENTRIES {
            memo.clear();
        }
        memo.insert(path.to_path_buf(), (now, resolved.clone()));
    });
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_like_canonicalize_and_falls_back_to_the_path() {
        let dir = std::env::temp_dir();
        assert_eq!(
            canonical_or_same(&dir),
            std::fs::canonicalize(&dir).unwrap()
        );
        assert_eq!(
            canonical_or_same(&dir),
            std::fs::canonicalize(&dir).unwrap()
        );
        let missing = dir.join("canonical-memo-missing-folder-xyz");
        assert_eq!(canonical_or_same(&missing), missing);
    }

    #[test]
    fn is_dir_matches_the_file_system() {
        let dir = std::env::temp_dir();
        assert!(is_dir(&dir));
        assert!(is_dir(&dir));
        assert!(!is_dir(&dir.join("canonical-memo-missing-folder-xyz")));
    }
}
