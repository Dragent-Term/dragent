//! Repository setup for Dragent workspaces: `.dragent/workspace.json`.
//!
//! A repository describes how to prepare a fresh worktree (`init`), how to
//! start its services (`launch` profiles with an optional readiness probe)
//! and how to stop them (`cleanup`), which environment names must exist and
//! which ignored local files to bring along (`copy`). The local override
//! `.dragent/workspace.local.json` merges over the shared file key by key.
//!
//! Steps run in order and stop at the first failure. Repository commands run
//! only for projects the person trusted; launched processes are recorded
//! with pid and start time, and stopping signals only the recorded process
//! whose start time still matches (pid reuse can never kill something else).
//!
//! `environments` adds per-workspace lifecycle recipes: `create` after a
//! worktree materializes and `destroy` before it is removed (plus
//! `suspend`/`resume` commands for archive/restore points when they exist),
//! run with a cleared, allowlisted environment and per-mode timeouts on the
//! background runner. Recipe bytes are part of `config_hash`, so recipes
//! share the setup content-trust gate, and failures surface as recorded
//! warnings without blocking create/delete.

pub mod config;
pub mod copy;
pub mod environments;
pub mod orchestrate;
pub mod paths;
pub mod platform;
pub mod ready;
pub mod registry;
pub mod run;

pub use config::{
    cleanup_hash, config_hash, setup_hash, valid_action_id, CopyEntry, DefaultTab, LaunchProfile,
    ProjectAction, ReadyCheck, Step, WorkspaceConfig, ACTION_ICONS, CONFIG_REL,
    DEFAULT_READY_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS, LOCAL_REL, MAX_ACTIONS, OUTPUT_TAIL_CHARS,
    TAB_COLOR_ROLES, VERSION,
};
pub use environments::{
    base_env_from, filtered_pass_env_from, has_command as recipe_has_command, load_recipe_record,
    recipe_env_from, record_recipe, run_recipe_mode, select_recipe, validate_recipes,
    visible_script as recipe_visible_script, EnvironmentRecipe, RecipeMode, RecipeOutcome,
    RecipeRecord, RecipeTimeout, BASE_ENV_NAMES,
};
pub use paths::{join_inside, resolve_worktree};
