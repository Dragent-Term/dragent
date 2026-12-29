//! Remote/machine agent launching and surface lifecycle for workspace
//! tabs: the launch-picker submission paths, machine account refresh,
//! surface disposal and worktree cleanup, plus the launch-line helpers
//! and the team/new-work tab openers. Moved verbatim from
//! `action_workspace_tabs.rs` (pure move; private methods raised to
//! `pub(super)`, `super::` paths repointed one level up).
use crate::workspace::ErrorNotice;

use super::*;

impl WorkspaceView {
    /// Remote launch for the agent rail: the session runs on the active
    /// project's machine, using an account stored on that machine. `System`
    /// launches with the machine's login directly; any other selection opens
    /// the tab at once and asks the machine for its `LaunchEnv` off the UI
    /// thread, prefixing the launch line with it once it arrives (`Inherit`
    /// resolves the machine's own default there; answers are cached briefly
    /// per selection). A failure is shown in the tab and as an error notice.
    /// No local staging: the env prefix carries the account, and the
    /// conversation lands in that profile's home on the machine, which is
    /// what a later resume reads back.
    pub(super) fn open_agent_on_machine(
        &mut self,
        agent_id: String,
        account: dragent_host::agent_accounts::Selection,
        machine: super::super::remote_project::MachineAgents,
        project_root: Option<std::path::PathBuf>,
        extras: AgentLaunchExtras,
        ctx: &mut ViewContext<Self>,
    ) {
        use super::super::action::PromptAgent;
        use super::super::agent_definition::definition_by_id;
        use dragent_host::development::{
            AccountsRequest, AccountsResponse, DevelopmentRequest, DevelopmentResponse,
        };
        // In-memory snapshot: launch never reads settings from disk here.
        let settings = crate::setup::UiSettings::global();
        let definition = definition_by_id(&agent_id, &settings.custom_agents, false);
        let Some(definition) = definition else {
            return;
        };
        if definition.builtin == Some(PromptAgent::Dragent) {
            if self.begin_fresh_surface(ctx).is_none() {
                return;
            }
            let new_tab = self.create_agent_tab_at(ctx, project_root);
            new_tab.pane.set_agent_id(ctx, Some(definition.id));
            self.active_tab_id = new_tab.id;
            self.tabs.push(new_tab);
            self.after_agent_surface_created(ctx);
            return;
        }
        let Some(base_line) = agent_launch_line(&definition, &settings, false) else {
            self.agent_rail_expanded = true;
            self.refresh_prompt_agents(ctx);
            ctx.notify();
            return;
        };
        let provider_key = picker_provider_key(&definition);
        let base_line = apply_picker_launch_flags(&base_line, &provider_key, &extras);
        let remote_line = machine.launch_line(&base_line);
        let label = definition.name.clone();
        let definition_id = definition.id.clone();
        if matches!(account, dragent_host::agent_accounts::Selection::System) {
            self.submit_remote_agent_command(
                label,
                remote_line,
                project_root,
                definition_id,
                ctx,
            );
            return;
        }
        // The tab is opened before the machine is asked anything: a launch
        // never waits on an RPC. Its command is typed in as soon as the
        // account's launch environment is known (immediately, from the
        // cache), and input buffers until its host session binds.
        let Some((tab_id, terminal)) =
            self.open_remote_agent_tab(label, project_root, definition_id, ctx)
        else {
            return;
        };
        let machine_id = machine.machine_id.clone();
        if let Some(env) = self.launch_env_cache.get(&machine_id, &agent_id, &account) {
            self.submit_remote_agent_line(
                tab_id,
                terminal,
                &remote_line,
                Some(&env),
                ctx,
            );
            return;
        }
        let client = match crate::remote_fs::client(&machine_id) {
            Ok(client) => client,
            Err(error) => {
                self.show_remote_launch_error(tab_id, terminal, error, ctx);
                return;
            }
        };
        let provider = agent_id.clone();
        let cache_provider = agent_id.clone();
        let selection = account.clone();
        let cache_selection = account.clone();
        // An inherited default that no longer resolves (its profile was
        // deleted) retries once with the machine's own login instead of
        // erroring: that is what picking "System" does.
        let was_inherit = matches!(account, dragent_host::agent_accounts::Selection::Inherit);
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    // Saved accounts need POSIX shells; Windows reports its OS
                    // here, before any launch line is built.
                    match client.development(DevelopmentRequest::Environment) {
                        Ok(DevelopmentResponse::Environment { os, .. }) => {
                            let lower = os.to_lowercase();
                            if lower.contains("windows") || lower == "win32" {
                                return Err((
                                    true,
                                    crate::i18n::translate("workspace.action_workspace_tabs.launch.saved-accounts-windows", "Saved accounts aren't supported on Windows machines yet"),
                                ));
                            }
                        }
                        Err(error) => return Err((false, error)),
                        _ => {}
                    }
                    match client.development(DevelopmentRequest::Accounts(
                        AccountsRequest::LaunchEnv {
                            provider,
                            selection,
                        },
                    )) {
                        Ok(DevelopmentResponse::Accounts(AccountsResponse::LaunchEnv(env))) => {
                            Ok(env)
                        }
                        Ok(other) => {
                            Err((false, crate::i18n::translate_fmt("workspace.past_sessions.unexpected-development-response", "unexpected development response: {response}", &[("response", &format!("{other:?}"))])))
                        }
                        Err(error) => Err((false, error)),
                    }
                })
                .await
                .unwrap_or_else(|error| {
                    Err((false, crate::i18n::translate_fmt("workspace.action_workspace_tabs.launch.env-task-failed", "launch environment task failed: {error}", &[("error", &error.to_string())])))
                })
            },
            move |view, result, ctx| {
                match result {
                    Ok(env) => {
                        view.launch_env_cache.insert(
                            &machine_id,
                            &cache_provider,
                            &cache_selection,
                            env.clone(),
                        );
                        view.submit_remote_agent_line(
                            tab_id,
                            terminal,
                            &remote_line,
                            Some(&env),
                            ctx,
                        );
                    }
                    Err((windows, message)) => {
                        if !windows && was_inherit {
                            view.submit_remote_agent_line(
                                tab_id,
                                terminal,
                                &remote_line,
                                None,
                                ctx,
                            );
                        } else {
                            view.show_remote_launch_error(tab_id, terminal, message, ctx);
                        }
                    }
                }
                ctx.notify();
            },
        );
    }

    /// Create the tab for a remote agent launch now, returning its id and
    /// terminal so the launch line can be typed in once it is known. Input
    /// written before the host session binds is buffered, never lost.
    fn open_remote_agent_tab(
        &mut self,
        label: String,
        project_root: Option<std::path::PathBuf>,
        definition_id: String,
        ctx: &mut ViewContext<Self>,
    ) -> Option<(usize, warpui::ViewHandle<crate::terminal::TerminalView>)> {
        let cwd = self.begin_fresh_surface(ctx)?;
        let new_tab = self.create_tab_with_cwd(ctx, Some(label), None, cwd, project_root);
        let new_tab_id = new_tab.id;
        new_tab.pane.set_agent_id(ctx, Some(definition_id));
        let terminal = match &new_tab.pane {
            super::super::pane::WorkspacePane::Terminal(terminal) => terminal.clone(),
            super::super::pane::WorkspacePane::Settings(_)
            | super::super::pane::WorkspacePane::Browser(_)
            | super::super::pane::WorkspacePane::Chat(_) => return None,
        };
        self.tabs.push(new_tab);
        self.active_tab_id = new_tab_id;
        self.after_agent_surface_created(ctx);
        Some((new_tab_id, terminal))
    }

    /// Type a remote agent's launch line into the tab opened for it and run
    /// it. `env` (when known) carries the
    /// account's environment as a prefix.
    fn submit_remote_agent_line(
        &mut self,
        tab_id: usize,
        terminal: warpui::ViewHandle<crate::terminal::TerminalView>,
        remote_line: &str,
        env: Option<&dragent_host::agent_accounts::LaunchEnv>,
        ctx: &mut ViewContext<Self>,
    ) {
        // The tab may have been closed (or parked) while the machine was
        // answering; a parked tab still gets its command.
        if !self.agent_tab_exists(tab_id) {
            return;
        }
        let command = match env {
            Some(env) => prefix_remote_launch_line(remote_line, env),
            None => remote_line.to_string(),
        };
        ctx.update_view(&terminal, |terminal, terminal_ctx| {
            terminal.submit_shell_command(&command, terminal_ctx);
        });
    }

    /// Whether the agent tab is still open, active or parked.
    fn agent_tab_exists(&self, tab_id: usize) -> bool {
        self.tabs.iter().any(|tab| tab.id == tab_id)
            || self
                .parked_workspace_tabs
                .iter()
                .any(|surface| surface.panes.iter().any(|tab| tab.id == tab_id))
    }

    /// A remote launch that could not resolve: say so in its tab (a shell
    /// that never gets a command would just sit there) and on the project
    /// screen.
    fn show_remote_launch_error(
        &mut self,
        tab_id: usize,
        terminal: warpui::ViewHandle<crate::terminal::TerminalView>,
        message: String,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.agent_tab_exists(tab_id) {
            ctx.update_view(&terminal, |terminal, terminal_ctx| {
                terminal.set_host_error_notice(message.clone(), terminal_ctx);
            });
        }
        self.show_error_notice(ErrorNotice::ProviderAccounts, message, ctx);
    }

    /// Create the tab for a remote agent launch and submit its (already
    /// account-prefixed) command. Remote accounts are carried by the env
    /// prefix, never by local staging.
    pub(super) fn submit_remote_agent_command(
        &mut self,
        label: String,
        command: String,
        project_root: Option<std::path::PathBuf>,
        definition_id: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some((tab_id, terminal)) =
            self.open_remote_agent_tab(label, project_root, definition_id, ctx)
        else {
            return;
        };
        self.submit_remote_agent_line(
            tab_id,
            terminal,
            &command,
            None,
            ctx,
        );
    }

    /// Refresh the cached account list for one remote machine, for the rail
    /// picker. The last good list stays visible while a refresh is in
    /// flight; the picker shows "Loading accounts…" only when empty and
    /// "Couldn't read accounts on {machine}" on error.
    pub(crate) fn refresh_machine_accounts(
        &mut self,
        machine_id: String,
        machine_name: String,
        ctx: &mut ViewContext<Self>,
    ) {
        use dragent_host::development::{
            AccountsRequest, AccountsResponse, DevelopmentRequest, DevelopmentResponse,
        };
        let entry = self
            .machine_account_caches
            .entry(machine_id.clone())
            .or_insert_with(MachineAccountCache::default);
        if entry.loading {
            return;
        }
        entry.loading = true;
        entry.error = None;
        entry.machine_name = machine_name.clone();
        let Ok(client) = crate::remote_fs::client(&machine_id) else {
            let entry = self
                .machine_account_caches
                .entry(machine_id)
                .or_insert_with(MachineAccountCache::default);
            entry.loading = false;
            entry.error = Some(crate::i18n::translate("workspace.action_workspace_tabs.launch.not-connected", "not connected"));
            entry.machine_name = machine_name;
            ctx.notify();
            return;
        };
        ctx.spawn(
            async move {
                match client.development(DevelopmentRequest::Accounts(AccountsRequest::List)) {
                    Ok(DevelopmentResponse::Accounts(AccountsResponse::List {
                        profiles,
                        defaults,
                        ..
                    })) => Ok((profiles, defaults)),
                    Ok(other) => Err(crate::i18n::translate_fmt("workspace.past_sessions.unexpected-development-response", "unexpected development response: {response}", &[("response", &format!("{other:?}"))])),
                    Err(error) => Err(error),
                }
            },
            move |view, result, ctx| {
                let entry = view
                    .machine_account_caches
                    .entry(machine_id.clone())
                    .or_insert_with(MachineAccountCache::default);
                entry.loading = false;
                let mut accounts_changed = false;
                match result {
                    Ok((profiles, defaults)) => {
                        accounts_changed = entry.profiles != profiles || entry.defaults != defaults;
                        entry.profiles = profiles;
                        entry.defaults = defaults;
                        entry.error = None;
                    }
                    Err(error) => {
                        entry.error = Some(error);
                    }
                }
                entry.machine_name = machine_name;
                if accounts_changed {
                    // A cached launch environment may name a removed or
                    // re-pointed account.
                    view.launch_env_cache.clear_machine(&machine_id);
                }
                ctx.notify();
            },
        );
    }

    /// Shared post-launch sync for agent surfaces. Mirrors the new-tab flow.
    pub(crate) fn after_agent_surface_created(&mut self, ctx: &mut ViewContext<Self>) {
        self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
            lp.sidebar_menu_tab_id = None;
            lp_ctx.notify();
        });
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }

    /// Move a tab onto `target`'s slot in the strip of the workspace that
    /// holds both: after it when moving right, before it when moving left.
    pub(super) fn move_workspace_tab_onto(
        &mut self,
        workspace_tab_id: usize,
        target: usize,
    ) -> bool {
        self.workspaces
            .iter_mut()
            .find(|workspace| workspace.tab_ids.contains(&workspace_tab_id))
            .is_some_and(|workspace| {
                super::super::left_panel::move_onto(
                    &mut workspace.tab_ids,
                    &workspace_tab_id,
                    &target,
                )
            })
    }

    pub(super) fn move_workspace_tab_order(&mut self, workspace_tab_id: usize, delta: isize) {
        let Some(workspace) = self
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.tab_ids.contains(&workspace_tab_id))
        else {
            return;
        };
        let Some(pos) = workspace
            .tab_ids
            .iter()
            .position(|id| *id == workspace_tab_id)
        else {
            return;
        };
        let next = if delta < 0 {
            pos.checked_sub(1)
        } else {
            (pos + 1 < workspace.tab_ids.len()).then_some(pos + 1)
        };
        if let Some(next) = next {
            workspace.tab_ids.swap(pos, next);
        }
    }

    /// Shared post-switch/post-close sync: work state, focus, titles,
    /// sidebar, persistence. Mirrors the pane-tab selection flow.
    pub(super) fn after_surface_layout_changed(&mut self, ctx: &mut ViewContext<Self>) {
        self.reconcile_workspace_ownership();
        self.renaming_workspace_tab = None;
        self.pending_close_workspace_tab = None;
        self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        refresh_sidebar_projects(self, ctx);
        apply_sidebar_visibility(self, ctx);
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }

    /// Dispose every pane-tab of a closing surface: host sessions, tracked
    /// foreground commands, agent/pane persistence, surface registration,
    /// parked work. Mirrors `CloseTabConfirmed`'s per-tab disposal without
    /// its worktree removal (roots are cleaned once via
    /// `cleanup_surface_worktrees`). Returns the panes' project roots.
    pub(crate) fn dispose_surface_panes(
        &mut self,
        panes: &[PaneTab],
        ctx: &mut ViewContext<Self>,
    ) -> Vec<std::path::PathBuf> {
        let mut roots = Vec::new();
        for tab in panes {
            if self.host_mirror_tab_id == Some(tab.id) {
                self.host_mirror_pane = None;
                self.host_mirror_tab_id = None;
                self.host_mirror = None;
            }
            self.clear_setup_running_on_tab_close(tab.id);
            self.project_action_runs
                .retain(|_, run| run.tab_id != tab.id);
            if !tab.pane.is_settings() {
                let pane_uuid = tab.pane.pane_uuid(ctx);
                if let Some(root) = &tab.project_root {
                    roots.push(root.clone());
                }
                crate::confirm::set_foreground_command(pane_uuid, None);
                self.close_host_tab_session(tab.id);
                crate::agent::session_facts::clear_conversation(pane_uuid);
                if tab.project_root.as_ref().is_none_or(|root| root.is_dir()) {
                    persistence::clear_pane_data(
                        &self.persistence_writer,
                        pane_uuid,
                        tab.project_root.clone(),
                    );
                    persistence::clear_agent_blocks(
                        &self.persistence_writer,
                        pane_uuid,
                        tab.project_root.clone(),
                    );
                }
            }
            self.remove_tab_from_split(tab.id);
            // An agent's browser tabs close with the pane it ran in.
            self.agent_browsers.owner_gone(tab.id);
            self.release_surface_if_unplaced(tab.surface_id);
            if let Some(work_item_id) = tab.work_item_id {
                self.parked_workspace_work.remove(&work_item_id);
            }
        }
        roots.sort();
        roots.dedup();
        roots
    }

    /// Remove managed worktree checkouts no other surface references anymore.
    /// Same `git worktree remove` as the pane-tab flow; failures surface on
    /// the header strip instead of being lost.
    pub(super) fn cleanup_surface_worktrees(
        &mut self,
        roots: &[std::path::PathBuf],
        ctx: &mut ViewContext<Self>,
    ) {
        for root in roots {
            // Owned: the async removal below must be 'static.
            let root = root.clone();
            let still_used = self
                .tabs
                .iter()
                .any(|tab| tab.project_root.as_deref() == Some(&root))
                || self.parked_workspace_tabs.iter().any(|surface| {
                    surface
                        .panes
                        .iter()
                        .any(|tab| tab.project_root.as_deref() == Some(&root))
                });
            // A coordination cleanup is already removing it.
            if still_used || super::super::team_cleanup::is_claimed(&root) {
                continue;
            }
            // A multi-repo task folder tears down from its manifest:
            // companion worktrees, folder/loose links and (when safe)
            // Dragent-created branches go first; a git-rooted anchor's
            // own worktree is then removed like any managed worktree,
            // and a plain task folder is already gone with its members.
            // Originals under the anchor are never touched.
            if let Some(manifest) = super::super::task_folder::manifest_for(&root) {
                let anchor = std::path::PathBuf::from(&manifest.anchor_root);
                let task_root = root.clone();
                let removed_project = root.clone();
                let data = super::super::project_data::ProjectData::locate(&root);
                ctx.spawn(
                    async move {
                        let mut recipe_warning: Option<String> = None;
                        if let Ok(Some(config)) =
                            dragent_workspace_setup::config::load_merged(&anchor)
                        {
                            if !config.cleanup.is_empty()
                                && super::super::workspace_setup::anchor_cleanup_trusted(
                                    &anchor, &config,
                                )
                            {
                                let state = super::super::workspace_setup::state_dir();
                                let cleanup_root = task_root.clone();
                                let cleanup_anchor = anchor.clone();
                                let cleanup_config = config.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    dragent_workspace_setup::orchestrate::run_cleanup_at(
                                        &cleanup_config,
                                        &cleanup_root,
                                        &state,
                                        Some(&cleanup_anchor),
                                    )
                                })
                                .await;
                            }
                            // Recipe `destroy` before the folder goes, under
                            // the same folder-content gate. Failure warns;
                            // teardown still proceeds.
                            if super::super::workspace_setup::anchor_cleanup_trusted(
                                &anchor, &config,
                            ) {
                                let destroy_root = task_root.clone();
                                let destroy_anchor = anchor.clone();
                                let destroy_config = config.clone();
                                recipe_warning = tokio::task::spawn_blocking(move || {
                                    super::super::workspace_setup::run_recipe_mode_gated(
                                        &destroy_config,
                                        dragent_workspace_setup::RecipeMode::Destroy,
                                        &destroy_root,
                                        Some(&destroy_anchor),
                                    )
                                })
                                .await
                                .ok()
                                .flatten();
                            }
                        }
                        let teardown_root = task_root.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            super::super::task_folder::teardown_companions(&teardown_root);
                        })
                        .await;
                        // The root worktree goes only through the
                        // manifest identity gate (exact recorded
                        // gitdir), never the generic removal.
                        let root_result =
                            super::super::task_folder::remove_root_worktree_gated(&manifest);
                        if root_result.is_ok() {
                            super::super::task_folder::finish_task_folder_teardown(&manifest);
                        }
                        (root_result, recipe_warning)
                    },
                    move |view,
                          (result, recipe_warning): (Result<(), String>, Option<String>),
                          ctx| match result {
                        Ok(()) => {
                            data.forget(&view.persistence_writer);
                            view.persistence_writer.delete_workspace_project(
                                dragent_workspace_model::Project::new_for_organisation(
                                    &view.organisation_id,
                                    removed_project.clone(),
                                    0,
                                )
                                .id,
                            );
                            view.open_project_roots
                                .retain(|open| open != &removed_project);
                            if view.prompt_selected_worktree.as_ref() == Some(&removed_project) {
                                view.prompt_selected_worktree = None;
                                view.prompt_branch = None;
                            }
                            view.save_session(ctx);
                            if let Some(warning) = recipe_warning {
                                view.show_error_notice(
                                    ErrorNotice::EnvironmentRecipeWarning,
                                    format!("{}\n{warning}", removed_project.display()),
                                    ctx,
                                );
                            }
                            ctx.notify();
                        }
                        Err(error) => {
                            view.show_error_notice(
                                ErrorNotice::CouldntDeleteWorkspaceFolder,
                                format!("{}\n{error}", removed_project.display()),
                                ctx,
                            );
                            view.close_workspace_tab_error = Some(error);
                            ctx.notify();
                        }
                    },
                );
                continue;
            }
            let Some(main) = worktree_main_checkout(&root) else {
                continue;
            };
            let checkout = main.clone();
            let removed_project = root.clone();
            let data = super::super::project_data::ProjectData::locate(&root);
            ctx.spawn(
                async move {
                    let mut recipe_warning: Option<String> = None;
                    // Repository cleanup steps run before the checkout
                    // goes — only for trusted content, like init.
                    if let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(&root) {
                        if !config.cleanup.is_empty()
                            && super::super::workspace_setup::cleanup_trusted(&root, &config)
                        {
                            let state = super::super::workspace_setup::state_dir();
                            let cleanup_root = root.clone();
                            let cleanup_config = config.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                dragent_workspace_setup::orchestrate::run_cleanup(
                                    &cleanup_config,
                                    &cleanup_root,
                                    &state,
                                )
                            })
                            .await;
                        }
                        // Recipe `destroy` before the checkout goes, under
                        // the same gate. Failure warns; deletion proceeds.
                        if super::super::workspace_setup::cleanup_trusted(&root, &config) {
                            let destroy_root = root.clone();
                            let destroy_config = config.clone();
                            recipe_warning = tokio::task::spawn_blocking(move || {
                                super::super::workspace_setup::run_recipe_mode_gated(
                                    &destroy_config,
                                    dragent_workspace_setup::RecipeMode::Destroy,
                                    &destroy_root,
                                    None,
                                )
                            })
                            .await
                            .ok()
                            .flatten();
                        }
                    }
                    (
                        crate::git_status::worktree::force_remove_worktree(&main, &root),
                        recipe_warning,
                    )
                },
                move |view, (result, recipe_warning): (Result<(), String>, Option<String>), ctx| {
                    match result {
                        Ok(()) => {
                            data.forget(&view.persistence_writer);
                            view.persistence_writer.delete_workspace_project(
                                dragent_workspace_model::Project::new_for_organisation(
                                    &view.organisation_id,
                                    removed_project.clone(),
                                    0,
                                )
                                .id,
                            );
                            view.open_project_roots
                                .retain(|open| open != &removed_project);
                            if view.prompt_selected_worktree.as_ref() == Some(&removed_project) {
                                view.prompt_selected_worktree = None;
                                view.prompt_branch = None;
                            }
                            view.save_session(ctx);
                            if let Some(warning) = recipe_warning {
                                view.show_error_notice(
                                    ErrorNotice::EnvironmentRecipeWarning,
                                    format!("{}\n{warning}", removed_project.display()),
                                    ctx,
                                );
                            }
                            ctx.notify();
                        }
                        Err(error) => {
                            // The workspace has already left the window, so
                            // nothing else would say its folder is still there.
                            view.show_error_notice(
                                ErrorNotice::CouldntDeleteWorkspaceFolder,
                                format!("{}\n{error}", removed_project.display()),
                                ctx,
                            );
                            view.close_workspace_tab_error = Some(error);
                            ctx.notify();
                        }
                    }
                },
            );
        }
    }
}

