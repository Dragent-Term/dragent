//! Global workspace title bar — toolbar, search, settings, and account controls.

use dragent_workspace_model::{AttentionItemId, BuiltInLayout};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, MainAxisAlignment, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, PositionedElementAnchor, PositionedElementOffsetBounds, SavePosition,
    Shrinkable, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{EntityId, ViewHandle};
use warpui_core::elements::Fill;
use warpui_core::elements::{Clipped, DispatchEventResult, EventHandler};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;
use warpui_core::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui_core::ui_components::tool_tip::Tooltip;

use crate::icons::{render_icon, AppIcon, ICON_SIZE_MD};
use crate::theme::{
    Theme, HEADER_BAR_HEIGHT, HEADER_ICON_PADDING, HEADER_SEARCH_MAX_WIDTH, TAB_BAR_BORDER_HEIGHT,
};

use super::execution_workspace::AttentionOverlayEntry;
use super::header_menus::render_attention_bell;
/// Re-exported so existing `header::…` paths keep working.
pub(crate) use super::header_menus::*;
use super::{InputEditor, WorkspaceAction};

/// The header band above the app rail: empty (the window's traffic lights
/// sit over it) and the rail's own tone with no rule, so the rail reads as
/// one strip from the window's top edge. As tall as a navbar segment, so
/// the rail's buttons line up with the panel below.
pub fn render_rail_segment(theme: &Theme) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(theme.app_rail_background())
            .finish(),
    )
    .with_height(HEADER_BAR_HEIGHT)
    .finish()
}

/// Which history arrows are live.
#[derive(Clone, Copy, Default)]
pub(crate) struct NavState {
    pub can_back: bool,
    pub can_forward: bool,
}

/// The four plain icon buttons after the traffic lights: sidebar, search,
/// back, forward. No tile at rest; a fill on hover; a disabled one dimmed.
fn nav_cluster(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_view_id: EntityId,
    nav: NavState,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
) -> Box<dyn Element> {
    use super::bindings::shortcut_label;
    let button = |name: &'static str,
                  icon: AppIcon,
                  label: &str,
                  shortcut_id: &str,
                  enabled: bool,
                  action: WorkspaceAction| {
        nav_button(
            ui_font,
            theme,
            workspace_view_id,
            header_mouse_state(name),
            icon,
            format!("{label} ({})", shortcut_label(shortcut_id)),
            enabled,
            action,
        )
    };
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(2.0)
        .with_child(button(
            "sidebar",
            AppIcon::LayoutLeft,
            &crate::i18n::translate("workspace.header.toggle-sidebar", "Toggle sidebar"),
            "toggle-left-panel",
            true,
            WorkspaceAction::ToggleLeftPanel,
        ))
        .with_child(button(
            "nav_search",
            AppIcon::Search,
            &crate::i18n::translate("automations.search.placeholder", "Search"),
            "open-search",
            true,
            WorkspaceAction::OpenSearch,
        ))
        .with_child(button(
            "nav_back",
            AppIcon::ArrowLeft,
            &crate::i18n::translate("workspace.header.back", "Back"),
            "nav-back",
            nav.can_back,
            WorkspaceAction::NavBack,
        ))
        .with_child(button(
            "nav_forward",
            AppIcon::ArrowRight,
            &crate::i18n::translate("workspace.header.forward", "Forward"),
            "nav-forward",
            nav.can_forward,
            WorkspaceAction::NavForward,
        ))
        .finish()
}

