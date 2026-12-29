use super::*;

impl WorkspaceView {
    /// Replace an unavailable session in the same pane with a new one in the
    /// same directory: resume the recorded conversation, or with `fresh`
    /// start a new one.
    pub(crate) fn restart_host_session(
        &mut self,
        pane_uuid: uuid::Uuid,
        fresh: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(tab_id) = self.host_owned_tabs.iter().find_map(|(id, owned)| {
            (owned.pane.read(ctx, |view, _| view.pane_uuid) == pane_uuid
                && owned.session_id.is_none()
                && owned.mirror.ended)
                .then_some(*id)
        }) else {
            return;
        };
        let Some(pane) = self
            .host_owned_tabs
            .get(&tab_id)
            .map(|owned| owned.pane.clone())
        else {
            return;
        };
        let plan = self.host_recovery_plan(&pane, ctx);
        let (notice, command) = match plan.resume {
            Some(resume) if !fresh => (crate::i18n::translate_fmt("workspace.host_tabs.resuming", "Resuming {name}…", &[("name", plan.name.as_str())]), Some(resume)),
            _ if plan.agent.is_some() => {
                (crate::i18n::translate_fmt("workspace.host_tabs.starting-new-session", "Starting a new {name} session…", &[("name", plan.name.as_str())]), plan.fresh)
            }
            _ => (crate::i18n::translate("workspace.host_tabs.starting-a-new-session", "Starting a new session…").to_string(), plan.fresh),
        };
        if let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) {
            owned.started_over = false;
        }
        self.relaunch_in_pane(tab_id, command, notice, ctx);
    }

    /// The pane's agent could not be resumed, but its conversation never got
    /// a prompt: start the agent again rather than report a failure. Once per
    /// pane per app run, so a new session that also fails is shown instead.
    pub(crate) fn start_over_if_unused(
        &mut self,
        tab_id: usize,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let Some(pane) = self
            .host_owned_tabs
            .get(&tab_id)
            .filter(|owned| !owned.started_over && owned.session_id.is_none())
            .map(|owned| owned.pane.clone())
        else {
            return false;
        };
        #[cfg(not(target_family = "wasm"))]
        let command = pane.read(ctx, |view, _| {
            dragent_host::agent_sessions::load(view.pane_uuid)
                .filter(|record| record.nothing_to_resume())
                .and_then(|record| {
                    dragent_host::agent_sessions::start_over_command(
                        &record,
                        view.launch_shell.as_deref().unwrap_or("sh"),
                    )
                })
        });
        #[cfg(target_family = "wasm")]
        let command: Option<String> = None;
        let Some(command) = command else {
            return false;
        };
        let name = self.host_recovery_plan(&pane, ctx).name;
        if let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) {
            owned.started_over = true;
        }
        log::info!("[host-tab] previous conversation was never used; starting over tab={tab_id}");
        self.relaunch_in_pane(
            tab_id,
            Some(command),
            crate::i18n::translate_fmt("workspace.host_tabs.starting-new-session-detail", "Starting a new {name} session: the previous one had no conversation to resume.", &[("name", name.as_str())]),
            ctx,
        );
        true
    }

    /// A pane whose session is gone never waits for the user: resume its
    /// recorded agent conversation, else start its agent again, else open a
    /// shell in its folder. `shell_only` after a failed resume, which would
    /// only fail again. A plain terminal's last command is never re-run. At
    /// most once per [`AUTO_RESTART_GAP`]: a session that keeps ending keeps
    /// its notice and recovery actions instead of looping.
    pub(crate) fn auto_restart_lost_session(
        &mut self,
        tab_id: usize,
        shell_only: bool,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) else {
            return false;
        };
        if owned.session_id.is_some()
            || owned
                .auto_restarted_at
                .is_some_and(|at| at.elapsed() < AUTO_RESTART_GAP)
        {
            return false;
        }
        if stopped_on_purpose() {
            log::info!("[host-tab] session ended after a Stop: not restarting it tab={tab_id}");
            return false;
        }
        owned.auto_restarted_at = Some(web_time::Instant::now());
        let pane = owned.pane.clone();
        #[cfg(not(target_family = "wasm"))]
        let resume_failed = pane.read(ctx, |view, _| {
            dragent_host::agent_sessions::load(view.pane_uuid).is_some_and(|r| r.resume_failed())
        });
        #[cfg(target_family = "wasm")]
        let resume_failed = false;
        let shell_only = shell_only || resume_failed;
        let plan = self.host_recovery_plan(&pane, ctx);
        let (notice, command) = match (plan.resume, plan.fresh) {
            (Some(resume), _) if !shell_only => (crate::i18n::translate_fmt("workspace.host_tabs.resuming", "Resuming {name}…", &[("name", plan.name.as_str())]), Some(resume)),
            _ if shell_only => (
                crate::i18n::translate_fmt("workspace.host_tabs.couldnt-resume-shell", "Couldn't resume {name}: started a new shell in its folder.", &[("name", plan.name.as_str())]),
                None,
            ),
            (_, Some(fresh)) if plan.agent.is_some() => (
                crate::i18n::translate_fmt("workspace.host_tabs.starting-new-session", "Starting a new {name} session…", &[("name", plan.name.as_str())]),
                Some(fresh),
            ),
            _ => (
                crate::i18n::translate("workspace.host_tabs.the-previous-terminal-session-ended-started-a-ne", "The previous terminal session ended: started a new shell.").to_string(),
                None,
            ),
        };
        log::info!(
            "[host-tab] session lost; replacing it automatically tab={tab_id} command={}",
            command.is_some()
        );
        self.relaunch_in_pane(tab_id, command, notice, ctx);
        true
    }

    /// Bind a new session in the pane's directory and submit `command` there.
    pub(crate) fn relaunch_in_pane(
        &mut self,
        tab_id: usize,
        command: Option<String>,
        notice: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(pane) = self
            .host_owned_tabs
            .get(&tab_id)
            .map(|owned| owned.pane.clone())
        else {
            return;
        };
        ctx.update_view(&pane, |tv, tctx| {
            tv.set_host_unavailable(notice, Vec::new(), tctx)
        });
        self.replace_pane_session(tab_id, command, ctx);
    }

    pub(crate) fn replace_pane_session(
        &mut self,
        tab_id: usize,
        command: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) else {
            return;
        };
        owned.pending_launch_command = command;
        // A pane that lost its session drops input (`unbind`). The command
        // is submitted as soon as the new session exists, which is before it
        // binds, so without this it was dropped too: the pane showed it
        // running while the shell sat at an empty prompt.
        owned.slot.await_bind();
        owned.mirror = HostMirror::new(String::new());
        owned.bind_attempts = 0;
        let (slot, root, cwd) = (owned.slot.clone(), owned.root.clone(), owned.cwd.clone());
        self.bind_new_host_tab(ctx, tab_id, slot, root, cwd, 0);
        self.save_session(ctx);
    }

    /// Reuse startup recovery in-place for panes whose transport was lost.
    /// Keep pane UUID, directory, saved conversation, layout, and focus.
    pub(crate) fn recover_host_tab(
        &mut self,
        tab_id: usize,
        restart_after_update: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) else {
            return;
        };
        let pane = owned.pane.clone();
        let Some(session_id) = owned.session_id.take() else {
            return;
        };
        if let Some(cancel) = owned.stream.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        owned.slot.unbind();
        let reattach = HostReattach {
            pane: pane.clone(),
            slot: owned.slot.clone(),
            binding: dragent_persistence::SerializedHostTerminalBinding {
                remote_host: owned.remote_host.clone(),
                pane_uuid: pane.read(ctx, |view, _| view.pane_uuid),
                workspace_id: owned.workspace_id.clone(),
                home_id: owned.home_id.clone(),
                session_id,
                agent: pane.read(ctx, |view, _| {
                    view.tab_session_kind == TabSessionKind::Agent
                }),
                env: owned.env.clone(),
            },
            cwd: owned.cwd.clone(),
            project_root: Some(owned.root.clone()),
            expect_agent: pane.read(ctx, |view, _| {
                view.agent_id.is_some() || view.tab_session_kind == TabSessionKind::Agent
            }),
            restart_after_update,
        };
        log::info!(
            "[host-tab] recovering terminal session tab={tab_id} update={restart_after_update}"
        );
        self.attach_restored_host_tabs(ctx, vec![(tab_id, reattach)]);
    }

    /// Missing sessions normally stay unavailable; update shutdowns use the
    /// same exact-conversation recovery path as application startup.
    pub(crate) fn handle_host_tab_msg(
        &mut self,
        tab_id: usize,
        session_id: &str,
        msg: HostStreamMsg,
        ctx: &mut ViewContext<Self>,
    ) {
        let stale = self
            .host_owned_tabs
            .get(&tab_id)
            .is_none_or(|owned| owned.session_id.as_deref() != Some(session_id));
        if stale {
            return;
        }
        match msg {
            HostStreamMsg::Parsed {
                next_offset,
                exit_code,
            } => {
                let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) else {
                    return;
                };
                owned.mirror.next_offset = next_offset;
                owned.mirror.failures = 0;
                let pane = owned.pane.clone();
                ctx.update_view(&pane, |tv, tctx| tv.set_host_notice(None, tctx));
                if let Some(code) = exit_code {
                    owned.mirror.exited = Some(code);
                    owned.stream = None;
                    let pane = owned.pane.clone();
                    ctx.update_view(&pane, |tv, tctx| tv.mark_remote_exited(code, tctx));
                }
            }
            HostStreamMsg::Rebound(client) => {
                if let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) {
                    owned.client = Some(client);
                }
            }
            HostStreamMsg::RestartedForUpdate => self.recover_host_tab(tab_id, true, ctx),
            // Confirmed by the host; the worker has stopped.
            HostStreamMsg::Gone => self.recover_host_tab(tab_id, false, ctx),
            HostStreamMsg::AgentResumeFailed => {
                let plain_terminal = self.host_owned_tabs.get(&tab_id).is_some_and(|owned| {
                    owned.pane.read(ctx, |view, _| view.agent_id.is_none()
                        && view.tab_session_kind != TabSessionKind::Agent)
                });
                if plain_terminal {
                    // A rejected command must not leave an ordinary terminal
                    // unusable. Recovery opens a shell for its inactive record.
                    self.recover_host_tab(tab_id, false, ctx);
                    ctx.notify();
                    return;
                }
                self.mark_host_unavailable(
                    tab_id,
                    &crate::i18n::translate("workspace.host_tabs.unable-to-resume", "Unable to resume previous session. Check the error above, then retry or start a new session."),
                    ctx,
                );
                if !self.start_over_if_unused(tab_id, ctx) {
                    // Resuming again would fail the same way: a usable shell
                    // in the pane's folder instead.
                    self.auto_restart_lost_session(tab_id, true, ctx);
                }
            }
            HostStreamMsg::AgentCrashed => {
                let Some(owned) = self.host_owned_tabs.get_mut(&tab_id) else {
                    return;
                };
                if owned.may_restart_crashed_agent() {
                    owned.crash_restarts.push(Instant::now());
                    log::info!("[host-tab] agent crashed; resuming its conversation tab={tab_id}");
                    self.recover_host_tab(tab_id, false, ctx);
                } else {
                    let pane = owned.pane.clone();
                    let name = self.host_recovery_plan(&pane, ctx).name;
                    log::warn!("[host-tab] agent keeps crashing; left stopped tab={tab_id}");
                    self.mark_host_unavailable(
                        tab_id,
                        &crate::i18n::translate_fmt("workspace.host_tabs.crashed-not-restarted", "{name} crashed again, so it wasn't restarted automatically.", &[("name", &format!("{name}"))]),
                        ctx,
                    );
                }
            }
            HostStreamMsg::RestoreFailed => self.mark_host_unavailable(
                tab_id,
                &crate::i18n::translate("workspace.host_tabs.restore-failed", "Session could not be reattached safely because its terminal state is unavailable. No replacement was started."),
                ctx,
            ),
            // The worker keeps retrying on its own. Show the reconnecting
            // state: the notice pill covers the normal pane, and for a
            // machine tab the centered wait card also covers a full-screen
            // program, which has no input panel to carry the pill.
            HostStreamMsg::Unavailable => {
                if let Some(owned) = self.host_owned_tabs.get(&tab_id) {
                    let pane = owned.pane.clone();
                    let machine_id = crate::remote_fs::resolve(&owned.root)
                        .map(|remote| remote.machine_id.clone());
                    ctx.update_view(&pane, |tv, tctx| {
                        tv.set_host_notice(
                            Some(crate::i18n::translate("workspace.host_tabs.reconnecting-original", "Reconnecting to the original terminal session…")),
                            tctx,
                        );
                        if let Some(machine_id) = &machine_id {
                            super::host_streams::show_machine_wait(tv, machine_id, tctx);
                        }
                    });
                }
            }
        }
        ctx.notify();
    }
}

