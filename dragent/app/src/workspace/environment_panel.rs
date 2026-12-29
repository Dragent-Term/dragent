//! The workspace's Environment column: the right-hand dock that replaced
//! the old project sidebar. It opens on a summary card in the creation
//! overlay's look (device, open-in, branch, Files, Changes, servers);
//! Files swaps the column to the explorer (Files | Search) and Changes to
//! source control (Changes | Review). An open file docks in an editor to
//! the right of the column, which can expand over the main panes.

use std::path::PathBuf;
use warpui::color::ColorU;

use warpui::elements::{
    Align, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize, ParentElement,
    ScrollbarWidth, Shrinkable, Text,
};
use warpui::AppContext;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::AppIcon;
use crate::theme::Theme;

use super::action::WorkspaceAction;
use super::local_servers::{Place, ServerRow};
use super::project_prompt::{env_row, EnvRowCtx, EnvironmentTrailing};
use super::project_sidebar::SidebarTab;
use super::WorkspaceView;

/// The summary's width: the creation screen's Environment overlay
/// measure, so both read as the same panel.
pub(crate) const ENVIRONMENT_WIDTH: f32 = 299.0;

/// The docked editor's starting width.
pub(crate) const DOCKED_EDITOR_WIDTH: f32 = 560.0;

fn saved_editor_width_path() -> std::path::PathBuf {
    dragent_paths::home()
        .join("cache")
        .join("docked-editor-width")
}

/// The docked editor's width from the last run, else the default.
/// Read once per process: view assembly asks on every window build.
pub(crate) fn saved_editor_width() -> f32 {
    use std::sync::OnceLock;
    static WIDTH: OnceLock<f32> = OnceLock::new();
    *WIDTH.get_or_init(|| {
        std::fs::read_to_string(saved_editor_width_path())
            .ok()
            .and_then(|text| text.trim().parse::<f32>().ok())
            .filter(|width| width.is_finite() && *width >= MIN_DOCKED_EDITOR_WIDTH)
            .unwrap_or(DOCKED_EDITOR_WIDTH)
    })
}

/// Remember the docked editor's width; only a changed width is written.
pub(crate) fn remember_editor_width(width: f32) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static LAST: AtomicU32 = AtomicU32::new(0);
    let rounded = width.round();
    if !rounded.is_finite() || LAST.swap(rounded.to_bits(), Ordering::Relaxed) == rounded.to_bits()
    {
        return;
    }
    if cfg!(test) {
        return;
    }
    crate::bg::detach(move || {
        let path = saved_editor_width_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let part = path.with_extension("part");
        if std::fs::write(&part, rounded.to_string()).is_ok() {
            let _ = std::fs::rename(&part, &path);
        }
    });
}

/// The narrowest the docked editor drags to.
pub(crate) const MIN_DOCKED_EDITOR_WIDTH: f32 = 320.0;

/// What the Environment column shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EnvironmentPage {
    /// The summary card.
    #[default]
    Home,
    /// The explorer, with its Files | Search tabs.
    Files,
    /// Source control, with its Changes | Review tabs.
    Changes,
    /// The sidebar's browser, with its own page tabs.
    Browser,
}

impl EnvironmentPage {
    /// The page a sidebar tab belongs to.
    pub(crate) fn for_tab(tab: SidebarTab) -> Self {
        match tab {
            SidebarTab::Files | SidebarTab::Search => Self::Files,
            SidebarTab::SourceControl | SidebarTab::Review => Self::Changes,
            SidebarTab::Browser => Self::Browser,
        }
    }

    /// The tab a page opens on.
    pub(crate) fn first_tab(self) -> SidebarTab {
        match self {
            Self::Home | Self::Files => SidebarTab::Files,
            Self::Changes => SidebarTab::SourceControl,
            Self::Browser => SidebarTab::Browser,
        }
    }
}