#[allow(clippy::too_many_arguments)]
fn nav_button(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
    icon: AppIcon,
    tooltip: String,
    enabled: bool,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    let theme = *theme;
    let mut hoverable = Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered() && enabled;
        let color = if !enabled {
            theme.disabled_text()
        } else if hovered {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let chip = Container::new(icon_chip(icon, color))
            .with_background_color(if hovered {
                theme.sidebar_row_hover()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish();
        if !state.is_hovered() {
            return chip;
        }
        let styles = UiComponentStyles {
            font_family_id: Some(ui_font),
            font_size: Some(crate::theme::type_scale::small()),
            font_color: Some(theme.main_text()),
            background: Some(Fill::Solid(theme.sidebar_menu_background())),
            border_color: Some(Fill::Solid(theme.border())),
            border_width: Some(1.0),
            border_radius: Some(CornerRadius::with_all(Radius::Pixels(6.0))),
            padding: Some(Coords {
                top: 5.0,
                bottom: 5.0,
                left: 8.0,
                right: 8.0,
            }),
            ..Default::default()
        };
        Stack::new()
            .with_child(chip)
            .with_positioned_overlay_child(
                Tooltip::new(tooltip.clone(), styles).build().finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 6.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::BottomMiddle,
                    ChildAnchor::TopMiddle,
                ),
            )
            .finish()
    });
    if enabled {
        hoverable =
            hoverable
                .with_cursor(Cursor::PointingHand)
                .on_click(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
                });
    }
    hoverable.finish()
}

/// Left navbar segment: the header controls. Rendered above the left
/// panel so the sidebar's right demarcation line passes straight through
/// the navbar instead of stopping below it.
pub fn render_left_segment(
    ui_font: FamilyId,
    theme: &Theme,
    left_inset: f32,
    workspace_view_id: EntityId,
    nav: NavState,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
) -> Box<dyn Element> {
    navbar_segment(
        theme,
        nav_cluster(ui_font, theme, workspace_view_id, nav, header_mouse_state),
        left_inset,
        0.0,
        Some(Side::Right),
        None,
    )
}