/// The launch line for an agent definition. `local`: a built-in must be
/// installed on this computer (not checked for a remote project, whose
/// machine decides).
pub(crate) fn agent_launch_line(
    definition: &super::super::agent_definition::AgentDefinition,
    settings: &crate::setup::UiSettings,
    local: bool,
) -> Option<String> {
    match definition.builtin {
        Some(agent) => {
            let configured = settings
                .agent_command_configs
                .contains_key(agent.command_key())
                || settings.agent_commands.contains_key(agent.command_key());
            if local
                && !configured
                && super::super::action_projects::prompt_agent_launch_command(agent).is_none()
            {
                return None;
            }
            let config = super::super::action_projects::agent_command_config(agent, settings);
            config
                .validate()
                .ok()
                .map(|_| config.command.trim().to_string())
        }
        None => settings
            .custom_agents
            .iter()
            .find(|custom| super::super::agent_definition::custom_id(&custom.id) == definition.id)
            .filter(|custom| custom.launch.validate().is_ok())
            .map(|custom| custom.launch.command.trim().to_string())
            .filter(|command| !command.is_empty()),
    }
}

/// Add the picker's model and effort to a launch line, before a trailing
/// `--` separator when the line has one (Codex's default args end with it;
/// flags after it would become prompt text, not flags).
pub(crate) fn apply_picker_launch_flags(
    command: &str,
    provider_key: &str,
    extras: &AgentLaunchExtras,
) -> String {
    let command = with_flags(command, &picker_launch_flags(provider_key, extras));
    // PowerShell has no way to set one for a single command.
    match picker_launch_variable(provider_key, extras).filter(|_| !cfg!(windows)) {
        Some((name, value)) => format!("{name}='{value}' {command}"),
        None => command,
    }
}

