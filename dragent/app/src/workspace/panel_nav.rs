// Sidebar navigation, projects header, and menu primitives.
//
// Moved verbatim; same behavior.

/// Which full-screen surface the sidebar nav points at, if any. The matching
/// row keeps its hover background while its screen owns the center column.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SidebarNavActive {
    /// Nothing marked: Settings owns the window.
    #[default]
    None,
    /// The workspace (no full-window screen showing).
    Home,
    Automations,
    Teams,
    Tasks,
    PullRequests,
}

pub(crate) use super::panel_nav_rows::*;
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

use crate::icons::{render_icon, AppIcon, ICON_SIZE_SM};
use crate::theme::Theme;

use super::left_panel::{
    sidebar_mouse, tab_drag, LeftPanelAction, ProjectData, SidebarSortMode, TabData, FONT_MENU,
    FONT_MENU_SECTION, MENU_ICON_SIZE, MENU_ICON_SLOT,
};
use super::panel_tabs::render_tab_menu;
use super::sidebar::{tab_color_options, SidebarFocus, SidebarViewMode};
use super::{PaneDropZone, WorkspaceAction};

#[derive(Debug, Clone)]
pub(crate) struct SidebarGroupDropTarget {
    pub project_key: String,
    pub group: Option<String>,
}

impl DropTargetData for SidebarGroupDropTarget {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SidebarTabDropTarget {
    pub project_key: String,
    pub tab_id: usize,
    pub group: Option<String>,
}

impl DropTargetData for SidebarTabDropTarget {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A whole project section, where a dragged project heading can land.
#[derive(Debug, Clone)]
pub(crate) struct SidebarProjectDropTarget {
    pub project_key: String,
}

impl DropTargetData for SidebarProjectDropTarget {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Where a sidebar row's leading glyph starts at tree `depth` (0: no
/// project, 1: in a project, 2: in one of its folders/groups). Each level
/// steps in a full 12pt (the reference sidebar's child indent is larger
/// still): subgroup bars sit flush at the panel edge, and their cards
/// step in past the bar's glyph so the tree reads level by level.
pub(crate) fn tree_lead(depth: usize) -> f32 {
    match depth {
        // Ungrouped workspaces: the card starts 14pt in and its 8pt
        // padding puts the icon at 22pt, level with the folder headings.
        0 => 14.0,
        depth => 8.0 + 12.0 * depth as f32,
    }
}

pub(crate) fn render_workspace_group_header(
    workspace_id: EntityId,
    ui_font: FamilyId,
    theme: &Theme,
    project_key: &str,
    group: &str,
    is_collapsed: bool,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    drag_state: Option<DraggableState>,
    tint: Option<ColorU>,
    rename_editor: Option<&ViewHandle<super::InputEditor>>,
) -> Box<dyn Element> {
    let hover = sidebar_mouse(
        sidebar_mouse_states,
        format!("workspace_group:{project_key}:{group}"),
    );
    let label = group.to_string();
    let action_key = project_key.to_string();
    let action_group = group.to_string();
    let remove_mouse = sidebar_mouse(
        sidebar_mouse_states,
        format!("remove_group:{project_key}:{group}"),
    );
    let remove_root = std::path::PathBuf::from(project_key);
    let remove_group = group.to_string();
    let header = Hoverable::new(hover, move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0)
                .with_child(render_icon(
                    if is_collapsed {
                        AppIcon::Folder
                    } else {
                        AppIcon::FolderOpen
                    },
                    tint.unwrap_or(theme.disabled_text()),
                    12.0,
                ))
                .with_child(
                    Expanded::new(
                        1.0,
                        if let Some(editor) = rename_editor {
                            ConstrainedBox::new(ChildView::new(editor).finish())
                                .with_height(20.0)
                                .finish()
                        } else {
                            // A folder is a section label, not a row: small,
                            // muted and uppercased, so it never reads as one
                            // of the workspace cards under it.
                            Text::new(
                                label.to_uppercase(),
                                ui_font,
                                crate::theme::type_scale::small(),
                            )
                            .with_color(theme.main_text())
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish()
                        },
                    )
                    .finish(),
                )
                .with_child(if state.is_hovered() {
                    Hoverable::new(remove_mouse.clone(), move |mouse| {
                        let button = Container::new(render_icon(
                            AppIcon::XClose,
                            if mouse.is_hovered() {
                                theme.main_text()
                            } else {
                                theme.disabled_text()
                            },
                            12.0,
                        ))
                        .with_padding_left(5.0)
                        .with_padding_right(5.0)
                        .with_padding_top(4.0)
                        .with_padding_bottom(4.0)
                        .finish();
                        crate::machine_ui::with_tooltip(
                            theme,
                            ui_font,
                            button,
                            mouse.is_hovered(),
                            &crate::i18n::translate("workspace.panel_nav.delete-group-and-workspaces", "Delete group and its workspaces…"),
                        )
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click({
                        let root = remove_root.clone();
                        let group = remove_group.clone();
                        move |ctx, _, _| {
                            ctx.dispatch_typed_action_for(
                                workspace_id,
                                WorkspaceAction::RemoveProjectGroup {
                                    root: root.clone(),
                                    group: group.clone(),
                                },
                            )
                        }
                    })
                    .finish()
                } else {
                    Empty::new().finish()
                })
                .finish(),
        )
        // A plain heading row starting under the project icon: no
        // border, transparent at rest so it never reads as the active
        // card; the wash is hover-only.
        .with_background_color(if state.is_hovered() {
            theme.sidebar_row_hover()
        } else {
            ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .with_margin_left(14.0)
        .with_margin_right(8.0)
        .with_margin_bottom(4.0)
        .finish()
    })
    .with_defer_events_to_children()
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action(LeftPanelAction::ToggleWorkspaceGroup {
            project_key: action_key.clone(),
            group: action_group.clone(),
        });
    })
    .finish();
    // Right-click opens the folder menu (rename, colour, hide, delete);
    // a left click still folds it.
    let menu_root = project_key.to_string();
    let menu_group = group.to_string();
    let header = EventHandler::new(header)
        .on_right_mouse_down(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(
                workspace_id,
                WorkspaceAction::ToggleWorkspaceGroupContextMenu {
                    root: menu_root.clone(),
                    group: menu_group.clone(),
                },
            );
            DispatchEventResult::StopPropagation
        })
        .finish();
    // Drag the bar onto another subgroup in its project (a folder or the
    // ungrouped workspaces) to reorder the project's blocks; a click still folds it.
    let header = match drag_state {
        Some(drag_state) => {
            let own_project = project_key.to_string();
            let own_group = group.to_string();
            let drop_project = own_project.clone();
            let drop_group = own_group.clone();
            Draggable::new(drag_state, header)
                .with_drag_axis(warpui_core::elements::DragAxis::VerticalOnly)
                .with_keep_original_visible(true)
                .with_drop_target_at_pointer()
                .with_accepted_by_drop_target_fn(move |data, _app| {
                    match data.as_any().downcast_ref::<SidebarGroupDropTarget>() {
                        Some(target)
                            if target.project_key == own_project
                                && target.group.as_deref() != Some(own_group.as_str()) =>
                        {
                            AcceptedByDropTarget::Yes
                        }
                        _ => AcceptedByDropTarget::No,
                    }
                })
                .on_drop(move |event_ctx, _app, _rect, data| {
                    let target = data.and_then(|data| {
                        let target = data.as_any().downcast_ref::<SidebarGroupDropTarget>()?;
                        Some(match &target.group {
                            Some(name) => format!("folder:{name}"),
                            None => "ungrouped".to_string(),
                        })
                    });
                    if let Some(target) = target {
                        event_ctx.dispatch_typed_action(LeftPanelAction::CommitSubgroupDrop {
                            project_key: drop_project.clone(),
                            source: format!("folder:{drop_group}"),
                            target,
                        });
                    }
                })
                .finish()
        }
        None => header,
    };
    SavePosition::new(
        header,
        &format!("workspace_group_header_{project_key}:{group}"),
    )
    .finish()
}

/// A project's picture in its heading: a small rounded square holding its
/// icon (or its owner's avatar), else its first letter.
fn project_thumbnail(
    icon: Option<std::path::PathBuf>,
    letter: &str,
    tint: Option<warpui::color::ColorU>,
    ui_font: FamilyId,
    theme: &Theme,
) -> Box<dyn Element> {
    const SIDE: f32 = 16.0;
    // The letter shows until the picture has loaded, and stays if it can't
    // be read.
    let letter_tile = || -> Box<dyn Element> {
        Align::new(
            Text::new(
                letter.to_string(),
                ui_font,
                crate::theme::type_scale::tiny(),
            )
            .with_color(tint.unwrap_or(theme.sub_text()))
            .with_style(Properties::default().weight(Weight::Semibold))
            .finish(),
        )
        .finish()
    };
    let inner: Box<dyn Element> = match icon {
        Some(path) => {
            use warpui_core::assets::asset_cache::AssetSource;
            use warpui_core::image_cache::CacheOption;
            warpui::elements::Image::new(
                AssetSource::LocalFile {
                    path: path.to_string_lossy().into_owned(),
                },
                CacheOption::BySize,
            )
            .contain()
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(PROJECT_ICON_RADIUS)))
            .before_load(letter_tile())
            .on_load_failure(letter_tile())
            .finish()
        }
        None => letter_tile(),
    };
    Container::new(
        ConstrainedBox::new(inner)
            .with_width(SIDE)
            .with_height(SIDE)
            .finish(),
    )
    .with_background_color(match tint {
        Some(color) => crate::machine_ui::alpha(color, 0x2e),
        None => theme.surface_2(),
    })
    .with_border(Border::all(1.0).with_border_color(match tint {
        Some(color) => crate::machine_ui::alpha(color, 0x55),
        None => theme.outline(),
    }))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(PROJECT_ICON_RADIUS)))
    .finish()
}

