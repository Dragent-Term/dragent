//! Sidebar nav rows, the Projects header, menu items and small helpers.
//! Moved verbatim from `panel_nav`.

#![allow(unused_imports)]

use super::left_panel::{
    sidebar_mouse, tab_drag, LeftPanelAction, ProjectData, SidebarSortMode, TabData, FONT_MENU,
    FONT_MENU_SECTION, MENU_ICON_SIZE, MENU_ICON_SLOT,
};
use super::panel_nav::*;
use super::panel_tabs::render_tab_menu;
use super::sidebar::{tab_color_options, SidebarFocus, SidebarViewMode};
use super::{PaneDropZone, WorkspaceAction};
use crate::icons::{render_icon, AppIcon, ICON_SIZE_SM};
use crate::theme::Theme;
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisAlignment, MainAxisSize,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, PositionedElementAnchor,
    PositionedElementOffsetBounds, SavePosition, ScrollbarWidth, Shrinkable, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::{
    AppContext, Entity, EntityId, TypedActionView, UpdateView, View, ViewContext, ViewHandle,
};
use warpui_core::elements::{
    AcceptedByDropTarget, DispatchEventResult, Draggable, DraggableState, DropTargetData,
    EventHandler, Hoverable, MouseStateHandle,
};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

/// Top of the panel: New Workspace. The app's screens (Tasks, Code reviews,
/// Automations, Agent Coordination) live in the app rail beside the panel;
/// the workspaces are the list below.
pub(crate) fn render_sidebar_nav(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let nav = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0)
        .with_child(sidebar_nav_row(
            ui_font,
            theme,
            workspace_id,
            sidebar_mouse(sidebar_mouse_states, "nav-new"),
            AppIcon::Plus,
            "New Workspace",
            true,
            true,
            // Always shows the hover fill, so it reads as the panel's main action.
            true,
            Some(SidebarNavClick::Workspace(
                WorkspaceAction::ToggleNewTabPickerFromSidebar,
            )),
        ));
    Container::new(nav.finish())
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(8.0)
        .with_padding_bottom(6.0)
        .finish()
}

