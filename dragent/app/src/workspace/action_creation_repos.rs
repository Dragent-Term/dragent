//! Actions of the creation overlay's repository sections and of the
//! Publish repository dialog. The git and provider work itself lives in
//! [`super::creation_repos`] and always runs off the UI thread.

use std::path::PathBuf;

use warpui::{UpdateView as _, ViewContext};

use super::action::{CreationRepoAction, PromptMenu, PublishAction, WorkspaceAction};
use super::creation_repos::{self, PublishDialog, PublishRequest, RepoGitOp};
use super::WorkspaceView;

impl WorkspaceView {
    /// Re-read the git state of every repository section that shows (the
    /// pinned ones), asking for the open pull request only for the one
    /// that is unfolded.
    pub(crate) fn refresh_creation_repo_statuses(&mut self, ctx: &mut ViewContext<Self>) {
        let keys = self.creation_pinned_repositories.clone();
        if keys.is_empty() {
            return;
        }
        // The open pull request is a network call, only worth it where the
        // section shows git actions (not on the creation screen).
        let expanded = if super::project_prompt::CREATION_REPO_GIT_ACTIONS {
            self.creation_expanded_repository.clone()
        } else {
            None
        };
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    keys.into_iter()
                        .map(|key| {
                            let with_pr = expanded.as_deref() == Some(key.as_str());
                            let status = creation_repos::read_status(&PathBuf::from(&key), with_pr);
                            (key, status)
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

    pub(crate) fn handle_creation_repo_action(
        &mut self,
        action: &CreationRepoAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            CreationRepoAction::OpenMenu { key } => {
                self.creation_expanded_repository = Some(key.clone());
                self.prompt_menu = Some(PromptMenu::CreationRepositoryGit);
                self.prompt_menu_from_environment = true;
                self.refresh_creation_repo_statuses(ctx);
                if !self.project_start_visible {
                    self.refresh_workspace_repo_statuses(false, ctx);
                }
                ctx.notify();
            }
            CreationRepoAction::Unpin { key } => {
                self.creation_pinned_repositories
                    .retain(|pinned| pinned != key);
                if self.creation_expanded_repository.as_deref() == Some(key.as_str()) {
                    self.creation_expanded_repository = None;
                }
                ctx.notify();
            }
            CreationRepoAction::ToggleShowAll => {
                self.creation_repos_show_all = !self.creation_repos_show_all;
                ctx.notify();
            }
            CreationRepoAction::Run { root, op } => {
                self.run_creation_repo_op(root.clone(), *op, ctx)
            }
            CreationRepoAction::ChooseBase { key } => self.choose_member_base(key.clone(), ctx),
            CreationRepoAction::SetBase { key, base } => {
                self.set_member_base(key.clone(), base.clone(), ctx)
            }
            CreationRepoAction::SelectChanges { root } => {
                self.select_changes_repo(root.clone(), ctx)
            }
            CreationRepoAction::OpenBatch => self.open_batch_menu(ctx),
            CreationRepoAction::ToggleBatchExclude { key } => {
                self.toggle_batch_exclude(key.clone(), ctx)
            }
            CreationRepoAction::RunBatch { op } => self.run_batch(*op, ctx),
            CreationRepoAction::RefreshWorkspace => self.refresh_workspace_repo_statuses(true, ctx),
            CreationRepoAction::AddWorkspaceRepository => self.pick_workspace_repository(ctx),
            CreationRepoAction::AddWorkspaceMember { path } => {
                self.add_workspace_member(path.clone(), ctx)
            }
            CreationRepoAction::RemoveWorkspaceMember { path } => {
                self.remove_workspace_member(path.clone(), ctx)
            }
            CreationRepoAction::MoveWorkspaceMember { path, delta } => {
                self.move_workspace_member(path.clone(), *delta, ctx)
            }
        }
    }

    pub(crate) fn run_creation_repo_op(
        &mut self,
        root: PathBuf,
        op: RepoGitOp,
        ctx: &mut ViewContext<Self>,
    ) {
        let key = root.to_string_lossy().into_owned();
        if self.creation_repo_busy.is_some() {
            return;
        }
        if op == RepoGitOp::ViewPr {
            self.prompt_menu = None;
            let url = self
                .creation_repo_status
                .get(&key)
                .and_then(|status| status.pull_request.as_ref())
                .map(|(_, url)| url.clone());
            if let Some(url) = url {
                self.open_link(&url, ctx);
            }
            ctx.notify();
            return;
        }
        let message = ctx.update_view(&self.creation_commit_editor, |editor, _| {
            editor.get_text().trim().to_string()
        });
        if op.includes_commit() && message.is_empty() {
            // The menu holds the message box: open it so the message can
            // be written, with the reason beside it.
            self.creation_expanded_repository = Some(key);
            self.prompt_menu = Some(PromptMenu::CreationRepositoryGit);
            self.prompt_menu_from_environment = true;
            self.prompt_notice = Some(crate::i18n::translate("workspace.tabs_git.write-a-commit-message-first", "Write a commit message first.").to_string());
            ctx.notify();
            return;
        }
        self.prompt_menu = None;
        self.prompt_notice = None;
        self.creation_repo_busy = Some((key, op));
        ctx.notify();
        let commit_editor = self.creation_commit_editor.clone();
        ctx.spawn(
            async move {
                let run_root = root.clone();
                let result = tokio::task::spawn_blocking(move || {
                    // A pull request is created by the shared `gh` flow
                    // below; this step commits and pushes what it needs.
                    let prepare = match op {
                        RepoGitOp::CommitPushPr => RepoGitOp::CommitPush,
                        RepoGitOp::CreatePr => return Ok(String::new()),
                        other => other,
                    };
                    creation_repos::run_op(&run_root, prepare, &message)
                })
                .await
                .unwrap_or_else(|_| Err(crate::i18n::translate("workspace.creation_repos.git-worker-stopped", "The git worker stopped unexpectedly.")));
                (root, result)
            },
            move |view, (root, result), ctx| {
                view.creation_repo_busy = None;
                match result {
                    Ok(notice) => {
                        if op.includes_commit() {
                            ctx.update_view(&commit_editor, |editor, editor_ctx| {
                                editor.set_text("", editor_ctx);
                            });
                        }
                        if matches!(op, RepoGitOp::CommitPushPr | RepoGitOp::CreatePr) {
                            view.start_pull_request(root.clone(), ctx);
                        } else if !notice.is_empty() {
                            view.prompt_notice = Some(notice);
                        }
                        if op == RepoGitOp::InitGit {
                            if let Some(anchor) = view.selected_project_root() {
                                super::task_folder::mark_member_git(&anchor, &root);
                            }
                            view.refresh_creation_changes(ctx);
                        }
                    }
                    Err(error) => view.prompt_notice = Some(error),
                }
                view.refresh_creation_repo_statuses(ctx);
                if !view.project_start_visible {
                    // The running workspace's sections, and its Changes.
                    view.refresh_workspace_repo_statuses(true, ctx);
                    view.sync_folder_git_model(ctx);
                    view.refresh_repository_model(&root, None, ctx);
                }
                ctx.notify();
            },
        );
    }

    pub(crate) fn handle_publish_action(
        &mut self,
        action: &PublishAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            PublishAction::Open { root } => {
                self.prompt_menu = None;
                let dialog = PublishDialog::new(root.clone());
                self.creation_publish = Some(dialog);
                ctx.update_view(&self.publish_remote_editor, |editor, editor_ctx| {
                    editor.set_text("origin", editor_ctx);
                });
                ctx.update_view(&self.publish_repository_editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx);
                });
                ctx.spawn(
                    async move {
                        tokio::task::spawn_blocking(|| {
                            creation_repos::PublishProvider::ALL
                                .iter()
                                .map(|provider| {
                                    (*provider, creation_repos::provider_readiness(*provider))
                                })
                                .collect::<Vec<_>>()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |view, readiness, ctx| {
                        let Some(dialog) = view.creation_publish.as_mut() else {
                            return;
                        };
                        // Start on a provider that is ready to use.
                        if !readiness
                            .iter()
                            .any(|(provider, ready)| *provider == dialog.provider && ready.ready)
                        {
                            if let Some((provider, _)) =
                                readiness.iter().find(|(_, ready)| ready.ready)
                            {
                                dialog.provider = *provider;
                            }
                        }
                        dialog.readiness = Some(readiness);
                        view.prefill_publish_repository(ctx);
                        ctx.notify();
                    },
                );
                ctx.notify();
            }
            PublishAction::Close => {
                let refresh = self
                    .creation_publish
                    .as_ref()
                    .is_some_and(|dialog| dialog.outcome.is_some());
                if self
                    .creation_publish
                    .as_ref()
                    .is_some_and(|dialog| dialog.busy)
                {
                    return;
                }
                self.creation_publish = None;
                if refresh {
                    self.refresh_creation_repo_statuses(ctx);
                    self.refresh_creation_changes(ctx);
                }
                ctx.notify();
            }
            PublishAction::Step(step) => {
                if let Some(dialog) = self.creation_publish.as_mut() {
                    if dialog.busy || dialog.outcome.is_some() {
                        return;
                    }
                    let can_leave_provider = dialog.provider_ready(dialog.provider);
                    let step = (*step).min(1);
                    if step == 1 && !can_leave_provider {
                        return;
                    }
                    dialog.step = step;
                    if step == 1 {
                        let handle = self.publish_repository_editor.clone();
                        ctx.focus(&handle);
                    }
                }
                ctx.notify();
            }
            PublishAction::Provider(provider) => {
                if let Some(dialog) = self.creation_publish.as_mut() {
                    if dialog.busy || !dialog.provider_ready(*provider) {
                        return;
                    }
                    dialog.provider = *provider;
                }
                self.prefill_publish_repository(ctx);
                ctx.notify();
            }
            PublishAction::Private(private) => {
                if let Some(dialog) = self.creation_publish.as_mut() {
                    dialog.private = *private;
                }
                ctx.notify();
            }
            PublishAction::ToggleAdvanced => {
                if let Some(dialog) = self.creation_publish.as_mut() {
                    dialog.advanced = !dialog.advanced;
                }
                ctx.notify();
            }
            PublishAction::Https(https) => {
                if let Some(dialog) = self.creation_publish.as_mut() {
                    dialog.https = *https;
                }
                ctx.notify();
            }
            PublishAction::Submit => self.submit_publish(ctx),
            PublishAction::OpenResult => {
                let url = self
                    .creation_publish
                    .as_ref()
                    .and_then(|dialog| dialog.outcome.as_ref())
                    .map(|outcome| outcome.url.clone());
                if let Some(url) = url {
                    self.open_link(&url, ctx);
                }
            }
        }
    }

    /// Fill the repository field with `account/folder` for the selected
    /// provider, the way a new repository is usually named.
    fn prefill_publish_repository(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.creation_publish.as_ref() else {
            return;
        };
        let account = dialog
            .readiness_of(dialog.provider)
            .and_then(|readiness| readiness.account.clone());
        let text = match account {
            Some(account) => format!("{account}/{}", dialog.folder_name),
            None => String::new(),
        };
        ctx.update_view(&self.publish_repository_editor, |editor, editor_ctx| {
            editor.set_text(&text, editor_ctx);
        });
    }

    fn submit_publish(&mut self, ctx: &mut ViewContext<Self>) {
        let repository = ctx.update_view(&self.publish_repository_editor, |editor, _| {
            editor.get_text().trim().to_string()
        });
        let remote = ctx.update_view(&self.publish_remote_editor, |editor, _| {
            editor.get_text().trim().to_string()
        });
        let Some(dialog) = self.creation_publish.as_mut() else {
            return;
        };
        if dialog.busy || dialog.step != 1 || !dialog.provider_ready(dialog.provider) {
            return;
        }
        if creation_repos::split_repository(&repository).is_none() {
            dialog.error = Some(crate::i18n::translate("workspace.creation_repos.enter-owner-name", "Enter the repository as owner/name."));
            ctx.notify();
            return;
        }
        dialog.busy = true;
        dialog.error = None;
        let request = PublishRequest {
            root: dialog.root.clone(),
            provider: dialog.provider,
            repository,
            private: dialog.private,
            remote,
            https: dialog.https,
        };
        ctx.notify();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || creation_repos::publish(&request))
                    .await
                    .unwrap_or_else(|_| Err(crate::i18n::translate("workspace.creation_repos.publish-worker-stopped", "The publish worker stopped unexpectedly.")))
            },
            |view, result, ctx| {
                let Some(dialog) = view.creation_publish.as_mut() else {
                    return;
                };
                dialog.busy = false;
                match result {
                    Ok(outcome) => {
                        dialog.outcome = Some(outcome);
                        dialog.step = 2;
                    }
                    Err(error) => dialog.error = Some(error),
                }
                view.refresh_creation_repo_statuses(ctx);
                ctx.notify();
            },
        );
    }
}

/// The overlay's quick action for a section, as a dispatchable action.
pub(crate) fn quick_action_dispatch(
    root: &std::path::Path,
    kind: &creation_repos::QuickKind,
) -> Option<WorkspaceAction> {
    match kind {
        creation_repos::QuickKind::Run(op) => Some(WorkspaceAction::CreationRepository(
            CreationRepoAction::Run {
                root: root.to_path_buf(),
                op: *op,
            },
        )),
        creation_repos::QuickKind::Publish => {
            Some(WorkspaceAction::PublishRepository(PublishAction::Open {
                root: root.to_path_buf(),
            }))
        }
        creation_repos::QuickKind::Hint => None,
    }
}
