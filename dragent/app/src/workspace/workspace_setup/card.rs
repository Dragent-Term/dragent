//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::{
    auto_init::*, detected::*, lifecycle::*, project_actions::*, recipes::*, setup_run::*, trust::*,
};
use dragent_workspace_setup::config::{config_hash, setup_hash, WorkspaceConfig};
use std::path::{Path, PathBuf};

// ── Sidebar card state ───────────────────────────────────────────────

/// What the sidebar's setup card shows for the active workspace.
#[derive(Clone, Debug)]
pub(crate) enum SetupCardState {
    /// Scripts exist but this content was never approved: review first.
    NeedsReview {
        root: PathBuf,
        init_steps: usize,
        cleanup_steps: usize,
        profiles: Vec<String>,
    },
    /// Just created under an ask policy with untrusted content: the
    /// creation flow's inline Run setup / Skip decision. Shown only
    /// until answered; the standing NeedsReview card remains after.
    CreationAsk {
        root: PathBuf,
        init_steps: usize,
        cleanup_steps: usize,
    },
    /// Trusted, but setup has not run for this worktree/content.
    ReadyToRun { root: PathBuf, init_steps: usize },
    /// Setup is running right now.
    Running { root: PathBuf },
    /// The last run for this content failed.
    Failed {
        root: PathBuf,
        init_steps: usize,
        detail: String,
    },
    /// No setup is configured, but one is detectable in the repo
    /// (an existing workspace config, or a package manager's install command):
    /// offer to save it as this project's setup.
    Detected {
        root: PathBuf,
        setup: String,
        source_label: String,
    },
    /// No setup configured and none detected: the sidebar's standing
    /// Setup script entry, opening the authoring dialog.
    NotSet { root: PathBuf },
    /// A remote workspace's environment recipe `create` cannot run
    /// headlessly (the background runner is this machine's): the
    /// card offers to run it (with any init steps) in a visible
    /// terminal on that machine. Dismissing remembers this exact
    /// content, like the other cards.
    RemoteRecipeNotice {
        root: PathBuf,
        recipe: String,
        init_steps: usize,
    },
}

/// Dismissal key for the detected-setup offer: per project (not per
/// content), stored in the same dismissals map as content hashes.
pub(super) const DETECTED_DISMISSAL: &str = "detected-setup";

/// The visible notice for a remote workspace whose selected recipe
/// declares a `create` command: it cannot run headlessly here, so
/// the card offers the visible-terminal run instead of a log-only
/// warning. `Dismiss` there suppresses it for this exact content.
pub(super) fn remote_recipe_notice(
    worktree: &Path,
    config: &WorkspaceConfig,
) -> Option<SetupCardState> {
    if !crate::remote_fs::is_remote(worktree) {
        return None;
    }
    // Dismissals key exactly like the cards' (repo main checkout, or
    // the folder anchor for a task folder); either suppresses it.
    let (setup, hash) = (setup_hash(config), config_hash(config));
    let store = TrustedConfigs::load();
    let main = main_key(worktree);
    if store.is_dismissed(&main_id(&main), &setup) || store.is_dismissed(&main_id(&main), &hash) {
        return None;
    }
    if let Some(anchor) = super::super::task_folder::anchor_for_task_folder(worktree) {
        let key = folder_trust_key(&anchor);
        if store.is_dismissed(&key, &setup) || store.is_dismissed(&key, &hash) {
            return None;
        }
    }
    let recipe = selected_recipe(config)?;
    if !recipe_has_mode(config, dragent_workspace_setup::RecipeMode::Create) {
        return None;
    }
    Some(SetupCardState::RemoteRecipeNotice {
        root: worktree.to_path_buf(),
        recipe: recipe.name.clone(),
        init_steps: config.init.len(),
    })
}