/// A project's sidebar badge for `root`: its picture when it has one,
/// otherwise its tinted initial (a machine glyph for a remote project with no icon), so
/// every list of projects shows the same mark the sidebar does.
pub(crate) fn project_badge(
    root: &std::path::Path,
    label: &str,
    ui_font: FamilyId,
    theme: &Theme,
) -> Box<dyn Element> {
    let icon = super::project_icons::icon_for(root);
    if icon.is_none() && crate::remote_fs::machine_name(root).is_some() {
        return render_icon(AppIcon::Monitor, theme.accent, 12.0);
    }
    let letter = label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    let tint = crate::settings::project_config::badge_tint(root, label, icon.is_some());
    project_thumbnail(icon, &letter, tint, ui_font, theme)
}

/// Corner radius of a project's picture in its heading.
const PROJECT_ICON_RADIUS: f32 = 5.0;
/// The + at the end of a project's heading, and the space above and below it.
const PROJECT_ADD_ICON: f32 = 13.0;
const PROJECT_ADD_PADDING: f32 = 7.0;

pub(crate) fn render_project_group_header(
    workspace_id: EntityId,
    ui_font: FamilyId,
    theme: &Theme,
    project_key: &str,
    label: &str,
    _item_count: usize,
    is_collapsed: bool,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    machine: Option<(String, crate::settings::machines_store::MachineStatus)>,
    drag_state: Option<DraggableState>,
    icon: Option<std::path::PathBuf>,
    pinned: bool,
    dev_running: bool,
) -> Box<dyn Element> {
    let action_key = project_key.to_string();
    let letter = label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    // Remote projects keep their own picture; the machine (monitor glyph,
    // name and connection state) follows the name.
    let tint = crate::settings::project_config::badge_tint(
        std::path::Path::new(project_key),
        label,
        icon.is_some(),
    );
    let dot_hover = sidebar_mouse(
        sidebar_mouse_states,
        format!("project_machine_dot:{project_key}"),
    );
    let mouse_state = sidebar_mouse(sidebar_mouse_states, format!("project_group:{project_key}"));
    let header = Hoverable::new(mouse_state, move |state| {
        let background = if state.is_hovered() {
            theme.sidebar_row_hover()
        } else {
            ColorU::transparent_black()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0)
                // No chevron: clicking the heading folds the project.
                // The pin takes no space at rest: it appears only while
                // pinned or hovered, shifting the thumbnail and label
                // right to make room. Clicking it pins or unpins.
                .with_child(if pinned || state.is_hovered() {
                    ConstrainedBox::new(
                        Align::new(
                            Hoverable::new(
                                sidebar_mouse(
                                    sidebar_mouse_states,
                                    format!("project_pin:{project_key}"),
                                ),
                                move |pin_state| {
                                    Container::new(render_icon(
                                        if pinned {
                                            AppIcon::PinFilled
                                        } else {
                                            AppIcon::Pin
                                        },
                                        if pinned {
                                            theme.accent
                                        } else if pin_state.is_hovered() {
                                            theme.main_text()
                                        } else {
                                            theme.disabled_text()
                                        },
                                        11.0,
                                    ))
                                    .with_padding_left(3.0)
                                    .with_padding_right(3.0)
                                    .with_padding_top(3.0)
                                    .with_padding_bottom(3.0)
                                    .finish()
                                },
                            )
                            .with_cursor(Cursor::PointingHand)
                            .on_click({
                                let root = project_key.to_string();
                                move |event_ctx, _app, _pos| {
                                    event_ctx.dispatch_typed_action_for(
                                        workspace_id,
                                        WorkspaceAction::TogglePinProject {
                                            root: root.clone().into(),
                                        },
                                    );
                                }
                            })
                            .finish(),
                        )
                        .finish(),
                    )
                    .with_width(18.0)
                    .with_height(18.0)
                    .finish()
                } else {
                    Empty::new().finish()
                })
                // The project's own picture (icon or letter) even when it
                // lives on a machine; the machine shows after the name.
                .with_child(project_thumbnail(
                    icon.clone(),
                    &letter,
                    tint,
                    ui_font,
                    theme,
                ))
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(7.0)
                            .with_child(
                                Shrinkable::new(
                                    1.0,
                                    Text::new(
                                        label.to_string(),
                                        ui_font,
                                        crate::theme::type_scale::large(),
                                    )
                                    .with_color(theme.main_text())
                                    .with_style(Properties::default().weight(Weight::Medium))
                                    .soft_wrap(false)
                                    .with_clip(ClipConfig::ellipsis())
                                    .finish(),
                                )
                                .finish(),
                            )
                            .with_child(if dev_running {
                                Container::new(
                                    ConstrainedBox::new(Empty::new().finish())
                                        .with_width(6.0)
                                        .with_height(6.0)
                                        .finish(),
                                )
                                .with_background_color(theme.ui_green())
                                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                                .finish()
                            } else {
                                Empty::new().finish()
                            })
                            .with_child(crate::workspace::machine_sidebar::header_badge(
                                theme,
                                ui_font,
                                machine.as_ref(),
                                dot_hover.clone(),
                            ))
                            .finish(),
                    )
                    .finish(),
                )
                // Adding a workspace shows only while the heading is pointed
                // at; at rest its height stays, so the row never jumps.
                .with_child(if state.is_hovered() {
                    Hoverable::new(
                        sidebar_mouse(sidebar_mouse_states, format!("project_add:{project_key}")),
                        move |state| {
                            Container::new(render_icon(
                                AppIcon::Plus,
                                if state.is_hovered() {
                                    theme.main_text()
                                } else {
                                    theme.sub_text()
                                },
                                PROJECT_ADD_ICON,
                            ))
                            .with_padding_left(6.0)
                            .with_padding_right(6.0)
                            .with_padding_top(PROJECT_ADD_PADDING)
                            .with_padding_bottom(PROJECT_ADD_PADDING)
                            .with_background_color(if state.is_hovered() {
                                theme.surface_2()
                            } else {
                                ColorU::transparent_black()
                            })
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                            .finish()
                        },
                    )
                    .with_cursor(Cursor::PointingHand)
                    .on_click({
                        let root = project_key.to_string();
                        move |event_ctx, _app, _pos| {
                            event_ctx.dispatch_typed_action_for(
                                workspace_id,
                                WorkspaceAction::OpenProjectWorkspacePrompt {
                                    root: root.clone().into(),
                                },
                            );
                        }
                    })
                    .finish()
                } else {
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(0.0)
                        .with_height(PROJECT_ADD_ICON + 2.0 * PROJECT_ADD_PADDING)
                        .finish()
                })
                .finish(),
        )
        .with_background_color(background)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .with_padding_left(4.0)
        // The + lands in the Projects header's Add-project column: 4pt
        // margin + 4pt padding + its own 6pt equals that header's 8pt
        // padding + the icon button's 6pt.
        .with_padding_right(4.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .with_margin_left(4.0)
        .with_margin_right(4.0)
        .with_margin_top(4.0)
        .finish()
    })
    .with_defer_events_to_children()
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action(LeftPanelAction::ToggleProjectGroup {
            project_key: action_key.clone(),
        });
    })
    .finish();
    let root = project_key.to_string();
    let header = EventHandler::new(header)
        .on_right_mouse_down(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(
                workspace_id,
                WorkspaceAction::ToggleProjectContextMenu {
                    root: root.clone().into(),
                },
            );
            DispatchEventResult::StopPropagation
        })
        .finish();
    // Drag the heading onto another project to move the whole project
    // there; a click still folds it.
    let header = match drag_state {
        Some(drag_state) => {
            let own = project_key.to_string();
            let source = project_key.to_string();
            let committed = project_key.to_string();
            let target_of = |data: Option<&dyn DropTargetData>| {
                data.and_then(|data| data.as_any().downcast_ref::<SidebarProjectDropTarget>())
                    .map(|target| target.project_key.clone())
            };
            Draggable::new(drag_state, header)
                .with_drag_axis(warpui_core::elements::DragAxis::VerticalOnly)
                .with_keep_original_visible(true)
                .with_drop_target_at_pointer()
                .with_accepted_by_drop_target_fn(move |data, _app| {
                    match data.as_any().downcast_ref::<SidebarProjectDropTarget>() {
                        Some(target) if target.project_key != own => AcceptedByDropTarget::Yes,
                        _ => AcceptedByDropTarget::No,
                    }
                })
                .on_drag(move |event_ctx, _app, _rect, data| {
                    event_ctx.dispatch_typed_action(LeftPanelAction::PreviewProjectDrop(
                        target_of(data).map(|target| super::left_panel::ProjectDragPreview {
                            source: source.clone(),
                            target,
                        }),
                    ));
                })
                .on_drop(move |event_ctx, _app, _rect, data| {
                    event_ctx.dispatch_typed_action(LeftPanelAction::CommitProjectDrop {
                        source: committed.clone(),
                        target: target_of(data),
                    });
                })
                .finish()
        }
        None => header,
    };
    SavePosition::new(header, &format!("project_header_{project_key}")).finish()
}

