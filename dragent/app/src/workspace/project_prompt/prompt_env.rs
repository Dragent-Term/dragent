use super::*;

pub(super) fn mouse_state(
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: impl Into<String>,
) -> MouseStateHandle {
    states.borrow_mut().entry(key.into()).or_default().clone()
}

/// What sits at the right end of an Environment row, before the chevron.
pub(crate) enum EnvironmentTrailing {
    None,
    Text(String),
    /// Added/deleted line counts, in the diff colours.
    Diff(usize, usize),
    /// A muted glyph (a link out, say).
    Icon(AppIcon),
    /// How many are running, and whether the list under the row is open.
    Running {
        count: usize,
        open: bool,
    },
}

/// One full-width row of the creation screen's Environment card: icon, label (with a quiet subtitle), trailing
/// value or glyph, and a chevron when the row opens something.
/// `action` runs on click when the row has one.
#[allow(clippy::too_many_arguments)]
pub(super) fn environment_row(
    props: &ProjectPromptProps<'_>,
    key: &str,
    icon: AppIcon,
    label: &str,
    subtitle: Option<String>,
    trailing: EnvironmentTrailing,
    chevron: bool,
    action: Option<WorkspaceAction>,
) -> Box<dyn Element> {
    env_row(
        &EnvRowCtx {
            theme: props.theme,
            ui_font: props.ui_font,
            workspace_view_id: props.workspace_view_id,
            mouse_states: props.mouse_states,
        },
        key,
        icon,
        label,
        subtitle,
        trailing,
        chevron,
        action,
    )
}

/// What an Environment row needs to draw itself: shared by the creation
/// screen's overlay and the workspace's Environment column.
pub(crate) struct EnvRowCtx<'a> {
    pub theme: &'a Theme,
    pub ui_font: FamilyId,
    pub workspace_view_id: EntityId,
    pub mouse_states: &'a RefCell<HashMap<String, MouseStateHandle>>,
}

/// One Environment row: icon, label (with a quiet subtitle), trailing
/// value or glyph, and a chevron when the row
/// opens a menu.
#[allow(clippy::too_many_arguments)]
pub(crate) fn env_row(
    cx: &EnvRowCtx<'_>,
    key: &str,
    icon: AppIcon,
    label: &str,
    subtitle: Option<String>,
    trailing: EnvironmentTrailing,
    chevron: bool,
    action: Option<WorkspaceAction>,
) -> Box<dyn Element> {
    let theme = cx.theme;
    let ui = cx.ui_font;
    let id = cx.workspace_view_id;
    let label = label.to_string();
    let has_action = action.is_some();
    let trigger = Hoverable::new(mouse_state(cx.mouse_states, key), move |state| {
        let hovered = state.is_hovered();
        let mut text_col = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Start);
        text_col = text_col.with_child(
            Text::new(label.clone(), ui, crate::theme::type_scale::body())
                .with_color(theme.main_text())
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        );
        if let Some(subtitle) = &subtitle {
            text_col = text_col.with_child(
                Text::new(subtitle.clone(), ui, crate::theme::type_scale::small())
                    .with_color(theme.disabled_text())
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        }
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(render_icon(
                icon,
                if hovered {
                    theme.main_text()
                } else {
                    theme.sub_text()
                },
                16.0,
            ))
            .with_child(Expanded::new(1.0, text_col.finish()).finish());
        match &trailing {
            EnvironmentTrailing::None => {}
            EnvironmentTrailing::Text(value) => {
                row = row.with_child(
                    Text::new(value.clone(), ui, crate::theme::type_scale::small())
                        .with_color(theme.sub_text())
                        .soft_wrap(false)
                        .finish(),
                );
            }
            EnvironmentTrailing::Diff(added, deleted) => {
                row = row.with_child(
                    Flex::row()
                        .with_spacing(5.0)
                        .with_child(
                            Text::new(format!("+{added}"), ui, crate::theme::type_scale::small())
                                .with_color(theme.ui_green())
                                .finish(),
                        )
                        .with_child(
                            Text::new(format!("−{deleted}"), ui, crate::theme::type_scale::small())
                                .with_color(theme.ui_red())
                                .finish(),
                        )
                        .finish(),
                );
            }
            EnvironmentTrailing::Icon(icon) => {
                row = row.with_child(render_icon(*icon, theme.disabled_text(), 13.0));
            }
            EnvironmentTrailing::Running { count, open } => {
                let mut running = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0);
                if *count > 0 {
                    running = running.with_child(
                        Container::new(
                            ConstrainedBox::new(Empty::new().finish())
                                .with_width(6.0)
                                .with_height(6.0)
                                .finish(),
                        )
                        .with_background_color(theme.ui_green())
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                        .finish(),
                    );
                }
                row = row.with_child(
                    running
                        .with_child(
                            Text::new(count.to_string(), ui, crate::theme::type_scale::small())
                                .with_color(theme.sub_text())
                                .finish(),
                        )
                        .with_child(render_icon(
                            if *open {
                                AppIcon::ChevronDown
                            } else {
                                AppIcon::ChevronRight
                            },
                            theme.disabled_text(),
                            12.0,
                        ))
                        .finish(),
                );
            }
        }
        if chevron {
            row = row.with_child(render_icon(
                AppIcon::ChevronDown,
                theme.disabled_text(),
                12.0,
            ));
        }
        Container::new(row.finish())
            .with_background_color(if hovered && has_action {
                theme.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish()
    })
    .with_cursor(if has_action {
        Cursor::PointingHand
    } else {
        Cursor::Arrow
    })
    .on_click(move |event_ctx, _app, _pos| {
        if let Some(action) = action.clone() {
            event_ctx.dispatch_typed_action_for(id, action);
        }
    })
    .finish();
    SavePosition::new(trigger, key).finish()
}

/// Hairline between Environment card sections, T3-style.
pub(super) fn environment_separator(props: &ProjectPromptProps<'_>) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(Empty::new().finish())
            .with_height(1.0)
            .finish(),
    )
    .with_background_color(props.theme.outline())
    .with_margin_top(6.0)
    .with_margin_bottom(6.0)
    .finish()
}

