//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::{
    card::*, detected::*, lifecycle::*, project_actions::*, recipes::*, setup_run::*, trust::*,
};
use dragent_workspace_setup::config::{cleanup_hash, config_hash, WorkspaceConfig};
use dragent_workspace_setup::paths::main_checkout_of;
use std::path::{Path, PathBuf};

// ── Automatic init ───────────────────────────────────────────────────

/// Run init in the background for a just-created worktree, when its
/// repository has a config and this content is trusted.
pub(crate) fn maybe_init_worktree(worktree: &Path) {
    // A remote worktree's folder here is an empty stand-in: its setup
    // would have to run on its machine, which this build doesn't do.
    if crate::remote_fs::is_remote(worktree) {
        // Headless lifecycle execution cannot run on the remote
        // machine from here: a declared recipe is skipped with a
        // warning (the setup card's visible notice carries the same
        // message to the person), never run locally against a
        // remote path. The config is read from the machine itself.
        if let Some(config) = load_merged_at(worktree) {
            if recipe_has_mode(&config, dragent_workspace_setup::RecipeMode::Create) {
                let _ = run_recipe_mode_gated(
                    &config,
                    dragent_workspace_setup::RecipeMode::Create,
                    worktree,
                    None,
                );
            }
        }
        return;
    }
    // A multi-repo task folder must never init through this path: its
    // setup is the anchor's and is gated on the anchor's exact-content
    // folder approval (`maybe_init_task_folder`), not on whole-project
    // trust in whatever config sits at the task root. Callers that
    // create both kinds of checkout distinguish them explicitly.
    if super::super::task_folder::manifest_for(worktree).is_some() {
        return;
    }
    let worktree = worktree.to_path_buf();
    std::thread::spawn(move || {
        // Environment recipe `create` runs first (it may provision what
        // init expects), under the same content-trust gate. A failure is
        // recorded as a workspace warning; creation has already happened
        // and init still runs.
        if let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(&worktree) {
            if !policy_skips_by_default(&config) && setup_auto_allowed(&worktree, &config) {
                run_recipe_mode_gated(
                    &config,
                    dragent_workspace_setup::RecipeMode::Create,
                    &worktree,
                    None,
                );
            }
        }
        run_auto_init(&worktree);
    });
}

/// Load the config and run automatic init when it will run (policy
/// allows and content is trusted). Returns whether init ran.
pub(super) fn run_auto_init(worktree: &Path) -> bool {
    let config = match dragent_workspace_setup::config::load_merged(worktree) {
        Ok(Some(config)) => config,
        _ => return false,
    };
    if config.init.is_empty()
        || policy_skips_by_default(&config)
        || !setup_auto_allowed(worktree, &config)
    {
        return false;
    }
    let main = main_checkout_of(worktree);
    let hash = config_hash(&config);
    let outcome = dragent_workspace_setup::orchestrate::run_init(
        &config,
        worktree,
        main.as_deref(),
        Some(&state_dir()),
        Some(&hash),
    );
    outcome.ok
}

/// Whether automatic init will run for this worktree now.
pub(super) fn worktree_will_auto_init(worktree: &Path) -> bool {
    let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(worktree) else {
        return false;
    };
    !config.init.is_empty()
        && !policy_skips_by_default(&config)
        && setup_auto_allowed(worktree, &config)
}

/// Creation-time init for a new worktree or task folder.
///
/// Design choice for `wait_for_setup`: instead of sequencing a
/// shell command and the agent launch inside one terminal, the
/// creation flow awaits this call (on a blocking task) before the
/// agent terminal is opened. The recorded background init therefore
/// completes before the first agent starts, with the same trust and
/// policy gates as the parallel path. When `wait_for_setup` is
/// false — or setup would not run anyway — this keeps today's
/// behaviour and returns immediately after spawning init.
pub(crate) fn init_at_creation(worktree: &Path, task_folder: bool) {
    if task_folder {
        let waits = task_folder_auto_init_at(
            &super::super::task_folder::default_manifest_path(),
            worktree,
        )
        .is_some_and(|(_, config)| config.wait_for_setup);
        if waits {
            run_task_folder_auto_init(worktree);
        } else {
            maybe_init_task_folder(worktree);
        }
        run_waited_create_action_task_folder(worktree);
        return;
    }
    let waits = dragent_workspace_setup::config::load_merged(worktree)
        .ok()
        .flatten()
        .is_some_and(|config| config.wait_for_setup)
        && worktree_will_auto_init(worktree);
    if waits {
        run_auto_init(worktree);
    } else {
        maybe_init_worktree(worktree);
    }
    run_waited_create_action(worktree);
}

/// `wait_for_create`: run the claimed create action on this (creation)
/// thread, after setup, before the creation flow opens the first
/// agent — the same sequencing `wait_for_setup` uses. This awaited
/// path is headless like a waited setup; the non-waited create action
/// runs in a visible terminal instead (see
/// `maybe_run_create_action_at`). Gated by the same setup trust (the
/// action is part of the setup hash), claimed once per workspace.
pub(super) fn run_waited_create_action(worktree: &Path) {
    // Headless orchestration runs commands on this machine; a remote
    // root's waited action instead runs visibly in its remote terminal
    // at first activation (`maybe_run_create_action_at`), unclaimed
    // here so that path still runs it exactly once.
    if crate::remote_fs::is_remote(worktree) {
        return;
    }
    let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(worktree) else {
        return;
    };
    let Some(action) = config
        .create_action()
        .filter(|action| action.wait_for_create)
    else {
        return;
    };
    if !setup_auto_allowed(worktree, &config) {
        return;
    }
    let mut lifecycle = ScriptLifecycle::load();
    if !lifecycle.claim_create_action(&lifecycle_key(worktree)) {
        return;
    }
    lifecycle.save();
    let action = action.clone();
    let results = dragent_workspace_setup::orchestrate::run_project_action(&action, worktree, None);
    if results.iter().all(|step| step.ok) {
        log::info!(
            "[project-action] create action {} ran for {}",
            action.id,
            worktree.display()
        );
    } else {
        log::warn!(
            "[project-action] create action {} failed for {}",
            action.id,
            worktree.display()
        );
    }
}

