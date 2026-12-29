use super::*;

/// Anchored, height-limited popover for one prompt menu.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_prompt_menu(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    scroll: &ClippedScrollStateHandle,
    strip_scroll: &ClippedScrollStateHandle,
    menu: PromptMenu,
    agent: PromptAgent,
    (team_on, team_agents, team_cost): (bool, &[PromptAgent], dragent_host::team::Cost),
    model_choices: &[(String, String)],
    lead_model: Option<&str>,
    model_panel: Option<crate::teams::models::ModelPanel<WorkspaceAction>>,
    installed_agents: &HashSet<PromptAgent>,
    agent_checking: bool,
    device_label: &str,
    device_remote_open: bool,
    machines: &[(String, String)],
    recent_projects: &[PathBuf],
    active_root: Option<&PathBuf>,
    selected_worktree: Option<&PathBuf>,
    branches: &[String],
    // Branches a worktree holds already (tagged in the branch menu).
    busy_branches: &std::collections::HashSet<String>,
    current_branch: Option<&str>,
    branch_search_editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
    branch_search: &str,
    agent_search_editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
    agent_search: &str,
    link_search_editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
    linked_items: &[PromptLink],
    link_results: &[PromptLink],
    link_loading: bool,
    link_error: Option<&str>,
    link_query_empty: bool,
    // Item kinds whose service is connected.
    connected: &[LinkKind],
    agent_accounts: &[crate::workspace::agent_launch_picker::PickerAccount],
    selected_account: &dragent_host::agent_accounts::Selection,
    agent_models: &[(Option<String>, String)],
    selected_model: Option<&str>,
    prompt_effort: Option<&str>,
    effort_stops: &[String],
    no_effort: bool,
    signed_out: &HashSet<PromptAgent>,
    prompt_access: Option<crate::terminal::view::agent_launch_choices::Access>,
    prompt_mode_chat: bool,
    // The creation screen's commit message box, shown inside the
    // Commit, push & PR menu.
    commit_editor: Option<&warpui::ViewHandle<crate::workspace::InputEditor>>,
    repos: CreationReposMenu<'_>,
) -> Box<dyn Element> {
    if menu == PromptMenu::LeadModel {
        return crate::teams::models::picker(
            theme,
            ui,
            workspace_view_id,
            states,
            scroll,
            agent_search_editor,
            agent_search,
            agent,
            lead_model,
            model_choices,
            |model| WorkspaceAction::SetPromptLeadModel { model },
            WorkspaceAction::ClosePromptMenus,
            WorkspaceAction::ClearPromptAgentSearch,
            model_panel,
        );
    }
    if menu == PromptMenu::Agent {
        return render_agent_menu(AgentMenuProps {
            view_id: workspace_view_id,
            agent,
            accounts: agent_accounts,
            selected_account,
            models: agent_models,
            favorites: &crate::settings::AppSettings::global().agent_model_favorites,
            selected_model,
            effort_stops,
            current_effort: prompt_effort,
            no_effort,
            fast: None,
            ultracode: None,
            mode_chat: crate::workspace::can_chat(agent).then_some(prompt_mode_chat),
            theme,
            ui,
            states,
            scroll,
            strip_scroll,
            act: prompt_agent_menu_acts(workspace_view_id),
            highlight: None,
            search_editor: agent_search_editor,
            search: agent_search,
            selected: Some(agent),
            installed: installed_agents,
            checking: agent_checking,
            installed_only: false,
            signed_out,
            not_installed_from: None,
            with_dragent: true,
            can_set_up: !active_root.is_some_and(|root| crate::remote_fs::is_remote(root)),
            pick: Rc::new(move |event_ctx, agent, installed| {
                event_ctx.dispatch_typed_action_for(
                    workspace_view_id,
                    if installed {
                        WorkspaceAction::SelectPromptAgent { agent }
                    } else {
                        WorkspaceAction::OpenPromptAgentInstall { agent }
                    },
                );
            }),
            clear_search: Rc::new(move |event_ctx| {
                event_ctx.dispatch_typed_action_for(
                    workspace_view_id,
                    WorkspaceAction::ClearPromptAgentSearch,
                );
            }),
        });
    }
    if menu == PromptMenu::Team {
        return render_team_menu(TeamMenuProps {
            theme,
            ui,
            view_id: workspace_view_id,
            states,
            scroll,
            search_editor: agent_search_editor,
            search: agent_search,
            lead: agent,
            on: team_on,
            helpers: team_agents,
            cost: team_cost,
            installed: installed_agents,
            checking: agent_checking,
        });
    }
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0);
    match menu {
        PromptMenu::Access => {
            let provider_key = agent
                .cli()
                .map(str::to_string)
                .unwrap_or_else(|| agent.command_key().to_string());
            let levels = crate::terminal::view::agent_launch_choices::access_levels(&provider_key);
            col = col.with_child(entry_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_access_full",
                render_icon(AppIcon::Lock, theme.sub_text(), 14.0),
                crate::i18n::intern_label(crate::i18n::translate("workspace.share_sheet.full-access", "Full access")),
                Some(crate::i18n::translate("workspace.project_prompt.launch-config-permissions", "The launch config's own permissions (default)")),
                prompt_access.is_none(),
                WorkspaceAction::SetPromptAccess { access: None },
            ));
            for level in levels {
                col = col.with_child(entry_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    &format!("prompt_access_{level:?}"),
                    render_icon(AppIcon::Lock, theme.sub_text(), 14.0),
                    &level.label(),
                    Some(level.subtitle().to_string()),
                    prompt_access == Some(level),
                    WorkspaceAction::SetPromptAccess {
                        access: Some(level),
                    },
                ));
            }
        }
        PromptMenu::Add => {
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_add_files",
                AppIcon::Asset("icons/paperclip.svg"),
                &crate::i18n::translate("workspace.project_prompt.add-attachments", "Add attachments"),
                false,
                WorkspaceAction::OpenPromptAttachmentPicker,
            ));
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.link-work", "LINK WORK")));
            // Default source first (Tasks settings), then the rest.
            let mut link_kinds: Vec<LinkKind> = LinkKind::items()
                .filter(|kind| connected.contains(kind))
                .collect();
            {
                let order = crate::settings::settings_tasks_hosts::ordered_visible_providers();
                link_kinds.sort_by_key(|kind| {
                    order
                        .iter()
                        .position(|k| k.as_str() == kind.provider().key())
                        .unwrap_or(usize::MAX)
                });
            }
            let kinds = std::iter::once(LinkKind::PullRequest).chain(link_kinds);
            for kind in kinds {
                col = col.with_child(entry_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    &format!("prompt_add_{kind:?}"),
                    link_mark(theme, ui, kind, 14.0),
                    &kind.label(),
                    None,
                    false,
                    WorkspaceAction::OpenPromptLinkKind { kind },
                ));
            }
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_add_connect",
                AppIcon::Plug,
                if connected.len() > 1 {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.connect-more", "Connect more…"))
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.connect-linear-jira-slack", "Connect Linear, Jira, Slack…"))
                },
                false,
                WorkspaceAction::OpenSettingsSection(
                    crate::settings::SettingsSection::Integrations,
                ),
            ));
        }
        PromptMenu::Links(kind) => {
            let searching_needs_words = matches!(kind, LinkKind::Item(provider) if crate::integrations::items::needs_query(provider));
            if kind != LinkKind::PullRequest && !connected.contains(&kind) {
                col = col.with_child(menu_caption(
                    theme,
                    ui,
                    &{
                        let provider = kind.provider().label();
                        crate::i18n::translate_fmt(
                            "workspace.project_prompt.connect-provider-in-settings-integrations-to-sea",
                            "Connect {provider} in Settings → Integrations to search it.",
                            &[("provider", provider)],
                        )
                    },
                ));
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    "prompt_links_connect",
                    AppIcon::Plug,
                    &crate::i18n::translate("workspace.project_prompt.open-integrations", "Open Integrations"),
                    false,
                    WorkspaceAction::OpenSettingsSection(
                        crate::settings::SettingsSection::Integrations,
                    ),
                ));
            } else if link_loading {
                col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.searching", "Searching…")));
            } else if link_results.is_empty() && link_error.is_none() {
                col = col.with_child(menu_caption(
                    theme,
                    ui,
                    if searching_needs_words && link_query_empty {
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.type-to-search", "Type to search."))
                    } else {
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.nothing-matches", "Nothing matches."))
                    },
                ));
            } else {
                for (index, link) in link_results.iter().enumerate() {
                    let subtitle = [
                        Some(link.identifier.as_str()).filter(|key| !key.is_empty()),
                        link.detail.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                    col = col.with_child(entry_row(
                        workspace_view_id,
                        theme,
                        ui,
                        states,
                        &format!("prompt_link_result_{index}"),
                        link_mark(theme, ui, kind, 14.0),
                        &link.title,
                        Some(subtitle).filter(|subtitle| !subtitle.is_empty()),
                        linked_items.iter().any(|item| item.url == link.url),
                        WorkspaceAction::SelectPromptLink { index },
                    ));
                }
            }
            if let Some(error) = link_error {
                col = col.with_child(menu_caption(theme, ui, error));
            }
        }
        // Rendered by `render_agent_menu` and `render_team_menu` above.
        PromptMenu::Agent | PromptMenu::Team | PromptMenu::LeadModel => {}
        PromptMenu::Device => {
            // A remote project runs on its machine; the chip names it.
            let remote = active_root.and_then(|root| crate::remote_fs::resolve(root));
            let this_device = self::device_label();
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.run-on", "Run on")));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_device_this",
                AppIcon::Monitor,
                &this_device,
                remote.is_none(),
                WorkspaceAction::ClosePromptMenus,
            ));
            let _ = device_label;
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_device_remote",
                AppIcon::Monitor,
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.remote-machine", "Remote machine")),
                false,
                WorkspaceAction::TogglePromptRemote,
            ));
            if device_remote_open || remote.is_some() {
                if machines.is_empty() {
                    col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.no-remote-machines-yet", "No remote machines yet.")));
                }
                // Choosing a machine adds (or opens) a project on it.
                for (id, name) in machines {
                    col = col.with_child(menu_row(
                        workspace_view_id,
                        theme,
                        ui,
                        states,
                        &format!("prompt_device_machine_{id}"),
                        AppIcon::Monitor,
                        name,
                        remote.as_ref().is_some_and(|r| &r.machine_id == id),
                        WorkspaceAction::AddProject(
                            crate::workspace::add_project::AddProjectAction::Open {
                                machine: Some(id.clone()),
                            },
                        ),
                    ));
                }
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    "prompt_device_ssh",
                    AppIcon::Settings,
                    if machines.is_empty() {
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.add-a-machine", "Add a machine…"))
                    } else {
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.add-or-manage-machines", "Add or manage machines…"))
                    },
                    false,
                    if machines.is_empty() {
                        WorkspaceAction::ConnectPromptSsh
                    } else {
                        WorkspaceAction::ShowMachines
                    },
                ));
            }
        }
        PromptMenu::Project => {
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.recent-projects", &crate::i18n::translate("workspace.project_start.recent-projects", &crate::i18n::translate("workspace.project_prompt.recent-projects", "Recent projects")))));
            for (index, path) in recent_projects.iter().enumerate() {
                let label = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(crate::i18n::intern_label(crate::i18n::translate("reviews.dialog.project", "Project")));
                col = col.with_child(project_menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    &format!("prompt_project_{index}"),
                    path,
                    label,
                    active_root.is_some_and(|root| root == path),
                    WorkspaceAction::OpenRecentProject { root: path.clone() },
                ));
            }
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.add_project.add-project", &crate::i18n::translate("workspace.add_project.add-project-title", "Add project"))));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_project_open",
                AppIcon::FolderOpen,
                crate::i18n::intern_label(crate::i18n::translate("workspace.render_picker.open-project", "Open project")),
                false,
                WorkspaceAction::OpenFolder,
            ));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_project_create",
                AppIcon::Plus,
                &crate::i18n::translate("workspace.render_picker.create-new-project", "Create new project"),
                false,
                WorkspaceAction::OpenCreateProject,
            ));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "prompt_project_clone",
                AppIcon::GitBranch,
                &crate::i18n::translate("workspace.add_project.clone-repository", &crate::i18n::translate("workspace.overlays_sharing.clone-repository", "Clone repository")),
                false,
                WorkspaceAction::ShowAddProjectCloneForm,
            ));
        }
        PromptMenu::Worktree => {
            // Git branches a worktree from a commit; a new repository has
            // none. A multi-repo anchor counts as available: its task
            // folder creates a worktree per member.
            let worktree_available = active_root.is_some_and(|root| {
                crate::workspace::task_folder::worktree_creation_available(root)
            });
            if active_root.is_some() {
                let label = crate::i18n::translate_fmt("workspace.project_prompt.local-branch", "Local · {branch}", &[("branch", current_branch.unwrap_or_else(|| crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.current-checkout", "current checkout"))))]);
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    "prompt_worktree_current",
                    AppIcon::GitBranch,
                    &label,
                    !worktree_available
                        || selected_worktree.is_some_and(|path| Some(path) == active_root),
                    WorkspaceAction::SelectPromptCurrentCheckout,
                ));
            }
            if worktree_available {
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    "prompt_worktree_new",
                    AppIcon::Plus,
                    &crate::i18n::translate("workspace.project_prompt.worktree-new-branch", "Worktree · new branch and checkout"),
                    selected_worktree.is_none(),
                    WorkspaceAction::OpenNewWorktreeFromPrompt,
                ));
            } else {
                col = col.with_child(
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(8.0)
                            .with_child(render_icon(AppIcon::Plus, theme.disabled_text(), 13.0))
                            .with_child(
                                Expanded::new(
                                    1.0,
                                    Text::new(
                                        crate::i18n::translate("workspace.project_prompt.worktree-available-after-the-first-commit", "Worktree · available after the first commit"),
                                        ui,
                                        crate::theme::type_scale::body(),
                                    )
                                    .with_color(theme.disabled_text())
                                    .soft_wrap(false)
                                    .with_clip(ClipConfig::ellipsis())
                                    .finish(),
                                )
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .finish(),
                );
            }
        }
        PromptMenu::Branch => {
            return render_branch_menu(BranchMenuProps {
                theme,
                ui,
                view_id: workspace_view_id,
                states,
                scroll,
                search_editor: branch_search_editor,
                search: branch_search,
                branches,
                busy: busy_branches,
                selected: current_branch,
                title: &crate::i18n::translate("workspace.project_prompt.base-branch-for-new-worktree", "Base branch for new worktree"),
                width: 250.0,
                loading: false,
                default_label: None,
                pick: Rc::new(|branch| WorkspaceAction::CreatePromptWorktreeFromBranch { branch }),
            });
        }
        PromptMenu::CreationOpenIn => {
            let Some(root) = active_root.cloned() else {
                return menu_card(theme, menu_list(theme, scroll, col.finish(), 280.0), 250.0);
            };
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "env_open_in_finder",
                AppIcon::FileManager,
                crate::workspace::project_context::finder_label(),
                false,
                WorkspaceAction::OpenProjectInFinder { root: root.clone() },
            ));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "env_open_in_terminal",
                AppIcon::Terminal,
                crate::i18n::intern_label(crate::i18n::translate("workspace.render_picker.terminal", "Terminal")),
                false,
                WorkspaceAction::OpenProjectInTerminal { root: root.clone() },
            ));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "env_open_in_editor",
                AppIcon::Code,
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.editor-view", "Editor view")),
                false,
                WorkspaceAction::OpenCreationEditorView { root },
            ));
        }
        PromptMenu::CreationOtherRepositories => {
            let Some(root) = active_root.cloned() else {
                return menu_card(theme, menu_list(theme, scroll, col.finish(), 280.0), 300.0);
            };
            // The repositories without a section yet: folder name first
            // (it gets most of the row), its branch after it.
            let repositories = crate::workspace::task_folder::creation_repositories(&root);
            let mut any = false;
            for (index, member) in repositories.iter().enumerate() {
                if repos
                    .pinned
                    .iter()
                    .any(|pinned| pinned == &member.source_path)
                {
                    continue;
                }
                any = true;
                let member_root = std::path::PathBuf::from(&member.source_path);
                let branch = if member.kind.is_git() {
                    crate::workspace::project_naming::local_branch_name(&member_root)
                } else {
                    None
                };
                col = col.with_child(repository_menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    &format!("env_other_repository_{index}"),
                    &member.name(),
                    branch
                        .as_deref()
                        .or((!member.kind.is_git()).then_some("folder")),
                    WorkspaceAction::PinCreationRepository {
                        key: member.source_path.clone(),
                    },
                ));
            }
            if !any {
                col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.no-other-repositories", "No other repositories")));
            }
        }
        PromptMenu::CreationRepositoryGit => {
            use crate::workspace::creation_repos::menu_items;
            let Some(key) = repos.expanded else {
                return menu_card(theme, menu_list(theme, scroll, col.finish(), 280.0), 250.0);
            };
            let root = std::path::PathBuf::from(key);
            let status = repos.statuses.get(key).cloned().unwrap_or_default();
            if status.changed_files > 0 {
                if let Some(editor) = commit_editor {
                    col = col.with_child(
                        Container::new(
                            ConstrainedBox::new(ChildView::new(editor).finish())
                                .with_height(36.0)
                                .finish(),
                        )
                        .with_border(Border::all(1.0).with_border_color(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                        .with_padding_left(8.0)
                        .with_padding_right(8.0)
                        .with_margin_bottom(4.0)
                        .finish(),
                    );
                }
                if let Some(notice) = repos.notice {
                    col = col.with_child(menu_caption(theme, ui, notice));
                }
            }
            for item in menu_items(&status) {
                let icon = match item.op {
                    crate::workspace::creation_repos::RepoGitOp::Commit => AppIcon::Check,
                    crate::workspace::creation_repos::RepoGitOp::Push => AppIcon::ArrowUp,
                    _ => AppIcon::PullRequest,
                };
                let key = format!("env_repo_git_{:?}", item.op);
                match item.disabled_reason {
                    Some(reason) => {
                        col =
                            col.with_child(disabled_menu_row(theme, ui, icon, &item.label, &reason));
                    }
                    None => {
                        col = col.with_child(menu_row(
                            workspace_view_id,
                            theme,
                            ui,
                            states,
                            &key,
                            icon,
                            &item.label,
                            false,
                            WorkspaceAction::CreationRepository(
                                crate::workspace::action::CreationRepoAction::Run {
                                    root: root.clone(),
                                    op: item.op,
                                },
                            ),
                        ));
                    }
                }
            }
            if status.is_repo && !status.has_remote {
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    "env_repo_git_publish",
                    AppIcon::ArrowUp,
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.publish-repository-menu", "Publish repository…")),
                    false,
                    WorkspaceAction::PublishRepository(
                        crate::workspace::action::PublishAction::Open { root: root.clone() },
                    ),
                ));
            }
            if status.is_repo && status.branch.is_none() {
                col = col.with_child(menu_caption(
                    theme,
                    ui,
                    &crate::i18n::translate("workspace.project_prompt.detached-head-checkout", "Detached HEAD: check out a branch to push or open a pull request."),
                ));
            }
            if status.has_upstream && status.ahead == 0 && status.behind > 0 {
                col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.behind-upstream", "Behind upstream. Pull first.")));
            }
        }
        PromptMenu::CreationMemberBase => {
            let Some(key) = repos.expanded else {
                return menu_card(theme, menu_list(theme, scroll, col.finish(), 280.0), 250.0);
            };
            let chosen = repos.member_bases.get(key);
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "env_member_base_default",
                AppIcon::GitBranch,
                &crate::i18n::translate("workspace.render_overlays.project-default", "Project default"),
                chosen.is_none(),
                WorkspaceAction::CreationRepository(
                    crate::workspace::action::CreationRepoAction::SetBase {
                        key: key.to_string(),
                        base: None,
                    },
                ),
            ));
            match repos
                .member_branches
                .filter(|(for_key, _)| for_key == key)
                .map(|(_, branches)| branches.as_ref())
            {
                Some(Some(branches)) if branches.is_empty() => {
                    col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.no-branches-found", "No branches found")));
                }
                Some(Some(branches)) => {
                    for (index, branch) in branches.iter().enumerate() {
                        col = col.with_child(menu_row(
                            workspace_view_id,
                            theme,
                            ui,
                            states,
                            &format!("env_member_base_{index}"),
                            AppIcon::GitBranch,
                            branch,
                            chosen == Some(branch),
                            WorkspaceAction::CreationRepository(
                                crate::workspace::action::CreationRepoAction::SetBase {
                                    key: key.to_string(),
                                    base: Some(branch.clone()),
                                },
                            ),
                        ));
                    }
                }
                _ => col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.reading-branches", "Reading branches…"))),
            }
        }
        PromptMenu::WorkspaceRepositoriesBatch => {
            use crate::workspace::workspace_repos::BatchOp;
            let included: Vec<&crate::workspace::workspace_repos::WorkspaceRepo> = repos
                .workspace_repos
                .iter()
                .filter(|repo| repo.is_git && !repos.batch_excluded.contains(&repo.key()))
                .collect();
            let any_changes = included.iter().any(|repo| {
                repos
                    .statuses
                    .get(&repo.key())
                    .is_some_and(|status| status.changed_files > 0)
            });
            if any_changes {
                if let Some(editor) = commit_editor {
                    col = col.with_child(
                        Container::new(
                            ConstrainedBox::new(ChildView::new(editor).finish())
                                .with_height(36.0)
                                .finish(),
                        )
                        .with_border(Border::all(1.0).with_border_color(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                        .with_padding_left(8.0)
                        .with_padding_right(8.0)
                        .with_margin_bottom(4.0)
                        .finish(),
                    );
                }
            }
            if let Some(notice) = repos.notice {
                col = col.with_child(menu_caption(theme, ui, notice));
            }
            for op in [
                BatchOp::Commit,
                BatchOp::CommitPush,
                BatchOp::Push,
                BatchOp::CreatePrs,
            ] {
                let count = included
                    .iter()
                    .filter(|repo| {
                        repos
                            .statuses
                            .get(&repo.key())
                            .is_some_and(|status| op.applies_to(status))
                    })
                    .count();
                let icon = match op {
                    BatchOp::Commit => AppIcon::Check,
                    BatchOp::CommitPush | BatchOp::Push => AppIcon::ArrowUp,
                    BatchOp::CreatePrs => AppIcon::PullRequest,
                };
                if let Some(busy) = repos.batch_busy {
                    if busy == op {
                        col = col.with_child(disabled_menu_row(
                            theme,
                            ui,
                            AppIcon::RefreshCw,
                            busy.progress_label(),
                            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.working-through-repositories", "Working through the included repositories.")),
                        ));
                    } else {
                        col = col.with_child(disabled_menu_row(
                            theme,
                            ui,
                            icon,
                            op.label(),
                            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.another-batch-running", "Another batch action is running.")),
                        ));
                    }
                } else if count == 0 {
                    col = col.with_child(disabled_menu_row(
                        theme,
                        ui,
                        icon,
                        op.label(),
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.nothing-to-do-repositories", "Nothing to do in the chosen repositories.")),
                    ));
                } else {
                    col = col.with_child(menu_row(
                        workspace_view_id,
                        theme,
                        ui,
                        states,
                        &format!("wenv_batch_{op:?}"),
                        icon,
                        &format!("{} ({count})", op.label()),
                        false,
                        WorkspaceAction::CreationRepository(
                            crate::workspace::action::CreationRepoAction::RunBatch { op },
                        ),
                    ));
                }
            }
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.include", "Include")));
            for (index, repo) in repos
                .workspace_repos
                .iter()
                .filter(|repo| repo.is_git)
                .enumerate()
            {
                let key = repo.key();
                let detail = repos.statuses.get(&key).map(|status| {
                    let mut parts = Vec::new();
                    if status.changed_files > 0 {
                        parts.push(format!("{} changed", status.changed_files));
                    }
                    if status.ahead > 0 {
                        parts.push(format!("{} to push", status.ahead));
                    }
                    if let Some((number, _)) = &status.pull_request {
                        parts.push(format!("#{number}"));
                    }
                    parts.join(" · ")
                });
                let label = match detail.filter(|detail| !detail.is_empty()) {
                    Some(detail) => format!("{} — {detail}", repo.name),
                    None => repo.name.clone(),
                };
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    &format!("wenv_batch_repo_{index}"),
                    AppIcon::GitBranch,
                    &label,
                    !repos.batch_excluded.contains(&key),
                    WorkspaceAction::CreationRepository(
                        crate::workspace::action::CreationRepoAction::ToggleBatchExclude { key },
                    ),
                ));
            }
        }
        PromptMenu::CreationGitActions => {
            if let Some(editor) = commit_editor {
                col = col.with_child(
                    Container::new(
                        ConstrainedBox::new(ChildView::new(editor).finish())
                            .with_height(36.0)
                            .finish(),
                    )
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_margin_bottom(4.0)
                    .finish(),
                );
            }
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "env_git_commit",
                AppIcon::Check,
                crate::i18n::intern_label(crate::i18n::translate("workspace.tabs_git.commit-label", "Commit")),
                false,
                WorkspaceAction::CommitCreationGit { push: false },
            ));
            col = col.with_child(menu_row(
                workspace_view_id,
                theme,
                ui,
                states,
                "env_git_commit_push",
                AppIcon::ArrowUp,
                &crate::i18n::translate("workspace.project_sidebar.commit-push-idle", "Commit & Push"),
                false,
                WorkspaceAction::CommitCreationGit { push: true },
            ));
            if let Some(root) = active_root.cloned() {
                col = col.with_child(menu_row(
                    workspace_view_id,
                    theme,
                    ui,
                    states,
                    "env_git_create_pr",
                    AppIcon::PullRequest,
                    crate::i18n::intern_label(crate::i18n::translate("workspace.header_menus.create-pr", "Create PR")),
                    false,
                    WorkspaceAction::CreateCreationPullRequest { root },
                ));
            }
        }
    }
    let list = menu_list(theme, scroll, col.finish(), 280.0);
    let mut contents = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if let PromptMenu::Links(kind) = menu {
        contents = contents.with_child(links_header(workspace_view_id, theme, ui, states, kind));
        if kind == LinkKind::PullRequest || connected.contains(&kind) {
            let search = Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(AppIcon::Search, theme.sub_text(), 13.0))
                    .with_child(
                        Expanded::new(1.0, ChildView::new(link_search_editor).finish()).finish(),
                    )
                    .finish(),
            )
            .with_background_color(theme.surface_2())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish();
            contents = contents.with_child(search);
        }
    }

    let contents = contents.with_child(list).finish();
    menu_card(
        theme,
        contents,
        match menu {
            PromptMenu::Links(_) => 360.0,
            PromptMenu::CreationOtherRepositories
            | PromptMenu::CreationRepositoryGit
            | PromptMenu::CreationMemberBase
            | PromptMenu::WorkspaceRepositoriesBatch => 300.0,
            _ => 250.0,
        },
    )
}

