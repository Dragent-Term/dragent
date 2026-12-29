//! Workspace status rail and device-scoped port-forwarding tray.
//!
//! The rail stays compact and stable while contextual surfaces open above it.
//! Port forwarding remains deliberately separate from session sharing.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::elements::{
    ChildAnchor, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex,
    MainAxisSize, OffsetPositioning, ParentElement, PositionedElementAnchor,
    PositionedElementOffsetBounds, SavePosition, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{EntityId, ViewHandle};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::TerminalAction;
use crate::theme::{scaled, Theme};
use warpui::color::ColorU;

use super::ide_chrome::tooltip_above;
use super::language_services_tray::{self, ServiceSnapshot};
use super::{InputEditor, WorkspaceAction};

type States = RefCell<HashMap<String, MouseStateHandle>>;

pub const PORTS_BUTTON_TAG: &str = "workspace_ports_button";
/// The whole status bar: the Ports sheet spans its width, just above it.
pub const STATUS_BAR_TAG: &str = "workspace_status_bar";
/// The Ports sheet's height bounds; it starts at `PORTS_SHEET_DEFAULT`.
pub const PORTS_SHEET_MIN: f32 = 220.0;
pub const PORTS_SHEET_MAX: f32 = 900.0;
pub const PORTS_SHEET_DEFAULT: f32 = 360.0;

/// How the Ports sheet is sized and scrolled.
pub struct SheetLayout<'a> {
    /// The status bar's width last frame (the space between the sidebars).
    pub width: Option<f32>,
    pub height: f32,
    pub scroll: &'a warpui::elements::ClippedScrollStateHandle,
    /// The local-ports popover's list.
    pub local_scroll: &'a warpui::elements::ClippedScrollStateHandle,
    pub drag: &'a warpui::elements::DragResizeHandle,
}

/// The Ports tray's "Local ports" button, where its popover anchors.
const LOCAL_PORTS_BUTTON_TAG: &str = "ports_local_button_anchor";
/// The local-ports popover's width: narrow, beside the button.
const LOCAL_PORTS_POPOVER_WIDTH: f32 = 340.0;
/// Its list scrolls past this height.
const LOCAL_PORTS_POPOVER_MAX_HEIGHT: f32 = 360.0;
pub const LANGUAGE_SERVICES_BUTTON_TAG: &str = "workspace_language_services_button_anchor";

#[derive(Clone, Debug, Default)]
pub struct PortRow {
    pub id: String,
    pub port: u16,
    pub url: String,
}

/// A port a program listens on.
#[derive(Clone, Debug, Default)]
pub struct ListeningRow {
    pub port: u16,
    pub pid: u32,
    pub program: String,
    /// The workspace it belongs to (empty: external).
    pub workspace: String,
    /// Where it listens ("127.0.0.1:3000").
    pub address: String,
    /// Yours to stop (not an agent's or Dragent's own).
    pub stoppable: bool,
    /// Already forwarded (shared): no Share button.
    pub shared: bool,
    /// Stop was pressed once: the next press stops it.
    pub stop_armed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PortsSnapshot {
    pub forwards: Vec<PortRow>,
    /// Ports this window's workspaces' programs listen on, by workspace.
    pub listening: Vec<ListeningRow>,
    /// Every other listening port on this computer.
    pub external: Vec<ListeningRow>,
    /// The External ports section is unfolded.
    pub external_open: bool,
    /// The local-ports popover is open.
    pub local_open: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub git: Option<GitSnapshot>,
    pub language_services: Vec<ServiceSnapshot>,
}

#[derive(Clone, Debug, Default)]
pub struct GitSnapshot {
    pub branch: String,
    pub changed_files: u32,
    pub staged: u32,
    pub modified: u32,
    pub untracked: u32,
    pub ahead: u32,
    pub behind: u32,
    pub added: u32,
    pub deleted: u32,
    pub operation: crate::git_status::GitOperation,
}

#[allow(clippy::too_many_arguments)]
/// Height of the bars along the bottom of the window (this status bar and
/// the left sidebar's organisation footer), top rule included.
pub(crate) const BOTTOM_BAR_HEIGHT: f32 = 28.0;

pub fn render_ports_bar(
    // The agent Usage button, at the bar's left end (its popover opens up).
    usage: Option<Box<dyn Element>>,
    // The status items on the right (Stay awake, …), before Ports.
    right: Vec<Box<dyn Element>>,
    snap: &PortsSnapshot,
    ports_open: bool,
    language_services_open: bool,
    _git_tab_active: bool,
    // Whether the bar draws its own top rule (the bottom tray draws one
    // with a curved corner instead, so the bar leaves it off there).
    top_rule: bool,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let ports_state = states
        .borrow_mut()
        .entry("workspace_status_ports".into())
        .or_default()
        .clone();
    // Only forwarded ports count here; local listening ports live in the
    // tray's popover.
    let count = snap.forwards.len();
    let _ = &snap.external;
    let ports_button = Hoverable::new(ports_state, move |state| {
        let active = ports_open || state.is_hovered();
        // A small card: the mast and the open port count beside it in the
        // same quiet ink (no coloured pill), the card brightening on hover
        // and taking the accent edge while the panel is open.
        let ink = if ports_open {
            theme.accent
        } else if active {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let button = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(render_icon(AppIcon::RadioTower, ink, 13.0))
                .with_child(
                    Text::new(
                        if snap.busy {
                            "…".to_string()
                        } else {
                            count.to_string()
                        },
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(ink)
                    .finish(),
                )
                .finish(),
        )
        .with_padding_left(7.0)
        .with_padding_right(8.0)
        .with_padding_top(2.0)
        .with_padding_bottom(2.0)
        .with_background_color(if active {
            theme.surface_2()
        } else {
            theme.surface_1()
        })
        .with_border(Border::all(1.0).with_border_color(if ports_open {
            theme.accent
        } else {
            theme.outline()
        }))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish();
        tooltip_above(
            button,
            state.is_hovered(),
            if ports_open {
                crate::i18n::translate("workspace.ports_bar.hide-port-forwarding", "Hide Port Forwarding")
            } else {
                crate::i18n::translate("workspace.ports_bar.open-port-forwarding", "Open Port Forwarding")
            },
            theme,
            ui,
        )
    })
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, WorkspaceAction::TogglePortsPanel))
    .finish();
    let ports_button = SavePosition::new(ports_button, PORTS_BUTTON_TAG).finish();

