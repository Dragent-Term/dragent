//! Workspace project flows actions.
//!
//! Handles the corresponding WorkspaceAction variants. Called from the
//! dispatcher (view_actions); bodies moved verbatim.
//!
//! Implementation is split into sibling modules under
//! `action_projects/` (dispatch, dispatch_prompt, dispatch_worktree,
//! agent_commands, prompt_agents, prompt_voice) to keep every file
//! under the size limit; this file re-exports their public surface.

mod agent_commands;
mod dispatch;
mod dispatch_prompt;
mod dispatch_worktree;
mod prompt_agents;
mod prompt_voice;

pub(crate) use agent_commands::{
    agent_command_config, default_agent_command_config, default_prompt_agent, detect_prompt_agents,
    project_default_agent, prompt_agent_interactive_command, prompt_agent_launch_command,
    workspace_trust_enforced,
};
pub(super) use agent_commands::{agent_search_dirs, prompt_agent_command_in, prompt_agent_for_key};

// Re-exported so existing `super::view::ReviewShipState` paths keep working
// during the migration; new code should import from `review_pr_service`.
// Re-exported so existing `super::…` and test paths keep working during the
// migration; new code should import from `project_naming`.
// Glob import during migration: shaping helpers moved to `shape_parse`
// verbatim; call sites below are unchanged.
pub(crate) use super::project_naming::{
    clone_target_name, default_projects_dir, is_default_work_label, local_branch_name,
    parse_worktree_list, should_replace_project_tab_label, valid_project_name, worktree_dir,
};
pub(crate) use super::review_pr_service::{
    query_review_pr_state, query_review_ship_state, CachedReviewPr, ReviewShipState,
};

enum PromptStartFailure {
    AgentUnavailable,
    Other(String),
}

impl From<String> for PromptStartFailure {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}
