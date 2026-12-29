//! Project context-action handling (moved from `project_context`).

use super::*;

impl WorkspaceView {
    pub(crate) fn handle_project_context_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::ToggleProjectContextMenu { root } => {
                self.project_context_menu_root = (self.project_context_menu_root.as_ref()
                    != Some(root)
                    && self.sidebar_project_roots().contains(root))
                .then(|| root.clone());
                ctx.notify();
            }
            WorkspaceAction::CloseProjectContextMenu => {
                self.project_context_menu_root = None;
                ctx.notify();
            }
            WorkspaceAction::OpenProjectInFinder { root } => {
                self.project_context_menu_root = None;
                self.prompt_menu = None;
                if !root.is_dir() {
                    return;
                }
                #[cfg(target_os = "macos")]
                let mut command = Command::new(crate::i18n::translate("tasks.link.state-open", "open"));
                #[cfg(target_os = "linux")]
                let mut command = Command::new("xdg-open");
                #[cfg(target_os = "windows")]
                let mut command = Command::new("explorer");
                if let Err(error) = command.arg(root).no_window().spawn() {
                    log::warn!("[project-menu] could not open {}: {error}", root.display());
                }
                ctx.notify();
            }
            WorkspaceAction::NewProjectGroup { root } => {
                self.project_context_menu_root = None;
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                self.new_project_group_root = Some(root.clone());
                self.project_group_error = None;
                let editor = self.project_group_name_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx);
                    editor_ctx.focus_self();
                });
                ctx.notify();
            }
            WorkspaceAction::CancelProjectGroup => {
                self.new_project_group_root = None;
                self.project_group_error = None;
                ctx.notify();
            }
            WorkspaceAction::ReorderProjectGroup { root, groups } => {
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                self.workspace_trust.reorder_groups(root, groups);
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::RemoveProjectGroup { root, group } => {
                if self.project_removal_busy {
                    return;
                }
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                self.pending_project_removal = Some((root.clone(), true));
                self.pending_project_group_removal = Some(group.clone());
                self.project_removal_error = None;
                ctx.notify();
            }
            WorkspaceAction::ToggleWorkspaceGroupContextMenu { root, group } => {
                let root = root.clone();
                let group = group.clone();
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    if lp.sidebar_group_menu.as_ref() == Some(&(root.clone(), group.clone())) {
                        lp.sidebar_group_menu = None;
                    } else {
                        lp.sidebar_group_menu = Some((root, group));
                        lp.sidebar_menu_tab_id = None;
                    }
                    lp.group_color_submenu_open = false;
                    lp_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::ToggleWorkspaceGroupColorMenu => {
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.group_color_submenu_open = !lp.group_color_submenu_open;
                    lp_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::StartRenameWorkspaceGroup { root, group } => {
                let root = root.clone();
                let group = group.clone();
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp_ctx.update_view(
                        &lp.sidebar_rename_editor,
                        |e: &mut crate::workspace::InputEditor, e_ctx| {
                            e.set_text(&group, e_ctx);
                            e.set_mode(crate::workspace::InputMode::RenameGroup {
                                root: root.clone(),
                                group: group.clone(),
                            });
                            e_ctx.focus_self();
                        },
                    );
                    lp.sidebar_focus = super::super::SidebarFocus::RenameGroup { root, group };
                    lp.sidebar_group_menu = None;
                    lp.group_color_submenu_open = false;
                    lp_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::CommitWorkspaceGroupRename { root, group } => {
                let label = ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    let text = lp
                        .sidebar_rename_editor
                        .read(lp_ctx, |e: &crate::workspace::InputEditor, _| {
                            e.get_text().to_string()
                        })
                        .trim()
                        .to_string();
                    lp_ctx.update_view(
                        &lp.sidebar_rename_editor,
                        |e: &mut crate::workspace::InputEditor, e_ctx| {
                            e.set_text("", e_ctx);
                        },
                    );
                    lp.sidebar_focus = super::super::SidebarFocus::None;
                    lp_ctx.notify();
                    text
                });
                let root_path = PathBuf::from(root);
                if self.sidebar_project_roots().contains(&root_path) {
                    self.workspace_trust.rename_group(&root_path, group, &label);
                }
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::CancelWorkspaceGroupRename => {
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp_ctx.update_view(
                        &lp.sidebar_rename_editor,
                        |e: &mut crate::workspace::InputEditor, e_ctx| {
                            e.set_text("", e_ctx);
                        },
                    );
                    lp.sidebar_focus = super::super::SidebarFocus::None;
                    lp_ctx.notify();
                });
                self.update_active_pane(ctx);
                ctx.notify();
            }
            WorkspaceAction::SetWorkspaceGroupColor { root, group, color } => {
                let root_path = PathBuf::from(root);
                if self.sidebar_project_roots().contains(&root_path) {
                    self.workspace_trust
                        .set_group_color(&root_path, group, color.as_deref());
                }
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.sidebar_group_menu = None;
                    lp.group_color_submenu_open = false;
                    lp_ctx.notify();
                });
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::HideWorkspaceGroup { root, group } => {
                let root_path = PathBuf::from(root);
                if !self.sidebar_project_roots().contains(&root_path) {
                    return;
                }
                self.workspace_trust.hide_group(&root_path, group);
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.sidebar_group_menu = None;
                    lp.group_color_submenu_open = false;
                    if matches!(
                        &lp.sidebar_focus,
                        super::super::SidebarFocus::RenameGroup { root: r, group: g }
                        if r == root && g == group
                    ) {
                        lp_ctx.update_view(
                            &lp.sidebar_rename_editor,
                            |e: &mut crate::workspace::InputEditor, e_ctx| {
                                e.set_text("", e_ctx);
                            },
                        );
                        lp.sidebar_focus = super::super::SidebarFocus::None;
                    }
                    lp_ctx.notify();
                });
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::ShowWorkspaceGroup { root, group } => {
                self.workspace_trust.show_group(Path::new(root), group);
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::SubmitProjectGroup => {
                let Some(root) = self.new_project_group_root.clone() else {
                    return;
                };
                let name = ctx.update_view(&self.project_group_name_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                if self.workspace_trust.add_group(&root, &name) {
                    self.new_project_group_root = None;
                    self.project_group_error = None;
                    self.sync_left_panel(ctx);
                    ctx.notify();
                } else {
                    self.project_group_error = Some(if name.is_empty() {
                        crate::i18n::translate("workspace.project_context.enter-a-group-name", "Enter a group name.")
                    } else {
                        crate::i18n::translate("workspace.project_context.group-name-exists", "A group with this name already exists.")
                    });
                    ctx.notify();
                }
            }
            WorkspaceAction::MoveWorkspaceToGroup {
                tab_id,
                project_root,
                group,
            } => {
                let workspace_id = self.left_panel_view.read(ctx, |panel, _| {
                    panel
                        .tabs
                        .iter()
                        .find(|row| row.id == *tab_id)
                        .and_then(|row| row.workspace_id)
                });
                let Some(root) = self
                    .workspaces
                    .iter()
                    .find(|workspace| Some(workspace.id) == workspace_id)
                    .map(|workspace| workspace.root.clone())
                else {
                    return;
                };
                let project = self.project_root_of(&root);
                if &project != project_root {
                    log::warn!(
                        "[sidebar-group] rejected move: workspace={} shown_under={} target={}",
                        root.display(),
                        project.display(),
                        project_root.display()
                    );
                    return;
                }
                if group
                    .as_ref()
                    .is_some_and(|name| !self.workspace_trust.groups(project_root).contains(name))
                {
                    log::warn!(
                        "[sidebar-group] rejected move: group {:?} is absent from {}",
                        group,
                        project_root.display()
                    );
                    return;
                }
                self.workspace_trust
                    .set_workspace_group(&root, group.clone());
                log::info!(
                    "[sidebar-group] moved workspace={} project={} group={:?}",
                    root.display(),
                    project_root.display(),
                    group
                );
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.sidebar_menu_tab_id = None;
                    panel_ctx.notify();
                });
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::ReorderWorkspaceTab {
                tab_id,
                target_tab_id,
                project_root,
                group,
            } => {
                let (source_id, target_id) = self.left_panel_view.read(ctx, |panel, _| {
                    let owner = |id| {
                        panel
                            .tabs
                            .iter()
                            .find(|row| row.id == id)
                            .and_then(|row| row.workspace_id)
                    };
                    (owner(*tab_id), owner(*target_tab_id))
                });
                let Some(source_pos) = self
                    .workspaces
                    .iter()
                    .position(|workspace| Some(workspace.id) == source_id)
                else {
                    return;
                };
                let Some(target_pos) = self
                    .workspaces
                    .iter()
                    .position(|workspace| Some(workspace.id) == target_id)
                else {
                    return;
                };
                if source_pos == target_pos {
                    return;
                }
                let source_root = self.workspaces[source_pos].root.clone();
                let target_root = self.workspaces[target_pos].root.clone();
                if &self.project_root_of(&source_root) != project_root
                    || &self.project_root_of(&target_root) != project_root
                {
                    return;
                }
                if group
                    .as_ref()
                    .is_some_and(|name| !self.workspace_trust.groups(project_root).contains(name))
                {
                    return;
                }
                self.workspace_trust
                    .set_workspace_group(&source_root, group.clone());
                let workspace = self.workspaces.remove(source_pos);
                let new_target_pos = self
                    .workspaces
                    .iter()
                    .position(|candidate| Some(candidate.id) == target_id)
                    .unwrap();
                // In the drag direction, insert after the row below or before the row above.
                let insert_at = if source_pos < target_pos {
                    new_target_pos + 1
                } else {
                    new_target_pos
                };
                self.workspaces.insert(insert_at, workspace);
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.sidebar_sort = super::super::left_panel::SidebarSortMode::Manual;
                    panel.sidebar_menu_tab_id = None;
                    panel_ctx.notify();
                });
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            WorkspaceAction::ReorderProject { root, target_root } => {
                let source = root.to_string_lossy().into_owned();
                let target = target_root.to_string_lossy().into_owned();
                let moved = ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    let moved = panel.move_project(&source, &target);
                    if moved {
                        panel_ctx.notify();
                    }
                    moved
                });
                if moved {
                    self.sync_left_panel(ctx);
                    self.save_session(ctx);
                    ctx.notify();
                }
            }
            WorkspaceAction::ImportProjectWorktrees { root } => {
                self.project_context_menu_root = None;
                if self.import_project_worktrees_busy
                    || !self.open_project_roots.contains(root)
                    || !root.is_dir()
                {
                    return;
                }
                self.import_project_worktrees_busy = true;
                self.import_project_worktrees_error = None;
                let root = worktree_main_checkout(root).unwrap_or_else(|| root.clone());
                let root_for_error = root.clone();
                // Only a workspace counts as imported: a tab inside another
                // workspace doesn't put the worktree in the sidebar.
                let known = self
                    .workspaces
                    .iter()
                    .map(|workspace| workspace.root.clone())
                    .chain(self.open_project_roots.iter().cloned())
                    .collect::<HashSet<_>>();
                ctx.spawn(
                    async move {
                        let output = crate::git_cmd::GitCommand::new()
                            .args(["worktree", "list", "--porcelain"])
                            .current_dir(&root)
                            .env("GIT_TERMINAL_PROMPT", "0")
                            .no_window()
                            .output()
                            .map_err(|error| crate::i18n::translate_fmt("workspace.project_context.actions.could-not-list-worktrees", "Could not list worktrees: {error}", &[("error", &error.to_string())]))?;
                        if !output.status.success() {
                            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
                        }
                        let worktrees = importable_worktrees(
                            &String::from_utf8_lossy(&output.stdout),
                            &root,
                            &known,
                        );
                        Ok::<_, String>((root, worktrees))
                    },
                    move |view, result, ctx| {
                        view.import_project_worktrees_busy = false;
                        match result {
                            Ok(found) => view.importable_project_worktrees = Some(found),
                            Err(error) => {
                                view.import_project_worktrees_error = Some(error);
                                view.importable_project_worktrees =
                                    Some((root_for_error, Vec::new()));
                            }
                        }
                        ctx.notify();
                    },
                );
            }
            WorkspaceAction::CancelImportProjectWorktrees => {
                if self.import_project_worktrees_busy {
                    return;
                }
                self.importable_project_worktrees = None;
                self.import_project_worktrees_error = None;
                ctx.notify();
            }
            WorkspaceAction::ConfirmImportProjectWorktrees => {
                let Some((_project, worktrees)) = self.importable_project_worktrees.take() else {
                    return;
                };
                if worktrees.is_empty() {
                    return;
                }
                self.import_project_worktrees_busy = true;
                ctx.spawn(
                    Timer::after(Duration::from_millis(16)),
                    move |view, _, ctx| {
                        view.import_next_project_worktree(worktrees.into(), None, ctx);
                    },
                );
                ctx.notify();
            }
            WorkspaceAction::HideProjectFromSidebar { root } => {
                self.project_context_menu_root = None;
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                self.workspace_trust.hide(root);
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            WorkspaceAction::ShowProjectInSidebar { root } => {
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                self.workspace_trust.show(root);
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            WorkspaceAction::RequestArchiveProject { root }
            | WorkspaceAction::RequestDeleteProject { root } => {
                if self.project_removal_busy {
                    return;
                }
                self.project_context_menu_root = None;
                if !self.sidebar_project_roots().contains(root)
                    && !self.workspace_trust.recent_roots().contains(root)
                {
                    return;
                }
                self.pending_project_removal = Some((
                    root.clone(),
                    matches!(action, WorkspaceAction::RequestDeleteProject { .. }),
                ));
                self.pending_project_group_removal = None;
                self.project_removal_error = None;
                ctx.notify();
            }
            WorkspaceAction::CancelProjectRemoval => {
                if self.project_removal_busy {
                    return;
                }
                self.pending_project_removal = None;
                self.pending_project_group_removal = None;
                self.project_removal_error = None;
                ctx.notify();
            }
            WorkspaceAction::ConfirmProjectRemoval => {
                if self.project_removal_busy {
                    return;
                }
                let Some((project, delete)) = self.pending_project_removal.clone() else {
                    return;
                };
                let group = self.pending_project_group_removal.clone();
                let targets = self
                    .workspaces
                    .iter()
                    .map(|workspace| workspace.root.clone())
                    .chain(self.tabs.iter().filter_map(|tab| tab.project_root.clone()))
                    .chain(self.parked_workspace_tabs.iter().flat_map(|surface| {
                        surface
                            .panes
                            .iter()
                            .filter_map(|tab| tab.project_root.clone())
                    }))
                    // Or listed under it: the heading is what is being deleted.
                    .filter(|root| {
                        belongs_to_project(root, &project)
                            || same_folder(&self.project_root_of(root), &project)
                    })
                    .filter(|root| {
                        group.as_ref().is_none_or(|name| {
                            self.workspace_trust.workspace_group(root) == Some(name.as_str())
                        })
                    })
                    .collect::<HashSet<_>>();
                let roots = targets
                    .iter()
                    .filter(|root| {
                        !same_folder(root, &project)
                            && worktree_main_checkout(root)
                                .is_some_and(|main| same_folder(&main, &project))
                    })
                    .cloned()
                    .collect::<HashSet<_>>();
                self.project_removal_busy = true;
                self.project_removal_error = None;
                // End the terminals running in the worktrees first: on Windows
                // a folder that is a running shell's working directory cannot
                // be deleted, so removing it under a live shell always fails.
                let doomed_tabs = self
                    .tabs
                    .iter()
                    .chain(
                        self.parked_workspace_tabs
                            .iter()
                            .flat_map(|surface| surface.panes.iter()),
                    )
                    .filter(|tab| {
                        tab.project_root
                            .as_ref()
                            .is_some_and(|root| roots.contains(root))
                    })
                    .map(|tab| tab.id)
                    .collect::<Vec<_>>();
                for tab_id in doomed_tabs {
                    self.close_host_tab_session(tab_id);
                }
                // Deleting (not archiving) forgets everything Dragent stored
                // for the project and its worktrees; located while they exist.
                let mut forgotten = Vec::new();
                if delete && group.is_none() {
                    forgotten.extend(
                        roots
                            .iter()
                            .map(|root| super::super::project_data::ProjectData::locate(root)),
                    );
                    forgotten.push(super::super::project_data::ProjectData::locate(&project));
                }
                ctx.notify();
                let checkout = project.clone();
                ctx.spawn(
                    async move { remove_linked_worktrees(&checkout, roots.into_iter().collect()) },
                    move |view, result, ctx| {
                        view.project_removal_busy = false;
                        let (removed, error) = match result {
                            Ok(removed) => (removed, None),
                            Err((removed, error)) => (removed, Some(error)),
                        };
                        let closed_roots = if error.is_none() {
                            targets.clone()
                        } else {
                            removed.iter().cloned().collect()
                        };
                        let workspaces = view
                            .workspaces
                            .iter()
                            .filter(|workspace| closed_roots.contains(&workspace.root))
                            .map(|workspace| (workspace.id, workspace.active_tab_id))
                            .collect::<Vec<_>>();
                        for (workspace_id, workspace_tab_id) in workspaces {
                            view.pending_close_project_workspace = Some(workspace_id);
                            view.handle_workspace_tab_action(
                                &WorkspaceAction::CloseWorkspaceTabConfirmed { workspace_tab_id },
                                ctx,
                            );
                        }
                        let ids = view
                            .tabs
                            .iter()
                            .filter(|tab| {
                                tab.project_root
                                    .as_ref()
                                    .is_some_and(|root| closed_roots.contains(root))
                            })
                            .map(|tab| tab.id)
                            .collect::<Vec<_>>();
                        for id in ids {
                            view.handle_action(
                                &WorkspaceAction::CloseTabConfirmed { tab_id: id },
                                ctx,
                            );
                        }
                        let dock_ids = view
                            .document_terminals
                            .iter()
                            .filter(|dock| closed_roots.contains(&dock.owner_root))
                            .map(|dock| dock.id)
                            .collect::<Vec<_>>();
                        for id in dock_ids {
                            view.close_document_terminal(id, ctx);
                        }
                        let owner_removed = view
                            .document_owner_root
                            .as_ref()
                            .is_some_and(|root| closed_roots.contains(root));
                        if owner_removed {
                            view.document_owner_root = None;
                            view.document_center_open = false;
                            view.document_open_paths.clear();
                            view.document_requested_path = None;
                        }
                        if view.tabs.is_empty() && !view.document_center_open {
                            view.project_start_visible = true;
                        }
                        for root in &closed_roots {
                            view.workspace_trust.forget_workspace(root);
                            if same_folder(root, &project) {
                                continue;
                            }
                            view.persistence_writer.delete_workspace_project(
                                dragent_workspace_model::Project::new_for_organisation(
                                    &view.organisation_id,
                                    root.clone(),
                                    0,
                                )
                                .id,
                            );
                        }
                        view.open_project_roots.retain(|root| {
                            same_folder(root, &project) || !closed_roots.contains(root)
                        });
                        if view
                            .prompt_selected_worktree
                            .as_ref()
                            .is_some_and(|root| removed.contains(root))
                        {
                            view.prompt_selected_worktree = None;
                            view.prompt_branch = None;
                        }
                        if removed.contains(&view.document_index_root) {
                            view.document_index_root = project.clone();
                        }
                        if let Some(error) = error {
                            view.project_removal_error = Some(error);
                            view.sync_left_panel(ctx);
                            view.save_session(ctx);
                        } else {
                            view.pending_project_removal = None;
                            if let Some(group) = &group {
                                view.workspace_trust.remove_group(&project, group);
                                for root in &closed_roots {
                                    if root != &project {
                                        view.workspace_trust.forget_project(root);
                                    }
                                }
                                view.pending_project_group_removal = None;
                            } else if delete {
                                for data in forgotten {
                                    data.forget(&view.persistence_writer);
                                }
                                view.persistence_writer.delete_workspace_project(
                                    dragent_workspace_model::Project::new_for_organisation(
                                        &view.organisation_id,
                                        project.clone(),
                                        0,
                                    )
                                    .id,
                                );
                                // Every folder listed under the heading goes, however
                                // it is spelled, or the heading would stay.
                                let listed: Vec<PathBuf> = view
                                    .open_project_roots
                                    .iter()
                                    .filter(|root| {
                                        belongs_to_project(root, &project)
                                            || same_folder(&view.project_root_of(root), &project)
                                    })
                                    .cloned()
                                    .collect();
                                view.open_project_roots
                                    .retain(|root| !listed.contains(root));
                                // The catalogue keys a project by its path as
                                // written: forget each spelling it was saved under.
                                for root in &listed {
                                    view.persistence_writer.delete_workspace_project(
                                        dragent_workspace_model::Project::new_for_organisation(
                                            &view.organisation_id,
                                            root.clone(),
                                            0,
                                        )
                                        .id,
                                    );
                                }
                                view.workspace_trust.forget_project(&project);
                                // A remote project is also forgotten in Machines;
                                // its files stay on the machine.
                                super::super::remote_project::forget_remote_project(&project);
                                view.project_start_recent_projects =
                                    view.workspace_trust.recent_roots();
                                if view.document_index_root == project {
                                    view.document_index_root = view
                                        .open_project_roots
                                        .last()
                                        .cloned()
                                        .unwrap_or_else(default_pane_cwd);
                                }
                                if view.prompt_selected_worktree.as_ref() == Some(&project) {
                                    view.prompt_selected_worktree = None;
                                }
                                if view.open_project_roots.is_empty() && view.tabs.is_empty() {
                                    view.project_start_visible = true;
                                    view.left_panel_visible = true;
                                }
                            }
                            view.sync_left_panel(ctx);
                            view.save_session(ctx);
                            view.persistence_writer.flush();
                        }
                        ctx.notify();
                    },
                );
            }
            WorkspaceAction::TogglePinProject { root } => {
                self.project_context_menu_root = None;
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                let key = root.to_string_lossy().into_owned();
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.toggle_pin_project(&key);
                    panel_ctx.notify();
                });
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            WorkspaceAction::TogglePinWorkspace { root } => {
                let key = root.to_string_lossy().into_owned();
                let known = self
                    .left_panel_view
                    .read(ctx, |panel, _| panel.tabs.iter().any(|tab| tab.cwd == key));
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.sidebar_menu_tab_id = None;
                    panel_ctx.notify();
                });
                if !known {
                    return;
                }
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.toggle_pin_workspace(&key);
                    panel_ctx.notify();
                });
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            WorkspaceAction::CopyProjectPath { root } => {
                self.project_context_menu_root = None;
                ctx.clipboard()
                    .write(ClipboardContent::plain_text(root.display().to_string()));
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.sidebar_menu_tab_id = None;
                    panel_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::CopyWorkspaceBranch { root } => {
                let key = root.to_string_lossy().into_owned();
                let branch = self.left_panel_view.read(ctx, |panel, _| {
                    panel
                        .tabs
                        .iter()
                        .find(|tab| tab.cwd == key)
                        .and_then(|tab| tab.branch.clone())
                });
                if let Some(branch) = branch {
                    ctx.clipboard().write(ClipboardContent::plain_text(branch));
                }
                ctx.update_view(&self.left_panel_view, |panel, panel_ctx| {
                    panel.sidebar_menu_tab_id = None;
                    panel_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::OpenProjectInTerminal { root } => {
                self.project_context_menu_root = None;
                self.prompt_menu = None;
                if self.active_project_root().as_deref() == Some(root.as_path())
                    || self.sidebar_project_roots().contains(root)
                {
                    self.open_terminal_at_project(root.clone(), "Terminal", None, ctx);
                    ctx.notify();
                    return;
                }
                // One repository of the running multi-repo workspace:
                // a terminal tab in this workspace, started in it.
                if self.workspace_repos().iter().any(|repo| &repo.root == root) {
                    self.open_terminal_in_member(root.clone(), ctx);
                    ctx.notify();
                }
                ctx.notify();
            }
            WorkspaceAction::OpenProjectKanban { root } => {
                self.project_context_menu_root = None;
                self.open_tasks_for_project(root.clone(), ctx);
                ctx.notify();
            }
            WorkspaceAction::ReorderKanbanDraft {
                source_tab_id,
                target_tab_id,
            } => {
                self.reorder_kanban_draft(*source_tab_id, *target_tab_id, ctx);
            }
            WorkspaceAction::OpenProjectSettings { root } => {
                self.project_context_menu_root = None;
                // The entry point the project settings page is built on:
                // Settings → Projects with this project selected.
                self.refresh_projects_settings(ctx);
                let root = root.clone();
                ctx.update_view(&self.settings_view, |settings, settings_ctx| {
                    settings.selected_repo_project = Some(root.clone());
                    settings.ensure_repo_editors(settings_ctx, &root);
                    settings_ctx.notify();
                });
                self.handle_action(
                    &WorkspaceAction::OpenSettingsSection(
                        crate::settings::SettingsSection::Projects,
                    ),
                    ctx,
                );
                ctx.notify();
            }
            WorkspaceAction::EditProject { root } => {
                self.project_context_menu_root = None;
                if !self.sidebar_project_roots().contains(root) {
                    return;
                }
                self.project_rename_root = Some(root.clone());
                let current = crate::settings::RepoSettingsStore::get(root)
                    .and_then(|settings| settings.display_name)
                    .unwrap_or_default();
                let editor = self.project_rename_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text(&current, editor_ctx);
                    editor_ctx.focus_self();
                });
                ctx.notify();
            }
            WorkspaceAction::SubmitProjectRename => {
                let Some(root) = self.project_rename_root.clone() else {
                    return;
                };
                let name = ctx.update_view(&self.project_rename_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                crate::settings::RepoSettingsStore::mutate(&root, |settings| {
                    settings.display_name = if name.is_empty() { None } else { Some(name) };
                });
                self.project_rename_root = None;
                self.sync_left_panel(ctx);
                self.refresh_projects_settings(ctx);
                ctx.notify();
            }
            WorkspaceAction::CancelProjectRename => {
                self.project_rename_root = None;
                ctx.notify();
            }
            WorkspaceAction::StartProjectDev { root } => {
                self.project_context_menu_root = None;
                if self.dev_runs.contains_key(root) {
                    return;
                }
                let root = root.clone();
                let preferred = dragent_workspace_setup::config::load_merged(&root)
                    .ok()
                    .flatten()
                    .and_then(|config| preferred_dev_profile(&config).map(|(name, _)| name));
                if let Some(profile) = preferred {
                    self.launch_profile_now(root, profile, ctx);
                } else {
                    // No launch profile: the project's own dev command
                    // (Project settings → Commands) runs straight away.
                    let saved = crate::settings::RepoSettingsStore::get(&root)
                        .and_then(|settings| settings.dev_command)
                        .map(|command| command.trim().to_string())
                        .filter(|command| !command.is_empty());
                    if let Some(command) = saved {
                        if let Some(tab_id) = self.open_terminal_at_project(
                            root.clone(),
                            "Dev server",
                            Some(command),
                            ctx,
                        ) {
                            self.dev_runs.insert(
                                root,
                                DevRun {
                                    profile: None,
                                    url: None,
                                    tab_id: Some(tab_id),
                                },
                            );
                        }
                        self.sync_left_panel(ctx);
                        ctx.notify();
                        return;
                    }
                    // Nothing saved: ask for a command, prefilled with
                    // whatever the project advertises.
                    self.project_dev_root = Some(root.clone());
                    self.project_dev_error = None;
                    let prefill = discovered_dev_command(&root).unwrap_or_default();
                    let editor = self.project_dev_editor.clone();
                    ctx.update_view(&editor, |editor, editor_ctx| {
                        editor.set_text(&prefill, editor_ctx);
                        editor_ctx.focus_self();
                    });
                }
                ctx.notify();
            }
            WorkspaceAction::StopProjectDev { root } => {
                self.project_context_menu_root = None;
                if let Some(run) = self.dev_runs.remove(root) {
                    if let Some(tab_id) = run.tab_id {
                        self.handle_action(&WorkspaceAction::CloseTabConfirmed { tab_id }, ctx);
                    } else if let Some(profile) = run.profile {
                        let state_dir = dragent_paths::organisation_dir().join("workspace-setup");
                        let worktree = root.clone();
                        ctx.spawn(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    dragent_workspace_setup::orchestrate::stop_launch(
                                        &state_dir, &worktree, &profile,
                                    )
                                })
                                .await
                            },
                            move |view, result, ctx| {
                                if let Err(error) = result {
                                    log::warn!("[stop-dev] {error:?}");
                                }
                                view.sync_left_panel(ctx);
                                ctx.notify();
                            },
                        );
                        self.sync_left_panel(ctx);
                        ctx.notify();
                        return;
                    }
                }
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::RunProjectAction { root, id } => {
                self.project_context_menu_root = None;
                self.run_project_action_at(root, id, false, ctx);
            }
            WorkspaceAction::StopProjectAction { root, id } => {
                self.project_context_menu_root = None;
                self.stop_project_action_at(root, id, ctx);
            }
            WorkspaceAction::OpenProjectActionPreview { root, id } => {
                self.project_context_menu_root = None;
                let url = super::super::workspace_setup::effective_config_preview_peek(root, id);
                if let Some(url) = url {
                    self.open_project_action_preview(&url, root, ctx);
                }
            }
            WorkspaceAction::RunScriptById { id } => {
                let root = self
                    .workspaces
                    .iter()
                    .find(|workspace| workspace.active_tab_id == self.active_workspace_tab_id)
                    .map(|workspace| workspace.root.clone());
                if let Some(root) = root {
                    self.run_project_action_at(&root, id, false, ctx);
                }
            }
            WorkspaceAction::RunSuggestedDevScript { root, command } => {
                self.project_context_menu_root = None;
                // Save the suggestion as the `dev` action in the local
                // override, then run it like any saved action.
                let suggestion = super::super::package_scripts::DevScriptSuggestion {
                    root: root.clone(),
                    script: String::new(),
                    command: command.clone(),
                };
                let action = super::super::package_scripts::dev_project_action(&suggestion);
                match crate::settings::project_config::save_local_action(root, &action) {
                    Ok(()) => {
                        self.sync_left_panel(ctx);
                        self.run_project_action_at(root, "dev", false, ctx);
                    }
                    Err(error) => {
                        log::warn!(
                            "[project-action] saving suggested dev script at {} refused: {error}",
                            root.display()
                        );
                    }
                }
                ctx.notify();
            }
            WorkspaceAction::OpenNewProjectAction { root } => {
                self.project_context_menu_root = None;
                // Settings → Projects with this project selected and
                // the new-action form already open.
                self.refresh_projects_settings(ctx);
                let root = root.clone();
                ctx.update_view(&self.settings_view, |settings, settings_ctx| {
                    settings.selected_repo_project = Some(root.clone());
                    settings.project_page.section = crate::settings::ProjectSection::Commands;
                    settings.ensure_repo_editors(settings_ctx, &root);
                    settings.open_action_editor(&root, None, settings_ctx);
                    settings_ctx.notify();
                });
                self.handle_action(
                    &WorkspaceAction::OpenSettingsSection(
                        crate::settings::SettingsSection::Projects,
                    ),
                    ctx,
                );
                ctx.notify();
            }
            WorkspaceAction::StartLaunchProfile { root, profile } => {
                self.project_context_menu_root = None;
                self.launch_profile_now(root.clone(), profile.clone(), ctx);
            }
            WorkspaceAction::StopLaunchProfile { root, profile } => {
                self.project_context_menu_root = None;
                self.stop_launch_profile(root, profile, ctx);
            }
            WorkspaceAction::OpenDevServer { root } => {
                self.project_context_menu_root = None;
                if let Some(url) = self.dev_runs.get(root).and_then(|run| run.url.clone()) {
                    self.handle_action(&WorkspaceAction::OpenExternalUrl { url }, ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::SubmitProjectDev => {
                let Some(root) = self.project_dev_root.clone() else {
                    return;
                };
                let command = ctx.update_view(&self.project_dev_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                if command.is_empty() {
                    self.project_dev_error = Some(crate::i18n::translate("workspace.project_context.actions.enter-a-command-to-run", "Enter a command to run."));
                    ctx.notify();
                    return;
                }
                self.project_dev_root = None;
                self.project_dev_error = None;
                if let Some(tab_id) =
                    self.open_terminal_at_project(root.clone(), "Dev server", Some(command), ctx)
                {
                    self.dev_runs.insert(
                        root,
                        DevRun {
                            profile: None,
                            url: None,
                            tab_id: Some(tab_id),
                        },
                    );
                }
                self.sync_left_panel(ctx);
                ctx.notify();
            }
            WorkspaceAction::CancelProjectDev => {
                self.project_dev_root = None;
                self.project_dev_error = None;
                ctx.notify();
            }
            _ => {}
        }
    }
}
