//! `LeftPanelView` entity/view/action impls (moved from `left_panel`).

use super::*;
use super::panel::render_left_panel;

impl Entity for LeftPanelView {
    type Event = LeftPanelEvent;
}

impl LeftPanelView {
    /// Only the pane the person actually opened counts as seen. Clicking a
    /// workspace must not clear Review dots on its other tabs.
    pub(crate) fn acknowledge_pane_activity(&mut self, pane_id: uuid::Uuid) {
        for tab in &mut self.tabs {
            if tab.agents.iter().any(|agent| agent.pane_id == pane_id) {
                tab.acknowledge_pane_activity(pane_id);
            }
        }
    }

    pub fn new(
        ctx: &mut ViewContext<Self>,
        workspace_view_id: EntityId,
        ui_font: FamilyId,
        theme: Theme,
        panel_state: warpui::elements::ResizableStateHandle,
    ) -> Self {
        // Create editors as TypedActionView children so they are parented to
        // this view in the presenter's structural hierarchy.  This ensures
        // their deferred WorkspaceAction dispatches (CommitRenameTab,
        // CancelRenameTab, SidebarSearchInput) correctly bubble up:
        //   InputEditor → LeftPanelView → WorkspaceView
        let sidebar_search_editor = ctx.add_typed_action_view(|ctx| {
            crate::workspace::InputEditor::new(
                "Search tabs...",
                ui_font,
                crate::theme::type_scale::small(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                crate::workspace::InputMode::Search,
                ctx.focus_handle(),
            )
        });
        let sidebar_rename_editor = ctx.add_typed_action_view(|ctx| {
            crate::workspace::InputEditor::new(
                "Rename Tab…",
                ui_font,
                crate::theme::type_scale::large(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                crate::workspace::InputMode::RenameTab(0),
                ctx.focus_handle(),
            )
        });
        {
            use warpui::SingletonEntity;
            let auth = crate::auth::AuthManager::handle(ctx);
            ctx.observe(&auth, |_, _, ctx| ctx.notify());
            let account = crate::settings::AccountStore::handle(ctx);
            ctx.observe(&account, |_, _, ctx| ctx.notify());
            let orgs = crate::settings::OrgStore::handle(ctx);
            ctx.observe(&orgs, |_, _, ctx| ctx.notify());
            let context = crate::organisation_context::OrganisationContext::handle(ctx);
            ctx.observe(&context, |_, _, ctx| ctx.notify());
        }
        Self {
            workspace_view_id,
            ui_font,
            theme,
            tabs: Vec::new(),
            projects: Vec::new(),
            hidden_projects: Vec::new(),
            active_tab_id: None,
            setup_card: None,
            launch_profiles: Vec::new(),
            project_actions: Vec::new(),
            scripts_root: None,
            scripts_collapsed: false,
            dev_script_fallback: None,
            sidebar_focus: SidebarFocus::None,
            sidebar_menu_tab_id: None,
            sidebar_group_menu: None,
            group_color_submenu_open: false,
            sidebar_view_mode: SidebarViewMode::List,
            sidebar_search_editor,
            sidebar_rename_editor,
            tab_mouse_states: RefCell::new(HashMap::new()),
            tab_drag_states: RefCell::new(HashMap::new()),
            sidebar_mouse_states: RefCell::new(HashMap::new()),
            collapsed_project_groups: HashSet::new(),
            collapsed_workspace_groups: HashSet::new(),
            coordination: Vec::new(),
            collapsed_coordination: HashSet::new(),
            pinned_coordination: Vec::new(),
            coordination_order: Vec::new(),
            coordination_member_order: HashMap::new(),
            coordination_drag_states: RefCell::new(HashMap::new()),
            workspace_group_drag_states: RefCell::new(HashMap::new()),
            project_child_order: HashMap::new(),
            sidebar_drag_preview: None,
            sidebar_drag_target_state: Arc::new(Mutex::new(None)),
            project_drag_states: RefCell::new(HashMap::new()),
            project_drag_preview: None,
            project_order: Vec::new(),
            pinned_project_roots: Vec::new(),
            pinned_workspace_roots: Vec::new(),
            projects_collapsed: false,
            hidden_projects_collapsed: true,
            projects_search_expanded: false,
            sidebar_sort: SidebarSortMode::Manual,
            project_sort: ProjectSortMode::Manual,
            working_on_top: true,
            machine_filter: super::super::machine_sidebar::MachineFilter::All,
            sort_menu_open: false,
            toggled_lanes: HashSet::new(),
            sidebar_times: super::super::sidebar_order::SidebarTimes::load(),
            spinner_tick_gen: 0,
            script_spin_frame: 0,
            activity_notifications: HashMap::new(),
            left_panel_scroll_state: ClippedScrollStateHandle::default(),
            panel_state,
            window_id: ctx.window_id(),
            org_menu_open: false,
        }
    }

    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        ctx.update_view(
            &self.sidebar_search_editor,
            |editor: &mut crate::workspace::InputEditor, ectx| editor.set_theme(theme, ectx),
        );
        ctx.update_view(
            &self.sidebar_rename_editor,
            |editor: &mut crate::workspace::InputEditor, ectx| editor.set_theme(theme, ectx),
        );
        ctx.notify();
    }

    /// Poll durable provider events off-thread. No PTY output heuristic and no
    /// per-frame disk reads; only changed statuses invalidate the sidebar.
    pub(crate) fn tick_agent_spinner(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_secs(1)),
            move |view, _, ctx| {
                if view.spinner_tick_gen != generation {
                    return;
                }
                use super::super::worktree_status::WorktreeAgentStatus;
                let panes: Vec<_> = view
                    .tabs
                    .iter()
                    .flat_map(|tab| tab.agents.iter())
                    .filter(|agent| agent.cli)
                    .map(|agent| {
                        (
                            agent.pane_id,
                            view.activity_notifications.contains_key(&agent.pane_id),
                            matches!(
                                agent.status,
                                WorktreeAgentStatus::Review | WorktreeAgentStatus::Failed
                            ),
                        )
                    })
                    .collect();
                // A running script action spins on the same tick: advance
                // its frame, and keep the loop alive while one runs even
                // with no agent pane to poll.
                view.script_spin_frame = view.script_spin_frame.wrapping_add(1);
                let script_running = view.project_actions.iter().any(|action| action.running);
                if script_running {
                    ctx.notify();
                }
                if panes.is_empty() {
                    if script_running {
                        view.tick_agent_spinner(generation, ctx);
                    } else {
                        view.spinner_tick_gen = 0;
                    }
                    return;
                }
                let (tx, rx) = futures::channel::oneshot::channel();
                crate::bg::detach(move || {
                    use dragent_host::agent_sessions::{
                        activity_seen, activity_seen_or, load_activity,
                    };
                    let events: HashMap<_, _> = panes
                        .into_iter()
                        .map(|(pane, known, in_review)| {
                            let event = load_activity(pane);
                            // What a finished turn said, for its notification.
                            let reply = event
                                .as_ref()
                                .filter(|event| event.event == "Stop")
                                .and_then(|_| dragent_host::agent_sessions::load_reply(pane))
                                .map(|reply| reply.text);
                            // The first look at a session asks what was seen; so
                            // does a finish waiting for review, which the person
                            // may have looked at elsewhere (their phone).
                            let seen = match (&event, known) {
                                (Some(event), false) => Some(activity_seen_or(pane, event.at_ms)),
                                (Some(_), true) if in_review => activity_seen(pane),
                                _ => None,
                            };
                            (pane, (event, seen, known, reply))
                        })
                        .collect();
                    let _ = tx.send(events);
                });
                ctx.spawn(rx, move |view, events, ctx| {
                    if view.spinner_tick_gen != generation {
                        return;
                    }
                    let mut changed = false;
                    let mut notifications = Vec::new();
                    // Finished turns this pass, forwarded to the workspace so
                    // its settle hooks (run_on_settle / stop_on_settle) fire.
                    // A CLI agent's turn ends with a provider hook report, not
                    // a terminal block completion, so this is the only live
                    // path that sees it.
                    let mut settled = Vec::new();
                    if let Ok(events) = events {
                        use super::super::worktree_status::WorktreeAgentStatus as Status;
                        for tab in &mut view.tabs {
                            for agent in &mut tab.agents {
                                if !agent.cli {
                                    continue;
                                }
                                let (event, seen, known_before, reply) =
                                    events.get(&agent.pane_id).map_or(
                                        (None, None, false, None),
                                        |(event, seen, known, reply)| {
                                            (event.as_ref(), *seen, *known, reply.as_deref())
                                        },
                                    );
                                let mut new_event = false;
                                if let Some(event) = event {
                                    let stamp =
                                        (event.generation, event.at_ms, event.event.clone());
                                    let previous = view
                                        .activity_notifications
                                        .insert(agent.pane_id, stamp.clone());
                                    new_event = super::super::worktree_status::is_new_activity(
                                        previous.as_ref(),
                                        &stamp,
                                        seen,
                                    );
                                    if super::super::worktree_status::is_finished_turn(
                                        previous.as_ref(),
                                        &stamp,
                                        seen,
                                    ) {
                                        settled.push((agent.pane_id, event.at_ms as i64));
                                    }
                                    // First snapshot after reconnect is state, not a fresh notification.
                                    if event.notification_after(previous.as_ref()).is_some() {
                                        let kind = match event.event.as_str() {
                                            "PermissionRequest" => {
                                                crate::notifications::Kind::AgentNeedsYou
                                            }
                                            "Failed" => crate::notifications::Kind::AgentError,
                                            _ => crate::notifications::Kind::AgentFinished,
                                        };
                                        let agent_name =
                                            agent.tool.map(|tool| tool.label()).unwrap_or("Agent");
                                        let (title, body) = crate::notifications::agent_alert(
                                            agent_name, &tab.label, kind, reply,
                                        );
                                        notifications.push((
                                            agent.pane_id,
                                            kind,
                                            title,
                                            body,
                                            tab.id,
                                        ));
                                    }
                                }
                                let mut status = agent.status.after_cli_event(
                                    event.map(|event| event.event.as_str()),
                                    new_event,
                                );
                                // No reports at all (the agent loop runs where
                                // its hooks aren't installed, e.g. a Claude Code
                                // background session viewed here): its
                                // terminal drawing is the only sign of work.
                                if event.is_none() {
                                    if let Some(busy) =
                                        crate::terminal::output_activity::busy(agent.pane_id)
                                    {
                                        status = if busy {
                                            Status::Working {
                                                label: String::new(),
                                            }
                                        } else {
                                            Status::Idle
                                        };
                                    }
                                }
                                // Looked at since it finished (on the phone, say): seen.
                                if known_before
                                    && matches!(status, Status::Review | Status::Failed)
                                    && !new_event
                                    && super::super::worktree_status::seen_since(
                                        event.map(|event| event.at_ms),
                                        seen,
                                    )
                                {
                                    status = Status::Idle;
                                }
                                let known = event.is_some();
                                changed |= agent.status != status || agent.activity_known != known;
                                agent.status = status;
                                agent.activity_known = known;
                            }
                            let aggregate =
                                tab.agents.iter().fold(Status::Idle, |status, agent| {
                                    Status::pick_higher(status, agent.status.clone())
                                });
                            changed |= tab.agent_status != aggregate;
                            tab.agent_status = aggregate;
                        }
                    }
                    // Forward finished turns after the snapshot loop (the
                    // tabs are borrowed above): the workspace settles each
                    // pane's hooks once per turn.
                    for (pane, at_ms) in settled {
                        ctx.dispatch_typed_action_deferred(
                            super::super::action::WorkspaceAction::AgentTurnSettled { pane, at_ms },
                        );
                    }
                    // An automation run's agent alerts as that run instead.
                    #[cfg(not(target_family = "wasm"))]
                    if !notifications.is_empty() {
                        use warpui::SingletonEntity;
                        let runtime = crate::automations::AutomationRuntime::handle(ctx);
                        notifications.retain(|(pane, ..)| {
                            !runtime.read(ctx, |runtime, _| runtime.is_run_pane(&pane.to_string()))
                        });
                        // A team's workers report to its lead; only what needs
                        // the person (an approval) or went wrong reaches them.
                        notifications.retain(|(pane, kind, ..)| {
                            *kind != crate::notifications::Kind::AgentFinished
                                || !crate::teams::is_worker(&pane.to_string())
                        });
                    }
                    // A finish the person watched happen (Dragent in front,
                    // this window active) still rings, but its desktop
                    // alert is suppressed below: the state is on screen.
                    // What needs them or failed always alerts.
                    let watching = ctx.windows().app_is_active()
                        && ctx.windows().active_window() == Some(ctx.window_id());
                    for (pane, kind, title, body, _) in notifications {
                        // Every agent alert names its pane: a tap on the
                        // phone opens that tab (and a permission request can
                        // be answered from the notification; the phone offers
                        // Allow / Deny by the alert's kind, not by the pane).
                        // A click on the desktop alert lands on the pane's
                        // tab the same way. A finish watched in the focused
                        // window rings but shows no desktop alert (the
                        // bell carries the state); needs-you and errors
                        // always alert.
                        let suppress =
                            watching && kind == crate::notifications::Kind::AgentFinished;
                        crate::notifications::notify_for_pane(
                            ctx,
                            kind,
                            &title,
                            &body,
                            Some(crate::notifications::pane_alert_data(pane)),
                            Some(pane),
                            suppress,
                        );
                    }
                    // The workspace redraws too: its catalog for the phone
                    // carries these states.
                    if changed {
                        ctx.notify();
                        ctx.emit(LeftPanelEvent::Changed);
                    }
                    view.tick_agent_spinner(generation, ctx);
                });
            },
        );
    }
}

