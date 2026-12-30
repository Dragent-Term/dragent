//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.
use crate::workspace::ErrorNotice;

use super::super::WorkspaceView;
use super::{
    auto_init::*, card::*, detected::*, lifecycle::*, project_actions::*, recipes::*, trust::*,
};
use dragent_workspace_setup::config::{
    cleanup_hash, config_hash, missing_env, setup_hash, WorkspaceConfig,
};
use std::path::{Path, PathBuf};
use warpui::{TypedActionView as _, UpdateView as _};

/// The review dialog's snapshot: an approved-content review of a
/// configured script, or a detected setup offered for saving.
#[derive(Clone, Debug)]
pub(crate) enum SetupReview {
    Config {
        root: PathBuf,
        main: PathBuf,
        hash: String,
        config: WorkspaceConfig,
    },
    Candidate {
        root: PathBuf,
        main: PathBuf,
        candidate: SetupCandidate,
        /// The dialog's When-to-run choice (`None` = ask every time),
        /// seeded from the config's current policy.
        policy: Option<String>,
    },
}

pub(super) fn mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// Whether the tracked Setup tab is still among the live tabs (active
/// or parked surfaces). A running root without a live tab — the tab was
/// closed by a path that did not clear the tracking, parked away, or
/// never registered — is stale and must not keep the card Running.
pub(crate) fn setup_running_alive(running_tab: Option<usize>, live_tab_ids: &[usize]) -> bool {
    running_tab.is_some_and(|id| live_tab_ids.contains(&id))
}

/// Drop stale setup-running tracking: a root whose Setup tab is gone
/// (root-only tracking included) clears both fields. Returns whether
/// anything was cleared.
pub(crate) fn prune_setup_running(
    running_root: &mut Option<PathBuf>,
    running_tab: &mut Option<usize>,
    live_tab_ids: &[usize],
) -> bool {
    if running_root.is_some() && !setup_running_alive(*running_tab, live_tab_ids) {
        *running_root = None;
        *running_tab = None;
        true
    } else {
        false
    }
}

/// Clear setup-running tracking when `closed_tab` is the Setup tab.
pub(crate) fn clear_setup_running_for_tab(
    running_root: &mut Option<PathBuf>,
    running_tab: &mut Option<usize>,
    closed_tab: usize,
) -> bool {
    if *running_tab == Some(closed_tab) {
        *running_root = None;
        *running_tab = None;
        true
    } else {
        false
    }
}

/// (main checkout, content hash, merged config) for a worktree now.
/// For a multi-repo task folder the identity is the anchor: its
/// config is the reviewed content, and approvals record under the
/// anchor (see `folder_trust_key`). A free function so remote
/// loaders can run it on a worker without a view.
pub(super) fn setup_identity_for(root: &Path) -> Option<(PathBuf, String, WorkspaceConfig)> {
    if let Some(manifest) = super::super::task_folder::manifest_for(root) {
        let anchor = PathBuf::from(&manifest.anchor_root);
        if let Some(config) = load_merged_at(&anchor) {
            let hash = config_hash(&config);
            return Some((anchor, hash, config));
        }
    }
    let config = load_merged_at(root)?;
    let hash = config_hash(&config);
    Some((main_key(root), hash, config))
}

/// The detected-setup candidate a review dialog needs, when the
/// identity carries no configured steps worth reviewing; `None`
/// when a configured review will open instead.
fn setup_candidate_if_needed(
    root: &Path,
    identity: &Option<(PathBuf, String, WorkspaceConfig)>,
) -> Option<SetupCandidate> {
    let configured = identity.as_ref().is_some_and(|(_, _, config)| {
        !(config.init.is_empty()
            && config.cleanup.is_empty()
            && config.environment_recipes.is_empty())
    });
    if configured {
        return None;
    }
    Some(
        detect_setup_candidate(root).unwrap_or_else(|| SetupCandidate {
            setup: String::new(),
            archive: None,
            source_label: "manual entry".to_string(),
            editable: true,
        }),
    )
}

impl WorkspaceView {
    /// Tab ids that still exist: the active surface's tabs plus every
    /// parked surface's panes.
    pub(super) fn setup_live_tab_ids(&self) -> Vec<usize> {
        let mut ids: Vec<usize> = self.tabs.iter().map(|tab| tab.id).collect();
        for surface in &self.parked_workspace_tabs {
            ids.extend(surface.panes.iter().map(|tab| tab.id));
        }
        ids
    }