/// [`apply_picker_launch_flags`] for a line that names its model already.
pub(crate) fn apply_picker_effort(command: &str, provider_key: &str, extras: &AgentLaunchExtras) -> String {
    let effort = AgentLaunchExtras { model: None, ..extras.clone() };
    // Some lines end in the flag that takes the prompt.
    let command = crate::terminal::view::agent_launch_choices::after_program(
        command,
        &picker_launch_flags(provider_key, &effort),
    );
    match picker_launch_variable(provider_key, extras).filter(|_| !cfg!(windows)) {
        Some((name, value)) => format!("{name}='{value}' {command}"),
        None => command,
    }
}

/// OpenCode takes an effort only from its configuration, and there only
/// beside the model it is for. The value holds no quote.
pub(crate) fn picker_launch_variable(
    provider_key: &str,
    extras: &AgentLaunchExtras,
) -> Option<(&'static str, String)> {
    let picked = |value: &Option<String>| value.clone().filter(|value| !value.is_empty() && value != "default");
    // The screen named the model it uses by itself; the effort is for that one.
    let model = picked(&extras.model).or_else(|| crate::teams::usual_model::of(provider_key));
    let (model, variant) = (model?, picked(&extras.effort)?);
    let value = serde_json::json!({"agent": {"build": {"model": model, "variant": variant}}}).to_string();
    (provider_key == "opencode" && !value.contains('\'')).then_some(("OPENCODE_CONFIG_CONTENT", value))
}