impl View for LeftPanelView {
    fn ui_name() -> &'static str {
        "LeftPanelView"
    }

    /// Called when this view OR one of its children gains focus.
    ///
    /// We use `DescendentFocused` to guard the `SelfFocused` arm so that
    /// programmatic focus (e.g. `FocusSidebarSearch` calling `lp_ctx.focus(…)`)
    /// always lands on a specific child and never on the panel container itself.
    /// When that happens `SelfFocused` would mean nothing sensible — redirect to
    /// the search editor as a safe default.
    fn on_focus(&mut self, focus_ctx: &warpui::FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            // Should not normally happen — LeftPanelView is a container, not a
            // leaf.  As a safe fallback redirect focus to the appropriate editor.
            match self.sidebar_focus {
                SidebarFocus::Rename(_) => {
                    ctx.focus(&self.sidebar_rename_editor);
                }
                _ => {
                    ctx.focus(&self.sidebar_search_editor);
                }
            }
        }
        // DescendentFocused: an editor child already has focus — nothing to do.
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let search_text = self
            .sidebar_search_editor
            .read(app, |e: &crate::workspace::InputEditor, _| {
                e.get_text().to_string()
            });

        let renaming_group = match &self.sidebar_focus {
            SidebarFocus::RenameGroup { root, group } => Some((root.clone(), group.clone())),
            _ => None,
        };
        render_left_panel(
            LeftPanelProps {
                ui_font: self.ui_font,
                theme: &self.theme,
                workspace_view_id: self.workspace_view_id,
                tabs: &self.tabs,
                projects: &self.projects,
                hidden_projects: &self.hidden_projects,
                active_tab_id: self.active_tab_id,
                setup_card: self.setup_card.as_ref(),
                launch_profiles: &self.launch_profiles,
                project_actions: &self.project_actions,
                script_spin_frame: self.script_spin_frame,
                scripts_root: self.scripts_root.as_deref(),
                scripts_collapsed: self.scripts_collapsed,
                dev_script_fallback: self.dev_script_fallback.as_ref(),
                search: &search_text,
                view_mode: self.sidebar_view_mode,
                menu_tab_id: self.sidebar_menu_tab_id,
                sidebar_focus: self.sidebar_focus.clone(),
                search_editor: &self.sidebar_search_editor,
                rename_editor: &self.sidebar_rename_editor,
                renaming_group: renaming_group.as_ref(),
                tab_mouse_states: &self.tab_mouse_states,
                tab_drag_states: &self.tab_drag_states,
                sidebar_mouse_states: &self.sidebar_mouse_states,
                collapsed_project_groups: &self.collapsed_project_groups,
                collapsed_workspace_groups: &self.collapsed_workspace_groups,
                coordination: &self.coordination,
                collapsed_coordination: &self.collapsed_coordination,
                pinned_coordination: &self.pinned_coordination,
                coordination_order: &self.coordination_order,
                coordination_member_order: &self.coordination_member_order,
                coordination_drag_states: &self.coordination_drag_states,
                project_child_order: &self.project_child_order,
                workspace_group_drag_states: &self.workspace_group_drag_states,
                drag_preview: self.sidebar_drag_preview.as_ref(),
                drag_target_state: &self.sidebar_drag_target_state,
                project_drag_states: &self.project_drag_states,
                project_drag_preview: self.project_drag_preview.as_ref(),
                pinned_workspace_roots: &self.pinned_workspace_roots,
                projects_collapsed: self.projects_collapsed,
                hidden_projects_collapsed: self.hidden_projects_collapsed,
                projects_search_expanded: self.projects_search_expanded,
                sort_mode: self.sidebar_sort,
                working_on_top: self.working_on_top,
                machine_filter: &self.machine_filter,
                sort_active: self.sort_menu_open
                    || self.sidebar_sort != SidebarSortMode::Manual
                    || self.project_sort != ProjectSortMode::Manual
                    || self.machine_filter
                        != super::super::machine_sidebar::MachineFilter::All,
                sidebar_times: &self.sidebar_times,
                status_lanes: super::super::sidebar_order::LaneOptions::current(),
                toggled_lanes: &self.toggled_lanes,
                scroll_state: self.left_panel_scroll_state.clone(),
                panel_width: self
                    .panel_state
                    .lock()
                    .ok()
                    .map(|s| s.size())
                    .unwrap_or(260.0),
                window_id: self.window_id,
            },
            app,
        )
    }
}

