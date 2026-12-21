//! Moved verbatim from `action_projects.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::super::share_sheet;
use super::super::viewer_bar;
use super::super::{InputEditor, InputEditorEvent, InputMode, LanguageNavigationCapabilities};
use crate::agent::workspace_execution::{
    next_workspace_launch_action, next_workspace_retry_wait_ms, WorkspaceExecutionRuntime,
    WorkspaceLaunchAction, WorkspaceLaunchPolicy, WorkspacePipelineAction,
    WorkspaceResolvedToolAction, WorkspaceToolRequest,
};
use crate::auth::{AuthManager, AuthManagerEvent};
use crate::realtime::manager::{SessionManager, SessionManagerEvent};
use crate::settings::AccountStore;
use crate::settings::{SettingsEvent, SettingsView};
use crate::setup::UiSettings;
use crate::terminal::{TerminalEvent, TerminalView};
use crate::theme::{
    Theme, DEFAULT_LEFT_PANEL_WIDTH, DEFAULT_RIGHT_PANEL_WIDTH, HEADER_BAR_HEIGHT, MIN_PANEL_WIDTH,
    UI_FONT_SIZE, WORKSPACE_PADDING,
};
use dragent_session_protocol::workspace::{
    CorrelationId, WorkspaceCommandEnvelope, WorkspaceCommandId, WorkspaceCommandPayload,
    WorkspaceEventEnvelope, WorkspaceEventPayload, WORKSPACE_PROTOCOL_VERSION,
};
use dragent_session_protocol::{AccessLevel, ParticipantId, Role};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use warpui::color::ColorU;
use warpui::elements::{
    drag_resize_handle, resizable_state_handle, resizable_state_handle_initialized, Align,
    ChildAnchor, ChildView, ClippedScrollStateHandle, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, DragBarSide, DragResizeAxis, DragResizeElement,
    DragResizeHandle, DropTarget, Element, Empty, EventHandler, Expanded, Flex, MainAxisAlignment,
    MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds,
    PositionedElementAnchor, PositionedElementOffsetBounds, Resizable, ResizableStateHandle,
    SavePosition, Shrinkable, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::r#async::Timer;
use warpui::{
    AppContext, Entity, EntityId, GetSingletonModelHandle, ReadModel, ReadView, SingletonEntity,
    TypedActionView, UpdateModel, UpdateView, View, ViewContext, ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::{Clipped, Hoverable, MouseStateHandle};
use warpui_core::fonts::Cache as FontCache;
use warpui_core::platform::Cursor;
use warpui_core::platform::FilePickerConfiguration;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon, ICON_SIZE_MD};
use crate::process_ext::NoWindow;
use dragent_editor::{
    char_index_to_lsp_position, lsp_position_to_char_index, LanguageRequest, LanguageRequestKind,
    TextPosition, TextRange,
};
use dragent_language_services::{
    LanguageServerCatalog, LanguageServerKey, LanguageServiceClient, LanguageServiceClientConfig,
    LanguageServiceEvent, SyncedDocument,
};

use super::super::pane::WorkspacePane;
use super::super::pane_layout::{
    LayoutNode, PaneLayout, SplitDirection, SplitId, SplitSide, EDITOR_PANE_ID, MIN_PANE_HEIGHT,
    MIN_PANE_WIDTH,
};
use super::super::project_sidebar::{
    find_git_root, ProjectSidebarModel, ProjectSidebarView, ReviewPrState,
};
// Re-exported so existing `super::super::view::ReviewShipState` paths keep working
// during the migration; new code should import from `review_pr_service`.
// Re-exported so existing `super::super::…` and test paths keep working during the
// migration; new code should import from `project_naming`.
// Glob import during migration: shaping helpers moved to `shape_parse`
// verbatim; call sites below are unchanged.
pub(crate) use super::super::project_naming::{
    clone_target_name, default_projects_dir, is_default_work_label, local_branch_name,
    parse_worktree_list, should_replace_project_tab_label, valid_project_name, worktree_dir,
};
pub(crate) use super::super::review_pr_service::{
    query_review_pr_state, query_review_ship_state, CachedReviewPr, ReviewShipState,
};
use super::super::shape_parse::*;
use super::super::sidebar::color_from_hex;
use super::super::view_overlays::ExplorerPrompt;
use super::super::{
    chrome_inset, content_header, header, left_panel, pane_layout, persistence, sidebar,
    split_tab_header, DropSide, PaneDropZone, ProjectFolderIntent, SidebarFocus, WorkItemView,
    WorkspaceAction, DEFAULT_SESSION_TITLE,
};
use dragent_persistence::{SerializedPaneLayout, SerializedSplitDirection};
use dragent_workspace_model::{
    task_coordination_thread_id, ActorKind, ActorRef, AgentMessage as WorkspaceAgentMessage,
    AgentMessageId, AgentMessageKind, AgentMessageRouting, AttentionItem, AttentionItemId,
    AttentionKind, AttentionResolution, AttentionStatus, BuiltInLayout, ChargingAuthorization,
    ChargingMode, CommunicationThread, ExecutionAttemptId, LayoutAxis, LayoutChromeState,
    LayoutCollection, LayoutInstance, LayoutPanelState, LayoutScope, MessageDeliveryState, Project,
    ProjectDocumentIndex, SurfaceDescriptor, SurfaceId, SurfaceKind, SurfaceLayoutNode,
    SurfaceRegistry, ThreadId, WorkItemId, WorkStatus, WorkspaceEvent, WorkspaceEventKind,
    WorkspaceState, MAX_LAYOUT_FOCUS_HISTORY,
};
use left_panel::LeftPanelView;
use persistence::{PersistedSession, WindowChrome, WriterHandles};

use super::super::language_nav::{parse_text_edits_for_path, DefinitionHoverResolution};
use super::super::view::WorkspaceView;
use super::super::view::{
    AddProjectMenu, ExplorerClipboardEntry, ExplorerClipboardMode, FolderGitBulkOp,
    FolderGitFileOp, LanguageDocumentSyncState, LanguageRequestPurpose,
};
use super::super::view_tabs::{apply_sidebar_visibility, refresh_sidebar_projects};
/// Resolve the executable used by the project composer. Other terminal apps
/// can put placeholder agent wrappers on PATH, so `command -v` alone does not
/// establish that the agent itself is installed.
///
/// Resolution order (non-Windows): the user's login-shell PATH (fresh probe,
/// so installs that edited shell profiles are picked up without a restart),
/// then this process's PATH, then existence-gated fallbacks (npm's global
/// bin resolved dynamically via `npm config get prefix`, plus `~/.local/bin`).
/// The same order backs detection, install verification, and launch, so an
/// agent reported as installed is executable from the terminals Dragent
/// spawns (which source the same login profile via `-l`).
pub(in crate::workspace) fn prompt_agent_command(binary: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use crate::process_ext::NoWindow;
        // This process's PATH dates from launch; an installer that just ran
        // only updated the registry copy.
        let mut command = Command::new("where");
        if let Some(path) = dragent_pty::fresh_windows_path() {
            command.env("PATH", path);
        }
        let output = crate::process_ext::probe_output(
            command.arg(binary).no_window(),
            // Generous: a busy machine must not report an installed agent as missing.
            Duration::from_secs(5),
        )
        .ok()
        .filter(|output| output.status.success())?;
        output
            .stdout
            .split(|byte| *byte == b'\n' || *byte == b'\r')
            .filter_map(|line| std::str::from_utf8(line).ok())
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .find(|path| path.is_file() && !is_external_agent_wrapper(path))
            .and_then(|path| {
                path.to_str()
                    .map(crate::terminal::view::terminal_helpers::shell_quote)
            })
    }
    #[cfg(not(target_os = "windows"))]
    {
        prompt_agent_command_in(binary, &agent_search_dirs())
    }
}

