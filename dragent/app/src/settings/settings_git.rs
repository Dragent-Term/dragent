//! Git / General / per-project Repo settings handlers.

use std::path::PathBuf;

use warpui::{UpdateView, ViewContext};

use super::action::SettingsAction;
use super::git_settings::{setup_guide_steps, RepoSettingsStore};
use super::project_config;
use super::settings_view::SettingsView;
use super::SettingsEvent;
use crate::workspace::InputEditor;
use crate::workspace::InputMode;

impl SettingsView {
    // ── persistence ──────────────────────────────────────────────────────────

    fn save_git(&mut self, ctx: &mut ViewContext<Self>) {
        self.app_settings.save();
        ctx.emit(SettingsEvent::AppSettingsChanged);
    }

    // ── editors (lazy, created on first visit like ignore_patterns_editor) ──

    pub(crate) fn make_text_editor(
        &mut self,
        ctx: &mut ViewContext<Self>,
        placeholder: &str,
        key: &str,
        initial: &str,
        secure: bool,
    ) -> warpui::ViewHandle<InputEditor> {
        let ui = self.ui_font;
        let theme = self.theme();
        let key = key.to_string();
        let initial = initial.to_string();
        ctx.add_typed_action_view(move |inner| {
            InputEditor::new_secure(
                placeholder,
                ui,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Settings(key),
                inner.focus_handle(),
                secure,
                &initial,
            )
        })
    }

    pub(crate) fn ensure_git_editors(&mut self, ctx: &mut ViewContext<Self>) {
        if self.git_prefix_custom_editor.is_none() {
            let initial = self.app_settings.git.branch_prefix_custom.clone();
            let editor = self.make_text_editor(
                ctx,
                &crate::i18n::translate("settings.git-ui.team-prefix-placeholder", "team-prefix"),
                "git_branch_prefix_custom",
                &initial,
                false,
            );
            self.git_prefix_custom_editor = Some(editor);
        }
        if self.workspace_dir_editor.is_none() {
            let initial = self
                .app_settings
                .general
                .workspace_dir
                .clone()
                .unwrap_or_default();
            let editor = self.make_text_editor(
                ctx,
                &crate::i18n::translate("settings.git-ui.base-path-placeholder", "~/.dragent/worktrees"),
                "general_workspace_dir",
                &initial,
                false,
            );
            self.workspace_dir_editor = Some(editor);
        }
        if self.pr_bot_draft_editor.is_none() {
            let initial = self.pr_bot_draft.clone();
            let editor =
                self.make_text_editor(ctx, &crate::i18n::translate("settings.git-ui.renovate-bot", "renovate[bot]"), "git_pr_bot_draft", &initial, false);
            self.pr_bot_draft_editor = Some(editor);
        }
        if self.open_in_draft_editor.is_none() {
            let initial = self.open_in_draft.clone();
            let editor = self.make_text_editor(
                ctx,
                &crate::i18n::translate("settings.git-ui.open-in-placeholder", "Cursor, VS Code, …"),
                "git_open_in_draft",
                &initial,
                false,
            );
            self.open_in_draft_editor = Some(editor);
        }
    }

    /// Keep a project picked on the Projects page: the first one when none is,
    /// or the picked one is gone.
    pub(crate) fn keep_project_selected(&mut self, ctx: &mut ViewContext<Self>) {
        let picked = self
            .selected_repo_project
            .as_ref()
            .is_some_and(|root| self.projects.iter().any(|project| &project.root == root));
        if picked {
            return;
        }
        if let Some(root) = self.projects.first().map(|project| project.root.clone()) {
            self.selected_repo_project = Some(root.clone());
            self.ensure_repo_editors(ctx, &root);
        }
    }

