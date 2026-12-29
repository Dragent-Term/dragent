use super::*;

impl WorkspaceView {
    pub(crate) fn refresh_prompt_worktrees(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(root) = self.selected_project_root().filter(|root| root.is_dir()) else {
            return;
        };
        let requested = root.clone();
        ctx.spawn(
            async move {
                let output = crate::git_cmd::GitCommand::new()
                    .args(["worktree", "list", "--porcelain"])
                    .current_dir(&requested)
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .no_window()
                    .output()
                    .ok()
                    .filter(|output| output.status.success())?;
                Some(
                    crate::workspace::project_naming::parse_worktree_list(
                        &String::from_utf8_lossy(&output.stdout),
                    )
                    .into_iter()
                    .map(|(path, branch)| crate::workspace::action::PromptWorktree { path, branch })
                    .collect::<Vec<_>>(),
                )
            },
            move |view, result, ctx| {
                if view.selected_project_root().as_ref() != Some(&root) {
                    return;
                }
                if let Some(worktrees) = result {
                    view.prompt_worktrees = worktrees;
                    ctx.notify();
                }
            },
        );
    }

    /// Open an interactive remote shell for an already-parsed SSH destination.
    /// The command is generated from typed fields only — raw user input never
    /// reaches the shell — and the destination is recorded in recents.
    /// When the target skips workspace routing (Hosts settings), fall back to
    /// a plain SSH terminal instead of the workspace-runtime path.
    pub(crate) fn connect_ssh_destination(
        &mut self,
        destination: crate::workspace::ssh::SshDestination,
        ctx: &mut ViewContext<Self>,
    ) {
        let target = destination.display();
        if !crate::settings::settings_tasks_hosts::routing_enabled_for(&target)
            || !crate::settings::settings_tasks_hosts::probe_allowed_for(&target)
        {
            self.open_new_workspace_tab(
                Some(&format!("SSH: {target}")),
                Some(&destination.shell_command()),
                ctx,
            );
            return;
        }
        self.add_remote_project(Some(destination), ctx);
    }

    pub(crate) fn add_project_mouse(
        states: &RefCell<HashMap<String, MouseStateHandle>>,
        key: &str,
    ) -> MouseStateHandle {
        states
            .borrow_mut()
            .entry(key.to_string())
            .or_insert_with(MouseStateHandle::default)
            .clone()
    }