/// The flags for the picker's model and effort.
pub(crate) fn picker_launch_flags(provider_key: &str, extras: &AgentLaunchExtras) -> String {
    fn quote(token: &str) -> String {
        if token.is_empty()
            || token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._/:@%+".contains(c))
        {
            token.to_string()
        } else {
            format!("'{}'", token.replace('\'', "'\\''"))
        }
    }
    let mut flags: Vec<String> = Vec::new();
    if let Some(model) = extras
        .model
        .as_deref()
        .filter(|m| !m.is_empty() && *m != "default")
    {
        if matches!(
            provider_key,
            "claude" | "codex" | "gemini" | "qwen" | "opencode" | "cursor-agent" | "copilot" | "agy"
        ) {
            flags.push("--model".to_string());
            flags.push(quote(model));
        }
    }
    if let Some(level) = extras
        .effort
        .as_deref()
        .filter(|l| !l.is_empty() && *l != "default")
    {
        let flag = match provider_key {
            "claude" | "agy" => "--effort",
            "codex" => "-c",
            "copilot" => "--reasoning-effort",
            _ => "",
        };
        if !flag.is_empty() {
            flags.push(flag.to_string());
            flags.push(match provider_key {
                "codex" => quote(&format!("model_reasoning_effort={level}")),
                _ => quote(level),
            });
        }
    }
    flags.join(" ")
}