    let language_services_button = SavePosition::new(
        language_services_tray::render_button(
            &snap.language_services,
            language_services_open,
            theme,
            ui,
            id,
            states,
        ),
        LANGUAGE_SERVICES_BUTTON_TAG,
    )
    .finish();

    let mut rail = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        // Ports sits at the bar's left end, just under the tray's curve.
        .with_child(ports_button);
    if let Some(usage) = usage {
        rail = rail.with_child(usage);
    }
    // Pull/push only appear when there's something to sync. The branch and
    // working-tree chips were removed: Source Control in the sidebar shows
    // both.
    if let Some(git) = snap.git.as_ref() {
        let ahead = git.ahead;
        let behind = git.behind;
        let pulling = git.operation == crate::git_status::GitOperation::Pulling;
        let pushing = git.operation == crate::git_status::GitOperation::Pushing;
        if behind > 0 || pulling {
            rail = rail.with_child(git_sync_chip(
                if pulling {
                    crate::i18n::translate("workspace.ports_bar.pulling", "↓ pulling…").to_string()
                } else {
                    format!("↓{behind}")
                },
                pulling,
                WorkspaceAction::PullActiveGitBranch,
                crate::i18n::translate("workspace.ports_bar.pull-from-origin", "Pull from origin"),
                theme,
                mono,
                id,
                states,
                "workspace_status_pull",
            ));
        }
        if ahead > 0 || pushing {
            rail = rail.with_child(git_sync_chip(
                if pushing {
                    crate::i18n::translate("workspace.ports_bar.pushing", "↑ pushing…").to_string()
                } else {
                    format!("↑{ahead}")
                },
                pushing,
                WorkspaceAction::PushActiveGitBranch,
                crate::i18n::translate("workspace.ports_bar.push-to-origin", "Push to origin"),
                theme,
                mono,
                id,
                states,
                "workspace_status_push",
            ));
        }
    }

    rail = rail
        .with_child(Expanded::new(1.0, warpui::elements::Empty::new().finish()).finish())
        .with_children(right)
        .with_child(language_services_button);

