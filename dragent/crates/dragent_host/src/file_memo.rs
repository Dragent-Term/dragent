//! Parsed-file memo for hot UI paths.
//!
//! The desktop UI asks for the same small JSON files (an agent pane's
//! session record, the account registry) for every agent pane on every
//! sidebar sync and tab-strip render, on the main thread. Reading and parsing
//! them each time cost real frame time. This keeps the parsed value and only
//! reads the file again when its modification time or length changes, so a
//! cached answer costs one `stat` and is never staler than the file.

use std::any::Any;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// What identifies one version of a file on disk.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

type Entry = (Stamp, Arc<dyn Any + Send + Sync>);

/// Keep the memo small: past this many files it starts over.
const MAX_ENTRIES: usize = 2048;

fn memo() -> &'static Mutex<HashMap<PathBuf, Entry>> {
    static MEMO: OnceLock<Mutex<HashMap<PathBuf, Entry>>> = OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The file at `path` parsed by `parse`, from the memo while the file is
/// unchanged. `Err` is the file's I/O error (a missing file included);
/// `Ok(None)` means it couldn't be parsed. Failed parses aren't kept.
pub(crate) fn parsed<T: Send + Sync + 'static>(
    path: &Path,
    parse: impl FnOnce(&[u8]) -> Option<T>,
) -> io::Result<Option<Arc<T>>> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => {
            if let Ok(mut memo) = memo().lock() {
                memo.remove(path);
            }
            return Err(error);
        }
    };
    let stamp = Stamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    };
    if let Ok(memo) = memo().lock() {
        if let Some((cached, value)) = memo.get(path) {
            if *cached == stamp {
                if let Ok(value) = Arc::clone(value).downcast::<T>() {
                    return Ok(Some(value));
                }
            }
        }
    }
    let bytes = std::fs::read(path)?;
    let Some(value) = parse(&bytes).map(Arc::new) else {
        if let Ok(mut memo) = memo().lock() {
            memo.remove(path);
        }
        return Ok(None);
    };
    // A file that changed between the stat and the read is stored under the
    // older stamp, so the next call sees a different stamp and reads again.
    if stamp.modified.is_some() {
        if let Ok(mut memo) = memo().lock() {
            if memo.len() >= MAX_ENTRIES {
                memo.clear();
            }
            let erased: Arc<dyn Any + Send + Sync> = value.clone();
            memo.insert(path.to_path_buf(), (stamp, erased));
        }
    }
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rereads_only_after_the_file_changes() {
        let dir = std::env::temp_dir().join(format!("file-memo-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("value.txt");
        std::fs::write(&path, b"one").unwrap();
        let calls = std::cell::Cell::new(0);
        let read = || {
            parsed(&path, |bytes| {
                calls.set(calls.get() + 1);
                Some(String::from_utf8_lossy(bytes).into_owned())
            })
            .unwrap()
            .unwrap()
        };
        assert_eq!(*read(), "one");
        assert_eq!(*read(), "one");
        assert_eq!(calls.get(), 1, "an unchanged file is not read again");
        std::fs::write(&path, b"three").unwrap();
        assert_eq!(*read(), "three");
        assert_eq!(calls.get(), 2);
        std::fs::remove_file(&path).unwrap();
        assert!(
            parsed(&path, |_| Some(())).is_err(),
            "a removed file reports its error"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
