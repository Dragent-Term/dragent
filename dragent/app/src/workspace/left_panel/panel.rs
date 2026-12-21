//! The left-panel body rendering (moved from `left_panel`).

use super::render::{
    render_launch_profiles, render_setup_card, render_status_lane_header, with_opacity,
};
use super::*;

pub fn render_left_panel(props: LeftPanelProps<'_>, app: &AppContext) -> Box<dyn Element> {
    use warpui::SingletonEntity;
    let machines = crate::settings::machines_store::MachinesStore::handle(app);
    let ui = props.ui_font;
    let theme = props.theme;
    let workspace_id = props.workspace_view_id;
    let search = props.search.to_lowercase();
    // Use the live resizable width. Feeding the previous frame's measured row
    // width back into this constraint locked the content to its old size after
    // expanding or collapsing the panel.
    let panel_width = props.panel_width.max(1.0);

    let filtered: Vec<&TabData> = props
        .tabs
        .iter()
        .filter(|t| tab_matches_search(t, &search))
        .filter(|t| crate::workspace::machine_sidebar::keeps_tab(&props.machine_filter, t))
        .collect();
    let filtered_projects: Vec<&ProjectData> = props
        .projects
        .iter()
        .filter(|project| {
            crate::workspace::machine_sidebar::keeps_project(&props.machine_filter, &project.key)
        })
        .filter(|project| {
            search.is_empty()
                || super::super::panel_tabs::contains_lowercased(&project.label, &search)
                || super::super::panel_tabs::contains_lowercased(&project.key, &search)
        })
        .collect();

    let projects_header = render_projects_header(
        ui,
        theme,
        workspace_id,
        props.projects_collapsed,
        props.projects_search_expanded,
        props.sort_active,
        props.search_editor,
        props.sidebar_mouse_states,
    );

    // Where a dragged project heading would land: above its target when
    // moving up, below it when moving down.
    let landing = props.project_drag_preview.and_then(|preview| {
        let at = |key: &str| props.projects.iter().position(|project| project.key == key);
        Some((
            preview.target.clone(),
            at(&preview.source)? < at(&preview.target)?,
        ))
    });
    let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    // Pinned workspaces live here, above the project lists, and nowhere
    // else (single residence). The section is omitted entirely when empty.
    // Pin order is the person's order: activity never re-sorts it.
    let pinned_tabs: Vec<&TabData> = props
        .pinned_workspace_roots
        .iter()
        .filter_map(|root| {
            filtered.iter().copied().find(|tab| {
                tab.cwd == *root
                    || tab
                        .git_root
                        .as_ref()
                        .is_some_and(|git| git.to_string_lossy() == *root)
            })
        })
        .collect();
    let pinned_section_present = !pinned_tabs.is_empty();
    if pinned_section_present {
        list = list.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(AppIcon::PinFilled, theme.accent, 11.0))
                    .with_child(
                        Text::new("Pinned".to_string(), ui, crate::theme::type_scale::small())
                            .with_color(theme.sub_text())
                            .with_style(
                                warpui::fonts::Properties::default()
                                    .weight(warpui::fonts::Weight::Medium),
                            )
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(4.0)
            .finish(),
        );
        for tab in &pinned_tabs {
            let tab_id = tab.id;
            let is_active = Some(tab.id) == props.active_tab_id;
            let is_renaming =
                matches!(props.sidebar_focus, SidebarFocus::Rename(id) if id == tab_id);
            let menu_open = props.menu_tab_id == Some(tab_id);
            let accent = tab_accent_color(tab, is_active, theme.accent);
            // A pinned workspace on an offline machine dims like its project.
            let dim_theme;
            let row_theme = if crate::workspace::machine_sidebar::project_offline(app, &tab.cwd) {
                dim_theme = crate::workspace::machine_sidebar::dimmed_theme(theme);
                &dim_theme
            } else {
                theme
            };
            let row = ConstrainedBox::new(render_tab_row(
                ui,
                row_theme,
                workspace_id,
                tab,
                is_active,
                is_renaming,
                menu_open,
                accent,
                props.view_mode,
                props.rename_editor,
                tab_mouse(props.tab_mouse_states, tab_id),
                tab_drag(props.tab_drag_states, tab_id),
                props.drag_target_state.clone(),
                props.sidebar_mouse_states,
                0,
            ))
            .with_width(panel_width)
            .finish();
            list = list.with_child(row);
        }
        list = list.with_child(
            Container::new(Empty::new().finish())
                .with_padding_bottom(8.0)
                .finish(),
        );
    }
    if !props.projects_collapsed {
        if filtered.is_empty() && filtered_projects.is_empty() {
            list = list.with_child(
                Container::new(Box::new(
                    Text::new(
                        "No sessions".to_string(),
                        ui,
                        crate::theme::text_size(FONT_EMPTY),
                    )
                    .with_color(theme.sub_text()),
                ))
                .with_padding_left(14.0)
                .with_padding_right(14.0)
                .with_padding_top(18.0)
                .with_padding_bottom(18.0)
                .finish(),
            );
        } else {
            let mut groups: Vec<(Option<&str>, Option<&str>, Vec<&TabData>)> = Vec::new();
            for project in filtered_projects {
                groups.push((
                    Some(project.key.as_str()),
                    Some(project.label.as_str()),
                    Vec::new(),
                ));
            }
            for tab in filtered {
                // Pinned workspaces show only in the Pinned section.
                if tab_is_pinned(tab, props.pinned_workspace_roots) {
                    continue;
                }
                let key = tab.project_key.as_deref();
                if let Some((_, _, tabs)) = groups.iter_mut().find(|(group, _, _)| *group == key) {
                    tabs.push(tab);
                } else {
                    groups.push((key, tab.project_label.as_deref(), vec![tab]));
                }
            }
            for (project_key, project_label, mut tabs) in groups {
                // Offline machine: this project's rows dim, still clickable.
                let dim_theme;
                let row_theme = if project_key
                    .is_some_and(|key| crate::workspace::machine_sidebar::project_offline(app, key))
                {
                    dim_theme = crate::workspace::machine_sidebar::dimmed_theme(theme);
                    &dim_theme
                } else {
                    theme
                };
                let mut project_column =
                    Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
                // Tabs sort within their project; the project order
                // itself never changes.
                sort_group_tabs(
                    &mut tabs,
                    props.sort_mode,
                    props.working_on_top,
                    props.sidebar_times,
                );
                // Searching temporarily reveals matching children without losing
                // the user's stored collapse preference.
                let is_collapsed = project_group_is_collapsed(
                    project_key,
                    &search,
                    props.collapsed_project_groups,
                );
                if let Some(project_label) = project_label {
                    let machine = project_key
                        .and_then(|key| crate::remote_fs::resolve(std::path::Path::new(key)))
                        .map(|remote| {
                            let store = machines.as_ref(app);
                            (
                                store
                                    .machine(&remote.machine_id)
                                    .map(|m| m.name())
                                    .unwrap_or_else(|| "Remote machine".into()),
                                store.status(&remote.machine_id),
                            )
                        });
                    let project_data = project_key
                        .and_then(|key| props.projects.iter().find(|project| project.key == key));
                    let header = render_project_group_header(
                        workspace_id,
                        ui,
                        theme,
                        project_key.unwrap_or(project_label),
                        project_label,
                        tabs.len(),
                        is_collapsed,
                        props.sidebar_mouse_states,
                        machine,
                        project_key.map(|key| project_drag(props.project_drag_states, key)),
                        project_data.and_then(|project| project.icon.clone()),
                        project_data.is_some_and(|project| project.pinned),
                        project_data.is_some_and(|project| project.dev_running),
                    );
                    project_column = project_column.with_child(match project_key {
                        Some(key) => DropTarget::new(
                            header,
                            super::super::panel_nav::SidebarGroupDropTarget {
                                project_key: key.to_string(),
                                group: None,
                            },
                        )
                        .finish(),
                        None => header,
                    });
                }
                if is_collapsed {
                    list = list.with_children(project_section(
                        project_column.finish(),
                        project_key,
                        landing.as_ref(),
                        theme,
                    ));
                    continue;
                }
                // The project's blocks — coordination groups, the
                // ungrouped workspaces and its named folders — hang
                // together in one order the person can drag among (pinned
                // coordination groups float first, as before). Default:
                // coordination groups, ungrouped, then folders.
                let in_coordination: std::collections::HashSet<usize> = props
                    .coordination
                    .iter()
                    .filter(|group| group.project_key.as_deref() == project_key)
                    .flat_map(|group| group.members.iter().map(|member| member.tab_id))
                    .collect();
                let project_groups: Vec<super::super::panel_coordination::SidebarCoordination> =
                    order_coordination_groups(
                        props
                            .coordination
                            .iter()
                            .filter(|group| group.project_key.as_deref() == project_key)
                            .cloned()
                            .collect(),
                        props.pinned_coordination,
                        props.coordination_order,
                    );
                let named_groups = project_key
                    .and_then(|key| props.projects.iter().find(|project| project.key == key))
                    .map(|project| project.groups.as_slice())
                    .unwrap_or(&[]);
                let coord_tabs = tabs.clone();
                tabs.retain(|tab| !in_coordination.contains(&tab.id));

                enum ProjBlock<'x> {
                    Coord(&'x super::super::panel_coordination::SidebarCoordination),
                    Ungrouped,
                    Folder(&'x str),
                }
                fn block_id(block: &ProjBlock<'_>) -> String {
                    match block {
                        ProjBlock::Coord(group) => format!("coord:{}", group.team_id),
                        ProjBlock::Ungrouped => "ungrouped".to_string(),
                        ProjBlock::Folder(name) => format!("folder:{name}"),
                    }
                }
                let mut blocks: Vec<ProjBlock<'_>> = project_groups
                    .iter()
                    .map(ProjBlock::Coord)
                    .chain(std::iter::once(ProjBlock::Ungrouped))
                    .chain(
                        named_groups
                            .iter()
                            .map(|name| ProjBlock::Folder(name.as_str())),
                    )
                    .collect();
                if let Some(saved) = project_key.and_then(|key| props.project_child_order.get(key))
                {
                    blocks.sort_by_key(|block| {
                        let pinned_rank = match block {
                            ProjBlock::Coord(group)
                                if props
                                    .pinned_coordination
                                    .iter()
                                    .any(|pinned| pinned == &group.team_id) =>
                            {
                                0
                            }
                            _ => 1,
                        };
                        let id = block_id(block);
                        (
                            pinned_rank,
                            saved
                                .iter()
                                .position(|known| known == &id)
                                .unwrap_or(usize::MAX),
                        )
                    });
                }
                for block in &blocks {
                    match block {
                        ProjBlock::Coord(group) => {
                            // Members keep plan order unless the person dragged
                            // them into their own order within the group.
                            let mut group = (*group).clone();
                            if let Some(order) = props.coordination_member_order.get(&group.team_id)
                            {
                                group.members.sort_by_key(|member| {
                                    order
                                        .iter()
                                        .position(|tab_id| *tab_id == member.tab_id)
                                        .unwrap_or(usize::MAX)
                                });
                            }
                            let members: Vec<&TabData> = coord_tabs
                                .iter()
                                .copied()
                                .filter(|tab| {
                                    group.members.iter().any(|member| member.tab_id == tab.id)
                                })
                                .collect();
                            if members.is_empty() {
                                continue;
                            }
                            project_column = project_column.with_child(
                                super::super::panel_coordination::render_group(
                                    &group,
                                    &super::super::panel_coordination::CoordinationRender {
                                        ui_font: ui,
                                        theme: row_theme,
                                        workspace_id,
                                        tabs: &members,
                                        active_tab_id: props.active_tab_id,
                                        menu_tab_id: props.menu_tab_id,
                                        collapsed: search.is_empty()
                                            && props
                                                .collapsed_coordination
                                                .contains(&group.team_id),
                                        pinned: props
                                            .pinned_coordination
                                            .iter()
                                            .any(|pinned| pinned == &group.team_id),
                                        drag_state: Some(project_drag(
                                            props.coordination_drag_states,
                                            &group.team_id,
                                        )),
                                        panel_width,
                                        tab_mouse_states: props.tab_mouse_states,
                                        tab_drag_states: props.tab_drag_states,
                                        sidebar_mouse_states: props.sidebar_mouse_states,
                                    },
                                ),
                            );
                        }
                        ProjBlock::Ungrouped | ProjBlock::Folder(_) => {
                            let bucket: Option<&str> = match block {
                                ProjBlock::Folder(name) => Some(name),
                                _ => None,
                            };
                            // Hidden folders (and their workspaces) do
                            // not render; unhide from the project menu.
                            let bucket_hidden =
                                bucket.is_some_and(|name| {
                                    project_key.is_some_and(|key| {
                                        props.projects.iter().find(|p| p.key == key).is_some_and(
                                            |p| p.hidden_groups.iter().any(|h| h == name),
                                        )
                                    })
                                });
                            if bucket_hidden {
                                continue;
                            }
                            let bucket_collapsed = bucket.is_some_and(|name| {
                                search.is_empty()
                                    && project_key.is_some_and(|key| {
                                        props
                                            .collapsed_workspace_groups
                                            .contains(&(key.to_string(), name.to_string()))
                                    })
                            });
                            let mut bucket_column = Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
                            if let Some(name) = bucket {
                                if let Some(project_key) = project_key {
                                    let header =
                                        super::super::panel_nav::render_workspace_group_header(
                                            workspace_id,
                                            ui,
                                            theme,
                                            project_key,
                                            name,
                                            bucket_collapsed,
                                            props.sidebar_mouse_states,
                                            Some(project_drag(
                                                props.workspace_group_drag_states,
                                                &format!("{project_key}:{name}"),
                                            )),
                                            props
                                                .projects
                                                .iter()
                                                .find(|p| p.key == project_key)
                                                .and_then(|p| p.group_colors.get(name))
                                                .and_then(|c| {
                                                    crate::settings::agent_accounts::accent_color(
                                                        theme, c,
                                                    )
                                                }),
                                            (props.renaming_group.is_some_and(|(r, g)| {
                                                r == project_key && g == name
                                            }))
                                            .then_some(props.rename_editor),
                                        );
                                    bucket_column = bucket_column.with_child(
                                        DropTarget::new(
                                            header,
                                            super::super::panel_nav::SidebarGroupDropTarget {
                                                project_key: project_key.to_string(),
                                                group: Some(name.to_string()),
                                            },
                                        )
                                        .finish(),
                                    );
                                }
                            }
                            let bucket_tabs = preview_bucket_tabs(
                                &tabs,
                                named_groups,
                                bucket,
                                bucket_collapsed,
                                project_key,
                                props.drag_preview,
                            );
                            // Status lanes (Settings → General → Sidebar) split the
                            // loose workspaces only; folders are the person's own
                            // grouping. While a row is dragged the list stays flat.
                            let lanes: Vec<(
                                Option<super::super::sidebar_order::StatusLane>,
                                Vec<&TabData>,
                            )> = match (props.status_lanes, bucket, project_key, props.drag_preview)
                            {
                                (Some(options), None, Some(_), None) => {
                                    super::super::sidebar_order::split_into_lanes(
                                        &bucket_tabs,
                                        options,
                                    )
                                    .into_iter()
                                    .map(|(lane, rows)| (Some(lane), rows))
                                    .collect()
                                }
                                _ => vec![(None, bucket_tabs)],
                            };
                            for (lane, lane_tabs) in lanes {
                                let mut lane_folded = false;
                                if let (Some(lane), Some(key), Some(options)) =
                                    (lane, project_key, props.status_lanes)
                                {
                                    let toggled =
                                        props.toggled_lanes.contains(&(key.to_string(), lane));
                                    lane_folded = search.is_empty()
                                        && (options.folded_by_default(lane) != toggled);
                                    bucket_column =
                                        bucket_column.with_child(render_status_lane_header(
                                            ui,
                                            theme,
                                            key,
                                            lane,
                                            lane_tabs.len(),
                                            lane_folded,
                                            props.sidebar_mouse_states,
                                        ));
                                }
                                if lane_folded {
                                    continue;
                                }
                                for tab in lane_tabs {
                                    let tab_id = tab.id;
                                    let is_active = Some(tab.id) == props.active_tab_id;
                                    let is_renaming = matches!(props.sidebar_focus, SidebarFocus::Rename(id) if id == tab_id);
                                    let menu_open = props.menu_tab_id == Some(tab_id);
                                    let accent = tab_accent_color(tab, is_active, theme.accent);
                                    let mouse_state = tab_mouse(props.tab_mouse_states, tab_id);
                                    let drag_state = tab_drag(props.tab_drag_states, tab_id);

                                    let row = ConstrainedBox::new(render_tab_row(
                                        ui,
                                        row_theme,
                                        workspace_id,
                                        tab,
                                        is_active,
                                        is_renaming,
                                        menu_open,
                                        accent,
                                        props.view_mode,
                                        props.rename_editor,
                                        mouse_state,
                                        drag_state,
                                        props.drag_target_state.clone(),
                                        props.sidebar_mouse_states,
                                        // Ungrouped project workspaces sit on the
                                        // same line as the group/folder headings
                                        // (depth 0); only folder members step in.
                                        // Lane members sit a level below their lane
                                        // heading, which is itself a level in.
                                        if lane.is_some() {
                                            2
                                        } else {
                                            usize::from(bucket.is_some())
                                        },
                                    ))
                                    .with_width(panel_width)
                                    .finish();
                                    bucket_column = bucket_column.with_child(match project_key {
                                        Some(key) => DropTarget::new(
                                            row,
                                            super::super::panel_nav::SidebarTabDropTarget {
                                                project_key: key.to_string(),
                                                tab_id,
                                                group: bucket.map(str::to_string),
                                            },
                                        )
                                        .finish(),
                                        None => row,
                                    });
                                }
                            }
                            // Leave a destination below the last row, including when the
                            // folder is empty. The whole folder section accepts drops.
                            let section = Container::new(bucket_column.finish())
                                .with_padding_bottom(if bucket.is_some() { 12.0 } else { 0.0 })
                                .finish();
                            project_column =
                                project_column.with_child(match (bucket, project_key) {
                                    (Some(name), Some(project_key)) => DropTarget::new(
                                        section,
                                        super::super::panel_nav::SidebarGroupDropTarget {
                                            project_key: project_key.to_string(),
                                            group: Some(name.to_string()),
                                        },
                                    )
                                    .finish(),
                                    (None, Some(project_key)) => DropTarget::new(
                                        section,
                                        super::super::panel_nav::SidebarGroupDropTarget {
                                            project_key: project_key.to_string(),
                                            group: None,
                                        },
                                    )
                                    .finish(),
                                    _ => section,
                                });
                        }
                    }
                }
                list = list.with_children(project_section(
                    project_column.finish(),
                    project_key,
                    landing.as_ref(),
                    theme,
                ));
            }
        }
    }

    if !props.hidden_projects.is_empty() {
        let hidden_count = props.hidden_projects.len();
        let hidden_collapsed = props.hidden_projects_collapsed;
        let hidden_header = Hoverable::new(
            sidebar_mouse(props.sidebar_mouse_states, "hidden-projects-header"),
            move |state| {
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(7.0)
                        .with_child(render_icon(
                            if hidden_collapsed {
                                AppIcon::ChevronRight
                            } else {
                                AppIcon::ChevronDown
                            },
                            theme.disabled_text(),
                            11.0,
                        ))
                        .with_child(
                            Text::new(
                                format!("Hidden projects ({hidden_count})"),
                                ui,
                                crate::theme::type_scale::body(),
                            )
                            .with_color(theme.sub_text())
                            .finish(),
                        )
                        .finish(),
                )
                .with_background_color(if state.is_hovered() {
                    theme.sidebar_row_hover()
                } else {
                    ColorU::transparent_black()
                })
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(9.0)
                .with_padding_bottom(9.0)
                .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(|event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(LeftPanelAction::ToggleHiddenProjects);
        })
        .finish();
        list = list.with_child(hidden_header);
        if !hidden_collapsed {
            for project in props.hidden_projects {
                let key = project.key.clone();
                let label = project.label.clone();
                let mouse_key = format!("hidden-project-{key}");
                let row = Hoverable::new(
                    sidebar_mouse(props.sidebar_mouse_states, mouse_key),
                    move |state| {
                        Container::new(
                            Flex::row()
                                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                                .with_spacing(8.0)
                                .with_child(render_icon(AppIcon::Folder, theme.sub_text(), 14.0))
                                .with_child(
                                    Expanded::new(
                                        1.0,
                                        Text::new(
                                            label.clone(),
                                            ui,
                                            crate::theme::type_scale::body(),
                                        )
                                        .with_color(theme.main_text())
                                        .soft_wrap(false)
                                        .with_clip(ClipConfig::ellipsis())
                                        .finish(),
                                    )
                                    .finish(),
                                )
                                .with_child(
                                    Text::new(
                                        "Show".to_string(),
                                        ui,
                                        crate::theme::type_scale::small(),
                                    )
                                    .with_color(theme.sub_text())
                                    .finish(),
                                )
                                .finish(),
                        )
                        .with_background_color(if state.is_hovered() {
                            theme.sidebar_row_hover()
                        } else {
                            ColorU::transparent_black()
                        })
                        .with_padding_left(26.0)
                        .with_padding_right(12.0)
                        .with_padding_top(7.0)
                        .with_padding_bottom(7.0)
                        .finish()
                    },
                )
                .with_cursor(Cursor::PointingHand)
                .on_click(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::ShowProjectInSidebar {
                            root: key.clone().into(),
                        },
                    );
                })
                .finish();
                list = list.with_child(row);
            }
        }
    }

    // A vertical scrollable may measure its content with an unbounded width.
    // Give the rows the actual panel width before their horizontal Expanded
    // children are laid out; otherwise flex cannot calculate the ellipsis
    // budget and debug builds correctly reject the infinite constraint.
    let list = ConstrainedBox::new(list.finish())
        .with_width(panel_width.max(1.0))
        .finish();

    let scroll = ClippedScrollable::vertical(
        props.scroll_state.clone(),
        SavePosition::new(
            Container::new(list)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .finish(),
            LEFT_PANEL_ROWS_POSITION_ID,
        )
        .finish(),
        ScrollbarWidth::Auto,
        // Softer than the text colours they come from: 50% opacity.
        with_opacity(theme.disabled_text(), 0.5).into(),
        with_opacity(theme.main_text(), 0.5).into(),
        theme.surface_2().into(),
    )
    // Overlay the scrollbar on top of the rows so cards span the full panel
    // width instead of stopping short of the scrollbar gutter.
    .with_overlayed_scrollbar()
    .with_square_thumb()
    .finish();

    let nav = render_sidebar_nav(ui, theme, workspace_id, props.sidebar_mouse_states);

    // Same unbounded-width guard as the rows below: the nav and header
    // rows contain Expanded children, which debug builds reject under an
    // infinite max constraint (first frame before the Resizable sizes us).
    let top = ConstrainedBox::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(nav)
            .with_child(projects_header)
            .finish(),
    )
    .with_width(panel_width.max(1.0))
    .finish();

    let mut root_column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(top);
    // The list takes the remaining height so the organisation area stays
    // pinned to the bottom of the sidebar.
    root_column = root_column.with_child(
        Expanded::new(
            1.0,
            if !props.projects_collapsed
                || !props.hidden_projects.is_empty()
                || pinned_section_present
            {
                scroll
            } else {
                Empty::new().finish()
            },
        )
        .finish(),
    );
    // The active workspace's setup script card sits at the bottom of
    // the sidebar (below the scrolling list, always in view): review
    // an untrusted script, run a trusted one, author one from scratch.
    if let Some(card) = props.setup_card {
        root_column = root_column.with_child(render_setup_card(&props, card));
    }
    if !props.launch_profiles.is_empty()
        || !props.project_actions.is_empty()
        || props.dev_script_fallback.is_some()
    {
        root_column = root_column.with_child(render_launch_profiles(&props));
    }
    let root = Container::new(root_column.finish())
        .with_background_color(theme.sidebar_background())
        .with_border(Border::right(1.0).with_border_color(theme.border()))
        .finish();

    EventHandler::new(root)
        .on_left_mouse_down(|event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(LeftPanelAction::Focus);
            DispatchEventResult::StopPropagation
        })
        .finish()
}