    // Fixed height, the same as the left sidebar's footer, so the two top
    // rules meet in one straight line along the bottom of the window.
    let rail = Container::new(
        ConstrainedBox::new(rail.finish())
            .with_height(BOTTOM_BAR_HEIGHT - 1.0)
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(8.0)
    .with_background_color(theme.tray_background())
    .with_border(if top_rule {
        Border::top(1.0).with_border_color(theme.outline())
    } else {
        Border::all(0.0)
    })
    .finish();

    SavePosition::new(rail, STATUS_BAR_TAG).finish()
}

#[allow(clippy::too_many_arguments)]
fn git_sync_chip(
    label: String,
    busy: bool,
    action: WorkspaceAction,
    tooltip: String,
    theme: &Theme,
    mono: FamilyId,
    id: EntityId,
    states: &States,
    state_key: &'static str,
) -> Box<dyn Element> {
    let mouse = states
        .borrow_mut()
        .entry(state_key.into())
        .or_default()
        .clone();
    Hoverable::new(mouse, move |state| {
        let chip = Container::new(
            Text::new(
                label.clone(),
                crate::fonts::ui_role(mono),
                crate::theme::type_scale::caption(),
            )
            .with_color(if busy {
                theme.accent
            } else {
                theme.main_text()
            })
            .finish(),
        )
        .with_padding_left(7.0)
        .with_padding_right(7.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .with_background_color(if state.is_hovered() {
            theme.surface_2()
        } else {
            theme.surface_1()
        })
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish();
        tooltip_above(chip, state.is_hovered(), &tooltip, theme, mono)
    })
    .with_cursor(if busy {
        Cursor::Arrow
    } else {
        Cursor::PointingHand
    })
    .on_click(move |ctx, _, _| {
        if !busy {
            ctx.dispatch_typed_action_for(id, action.clone());
        }
    })
    .finish()
}

/// Ports and language-server management expand upward from their bottom-bar
/// controls. They float above the editor rather than becoming another row in
/// its flex layout, which keeps the document viewport from jumping.
#[allow(clippy::too_many_arguments)]
pub fn render_workspace_sheet(
    snap: &PortsSnapshot,
    ports_open: bool,
    language_services_open: bool,
    layout: SheetLayout<'_>,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    port_editor: &ViewHandle<InputEditor>,
    id: EntityId,
    states: &States,
) -> Option<(Box<dyn Element>, OffsetPositioning)> {
    if ports_open {
        // Spans the bar from sidebar to sidebar, right above it, at its own
        // height (dragged from its top edge), whatever the list's length.
        let height = layout.height.clamp(PORTS_SHEET_MIN, PORTS_SHEET_MAX);
        let mut sheet = ConstrainedBox::new(render_panel(
            snap,
            height,
            &layout,
            theme,
            ui,
            mono,
            port_editor,
            id,
            states,
        ))
        .with_height(height);
        if let Some(width) = layout.width.filter(|w| *w > 0.0) {
            sheet = sheet.with_width(width);
        }
        let sheet: Box<dyn Element> = if snap.local_open {
            let popover =
                local_ports_popover(snap, layout.local_scroll, theme, ui, mono, id, states);
            let offset = OffsetPositioning::offset_from_save_position_element(
                LOCAL_PORTS_BUTTON_TAG,
                vec2f(0.0, 6.0),
                PositionedElementOffsetBounds::WindowByPosition,
                PositionedElementAnchor::BottomRight,
                ChildAnchor::TopRight,
            );
            Box::new(
                warpui::elements::Stack::new()
                    .with_child(sheet.finish())
                    .with_positioned_overlay_child(popover, offset),
            )
        } else {
            sheet.finish()
        };
        let offset = OffsetPositioning::offset_from_save_position_element(
            STATUS_BAR_TAG,
            vec2f(0.0, 0.0),
            PositionedElementOffsetBounds::WindowByPosition,
            PositionedElementAnchor::TopLeft,
            ChildAnchor::BottomLeft,
        );
        return Some((sheet, offset));
    }
    let (panel, anchor) = if language_services_open {
        (
            language_services_tray::render_tray(
                &snap.language_services,
                theme,
                ui,
                mono,
                id,
                states,
            ),
            LANGUAGE_SERVICES_BUTTON_TAG,
        )
    } else {
        return None;
    };

    let offset = OffsetPositioning::offset_from_save_position_element(
        anchor,
        vec2f(0.0, -4.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::TopRight,
        ChildAnchor::BottomRight,
    );
    Some((panel, offset))
}

#[allow(clippy::too_many_arguments)]
fn render_panel(
    snap: &PortsSnapshot,
    height: f32,
    layout: &SheetLayout<'_>,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    port_editor: &ViewHandle<InputEditor>,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let input = crate::shared_input::shared_input(
        theme,
        port_editor,
        crate::shared_input::SharedInputOpts {
            width: crate::shared_input::SharedInputWidth::Fill,
            radius: 7.0,
            // Match the terminal composer: transparent over a background-image
            // theme, and the exact theme background for an opaque theme.
            background: Some(theme.pane_surface()),
            border: Some(theme.outline()),
            pad_left: 10.0,
            pad_right: 10.0,
            pad_top: 6.0,
            pad_bottom: 6.0,
            ..Default::default()
        },
    );
    let close_state = states
        .borrow_mut()
        .entry("ports_tray_close".into())
        .or_default()
        .clone();
    let close = Hoverable::new(close_state, move |state| {
        let button = Container::new(render_icon(AppIcon::XClose, theme.sub_text(), 12.0))
            .with_uniform_padding(6.0)
            .with_background_color(if state.is_hovered() {
                theme.surface_2()
            } else {
                theme.pane_surface()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish();
        tooltip_above(button, state.is_hovered(), crate::i18n::translate("workspace.ports_bar.close-ports-tray", "Close Ports tray"), theme, ui)
    })
    .on_click(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(id, WorkspaceAction::TogglePortsPanel)
    });

    let tray_header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(9.0)
        .with_child(
            Container::new(render_icon(AppIcon::Server, theme.accent, 14.0))
                .with_uniform_padding(7.0)
                .with_background_color(theme.surface_2())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .finish(),
        )
        .with_child(
            Flex::column()
                .with_spacing(1.0)
                .with_child(
                    Text::new(crate::i18n::translate("workspace.ports_bar.port-forwarding", "Port forwarding"), ui, crate::theme::type_scale::body())
                        .with_color(theme.main_text())
                        .finish(),
                )
                .with_child(
                    Text::new(
                        crate::i18n::translate("workspace.ports_bar.expose-local-services-through-secure-workspace-u", "Expose local services through secure workspace URLs"),
                        ui,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(theme.disabled_text())
                    .finish(),
                )
                .finish(),
        )
        .with_child(Expanded::new(1.0, warpui::elements::Empty::new().finish()).finish())
        .with_child(local_ports_button(snap, theme, ui, mono, id, states))
        .with_child(Box::new(close))
        .finish();

    // The grip along the top edge: drag it to make the sheet taller or
    // shorter (only a drag changes its height, never the list).
    let grip = warpui::elements::DragResizeElement::new(
        layout.drag.clone(),
        Container::new(
            Flex::row()
                .with_main_axis_alignment(warpui::elements::MainAxisAlignment::Center)
                .with_main_axis_size(warpui::elements::MainAxisSize::Max)
                .with_child(
                    Container::new(
                        ConstrainedBox::new(warpui::elements::Empty::new().finish())
                            .with_width(38.0)
                            .with_height(4.0)
                            .finish(),
                    )
                    .with_background_color(theme.surface_3())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
                    .finish(),
                )
                .finish(),
        )
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .finish(),
        move |delta, event_ctx, _app| {
            event_ctx.dispatch_typed_action_for(id, WorkspaceAction::PortsSheetResized { delta });
        },
        None,
    )
    .finish();

    let mut top = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(tray_header)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, input).finish())
                .with_child(action_button(
                    AppIcon::Plus,
                    &if snap.busy {
                        crate::i18n::translate("workspace.ports_bar.adding", "Adding…")
                    } else {
                        crate::i18n::translate("workspace.ports_bar.forward-a-port", "Forward a Port").to_string()
                    },
                    "ports_add",
                    WorkspaceAction::CreatePortForward,
                    theme,
                    ui,
                    id,
                    states,
                ))
                .finish(),
        );

    if let Some(message) = snap.error.as_deref().or(snap.notice.as_deref()) {
        top = top.with_child(
            Text::new(message.to_string(), ui, crate::theme::type_scale::caption())
                .with_color(if snap.error.is_some() {
                    theme.ui_red()
                } else {
                    theme.sub_text()
                })
                .finish(),
        );
    }

    // Everything listed scrolls inside the sheet's height.
    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(table_header(theme, ui));
    if snap.forwards.is_empty() {
        list = list.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.ports_bar.no-forwarded-ports-enter-a-local-port-above-to-e", "No forwarded ports. Enter a local port above to expose it securely."),
                    ui,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.disabled_text())
                .finish(),
            )
            .with_padding_top(12.0)
            .with_padding_bottom(12.0)
            .finish(),
        );
    } else {
        for (index, forward) in snap.forwards.iter().enumerate() {
            list = list.with_child(port_row(forward, index, theme, ui, mono, id, states));
        }
    }
    let scrolling = warpui::elements::ClippedScrollable::vertical(
        layout.scroll.clone(),
        Container::new(list.finish())
            .with_padding_right(6.0)
            .finish(),
        warpui::elements::ScrollbarWidth::Auto,
        theme.outline().into(),
        theme.sub_text().into(),
        theme.solid_bg().into(),
    )
    .with_overlayed_scrollbar()
    .finish();

    let body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(grip)
        .with_child(
            Container::new(top.finish())
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_bottom(10.0)
                .finish(),
        )
        .with_child(
            Expanded::new(
                1.0,
                Container::new(scrolling)
                    .with_padding_left(12.0)
                    .with_padding_right(6.0)
                    .with_padding_bottom(8.0)
                    .finish(),
            )
            .finish(),
        )
        .finish();

    let _ = height;
    Container::new(body)
        .with_background_color(theme.solid_bg())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .finish()
}

