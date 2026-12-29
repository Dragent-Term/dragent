//! Telling a deleted folder from one that is only out of reach, and waiting
//! before anything stored about it is removed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a folder must have been missing before what is stored about it
/// goes: it may have been moved, or be put back.
pub const WAIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Whether `path` is certainly not there. "Couldn't tell" is not missing.
fn missing(path: &Path) -> bool {
    matches!(path.try_exists(), Ok(false))
}

/// Whether nothing of `path` is there down to where drives are mounted, so
/// its drive may only be unplugged.
fn on_missing_drive(path: &Path) -> bool {
    let Some(found) = path.ancestors().skip(1).find(|dir| !missing(dir)) else {
        return true;
    };
    let mounts = ["/", "/Volumes", "/mnt", "/media", "/run/media"].map(Path::new);
    // Linux mounts a person's drives one level further down.
    let per_person = ["/media", "/run/media"].map(Path::new);
    mounts.contains(&found) || found.parent().is_some_and(|up| per_person.contains(&up))
}

/// Whether the folder a terminal ran in was deleted (not merely unplugged).
pub fn folder_deleted(path: &Path) -> bool {
    path.is_absolute() && missing(path) && !on_missing_drive(path)
}

/// Whether the project or worktree at `root` was deleted. Where the folder it
/// was in is missing too, only a root in Dragent's own or the temporary
/// folder counts.
pub fn root_deleted(root: &Path) -> bool {
    root_deleted_in(
        root,
        &[super::home(), std::env::temp_dir(), PathBuf::from("/tmp")],
    )
}

fn root_deleted_in(root: &Path, ours: &[PathBuf]) -> bool {
    folder_deleted(root)
        && (root.parent().is_some_and(Path::exists)
            || ours
                .iter()
                .any(|dir| resolved(root).starts_with(resolved(dir))))
}

/// `path` as it was spelled while it existed: links are followed in the part
/// that is still there.
pub fn resolved(path: &Path) -> PathBuf {
    for dir in path.ancestors() {
        if let Ok(real) = dir.canonicalize() {
            return match path.strip_prefix(dir) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path.to_path_buf()
}

/// Which folders were first found missing when, kept in a small text file.
pub struct Missing {
    file: PathBuf,
    since: BTreeMap<PathBuf, u64>,
}

impl Missing {
    pub fn load(file: PathBuf) -> Self {
        let since = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (at, path) = line.split_once('\t')?;
                Some((PathBuf::from(path), at.parse().ok()?))
            })
            .collect();
        Self { file, since }
    }

    /// Record that `gone` are the folders missing now, and return those
    /// missing for [`WAIT`]. One that came back starts over.
    pub fn due(&mut self, gone: &[PathBuf], now: SystemTime) -> std::io::Result<Vec<PathBuf>> {
        let now = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let since: BTreeMap<PathBuf, u64> = gone
            .iter()
            .filter(|path| path.to_str().is_some_and(|text| !text.contains('\n')))
            .map(|path| {
                (
                    path.clone(),
                    self.since.get(path).map_or(now, |at| (*at).min(now)),
                )
            })
            .collect();
        if since != self.since {
            self.since = since;
            let text: String = self
                .since
                .iter()
                .map(|(path, at)| format!("{at}\t{}\n", path.display()))
                .collect();
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let draft = self.file.with_extension("new");
            std::fs::write(&draft, text)?;
            std::fs::rename(&draft, &self.file)?;
        }
        Ok(self
            .since
            .iter()
            .filter(|(_, at)| now - **at >= WAIT.as_secs())
            .map(|(path, _)| path.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dragent-gone-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_deleted_root_is_told_from_one_that_is_there_or_out_of_reach() {
        let dir = scratch("root");
        let ours = dir.join("ours");
        std::fs::create_dir_all(&ours).unwrap();
        let ours = [ours];
        let gone = |path: &Path| root_deleted_in(path, &ours);
        assert!(!gone(&dir), "it is there");
        assert!(gone(&dir.join("deleted")));
        assert!(
            !gone(&dir.join("deleted/inside")),
            "its parent is missing too"
        );
        assert!(
            gone(&ours[0].join("project/worktree")),
            "Dragent's own folder"
        );
        assert!(!gone(Path::new("relative/folder")));
        assert!(folder_deleted(&dir.join("deleted/inside")));
        #[cfg(unix)]
        for unplugged in ["/Volumes/no-such-drive/project", "/no-such-top/project"] {
            assert!(!folder_deleted(Path::new(unplugged)), "{unplugged}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_folder_is_spelled_as_it_was_behind_a_link() {
        let dir = scratch("link");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let real = dir.canonicalize().unwrap().join("real/a/b");
        assert_eq!(resolved(&dir.join("link/a/b")), real);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_folder_waits_a_week_and_starts_over_when_it_came_back() {
        let dir = scratch("wait");
        let file = dir.join("cache/missing.txt");
        let gone = [PathBuf::from("/a folder"), PathBuf::from("/b")];
        let start = UNIX_EPOCH + Duration::from_secs(1_000_000);
        // Loaded each time, as after a restart.
        let due = |gone: &[PathBuf], after: Duration| {
            Missing::load(file.clone())
                .due(gone, start + after)
                .unwrap()
        };
        let minute = Duration::from_secs(60);
        assert!(due(&gone, Duration::ZERO).is_empty());
        assert!(due(&gone, WAIT - minute).is_empty());
        assert!(due(&gone[..1], WAIT - minute).is_empty(), "/b is back");
        assert_eq!(due(&gone, WAIT), gone[..1]);
        assert_eq!(due(&gone, WAIT * 2), gone);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