/// Center navbar segment: Review split-button plus the global controls.
/// Rendered above the terminal/editor column.
///
/// `minimal` hides every control except the Windows caption cluster (which
/// renders whenever the right strip is gone) and the button that reopens a
/// collapsed sidebar: the empty start screen keeps its sidebar header but no
/// other header content. Borderless Windows
/// windows have no native caption buttons, so those must survive.
#[allow(clippy::too_many_arguments)]
pub fn render_center_segment(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_view_id: EntityId,
    left_panel_visible: bool,
    nav: NavState,
    // Traffic-light inset, used only while the sidebar is collapsed and the
    // toggle moves into this segment (see `render_left_segment`).
    left_inset: f32,
    // Home (the workspace) is showing. A full-window screen drops the
    // controls that only act on the workspace: the panel toggles.
    workspace_controls: bool,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    account_logged_in: bool,
    attention_count: usize,
    unread_automation_results: usize,
    attention_bell_open: bool,
    window_maximized: bool,
    right_panel_shown: bool,
    minimal: bool,
    // Top-level workspace tabs for the header row. `None` (and `minimal`)
    // keeps the old empty spacer: no workspace, no tabs.
    workspace_tabs: Option<Box<dyn Element>>,
    // Marks a workspace with the issue it's linked to.
    automation_pill: Option<Box<dyn Element>>,
    // Agent plan usage, beside the attention bell.
    usage_chip: Option<Box<dyn Element>>,
    // The creation screen is showing: the Environment overlay's open state,
    // so its show/hide toggle sits beside the attention bell (T3-style).
    creation_environment: Option<bool>,
    // The right sidebar is open and carries its own header segment (its
    // show/hide and, on Windows, the caption buttons move there).
    dock_header: bool,
    // The right column shows the Environment overlay (not the sidebar).
    environment_home: bool,
    // The Environment summary floats over the main area (sidebar open):
    // its toggle stays here after the bell, showing the active state.
    environment_floating: bool,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0);
    // Dev edition marker: visible on every header (including the minimal
    // empty-screen row) so a dev build never looks like the installed app.
    // Never rendered in the Release edition.
    if let Some(badge) = render_dev_badge(ui_font, theme) {
        // Inset from the sidebar edge: with the panel up this segment has
        // no left padding, so the pill would sit on the chrome line.
        let badge = if left_panel_visible {
            Container::new(badge).with_margin_left(10.0).finish()
        } else {
            badge
        };
        row = row.with_child(badge);
    }
    // Also on the empty start screen: a collapsed sidebar can be reopened.
    if !left_panel_visible {
        // The left segment is gone with the panel (collapsed, or a
        // full-window screen), so the controls move here — the same buttons
        // in the same spot right after the traffic lights.
        row = row.with_child(nav_cluster(
            ui_font,
            theme,
            workspace_view_id,
            nav,
            header_mouse_state,
        ));
    }
    if !minimal {
        if let Some(tabs) = workspace_tabs {
            // Reserve the toolbar first, then give the tab area all remaining
            // width. Inside it, only the strip flexes: it takes its intrinsic
            // width until it reaches the space left by the fixed add button.
            // Do not put an Expanded spacer beside the strip; WarpUI divides
            // flex space between them and would start scrolling at half width.
            let tab_area = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(6.0)
                .with_child(Shrinkable::new(1.0, tabs).finish())
                .with_child(
                    SavePosition::new(
                        new_workspace_tab_button(
                            theme,
                            workspace_view_id,
                            header_mouse_state("workspace_tab_new"),
                        ),
                        NEW_TAB_BUTTON_POSITION,
                    )
                    .finish(),
                )
                .finish();
            row = row.with_child(Expanded::new(1.0, tab_area).finish());
        } else {
            row = row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
        }
        if let Some(pill) = automation_pill {
            row = row.with_child(pill);
        }
        if let Some(chip) = usage_chip {
            row = row.with_child(chip);
        }
        row = row.with_child(render_attention_bell(
            ui_font,
            theme,
            workspace_view_id,
            header_mouse_state("attention_bell"),
            attention_count,
            unread_automation_results,
            attention_bell_open,
        ));
        if let Some(environment_open) = creation_environment {
            row = row.with_child(toolbar_button(
                theme,
                workspace_view_id,
                header_mouse_state("creation_environment"),
                AppIcon::PanelTopOpen,
                environment_open,
                WorkspaceAction::ToggleCreationEnvironment,
            ));
        }
    }

    // Signing in lives in the rail's account menu (the local mode card), not
    // the header.
    let _ = account_logged_in;
    if !minimal && workspace_controls && creation_environment.is_none() {
        if dock_header {
            // The sidebar is open and carries its own header: the overlay
            // toggle moves here, right after the bell (active while the
            // summary floats over the main area). The sidebar toggle
            // stays in the dock header.
            row = row.with_child(toolbar_button(
                theme,
                workspace_view_id,
                header_mouse_state("toggle_environment_overlay"),
                AppIcon::PanelTopOpen,
                environment_floating,
                WorkspaceAction::ToggleEnvironmentOverlay,
            ));
        } else {
            // Show/hide for the Environment overlay and for the right
            // sidebar: two controls, two surfaces. The creation screen
            // has its own overlay button instead.
            for button in panel_toggles(
                theme,
                workspace_view_id,
                header_mouse_state,
                (right_panel_shown && environment_home)
                    || (environment_floating && right_panel_shown && !environment_home),
                right_panel_shown && !environment_home,
            ) {
                row = row.with_child(button);
            }
        }
    }

    if minimal {
        // Nothing else is in the row to push the caption buttons to the
        // right edge, where they belong on every screen.
        row = row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    }

    #[cfg(windows)]
    if !dock_header {
        row = row.with_child(render_caption_cluster(
            theme,
            workspace_view_id,
            header_mouse_state,
            window_maximized,
        ));
    }
    #[cfg(not(windows))]
    let _ = window_maximized;

    let padding_left = if left_panel_visible { 0.0 } else { left_inset };
    navbar_segment(theme, row.finish(), padding_left, 12.0, None, None)
}

/// Windows caption cluster (minimize / maximize / close). Windows-only:
/// other platforms draw native controls, and an Empty placeholder would
/// expand to fill the row and displace its siblings.
#[cfg(windows)]
fn render_caption_cluster(
    theme: &Theme,
    workspace_view_id: EntityId,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    window_maximized: bool,
) -> Box<dyn Element> {
    Container::new(render_caption_buttons(
        theme,
        workspace_view_id,
        header_mouse_state,
        window_maximized,
    ))
    .with_padding_left(8.0)
    .finish()
}

