//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::super::WorkspaceView;
use super::{
    auto_init::*, card::*, detected::*, project_actions::*, recipes::*, setup_run::*, trust::*,
};
use dragent_workspace_setup::config::{
    missing_env, parse_bytes, WorkspaceConfig, CONFIG_REL, LOCAL_REL, VERSION,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use warpui::{TypedActionView as _, UpdateView as _};

// ── Script lifecycle records (default tabs, refresh) ────────────────

pub(super) fn lifecycle_file() -> PathBuf {
    state_dir().join("script-lifecycle.json")
}

/// Per-workspace script-lifecycle bookkeeping: which workspaces
/// already had their default tabs created, and the last commit each
/// workspace's `refresh` steps ran for (so the same commit twice
/// never re-runs them).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct ScriptLifecycle {
    #[serde(default)]
    pub(super) default_tabs_done: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub(super) refresh_last_commit: BTreeMap<String, String>,
    /// Workspaces whose `run_on_create` action already ran (visible
    /// terminal or waited creation run), so it runs once per workspace.
    #[serde(default)]
    pub(super) create_action_done: std::collections::BTreeSet<String>,
}

impl ScriptLifecycle {
    pub(super) fn load() -> Self {
        std::fs::read_to_string(lifecycle_file())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub(super) fn save(&self) {
        let path = lifecycle_file();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let part = path.with_extension("json.part");
            if std::fs::write(&part, text).is_ok() {
                let _ = std::fs::rename(&part, &path);
            }
        }
    }

    /// Claim default-tab creation for a workspace. True only the
    /// first time a root is seen (persisted via [`Self::save`]).
    pub(super) fn claim_default_tabs(&mut self, root: &str) -> bool {
        self.default_tabs_done.insert(root.to_string())
    }

    /// Claim the `run_on_create` action run for a workspace. True
    /// only the first time (persisted via [`Self::save`]).
    pub(super) fn claim_create_action(&mut self, root: &str) -> bool {
        self.create_action_done.insert(root.to_string())
    }

    /// Claim a refresh run for one commit of one workspace. True
    /// only when this commit has not run yet for this root.
    pub(super) fn claim_refresh(&mut self, root: &str, commit: &str) -> bool {
        if self
            .refresh_last_commit
            .get(root)
            .is_some_and(|seen| seen == commit)
        {
            return false;
        }
        self.refresh_last_commit
            .insert(root.to_string(), commit.to_string());
        true
    }
}

pub(super) fn lifecycle_key(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

/// One default tab as it will be created: commands are present only
/// when the setup content is trusted — untrusted content gets the
/// tab without its command, and the command never runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlannedDefaultTab {
    pub title: Option<String>,
    pub color_role: Option<String>,
    pub command: Option<String>,
}

pub(crate) fn planned_default_tabs(
    config: &WorkspaceConfig,
    trusted: bool,
) -> Vec<PlannedDefaultTab> {
    config
        .default_tabs
        .iter()
        .map(|tab| PlannedDefaultTab {
            title: tab.title.clone(),
            color_role: tab.color.clone(),
            command: if trusted { tab.command.clone() } else { None },
        })
        .collect()
}

/// Map a config colour role to a colour from the active theme.
pub(super) fn tab_color_for_role(
    theme: &crate::theme::Theme,
    role: &str,
) -> Option<warpui::color::ColorU> {
    let ansi = |index: usize| theme.ansi_normal.get(index).copied();
    match role {
        "accent" => Some(theme.accent),
        "foreground" => Some(theme.foreground),
        "red" => ansi(1),
        "green" => ansi(2),
        "yellow" => ansi(3),
        "blue" => ansi(4),
        "magenta" => ansi(5),
        "cyan" => ansi(6),
        _ => None,
    }
}