fn count_badge(count: usize, busy: bool, theme: &Theme, mono: FamilyId) -> Box<dyn Element> {
    Container::new(
        Text::new(
            if busy {
                "…".into()
            } else {
                count.to_string()
            },
            crate::fonts::ui_role(mono),
            crate::theme::type_scale::tiny(),
        )
        .with_color(if count > 0 {
            theme.main_text()
        } else {
            theme.disabled_text()
        })
        .finish(),
    )
    .with_padding_left(5.0)
    .with_padding_right(5.0)
    .with_padding_top(1.0)
    .with_padding_bottom(1.0)
    .with_background_color(theme.surface_2())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
    .finish()
}

fn status_item(
    icon: AppIcon,
    label: &str,
    badge: Option<String>,
    tooltip: String,
    color: warpui::color::ColorU,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    states: &States,
) -> Box<dyn Element> {
    let state = states
        .borrow_mut()
        .entry("workspace_status_git".into())
        .or_default()
        .clone();
    let label = truncate(label, 24);
    Box::new(Hoverable::new(state, move |state| {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(icon, color, 11.0))
            .with_child(
                Text::new(label.clone(), ui, crate::theme::type_scale::caption())
                    .with_color(theme.sub_text())
                    .finish(),
            );
        if let Some(badge) = badge.as_ref() {
            row = row.with_child(
                Text::new(
                    badge.clone(),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::tiny(),
                )
                .with_color(theme.accent_ink())
                .finish(),
            );
        }
        let item = Container::new(row.finish())
            .with_padding_left(5.0)
            .with_padding_right(5.0)
            .with_padding_top(3.0)
            .with_padding_bottom(3.0)
            .finish();
        tooltip_above(item, state.is_hovered(), tooltip.clone(), theme, ui)
    }))
}