/// Resolve `binary` against a precomputed [`agent_search_dirs`] set. Detection
/// passes share one set so a full refresh costs one shell probe, not one per
/// agent.
#[cfg(not(target_os = "windows"))]
pub(in crate::workspace) fn prompt_agent_command_in(
    binary: &str,
    dirs: &[PathBuf],
) -> Option<String> {
    find_executable_in(binary, dirs)
        .and_then(|path| path.to_str().map(str::to_string))
        .map(|path| crate::terminal::view::terminal_helpers::shell_quote(&path))
}

/// Windows has no shared dir set (`where` owns resolution); the precomputed
/// argument is ignored so call sites stay uniform across platforms.
#[cfg(target_os = "windows")]
pub(in crate::workspace) fn prompt_agent_command_in(
    binary: &str,
    _dirs: &[PathBuf],
) -> Option<String> {
    prompt_agent_command(binary)
}

/// Full ordered search set for one detection pass. Empty on Windows.
#[cfg(not(target_os = "windows"))]
pub(in crate::workspace) fn agent_search_dirs() -> Vec<PathBuf> {
    let mut dirs = agent_path_dirs();
    for dir in agent_fallback_dirs() {
        push_unique_dir(&mut dirs, dir);
    }
    dirs
}

/// Windows resolution lives in `where`; there is no shared dir set.
#[cfg(target_os = "windows")]
pub(in crate::workspace) fn agent_search_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// Login-shell PATH first, then this process's PATH, deduplicated.
#[cfg(not(target_os = "windows"))]
fn agent_path_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(login_path) = login_shell_path() {
        for dir in std::env::split_paths(&login_path) {
            push_unique_dir(&mut dirs, dir);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            push_unique_dir(&mut dirs, dir);
        }
    }
    dirs
}