/// The last segment of a `host/owner/repo` label: the repository's own
/// name, short enough for a row (the row links out for the rest).
pub(super) fn short_repository_name(label: &str) -> String {
    label.rsplit('/').next().unwrap_or(label).to_string()
}

/// Repository sections show this many before "Show N more".
pub(super) const REPOSITORY_SECTIONS_VISIBLE: usize = 4;

/// Whether repository sections on the creation screen carry git actions
/// (the split Commit / Push / PR / Publish row and its menu). A folded
/// section's row describes the repository; unfolding it reveals the next
/// git action (Publish repository for a folder with no remote, Commit,
/// Push & create PR, Pull…) so a repository can be published before the
/// workspace is created. The running workspace's panel turns them on too.
pub(crate) const CREATION_REPO_GIT_ACTIONS: bool = true;

/// What a repository section needs besides its row: which one is
/// unfolded, every repository's git state, and the running operation.
pub(crate) struct RepoSectionCtx<'a> {
    pub row: EnvRowCtx<'a>,
    pub expanded: Option<&'a str>,
    pub statuses: &'a HashMap<String, crate::workspace::creation_repos::RepoStatus>,
    pub busy: Option<(&'a str, crate::workspace::creation_repos::RepoGitOp)>,
    /// Mouse-state key prefix, so the creation card and the workspace
    /// card never share hover state.
    pub prefix: &'static str,
    /// Where the git action menu anchors.
    pub anchor: &'static str,
    /// Whether this workspace's member list can be edited here.
    pub members_editable: bool,
}

/// The rows an unfolded section adds under its git row.
pub(crate) enum RepoSectionExtras {
    /// Creation screen: the branch the worktree starts from, and a way to
    /// drop the section.
    Creation { base_label: String },
    /// Running workspace: show its changes, its pull request, open it.
    Workspace,
}

/// The git action menu's anchor on the creation card.
pub(crate) const CREATION_REPO_ANCHOR: &str = "env_repository_git";
/// The git action menu's anchor on the workspace's Environment card.
pub(crate) const WORKSPACE_REPO_ANCHOR: &str = "wenv_repository_git";