fn table_header(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(width_text(&crate::i18n::translate("workspace.ports_bar.port", "Port"), 64.0, theme.disabled_text(), ui))
        .with_child(
            Expanded::new(
                1.0,
                Text::new(crate::i18n::translate("workspace.ports_bar.forwarded-address", "Forwarded Address"), ui, crate::theme::type_scale::caption())
                    .with_color(theme.disabled_text())
                    .finish(),
            )
            .finish(),
        )
        .with_child(width_text(&crate::i18n::translate("workspace.ports_bar.status", "Status"), 68.0, theme.disabled_text(), ui))
        .with_child(width_text(&crate::i18n::translate("workspace.ports_bar.actions", "Actions"), 150.0, theme.disabled_text(), ui))
        .finish()
}

fn port_row(
    forward: &PortRow,
    index: usize,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let url = forward.url.clone();
    let open_url = url.clone();
    let close_id = forward.id.clone();
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                ConstrainedBox::new(
                    Text::new(
                        forward.port.to_string(),
                        mono,
                        crate::theme::type_scale::small(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                )
                .with_width(64.0)
                .finish(),
            )
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(
                        truncate(&url, 72),
                        mono,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                )
                .finish(),
            )
            .with_child(
                ConstrainedBox::new(
                    Text::new(crate::i18n::translate("workspace.ports_bar.forwarded", "Forwarded"), ui, crate::theme::type_scale::caption())
                        .with_color(theme.ui_green())
                        .finish(),
                )
                .with_width(68.0)
                .finish(),
            )
            .with_child(icon_button(
                AppIcon::Globe,
                &crate::i18n::translate("workspace.ports_bar.open-forwarded-address", "Open forwarded address"),
                false,
                &format!("ports_open_{index}"),
                WorkspaceAction::OpenPortForward { url: open_url },
                theme,
                ui,
                id,
                states,
            ))
            .with_child(icon_button(
                AppIcon::Copy,
                &crate::i18n::translate("workspace.ports_bar.copy-forwarded-address", "Copy forwarded address"),
                false,
                &format!("ports_copy_{index}"),
                WorkspaceAction::CopyPortForwardValue {
                    port: forward.port,
                    value: url,
                },
                theme,
                ui,
                id,
                states,
            ))
            .with_child(icon_button(
                AppIcon::XClose,
                &crate::i18n::translate("workspace.ports_bar.stop-forwarding", "Stop forwarding"),
                false,
                &format!("ports_stop_{index}"),
                WorkspaceAction::ClosePortForward {
                    forward_id: close_id,
                },
                theme,
                ui,
                id,
                states,
            ))
            .finish(),
    )
    .with_padding_top(5.0)
    .with_padding_bottom(5.0)
    .with_border(Border::top(1.0).with_border_color(theme.outline()))
    .finish()
}