fn with_flags(command: &str, flags: &str) -> String {
    if flags.is_empty() {
        return command.to_string();
    }
    let trimmed = command.trim_end();
    if trimmed == "--" {
        format!("{flags} --")
    } else if let Some(prefix) = trimmed.strip_suffix(" --") {
        format!("{prefix} {flags} --")
    } else if let Some(prefix) = trimmed.strip_suffix(" -i") {
        // The prompt follows it.
        format!("{prefix} {flags} -i")
    } else {
        format!("{trimmed} {flags}").trim_start().to_string()
    }
}

#[cfg(test)]
mod picked_launch_tests {
    use super::*;

    #[test]
    fn every_agent_is_told_its_effort_the_way_it_takes_it() {
        let extras = AgentLaunchExtras { model: Some("acme/m1".into()), effort: Some("high".into()) };
        let line = |command: &str, agent: &str| apply_picker_launch_flags(command, agent, &extras);
        assert_eq!(line("claude", "claude"), "claude --model acme/m1 --effort high");
        assert_eq!(line("codex --", "codex"), "codex --model acme/m1 -c 'model_reasoning_effort=high' --");
        assert_eq!(line("copilot", "copilot"), "copilot --model acme/m1 --reasoning-effort high");
        assert_eq!(
            line("agy --mode accept-edits -i", "agy"),
            "agy --mode accept-edits --model acme/m1 --effort high -i"
        );
        // It has no such flag: with one it prints its help and quits.
        #[cfg(not(windows))]
        assert_eq!(
            line("opencode", "opencode"),
            r#"OPENCODE_CONFIG_CONTENT='{"agent":{"build":{"model":"acme/m1","variant":"high"}}}' opencode --model acme/m1"#
        );
        assert_eq!(line("gemini", "gemini"), "gemini --model acme/m1");
        assert_eq!(apply_picker_effort("claude --model acme/m1", "claude", &extras), "claude --effort high --model acme/m1");
        // Without its model OpenCode wouldn't apply it, and it isn't known here.
        let bare = AgentLaunchExtras { model: None, ..extras };
        assert_eq!(apply_picker_launch_flags("opencode", "opencode", &bare), "opencode");
    }
}

