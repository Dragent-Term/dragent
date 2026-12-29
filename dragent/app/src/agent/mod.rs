pub mod agent_share;
pub mod api;
pub use dragent_agent::approval_policy;
pub mod attachments;
pub(crate) mod file_drag;
// Moved to the shared native-free `dragent_viewer` crate.
pub use dragent_agent::checkpoint_store;
pub use dragent_viewer::agent::chat_mode;
pub mod command_intent;
pub mod context_builder;
pub mod controller;
pub mod conversation_view;
pub mod detected_input_type;
pub mod dream_consolidator;
pub use dragent_viewer::agent::edit_diff;
pub mod error_display;
pub mod events;
pub mod explore;
pub mod hooks;
pub(crate) mod host_impls;
pub mod host_verification;
pub mod input_classifier;
pub mod input_config;
pub mod local_tools;
pub(crate) mod tools_background;
pub(crate) mod tools_command;
pub(crate) mod tools_files;
pub(crate) mod tools_mcp_auth;
pub(crate) mod tools_search;
pub(crate) mod tools_shell;
pub(crate) mod tools_subagent;
// MCP client (network/process) is native-only; the wasm viewer swaps in a no-op
// stub with the same public API so `crate::agent::mcp::*` call sites compile.
#[cfg(not(target_family = "wasm"))]
pub mod mcp;
#[cfg(target_family = "wasm")]
#[path = "mcp_stub.rs"]
pub mod mcp;
/// Writes chosen MCP servers into other agents' config files (all targets:
/// the settings UI lists the agents in the web viewer too).
pub mod mcp_agent_sync;
pub mod memory_extractor;
pub mod memory_store;
pub use dragent_agent::permission_store;
pub use dragent_agent::permissions;
pub mod pipeline;
pub mod principal_coordination;
pub use dragent_agent::project as project_context;
pub mod query_log;
pub mod self_heal;
pub mod session_context;
pub use dragent_agent::session_facts;
pub use dragent_agent::session_store;
pub(crate) mod execution_launch;
#[cfg(test)]
mod execution_launch_tests;
pub(crate) mod execution_pipeline;
#[cfg(test)]
mod execution_pipeline_tests;
pub(crate) mod execution_review;
#[cfg(test)]
mod execution_review_tests;
pub(crate) mod execution_runtime;
#[cfg(test)]
mod execution_runtime_tests;
pub mod skill_discovery;
pub mod task_profile;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod terminal_helper;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod writer;
pub mod tool_output_spill;
pub mod tools;
pub mod workspace_execution;

pub use session_context::AgentSessionContextBuilder;
use std::sync::Mutex;

