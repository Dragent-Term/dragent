//! Removing a coordination's worktrees when it is deleted or cleaned up.
//!
//! A worker's tab is closed before its workspace, so by the time the
//! workspace closes, no tab is rooted in the worktree and the ordinary
//! close-time removal would skip it. Every listed worktree is therefore
//! removed here, explicitly and off the UI thread, then forgotten as a
//! project. That way a half-removed folder never shows in the sidebar as a
//! project of its own.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use warpui::ViewContext;

use super::view::WorkspaceView;

/// Worktrees this module is removing. The close-time cleanup leaves them
/// alone, so two removals never race on one folder.
fn claimed() -> MutexGuard<'static, HashSet<PathBuf>> {
    static CLAIMED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    CLAIMED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// Whether a coordination cleanup owns this worktree's removal.
pub(super) fn is_claimed(path: &Path) -> bool {
    claimed().contains(path)
}

/// Marks paths as owned by a coordination cleanup. Returns only the ones
/// that were not claimed already.
fn claim(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut set = claimed();
    paths
        .into_iter()
        .filter(|path| set.insert(path.clone()))
        .collect()
}

fn release(path: &Path) {
    claimed().remove(path);
}

/// Removes one worktree of `project`. Blocking: background threads only.
/// `force` deletes uncommitted work too (the person confirmed it).
fn remove_one(project: &Path, path: &Path, force: bool) -> Result<(), String> {
    if crate::remote_fs::is_remote(path) {
        let mut command = crate::git_cmd::GitCommand::new();
        command.arg("-C").arg(project).args(["worktree", "remove"]);
        if force {
            command.arg("--force");
        }
        let output = command
            .arg("--")
            .arg(path)
            .output()
            .map_err(|error| error.to_string())?;
        return if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        };
    }
    if !path.exists() {
        return Ok(());
    }
    if force {
        // Moves the folder aside before unregistering it, so a failure
        // never leaves a checkout without its `.git` pointer.
        crate::git_status::worktree::force_remove_worktree(project, path)
    } else {
        crate::git_status::worktree::remove_worktree(project, path, false)
    }
}

impl WorkspaceView {
    /// Closes each worktree's workspace, then removes the worktree in the
    /// background and forgets it as a project.
    pub(crate) fn remove_team_worktrees(
        &mut self,
        project: PathBuf,
        remove: Vec<PathBuf>,
        force: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let remove = claim(remove);
        for path in &remove {
            if self.workspace_for(path).is_some() {
                let _ = self.delete_workspace_for_cli(path, ctx);
            }
        }
        for path in remove {
            let project = project.clone();
            ctx.spawn(
                async move {
                    let removing = path.clone();
                    let outcome = tokio::task::spawn_blocking(move || {
                        let data = super::project_data::ProjectData::locate(&removing);
                        (remove_one(&project, &removing, force), data)
                    })
                    .await;
                    (path, outcome)
                },
                |view, (path, outcome), ctx| {
                    release(&path);
                    let Ok((result, data)) = outcome else {
                        return;
                    };
                    if let Err(error) = result {
                        log::warn!(
                            "[team] couldn't remove the worktree {}: {error}",
                            path.display()
                        );
                        return;
                    }
                    view.forget_removed_project(&path, data, ctx);
                },
            );
        }
        self.sync_left_panel(ctx);
        ctx.notify();
    }

    /// A removed worktree's project entry, index and session mentions go,
    /// so the sidebar never offers it again.
    fn forget_removed_project(
        &mut self,
        path: &Path,
        data: super::project_data::ProjectData,
        ctx: &mut ViewContext<Self>,
    ) {
        data.forget(&self.persistence_writer);
        self.persistence_writer.delete_workspace_project(
            dragent_workspace_model::Project::new_for_organisation(
                &self.organisation_id,
                path.to_path_buf(),
                0,
            )
            .id,
        );
        self.open_project_roots.retain(|open| open != path);
        if self.prompt_selected_worktree.as_deref() == Some(path) {
            self.prompt_selected_worktree = None;
            self.prompt_branch = None;
        }
        self.save_session(ctx);
        self.sync_left_panel(ctx);
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claimed_worktree_is_removed_once() {
        let path = PathBuf::from("/tmp/team-cleanup-claim-test");
        assert_eq!(claim(vec![path.clone(), path.clone()]), [path.clone()]);
        assert!(is_claimed(&path));
        assert!(
            claim(vec![path.clone()]).is_empty(),
            "a second cleanup leaves it"
        );
        release(&path);
        assert!(!is_claimed(&path));
    }

    #[test]
    fn a_folder_already_gone_counts_as_removed() {
        let gone = std::env::temp_dir().join("team-cleanup-never-existed");
        assert_eq!(remove_one(Path::new("/"), &gone, true), Ok(()));
    }
}