/// Prefix a machine-resolved remote launch line with an account's
/// environment. `System` resolves to an empty env, so the line is unchanged;
/// `Inherit` and `Profile` carry the machine's `LaunchEnv` for that
/// selection (the machine resolves `Inherit` to its own default).
pub(crate) fn prefix_remote_launch_line(
    remote_line: &str,
    env: &dragent_host::agent_accounts::LaunchEnv,
) -> String {
    format!(
        "{}{}",
        dragent_host::agent_accounts::posix_prefix(env),
        remote_line
    )
}

impl WorkspaceView {
    /// `+` → Team: the prompt screen of the project in front, Team switched
    /// on; without a project, choose one first.
    pub(crate) fn open_team_prompt(&mut self, ctx: &mut ViewContext<Self>) {
        self.new_tab_picker_open = false;
        let root = self
            .active_project_root()
            .map(|root| self.project_root_of(&root))
            .or_else(|| self.selected_project_root())
            .filter(|root| root.is_dir());
        match root {
            Some(root) => {
                self.handle_action(&WorkspaceAction::OpenProjectWorkspacePrompt { root }, ctx)
            }
            None => self.choose_project_folder(super::super::ProjectFolderIntent::OpenFolder, ctx),
        }
        self.prompt_team = true;
        ctx.notify();
    }