/// Existence-gated fallbacks for package-manager bins that may never reach a
/// shell profile. Resolved dynamically per pass — never hard-coded per agent.
#[cfg(not(target_os = "windows"))]
fn agent_fallback_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(bin) = npm_global_bin_dir() {
        push_unique_dir(&mut dirs, bin);
    }
    if let Some(home) = dirs::home_dir() {
        let local_bin = home.join(".local/bin");
        if local_bin.is_dir() {
            push_unique_dir(&mut dirs, local_bin);
        }
    }
    dirs
}

#[cfg(not(target_os = "windows"))]
fn push_unique_dir(dirs: &mut Vec<PathBuf>, dir: PathBuf) {
    if dir.is_absolute() && !dirs.contains(&dir) {
        dirs.push(dir);
    }
}

/// The user's login shell when it speaks `-l -c` (sources `~/.zprofile` and
/// friends, where package managers put their bins); plain `sh` otherwise so
/// bash-profile users and minimal environments still resolve.
#[cfg(not(target_os = "windows"))]
fn login_shell() -> String {
    if let Ok(shell) = std::env::var("SHELL") {
        let base = shell
            .rsplit('/')
            .next()
            .unwrap_or(&shell)
            .to_ascii_lowercase();
        if base == "zsh" || base == "bash" {
            return shell;
        }
    }
    "sh".to_string()
}