/// Shared searchable branch menu for workspace creation and automations.
pub(crate) struct BranchMenuProps<'a, A> {
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub view_id: EntityId,
    pub states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub scroll: &'a ClippedScrollStateHandle,
    pub search_editor: &'a warpui::ViewHandle<crate::workspace::InputEditor>,
    pub search: &'a str,
    pub branches: &'a [String],
    /// Branches already checked out in a worktree. They are tagged, and
    /// stay pickable as a base: the new worktree gets its own branch.
    pub busy: &'a std::collections::HashSet<String>,
    pub selected: Option<&'a str>,
    pub title: &'a str,
    pub width: f32,
    pub loading: bool,
    /// An empty selection follows the project's current branch at run time.
    pub default_label: Option<&'a str>,
    pub pick: Rc<dyn Fn(String) -> A>,
}

pub(crate) fn render_branch_menu<A: warpui::Action + Clone + 'static>(
    props: BranchMenuProps<'_, A>,
) -> Box<dyn Element> {
    let BranchMenuProps {
        theme,
        ui,
        view_id,
        states,
        scroll,
        search_editor,
        search,
        branches,
        busy,
        selected,
        title,
        width,
        loading,
        default_label,
        pick,
    } = props;
    let query = search.trim().to_lowercase();
    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(1.0);
    if let Some(label) = default_label {
        rows = rows.with_child(menu_row(
            view_id,
            theme,
            ui,
            states,
            "branch_default",
            AppIcon::GitBranch,
            label,
            selected.is_none(),
            pick(String::new()),
        ));
    }
    let mut matches = 0;
    for (index, branch) in branches.iter().enumerate() {
        if !branch.to_lowercase().contains(&query) {
            continue;
        }
        matches += 1;
        // A branch a worktree holds already is tagged (git keeps one
        // branch per worktree); it can still serve as a base.
        let label = if busy.contains(branch.as_str()) {
            format!("{branch} · worktree")
        } else {
            branch.clone()
        };
        rows = rows.with_child(menu_row(
            view_id,
            theme,
            ui,
            states,
            &format!("branch_choice_{index}"),
            AppIcon::GitBranch,
            &label,
            selected == Some(branch.as_str()),
            pick(branch.clone()),
        ));
    }
    if matches == 0 {
        rows = rows.with_child(menu_caption(
            theme,
            ui,
            if loading {
                crate::i18n::intern_label(crate::i18n::translate("reviews.menus.loading_branches", &crate::i18n::translate("workspace.project_prompt.loading-branches", "Loading branches…")))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.no-matching-branches", "No matching branches"))
            },
        ));
    }
    let search = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::Search, theme.sub_text(), 13.0))
            .with_child(Expanded::new(1.0, ChildView::new(search_editor).finish()).finish())
            .finish(),
    )
    .with_background_color(theme.surface_2())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
    .with_padding_left(8.0)
    .with_padding_right(8.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish();
    let mut contents = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(menu_caption(theme, ui, title))
        .with_child(search);
    if matches > 7 {
        contents = contents.with_child(menu_caption(
            theme,
            ui,
            &crate::i18n::translate_fmt("workspace.project_prompt.scroll-for-more-branches-count-found", "Scroll for more branches ↓ · {count} found", &[("count", &matches.to_string())]),
        ));
    }
    menu_card(
        theme,
        contents
            .with_child(menu_list(theme, scroll, rows.finish(), 280.0))
            .finish(),
        width,
    )
}