/// The tray header's "Local ports" button: the ports listening on this
/// computer (workspaces first), opening the popover that lists them.
fn local_ports_button(
    snap: &PortsSnapshot,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let state = states
        .borrow_mut()
        .entry("ports_local_button".into())
        .or_default()
        .clone();
    let open = snap.local_open;
    let count = snap.listening.len() + snap.external.len();
    let button = Hoverable::new(state, move |state| {
        let hot = open || state.is_hovered();
        let button = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(
                    AppIcon::Monitor,
                    if hot {
                        theme.main_text()
                    } else {
                        theme.sub_text()
                    },
                    12.0,
                ))
                .with_child(
                    Text::new(crate::i18n::translate("workspace.ports_bar.local-ports", "Local ports"), ui, crate::theme::type_scale::caption())
                        .with_color(if hot {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        })
                        .finish(),
                )
                .with_child(count_badge(count, false, theme, mono))
                .with_child(render_icon(
                    if open {
                        AppIcon::ChevronUp
                    } else {
                        AppIcon::ChevronDown
                    },
                    theme.disabled_text(),
                    10.0,
                ))
                .finish(),
        )
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .with_background_color(if hot {
            theme.surface_2()
        } else {
            theme.pane_surface()
        })
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish();
        tooltip_above(
            button,
            state.is_hovered() && !open,
            crate::i18n::intern_label(crate::i18n::translate("workspace.ports_bar.ports-listening-here", "Ports listening on this computer")),
            theme,
            ui,
        )
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(id, WorkspaceAction::ToggleLocalPorts)
    })
    .finish();
    SavePosition::new(button, LOCAL_PORTS_BUTTON_TAG).finish()
}