/// The editor side of the explorer (or Changes) before a file is picked.
pub(crate) fn render_empty_docked_editor(
    theme: &Theme,
    ui: warpui::fonts::FamilyId,
    page: EnvironmentPage,
) -> Box<dyn Element> {
    let message = match page {
        EnvironmentPage::Changes => crate::i18n::translate("workspace.environment_panel.select-changed-file", "Select a changed file to view its diff."),
        _ => crate::i18n::translate("workspace.environment_panel.select-a-file", "Select a file from the tree to view it."),
    };
    Container::new(
        Align::new(
            Text::new(message.to_string(), ui, crate::theme::type_scale::body())
                .with_color(theme.sub_text())
                .finish(),
        )
        .finish(),
    )
    .with_background_color(theme.content_background())
    .finish()
}

fn separator(theme: &Theme) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(Empty::new().finish())
            .with_height(1.0)
            .finish(),
    )
    .with_background_color(theme.outline())
    .with_margin_top(6.0)
    .with_margin_bottom(6.0)
    .finish()
}

/// What the Environment summary shows, gathered from the workspace.
pub(crate) struct EnvironmentSummary {
    pub device: String,
    /// The active workspace's folder; `None` shows "No project open".
    pub root: Option<PathBuf>,
    /// The project's main checkout (where project scripts live).
    pub project_root: Option<PathBuf>,
    pub branch: Option<String>,
    pub is_worktree: bool,
    pub changed_files: usize,
    pub added: usize,
    pub deleted: usize,
    /// The development servers running on this computer, or on the remote
    /// machine the workspace lives on.
    pub servers: Vec<ServerRow>,
    /// Their list is folded away.
    pub servers_collapsed: bool,
    /// The workspace lives on a remote machine.
    pub is_remote: bool,
}

impl WorkspaceView {
    /// Gather the Environment summary for the active workspace.
    pub(crate) fn environment_summary(&self) -> EnvironmentSummary {
        let root = self.active_project_root();
        let device = root
            .as_ref()
            .and_then(|root| crate::remote_fs::machine_name(root))
            .unwrap_or_else(super::project_prompt::device_label);
        let Some(root) = root else {
            return EnvironmentSummary {
                device,
                root: None,
                project_root: None,
                branch: None,
                is_worktree: false,
                changed_files: 0,
                added: 0,
                deleted: 0,
                servers: Vec::new(),
                servers_collapsed: false,
                is_remote: false,
            };
        };
        let canonical = super::canonical_memo::canonical_or_same(&root);
        let git = self
            .worktree_git_cache
            .get(&canonical)
            .or_else(|| self.worktree_git_cache.get(&root));
        let main = super::project_naming::worktree_main_checkout(&root);
        // A remote workspace's servers run on its machine: the scan cache
        // the background poll fills.
        let is_remote = crate::remote_fs::is_remote(&root);
        let servers = if is_remote {
            #[cfg(not(target_family = "wasm"))]
            {
                super::remote_ports::rows_for_root(&root)
            }
            #[cfg(target_family = "wasm")]
            {
                Vec::new()
            }
        } else {
            super::local_servers::rows_here()
        };
        EnvironmentSummary {
            device,
            is_worktree: main.as_ref().is_some_and(|main| *main != root),
            project_root: Some(main.unwrap_or_else(|| root.clone())),
            branch: git.and_then(|git| git.branch.clone()),
            changed_files: git
                .map(|git| git.files_changed + git.untracked)
                .unwrap_or(0),
            added: git.map(|git| git.insertions).unwrap_or(0),
            deleted: git.map(|git| git.deletions).unwrap_or(0),
            servers,
            servers_collapsed: self.servers_ui.collapsed,
            is_remote,
            root: Some(root),
        }
    }

    /// The Environment summary for the active workspace.
    pub(crate) fn render_environment_home(
        &self,
        app: &AppContext,
        theme: &Theme,
    ) -> Box<dyn Element> {
        let cx = EnvRowCtx {
            theme,
            ui_font: self.ui_font,
            workspace_view_id: self.workspace_view_id,
            mouse_states: &self.header_mouse_states,
        };
        let strip = warpui::elements::SavePosition::new(
            self.render_agent_strip(app, theme),
            super::tour::steps::AGENT_ROW,
        )
        .for_single_frame()
        .finish();
        #[cfg(not(target_family = "wasm"))]
        let strip = match self.render_continue_rows(&cx, app) {
            Some(rows) => above_strip(rows, strip, theme),
            None => strip,
        };
        let repositories = self.render_workspace_repositories(&cx);
        render_environment_summary(
            &self.environment_summary(),
            &cx,
            &self.environment_scroll,
            self.render_environment_team(&cx, app),
            repositories,
            Some(strip),
        )
    }