/// Builds the floating "..." tab context menu overlay (menu + click-outside
/// scrim), anchored to the tab's overflow button via `SavePosition` tag
/// `tab_menu_btn_{tab_id}`. Rendered from `WorkspaceView`'s own top-level
/// window Stack (not nested inside `LeftPanelView`'s render tree) so it isn't
/// clipped/composited within the sidebar's own bounded sub-view.
pub fn render_tab_menu_overlay(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    tab: &TabData,
    groups: &[String],
    pinned: bool,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    panel_width: f32,
    chat: Option<(uuid::Uuid, bool)>,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let tab_id = tab.id;
    let menu = render_tab_menu(
        ui_font,
        theme,
        workspace_id,
        tab,
        groups,
        pinned,
        sidebar_mouse_states,
        chat,
    );
    let menu = ConstrainedBox::new(menu).with_width(panel_width).finish();
    let menu = EventHandler::new(menu)
        .on_left_mouse_down(|_event_ctx, _app, _pos| DispatchEventResult::StopPropagation)
        .finish();
    let scrim = Container::new(Align::new(Empty::new().finish()).finish())
        .with_background_color(ColorU::new(0, 0, 0, 0))
        .finish();
    let scrim = EventHandler::new(scrim)
        .on_left_mouse_down(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(workspace_id, WorkspaceAction::CloseTabMenu);
            DispatchEventResult::StopPropagation
        })
        .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        &format!("tab_menu_btn_{tab_id}"),
        vec2f(0.0, 2.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::BottomLeft,
        ChildAnchor::TopLeft,
    );
    (menu, scrim, offset)
}

