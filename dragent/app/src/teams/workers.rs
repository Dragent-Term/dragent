//! The checkouts and sessions this app made for teams' workers, noted before
//! anything shows them. The sidebar learns who works for a team from a look
//! at the teams every few seconds; until then, this says it. A note lasts as
//! long as its team.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use uuid::Uuid;

/// Who was made for which team (its id).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Workers {
    folders: BTreeMap<PathBuf, String>,
    sessions: BTreeMap<Uuid, String>,
}

impl Workers {
    /// The team `folder` was made for.
    pub fn team_of(&self, folder: &str) -> Option<&str> {
        self.folders.get(Path::new(folder.trim_end_matches('/'))).map(String::as_str)
    }

    pub fn sessions(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.sessions.keys().copied()
    }

    fn teams(&self) -> BTreeSet<String> {
        self.folders.values().chain(self.sessions.values()).cloned().collect()
    }

    fn add_folder(&mut self, folder: &Path, team: &str) {
        self.folders.insert(folder.to_path_buf(), team.to_string());
        if let Ok(real) = folder.canonicalize() {
            self.folders.insert(real, team.to_string());
        }
    }

    /// Drop what was made for `gone`.
    fn forget(&mut self, gone: &BTreeSet<String>) {
        self.folders.retain(|_, team| !gone.contains(team));
        self.sessions.retain(|_, team| !gone.contains(team));
    }
}

/// The notes of one organisation.
#[derive(Default)]
struct Kept {
    organisation: Option<String>,
    workers: Arc<Workers>,
}

fn path(organisation: &str) -> PathBuf {
    dragent_paths::home().join("cache").join(format!("team-workers-{organisation}.json"))
}

/// The notes of the organisation in use, read from disk the first time.
fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|poison| poison.into_inner());
    let organisation = dragent_paths::organisation_id();
    if kept.organisation.as_deref() != Some(organisation.as_str()) {
        let saved = std::fs::read(path(&organisation)).ok();
        let saved = saved.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        *kept = Kept { organisation: Some(organisation), workers: Arc::new(saved.unwrap_or_default()) };
    }
    kept
}

/// Save the notes as they are by then, one save at a time.
fn save_later() {
    static SAVING: Mutex<()> = Mutex::new(());
    crate::bg::detach(|| {
        let _saving = SAVING.lock().unwrap_or_else(|poison| poison.into_inner());
        let (path, workers) = {
            let kept = kept();
            (path(kept.organisation.as_deref().unwrap_or_default()), kept.workers.clone())
        };
        let Ok(bytes) = serde_json::to_vec(workers.as_ref()) else { return };
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let partial = path.with_extension("part");
        if std::fs::write(&partial, bytes).is_ok() {
            let _ = std::fs::rename(&partial, &path);
        }
    });
}

/// Everything noted now.
pub(crate) fn all() -> Arc<Workers> {
    kept().workers.clone()
}

/// `folder` is a new checkout for a worker of `team`.
pub(crate) fn note_folder(folder: &Path, team: &str) {
    Arc::make_mut(&mut kept().workers).add_folder(folder, team);
    save_later();
}

/// `session` (a pane or chat id) works for `team`.
pub(crate) fn note_session(session: Uuid, team: &str) {
    Arc::make_mut(&mut kept().workers).sessions.insert(session, team.to_string());
    super::note_at_work(team);
    save_later();
}

/// The teams with notes. Taken before the teams are listed, so one made
/// meanwhile isn't mistaken for a deleted one.
pub(crate) fn teams() -> BTreeSet<String> {
    kept().workers.teams()
}

/// Of the `noted` teams, those not `there` any more are gone: what their
/// workers left is the person's to see again.
pub(crate) fn keep_only(noted: BTreeSet<String>, there: impl Fn(&str) -> bool) {
    let gone: BTreeSet<String> = noted.into_iter().filter(|team| !there(team)).collect();
    if !gone.is_empty() {
        Arc::make_mut(&mut kept().workers).forget(&gone);
        save_later();
    }
}

#[cfg(test)]
impl Workers {
    pub(crate) fn with_folder(folder: &str, team: &str) -> Self {
        let mut workers = Self::default();
        workers.add_folder(Path::new(folder), team);
        workers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_last_as_long_as_their_team() {
        let mut workers = Workers::with_folder("/wt/a", "one");
        workers.add_folder(Path::new("/wt/b"), "two");
        workers.sessions.insert(Uuid::from_u128(1), "one".into());
        assert_eq!(workers.team_of("/wt/a/"), Some("one"));
        assert_eq!(workers.team_of("/wt"), None);

        let saved = serde_json::to_vec(&workers).unwrap();
        assert_eq!(serde_json::from_slice::<Workers>(&saved).unwrap(), workers);

        workers.forget(&BTreeSet::from(["one".to_string()]));
        assert_eq!((workers.team_of("/wt/a"), workers.team_of("/wt/b")), (None, Some("two")));
        assert_eq!(workers.sessions().count(), 0);
    }
}