/// The red count pill for things needing attention (shared with the rail).
pub(crate) fn count_badge(ui_font: FamilyId, theme: &Theme, count: usize) -> Box<dyn Element> {
    Container::new(
        Text::new(
            count.min(99).to_string(),
            ui_font,
            crate::theme::type_scale::caption(),
        )
        .with_color(theme.on_ui_red())
        .finish(),
    )
    .with_background_color(theme.ui_red())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
    .with_padding_left(6.0)
    .with_padding_right(6.0)
    .with_padding_top(1.0)
    .with_padding_bottom(1.0)
    .finish()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sidebar_nav_row(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    mouse: MouseStateHandle,
    icon: AppIcon,
    label: &'static str,
    highlighted: bool,
    enabled: bool,
    active: bool,
    action: Option<SidebarNavClick>,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let hoverable = Hoverable::new(mouse, move |state| {
        let glyph = render_icon(
            icon,
            if !enabled {
                theme_owned.disabled_text()
            } else if highlighted {
                theme_owned.main_text()
            } else {
                theme_owned.sub_text()
            },
            if highlighted { 13.0 } else { 15.0 },
        );
        // The primary row's glyph sits in an outlined square (no fill, no
        // accent); other rows show the plain glyph.
        let icon_el: Box<dyn Element> = if highlighted {
            Container::new(
                ConstrainedBox::new(Align::new(glyph).finish())
                    .with_width(22.0)
                    .with_height(22.0)
                    .finish(),
            )
            .with_border(Border::all(1.0).with_border_color(theme_owned.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish()
        } else {
            glyph
        };

        let label_el = Expanded::new(
            1.0,
            Text::new(label.to_string(), ui_font, crate::theme::type_scale::body())
                .with_color(if enabled {
                    theme_owned.main_text()
                } else {
                    theme_owned.disabled_text()
                })
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        )
        .finish();

        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(icon_el)
            .with_child(label_el);
        if !enabled {
            row = row.with_child(
                Text::new(
                    "Soon".to_string(),
                    ui_font,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme_owned.disabled_text())
                .finish(),
            );
        }

        Container::new(row.finish())
            .with_background_color(if enabled && (state.is_hovered() || active) {
                theme_owned.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(7.0)
            .with_padding_bottom(7.0)
            .finish()
    });
    if !enabled {
        return hoverable.finish();
    }
    let action = action.expect("enabled sidebar nav rows must carry an action");
    hoverable
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| match action.clone() {
            SidebarNavClick::Workspace(action) => {
                event_ctx.dispatch_typed_action_for(workspace_id, action);
            }
        })
        .finish()
}

#[derive(Clone)]
pub(crate) enum SidebarNavClick {
    Workspace(WorkspaceAction),
}

/// Projects section header: collapse toggle, expanding
/// search, the sort menu, and add-project. Sits between the
/// top nav and the project groups, replacing the old always-visible search
/// bar — the same InputEditor is reused, so existing filter wiring carries
/// over unchanged.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_projects_header(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    collapsed: bool,
    search_expanded: bool,
    sort_active: bool,
    search_editor: &ViewHandle<crate::workspace::InputEditor>,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let collapse = Hoverable::new(
        sidebar_mouse(sidebar_mouse_states, "projects-header"),
        move |state| {
            let background = if state.is_hovered() {
                theme.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            };
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(
                        if collapsed {
                            AppIcon::ChevronRight
                        } else {
                            AppIcon::ChevronDown
                        },
                        theme.disabled_text(),
                        10.0,
                    ))
                    .with_child(
                        Text::new(
                            "Projects".to_string(),
                            ui_font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.sub_text())
                        .with_style(Properties::default().weight(Weight::Medium))
                        .finish(),
                    )
                    .finish(),
            )
            .with_background_color(background)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action(LeftPanelAction::ToggleProjects);
    })
    .finish();

    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0)
        .with_child(collapse)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish());

    let row = row
        .with_child(projects_icon_button(
            ui_font,
            theme,
            workspace_id,
            sidebar_mouse(sidebar_mouse_states, "projects-search"),
            AppIcon::Search,
            search_expanded,
            "Search projects",
            ProjectsHeaderClick::Panel(LeftPanelAction::ToggleProjectsSearch),
        ))
        .with_child(
            SavePosition::new(
                projects_icon_button(
                    ui_font,
                    theme,
                    workspace_id,
                    sidebar_mouse(sidebar_mouse_states, "projects-sort"),
                    AppIcon::Sort,
                    sort_active,
                    "Sort projects and workspaces",
                    ProjectsHeaderClick::Panel(LeftPanelAction::ToggleSortMenu),
                ),
                SORT_MENU_ANCHOR,
            )
            .finish(),
        )
        .with_child(
            SavePosition::new(
                projects_icon_button(
                    ui_font,
                    theme,
                    workspace_id,
                    sidebar_mouse(sidebar_mouse_states, "projects-add"),
                    AppIcon::FolderPlus,
                    false,
                    "Add project",
                    ProjectsHeaderClick::Workspace(WorkspaceAction::ToggleAddProjectMenu),
                ),
                "projects_add_btn",
            )
            .finish(),
        );

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(
            Container::new(row.finish())
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .finish(),
        );
    if search_expanded {
        let editor = search_editor.clone();
        column = column.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(crate::theme::scaled(6.0))
                    .with_child(Expanded::new(1.0, ChildView::new(&editor).finish()).finish())
                    .with_child(
                        Hoverable::new(
                            sidebar_mouse(sidebar_mouse_states, "projects-search-clear"),
                            move |state| {
                                Container::new(render_icon(
                                    AppIcon::XClose,
                                    if state.is_hovered() {
                                        theme.main_text()
                                    } else {
                                        theme.disabled_text()
                                    },
                                    crate::theme::scaled(11.0),
                                ))
                                .with_uniform_padding(crate::theme::scaled(4.0))
                                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                                    crate::theme::scaled(4.0),
                                )))
                                .finish()
                            },
                        )
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |event_ctx, _app, _pos| {
                            event_ctx.dispatch_typed_action(LeftPanelAction::ClearProjectsSearch);
                        })
                        .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(crate::theme::scaled(10.0))
            .with_padding_right(crate::theme::scaled(8.0))
            .with_padding_top(crate::theme::scaled(6.0))
            .with_padding_bottom(crate::theme::scaled(6.0))
            .with_background_color(theme.pane_surface())
            .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
            .finish(),
        );
    }
    Container::new(column.finish())
        .with_border(Border::bottom(1.0).with_border_color(theme.border()))
        .finish()
}

