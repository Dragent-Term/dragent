//! Project context-menu rendering (moved from `project_context`).

use super::*;

/// One project-menu item: its label, icon, danger styling, and action.
struct ProjectMenuItem {
    label: String,
    icon: AppIcon,
    danger: bool,
    action: WorkspaceAction,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_project_context_menu(
    workspace_id: warpui::EntityId,
    theme: &Theme,
    ui: FamilyId,
    root: &Path,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    hidden_groups: &[String],
    pinned: bool,
    dev_running: bool,
    dev_url: Option<&str>,
    machine: Option<&super::super::machine_sidebar::MachineMenuInfo>,
) -> Box<dyn Element> {
    let root_buf = root.to_path_buf();
    let item =
        |label: &str, icon: AppIcon, danger: bool, action: WorkspaceAction| -> ProjectMenuItem {
            ProjectMenuItem {
                label: label.to_string(),
                icon,
                danger,
                action,
            }
        };
    // Groups, top to bottom: open · run & view · organise · project ·
    // danger (last, in the theme's red).
    let mut groups: Vec<Vec<ProjectMenuItem>> = vec![
        vec![
            item(
                finder_label(),
                AppIcon::FileManager,
                false,
                WorkspaceAction::OpenProjectInFinder {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.render_picker.terminal", "Terminal")),
                AppIcon::Terminal,
                false,
                WorkspaceAction::OpenProjectInTerminal {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.panel_tabs.copy-path", "Copy path")),
                AppIcon::Copy,
                false,
                WorkspaceAction::CopyProjectPath {
                    root: root_buf.clone(),
                },
            ),
        ],
        vec![if dev_running {
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.stop-dev", "Stop dev")),
                AppIcon::Square,
                false,
                WorkspaceAction::StopProjectDev {
                    root: root_buf.clone(),
                },
            )
        } else {
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.start-dev", "Start dev")),
                AppIcon::Play,
                false,
                WorkspaceAction::StartProjectDev {
                    root: root_buf.clone(),
                },
            )
        }],
        vec![
            item(
                if pinned {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.unpin-project", "Unpin project"))
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.pin-project", "Pin project"))
                },
                if pinned {
                    AppIcon::PinFilled
                } else {
                    AppIcon::Pin
                },
                false,
                WorkspaceAction::TogglePinProject {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.edit-project-ellipsis", "Edit project…")),
                AppIcon::Edit,
                false,
                WorkspaceAction::EditProject {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.new-group", "New group")),
                AppIcon::Plus,
                false,
                WorkspaceAction::NewProjectGroup {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.import-untracked-worktrees", "Import untracked worktrees")),
                AppIcon::GitBranch,
                false,
                WorkspaceAction::ImportProjectWorktrees {
                    root: root_buf.clone(),
                },
            ),
        ],
        vec![
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.project-settings", "Project settings…")),
                AppIcon::Sliders,
                false,
                WorkspaceAction::OpenProjectSettings {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.change-project-icon", "Change project icon")),
                AppIcon::Palette,
                false,
                WorkspaceAction::OpenProjectSettings {
                    root: root_buf.clone(),
                },
            ),
        ],
        vec![
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.hide-from-sidebar", "Hide from sidebar")),
                AppIcon::EyeOff,
                false,
                WorkspaceAction::HideProjectFromSidebar {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.archive-all-workspaces", "Archive all workspaces…")),
                AppIcon::Layers,
                true,
                WorkspaceAction::RequestArchiveProject {
                    root: root_buf.clone(),
                },
            ),
            item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.delete-project", "Delete project…")),
                AppIcon::Trash,
                true,
                WorkspaceAction::RequestDeleteProject {
                    root: root_buf.clone(),
                },
            ),
        ],
    ];
    // Hidden folders can be brought back from here.
    for name in hidden_groups {
        groups[2].push(item(
            &crate::i18n::translate_fmt("workspace.project_context.show-folder-name", "Show folder {name}", &[("name", name.as_str())]),
            AppIcon::Eye,
            false,
            WorkspaceAction::ShowWorkspaceGroup {
                root: root_buf.to_string_lossy().into_owned(),
                group: name.clone(),
            },
        ));
    }
    // Run & view: the dev-server shortcut, only while running with a
    // known address; Open in Kanban always.
    let mut run_view: Vec<ProjectMenuItem> = Vec::new();
    if dev_running {
        if dev_url.is_some() {
            run_view.push(item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.open-dev-server", "Open dev server")),
                AppIcon::ExternalLink,
                false,
                WorkspaceAction::OpenDevServer {
                    root: root_buf.clone(),
                },
            ));
        }
    }
    run_view.push(item(
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.open-in-kanban", "Open in Kanban")),
        AppIcon::TaskList,
        false,
        WorkspaceAction::OpenProjectKanban {
            root: root_buf.clone(),
        },
    ));
    // Named project actions for this project (effective config: the
    // anchor's for a task folder, matching what a run executes).
    // Render path: peek only — a cold remote answer shows no actions
    // until its background probe lands (next menu open).
    if let Some(config) = super::super::workspace_setup::effective_config_peek(root).flatten() {
        for action in config.actions.iter().filter(|action| !action.removed) {
            run_view.push(item(
                &crate::i18n::translate_fmt("workspace.project_context.run-action-name", "Run action: {name}", &[("name", action.name.as_str())]),
                AppIcon::Play,
                false,
                WorkspaceAction::RunProjectAction {
                    root: root_buf.clone(),
                    id: action.id.clone(),
                },
            ));
        }
    }
    groups[1].extend(run_view);

    // A remote project also offers its machine: connect or disconnect,
    // its settings page, and a plain SSH terminal.
    if let Some(machine) = machine {
        use super::super::remote_project::RemoteAction;
        use crate::settings::machines_store::MachineStatus;
        let id = machine.machine_id.clone();
        let mut machine_group = match machine.status {
            MachineStatus::Connected | MachineStatus::Connecting | MachineStatus::Reconnecting => {
                vec![item(
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.disconnect", "Disconnect")),
                    AppIcon::Power,
                    false,
                    WorkspaceAction::Remote(RemoteAction::Disconnect(id)),
                )]
            }
            MachineStatus::Error => vec![item(
                &crate::i18n::translate("reviews.empty.retry", "Try again"),
                AppIcon::RefreshCw,
                false,
                WorkspaceAction::Remote(RemoteAction::Connect(id)),
            )],
            MachineStatus::Idle => vec![item(
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.connect", "Connect")),
                AppIcon::Plug,
                false,
                WorkspaceAction::Remote(RemoteAction::Connect(id)),
            )],
        };
        machine_group.push(item(
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.manage-machine", "Manage machine…")),
            AppIcon::Sliders,
            false,
            WorkspaceAction::Remote(RemoteAction::Manage(machine.machine_id.clone())),
        ));
        machine_group.push(item(
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.open-plain-ssh-terminal", "Open plain SSH terminal")),
            AppIcon::Terminal,
            false,
            WorkspaceAction::Remote(RemoteAction::PlainSshFor(machine.machine_id.clone())),
        ));
        groups.insert(1, machine_group);
    }

    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut index = 0usize;
    for (group_index, group) in groups.into_iter().enumerate() {
        if group_index > 0 {
            column = column.with_child(menu_separator(theme));
        }
        for entry in group {
            column = column.with_child(menu_item(
                ui,
                theme,
                workspace_id,
                &entry.label,
                entry.icon,
                entry.danger,
                entry.action,
                sidebar_mouse(
                    states,
                    format!("project_context_{}_{}", root.display(), index),
                ),
            ));
            index += 1;
        }
    }
    Container::new(
        Container::new(column.finish())
            .with_padding_left(4.0)
            .with_padding_right(4.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish(),
    )
    .with_background_color(theme.sidebar_menu_background())
    .with_border(Border::all(1.0).with_border_color(theme.border()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
    .finish()
}