    /// Open a new top-level workspace tab (the current surface parks) with
    /// one terminal; with `command`, it runs there once the shell is up.
    /// `+` → Work item: a new top-level tab holding a fresh work item, the
    /// same way Terminal and Dragent CLI open theirs. The tab you were in is
    /// parked as it was: its panes, splits and editor are left alone.
    pub(crate) fn open_new_work_item_tab(&mut self, ctx: &mut ViewContext<Self>) {
        self.new_tab_picker_open = false;
        if self.closing_worktree_tab.is_some() {
            return;
        }
        let project_root = self
            .active_project_root()
            .or_else(|| self.selected_project_root())
            .filter(|root| root.is_dir())
            .filter(|_| self.project_start_visible || !self.home_in_front());
        let Some(cwd) = self.begin_fresh_surface(ctx) else {
            return;
        };
        let cwd = project_root.clone().unwrap_or(cwd);
        let new_tab = self.create_tab_with_cwd(
            ctx,
            Some(super::super::view::NEW_WORK_LABEL.to_string()),
            None,
            cwd,
            project_root,
        );
        self.active_tab_id = new_tab.id;
        self.tabs.push(new_tab);
        self.project_start_visible = false;
        self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
        self.open_work_item_tab(super::super::WorkItemView::Conversation, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
            lp.sidebar_menu_tab_id = None;
            lp_ctx.notify();
        });
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.update_view(&self.shape_composer_editor, |editor, editor_ctx| {
            editor.request_focus(editor_ctx);
        });
        ctx.notify();
    }

    pub(crate) fn open_new_workspace_tab(
        &mut self,
        label: Option<&str>,
        command: Option<&str>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.open_new_workspace_tab_in(label, command, None, ctx);
    }

    /// [`Self::open_new_workspace_tab`] in `shell`, or the default shell.
    pub(crate) fn open_new_workspace_tab_in(
        &mut self,
        label: Option<&str>,
        command: Option<&str>,
        shell: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.new_tab_picker_open = false;
        if self.closing_worktree_tab.is_some() {
            return;
        }
        // Follow the live pane's directory like a fresh pane-tab does,
        // before the current surface parks.
        let project_root = self.active_project_root();
        let Some(cwd) = self.begin_fresh_surface(ctx) else {
            return;
        };
        if let Some(label) = label {
            // Pane labels and header surface names are stored separately.
            self.active_workspace_tab_name = label.to_string();
        }
        let new_tab = self.create_tab_with_cwd(
            ctx,
            label.map(str::to_string),
            shell,
            cwd.clone(),
            project_root,
        );
        if let (Some(command), WorkspacePane::Terminal(terminal)) = (command, &new_tab.pane) {
            // Local backend selection (Hosts settings): WSL wraps the shell
            // command so local agent runs execute in the chosen distro.
            let remote = crate::remote_fs::resolve(&cwd).is_some();
            let command = if remote {
                command.to_string()
            } else {
                crate::settings::settings_tasks_hosts::wrap_local_command(command)
            };
            ctx.update_view(terminal, |terminal, terminal_ctx| {
                terminal.submit_shell_command(&command, terminal_ctx)
            });
        }
        self.active_tab_id = new_tab.id;
        self.tabs.push(new_tab);
        self.project_start_visible = false;
        self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
            lp.sidebar_menu_tab_id = None;
            lp_ctx.notify();
        });
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }
}