/// The card for a multi-repo task folder, from its anchor's config and
/// folder approval. `root` is the task folder; approval and dismissal
/// key on the anchor. Trusted content follows the same
/// ready/failed/none init-record states as a single-repo worktree,
/// recorded against the task folder with the anchor content's hash.
pub(super) fn task_folder_card(
    worktree: &Path,
    anchor: &Path,
    config: &WorkspaceConfig,
    running: Option<&Path>,
) -> Option<SetupCardState> {
    let root = worktree.to_path_buf();
    if running == Some(worktree) {
        return Some(SetupCardState::Running { root });
    }
    let hash = config_hash(config);
    let setup = setup_hash(config);
    let trusted_store = TrustedConfigs::load();
    let trusted = folder_config_trusted(anchor, config) || policy_runs_by_default(config);
    if !trusted {
        if trusted_store.is_dismissed(&folder_trust_key(anchor), &setup)
            || trusted_store.is_dismissed(&folder_trust_key(anchor), &hash)
        {
            return None;
        }
        let mut profiles: Vec<String> = config.launch.keys().cloned().collect();
        profiles.sort();
        return Some(SetupCardState::NeedsReview {
            root,
            init_steps: config.init.len(),
            cleanup_steps: config.cleanup.len(),
            profiles,
        });
    }
    if let Some(detail) = recipe_create_failure(worktree, &config) {
        return Some(SetupCardState::Failed {
            root,
            init_steps: config.init.len(),
            detail,
        });
    }
    if let Some(notice) = remote_recipe_notice(worktree, &config) {
        return Some(notice);
    }
    if config.init.is_empty() {
        return None;
    }
    let record = dragent_workspace_setup::registry::load_init(&state_dir(), worktree);
    let ran_this = record.as_ref().is_some_and(
        |record| matches!(record.config_hash.as_deref(), Some(h) if h == hash || h == setup),
    );
    match record {
        Some(record) if ran_this && record.ok => None,
        Some(record) if ran_this => Some(SetupCardState::Failed {
            root,
            init_steps: config.init.len(),
            detail: record
                .failed_description
                .unwrap_or_else(|| first_line(&record.output_tail)),
        }),
        _ => Some(SetupCardState::ReadyToRun {
            root,
            init_steps: config.init.len(),
        }),
    }
}

/// The card for one worktree, from its config, trust and init record.
pub(crate) fn setup_card_for(worktree: &Path, running: Option<&Path>) -> Option<SetupCardState> {
    // Remote worktrees show the card too: their config is read from
    // their machine (`load_merged_at`, whose reads are cached there),
    // and Run/trust act through a visible terminal on that machine.
    // A multi-repo task folder's setup is the anchor's: card state keys
    // on the anchor's content approval, while `root` stays the task
    // folder the person is looking at.
    if let Some(manifest) = super::super::task_folder::manifest_for(worktree) {
        let anchor = PathBuf::from(&manifest.anchor_root);
        if let Some(config) = load_merged_at(&anchor) {
            if !(config.init.is_empty()
                && config.cleanup.is_empty()
                && config.environment_recipes.is_empty())
            {
                return task_folder_card(worktree, &anchor, &config, running);
            }
        }
    }
    let loaded = load_merged_at(worktree);
    let root = worktree.to_path_buf();
    let Some(config) = loaded.filter(|config| {
        !(config.init.is_empty()
            && config.cleanup.is_empty()
            && config.environment_recipes.is_empty())
    }) else {
        // No effective steps: offer a detected setup instead, unless
        // the person already dismissed the detection for this project.
        let main = main_key(worktree);
        if TrustedConfigs::load().is_dismissed(&main_id(&main), DETECTED_DISMISSAL) {
            return None;
        }
        return match detect_setup_candidate(worktree) {
            Some(candidate) => Some(SetupCardState::Detected {
                root,
                setup: candidate.setup,
                source_label: candidate.source_label,
            }),
            None => Some(SetupCardState::NotSet { root }),
        };
    };
    if running == Some(worktree) {
        return Some(SetupCardState::Running { root });
    }
    let main = main_key(worktree);
    let hash = config_hash(&config);
    let setup = setup_hash(&config);
    let mut trusted = TrustedConfigs::load();
    // Seed from whole-project trust on first encounter, then gate on
    // the exact setup hash only: project trust alone never keeps
    // edited content trusted (and a failed seed write fails closed).
    let is_trusted = seeded_trust_for(worktree, &main, &config, &mut trusted).0
        || policy_runs_by_default(&config);
    if !is_trusted {
        if trusted.is_dismissed(&main_id(&main), &setup)
            || trusted.is_dismissed(&main_id(&main), &hash)
        {
            return None;
        }
        let mut profiles: Vec<String> = config.launch.keys().cloned().collect();
        profiles.sort();
        return Some(SetupCardState::NeedsReview {
            root,
            init_steps: config.init.len(),
            cleanup_steps: config.cleanup.len(),
            profiles,
        });
    }
    if let Some(detail) = recipe_create_failure(worktree, &config) {
        return Some(SetupCardState::Failed {
            root,
            init_steps: config.init.len(),
            detail,
        });
    }
    if let Some(notice) = remote_recipe_notice(worktree, &config) {
        return Some(notice);
    }
    if config.init.is_empty() {
        return None;
    }
    let record = dragent_workspace_setup::registry::load_init(&state_dir(), worktree);
    let ran_this = record.as_ref().is_some_and(
        |record| matches!(record.config_hash.as_deref(), Some(h) if h == hash || h == setup),
    );
    match record {
        Some(record) if ran_this && record.ok => None,
        Some(record) if ran_this => Some(SetupCardState::Failed {
            root,
            init_steps: config.init.len(),
            detail: record
                .failed_description
                .unwrap_or_else(|| first_line(&record.output_tail)),
        }),
        _ => Some(SetupCardState::ReadyToRun {
            root,
            init_steps: config.init.len(),
        }),
    }
}

pub(super) fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}