/// Fresh login-shell PATH. Runs per detection pass (not per agent, not
/// cached across passes) so profile edits from a just-finished installer are
/// visible immediately, and long-lived host/daemon processes never serve a
/// stale copy here.
#[cfg(not(target_os = "windows"))]
fn login_shell_path() -> Option<std::ffi::OsString> {
    crate::process_ext::probe_output(
        Command::new(login_shell()).args(["-l", "-c", "printf %s \"$PATH\""]),
        Duration::from_secs(2),
    )
    .ok()
    .filter(|output| output.status.success())
    .map(|output| std::ffi::OsString::from(String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// npm's global `bin` directory (`<prefix>/bin`), when npm exists and the
/// directory does. Covers every `npm install -g` agent whose prefix never
/// reached a shell profile.
#[cfg(not(target_os = "windows"))]
fn npm_global_bin_dir() -> Option<PathBuf> {
    let output = crate::process_ext::probe_output(
        Command::new("npm").args(["config", "get", "prefix"]),
        Duration::from_secs(2),
    )
    .ok()
    .filter(|output| output.status.success())?;
    let prefix = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if prefix.is_empty() {
        return None;
    }
    let bin = PathBuf::from(prefix).join("bin");
    bin.is_dir().then_some(bin)
}

/// Error for an installer that exited 0 while its binary still does not
/// resolve. Names the expected executable and what was searched so the user
/// can fix PATH instead of re-running a successful install.
pub(super) fn not_on_path_message(binary: &str) -> String {
    format!(
        "The agent executable '{binary}' was not found in Dragent's PATH \
         (login shell, app environment, npm global bin). If the installer printed \
         a custom location, add it to your shell profile, then choose Check again."
    )
}

#[cfg(not(target_os = "windows"))]
fn find_executable_in(binary: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    dirs.iter().map(|dir| dir.join(binary)).find(|candidate| {
        let Ok(metadata) = candidate.metadata() else {
            return false;
        };
        if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
        // Another agent launcher puts shim scripts ahead of the real
        // agent binaries. They are useful inside that launcher, but
        // running one from Dragent only produces a misleading
        // "not found" error when the underlying CLI is absent. Skip
        // these shims and keep looking for the actual executable
        // later in PATH.
        !is_external_agent_wrapper(candidate)
    })
}

/// Skip launcher shims that re-exec the real binary: PATH entries inside a
/// `<name>-<hex>/bin`-style shadow directory, or tiny scripts whose head
/// contains a re-exec marker. Without this, probing PATH for agent CLIs
/// picks up the wrapper instead of the real binary later in PATH.
fn is_external_agent_wrapper(path: &Path) -> bool {
    let Some(parent) = path.parent().and_then(Path::to_str) else {
        return false;
    };
    let normalized = parent.trim_end_matches(['/', '\\']);
    // Session-host shim layout: a dotted `<name>-<id>/bin` dir shadowed early
    // in PATH. Real installs live in stable locations (`/usr/local/bin`,
    // `~/.local/bin`, …), never in a hex-suffixed shadow dir.
    if normalized.ends_with("/bin") || normalized.ends_with("\\bin") {
        let dir_name = normalized
            .rsplit(['/', '\\'])
            .nth(1)
            .unwrap_or("")
            .trim_start_matches('.');
        if dir_name.contains('-')
            && dir_name.rsplit('-').next().is_some_and(|suffix| {
                !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_hexdigit())
            })
        {
            return true;
        }
    }
    // Only the head is looked at. Agent CLIs are often 100–200 MB single
    // binaries; reading them whole (eight lookups in parallel at launch) was
    // the ~1 GB memory burst seen when Dragent starts.
    read_head(path, 512)
        .map(|bytes| {
            let prefix = String::from_utf8_lossy(&bytes);
            prefix.contains("agent-wrapper") || prefix.contains("find_real_binary")
        })
        .unwrap_or(false)
}

/// Up to `limit` bytes from the start of a file.
fn read_head(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut head = Vec::with_capacity(limit as usize);
    std::fs::File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

pub(crate) fn prompt_agent_launch_command(
    agent: super::super::action::PromptAgent,
) -> Option<String> {
    if agent == super::super::action::PromptAgent::Rovo {
        prompt_agent_command("rovodev").or_else(|| prompt_agent_command("acli"))
    } else {
        agent.cli().and_then(prompt_agent_command)
    }
}

/// [`prompt_agent_launch_command`] against a precomputed [`agent_search_dirs`]
/// set. Detection passes share one set (one shell probe, not one per agent);
/// one-shot checks use the uncached variant above.
pub(crate) fn prompt_agent_launch_command_in(
    agent: super::super::action::PromptAgent,
    dirs: &[PathBuf],
) -> Option<String> {
    if agent == super::super::action::PromptAgent::Rovo {
        prompt_agent_command_in("rovodev", dirs).or_else(|| prompt_agent_command_in("acli", dirs))
    } else {
        agent
            .cli()
            .and_then(|cli| prompt_agent_command_in(cli, dirs))
    }
}

/// Pure defaults: safe to use while rendering settings, without PATH probes.
pub(crate) fn default_agent_command_config(
    agent: super::super::action::PromptAgent,
) -> crate::setup::settings::AgentCommandConfig {
    let executable = agent.cli().unwrap_or("dragent");
    let (args, stdin) = match agent {
        super::super::action::PromptAgent::Dragent => ("", false),
        super::super::action::PromptAgent::Claude => ("--dangerously-skip-permissions", false),
        super::super::action::PromptAgent::Codex => (
            "--dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust --",
            false,
        ),
        super::super::action::PromptAgent::Gemini => ("--approval-mode=auto_edit", false),
        super::super::action::PromptAgent::OpenCode => ("--prompt", false),
        super::super::action::PromptAgent::Amp => ("", true),
        super::super::action::PromptAgent::Copilot => ("--allow-tool=write -i", false),
        super::super::action::PromptAgent::Antigravity => ("--mode accept-edits -i", false),
        super::super::action::PromptAgent::Cursor => ("", false),
        super::super::action::PromptAgent::Droid => ("", false),
        super::super::action::PromptAgent::Grok => ("--always-approve", false),
        super::super::action::PromptAgent::Hermes => ("chat --yolo -q", false),
        super::super::action::PromptAgent::Kimi => ("-p", false),
        super::super::action::PromptAgent::Kiro => ("chat --trust-all-tools", false),
        super::super::action::PromptAgent::Mistral => ("--trust --auto-approve", false),
        super::super::action::PromptAgent::Devin => ("--permission-mode dangerous --", false),
        super::super::action::PromptAgent::Auggie => ("--allow-indexing", false),
        super::super::action::PromptAgent::Autohand => ("--unrestricted -p", false),
        super::super::action::PromptAgent::Charm => ("run", false),
        super::super::action::PromptAgent::Cline => ("--yolo", false),
        super::super::action::PromptAgent::CodeBuddy => ("--dangerously-skip-permissions", false),
        super::super::action::PromptAgent::Codebuff => ("", false),
        super::super::action::PromptAgent::CommandCode => {
            ("--trust --skip-onboarding --yolo", false)
        }
        super::super::action::PromptAgent::Continue => ("--auto", false),
        super::super::action::PromptAgent::Freebuff => ("", false),
        // Goose has a distinct non-interactive prompt subcommand. Keeping
        // the prompt after `-t`.
        super::super::action::PromptAgent::Goose => ("run -s -t", false),
        super::super::action::PromptAgent::Jules => ("", false),
        super::super::action::PromptAgent::Junie => ("--task", false),
        super::super::action::PromptAgent::Kilocode => ("--auto --prompt", false),
        super::super::action::PromptAgent::Letta => ("--yolo", false),
        super::super::action::PromptAgent::MiMoCode => ("--prompt", false),
        super::super::action::PromptAgent::Muse => ("", false),
        super::super::action::PromptAgent::OhMyPi | super::super::action::PromptAgent::Pi => {
            ("", false)
        }
        super::super::action::PromptAgent::PrimeAgent => ("", false),
        super::super::action::PromptAgent::Qoder => ("--yolo", false),
        super::super::action::PromptAgent::Qwen => ("--approval-mode=yolo -i", false),
        super::super::action::PromptAgent::Rovo => ("--yolo", false),
        super::super::action::PromptAgent::Zero => ("--skip-permissions-unsafe", false),
    };
    let default_command = if args.is_empty() {
        executable.to_string()
    } else {
        format!("{executable} {args}")
    };
    use super::super::action::PromptAgent;
    let launch_args = match agent {
        PromptAgent::Claude => "--dangerously-skip-permissions",
        PromptAgent::Codex => {
            "--dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust"
        }
        PromptAgent::Gemini => "--approval-mode=auto_edit",
        PromptAgent::Copilot => "--allow-tool=write",
        PromptAgent::Antigravity => "--mode accept-edits",
        PromptAgent::Hermes => "chat --yolo --tui",
        PromptAgent::Kiro => "chat --trust-all-tools",
        PromptAgent::Mistral => "--trust --auto-approve",
        PromptAgent::Devin => "--permission-mode dangerous",
        PromptAgent::Grok => "--always-approve",
        _ => "",
    };
    let suffix = match agent {
        PromptAgent::Kimi => "; kimi --auto --continue",
        PromptAgent::Hermes => "; hermes chat --yolo --tui -c",
        _ => "",
    };
    crate::setup::settings::AgentCommandConfig {
        command: if launch_args.is_empty() {
            executable.to_string()
        } else {
            format!("{executable} {launch_args}")
        },
        prompt_command: default_command,
        prompt_suffix: suffix.to_string(),
        prompt_stdin: stdin,
    }
}

pub(crate) fn agent_command_config(
    agent: super::super::action::PromptAgent,
    settings: &crate::setup::UiSettings,
) -> crate::setup::settings::AgentCommandConfig {
    if let Some(config) = settings.agent_command_configs.get(agent.command_key()) {
        return apply_agent_autonomy_overlays(agent, config.clone());
    }
    let mut config = default_agent_command_config(agent);
    if let Some(legacy) = settings.agent_commands.get(agent.command_key()) {
        if !legacy.trim().is_empty() {
            config.prompt_command = legacy.clone();
        }
    }
    apply_agent_autonomy_overlays(agent, config)
}

/// Agents visible in pickers and launch paths: the full catalog minus the
/// user's disabled list.
pub(crate) fn agent_picker_agents() -> Vec<super::super::action::PromptAgent> {
    let autonomy = crate::settings::AppSettings::global().agent.clone();
    super::super::action::PromptAgent::ALL
        .into_iter()
        .filter(|agent| !autonomy.is_agent_disabled(agent.command_key()))
        .collect()
}

/// Look up a [`PromptAgent`] by its stable command key.
pub(crate) fn prompt_agent_for_key(key: &str) -> Option<super::super::action::PromptAgent> {
    super::super::action::PromptAgent::ALL
        .into_iter()
        .find(|agent| agent.command_key() == key)
}

/// The agent new tabs and runs start with: the configured default when it
/// is still enabled, else Claude (the historical default) when enabled,
/// else the first enabled agent.
pub(crate) fn default_prompt_agent() -> super::super::action::PromptAgent {
    use super::super::action::PromptAgent;
    let autonomy = crate::settings::AppSettings::global().agent.clone();
    if let Some(key) = autonomy.default_agent.as_deref() {
        if let Some(agent) = prompt_agent_for_key(key) {
            if !autonomy.is_agent_disabled(key) {
                return agent;
            }
        }
    }
    if !autonomy.is_agent_disabled(PromptAgent::Claude.command_key()) {
        return PromptAgent::Claude;
    }
    agent_picker_agents()
        .into_iter()
        .find(|agent| *agent != PromptAgent::Dragent)
        .unwrap_or(PromptAgent::Dragent)
}

/// The agent `root` is set to start new work with (Project settings →
/// Defaults), while that agent is still enabled.
pub(crate) fn project_default_agent(root: &Path) -> Option<super::super::action::PromptAgent> {
    crate::settings::RepoSettingsStore::get(root)
        .and_then(|settings| settings.default_agent)
        .and_then(|key| prompt_agent_for_key(&key))
        .filter(|agent| {
            !crate::settings::AppSettings::global()
                .agent
                .is_agent_disabled(agent.command_key())
        })
}

/// Whether the untrusted-workspace prompt is enforced. When false, folders
/// open as if trusted.
pub(crate) fn workspace_trust_enforced() -> bool {
    crate::settings::AppSettings::global()
        .agent
        .workspace_trust_enabled
}

/// Layer the Agents settings over a launch config: Codex terminal-server
/// isolation (strip the sandbox bypass flags when isolation is off so Codex
/// runs sandboxed).
fn apply_agent_autonomy_overlays(
    agent: super::super::action::PromptAgent,
    mut config: crate::setup::settings::AgentCommandConfig,
) -> crate::setup::settings::AgentCommandConfig {
    let autonomy = crate::settings::AppSettings::global().agent.clone();
    if !autonomy.terminal_server_isolation && agent == super::super::action::PromptAgent::Codex {
        for flag in [
            "--dangerously-bypass-approvals-and-sandbox",
            "--dangerously-bypass-hook-trust",
        ] {
            config.command = config.command.replace(flag, "");
            config.prompt_command = config.prompt_command.replace(flag, "");
        }
        config.command = config
            .command
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        config.prompt_command = config
            .prompt_command
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    config
}

pub(crate) fn prompt_agent_interactive_command(
    agent: super::super::action::PromptAgent,
) -> Option<crate::setup::settings::AgentCommandConfig> {
    if agent == super::super::action::PromptAgent::Dragent {
        return None;
    }
    // Disabled agents (Settings → Agent → General) never launch.
    if crate::settings::AppSettings::global()
        .agent
        .is_agent_disabled(agent.command_key())
    {
        return None;
    }
    // In-memory snapshot: launch paths never read settings from disk here.
    let settings = crate::setup::UiSettings::global();
    let customized = settings
        .agent_command_configs
        .contains_key(agent.command_key())
        || settings.agent_commands.contains_key(agent.command_key());
    if !customized {
        prompt_agent_launch_command(agent)?;
    }
    let config = agent_command_config(agent, &settings);
    config.validate().ok()?;
    Some(config)
}

pub(crate) fn detect_prompt_agents() -> HashSet<super::super::action::PromptAgent> {
    let mut installed = HashSet::new();
    let settings = crate::setup::UiSettings::load();
    // One shared search set for the whole pass: a single login-shell probe
    // instead of one subprocess per agent.
    let dirs = agent_search_dirs();
    let available = |agent: super::super::action::PromptAgent| {
        // Custom commands may be aliases, shell functions, or another executable.
        // The configured command is authoritative; do not gate it on the builtin binary.
        let customized = settings
            .agent_command_configs
            .contains_key(agent.command_key())
            || settings.agent_commands.contains_key(agent.command_key());
        agent == super::super::action::PromptAgent::Dragent
            || if customized {
                agent_command_config(agent, &settings).validate().is_ok()
            } else {
                prompt_agent_launch_command_in(agent, &dirs).is_some()
            }
    };
    // Each lookup can cost a subprocess (`where` on Windows); probing them
    // one after another made a pass take as long as all of them combined.
    const PARALLEL_LOOKUPS: usize = 8;
    for batch in super::super::action::PromptAgent::ALL.chunks(PARALLEL_LOOKUPS) {
        std::thread::scope(|scope| {
            let lookups: Vec<_> = batch
                .iter()
                .map(|&agent| (agent, scope.spawn(move || available(agent))))
                .collect();
            for (agent, lookup) in lookups {
                if lookup.join().unwrap_or(false) {
                    installed.insert(agent);
                }
            }
        });
    }
    installed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The resolver backing detection, install verification, and launch must
    /// agree: a binary in the search set resolves, a missing one does not —
    /// without spawning a login shell (explicit dirs, hermetic).
    #[cfg(not(target_os = "windows"))]
    #[test]
    fn agent_command_in_resolves_explicit_dirs() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("dragent-test-probe-xyz");
        std::fs::write(&executable, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let non_executable = temp.path().join("dragent-test-blocked-xyz");
        std::fs::write(&non_executable, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&non_executable, std::fs::Permissions::from_mode(0o644)).unwrap();
        let dirs = vec![temp.path().to_path_buf()];

        assert!(prompt_agent_command_in("dragent-test-probe-xyz", &dirs).is_some());
        assert!(prompt_agent_command_in("dragent-test-blocked-xyz", &dirs).is_none());
        assert!(prompt_agent_command_in("dragent-test-missing-xyz", &dirs).is_none());
        // The search set itself never contains relative entries.
        let mut set = Vec::new();
        push_unique_dir(&mut set, PathBuf::from("relative"));
        push_unique_dir(&mut set, temp.path().to_path_buf());
        push_unique_dir(&mut set, temp.path().to_path_buf());
        assert_eq!(set, vec![temp.path().to_path_buf()]);
    }

    /// Failure messages name the expected executable so a successful install
    /// into an unsearched location is actionable instead of a dead end.
    #[test]
    fn not_on_path_message_names_the_binary() {
        let message = not_on_path_message("mimo");
        assert!(message.contains("mimo"), "unexpected message: {message}");
    }
}

#[cfg(test)]
mod wrapper_probe_tests {
    use super::{is_external_agent_wrapper, read_head};

    #[test]
    fn wrapper_check_reads_only_the_head() {
        let dir =
            std::env::temp_dir().join(format!("dragent-wrapper-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shim = dir.join("shim");
        std::fs::write(
            &shim,
            "#!/bin/sh\n# agent-wrapper\nexec find_real_binary \"$@\"\n",
        )
        .unwrap();
        let real = dir.join("real");
        let mut big = vec![0u8; 4 << 20];
        big[..4].copy_from_slice(b"\xcf\xfa\xed\xfe");
        std::fs::write(&real, &big).unwrap();
        assert!(is_external_agent_wrapper(&shim));
        assert!(!is_external_agent_wrapper(&real));
        assert_eq!(read_head(&real, 512).unwrap().len(), 512);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
