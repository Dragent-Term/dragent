use super::*;

pub(super) struct RestoredLocals {
    pub(super) organisation_id: String,
    pub(super) ui_font: FamilyId,
    pub(super) mono_font: FamilyId,
    pub(super) persistence_writer: dragent_persistence::WriterHandles,
    pub(super) project_start_visible: bool,
    pub(super) restored_document: dragent_persistence::SerializedDocumentSession,
    pub(super) restored_open_project_roots: Vec<PathBuf>,
    pub(super) workspace_trust: crate::workspace::trust_store::WorkspaceTrustStore,
    pub(super) restored_prompt_agent: crate::workspace::action::PromptAgent,
    pub(super) restored_selected_worktree: Option<PathBuf>,
    pub(super) restored_prompt_branch: Option<String>,
    pub(super) restored_blocks: dragent_persistence::RestoredBlockLists,
    pub(super) restored_agent_blocks: dragent_persistence::RestoredAgentBlockLists,
    pub(super) restored_layouts: dragent_workspace_model::LayoutCollection,
    pub(super) layout_migration_pending: bool,
    pub(super) restored_active_document: Option<PathBuf>,
    pub(super) restored_open_documents: Vec<PathBuf>,
    pub(super) tabs: Vec<PaneTab>,
    pub(super) active_tab_id: usize,
    pub(super) next_tab_id: usize,
    pub(super) active_pane_id: Option<EntityId>,
    pub(super) pending_host_reattach: Vec<(usize, crate::workspace::host_tabs::HostReattach)>,
    pub(super) split_tree: Option<PaneLayout>,
    pub(super) restored_parked_workspace_tabs: Vec<WorkspaceTab>,
    pub(super) restored_chrome: WindowChrome,
    pub(super) theme: Theme,
    pub(super) starts_empty: bool,
    pub(super) active_workspace_tab_id: usize,
    pub(super) workspace_tab_order: Vec<usize>,
    pub(super) next_workspace_tab_id: usize,
    pub(super) right_width: f32,
    pub(super) workspace_view_id: EntityId,
    pub(super) surface_registry: SurfaceRegistry<WorkspaceRuntimeSurface>,
    pub(super) left_panel_state: ResizableStateHandle,
    pub(super) left_panel_view: ViewHandle<LeftPanelView>,
    pub(super) project_sidebar_model: warpui::ModelHandle<ProjectSidebarModel>,
    pub(super) git_panel_state: std::rc::Rc<std::cell::RefCell<crate::workspace::project_sidebar::GitPanelState>>,
    pub(super) project_sidebar_view: ViewHandle<ProjectSidebarView>,
    pub(super) document_surface_id: SurfaceId,
    pub(super) restored_active_shaping: dragent_persistence::SerializedShapingProgress,
    pub(super) workspace_work_item_id: WorkItemId,
    pub(super) workspace_canonical_revision: u64,
    pub(super) workspace_state: WorkspaceState,
    pub(super) workspace_execution_runtime: WorkspaceExecutionRuntime,
    pub(super) workspace_recovery_notice: Option<String>,
    pub(super) work_surface_ids: WorkSurfaceIds,
    pub(super) parked_workspace_work: HashMap<WorkItemId, ParkedWorkspaceWork>,
    pub(super) settings_view: ViewHandle<SettingsView>,
    pub(super) automations_view: ViewHandle<crate::automations::AutomationsView>,
    pub(super) pull_requests_view: ViewHandle<crate::pull_requests::PullRequestsView>,
    pub(super) teams_view: ViewHandle<crate::teams::TeamsView>,
    pub(super) tasks_view: ViewHandle<crate::tasks_page::TasksView>,
    pub(super) share_email_editor: ViewHandle<InputEditor>,
    pub(super) ports_editor: ViewHandle<InputEditor>,
    pub(super) attention_response_editor: ViewHandle<InputEditor>,
    pub(super) explorer_prompt_editor: ViewHandle<InputEditor>,
    pub(super) project_start_editor: ViewHandle<InputEditor>,
    pub(super) clone_url_editor: ViewHandle<InputEditor>,
    pub(super) clone_location_editor: ViewHandle<InputEditor>,
    pub(super) create_project_name_editor: ViewHandle<InputEditor>,
    pub(super) project_group_name_editor: ViewHandle<InputEditor>,
    pub(super) project_rename_editor: ViewHandle<InputEditor>,
    pub(super) project_dev_editor: ViewHandle<InputEditor>,
    pub(super) setup_cleanup_editor: ViewHandle<InputEditor>,
    pub(super) create_project_location_editor: ViewHandle<InputEditor>,
    pub(super) worktree_branch_editor: ViewHandle<InputEditor>,
    pub(super) prompt_editor: ViewHandle<InputEditor>,
    pub(super) review_instructions_editor: ViewHandle<InputEditor>,
    pub(super) prompt_link_search_editor: ViewHandle<InputEditor>,
    pub(super) workspace_tab_rename_editor: ViewHandle<InputEditor>,
    pub(super) prompt_branch_search_editor: ViewHandle<InputEditor>,
    pub(super) publish_repository_editor: ViewHandle<InputEditor>,
    pub(super) publish_remote_editor: ViewHandle<InputEditor>,
    pub(super) creation_commit_editor: ViewHandle<InputEditor>,
    pub(super) prompt_agent_search_editor: ViewHandle<InputEditor>,
    pub(super) search_palette_editor: ViewHandle<InputEditor>,
    pub(super) past_sessions_search_editor: ViewHandle<InputEditor>,
    pub(super) shape_composer_editor: ViewHandle<InputEditor>,
    pub(super) shape_record_editor: ViewHandle<InputEditor>,
    pub(super) document_root: PathBuf,
    pub(super) language_server_catalog: Arc<LanguageServerCatalog>,
    pub(super) document_tree_watch_tx: async_channel::Sender<crate::workspace::project_documents::TreeWatcherEvent>,
    pub(super) document_tree_watch_rx: async_channel::Receiver<crate::workspace::project_documents::TreeWatcherEvent>,
    pub(super) agentic_workspace_enabled: bool,
    pub(super) restored_work_item_view: crate::workspace::action::WorkItemView,
    pub(super) restored_work_item_open: bool,
    pub(super) restored_work_item_active: bool,
    pub(super) restored_dock_visible: bool,
    pub(super) restored_dock_maximized: bool,
    pub(super) project_start_recent_projects: Vec<PathBuf>,
    pub(super) project_start_recent_ssh_hosts: Vec<crate::workspace::ssh::SshDestination>,
    pub(super) project_start_ssh_config_hosts: Vec<crate::workspace::ssh::SshDestination>,
    pub(super) remembered_git: HashMap<PathBuf, crate::workspace::worktree_status::WorktreeGitStatus>,
}