/// One repository section, T3-style: a row with a fold chevron, the
/// folder name (given most of the width), its branch, and its pull
/// request and uncommitted line counts; unfolded, that repository's own
/// git row (the most useful next action, with the rest in a menu) and a
/// way to drop the section again.
pub(crate) fn repository_section(
    cx: &RepoSectionCtx<'_>,
    index: usize,
    name: &str,
    root: &std::path::Path,
    git_actions: bool,
    extras: RepoSectionExtras,
) -> Box<dyn Element> {
    let theme = cx.row.theme;
    let ui = cx.row.ui_font;
    let id = cx.row.workspace_view_id;
    let prefix = cx.prefix;
    let key = root.to_string_lossy().into_owned();
    let expanded = cx.expanded == Some(key.as_str());
    let status = cx.statuses.get(&key).cloned();
    let name = name.to_string();
    let toggle_key = key.clone();

    let row_status = status.clone();
    let row = Hoverable::new(
        mouse_state(cx.row.mouse_states, format!("{prefix}_repository_{index}")),
        move |state| {
            let hovered = state.is_hovered();
            let detail = match &row_status {
                None => String::new(),
                Some(status) if !status.is_repo => crate::i18n::translate("workspace.project_prompt.not-a-git-repository", "Not a Git repository"),
                Some(status) => status
                    .branch
                    .clone()
                    .unwrap_or_else(|| crate::i18n::translate("workspace.project_prompt.detached-head", "Detached HEAD")),
            };
            let mut line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(
                    if expanded {
                        AppIcon::ChevronDown
                    } else {
                        AppIcon::ChevronRight
                    },
                    if hovered {
                        theme.main_text()
                    } else {
                        theme.disabled_text()
                    },
                    12.0,
                ))
                .with_child(
                    // The folder name leads and takes the room it needs
                    // (two thirds of the row at most); the branch gets the rest.
                    Expanded::new(
                        2.0,
                        Text::new(name.clone(), ui, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(detail, ui, crate::theme::type_scale::body())
                            .with_color(theme.disabled_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                );
            if let Some(status) = row_status.as_ref().filter(|status| status.is_repo) {
                if let Some((number, _)) = &status.pull_request {
                    // The pull request's checks colour its number.
                    let color = match status.checks {
                        Some(crate::workspace::creation_repos::PrChecks::Failing) => theme.ui_red(),
                        Some(crate::workspace::creation_repos::PrChecks::Passing) => {
                            theme.ui_green()
                        }
                        Some(crate::workspace::creation_repos::PrChecks::Running) => {
                            theme.ui_yellow()
                        }
                        None => theme.sub_text(),
                    };
                    line = line.with_child(
                        Text::new(format!("#{number}"), ui, crate::theme::type_scale::small())
                            .with_color(color)
                            .soft_wrap(false)
                            .finish(),
                    );
                }
                if status.changed_files > 0 {
                    line = line.with_child(
                        Flex::row()
                            .with_spacing(5.0)
                            .with_child(
                                Text::new(
                                    format!("+{}", status.added),
                                    ui,
                                    crate::theme::type_scale::small(),
                                )
                                .with_color(theme.ui_green())
                                .finish(),
                            )
                            .with_child(
                                Text::new(
                                    format!("−{}", status.deleted),
                                    ui,
                                    crate::theme::type_scale::small(),
                                )
                                .with_color(theme.ui_red())
                                .finish(),
                            )
                            .finish(),
                    );
                }
            }
            Container::new(line.finish())
                .with_background_color(if hovered {
                    theme.sidebar_row_hover()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_padding_left(12.0)
                .with_padding_right(10.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(
            id,
            WorkspaceAction::ToggleCreationRepository {
                key: toggle_key.clone(),
            },
        );
    })
    .finish();

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(row);
    if expanded {
        let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if git_actions {
            body = body.with_child(repository_git_row(cx, index, root, status.as_ref()));
        }
        match extras {
            RepoSectionExtras::Creation { base_label } => {
                // The branch this repository's worktree will start from.
                if status.as_ref().is_none_or(|status| status.is_repo) {
                    body = body.with_child(env_row(
                        &cx.row,
                        // One section is unfolded at a time: the base menu
                        // anchors to this one key.
                        "env_member_base",
                        AppIcon::GitBranch,
                        &crate::i18n::translate_fmt("workspace.project_prompt.starts-from", "Starts from {base}", &[("base", base_label.as_str())]),
                        None,
                        EnvironmentTrailing::None,
                        true,
                        Some(WorkspaceAction::CreationRepository(
                            crate::workspace::action::CreationRepoAction::ChooseBase {
                                key: key.clone(),
                            },
                        )),
                    ));
                }
                body = body.with_child(env_row(
                    &cx.row,
                    &format!("{prefix}_repository_{index}_remove"),
                    AppIcon::XClose,
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.remove-from-this-list", "Remove from this list")),
                    None,
                    EnvironmentTrailing::None,
                    false,
                    Some(WorkspaceAction::CreationRepository(
                        crate::workspace::action::CreationRepoAction::Unpin { key: key.clone() },
                    )),
                ));
            }
            RepoSectionExtras::Workspace => {
                if status.as_ref().is_some_and(|status| status.is_repo) {
                    body = body.with_child(env_row(
                        &cx.row,
                        &format!("{prefix}_repository_{index}_changes"),
                        AppIcon::GitCompare,
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.show-changes", "Show changes")),
                        None,
                        EnvironmentTrailing::Icon(AppIcon::ChevronRight),
                        false,
                        Some(WorkspaceAction::CreationRepository(
                            crate::workspace::action::CreationRepoAction::SelectChanges {
                                root: Some(root.to_path_buf()),
                            },
                        )),
                    ));
                }
                if let Some(status) = status.as_ref() {
                    if let Some((number, url)) = &status.pull_request {
                        body = body.with_child(env_row(
                            &cx.row,
                            &format!("{prefix}_repository_{index}_pr"),
                            AppIcon::PullRequest,
                            &crate::i18n::translate_fmt("workspace.project_prompt.open-pull-request-number", "Open pull request #{number}", &[("number", &number.to_string())]),
                            status.checks.map(|checks| checks.label().to_string()),
                            EnvironmentTrailing::Icon(AppIcon::ExternalLink),
                            false,
                            Some(WorkspaceAction::OpenExternalUrl { url: url.clone() }),
                        ));
                    }
                }
                body = body.with_child(env_row(
                    &cx.row,
                    &format!("{prefix}_repository_{index}_finder"),
                    AppIcon::FileManager,
                    crate::workspace::project_context::finder_label(),
                    None,
                    EnvironmentTrailing::Icon(AppIcon::ExternalLink),
                    false,
                    Some(WorkspaceAction::OpenProjectInFinder {
                        root: root.to_path_buf(),
                    }),
                ));
                if cx.members_editable {
                    let path = root.to_string_lossy().into_owned();
                    for (key, icon, label, delta) in [
                        ("up", AppIcon::ArrowUp, crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.move-up", "Move up")), -1isize),
                        ("down", AppIcon::ArrowDown, crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.move-down", "Move down")), 1isize),
                    ] {
                        body = body.with_child(env_row(
                            &cx.row,
                            &format!("{prefix}_repository_{index}_{key}"),
                            icon,
                            label,
                            None,
                            EnvironmentTrailing::None,
                            false,
                            Some(WorkspaceAction::CreationRepository(
                                crate::workspace::action::CreationRepoAction::MoveWorkspaceMember {
                                    path: path.clone(),
                                    delta,
                                },
                            )),
                        ));
                    }
                    body = body.with_child(env_row(
                        &cx.row,
                        &format!("{prefix}_repository_{index}_remove"),
                        AppIcon::XClose,
                        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.remove-from-project", "Remove from project")),
                        Some(crate::i18n::translate("workspace.project_prompt.also-leaves-future-workspaces", "Also leaves future workspaces")),
                        EnvironmentTrailing::None,
                        false,
                        Some(WorkspaceAction::CreationRepository(
                            crate::workspace::action::CreationRepoAction::RemoveWorkspaceMember {
                                path,
                            },
                        )),
                    ));
                }
            }
        }
        column = column.with_child(
            Container::new(body.finish())
                .with_margin_left(16.0)
                .finish(),
        );
    }
    column.finish()
}

/// The unfolded section's git row, split in two like T3's: the primary
/// half runs the most useful next action (Publish repository when the
/// folder has nowhere to push, Commit, Push & create PR, Pull…), the
/// chevron half opens every action with why each is unavailable.
pub(super) fn repository_git_row(
    cx: &RepoSectionCtx<'_>,
    index: usize,
    root: &std::path::Path,
    status: Option<&crate::workspace::creation_repos::RepoStatus>,
) -> Box<dyn Element> {
    use crate::workspace::creation_repos::{quick_action, QuickKind};
    let theme = cx.row.theme;
    let ui = cx.row.ui_font;
    let id = cx.row.workspace_view_id;
    let prefix = cx.prefix;
    let key = root.to_string_lossy().into_owned();
    let busy = cx
        .busy
        .filter(|(busy_key, _)| *busy_key == key.as_str())
        .map(|(_, op)| op);
    let Some(status) = status else {
        return env_row(
            &cx.row,
            &format!("{prefix}_repository_{index}_loading"),
            AppIcon::RefreshCw,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.reading-git-status", "Reading git status…")),
            None,
            EnvironmentTrailing::None,
            false,
            None,
        );
    };
    let quick = quick_action(status);
    let (label, icon, disabled) = match busy {
        Some(op) => (op.progress_label().to_string(), AppIcon::RefreshCw, true),
        None => (
            quick.label.clone(),
            match &quick.kind {
                QuickKind::Publish => AppIcon::ArrowUp,
                QuickKind::Run(op) => match op {
                    crate::workspace::creation_repos::RepoGitOp::InitGit => AppIcon::GitBranch,
                    crate::workspace::creation_repos::RepoGitOp::Pull => AppIcon::Download,
                    crate::workspace::creation_repos::RepoGitOp::Commit => AppIcon::Check,
                    crate::workspace::creation_repos::RepoGitOp::ViewPr
                    | crate::workspace::creation_repos::RepoGitOp::CreatePr => AppIcon::PullRequest,
                    _ => AppIcon::GitHub,
                },
                QuickKind::Hint => AppIcon::GitHub,
            },
            quick.disabled,
        ),
    };
    let dispatch = if busy.is_some() {
        None
    } else {
        crate::workspace::action_creation_repos::quick_action_dispatch(root, &quick.kind)
    };
    let hint = if busy.is_some() {
        None
    } else {
        quick.hint.clone()
    };
    let primary_has_action = dispatch.is_some();
    let primary = Hoverable::new(
        mouse_state(
            cx.row.mouse_states,
            format!("{prefix}_repository_{index}_quick"),
        ),
        move |state| {
            let hovered = state.is_hovered() && primary_has_action;
            let mut text = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Start);
            text = text.with_child(
                Text::new(label.clone(), ui, crate::theme::type_scale::body())
                    .with_color(if disabled {
                        theme.disabled_text()
                    } else {
                        theme.main_text()
                    })
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
            if let Some(hint) = &hint {
                text = text.with_child(
                    Text::new(hint.clone(), ui, crate::theme::type_scale::small())
                        .with_color(theme.disabled_text())
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                );
            }
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(10.0)
                    .with_child(render_icon(
                        icon,
                        if hovered {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        },
                        15.0,
                    ))
                    .with_child(Expanded::new(1.0, text.finish()).finish())
                    .finish(),
            )
            .with_background_color(if hovered {
                theme.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(10.0)
            .with_padding_right(8.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish()
        },
    )
    .with_cursor(if primary_has_action {
        Cursor::PointingHand
    } else {
        Cursor::Arrow
    })
    .on_click(move |event_ctx, _app, _pos| {
        if let Some(action) = dispatch.clone() {
            event_ctx.dispatch_typed_action_for(id, action);
        }
    })
    .finish();

    let menu_open = busy.is_none() && status.is_repo;
    let menu_key = key.clone();
    let chevron = Hoverable::new(
        mouse_state(
            cx.row.mouse_states,
            format!("{prefix}_repository_{index}_menu"),
        ),
        move |state| {
            Container::new(render_icon(
                AppIcon::ChevronDown,
                if state.is_hovered() && menu_open {
                    theme.main_text()
                } else {
                    theme.disabled_text()
                },
                12.0,
            ))
            .with_background_color(if state.is_hovered() && menu_open {
                theme.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(11.0)
            .with_padding_bottom(11.0)
            .finish()
        },
    )
    .with_cursor(if menu_open {
        Cursor::PointingHand
    } else {
        Cursor::Arrow
    })
    .on_click(move |event_ctx, _app, _pos| {
        if menu_open {
            event_ctx.dispatch_typed_action_for(
                id,
                WorkspaceAction::CreationRepository(
                    crate::workspace::action::CreationRepoAction::OpenMenu {
                        key: menu_key.clone(),
                    },
                ),
            );
        }
    })
    .finish();

    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(Expanded::new(1.0, primary).finish());
    if status.is_repo {
        row = row
            .with_child(
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(theme.outline())
                        .finish(),
                )
                .with_width(1.0)
                .with_height(18.0)
                .finish(),
            )
            .with_child(chevron);
    }
    // The menu anchors under the whole split row.
    SavePosition::new(row.finish(), cx.anchor).finish()
}

/// The Environment overlay card on the creation (prompt) screen, in
/// The card's shape: Worktree + branch, Push, project script, local
/// servers, repository, editor/finder, and a Commit section. Rows that
/// open the prompt menus reuse them, so Local/Worktree and branch
/// choices made here are the same choices the composer chips make.
pub(super) fn creation_environment_card(props: &ProjectPromptProps<'_>) -> Box<dyn Element> {
    let theme = props.theme;
    let root = props.project_root.clone();
    let branch_label = props
        .current_branch
        .clone()
        .unwrap_or_else(|| "no branch".to_string());

    let mut card = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(environment_row(
            props,
            "env_device",
            AppIcon::Monitor,
            &props.device_label,
            None,
            EnvironmentTrailing::None,
            true,
            Some(WorkspaceAction::OpenEnvironmentPromptMenu {
                menu: PromptMenu::Device,
            }),
        ))
        .with_child(environment_row(
            props,
            "env_open_in",
            AppIcon::FileManager,
            crate::workspace::project_context::finder_label(),
            None,
            EnvironmentTrailing::None,
            true,
            Some(WorkspaceAction::OpenEnvironmentPromptMenu {
                menu: PromptMenu::CreationOpenIn,
            }),
        ))
        .with_child(environment_row(
            props,
            "env_add_script",
            AppIcon::Plus,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.add-project-script", "Add project script")),
            None,
            EnvironmentTrailing::None,
            false,
            Some(WorkspaceAction::ReviewSetup { root: root.clone() }),
        ))
        .with_child(environment_separator(props))
        .with_child(environment_row(
            props,
            "env_branch",
            AppIcon::GitBranch,
            &branch_label,
            None,
            EnvironmentTrailing::None,
            true,
            Some(WorkspaceAction::OpenEnvironmentPromptMenu {
                menu: PromptMenu::Branch,
            }),
        ))
        .with_child(environment_row(
            props,
            "env_git_actions",
            AppIcon::GitHub,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.commit-push-pr", "Commit, push & PR")),
            None,
            EnvironmentTrailing::None,
            true,
            Some(WorkspaceAction::OpenEnvironmentPromptMenu {
                menu: PromptMenu::CreationGitActions,
            }),
        ));
    if let Some((added, deleted)) = props.changes {
        card = card.with_child(environment_row(
            props,
            "env_changes",
            AppIcon::GitCompare,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.changes", "Changes")),
            // Uncommitted line counts, with the branch they sit beside
            // and how far this checkout is from it.
            props
                .changes_base
                .as_ref()
                .map(|base| match props.ahead_behind {
                    Some((ahead, behind)) if ahead > 0 || behind > 0 => {
                        format!("vs {base} · {ahead} ahead, {behind} behind")
                    }
                    _ => format!("vs {base}"),
                }),
            EnvironmentTrailing::Diff(added, deleted),
            false,
            None,
        ));
    }
    card = card.with_child(environment_separator(props)).with_child(
        super::super::local_servers::render(
            &EnvRowCtx {
                theme,
                ui_font: props.ui_font,
                workspace_view_id: props.workspace_view_id,
                mouse_states: props.mouse_states,
            },
            "env",
            &props.local_servers,
            props.servers_collapsed,
            false,
        ),
    );

    // Other repositories, T3-style: only for a project that holds more
    // than one repository (a multi-repo anchor, or a folder of members).
    // Picked repositories get a section each; the rest stay in the
    // "Other repositories…" dropdown. A plain folder offers Initialize Git.
    let repositories = crate::workspace::task_folder::creation_repositories(&root);
    if repositories.is_empty() {
        if !crate::workspace::project_naming::worktree_available(&root)
            && !crate::console::dir_context::is_git_repo(&root)
        {
            card = card
                .with_child(environment_separator(props))
                .with_child(environment_row(
                    props,
                    "env_repository",
                    AppIcon::GitBranch,
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.initialize-git", "Initialize Git")),
                    None,
                    EnvironmentTrailing::None,
                    false,
                    Some(WorkspaceAction::InitCreationRepository { root: root.clone() }),
                ));
        }
    } else if crate::workspace::task_folder::is_task_folder_project(&root, &repositories) {
        card = card.with_child(environment_separator(props));
        let pinned: Vec<(usize, &crate::settings::project_members::ProjectMember)> = props
            .pinned_repositories
            .iter()
            .filter_map(|key| {
                repositories
                    .iter()
                    .enumerate()
                    .find(|(_, member)| &member.source_path == key)
            })
            .collect();
        let shown = if props.repos_show_all {
            pinned.len()
        } else {
            pinned.len().min(REPOSITORY_SECTIONS_VISIBLE)
        };
        let section_cx = RepoSectionCtx {
            row: EnvRowCtx {
                theme: props.theme,
                ui_font: props.ui_font,
                workspace_view_id: props.workspace_view_id,
                mouse_states: props.mouse_states,
            },
            expanded: props.expanded_repository,
            statuses: props.repo_status,
            busy: props.repo_busy,
            prefix: "env",
            anchor: CREATION_REPO_ANCHOR,
            members_editable: false,
        };
        for (index, member) in pinned.iter().take(shown) {
            // A base chosen here wins over the project's default for the
            // member, which wins over the repository's default branch.
            let base_label = props
                .member_bases
                .get(&member.source_path)
                .cloned()
                .or_else(|| {
                    member
                        .base_branch
                        .clone()
                        .filter(|base| !base.trim().is_empty())
                })
.map(|b| b.to_string()).unwrap_or_else(|| crate::i18n::translate("workspace.project_prompt.the-default-branch", "the default branch"));
            card = card.with_child(repository_section(
                &section_cx,
                *index,
                &member.name(),
                std::path::Path::new(&member.source_path),
                CREATION_REPO_GIT_ACTIONS,
                RepoSectionExtras::Creation { base_label },
            ));
        }
        if pinned.len() > REPOSITORY_SECTIONS_VISIBLE {
            let label = if props.repos_show_all {
                crate::i18n::translate("workspace.project_prompt.show-fewer", "Show fewer")
            } else {
                crate::i18n::translate_fmt("workspace.project_prompt.show-more", "Show {count} more", &[("count", &(pinned.len() - shown).to_string())])
            };
            card = card.with_child(environment_row(
                props,
                "env_repositories_more",
                AppIcon::Ellipsis,
                &label,
                None,
                EnvironmentTrailing::None,
                false,
                Some(WorkspaceAction::CreationRepository(
                    crate::workspace::action::CreationRepoAction::ToggleShowAll,
                )),
            ));
        }
        card = card.with_child(environment_row(
            props,
            "env_other_repositories",
            AppIcon::Plus,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.other-repositories", "Other repositories…")),
            None,
            EnvironmentTrailing::None,
            true,
            Some(WorkspaceAction::OpenEnvironmentPromptMenu {
                menu: PromptMenu::CreationOtherRepositories,
            }),
        ));
    }

    crate::workspace::environment_card::card(theme, card.finish(), None, props.servers_scroll)
}