/// The merged config at one root, wherever it lives: a local root's
/// files are read from disk; a remote root's are read from its machine
/// (cached briefly — the cache is forgotten whenever a terminal
/// command finishes, which may have changed them). `None` when there
/// is no config or it cannot be read/parsed.
pub(super) fn load_merged_at(root: &Path) -> Option<WorkspaceConfig> {
    // Background/resolution callers only on remote roots: the remote
    // reads below wait on the machine. Render/refresh paths use
    // [`load_merged_at_peek`] or [`WorkspaceView::with_effective_config`].
    let _guard = dragent_host::ui_thread::blocking("workspace config load");
    if crate::workspace::home::is_home(root) {
        return None;
    }
    if !crate::remote_fs::is_remote(root) {
        return dragent_workspace_setup::config::load_merged(root)
            .ok()
            .flatten();
    }
    let shared = crate::remote_fs::read_to_string_cached(&root.join(CONFIG_REL));
    let local = crate::remote_fs::read_to_string_cached(&root.join(LOCAL_REL));
    merge_remote_config(root, shared, local)
}

/// Merge a remote root's shared/local config texts (either may be
/// missing). Shared by the blocking loader and the non-blocking peek.
fn merge_remote_config(
    root: &Path,
    shared: Option<String>,
    local: Option<String>,
) -> Option<WorkspaceConfig> {
    let parse = |text: &str| match parse_bytes(text.as_bytes()) {
        Ok(config) => Some(config),
        Err(error) => {
            log::warn!(
                "[workspace-setup] remote config at {}: {error}",
                root.display()
            );
            None
        }
    };
    match (shared, local) {
        (None, None) => None,
        (shared, local) => {
            let mut merged = match &shared {
                Some(text) => parse(text)?,
                None => WorkspaceConfig {
                    version: VERSION,
                    init: Vec::new(),
                    launch: Default::default(),
                    cleanup: Vec::new(),
                    setup_policy: None,
                    env_required: Vec::new(),
                    copy: Vec::new(),
                    wait_for_setup: false,
                    refresh: Vec::new(),
                    default_tabs: Vec::new(),
                    environment_recipes: Vec::new(),
                    default_environment_recipe: None,
                    actions: Vec::new(),
                },
            };
            if let Some(text) = &local {
                let overlay = parse(text)?;
                merged.merge_overlay(overlay);
                if let Err(error) = merged.validate() {
                    log::warn!(
                        "[workspace-setup] remote config at {}: {error}",
                        root.display()
                    );
                    return None;
                }
            }
            Some(merged)
        }
    }
}

/// One remembered local merged config, keyed by both files' mtimes:
/// render paths ask for the config on every frame, and re-reading and
/// re-parsing two files each time is wasted motion between edits.
#[derive(Clone)]
struct LocalConfigMemoEntry {
    shared_mtime_ms: i64,
    local_mtime_ms: i64,
    config: Option<WorkspaceConfig>,
}

impl LocalConfigMemoEntry {
    fn fresh_for(&self, shared_mtime_ms: i64, local_mtime_ms: i64) -> bool {
        self.shared_mtime_ms == shared_mtime_ms && self.local_mtime_ms == local_mtime_ms
    }
}

fn config_file_mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// A local root's merged config, re-read only when either config
/// file's mtime moved.
fn local_merged_memoized(root: &Path) -> Option<WorkspaceConfig> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static MEMO: OnceLock<Mutex<HashMap<PathBuf, LocalConfigMemoEntry>>> = OnceLock::new();
    let memo = MEMO.get_or_init(|| Mutex::new(HashMap::new()));
    let shared_mtime_ms = config_file_mtime_ms(&root.join(CONFIG_REL));
    let local_mtime_ms = config_file_mtime_ms(&root.join(LOCAL_REL));
    if let Ok(guard) = memo.lock() {
        if let Some(entry) = guard.get(root) {
            if entry.fresh_for(shared_mtime_ms, local_mtime_ms) {
                return entry.config.clone();
            }
        }
    }
    let loaded = dragent_workspace_setup::config::load_merged(root)
        .ok()
        .flatten();
    if let Ok(mut guard) = memo.lock() {
        guard.insert(
            root.to_path_buf(),
            LocalConfigMemoEntry {
                shared_mtime_ms,
                local_mtime_ms,
                config: loaded.clone(),
            },
        );
    }
    loaded
}

/// Fold two remote probe answers into a peek result: either file
/// still cold (`None`) means the whole config is unknown yet.
fn merge_remote_peek(
    root: &Path,
    shared: Option<Option<String>>,
    local: Option<Option<String>>,
) -> Option<Option<WorkspaceConfig>> {
    let shared = shared?;
    let local = local?;
    Some(merge_remote_config(root, shared, local))
}