#[cfg(test)]
mod remote_account_launch_tests {
    use super::super::agent_launch_line;
    use super::super::prefix_remote_launch_line;
    use crate::setup::settings::AgentCommandConfig;
    use crate::setup::UiSettings;
    use crate::workspace::agent_definition::{definition_by_id, CustomAgentDefinition};
    use dragent_host::agent_accounts::LaunchEnv;

    /// A launch line for a local agent is its configured command as typed,
    /// never an absolute path: no PATH probe (login shell, npm) runs on the
    /// UI thread at launch, the tab's own login shell resolves it.
    #[test]
    pub(super) fn local_launch_uses_the_bare_configured_command() {
        let mut settings = UiSettings::default();
        settings.custom_agents.push(CustomAgentDefinition {
            id: "bare".into(),
            name: "Bare".into(),
            image: None,
            cli: Some("dragent-not-on-path-xyz".into()),
            install_command: None,
            launch: AgentCommandConfig {
                command: "dragent-not-on-path-xyz --flag".into(),
                prompt_command: "dragent-not-on-path-xyz".into(),
                prompt_suffix: String::new(),
                prompt_stdin: false,
            },
            session_recovery: None,
        });
        let definition =
            definition_by_id("custom:bare", &settings.custom_agents, false).expect("definition");
        // `local` is false at launch: the configured line comes back even for
        // a binary that resolves nowhere here.
        let line = agent_launch_line(&definition, &settings, false).expect("configured");
        assert_eq!(line, "dragent-not-on-path-xyz --flag");
        assert!(
            !line.split_whitespace().next().unwrap().contains('/'),
            "a launch types the bare command, not a resolved path: {line}"
        );
    }

    #[test]
    pub(super) fn system_selection_leaves_the_remote_line_unchanged() {
        // `System` resolves to an empty env: no prefix.
        assert_eq!(
            prefix_remote_launch_line(
                "claude --dangerously-skip-permissions",
                &LaunchEnv::default()
            ),
            "claude --dangerously-skip-permissions"
        );
        assert_eq!(
            prefix_remote_launch_line(
                "'/opt/claude beta/bin/claude' --flag",
                &LaunchEnv::default()
            ),
            "'/opt/claude beta/bin/claude' --flag"
        );
    }

    #[test]
    pub(super) fn inherit_selection_prefixes_the_machine_default_env() {
        // `Inherit` asks the machine for `LaunchEnv` with `Inherit`, which
        // resolves its own default there; the returned env prefixes the
        // machine-resolved line (chosen copy included).
        let env = LaunchEnv {
            set: vec![("CLAUDE_CONFIG_DIR".into(), "/home/dev/.p/a'b".into())],
            unset: vec!["ANTHROPIC_API_KEY".into()],
        };
        assert_eq!(
            prefix_remote_launch_line("'/opt/claude' --flag", &env),
            "env -u ANTHROPIC_API_KEY CLAUDE_CONFIG_DIR='/home/dev/.p/a'\\''b' '/opt/claude' --flag"
        );
    }

    #[test]
    pub(super) fn profile_selection_prefixes_set_and_unset_together() {
        let env = LaunchEnv {
            set: vec![("CODEX_HOME".into(), "/home/dev/.p/codex".into())],
            unset: vec!["OPENAI_API_KEY".into(), "CODEX_API_KEY".into()],
        };
        assert_eq!(
            prefix_remote_launch_line("npx -y @openai/codex", &env),
            "env -u OPENAI_API_KEY -u CODEX_API_KEY CODEX_HOME='/home/dev/.p/codex' npx -y @openai/codex"
        );
        // Empty env (System) never prefixes, even with replacements.
        assert_eq!(
            prefix_remote_launch_line("npx -y @openai/codex", &LaunchEnv::default()),
            "npx -y @openai/codex"
        );
    }
}
