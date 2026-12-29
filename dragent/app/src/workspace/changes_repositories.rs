//! The Changes column of a workspace holding several repositories: one git
//! model per repository, and which of them is active (the one the commit box
//! and the git buttons act on).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use warpui::{ModelHandle, UpdateModel as _, UpdateView as _, ViewContext};

use super::project_sidebar::{find_git_root, GitPanelRepository};
use super::WorkspaceView;
use crate::git_status::{GitRepoStatusEvent, GitRepoStatusModel};

/// What the workspace remembers about the active repository.
#[derive(Default)]
pub(crate) struct ChangesChoice {
    /// The workspace `changes_repo` was picked in.
    workspace: Option<PathBuf>,
    /// The repositories picked in the workspaces left since.
    picks: HashMap<PathBuf, PathBuf>,
    /// Workspaces whose active repository no longer moves by itself.
    settled: HashSet<PathBuf>,
    /// Repositories whose model has read its status at least once.
    reported: HashSet<PathBuf>,
    /// The repository the column showed last, and whether its workspace
    /// held several.
    shown: Option<(PathBuf, bool)>,
}

impl WorkspaceView {
    /// The repositories the Changes column lists: every git repository of
    /// the workspace, in project order. Empty with fewer than two.
    pub(crate) fn changes_repositories(&self) -> Vec<GitPanelRepository> {
        self.several_git_roots()
            .into_iter()
            .filter_map(|(name, root)| {
                let model = self.member_git_model(&root)?;
                Some(GitPanelRepository { name, root, model })
            })
            .collect()
    }

    fn several_git_roots(&self) -> Vec<(String, PathBuf)> {
        let git: Vec<_> = self
            .workspace_repos()
            .iter()
            .filter(|repo| repo.is_git)
            .map(|repo| (repo.name.clone(), repo.root.clone()))
            .collect();
        if git.len() > 1 {
            git
        } else {
            Vec::new()
        }
    }

    pub(crate) fn member_git_model(&self, root: &Path) -> Option<ModelHandle<GitRepoStatusModel>> {
        self.member_git_models
            .iter()
            .find(|(member, _)| member == root)
            .map(|(_, model)| model.clone())
    }

    /// The member repository the git panel shows, with its model. Nothing
    /// when the panel follows the terminal or the folder.
    pub(crate) fn member_panel(
        &self,
    ) -> Option<(Option<ModelHandle<GitRepoStatusModel>>, PathBuf)> {
        let root = self.changes_member_root()?;
        let model = self.member_git_model(&root).or_else(|| {
            self.folder_git_model
                .clone()
                .filter(|_| self.folder_git_root.as_ref() == Some(&root))
        });
        (model.is_some() || !self.several_git_roots().is_empty()).then_some((model, root))
    }

    /// Another workspace came in front: its own pick counts again.
    pub(crate) fn follow_changes_workspace(&mut self) {
        let workspace = self.active_project_root();
        let choice = &mut self.changes_choice;
        if choice.workspace == workspace {
            return;
        }
        let mut pick = self.changes_repo.take();
        if let Some(left) = choice.workspace.take() {
            match pick.take() {
                Some(pick) => choice.picks.insert(left, pick),
                None => choice.picks.remove(&left),
            };
        }
        self.changes_repo = pick.or_else(|| choice.picks.get(workspace.as_ref()?).cloned());
        choice.workspace = workspace;
    }

    /// One git model per repository of a workspace holding several: the
    /// ones still wanted stay, the others go.
    pub(crate) fn sync_member_git_models(&mut self, ctx: &mut ViewContext<Self>) {
        let mut old = std::mem::take(&mut self.member_git_models);
        for (_, root) in self.several_git_roots() {
            if let Some(index) = old.iter().position(|(member, _)| *member == root) {
                let kept = old.remove(index);
                self.member_git_models.push(kept);
                continue;
            }
            let model = ctx.add_model(|mctx| GitRepoStatusModel::new(root.clone(), mctx));
            let member = root.clone();
            ctx.subscribe_to_model(&model, move |view, _, event, ctx| {
                view.on_member_git_event(&member, event, ctx);
            });
            self.member_git_models.push((root, model));
        }
        for (root, model) in old {
            self.changes_choice.reported.remove(&root);
            // Its subscription answers for a member only.
            if self
                .folder_git_model
                .as_ref()
                .is_some_and(|folder| folder.id() == model.id())
            {
                self.folder_git_model = None;
                self.folder_git_root = None;
            }
        }
    }

    /// Whether `root`'s model has read its status at least once.
    pub(crate) fn member_git_reported(&self, root: &Path) -> bool {
        self.changes_choice.reported.contains(root)
    }

    fn on_member_git_event(
        &mut self,
        root: &Path,
        event: &GitRepoStatusEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.member_git_model(root).is_none() {
            return;
        }
        if matches!(event, GitRepoStatusEvent::Updated { .. }) {
            self.changes_choice.reported.insert(root.to_path_buf());
            if self.folder_git_root.as_deref() == Some(root) {
                // Without asking the model again: it has just answered.
                self.rescan_document_tree(ctx);
            }
            let open_root = self
                .project_sidebar_model
                .read(ctx, |model, _| model.workspace_root().to_path_buf());
            if open_root == root {
                self.refresh_open_git_diff(ctx);
            }
            self.activate_first_changed_repository(ctx);
        }
        self.notify_changes_column(ctx);
    }

    fn notify_changes_column(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.update_view(&self.project_sidebar_view, |_, view_ctx| view_ctx.notify());
        ctx.notify();
    }

