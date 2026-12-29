use super::action::SettingsAction;
use super::settings_view::SettingsView;
use crate::settings::SettingsEvent;
use warpui::ViewContext;

impl SettingsView {
    pub(crate) fn handle_agent(&mut self, action: &SettingsAction, ctx: &mut ViewContext<Self>) {
        match action {
            SettingsAction::ToggleAgenticWorkspace => {
                self.app_settings.agent.agentic_workspace_enabled =
                    !self.app_settings.agent.agentic_workspace_enabled;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::SelectApprovalMode(mode) => {
                self.app_settings.agent.set_approval_mode(*mode);
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::SelectIdleSleepMinutes(minutes) => {
                self.app_settings.agent.idle_sleep_minutes = *minutes;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::SelectAgentUpdates(choice) => {
                self.app_settings.agent.agent_updates = *choice;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleAutoRunSafeCommands => {
                self.app_settings.agent.auto_run_safe_commands =
                    !self.app_settings.agent.auto_run_safe_commands;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleProactiveErrorScanning => {
                self.app_settings.agent.proactive_error_scanning =
                    !self.app_settings.agent.proactive_error_scanning;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleAutoFixOnFailure => {
                self.app_settings.agent.auto_fix_on_failure =
                    !self.app_settings.agent.auto_fix_on_failure;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::SelectContextScope(scope) => {
                self.app_settings.agent.context_scope = *scope;
                self.open_picker = None;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            #[cfg(not(target_family = "wasm"))]
            SettingsAction::TerminalAgent(act) => self.handle_terminal_agent(act, ctx),
            // ── Agents settings ─────────────────────────────
            SettingsAction::SelectDefaultAgent(agent) => {
                self.app_settings.agent.default_agent = agent.clone();
                self.open_picker = None;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleDisabledAgent(agent) => {
                // One that is signed out shows as off: switched on, it is
                // signed in.
                let on = !crate::agent_offer::offered(agent);
                self.app_settings.agent.switch_agent(agent, on);
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
                #[cfg(not(target_family = "wasm"))]
                if on {
                    self.sign_in_switched_on(agent.clone(), ctx);
                }
            }
            SettingsAction::SelectWorkShown(shown) => {
                self.app_settings.chat_work_shown = *shown;
                self.open_picker = None;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
                // Open chats, in every window.
                ctx.invalidate_all_views();
            }
            SettingsAction::ChatBox(action) => self.change_chat_box(*action, ctx),
            SettingsAction::ToggleWorkspaceTrust => {
                self.app_settings.agent.workspace_trust_enabled =
                    !self.app_settings.agent.workspace_trust_enabled;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleSecretsInChats | SettingsAction::ToggleCloseLogins => {
                let agent = &mut self.app_settings.agent;
                let switch = match action {
                    SettingsAction::ToggleCloseLogins => &mut agent.close_logins,
                    _ => &mut agent.close_secrets_in_chats,
                };
                *switch = !*switch;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleConfirmCloseIdle => {
                self.app_settings.agent.confirm_close_idle_tab =
                    !self.app_settings.agent.confirm_close_idle_tab;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::ToggleServerIsolation => {
                self.app_settings.agent.terminal_server_isolation =
                    !self.app_settings.agent.terminal_server_isolation;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            SettingsAction::SelectDefaultShell(shell) => {
                self.editor_settings.terminal.default_shell = shell.clone();
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            #[cfg(not(target_family = "wasm"))]
            SettingsAction::InstallAgentSkill(name) => {
                // Writes into other agents' folders: show exactly what first.
                let preview = crate::cli::agent_skill::preview_install(name);
                self.pending_agent_change = Some(super::settings_view::AgentChange::InstallSkill {
                    name: name.clone(),
                    agents: preview.agents,
                    writes: preview.writes,
                    kept: preview.kept,
                });
            }
            #[cfg(not(target_family = "wasm"))]
            SettingsAction::RemoveAgentSkill(name) => {
                let outcome = crate::cli::agent_skill::remove_skill(name);
                self.note_kept(&outcome);
            }
            SettingsAction::CancelAgentChange => self.pending_agent_change = None,
            #[cfg(not(target_family = "wasm"))]
            SettingsAction::ConfirmAgentChange => match self.pending_agent_change.take() {
                Some(super::settings_view::AgentChange::InstallSkill { name, .. }) => {
                    let outcome = crate::cli::agent_skill::install_skill(&name);
                    self.note_kept(&outcome);
                }
                Some(super::settings_view::AgentChange::AllowTools { agent, .. }) => {
                    self.change_agent_tools(agent, true, ctx);
                }
                None => {}
            },
            #[cfg(not(target_family = "wasm"))]
            SettingsAction::InstallCliInShell => {
                self.cli_setup_error = match crate::cli::shell_setup::Setup::current() {
                    Some(setup) => setup.install(&crate::cli::user_bin_dir()).err(),
                    None => Some(crate::i18n::translate(
                        "settings.agent-behavior.your-shell-isn-t-one-dragent-can-set-up",
                        "Your shell isn't one Dragent can set up.",
                    )),
                };
            }
            _ => {}
        }
    }

    /// Say when a skill of the person's own was left as it is.
    #[cfg(not(target_family = "wasm"))]
    fn note_kept(&mut self, outcome: &crate::cli::agent_skill::Outcome) {
        let shown = |path: &std::path::Path| match dirs::home_dir()
            .and_then(|home| path.strip_prefix(home).ok().map(|rest| rest.to_path_buf()))
        {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        };
        self.agent_skill_note = outcome.kept.first().map(|path| {
            crate::i18n::translate_fmt(
                "settings.agent-behavior.skill-kept",
                "Your own skill at {path} is kept as it is.",
                &[("path", &shown(path).to_string())],
            )
        });
    }
}

impl SettingsView {
    /// The agents switched on or off elsewhere, in this page's own copy.
    pub(crate) fn take_switched_agents(&mut self, ctx: &mut ViewContext<Self>) {
        let now = crate::settings::AppSettings::global();
        let agent = &mut self.app_settings.agent;
        agent.disabled_agents = now.agent.disabled_agents.clone();
        agent.enabled_agents = now.agent.enabled_agents.clone();
        agent.agents_carried_over = now.agent.agents_carried_over;
        ctx.notify();
    }

    /// `agent` was switched on: open its sign-in unless it is in already.
    #[cfg(not(target_family = "wasm"))]
    fn sign_in_switched_on(&mut self, agent: String, ctx: &mut ViewContext<Self>) {
        if cfg!(test) {
            return;
        }
        let ask = move || {
            crate::agent_offer::ask(&agent, true);
            if !crate::agent_offer::is_out(&agent) {
                return None;
            }
            use dragent_host::agent_accounts::{host_shell_kind, sign_in_command};
            let own = dragent_acp::chat_agent(&agent).and_then(|known| known.sign_in);
            let command = sign_in_command(&agent, None, host_shell_kind()).ok().or_else(|| own.map(str::to_string))?;
            let provider = dragent_host::provider_accounts::provider_name(&agent);
            Some(crate::workspace::SignInRequest {
                machine_id: None,
                label: format!("{provider} · Default"),
                provider: agent,
                target: None,
                command,
                baseline: Some(Default::default()),
                close_when_connected: true,
                chat: None,
            })
        };
        ctx.spawn(
            async move { tokio::task::spawn_blocking(ask).await.ok().flatten() },
            |_, request, ctx| {
                if let Some(request) = request {
                    ctx.emit(SettingsEvent::ProviderSignIn(request));
                }
                ctx.notify();
            },
        );
    }
}