    pub(crate) fn primary_button(
        theme: &Theme,
        ui_font: FamilyId,
        workspace_view_id: EntityId,
        mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
        key: &str,
        label: impl Into<String>,
        action: WorkspaceAction,
    ) -> Box<dyn Element> {
        let theme_owned = *theme;
        let label: String = label.into();
        Hoverable::new(Self::add_project_mouse(mouse_states, key), move |state| {
            Container::new(
                Text::new(label.clone(), ui_font, crate::theme::type_scale::body())
                    .with_color(if state.is_hovered() {
                        theme_owned.background
                    } else {
                        theme_owned.main_text()
                    })
                    .finish(),
            )
            .with_background_color(if state.is_hovered() {
                theme_owned.accent
            } else {
                theme_owned.surface_3()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_padding_left(16.0)
            .with_padding_right(16.0)
            .with_padding_top(9.0)
            .with_padding_bottom(9.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
        })
        .finish()
    }

    pub(crate) fn receive_project_folder(
        &mut self,
        root: PathBuf,
        intent: ProjectFolderIntent,
        ctx: &mut ViewContext<Self>,
    ) {
        // A remote project folder: the machine validated it when the project
        // was added (and offered to initialise Git), and adding it is the
        // user's trust decision. Open it like any other folder.
        if crate::remote_fs::is_remote(&root) {
            crate::remote_fs::ensure_stand_in(&root);
            self.workspace_trust.trust(&root);
            self.continue_project_folder_intent(root, intent, ctx);
            self.refresh_review_ship_state(ctx);
            return;
        }
        let root = root.canonicalize().unwrap_or(root);
        if !root.is_dir() {
            log::warn!(
                "[workspace-folder] selected path is not a directory: {}",
                root.display()
            );
            return;
        }
        // A plain folder holding repositories is a multi-repo anchor:
        // its scanned members become the project members, and the folder
        // itself stays non-git (no git-init offer for the anchor).
        let scanned_members = crate::settings::project_members::scan_anchor(&root);
        let is_anchor_folder = intent == ProjectFolderIntent::OpenFolder
            && !crate::console::dir_context::is_git_repo(&root)
            && !scanned_members.is_empty();
        // A project must be a git checkout for branches, worktrees, and
        // source control. Offer to initialize instead of refusing outright.
        // Standalone terminals stay git-free; only folder opens gate here.
        if intent == ProjectFolderIntent::OpenFolder
            && !crate::console::dir_context::is_git_repo(&root)
            && !is_anchor_folder
        {
            self.pending_git_init_root = Some(root);
            ctx.notify();
            return;
        }
        if !self.workspace_trust.is_trusted(&root)
            && crate::workspace::action_projects::workspace_trust_enforced()
        {
            self.pending_workspace_trust_document = None;
            self.pending_project_folder_intent = Some(intent);
            self.pending_workspace_trust = Some(root);
            ctx.notify();
            return;
        }
        // Persist the anchor scan when this folder anchors members: a
        // plain folder with repositories inside, or a git-rooted folder
        // with nested repositories. A lone git repo keeps the implicit
        // single-member form and stores nothing new.
        if scanned_members.len() > 1 || is_anchor_folder {
            let anchor = root.clone();
            crate::settings::RepoSettingsStore::mutate(&root, |settings| {
                settings.anchor_root = Some(anchor.display().to_string());
                settings.members = crate::settings::project_members::merge_members(
                    &anchor,
                    &settings.members,
                    &scanned_members,
                );
            });
        }
        self.continue_project_folder_intent(root, intent, ctx);
        self.refresh_review_ship_state(ctx);
    }

    /// Find a tab on `root` whose work is pristine: no work item yet, or a
    /// Draft work item with no work-scoped activity beyond its creation.
    pub(crate) fn pristine_work_tab_for_root(&self, root: &Path) -> Option<usize> {
        let pristine_tab_id = |tab: &PaneTab| {
            if tab.project_root.as_deref() != Some(root) {
                return None;
            }
            let work_item_id = tab.work_item_id?;
            let pristine = if work_item_id == self.workspace_work_item_id {
                Self::is_pristine_work_state(&self.workspace_state)
            } else {
                self.parked_workspace_work
                    .get(&work_item_id)
                    .is_some_and(|parked| Self::is_pristine_work_state(&parked.state))
            };
            pristine.then_some(tab.id)
        };

        // Prefer the work already in front of the user. If an older build left
        // more than one empty draft behind, resume the newest remaining tab.
        self.tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .and_then(pristine_tab_id)
            .or_else(|| self.tabs.iter().rev().find_map(pristine_tab_id))
    }

    /// Project-level terminal/UI events do not start a work item. A Draft is
    /// reusable until its first work-scoped event after creation; that includes
    /// the first user/Principal message, shaping, planning, file, or execution
    /// activity.
    pub(crate) fn is_pristine_work_state(state: &WorkspaceState) -> bool {
        let Some(work) = state.active_work() else {
            return true;
        };
        work.status == WorkStatus::Draft
            && !state.events().iter().any(|event| {
                event.work_item_id == Some(work.id)
                    && !matches!(&event.kind, WorkspaceEventKind::WorkCreated { .. })
            })
    }

    pub(crate) fn continue_project_folder_intent(
        &mut self,
        root: PathBuf,
        intent: ProjectFolderIntent,
        ctx: &mut ViewContext<Self>,
    ) {
        self.chat_tabs.place = None;
        self.selected_project_root = Some(root.clone());
        if !self.open_project_roots.contains(&root) {
            self.open_project_roots.push(root.clone());
        }
        // A project with its own default agent starts new work with it.
        if let Some(agent) = crate::workspace::action_projects::project_default_agent(&root) {
            self.turn_prompt_to(agent);
        }
        // New Work on a folder that already holds one untouched Draft must
        // resume it instead of stacking another blank tab. Work that started
        // (non-Draft status or any Principal conversation) falls through and
        // creates a new tab as before.
        if intent == ProjectFolderIntent::NewWork {
            if let Some(tab_id) = self.pristine_work_tab_for_root(&root) {
                self.new_tab_picker_open = false;
                self.exit_split_unless_contains(tab_id);
                self.switch_workspace_work_for_tab(tab_id, ctx);
                self.active_tab_id = tab_id;
                self.restore_document_owner_tab(tab_id, ctx);
                self.open_work_item_tab(WorkItemView::Conversation, ctx);
                self.set_active_terminal_sticky_headers(true, ctx);
                self.update_active_pane(ctx);
                self.refresh_all_tab_titles(ctx);
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.update_view(&self.shape_composer_editor, |editor, editor_ctx| {
                    editor.request_focus(editor_ctx);
                });
                ctx.notify();
                return;
            }
        }
        let label = match intent {
            ProjectFolderIntent::OpenFolder => crate::i18n::translate("workspace.view_projects.develop", "Develop"),
            ProjectFolderIntent::NewWork => NEW_WORK_LABEL.to_string(),
        };
        // Opening a folder enters the selected-project launcher. It does not
        // create a terminal, Work Item, or editor surface. The file explorer
        // remains hidden until Browse files (or a real surface) is chosen.
        // Existing tabs keep their own cwd untouched; future terminals inherit
        // this folder via `create_tab`.
        if intent == ProjectFolderIntent::OpenFolder {
            self.project_start_visible = true;
            self.project_start_mode = None;
            self.project_start_error = None;
            // Do NOT pre-set `document_index_root` here: `refresh_sidebar_projects`
            // owns the root transition (clear + rescan). Pre-setting it makes
            // the `root != document_index_root` check below false, so the new
            // folder's tree is never discovered and the explorer keeps showing
            // the stale root.
            self.workspace_trust.touch_recent(&root);
            self.project_start_recent_projects = self.workspace_trust.recent_roots();
            self.left_panel_visible = true;
            // The project prompt masks the file sidebar while preserving its
            // prior visibility for a workspace the user selects afterward.
            // The checkout is the worktree: record its branch for the prompt
            // screen's worktree/branch chips and tab titles.
            self.prompt_branch = crate::workspace::project_naming::local_branch_name(&root);
            // A project starts in its own folder; a worktree is the user's
            // choice from there.
            self.prompt_selected_worktree = Some(root.clone());
            // Opening a folder replaces the center surface (matching the
            // previous terminal-landing behavior): the explorer below must
            // switch roots instead of early-returning on editor ownership.
            self.document_center_open = false;
            // No active tab yet (or tabs belong to other roots), so
            // `update_active_pane` would early-return — refresh the
            // explorer explicitly for the new root.
            refresh_sidebar_projects(self, ctx);
            apply_sidebar_visibility(self, ctx);
            self.refresh_all_tab_titles(ctx);
            self.sync_left_panel(ctx);
            // The sidebar view caches its search/git context root from tab
            // switches; with no tab switch happening, point it at the new
            // folder explicitly so Files and Source Control populate.
            let sidebar_view = self.project_sidebar_view.clone();
            let context_root = Some(root.clone());
            ctx.update_view(&sidebar_view, |sidebar, sidebar_ctx| {
                sidebar.refresh_workspace_context(context_root, sidebar_ctx);
            });
            self.refresh_all_tab_titles(ctx);
            self.sync_left_panel(ctx);
            self.workspace_active_agent_tab = None;
            self.work_item_tab_open = false;
            self.work_item_tab_active = false;
            ctx.update_view(&self.prompt_editor, |editor, editor_ctx| {
                editor.request_focus(editor_ctx);
            });
            self.save_session(ctx);
            self.persistence_writer.flush();
            self.maybe_resume_pending_start(ctx);
            ctx.notify();
            return;
        }
        let new_tab =
            self.create_tab_with_cwd(ctx, Some(label), None, root.clone(), Some(root.clone()));
        self.active_tab_id = new_tab.id;
        self.split_tree = None;
        self.tabs.push(new_tab);
        self.project_start_visible = false;
        self.project_start_mode = None;
        self.project_start_error = None;
        self.workspace_trust.touch_recent(&root);
        self.project_start_recent_projects = self.workspace_trust.recent_roots();
        self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
        self.left_panel_visible = true;
        self.set_active_terminal_sticky_headers(true, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_left_panel(ctx);
        // New Work is an explicit request for its own workspace pane. The
        // terminal remains the current runtime owner, but the pane presents
        // the Work Item surface instead of appearing as an editor tab.
        self.workspace_active_agent_tab = None;
        self.document_center_open = false;
        self.document_terminal_visible = false;
        self.document_terminal_maximized = false;
        self.set_document_terminal_backdrops(false, ctx);
        self.sync_pane_activity(ctx);
        self.open_work_item_tab(WorkItemView::Conversation, ctx);
        self.save_session(ctx);
        self.maybe_resume_pending_start(ctx);
        ctx.notify();
    }
}

impl WorkspaceView {
    pub(crate) fn select_workspace_layout(
        &mut self,
        layout: BuiltInLayout,
        ctx: &mut ViewContext<Self>,
    ) {
        if layout == BuiltInLayout::Shape && self.agentic_workspace_enabled {
            self.open_work_item_tab(WorkItemView::Conversation, ctx);
            return;
        }
        if !matches!(
            layout,
            BuiltInLayout::Shape
                | BuiltInLayout::Coordinate
                | BuiltInLayout::Develop
                | BuiltInLayout::Review
        ) {
            return;
        }
        if layout != BuiltInLayout::Develop && !self.agentic_workspace_enabled {
            self.layout_menu_open = false;
            log::info!(
                "[agentic-workspace] ignored {:?} layout selection while experimental flag is disabled",
                layout
            );
            ctx.notify();
            return;
        }

        // Snapshot Develop before changing the active presentation. This only
        // records placement metadata; every registered view/process remains
        // alive and is rendered again when Develop is selected.
        self.layout_collection = self.capture_layout_collection(ctx);
        let result = match layout {
            BuiltInLayout::Shape => self
                .layout_collection
                .instance_for(
                    LayoutScope::WorkItem {
                        project_id: self.workspace_state.project().id,
                        work_item_id: self.workspace_work_item_id,
                    },
                    BuiltInLayout::Shape,
                )
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| self.shape_layout_instance()),
            BuiltInLayout::Coordinate => self
                .layout_collection
                .instance_for(
                    LayoutScope::WorkItem {
                        project_id: self.workspace_state.project().id,
                        work_item_id: self.workspace_work_item_id,
                    },
                    BuiltInLayout::Coordinate,
                )
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| self.coordinate_layout_instance()),
            BuiltInLayout::Review => self
                .layout_collection
                .instance_for(
                    LayoutScope::WorkItem {
                        project_id: self.workspace_state.project().id,
                        work_item_id: self.workspace_work_item_id,
                    },
                    BuiltInLayout::Review,
                )
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| self.review_layout_instance()),
            BuiltInLayout::Develop => self
                .layout_collection
                .instance_for(
                    LayoutScope::Project {
                        project_id: self.workspace_state.project().id,
                    },
                    BuiltInLayout::Develop,
                )
                .cloned()
                .ok_or(dragent_workspace_model::LayoutValidationError::UnknownActiveLayout),
            _ => return,
        };
        match result.and_then(|instance| self.layout_collection.upsert_and_activate(instance)) {
            Ok(()) => {
                self.layout_menu_open = false;
                self.save_session(ctx);
                ctx.notify();
            }
            Err(error) => {
                log::error!("[workspace-layout] could not switch to {layout:?}: {error}");
            }
        }
    }
}