pub(super) fn build_restored(
    ctx: &mut ViewContext<WorkspaceView>,
    restore: bool,
    mut organisation_id: String,
    mut ui_font: FamilyId,
    mut mono_font: FamilyId,
    mut persistence_writer: dragent_persistence::WriterHandles,
    mut loaded: Option<dragent_persistence::PersistedSession>,
    mut project_start_visible: bool,
    mut restored_document: dragent_persistence::SerializedDocumentSession,
    mut restored_open_project_roots: Vec<PathBuf>,
    mut workspace_trust: crate::workspace::trust_store::WorkspaceTrustStore,
    mut restored_prompt_agent: crate::workspace::action::PromptAgent,
    mut restored_selected_worktree: Option<PathBuf>,
    mut restored_prompt_branch: Option<String>,
    mut restored_tab_work_items: HashMap<usize, dragent_persistence::SerializedWorkspaceTabWorkItem>,
    mut restored_working_copies: Vec<dragent_persistence::PersistedWorkingCopy>,
    mut restored_blocks: dragent_persistence::RestoredBlockLists,
    mut restored_agent_blocks: dragent_persistence::RestoredAgentBlockLists,
    mut restored_layouts: dragent_workspace_model::LayoutCollection,
    mut restored_workspace_work_items: Vec<dragent_workspace_model::WorkItem>,
    mut restored_workspace_events: Vec<dragent_workspace_model::WorkspaceEvent>,
    mut restored_canonical_workspace_events: Vec<dragent_session_protocol::workspace::WorkspaceEventEnvelope>,
    mut layout_migration_pending: bool,
    mut restored_active_document: Option<PathBuf>,
    mut restored_open_documents: Vec<PathBuf>,
) -> RestoredLocals {
        let mut tabs = vec![];
        let mut active_tab_id = 0;
        let mut next_tab_id = 1;
        let mut active_pane_id = None;
        // Host-owned tabs to re-attach after construction (needs `view`).
        let mut pending_host_reattach: Vec<(usize, crate::workspace::host_tabs::HostReattach)> = Vec::new();
        // Daemon bindings by pane uuid for the restore loop below.
        let host_bindings: HashMap<Uuid, dragent_persistence::SerializedHostTerminalBinding> =
            restored_document
                .host_terminal_bindings
                .iter()
                .map(|binding| (binding.pane_uuid, binding.clone()))
                .collect();
        let mut split_tree: Option<PaneLayout> = None;
        let mut restored_parked_workspace_tabs: Vec<WorkspaceTab> = Vec::new();
        // Default: both panels open; overridden only when restoring persisted
        // state. The web viewer keeps its sidebar closed.
        let mut restored_chrome = WindowChrome {
            left_panel_open: cfg!(not(target_family = "wasm")),
            right_panel_open: true,
            ..WindowChrome::default()
        };

        let theme = UiSettings::load().theme();

        if let Some(PersistedSession {
            session,
            blocks,
            agent_blocks,
            working_copies: _,
            workspace_work_items: _,
            workspace_events: _,
            canonical_workspace_events: _,
        }) = loaded
        {
            restored_chrome = session.chrome.clone();
            // Split leaves without saved metadata allocate fresh ids; start
            // above every saved id so no workspace can collide with another.
            next_tab_id = session
                .tabs
                .iter()
                .chain(
                    restored_document
                        .parked_workspace_tabs
                        .iter()
                        .flat_map(|parked| parked.tabs.iter()),
                )
                .map(|tab| tab.id + 1)
                .max()
                .unwrap_or(next_tab_id)
                .max(next_tab_id);
            let restore_context = crate::workspace::view_persistence::SurfaceRestoreContext {
                blocks: &blocks,
                agent_blocks: &agent_blocks,
                host_bindings: &host_bindings,
                tab_work_items: &restored_tab_work_items,
                document: &restored_document,
                theme,
                ui_font,
            };
            let front = WorkspaceView::restore_surface(
                session.tabs,
                session.active_tab_id,
                session.active_pane_uuid,
                true,
                &restore_context,
                &mut next_tab_id,
                &mut pending_host_reattach,
                ctx,
            );
            tabs = front.tabs;
            split_tree = front.split_tree;
            active_tab_id = front.active_tab_id;
            active_pane_id = front.active_pane_id;
            for parked in restored_document.parked_workspace_tabs.clone() {
                let surface = WorkspaceView::restore_surface(
                    parked.tabs,
                    parked.active_tab_id,
                    parked.active_pane_uuid,
                    false,
                    &restore_context,
                    &mut next_tab_id,
                    &mut pending_host_reattach,
                    ctx,
                );
                let mut workspace_tab = WorkspaceTab::fresh(parked.id, parked.name);
                if let Some(ui) = restored_document
                    .surface_ui
                    .get(&parked.id)
                    .and_then(|json| {
                        serde_json::from_str::<crate::workspace::workspace_tab::SurfaceUiState>(json).ok()
                    })
                {
                    workspace_tab.ui = ui;
                }
                workspace_tab.panes = surface.tabs;
                workspace_tab.split_tree = workspace_tab
                    .ui
                    .layout
                    .clone()
                    .and_then(|layout| layout.without_editor())
                    .filter(|layout| {
                        layout.panes().iter().all(|id| {
                            *id == crate::workspace::pane_layout::EDITOR_PANE_ID
                                || workspace_tab.panes.iter().any(|pane| pane.id == *id)
                        })
                    })
                    .or(surface.split_tree);
                workspace_tab.editor_pane_focused = workspace_tab.ui.editor_focused;
                workspace_tab.active_tab_id = surface.active_tab_id;
                workspace_tab.active_pane_id = surface.active_pane_id;
                restored_parked_workspace_tabs.push(workspace_tab);
            }
        } else {
            // A fresh/projectless window owns no terminal. The project-start
            // surface is the real empty state; a shell is created only after
            // an explicit project or terminal action. The sidebar stays open
            // so login lands on the main view, not a bare canvas.
            restored_chrome.right_panel_open = false;
        }
        // Nothing to come back to: the start screen always has its sidebar,
        // whatever an earlier window saved.
        let starts_empty = cfg!(not(target_family = "wasm"))
            && split_tree.is_none()
            && restored_parked_workspace_tabs.is_empty()
            && restored_open_project_roots.is_empty();
        let active_workspace_tab_id = restored_document
            .active_workspace_tab_id
            .filter(|id| {
                !restored_parked_workspace_tabs
                    .iter()
                    .any(|workspace_tab| workspace_tab.id == *id)
            })
            .unwrap_or(1);
        let known_workspace_tab_ids = std::iter::once(active_workspace_tab_id)
            .chain(restored_parked_workspace_tabs.iter().map(|tab| tab.id))
            .collect::<Vec<_>>();
        let mut workspace_tab_order = restored_document
            .workspace_tab_order
            .iter()
            .copied()
            .filter(|id| known_workspace_tab_ids.contains(id))
            .fold(Vec::new(), |mut order, id| {
                if !order.contains(&id) {
                    order.push(id);
                }
                order
            });
        for id in &known_workspace_tab_ids {
            if !workspace_tab_order.contains(id) {
                workspace_tab_order.push(*id);
            }
        }
        let next_workspace_tab_id = known_workspace_tab_ids.iter().max().map_or(2, |id| id + 1);

        let left_width = restored_chrome
            .left_panel_width
            .filter(|width| (width - crate::theme::PREVIOUS_LEFT_PANEL_WIDTH).abs() > 0.5)
            .unwrap_or(DEFAULT_LEFT_PANEL_WIDTH);
        let right_width = restored_chrome
            .right_panel_width
            .unwrap_or(DEFAULT_RIGHT_PANEL_WIDTH)
            .max(MIN_RIGHT_PANEL_WIDTH);
        let workspace_view_id = ctx.view_id();

        let mut surface_registry = SurfaceRegistry::new();
        let parked_panes = restored_parked_workspace_tabs
            .iter()
            .flat_map(|workspace_tab| workspace_tab.panes.iter());
        for tab in tabs.iter().chain(parked_panes) {
            let descriptor = tab.pane.surface_descriptor(ctx);
            debug_assert_eq!(descriptor.id, tab.surface_id);
            if let Err(error) = surface_registry
                .register(descriptor, WorkspaceRuntimeSurface::Pane(tab.pane.clone()))
            {
                log::error!("[workspace-surface] failed to register restored surface: {error}");
            }
        }

        // The panel's Resizable state is created up front so the panel view can
        // read its live width at render time (width-aware text truncation).
        let left_panel_state = resizable_state_handle(left_width);

        // Create LeftPanelView via add_typed_action_view so the structural
        // parent link (LeftPanelView → WorkspaceView) is recorded immediately
        // in the presenter's parent map.  Its own constructor creates the two
        // InputEditor children with LeftPanelView as their structural parent.
        let lp_state = left_panel_state.clone();
        let left_panel_view = ctx.add_typed_action_view(|lp_ctx| {
            LeftPanelView::new(lp_ctx, workspace_view_id, ui_font, theme, lp_state)
        });

        let project_sidebar_model = ctx.add_model(|_| ProjectSidebarModel::new());
        let psm = project_sidebar_model.clone();
        let git_panel_state = std::rc::Rc::new(std::cell::RefCell::new(
            crate::workspace::project_sidebar::GitPanelState::default(),
        ));
        let sidebar_git_panel = git_panel_state.clone();
        let project_sidebar_view = ctx.add_typed_action_view(|vc| {
            ProjectSidebarView::new(
                psm,
                workspace_view_id,
                theme,
                ui_font,
                mono_font,
                sidebar_git_panel,
                vc,
            )
        });

        let workspace_root = tabs
            .iter()
            .find(|tab| tab.id == active_tab_id)
            .or_else(|| tabs.first())
            .map(|tab| {
                tab.project_root
                    .clone()
                    .unwrap_or_else(|| tab.pane.cwd(ctx))
            })
            .filter(|root| !root.as_os_str().is_empty())
            .or_else(|| restored_open_project_roots.last().cloned())
            .unwrap_or_else(default_pane_cwd);
        let workspace_project =
            Project::new_for_organisation(&organisation_id, workspace_root.clone(), 0);
        let document_surface =
            SurfaceDescriptor::project_singleton(workspace_project.id, SurfaceKind::Editor);
        let document_surface_id = document_surface.id;
        if let Err(error) = surface_registry.register(
            document_surface,
            WorkspaceRuntimeSurface::ProjectEditor(project_sidebar_view.clone()),
        ) {
            log::error!("[workspace-surface] failed to register project editor: {error}");
        }
        // Develop snapshots contain one unified surface graph. Prefer it when
        // it references the editor so restore keeps the editor's original
        // position and split proportions instead of appending a new editor
        // pane beside the active terminal.
        if restored_document.center_open
            && restored_layouts
                .active()
                .is_some_and(|layout| layout.built_in == Some(BuiltInLayout::Develop))
        {
            if let Some(layout) = restored_layouts.active() {
                let active_surface = layout.active_surface_id;
                let restored_surface_tree = layout.root.clone();
                let surface_to_pane = |surface_id: SurfaceId| {
                    if surface_id == document_surface_id {
                        return Some(EDITOR_PANE_ID);
                    }
                    tabs.iter()
                        .find_map(|tab| (tab.surface_id == surface_id).then_some(tab.id))
                };
                if let Some(restored_panes) = PaneLayout::from_surface_layout(
                    &restored_surface_tree,
                    surface_to_pane,
                    active_surface,
                ) {
                    if restored_panes.contains(EDITOR_PANE_ID) {
                        split_tree = Some(restored_panes);
                    }
                }
            }
        }
        let restored_active_work_item_id = restored_tab_work_items
            .get(&active_tab_id)
            .map(|item| item.work_item_id);
        let restored_active_shaping = restored_tab_work_items
            .get(&active_tab_id)
            .map(|item| item.shaping.clone())
            .unwrap_or_default();
        let restored_work = restored_workspace_work_items
            .iter()
            .cloned()
            .filter(|work| work.project_id == workspace_project.id)
            // This deterministic identity belonged to the pre-production
            // Organization Billing demo. Never resurrect it as user work,
            // even if an earlier build wrote canonical events for it.
            .filter(|work| !is_legacy_agentic_fixture(workspace_project.id, work.id))
            .filter(|work| {
                restored_active_work_item_id.is_none_or(|work_item_id| work.id == work_item_id)
            })
            .max_by_key(|work| work.updated_at_unix_ms);
        let workspace_work_item_id = restored_active_work_item_id
            .or_else(|| restored_work.as_ref().map(|work| work.id))
            .unwrap_or_else(|| {
                WorkItemId(Uuid::new_v5(&workspace_project.id.0, b"work-item:primary"))
            });
        if !restored_tab_work_items.contains_key(&active_tab_id) {
            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_tab_id) {
                tab.work_item_id = Some(workspace_work_item_id);
            }
        }
        let principal_id = ActorRef::principal_agent(workspace_project.id).id;
        let canonical_events = restored_canonical_workspace_events
            .iter()
            .cloned()
            .filter(|event| {
                event.project_id == workspace_project.id
                    && event.work_item_id == workspace_work_item_id
            })
            .collect::<Vec<_>>();
        let workspace_canonical_revision = canonical_events
            .last()
            .map(|event| event.sequence)
            .unwrap_or(0);
        let canonical_projection_events = canonical_events
            .iter()
            .cloned()
            .filter_map(|event| {
                dragent_session_protocol::workspace::project_envelope_event(event, principal_id)
            })
            .collect::<Vec<_>>();
        let workspace_state = if restored_work.is_some() {
            WorkspaceState::restore(
                workspace_project.clone(),
                restored_work,
                if canonical_projection_events.is_empty() {
                    restored_workspace_events.clone()
                } else {
                    canonical_projection_events
                },
            )
        } else {
            WorkspaceState::new(workspace_project.clone())
        };
        let mut workspace_execution_runtime = WorkspaceExecutionRuntime::default();
        workspace_execution_runtime.restore_history(canonical_events.iter());
        let workspace_recovery_warnings = workspace_execution_runtime
            .recover_interrupted_local_sessions(
                canonical_events.iter(),
                &workspace_state,
                &workspace_project.root,
            );
        for warning in &workspace_recovery_warnings {
            log::warn!("[workspace-execution] {warning}");
        }
        let workspace_recovery_notice = (!workspace_recovery_warnings.is_empty()).then(|| {
            let count = workspace_recovery_warnings.len();
            format!(
                "{count} interrupted execution{} could not continue safely. {} checkpoint and Attention state were preserved.",
                if count == 1 { "" } else { "s" },
                if count == 1 { "Its" } else { "Their" },
            )
        });
        let mut register_work_surface = |kind| {
            let descriptor = SurfaceDescriptor::work_item_singleton(
                workspace_project.id,
                workspace_work_item_id,
                kind,
            );
            let id = descriptor.id;
            if let Err(error) =
                surface_registry.register(descriptor, WorkspaceRuntimeSurface::WorkSurface)
            {
                log::error!("[workspace-surface] failed to register work surface: {error}");
            }
            id
        };
        let work_surface_ids = WorkSurfaceIds {
            conversation: register_work_surface(SurfaceKind::PrincipalConversation),
            brief: register_work_surface(SurfaceKind::WorkBrief),
            organization: register_work_surface(SurfaceKind::OrganizationMap),
            role_detail: register_work_surface(SurfaceKind::RoleDetail),
            activity: register_work_surface(SurfaceKind::Activity),
            attention: register_work_surface(SurfaceKind::Attention),
            tests: register_work_surface(SurfaceKind::Tests),
            artifact: register_work_surface(SurfaceKind::Artifact),
        };
        let mut parked_workspace_work = HashMap::new();
        let parked_panes = restored_parked_workspace_tabs
            .iter()
            .flat_map(|workspace_tab| workspace_tab.panes.iter());
        for tab in tabs
            .iter()
            .filter(|tab| tab.id != active_tab_id)
            .chain(parked_panes)
        {
            let Some(work_item_id) = tab.work_item_id else {
                continue;
            };
            // Project identity follows the tab's stable folder scope, never a
            // terminal's mutable cwd. Otherwise a restored tab whose shell ran
            // `cd` can lose its persisted events and look like an unused draft.
            let project = Project::new_for_organisation(
                &organisation_id,
                tab.project_root
                    .clone()
                    .unwrap_or_else(|| tab.pane.cwd(ctx)),
                0,
            );
            let restored_tab_work = restored_workspace_work_items
                .iter()
                .find(|work| work.project_id == project.id && work.id == work_item_id)
                .cloned();
            let tab_canonical_events = restored_canonical_workspace_events
                .iter()
                .filter(|event| {
                    event.project_id == project.id && event.work_item_id == work_item_id
                })
                .cloned()
                .collect::<Vec<_>>();
            let principal_id = ActorRef::principal_agent(project.id).id;
            let projection_events = tab_canonical_events
                .iter()
                .cloned()
                .filter_map(|event| {
                    dragent_session_protocol::workspace::project_envelope_event(event, principal_id)
                })
                .collect::<Vec<_>>();
            let state = if restored_tab_work.is_some() {
                WorkspaceState::restore(
                    project.clone(),
                    restored_tab_work,
                    if projection_events.is_empty() {
                        restored_workspace_events.clone()
                    } else {
                        projection_events
                    },
                )
            } else {
                WorkspaceState::new(project.clone())
            };
            let mut execution_runtime = WorkspaceExecutionRuntime::default();
            execution_runtime.restore_history(tab_canonical_events.iter());
            let mut register_parked_surface = |kind| {
                let descriptor =
                    SurfaceDescriptor::work_item_singleton(project.id, work_item_id, kind);
                let id = descriptor.id;
                if let Err(error) =
                    surface_registry.register(descriptor, WorkspaceRuntimeSurface::WorkSurface)
                {
                    log::error!("[workspace-surface] failed to register work surface: {error}");
                }
                id
            };
            let presentation = restored_tab_work_items.get(&tab.id);
            parked_workspace_work.insert(
                work_item_id,
                ParkedWorkspaceWork {
                    surface_ids: WorkSurfaceIds {
                        conversation: register_parked_surface(SurfaceKind::PrincipalConversation),
                        brief: register_parked_surface(SurfaceKind::WorkBrief),
                        organization: register_parked_surface(SurfaceKind::OrganizationMap),
                        role_detail: register_parked_surface(SurfaceKind::RoleDetail),
                        activity: register_parked_surface(SurfaceKind::Activity),
                        attention: register_parked_surface(SurfaceKind::Attention),
                        tests: register_parked_surface(SurfaceKind::Tests),
                        artifact: register_parked_surface(SurfaceKind::Artifact),
                    },
                    canonical_revision: tab_canonical_events
                        .last()
                        .map(|event| event.sequence)
                        .unwrap_or(0),
                    state,
                    execution_runtime,
                    checkpoint_notice: None,
                    launch_pending: false,
                    launch_pending_since: None,
                    principal_coordination_pending: false,
                    principal_coordination_pending_since: None,
                    principal_coordination_epoch: 0,
                    principal_escalation_queue: VecDeque::new(),
                    principal_plan_actions_queue: VecDeque::new(),
                    execution_poll_scheduled: false,
                    retry_wakeup_scheduled: false,
                    selected_agent_task: None,
                    selected_agent_attempt: None,
                    agent_timeline_expanded: false,
                    tab_open: presentation.is_some_and(|item| item.open),
                    tab_active: presentation.is_some_and(|item| item.active),
                    view: WorkItemView::from_persistence_key(
                        presentation.and_then(|item| item.view.as_deref()),
                    ),
                    dock_visible: presentation
                        .and_then(|item| item.dock_visible)
                        .unwrap_or(false),
                    dock_maximized: presentation
                        .and_then(|item| item.dock_maximized)
                        .unwrap_or(false),
                    composer_attachments: Vec::new(),
                    composer_notice: None,
                    principal_pending: false,
                    // Shaping progress saved with the session survives a
                    // restart (or a crash) with the work item.
                    principal_shape_approved: presentation
                        .is_some_and(|item| item.shaping.shape_approved),
                    force_proposal: false,
                    requirements_complete: presentation
                        .is_some_and(|item| item.shaping.requirements_complete),
                    turn_memory: presentation
                        .map(|item| item.shaping.turn_memory.clone())
                        .unwrap_or_default(),
                    principal_errors: Vec::new(),
                    principal_request_epoch: 0,
                    interrupted_turn: presentation
                        .and_then(|item| item.shaping.interrupted_turn.clone()),
                },
            );
        }
        let settings_root = workspace_root.clone();
        let settings_view = ctx.add_typed_action_view(|sv_ctx| {
            SettingsView::new(sv_ctx, workspace_view_id, ui_font, settings_root)
        });
        #[cfg(not(target_family = "wasm"))]
        let automations_view = ctx.add_typed_action_view(|page_ctx| {
            crate::automations::AutomationsView::new(page_ctx, ui_font, mono_font, theme)
        });
        #[cfg(not(target_family = "wasm"))]
        let pull_requests_view = ctx.add_typed_action_view(|c| {
            crate::pull_requests::PullRequestsView::new(c, ui_font, mono_font, theme)
        });
        #[cfg(not(target_family = "wasm"))]
        let teams_view = ctx.add_typed_action_view(|page_ctx| {
            crate::teams::TeamsView::new(page_ctx, ui_font, mono_font, theme)
        });
        #[cfg(not(target_family = "wasm"))]
        let tasks_view = ctx.add_typed_action_view(|page_ctx| {
            crate::tasks_page::TasksView::new(page_ctx, ui_font, mono_font, theme)
        });

        let share_email_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Emails",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "share_email".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let ports_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Port (e.g. 3000)",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "ports_port".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let attention_response_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Type your answer…",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "attention_response".to_string(),
                },
                ed_ctx.focus_handle(),
            ).into_prompt()
        });
        let explorer_prompt_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Name",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "explorer_entry_name".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let project_start_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Repository URL or SSH destination",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "project_start".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let clone_url_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Repository URL…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "add_project_clone_url".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let clone_location_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Project directory…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "clone_location".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let create_project_name_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "my-project",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "create_project_name".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let project_group_name_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Group name…",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "project_group_name".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let project_rename_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Project name…",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "project_rename".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let project_dev_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "e.g. npm run dev",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "project_dev_command".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let setup_cleanup_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "e.g. docker compose down -v",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "setup_cleanup_command".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let create_project_location_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Location…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "create_project_location".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let worktree_branch_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "feature-branch",
                ui_font,
                crate::theme::text_size(UI_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "new_worktree_branch".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let prompt_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "Ask Dragent…",
                mono_font,
                crate::theme::text_size(crate::theme::INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "project_prompt".to_string(),
                    max_height: 140,
                },
                ed_ctx.focus_handle(),
            ).into_prompt();
            editor.set_agent_mode(true, ed_ctx);
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        #[cfg(not(target_family = "wasm"))]
        let review_instructions_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Review instructions…",
                mono_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "review_instructions".into(),
                    max_height: 220,
                },
                ed_ctx.focus_handle(),
            ).into_prompt()
        });
        let prompt_link_search_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Search issues or pull requests…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "prompt_link_search".to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let workspace_tab_rename_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Rename tab…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::RenameWorkspaceTab(0),
                ed_ctx.focus_handle(),
            )
        });
        if !restored_document.prompt_text.is_empty() {
            let draft = restored_document.prompt_text.clone();
            ctx.update_view(&prompt_editor, |editor, editor_ctx| {
                editor.set_text(&draft, editor_ctx)
            });
        }
        let prompt_branch_search_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "Search branches…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "prompt_branch_search".to_string(),
                },
                ed_ctx.focus_handle(),
            );
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        let publish_repository_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "owner/repository",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "publish_repository".to_string(),
                },
                ed_ctx.focus_handle(),
            );
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        let publish_remote_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "origin",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "publish_remote".to_string(),
                },
                ed_ctx.focus_handle(),
            );
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        let creation_commit_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "Commit message…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "creation_commit".to_string(),
                },
                ed_ctx.focus_handle(),
            );
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        let prompt_agent_search_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "Search agents…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "prompt_agent_search".to_string(),
                },
                ed_ctx.focus_handle(),
            );
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        let search_palette_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                crate::workspace::search_palette_view::PLACEHOLDER,
                ui_font,
                crate::theme::type_scale::large(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: crate::workspace::search_palette_view::EDITOR_KEY.to_string(),
                },
                ed_ctx.focus_handle(),
            )
        });
        let past_sessions_search_editor = ctx.add_typed_action_view(|ed_ctx| {
            let mut editor = InputEditor::new(
                "Search past sessions…",
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "past_sessions_search".to_string(),
                },
                ed_ctx.focus_handle(),
            );
            editor.cursor_style_override = Some(crate::console::editor_settings::CursorStyle::Bar);
            editor
        });
        let shape_composer_editor = ctx.add_typed_action_view(|ed_ctx| {
            // Exact terminal-agent input geometry: mono font at INPUT_FONT_SIZE
            // with TerminalCommand mode so cursor/placeholder placement,
            // growing (up to 336), copy/paste and canvas all match.
            let mut editor = InputEditor::new(
                "Add context, constraints, or examples…",
                mono_font,
                crate::theme::text_size(crate::theme::INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::TerminalCommand,
                ed_ctx.focus_handle(),
            ).into_prompt();
            editor.set_agent_mode(true, ed_ctx);
            editor
        });
        let shape_record_editor = ctx.add_typed_action_view(|ed_ctx| {
            InputEditor::new(
                "Describe this item…",
                ui_font,
                crate::theme::type_scale::small(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "shape_record_editor".to_string(),
                    max_height: 150,
                },
                ed_ctx.focus_handle(),
            )
        });
        let document_root = if restored_document.root.is_dir() {
            restored_document.root.clone()
        } else {
            workspace_root.clone()
        };
        ctx.update_model(&project_sidebar_model, |model, _| {
            model.configure_recovery(
                document_root.clone(),
                restored_working_copies,
                restored_document.expanded_directories.clone(),
            );
        });
        let language_server_catalog = Arc::new(LanguageServerCatalog::load());
        let (document_tree_watch_tx, document_tree_watch_rx) = async_channel::unbounded();

        let agentic_workspace_enabled = crate::workspace_features::agentic_workspace_enabled(
            crate::settings::AppSettings::global()
                .agent
                .agentic_workspace_enabled,
        );
        let active_work_presentation = restored_tab_work_items.get(&active_tab_id);
        let restored_work_item_view = WorkItemView::from_persistence_key(
            active_work_presentation
                .and_then(|item| item.view.as_deref())
                .or(restored_document.work_item_view.as_deref()),
        );
        let restored_work_item_open = active_work_presentation
            .map(|item| item.open)
            .unwrap_or(restored_document.work_item_open);
        let restored_work_item_active = restored_work_item_open
            && active_work_presentation
                .map(|item| item.active)
                .unwrap_or(restored_document.work_item_active);
        let restored_dock_visible = active_work_presentation
            .and_then(|item| item.dock_visible)
            .unwrap_or(restored_document.dock_visible);
        let restored_dock_maximized = active_work_presentation
            .and_then(|item| item.dock_maximized)
            .unwrap_or(restored_document.dock_maximized);
        let project_start_recent_projects = workspace_trust.recent_roots();
        let project_start_recent_ssh_hosts = workspace_trust.recent_ssh_hosts();
        let project_start_ssh_config_hosts = crate::workspace::ssh::ssh_config_hosts();
        // Last run's sidebar git state, so branches and +/− counts paint on
        // the first frame (refreshed live right after). Folders deleted
        // since are dropped.
        let remembered_git: HashMap<std::path::PathBuf, crate::workspace::worktree_status::WorktreeGitStatus> =
            crate::workspace::worktree_status::load_saved_statuses()
                .into_iter()
                .filter(|(root, _)| crate::remote_fs::is_remote(root) || root.is_dir())
                .collect();
        log::info!(
            "[startup] sidebar git state remembered for {} worktrees",
            remembered_git.len()
        );
    RestoredLocals {
        organisation_id,
        ui_font,
        mono_font,
        persistence_writer,
        project_start_visible,
        restored_document,
        restored_open_project_roots,
        workspace_trust,
        restored_prompt_agent,
        restored_selected_worktree,
        restored_prompt_branch,
        restored_blocks,
        restored_agent_blocks,
        restored_layouts,
        layout_migration_pending,
        restored_active_document,
        restored_open_documents,
        tabs,
        active_tab_id,
        next_tab_id,
        active_pane_id,
        pending_host_reattach,
        split_tree,
        restored_parked_workspace_tabs,
        restored_chrome,
        theme,
        starts_empty,
        active_workspace_tab_id,
        workspace_tab_order,
        next_workspace_tab_id,
        right_width,
        workspace_view_id,
        surface_registry,
        left_panel_state,
        left_panel_view,
        project_sidebar_model,
        git_panel_state,
        project_sidebar_view,
        document_surface_id,
        restored_active_shaping,
        workspace_work_item_id,
        workspace_canonical_revision,
        workspace_state,
        workspace_execution_runtime,
        workspace_recovery_notice,
        work_surface_ids,
        parked_workspace_work,
        settings_view,
        automations_view,
        pull_requests_view,
        teams_view,
        tasks_view,
        share_email_editor,
        ports_editor,
        attention_response_editor,
        explorer_prompt_editor,
        project_start_editor,
        clone_url_editor,
        clone_location_editor,
        create_project_name_editor,
        project_group_name_editor,
        project_rename_editor,
        project_dev_editor,
        setup_cleanup_editor,
        create_project_location_editor,
        worktree_branch_editor,
        prompt_editor,
        review_instructions_editor,
        prompt_link_search_editor,
        workspace_tab_rename_editor,
        prompt_branch_search_editor,
        publish_repository_editor,
        publish_remote_editor,
        creation_commit_editor,
        prompt_agent_search_editor,
        search_palette_editor,
        past_sessions_search_editor,
        shape_composer_editor,
        shape_record_editor,
        document_root,
        language_server_catalog,
        document_tree_watch_tx,
        document_tree_watch_rx,
        agentic_workspace_enabled,
        restored_work_item_view,
        restored_work_item_open,
        restored_work_item_active,
        restored_dock_visible,
        restored_dock_maximized,
        project_start_recent_projects,
        project_start_recent_ssh_hosts,
        project_start_ssh_config_hosts,
        remembered_git
    }
}
