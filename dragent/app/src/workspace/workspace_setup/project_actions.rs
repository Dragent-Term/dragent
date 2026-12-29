//! Project actions: the sidebar Scripts launches, their run state,
//! and the create/settle hooks. Split from `workspace_setup.rs` (pure
//! move first; the run-state and env changes are noted where they land).
use crate::workspace::ErrorNotice;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use warpui::{TypedActionView as _, UpdateView as _};

use dragent_workspace_setup::config::WorkspaceConfig;

use super::super::WorkspaceView;
use super::{auto_init::*, card::*, detected::*, lifecycle::*, recipes::*, setup_run::*, trust::*};

/// One action's run state, as the sidebar shows it. `Finished` keeps
/// its terminal tab (idle, output still readable) so Run again reuses
/// it instead of opening a new tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectActionState {
    Idle,
    Running,
    Finished { exit_code: Option<i32> },
}

/// The latest run of one action: the tab it ran in, the exact command
/// text submitted, and whether that command is still running. The
/// command text is what the terminal's block-completion event is
/// matched against to mark the run finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectActionRun {
    pub tab_id: usize,
    pub command: String,
    pub running: bool,
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug)]
pub(crate) struct ProjectActionRow {
    pub root: PathBuf,
    pub id: String,
    pub name: String,
    pub icon: String,
    pub running: bool,
    pub state: ProjectActionState,
    /// The tab its last run is in, while that is open.
    pub terminal: Option<usize>,
    pub preview_url: Option<String>,
}

/// Claim settle handling for one finished turn of one workspace.
/// True only the first time this exact stop (by instant) is handled
/// for the root, so repeated stop records for one turn — a block
/// completion and a controller completion for the same pane, say —
/// run the settle hooks once. Pure over the caller's map.
pub(crate) fn claim_settle(
    handled: &mut std::collections::HashMap<PathBuf, i64>,
    root: &Path,
    stopped_at_ms: i64,
) -> bool {
    match handled.get(root) {
        Some(seen) if *seen >= stopped_at_ms => false,
        _ => {
            handled.insert(root.to_path_buf(), stopped_at_ms);
            true
        }
    }
}

/// One action's state from the run map and the still-open tab ids. A
/// run whose tab is gone (closed by any path that did not prune it)
/// reads as `Idle` and must not block a new run.
pub(crate) fn action_state_of(
    runs: &std::collections::HashMap<(PathBuf, String), ProjectActionRun>,
    root: &Path,
    id: &str,
    live_tab_ids: &[usize],
) -> ProjectActionState {
    match runs.get(&(root.to_path_buf(), id.to_string())) {
        Some(run) if live_tab_ids.contains(&run.tab_id) => {
            if run.running {
                ProjectActionState::Running
            } else {
                ProjectActionState::Finished {
                    exit_code: run.exit_code,
                }
            }
        }
        _ => ProjectActionState::Idle,
    }
}

/// Whether one action's command is still running in a live terminal.
pub(crate) fn action_run_is_live(
    runs: &std::collections::HashMap<(PathBuf, String), ProjectActionRun>,
    root: &Path,
    id: &str,
    live_tab_ids: &[usize],
) -> bool {
    action_state_of(runs, root, id, live_tab_ids) == ProjectActionState::Running
}

/// Drop run entries whose terminal tab is no longer live (active tabs
/// plus parked surfaces). Finished runs stay while their tab is open.
/// Returns whether anything was pruned.
pub(crate) fn prune_stale_action_runs(
    runs: &mut std::collections::HashMap<(PathBuf, String), ProjectActionRun>,
    live_tab_ids: &[usize],
) -> bool {
    let before = runs.len();
    runs.retain(|_, run| live_tab_ids.contains(&run.tab_id));
    runs.len() != before
}

/// Take one action's run entry. Stopping an action interrupts its
/// command (see `stop_project_action_at`); the entry stays until the
/// command's block completes, so this is for bookkeeping callers.
pub(crate) fn take_action_run(
    runs: &mut std::collections::HashMap<(PathBuf, String), ProjectActionRun>,
    root: &Path,
    id: &str,
) -> Option<ProjectActionRun> {
    runs.remove(&(root.to_path_buf(), id.to_string()))
}

