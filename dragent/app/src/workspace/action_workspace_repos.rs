//! The running workspace's repositories: reading them and their git
//! state, the Changes column's repository choice, batch actions across
//! them, and the per-repository base branches chosen on the creation
//! screen. The git and `gh` work runs off the UI thread.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use warpui::{
    ReadModel as _, TypedActionView as _, UpdateModel as _, UpdateView as _, ViewContext,
};

use super::action::{CreationRepoAction, PromptMenu, WorkspaceAction};
use super::creation_repos;
use super::workspace_repos::{self, BatchOp, BatchOutcome, WorkspaceRepo};
use super::WorkspaceView;

/// How long the repositories' git state (with pull requests) counts as
/// fresh before an ordinary refresh reads it again.
const WORKSPACE_REPOS_FRESH_SECS: u64 = 30;

impl WorkspaceView {
    /// The active workspace's repositories (empty for a single-repository
    /// workspace), read once per workspace root.
    pub(crate) fn workspace_repos(&self) -> Rc<Vec<WorkspaceRepo>> {
        let Some(root) = self.active_project_root() else {
            return Rc::new(Vec::new());
        };
        if let Some((cached_root, repos)) = self.workspace_repos_cache.borrow().as_ref() {
            if *cached_root == root {
                return repos.clone();
            }
        }
        let repos = Rc::new(workspace_repos::workspace_repositories(&root));
        *self.workspace_repos_cache.borrow_mut() = Some((root, repos.clone()));
        repos
    }

    /// The member repository the Changes column shows instead of the
    /// workspace folder, in a multi-repo workspace: the one picked, else
    /// the first repository when the workspace folder is not one itself.
    /// With several git repositories it is always one of them, the
    /// workspace folder's own included.
    pub(crate) fn changes_member_root(&self) -> Option<PathBuf> {
        let root = self.active_project_root()?;
        let repos = self.workspace_repos();
        if repos.is_empty() {
            return None;
        }
        let picked = self
            .changes_repo
            .as_ref()
            .filter(|picked| {
                repos
                    .iter()
                    .any(|repo| repo.is_git && &repo.root == *picked)
            })
            .cloned()
            .or_else(|| workspace_repos::default_changes_repo(&root, &repos));
        let git: Vec<&PathBuf> = repos
            .iter()
            .filter(|repo| repo.is_git)
            .map(|repo| &repo.root)
            .collect();
        if git.len() > 1 {
            return picked.or_else(|| {
                let own = git.iter().find(|repo| ***repo == root);
                own.or(git.first()).map(|repo| (*repo).clone())
            });
        }
        picked.filter(|picked| *picked != root)
    }

    /// The repository the Changes column shows (for the repository bar).
    pub(crate) fn changes_shown_root(&self) -> Option<PathBuf> {
        self.changes_member_root()
            .or_else(|| self.active_project_root())
    }

    /// The repository the Environment card's git buttons act on: the
    /// unfolded one, else the workspace's first git member, else the
    /// workspace folder when it is itself a repository.
    pub(crate) fn active_git_repository(&self) -> Option<PathBuf> {
        if let Some(root) = self
            .creation_expanded_repository
            .clone()
            .map(PathBuf::from)
            .filter(|root| crate::console::dir_context::is_git_repo(root))
        {
            return Some(root);
        }
        if let Some(repo) = self.workspace_repos().iter().find(|repo| repo.is_git) {
            return Some(repo.root.clone());
        }
        self.active_project_root()
            .filter(|root| crate::console::dir_context::is_git_repo(root))
    }

    /// Pick a folder on this computer to add as a workspace repository.
    pub(crate) fn pick_workspace_repository(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.open_file_picker(
            move |result, ctx| {
                if let Ok(paths) = result {
                    if let Some(path) = paths.into_iter().next() {
                        ctx.dispatch_typed_action_deferred(WorkspaceAction::CreationRepository(
                            CreationRepoAction::AddWorkspaceMember { path },
                        ));
                    }
                }
            },
            warpui_core::platform::FilePickerConfiguration::new().folders_only(),
        );
    }