/// Whether the pane's agent can resume its conversation exactly.
/// How often agents waiting to restart for a new theme are checked.
pub(crate) const AGENT_THEME_RESTART_POLL: Duration = Duration::from_secs(1);
/// Nothing sent to the terminal for this long: the user isn't typing in it.
pub(crate) const AGENT_THEME_RESTART_QUIET: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentResume {
    Supported,
    Unsupported,
}

/// Replacement options for a pane whose host session is unavailable.
pub(crate) struct HostRecoveryPlan {
    /// Agent (or command) name for labels.
    pub(crate) name: String,
    /// `None` for plain terminals and the built-in Dragent agent.
    pub(crate) agent: Option<AgentResume>,
    /// Command resuming the recorded conversation.
    pub(crate) resume: Option<String>,
    /// Command starting a new session in the pane.
    pub(crate) fresh: Option<String>,
}

impl HostRecoveryPlan {
    pub(crate) fn actions(&self) -> Vec<HostRecoveryAction> {
        let mut actions = Vec::new();
        if self.resume.is_some() {
            actions.push(HostRecoveryAction {
                label: crate::i18n::translate("workspace.host_tabs.retry-resume", "Retry Resume"),
                fresh: false,
            });
        }
        let label = match (&self.agent, &self.fresh) {
            (Some(_), _) => crate::i18n::translate("workspace.host_tabs.start-new-session", "Start New Session"),
            (None, Some(command)) => crate::i18n::translate_fmt("workspace.host_tabs.restart-command", "Restart {command}", &[("command", command.split_whitespace().next().unwrap_or(command.as_str()))]),
            (None, None) => crate::i18n::translate("workspace.host_tabs.start-a-new-session", "Start a new session"),
        };
        actions.push(HostRecoveryAction { label, fresh: true });
        actions
    }
}