/// The local-ports popover: a narrow card listing what listens on this
/// computer, the workspaces' ports first and every other one folded.
fn local_ports_popover(
    snap: &PortsSnapshot,
    scroll: &warpui::elements::ClippedScrollStateHandle,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let list = warpui::elements::ClippedScrollable::vertical(
        scroll.clone(),
        Container::new(running_here(snap, theme, ui, mono, id, states))
            .with_padding_right(6.0)
            .finish(),
        warpui::elements::ScrollbarWidth::Auto,
        theme.outline().into(),
        theme.sub_text().into(),
        theme.popover_background().into(),
    )
    .with_overlayed_scrollbar()
    .finish();
    let card = Container::new(
        ConstrainedBox::new(list)
            .with_max_height(LOCAL_PORTS_POPOVER_MAX_HEIGHT)
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(6.0)
    .with_padding_top(10.0)
    .with_padding_bottom(4.0)
    .with_background_color(theme.popover_background())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
    .finish();
    // Clicking outside closes it; clicks inside stay with the card.
    warpui_core::elements::Dismiss::new(
        ConstrainedBox::new(card)
            .with_width(LOCAL_PORTS_POPOVER_WIDTH)
            .finish(),
    )
    .on_dismiss(move |event_ctx, _app| {
        event_ctx.dispatch_typed_action_for(id, WorkspaceAction::ToggleLocalPorts);
    })
    // The outside click only closes it (it must not also reach the Local
    // ports button, which would open it again).
    .prevent_interaction_with_other_elements()
    .finish()
}

/// "Running here": each workspace's listening ports under its name (its
/// programs, its agents, a Dragent built from it), then every other port
/// on the computer, folded away.
fn running_here(
    snap: &PortsSnapshot,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let rows = &snap.listening;
    let mut section = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    section = section.with_child(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(crate::i18n::translate("workspace.ports_bar.running-here", "Running here"), ui, crate::theme::type_scale::small())
                        .with_color(theme.main_text())
                        .finish(),
                )
                .finish(),
            )
            .with_child(
                Text::new(
                    crate::i18n::translate_fmt(
                        "workspace.ports_bar.workspaces-workspace-externals-external",
                        "{workspaces} workspace · {externals} external",
                        &[("workspaces", &rows.len().to_string()), ("externals", &snap.external.len().to_string())],
                    ),
                    ui,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.disabled_text())
                .finish(),
            )
            .finish(),
    );
    if rows.is_empty() {
        section = section.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.ports_bar.nothing-listening-in-your-workspaces-start-a-dev", "Nothing listening in your workspaces. Start a dev server and it shows here."),
                    ui,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.disabled_text())
                .finish(),
            )
            .with_padding_top(8.0)
            .with_padding_bottom(6.0)
            .finish(),
        );
    }
    let mut last: Option<&str> = None;
    for row in rows {
        if last != Some(row.workspace.as_str()) {
            let count = rows.iter().filter(|r| r.workspace == row.workspace).count();
            section = section.with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(render_icon(AppIcon::Folder, theme.sub_text(), 11.0))
                        .with_child(
                            Expanded::new(
                                1.0,
                                Text::new(
                                    truncate(&row.workspace, 48),
                                    ui,
                                    crate::theme::type_scale::small(),
                                )
                                .with_color(theme.main_text())
                                .finish(),
                            )
                            .finish(),
                        )
                        .with_child(count_badge(count, false, theme, mono))
                        .finish(),
                )
                .with_padding_top(10.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
            last = Some(row.workspace.as_str());
        }
        section = section.with_child(listening_row(row, theme, ui, mono, id, states));
    }

    // Everything else on the computer, folded.
    if !snap.external.is_empty() {
        let toggle_state = states
            .borrow_mut()
            .entry("ports_external_toggle".into())
            .or_default()
            .clone();
        let open = snap.external_open;
        let count = snap.external.len();
        let toggle = Hoverable::new(toggle_state, move |state| {
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(
                        Expanded::new(
                            1.0,
                            Text::new(crate::i18n::translate("workspace.ports_bar.external-ports", "External ports"), ui, crate::theme::type_scale::caption())
                                .with_color(if state.is_hovered() {
                                    theme.main_text()
                                } else {
                                    theme.sub_text()
                                })
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(count_badge(count, false, theme, mono))
                    .with_child(render_icon(
                        if open {
                            AppIcon::ChevronDown
                        } else {
                            AppIcon::ChevronRight
                        },
                        theme.sub_text(),
                        10.0,
                    ))
                    .finish(),
            )
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .with_border(Border::top(1.0).with_border_color(theme.outline()))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ectx, _, _| {
            ectx.dispatch_typed_action_for(id, WorkspaceAction::ToggleExternalPorts)
        })
        .finish();
        section = section.with_child(Container::new(toggle).with_margin_top(8.0).finish());
        if open {
            const MAX_EXTERNAL: usize = 25;
            for row in snap.external.iter().take(MAX_EXTERNAL) {
                section = section.with_child(listening_row(row, theme, ui, mono, id, states));
            }
            if snap.external.len() > MAX_EXTERNAL {
                section = section.with_child(
                    Text::new(
                        crate::i18n::translate_fmt("workspace.ports_bar.and-count-more", "and {count} more", &[("count", &(snap.external.len() - MAX_EXTERNAL).to_string())]),
                        ui,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(theme.disabled_text())
                    .finish(),
                );
            }
        }
    }
    Container::new(section.finish())
        .with_padding_bottom(8.0)
        .finish()
}

/// One listening port: the port, the program and its address, and what
/// can be done (Stop only for programs that are yours).
fn listening_row(
    row: &ListeningRow,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let port = row.port;
    let address = format!("http://localhost:{port}");
    let mut actions = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0);
    actions = actions
        .with_child(icon_button(
            AppIcon::Globe,
            &crate::i18n::translate("workspace.ports_bar.open-in-browser", "Open in browser"),
            false,
            &format!("listen_open_{port}"),
            WorkspaceAction::NewBrowserTab {
                url: dragent_workspace_model::BrowserUrl::from_address_or_search(&address).ok(),
            },
            theme,
            ui,
            id,
            states,
        ))
        .with_child(icon_button(
            AppIcon::Copy,
            &crate::i18n::translate("workspace.ports_bar.copy-address", "Copy address"),
            false,
            &format!("listen_copy_{port}"),
            WorkspaceAction::CopyPortForwardValue {
                port,
                value: address.clone(),
            },
            theme,
            ui,
            id,
            states,
        ));
    if row.stoppable && !row.shared && !row.workspace.is_empty() {
        actions = actions.with_child(icon_button(
            AppIcon::Share,
            &crate::i18n::translate("workspace.ports_bar.share-forward-this-port", "Share (forward this port)"),
            false,
            &format!("listen_share_{port}"),
            WorkspaceAction::SharePort { port },
            theme,
            ui,
            id,
            states,
        ));
    }
    if row.stoppable {
        actions = actions.with_child(icon_button(
            AppIcon::XClose,
            if row.stop_armed {
                crate::i18n::intern_label(crate::i18n::translate("workspace.ports_bar.click-again-to-stop-it", "Click again to stop it"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("workspace.common.stop", "Stop"))
            },
            row.stop_armed,
            &format!("listen_stop_{port}"),
            WorkspaceAction::StopListeningPort { pid: row.pid },
            theme,
            ui,
            id,
            states,
        ));
    }
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(
                ConstrainedBox::new(
                    Text::new(port.to_string(), mono, crate::theme::type_scale::body())
                        .with_color(theme.main_text())
                        .with_style(
                            warpui::fonts::Properties::default()
                                .weight(warpui::fonts::Weight::Bold),
                        )
                        .finish(),
                )
                .with_width(58.0)
                .finish(),
            )
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(2.0)
                        .with_child(
                            Text::new(
                                truncate(&row.program, 34),
                                ui,
                                crate::theme::type_scale::small(),
                            )
                            .with_color(theme.main_text())
                            .finish(),
                        )
                        .with_child(
                            Text::new(
                                row.address.clone(),
                                mono,
                                crate::theme::type_scale::caption(),
                            )
                            .with_color(theme.disabled_text())
                            .finish(),
                        )
                        .finish(),
                )
                .finish(),
            )
            .with_child(actions.finish())
            .finish(),
    )
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .with_border(Border::top(1.0).with_border_color(theme.outline()))
    .finish()
}

