//! The workspaces and agents automation runs made. Like a team's workers they
//! have no rows in the sidebar: a run opens from the Automations page, from
//! the bell, and from a search. Kept on disk, so no row shows for a moment
//! while the automations load.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use dragent_automations::{Run, Store};
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Rows {
    folders: BTreeSet<PathBuf>,
    sessions: BTreeSet<Uuid>,
}

impl Rows {
    /// A run made the workspace at `folder`.
    pub fn made(&self, folder: &str) -> bool {
        self.folders.contains(Path::new(folder.trim_end_matches('/')))
    }

    pub fn sessions(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.sessions.iter().copied()
    }

    fn add(&mut self, folder: &Path) {
        self.folders.insert(folder.to_path_buf());
        if let Ok(real) = folder.canonicalize() {
            self.folders.insert(real);
        }
    }

    fn add_run(&mut self, run: &Run) {
        self.sessions.extend(run.agent_pane().and_then(|pane| pane.parse::<Uuid>().ok()));
        if let Some(folder) = run.workspace_path.as_deref().filter(|_| run.snapshot.makes_workspace()) {
            self.add(folder);
        }
    }

    /// What `store` knows. A workspace the automation was pointed at is the
    /// person's own, and so is what a deleted automation left behind.
    pub(super) fn read(store: &Store) -> anyhow::Result<Self> {
        let mut rows = Self::default();
        let automations: BTreeMap<String, bool> = store
            .list_automations()?
            .into_iter()
            .map(|automation| (automation.id.clone(), automation.makes_workspace()))
            .collect();
        for placed in store.run_workspaces()? {
            let run = store.get_run(&placed.run_id)?;
            if let Some(run) = &run {
                rows.sessions.extend(run.agent_pane().and_then(|pane| pane.parse::<Uuid>().ok()));
            }
            // A run's history is only kept so long; its automation says it then.
            let made = automations
                .get(&placed.automation_id)
                .is_some_and(|makes| run.map_or(*makes, |run| run.snapshot.makes_workspace()));
            if made {
                rows.add(&placed.path);
            }
        }
        Ok(rows)
    }
}

/// Those of one organisation.
#[derive(Default)]
struct Kept {
    organisation: Option<String>,
    rows: Arc<Rows>,
}

fn path(organisation: &str) -> PathBuf {
    dragent_paths::home().join("cache").join(format!("automation-rows-{organisation}.json"))
}

fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|poison| poison.into_inner());
    let organisation = dragent_paths::organisation_id();
    if kept.organisation.as_deref() != Some(organisation.as_str()) {
        let saved = std::fs::read(path(&organisation)).ok();
        let saved = saved.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        *kept = Kept { organisation: Some(organisation), rows: Arc::new(saved.unwrap_or_default()) };
    }
    kept
}

pub(crate) fn all() -> Arc<Rows> {
    kept().rows.clone()
}

/// `run` started: noted before anything shows it.
pub(super) fn note(run: &Run) {
    change(|rows| rows.add_run(run));
}

pub(super) fn set(now: Rows) {
    change(|rows| *rows = now);
}

fn change(with: impl FnOnce(&mut Rows)) {
    let mut kept = kept();
    let mut rows = kept.rows.as_ref().clone();
    with(&mut rows);
    if rows != *kept.rows {
        kept.rows = Arc::new(rows);
        drop(kept);
        save_later();
    }
}

fn save_later() {
    static SAVING: Mutex<()> = Mutex::new(());
    crate::bg::detach(|| {
        let _saving = SAVING.lock().unwrap_or_else(|poison| poison.into_inner());
        let (path, rows) = {
            let kept = kept();
            (path(kept.organisation.as_deref().unwrap_or_default()), kept.rows.clone())
        };
        let Ok(bytes) = serde_json::to_vec(rows.as_ref()) else { return };
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let partial = path.with_extension("part");
        if std::fs::write(&partial, bytes).is_ok() {
            let _ = std::fs::rename(&partial, &path);
        }
    });
}

#[cfg(test)]
impl Rows {
    pub(crate) fn with_folder(folder: &str) -> Self {
        let mut rows = Self::default();
        rows.add(Path::new(folder));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_automations::{Automation, RunWorkspace, WorkspaceMode};

    #[test]
    fn a_workspace_the_automation_was_pointed_at_is_the_persons() {
        let store = Store::open_in_memory().unwrap();
        let mut place = |folder: &str, mode: WorkspaceMode| {
            let automation = Automation::new("Nightly", "/work/app".into(), "0 9 * * *", "claude", "look", mode, 1);
            store.save_automation(&automation).unwrap();
            let placed = RunWorkspace {
                path: folder.into(),
                run_id: format!("run-{folder}"),
                automation_id: automation.id.clone(),
                automation_name: automation.name.clone(),
                run_at_ms: Some(1),
            };
            store.record_run_workspace(&placed).unwrap();
            automation.id
        };
        let made = place("/wt/nightly", WorkspaceMode::ExistingBranch { branch: "main".into() });
        place("/wt/mine", WorkspaceMode::Pinned { path: Some("/wt/mine".into()) });
        let rows = Rows::read(&store).unwrap();
        assert!(rows.made("/wt/nightly/") && !rows.made("/wt/mine"));
        // Deleted, what it left is found in the sidebar again.
        store.delete_automation(&made).unwrap();
        assert_eq!(Rows::read(&store).unwrap(), Rows::default());
    }
}
