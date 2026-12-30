use super::*;

impl WorkspaceView {
    /// Include project headings inferred from workspace tabs as well as projects
    /// opened directly. Both kinds appear in the sidebar and must be hideable.
    pub(crate) fn sidebar_project_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        let home = crate::workspace::home::is_home;
        for root in self.open_project_roots.iter().filter(|root| !home(root)) {
            let project = self.project_root_of(root);
            if !roots.contains(&project) {
                roots.push(project);
            }
        }
        for workspace in self.workspaces.iter().filter(|known| !home(&known.root)) {
            let sidebar_root = self.project_root_of(&workspace.root);
            if !roots.contains(&sidebar_root) {
                roots.push(sidebar_root);
            }
        }
        roots
    }

    /// [`Self::sync_left_panel`] once for a burst of pane events. Status,
    /// title and agent-streaming events arrive many times per frame while
    /// agents work, and each sync re-resolves every workspace's project root
    /// on disk: syncing per event saturated the UI thread (main-thread hang
    /// reports sat in exactly this path). One pass per frame shows the same
    /// state.
    pub(crate) fn schedule_left_panel_sync(&mut self, ctx: &mut ViewContext<Self>) {
        if self.left_panel_sync_scheduled {
            return;
        }
        self.left_panel_sync_scheduled = true;
        ctx.spawn(Timer::after(PANE_EVENT_COALESCE), |view, _, ctx| {
            view.left_panel_sync_scheduled = false;
            view.sync_left_panel(ctx);
            ctx.notify();
        });
    }

    /// [`Self::save_session`] once for a burst of pane events; each save
    /// serializes every tab.
    pub(crate) fn schedule_session_save(&mut self, ctx: &mut ViewContext<Self>) {
        if self.session_save_scheduled {
            return;
        }
        self.session_save_scheduled = true;
        ctx.spawn(Timer::after(PANE_EVENT_COALESCE), |view, _, ctx| {
            view.session_save_scheduled = false;
            view.save_session(ctx);
        });
    }

    /// Push a snapshot of all tabs (plus active_tab_id / theme) into the
    /// LeftPanelView so it can render without touching WorkspaceView's fields.
    /// Call this after any mutation that changes what the sidebar should show.
    pub(crate) fn sync_left_panel(&self, ctx: &mut ViewContext<Self>) {
        // Runs after every pane change: keep browser bars' split buttons
        // pointing the right way too (only repaints on a change).
        self.sync_browser_split_icons(ctx);
        ctx.update_view(&self.project_sidebar_view, |view, vc| {
            if view
                .diff_comment
                .as_ref()
                .and_then(|c| c.workspace.as_ref())
                .is_some_and(|scope| {
                    scope != &(self.organisation_id.clone(), self.active_workspace_tab_id)
                })
            {
                view.diff_comment = None;
                view.diff_comment_drag = None;
                vc.notify();
            }
        });
        let sidebar_project_roots = self.sidebar_project_roots();
        // Sidebar navigation is a projection of workspace records only.
        // Neither pane titles nor agent runtime state participate here.
        let mut tab_data: Vec<left_panel::TabData> = self
            .workspaces
            .iter()
            .filter_map(|workspace| {
                let panes = if workspace.active_tab_id == self.active_workspace_tab_id {
                    &self.tabs
                } else {
                    &self
                        .parked_workspace_tabs
                        .iter()
                        .find(|surface| surface.id == workspace.active_tab_id)?
                        .panes
                };
                let pane = panes.first()?;
                let project = self.project_root_of(&workspace.root);
                if self.workspace_trust.is_hidden(&project) {
                    return None;
                }
                // Agent lifecycle across every surface of this workspace —
                // active and parked — folded by highest priority, so a
                // background failure or permission still surfaces.
                let mut agents = Vec::new();
                let mut agent_status = crate::workspace::worktree_status::WorktreeAgentStatus::Idle;
                for surface_id in &workspace.tab_ids {
                    let surface_panes = if *surface_id == self.active_workspace_tab_id {
                        Some(&self.tabs)
                    } else {
                        self.parked_workspace_tabs
                            .iter()
                            .find(|surface| surface.id == *surface_id)
                            .map(|surface| &surface.panes)
                    };
                    if let Some(surface_panes) = surface_panes {
                        for pane_tab in surface_panes {
                            let stop = self.agent_stop_state.get(&pane_tab.pane.pane_uuid(ctx));
                            let status = crate::workspace::worktree_status::pane_agent_status(
                                &pane_tab.pane,
                                stop,
                                ctx,
                            );
                            let tool = pane_tab.pane.active_ai_tool(ctx).or_else(|| {
                                pane_tab
                                    .pane
                                    .agent_id(ctx)
                                    .as_deref()
                                    .and_then(crate::console::ai_toolbar::AiTool::from_command)
                            });
                            if tool.is_some()
                                || pane_tab.pane.is_chat()
                                || pane_tab.pane.agent_id(ctx).is_some()
                                || pane_tab.pane.tab_session_kind(ctx)
                                    == crate::agent::TabSessionKind::Agent
                            {
                                let chip = crate::workspace::workspace_tab_strip::chip_for_pane(
                                    pane_tab,
                                    ctx,
                                    &self.cached_custom_agents,
                                    self.theme.is_dark,
                                );
                                let image = match chip.icon {
                                    crate::workspace::workspace_tab_strip::SurfaceChipIcon::Asset(path) => {
                                        Some(crate::workspace::AgentImage::Bundled(path))
                                    }
                                    crate::workspace::workspace_tab_strip::SurfaceChipIcon::File(path) => {
                                        Some(crate::workspace::AgentImage::File(path))
                                    }
                                    _ => None,
                                };
                                agents.push(crate::workspace::worktree_status::SidebarAgent {
                                    image,
                                    pane_id: pane_tab.pane.pane_uuid(ctx),
                                    tool,
                                    cli: tool.is_some(),
                                    activity_known: tool.is_none(),
                                    now: crate::workspace::agent_now::of_pane(&pane_tab.pane, ctx),
                                    status: status.clone(),
                                    base_status: status.clone(),
                                });
                            }
                            agent_status = crate::workspace::worktree_status::WorktreeAgentStatus::pick_higher(
                                agent_status,
                                status,
                            );
                        }
                    }
                }
                // Per-worktree git + PR state resolve from caches (populated
                // off-thread); the row hides whatever is missing or clean.
                let git_root = crate::workspace::canonical_memo::canonical_or_same(&workspace.root);
                let git = self.worktree_git_cache.get(&git_root).cloned();
                // Home is no repository and belongs to no project.
                let home = crate::workspace::home::is_home(&workspace.root);
                if git.is_none() && !home {
                    self.refresh_worktree_git_status(git_root.clone(), ctx);
                }
                let git = git.unwrap_or_default();
                let pr = self
                    .review_pr_cache
                    .get(&git_root)
                    .and_then(crate::workspace::worktree_status::pr_badge_from_cached);
                // One saved in another language, or under its old name.
                let title = match home {
                    true => crate::workspace::home::title(),
                    false => crate::workspace::naming::shown_title(&workspace.root, &workspace.title),
                };
                Some(left_panel::TabData {
                    id: pane.id,
                    workspace_id: Some(workspace.id),
                    label: title.clone(),
                    title: title.clone(),
                    branch_subtitle: None,
                    group: self
                        .workspace_trust
                        .workspace_group(&workspace.root)
                        .map(str::to_string),
                    color: panes.iter().find_map(|pane| pane.color),
                    is_running: false,
                    cwd: workspace.root.to_string_lossy().into_owned(),
                    project_key: (!home).then(|| project.to_string_lossy().into_owned()),
                    project_label: project
                        .file_name()
                        .filter(|_| !home)
                        .map(|name| name.to_string_lossy().into_owned()),
                    purpose_label: title,
                    is_work_item: true,
                    ai_tool: None,
                    last_command: None,
                    is_shared: false,
                    agent_status,
                    agents,
                    diff_files: git.files_changed + git.untracked,
                    diff_added: git.insertions,
                    diff_deleted: git.deletions,
                    committed: git.committed,
                    pr,
                    git_root: Some(git_root),
                    branch: git.branch,
                })
            })
            .collect();
        let projects = sidebar_project_roots
            .iter()
            .filter(|root| !self.workspace_trust.is_hidden(root))
            .map(|root| left_panel::ProjectData {
                key: root.to_string_lossy().into_owned(),
                groups: self.workspace_trust.groups(root),
                group_colors: self.workspace_trust.group_colors(root),
                hidden_groups: self.workspace_trust.hidden_groups(root),
                label: crate::workspace::project_naming::sidebar_project_label(root),
                icon: crate::workspace::project_icons::icon_for(root),
                pinned: false,
                dev_running: self.dev_runs.contains_key(root),
            })
            .collect();
        let hidden_projects = sidebar_project_roots
            .iter()
            .filter(|root| self.workspace_trust.is_hidden(root))
            .map(|root| left_panel::ProjectData {
                key: root.to_string_lossy().into_owned(),
                groups: self.workspace_trust.groups(root),
                group_colors: self.workspace_trust.group_colors(root),
                hidden_groups: self.workspace_trust.hidden_groups(root),
                label: crate::workspace::project_naming::sidebar_project_label(root),
                icon: None,
                pinned: false,
                dev_running: self.dev_runs.contains_key(root),
            })
            .collect();
        #[cfg(not(target_family = "wasm"))]
        let automation_failures = self.automation_failures(ctx);
        #[cfg(target_family = "wasm")]
        let automation_failures = 0;
        // The app rail shows the same count; repaint when it changes.
        if self.rail_automation_failures.replace(automation_failures) != automation_failures {
            ctx.notify();
        }
        let active_tab_id = tab_data
            .iter()
            .find(|row| {
                row.workspace_id.is_some_and(|id| {
                    self.workspaces.iter().any(|workspace| {
                        workspace.id == id
                            && workspace.tab_ids.contains(&self.active_workspace_tab_id)
                    })
                })
            })
            .map(|row| row.id)
            .unwrap_or(self.active_tab_id);
        let workspace_visible = !(self.settings_open
            || self.automations_open
            || self.teams_open
            || self.tasks_open
            || self.pull_requests_open
            || self.project_start_visible);
        let theme = self.theme;
        let content_theme = if workspace_visible {
            self.workspace_theme()
        } else {
            self.theme
        };
        // The pane the person actually opened: only its Review dot clears.
        // Other tabs in the same workspace keep theirs until opened.
        let active_pane_uuid = self
            .tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .map(|tab| tab.pane.pane_uuid(ctx));
        let setup_card = self.setup_card_cached(ctx);
        let setup_terminal = self.setup_terminal_tab();
        let coordination = crate::workspace::team_place::as_panes(&self.coordination_groups);
        ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
            // Preserve the latest hook snapshot between ordinary UI syncs.
            for tab in &mut tab_data {
                for agent in &mut tab.agents {
                    if agent.cli {
                        if let Some(old) = lp
                            .tabs
                            .iter()
                            .flat_map(|tab| &tab.agents)
                            .find(|old| old.pane_id == agent.pane_id && old.activity_known)
                        {
                            agent.status = old.status.clone();
                            agent.activity_known = true;
                            agent.now = old.now.clone();
                        }
                    }
                }
                tab.agent_status = tab.agents.iter().fold(
                    crate::workspace::worktree_status::WorktreeAgentStatus::Idle,
                    |status, agent| {
                        crate::workspace::worktree_status::WorktreeAgentStatus::pick_higher(
                            status,
                            agent.status.clone(),
                        )
                    },
                );
            }
            let newly_active = workspace_visible && lp.active_tab_id != Some(active_tab_id);
            let made = crate::teams::workers::all();
            lp.coordination =
                crate::workspace::coordination_row::assign(&coordination, &tab_data, &made);
            lp.without_rows = crate::workspace::coordination_row::without_rows(&lp.coordination, &tab_data, &made);
            let runs = crate::automations::rows::all();
            lp.without_rows.extend(crate::workspace::coordination_row::made_by_runs(&runs, &tab_data));
            lp.set_tabs(tab_data);
            if newly_active {
                if let Some(pane) = active_pane_uuid {
                    lp.acknowledge_pane_activity(pane);
                }
            }
            // Drop pins for projects/workspaces that no longer exist.
            lp.pinned_project_roots.retain(|pinned| {
                sidebar_project_roots
                    .iter()
                    .any(|root| root.to_string_lossy() == *pinned)
            });
            lp.pinned_workspace_roots.retain(|pinned| {
                self.workspaces
                    .iter()
                    .any(|workspace| workspace.root.to_string_lossy() == *pinned)
            });
            let mut projects: Vec<left_panel::ProjectData> = projects;
            lp.arrange_projects(&mut projects);
            let pinned = lp.pinned_project_roots.clone();
            for project in &mut projects {
                project.pinned = pinned.iter().any(|root| root == &project.key);
            }
            lp.projects = projects;
            lp.custom_agents.clone_from(&self.cached_custom_agents);
            lp.hidden_projects = hidden_projects;
            lp.active_tab_id = workspace_visible.then_some(active_tab_id);
            (lp.setup_card, lp.launch_profiles, lp.project_actions) = setup_card;
            lp.setup_terminal = setup_terminal;
            lp.scripts_root = self
                .workspaces
                .iter()
                .find(|workspace| workspace.active_tab_id == self.active_workspace_tab_id)
                .map(|workspace| workspace.root.clone())
                .filter(|root| !crate::workspace::home::is_home(root));
            lp.scripts_collapsed = self.scripts_collapsed;
            lp.dev_script_fallback =
                if lp.launch_profiles.is_empty() && lp.project_actions.is_empty() {
                    lp.scripts_root
                        .as_deref()
                        .and_then(crate::workspace::package_scripts::suggest_dev_script)
                } else {
                    None
                };
            lp.theme = theme;
            // Repaint while any synced row needs animation. Static states
            // (idle, review) clear on focus-driven syncs instead.
            if (lp
                .tabs
                .iter()
                .any(|tab| tab.agents.iter().any(|agent| agent.cli))
                || lp.project_actions.iter().any(|action| action.running))
                && lp.spinner_tick_gen == 0
            {
                lp.spinner_tick_gen += 1;
                let generation = lp.spinner_tick_gen;
                lp.tick_agent_spinner(generation, lp_ctx);
            }
            lp_ctx.notify();
        });
        self.sync_chat_list(ctx);
        ctx.update_view(&self.project_sidebar_view, |ps, ps_ctx| {
            if ps.theme.accent != content_theme.accent
                || ps.theme.background != content_theme.background
                || ps.theme.id != content_theme.id
            {
                ps.set_theme(content_theme, ps_ctx);
            }
            ps_ctx.notify();
        });
        #[cfg(not(target_family = "wasm"))]
        self.push_run_activity(ctx);
        // The Tasks page's attachable projects follow the open projects,
        // so a project opened while the page stays visible shows up in the
        // task detail panel without reopening the page. Unchanged lists
        // skip the repaint inside the setter.
        if self.tasks_open {
            let projects =
                crate::workspace::tasks_host::project_refs_for_roots(&sidebar_project_roots);
            let page = self.tasks_view.clone();
            ctx.update_view(&page, |page, page_ctx| {
                page.set_available_projects(projects, page_ctx)
            });
        }
        self.resolve_project_roots_later(ctx);
        self.resolve_project_icons_later(ctx);
    }

    /// Find pictures for projects the sidebar showed without one yet, on a
    /// background thread; re-sync when one turns up.
    pub(crate) fn resolve_project_icons_later(&self, ctx: &mut ViewContext<Self>) {
        if self.project_icons_resolving.get() {
            return;
        }
        let roots = crate::workspace::project_icons::take_pending();
        if roots.is_empty() {
            return;
        }
        self.project_icons_resolving.set(true);
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    roots
                        .into_iter()
                        .map(|root| {
                            let icon = crate::workspace::project_icons::resolve(&root);
                            (root, icon)
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            |view, found, ctx| {
                view.project_icons_resolving.set(false);
                if crate::workspace::project_icons::remember(found) {
                    view.schedule_left_panel_sync(ctx);
                } else {
                    view.resolve_project_icons_later(ctx);
                }
            },
        );
    }

    /// The sidebar project heading of a workspace folder, never touching the
    /// disk on the main thread: a folder not worked out yet stands for
    /// itself until the background pass names it.
    pub(crate) fn project_root_of(&self, root: &Path) -> PathBuf {
        crate::workspace::project_naming::known_sidebar_project_root(root)
    }

    /// Work out, on a background thread, the headings the last sync asked
    /// about (and, once per run, every folder's again); re-sync when one
    /// changes.
    pub(crate) fn resolve_project_roots_later(&self, ctx: &mut ViewContext<Self>) {
        if self.project_roots_resolving.get() {
            return;
        }
        let mut roots = crate::workspace::project_naming::take_pending_project_roots();
        if !self.project_roots_checked.replace(true) {
            roots.extend(self.open_project_roots.iter().cloned());
            roots.extend(
                self.workspaces
                    .iter()
                    .map(|workspace| workspace.root.clone()),
            );
        }
        roots.sort();
        roots.dedup();
        if roots.is_empty() {
            return;
        }
        self.project_roots_resolving.set(true);
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    roots
                        .into_iter()
                        .map(|root| {
                            let project =
                                crate::workspace::project_naming::resolve_sidebar_project_root(
                                    &root,
                                );
                            (root, project)
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            |view, found, ctx| {
                view.project_roots_resolving.set(false);
                if crate::workspace::project_naming::remember_project_roots(found) {
                    view.schedule_left_panel_sync(ctx);
                } else {
                    // Folders asked about while this pass ran.
                    view.resolve_project_roots_later(ctx);
                }
            },
        );
    }

    /// Refresh one worktree's cached git status off-thread, then re-sync the
    /// sidebar so the trailing slot paints it. Fire-and-forget: missing cache
    /// entries render clean until the query lands.
    pub(crate) fn refresh_worktree_git_status(
        &self,
        root: std::path::PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        // Each query holds a background thread until git answers; repeated
        // refreshes of one slow repository used to occupy all of them.
        if !self.worktree_git_inflight.borrow_mut().insert(root.clone()) {
            return;
        }
        let key = root.clone();
        ctx.spawn(
            async move { crate::workspace::worktree_status::query_worktree_git_status(&root) },
            move |view, status, ctx| {
                view.worktree_git_inflight.borrow_mut().remove(&key);
                if let Some(status) = status {
                    let remembered = view.worktree_git_remembered.remove(&key);
                    let unchanged = view.worktree_git_cache.get(&key) == Some(&status);
                    let previous = view
                        .worktree_git_cache
                        .get(&key)
                        .filter(|known| known.branch != status.branch)
                        .map(|known| known.branch.clone());
                    let previous_head = view
                        .worktree_git_cache
                        .get(&key)
                        .and_then(|known| known.head.clone());
                    let head_changed = previous_head.is_some()
                        && status.head.is_some()
                        && previous_head != status.head;
                    let current = status.branch.clone();
                    let head = status.head.clone();
                    view.worktree_git_cache.insert(key.clone(), status);
                    if !unchanged {
                        let saved = view.worktree_git_cache.clone();
                        crate::bg::detach(move || {
                            crate::workspace::worktree_status::save_statuses(&saved)
                        });
                    }
                    // A remembered branch is last run's: a different live
                    // one was switched while Dragent was closed, not now.
                    let previous = previous.filter(|_| !remembered);
                    if let Some(previous) = previous {
                        view.on_branch_changed(&key, previous.as_deref(), current.as_deref(), ctx);
                    }
                    // Branch/commit changed: run the config's refresh
                    // steps (once per commit, setup-trust gated).
                    if head_changed {
                        if let Some(head) = &head {
                            view.maybe_run_refresh(&key, head, ctx);
                        }
                    }
                    view.sync_left_panel(ctx);
                    // A multi-repo workspace's repository sections follow
                    // (throttled; pull requests are a network call).
                    if !unchanged && view.active_project_root().as_ref() == Some(&key) {
                        view.refresh_workspace_repo_statuses(false, ctx);
                    }
                    // The creation screen's Changes row reads this cache.
                    ctx.notify();
                }
            },
        );
    }

    /// The Changes row of the creation screen's Environment card: line counts of the UNCOMMITTED work (staged
    /// + unstaged against HEAD, summed over an anchor's members) plus
    /// cheap ahead/behind commit counts against the selected start branch.
    /// Never a whole-tree diff against an arbitrary branch, which grows
    /// with the distance between branches. Runs off-thread; an answer for
    /// a base that has since changed is dropped.
    pub(crate) fn refresh_creation_changes(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(root) = self.selected_project_root().filter(|root| root.is_dir()) else {
            self.creation_changes = None;
            self.creation_changes_ahead_behind = None;
            self.creation_changes_base = None;
            return;
        };
        self.refresh_creation_repo_statuses(ctx);
        let selected = self.worktree_start_branch.clone();
        let asked = format!(
            "{}::{}",
            root.display(),
            selected.clone().unwrap_or_default()
        );
        self.creation_changes_base = Some(asked.clone());
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    // The project itself when it is a checkout; else every
                    // git member of a multi-repo anchor.
                    let repos: Vec<PathBuf> = if crate::console::dir_context::is_git_repo(&root) {
                        vec![root.clone()]
                    } else {
                        // Already on a blocking thread: wait for the
                        // machine's own classification for remote anchors.
                        crate::settings::project_members::scan_anchor_blocking(&root)
                            .into_iter()
                            .filter(|member| member.kind.is_git())
                            .map(|member| PathBuf::from(member.source_path))
                            .collect()
                    };
                    let mut added = 0usize;
                    let mut deleted = 0usize;
                    let mut any = false;
                    let mut ahead_behind = None;
                    for repo in repos {
                        let git = |args: &[&str]| {
                            crate::git_cmd::GitCommand::new()
                                .no_window()
                                .current_dir(&repo)
                                .args(args)
                                .env("GIT_TERMINAL_PROMPT", "0")
                                .output()
                                .ok()
                                .filter(|output| output.status.success())
                        };
                        // Uncommitted work against HEAD (the index and the
                        // working tree together).
                        if let Some(output) = git(&["diff", "--numstat", "HEAD", "--"]) {
                            any = true;
                            let text = String::from_utf8_lossy(&output.stdout);
                            for line in text.lines() {
                                let mut parts = line.split('\t');
                                if let (Some(a), Some(d)) = (parts.next(), parts.next()) {
                                    added += a.parse::<usize>().unwrap_or(0);
                                    deleted += d.parse::<usize>().unwrap_or(0);
                                }
                            }
                        }
                        // Ahead / behind the picked base, by commit count
                        // (cheap), from the first repo that has it.
                        if ahead_behind.is_none() {
                            let base = selected.clone().or_else(|| {
                                crate::workspace::project_naming::local_branch_name(&repo)
                            });
                            if let Some(base) = base {
                                if let Some(output) = git(&[
                                    "rev-list",
                                    "--left-right",
                                    "--count",
                                    &format!("{base}...HEAD"),
                                ]) {
                                    let text = String::from_utf8_lossy(&output.stdout);
                                    let mut counts = text.split_whitespace();
                                    if let (Some(behind), Some(ahead)) =
                                        (counts.next(), counts.next())
                                    {
                                        ahead_behind = Some((
                                            ahead.parse().unwrap_or(0),
                                            behind.parse().unwrap_or(0),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    (any.then_some((added, deleted)), ahead_behind)
                })
                .await
                .unwrap_or((None, None))
            },
            move |view, (changes, ahead_behind), ctx| {
                if view.creation_changes_base.as_deref() != Some(asked.as_str()) {
                    return;
                }
                view.creation_changes = changes;
                view.creation_changes_ahead_behind = ahead_behind;
                ctx.notify();
            },
        );
    }

    /// A terminal's git model saw `branch` at `repo_root`. When the sidebar
    /// knows a different one, the branch was switched or renamed (anywhere,
    /// even outside Dragent): refreshing the worktree's status spreads it.
    pub(crate) fn notice_branch(
        &self,
        repo_root: &std::path::Path,
        branch: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let known = self
            .worktree_git_cache
            .iter()
            .map(|(root, status)| (root.as_path(), status.branch.as_deref()));
        if let Some(root) = stale_checkout(known, repo_root, branch) {
            self.refresh_worktree_git_status(root, ctx);
        }
    }

    /// A checkout's branch changed (renamed in Dragent, or switched or
    /// renamed in a terminal): every place that shows it updates now. Tab
    /// titles, the window title, the sidebar's project cards and rows, the
    /// project screen's branch picker, the status bar and Source Control.
    pub(crate) fn on_branch_changed(
        &mut self,
        root: &std::path::Path,
        previous: Option<&str>,
        current: Option<&str>,
        ctx: &mut ViewContext<Self>,
    ) {
        let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let under = |path: &std::path::Path| {
            let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            path.starts_with(&canonical)
        };
        // A workspace named after its branch (no name of its own) follows it.
        if let (Some(previous), Some(current)) = (previous, current) {
            let mut renamed = false;
            for workspace in &mut self.workspaces {
                let same = workspace
                    .root
                    .canonicalize()
                    .unwrap_or_else(|_| workspace.root.clone())
                    == canonical;
                if same && workspace.title == previous {
                    workspace.title = current.to_string();
                    renamed = true;
                }
            }
            if renamed {
                self.save_session(ctx);
            }
        }
        // Remote checkouts keep their `.git` answers briefly.
        #[cfg(not(target_family = "wasm"))]
        crate::remote_fs::forget_cached();
        // A pull request belongs to its branch.
        self.review_pr_cache.remove(&canonical);
        self.review_pr_cache.remove(root);
        self.spawn_worktree_pr_refresh(root.to_path_buf(), ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        if self
            .selected_project_root()
            .is_some_and(|selected| under(&selected))
        {
            self.refresh_prompt_branches(ctx);
            self.refresh_prompt_worktrees(ctx);
        }
        let cards = self.project_sidebar_model.clone();
        ctx.update_model(&cards, |model, model_ctx| {
            model.refresh_branch(&canonical, model_ctx)
        });
        // The status bar and Source Control read each terminal's git model.
        let terminals: Vec<_> = self
            .tabs
            .iter()
            .chain(
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter()),
            )
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Terminal(terminal) => {
                    let cwd = tab
                        .project_root
                        .clone()
                        .unwrap_or_else(|| tab.pane.cwd(ctx));
                    under(&cwd).then(|| (terminal.clone(), cwd))
                }
                _ => None,
            })
            .collect();
        for (terminal, cwd) in terminals {
            let model = terminal.read(ctx, |terminal, _| terminal.git_repo_status());
            ctx.update_model(&model, |model, model_ctx| {
                model.refresh_bypass_throttle(cwd, model_ctx)
            });
        }
        let mut repositories: Vec<PathBuf> = self
            .member_git_models
            .iter()
            .map(|(root, _)| root.clone())
            .collect();
        if let Some(folder) = self.folder_git_root.clone() {
            if !repositories.contains(&folder) {
                repositories.push(folder);
            }
        }
        for repository in repositories {
            if under(&repository) {
                self.refresh_repository_model(&repository, None, ctx);
            }
        }
        self.sync_left_panel(ctx);
        ctx.notify();
    }

    /// Refresh one worktree's cached PR state off-thread (no comments — the
    /// badge only needs identity, state, and checks). Keyed by the same
    /// canonical root the sidebar rows read.
    pub(crate) fn spawn_worktree_pr_refresh(
        &mut self,
        root: std::path::PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        // Same canonical key the sidebar rows read, whatever form callers pass.
        let key = root.canonicalize().unwrap_or_else(|_| root.clone());
        ctx.spawn(
            async move { crate::workspace::review_pr_service::query_review_pr_state(Some(root), false) },
            move |view, queried, ctx| {
                if let Some(pr) = queried.pr {
                    #[cfg(not(target_family = "wasm"))]
                    view.sync_task_pull_request(&key, &pr, ctx);
                    let branch = pr.head_branch.clone();
                    view.review_pr_cache.insert(
                        key,
                        crate::workspace::review_pr_service::CachedReviewPr {
                            branch,
                            pr: Some(pr),
                            comments: Vec::new(),
                            error: queried.error,
                        },
                    );
                    view.sync_left_panel(ctx);
                } else if queried.error.is_none() {
                    // An error (no network) says nothing about the pull
                    // request: what was known stays.
                    view.review_pr_cache.remove(&key);
                    view.sync_left_panel(ctx);
                }
            },
        );
    }

    /// Record a fresh completion for the green review dot until the user
    /// acknowledges it by visiting the pane. Stale records for closed panes are
    /// pruned here so the map never grows without bound.
    /// The person looked at this pane (here or on their phone): its last
    /// finish or failure is seen. With no turn recorded yet, a failed last
    /// command would show Failed for good; a seen, finished turn is noted
    /// instead. True when anything changed.
    pub(crate) fn mark_pane_seen(&mut self, pane: Uuid) -> bool {
        let now = crate::workspace::worktree_status::now_ms();
        match self.agent_stop_state.get_mut(&pane) {
            Some(record) if record.seen_at_ms < record.stopped_at_ms => {
                record.seen_at_ms = now;
                true
            }
            Some(_) => false,
            None => {
                self.agent_stop_state.insert(
                    pane,
                    crate::workspace::worktree_status::AgentStopState {
                        stopped_at_ms: now,
                        seen_at_ms: now,
                        failed: false,
                    },
                );
                true
            }
        }
    }

    pub(crate) fn record_agent_stop(
        &mut self,
        pane_uuid: Uuid,
        failed: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let now = crate::workspace::worktree_status::now_ms();
        self.agent_stop_state.insert(
            pane_uuid,
            crate::workspace::worktree_status::AgentStopState {
                stopped_at_ms: now,
                seen_at_ms: 0,
                failed,
            },
        );
        let live: std::collections::HashSet<Uuid> = self
            .tabs
            .iter()
            .map(|tab| tab.pane.pane_uuid(ctx))
            .chain(
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter())
                    .map(|pane| pane.pane.pane_uuid(ctx)),
            )
            .collect();
        self.agent_stop_state.retain(|uuid, _| live.contains(uuid));
        // Settle hooks: a finished turn in a workspace runs its
        // stop_on_settle / run_on_settle actions (deduped per stop).
        self.settle_pane_turn(pane_uuid, now, ctx);
    }

    /// The project root owning a pane, across active and parked surfaces:
    /// the tab's root or, for a tab opened before its workspace was
    /// assigned, the folder its shell is running in.
    pub(crate) fn project_root_for_pane<C: ReadView>(
        &self,
        pane_uuid: Uuid,
        ctx: &C,
    ) -> Option<PathBuf> {
        fn root_of<C: ReadView>(tab: &PaneTab, ctx: &C) -> Option<PathBuf> {
            tab.project_root.clone().or_else(|| {
                let cwd = tab.pane.cwd(ctx);
                cwd.is_dir().then_some(cwd)
            })
        }
        self.tabs
            .iter()
            .find(|tab| tab.pane.pane_uuid(ctx) == pane_uuid)
            .and_then(|tab| root_of(tab, ctx))
            .or_else(|| {
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter())
                    .find(|tab| tab.pane.pane_uuid(ctx) == pane_uuid)
                    .and_then(|tab| root_of(tab, ctx))
            })
    }

    /// Settle hooks for one finished turn of the pane's workspace.
    /// `stopped_at_ms` is the finish report's own instant (a provider
    /// hook's timestamp, or now for a terminal/controller stop) so
    /// repeated reports of one turn dedupe in `claim_settle`.
    pub(crate) fn settle_pane_turn(
        &mut self,
        pane_uuid: Uuid,
        stopped_at_ms: i64,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(root) = self.project_root_for_pane(pane_uuid, ctx) else {
            log::warn!("[project-action] settle for pane {pane_uuid} skipped: no project root");
            return;
        };
        self.on_agent_settled(&root, stopped_at_ms, ctx);
    }

    /// Stable project root owning a tab id, across active and parked surfaces.
    pub(crate) fn project_root_for_tab(&self, tab_id: usize) -> Option<std::path::PathBuf> {
        self.tabs
            .iter()
            .find(|tab| tab.id == tab_id)
            .and_then(|tab| tab.project_root.clone())
            .or_else(|| {
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter())
                    .find(|pane| pane.id == tab_id)
                    .and_then(|pane| pane.project_root.clone())
            })
    }
}