impl TypedActionView for LeftPanelView {
    type Action = LeftPanelAction;

    fn handle_action(&mut self, action: &LeftPanelAction, ctx: &mut ViewContext<Self>) {
        match action {
            LeftPanelAction::Focus => {
                ctx.focus_self();
            }
            LeftPanelAction::Resize => ctx.notify(),
            LeftPanelAction::ToggleProjectGroup { project_key } => {
                if !self.collapsed_project_groups.remove(project_key) {
                    self.collapsed_project_groups.insert(project_key.clone());
                }
                ctx.notify();
            }
            LeftPanelAction::ToggleWorkspaceGroup { project_key, group } => {
                let key = (project_key.clone(), group.clone());
                if !self.collapsed_workspace_groups.remove(&key) {
                    self.collapsed_workspace_groups.insert(key);
                }
                ctx.notify();
            }
            LeftPanelAction::ToggleCoordinationGroup { team_id } => {
                if !self.collapsed_coordination.remove(team_id) {
                    self.collapsed_coordination.insert(team_id.clone());
                }
                ctx.notify();
            }
            LeftPanelAction::TogglePinCoordinationGroup { team_id } => {
                Self::toggle_pin(&mut self.pinned_coordination, team_id);
                ctx.notify();
            }
            LeftPanelAction::CommitSubgroupDrop {
                project_key,
                source,
                target,
            } => {
                if source != target {
                    // The project's blocks in their current order:
                    // coordination groups, then ungrouped, then folders.
                    let mut order: Vec<String> = self
                        .coordination
                        .iter()
                        .filter(|group| group.project_key.as_deref() == Some(project_key.as_str()))
                        .map(|group| format!("coord:{}", group.team_id))
                        .collect();
                    order.push("ungrouped".to_string());
                    if let Some(project) = self
                        .projects
                        .iter()
                        .find(|project| &project.key == project_key)
                    {
                        order.extend(project.groups.iter().map(|name| format!("folder:{name}")));
                    }
                    let saved = self
                        .project_child_order
                        .get(project_key)
                        .cloned()
                        .unwrap_or_default();
                    order.sort_by_key(|id| {
                        saved
                            .iter()
                            .position(|known| known == id)
                            .unwrap_or(usize::MAX)
                    });
                    if move_onto(&mut order, source, target) {
                        // Folder-to-folder moves also persist in the
                        // project's group order for the next launch.
                        let folder_order: Vec<String> = order
                            .iter()
                            .filter_map(|id| id.strip_prefix("folder:").map(str::to_string))
                            .collect();
                        let both_folders =
                            source.starts_with("folder:") && target.starts_with("folder:");
                        self.project_child_order.insert(project_key.clone(), order);
                        if both_folders {
                            ctx.dispatch_typed_action_deferred(
                                WorkspaceAction::ReorderProjectGroup {
                                    root: std::path::PathBuf::from(project_key),
                                    groups: folder_order,
                                },
                            );
                        }
                    }
                }
                ctx.notify();
            }
            LeftPanelAction::CommitCoordinationMemberDrop {
                team_id,
                source_tab_id,
                target_tab_id,
            } => {
                let mut order: Vec<usize> = self
                    .coordination_member_order
                    .get(team_id)
                    .cloned()
                    .unwrap_or_default();
                if order.is_empty() {
                    if let Some(group) = self
                        .coordination
                        .iter()
                        .find(|group| &group.team_id == team_id)
                    {
                        order = group.members.iter().map(|member| member.tab_id).collect();
                    }
                }
                if move_onto(&mut order, source_tab_id, target_tab_id) {
                    self.coordination_member_order
                        .insert(team_id.clone(), order);
                }
                ctx.notify();
            }
            LeftPanelAction::PreviewWorkspaceDrop(preview) => {
                if self.sidebar_drag_preview != *preview {
                    self.sidebar_drag_preview = preview.clone();
                    ctx.notify();
                }
            }
            LeftPanelAction::CommitWorkspaceDrop {
                source_tab_id,
                project_key,
                destination,
            } => {
                let destination = match destination {
                    Some(SidebarDropDestination::Tab { tab_id, .. }) if tab_id == source_tab_id => {
                        self.sidebar_drag_preview
                            .as_ref()
                            .filter(|preview| {
                                preview.source_tab_id == *source_tab_id
                                    && preview.project_key == *project_key
                            })
                            .map(|preview| preview.destination.clone())
                    }
                    other => other.clone(),
                };
                self.sidebar_drag_preview = None;
                if let Ok(mut target) = self.sidebar_drag_target_state.lock() {
                    *target = None;
                }
                if let Some(destination) = destination {
                    let action = match destination {
                        SidebarDropDestination::Group(group) => {
                            WorkspaceAction::MoveWorkspaceToGroup {
                                tab_id: *source_tab_id,
                                project_root: project_key.into(),
                                group,
                            }
                        }
                        SidebarDropDestination::Tab { tab_id, group } => {
                            WorkspaceAction::ReorderWorkspaceTab {
                                tab_id: *source_tab_id,
                                target_tab_id: tab_id,
                                project_root: project_key.into(),
                                group,
                            }
                        }
                    };
                    ctx.dispatch_typed_action_deferred(action);
                }
                ctx.notify();
            }
            LeftPanelAction::PreviewProjectDrop(preview) => {
                if self.project_drag_preview != *preview {
                    self.project_drag_preview = preview.clone();
                    ctx.notify();
                }
            }
            LeftPanelAction::CommitProjectDrop { source, target } => {
                self.project_drag_preview = None;
                if let Some(target) = target.as_ref().filter(|target| *target != source) {
                    ctx.dispatch_typed_action_deferred(WorkspaceAction::ReorderProject {
                        root: source.into(),
                        target_root: target.into(),
                    });
                }
                ctx.notify();
            }
            LeftPanelAction::ToggleProjects => {
                self.projects_collapsed = !self.projects_collapsed;
                if self.projects_collapsed {
                    // Collapsing clears the filter: the list
                    // reopens unfiltered.
                    let editor = self.sidebar_search_editor.clone();
                    ctx.update_view(&editor, |editor, editor_ctx| {
                        editor.set_text("", editor_ctx);
                    });
                }
                ctx.notify();
            }
            LeftPanelAction::ToggleHiddenProjects => {
                self.hidden_projects_collapsed = !self.hidden_projects_collapsed;
                ctx.notify();
            }
            LeftPanelAction::ToggleProjectsSearch => {
                self.projects_search_expanded = !self.projects_search_expanded;
                if self.projects_search_expanded {
                    self.sidebar_focus = SidebarFocus::Search;
                    ctx.focus(&self.sidebar_search_editor);
                } else {
                    let editor = self.sidebar_search_editor.clone();
                    ctx.update_view(&editor, |editor, editor_ctx| {
                        editor.set_text("", editor_ctx);
                    });
                }
                ctx.notify();
            }
            LeftPanelAction::ClearProjectsSearch => {
                let editor = self.sidebar_search_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx);
                });
                ctx.notify();
            }
            LeftPanelAction::ToggleSortMenu => {
                self.sort_menu_open = !self.sort_menu_open;
                ctx.notify();
                ctx.emit(LeftPanelEvent::Changed);
            }
            LeftPanelAction::SetProjectSort(mode) => {
                self.project_sort = *mode;
                let mut projects = std::mem::take(&mut self.projects);
                self.arrange_projects(&mut projects);
                self.projects = projects;
                ctx.notify();
                ctx.emit(LeftPanelEvent::PreferencesChanged);
            }
            LeftPanelAction::SetWorkspaceSort(mode) => {
                self.sidebar_sort = *mode;
                ctx.notify();
                ctx.emit(LeftPanelEvent::PreferencesChanged);
            }
            LeftPanelAction::ToggleStatusLane { project_key, lane } => {
                let key = (project_key.clone(), *lane);
                if !self.toggled_lanes.remove(&key) {
                    self.toggled_lanes.insert(key);
                }
                ctx.notify();
            }
            LeftPanelAction::ToggleWorkingOnTop => {
                self.working_on_top = !self.working_on_top;
                ctx.notify();
                ctx.emit(LeftPanelEvent::PreferencesChanged);
            }
            LeftPanelAction::SetMachineFilter(filter) => {
                if self.machine_filter != *filter {
                    self.machine_filter = filter.clone();
                    ctx.notify();
                    // Saved with the window's sidebar state.
                    ctx.emit(LeftPanelEvent::PreferencesChanged);
                }
            }
        }
    }
}