/// Stable catalog IDs for agent surfaces (`agent.*`).
/// English fallbacks are the current UI copy (the bundled `en` catalog).
pub mod ids {
    pub const CONVERSATION_QUESTION_PLACEHOLDER: &str = "agent.conversation.question-placeholder";
    pub const CONVERSATION_FEEDBACK_PLACEHOLDER: &str = "agent.conversation.feedback-placeholder";
    pub const ATTACH_READ_FAILED: &str = "agent.attach.read-failed";
    pub const ATTACH_IMAGE_TOO_LARGE: &str = "agent.attach.image-too-large";
    pub const ATTACH_TEXT_TOO_LARGE: &str = "agent.attach.text-too-large";
    pub const ATTACH_UNSUPPORTED: &str = "agent.attach.unsupported";
    pub const SHARE_WAITING_APPROVAL: &str = "agent.share.waiting-approval";
    pub const SHARE_WAITING_ANSWER: &str = "agent.share.waiting-answer";
    pub const SHARE_WAITING_PLAN: &str = "agent.share.waiting-plan";
    pub const LAUNCH_STALLED: &str = "agent.launch.stalled";
    pub const LAUNCH_BILLING_PARKED: &str = "agent.launch.billing-parked";
    pub const LAUNCH_NO_BILLING: &str = "agent.launch.no-billing";
    pub const LAUNCH_MODEL_UNAVAILABLE: &str = "agent.launch.model-unavailable";
    pub const LAUNCH_RETRIES_EXHAUSTED: &str = "agent.launch.retries-exhausted";
    pub const LAUNCH_NO_TOOLS: &str = "agent.launch.no-tools";
    pub const LAUNCH_LEASE_EXPIRED: &str = "agent.launch.lease-expired";
    pub const REVIEW_INVALID_FINDINGS: &str = "agent.review.invalid-findings";
    pub const REVIEW_INCOMPLETE_FINDING: &str = "agent.review.incomplete-finding";
    pub const PIPELINE_NOT_TOOL_CALL: &str = "agent.pipeline.not-tool-call";
    pub const PIPELINE_TOOL_NOT_GRANTED: &str = "agent.pipeline.tool-not-granted";
    pub const PIPELINE_NEEDS_ANSWER: &str = "agent.pipeline.needs-answer";
    pub const PIPELINE_ALWAYS_HIGH_RISK: &str = "agent.pipeline.always-high-risk";
    pub const PIPELINE_UNBOUNDED_EFFECT: &str = "agent.pipeline.unbounded-effect";
    pub const PIPELINE_TARGETS_UNVERIFIED: &str = "agent.pipeline.targets-unverified";
    pub const PIPELINE_TARGET_OUTSIDE_SCOPE: &str = "agent.pipeline.target-outside-scope";
    pub const PIPELINE_READ_OUTSIDE_ROOT: &str = "agent.pipeline.read-outside-root";
    pub const PIPELINE_WRITE_OUTSIDE_ROOT: &str = "agent.pipeline.write-outside-root";
    pub const PIPELINE_CONTRACT_APPROVAL: &str = "agent.pipeline.contract-approval";
    pub const PIPELINE_CONSENT_COMMAND: &str = "agent.pipeline.consent-command";
    pub const PIPELINE_CONSENT_TOOL: &str = "agent.pipeline.consent-tool";
    pub const PIPELINE_CONSENT_REASON_COMMAND: &str = "agent.pipeline.consent-reason-command";
    pub const PIPELINE_THINKING: &str = "agent.pipeline.thinking";
    pub const PIPELINE_RUNTIME_IDENTIFIED: &str = "agent.pipeline.runtime-identified";
    pub const PIPELINE_APPROVAL_REQUIRED: &str = "agent.pipeline.approval-required";
    pub const PIPELINE_DISPATCHED: &str = "agent.pipeline.dispatched";
    pub const PIPELINE_REJECTED: &str = "agent.pipeline.rejected";
    pub const PIPELINE_TOOL_FAILED: &str = "agent.pipeline.tool-failed";
    pub const PIPELINE_TOOL_DONE: &str = "agent.pipeline.tool-done";
    pub const PIPELINE_DURATION_SUFFIX: &str = "agent.pipeline.duration-suffix";
    pub const PIPELINE_TOOL_FALLBACK: &str = "agent.pipeline.tool-fallback";
    pub const PIPELINE_FINISHED_OUTCOME: &str = "agent.pipeline.finished-outcome";
    pub const PIPELINE_STREAM_ENDED: &str = "agent.pipeline.stream-ended";
    pub const PIPELINE_TASK_DONE: &str = "agent.pipeline.task-done";
    pub const PIPELINE_AGENT_ERROR: &str = "agent.pipeline.agent-error";
    pub const PIPELINE_NO_RUNTIME_IDENTITY: &str = "agent.pipeline.no-runtime-identity";
    pub const PIPELINE_DUPLICATE_CALL: &str = "agent.pipeline.duplicate-call";
    pub const PIPELINE_CANCELLED: &str = "agent.pipeline.cancelled";
    pub const RUNTIME_TASK_FALLBACK: &str = "agent.runtime.task-fallback";
    pub const RUNTIME_REVIEW_MISMATCH: &str = "agent.runtime.review-mismatch";
    pub const RUNTIME_REVIEW_RESTORE: &str = "agent.runtime.review-restore";
    pub const RUNTIME_REVISION_UNAVAILABLE: &str = "agent.runtime.revision-unavailable";
    pub const RUNTIME_REVISION_MISMATCH: &str = "agent.runtime.revision-mismatch";
    pub const RUNTIME_REVISION_RESTORE: &str = "agent.runtime.revision-restore";
    pub const RUNTIME_RECOVERY_NO_ATTEMPT: &str = "agent.runtime.recovery-no-attempt";
    pub const RUNTIME_RECOVERY_NO_LEASE: &str = "agent.runtime.recovery-no-lease";
    pub const RUNTIME_RECOVERY_LEASE_INACTIVE: &str = "agent.runtime.recovery-lease-inactive";
    pub const RUNTIME_RECOVERY_ERROR: &str = "agent.runtime.recovery-error";
    pub const RUNTIME_RECOVERY_CALLS_MISMATCH: &str = "agent.runtime.recovery-calls-mismatch";
    pub const RUNTIME_RECOVERY_NO_CONTRACT: &str = "agent.runtime.recovery-no-contract";
    pub const RUNTIME_RECOVERY_NO_REVIEW_SOURCE: &str = "agent.runtime.recovery-no-review-source";
    pub const RUNTIME_RECOVERY_NO_CANDIDATE: &str = "agent.runtime.recovery-no-candidate";
    pub const RUNTIME_RECOVERY_NO_ISOLATION: &str = "agent.runtime.recovery-no-isolation";
    pub const RUNTIME_RECOVERY_CHECKOUT_CHANGED: &str = "agent.runtime.recovery-checkout-changed";
    pub const RUNTIME_RECOVERY_CHECKOUT_UNAVAILABLE: &str =
        "agent.runtime.recovery-checkout-unavailable";
    pub const RUNTIME_RECOVERY_NO_START: &str = "agent.runtime.recovery-no-start";
    pub const RUNTIME_MOUNT_NO_CHECKOUT: &str = "agent.runtime.mount-no-checkout";
    pub const RUNTIME_CANCELLED_OWNER: &str = "agent.runtime.cancelled-owner";
    pub const RUNTIME_PAUSED_OWNER: &str = "agent.runtime.paused-owner";
    pub const RUNTIME_USER_REJECTED: &str = "agent.runtime.user-rejected";
    pub const RUNTIME_SESSION_GONE: &str = "agent.runtime.session-gone";
    pub const STREAM_WEB_UNAVAILABLE: &str = "agent.stream.web-unavailable";
    pub const STREAM_RUN_GONE: &str = "agent.stream.run-gone";
    pub const STREAM_CHANNEL_CLOSED: &str = "agent.stream.channel-closed";
    pub const STREAM_ACK_EXPIRED: &str = "agent.stream.ack-expired";
    pub const STREAM_ACK_ROUND: &str = "agent.stream.ack-round";
    pub const STREAM_ACK_CALL: &str = "agent.stream.ack-call";
    pub const STREAM_RESULT_NOT_CHECKPOINTED: &str = "agent.stream.result-not-checkpointed";
    pub const STREAM_RESULT_DIFFERS: &str = "agent.stream.result-differs";
    pub const STREAM_EXECUTION_INACTIVE: &str = "agent.stream.execution-inactive";
    pub const STREAM_RECOVERY_UNAVAILABLE: &str = "agent.stream.recovery-unavailable";
    pub const STREAM_RUN_CANCELLED_EARLY: &str = "agent.stream.run-cancelled-early";
    pub const STREAM_TURN_UNRESUMABLE: &str = "agent.stream.turn-unresumable";
    pub const STREAM_TURN_GONE: &str = "agent.stream.turn-gone";
    pub const STREAM_SESSION_EXPIRED: &str = "agent.stream.session-expired";
    pub const STREAM_CREDITS_EMPTY: &str = "agent.stream.credits-empty";
    pub const STREAM_SERVER_OLD_DEPLOY: &str = "agent.stream.server-old-deploy";
    pub const STREAM_SERVER_OLD_UPDATE: &str = "agent.stream.server-old-update";
    pub const GRAPHQL_SIGNIN_REQUIRED: &str = "agent.graphql.signin-required";
    pub const GRAPHQL_PARSE_FAILED: &str = "agent.graphql.parse-failed";
    pub const GRAPHQL_EMPTY_ANALYSIS: &str = "agent.graphql.empty-analysis";
    pub const GRAPHQL_REQUEST_FAILED: &str = "agent.graphql.request-failed";
    pub const SELFHEAL_ANALYSIS_FAILED: &str = "agent.selfheal.analysis-failed";
    pub const SELFHEAL_NOT_APPLICABLE: &str = "agent.selfheal.not-applicable";
    pub const SELFHEAL_ROUNDS_EXCEEDED: &str = "agent.selfheal.rounds-exceeded";
    pub const SELFHEAL_FIX_TIMED_OUT: &str = "agent.selfheal.fix-timed-out";
    pub const SELFHEAL_THREAD_GONE: &str = "agent.selfheal.thread-gone";
    pub const MCP_PLUGIN_DISABLED_ALL: &str = "agent.mcp.plugin-disabled-all";
    pub const MCP_PLUGIN_DISABLED: &str = "agent.mcp.plugin-disabled";
    pub const MCP_PLUGIN_NEEDS_APPROVAL: &str = "agent.mcp.plugin-needs-approval";
    pub const MCP_LOCK_POISONED: &str = "agent.mcp.lock-poisoned";
    pub const MCP_NOT_INITIALIZED: &str = "agent.mcp.not-initialized";
    pub const MCP_TIMEOUT: &str = "agent.mcp.timeout";
    pub const MCP_PROMPT_TIMEOUT: &str = "agent.mcp.prompt-timeout";
    pub const MCP_WEB_UNAVAILABLE: &str = "agent.mcp.web-unavailable";
    pub const SYNC_NO_HOME: &str = "agent.sync.no-home";
    pub const SKILL_NAME_LENGTH: &str = "agent.skills.name-length";
    pub const SKILL_NAME_HYPHEN: &str = "agent.skills.name-hyphen";
    pub const SKILL_NAME_CHARS: &str = "agent.skills.name-chars";
    pub const SKILL_DESC_REQUIRED: &str = "agent.skills.desc-required";
    pub const SKILL_DESC_LENGTH: &str = "agent.skills.desc-length";
    pub const SKILL_NO_FRONTMATTER: &str = "agent.skills.no-frontmatter";
    pub const SKILL_NO_FRONTMATTER_END: &str = "agent.skills.no-frontmatter-end";
    pub const SKILL_BAD_FRONTMATTER: &str = "agent.skills.bad-frontmatter";
    pub const SKILL_TOO_LARGE: &str = "agent.skills.too-large";
    pub const SKILL_READ_FAILED: &str = "agent.skills.read-failed";
    pub const SKILL_NO_FILES_NOTE: &str = "agent.skills.no-files-note";
    pub const SKILL_MORE_FILES: &str = "agent.skills.more-files";
    pub const SKILL_LIST_EMPTY: &str = "agent.skills.list-empty";
    pub const SKILL_LIST_HEADER: &str = "agent.skills.list-header";
    pub const SKILL_BODY_REQUIRED: &str = "agent.skills.body-required";
    pub const SKILL_EXISTS: &str = "agent.skills.exists";
    pub const SKILL_MKDIR_FAILED: &str = "agent.skills.mkdir-failed";
    pub const SKILL_WRITE_FAILED: &str = "agent.skills.write-failed";
    pub const SKILL_BUILTIN_LOCKED: &str = "agent.skills.builtin-locked";
    pub const SKILL_NO_HOME: &str = "agent.skills.no-home";
    pub const SKILL_TRASH_MANUAL: &str = "agent.skills.trash-manual";
    pub const SKILL_TRASH_OPEN: &str = "agent.skills.trash-open";
    pub const SKILL_TRASH_MOVE: &str = "agent.skills.trash-move";
    pub const EXPLORE_NO_FINDINGS: &str = "agent.explore.no-findings";
    pub const EXPLORE_BAD_ARGS: &str = "agent.explore.bad-args";
    pub const EXPLORE_NO_TASKS: &str = "agent.explore.no-tasks";
    pub const EXPLORE_SUMMARY: &str = "agent.explore.summary";
    pub const BG_PREVIEW_TRUNCATED: &str = "agent.tools.preview-truncated";
    pub const BG_PROCESS_KILLED: &str = "agent.tools.process-killed";
    pub const BG_SPAWN_FAILED: &str = "agent.tools.spawn-failed";
    pub const SHELL_ARGS_PARSE: &str = "agent.shell.args-parse";
    pub const SHELL_PERMISSION_DENIED: &str = "agent.shell.permission-denied";
    pub const SHELL_READ_APPROVAL: &str = "agent.shell.read-approval";
    pub const SHELL_WRITE_APPROVAL: &str = "agent.shell.write-approval";
    pub const SHELL_COMPUTER_ACTION: &str = "agent.shell.computer-action";
    pub const SHELL_WEB_SEARCH_LOCAL: &str = "agent.shell.web-search-local";
    pub const SHELL_ASK_USER: &str = "agent.shell.ask-user";
    pub const SHELL_TODOWRITE: &str = "agent.shell.todowrite";
    pub const SHELL_UNKNOWN_TOOL: &str = "agent.shell.unknown-tool";
    pub const SHELL_FETCH_URL_ARG: &str = "agent.shell.fetch-url-arg";
    pub const SHELL_FETCH_URL_SCHEME: &str = "agent.shell.fetch-url-scheme";
    pub const SHELL_FETCH_URL_CONTROL: &str = "agent.shell.fetch-url-control";
    pub const SHELL_FETCH_WASM: &str = "agent.shell.fetch-wasm";
    pub const SHELL_FETCH_HTTP: &str = "agent.shell.fetch-http";
    pub const SHELL_FETCH_FAILED: &str = "agent.shell.fetch-failed";
    pub const SHELL_FETCH_READ: &str = "agent.shell.fetch-read";
    pub const SHELL_FETCH_TOO_LARGE: &str = "agent.shell.fetch-too-large";
    pub const SHELL_FETCH_CONTENT_TYPE: &str = "agent.shell.fetch-content-type";
    pub const SHELL_FETCH_EMPTY: &str = "agent.shell.fetch-empty";
    pub const FILES_MISSING_ARG: &str = "agent.files.missing-arg";
    pub const FILES_CANNOT_OPEN: &str = "agent.files.cannot-open";
    pub const FILES_TRUNCATED: &str = "agent.files.truncated";
    pub const FILES_WRITE_GUARD: &str = "agent.files.write-guard";
    pub const FILES_MKDIR: &str = "agent.files.mkdir";
    pub const FILES_WRITTEN: &str = "agent.files.written";
    pub const FILES_CANNOT_WRITE: &str = "agent.files.cannot-write";
    pub const FILES_CANNOT_READ: &str = "agent.files.cannot-read";
    pub const FILES_CANNOT_LIST: &str = "agent.files.cannot-list";
    pub const FILES_EDIT_NOT_FOUND: &str = "agent.files.edit-not-found";
    pub const FILES_EDIT_AMBIGUOUS: &str = "agent.files.edit-ambiguous";
    pub const FILES_EDIT_APPLIED: &str = "agent.files.edit-applied";
    pub const FILES_BATCH_NO_EDITS: &str = "agent.files.batch-no-edits";
    pub const FILES_BATCH_MISSING: &str = "agent.files.batch-missing";
    pub const FILES_BATCH_NOT_FOUND: &str = "agent.files.batch-not-found";
    pub const FILES_BATCH_AMBIGUOUS: &str = "agent.files.batch-ambiguous";
    pub const FILES_BATCH_ROLLBACK: &str = "agent.files.batch-rollback";
    pub const FILES_BATCH_APPLIED: &str = "agent.files.batch-applied";
    pub const FILES_PATCH_FAILED: &str = "agent.files.patch-failed";
    pub const FILES_PATCH_EMPTY: &str = "agent.files.patch-empty";
    pub const FILES_HUNK_FAILED: &str = "agent.files.hunk-failed";
    pub const FILES_PATCH_ROLLBACK: &str = "agent.files.patch-rollback";
    pub const FILES_PATCH_APPLIED: &str = "agent.files.patch-applied";
    pub const FILES_HUNK_HEADER: &str = "agent.files.hunk-header";
    pub const FILES_HUNK_LINE: &str = "agent.files.hunk-line";
    pub const FILES_HUNK_CONTEXT: &str = "agent.files.hunk-context";
    pub const FILES_READ_MULTI_EMPTY: &str = "agent.files.read-multi-empty";
    pub const FILES_READ_INLINE_ERROR: &str = "agent.files.read-inline-error";
    pub const FILES_CREATED_DIR: &str = "agent.files.created-dir";
    pub const FILES_CANNOT_CREATE: &str = "agent.files.cannot-create";
    pub const FILES_EMPTY: &str = "agent.files.empty";
    pub const FILES_CANNOT_WALK: &str = "agent.files.cannot-walk";
    pub const FILES_MOVE_NO_SOURCE: &str = "agent.files.move-no-source";
    pub const FILES_MOVE_EXISTS: &str = "agent.files.move-exists";
    pub const FILES_MOVED: &str = "agent.files.moved";
    pub const FILES_MOVE_FAILED: &str = "agent.files.move-failed";
    pub const SEARCH_NO_FILES: &str = "agent.search.no-files";
    pub const SEARCH_CANNOT_STAT: &str = "agent.search.cannot-stat";
    pub const SEARCH_ALLOWED_DIRS: &str = "agent.search.allowed-dirs";
    pub const SEARCH_BAD_REGEX: &str = "agent.search.bad-regex";
    pub const SEARCH_NO_FILES_PATTERN: &str = "agent.search.no-files-pattern";
    pub const SEARCH_NO_MATCHES: &str = "agent.search.no-matches";
    pub const SEARCH_NO_RESULTS: &str = "agent.search.no-results";
    pub const CMD_TITLE_EMPTY: &str = "agent.command.title-empty";
    pub const CMD_BASE_EMPTY: &str = "agent.command.base-empty";
    pub const CMD_HEAD_EMPTY: &str = "agent.command.head-empty";
    pub const CMD_NO_CWD: &str = "agent.command.no-cwd";
    pub const CMD_GH_FAILED: &str = "agent.command.gh-failed";
    pub const CMD_OUTPUT_TRUNCATED: &str = "agent.command.output-truncated";
    pub const CMD_PR_CREATED: &str = "agent.command.pr-created";
    pub const CMD_PR_FAILED: &str = "agent.command.pr-failed";
    pub const CMD_VERIFY_FAILED: &str = "agent.command.verify-failed";
    pub const CMD_NO_OUTPUT_YET: &str = "agent.command.no-output-yet";
    pub const CMD_TASK_ID_REQUIRED: &str = "agent.command.task-id-required";
    pub const CMD_NO_TASK: &str = "agent.command.no-task";
    pub const CMD_STDIN_SENT: &str = "agent.command.stdin-sent";
    pub const CMD_STDIN_FAILED: &str = "agent.command.stdin-failed";
    pub const CMD_STDIN_UNAVAILABLE: &str = "agent.command.stdin-unavailable";
    pub const CMD_TASK_KILLED: &str = "agent.command.task-killed";
    pub const CMD_TASK_FINISHED: &str = "agent.command.task-finished";
    pub const CMD_UNKNOWN_ACTION: &str = "agent.command.unknown-action";
    pub const SUBAGENT_WORKER_FAILED: &str = "agent.subagent.worker-failed";
    pub const SUBAGENT_WORKER_DONE: &str = "agent.subagent.worker-done";
    pub const SUBAGENT_SKILL_TAPS_USER: &str = "agent.subagent.skill-taps-user";
    pub const SUBAGENT_SKILL_MISSING: &str = "agent.subagent.skill-missing";
    pub const SUBAGENT_BAD_LANGUAGE: &str = "agent.subagent.bad-language";
    pub const SUBAGENT_REPL_SPAWN_FAILED: &str = "agent.subagent.repl-spawn-failed";
    pub const SUBAGENT_REPL_WRITE_FAILED: &str = "agent.subagent.repl-write-failed";
    pub const SUBAGENT_REPL_FLUSH_FAILED: &str = "agent.subagent.repl-flush-failed";
    pub const SUBAGENT_REPL_TIMEOUT_LOOP: &str = "agent.subagent.repl-timeout-loop";
    pub const SUBAGENT_REPL_EXITED: &str = "agent.subagent.repl-exited";
    pub const SUBAGENT_REPL_TIMEOUT: &str = "agent.subagent.repl-timeout";
    pub const SUBAGENT_REPL_DISCONNECTED: &str = "agent.subagent.repl-disconnected";
    pub const SUBAGENT_NO_OUTPUT: &str = "agent.subagent.no-output";
    pub const SUBAGENT_REPL_LOCKED: &str = "agent.subagent.repl-locked";
    pub const SUBAGENT_SESSION_RESET: &str = "agent.subagent.session-reset";
    pub const AUTH_SLEPT: &str = "agent.auth.slept";
    pub const AUTH_BIND_FAILED: &str = "agent.auth.bind-failed";
    pub const AUTH_PORT_FAILED: &str = "agent.auth.port-failed";
    pub const AUTH_CALLBACK_FAILED: &str = "agent.auth.callback-failed";
    pub const AUTH_EXCHANGE_FAILED: &str = "agent.auth.exchange-failed";
    pub const AUTH_STORAGE_FAILED: &str = "agent.auth.storage-failed";
    pub const AUTH_SUCCESS: &str = "agent.auth.success";
    pub const AUTH_TIMEOUT: &str = "agent.auth.timeout";
    pub const AUTH_PAGE_DONE: &str = "agent.auth.page-done";
    pub const AUTH_PAGE_CLOSE: &str = "agent.auth.page-close";
    pub const AUTH_SERVER_ERROR: &str = "agent.auth.server-error";
    pub const AUTH_LISTEN_FAILED: &str = "agent.auth.listen-failed";
    pub const AUTH_NONBLOCKING: &str = "agent.auth.nonblocking";
    pub const AUTH_EXCHANGE_WASM: &str = "agent.auth.exchange-wasm";
    pub const AUTH_HTTP: &str = "agent.auth.http";
    pub const AUTH_JSON: &str = "agent.auth.json";
    pub const AUTH_NO_CONFIG: &str = "agent.auth.no-config";
    pub const AUTH_MKDIR_TOKENS: &str = "agent.auth.mkdir-tokens";
    pub const AUTH_WRITE_TOKEN: &str = "agent.auth.write-token";
    pub const MCP_SERVER_NOT_CONNECTED: &str = "agent.mcp.server-not-connected";
}