    /// A multi-repo workspace's repositories: a heading row with the pull
    /// request rollup (opening the batch actions), then one section per
    /// repository with its branch, pull request, changes and git actions.
    fn render_workspace_repositories(&self, cx: &EnvRowCtx<'_>) -> Option<Box<dyn Element>> {
        let repos = self.workspace_repos();
        let root = self.active_project_root()?;
        // A task folder's members are materialised by its manifest, not the
        // stored project member list, so only an anchor is edited here.
        let members_editable = super::task_folder::manifest_for(&root).is_none();
        if repos.is_empty() {
            // A single-repository workspace has no member list to manage,
            // but it can become one: adding a second repository promotes
            // the project to a multi-repo anchor.
            if !members_editable {
                return None;
            }
            return Some(env_row(
                cx,
                "wenv_repository_add_first",
                AppIcon::Plus,
                crate::i18n::intern_label(crate::i18n::translate("workspace.environment_panel.add-another-repository", "Add another repository…")),
                Some(crate::i18n::translate("workspace.environment_panel.multi-repo-workspace", "Turns this into a multi-repo workspace")),
                EnvironmentTrailing::None,
                false,
                Some(WorkspaceAction::CreationRepository(
                    super::action::CreationRepoAction::AddWorkspaceRepository,
                )),
            ));
        }
        Some(render_repositories_block(
            cx,
            &repos,
            &self.creation_repo_status,
            self.creation_expanded_repository.as_deref(),
            self.creation_repo_busy
                .as_ref()
                .map(|(key, op)| (key.as_str(), *op)),
            self.creation_repos_show_all,
            self.batch_busy,
            members_editable,
        ))
    }