/// Mark the running action run in `tab_id` whose submitted command is
/// `command` as finished with `exit_code` (its terminal block
/// completed). True only when a run actually transitioned.
pub(crate) fn finish_action_run(
    runs: &mut std::collections::HashMap<(PathBuf, String), ProjectActionRun>,
    tab_id: usize,
    command: &str,
    exit_code: Option<i32>,
) -> bool {
    let command = command.trim();
    let mut finished = false;
    for run in runs.values_mut() {
        if run.tab_id == tab_id && run.running && run.command.trim() == command {
            run.running = false;
            run.exit_code = exit_code;
            finished = true;
        }
    }
    finished
}

/// The settle hooks for one config: the `stop_on_settle` action ids
/// to stop first (never the settle action itself — it restarts
/// below), then the `run_on_settle` action to run.
pub(crate) fn settle_hook_plan(config: &WorkspaceConfig) -> (Vec<String>, Option<String>) {
    let settle_id = config.settle_action().map(|action| action.id.clone());
    let stops = config
        .stop_on_settle_actions()
        .iter()
        .filter(|action| Some(action.id.as_str()) != settle_id.as_deref())
        .map(|action| action.id.clone())
        .collect();
    (stops, settle_id)
}

/// Whether a completed terminal block belongs to an agent turn, judged
/// by the block's own command. At completion time the pane's live
/// agent detection has already been torn down (the running command is
/// cleared when the block finishes), so a shell tab that ran an agent
/// CLI (`claude`, `codex`, …) would otherwise never register a stop —
/// and its workspace's settle hooks would never fire.
pub(crate) fn completed_block_is_agent(command: &str) -> bool {
    crate::console::ai_toolbar::AiTool::from_command(command).is_some()
}

/// The `DRAGENT_*` variables every action/setup terminal gets in its
/// environment when the PTY session is created — never typed into the
/// shell, so PowerShell and cmd work exactly like bash/zsh/fish.
/// `main`/`worktree` are the paths *on the machine the shell runs on*
/// (already translated for remote projects by the caller).
pub(super) fn dragent_env(main: &str, worktree: &str) -> BTreeMap<String, String> {
    let name = worktree
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .next_back()
        .unwrap_or_default();
    BTreeMap::from([
        ("DRAGENT_ROOT_PATH".to_string(), main.to_string()),
        ("DRAGENT_WORKSPACE_PATH".to_string(), worktree.to_string()),
        ("DRAGENT_WORKSPACE_NAME".to_string(), name.to_string()),
    ])
}

/// The text submitted for one action run: only the action's own
/// command (multi-line preserved). Its variables arrive via
/// [`dragent_env`] at session creation, so nothing internal is typed
/// into the shell (or its history) before it.
pub(super) fn action_command_text(command: &str) -> String {
    command.trim_end().to_string()
}

/// `(main, workspace)` path strings for [`dragent_env`] on the machine
/// the shell will run on: remote stand-in paths become the machine's
/// real paths; local paths pass through unchanged.
pub(super) fn env_path_strings(root: &Path, main: &Path) -> (String, String) {
    let workspace = crate::remote_fs::resolve(root)
        .map(|remote| remote.path)
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let main = crate::remote_fs::resolve(main)
        .map(|remote| remote.path)
        .unwrap_or_else(|| main.to_string_lossy().into_owned());
    (main, workspace)
}