/// Where the sort menu hangs: the Projects header's sort button.
pub(crate) const SORT_MENU_ANCHOR: &str = "projects_sort_btn";

/// The Projects header's sort menu: how projects are ordered, how the
/// workspaces inside them are ordered, and whether working ones rise to
/// the top. Owned by `LeftPanelView`, rendered from the workspace window's
/// own Stack (like the tab menu) so it isn't clipped by the sidebar.
#[allow(clippy::too_many_arguments)]
pub fn render_sort_menu_overlay(
    ui_font: FamilyId,
    theme: &Theme,
    panel_id: EntityId,
    project_sort: super::sidebar_order::ProjectSortMode,
    workspace_sort: SidebarSortMode,
    working_on_top: bool,
    machine_rows: Option<Box<dyn Element>>,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    use super::sidebar_order::ProjectSortMode;
    let theme_owned = *theme;
    let mouse = |key: &str| {
        sidebar_mouse_states
            .borrow_mut()
            .entry(format!("sort-menu-{key}"))
            .or_default()
            .clone()
    };
    let heading = |label: &str, top: f32| -> Box<dyn Element> {
        Container::new(
            Text::new(
                label.to_string(),
                ui_font,
                crate::theme::type_scale::small(),
            )
            .with_color(theme_owned.sub_text())
            .with_style(Properties::default().weight(Weight::Medium))
            .finish(),
        )
        .with_padding_left(9.0)
        .with_padding_right(9.0)
        .with_padding_top(top)
        .with_padding_bottom(4.0)
        .finish()
    };
    let row = |key: String,
               label: &'static str,
               trailing: Box<dyn Fn(bool) -> Box<dyn Element>>,
               action: LeftPanelAction|
     -> Box<dyn Element> {
        Hoverable::new(mouse(&key), move |state| {
            let theme = theme_owned;
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(9.0)
                    .with_child(
                        Expanded::new(
                            1.0,
                            Text::new(label.to_string(), ui_font, crate::theme::type_scale::body())
                                .with_color(theme.main_text())
                                .soft_wrap(false)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(trailing(state.is_hovered()))
                    .finish(),
            )
            .with_background_color(if state.is_hovered() {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_padding_left(9.0)
            .with_padding_right(9.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(panel_id, action.clone());
        })
        .finish()
    };
    let check = move |selected: bool| -> Box<dyn Fn(bool) -> Box<dyn Element>> {
        Box::new(move |_hovered| {
            let mark: Box<dyn Element> = if selected {
                render_icon(AppIcon::Check, theme_owned.accent, 13.0)
            } else {
                Empty::new().finish()
            };
            ConstrainedBox::new(Align::new(mark).finish())
                .with_width(14.0)
                .with_height(14.0)
                .finish()
        })
    };

    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    column = column.with_child(heading(&crate::i18n::translate("workspace.panel_nav.sort-projects", "Sort projects"), 4.0));
    for mode in ProjectSortMode::ALL {
        column = column.with_child(row(
            format!("project-{}", mode.label()),
            mode.label(),
            check(mode == project_sort),
            LeftPanelAction::SetProjectSort(mode),
        ));
    }
    column = column.with_child(heading(&crate::i18n::translate("workspace.panel_nav.sort-workspaces", "Sort workspaces"), 10.0));
    for mode in SidebarSortMode::ALL {
        column = column.with_child(row(
            format!("workspace-{}", mode.label()),
            mode.label(),
            check(mode == workspace_sort),
            LeftPanelAction::SetWorkspaceSort(mode),
        ));
    }
    if let Some(machine_rows) = machine_rows {
        column = column.with_child(machine_rows);
    }
    column = column.with_child(
        Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_height(1.0)
                .finish(),
        )
        .with_background_color(theme.outline())
        .with_margin_top(5.0)
        .with_margin_bottom(5.0)
        .with_margin_left(9.0)
        .with_margin_right(9.0)
        .finish(),
    );
    // A small switch: track tinted with the accent when on, knob at the end.
    let switch: Box<dyn Fn(bool) -> Box<dyn Element>> = Box::new(move |_hovered| {
        let knob = Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(11.0)
                .with_height(11.0)
                .finish(),
        )
        .with_background_color(theme.control_knob())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.5)))
        .finish();
        let track = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(if working_on_top {
                MainAxisAlignment::End
            } else {
                MainAxisAlignment::Start
            })
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(knob)
            .finish();
        ConstrainedBox::new(
            Container::new(track)
                .with_background_color(if working_on_top {
                    theme_owned.accent
                } else {
                    theme_owned.surface_3()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.5)))
                .with_uniform_padding(2.0)
                .finish(),
        )
        .with_width(26.0)
        .with_height(15.0)
        .finish()
    });
    column = column.with_child(row(
        "working-on-top".to_string(),
        crate::i18n::intern_label(crate::i18n::translate("workspace.panel_nav.working-agents-on-top", "Working agents on top")),
        switch,
        LeftPanelAction::ToggleWorkingOnTop,
    ));

    let menu = Container::new(column.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_uniform_padding(6.0)
        .finish();
    let menu = ConstrainedBox::new(menu).with_width(220.0).finish();
    let menu = EventHandler::new(menu)
        .on_left_mouse_down(|_event_ctx, _app, _pos| DispatchEventResult::StopPropagation)
        .finish();
    let scrim = Container::new(Align::new(Empty::new().finish()).finish())
        .with_background_color(ColorU::new(0, 0, 0, 0))
        .finish();
    let scrim = EventHandler::new(scrim)
        .on_left_mouse_down(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(panel_id, LeftPanelAction::ToggleSortMenu);
            DispatchEventResult::StopPropagation
        })
        .finish();
    // Hangs under the button, its right edge on the button's.
    let offset = OffsetPositioning::offset_from_save_position_element(
        SORT_MENU_ANCHOR,
        vec2f(0.0, 4.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::BottomRight,
        ChildAnchor::TopRight,
    );
    (menu, scrim, offset)
}