    /// Add an existing project member to this workspace's member list.
    pub(crate) fn add_workspace_member(&mut self, path: String, ctx: &mut ViewContext<Self>) {
        let Some(anchor) = self.active_project_root() else {
            return;
        };
        let Some(member) = crate::settings::project_members::member_at_path(Path::new(&path))
        else {
            return;
        };
        crate::settings::RepoSettingsStore::mutate(&anchor, |settings| {
            if !crate::settings::project_members::is_explicit(
                settings.anchor_root.as_deref(),
                &settings.members,
            ) {
                settings.members = settings.effective_members(&anchor);
            }
            if settings.anchor_root.is_none() {
                settings.anchor_root = Some(anchor.display().to_string());
            }
            crate::settings::project_members::add_member(&mut settings.members, member.clone());
        });
        self.after_workspace_members_changed(ctx);
    }

    /// Remove a member from this workspace's member list.
    pub(crate) fn remove_workspace_member(&mut self, path: String, ctx: &mut ViewContext<Self>) {
        let Some(anchor) = self.active_project_root() else {
            return;
        };
        crate::settings::RepoSettingsStore::mutate(&anchor, |settings| {
            settings.members.retain(|member| member.source_path != path);
        });
        self.after_workspace_members_changed(ctx);
    }

    /// Reorder a member within this workspace's member list.
    pub(crate) fn move_workspace_member(
        &mut self,
        path: String,
        delta: isize,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(anchor) = self.active_project_root() else {
            return;
        };
        crate::settings::RepoSettingsStore::mutate(&anchor, |settings| {
            let Some(index) = settings
                .members
                .iter()
                .position(|member| member.source_path == path)
            else {
                return;
            };
            let last = settings.members.len().saturating_sub(1) as isize;
            let target = (index as isize + delta).clamp(0, last) as usize;
            if target != index {
                settings.members.swap(index, target);
            }
        });
        self.after_workspace_members_changed(ctx);
    }

    fn after_workspace_members_changed(&mut self, ctx: &mut ViewContext<Self>) {
        *self.workspace_repos_cache.borrow_mut() = None;
        self.workspace_repos_refreshed = None;
        self.sync_folder_git_model(ctx);
        self.refresh_workspace_repo_statuses(true, ctx);
        ctx.notify();
    }