    /// The model of repository `root` reads it again: only `paths`, or all
    /// of it.
    pub(crate) fn refresh_repository_model(
        &mut self,
        root: &Path,
        paths: Option<Vec<PathBuf>>,
        ctx: &mut ViewContext<Self>,
    ) {
        let model = self.member_git_model(root).or_else(|| {
            self.folder_git_model
                .clone()
                .filter(|_| self.folder_git_root.as_deref() == Some(root))
        });
        let Some(model) = model else {
            return;
        };
        let root = root.to_path_buf();
        ctx.update_model(&model, |model, mctx| match paths {
            Some(paths) => model.refresh_scoped(root, paths, mctx),
            None => model.refresh_bypass_throttle(root, mctx),
        });
    }

    /// Make `repo` the active repository, when it is one of the workspace's.
    /// Neither the sidebar, its page nor the keyboard moves.
    pub(crate) fn focus_changes_repository(&mut self, repo: PathBuf, ctx: &mut ViewContext<Self>) {
        if !self
            .workspace_repos()
            .iter()
            .any(|member| member.is_git && member.root == repo)
        {
            return;
        }
        let active = self.changes_member_root().as_ref() == Some(&repo)
            && self.folder_git_root.as_ref() == Some(&repo);
        self.set_changes_repo(Some(repo), active, ctx);
    }

    /// The person's pick (`None`: the default repository). `active` spares
    /// a repository already shown another read.
    pub(crate) fn set_changes_repo(
        &mut self,
        repo: Option<PathBuf>,
        active: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.follow_changes_workspace();
        self.changes_repo = repo;
        if let Some(workspace) = self.changes_choice.workspace.clone() {
            self.changes_choice.settled.insert(workspace);
        }
        if active {
            self.sync_changes_panel(ctx);
        } else {
            self.sync_folder_git_model(ctx);
        }
        ctx.notify();
    }

    /// Once per workspace, and never after the person has picked: with
    /// nothing changed in the default repository, start on the first one
    /// that has changes.
    fn activate_first_changed_repository(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.changes_choice.workspace.clone() else {
            return;
        };
        if self.active_project_root().as_ref() != Some(&workspace)
            || self.changes_repo.is_some()
            || self.changes_choice.settled.contains(&workspace)
            || self
                .member_git_models
                .iter()
                .any(|(root, _)| !self.member_git_reported(root))
        {
            return;
        }
        let changed: Vec<PathBuf> = self
            .member_git_models
            .iter()
            .filter(|(_, model)| {
                model.read(ctx, |model, _| {
                    model
                        .status
                        .as_ref()
                        .is_some_and(|status| !status.entries.is_empty())
                })
            })
            .map(|(root, _)| root.clone())
            .collect();
        let Some(first) = changed.first().cloned() else {
            return;
        };
        self.changes_choice.settled.insert(workspace);
        let editor = self
            .project_sidebar_view
            .read(ctx, |sidebar, _| sidebar.git_commit_editor.clone());
        let writing = editor.read(ctx, |editor, _| !editor.get_text().trim().is_empty());
        let active_changed = self
            .changes_member_root()
            .is_some_and(|active| changed.contains(&active));
        if !writing && !active_changed {
            self.changes_repo = Some(first);
            self.sync_folder_git_model(ctx);
        }
    }

    /// Bring the git panel in step with the repositories and the active one
    /// now, not at the next paint. When the active repository is another
    /// than before, its history and commit message replace the last one's.
    pub(crate) fn sync_changes_panel(&mut self, ctx: &mut ViewContext<Self>) {
        let repositories = self.changes_repositories();
        let several = !self.several_git_roots().is_empty();
        let member = self.member_panel();
        let id = |model: &Option<ModelHandle<GitRepoStatusModel>>| {
            model.as_ref().map(|model| model.id())
        };
        let mut repaint = false;
        {
            let mut panel = self.git_panel_state.borrow_mut();
            repaint |= panel.repositories.len() != repositories.len()
                || panel
                    .repositories
                    .iter()
                    .zip(&repositories)
                    .any(|(old, new)| old.root != new.root || old.model.id() != new.model.id());
            panel.repositories = repositories;
            if let Some((model, root)) = member {
                repaint |= panel.cwd.as_ref() != Some(&root) || id(&panel.git_model) != id(&model);
                panel.git_model = model;
                panel.cwd = Some(root);
                panel.terminal_view_id = None;
            }
        }
        if let Some(root) = self.changes_shown_root() {
            let last = self.changes_choice.shown.replace((root.clone(), several));
            if let Some((previous, was_several)) = last.filter(|(last, _)| *last != root) {
                {
                    let mut panel = self.git_panel_state.borrow_mut();
                    // The same path can be changed in both.
                    panel.armed_discard = None;
                    // Still the repository just left: the history below
                    // reads the new one's.
                    if (several || was_several) && panel.cwd.as_ref() == Some(&previous) {
                        panel.cwd = Some(find_git_root(&root).unwrap_or_else(|| root.clone()));
                        panel.git_model = self.folder_git_model.clone();
                        panel.terminal_view_id = None;
                    }
                }
                if several || was_several {
                    ctx.update_view(&self.project_sidebar_view, |view, view_ctx| {
                        view.changes_repository_picked(
                            Some(previous.as_path()),
                            Some(root.as_path()),
                            view_ctx,
                        );
                    });
                }
                repaint = true;
            }
        }
        if repaint {
            self.notify_changes_column(ctx);
        }
    }
}