fn action_button(
    icon: AppIcon,
    label: &str,
    key: &str,
    action: WorkspaceAction,
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let state = states.borrow_mut().entry(key.into()).or_default().clone();
    let label = label.to_string();
    Box::new(
        Hoverable::new(state, move |state| {
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(4.0)
                    .with_child(render_icon(icon, theme.sub_text(), 11.0))
                    .with_child(
                        Text::new(label.clone(), ui, crate::theme::type_scale::caption())
                            .with_color(theme.main_text())
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(7.0)
            .with_padding_right(7.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_background_color(if state.is_hovered() {
                theme.surface_2()
            } else {
                theme.surface_1()
            })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish()
        })
        .on_click(move |ectx, _, _| ectx.dispatch_typed_action_for(id, action.clone())),
    )
}

/// A row's action as an icon alone, named by its tooltip. `danger`: the
/// confirming press of a Stop (red).
#[allow(clippy::too_many_arguments)]
fn icon_button(
    icon: AppIcon,
    label: &str,
    danger: bool,
    key: &str,
    action: WorkspaceAction,
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let state = states.borrow_mut().entry(key.into()).or_default().clone();
    let label = label.to_string();
    let theme = *theme;
    Box::new(
        Hoverable::new(state, move |state| {
            let hovered = state.is_hovered();
            let (bg, fg) = if danger {
                (theme.ui_red(), theme.solid_background())
            } else if hovered {
                (theme.surface_2(), theme.main_text())
            } else {
                (warpui::color::ColorU::transparent_black(), theme.sub_text())
            };
            let button = Container::new(render_icon(icon, fg, 12.0))
                .with_uniform_padding(6.0)
                .with_background_color(bg)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish();
            tooltip_above(button, hovered, label.clone(), &theme, ui)
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ectx, _, _| ectx.dispatch_typed_action_for(id, action.clone())),
    )
}

fn width_text(
    label: &str,
    width: f32,
    color: warpui::color::ColorU,
    ui: FamilyId,
) -> Box<dyn Element> {
    ConstrainedBox::new(
        Text::new(label.to_string(), ui, crate::theme::type_scale::caption())
            .with_color(color)
            .finish(),
    )
    .with_width(width)
    .finish()
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    value
        .chars()
        .take(max.saturating_sub(1))
        .collect::<String>()
        + "…"
}
