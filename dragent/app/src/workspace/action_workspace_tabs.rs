//! Top-level workspace-tab actions (Worktree = workspace > Tab > Panes).
//!
//! Handles `NewWorkspaceTab`, `SelectWorkspaceTab`, `CloseWorkspaceTab` (+
//! confirmed), rename, and strip reorder. Called from the dispatcher
//! (view_actions); same patterns as the pane-tab flow in action_tabs.
//!
//! The ACTIVE surface's state always lives in the `WorkspaceView` live
//! fields, so every pane helper below keeps working untouched — switching
//! only parks the live fields and restores the target's.

use super::agent_launch_picker::{
    picker_effort_at, picker_effort_stops, picker_provider_key, AgentLaunchExtras,
    AgentLaunchPicker,
};
use super::pane::WorkspacePane;
use super::persistence;
use super::project_naming::{default_pane_cwd, worktree_main_checkout};
use super::view::{MachineAccountCache, PaneTab, WorkspaceView};
use super::view_tabs::{apply_sidebar_visibility, refresh_sidebar_projects};
use super::workspace_tab::WorkspaceTab;
use super::{InputEditor, InputEditorEvent, InputMode};
use super::{SidebarFocus, WorkspaceAction};
use crate::process_ext::NoWindow;
use std::time::Duration;

use warpui::r#async::Timer;
use warpui::{TypedActionView, UpdateView, ViewContext};

mod launch;
pub(crate) use launch::{agent_launch_line, apply_picker_launch_flags, prefix_remote_launch_line};

/// How often a launched agent's tab is checked for its CLI being up.
const AGENT_READY_POLL: Duration = Duration::from_millis(150);
/// How long that check waits before running the after-launch steps anyway,
/// so a CLI that never reports still gets what the fixed delay gave it.
const AGENT_READY_TIMEOUT: Duration = Duration::from_secs(3);