enum Side {
    Left,
    Right,
}

/// One strip of the segmented navbar: fixed header height, sidebar chrome
/// background, and an optional side border continuing the
/// adjacent panel's demarcation line through the navbar.
fn navbar_segment(
    theme: &Theme,
    content: Box<dyn Element>,
    padding_left: f32,
    padding_right: f32,
    side: Option<Side>,
    bg: Option<ColorU>,
) -> Box<dyn Element> {
    let mut container = Container::new(content)
        .with_padding_left(padding_left)
        .with_padding_right(padding_right);
    container = match side {
        Some(Side::Left) => {
            container.with_border(Border::left(1.0).with_border_color(theme.border()))
        }
        Some(Side::Right) => {
            container.with_border(Border::right(1.0).with_border_color(theme.border()))
        }
        None => container,
    };
    // NOTE: no bottom rule and no separate hairline strip: a background
    // Container sizes to its available width, which is unbounded while the
    // Resizable measures us — it would report (and paint) infinite width and
    // trip the scene validator.
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                ConstrainedBox::new(container.finish())
                    .with_height(HEADER_BAR_HEIGHT)
                    .finish(),
            )
            .finish(),
    )
    .with_background_color(bg.unwrap_or_else(|| theme.app_rail_background()))
    .finish()
}

pub(crate) fn dev_badge_visible_for_edition(edition: dragent_paths::Edition) -> bool {
    edition == dragent_paths::Edition::Dev
}

/// Dev-edition marker: a small "DEV" pill at the start of the header so a
/// dev build never looks like the installed app. Never rendered in Release:
/// gated on the compile-time edition, not a runtime flag.
pub(crate) fn render_dev_badge(ui_font: FamilyId, theme: &Theme) -> Option<Box<dyn Element>> {
    if !dev_badge_visible_for_edition(dragent_paths::edition()) {
        return None;
    }
    Some(
        Container::new(
            Text::new(
                "DEV".to_string(),
                ui_font,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.accent_ink())
            .finish(),
        )
        .with_border(Border::all(1.0).with_border_color(theme.accent))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .with_padding_top(2.0)
        .with_padding_bottom(2.0)
        .finish(),
    )
}

pub const LAYOUT_MENU_TAG: &str = "workspace_layout_menu";