pub use api::{default_agent_api, AgentApi, AgentError};
pub use command_intent::{explicitly_requests_terminal_cwd_change, is_command_action_request};
pub use controller::{AgentBlock, AgentBlockKind, AgentController, AgentControllerEvent};
pub use detected_input_type::DetectedInputType;
pub use events::AgentEvent;
pub use input_classifier::{ClassifyContext, InputClassifier};
pub use input_config::{InputConfig, TabSessionKind};

use api::types::{AgentActionKind, AgentQueryResponse};
use query_log::{AgentQueryEntry, AgentQueryLog};

static QUERY_LOG: Mutex<Option<AgentQueryLog>> = Mutex::new(None);

fn with_query_log<F: FnOnce(&mut AgentQueryLog)>(f: F) {
    if let Ok(mut guard) = QUERY_LOG.lock() {
        let log = guard.get_or_insert_with(AgentQueryLog::new);
        f(log);
    }
}

fn action_summary(response: &AgentQueryResponse) -> String {
    response
        .actions
        .iter()
        .map(|a| match &a.kind {
            AgentActionKind::Message { .. } => "Message",
            AgentActionKind::RunCommand { .. } => "RunCommand",
            AgentActionKind::Done => "Done",
            AgentActionKind::ReadFiles { .. } => "ReadFiles",
            AgentActionKind::ListDirectory { .. } => "ListDirectory",
            AgentActionKind::Grep { .. } => "Grep",
            AgentActionKind::SearchCodebase { .. } => "SearchCodebase",
            AgentActionKind::WriteFile { .. } => "WriteFile",
            AgentActionKind::EditFile { .. } => "EditFile",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Log a completed agent response and store it in the query ring-buffer.
pub fn log_agent_response(
    query: &str,
    is_autodetected: bool,
    response: &AgentQueryResponse,
    cwd: &std::path::PathBuf,
) {
    let summary = action_summary(response);
    let truncated = tools_background::utf8_prefix(query, 200);

    log::info!(
        "[agent] query={:?} conversation_id={} actions=[{}]",
        truncated,
        response.conversation_id,
        summary,
    );

    with_query_log(|log| {
        log.push(AgentQueryEntry {
            query: query.to_string(),
            cwd: cwd.clone(),
            is_autodetected,
            conversation_id: Some(response.conversation_id),
            action_summary: Some(summary),
        });
    });
}