    /// The Setup terminal of the active workspace, while it is open: the
    /// card's terminal button goes to it.
    pub(crate) fn setup_terminal_tab(&self) -> Option<usize> {
        let workspace = self
            .workspaces
            .iter()
            .find(|workspace| workspace.active_tab_id == self.active_workspace_tab_id)?;
        let tab = *self.setup_tabs.get(&workspace.root)?;
        self.setup_live_tab_ids().contains(&tab).then_some(tab)
    }

    /// Clear the setup-running tracking if its Setup tab is gone.
    pub(crate) fn prune_stale_setup_running(&mut self) -> bool {
        let live = self.setup_live_tab_ids();
        let cleared = prune_setup_running(
            &mut self.setup_running_root,
            &mut self.setup_running_tab,
            &live,
        );
        if cleared {
            *self.setup_card_cache.borrow_mut() = None;
        }
        cleared
    }

    /// End the setup-running state when its Setup tab closes.
    pub(crate) fn clear_setup_running_on_tab_close(&mut self, tab_id: usize) {
        if clear_setup_running_for_tab(
            &mut self.setup_running_root,
            &mut self.setup_running_tab,
            tab_id,
        ) {
            *self.setup_card_cache.borrow_mut() = None;
        }
    }

    /// The setup-card cache's config for `root`: outer `None` when
    /// the cache holds another root (or nothing); inner value is
    /// the remembered config (itself `None` when known absent).
    pub(crate) fn cached_setup_config(&self, root: &Path) -> Option<Option<WorkspaceConfig>> {
        let cache = self.setup_card_cache.borrow();
        match cache.as_ref() {
            Some((cached_root, _, _, _, config)) if *cached_root == root => Some(config.clone()),
            _ => None,
        }
    }

    /// The sidebar card and launch profiles for the active workspace,
    /// cached on the config, trust, init-record and launch files'
    /// mtimes so a repaint never re-reads.
    pub(crate) fn setup_card_cached(
        &self,
        ctx: &mut warpui::ViewContext<Self>,
    ) -> (
        Option<SetupCardState>,
        Vec<LaunchProfileRow>,
        Vec<ProjectActionRow>,
    ) {
        let Some(workspace) = self
            .workspaces
            .iter()
            .find(|workspace| workspace.active_tab_id == self.active_workspace_tab_id)
        else {
            return (None, Vec::new(), Vec::new());
        };
        let root = &workspace.root;
        if crate::workspace::home::is_home(root) {
            return (None, Vec::new(), Vec::new());
        }
        if crate::remote_fs::is_remote(root) {
            // Every input is a network read there: built on a worker.
            let (card, profiles, rows) = self.remote_setup_card(root, ctx);
            let setup_alive =
                setup_running_alive(self.setup_running_tab, &self.setup_live_tab_ids());
            if setup_alive && self.setup_running_root.as_deref() == Some(root.as_path()) {
                return (
                    Some(SetupCardState::Running { root: root.clone() }),
                    profiles,
                    rows,
                );
            }
            return (card, profiles, rows);
        }
        // A tracked run whose Setup tab is gone (closed by any path, or
        // never registered) is stale: re-derive the card from the
        // manifest/registry below instead of sticking on Running.
        let setup_alive = setup_running_alive(self.setup_running_tab, &self.setup_live_tab_ids());
        if setup_alive && self.setup_running_root.as_deref() == Some(root.as_path()) {
            // Last-known profiles/config while the run holds the
            // card; rows still judge running state live.
            let (profiles, rows) = match &*self.setup_card_cache.borrow() {
                Some((cached_root, _, _, cached_profiles, cached_config))
                    if *cached_root == *root =>
                {
                    (
                        cached_profiles.clone(),
                        self.project_action_rows_from(root, cached_config.clone()),
                    )
                }
                _ => (launch_profiles_for(root), self.project_action_rows(root)),
            };
            return (
                Some(SetupCardState::Running { root: root.clone() }),
                profiles,
                rows,
            );
        }
        // A just-created workspace under an ask policy gets the
        // creation flow's inline decision first.
        let cached_config = self.cached_setup_config(root);
        let known_config = match &cached_config {
            Some(Some(config)) => Some(config),
            _ => None,
        };
        if let Some(card) = self.creation_ask_card(root, known_config) {
            let profiles = match &*self.setup_card_cache.borrow() {
                Some((cached_root, _, _, cached_profiles, _)) if *cached_root == *root => {
                    cached_profiles.clone()
                }
                _ => launch_profiles_for(root),
            };
            let rows = match &cached_config {
                Some(config) => self.project_action_rows_from(root, config.clone()),
                None => self.project_action_rows(root),
            };
            return (Some(card), profiles, rows);
        }
        // A task folder's card keys on its anchor's config files.
        let config_root =
            super::super::task_folder::anchor_for_task_folder(root).unwrap_or_else(|| root.clone());
        let mtimes = [
            mtime_ms(&config_root.join(dragent_workspace_setup::CONFIG_REL)),
            mtime_ms(&config_root.join(dragent_workspace_setup::LOCAL_REL)),
            mtime_ms(&trusted_file()),
            mtime_ms(&state_dir().join("init.json")),
            mtime_ms(&state_dir().join("launches.json")),
        ];
        let key = (root.clone(), mtimes);
        if let Some((cached_root, mtimes, cached, cached_profiles, cached_config)) =
            &*self.setup_card_cache.borrow()
        {
            if *cached_root == key.0 && *mtimes == key.1 {
                // Action rows reuse the cached config; only their
                // running state is judged fresh.
                return (
                    cached.clone(),
                    cached_profiles.clone(),
                    self.project_action_rows_from(root, cached_config.clone()),
                );
            }
        }
        let computed = setup_card_for(root, None);
        let profiles = launch_profiles_for(root);
        let config = effective_config(root);
        *self.setup_card_cache.borrow_mut() = Some((
            key.0,
            key.1,
            computed.clone(),
            profiles.clone(),
            config.clone(),
        ));
        (
            computed,
            profiles,
            self.project_action_rows_from(root, config),
        )
    }