    /// Read the workspace repositories' git state, pull requests and
    /// checks included. Skipped while the last read is fresh unless
    /// `force`.
    pub(crate) fn refresh_workspace_repo_statuses(
        &mut self,
        force: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(root) = self.active_project_root() else {
            return;
        };
        // A new root is read fresh (its repositories may have changed).
        if self
            .workspace_repos_cache
            .borrow()
            .as_ref()
            .is_some_and(|(cached, _)| *cached != root)
            || force
        {
            *self.workspace_repos_cache.borrow_mut() = None;
        }
        let repos = self.workspace_repos();
        if repos.is_empty() {
            return;
        }
        if !force {
            if let Some((last_root, at)) = &self.workspace_repos_refreshed {
                if *last_root == root && at.elapsed().as_secs() < WORKSPACE_REPOS_FRESH_SECS {
                    return;
                }
            }
        }
        self.workspace_repos_refreshed = Some((root, web_time::Instant::now()));
        let roots: Vec<PathBuf> = repos.iter().map(|repo| repo.root.clone()).collect();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    roots
                        .into_iter()
                        .map(|root| {
                            let status = creation_repos::read_status(&root, true);
                            (root.to_string_lossy().into_owned(), status)
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            |view, statuses, ctx| {
                for (key, status) in statuses {
                    view.creation_repo_status.insert(key, status);
                }
                ctx.notify();
            },
        );
    }

    /// Watch the workspace's own repositories: the folder git model's and
    /// every git member of a multi-repo workspace. A change refreshes that
    /// repository's row, the Changes column and the Changes summary at once.
    pub(crate) fn sync_workspace_git_watchers(&mut self, ctx: &mut ViewContext<Self>) {
        let mut wanted: Vec<PathBuf> = self
            .workspace_repos()
            .iter()
            .filter(|repo| repo.is_git)
            .map(|repo| repo.root.clone())
            .collect();
        ctx.update_model(&self.project_sidebar_model, |model, model_ctx| {
            model.set_member_repositories(wanted.clone(), model_ctx);
        });
        if let Some(folder) = self.folder_git_root.clone() {
            if !wanted.contains(&folder) {
                wanted.push(folder);
            }
        }
        // Stop the ones no longer wanted.
        self.workspace_git_watchers.retain(|(root, stop)| {
            let keep = wanted.contains(root);
            if !keep {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            keep
        });
        for root in wanted {
            if self
                .workspace_git_watchers
                .iter()
                .any(|(watched, _)| *watched == root)
            {
                continue;
            }
            let (tx, rx) = async_channel::bounded::<Vec<PathBuf>>(16);
            let stop = crate::git_status::spawn_git_file_watcher(root.clone(), tx);
            let changed_root = root.clone();
            ctx.spawn_stream_local(
                rx,
                move |view, paths: Vec<PathBuf>, ctx| {
                    view.on_workspace_repo_changed(&changed_root, paths, ctx);
                },
                |_, _| {},
            );
            self.workspace_git_watchers.push((root, stop));
        }
    }

    /// Files changed in one of the workspace's repositories.
    fn on_workspace_repo_changed(
        &mut self,
        root: &Path,
        paths: Vec<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        // A watcher for a repository the workspace has left may still have
        // a batch queued.
        if !self
            .workspace_git_watchers
            .iter()
            .any(|(watched, _)| watched == root)
        {
            return;
        }
        self.refresh_repository_model(root, Some(paths), ctx);
        ctx.update_model(&self.project_sidebar_model, |model, model_ctx| {
            model.refresh_git_status(model_ctx);
        });
        self.refresh_repo_row(root.to_path_buf(), ctx);
        if let Some(active) = self.active_project_root() {
            self.refresh_worktree_git_status(active, ctx);
        }
    }

    /// Re-read one repository's row now (local git only: the pull request
    /// and its checks keep their last answer until the next full read).
    pub(crate) fn refresh_repo_row(&mut self, root: PathBuf, ctx: &mut ViewContext<Self>) {
        let key = root.to_string_lossy().into_owned();
        if !self.creation_repo_status.contains_key(&key)
            && !self.workspace_repos().iter().any(|repo| repo.root == root)
        {
            return;
        }
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || creation_repos::read_status(&root, false))
                    .await
                    .ok()
            },
            move |view, status, ctx| {
                let Some(mut status) = status else {
                    return;
                };
                if let Some(previous) = view.creation_repo_status.get(&key) {
                    if previous.branch == status.branch {
                        status.pull_request = previous.pull_request.clone();
                        status.checks = previous.checks;
                    }
                }
                if view.creation_repo_status.get(&key) != Some(&status) {
                    view.creation_repo_status.insert(key, status);
                    ctx.notify();
                }
            },
        );
    }

    /// A file was saved from the editor: every git view that covers it
    /// re-reads now, scoped to that file.
    pub(crate) fn refresh_git_after_save(&mut self, path: PathBuf, ctx: &mut ViewContext<Self>) {
        let terminals: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.pane {
                super::pane::WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
                _ => None,
            })
            .collect();
        for terminal in terminals {
            let model = terminal.read(ctx, |terminal, _| terminal.git_repo_status());
            let covers = model.read(ctx, |model, _| {
                // Ancestor `.git` walk, not a git subprocess: this
                // runs after every save on the UI thread.
                let repo = super::project_sidebar::find_git_root(&model.cwd)
                    .unwrap_or_else(|| model.cwd.clone());
                path.starts_with(&repo).then_some(model.cwd.clone())
            });
            if let Some(cwd) = covers {
                let changed = vec![path.clone()];
                ctx.update_model(&model, |model, mctx| {
                    model.refresh_scoped(cwd, changed, mctx)
                });
            }
        }
        if let Some(folder) = self.folder_git_root.clone() {
            if self.member_git_model(&folder).is_none() && path.starts_with(&folder) {
                self.refresh_repository_model(&folder, Some(vec![path.clone()]), ctx);
            }
        }
        let member = self
            .workspace_repos()
            .iter()
            .filter(|repo| repo.is_git && path.starts_with(&repo.root))
            .max_by_key(|repo| repo.root.components().count())
            .map(|repo| repo.root.clone());
        if let Some(member) = member {
            if self.member_git_model(&member).is_some() {
                self.refresh_repository_model(&member, Some(vec![path.clone()]), ctx);
            }
            self.refresh_repo_row(member, ctx);
        }
        if let Some(active) = self.active_project_root() {
            self.refresh_worktree_git_status(active, ctx);
        }
    }

    /// A new terminal tab in the running workspace, started in one of its
    /// repositories (the tab stays part of the workspace).
    pub(crate) fn open_terminal_in_member(&mut self, root: PathBuf, ctx: &mut ViewContext<Self>) {
        if !root.is_dir() {
            return;
        }
        let workspace_root = self.active_project_root();
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Terminal".to_string());
        self.document_center_open = false;
        self.document_terminal_visible = false;
        let tab = self.create_tab_with_cwd(ctx, Some(name), None, root, workspace_root);
        let id = tab.id;
        self.tabs.push(tab);
        self.active_tab_id = id;
        self.split_tree = None;
        self.touch_tab_mru(id);
        self.project_start_visible = false;
        self.switch_workspace_work_for_tab(id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_left_panel(ctx);
        ctx.notify();
    }

    /// Show one repository in the Changes column and open the column on it.
    pub(crate) fn select_changes_repo(
        &mut self,
        root: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.prompt_menu = None;
        match root {
            Some(root) => self.focus_changes_repository(root, ctx),
            None => self.set_changes_repo(None, false, ctx),
        }
        if self.environment_page != super::environment_panel::EnvironmentPage::Changes {
            self.handle_action(
                &WorkspaceAction::SetEnvironmentPage {
                    page: super::environment_panel::EnvironmentPage::Changes,
                },
                ctx,
            );
        }
        ctx.notify();
    }

    /// Open the base-branch menu for one repository and read its branches.
    pub(crate) fn choose_member_base(&mut self, key: String, ctx: &mut ViewContext<Self>) {
        self.creation_expanded_repository = Some(key.clone());
        self.prompt_menu = Some(PromptMenu::CreationMemberBase);
        self.prompt_menu_from_environment = true;
        self.creation_member_branches = Some((key.clone(), None));
        ctx.notify();
        let read_key = key.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || member_branches(Path::new(&read_key)))
                    .await
                    .unwrap_or_default()
            },
            move |view, branches, ctx| {
                if view
                    .creation_member_branches
                    .as_ref()
                    .is_some_and(|(for_key, _)| *for_key == key)
                {
                    view.creation_member_branches = Some((key, Some(branches)));
                    ctx.notify();
                }
            },
        );
    }

    pub(crate) fn set_member_base(
        &mut self,
        key: String,
        base: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        match base {
            Some(base) => {
                self.creation_member_bases.insert(key, base);
            }
            None => {
                self.creation_member_bases.remove(&key);
            }
        }
        self.prompt_menu = None;
        ctx.notify();
    }

    pub(crate) fn open_batch_menu(&mut self, ctx: &mut ViewContext<Self>) {
        self.prompt_menu = Some(PromptMenu::WorkspaceRepositoriesBatch);
        self.prompt_menu_from_environment = true;
        self.prompt_notice = None;
        self.refresh_workspace_repo_statuses(true, ctx);
        ctx.notify();
    }

    pub(crate) fn toggle_batch_exclude(&mut self, key: String, ctx: &mut ViewContext<Self>) {
        if !self.batch_excluded.remove(&key) {
            self.batch_excluded.insert(key);
        }
        ctx.notify();
    }

    /// Run one batch action, one repository after another, over the
    /// included repositories that have something for it.
    pub(crate) fn run_batch(&mut self, op: BatchOp, ctx: &mut ViewContext<Self>) {
        if self.batch_busy.is_some() || self.creation_repo_busy.is_some() {
            return;
        }
        let repos = self.workspace_repos();
        let targets: Vec<(String, PathBuf)> = repos
            .iter()
            .filter(|repo| repo.is_git && !self.batch_excluded.contains(&repo.key()))
            .filter(|repo| {
                self.creation_repo_status
                    .get(&repo.key())
                    .is_some_and(|status| op.applies_to(status))
            })
            .map(|repo| (repo.name.clone(), repo.root.clone()))
            .collect();
        if targets.is_empty() {
            self.prompt_notice = Some(crate::i18n::translate("workspace.project_prompt.nothing-to-do-repositories", "Nothing to do in the chosen repositories."));
            ctx.notify();
            return;
        }
        let message = ctx.update_view(&self.creation_commit_editor, |editor, _| {
            editor.get_text().trim().to_string()
        });
        let needs_message = op.includes_commit()
            && targets.iter().any(|(_, root)| {
                self.creation_repo_status
                    .get(&root.to_string_lossy().into_owned())
                    .is_some_and(|status| status.changed_files > 0)
            });
        if needs_message && message.is_empty() {
            self.prompt_menu = Some(PromptMenu::WorkspaceRepositoriesBatch);
            self.prompt_notice = Some(crate::i18n::translate("workspace.tabs_git.write-commit-message-first", "Write a commit message first."));
            ctx.notify();
            return;
        }
        self.batch_busy = Some(op);
        self.prompt_notice = None;
        ctx.notify();
        let commit_editor = self.creation_commit_editor.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    targets
                        .into_iter()
                        .map(|(name, root)| BatchOutcome {
                            result: workspace_repos::run_batch_one(&root, op, &message),
                            name,
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            move |view, outcomes, ctx| {
                view.batch_busy = None;
                if op.includes_commit() && outcomes.iter().any(|outcome| outcome.result.is_ok()) {
                    ctx.update_view(&commit_editor, |editor, editor_ctx| {
                        editor.set_text("", editor_ctx);
                    });
                }
                view.prompt_notice = Some(workspace_repos::batch_summary(op, &outcomes));
                view.refresh_workspace_repo_statuses(true, ctx);
                view.sync_folder_git_model(ctx);
                for repository in view.changes_repositories() {
                    view.refresh_repository_model(&repository.root, None, ctx);
                }
                if let Some(root) = view.active_project_root() {
                    view.refresh_worktree_git_status(root, ctx);
                }
                ctx.notify();
            },
        );
    }
}