/// The task-folder counterpart: the anchor's waited create action,
/// gated on the anchor's folder approval (or its run-by-default
/// policy), running with cwd in the task folder.
pub(super) fn run_waited_create_action_task_folder(task_root: &Path) {
    if crate::remote_fs::is_remote(task_root) {
        return;
    }
    let Some(manifest) = super::super::task_folder::manifest_for(task_root) else {
        return;
    };
    let anchor = PathBuf::from(&manifest.anchor_root);
    let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(&anchor) else {
        return;
    };
    let Some(action) = config
        .create_action()
        .filter(|action| action.wait_for_create)
    else {
        return;
    };
    if !(policy_runs_by_default(&config) || folder_config_trusted(&anchor, &config)) {
        return;
    }
    let mut lifecycle = ScriptLifecycle::load();
    if !lifecycle.claim_create_action(&lifecycle_key(task_root)) {
        return;
    }
    lifecycle.save();
    let action = action.clone();
    let results =
        dragent_workspace_setup::orchestrate::run_project_action(&action, task_root, Some(&anchor));
    if results.iter().all(|step| step.ok) {
        log::info!(
            "[project-action] create action {} ran for {}",
            action.id,
            task_root.display()
        );
    } else {
        log::warn!(
            "[project-action] create action {} failed for {}",
            action.id,
            task_root.display()
        );
    }
}

/// Run a task folder's decided automatic init on this thread.
/// Returns whether it ran.
pub(super) fn run_task_folder_auto_init(task_root: &Path) -> bool {
    let Some((anchor, config)) = task_folder_auto_init_at(
        &super::super::task_folder::default_manifest_path(),
        task_root,
    ) else {
        return false;
    };
    let hash = config_hash(&config);
    let outcome = dragent_workspace_setup::orchestrate::run_init_at(
        &config,
        task_root,
        Some(&anchor),
        Some(&state_dir()),
        Some(&hash),
        Some(&anchor),
    );
    outcome.ok
}

/// The automatic-init decision for a task folder, from the manifest
/// store at `manifest_path`: `Some((anchor, config))` only when a
/// manifest is recorded for this exact task root, the anchor has init
/// steps, the policy doesn't skip them, and the exact content is
/// folder-approved (or its policy runs it by default). **Fail closed**:
/// a missing, corrupt or unsaved manifest yields `None` — never a
/// fall-back to the worktree init path, whose whole-project trust
/// would let changed anchor content run at the task root.
pub(super) fn task_folder_auto_init_at(
    manifest_path: &Path,
    task_root: &Path,
) -> Option<(PathBuf, WorkspaceConfig)> {
    let manifest = super::super::task_folder::manifest_at(manifest_path, task_root)?;
    let anchor = PathBuf::from(&manifest.anchor_root);
    let config = dragent_workspace_setup::config::load_merged(&anchor)
        .ok()
        .flatten()?;
    if (config.init.is_empty()
        && !recipe_has_mode(&config, dragent_workspace_setup::RecipeMode::Create))
        || policy_skips_by_default(&config)
    {
        return None;
    }
    if !(policy_runs_by_default(&config) || folder_config_trusted(&anchor, &config)) {
        return None;
    }
    Some((anchor, config))
}

/// Run a multi-repo task folder's anchor setup in the background when
/// its exact content is folder-approved (or its policy runs it by
/// default). Unapproved, changed, or manifest-less content never runs
/// here — the sidebar card (keyed to the anchor) surfaces it for
/// review instead.
/// Steps run with cwd in the task folder and
/// `DRAGENT_ROOT_PATH` = the anchor.
pub(crate) fn maybe_init_task_folder(task_root: &Path) {
    if crate::remote_fs::is_remote(task_root) {
        return;
    }
    let task_root = task_root.to_path_buf();
    std::thread::spawn(move || {
        if let Some((anchor, config)) = task_folder_auto_init_at(
            &super::super::task_folder::default_manifest_path(),
            &task_root,
        ) {
            run_recipe_mode_gated(
                &config,
                dragent_workspace_setup::RecipeMode::Create,
                &task_root,
                Some(&anchor),
            );
        }
        run_task_folder_auto_init(&task_root);
    });
}

/// The anchor cleanup gate for a task folder: anchor cleanup steps run
/// only for folder-approved content, like init.
pub(crate) fn anchor_cleanup_trusted(anchor: &Path, config: &WorkspaceConfig) -> bool {
    let (cleanup, whole) = (cleanup_hash(config), config_hash(config));
    let trusted = TrustedConfigs::load();
    let canonical = anchor
        .canonicalize()
        .unwrap_or_else(|_| anchor.to_path_buf());
    trusted.is_folder_cleanup_trusted(&folder_trust_key(anchor), &cleanup, &whole)
        || trusted.is_cleanup_trusted(&main_id(&canonical), &cleanup, &whole)
}