/// The scrolling, height-limited list inside a prompt menu.
pub(crate) fn menu_list(
    theme: &Theme,
    scroll: &ClippedScrollStateHandle,
    rows: Box<dyn Element>,
    max_height: f32,
) -> Box<dyn Element> {
    ConstrainedBox::new(
        ClippedScrollable::vertical(
            scroll.clone(),
            rows,
            ScrollbarWidth::Auto,
            theme.outline().into(),
            theme.sub_text().into(),
            theme.float_surface().into(),
        )
        .with_overlayed_scrollbar()
        .finish(),
    )
    .with_max_height(max_height)
    .finish()
}

/// The popover card every prompt menu sits in.
pub(crate) fn menu_card(theme: &Theme, contents: Box<dyn Element>, width: f32) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(contents)
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish(),
    )
    .with_width(width)
    .finish()
}

/// What a click in the agent menu does: choose the agent when it is
/// installed (`true`), otherwise offer to install it.
pub(crate) type AgentPick = Rc<dyn Fn(&mut EventContext, PromptAgent, bool)>;

/// What the agent menu's other controls ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentMenuAct {
    /// `None` is the agent's own default.
    Model(Option<String>),
    Favorite(crate::settings::AgentModelFavorite),
    Account(dragent_host::agent_accounts::Selection),
    /// The pointer pressed or dragged the effort slider at this window x.
    EffortAt(f32),
    /// The Fast switch, in an existing chat's menu.
    Fast,
    /// The Ultracode switch, in a chat's menu.
    Ultracode,
    /// Another screen takes over.
    Close,
}

