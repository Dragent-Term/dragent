//! A file that belongs to no open project is shown to be read: a link in a
//! conversation can lead anywhere on the disk, and a slip of the keyboard
//! there would change something no project keeps track of.

use std::path::{Path, PathBuf};

use super::project_sidebar::detect::{find_git_root, normalize_path};
use super::view::WorkspaceView;

/// The folders whose files are the person's to change.
pub(super) struct Projects {
    front: Option<PathBuf>,
    open: Vec<PathBuf>,
}

impl WorkspaceView {
    pub(super) fn open_projects(&self) -> Projects {
        Projects {
            front: self
                .tabs
                .iter()
                .find(|tab| tab.id == self.active_tab_id)
                .and_then(|tab| tab.project_root.clone()),
            open: self.tabs.iter().filter_map(|tab| tab.project_root.clone()).collect(),
        }
    }
}

impl Projects {
    /// Whether `file` is in none of them. Reads the disk: not for the
    /// interface thread.
    pub(super) fn leave_out(&self, file: &Path) -> bool {
        // Without a project there is no outside.
        let Some(front) = &self.front else {
            return false;
        };
        if self.open.iter().any(|root| file.starts_with(root)) {
            return false;
        }
        // The shell may be somewhere inside the repository.
        let mut roots = self.open.clone();
        roots.extend(find_git_root(front));
        let file = normalize_path(file);
        !roots.iter().any(|root| file.starts_with(normalize_path(root)))
    }
}

#[cfg(test)]
#[path = "outside_files_tests.rs"]
mod tests;