/// Non-blocking twin of [`load_merged_at`] for render/refresh paths.
/// `None` means a remote answer is still being probed (show
/// last-known/nothing); `Some(None)` means known to have no config.
/// Local roots answer from the mtime memo without re-reading.
pub(super) fn load_merged_at_peek(root: &Path) -> Option<Option<WorkspaceConfig>> {
    if crate::workspace::home::is_home(root) {
        return Some(None);
    }
    if !crate::remote_fs::is_remote(root) {
        return Some(local_merged_memoized(root));
    }
    merge_remote_peek(
        root,
        crate::remote_probe::text_peek(&root.join(CONFIG_REL)),
        crate::remote_probe::text_peek(&root.join(LOCAL_REL)),
    )
}

/// The effective config for a root: a task folder's anchor config,
/// else the root's own merged config.
pub(crate) fn effective_config(root: &Path) -> Option<WorkspaceConfig> {
    if let Some(anchor) = super::super::task_folder::anchor_for_task_folder(root) {
        if let Some(config) = load_merged_at(&anchor) {
            return Some(config);
        }
    }
    load_merged_at(root)
}

/// Non-blocking twin of [`effective_config`] for render/refresh
/// paths: a task folder's anchor config when known, else the root's
/// own peek. `None` while a remote answer is still cold.
pub(crate) fn effective_config_peek(root: &Path) -> Option<Option<WorkspaceConfig>> {
    if let Some(anchor) = super::super::task_folder::anchor_for_task_folder(root) {
        if let Some(Some(config)) = load_merged_at_peek(&anchor) {
            return Some(Some(config));
        }
    }
    load_merged_at_peek(root)
}

/// One action's preview URL from the effective config for `root`.
pub(crate) fn effective_config_preview(root: &Path, id: &str) -> Option<String> {
    effective_config(root)?
        .actions
        .iter()
        .find(|action| action.id == id && !action.removed)
        .and_then(|action| action.preview_url.clone())
}

/// Non-blocking twin of [`effective_config_preview`] for click
/// handlers: a cold remote answer yields no URL until its probe
/// lands (the sidebar's background card build warms it).
pub(crate) fn effective_config_preview_peek(root: &Path, id: &str) -> Option<String> {
    effective_config_peek(root)
        .flatten()?
        .actions
        .iter()
        .find(|action| action.id == id && !action.removed)
        .and_then(|action| action.preview_url.clone())
}

/// Whether setup content may run for this root (anchor folder rules
/// for task folders, plain worktree rules otherwise; policy
/// run-by-default counts, skip-by-default never runs automatically).
pub(super) fn setup_may_run(root: &Path, config: &WorkspaceConfig) -> bool {
    if policy_skips_by_default(config) {
        return false;
    }
    if policy_runs_by_default(config) {
        return true;
    }
    if let Some(anchor) = super::super::task_folder::anchor_for_task_folder(root) {
        folder_config_trusted(&anchor, config)
    } else {
        config_is_trusted(root, config)
    }
}