pub(crate) type AgentMenuTell = Rc<dyn Fn(&mut EventContext, AgentMenuAct)>;

/// The menu's controls setting up what the creation screen starts.
/// It stays open after a pick, for the effort and the account.
pub(crate) fn prompt_agent_menu_acts(view_id: EntityId) -> AgentMenuTell {
    Rc::new(move |event_ctx, act| {
        event_ctx.dispatch_typed_action_for(
            view_id,
            match act {
                AgentMenuAct::Model(model) => WorkspaceAction::SetPromptModel { model },
                AgentMenuAct::Favorite(favorite) => {
                    WorkspaceAction::TogglePromptModelFavorite { favorite }
                }
                AgentMenuAct::Account(account) => {
                    WorkspaceAction::SetPromptAgentAccount { account }
                }
                AgentMenuAct::EffortAt(x) => WorkspaceAction::PromptEffortPointer { x },
                // Only an existing chat's menu shows the switch.
                AgentMenuAct::Fast | AgentMenuAct::Ultracode | AgentMenuAct::Close => {
                    WorkspaceAction::ClosePromptMenus
                }
            },
        );
    })
}

/// The same, in a menu another page opened, which `close` closes.
pub(crate) fn agent_menu_acts_with(view_id: EntityId, close: impl Fn(&mut EventContext) + 'static) -> AgentMenuTell {
    let rest = prompt_agent_menu_acts(view_id);
    Rc::new(move |event_ctx, act| match act {
        AgentMenuAct::Close => close(event_ctx),
        act => rest(event_ctx, act),
    })
}