    /// Open the review dialog for a worktree: its configured script
    /// when it has steps, otherwise a detected setup offered for
    /// saving (with the guess prefilled when it may be edited).
    pub(crate) fn open_setup_review(&mut self, root: PathBuf, ctx: &mut warpui::ViewContext<Self>) {
        // Reviewing from the card must work in every state, including a
        // stale Running left by a closed Setup tab.
        self.prune_stale_setup_running();
        // A remote root's identity and detection live on its
        // machine: load them on a worker, then present the dialog.
        if crate::remote_fs::is_remote(&root) {
            let job_root = root.clone();
            ctx.spawn(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let identity = setup_identity_for(&job_root);
                        let candidate = setup_candidate_if_needed(&job_root, &identity);
                        (identity, candidate)
                    })
                    .await
                    .ok()
                },
                move |view, loaded, ctx| {
                    let (identity, candidate) = loaded.unwrap_or((None, None));
                    view.present_setup_review(root, identity, candidate, ctx);
                },
            );
            return;
        }
        let identity = setup_identity_for(&root);
        let candidate = setup_candidate_if_needed(&root, &identity);
        self.present_setup_review(root, identity, candidate, ctx);
    }

    fn present_setup_review(
        &mut self,
        root: PathBuf,
        identity: Option<(PathBuf, String, WorkspaceConfig)>,
        candidate: Option<SetupCandidate>,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        self.prune_stale_setup_running();
        let policy = identity
            .as_ref()
            .and_then(|(_, _, config)| config.setup_policy.clone());
        if let Some((main, hash, config)) = identity {
            if !(config.init.is_empty()
                && config.cleanup.is_empty()
                && config.environment_recipes.is_empty())
            {
                self.setup_review = Some(SetupReview::Config {
                    root,
                    main,
                    hash,
                    config,
                });
                ctx.notify();
                return;
            }
        }
        // Nothing configured and nothing detected: still open the
        // dialog, as a blank authoring form for the setup script.
        let candidate = candidate.unwrap_or_else(|| SetupCandidate {
            setup: String::new(),
            archive: None,
            source_label: "manual entry".to_string(),
            editable: true,
        });
        let setup_text = candidate.setup.clone();
        let cleanup_text = candidate.archive.clone().unwrap_or_default();
        ctx.update_view(&self.setup_cleanup_editor, |editor, ectx| {
            editor.set_text(&cleanup_text, ectx);
        });
        if candidate.editable {
            ctx.update_view(&self.project_dev_editor, |editor, ectx| {
                editor.set_text(&setup_text, ectx);
                ectx.focus_self();
            });
        }
        self.setup_review = Some(SetupReview::Candidate {
            main: main_key(&root),
            root,
            candidate,
            policy,
        });
        ctx.notify();
    }

    /// Run setup for a worktree from its card: trusted content runs
    /// now; anything else opens the review dialog instead.
    pub(crate) fn start_setup_run_root(
        &mut self,
        root: PathBuf,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        // A remote root's identity lives on its machine: load it
        // (and the review candidate it may need) on a worker.
        if crate::remote_fs::is_remote(&root) {
            let job_root = root.clone();
            ctx.spawn(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let identity = setup_identity_for(&job_root);
                        let candidate = setup_candidate_if_needed(&job_root, &identity);
                        (identity, candidate)
                    })
                    .await
                    .ok()
                },
                move |view, loaded, ctx| {
                    let (identity, candidate) = loaded.unwrap_or((None, None));
                    view.start_setup_run_with_identity(root, identity, candidate, ctx);
                },
            );
            return;
        }
        let identity = setup_identity_for(&root);
        let candidate = setup_candidate_if_needed(&root, &identity);
        self.start_setup_run_with_identity(root, identity, candidate, ctx);
    }

    fn start_setup_run_with_identity(
        &mut self,
        root: PathBuf,
        identity: Option<(PathBuf, String, WorkspaceConfig)>,
        candidate: Option<SetupCandidate>,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let Some((main, hash, config)) = identity else {
            return;
        };
        // A task folder's anchor content runs only on its exact-content
        // approval (or its own policy) — never on whole-folder trust.
        let trusted = folder_config_trusted(&main, &config)
            || policy_runs_by_default(&config)
            // Plain worktrees: exact setup hash, seeded once from
            // whole-project trust (see `config_is_trusted`) — never a
            // standing project-trust bypass, so edited content
            // re-opens the review dialog instead of running.
            || (super::super::task_folder::manifest_for(&root).is_none()
                && config_is_trusted(&root, &config));
        if !trusted {
            self.present_setup_review(root, Some((main, hash, config)), candidate, ctx);
            return;
        }
        self.start_setup_run(root, main, hash, config, ctx);
    }

    /// Open a visible terminal at a project root for the setup run:
    /// `open_terminal_at_project`'s twin with the tab's shell created
    /// with `env` in its environment and the command submitted without
    /// recording it in Dragent's command history. Returns the tab id.
    pub(super) fn open_setup_terminal(
        &mut self,
        root: PathBuf,
        title: &str,
        command: Option<String>,
        env: std::collections::BTreeMap<String, String>,
        ctx: &mut warpui::ViewContext<Self>,
    ) -> Option<usize> {
        if let Some(id) = self
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .map(|workspace| workspace.id)
        {
            self.handle_action(
                &super::super::action::WorkspaceAction::SelectProjectWorkspace { workspace_id: id },
                ctx,
            );
        }
        if self.begin_fresh_surface(ctx).is_none() {
            return None;
        }
        self.assign_surface_to_workspace(root.clone(), title.to_string());
        let tab = self.create_tab_with_cwd_focus_env(
            ctx,
            Some(title.into()),
            None,
            root.clone(),
            Some(root),
            true,
            env,
        );
        let id = tab.id;
        let terminal = match &tab.pane {
            super::super::pane::WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
            super::super::pane::WorkspacePane::Settings(_)
            | super::super::pane::WorkspacePane::Browser(_)
            | super::super::pane::WorkspacePane::Chat(_) => None,
        };
        self.tabs.push(tab);
        self.active_tab_id = id;
        self.split_tree = None;
        self.document_center_open = false;
        self.document_terminal_visible = false;
        self.project_start_visible = false;
        if let Some(command) = &command {
            if let Some(terminal) = &terminal {
                ctx.update_view(terminal, |terminal, terminal_ctx| {
                    terminal.submit_shell_command_no_history(command, terminal_ctx);
                });
            }
        }
        self.switch_workspace_work_for_tab(id, ctx);
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        self.sync_left_panel(ctx);
        Some(id)
    }

    /// Run one worktree's init in a terminal the person can watch
    /// (like the other apps' setup terminals), titled Setup. The
    /// card follows via `setup_running_root`/`setup_running_tab`;
    /// the script's block completing (or the tab closing) ends the
    /// running state, with the tab left open showing its output.
    /// Automatic init on creation stays on the recorded background
    /// runner.
    pub(crate) fn start_setup_run(
        &mut self,
        root: PathBuf,
        main: PathBuf,
        _hash: String,
        config: WorkspaceConfig,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        // A stale run (its Setup tab closed without clearing) must not
        // swallow Run clicks forever.
        self.prune_stale_setup_running();
        if self.setup_running_root.is_some() {
            return;
        }
        self.creation_setup_prompt = None;
        let shell = setup_shell_for(&root);
        // A remote workspace's recipe `create` never ran headlessly at
        // creation (the background runner is this machine's), so a
        // manual remote setup run performs it first, in the same
        // visible terminal and trust gate as the init steps — the
        // order a local creation uses (recipe, then init).
        let script = if crate::remote_fs::is_remote(&root) {
            let recipe_step = selected_recipe(&config)
                .and_then(|recipe| recipe.step_for(dragent_workspace_setup::RecipeMode::Create));
            let mut steps = Vec::new();
            if let Some(step) = &recipe_step {
                steps.push((0, step));
            }
            steps.extend(config.init_plan());
            visible_steps_script(&root, &steps, &shell)
        } else {
            visible_setup_script(&root, &config, &shell)
        };
        let (main_env, workspace_env) = env_path_strings(&root, &main);
        if let Some(tab_id) = self.open_setup_terminal(
            root.clone(),
            "Setup",
            Some(script),
            dragent_env(&main_env, &workspace_env),
            ctx,
        ) {
            self.setup_tabs.insert(root.clone(), tab_id);
            self.setup_running_root = Some(root);
            self.setup_running_tab = Some(tab_id);
        }
        ctx.notify();
    }

    /// Record this content as trusted and run it (the dialog's primary
    /// button). The review state closes either way.
    pub(crate) fn trust_and_run_setup(&mut self, ctx: &mut warpui::ViewContext<Self>) {
        let Some(SetupReview::Config {
            root,
            main,
            hash,
            config,
        }) = self.setup_review.take()
        else {
            return;
        };
        let mut trusted = TrustedConfigs::load();
        // Approve both halves of exactly the reviewed content: setup
        // and cleanup are trusted separately from here on.
        trusted.trust(&main_id(&main), &setup_hash(&config));
        trusted.trust_cleanup(&main_id(&main), &cleanup_hash(&config));
        if super::super::task_folder::manifest_for(&root).is_some() {
            // Anchor-folder approval: keyed by anchor + this machine.
            trusted.trust_folder(&folder_trust_key(&main), &setup_hash(&config));
            trusted.trust_folder_cleanup(&folder_trust_key(&main), &cleanup_hash(&config));
        }
        trusted.save();
        self.start_setup_run(root, main, hash, config, ctx);
    }

    /// Run the reviewed content once, without trusting it.
    pub(crate) fn run_setup_once(&mut self, ctx: &mut warpui::ViewContext<Self>) {
        let Some(SetupReview::Config {
            root,
            main,
            hash,
            config,
        }) = self.setup_review.take()
        else {
            return;
        };
        self.start_setup_run(root, main, hash, config, ctx);
    }

    /// Save the detected setup (edited first, when editable) into the
    /// user-local config override. The card then follows the normal
    /// untrusted-script flow for the saved content.
    pub(crate) fn save_detected_setup(&mut self, ctx: &mut warpui::ViewContext<Self>) {
        let Some(SetupReview::Candidate {
            root,
            candidate,
            policy,
            ..
        }) = self.setup_review.clone()
        else {
            return;
        };
        let setup = if candidate.editable {
            ctx.update_view(&self.project_dev_editor, |editor, _| {
                editor.get_text().to_string()
            })
        } else {
            candidate.setup.clone()
        };
        let setup = setup.trim();
        if setup.is_empty() {
            return;
        }
        let cleanup = ctx.update_view(&self.setup_cleanup_editor, |editor, _| {
            editor.get_text().to_string()
        });
        let cleanup = cleanup.trim();
        let archive = (!cleanup.is_empty()).then_some(cleanup);
        // A remote save reads/writes on its machine: run it on a
        // worker and settle the dialog when it lands.
        if crate::remote_fs::is_remote(&root) {
            let job_root = root.clone();
            let job_setup = setup.to_string();
            let job_archive = archive.map(str::to_string);
            let job_policy = policy.clone();
            ctx.spawn(
                async move {
                    tokio::task::spawn_blocking(move || {
                        write_detected_setup(
                            &job_root,
                            &job_setup,
                            job_archive.as_deref(),
                            job_policy.as_deref(),
                        )
                    })
                    .await
                    .ok()
                },
                |view, result, ctx| match result {
                    Some(Ok(())) => {
                        view.setup_review = None;
                        *view.setup_card_cache.borrow_mut() = None;
                        view.sync_left_panel(ctx);
                        ctx.notify();
                    }
                    Some(Err(error)) => {
                        log::warn!("[workspace-setup] saving detected setup: {error}");
                        view.show_error_notice(ErrorNotice::CouldntSaveSetupScript, error, ctx);
                    }
                    None => {
                        log::warn!("[workspace-setup] saving detected setup: worker stopped");
                        view.show_error_notice(
                            ErrorNotice::CouldntSaveSetupScript,
                            crate::i18n::translate("workspace.workspace_setup.save-worker-stopped", "The save worker stopped unexpectedly."),
                            ctx,
                        );
                    }
                },
            );
            return;
        }
        match write_detected_setup(&root, setup, archive, policy.as_deref()) {
            Ok(()) => {
                self.setup_review = None;
                *self.setup_card_cache.borrow_mut() = None;
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            Err(error) => {
                log::warn!("[workspace-setup] saving detected setup: {error}");
                self.show_error_notice(ErrorNotice::CouldntSaveSetupScript, error, ctx);
            }
        }
    }

    /// The dialog's When-to-run choice (in memory until Save).
    pub(crate) fn set_setup_review_policy(
        &mut self,
        policy: Option<String>,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        if let Some(SetupReview::Candidate {
            policy: current, ..
        }) = &mut self.setup_review
        {
            *current = policy;
        }
        ctx.notify();
    }

    /// Dismiss the card (and close the dialog): for configured content
    /// it reappears only when the scripts change; for a detected
    /// setup, until the project is removed and re-added.
    pub(crate) fn dismiss_setup_card(&mut self, root: &Path, ctx: &mut warpui::ViewContext<Self>) {
        // A remote root's identity load crosses to its machine.
        if crate::remote_fs::is_remote(root) {
            let job_root = root.to_path_buf();
            let root_buf = root.to_path_buf();
            ctx.spawn(
                async move {
                    tokio::task::spawn_blocking(move || setup_identity_for(&job_root))
                        .await
                        .ok()
                        .flatten()
                },
                move |view, identity, ctx| {
                    view.dismiss_setup_card_with_identity(&root_buf, identity, ctx);
                },
            );
            return;
        }
        let identity = setup_identity_for(root);
        self.dismiss_setup_card_with_identity(root, identity, ctx);
    }

    /// Undo the dismissals for `root`, so its setup card shows again.
    pub(crate) fn restore_setup_card(&mut self, root: &Path, ctx: &mut warpui::ViewContext<Self>) {
        let main = main_key(root);
        let mut trusted = TrustedConfigs::load();
        trusted.undismiss(&main_id(&main));
        if super::super::task_folder::manifest_for(root).is_some() {
            trusted.undismiss(&folder_trust_key(&main));
        }
        trusted.save();
        *self.setup_card_cache.borrow_mut() = None;
        self.sync_left_panel(ctx);
        ctx.notify();
    }

    fn dismiss_setup_card_with_identity(
        &mut self,
        root: &Path,
        identity: Option<(PathBuf, String, WorkspaceConfig)>,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let main = main_key(root);
        let mut trusted = TrustedConfigs::load();
        trusted.dismiss(&main_id(&main), DETECTED_DISMISSAL);
        if let Some((identity_main, hash, config)) = identity {
            let setup = setup_hash(&config);
            trusted.dismiss(&main_id(&identity_main), &hash);
            trusted.dismiss(&main_id(&identity_main), &setup);
            if super::super::task_folder::manifest_for(root).is_some() {
                trusted.dismiss(&folder_trust_key(&identity_main), &hash);
                trusted.dismiss(&folder_trust_key(&identity_main), &setup);
            }
        }
        trusted.save();
        self.creation_setup_prompt = None;
        self.setup_review = None;
        *self.setup_card_cache.borrow_mut() = None;
        self.sync_left_panel(ctx);
        ctx.notify();
    }
}