impl WorkspaceView {
    /// Run `f` with `root`'s effective config: read inline for a
    /// local root (two small files), on a worker for a remote root
    /// (the reads cross to its machine). Callers keep their claim /
    /// trust checks inside `f`, so a remote answer arriving late
    /// still dedupes exactly once.
    pub(crate) fn with_effective_config<F>(
        &mut self,
        root: &Path,
        ctx: &mut warpui::ViewContext<Self>,
        f: F,
    ) where
        F: FnOnce(&mut Self, Option<WorkspaceConfig>, &mut warpui::ViewContext<Self>) + 'static,
    {
        if !crate::remote_fs::is_remote(root) {
            let config = effective_config(root);
            f(self, config, ctx);
            return;
        }
        let job_root = root.to_path_buf();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || effective_config(&job_root))
                    .await
                    .ok()
                    .flatten()
            },
            move |view, config, ctx| f(view, config, ctx),
        );
    }

    /// Creation-time ask: when a just-created workspace's policy is
    /// ask, its content is untrusted, and it has init steps, record
    /// the pending prompt. The sidebar setup card then shows the
    /// inline Run setup / Skip decision (see `CreationAsk`) without
    /// blocking anything else. Run-by-default, skip-by-default and
    /// trusted content never prompt.
    pub(crate) fn note_creation_setup_prompt(
        &mut self,
        root: &Path,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let root_buf = root.to_path_buf();
        self.with_effective_config(root, ctx, move |view, config, _ctx| {
            let Some(config) = config else {
                return;
            };
            if config.init.is_empty() || !policy_asks(&config) || setup_may_run(&root_buf, &config)
            {
                return;
            }
            view.creation_setup_prompt = Some(root_buf);
        });
    }

    /// The pending creation prompt as a card for the active root.
    /// `known` is the caller's already-read config (the setup-card
    /// cache); without it the config is read here (local roots
    /// only — remote cards come from the background builder).
    pub(super) fn creation_ask_card(
        &self,
        root: &Path,
        known: Option<&WorkspaceConfig>,
    ) -> Option<SetupCardState> {
        if self.creation_setup_prompt.as_deref() != Some(root) {
            return None;
        }
        let owned;
        let config = match known {
            Some(config) => config,
            None => {
                owned = effective_config(root)?;
                &owned
            }
        };
        if config.init.is_empty() || !policy_asks(config) || setup_may_run(root, config) {
            return None;
        }
        Some(SetupCardState::CreationAsk {
            root: root.to_path_buf(),
            init_steps: config.init.len(),
            cleanup_steps: config.cleanup.len(),
        })
    }

    /// Create the config's default tabs the first time this
    /// workspace is activated, once per workspace. Commands run
    /// only for trusted setup content.
    pub(crate) fn maybe_create_default_tabs_at(
        &mut self,
        root: &Path,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let Some(workspace_id) = self
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .map(|workspace| workspace.id)
        else {
            return;
        };
        let lifecycle = ScriptLifecycle::load();
        if lifecycle.default_tabs_done.contains(&lifecycle_key(root)) {
            return;
        }
        let root_buf = root.to_path_buf();
        self.with_effective_config(root, ctx, move |view, config, ctx| {
            let Some(config) = config else {
                return;
            };
            if config.default_tabs.is_empty() {
                return;
            }
            let mut lifecycle = ScriptLifecycle::load();
            let key = lifecycle_key(&root_buf);
            if lifecycle.default_tabs_done.contains(&key) {
                return;
            }
            let trusted = setup_may_run(&root_buf, &config);
            let plans = planned_default_tabs(&config, trusted);
            // Claim before creating: once per workspace, even if tab
            // creation partially fails.
            if !lifecycle.claim_default_tabs(&key) {
                return;
            }
            lifecycle.save();
            let active = view
                .workspaces
                .iter()
                .find(|workspace| workspace.id == workspace_id)
                .is_some_and(|workspace| workspace.active_tab_id == view.active_workspace_tab_id);
            let main = super::super::task_folder::anchor_for_task_folder(&root_buf)
                .unwrap_or_else(|| main_key(&root_buf));
            let (main_env, workspace_env) = env_path_strings(&root_buf, &main);
            for plan in plans {
                let title = plan.title.clone().unwrap_or_else(|| "Terminal".to_string());
                let mut tab = view.create_tab_with_cwd_focus_env(
                    ctx,
                    Some(title),
                    None,
                    root_buf.clone(),
                    Some(root_buf.clone()),
                    false,
                    dragent_env(&main_env, &workspace_env),
                );
                if let Some(role) = &plan.color_role {
                    tab.color = tab_color_for_role(&view.theme, role);
                }
                if let Some(command) = &plan.command {
                    if let super::super::pane::WorkspacePane::Terminal(terminal) = &tab.pane {
                        let terminal = terminal.clone();
                        let command = command.clone();
                        ctx.update_view(&terminal, |terminal, terminal_ctx| {
                            terminal.submit_shell_command_preserving_focus_no_history(
                                &command,
                                terminal_ctx,
                            );
                        });
                    }
                }
                if active {
                    view.tabs.push(tab);
                } else {
                    view.add_parked_surface(workspace_id, tab);
                }
            }
            view.sync_left_panel(ctx);
            view.save_session(ctx);
            ctx.notify();
        });
    }

    /// Default tabs for the currently active workspace, if it has
    /// not had them yet.
    pub(crate) fn maybe_create_default_tabs_for_active(
        &mut self,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let Some(root) = self
            .workspaces
            .iter()
            .find(|workspace| workspace.active_tab_id == self.active_workspace_tab_id)
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        self.maybe_create_default_tabs_at(&root, ctx);
        self.maybe_run_create_action_at(&root, ctx);
    }

    /// Run `refresh` steps when this workspace's commit changed,
    /// once per commit, gated by setup trust. Called from the git
    /// status sync point when the branch or HEAD commit differs
    /// from the cached status.
    pub(crate) fn maybe_run_refresh(
        &mut self,
        root: &Path,
        commit: &str,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        if commit.trim().is_empty() {
            return;
        }
        let root_buf = root.to_path_buf();
        let commit = commit.to_string();
        self.with_effective_config(root, ctx, move |view, config, ctx| {
            let Some(config) = config else {
                return;
            };
            if config.refresh.is_empty() || !setup_may_run(&root_buf, &config) {
                return;
            }
            let mut lifecycle = ScriptLifecycle::load();
            if !lifecycle.claim_refresh(&lifecycle_key(&root_buf), &commit) {
                return;
            }
            lifecycle.save();
            if crate::remote_fs::is_remote(&root_buf) {
                // The headless runner executes on this machine, so a
                // remote workspace's refresh runs visibly in a terminal
                // on its own machine instead — the same visible-script
                // path a manual setup run uses, with the session env
                // translated to that machine's paths. Trust above gates
                // it exactly like a local refresh; the required-env
                // check is the remote shell's own environment, so it is
                // not duplicated against this process.
                let shell = setup_shell_for(&root_buf);
                let script = visible_refresh_script(&root_buf, &config, &shell);
                let main = super::super::task_folder::anchor_for_task_folder(&root_buf)
                    .unwrap_or_else(|| main_key(&root_buf));
                let (main_env, workspace_env) = env_path_strings(&root_buf, &main);
                if view
                    .open_setup_terminal(
                        root_buf.clone(),
                        "Refresh",
                        Some(script),
                        dragent_env(&main_env, &workspace_env),
                        ctx,
                    )
                    .is_none()
                {
                    log::warn!(
                        "[workspace-setup] refresh terminal did not open for {}",
                        root_buf.display()
                    );
                }
                return;
            }
            if !missing_env(&config.env_required).is_empty() {
                log::warn!(
                    "[workspace-setup] refresh skipped for {}: missing required environment",
                    root_buf.display()
                );
                return;
            }
            let worktree = root_buf.clone();
            let root_path = super::super::task_folder::anchor_for_task_folder(&root_buf);
            std::thread::spawn(move || {
                let results = dragent_workspace_setup::orchestrate::run_refresh_steps(
                    &config,
                    &worktree,
                    root_path.as_deref(),
                );
                if results.iter().all(|step| step.ok) {
                    log::info!("[workspace-setup] refresh ran for {}", worktree.display());
                } else {
                    log::warn!(
                        "[workspace-setup] refresh failed for {}",
                        worktree.display()
                    );
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_config_memo_is_fresh_only_when_both_mtimes_match() {
        let entry = LocalConfigMemoEntry {
            shared_mtime_ms: 10,
            local_mtime_ms: 20,
            config: None,
        };
        assert!(entry.fresh_for(10, 20));
        assert!(!entry.fresh_for(11, 20), "shared edit invalidates");
        assert!(!entry.fresh_for(10, 21), "local edit invalidates");
        assert!(!entry.fresh_for(0, 0));
    }

    #[test]
    fn remote_peek_is_unknown_while_either_probe_is_cold() {
        let root = Path::new("/remote/root");
        assert_eq!(merge_remote_peek(root, None, Some(None)), None);
        assert_eq!(merge_remote_peek(root, Some(None), None), None);
        assert_eq!(merge_remote_peek(root, None, None), None);
    }

    #[test]
    fn remote_peek_known_missing_is_no_config() {
        let root = Path::new("/remote/root");
        assert_eq!(merge_remote_peek(root, Some(None), Some(None)), Some(None));
    }

    #[test]
    fn remote_peek_merges_known_texts() {
        let root = Path::new("/remote/root");
        let shared = Some(Some(
            r#"{"version":1,"init":[{"shell":"echo hi"}]}"#.to_string(),
        ));
        let merged = merge_remote_peek(root, shared, Some(None))
            .expect("both probes landed")
            .expect("shared config parses");
        assert_eq!(merged.init.len(), 1);
    }
}