#[derive(Clone)]
pub(crate) enum ProjectsHeaderClick {
    Panel(LeftPanelAction),
    Workspace(WorkspaceAction),
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn projects_icon_button(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    mouse: MouseStateHandle,
    icon: AppIcon,
    active: bool,
    tooltip: &'static str,
    click: ProjectsHeaderClick,
) -> Box<dyn Element> {
    Hoverable::new(mouse, move |state| {
        let color = if active {
            theme.accent
        } else if state.is_hovered() {
            theme.main_text()
        } else {
            theme.disabled_text()
        };
        let button = Container::new(render_icon(icon, color, 13.0))
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish();
        super::ide_chrome::tooltip_below(button, state.is_hovered(), tooltip, theme, ui_font)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| match click.clone() {
        ProjectsHeaderClick::Panel(action) => {
            event_ctx.dispatch_typed_action(action);
        }
        ProjectsHeaderClick::Workspace(action) => {
            event_ctx.dispatch_typed_action_for(workspace_id, action);
        }
    })
    .finish()
}

pub(crate) fn render_color_strip(
    theme: &Theme,
    workspace_id: EntityId,
    tab: &TabData,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let tab_id = tab.id;
    let mut row = Flex::row().with_spacing(6.0);
    for (ci, option) in tab_color_options().iter().enumerate() {
        let color = *option;
        let selected = tab.color == color;
        let size = if color.is_some() { 12.0 } else { 10.0 };
        let bg = color.unwrap_or(theme.surface_3());
        let outline = if selected {
            theme.main_text()
        } else {
            ColorU::transparent_black()
        };
        let swatch_key = format!("swatch_{tab_id}_{ci}");
        let swatch_mouse = sidebar_mouse(sidebar_mouse_states, swatch_key);

        row = row.with_child(
            Hoverable::new(swatch_mouse, move |_| {
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(size)
                        .with_height(size)
                        .finish(),
                )
                .with_background_color(bg)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(size / 2.0)))
                .with_border(Border::all(2.0).with_border_color(outline))
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_mouse_down(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action_for(
                    workspace_id,
                    WorkspaceAction::SetTabColor { tab_id, color },
                );
            })
            .finish(),
        );
    }

    Container::new(row.finish())
        .with_padding_left(9.0)
        .with_padding_right(9.0)
        .with_padding_bottom(6.0)
        .finish()
}

pub(crate) fn menu_item(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    label: &str,
    icon: AppIcon,
    danger: bool,
    action: WorkspaceAction,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    let label = label.to_string();
    let text_color = if danger {
        theme.ui_red()
    } else {
        theme.main_text()
    };
    let icon_color = if danger {
        theme.ui_red()
    } else {
        theme.disabled_text()
    };

    Hoverable::new(mouse_state, move |state| {
        let bg = if state.is_hovered() {
            if danger {
                with_alpha(theme.ui_red(), 0.12)
            } else {
                theme.sidebar_menu_hover()
            }
        } else {
            ColorU::transparent_black()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(9.0)
                .with_child(
                    ConstrainedBox::new(
                        Align::new(render_icon(icon, icon_color, MENU_ICON_SIZE)).finish(),
                    )
                    .with_width(MENU_ICON_SLOT)
                    .finish(),
                )
                .with_child(
                    Text::new(label.clone(), ui_font, crate::theme::text_size(FONT_MENU))
                        .with_color(text_color)
                        .finish(),
                )
                .finish(),
        )
        .with_background_color(bg)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
        .with_padding_left(9.0)
        .with_padding_right(9.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_mouse_down(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_id, action.clone());
    })
    .finish()
}

pub(crate) fn menu_separator(theme: &Theme) -> Box<dyn Element> {
    // A full-width row, so the line reaches the same inset on both sides
    // however wide the menu turns out.
    Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Expanded::new(
                    1.0,
                    Container::new(Empty::new().finish())
                        .with_background_color(theme.border())
                        .with_padding_top(1.0)
                        .finish(),
                )
                .finish(),
            )
            .finish(),
    )
    .with_margin_left(6.0)
    .with_margin_right(6.0)
    .with_margin_top(2.0)
    .with_margin_bottom(2.0)
    .finish()
}

pub(crate) fn with_alpha(color: ColorU, alpha: f32) -> ColorU {
    ColorU::new(
        color.r,
        color.g,
        color.b,
        (255.0 * alpha.clamp(0.0, 1.0)) as u8,
    )
}