/// Which env names the config needs but this process lacks (names only).
pub(crate) fn missing_setup_env(config: &WorkspaceConfig) -> Vec<String> {
    missing_env(&config.env_required)
}

/// One launch profile in the sidebar Scripts section, with its
/// recorded running state.
#[derive(Clone, Debug)]
pub(crate) struct LaunchProfileRow {
    pub root: PathBuf,
    pub name: String,
    pub running: bool,
}

/// The worktree's launch profiles with running state from the
/// recorded launches (survives restarts, unlike in-memory state).
pub(crate) fn launch_profiles_for(worktree: &Path) -> Vec<LaunchProfileRow> {
    let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(worktree) else {
        return Vec::new();
    };
    let running: std::collections::HashSet<String> =
        dragent_workspace_setup::registry::list_launches(&state_dir(), Some(worktree))
            .iter()
            .filter(|record| dragent_workspace_setup::registry::is_running(record))
            .map(|record| record.profile.clone())
            .collect();
    config
        .launch
        .keys()
        .map(|name| LaunchProfileRow {
            root: worktree.to_path_buf(),
            name: name.clone(),
            running: running.contains(name),
        })
        .collect()
}

pub(super) fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The shell program a visible setup terminal at `root` will run:
/// the machine's shell for a remote root, the configured default
/// shell otherwise (the same resolution tab creation uses).
pub(super) fn setup_shell_for(root: &Path) -> String {
    if let Some(remote) = crate::remote_fs::resolve(root) {
        return crate::remote_fs::shell(&remote.machine_id)
            .unwrap_or_else(|| "/bin/sh".to_string());
    }
    let preferred = crate::console::editor_settings::EditorSettings::global()
        .terminal
        .default_shell
        .clone()
        .or_else(|| std::env::var("SHELL").ok());
    dragent_pty::resolve_shell(preferred)
}