/// Re-detect project cards from the open tabs' CWDs.
/// git roots actually changed (see `ProjectSidebarModel::refresh_all_cwds`).
pub(crate) fn refresh_sidebar_projects(
    view: &mut WorkspaceView,
    ctx: &mut ViewContext<WorkspaceView>,
) {
    // Folder git status is independent of explorer ownership: even while the
    // editor owns the center, a folder-only workspace keeps its status fresh.
    view.sync_folder_git_model(ctx);
    // While the document editor owns the center workspace, its docked terminal
    // is an auxiliary shell. Its `cd` events must not move the explorer or
    // invalidate the file currently being edited; the normal terminal layout
    // resumes root tracking when the document is closed.
    let follows_terminal_cwd = !view.document_center_open
        && !view.project_start_visible
        && view
            .tabs
            .iter()
            .find(|tab| tab.id == view.active_tab_id)
            .is_some_and(|tab| !tab.pane.is_settings() && tab.project_root.is_none());
    let active_cwd = view.sidebar_context_root(ctx);
    if follows_terminal_cwd {
        // Git actions must use the same live directory as the Files panel.
        view.git_panel_state.borrow_mut().cwd = active_cwd.as_ref().map(|cwd| {
            crate::workspace::project_sidebar::find_git_root(cwd).unwrap_or_else(|| cwd.clone())
        });
    }
    // CWD changes must also invalidate folder-scoped search and Git history,
    // not just refresh the tree when switching tabs.
    let sidebar_view = view.project_sidebar_view.clone();
    let context_root = active_cwd.clone();
    ctx.update_view(&sidebar_view, |sidebar, sidebar_ctx| {
        sidebar.refresh_workspace_context(context_root, sidebar_ctx);
    });
    let cwds = if let Some(ref cwd) = active_cwd {
        vec![cwd.clone()]
    } else {
        vec![]
    };
    let psm = view.project_sidebar_model.clone();
    ctx.update_model(&psm, |m, mc| {
        m.refresh_all_cwds(&cwds, active_cwd.clone(), mc)
    });
    if view.document_center_open {
        return;
    }
    if let Some(root) = active_cwd.filter(|cwd| cwd.is_dir()) {
        // File listing is always safe: the tree populates immediately on
        // open. Trust only gates code execution (settings, language
        // servers) elsewhere — never the listing.
        view.arm_document_tree_watcher(&root);
        let root_changed = root != view.document_index_root;
        if root_changed || view.document_index.entries().is_empty() {
            if root_changed {
                view.document_index_root = root.clone();
                view.document_index = ProjectDocumentIndex::default();
                view.document_center_open = false;
            }
            let expected_root = root.clone();
            let sidebar_model = view.project_sidebar_model.clone();
            // A hidden document still belongs to its original tab. Refreshing
            // another tab's explorer must not destroy that document's preview,
            // buffer, undo history, or draft. With no owner, this is a normal
            // root change and the obsolete document state can be released.
            let clear_document = view.document_tab_id.is_none();
            if root_changed {
                view.explorer_prompt = None;
                view.explorer_operation_error = None;
                ctx.update_model(&sidebar_model, |model, model_ctx| {
                    model.clear_documents(model_ctx);
                    if clear_document {
                        model.clear_document(model_ctx);
                    }
                });
            }
            // Listing is safe before trust: scan now so the explorer switches
            // to the newly opened folder immediately. Trust only gates
            // servers/settings, handled at their own sites.
            log::debug!(
                "[editor-tree] scanning root={} trusted={}",
                root.display(),
                view.workspace_trust.is_trusted(&root)
            );
            // Populate the top level synchronously so the Files tab can never
            // sit empty while the full recursive scan runs in the background.
            // Single-level `read_dir` is cheap locally; a remote root's
            // listing crosses the network, so it comes only from the
            // background pass below (last-known/empty meanwhile).
            let is_remote_root = crate::remote_fs::is_remote(&root);
            let top_level = if is_remote_root {
                ProjectDocumentIndex::default()
            } else {
                let _guard = dragent_host::ui_thread::blocking("explorer top-level scan");
                crate::workspace::project_documents::discover_directory(
                    &root,
                    std::path::Path::new(""),
                )
            };
            log::debug!(
                "[editor-tree] top-level root={} entries={}",
                root.display(),
                top_level.entries().len()
            );
            view.document_index = top_level.clone();
            ctx.update_model(&sidebar_model, |model, model_ctx| {
                model.set_documents(top_level, model_ctx);
            });
            // Standalone shells may start in home or another large directory.
            // Their explorer loads children on expansion instead of walking
            // the entire directory tree every time the shell changes CWD.
            // (Remote roots still take the background pass: it is their
            // only listing.)
            if follows_terminal_cwd && !is_remote_root {
                ctx.notify();
                return;
            }
            ctx.spawn(
                async move {
                    (
                        root.clone(),
                        crate::workspace::project_documents::discover(&root),
                    )
                },
                move |view, (root, index), ctx| {
                    if view.document_index_root != expected_root || root != expected_root {
                        log::debug!(
                            "[editor-tree] ignored stale refresh scanned_root={} current_root={}",
                            root.display(),
                            view.document_index_root.display()
                        );
                        return;
                    }
                    log::debug!(
                        "[editor-tree] applied refreshed root={} entries={}",
                        root.display(),
                        index.entries().len()
                    );
                    view.document_index = index.clone();
                    ctx.update_model(&sidebar_model, |model, model_ctx| {
                        model.set_documents(index, model_ctx);
                    });
                    ctx.notify();
                },
            );
        }
    }
}
/// Show/hide the explorer based on whether the active pane has a valid folder.
///
/// A deliberate close WINS: once the user has closed the panel it stays closed
/// until they open it again, no matter how many times this runs.
pub(crate) fn apply_sidebar_visibility(view: &mut WorkspaceView, ctx: &ViewContext<WorkspaceView>) {
    // Right panel stays visible until the user collapses it themselves.
    // No auto-hide on empty session / no file / untrusted root.
    if view.right_panel_user_closed {
        view.right_panel_visible = false;
        view.environment_overlay_floating = false;
        return;
    }
    let _ = ctx;
    view.right_panel_visible = true;
}
pub(crate) fn subscribe_workspace_pane(
    tab_id: usize,
    pane: &WorkspacePane,
    writer: std::sync::mpsc::SyncSender<dragent_persistence::ModelEvent>,
    ctx: &mut ViewContext<WorkspaceView>,
) {
    match pane {
        WorkspacePane::Terminal(terminal) => {
            subscribe_terminal_pane(Some(tab_id), terminal, writer, true, ctx)
        }
        WorkspacePane::Browser(browser) => {
            crate::workspace::browser_tabs::subscribe_browser_pane(tab_id, browser, ctx)
        }
        WorkspacePane::Chat(chat) => {
            crate::workspace::chat_tabs::subscribe_chat_pane(tab_id, chat, ctx)
        }
        WorkspacePane::Settings(_) => {}
    }
}
pub(crate) fn subscribe_terminal_pane(
    tab_id: Option<usize>,
    pane: &ViewHandle<TerminalView>,
    writer: std::sync::mpsc::SyncSender<dragent_persistence::ModelEvent>,
    tracks_workspace_context: bool,
    ctx: &mut ViewContext<WorkspaceView>,
) {
    let pane_id = pane.id();
    let pane_uuid = pane.read(ctx, |p, _| p.pane_uuid());
    let pane_handle = pane.clone();
    let model = pane.read(ctx, |tv, _| tv.terminal_model());
    let git_repo_status = pane.read(ctx, |tv, _| tv.git_repo_status());

    // Wire SQLite persistence into the agent controller so every push_block
    // call durably saves the block keyed by this pane's UUID.
    {
        let writer_for_agent = writer.clone();
        ctx.update_view(pane, |tv, tv_ctx| {
            tv.set_agent_persistence(pane_uuid, writer_for_agent, tv_ctx);
        });
    }

    let pane_clone = pane.clone();
    let pictures_shown = std::cell::Cell::new(false);
    ctx.subscribe_to_view(pane, move |view, _, _event, ctx| {
        // The window draws a terminal's open picture, so it follows each change.
        let pictures = pane_clone.read(ctx, |terminal, _| terminal.shows_pictures());
        if pictures_shown.replace(pictures) || pictures {
            ctx.notify();
        }
        let has_focus = pane_clone.read(ctx, |tv, app| tv.pane_has_focus(app));
        if let Some(tab_id) = tab_id {
            if has_focus && view.active_tab_id != tab_id && view.terminal_focus_can_activate(tab_id)
            {
                view.select_tab_with_focus(tab_id, false, ctx);
            }
        }
    });

    // The git repo status model debounces filesystem changes off the hot path,
    // so reacting to it is a safe place to refresh git status / branch.
    ctx.subscribe_to_model(&git_repo_status, move |view, _, event, ctx| {
        // Any terminal, active or not, may be where the branch changed.
        if let crate::git_status::GitRepoStatusEvent::Updated {
            repo_root,
            status: Some(status),
        } = event
        {
            view.notice_branch(repo_root, &status.branch, ctx);
        }
        if tracks_workspace_context && view.active_pane_id == Some(pane_id) {
            let operation_succeeded = matches!(
                event,
                crate::git_status::GitRepoStatusEvent::OperationChanged {
                    completed: Some(Ok(())),
                    ..
                }
            );
            // The shared Git model refresh updates the source-control panel,
            // but the editor gutter uses the sidebar model's line-level cache.
            // Refresh that cache for every Git status update (including the
            // post-commit update) so an open editor clears its markers without
            // requiring a close/reopen.
            let sidebar_model = view.project_sidebar_model.clone();
            ctx.update_model(&sidebar_model, |model, model_ctx| {
                model.refresh_git_status(model_ctx);
            });
            refresh_sidebar_projects(view, ctx);
            apply_sidebar_visibility(view, ctx);
            let psv = view.project_sidebar_view.clone();
            ctx.update_view(&psv, |sidebar, c| {
                if operation_succeeded {
                    sidebar.git_operation_completed(true, c);
                } else {
                    c.notify();
                }
            });
            if matches!(event, crate::git_status::GitRepoStatusEvent::Updated { .. }) {
                // HEAD, the index or the files may have changed elsewhere
                // (save, `git add`, reset, checkout).
                view.refresh_open_git_diff(ctx);
            }
            ctx.notify();
        }
    });

    ctx.subscribe_to_model(&model, move |view, m, event, ctx| {
        view.record_terminal_event(event);
        // A command finished in a terminal whose agent opened browser tabs:
        // if the agent itself has exited, its tabs close.
        if let (TerminalEvent::BlockCompleted { .. }, Some(id)) = (event, tab_id) {
            view.check_agent_exit(id, ctx);
        }
        // An agent reattached after a restart may have been told another theme.
        if matches!(event, TerminalEvent::HostStateRestored) {
            view.schedule_agent_theme_restarts(ctx);
        }
        if let TerminalEvent::BlockCompleted { context } = event {
            let block_id = context.block_id;
            let snapshot = m.read(ctx, |model, _| {
                model.with_core(|core| {
                    let block = core.blocks().get(block_id)?;
                    Some((
                        persistence::block_to_persisted(block),
                        core.blocks().index_of(block_id).unwrap_or(0) as i32,
                    ))
                })
            });
            if let Some((block, sort_order)) = snapshot {
                // Record into the GLOBAL, never-cleared command history (the ↑/↓
                // popover) — separate from `blocks`, which is per-pane and wiped
                // on close. Fires for every completed command in any pane,
                // except commands submitted programmatically without history
                // (automatic project actions / setup scripts).
                let suppressed = ctx.update_view(&pane_handle, |tv, _| {
                    tv.take_unrecorded_history(&block.command)
                });
                if !suppressed {
                    let _ = writer.send(dragent_persistence::ModelEvent::RecordCommand {
                        command: block.command.clone(),
                        at_unix_ms: block.created_at_unix_ms,
                    });
                }
                // Route pane blocks by tab root, falling back to the block's
                // cwd repo root (None = legacy global for projectless panes).
                let project_root = tab_id
                    .and_then(|id| {
                        view.tabs
                            .iter()
                            .find(|tab| tab.id == id)
                            .and_then(|tab| tab.project_root.clone())
                    })
                    .or_else(|| dragent_persistence::project_root_for(&block.cwd));
                let _ = writer.send(dragent_persistence::ModelEvent::SaveBlock {
                    pane_uuid,
                    block,
                    sort_order,
                    project_root,
                });
            }
        }

        let is_active = tracks_workspace_context && view.active_pane_id == Some(pane_id);

        if !matches!(event, TerminalEvent::PtyWrite(_)) {
            let writer_clone = writer.clone();
            pane_handle.update(ctx, |tv, c| {
                tv.persist_clear_gap_if_changed(&writer_clone, c);
            });
        }

        // A command run on a remote machine may have switched branches or
        // worktrees: drop the remembered remote `.git` answers first.
        if matches!(event, TerminalEvent::BlockCompleted { .. }) {
            crate::remote_fs::forget_cached();
        }

        // Sidebar updates are wired ONLY to low-frequency events — never to
        // `OutputAppended`, which fires once per output chunk and previously
        // caused per-chunk subprocess detection (the UI freeze).
        let mut sidebar_touched = false;
        if is_active {
            match event {
                // CWD / git changed, or a new command block started.
                TerminalEvent::StatusChanged | TerminalEvent::BlocksChanged => {
                    refresh_sidebar_projects(view, ctx);
                    apply_sidebar_visibility(view, ctx);
                    sidebar_touched = true;
                }
                // A command finished: refresh once and harvest its errors
                // from the snapshotted output (not the live grid).
                TerminalEvent::BlockCompleted { context } => {
                    refresh_sidebar_projects(view, ctx);
                    let snap = m.read(ctx, |model, _| {
                        completed_block_snapshot(model, context.block_id)
                    });
                    if let Some(snap) = snap {
                        let psm = view.project_sidebar_model.clone();
                        ctx.update_model(&psm, |m, mc| m.harvest_errors(&[snap], mc));
                    }
                    apply_sidebar_visibility(view, ctx);
                    sidebar_touched = true;
                }
                // Alternate-screen transitions still repaint workspace chrome,
                // but they never own project-sidebar visibility.
                TerminalEvent::AltEntered | TerminalEvent::AltExited => {
                    ctx.notify();
                }
                _ => {}
            }
        }

        if sidebar_touched {
            let psv = view.project_sidebar_view.clone();
            ctx.update_view(&psv, |_, c| c.notify());
        }

        if matches!(
            event,
            TerminalEvent::StatusChanged | TerminalEvent::TitleChanged
        ) {
            let title = pane_handle.read(ctx, |tv, c| tv.display_title(c));
            let title = if title.is_empty() {
                DEFAULT_SESSION_TITLE.to_string()
            } else {
                title
            };
            if tracks_workspace_context {
                view.apply_pane_title(pane_id, title);
            } else {
                // Dock-only terminals do not participate in the workspace tab
                // model, but their header still needs to reflect `cd`/title
                // changes immediately.
                ctx.notify();
            }
            ctx.update_view(&pane_handle, |_, pane_ctx| pane_ctx.notify());
            // Keep the window/Dock title in sync with the active pane's cwd/command.
            if view.active_pane_id == Some(pane_id) {
                view.sync_window_title(ctx);
            }
        }

        // A completed command may have changed its worktree (files, branch,
        // pushed PR checks) — refresh that worktree's sidebar git + PR state
        // even when the pane is in the background. Agent panes additionally
        // record the stop for the review/failed dots.
        if let TerminalEvent::BlockCompleted { context } = event {
            // A project action's command finishing ends its Running
            // state (its tab stays open); so does the visible setup
            // script's block for the Setup tab.
            if let Some(id) = tab_id {
                view.on_project_action_block_completed(id, &context.command, context.exit_code, ctx);
            }
            let failed = !context.success();
            let agent_stop = tab_id.and_then(|id| {
                let found = view.tabs.iter().find(|tab| tab.id == id).or_else(|| {
                    view.parked_workspace_tabs
                        .iter()
                        .flat_map(|surface| surface.panes.iter())
                        .find(|pane| pane.id == id)
                })?;
                let is_agent = found.pane.agent_id(ctx).is_some()
                    || found.pane.tab_session_kind(ctx) == crate::agent::TabSessionKind::Agent
                    || found.pane.active_ai_tool(ctx).is_some()
                    // The completed block's own command still names the
                    // agent CLI when the pane's live detection has
                    // already been torn down at completion (a shell tab
                    // that ran `claude`/`codex`/…): without this, such a
                    // turn never registers a stop and settle hooks
                    // never fire for its workspace.
                    || crate::workspace::workspace_setup::completed_block_is_agent(&context.command);
                is_agent.then(|| found.pane.pane_uuid(ctx))
            });
            if let Some(uuid) = agent_stop {
                view.record_agent_stop(uuid, failed, ctx);
            }
            if let Some(root) = tab_id.and_then(|id| view.project_root_for_tab(id)) {
                view.refresh_worktree_git_status(root.clone(), ctx);
                view.spawn_worktree_pr_refresh(root, ctx);
            }
        }

        // `OutputAppended` fires once per output chunk. Rebuilding the left
        // panel, repainting the whole workspace, and serializing every tab on
        // each chunk is O(tabs) work per chunk — with several tabs streaming
        // output that becomes O(tabs²) per second and saturates the UI thread.
        // The visible terminal repaints itself via its own subscription, the
        // tab "running" indicator only changes on command start/finish, and the
        // session layout doesn't change per chunk — so skip all of this for
        // pure output events.
        if tracks_workspace_context && !matches!(event, TerminalEvent::OutputAppended) {
            view.schedule_left_panel_sync(ctx);
            ctx.notify();
            view.schedule_session_save(ctx);
        }
    });

    // Built-in agent turns don't emit terminal model events on submit, so the
    // pane subscription above never sees them start. Mirror turn boundaries
    // into sidebar snapshots directly: BlocksChanged covers submit/streaming,
    // TurnCompleted/Error record the stop (green/red dots) and re-sync.
    let controller = pane.read(ctx, |tv, _| tv.agent_controller.clone());
    let stop_uuid = pane_uuid;
    ctx.subscribe_to_model(&controller, move |view, _, event, ctx| {
        use crate::agent::AgentControllerEvent;
        use dragent_automations::AgentState;
        match event {
            AgentControllerEvent::TurnCompleted { assistant_text, .. } => {
                view.record_agent_stop(stop_uuid, false, ctx);
                view.sync_left_panel(ctx);
                let reply = Some(assistant_text.trim().to_string()).filter(|text| !text.is_empty());
                view.note_run_agent(stop_uuid, AgentState::Done, reply, ctx);
            }
            AgentControllerEvent::Error { .. } => {
                view.record_agent_stop(stop_uuid, true, ctx);
                view.sync_left_panel(ctx);
                view.note_run_agent(stop_uuid, AgentState::Failed, None, ctx);
            }
            AgentControllerEvent::BlocksChanged => {
                // Fires per streamed chunk; one sync per frame is enough.
                view.schedule_left_panel_sync(ctx);
            }
            AgentControllerEvent::ConsentRequested { .. }
            | AgentControllerEvent::QuestionOpened { .. } => {
                view.note_run_agent(stop_uuid, AgentState::NeedsInput, None, ctx);
            }
            AgentControllerEvent::QuestionAnswered { .. } => {
                view.note_run_agent(stop_uuid, AgentState::Working, None, ctx);
            }
            _ => {}
        }
    });
}
