//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::{
    auto_init::*, card::*, detected::*, lifecycle::*, project_actions::*, setup_run::*, trust::*,
};
use dragent_workspace_setup::config::{config_hash, WorkspaceConfig};
use std::path::{Path, PathBuf};

// ── Environment recipes ──────────────────────────────────────────────

/// The recipe this workspace uses: requested id (none in this build's UI),
/// else the config's default, else the first declared.
pub(super) fn selected_recipe(
    config: &WorkspaceConfig,
) -> Option<&dragent_workspace_setup::EnvironmentRecipe> {
    dragent_workspace_setup::select_recipe(
        &config.environment_recipes,
        config.default_environment_recipe.as_deref(),
        None,
    )
}

pub(super) fn recipe_has_mode(
    config: &WorkspaceConfig,
    mode: dragent_workspace_setup::RecipeMode,
) -> bool {
    selected_recipe(config)
        .is_some_and(|recipe| dragent_workspace_setup::recipe_has_command(recipe, mode))
}

/// Run the selected recipe's `mode` for `worktree`, assuming the caller
/// already applied the setup trust gate for this exact config content
/// (recipe bytes are part of `config_hash`, so the same approval covers
/// them). Recipes run on the background runner — a visible terminal cannot
/// enforce the per-mode timeout or report an exit status — in a cleared,
/// allowlisted environment (see the crate's `environments` docs).
///
/// Failures are recorded and returned as a warning; callers proceed with
/// create/delete regardless. Remote workspaces are never run locally:
/// this headless path has no terminal to open, so it returns a warning
/// pointing at the visible run instead — a remote recipe `create`
/// runs from the setup card's Run action in a terminal on that
/// machine (see `start_setup_run`), and deletion-time callers surface
/// the returned warning to the person directly.
pub(crate) fn run_recipe_mode_gated(
    config: &WorkspaceConfig,
    mode: dragent_workspace_setup::RecipeMode,
    worktree: &Path,
    root_override: Option<&Path>,
) -> Option<String> {
    let recipe = selected_recipe(config)?.clone();
    if !dragent_workspace_setup::recipe_has_command(&recipe, mode) {
        return None;
    }
    if crate::remote_fs::is_remote(worktree) {
        let warning = crate::i18n::translate_fmt("workspace.workspace_setup.recipe-not-run-remote", "Environment recipe \"{name}\" {mode} was not run automatically: this workspace is on another machine — run setup from its card to run it in a terminal there", &[("name", recipe.name.as_str()), ("mode", mode.as_str())]);
        log::warn!("[workspace-setup] {warning} ({})", worktree.display());
        return Some(warning);
    }
    let hash = config_hash(config);
    let outcome = dragent_workspace_setup::run_recipe_mode(
        &recipe,
        mode,
        worktree,
        root_override,
        Some(&state_dir()),
        Some(&hash),
    );
    if let Some(warning) = &outcome.warning {
        log::warn!("[workspace-setup] {warning} ({})", worktree.display());
    }
    outcome.warning
}

/// Whether the selected recipe's last `create` for this worktree failed
/// for this exact config content (sidebar warning surface).
pub(super) fn recipe_create_failure(worktree: &Path, config: &WorkspaceConfig) -> Option<String> {
    let recipe = selected_recipe(config)?;
    let record = dragent_workspace_setup::load_recipe_record(
        &state_dir(),
        worktree,
        &recipe.id,
        dragent_workspace_setup::RecipeMode::Create,
    )?;
    if record.ok || record.skipped_no_command {
        return None;
    }
    let hash = config_hash(config);
    if record.config_hash.as_deref() != Some(hash.as_str()) {
        return None;
    }
    Some(crate::i18n::translate_fmt("workspace.workspace_setup.recipe-create-failed", "Environment recipe \"{name}\" create failed", &[("name", recipe.name.as_str())]))
}