pub(crate) fn account_menu_row(
    label: &str,
    icon: AppIcon,
    action: WorkspaceAction,
    accent: bool,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let label = label.to_string();
    Hoverable::new(mouse_state, move |state| {
        let fg = if accent {
            theme_owned.accent
        } else {
            theme_owned.main_text()
        };
        let bg = if state.is_hovered() {
            theme_owned.surface_3()
        } else {
            ColorU::new(0, 0, 0, 0)
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(icon, fg, 14.0))
                .with_child(Box::new(
                    Text::new(label.clone(), ui_font, crate::theme::type_scale::body())
                        .with_color(fg),
                ))
                .finish(),
        )
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_background_color(bg)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ectx, _, _| ectx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

fn render_sign_in_button(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    Hoverable::new(mouse_state, move |state| {
        let border = if state.is_hovered() {
            theme.accent
        } else {
            theme.outline()
        };
        let color = if state.is_hovered() {
            theme.accent
        } else {
            theme.main_text()
        };
        Container::new(Box::new(
            Text::new(
                crate::i18n::translate("workspace.header.sign-in", "Sign in"),
                ui_font,
                crate::theme::type_scale::body(),
            )
            .with_color(color),
        ))
        .with_border(Border::all(1.0).with_border_color(border))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, WorkspaceAction::SignInFromHeader);
    })
    .finish()
}

/// Bordered `+` action pinned directly after the workspace-tab strip: a
/// fixed header control outside the tab scroll state, so creating a tab
/// never requires scrolling. Full header height like the chips, with its
/// own outline so it reads as an action rather than another tab. It opens
/// the new-tab menu (a terminal, or the Dragent command line), anchored
/// under it by its saved position.
fn new_workspace_tab_button(
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    Box::new(
        Hoverable::new(mouse_state, move |state| {
            let hovered = state.is_hovered();
            let color = if hovered {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            ConstrainedBox::new(
                Container::new(Align::new(render_icon(AppIcon::Plus, color, 13.0)).finish())
                    .with_background_color(if hovered {
                        theme.surface_2()
                    } else {
                        ColorU::transparent_black()
                    })
                    .with_border(Border::all(1.0).with_border_color(if hovered {
                        theme.accent
                    } else {
                        theme.button_border()
                    }))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                    .finish(),
            )
            // Square, a fixed size centred in the bar.
            .with_width(26.0)
            .with_height(26.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx
                .dispatch_typed_action_for(workspace_view_id, WorkspaceAction::ToggleNewTabPicker);
        }),
    )
}

/// Where the right sidebar's show/hide button was drawn.
pub(crate) const DOCK_TOGGLE_POSITION: &str = "dock_sidebar_toggle";

/// The right sidebar's own header, in the top bar above it: expand (with a
/// file open) and show/hide for the whole sidebar. The top bar is cut in
/// two at the sidebar's edge.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_dock_segment(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_view_id: EntityId,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    // The page's own tabs (back, Files | Search…) with their width, so they
    // sit straight over the column they switch.
    leading: Option<(Box<dyn Element>, f32)>,
    expanded: Option<bool>,
    window_maximized: bool,
    left_inset: f32,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0);
    let has_leading = leading.is_some();
    // The tabs take the room the buttons leave, at their own width; past
    // that they scroll sideways (the caller wraps them in a scroller) and
    // the buttons on the right stay in view, like the main tabs and +.
    // The strip is the only flexible child of its area: an Expanded beside
    // it would split the space and start scrolling at half width.
    let mut area = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max);
    if let Some((tabs, _width)) = leading {
        area = area.with_child(Shrinkable::new(1.0, tabs).finish());
    }
    row = row.with_child(Expanded::new(1.0, area.finish()).finish());
    if let Some(expanded) = expanded {
        row = row.with_child(toolbar_button(
            theme,
            workspace_view_id,
            header_mouse_state("dock_expand"),
            if expanded {
                AppIcon::PanelRestore
            } else {
                AppIcon::PanelMaximize
            },
            expanded,
            WorkspaceAction::ToggleEditorExpanded,
        ));
    }
    // Only the sidebar toggle lives here: the Environment overlay toggle
    // sits in the center segment after the bell while the sidebar is open.
    row = row.with_child(
        SavePosition::new(
            right_sidebar_toggle(theme, workspace_view_id, header_mouse_state, true),
            DOCK_TOGGLE_POSITION,
        )
        .finish(),
    );
    #[cfg(windows)]
    {
        row = row.with_child(render_caption_cluster(
            theme,
            workspace_view_id,
            header_mouse_state,
            window_maximized,
        ));
    }
    #[cfg(not(windows))]
    let _ = window_maximized;
    let padding_left = if has_leading { 0.0 } else { 8.0 };
    navbar_segment(
        theme,
        row.finish(),
        padding_left + left_inset,
        12.0,
        Some(Side::Left),
        None,
    )
}

/// Show/hide for the Environment overlay (the summary card) and, beside it,
/// for the right sidebar (Files or Changes with the editor).
fn panel_toggles(
    theme: &Theme,
    workspace_view_id: EntityId,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    overlay_shown: bool,
    sidebar_shown: bool,
) -> [Box<dyn Element>; 2] {
    [
        toolbar_button(
            theme,
            workspace_view_id,
            header_mouse_state("toggle_environment_overlay"),
            AppIcon::PanelTopOpen,
            overlay_shown,
            WorkspaceAction::ToggleEnvironmentOverlay,
        ),
        right_sidebar_toggle(theme, workspace_view_id, header_mouse_state, sidebar_shown),
    ]
}