/// Everything the agent menu needs. The prompt screen and the automation
/// form both use it, so they look and behave the same.
pub(crate) struct AgentMenuProps<'a> {
    pub view_id: EntityId,
    pub agent: PromptAgent,
    pub accounts: &'a [crate::workspace::agent_launch_picker::PickerAccount],
    pub selected_account: &'a dragent_host::agent_accounts::Selection,
    pub models: &'a [(Option<String>, String)],
    pub selected_model: Option<&'a str>,
    pub favorites: &'a [crate::settings::AgentModelFavorite],
    pub effort_stops: &'a [String],
    /// Whether it starts as a chat; `None` leaves that choice out.
    pub mode_chat: Option<bool>,
    pub current_effort: Option<&'a str>,
    /// The model is known to have no levels: said in their place.
    pub no_effort: bool,
    /// The Fast switch's state, in an existing chat's menu; `None` in the
    /// prompts that start one, which look and work as before.
    pub fast: Option<bool>,
    /// The Ultracode switch's state, in a chat's menu.
    pub ultracode: Option<bool>,
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub scroll: &'a ClippedScrollStateHandle,
    /// The agent strip's own scroll state, so the strip caps at the same
    /// height as the models list instead of growing the popover.
    pub strip_scroll: &'a ClippedScrollStateHandle,
    pub act: AgentMenuTell,
    /// The model row the arrow keys are on.
    pub highlight: Option<usize>,
    pub search_editor: &'a warpui::ViewHandle<crate::workspace::InputEditor>,
    pub search: &'a str,
    pub selected: Option<PromptAgent>,
    pub installed: &'a HashSet<PromptAgent>,
    /// Detection is still running; missing agents may yet turn up.
    pub checking: bool,
    /// List only the installed agents, without the catalog to install from.
    pub installed_only: bool,
    /// Installed, but not signed in: only a search by name shows them.
    pub signed_out: &'a HashSet<PromptAgent>,
    /// The agents a search may offer to install; `None`: every one.
    pub not_installed_from: Option<&'a [PromptAgent]>,
    /// Offer Dragent's own agent too (it is always installed).
    pub with_dragent: bool,
    /// Agents can be set up from here: what this menu starts runs on this
    /// computer.
    pub can_set_up: bool,
    pub pick: AgentPick,
    pub clear_search: Rc<dyn Fn(&mut EventContext)>,
}