impl WorkspaceView {
    pub(crate) fn handle_workspace_tab_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::SleepProjectWorkspace { workspace_id } => {
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.sidebar_menu_tab_id = None;
                    panel_ctx.notify();
                });
                self.sleep_workspace(*workspace_id, ctx);
            }
            WorkspaceAction::CloseProjectWorkspace { workspace_id } => {
                let Some(workspace) = self
                    .workspaces
                    .iter()
                    .find(|workspace| workspace.id == *workspace_id)
                    .cloned()
                else {
                    return;
                };
                let mut running = Vec::new();
                for surface in &workspace.tab_ids {
                    let panes = if *surface == self.active_workspace_tab_id {
                        Some(&self.tabs)
                    } else {
                        self.parked_workspace_tabs
                            .iter()
                            .find(|tab| tab.id == *surface)
                            .map(|tab| &tab.panes)
                    };
                    if let Some(panes) = panes {
                        running.extend(panes.iter().filter_map(|pane| {
                            crate::confirm::foreground_command_for(pane.pane.pane_uuid(ctx))
                        }));
                    }
                }
                if self.closing_worktree_tab.is_some() {
                    return;
                }
                running.sort();
                running.dedup();
                self.pending_close_project_workspace = Some(*workspace_id);
                self.pending_close_workspace_tab =
                    Some((workspace.active_tab_id, running.join(", ")));
                self.close_workspace_tab_error = None;
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.sidebar_menu_tab_id = None;
                    lp_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::SelectProjectWorkspace { workspace_id } => {
                let Some(tab_id) = self
                    .workspaces
                    .iter()
                    .find(|workspace| workspace.id == *workspace_id)
                    .map(|workspace| workspace.active_tab_id)
                else {
                    return;
                };
                if tab_id == self.active_workspace_tab_id {
                    // Already looking at this workspace: only the active pane
                    // counts as seen. Other tabs keep their Review dot until
                    // their own tab is opened.
                    let active_pane = self
                        .tabs
                        .iter()
                        .find(|tab| tab.id == self.active_tab_id)
                        .map(|tab| tab.pane.pane_uuid(ctx));
                    ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                        if let Some(pane) = active_pane {
                            panel.acknowledge_pane_activity(pane);
                        }
                        panel_ctx.notify();
                    });
                    self.project_start_visible = false;
                    self.maybe_create_default_tabs_for_active(ctx);
                    self.update_active_pane(ctx);
                    self.sync_left_panel(ctx);
                    self.save_session(ctx);
                    ctx.notify();
                } else {
                    self.handle_workspace_tab_action(
                        &WorkspaceAction::SelectWorkspaceTab {
                            workspace_tab_id: tab_id,
                        },
                        ctx,
                    );
                }
            }

            WorkspaceAction::NewWorkspaceTab => self.open_new_workspace_tab(None, None, ctx),
            WorkspaceAction::NewShellWorkspaceTab { shell } => {
                self.open_new_workspace_tab_in(None, None, Some(shell.clone()), ctx)
            }
            WorkspaceAction::NewDragentCliTab => {
                self.open_new_workspace_tab(Some("Dragent CLI"), Some("dragent --help"), ctx)
            }
            WorkspaceAction::NewWorkItemTab => self.open_new_work_item_tab(ctx),
            WorkspaceAction::OpenTeamPrompt => self.open_team_prompt(ctx),
            WorkspaceAction::SelectWorkspaceTab { workspace_tab_id } => {
                let workspace_tab_id = *workspace_tab_id;
                if workspace_tab_id == self.active_workspace_tab_id {
                    return;
                }
                if self.closing_worktree_tab.is_some() {
                    return;
                }
                let Some(pos) = self
                    .parked_workspace_tabs
                    .iter()
                    .position(|tab| tab.id == workspace_tab_id)
                else {
                    return;
                };
                self.renaming_workspace_tab = None;
                self.pending_close_workspace_tab = None;
                self.close_workspace_tab_error = None;
                self.store_active_workspace_tab();
                let target = self.parked_workspace_tabs.remove(pos);
                self.restore_workspace_tab(target, ctx);
                // An emptied surface shows the project start screen; any
                // surface with panes shows the workspace.
                self.project_start_visible = self.tabs.is_empty();
                self.new_tab_picker_open = false;
                self.prompt_menu = None;
                self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
                self.restore_document_owner_tab(self.active_tab_id, ctx);
                self.set_active_terminal_sticky_headers(true, ctx);
                self.update_active_pane(ctx);
                self.refresh_all_tab_titles(ctx);
                self.sync_window_title(ctx);
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.sidebar_menu_tab_id = None;
                    lp.sidebar_focus = SidebarFocus::None;
                    lp_ctx.notify();
                });
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                // First activation of this workspace: default tabs.
                self.maybe_create_default_tabs_for_active(ctx);
                self.refresh_prompt_agents(ctx);
                ctx.notify();
            }
            WorkspaceAction::CloseWorkspaceTab { workspace_tab_id } => {
                self.pending_close_project_workspace = None;
                let workspace_tab_id = *workspace_tab_id;
                if self.closing_worktree_tab.is_some() {
                    return;
                }
                let panes: Vec<PaneTab> = if workspace_tab_id == self.active_workspace_tab_id {
                    self.tabs.clone()
                } else if let Some(tab) = self
                    .parked_workspace_tabs
                    .iter()
                    .find(|tab| tab.id == workspace_tab_id)
                {
                    tab.panes.clone()
                } else {
                    return;
                };
                let running: Vec<String> = panes
                    .iter()
                    .filter(|tab| !tab.pane.is_settings())
                    .filter_map(|tab| {
                        crate::confirm::foreground_command_for(tab.pane.pane_uuid(ctx))
                    })
                    .filter(|command| !command.is_empty())
                    .collect();
                // Skip the close confirmation when disabled.
                if running.is_empty() || !crate::settings::git_consumers::confirm_close_terminal() {
                    self.handle_action(
                        &WorkspaceAction::CloseWorkspaceTabConfirmed { workspace_tab_id },
                        ctx,
                    );
                    return;
                }
                let mut summary = running;
                summary.sort();
                summary.dedup();
                let summary = summary.join(", ");
                self.pending_close_workspace_tab = Some((workspace_tab_id, summary));
                self.close_workspace_tab_error = None;
                ctx.notify();
            }
            WorkspaceAction::CloseWorkspaceTabConfirmed { workspace_tab_id } => {
                if let Some(id) = self.pending_close_project_workspace.take() {
                    self.pending_close_workspace_tab = None;
                    self.close_workspace_tab_error = None;
                    if let Some(workspace) = self
                        .workspaces
                        .iter()
                        .find(|workspace| workspace.id == id)
                        .cloned()
                    {
                        if !self.closed_workspace_roots.contains(&workspace.root) {
                            self.closed_workspace_roots.push(workspace.root.clone());
                        }
                        self.persistence_writer.send(
                            dragent_persistence::ModelEvent::CloseLocalWorkspace(
                                workspace.root.clone(),
                            ),
                        );
                        for tab_id in workspace.tab_ids {
                            self.handle_workspace_tab_action(
                                &WorkspaceAction::CloseWorkspaceTabConfirmed {
                                    workspace_tab_id: tab_id,
                                },
                                ctx,
                            );
                        }
                        self.workspaces.retain(|workspace| workspace.id != id);
                        self.sync_left_panel(ctx);
                        self.save_session(ctx);
                    }
                    return;
                }
                let workspace_tab_id = *workspace_tab_id;
                if self.closing_worktree_tab.is_some() {
                    return;
                }
                if let Some(workspace) = self
                    .workspaces
                    .iter()
                    .find(|workspace| workspace.tab_ids.as_slice() == [workspace_tab_id])
                {
                    if !self.closed_workspace_roots.contains(&workspace.root) {
                        self.closed_workspace_roots.push(workspace.root.clone());
                    }
                    self.persistence_writer.send(
                        dragent_persistence::ModelEvent::CloseLocalWorkspace(
                            workspace.root.clone(),
                        ),
                    );
                }
                self.pending_close_workspace_tab = None;
                self.close_workspace_tab_error = None;
                if workspace_tab_id == self.active_workspace_tab_id {
                    let panes = std::mem::take(&mut self.tabs);
                    let roots = self.dispose_surface_panes(&panes, ctx);
                    self.split_tree = None;
                    self.cleanup_surface_worktrees(&roots, ctx);
                    // Last tab never disappears — it resets to a fresh
                    // surface, mirroring the empty pane-tab path.
                    if self.workspace_tab_order.len() <= 1 {
                        self.active_tab_id = 0;
                        self.active_pane_id = None;
                        self.editor_pane_focused = false;
                        self.pending_close_tab = None;
                        self.close_tab_error = None;
                        self.project_start_visible = true;
                        // Keep the emptied workspace's projects offered in the
                        // start screen, mirroring the empty pane-tab path.
                        for root in &roots {
                            if !self.open_project_roots.contains(root) {
                                self.open_project_roots.push(root.clone());
                            }
                        }
                        if let Some(root) = roots.first() {
                            self.document_index_root = root.clone();
                        }
                        // The start screen keeps the sidebar, projects or not.
                        self.left_panel_visible = true;
                    } else {
                        // Prefer the tab after the closed one, else the one before.
                        let closed_pos = self
                            .workspace_tab_order
                            .iter()
                            .position(|id| *id == workspace_tab_id)
                            .unwrap_or(0);
                        self.workspace_tab_order
                            .retain(|id| *id != workspace_tab_id);
                        let owned_neighbor = self
                            .workspaces
                            .iter()
                            .find(|workspace| workspace.tab_ids.contains(&workspace_tab_id))
                            .and_then(|workspace| {
                                workspace.tab_ids.iter().find(|id| **id != workspace_tab_id)
                            })
                            .copied();
                        let neighbor_id = owned_neighbor.or_else(|| {
                            self.workspace_tab_order
                                .get(
                                    closed_pos
                                        .min(self.workspace_tab_order.len().saturating_sub(1)),
                                )
                                .copied()
                        });
                        if let Some(neighbor_id) = neighbor_id {
                            let neighbor_pos = self
                                .parked_workspace_tabs
                                .iter()
                                .position(|tab| tab.id == neighbor_id);
                            if let Some(neighbor_pos) = neighbor_pos {
                                let neighbor = self.parked_workspace_tabs.remove(neighbor_pos);
                                self.restore_workspace_tab(neighbor, ctx);
                            } else {
                                self.restore_workspace_tab(
                                    WorkspaceTab::fresh(neighbor_id, String::new()),
                                    ctx,
                                );
                            }
                        } else {
                            // Defensive: order bookkeeping lagged — stay on a
                            // fresh surface rather than a half-closed one.
                            self.workspace_tab_order.push(workspace_tab_id);
                            self.restore_workspace_tab(
                                WorkspaceTab::fresh(workspace_tab_id, String::new()),
                                ctx,
                            );
                        }
                        self.project_start_visible = self.tabs.is_empty();
                    }
                    self.after_surface_layout_changed(ctx);
                } else {
                    let Some(pos) = self
                        .parked_workspace_tabs
                        .iter()
                        .position(|tab| tab.id == workspace_tab_id)
                    else {
                        return;
                    };
                    let parked = self.parked_workspace_tabs.remove(pos);
                    self.workspace_tab_order
                        .retain(|id| *id != workspace_tab_id);
                    let roots = self.dispose_surface_panes(&parked.panes, ctx);
                    self.cleanup_surface_worktrees(&roots, ctx);
                    self.save_session(ctx);
                    ctx.notify();
                }
            }
            WorkspaceAction::CancelCloseWorkspaceTab => {
                self.pending_close_project_workspace = None;
                self.pending_close_workspace_tab = None;
                self.close_workspace_tab_error = None;
                ctx.notify();
            }
            WorkspaceAction::StartRenameWorkspaceTab { workspace_tab_id } => {
                let workspace_tab_id = *workspace_tab_id;
                let stored = if workspace_tab_id == self.active_workspace_tab_id {
                    Some(self.active_workspace_tab_name.clone())
                } else {
                    self.parked_workspace_tabs
                        .iter()
                        .find(|tab| tab.id == workspace_tab_id)
                        .map(|tab| tab.name.clone())
                };
                let Some(stored) = stored else { return };
                // Prefill with the live context label when nothing custom
                // was stored, so the user edits what they currently see.
                let name = if stored.trim().is_empty() {
                    self.surface_chip(ctx, workspace_tab_id).label
                } else {
                    stored
                };
                self.renaming_workspace_tab = Some(workspace_tab_id);
                ctx.update_view(
                    &self.workspace_tab_rename_editor,
                    |editor: &mut crate::workspace::InputEditor, editor_ctx| {
                        editor.set_text(&name, editor_ctx);
                        editor.set_mode(crate::workspace::InputMode::RenameWorkspaceTab(
                            workspace_tab_id,
                        ));
                        editor_ctx.focus_self();
                    },
                );
                ctx.notify();
            }
            WorkspaceAction::CommitRenameWorkspaceTab { workspace_tab_id } => {
                let workspace_tab_id = *workspace_tab_id;
                let label = ctx.update_view(
                    &self.workspace_tab_rename_editor,
                    |editor: &mut crate::workspace::InputEditor, editor_ctx| {
                        let text = editor.get_text().trim().to_string();
                        editor.set_text("", editor_ctx);
                        text
                    },
                );
                self.renaming_workspace_tab = None;
                // Clearing the name returns the chip to its live context
                // label; a stored name always wins while set.
                if workspace_tab_id == self.active_workspace_tab_id {
                    self.active_workspace_tab_name = label;
                } else if let Some(tab) = self
                    .parked_workspace_tabs
                    .iter_mut()
                    .find(|tab| tab.id == workspace_tab_id)
                {
                    tab.name = label;
                }
                self.sync_window_title(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            WorkspaceAction::CancelRenameWorkspaceTab => {
                ctx.update_view(
                    &self.workspace_tab_rename_editor,
                    |editor: &mut crate::workspace::InputEditor, editor_ctx| {
                        editor.set_text("", editor_ctx);
                    },
                );
                self.renaming_workspace_tab = None;
                ctx.notify();
            }
            WorkspaceAction::MoveWorkspaceTabTo {
                workspace_tab_id,
                target_workspace_tab_id,
            } => {
                if self.move_workspace_tab_onto(*workspace_tab_id, *target_workspace_tab_id) {
                    self.save_session(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::MoveWorkspaceTabLeft { workspace_tab_id } => {
                self.move_workspace_tab_order(*workspace_tab_id, -1);
                ctx.notify();
            }
            WorkspaceAction::MoveWorkspaceTabRight { workspace_tab_id } => {
                self.move_workspace_tab_order(*workspace_tab_id, 1);
                ctx.notify();
            }
            WorkspaceAction::SetAgentRailExpanded { expanded } => {
                self.agent_rail_expanded = *expanded;
                if *expanded {
                    self.refresh_prompt_agents(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::OpenAgentWithAccount { agent_id, account } => {
                self.agent_account_picker = None;
                self.open_agent_in_new_surface(
                    agent_id.clone(),
                    account,
                    &AgentLaunchExtras::default(),
                    ctx,
                );
            }
            WorkspaceAction::OpenAgentAccountPicker { agent_id } => {
                // Toggle: same agent re-click closes.
                if self
                    .agent_account_picker
                    .as_ref()
                    .is_some_and(|picker| &picker.agent_id == agent_id)
                {
                    self.agent_account_picker = None;
                    ctx.notify();
                } else {
                    self.open_agent_launch_picker(agent_id.clone(), ctx);
                }
            }
            WorkspaceAction::CloseAgentAccountPicker => {
                self.agent_account_picker = None;
                ctx.notify();
            }
            WorkspaceAction::AgentPickerSelectAccount { account } => {
                if let Some(picker) = self.agent_account_picker.as_mut() {
                    picker.account = account.clone();
                }
                ctx.notify();
            }
            WorkspaceAction::AgentPickerSelectModel { model } => {
                if let Some(picker) = self.agent_account_picker.as_mut() {
                    picker.model = model.clone();
                }
                ctx.notify();
            }
            WorkspaceAction::AgentPickerEffortPointer { x } => {
                let Some(picker) = &self.agent_account_picker else {
                    return;
                };
                let Some(definition) = super::agent_definition::definition_by_id(
                    &picker.agent_id,
                    &self.cached_custom_agents,
                    false,
                ) else {
                    return;
                };
                let stops =
                    picker_effort_stops(&picker_provider_key(&definition), picker.model.as_deref());
                let Some(track) = ctx.element_position_by_id("agent-picker-effort-track") else {
                    return;
                };
                if let Some(level) = picker_effort_at(&stops, *x, track) {
                    if let Some(picker) = self.agent_account_picker.as_mut() {
                        picker.effort = if level.is_empty() { None } else { Some(level) };
                    }
                    ctx.notify();
                }
            }
            WorkspaceAction::AgentPickerResetEffort => {
                if let Some(picker) = self.agent_account_picker.as_mut() {
                    picker.effort = None;
                }
                ctx.notify();
            }
            WorkspaceAction::AgentPickerToggleFavorite { favorite } => {
                crate::teams::models::toggle_favorite(favorite.clone());
                ctx.notify();
            }
            WorkspaceAction::AgentPickerClearSearch => {
                if let Some(picker) = self.agent_account_picker.as_mut() {
                    picker.search.clear();
                    let editor = picker.editor.clone();
                    ctx.update_view(&editor, |editor, editor_ctx| {
                        editor.set_text("", editor_ctx);
                    });
                }
                ctx.notify();
            }
            WorkspaceAction::AgentPickerSelectModelIndex { index } => {
                let Some(picker) = &self.agent_account_picker else {
                    return;
                };
                let Some(definition) = super::agent_definition::definition_by_id(
                    &picker.agent_id,
                    &self.cached_custom_agents,
                    false,
                ) else {
                    return;
                };
                let favorites = crate::settings::AppSettings::global()
                    .agent_model_favorites
                    .clone();
                let rows = super::agent_launch_picker::visible_picker_models(
                    ctx,
                    &definition,
                    &picker.search,
                    &favorites,
                );
                if let Some((model, _)) = rows.get(*index) {
                    let model = model.clone();
                    if let Some(picker) = self.agent_account_picker.as_mut() {
                        picker.model = model;
                    }
                    ctx.notify();
                }
            }
            WorkspaceAction::AgentPickerLaunch { chat } => {
                let Some(picker) = self.agent_account_picker.take() else {
                    return;
                };
                let extras = AgentLaunchExtras {
                    chat: *chat,
                    model: picker.model.clone(),
                    effort: picker.effort.clone(),
                };
                self.open_agent_in_new_surface(
                    picker.agent_id.clone(),
                    &picker.account,
                    &extras,
                    ctx,
                );
            }
            WorkspaceAction::OpenAgentInNewWorkspaceTab { agent_id } => {
                self.agent_account_picker = None;
                self.open_agent_in_new_surface(
                    agent_id.clone(),
                    &Default::default(),
                    &AgentLaunchExtras::default(),
                    ctx,
                );
            }
            _ => {}
        }
    }

    /// Park the live surface and open a fresh one (no panes yet), returning
    /// a cwd hint that follows the previously visible pane. Shared by blank
    /// surfaces and agent launches so both start from the same state.
    pub(crate) fn begin_fresh_surface(
        &mut self,
        ctx: &mut ViewContext<Self>,
    ) -> Option<std::path::PathBuf> {
        if self.closing_worktree_tab.is_some() {
            return None;
        }
        let cwd = (!self.project_start_visible)
            .then(|| {
                self.tabs
                    .iter()
                    .find(|tab| tab.id == self.active_tab_id)
                    .filter(|tab| !tab.pane.is_settings())
                    .map(|tab| tab.pane.cwd(ctx))
                    .filter(|cwd| cwd.is_dir())
            })
            .flatten()
            .unwrap_or_else(default_pane_cwd);
        let owner = self
            .workspaces
            .iter()
            .position(|workspace| workspace.tab_ids.contains(&self.active_workspace_tab_id));
        self.store_active_workspace_tab();
        let surface_id = self.next_workspace_tab_id;
        self.next_workspace_tab_id += 1;
        self.workspace_tab_order.push(surface_id);
        if let Some(owner) = owner {
            self.workspaces[owner].tab_ids.push(surface_id);
        }
        // No stored name: the chip resolves live (active pane) until
        // the user renames it.
        self.restore_workspace_tab(WorkspaceTab::fresh(surface_id, String::new()), ctx);
        self.renaming_workspace_tab = None;
        self.pending_close_workspace_tab = None;
        self.close_workspace_tab_error = None;
        self.new_tab_picker_open = false;
        self.project_start_visible = false;
        if owner.is_none() {
            self.assign_surface_to_workspace(cwd.clone(), "Workspace".into());
        }
        self.refresh_prompt_agents(ctx);
        Some(cwd)
    }

    /// Open the launch picker for a rail agent: fresh state (account
    /// inherited, agent-default model/effort), a search editor wired to
    /// the picker's query, and a remote account refresh when the project
    /// lives on another machine.
    fn open_agent_launch_picker(&mut self, agent_id: String, ctx: &mut ViewContext<Self>) {
        let editor = ctx.add_typed_action_view(|c| {
            InputEditor::new(
                "Search models...",
                self.ui_font,
                crate::theme::scaled(13.0),
                self.theme.main_text(),
                self.theme.disabled_text(),
                self.theme.accent,
                self.theme,
                InputMode::Plain {
                    key: "agent_launch_picker_search".to_string(),
                },
                c.focus_handle(),
            )
        });
        ctx.subscribe_to_view(&editor, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                if let Some(picker) = view.agent_account_picker.as_mut() {
                    picker.search = text.clone();
                }
                ctx.notify();
            }
        });
        ctx.update_view(&editor, |_, editor_ctx| {
            editor_ctx.focus_self();
        });
        let model =
            super::agent_definition::definition_by_id(&agent_id, &self.cached_custom_agents, false)
                .and_then(|definition| {
                    (definition.builtin == Some(super::action::PromptAgent::Dragent)).then(|| {
                        crate::settings::AppSettings::global()
                            .selected_model
                            .clone()
                    })
                });
        self.agent_picker_scroll = warpui::elements::ClippedScrollStateHandle::new();
        self.agent_account_picker = Some(AgentLaunchPicker {
            agent_id: agent_id.clone(),
            account: dragent_host::agent_accounts::Selection::Inherit,
            model,
            effort: None,
            search: String::new(),
            editor,
        });
        if let Some(machine) = self.machine_agents(self.active_project_root().as_deref(), ctx) {
            self.refresh_machine_accounts(machine.machine_id.clone(), machine.machine.clone(), ctx);
        }
        ctx.notify();
    }

    /// After a picker launch's CLI boots: switch its tab to the chat view
    /// when asked, and type Claude's effort (the one level with no launch
    /// flag here) the way its own prompt takes it.
    fn apply_picker_after_launch(
        &mut self,
        terminal: warpui::ViewHandle<crate::terminal::TerminalView>,
        extras: &AgentLaunchExtras,
        provider_key: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let claude_effort = (provider_key == "claude")
            .then(|| extras.effort.clone())
            .flatten();
        if !extras.chat && claude_effort.is_none() {
            return;
        }
        let chat = extras.chat;
        self.apply_picker_when_agent_ready(
            terminal,
            chat,
            claude_effort,
            web_time::Instant::now(),
            ctx,
        );
    }

    /// [`Self::apply_picker_after_launch`]'s steps, run when the agent's CLI
    /// is actually up instead of on a fixed delay from the click:
    /// `active_ai_tool` is the terminal's readiness signal (for a TUI agent
    /// its screen is drawing; a REPL agent counts once it runs). Polled,
    /// because readiness is state, not an event; after
    /// [`AGENT_READY_TIMEOUT`] the steps run anyway, as the old timer did.
    fn apply_picker_when_agent_ready(
        &mut self,
        terminal: warpui::ViewHandle<crate::terminal::TerminalView>,
        chat: bool,
        claude_effort: Option<String>,
        started: web_time::Instant,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.spawn(Timer::after(AGENT_READY_POLL), move |view, _, ctx| {
            let ready = terminal.read(ctx, |terminal, terminal_ctx| {
                terminal.active_ai_tool(terminal_ctx).is_some()
            });
            if !ready && started.elapsed() < AGENT_READY_TIMEOUT {
                view.apply_picker_when_agent_ready(terminal, chat, claude_effort, started, ctx);
                return;
            }
            if chat {
                let window_id = ctx.window_id();
                ctx.dispatch_typed_action_for_view(
                    window_id,
                    terminal.id(),
                    &crate::terminal::view::actions::TerminalAction::SetChatView { chat: true },
                );
            }
            if let Some(level) = claude_effort {
                ctx.update_view(&terminal, |view, view_ctx| {
                    view.switch_cli_effort(level, view_ctx);
                });
            }
        });
    }

    /// Agent-rail launch: open an installed agent on a brand-new workspace
    /// tab and activate it. The `agent_id` resolves through the agent
    /// registry, so built-ins and user-provided customs share this path:
    /// Dragent uses the built-in agent tab, everything else resolves its
    /// launch command exactly like the project prompt and submits it into a
    /// fresh terminal. Never called for uninstalled agents — the rail
    /// expands instead. The new session is bound to the `agent_id`, which
    /// persists across restarts.
    fn open_agent_in_new_surface(
        &mut self,
        agent_id: String,
        account: &dragent_host::agent_accounts::Selection,
        extras: &AgentLaunchExtras,
        ctx: &mut ViewContext<Self>,
    ) {
        use super::action::PromptAgent;
        use super::agent_definition::definition_by_id;
        if self.closing_worktree_tab.is_some() {
            return;
        }
        let clicked = std::time::Instant::now();
        // In-memory snapshot: launch never reads settings from disk here.
        let settings = crate::setup::UiSettings::global();
        let definition = definition_by_id(&agent_id, &settings.custom_agents, false);
        let Some(definition) = definition else {
            return;
        };
        // A remote project starts agents installed on its machine.
        let machine = self.machine_agents(self.active_project_root().as_deref(), ctx);
        let remote_executable = agent_launch_line(&definition, &settings, false)
            .and_then(|line| line.split_whitespace().next().map(str::to_string))
            .unwrap_or_default();
        let installed = match (&machine, definition.builtin) {
            (_, Some(PromptAgent::Dragent)) => true,
            (Some(machine), _) => machine.has(&remote_executable),
            (None, Some(agent)) => self.prompt_installed_agents.contains(&agent),
            (None, None) => self.custom_installed_agents.contains(&agent_id),
        };
        if !installed {
            if let Some(machine) = &machine {
                if let Some(problem) =
                    self.machine_agent_problem(machine, &remote_executable, &definition.name, ctx)
                {
                    self.project_start_error = Some(problem);
                }
                ctx.notify();
                return;
            }
            // Stale cache race: land on the install action instead of a
            // dead launch.
            self.agent_rail_expanded = true;
            self.refresh_prompt_agents(ctx);
            ctx.notify();
            return;
        }
        let project_root = self.active_project_root();
        if let Some(machine) = machine {
            self.open_agent_on_machine(
                agent_id,
                account.clone(),
                machine,
                project_root,
                extras.clone(),
                ctx,
            );
            return;
        }
        // Resolve the account binding. An inherited default that points
        // at a since-deleted profile must not block the launch: fall
        // back to the system login (what picking "System" in the picker
        // does) and only surface an error if that fails too.
        let resolve_with = |choice: &dragent_host::agent_accounts::Selection| {
            dragent_host::agent_accounts::Registry::load_cached().and_then(|r| {
                let project = project_root.as_deref().and_then(|p| {
                    dragent_host::agent_accounts::project_for(p, &r)
                        .or_else(|| Some(p.to_path_buf()))
                });
                r.resolve(&agent_id, project.as_deref(), choice)
            })
        };
        let binding = match resolve_with(account) {
            Ok(binding) => Some(binding),
            Err(error) => {
                if matches!(account, dragent_host::agent_accounts::Selection::Inherit) {
                    match resolve_with(&dragent_host::agent_accounts::Selection::System) {
                        Ok(binding) => Some(binding),
                        Err(_) => {
                            self.show_error_notice("Provider accounts", error, ctx);
                            return;
                        }
                    }
                } else {
                    self.show_error_notice("Provider accounts", error, ctx);
                    return;
                }
            }
        };
        if definition.builtin == Some(PromptAgent::Dragent) {
            if extras.model.is_some() || extras.effort.is_some() {
                let mut settings = (*crate::settings::AppSettings::global()).clone();
                if let Some(model) = &extras.model {
                    settings.selected_model = model.clone();
                }
                if let Some(level) = &extras.effort {
                    settings.selected_effort = match level.as_str() {
                        "low" => crate::settings::AgentEffort::Low,
                        "high" => crate::settings::AgentEffort::High,
                        "medium" => crate::settings::AgentEffort::Medium,
                        _ => settings.selected_effort,
                    };
                }
                settings.save();
            }
            if self.begin_fresh_surface(ctx).is_none() {
                return;
            }
            let new_tab = self.create_agent_tab_at(ctx, project_root);
            new_tab.pane.set_agent_id(ctx, Some(definition.id));
            self.active_tab_id = new_tab.id;
            self.tabs.push(new_tab);
            self.after_agent_surface_created(ctx);
            return;
        }
        // Remote machines returned above: this is always a local launch.
        // PATH is never probed here: the tab's login shell resolves the bare
        // configured command. Cached background detection only decides
        // whether to refresh its install list, never whether this launch
        // waits on a login shell and npm.
        if definition
            .builtin
            .is_some_and(|agent| !self.prompt_installed_agents.contains(&agent))
        {
            self.refresh_prompt_agents(ctx);
        }
        let command = agent_launch_line(&definition, &settings, false);
        let label = definition.name.clone();
        let Some(command) = command else {
            self.agent_rail_expanded = true;
            self.refresh_prompt_agents(ctx);
            ctx.notify();
            return;
        };
        let provider_key = picker_provider_key(&definition);
        let command = apply_picker_launch_flags(&command, &provider_key, extras);
        let Some(cwd) = self.begin_fresh_surface(ctx) else {
            return;
        };
        let cwd_hint = cwd.clone();
        let new_tab = self.create_tab_with_cwd(ctx, Some(label), None, cwd, project_root);
        let new_tab_id = new_tab.id;
        let timed_pane = new_tab.pane.pane_uuid(ctx);
        crate::terminal::launch_timing::start(timed_pane, &agent_id, clicked);
        crate::terminal::launch_timing::mark(timed_pane, "tab_built");
        if let Some(binding) = binding {
            if let Err(error) =
                dragent_host::agent_sessions::stage_account(new_tab.pane.pane_uuid(ctx), &binding)
            {
                self.show_error_notice("Provider accounts", error, ctx);
                return;
            }
            crate::remote_agent_sync::push_state_file(
                new_tab.pane.pane_uuid(ctx),
                "account.json",
                Some(&cwd_hint),
            );
        }
        new_tab.pane.set_agent_id(ctx, Some(definition.id));
        let terminal = match &new_tab.pane {
            super::pane::WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
            super::pane::WorkspacePane::Settings(_) | super::pane::WorkspacePane::Browser(_) => {
                None
            }
        };
        self.tabs.push(new_tab);
        self.active_tab_id = new_tab_id;
        let terminal_handle = terminal.clone();
        if let Some(terminal) = terminal {
            ctx.update_view(&terminal, |terminal, terminal_ctx| {
                terminal.submit_shell_command(&command, terminal_ctx);
            });
        }
        if let Some(handle) = terminal_handle {
            self.apply_picker_after_launch(handle, extras, &provider_key, ctx);
        }
        self.after_agent_surface_created(ctx);
        crate::terminal::launch_timing::mark(timed_pane, "click_handled");
    }
}