/// A repository's branches as base-branch choices: local branches and the
/// remotes' branches (by their own name), the remote default first.
fn member_branches(root: &Path) -> Vec<String> {
    use crate::process_ext::NoWindow as _;
    let output = crate::git_cmd::GitCommand::new()
        .no_window()
        .current_dir(root)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_branch_refs(
        &text,
        super::project_naming::local_branch_name(root).as_deref(),
    )
}

/// Branch names from `for-each-ref` output: remote branches lose their
/// remote's name, `HEAD` aliases are dropped, duplicates merge, `main` /
/// `master` / `develop` lead.
fn parse_branch_refs(text: &str, current: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let name = if let Some(local) = line.strip_prefix("refs/heads/") {
            local.to_string()
        } else if let Some(remote) = line.strip_prefix("refs/remotes/") {
            match remote.split_once('/') {
                Some((_, branch)) if branch != "HEAD" => branch.to_string(),
                _ => continue,
            }
        } else {
            continue;
        };
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let rank = |name: &str| match name {
        "main" => 0,
        "master" => 1,
        "develop" => 2,
        _ if Some(name) == current => 3,
        _ => 4,
    };
    names.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    names
}

#[cfg(test)]
mod tests {
    use super::parse_branch_refs;

    #[test]
    fn branch_refs_merge_remotes_and_lead_with_defaults() {
        let text = "refs/heads/feature\nrefs/heads/main\nrefs/remotes/origin/HEAD\nrefs/remotes/origin/main\nrefs/remotes/upstream/develop\n";
        assert_eq!(
            parse_branch_refs(text, Some("feature")),
            vec!["main", "develop", "feature"]
        );
    }
}