/// A PowerShell single-quoted string literal.
pub(super) fn ps_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Cmd content safe inside double quotes: `%` is doubled (batch-style
/// literal percent), newlines become spaces (a cmd line cannot hold
/// one), and an embedded `"` closes the quote, emits a caret-escaped
/// literal quote, and reopens it. `& | < > ^` need no escaping inside
/// quotes — cmd treats them as literal there.
pub(super) fn cmd_quoted_content(text: &str) -> String {
    let escaped = text.replace(['\r', '\n'], " ").replace('%', "%%");
    escaped.split('"').collect::<Vec<_>>().join("\"^\"")
}

/// A double-quoted cmd string literal (see [`cmd_quoted_content`]).
pub(super) fn cmd_quote(text: &str) -> String {
    format!("\"{}\"", cmd_quoted_content(text))
}

/// Cmd text safe outside quotes (an `echo` header): `%` doubled and
/// `^ & | < >` caret-escaped so cmd prints them literally instead of
/// expanding/redirecting/chaining on them.
pub(super) fn cmd_escape_echo(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .replace('%', "%%")
        .replace('^', "^^")
        .replace('&', "^&")
        .replace('|', "^|")
        .replace('<', "^<")
        .replace('>', "^>")
}

/// One step's executable/shell body for `kind`: `run` argv quoted for
/// the shell, `shell` text as written.
pub(super) fn setup_step_body(
    step: &dragent_workspace_setup::Step,
    kind: dragent_shell_hooks::ShellKind,
) -> String {
    match (&step.run, &step.shell) {
        (Some(argv), _) => match kind {
            dragent_shell_hooks::ShellKind::PowerShell | dragent_shell_hooks::ShellKind::Nu => argv
                .iter()
                .map(|arg| ps_quote(arg))
                .collect::<Vec<_>>()
                .join(" "),
            dragent_shell_hooks::ShellKind::Cmd => argv
                .iter()
                .map(|arg| cmd_quote(arg))
                .collect::<Vec<_>>()
                .join(" "),
            _ => argv
                .iter()
                .map(|arg| sh_quote(arg))
                .collect::<Vec<_>>()
                .join(" "),
        },
        (None, Some(shell)) => shell.clone(),
        (None, None) => String::new(),
    }
}

/// A step's own `env` as a one-line prefix for POSIX-class shells:
/// `KEY='value' …` for sh/bash/zsh, `env KEY='value' …` for fish
/// (which has no variable-prefix syntax). Empty when the step sets
/// no env.
pub(super) fn setup_step_env_prefix(
    env: Option<&std::collections::BTreeMap<String, String>>,
    kind: dragent_shell_hooks::ShellKind,
) -> String {
    let Some(env) = env else {
        return String::new();
    };
    if matches!(kind, dragent_shell_hooks::ShellKind::Cmd) {
        // cmd steps set their vars with `set` lines inside a
        // setlocal/endlocal scope in the script, never a prefix.
        return String::new();
    }
    if matches!(kind, dragent_shell_hooks::ShellKind::Fish) {
        env.iter()
            .map(|(key, value)| format!("{key}={} ", sh_quote(value)))
            .collect::<String>()
            .replacen("", "env ", 1)
    } else {
        env.iter()
            .map(|(key, value)| format!("{key}={} ", sh_quote(value)))
            .collect()
    }
}

/// The init steps as one script for the Setup terminal: a header
/// naming each step, then each step in its cwd with its own env
/// applied — written for the shell that will actually run it
/// (`shell`), so PowerShell/cmd terminals work like POSIX ones. The
/// `DRAGENT_*` variables are NOT in the script: they are passed as
/// the terminal session's environment at creation (see
/// `start_setup_run`), so no `export` line is ever typed.
pub(super) fn visible_setup_script(
    worktree: &Path,
    config: &WorkspaceConfig,
    shell: &str,
) -> String {
    visible_steps_script(worktree, &config.init_plan(), shell)
}

/// The `refresh` steps as one script for a visible terminal (a remote
/// workspace's refresh runs visibly on its machine; see
/// `maybe_run_refresh`).
pub(super) fn visible_refresh_script(
    worktree: &Path,
    config: &WorkspaceConfig,
    shell: &str,
) -> String {
    visible_steps_script(worktree, &config.refresh_plan(), shell)
}

/// `steps` as one script for a visible terminal, written for `shell`.
pub(super) fn visible_steps_script(
    worktree: &Path,
    steps: &[(usize, &dragent_workspace_setup::Step)],
    shell: &str,
) -> String {
    use dragent_shell_hooks::ShellKind;
    let kind = ShellKind::from_program(shell);
    let mut lines: Vec<String> = Vec::new();
    for (_, step) in steps {
        let label = step.describe();
        let body = setup_step_body(step, kind);
        let step_dir = step
            .cwd
            .as_ref()
            .map(|cwd| worktree.join(cwd).to_string_lossy().into_owned());
        match kind {
            ShellKind::PowerShell => {
                lines.push("Write-Host ''".to_string());
                lines.push(format!("Write-Host {}", ps_quote(&format!("$ {label}"))));
                if let Some(dir) = &step_dir {
                    lines.push(format!("Push-Location {}", ps_quote(dir)));
                }
                if let Some(env) = &step.env {
                    for (key, value) in env {
                        lines.push(format!("$env:{key} = {}", ps_quote(value)));
                    }
                }
                lines.push(body);
                if step_dir.is_some() {
                    lines.push("Pop-Location".to_string());
                }
            }
            ShellKind::Nu => {
                lines.push(format!("print {}", ps_quote(&format!("$ {label}"))));
                if let Some(dir) = &step_dir {
                    lines.push(format!("cd {}", ps_quote(dir)));
                }
                if let Some(env) = &step.env {
                    for (key, value) in env {
                        lines.push(format!("$env.{key} = {}", ps_quote(value)));
                    }
                }
                lines.push(body);
                if step_dir.is_some() {
                    lines.push(format!("cd {}", ps_quote(&worktree.to_string_lossy())));
                }
            }
            ShellKind::Cmd => {
                // One scoped block per step: headers by `echo`, vars by
                // `set "K=v"` between setlocal/endlocal, cwd by
                // pushd/popd. The body chains into its cleanup with
                // `&&`; on failure the `||` block reports the step and
                // still pops/restores, so the terminal is never left
                // in the step's directory or environment.
                lines.push("echo.".to_string());
                lines.push(format!("echo $ {}", cmd_escape_echo(&label)));
                lines.push("setlocal".to_string());
                if let Some(env) = &step.env {
                    for (key, value) in env {
                        lines.push(format!("set \"{key}={}\"", cmd_quoted_content(value)));
                    }
                }
                if let Some(dir) = &step_dir {
                    lines.push(format!("pushd {}", cmd_quote(dir)));
                }
                let failed = format!("echo Setup step failed: {}", cmd_escape_echo(&label));
                let body = body.trim_end();
                lines.push(match &step_dir {
                    Some(_) => {
                        format!("{body} && popd && endlocal || ({failed} & popd & endlocal)")
                    }
                    None => format!("{body} && endlocal || ({failed} & endlocal)"),
                });
            }
            _ => {
                lines.push(format!("printf '\\n$ %s\\n' {}", sh_quote(&label)));
                let prefix = setup_step_env_prefix(step.env.as_ref(), kind);
                let command = format!("{prefix}{body}");
                lines.push(match &step_dir {
                    Some(dir) => format!("(cd -- {} && {command})", sh_quote(dir)),
                    None => command,
                });
            }
        }
    }
    lines.join("\n")
}