    pub(crate) fn ensure_repo_editors(&mut self, ctx: &mut ViewContext<Self>, root: &PathBuf) {
        let key = root.display().to_string();
        let fallback = self.app_settings.repo.clone();
        let stored = RepoSettingsStore::get(root).unwrap_or(fallback);
        // The overrides the Projects page shows: field, example, saved value.
        let folder = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| crate::i18n::translate("settings.settings_git.folder-name", "Folder name").into());
        let base_ref_example = crate::i18n::translate("settings.git-ui.base-ref-placeholder", "main");
        let base_path_example = crate::i18n::translate("settings.git-ui.workspace-dir-placeholder", "~/.dragent/worktrees");
        let identity_example = crate::i18n::translate("settings.git-ui.identity-placeholder", "Name <email@example.com>");
        let defs: [(&str, &str, String); 6] = [
            (
                "display_name",
                &folder,
                stored.display_name.clone().unwrap_or_default(),
            ),
            (
                "icon_path",
                "assets/icon.png",
                stored.icon_path.clone().unwrap_or_default(),
            ),
            (
                "dev_command",
                "e.g. npm run dev",
                stored.dev_command.clone().unwrap_or_default(),
            ),
            (
                "base_ref",
                base_ref_example.as_str(),
                stored.base_ref.clone().unwrap_or_default(),
            ),
            (
                "base_path",
                base_path_example.as_str(),
                stored.base_path.clone().unwrap_or_default(),
            ),
            (
                "identity",
                identity_example.as_str(),
                stored.identity.clone().unwrap_or_default(),
            ),
        ];
        for (field, example, initial) in &defs {
            let map_key = format!("repo_{field}:{key}");
            if !self.repo_editors.contains_key(&map_key) {
                let editor = self.make_text_editor(ctx, example, &map_key, initial, false);
                self.repo_editors.insert(map_key, editor);
            }
        }
        self.sync_project_page(ctx, root);
    }

    /// Returns true when the action was a git/general/repo text keystroke.
    pub(crate) fn handle_git_text(
        &mut self,
        action: &SettingsAction,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let SettingsAction::UpdateProviderKey(key, value) = action else {
            return false;
        };
        if self.handle_project_draft_text(key, value, ctx) {
            return true;
        }
        match key.as_str() {
            "git_branch_prefix_custom" => {
                self.app_settings.git.branch_prefix_custom = value.clone();
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
                return true;
            }
            "general_workspace_dir" => {
                let trimmed = value.trim();
                self.app_settings.general.workspace_dir = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
                return true;
            }
            "git_pr_bot_draft" => {
                self.pr_bot_draft = value.clone();
                ctx.notify();
                return true;
            }
            "git_open_in_draft" => {
                self.open_in_draft = value.clone();
                ctx.notify();
                return true;
            }
            "repo_hook_draft" => {
                self.repo_hook_draft = value.clone();
                ctx.notify();
                return true;
            }
            "repo_symlink_draft" => {
                self.repo_symlink_draft = value.clone();
                ctx.notify();
                return true;
            }
            _ => {}
        }
        // Per-member remote / base branch: key is
        // `member_remote:<root>:<index>` (or `member_base:…`).
        for (prefix, is_remote) in [("member_remote:", true), ("member_base:", false)] {
            let Some(rest) = key.strip_prefix(prefix) else {
                continue;
            };
            let Some((root_part, index_part)) = rest.rsplit_once(':') else {
                continue;
            };
            let Ok(index) = index_part.parse::<usize>() else {
                continue;
            };
            let root = PathBuf::from(root_part);
            let v = value.trim().to_string();
            let valid = if is_remote {
                v.is_empty() || crate::settings::project_members::valid_remote(&v)
            } else {
                crate::settings::project_members::valid_base_branch(&v)
            };
            if !valid {
                self.project_page.field_errors.insert(
                    "member",
                    if is_remote {
                        crate::i18n::translate("settings.settings_git.remote-names-have-no-spaces", "Remote names have no spaces.").into()
                    } else {
                        crate::i18n::translate("settings.settings_git.branch-names-have-no-spaces-and-don-t-start-with", "Branch names have no spaces and don't start with -.").into()
                    },
                );
            } else {
                self.project_page.field_errors.remove("member");
                RepoSettingsStore::mutate(&root, |r| {
                    // Editing an implicit member makes the list explicit.
                    if !crate::settings::project_members::is_explicit(
                        r.anchor_root.as_deref(),
                        &r.members,
                    ) {
                        r.members = r.effective_members(&root);
                    }
                    if r.anchor_root.is_none() {
                        r.anchor_root = Some(root.display().to_string());
                    }
                    if index < r.members.len() {
                        if is_remote {
                            r.members[index].remote = if v.is_empty() {
                                "origin".to_string()
                            } else {
                                v.clone()
                            };
                        } else {
                            r.members[index].base_branch =
                                if v.is_empty() { None } else { Some(v.clone()) };
                        }
                    }
                });
                self.note_project_saved(&root, "member");
                ctx.emit(SettingsEvent::Project(
                    super::ProjectSettingsAction::Changed,
                ));
            }
            ctx.notify();
            return true;
        }
        // The fields the project settings page autosaves: a valid value is
        // written at once; an invalid one stays on screen with its reason and
        // the last good value stays saved.
        for (prefix, field) in [
            ("repo_base_ref:", "base_ref"),
            ("repo_base_path:", "base_path"),
            ("repo_identity:", "identity"),
            ("repo_display_name:", "display_name"),
            ("repo_icon_path:", "icon_path"),
            ("repo_dev_command:", "dev_command"),
        ] {
            let Some(rest) = key.strip_prefix(prefix) else {
                continue;
            };
            let root = PathBuf::from(rest);
            let v = value.trim().to_string();
            let problem = match field {
                "base_ref" => project_config::check_base_ref(&v),
                "base_path" => project_config::check_base_path(&v),
                "identity" => project_config::check_identity(&v),
                "display_name" => project_config::check_display_name(&v),
                "icon_path" => project_config::check_icon_path(&root, &v),
                _ => project_config::check_dev_command(&v),
            };
            match problem {
                Some(problem) => {
                    self.project_page.field_errors.insert(field, problem);
                }
                None => {
                    self.project_page.field_errors.remove(field);
                    let stored = if v.is_empty() { None } else { Some(v) };
                    if field == "icon_path" {
                        self.apply_project_icon(ctx, &root, stored);
                    } else {
                        RepoSettingsStore::mutate(&root, |r| match field {
                            "base_ref" => r.base_ref = stored,
                            "base_path" => r.base_path = stored,
                            "identity" => r.identity = stored,
                            "display_name" => r.display_name = stored,
                            _ => r.dev_command = stored,
                        });
                        self.note_project_saved(&root, field);
                        ctx.emit(SettingsEvent::Project(
                            super::ProjectSettingsAction::Changed,
                        ));
                    }
                }
            }
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_hook_mode:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.hook_mode = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_issue_source:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.issue_source = if v.is_empty() {
                    "auto".to_string()
                } else {
                    v.to_string()
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_gh_account:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.gh_account = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_fork_sync:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.fork_sync = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_visibility:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.visibility = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_group_id:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.group_id = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_host_setup:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.host_setup_method = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_windows_runtime:") {
            let root = PathBuf::from(rest);
            let v = value.trim();
            RepoSettingsStore::mutate(&root, |r| {
                r.windows_runtime = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            });
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_hook_draft:") {
            let _ = rest;
            self.repo_hook_draft = value.clone();
            ctx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("repo_symlink_draft:") {
            let _ = rest;
            self.repo_symlink_draft = value.clone();
            ctx.notify();
            return true;
        }
        false
    }

    pub(crate) fn handle_git(&mut self, action: &SettingsAction, ctx: &mut ViewContext<Self>) {
        match action {
            SettingsAction::ToggleAutoRenameBranch => {
                self.app_settings.git.auto_rename_branch =
                    !self.app_settings.git.auto_rename_branch;
                self.save_git(ctx);
            }
            SettingsAction::SelectBranchPrefix(prefix) => {
                self.app_settings.git.branch_prefix = *prefix;
                self.open_picker = None;
                self.save_git(ctx);
            }
            SettingsAction::SelectJiraCasing(casing) => {
                self.app_settings.git.jira_casing = *casing;
                self.open_picker = None;
                self.save_git(ctx);
            }
            SettingsAction::SelectDiffView(view) => {
                self.app_settings.git.diff_view = *view;
                self.save_git(ctx);
            }
            SettingsAction::ToggleDiffWordWrap => {
                self.app_settings.git.diff_word_wrap = !self.app_settings.git.diff_word_wrap;
                self.save_git(ctx);
            }
            SettingsAction::ToggleDiffShowWhitespace => {
                self.app_settings.git.diff_show_whitespace =
                    !self.app_settings.git.diff_show_whitespace;
                self.save_git(ctx);
            }
            SettingsAction::ToggleDiffCollapseUnchanged => {
                self.app_settings.git.diff_collapse_unchanged =
                    !self.app_settings.git.diff_collapse_unchanged;
                self.save_git(ctx);
            }
            SettingsAction::SelectScViewMode(mode) => {
                self.app_settings.git.sc_view_mode = *mode;
                self.save_git(ctx);
            }
            SettingsAction::SelectScGroupOrder(order) => {
                self.app_settings.git.sc_group_order = *order;
                self.open_picker = None;
                self.save_git(ctx);
            }
            SettingsAction::ToggleScCompareUpstream => {
                self.app_settings.git.sc_compare_upstream =
                    !self.app_settings.git.sc_compare_upstream;
                self.save_git(ctx);
            }
            SettingsAction::ToggleFollowSymlinks => {
                self.app_settings.git.follow_symlinks = !self.app_settings.git.follow_symlinks;
                self.save_git(ctx);
            }
            SettingsAction::ToggleShowIgnored => {
                self.app_settings.git.show_ignored = !self.app_settings.git.show_ignored;
                self.save_git(ctx);
            }
            SettingsAction::ToggleCommitAi => {
                self.app_settings.git.commit_ai_enabled = !self.app_settings.git.commit_ai_enabled;
                self.save_git(ctx);
            }
            #[cfg(not(target_family = "wasm"))]
            SettingsAction::CommitAgent(act) => self.handle_commit_agent(act, ctx),
            SettingsAction::ClearCommitAgent => {
                self.app_settings.git.writer = None;
                self.save_git(ctx);
            }
            SettingsAction::AddPrBotOverride => {
                let value = self.pr_bot_draft.trim().to_string();
                if !value.is_empty()
                    && !self
                        .app_settings
                        .git
                        .pr_bot_overrides
                        .iter()
                        .any(|b| b == &value)
                {
                    self.app_settings.git.pr_bot_overrides.push(value);
                    self.save_git(ctx);
                }
                self.pr_bot_draft.clear();
                if let Some(editor) = &self.pr_bot_draft_editor {
                    ctx.update_view(editor, |e, ectx| e.set_text("", ectx));
                }
            }
            SettingsAction::RemovePrBotOverride(index) => {
                if *index < self.app_settings.git.pr_bot_overrides.len() {
                    self.app_settings.git.pr_bot_overrides.remove(*index);
                    self.save_git(ctx);
                }
            }
            SettingsAction::AddOpenInApp => {
                let value = self.open_in_draft.trim().to_string();
                if !value.is_empty()
                    && !self
                        .app_settings
                        .git
                        .open_in_apps
                        .iter()
                        .any(|a| a == &value)
                {
                    self.app_settings.git.open_in_apps.push(value);
                    self.save_git(ctx);
                }
                self.open_in_draft.clear();
                if let Some(editor) = &self.open_in_draft_editor {
                    ctx.update_view(editor, |e, ectx| e.set_text("", ectx));
                }
            }
            SettingsAction::RemoveOpenInApp(index) => {
                if *index < self.app_settings.git.open_in_apps.len() {
                    self.app_settings.git.open_in_apps.remove(*index);
                    self.save_git(ctx);
                }
            }
            SettingsAction::OpenInApp { app, path } => {
                open_path_in_app(path, app);
            }
            SettingsAction::SetWorkspaceDir(value) => {
                self.app_settings.general.workspace_dir = value.clone();
                self.save_git(ctx);
            }
            SettingsAction::ClearWorkspaceDir => {
                self.app_settings.general.workspace_dir = None;
                if let Some(editor) = &self.workspace_dir_editor {
                    ctx.update_view(editor, |e, ectx| e.set_text("", ectx));
                }
                self.save_git(ctx);
            }
            SettingsAction::ToggleNestWorkspaces => {
                self.app_settings.general.nest_workspaces =
                    !self.app_settings.general.nest_workspaces;
                self.save_git(ctx);
            }
            SettingsAction::ToggleSidebarStatusLanes => {
                let general = &mut self.app_settings.general;
                general.sidebar_status_lanes = !general.sidebar_status_lanes;
                self.save_git(ctx);
            }
            SettingsAction::ToggleSidebarDoneLane => {
                let general = &mut self.app_settings.general;
                general.sidebar_done_lane = !general.sidebar_done_lane;
                self.save_git(ctx);
            }
            SettingsAction::ToggleSidebarFoldSettled => {
                let general = &mut self.app_settings.general;
                general.sidebar_fold_settled = !general.sidebar_fold_settled;
                self.save_git(ctx);
            }
            SettingsAction::ToggleRefreshBaseRef => {
                self.app_settings.general.refresh_base_ref_on_create =
                    !self.app_settings.general.refresh_base_ref_on_create;
                self.save_git(ctx);
            }
            SettingsAction::ToggleConfirmCloseTerminal => {
                self.app_settings
                    .general
                    .confirm_close_terminal_with_process = !self
                    .app_settings
                    .general
                    .confirm_close_terminal_with_process;
                self.save_git(ctx);
            }
            SettingsAction::ToggleConfirmDeleteWorktree => {
                self.app_settings.general.confirm_delete_worktree =
                    !self.app_settings.general.confirm_delete_worktree;
                self.save_git(ctx);
            }
            SettingsAction::ToggleOpenLinksInApp => {
                self.app_settings.general.open_links_in_app =
                    !self.app_settings.general.open_links_in_app;
                self.save_git(ctx);
            }
            SettingsAction::ReplayTour => {
                ctx.dispatch_typed_action_deferred(crate::workspace::WorkspaceAction::TourStart);
                ctx.emit(SettingsEvent::Close);
            }
            SettingsAction::ToggleRestoreSessions => {
                self.app_settings.general.restore_sessions_on_startup =
                    !self.app_settings.general.restore_sessions_on_startup;
                self.save_git(ctx);
            }
            SettingsAction::CompleteSetupGuide => {
                self.app_settings.general.setup_guide_completed = true;
                self.save_git(ctx);
            }
            SettingsAction::ResetSetupGuide => {
                self.app_settings.general.setup_guide_completed = false;
                self.app_settings
                    .general
                    .setup_guide_dismissed_items
                    .clear();
                self.save_git(ctx);
            }
            SettingsAction::DismissSetupGuideItem(id) => {
                self.app_settings.general.dismiss_setup_item(id);
                // Dismissing every step completes the guide.
                if setup_guide_steps()
                    .iter()
                    .all(|(step, _, _)| self.app_settings.general.setup_item_dismissed(step))
                {
                    self.app_settings.general.setup_guide_completed = true;
                }
                self.save_git(ctx);
            }
            SettingsAction::UndismissSetupGuideItem(id) => {
                self.app_settings.general.undismiss_setup_item(id);
                self.save_git(ctx);
            }
            SettingsAction::SelectUiLanguage(tag) => {
                // Persist the canonical key (`pt`→`pt-BR`, `zh`→`zh-CN`);
                // `"system"`/empty follows the OS locale. Then broadcast so
                // every window re-renders in the new language on the next
                // frame; the native menu/tray rebuild reads the same active
                // locale.
                let canonical = crate::i18n::normalize_stored_locale(tag)
                    .unwrap_or(crate::i18n::SYSTEM_LOCALE_VALUE)
                    .to_string();
                self.app_settings.general.ui_language = canonical.clone();
                self.open_picker = None;
                // Update the process-wide main instance before persisting so
                // a save failure still leaves the UI in the chosen language.
                crate::i18n::apply_ui_language_choice(&canonical);
                self.save_git(ctx);
                // Every open screen, in every window, draws its words again.
                ctx.invalidate_all_views();
            }
            SettingsAction::SelectRepoProject(project) => {
                self.selected_repo_project = Some(project.clone());
                self.ensure_repo_editors(ctx, project);
                ctx.notify();
            }
            SettingsAction::ClearRepoOverride(project) => {
                RepoSettingsStore::clear(project);
                ctx.notify();
            }
            SettingsAction::SetRepoBaseRef { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.base_ref = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoBasePath { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.base_path = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoHookMode { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.hook_mode = value.clone());
                ctx.notify();
            }
            SettingsAction::AddRepoHookScript { project } => {
                let value = self.repo_hook_draft.trim().to_string();
                if !value.is_empty() {
                    RepoSettingsStore::mutate(project, |r| {
                        if !r.hook_scripts.contains(&value) {
                            r.hook_scripts.push(value.clone());
                        }
                    });
                }
                self.repo_hook_draft.clear();
                if let Some(editor) = &self.repo_hook_draft_editor {
                    ctx.update_view(editor, |e, ectx| e.set_text("", ectx));
                }
                ctx.notify();
            }
            SettingsAction::RemoveRepoHookScript { project, index } => {
                RepoSettingsStore::mutate(project, |r| {
                    if *index < r.hook_scripts.len() {
                        r.hook_scripts.remove(*index);
                    }
                });
                ctx.notify();
            }
            SettingsAction::SetRepoIssueSource { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.issue_source = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoGhAccount { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.gh_account = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoForkSync { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.fork_sync = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoIdentity { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.identity = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoVisibility { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.visibility = value.clone());
                ctx.notify();
            }
            SettingsAction::AddRepoSymlink { project } => {
                let value = self.repo_symlink_draft.trim().to_string();
                if !value.is_empty() {
                    RepoSettingsStore::mutate(project, |r| {
                        if !r.symlink_paths.contains(&value) {
                            r.symlink_paths.push(value.clone());
                        }
                    });
                }
                self.repo_symlink_draft.clear();
                if let Some(editor) = &self.repo_symlink_draft_editor {
                    ctx.update_view(editor, |e, ectx| e.set_text("", ectx));
                }
                ctx.notify();
            }
            SettingsAction::RemoveRepoSymlink { project, index } => {
                RepoSettingsStore::mutate(project, |r| {
                    if *index < r.symlink_paths.len() {
                        r.symlink_paths.remove(*index);
                    }
                });
                ctx.notify();
            }
            SettingsAction::SetRepoGroupId { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.group_id = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoOrder { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.order = *value);
                ctx.notify();
            }
            SettingsAction::SetRepoHostSetup { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.host_setup_method = value.clone());
                ctx.notify();
            }
            SettingsAction::SetRepoWindowsRuntime { project, value } => {
                RepoSettingsStore::mutate(project, |r| r.windows_runtime = value.clone());
                ctx.notify();
            }
            _ => {}
        }
    }
}

/// Open `path` in `app` (or the default handler when `app` is empty).
/// At minimum the configured apps are persisted and the first app is used
/// for the Projects "Open in" menu; full custom commands run through the
/// shell so `app` may be a binary name or an `open -a` style command.
pub fn open_path_in_app(path: &str, app: &str) {
    let app = app.trim();
    #[cfg(not(target_family = "wasm"))]
    {
        use crate::process_ext::NoWindow;
        let mut command = std::process::Command::new("open");
        command.no_window();
        if !app.is_empty() {
            command.args(["-a", app]);
        }
        command.arg(path);
        let _ = command.output();
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = (path, app);
    }
}