/// Show/hide for the right sidebar alone (the dock header's toggle).
fn right_sidebar_toggle(
    theme: &Theme,
    workspace_view_id: EntityId,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    sidebar_shown: bool,
) -> Box<dyn Element> {
    toolbar_button(
        theme,
        workspace_view_id,
        header_mouse_state("toggle_right"),
        AppIcon::LayoutRight,
        sidebar_shown,
        WorkspaceAction::ToggleRightSidebar,
    )
}

/// Where the new-tab menu hangs from.
pub(crate) const NEW_TAB_BUTTON_POSITION: &str = "header_new_tab_btn";

fn toolbar_button(
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
    icon: AppIcon,
    active: bool,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered();
        let color = if active || hovered {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let bg = if active {
            theme.fg_overlay_1()
        } else if hovered {
            theme.surface_1()
        } else {
            ColorU::transparent_black()
        };

        Container::new(icon_chip(icon, color))
            .with_background_color(bg)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

/// The minimize / maximize-restore / close cluster for the custom Windows
/// titlebar, replicating the native caption controls of a decorated window.
#[cfg(windows)]
fn render_caption_buttons(
    theme: &Theme,
    workspace_view_id: EntityId,
    header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    window_maximized: bool,
) -> Box<dyn Element> {
    let maximize_icon = if window_maximized {
        AppIcon::Restore
    } else {
        AppIcon::Maximize
    };

    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(caption_button(
            theme,
            workspace_view_id,
            header_mouse_state("caption-minimize"),
            AppIcon::Minimize,
            WorkspaceAction::MinimizeWindow,
            false,
        ))
        .with_child(caption_button(
            theme,
            workspace_view_id,
            header_mouse_state("caption-maximize"),
            maximize_icon,
            WorkspaceAction::ToggleMaximizeWindow,
            false,
        ))
        .with_child(caption_button(
            theme,
            workspace_view_id,
            header_mouse_state("caption-close"),
            AppIcon::CaptionClose,
            WorkspaceAction::CloseWindow,
            true,
        ))
        .finish()
}

/// A single Windows caption button: flat, full header height, subtle hover —
/// and the close button turns the conventional red. Uses the default arrow
/// cursor (not a pointing hand), matching native caption buttons.
#[cfg(windows)]
fn caption_button(
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
    icon: AppIcon,
    action: WorkspaceAction,
    is_close: bool,
) -> Box<dyn Element> {
    /// Native Windows 11 caption buttons are 46px wide.
    const CAPTION_BUTTON_WIDTH: f32 = 46.0;

    Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered();
        let (bg, fg) = if is_close && hovered {
            // Hover red of the native close button (Windows 11).
            (theme.ui_red(), theme.on_ui_red())
        } else if hovered {
            (theme.surface_1(), theme.main_text())
        } else {
            (ColorU::transparent_black(), theme.sub_text())
        };

        // 16px render of a caption glyph drawn at 15/24 of its viewBox ≈ the
        // native 10px glyph with a 1px hairline stroke (Windows 11 standard).
        ConstrainedBox::new(
            Container::new(Align::new(render_icon(icon, fg, ICON_SIZE_MD)).finish())
                .with_background_color(bg)
                .finish(),
        )
        .with_width(CAPTION_BUTTON_WIDTH)
        .with_height(HEADER_BAR_HEIGHT)
        .finish()
    })
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

fn icon_chip(icon: AppIcon, color: ColorU) -> Box<dyn Element> {
    Container::new(render_icon(icon, color, ICON_SIZE_MD))
        .with_padding_left(HEADER_ICON_PADDING)
        .with_padding_right(HEADER_ICON_PADDING)
        .with_padding_top(HEADER_ICON_PADDING)
        .with_padding_bottom(HEADER_ICON_PADDING)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_badge_shows_only_in_the_dev_edition() {
        // Test builds are always the Dev edition (see dragent_paths).
        assert!(dragent_paths::is_dev());
        assert!(dev_badge_visible_for_edition(dragent_paths::Edition::Dev));
        // The Release gate is compile-time, not a runtime flag: the badge
        // must never render there.
        assert!(!dev_badge_visible_for_edition(
            dragent_paths::Edition::Release
        ));
    }
}
