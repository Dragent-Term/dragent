use std::path::PathBuf;

use dragent_workspace_model::{
    AcceptanceCriterionId, ArtifactId, AttentionItemId, BuiltInLayout, DecisionId,
    ExecutionAttemptId, ExecutionReviewResolution, PlanTaskId, RequirementId, WorkContractId,
    WorkItemId,
};
use warpui::color::ColorU;

use super::action_enums::*;
use super::sidebar::SidebarViewMode;

pub use super::action_enums::{
    CreationRepoAction, DropSide, LanguageNavigationKind, LinkAccess, PaneDropZone,
    ProjectFolderIntent, PromptAgent, PromptMenu, PromptWorktree, PublishAction, ShapePlanTaskMove,
    ShapeRecordEditTarget, ShareDropdown, WorkItemView, WorkspaceAgentTabId,
};

#[derive(Debug, Clone)]
pub enum WorkspaceAction {
    OpenPullRequests,
    /// Open the pull requests page on the review at `url`.
    OpenPullRequest {
        url: String,
    },
    ClosePullRequests,
    ToggleLayoutMenu,
    CloseLayoutMenu,
    SelectWorkspaceLayout(BuiltInLayout),
    CloseWorkItemTab,
    SelectWorkspaceAgentTab(WorkspaceAgentTabId),
    CloseWorkspaceAgentTab(WorkspaceAgentTabId),
    SelectWorkItemView(WorkItemView),
    /// Accept the shaped plan, move the work item to ReadyToExecute, and hand
    /// scheduler-eligible work to its configured execution authority.
    ApprovePlanAndCoordinate,
    ResolveWorkspaceAttention {
        attention_item_id: AttentionItemId,
        approve: bool,
    },
    /// Resolve attention with the human's own words (decision answers,
    /// failure next-steps). Empty responses fall back to the canned resolve
    /// path. Permission items never take this path: only Approved/Rejected
    /// unpark a tool call.
    ResolveWorkspaceAttentionWithResponse {
        attention_item_id: AttentionItemId,
        approve: bool,
        response: String,
    },
    /// Approve this tool call and auto-approve future consent requests for
    /// the same tool within this work item (session standing approval; each
    /// auto-approval still emits a canonical ResolveAttention event).
    AlwaysAllowWorkspaceTool {
        attention_item_id: AttentionItemId,
    },
    ToggleWorkspaceAttentionBell,
    /// Notify-only: a terminal pane's confirm state changed. Dirties the
    /// workspace view so the window-level confirm mirror renders in the
    /// same frame (view dirtiness is per-view; the terminal's own notify
    /// would otherwise leave the mirror a cycle behind the click).
    TerminalConfirmChanged,
    /// Pin a dropdown detail card (None returns to the request list).
    SelectWorkspaceAttentionItem {
        attention_item_id: Option<AttentionItemId>,
    },
    /// Switch to the item's work item and open its Coordinate screen.
    RouteToWorkspaceAttention {
        attention_item_id: AttentionItemId,
    },
    RestoreWorkspaceCheckpoint {
        attempt_id: ExecutionAttemptId,
    },
    ResolveWorkspaceExecutionReview {
        attempt_id: ExecutionAttemptId,
        resolution: ExecutionReviewResolution,
    },
    /// Open the inspectable runtime agent tab for one execution attempt.
    /// Read-only navigation: selects stable identities (task and attempt)
    /// and presents the Agent view. Never starts, pauses, or otherwise
    /// alters execution.
    OpenWorkspaceAgentTimeline {
        task_id: Option<PlanTaskId>,
        attempt_id: Option<ExecutionAttemptId>,
    },
    /// Expand or collapse the agent timeline to its full durable history.
    /// Presentation state only; canonical history is unaffected.
    ToggleWorkspaceAgentTimelineExpanded,
    /// Record an explicit, attributable human waiver for one approved
    /// acceptance criterion.
    WaiveWorkspaceCriterion {
        acceptance_criterion_id: AcceptanceCriterionId,
    },
    /// Cancel the active Coordinate attempt through workspace authority.
    CancelWorkspaceExecution,
    /// Pause an active attempt or resume a canonically paused work item.
    ToggleWorkspaceExecutionPause,
    /// Work Item Flow step 3: the user confirmed requirements AND clicked
    /// Approve Shape. Marks the work item approved and starts the shaping
    /// turn that creates the shape. Without this, turns stay in Gather mode
    /// and can never emit proposal JSON.
    ApproveShape,
    /// Back out of an armed ("Confirm remove") deletion without removing
    /// anything. Shown next to the confirm button while a remove is armed.
    CancelRemoveConfirm,
    /// Dismiss the coordination error card. Clears view-local error state
    /// only — canonical work, plan, and team state are untouched, so the next
    /// Start Coordination re-validates from scratch.
    DismissCoordinationError,
    /// Persist the current Shape composer body on the active work-item thread.
    SubmitShapeMessage,
    /// Stop the in-flight Principal turn. Bumps the request epoch so late
    /// background events are ignored — same Stop affordance as the terminal
    /// agent's send/stop button.
    StopPrincipalTurn,
    /// Toggle the Principal composer model picker (global model, same source
    /// as the terminal agent input — NOT the per-role route picker).
    ToggleShapeModelMenu,
    /// Copy a Principal conversation message to the clipboard (same copy
    /// affordance as the terminal agent's user/agent blocks).
    CopyShapeMessageText {
        text: String,
    },
    /// Select the global agent model for future Principal turns — same
    /// persistence path as the terminal agent's SetAgentModel.
    SelectShapeModel {
        model_id: String,
        effort: String,
    },
    /// Add/remove the same file context supported by the standard agent
    /// composer, but keep it scoped to the active Principal conversation.
    OpenShapeAttachmentPicker,
    AttachShapeFiles {
        paths: Vec<PathBuf>,
    },
    RemoveShapeAttachment {
        index: usize,
    },
    /// Start or stop dictation into the Principal conversation composer.
    ToggleShapeVoiceInput,
    /// Focus the Shape conversation with a natural-language custom-role draft.
    BeginDescribeRole,
    SelectProposedRole {
        work_contract_id: WorkContractId,
    },
    ToggleShapeRoleModelPicker {
        work_contract_id: WorkContractId,
    },
    SelectShapeRoleModel {
        work_contract_id: WorkContractId,
        model_route: Option<String>,
    },
    CloseProposedRole,
    ApproveProposedRole {
        work_contract_id: WorkContractId,
    },
    StartShapeRecordEdit {
        target: ShapeRecordEditTarget,
    },
    MoveShapePlanTask {
        task_id: PlanTaskId,
        direction: ShapePlanTaskMove,
    },
    RemoveShapePlanTask {
        task_id: PlanTaskId,
    },
    RemoveShapeRecord {
        target: ShapeRecordEditTarget,
    },
    SaveShapeRecordEdit,
    CancelShapeRecordEdit,
    /// Choose a project directory and open its work-item development surface.
    OpenFolder,
    ShowProjectClone,
    ShowProjectSsh,
    ShowMachines,
    Remote(super::remote_project::RemoteAction),
    AddProject(super::add_project::AddProjectAction),
    WorkspaceMove(super::workspace_move::WorkspaceMoveAction),
    ConnectSshDestination {
        destination: super::ssh::SshDestination,
    },
    CloseProjectStartForm,
    SubmitProjectStartForm,
    ConnectGitHub,
    CloseReviewMenu,
    /// Create a pull request for the active work (interactive `gh` terminal).
    CreatePullRequest,
    /// Push the active branch (interactive terminal; sets upstream when
    /// the branch has none).
    PushBranch,
    /// Stage (or unstage, toggling on the live index) a file when no
    /// terminal owns the git state (folder-only workspace).
    StageGitFile {
        rel_path: String,
    },
    /// Discard a file's changes when no terminal owns the git state.
    /// First click arms a two-click confirm in the panel; second executes.
    DiscardGitFile {
        rel_path: String,
    },
    /// Stage everything when no terminal owns the git state.
    StageAllGitFiles,
    /// Unstage everything when no terminal owns the git state.
    UnstageAllGitFiles,
    /// Discard all changes without a terminal (two-click arm in the panel).
    /// `staged_only` restores staged files; otherwise every tracked file.
    DiscardAllGitFiles {
        staged_only: bool,
    },
    /// Re-run the Review tab PR fetch immediately.
    RefreshReviewPr,
    OpenRecentProject {
        root: PathBuf,
    },
    /// Sidebar add-project menu: pick a parent folder, create a fresh
    /// "Untitled project" directory inside it, and open it.
    CreateNewProject,
    /// Sidebar add-project popover (window overlay, like the new-tab picker).
    ToggleAddProjectMenu,
    CloseAddProjectMenu,
    ShowAddProjectCloneForm,
    /// Submit the popover clone form (reads the clone URL editor).
    SubmitAddProjectClone,
    /// Centered create-project modal (name + location + git init).
    OpenCreateProject,
    CloseCreateProject,
    BrowseCreateProjectLocation,
    CreateProjectLocationSelected {
        location: PathBuf,
    },
    SubmitCreateProject,
    /// Centered new-worktree modal: branch prompt prefilled with the local
    /// branch, checked out as a subfolder under the managed worktrees root.
    ShowNewWorktreeForm,
    RenameWorktreeBranch {
        root: PathBuf,
        branch: String,
    },
    RefreshWorktreeDetails {
        root: PathBuf,
    },
    CloseNewWorktree,
    SubmitNewWorktree,
    /// Folder picked for opening is not a git checkout: initialize it and
    /// continue the open, or dismiss and stay on the start surface.
    ConfirmGitInit,
    DismissGitInit,
    /// Prompt-first project screen menus and submit.
    OpenPromptMenu {
        menu: PromptMenu,
    },
    /// The same menu, opened from the creation screen's Environment card:
    /// it anchors to that card's row, not to the input chip, while both
    /// read and write the same selection state.
    OpenEnvironmentPromptMenu {
        menu: PromptMenu,
    },
    ClosePromptMenus,
    ClearPromptAgentSearch,
    SelectPromptAgent {
        agent: PromptAgent,
    },
    /// The prompt goes to a team: the chosen agent leads it.
    TogglePromptTeam,
    SetPromptLeadModel {
        model: Option<String>,
    },
    BrowsePromptModelTab {
        tab: crate::teams::models::ModelTab,
    },
    PickPromptAgentModel {
        agent: PromptAgent,
        model: Option<String>,
    },
    /// Permission level the creation prompt launches its agent with
    /// (`None` keeps the launch config's own flags — full access).
    SetPromptAccess {
        access: Option<crate::terminal::view::agent_launch_choices::Access>,
    },
    SetPromptModeChat {
        chat: bool,
    },
    /// Account the creation prompt launches with (system login unless
    /// a saved profile was picked in the agent menu).
    SetPromptAgentAccount {
        account: dragent_host::agent_accounts::Selection,
    },
    /// Model the creation prompt launches with (`None` = agent default).
    SetPromptModel {
        model: Option<String>,
    },
    PromptEffortPointer {
        x: f32,
    },
    TogglePromptModelFavorite {
        favorite: crate::settings::AgentModelFavorite,
    },
    /// An agent the team's lead may (or may no longer) give work to.
    TogglePromptTeamAgent {
        agent: PromptAgent,
    },
    /// How the team's lead weighs cost against strength.
    SetPromptTeamCost {
        cost: dragent_host::team::Cost,
    },
    OpenPromptAgentInstall {
        agent: PromptAgent,
    },
    /// Install an agent and sign in without a terminal; `None`: pick one.
    SetUpAgent {
        agent: Option<PromptAgent>,
    },
    /// Install a user-provided custom agent through the same installer
    /// modal/flow as built-ins, resolved from the agent registry.
    OpenCustomAgentInstall {
        agent_id: String,
    },
    ClosePromptAgentInstall,
    /// The provider-account sign-in dialog.
    ProviderSignIn(super::provider_sign_in::SignInAction),
    /// A click in the pop-up terminal sheet: its terminal takes the keyboard.
    FocusPopupTerminal,
    CheckPromptAgentInstall,
    /// An install window's "Retry with administrator rights" (a machine job
    /// that stopped for lack of permission).
    RetryRemoteToolElevated,
    SubmitPrompt,
    CancelReviewSetup,
    OpenProjectWorkspacePrompt {
        root: PathBuf,
    },
    ToggleProjectContextMenu {
        root: PathBuf,
    },
    CloseProjectContextMenu,
    OpenProjectInFinder {
        root: PathBuf,
    },
    /// Pin or unpin a project (it floats to the front of the list).
    TogglePinProject {
        root: PathBuf,
    },
    /// Pin or unpin a workspace (it moves to the Pinned section).
    TogglePinWorkspace {
        root: PathBuf,
    },
    CopyProjectPath {
        root: PathBuf,
    },
    CopyWorkspaceBranch {
        root: PathBuf,
    },
    OpenProjectInTerminal {
        root: PathBuf,
    },
    OpenProjectKanban {
        root: PathBuf,
    },
    /// A Kanban draft card dropped on another draft card (or its column,
    /// `target_tab_id: None`): reorder the drafts.
    ReorderKanbanDraft {
        source_tab_id: usize,
        target_tab_id: Option<usize>,
    },
    /// Open Project settings for this project (Settings → Projects with
    /// the project selected; the full page is built on this entry point).
    OpenProjectSettings {
        root: PathBuf,
    },
    EditProject {
        root: PathBuf,
    },
    SubmitProjectRename,
    CancelProjectRename,
    StartProjectDev {
        root: PathBuf,
    },
    StopProjectDev {
        root: PathBuf,
    },
    OpenDevServer {
        root: PathBuf,
    },
    SubmitProjectDev,
    CancelProjectDev,
    NewProjectGroup {
        root: PathBuf,
    },
    CancelProjectGroup,
    /// Right-click menu on a subgroup (folder) heading.
    ToggleWorkspaceGroupContextMenu {
        root: String,
        group: String,
    },
    ToggleWorkspaceGroupColorMenu,
    StartRenameWorkspaceGroup {
        root: String,
        group: String,
    },
    CommitWorkspaceGroupRename {
        root: String,
        group: String,
    },
    CancelWorkspaceGroupRename,
    SetWorkspaceGroupColor {
        root: String,
        group: String,
        color: Option<String>,
    },
    HideWorkspaceGroup {
        root: String,
        group: String,
    },
    ShowWorkspaceGroup {
        root: String,
        group: String,
    },
    RemoveProjectGroup {
        root: PathBuf,
        group: String,
    },
    /// A folder heading dropped on another subgroup: the project's
    /// groups in their new order (persisted).
    ReorderProjectGroup {
        root: PathBuf,
        groups: Vec<String>,
    },
    SubmitProjectGroup,
    MoveWorkspaceToGroup {
        tab_id: usize,
        project_root: PathBuf,
        group: Option<String>,
    },
    ReorderWorkspaceTab {
        tab_id: usize,
        target_tab_id: usize,
        project_root: PathBuf,
        group: Option<String>,
    },
    /// Move a project in the sidebar onto `target_root`'s place.
    ReorderProject {
        root: PathBuf,
        target_root: PathBuf,
    },
    ImportProjectWorktrees {
        root: PathBuf,
    },
    ConfirmImportProjectWorktrees,
    CancelImportProjectWorktrees,
    HideProjectFromSidebar {
        root: PathBuf,
    },
    ShowProjectInSidebar {
        root: PathBuf,
    },
    RequestArchiveProject {
        root: PathBuf,
    },
    RequestDeleteProject {
        root: PathBuf,
    },
    CancelProjectRemoval,
    ConfirmProjectRemoval,
    OpenPromptAttachmentPicker,
    AttachPromptFiles {
        paths: Vec<PathBuf>,
    },
    OpenPromptLinkKind {
        kind: super::project_links::LinkKind,
    },
    SelectPromptLink {
        index: usize,
    },
    RemovePromptLink {
        index: usize,
    },
    RemovePromptAttachment {
        index: usize,
    },
    TogglePromptVoiceInput,
    SelectPromptCurrentCheckout,
    OpenPromptWorktree {
        path: PathBuf,
    },
    CreatePromptWorktreeFromBranch {
        branch: String,
    },
    TogglePromptRemote,
    ConnectPromptSsh,
    OpenNewWorktreeFromPrompt,
    OpenDragentRepo,
    /// Open the clone dialog with this repository URL filled in.
    CloneRepositoryFromUrl {
        url: String,
    },
    BrowseCloneLocation,
    CloneLocationSelected {
        parent: PathBuf,
    },
    CloneDestinationSelected {
        parent: PathBuf,
    },
    ProjectFolderSelected {
        root: PathBuf,
        intent: ProjectFolderIntent,
    },
    /// Enter the existing Work Item surface for the selected project.
    LaunchProjectWork,
    /// Start Dragent's current built-in terminal agent in the selected project.
    LaunchProjectDragent,
    /// Start a supported external coding agent in a normal project terminal.
    LaunchProjectCodex,
    LaunchProjectClaude,
    LaunchProjectOpenCode,
    LaunchProjectTerminal,
    /// Leave the project launcher without starting a process and reveal Files.
    BrowseProjectFiles,
    NewTab,
    /// Create a new top-level workspace tab (Worktree = workspace > Tab >
    /// Panes): the current surface parks verbatim and a fresh surface opens
    /// with one new pane-tab. The previous layout is never mutated.
    NewWorkspaceTab,
    /// [`Self::NewWorkspaceTab`] in the shell at `shell` (Windows offers Git
    /// Bash and PowerShell side by side).
    NewShellWorkspaceTab {
        shell: String,
    },
    /// A new workspace tab running `dragent --help`: the Dragent command
    /// line, ready to try.
    NewDragentCliTab,
    /// A new workspace tab holding a browser.
    NewBrowserWorkspaceTab,
    AgentChat(super::chat_tabs::ChatTabAction),
    /// The Chats section of the left sidebar.
    ChatList(super::chat_list::ChatListAction),
    /// A browser pane-tab in the current workspace tab, optionally opening
    /// an address (pages that ask for a new window use this).
    NewBrowserTab {
        url: Option<dragent_workspace_model::BrowserUrl>,
    },
    /// Split the current pane and open a browser beside it.
    SplitActiveTabWithBrowser,
    /// A new work item (the earlier workflow, behind Settings → Agent →
    /// Work items): shape it with the lead agent, then a team of agents
    /// carries out the approved plan.
    NewWorkItemTab,
    /// The project's prompt screen with Team on: the request goes to a team
    /// led by the agent picked there.
    OpenTeamPrompt,
    /// Switch to another top-level workspace tab, parking the current
    /// surface (panes, splits, selection) and restoring the target's.
    /// Blocked while a worktree-removal close is in flight.
    SelectProjectWorkspace {
        workspace_id: usize,
    },
    CloseProjectWorkspace {
        workspace_id: usize,
    },
    /// Have the agent there find another title for it.
    NameWorkspaceAgain { root: std::path::PathBuf },
    /// Put the workspace's idle agents to sleep now.
    SleepProjectWorkspace {
        workspace_id: usize,
    },
    SelectWorkspaceTab {
        workspace_tab_id: usize,
    },
    /// Close a top-level workspace tab. Panes with foreground work route
    /// through `CloseWorkspaceTabConfirmed`; the last remaining tab resets
    /// to a fresh surface instead of disappearing.
    CloseWorkspaceTab {
        workspace_tab_id: usize,
    },
    /// Close a workspace tab after the running-process confirmation.
    CloseWorkspaceTabConfirmed {
        workspace_tab_id: usize,
    },
    /// Dismiss the workspace-tab close confirmation modal.
    CancelCloseWorkspaceTab,
    /// Open the inline rename editor for a workspace tab in the header strip.
    StartRenameWorkspaceTab {
        workspace_tab_id: usize,
    },
    /// Commit the header-strip rename editor text to the workspace tab name.
    CommitRenameWorkspaceTab {
        workspace_tab_id: usize,
    },
    /// Close the header-strip rename editor without renaming.
    CancelRenameWorkspaceTab,
    /// Move a workspace tab onto another's slot in the header strip (a
    /// drag and drop).
    MoveWorkspaceTabTo {
        workspace_tab_id: usize,
        target_workspace_tab_id: usize,
    },
    /// Move a workspace tab one slot left in the header strip order.
    MoveWorkspaceTabLeft {
        workspace_tab_id: usize,
    },
    /// Move a workspace tab one slot right in the header strip order.
    MoveWorkspaceTabRight {
        workspace_tab_id: usize,
    },
    /// Expand or collapse the agent quick-access rail beside the right
    /// sidebar (icons-only vs icon + name + install actions).
    SetAgentRailExpanded {
        expanded: bool,
    },
    /// Open an installed agent as a brand-new top-level workspace tab:
    /// parks the current surface, creates a fresh one, launches the agent
    /// there, and activates it. Uninstalled agents never reach this path —
    /// the rail expands to reveal their install action instead.
    OpenAgentWithAccount {
        agent_id: String,
        account: dragent_host::agent_accounts::Selection,
    },
    /// Show the account picker popover for a rail launch. Picking an option
    /// dispatches OpenAgentWithAccount; closing or launching without a pick
    /// falls back to system login via the shared resolver.
    OpenAgentAccountPicker {
        agent_id: String,
    },
    CloseAgentAccountPicker,
    /// Launch-picker selections (see `agent_launch_picker`): account strip,
    /// model rows, effort slider, and the Chat/Terminal launch row.
    AgentPickerSelectAccount {
        account: dragent_host::agent_accounts::Selection,
    },
    AgentPickerSelectModel {
        model: Option<String>,
    },
    AgentPickerEffortPointer {
        x: f32,
    },
    AgentPickerToggleFavorite {
        favorite: crate::settings::AgentModelFavorite,
    },
    AgentPickerClearSearch,
    AgentPickerLaunch {
        chat: bool,
    },
    AgentPickerSelectModelIndex {
        index: usize,
    },
    OpenAgentInNewWorkspaceTab {
        /// Stable agent-registry id (`"claude"`, `"dragent"`,
        /// `"custom:<slug>"`, …). The handler resolves the definition, so
        /// built-ins and customs share this path.
        agent_id: String,
    },
    /// Open a brand-new OS window (empty workspace).
    NewWindow,
    /// Window caption controls (custom titlebar on Windows — the OS draws no
    /// native minimize/maximize/close buttons on a borderless window).
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
    NewAgentTab,
    /// New terminal tab running a specific shell (full path), chosen from the
    /// "+" new-tab picker.
    NewTabWithShell(String),
    /// Close the editor pane (reserved layout id, no tab). Terminals and
    /// documents are untouched; the layout dissolves if nothing remains.
    RemoveEditorPane,
    /// A split divider moved: shift the divider's weight share by the pixel
    /// delta within the measured split extent. The tree owns weights; the
    /// renderer only converts.
    SplitDividerDragged {
        split_id: super::pane_layout::SplitId,
        divider_idx: usize,
        delta_px: f32,
        extent_px: f32,
    },
    SelectTab {
        tab_id: usize,
    },
    /// A clicked sidebar setup card: review this worktree's setup
    /// script before anything runs.
    ReviewSetup {
        root: PathBuf,
    },
    /// Run a trusted worktree's setup now (sidebar card).
    RunSetup {
        root: PathBuf,
    },
    /// Dismiss the setup card for this exact script content.
    DismissSetupCard {
        root: PathBuf,
    },
    /// Show the dismissed setup card again.
    RestoreSetupCard {
        root: PathBuf,
    },
    /// Close the setup review dialog without deciding.
    CloseSetupReview,
    /// Trust this exact script content and run it.
    TrustAndRunSetup,
    /// Run the reviewed script once, without trusting it.
    RunSetupOnce,
    /// Save the detected setup offered in the review dialog.
    SaveDetectedSetup,
    /// The setup dialog's When-to-run choice (`None` = ask every time).
    SetSetupReviewPolicy {
        policy: Option<String>,
    },
    /// Run one named project action in the sidebar Scripts section.
    RunProjectAction {
        root: PathBuf,
        id: String,
    },
    /// Stop one running named project action (close its terminal).
    StopProjectAction {
        root: PathBuf,
        id: String,
    },
    /// Open one named action's preview page in a browser tab.
    OpenProjectActionPreview {
        root: PathBuf,
        id: String,
    },
    /// Run the named action with this id in the active workspace
    /// (the dynamic `script.<id>.run` keybinding command).
    RunScriptById {
        id: String,
    },
    /// Save the sidebar's suggested dev script as the `dev` project
    /// action at `root`, then run it (the Scripts section fallback
    /// row for projects with no saved actions yet).
    RunSuggestedDevScript {
        root: PathBuf,
        command: String,
    },
    /// Open Settings → Projects for `root` with the new-action form
    /// already open (the Scripts section's "Add script" row).
    OpenNewProjectAction {
        root: PathBuf,
    },
    /// An agent turn finished in this pane, reported by a provider hook
    /// (`Stop`/`Failed` activity). Runs the workspace's settle hooks once
    /// for that turn; `at_ms` is the report's instant, so repeated
    /// reports of one turn dedupe.
    AgentTurnSettled {
        pane: uuid::Uuid,
        at_ms: i64,
    },
    /// Start one named launch profile (sidebar Scripts section).
    StartLaunchProfile {
        root: PathBuf,
        profile: String,
    },
    /// Stop one named launch profile.
    StopLaunchProfile {
        root: PathBuf,
        profile: String,
    },
    /// A clicked agent notification: select the tab holding this pane.
    OpenAgentPane {
        pane: String,
    },
    /// Click inside a split pane: mosaic-style focus move. Same project =
    /// focus + active-tab bookkeeping only (no work-item park/unpark, no
    /// work-surface or document yank). Anything else falls through to the
    /// full `SelectTab` path.
    FocusSplitPane {
        tab_id: usize,
    },
    CloseTab {
        tab_id: usize,
    },
    /// Close a tab after the running-process confirmation was accepted.
    CloseTabConfirmed {
        tab_id: usize,
    },
    /// Dismiss the tab-close confirmation modal.
    CancelCloseTab,
    CloseOtherTabs {
        tab_id: usize,
    },
    SplitActiveTabHorizontal,
    SplitActiveTabVertical,
    /// Split a specific split pane below itself (stacked). Selects the
    /// pane's tab first so the new tab inherits its live directory.
    SplitTabHorizontal {
        tab_id: usize,
    },
    /// Split a specific split pane beside itself (side-by-side).
    SplitTabVertical {
        tab_id: usize,
    },
    /// A sidebar tab drag has begun — show pane drop zones.
    BeginTabDrag,
    /// A sidebar tab drag ended without a valid drop — hide drop zones.
    EndTabDrag,
    /// A tab was dropped onto `target_tab_id`'s `side` edge: move that existing
    /// session into a split (no fresh shell).
    DropTabIntoSplit {
        src_tab_id: usize,
        target_tab_id: usize,
        side: DropSide,
    },
    /// Pop a pane OUT of the current split without closing it — the tab keeps its
    /// live session and becomes a standalone sidebar tab.
    RemoveTabFromSplit {
        tab_id: usize,
    },
    CloseActive,
    SwitchTabNext,
    SwitchTabPrev,
    ToggleLeftPanel,
    /// Header back / forward: the previous / next place in the window's
    /// history (screen, workspace, tab).
    NavBack,
    NavForward,
    /// The header magnifier / its shortcut: open search.
    OpenSearch,
    /// Inside the search window.
    SearchPalette(super::search_palette_view::SearchPaletteAction),
    ToggleRightPanel,
    /// Switch what the Environment column shows.
    SetEnvironmentPage {
        page: super::environment_panel::EnvironmentPage,
    },
    /// The docked editor fills the main panes' space, or gives it back.
    ToggleEditorExpanded,
    /// Show or hide the Environment overlay (the summary card).
    ToggleEnvironmentOverlay,
    /// Show or hide the right sidebar (Files or Changes, with the editor).
    ToggleRightSidebar,
    TogglePortsPanel,
    /// Show or hide the Environment overlay on the creation (prompt) screen.
    ToggleCreationEnvironment,
    /// Open the in-app editor surface straight from the creation screen's
    /// Environment card (no terminal tab exists yet).
    OpenCreationEditorView {
        root: PathBuf,
    },
    /// Commit (and optionally push) from the creation screen's Environment
    /// card commit box.
    CommitCreationGit {
        push: bool,
    },
    /// Initialise a git repository at the creation screen's project folder.
    /// Only ever runs from the Environment card's button press — never
    /// automatically, and never on a multi-repo anchor.
    InitCreationRepository {
        root: PathBuf,
    },
    /// Create the pull request for the creation screen's project (the
    /// Environment card's PR action).
    CreateCreationPullRequest {
        root: PathBuf,
    },
    /// Fold or unfold one repository's actions in the creation overlay
    /// (`key` is its root path).
    ToggleCreationRepository {
        key: String,
    },
    /// Keep one repository's row visible in the creation overlay's
    /// repository section (picked from "Other repositories…").
    PinCreationRepository {
        key: String,
    },
    /// The creation overlay's repository sections.
    CreationRepository(CreationRepoAction),
    /// First-run tour: start it again, go to the next step, back, or leave.
    TourStart,
    TourNext,
    TourBack,
    TourDismiss,
    /// Fold or unfold the sidebar's Scripts section.
    ToggleScripts,
    /// The Publish repository dialog.
    PublishRepository(PublishAction),
    /// A picture for the message box in front: of the page in the browser
    /// beside it, or of the window behind Dragent.
    Snap { page: bool },
    /// The dictation shortcut, away from any text box.
    Dictate,
    /// Show or hide the host agents panel (agent runs across open projects).
    ToggleAgentsPanel,
    /// Dev-only: show or hide the performance overlay (frame time, memory,
    /// input latency). Also forced on by `DRAGENT_PERF_OVERLAY=1`.
    TogglePerfOverlay,
    /// Re-resolve host agent runs for every open project root.
    RefreshAgentRuns,
    /// Close the panel and bind a controlling mirror to this host run.
    FocusAgentRun {
        run_id: String,
    },
    /// Stop the host run, then refresh the panel rows.
    StopAgentRun {
        run_id: String,
    },
    /// Hide the agents panel without touching any run.
    CloseAgentsPanel,
    /// Keep or offer one agent in "Put idle agents to sleep?" (its pane).
    ToggleSleepAgent {
        pane: uuid::Uuid,
    },
    /// Put the ticked ones to sleep.
    ConfirmSleepAgents,
    /// Let them all run, and don't ask for a while.
    KeepAgentsAwake,
    /// Start an agent that waits for memory now (its pane or terminal).
    StartAgentAnyway {
        id: String,
    },
    /// Let an agent paused for its memory run again (its pane).
    ResumeAgent {
        id: String,
    },
    /// Close the tab of an agent that waits or is paused (its pane).
    StopHeldAgent {
        id: String,
    },
    ToggleLanguageServicesPanel,
    RestartLanguageServices,
    StopLanguageServices,
    RestartLanguageServer {
        server_id: String,
    },
    StopLanguageServer {
        server_id: String,
    },
    InstallLanguageServer {
        server_id: String,
    },
    TrustPendingWorkspace,
    DismissWorkspaceTrust,
    // Sidebar
    SetSidebarViewMode(SidebarViewMode),
    FocusSidebarSearch,
    SidebarSearchInput {
        text: String,
    },
    ToggleTabMenu {
        tab_id: usize,
    },
    CloseTabMenu,
    /// Start sharing a tab and open the share sheet.
    ShareSession {
        tab_id: usize,
    },
    /// Re-open the share sheet for an already-active session (link + QR).
    OpenShareSheet,
    /// Ask to stop sharing — opens the "End session?" confirmation.
    RequestStopSharing,
    /// Dismiss the "End session?" confirmation without ending.
    CancelStopSharing,
    /// Host picked what a participant should see when the session opens:
    /// `include_scrollback` = replay everything already in this terminal;
    /// otherwise start them on a clean screen (only output from now on).
    ConfirmShareScope {
        tab_id: usize,
        include_scrollback: bool,
    },
    /// Dismiss the share-scope chooser without sharing.
    CancelShareScope,
    /// Stop sharing and end the session (the confirmed action).
    StopSharing,
    /// Idle-warning modal: keep the shared session alive (resets the inactivity
    /// countdown and dismisses the warning).
    KeepSessionAlive,
    /// Idle-warning modal: end the shared session now, due to inactivity.
    EndIdleSession,
    /// Hide the share sheet (sharing continues).
    CloseShareSheet,
    /// Copy a value (the invite link) to the clipboard.
    CopyShareValue {
        value: String,
    },
    /// Copy a forwarded address and identify the matching local port in the
    /// confirmation message.
    CopyPortForwardValue {
        port: u16,
        value: String,
    },
    OpenPortForward {
        url: String,
    },
    /// Email an invite to the address currently in the sheet's email field, at
    /// the selected invite role.
    InviteEmail,
    /// Create a host-side loopback port forward from the port field.
    CreatePortForward,
    /// Stop a host-side loopback port forward.
    ClosePortForward {
        forward_id: String,
    },
    /// Set the role the email-invite field will grant (View vs Edit).
    SetInviteRole {
        control: bool,
    },
    /// Change what "Anyone with the link" grants (none / view / edit).
    SetLinkAccess {
        access: LinkAccess,
    },
    /// Change a participant's access, or remove them.
    SetParticipantAccess {
        participant: String,
        control: bool,
    },
    RemoveParticipant {
        participant: String,
    },
    /// Open / close the QR sub-sheet.
    OpenShareQr,
    CloseShareQr,
    /// Open a share-sheet dropdown (invite role / link access / a participant),
    /// or dismiss whichever is open.
    OpenShareDropdown {
        kind: ShareDropdown,
    },
    CloseShareDropdown,
    /// Host: approve or decline a pending access request.
    ResolveAccessRequest {
        request_id: String,
        approve: bool,
    },
    /// Join a shared session as a viewer — opens a mirror tab and connects.
    JoinSession {
        session: String,
        secret: String,
    },
    /// Viewer: ask the host to grant this participant Edit (control).
    RequestSessionEdit,
    /// Toggle the ⋮ share popover in the content header.
    ToggleContentHeaderMenu,
    /// Dismiss the ⋮ share popover.
    CloseContentHeaderMenu,
    /// Host: toggle the participants popover (opened from the presence stack).
    ToggleParticipantsMenu,
    /// Host: dismiss the participants popover.
    CloseParticipantsMenu,
    /// Host: open a participant's access sub-menu (View / Edit / Remove).
    OpenParticipantAccess {
        participant: String,
    },
    /// Host: dismiss the participant access sub-menu.
    CloseParticipantAccess,
    /// Dismiss the "sign in to share" prompt (Skip for now).
    CloseLoginPrompt,
    /// Open a URL in the user's browser (Terms / Privacy links).
    OpenExternalUrl {
        url: String,
    },
    /// Star Dragent's repository with the person's `gh` account, or open it
    /// on GitHub when that can't be done here.
    StarOnGitHub,
    /// Open Dragent's X account in the system browser.
    FollowOnX,
    StartRenameTab {
        tab_id: usize,
    },
    CommitRenameTab {
        tab_id: usize,
    },
    CancelRenameTab,
    MoveTabUp {
        tab_id: usize,
    },
    MoveTabDown {
        tab_id: usize,
    },
    SetTabColor {
        tab_id: usize,
        color: Option<ColorU>,
    },
    CopyTabTitle {
        tab_id: usize,
    },
    CopyTabCwd {
        tab_id: usize,
    },
    /// Submit a command to the active terminal pane (same as pressing Enter in the input bar).
    RunActivePaneCommand {
        command: String,
    },
    /// Open a project-relative file in the metadata-only read preview.
    OpenReadOnlyDocument {
        root: PathBuf,
        relative_path: PathBuf,
    },
    /// Promote the current project-search results into the main editor.
    OpenProjectSearchResults,
    /// Select a document that is already open in the editor tab strip.
    SelectOpenDocument {
        relative_path: PathBuf,
    },
    /// Move an open editor tab to the slot occupied by another tab. The
    /// document buffers remain untouched; only their presentation order moves.
    ReorderDocumentTab {
        source_path: PathBuf,
        target_path: PathBuf,
    },
    /// Close one document tab without closing the editor surface itself.
    CloseDocumentTab {
        relative_path: PathBuf,
    },
    /// Follow a link from a rendered Markdown document. Project files are
    /// opened in the editor; web URLs are delegated to the system browser.
    OpenMarkdownLink {
        source_path: PathBuf,
        target: String,
    },
    /// Open a file path detected in terminal output (a normal block, an
    /// agent card, or the alt-screen) in the project editor. `path` is
    /// already resolved to an absolute path against the originating block's
    /// cwd; `line`/`column` come from a `:line:col` stack-trace-style suffix
    /// when present (1-based, as printed by compilers/shells).
    OpenTerminalPath {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    /// Attach the editor symbol at `cursor` (file + 1-based line range) to
    /// an agent's composer, like a file attach with a line number. Targets
    /// the active running agent (active tab preferred, else first running
    /// agent), falling back to a fresh Dragent tab when none is running.
    AttachEditorSymbolToAgent {
        path: PathBuf,
        line: u32,
        end_line: u32,
        symbol_name: String,
    },
    /// Same as above but always opens a brand-new Dragent chat carrying the
    /// symbol, never reusing a running agent.
    AttachEditorSymbolToNewAgent {
        path: PathBuf,
        line: u32,
        end_line: u32,
        symbol_name: String,
    },
    /// Replace an unavailable host session in the same pane with a new one:
    /// resume the pane's recorded agent conversation, or with `fresh` start
    /// a new one (re-running the command that was running there).
    RestartHostSession {
        pane_uuid: uuid::Uuid,
        fresh: bool,
    },
    /// Start a pane's terminal agent again on the same conversation with
    /// different launch flags: `access` (an access level id) and/or `model`
    /// (`"default"` lets the agent choose). Only while it is between turns.
    RelaunchAgentWith {
        pane_uuid: uuid::Uuid,
        access: Option<String>,
        model: Option<String>,
        /// Reasoning effort (`"default"` lets the agent choose).
        effort: Option<String>,
    },
    OpenBufferSearch {
        seed_selection: bool,
    },
    CloseBufferSearch,
    BufferSearchNext,
    BufferSearchPrevious,
    ToggleBufferSearchCaseSensitive,
    ToggleBufferSearchWholeWord,
    ToggleBufferSearchRegex,
    ToggleBufferSearchReplace,
    BufferSearchReplaceCurrent,
    BufferSearchReplaceAll,
    /// Switch a Markdown document between editable source and rendered preview.
    ToggleMarkdownPreview,
    /// A button over the open file.
    Document(super::project_sidebar::DocumentAction),
    /// Toggle the active terminal pane below the open document editor.
    ToggleDocumentTerminal,
    /// Create another terminal in the dock, inheriting the selected dock terminal's CWD.
    NewDockedTerminal,
    SelectDockedTerminal {
        terminal_id: usize,
    },
    CloseDockedTerminal {
        terminal_id: usize,
    },
    /// Create a terminal beside the selected dock terminal, using the same CWD.
    SplitDockedTerminal,
    /// Switch the document terminal between its docked height and the full editor area.
    ToggleDockedTerminalMaximized,
    CloseOpenDocument,
    SaveOpenDocumentAndClose,
    DiscardOpenDocumentAndClose,
    CancelCloseOpenDocument,
    ToggleProjectDirectory {
        relative_path: PathBuf,
    },
    ExplorerCopyEntry {
        relative_path: PathBuf,
    },
    ExplorerCutEntry {
        relative_path: PathBuf,
    },
    ExplorerPasteInto {
        relative_directory: PathBuf,
    },
    ExplorerDuplicateEntry {
        relative_path: PathBuf,
    },
    ExplorerCopyPath {
        relative_path: PathBuf,
        absolute: bool,
    },
    ExplorerStartCreate {
        relative_parent: PathBuf,
        directory: bool,
    },
    ExplorerStartRename {
        relative_path: PathBuf,
    },
    ExplorerCommitPrompt,
    ExplorerCancelPrompt,
    ExplorerRequestDelete {
        relative_path: PathBuf,
        directory: bool,
    },
    ExplorerConfirmDelete,
    ExplorerCancelDelete,
    ExplorerDismissError,
    ExplorerRefresh,
    SaveOpenDocument,
    RequestLanguageCompletion {
        cursor: usize,
    },
    /// Request a language-server navigation result for the active document.
    RequestLanguageNavigation {
        cursor: usize,
        kind: super::LanguageNavigationKind,
    },
    /// Resolve a modifier-hover symbol without navigating yet. `string_link`
    /// carries the import specifier when the hovered range is a path-like
    /// string literal, so the file can be resolved even when the language
    /// server returns no definition for the specifier itself.
    RequestDefinitionHover {
        request_id: u64,
        cursor: usize,
        symbol_range: std::ops::Range<usize>,
        string_link: Option<String>,
    },
    /// Navigate using the validated result cached for this modifier hover.
    OpenDefinitionHover {
        request_id: u64,
        cursor: usize,
    },
    /// Request document formatting from the active language server.
    RequestLanguageFormatting,
    /// Request code actions for the clicked editor position.
    RequestLanguageCodeActions {
        cursor: usize,
    },
    /// Start an LSP rename flow for the clicked editor position.
    StartLanguageRename {
        cursor: usize,
    },
    /// Submit the replacement name from the document rename field.
    RequestLanguageRename {
        cursor: usize,
        new_name: String,
    },
    /// Close the document rename field without sending an LSP request.
    CancelLanguageRename,
    /// Open the right sidebar and select either the file explorer or the
    /// source-control workspace. Unlike ToggleRightPanel, this is idempotent:
    /// selecting an already-active tab still reveals a previously closed panel.
    SetProjectSidebarTab {
        tab: super::project_sidebar::SidebarTab,
    },
    /// A sidebar tab was dragged onto another: move it there and remember
    /// the order.
    MoveSidebarTab {
        source: super::project_sidebar::SidebarTab,
        target: super::project_sidebar::SidebarTab,
    },
    /// Close one open sidebar tab (a neighbour activates); toggle or
    /// dismiss the sidebar strip's add-tab menu.
    CloseSidebarTab(super::project_sidebar::SidebarTab),
    ToggleSidebarTabMenu,
    CloseSidebarTabMenu,
    /// Pull the active terminal repository's current branch from origin.
    PullActiveGitBranch,
    /// Push the active terminal repository's current branch to origin.
    PushActiveGitBranch,
    /// Open a file's unified diff (working-tree or staged) in the editor area.
    /// The Git tabs name the repository clicked (`repo`), as a workspace
    /// can hold several.
    OpenGitDiff {
        repo: Option<PathBuf>,
        rel_path: String,
        staged: bool,
    },
    /// Make `repo` the Changes column's active repository, when it is one of
    /// the workspace's, then run `action`.
    InGitRepository {
        repo: PathBuf,
        action: Box<WorkspaceAction>,
    },
    /// Make `repo` the Changes column's active repository.
    FocusChangesRepository { repo: PathBuf },
    /// Open one aggregate worktree-vs-HEAD diff document.
    OpenGitWorktreeDiff { repo: Option<PathBuf> },
    RefreshDiffCommentAgents,
    SendDiffComment,
    ShowErrorNotice {
        notice: super::error_notices::ErrorNotice,
        message: String,
    },
    DismissErrorNotice,
    CopyErrorNotice,
    /// Open the immutable candidate changes captured for one agent execution.
    OpenWorkspaceAttemptChanges {
        attempt_id: ExecutionAttemptId,
    },
    /// Open the patch and metadata for a historical commit.
    OpenGitCommitDiff {
        repo: Option<PathBuf>,
        sha: String,
        short_sha: String,
    },
    /// Commit everything staged, using the message typed in the
    /// source-control panel. `push` also pushes the branch afterwards.
    CommitGitStaged {
        message: String,
        push: bool,
    },
    /// Generate a commit-message suggestion from staged, unstaged, and
    /// untracked changes without modifying the index.
    GenerateGitCommitMessage,
    /// Open a language-server location selected from the result list.
    OpenLanguageLocation {
        root: PathBuf,
        relative_path: PathBuf,
        range: dragent_editor::TextRange,
    },
    /// Apply a code action selected from the language-server result list.
    ApplyLanguageCodeAction {
        action: serde_json::Value,
    },
    /// Close language-server result popovers.
    DismissLanguageResults,
    /// Open the terminal/workspace workflow command palette.
    OpenCommandPalette,
    RevertOpenDocument,
    ApproveOpenDocument,
    RejectOpenDocument,
    CheckpointOpenDocument,
    BlurAll,
    /// Open/close the session-type picker that appears below the + button in the header.
    ToggleNewTabPicker,
    /// Open/close the session-type picker anchored beside the sidebar "New session" button.
    ToggleNewTabPickerFromSidebar,
    /// Open the ⋮ share menu for a split pane (anchored to that pane).
    ToggleSplitShareMenu {
        tab_id: usize,
    },
    CloseNewTabPicker,
    OpenSettings,
    CloseSettings,
    /// The rail's Home: leave whichever full-window screen is showing
    /// (Tasks, Code reviews, Automations, Agent Coordination, Settings) and
    /// show the workspace as it was left.
    GoHome,
    /// Show / leave the Automations page.
    OpenAutomations,
    CloseAutomations,
    /// The Teams page, on one team when it's named.
    OpenTeams {
        team: Option<String>,
    },
    /// Between a coordination's lead, its board and its workers.
    TeamPlace(super::team_place::TeamPlaceAction),
    /// A coordination's agent, from its sidebar card: its tab, else its
    /// workspace.
    OpenCoordinationPane {
        pane: String,
        workspace: Option<std::path::PathBuf>,
    },
    /// The organisation's Tasks page.
    OpenTasks,
    /// Leave out the task being started from the new-workspace prompt.
    ClearPromptTask,
    /// An automation result in the navbar's notifications: show its
    /// automation on the Automations page, which also clears the notification.
    OpenAutomationNotice {
        run_id: String,
        automation_id: String,
    },
    /// Everything automations came back with: the page's inbox.
    OpenAutomationInbox,
    /// Open one automation (a `<scheme>://automations/<id>` link).
    OpenAutomationLink(String),
    /// Show one automation run (a clicked run alert).
    OpenAutomationRun(String),
    SignInFromHeader,
    /// The Usage popover (from the rail's Usage button): agents, their
    /// accounts and plan limits.
    ToggleUsageMenu,
    /// The pointer entered or left an app-rail usage ring (`tag` is its
    /// saved position): its card shows while the ring or the card is hovered.
    RailUsageHover {
        tag: String,
        hovered: bool,
    },
    /// The pointer entered or left the open usage card.
    RailUsageCardHover(bool),
    /// Fold or unfold the usage card's Details (remembered).
    ToggleRailUsageDetails,
    /// A usage ring was clicked: Settings → Usage.
    OpenRailUsageSettings,
    CloseUsageMenu,
    /// The status bar's Stay awake popover.
    ToggleAwakeMenu,
    CloseAwakeMenu,
    /// The Ports sheet's top edge was dragged by `delta` pixels (down is
    /// positive).
    PortsSheetResized {
        delta: f32,
    },
    /// Fold or unfold the Ports tray's External ports.
    ToggleExternalPorts,
    /// Show or hide the Ports tray's popover of local listening ports.
    ToggleLocalPorts,
    /// Forward a port a workspace program listens on (Running here → Share).
    SharePort {
        port: u16,
    },
    /// Stop the program behind a listening port: the first press asks, the
    /// second stops it.
    StopListeningPort {
        pid: u32,
    },
    /// The Environment overlay's Local servers list.
    LocalServers(super::local_servers::ServersAction),
    /// Open a server listening on a remote machine (forward, then browse).
    OpenRemoteServer {
        machine_id: String,
        port: u16,
    },
    /// Stop forwarding a remote machine's port.
    StopRemoteServerForward {
        machine_id: String,
        port: u16,
    },
    /// The status bar's Disk space panel.
    ToggleDiskMenu,
    CloseDiskMenu,
    /// Clear a build folder or download cache: the first press asks, the
    /// second clears.
    ClearDiskEntry(std::path::PathBuf),
    /// Clear every build folder whose worktree is gone.
    ClearSafeBuildFolders,
    /// The status bar's Load panel.
    ToggleLoadMenu,
    CloseLoadMenu,
    /// Open an agent's tab from the Load panel.
    LoadOpenAgent {
        tab_id: usize,
    },
    /// Put these agents to sleep (each still has to pass every rule).
    LoadSleepAgents(Vec<uuid::Uuid>),
    /// The status bar's Updates popover.
    ToggleUpdatesMenu,
    CloseUpdatesMenu,
    /// Look for new versions of Dragent and the agents now.
    CheckForUpdates,
    /// Update these agents' tools in the background.
    UpdateAgentTools(Vec<PromptAgent>),
    /// Update one in a terminal over the page, to answer what it asks.
    UpdateAgentInTerminal(PromptAgent),
    /// Look at, repeat or stop an install in that popover.
    Install(super::installs::InstallAct),
    /// A way to stay awake, picked in that popover.
    ChooseAwake(crate::settings::shortcut_settings::AwakeChoice),
    /// Show one agent's tab in the usage popover.
    SelectUsageAgent(PromptAgent),
    /// Earlier agent conversations in this folder, and continuing one.
    OpenPastSessions,
    ClosePastSessions,
    ClearPastSessionsSearch,
    /// Delete a listed conversation for good: ask, then do it.
    AskDeletePastSession(usize),
    CancelDeletePastSession,
    DeletePastSession(usize),
    /// Give the space deleted conversations left inside an agent's database
    /// (OpenCode, MiMo) back to the disk.
    CompactAgentHistory(String),
    ResumePastSession(usize),
    /// Put an agent chat away until then (or bring it back with `None`).
    SnoozeChat {
        chat: uuid::Uuid,
        until_ms: Option<i64>,
    },
    /// Show or hide a past chat's snooze choices.
    TogglePastSessionSnooze(usize),
    /// Put a past chat away until then.
    SnoozePastSession {
        index: usize,
        until_ms: i64,
    },
    /// Bring a snoozed past chat back now.
    BringBackPastSession(usize),
    /// Sign out from the header account menu or the sidebar organisation
    /// area: asks for confirmation first unless the user opted out.
    SignOutFromHeader,
    /// "Log out?" confirmation: confirm, cancel, and "Don't ask again".
    ConfirmSignOut,
    #[cfg(not(target_family = "wasm"))]
    AnswerComputerAsk {
        request_id: String,
        allow: bool,
        remember: bool,
    },
    CancelSignOut,
    ToggleLogoutDontAsk,
    /// Open the hosted documentation in the browser.
    OpenDocumentation,
    /// Upgrade / manage plan: Settings → Billing & Usage.
    OpenBillingFromHeader,
    /// Sidebar organisation area: open/close the organisation menu.
    ToggleOrgMenu,
    /// Close the organisation menu, its submenus, and the Help menu.
    CloseOrgMenu,
    /// Hovering an organisation-menu row opens its submenu, or closes any.
    HoverOrgSubmenu(Option<super::org_menu::OrgSubmenu>),
    /// Open/close the sidebar Help menu.
    ToggleHelpMenu,
    /// Make `id` the user's active organisation. The app then switches its
    /// local data to that organisation.
    SwitchOrganisation {
        id: String,
    },
    /// Settings → Members with the new-organisation form open.
    CreateOrganisation,
    /// Open Settings on a specific page.
    OpenSettingsSection(crate::settings::SettingsSection),
    /// Give feedback dialog.
    OpenFeedback,
    /// Focus the feedback text (a click below its first line).
    FocusFeedbackDetails,
    CloseFeedback,
    SubmitFeedback,
    ToggleFeedbackDiagnostics,
    AttachFeedbackImages,
    RemoveFeedbackAttachment {
        index: usize,
    },
    /// The app update control (or the Help menu's update row) clicked:
    /// restart into a ready update, retry after an error, or check now.
    UpdateAppFromHeader,
    /// Close the notice a manual update check showed.
    DismissUpdateNotice,
    /// Stage a single hunk.
    StageGitHunk {
        rel_path: String,
        hunk_index: usize,
        old_start: usize,
        new_start: usize,
        /// false: INDEX → WORKTREE (stage); true: HEAD → INDEX (unstage).
        staged: bool,
    },
    /// Request discard of a single hunk — shows confirmation sheet.
    RequestDiscardGitHunk {
        rel_path: String,
        hunk_index: usize,
        old_start: usize,
        new_start: usize,
    },
    ConfirmDiscardGitHunk,
    CancelDiscardGitHunk,
}
