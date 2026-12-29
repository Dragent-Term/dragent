//! The editor's Git tabs: one file's changes, all of a repository's
//! uncommitted changes, or one commit. Each is kept as a made-up path in the
//! editor's list of open tabs. A workspace can hold several repositories, so
//! the path also names the repository whenever that isn't the workspace
//! folder itself: the same file name in two repositories makes two tabs.

use std::path::{Path, PathBuf};

use warpui::{ReadModel as _, UpdateModel as _, UpdateView as _, ViewContext};

use super::action::WorkspaceAction;
use super::project_sidebar::detect::{find_git_root, normalize_path};
use super::WorkspaceView;
use crate::git_status::diff_head::GitDiffTarget;

const CHANGES: &str = ".git-diff";
const HISTORY: &str = ".git-history";
const REPO: &str = "repo";
const ALL_CHANGES: &str = "Uncommitted Changes";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReviewKind {
    File { rel_path: String, staged: bool },
    AllChanges,
    Commit { sha: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewTab {
    /// The repository, when it isn't the workspace folder's own.
    pub repo: Option<PathBuf>,
    pub kind: ReviewKind,
}

impl ReviewTab {
    pub(crate) fn path(&self) -> PathBuf {
        let mut path = PathBuf::from(match self.kind {
            ReviewKind::Commit { .. } => HISTORY,
            _ => CHANGES,
        });
        if let Some(repo) = &self.repo {
            path.push(REPO);
            path.push(hex::encode(repo.to_string_lossy().as_bytes()));
        }
        match &self.kind {
            ReviewKind::File { rel_path, staged } => {
                path.push("file");
                path.push(if *staged { "staged" } else { "working" });
                path.push(rel_path);
            }
            ReviewKind::AllChanges => path.push(ALL_CHANGES),
            ReviewKind::Commit { sha } => path.push(sha),
        }
        path
    }

    pub(crate) fn parse(path: &Path) -> Option<Self> {
        let (history, mut rest) = match path.strip_prefix(CHANGES) {
            Ok(rest) => (false, rest),
            Err(_) => (true, path.strip_prefix(HISTORY).ok()?),
        };
        let mut repo = None;
        if let Ok(named) = rest.strip_prefix(REPO) {
            let mut parts = named.components();
            let name = parts.next()?.as_os_str().to_str()?;
            repo = Some(PathBuf::from(
                String::from_utf8(hex::decode(name).ok()?).ok()?,
            ));
            rest = parts.as_path();
        }
        let kind = if history {
            let sha = rest.to_str().filter(|sha| !sha.is_empty())?;
            ReviewKind::Commit { sha: sha.into() }
        } else if rest == Path::new(ALL_CHANGES) {
            ReviewKind::AllChanges
        } else {
            let mut parts = rest.strip_prefix("file").ok()?.components();
            // Tabs saved while the app ran in another language carry that
            // language's word for "working": anything but "staged" is it.
            let staged = parts.next()?.as_os_str() == "staged";
            let rel_path = parts.as_path().to_str().filter(|path| !path.is_empty())?;
            ReviewKind::File {
                rel_path: rel_path.into(),
                staged,
            }
        };
        Some(Self { repo, kind })
    }

    /// The action that shows this tab.
    pub(crate) fn action(self) -> WorkspaceAction {
        let repo = self.repo;
        match self.kind {
            ReviewKind::File { rel_path, staged } => WorkspaceAction::OpenGitDiff {
                repo,
                rel_path,
                staged,
            },
            ReviewKind::AllChanges => WorkspaceAction::OpenGitWorktreeDiff { repo },
            ReviewKind::Commit { sha } => WorkspaceAction::OpenGitCommitDiff {
                repo,
                short_sha: sha.clone(),
                sha,
            },
        }
    }

    /// The tab's name, where its path's last part doesn't say enough.
    pub(crate) fn label(&self) -> Option<String> {
        match &self.kind {
            ReviewKind::File { rel_path, staged } => {
                let name = Path::new(rel_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(rel_path);
                let state = if *staged { "Staged" } else { "Working" };
                Some(format!("{name} — {state}"))
            }
            ReviewKind::AllChanges => {
                let repo = self.repo.as_ref()?.file_name()?.to_string_lossy();
                let title = crate::i18n::translate(
                    "workspace.project_sidebar.model.uncommitted-changes",
                    "Uncommitted Changes",
                );
                Some(format!("{repo} — {title}"))
            }
            ReviewKind::Commit { .. } => None,
        }
    }
}

/// A Git tab that has just been put in front, waiting for its contents.
pub(crate) struct OpenedReview {
    /// The repository to read.
    pub root: PathBuf,
    pub path: PathBuf,
    /// It was the tab in front already.
    pub same: bool,
}

impl WorkspaceView {
    /// The action that shows a made-up tab again (Git, an agent's changes,
    /// search results); nothing for a file.
    pub(crate) fn made_up_tab_action(path: &Path) -> Option<WorkspaceAction> {
        if let Some(review) = ReviewTab::parse(path) {
            return Some(review.action());
        }
        if let Some(attempt_id) = Self::parse_workspace_attempt_diff_tab_path(path) {
            return Some(WorkspaceAction::OpenWorkspaceAttemptChanges { attempt_id });
        }
        (path == Path::new(".search/Search Results"))
            .then_some(WorkspaceAction::OpenProjectSearchResults)
    }

    /// Put a Git tab in front. `repo` is the repository that was clicked;
    /// without one it is the workspace's own, or the one the Changes column
    /// shows when the workspace folder isn't a repository.
    pub(crate) fn show_review_tab(
        &mut self,
        repo: Option<&Path>,
        kind: ReviewKind,
        ctx: &mut ViewContext<Self>,
    ) -> Option<OpenedReview> {
        let owner_root = (self.document_center_open
            && self.document_tab_id == Some(self.active_tab_id))
        .then(|| self.document_owner_root.clone())
        .flatten();
        let active_root = self
            .tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .filter(|tab| !tab.pane.is_settings())
            .and_then(|tab| tab.project_root.clone())
            .filter(|root| root.is_dir());
        let base = owner_root.or(active_root)?;
        let own = find_git_root(&base);
        let root = repo
            .map(Path::to_path_buf)
            .or_else(|| {
                (own.as_deref() != Some(normalize_path(&base).as_path()))
                    .then(|| self.changes_member_root())
                    .flatten()
            })
            .or_else(|| own.clone())
            .unwrap_or_else(|| base.clone());
        let is_own = own.as_ref().map_or(root == base, |own| {
            *own == root || *own == normalize_path(&root)
        });
        // A repository inside the workspace never takes the editor over: its
        // other tabs and the file list stay those of the workspace folder.
        let owner = if is_own { root.clone() } else { base };
        let path = ReviewTab {
            repo: (!is_own).then(|| root.clone()),
            kind,
        }
        .path();

        // A diff click is an explicit request to see the editor, like a file
        // click from the explorer: uncover the work item surface (which
        // otherwise keeps covering the editor so the click appears to do
        // nothing) and restore a maximized dock.
        self.work_item_tab_active = false;
        self.document_terminal_maximized = false;
        self.show_document_center(ctx);
        self.document_tab_id = Some(self.active_tab_id);
        self.document_owner_root = Some(owner.clone());
        self.document_index_root = owner;
        let same = self.document_requested_path.as_ref() == Some(&path);
        if !self.document_open_paths.contains(&path) {
            self.document_open_paths.push(path.clone());
        }
        self.document_requested_path = Some(path.clone());
        self.document_preview_path = None;
        self.reveal_document_tab(&path);
        ctx.update_model(&self.project_sidebar_model, |model, _| {
            model.set_workspace_root(root.clone());
        });
        if !same {
            ctx.update_view(&self.project_sidebar_view, |view, view_ctx| {
                view.prepare_git_diff(view_ctx);
            });
        }
        Some(OpenedReview { root, path, same })
    }

    /// The folder the open buffer's path is relative to: the repository of
    /// a Git tab, else the workspace folder.
    pub(crate) fn open_buffer_root(&self, ctx: &impl warpui::ReadModel) -> PathBuf {
        let root = self
            .project_sidebar_model
            .read(ctx, |model, _| model.workspace_root().to_path_buf());
        if root.as_os_str().is_empty() {
            self.document_index_root.clone()
        } else {
            root
        }
    }

    /// The project a language server reads the open buffer in.
    pub(crate) fn language_root(&self) -> Option<PathBuf> {
        self.document_requested_path
            .as_deref()
            .and_then(ReviewTab::parse)
            .and_then(|tab| tab.repo)
            .or_else(|| self.document_owner_root.clone())
    }

    /// Git says something changed: read the open file's changes again. Only
    /// what the tab shows changes, never which panes are open or where the
    /// keyboard is, and never under unsaved typing.
    pub(crate) fn refresh_open_git_diff(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.update_model(&self.project_sidebar_model, |model, _| {
            model.forget_loaded_git_diffs();
        });
        if !self.document_center_open {
            return;
        }
        let Some(tab) = self.document_requested_path.clone() else {
            return;
        };
        let Some(ReviewTab {
            kind: ReviewKind::File { rel_path, staged },
            ..
        }) = ReviewTab::parse(&tab)
        else {
            return;
        };
        let target = if staged {
            GitDiffTarget::Staged
        } else {
            GitDiffTarget::Unstaged
        };
        let Some(root) = self.project_sidebar_model.read(ctx, |model, _| {
            model
                .shows_unedited_git_file()
                .then(|| model.workspace_root().to_path_buf())
        }) else {
            return;
        };
        let read_root = root.clone();
        ctx.spawn(
            async move {
                let (tx, rx) = futures::channel::oneshot::channel();
                crate::bg::detach(move || {
                    let _ = tx.send(crate::git_status::diff_head::fetch_structured_file_diff(
                        &read_root, &rel_path, target,
                    ));
                });
                rx.await.ok()
            },
            move |view, result, ctx| {
                let Some(Ok(diff)) = result else {
                    return;
                };
                if view.document_requested_path.as_ref() != Some(&tab) {
                    return;
                }
                ctx.update_model(&view.project_sidebar_model, |model, model_ctx| {
                    if model.workspace_root() == root
                        && model.shows_unedited_git_file()
                        && model.git_file_diff.as_ref() != Some(&diff)
                    {
                        model.set_git_file_diff(diff, model_ctx);
                    }
                });
            },
        );
    }

    /// After staging or discarding part of a file in `root`: every view of
    /// that repository's state reads it again.
    pub(crate) fn refresh_git_after_hunk(&mut self, root: &Path, ctx: &mut ViewContext<Self>) {
        self.refresh_repository_model(root, None, ctx);
        self.refresh_repo_row(root.to_path_buf(), ctx);
        self.run_on_git_terminal(ctx, |pane, ctx| {
            let git_status = pane.read(ctx, |terminal, _| terminal.git_repo_status());
            let cwd = git_status.read(ctx, |model, _| model.cwd.clone());
            ctx.update_model(&git_status, |model, model_ctx| {
                model.refresh_bypass_throttle(cwd, model_ctx);
            });
        });
    }
}