/// The subgroup (folder) right-click menu: rename, colour, hide, delete.
pub fn render_workspace_group_menu_overlay(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    root: &str,
    group: &str,
    color_open: bool,
    current_color: Option<&str>,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let theme_owned = *theme;
    let root_owned = root.to_string();
    let group_owned = group.to_string();
    let mouse = |key: &str| {
        sidebar_mouse_states
            .borrow_mut()
            .entry(format!("group-menu-{key}"))
            .or_default()
            .clone()
    };
    let row = |key: &str,
               icon: AppIcon,
               label: &str,
               danger: bool,
               chevron: bool,
               action: WorkspaceAction|
     -> Box<dyn Element> {
        let label = label.to_string();
        Hoverable::new(mouse(key), move |state| {
            let theme = theme_owned;
            let fg = if danger {
                theme.ui_red()
            } else if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(9.0)
                    .with_child(render_icon(icon, fg, 15.0))
                    .with_child(
                        Expanded::new(
                            1.0,
                            Text::new(label.clone(), ui_font, crate::theme::type_scale::body())
                                .with_color(if danger { fg } else { theme.main_text() })
                                .soft_wrap(false)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(if chevron {
                        render_icon(AppIcon::ChevronRight, theme.disabled_text(), 12.0)
                    } else {
                        Empty::new().finish()
                    })
                    .finish(),
            )
            .with_background_color(if state.is_hovered() {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_padding_left(9.0)
            .with_padding_right(9.0)
            .with_padding_top(7.0)
            .with_padding_bottom(7.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(workspace_id, action.clone());
        })
        .finish()
    };

    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    column = column.with_child(row(
        "rename",
        AppIcon::Edit,
        crate::i18n::intern_label(crate::i18n::translate("workspace.panel_nav.rename-group", "Rename group")),
        false,
        false,
        WorkspaceAction::StartRenameWorkspaceGroup {
            root: root_owned.clone(),
            group: group_owned.clone(),
        },
    ));
    column = column.with_child(row(
        "color",
        AppIcon::Palette,
        crate::i18n::intern_label(crate::i18n::translate("workspace.panel_nav.set-group-color", "Set group color")),
        false,
        true,
        WorkspaceAction::ToggleWorkspaceGroupColorMenu,
    ));
    if color_open {
        let mut swatches = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(7.0);
        // No colour first, then the accent swatches.
        let none_mouse = mouse("color-none");
        let none_root = root_owned.clone();
        let none_group = group_owned.clone();
        let none_selected = current_color.is_none();
        swatches = swatches.with_child(
            Hoverable::new(none_mouse, move |state| {
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(17.0)
                        .with_height(17.0)
                        .finish(),
                )
                .with_background_color(if state.is_hovered() {
                    theme_owned.surface_2()
                } else {
                    ColorU::transparent_black()
                })
                .with_border(Border::all(1.5).with_border_color(theme_owned.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .with_uniform_padding(2.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(
                    workspace_id,
                    WorkspaceAction::SetWorkspaceGroupColor {
                        root: none_root.clone(),
                        group: none_group.clone(),
                        color: None,
                    },
                );
            })
            .finish(),
        );
        let _ = none_selected;
        for name in crate::settings::agent_accounts::ACCENTS {
            let Some(color) = crate::settings::agent_accounts::accent_color(theme, name) else {
                continue;
            };
            let selected = current_color == Some(name);
            let swatch_mouse = mouse(&format!("color-{name}"));
            let sw_root = root_owned.clone();
            let sw_group = group_owned.clone();
            swatches = swatches.with_child(
                Hoverable::new(swatch_mouse, move |state| {
                    Container::new(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_width(17.0)
                            .with_height(17.0)
                            .finish(),
                    )
                    .with_background_color(color)
                    .with_border(
                        Border::all(if selected { 2.0 } else { 1.0 }).with_border_color(
                            if selected {
                                theme_owned.main_text()
                            } else if state.is_hovered() {
                                theme_owned.main_text()
                            } else {
                                theme_owned.outline()
                            },
                        ),
                    )
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .with_uniform_padding(2.0)
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::SetWorkspaceGroupColor {
                            root: sw_root.clone(),
                            group: sw_group.clone(),
                            color: Some(name.to_string()),
                        },
                    );
                })
                .finish(),
            );
        }
        column = column.with_child(
            Container::new(swatches.finish())
                .with_padding_left(33.0)
                .with_padding_right(9.0)
                .with_padding_top(7.0)
                .with_padding_bottom(9.0)
                .finish(),
        );
    }
    column = column.with_child(row(
        "hide",
        AppIcon::EyeOff,
        crate::i18n::intern_label(crate::i18n::translate("workspace.panel_nav.hide-folder", "Hide folder")),
        false,
        false,
        WorkspaceAction::HideWorkspaceGroup {
            root: root_owned.clone(),
            group: group_owned.clone(),
        },
    ));
    column = column.with_child(
        Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_height(1.0)
                .finish(),
        )
        .with_background_color(theme.outline())
        .with_margin_top(5.0)
        .with_margin_bottom(5.0)
        .with_margin_left(9.0)
        .with_margin_right(9.0)
        .finish(),
    );
    column = column.with_child(row(
        "delete",
        AppIcon::Trash,
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.delete-group", "Delete group")),
        true,
        false,
        WorkspaceAction::RemoveProjectGroup {
            root: root_owned.clone().into(),
            group: group_owned.clone(),
        },
    ));

    let menu = Container::new(column.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_uniform_padding(6.0)
        .finish();
    let menu = ConstrainedBox::new(menu).with_width(232.0).finish();
    let menu = EventHandler::new(menu)
        .on_left_mouse_down(|_event_ctx, _app, _pos| DispatchEventResult::StopPropagation)
        .finish();
    let scrim_root = root_owned.clone();
    let scrim_group = group_owned.clone();
    let scrim = Container::new(Align::new(Empty::new().finish()).finish())
        .with_background_color(ColorU::new(0, 0, 0, 0))
        .finish();
    let scrim = EventHandler::new(scrim)
        .on_left_mouse_down(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(
                workspace_id,
                WorkspaceAction::ToggleWorkspaceGroupContextMenu {
                    root: scrim_root.clone(),
                    group: scrim_group.clone(),
                },
            );
            DispatchEventResult::StopPropagation
        })
        .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        &format!("workspace_group_header_{root}:{group}"),
        vec2f(0.0, 2.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::BottomLeft,
        ChildAnchor::TopLeft,
    );
    (menu, scrim, offset)
}