impl WorkspaceView {
    /// Tab ids still open (active surface or parked), for pruning
    /// action-run tracking.
    pub(super) fn live_tab_ids(&self) -> std::collections::HashSet<usize> {
        self.tabs
            .iter()
            .map(|tab| tab.id)
            .chain(
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter().map(|pane| pane.id)),
            )
            .collect()
    }

    pub(super) fn action_is_running(&self, root: &Path, id: &str) -> bool {
        self.project_action_state(root, id) == ProjectActionState::Running
    }

    /// One action's current run state for the sidebar: `Idle` (never
    /// ran, or its tab is gone), `Running` (its command is still
    /// executing), or `Finished` (the command completed; its tab is
    /// still open showing the output).
    pub(crate) fn project_action_state(&self, root: &Path, id: &str) -> ProjectActionState {
        let live = self.setup_live_tab_ids();
        action_state_of(&self.project_action_runs, root, id, &live)
    }

    /// Drop run entries whose terminal closed without pruning, so a
    /// stale entry can never make a manual Run (or a settle run)
    /// believe the action is still running.
    pub(super) fn prune_stale_project_action_runs(&mut self) {
        let live = self.setup_live_tab_ids();
        if prune_stale_action_runs(&mut self.project_action_runs, &live) {
            *self.setup_card_cache.borrow_mut() = None;
        }
    }

    /// The terminal view hosting tab `tab_id` (active or parked).
    pub(super) fn find_run_terminal(
        &self,
        tab_id: usize,
    ) -> Option<warpui::ViewHandle<crate::terminal::TerminalView>> {
        let pane = self
            .tabs
            .iter()
            .chain(
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter()),
            )
            .find(|tab| tab.id == tab_id)
            .map(|tab| &tab.pane)?;
        match pane {
            super::super::pane::WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
            super::super::pane::WorkspacePane::Settings(_)
            | super::super::pane::WorkspacePane::Browser(_)
            | super::super::pane::WorkspacePane::Chat(_) => None,
        }
    }

    /// A block completed in tab `tab_id`: mark its action run (if the
    /// block is the action's command) finished, and end the visible
    /// setup run when the Setup tab's script block completed. Tabs
    /// stay open either way. Called from the terminal-event
    /// subscription for every pane.
    pub(crate) fn on_project_action_block_completed(
        &mut self,
        tab_id: usize,
        command: &str,
        exit_code: Option<i32>,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let mut changed =
            finish_action_run(&mut self.project_action_runs, tab_id, command, exit_code);
        if self.setup_running_tab == Some(tab_id) {
            self.setup_running_root = None;
            self.setup_running_tab = None;
            changed = true;
        }
        if changed {
            *self.setup_card_cache.borrow_mut() = None;
            self.sync_left_panel(ctx);
            ctx.notify();
        }
    }

    /// Bring an existing tab to the front like every other new tab:
    /// select it and hand it the surface (manual runs only).
    pub(super) fn select_tab_front(&mut self, tab_id: usize, ctx: &mut warpui::ViewContext<Self>) {
        self.active_tab_id = tab_id;
        self.split_tree = None;
        self.document_center_open = false;
        self.document_terminal_visible = false;
        self.project_start_visible = false;
        self.touch_tab_mru(tab_id);
        self.switch_workspace_work_for_tab(tab_id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
    }

    /// Submit one action command into its terminal. Automatic runs
    /// (create/settle hooks) never take keyboard focus and are not
    /// recorded in Dragent's command history; manual runs are recorded
    /// (only the user's command text is submitted), and take focus
    /// only when their tab was brought to the front.
    pub(super) fn submit_action_command(
        &self,
        terminal: &warpui::ViewHandle<crate::terminal::TerminalView>,
        command: &str,
        automatic: bool,
        front: bool,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        ctx.update_view(terminal, |terminal, terminal_ctx| {
            if automatic {
                terminal.submit_shell_command_preserving_focus_no_history(command, terminal_ctx);
            } else if front {
                terminal.submit_shell_command(command, terminal_ctx);
            } else {
                terminal.submit_shell_command_preserving_focus(command, terminal_ctx);
            }
        });
    }

    /// Rows for the sidebar Scripts section: every merged action of
    /// `worktree` (anchor config for a task folder). `running` means
    /// the action's command is still executing — a finished command
    /// reads as not running (Run again) while its tab stays open.
    pub(crate) fn project_action_rows(&self, worktree: &Path) -> Vec<ProjectActionRow> {
        // Sync path: the setup-card cache first, then the
        // non-blocking peek (a cold remote answer shows no rows
        // until its background probe lands).
        let config = match self.cached_setup_config(worktree) {
            Some(cached) => cached,
            None => effective_config_peek(worktree).flatten(),
        };
        self.project_action_rows_from(worktree, config)
    }

    /// Action rows from an already-read config (a remote workspace's is
    /// read on a worker; see `remote_card`).
    pub(crate) fn project_action_rows_from(
        &self,
        worktree: &Path,
        config: Option<dragent_workspace_setup::config::WorkspaceConfig>,
    ) -> Vec<ProjectActionRow> {
        let Some(config) = config else {
            return Vec::new();
        };
        config
            .actions
            .iter()
            .filter(|action| !action.removed)
            .map(|action| {
                let state = self.project_action_state(worktree, &action.id);
                let terminal = (state != ProjectActionState::Idle)
                    .then(|| (worktree.to_path_buf(), action.id.clone()))
                    .and_then(|key| self.project_action_runs.get(&key))
                    .map(|run| run.tab_id);
                ProjectActionRow {
                    root: worktree.to_path_buf(),
                    id: action.id.clone(),
                    name: action.name.clone(),
                    icon: action.icon.clone(),
                    running: state == ProjectActionState::Running,
                    state,
                    terminal,
                    preview_url: action.preview_url.clone(),
                }
            })
            .collect()
    }

    /// Run one named action in a visible terminal tab at the workspace
    /// root (parked, not front, when its workspace is in the
    /// background). Manual runs (sidebar, keybinding) are trusted by
    /// the click; automatic runs (create/settle) are gated on setup
    /// trust. Serialized per workspace: an action whose command is
    /// still running does not start again; a finished action's tab is
    /// refocused and the command runs in it again. The `DRAGENT_*`
    /// variables are passed as the new shell's environment, so only
    /// the command itself is submitted — on local and remote roots
    /// alike. Returns whether it ran.
    pub(crate) fn run_project_action_at(
        &mut self,
        root: &Path,
        id: &str,
        automatic: bool,
        ctx: &mut warpui::ViewContext<Self>,
    ) -> bool {
        // A stale entry (its tab closed without pruning) must never
        // block this run: prune first, then judge state live.
        self.prune_stale_project_action_runs();
        let state = self.project_action_state(root, id);
        if state == ProjectActionState::Running {
            log::info!(
                "[project-action] run {id} at {} skipped: already running",
                root.display()
            );
            return false;
        }
        // A remote root's config lives on its machine: load it on a
        // worker and run when it lands (accepted = true; no caller
        // acts on the synchronous answer beyond logging).
        if crate::remote_fs::is_remote(root) {
            let root_buf = root.to_path_buf();
            let id_buf = id.to_string();
            self.with_effective_config(root, ctx, move |view, config, ctx| {
                view.run_project_action_with_config(&root_buf, &id_buf, automatic, config, ctx);
            });
            return true;
        }
        let config = effective_config(root);
        self.run_project_action_with_config(root, id, automatic, config, ctx)
    }

    fn run_project_action_with_config(
        &mut self,
        root: &Path,
        id: &str,
        automatic: bool,
        config: Option<WorkspaceConfig>,
        ctx: &mut warpui::ViewContext<Self>,
    ) -> bool {
        // Re-judge live: a remote load may land after another run started.
        self.prune_stale_project_action_runs();
        let state = self.project_action_state(root, id);
        if state == ProjectActionState::Running {
            log::info!(
                "[project-action] run {id} at {} skipped: already running",
                root.display()
            );
            return false;
        }
        let Some(config) = config else {
            log::warn!(
                "[project-action] run {id} refused for {}: no workspace config",
                root.display()
            );
            if !automatic {
                let detail = if crate::remote_fs::is_remote(root) {
                    &crate::i18n::translate("workspace.workspace_setup.no-config-could-be-read", "No workspace config could be read for this project. The machine may be disconnected, or the project has no .dragent/workspace.json.")
                } else {
                    &crate::i18n::translate("workspace.workspace_setup.no-config-found", "No workspace config (.dragent/workspace.json) found for this project.")
                };
                self.show_error_notice(ErrorNotice::CouldntRunScript, detail, ctx);
            }
            return false;
        };
        let Some(action) = config
            .actions
            .iter()
            .find(|action| action.id == id && !action.removed)
        else {
            log::warn!(
                "[project-action] run {id} refused for {}: action not in config",
                root.display()
            );
            if !automatic {
                self.show_error_notice(
                    ErrorNotice::CouldntRunScript,
                    crate::i18n::translate_fmt("workspace.workspace_setup.script-not-in-config", "Script \"{id}\" is not in this project's workspace config.", &[("id", id)]),
                    ctx,
                );
            }
            return false;
        };
        if automatic && !setup_may_run(root, &config) {
            log::warn!(
                "[project-action] automatic run {id} at {} refused: setup content not trusted",
                root.display()
            );
            return false;
        }
        let action = action.clone();
        let workspace_id = self
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .map(|workspace| workspace.id);
        let Some(workspace_id) = workspace_id else {
            log::warn!(
                "[project-action] run {id} refused for {}: no open workspace for root",
                root.display()
            );
            if !automatic {
                self.show_error_notice(
                    ErrorNotice::CouldntRunScript,
                    &crate::i18n::translate("workspace.workspace_setup.project-not-open", "This project is not open, so its script has nowhere to run."),
                    ctx,
                );
            }
            return false;
        };
        let active = self
            .workspaces
            .iter()
            .find(|workspace| workspace.id == workspace_id)
            .is_some_and(|workspace| workspace.active_tab_id == self.active_workspace_tab_id);
        let command = action_command_text(&action.command);

        // Run again: reuse the finished action's existing tab (its
        // shell already has the DRAGENT_* environment from creation).
        if let ProjectActionState::Finished { .. } = state {
            let key = (root.to_path_buf(), id.to_string());
            let tab_id = self.project_action_runs.get(&key).map(|run| run.tab_id);
            let terminal = tab_id.and_then(|tab_id| self.find_run_terminal(tab_id));
            if let (Some(tab_id), Some(terminal)) = (tab_id, terminal) {
                let front = !automatic && active;
                if front {
                    // It may be in another workspace tab: go there first.
                    self.select_tab_with_focus(tab_id, true, ctx);
                    self.select_tab_front(tab_id, ctx);
                }
                self.submit_action_command(&terminal, &command, automatic, front, ctx);
                if let Some(run) = self.project_action_runs.get_mut(&key) {
                    run.command.clone_from(&command);
                    run.running = true;
                    run.exit_code = None;
                }
                if action.auto_open_preview {
                    if let Some(url) = &action.preview_url {
                        self.open_project_action_preview(url, root, ctx);
                    }
                }
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
                return true;
            }
            // The finished tab vanished between prune and lookup:
            // drop the entry and fall through to a fresh tab.
            self.project_action_runs.remove(&key);
        }

        let main = super::super::task_folder::anchor_for_task_folder(root)
            .unwrap_or_else(|| main_key(root));
        let (main_env, workspace_env) = env_path_strings(root, &main);
        let env = dragent_env(&main_env, &workspace_env);
        let tab = self.create_tab_with_cwd_focus_env(
            ctx,
            Some(action.name.clone()),
            None,
            root.to_path_buf(),
            Some(root.to_path_buf()),
            false,
            env,
        );
        let tab_id = tab.id;
        let terminal = match &tab.pane {
            super::super::pane::WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
            super::super::pane::WorkspacePane::Settings(_)
            | super::super::pane::WorkspacePane::Browser(_)
            | super::super::pane::WorkspacePane::Chat(_) => None,
        };
        if active {
            self.tabs.push(tab);
            if !automatic {
                // A manual run opens its terminal in front, like every
                // other new tab: select it and hand it the surface
                // before submitting, so the command lands in a live,
                // focused terminal instead of an inactive tab nobody
                // is looking at.
                self.select_tab_front(tab_id, ctx);
            }
        } else {
            self.add_parked_surface(workspace_id, tab);
        }
        if let Some(terminal) = &terminal {
            self.submit_action_command(terminal, &command, automatic, !automatic && active, ctx);
        }
        self.project_action_runs.insert(
            (root.to_path_buf(), id.to_string()),
            ProjectActionRun {
                tab_id,
                command,
                running: true,
                exit_code: None,
            },
        );
        if action.auto_open_preview {
            if let Some(url) = &action.preview_url {
                self.open_project_action_preview(url, root, ctx);
            }
        }
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
        true
    }

    /// Stop one running action by interrupting its command (Ctrl+C to
    /// its terminal — the tab and its output stay open). A finished or
    /// idle action has nothing to stop.
    pub(crate) fn stop_project_action_at(
        &mut self,
        root: &Path,
        id: &str,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        self.prune_stale_project_action_runs();
        if self.project_action_state(root, id) != ProjectActionState::Running {
            return;
        }
        let key = (root.to_path_buf(), id.to_string());
        let Some(run) = self.project_action_runs.get(&key).cloned() else {
            return;
        };
        if let Some(terminal) = self.find_run_terminal(run.tab_id) {
            ctx.update_view(&terminal, |terminal, _| {
                terminal.write_pty_bytes(&[0x03]);
            });
            log::info!(
                "[project-action] stop {id} at {}: interrupted",
                root.display()
            );
        }
        ctx.notify();
    }

    /// Open an action's preview page in a browser tab for `root`
    /// (front when that workspace is active, parked otherwise).
    pub(crate) fn open_project_action_preview(
        &mut self,
        url: &str,
        root: &Path,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let Ok(parsed) = dragent_workspace_model::BrowserUrl::parse(url) else {
            return;
        };
        let workspace_id = self
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .map(|workspace| workspace.id);
        let active = workspace_id.is_some_and(|id| {
            self.workspaces
                .iter()
                .find(|workspace| workspace.id == id)
                .is_some_and(|workspace| workspace.active_tab_id == self.active_workspace_tab_id)
        });
        // Browsers open in the right sidebar, in that workspace's project;
        // a workspace not in front keeps the keyboard where it is.
        if active || workspace_id.is_some() {
            self.open_dock_browser(Some(parsed), Some(root.to_path_buf()), active, ctx);
        }
    }

    /// The `run_on_create` action at first activation of a new
    /// workspace, once per workspace (the waited variant already ran
    /// during creation — see `run_waited_create_action`). Gated on
    /// setup trust, like every automatic run. Runs on remote roots
    /// too, in a remote terminal.
    pub(crate) fn maybe_run_create_action_at(
        &mut self,
        root: &Path,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let lifecycle = ScriptLifecycle::load();
        if lifecycle.create_action_done.contains(&lifecycle_key(root)) {
            return;
        }
        let root_buf = root.to_path_buf();
        self.with_effective_config(root, ctx, move |view, config, ctx| {
            let Some(config) = config else {
                return;
            };
            let Some(action) = config.create_action() else {
                return;
            };
            if !setup_may_run(&root_buf, &config) {
                return;
            }
            let id = action.id.clone();
            let mut lifecycle = ScriptLifecycle::load();
            if lifecycle
                .create_action_done
                .contains(&lifecycle_key(&root_buf))
            {
                return;
            }
            if !lifecycle.claim_create_action(&lifecycle_key(&root_buf)) {
                return;
            }
            lifecycle.save();
            view.run_project_action_with_config(&root_buf, &id, true, Some(config), ctx);
        });
    }

    /// Settle hooks for one finished agent turn in `root`: interrupt
    /// the `stop_on_settle` actions, then run the `run_on_settle`
    /// action (skipped while its command is still running; run again
    /// once the earlier run finished). Deduped per finished turn by
    /// the caller via `claim_settle`. Runs on remote roots too.
    pub(crate) fn on_agent_settled(
        &mut self,
        root: &Path,
        stopped_at_ms: i64,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        // Resolve the hooks before claiming the stop: a transiently
        // missing config (or a workspace with no settle hooks) must
        // not consume this turn's claim.
        let root_buf = root.to_path_buf();
        self.with_effective_config(root, ctx, move |view, config, ctx| {
            let Some(config) = config else {
                log::warn!(
                    "[project-action] settle at {} skipped: no workspace config",
                    root_buf.display()
                );
                return;
            };
            let (stop_ids, settle_id) = settle_hook_plan(&config);
            if stop_ids.is_empty() && settle_id.is_none() {
                return;
            }
            if !claim_settle(&mut view.settle_handled, &root_buf, stopped_at_ms) {
                return;
            }
            for id in &stop_ids {
                view.stop_project_action_at(&root_buf, id, ctx);
            }
            if let Some(id) = settle_id {
                view.run_project_action_with_config(&root_buf, &id, true, Some(config), ctx);
            }
        });
    }
}