    /// The history's repository bar in a multi-repo workspace: one chip per
    /// repository (with its changed-file count), the one shown highlighted;
    /// picking one shows its history.
    pub(crate) fn render_changes_repo_bar(&self, theme: &Theme) -> Option<Box<dyn Element>> {
        use warpui::elements::Hoverable;
        use warpui_core::platform::Cursor;
        let repos = self.workspace_repos();
        let git: Vec<&super::workspace_repos::WorkspaceRepo> =
            repos.iter().filter(|repo| repo.is_git).collect();
        if git.len() < 2 {
            return None;
        }
        let shown = self.changes_shown_root();
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let mut chips = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        for (index, repo) in git.iter().enumerate() {
            let selected = shown.as_ref() == Some(&repo.root);
            let changed = self
                .creation_repo_status
                .get(&repo.key())
                .map(|status| status.changed_files)
                .unwrap_or(0);
            let name = repo.name.clone();
            let root = repo.root.clone();
            let mouse = self
                .header_mouse_states
                .borrow_mut()
                .entry(format!("changes_repo_{index}"))
                .or_default()
                .clone();
            let chip = Hoverable::new(mouse, move |state| {
                let hot = selected || state.is_hovered();
                let mut row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(5.0)
                    .with_child(
                        Text::new(name.clone(), ui, crate::theme::type_scale::body())
                            .with_color(if hot {
                                theme.main_text()
                            } else {
                                theme.sub_text()
                            })
                            .soft_wrap(false)
                            .finish(),
                    );
                if changed > 0 {
                    row = row.with_child(
                        Text::new(changed.to_string(), ui, crate::theme::type_scale::small())
                            .with_color(theme.disabled_text())
                            .soft_wrap(false)
                            .finish(),
                    );
                }
                Container::new(row.finish())
                    .with_background_color(if selected {
                        theme.surface_2()
                    } else if state.is_hovered() {
                        theme.sidebar_row_hover()
                    } else {
                        ColorU::transparent_black()
                    })
                    .with_border(Border::all(1.0).with_border_color(if selected {
                        theme.outline()
                    } else {
                        ColorU::transparent_black()
                    }))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_padding_top(4.0)
                    .with_padding_bottom(4.0)
                    .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event_ctx, _, _| {
                event_ctx.dispatch_typed_action_for(
                    id,
                    WorkspaceAction::CreationRepository(
                        super::action::CreationRepoAction::SelectChanges {
                            root: Some(root.clone()),
                        },
                    ),
                );
            })
            .finish();
            chips = chips.with_child(chip);
        }
        let clear = ColorU::transparent_black();
        Some(
            Container::new(
                ClippedScrollable::horizontal(
                    self.changes_repo_bar_scroll.clone(),
                    chips.finish(),
                    ScrollbarWidth::None,
                    clear.into(),
                    clear.into(),
                    clear.into(),
                )
                .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
            .finish(),
        )
    }
}

/// The Environment summary card: device and open-in rows, branch, Files
/// and Changes, then the workspace's servers. Free of the view so the
/// preview tool draws the same thing.
pub(crate) fn render_environment_summary(
    summary: &EnvironmentSummary,
    cx: &EnvRowCtx<'_>,
    scroll: &ClippedScrollStateHandle,
    // The team of the agent in front.
    team: Option<Box<dyn Element>>,
    // A multi-repo workspace's repositories, under Changes.
    repositories: Option<Box<dyn Element>>,
    // The installed-agents row at the card's foot.
    agent_strip: Option<Box<dyn Element>>,
) -> Box<dyn Element> {
    let theme = cx.theme;
    let mut card = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    card = card.with_child(env_row(
        cx,
        "wenv_device",
        AppIcon::Monitor,
        &summary.device,
        None,
        EnvironmentTrailing::None,
        true,
        Some(WorkspaceAction::OpenEnvironmentPromptMenu {
            menu: super::action::PromptMenu::Device,
        }),
    ));

    let Some(root) = summary.root.clone() else {
        card = card.with_child(env_row(
            cx,
            "wenv_no_project",
            AppIcon::Folder,
            crate::i18n::intern_label(crate::i18n::translate("workspace.environment_panel.no-project-open", "No project open")),
            None,
            EnvironmentTrailing::None,
            false,
            None,
        ));
        return super::environment_card::environment_card(
            theme,
            card.finish(),
            agent_strip,
            scroll,
        );
    };

    card = card
        .with_child(env_row(
            cx,
            "wenv_open_in",
            AppIcon::FileManager,
            super::project_context::finder_label(),
            None,
            EnvironmentTrailing::None,
            false,
            Some(WorkspaceAction::OpenProjectInFinder { root: root.clone() }),
        ))
        .with_child(env_row(
            cx,
            "wenv_open_terminal",
            AppIcon::Terminal,
            crate::i18n::intern_label(crate::i18n::translate("workspace.render_picker.terminal", "Terminal")),
            None,
            EnvironmentTrailing::Icon(AppIcon::ExternalLink),
            false,
            Some(WorkspaceAction::OpenProjectInTerminal { root: root.clone() }),
        ))
        .with_child(env_row(
            cx,
            "wenv_add_script",
            AppIcon::Plus,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.add-project-script", "Add project script")),
            None,
            EnvironmentTrailing::None,
            false,
            Some(WorkspaceAction::ReviewSetup {
                root: summary.project_root.clone().unwrap_or_else(|| root.clone()),
            }),
        ));
    if let Some(team) = team {
        card = card.with_child(separator(theme)).with_child(team);
    }
    card = card
        .with_child(separator(theme))
        .with_child(env_row(
            cx,
            "wenv_branch",
            AppIcon::GitBranch,
            summary.branch.as_deref().unwrap_or(&crate::i18n::translate("workspace.project_prompt.no-branch", "no branch")),
            Some(
                if summary.is_worktree {
                    crate::i18n::translate("workspace.environment_panel.worktree", "Worktree")
                } else {
                    crate::i18n::translate("workspace.environment_panel.local", "Local")
                },
            ),
            EnvironmentTrailing::None,
            false,
            None,
        ))
        .with_child(env_row(
            cx,
            "wenv_git_actions",
            AppIcon::GitHub,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.commit-push-pr", "Commit, push & PR")),
            None,
            EnvironmentTrailing::None,
            true,
            Some(WorkspaceAction::OpenEnvironmentPromptMenu {
                menu: super::action::PromptMenu::CreationGitActions,
            }),
        ))
        .with_child(env_row(
            cx,
            "wenv_files",
            AppIcon::Folder,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.files", "Files")),
            Some(crate::i18n::translate("workspace.environment_panel.explorer-and-search", "Explorer and search")),
            EnvironmentTrailing::Icon(AppIcon::ChevronRight),
            false,
            Some(WorkspaceAction::SetEnvironmentPage {
                page: EnvironmentPage::Files,
            }),
        ))
        .with_child(env_row(
            cx,
            "wenv_changes",
            AppIcon::GitCompare,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.changes", "Changes")),
            Some(match summary.changed_files {
                0 => crate::i18n::translate("workspace.environment_panel.changes-and-review", "Changes and review"),
                1 => crate::i18n::translate("teams.summary.files-one", "1 file changed").to_string(),
                n => crate::i18n::translate_fmt("workspace.environment_panel.files-changed-count", "{count} files changed", &[("count", &n.to_string())]),
            }),
            if summary.added > 0 || summary.deleted > 0 {
                EnvironmentTrailing::Diff(summary.added, summary.deleted)
            } else {
                EnvironmentTrailing::Icon(AppIcon::ChevronRight)
            },
            false,
            Some(WorkspaceAction::SetEnvironmentPage {
                page: EnvironmentPage::Changes,
            }),
        ));
    if let Some(repositories) = repositories {
        card = card.with_child(repositories);
    }
    card = card
        .with_child(separator(theme))
        .with_child(super::local_servers::render(
            cx,
            "wenv",
            &summary.servers,
            summary.servers_collapsed,
            summary.is_remote,
        ));
    super::environment_card::environment_card(theme, card.finish(), agent_strip, scroll)
}

/// The repositories block of the Environment card: a heading row with
/// the pull request rollup (opening the batch actions), then a section
/// per repository with its branch, pull request, changes and git actions.
/// Free of the view so the preview tool draws the same thing.
pub(crate) fn render_repositories_block(
    cx: &EnvRowCtx<'_>,
    repos: &[super::workspace_repos::WorkspaceRepo],
    statuses_map: &std::collections::HashMap<String, super::creation_repos::RepoStatus>,
    expanded: Option<&str>,
    busy: Option<(&str, super::creation_repos::RepoGitOp)>,
    show_all: bool,
    batch_busy: Option<super::workspace_repos::BatchOp>,
    members_editable: bool,
) -> Box<dyn Element> {
    use super::project_prompt::{
        repository_section, RepoSectionCtx, RepoSectionExtras, WORKSPACE_REPO_ANCHOR,
    };
    let statuses: Vec<&super::creation_repos::RepoStatus> = repos
        .iter()
        .filter_map(|repo| statuses_map.get(&repo.key()))
        .collect();
    let rollup = super::workspace_repos::pr_rollup(statuses.iter().copied());
    let mut subtitle = vec![match repos.len() {
        0 => crate::i18n::translate("workspace.environment_panel.no-repositories-yet", "No repositories yet"),
        1 => crate::i18n::translate("workspace.environment_panel.one-repository", "1 repository"),
        n => crate::i18n::translate_fmt("workspace.environment_panel.repositories-count", "{count} repositories", &[("count", &n.to_string())]),
    }];
    if rollup.possible > 0 {
        subtitle.push(format!("{}/{} PRs", rollup.open, rollup.possible));
    }
    if let Some(checks) = rollup.checks {
        subtitle.push(checks.label().to_string());
    }
    if let Some(op) = batch_busy {
        subtitle = vec![op.progress_label().to_string()];
    }
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    column = column.with_child(separator(cx.theme)).with_child(env_row(
        cx,
        // The batch menu anchors to this row.
        "wenv_repositories_batch",
        AppIcon::Layers,
        crate::i18n::intern_label(crate::i18n::translate("workspace.environment_panel.repositories", "Repositories")),
        Some(subtitle.join(" · ")),
        // Each section shows its own line counts; the heading keeps its
        // width for the rollup.
        EnvironmentTrailing::None,
        true,
        Some(WorkspaceAction::CreationRepository(
            super::action::CreationRepoAction::OpenBatch,
        )),
    ));
    let section_cx = RepoSectionCtx {
        row: EnvRowCtx {
            theme: cx.theme,
            ui_font: cx.ui_font,
            workspace_view_id: cx.workspace_view_id,
            mouse_states: cx.mouse_states,
        },
        expanded,
        statuses: statuses_map,
        busy,
        prefix: "wenv",
        anchor: WORKSPACE_REPO_ANCHOR,
        members_editable,
    };
    const VISIBLE: usize = 4;
    let shown = if show_all {
        repos.len()
    } else {
        repos.len().min(VISIBLE)
    };
    for (index, repo) in repos.iter().take(shown).enumerate() {
        column = column.with_child(repository_section(
            &section_cx,
            index,
            &repo.name,
            &repo.root,
            repo.is_git,
            RepoSectionExtras::Workspace,
        ));
    }
    if repos.len() > VISIBLE {
        let label = if show_all {
            crate::i18n::translate("workspace.project_prompt.show-fewer", "Show fewer")
        } else {
            crate::i18n::translate_fmt("workspace.project_prompt.show-more", "Show {count} more", &[("count", &(repos.len() - shown).to_string())])
        };
        column = column.with_child(env_row(
            cx,
            "wenv_repositories_more",
            AppIcon::Ellipsis,
            &label,
            None,
            EnvironmentTrailing::None,
            false,
            Some(WorkspaceAction::CreationRepository(
                super::action::CreationRepoAction::ToggleShowAll,
            )),
        ));
    }
    if members_editable {
        column = column.with_child(env_row(
            cx,
            "wenv_repository_add",
            AppIcon::Plus,
            crate::i18n::intern_label(crate::i18n::translate("workspace.environment_panel.add-repository", "Add repository…")),
            Some(crate::i18n::translate("workspace.environment_panel.pick-a-folder", "Pick a folder on this computer")),
            EnvironmentTrailing::None,
            false,
            Some(WorkspaceAction::CreationRepository(
                super::action::CreationRepoAction::AddWorkspaceRepository,
            )),
        ));
    }
    // Every member, with its remote and base branch, is on the Projects page.
    column = column.with_child(env_row(
        cx,
        "wenv_repositories_manage",
        AppIcon::Sliders,
        crate::i18n::intern_label(crate::i18n::translate("workspace.environment_panel.manage-repositories", "Manage repositories…")),
        Some(crate::i18n::translate("workspace.environment_panel.add-or-remove-members", "Add or remove members")),
        EnvironmentTrailing::Icon(AppIcon::ChevronRight),
        false,
        Some(WorkspaceAction::OpenSettingsSection(
            crate::settings::SettingsSection::Projects,
        )),
    ));
    column.finish()
}

#[cfg(not(target_family = "wasm"))]
fn above_strip(rows: Box<dyn Element>, strip: Box<dyn Element>, theme: &Theme) -> Box<dyn Element> {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(rows)
        .with_child(separator(theme))
        .with_child(strip)
        .finish()
}

/// The summary card in a column of the workspace's measure, for the
/// preview tool: a worktree with changes and two servers.
pub(crate) fn preview(
    ui_font: warpui::fonts::FamilyId,
    theme: &Theme,
    workspace_id: warpui::EntityId,
) -> Box<dyn Element> {
    let states = std::cell::RefCell::new(std::collections::HashMap::new());
    let cx = EnvRowCtx {
        theme,
        ui_font,
        workspace_view_id: workspace_id,
        mouse_states: &states,
    };
    let summary = EnvironmentSummary {
        device: super::project_prompt::this_computer_label().to_string(),
        root: Some(PathBuf::from("/work/dragent-wt/sidebar-env")),
        project_root: Some(PathBuf::from("/work/dragent")),
        branch: Some("sidebar-environment".to_string()),
        is_worktree: true,
        changed_files: 7,
        added: 214,
        deleted: 38,
        servers: vec![
            ServerRow {
                pid: 4242,
                ports: vec![3000],
                label: "Dragent: run every coding agent".into(),
                folder: Some("marketing".into()),
                place: Place::Here,
            },
            ServerRow {
                pid: 4243,
                ports: vec![5173, 5174],
                label: "Vite".into(),
                folder: Some("frontend".into()),
                place: Place::Here,
            },
        ],
        servers_collapsed: theme.is_dark,
        is_remote: false,
    };
    // A sample row: the first few agents as installed, then the +.
    let mut icons = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0);
    for definition in super::agent_definition::all_definitions(&[], theme.is_dark)
        .iter()
        .take(6)
    {
        icons = icons.with_child(super::agent_rail::agent_icon_cell(
            super::agent_rail::definition_icon(definition, theme, 15.4, false),
        ));
    }
    let strip = super::agent_rail::agent_strip_layout(
        &ClippedScrollStateHandle::default(),
        icons.finish(),
        super::agent_rail::agent_icon_cell(crate::icons::render_icon(
            AppIcon::Plus,
            theme.sub_text(),
            14.0,
        )),
    );
    #[cfg(not(target_family = "wasm"))]
    let strip = above_strip(super::chat_moves::preview(&cx, theme.is_dark), strip, theme);
    // A three-repository task folder: api unfolded with an open pull
    // request, web with uncommitted work, docs a plain folder.
    let repos = vec![
        super::workspace_repos::WorkspaceRepo {
            root: PathBuf::from("/work/task/api"),
            name: "api".into(),
            is_git: true,
        },
        super::workspace_repos::WorkspaceRepo {
            root: PathBuf::from("/work/task/web"),
            name: "web".into(),
            is_git: true,
        },
        super::workspace_repos::WorkspaceRepo {
            root: PathBuf::from("/work/task/docs"),
            name: "docs".into(),
            is_git: false,
        },
    ];
    let mut statuses = std::collections::HashMap::new();
    let repo_status = |changed: usize, added: usize, deleted: usize, pr: Option<u64>, checks| {
        super::creation_repos::RepoStatus {
            is_repo: true,
            branch: Some("sidebar-environment".into()),
            has_commits: true,
            has_remote: true,
            has_upstream: true,
            ahead: 1,
            changed_files: changed,
            added,
            deleted,
            pull_request: pr.map(|n| (n, String::new())),
            checks,
            ..Default::default()
        }
    };
    statuses.insert(
        "/work/task/api".to_string(),
        repo_status(
            0,
            0,
            0,
            Some(412),
            Some(super::creation_repos::PrChecks::Passing),
        ),
    );
    statuses.insert(
        "/work/task/web".to_string(),
        repo_status(4, 120, 12, None, None),
    );
    statuses.insert(
        "/work/task/docs".to_string(),
        super::creation_repos::RepoStatus::default(),
    );
    let repositories = render_repositories_block(
        &cx,
        &repos,
        &statuses,
        Some("/work/task/api"),
        None,
        false,
        None,
        false,
    );
    let column = render_environment_summary(
        &summary,
        &cx,
        &ClippedScrollStateHandle::default(),
        Some(super::environment_team::preview(&cx)),
        Some(repositories),
        Some(strip),
    );
    let summary_column = ConstrainedBox::new(
        Container::new(column)
            .with_background_color(theme.content_background())
            .with_border(Border::left(1.0).with_border_color(theme.border()))
            .finish(),
    )
    .with_width(ENVIRONMENT_WIDTH)
    .with_height(1060.0)
    .finish();
    // The Files | Search and Changes | Review strips at the explorer's
    // default width, beside the summary.
    let tabs = |active| {
        super::project_sidebar::render_sidebar_tab_header(
            &super::project_sidebar::SidebarTab::ALL,
            Some(active),
            7,
            workspace_id,
            ui_font,
            theme,
            &states,
        )
    };
    let strips = ConstrainedBox::new(
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(24.0)
                .with_child(tabs(super::project_sidebar::SidebarTab::Files))
                .with_child(tabs(super::project_sidebar::SidebarTab::Review))
                .finish(),
        )
        .with_background_color(theme.content_background())
        .with_border(Border::left(1.0).with_border_color(theme.border()))
        .finish(),
    )
    .with_width(340.0)
    .with_height(1060.0)
    .finish();
    Flex::row()
        .with_child(summary_column)
        .with_child(strips)
        .finish()
}
