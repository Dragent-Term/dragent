//! Header dropdown menus.
//!
//! Responsible for: review/layout/account/attention menu overlays and rows.
//! Moved verbatim; same behavior.

//! Global workspace title bar — toolbar, search, settings, and account controls.

use dragent_workspace_model::{AttentionItemId, BuiltInLayout};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, MainAxisAlignment, MainAxisSize, OffsetPositioning, ParentElement,
    PositionedElementAnchor, PositionedElementOffsetBounds, SavePosition, Shrinkable, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{EntityId, ViewHandle};
use warpui_core::elements::{Clipped, DispatchEventResult, EventHandler};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon, ICON_SIZE_MD};
use crate::theme::{
    Theme, HEADER_BAR_HEIGHT, HEADER_ICON_PADDING, HEADER_SEARCH_MAX_WIDTH, TAB_BAR_BORDER_HEIGHT,
};

use super::execution_workspace::AttentionOverlayEntry;
use super::{InputEditor, WorkspaceAction};

/// Left navbar segment: sidebar toggle only. Rendered above the left
/// panel so the sidebar's right demarcation line passes straight through
/// the navbar instead of stopping below it.
/// Non-interactive progress row for a headless Review action in flight.
/// The existing 12-frame spinner, same asset family as the rest of the app.
fn review_menu_progress(ui_font: FamilyId, theme: &Theme, label: &str) -> Box<dyn Element> {
    let frame = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
        / 100) as usize
        % crate::icons::SPINNER_FRAMES;
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(8.0)
            .with_child(crate::icons::render_spinner(frame, theme.main_text(), 13.0))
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
            .finish(),
    )
    .with_background_color(theme.surface_2())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish()
}

/// Headless result line under the actions (success notice or error).
fn review_menu_note(
    ui_font: FamilyId,
    theme: &Theme,
    message: &str,
    color: ColorU,
) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(
                        message.to_string(),
                        ui_font,
                        crate::theme::type_scale::small(),
                    )
                    .with_color(color)
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
                )
                .finish(),
            )
            .finish(),
    )
    .with_background_color(theme.surface_2())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish()
}

fn layout_icon(layout: BuiltInLayout) -> AppIcon {
    match layout {
        BuiltInLayout::Shape => AppIcon::MessageSquare,
        BuiltInLayout::Coordinate => AppIcon::Grid,
        BuiltInLayout::Develop => AppIcon::Code,
        BuiltInLayout::Review => AppIcon::Eye,
        BuiltInLayout::Focus => AppIcon::Maximize,
    }
}

use dragent_workspace_model::LayoutTemplate;

pub fn layout_menu_overlay(
    active_layout: BuiltInLayout,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
    mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
    agentic_workspace_enabled: bool,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let layouts = [
        BuiltInLayout::Shape,
        BuiltInLayout::Coordinate,
        BuiltInLayout::Develop,
        BuiltInLayout::Review,
        BuiltInLayout::Focus,
    ];
    let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for layout in layouts {
        // Shape, Coordinate and Review belong to the earlier work item
        // workflow (Teams replace it): only shown to those who kept it on.
        if !agentic_workspace_enabled
            && matches!(
                layout,
                BuiltInLayout::Shape | BuiltInLayout::Coordinate | BuiltInLayout::Review
            )
        {
            continue;
        }
        let key = match layout {
            BuiltInLayout::Shape => "layout_shape",
            BuiltInLayout::Coordinate => "layout_coordinate",
            BuiltInLayout::Develop => "layout_develop",
            BuiltInLayout::Review => "layout_review",
            BuiltInLayout::Focus => "layout_focus",
        };
        rows = rows.with_child(layout_menu_row(
            layout,
            layout == active_layout,
            // Work-item layouts remain visible as future destinations, but
            // only Develop is currently clickable. A dedicated launcher will
            // own entry into Shape/Coordinate/Review.
            layout == BuiltInLayout::Develop,
            theme,
            ui_font,
            view_id,
            mouse_state(key),
            crate::i18n::intern_label(crate::i18n::translate("workspace.panel_nav.soon", "Soon")),
        ));
    }

    let menu = ConstrainedBox::new(
        Container::new(rows.finish())
            .with_background_color(theme.popover_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .with_padding_left(5.0)
            .with_padding_right(5.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .finish(),
    )
    .with_width(292.0)
    .finish();

    let catcher = EventHandler::new(
        Container::new(Empty::new().finish())
            .with_background_color(ColorU::new(0, 0, 0, 0))
            .finish(),
    )
    .on_left_mouse_down(move |event_ctx, _, _| {
        event_ctx.dispatch_typed_action_for(view_id, WorkspaceAction::CloseLayoutMenu);
        DispatchEventResult::StopPropagation
    })
    .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        LAYOUT_MENU_TAG,
        vec2f(0.0, 6.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::BottomLeft,
        ChildAnchor::TopLeft,
    );
    (menu, catcher, offset)
}

fn layout_menu_row(
    layout: BuiltInLayout,
    active: bool,
    enabled: bool,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
    mouse_state: MouseStateHandle,
    locked_label: &'static str,
) -> Box<dyn Element> {
    let template = LayoutTemplate::built_in(layout);
    let theme_owned = *theme;
    let row = Hoverable::new(mouse_state, move |state| {
        let foreground = if enabled {
            theme_owned.main_text()
        } else {
            theme_owned.disabled_text()
        };
        let background = if state.is_hovered() && enabled {
            theme_owned.surface_3()
        } else if active {
            theme_owned.fg_overlay_1()
        } else {
            ColorU::transparent_black()
        };
        let trailing: Box<dyn Element> = if active {
            render_icon(AppIcon::Check, theme_owned.accent, 13.0)
        } else if !enabled {
            Text::new(
                locked_label.to_string(),
                ui_font,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme_owned.disabled_text())
            .finish()
        } else {
            Empty::new().finish()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(9.0)
                .with_child(render_icon(layout_icon(layout), foreground, 15.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Start)
                            .with_spacing(2.0)
                            .with_child(
                                Text::new(
                                    template.name.clone(),
                                    ui_font,
                                    crate::theme::type_scale::body(),
                                )
                                .with_color(foreground)
                                .finish(),
                            )
                            .with_child(
                                Text::new(
                                    template.description.clone(),
                                    ui_font,
                                    crate::theme::type_scale::caption(),
                                )
                                .with_color(if enabled {
                                    theme_owned.sub_text()
                                } else {
                                    theme_owned.disabled_text()
                                })
                                .finish(),
                            )
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(trailing)
                .finish(),
        )
        .with_padding_left(9.0)
        .with_padding_right(9.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .with_background_color(background)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
    });

    if enabled {
        row.with_cursor(Cursor::PointingHand)
            .on_click(move |event_ctx, _, _| {
                event_ctx.dispatch_typed_action_for(
                    view_id,
                    WorkspaceAction::SelectWorkspaceLayout(layout),
                );
            })
            .finish()
    } else {
        row.finish()
    }
}

/// SavePosition tag the attention bell dropdown anchors to.
pub const ATTENTION_BELL_TAG: &str = "workspace_attention_bell";

/// Navbar bell with an open-request count badge. Always visible so the
/// human notices new approvals/answers from any screen; the badge only
/// appears while something needs them.
pub fn render_attention_bell(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
    open_count: usize,
    unread_results: usize,
    bell_open: bool,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let count = open_count + unread_results;
    let count_label = if count > 99 {
        "99+".to_string()
    } else {
        count.to_string()
    };
    // Someone blocked on an answer is urgent; a result to read isn't.
    let badge_color = if open_count > 0 {
        theme.ui_red()
    } else {
        theme.accent
    };
    let button = Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered();
        let urgent = count > 0;
        let icon_color = if urgent {
            badge_color
        } else if bell_open || hovered {
            theme_owned.main_text()
        } else {
            theme_owned.sub_text()
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(AppIcon::Inbox, icon_color, 13.0));
        if urgent {
            row = row.with_child(
                Container::new(
                    Text::new(
                        count_label.clone(),
                        ui_font,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(badge_color)
                    .finish(),
                )
                .with_padding_left(5.0)
                .with_padding_right(5.0)
                .with_padding_top(1.0)
                .with_padding_bottom(1.0)
                .with_border(Border::all(1.0).with_border_color(badge_color))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish(),
            );
        }
        Container::new(row.finish())
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_background_color(if bell_open {
                theme_owned.fg_overlay_1()
            } else if hovered {
                theme_owned.surface_1()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| {
        event_ctx.dispatch_typed_action_for(
            workspace_view_id,
            WorkspaceAction::ToggleWorkspaceAttentionBell,
        );
    })
    .finish();
    SavePosition::new(button, ATTENTION_BELL_TAG).finish()
}

/// An automation result nobody has opened yet, as a row in the bell's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationNotice {
    pub run_id: String,
    pub automation_id: String,
    pub name: String,
    /// How the run ended and how long ago: `Failed · 5m`.
    pub detail: String,
}

/// How many automation results the list shows; the rest are in the inbox.
pub(crate) const MAX_AUTOMATION_NOTICES: usize = 6;

/// Attention dropdown: the request list and unread automation results, or the
/// selected request's detail card, with its own quick-resolve actions (approve/answer/always-allow) for
/// fast turnaround from any screen. The Coordinate rail's equivalent buttons
/// were removed — Coordinate is read-only now — but this popover keeps its
/// own resolve path deliberately, since it has capabilities (free-text
/// answers and standing tool approval) without opening the dormant work-item
/// surface. Anchored under the navbar bell; a click anywhere else dismisses.
#[allow(clippy::too_many_arguments)]
pub fn attention_menu_overlay(
    entries: &[AttentionOverlayEntry],
    automations: &[AutomationNotice],
    selected: Option<AttentionItemId>,
    response_editor: &ViewHandle<InputEditor>,
    response_text: &str,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let catcher = EventHandler::new(
        Container::new(Empty::new().finish())
            .with_background_color(ColorU::new(0, 0, 0, 0))
            .finish(),
    )
    .on_left_mouse_down(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleWorkspaceAttentionBell);
        DispatchEventResult::StopPropagation
    })
    .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        ATTENTION_BELL_TAG,
        vec2f(0.0, 6.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::BottomRight,
        ChildAnchor::TopRight,
    );
    if let Some(selected_id) = selected {
        if let Some(entry) = entries.iter().find(|entry| entry.item.id == selected_id) {
            let card = super::execution_workspace::attention_popover_card(
                entry,
                entries.len(),
                response_editor,
                response_text,
                view_id,
                theme,
                ui_font,
            );
            return (card, catcher, offset);
        }
    }
    let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if entries.is_empty() && automations.is_empty() {
        rows = rows.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.header_menus.all-caught-up-no-open-requests", "All caught up — no open requests.").to_string(),
                    ui_font,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_uniform_padding(10.0)
            .finish(),
        );
    }
    for entry in entries {
        rows = rows.with_child(attention_menu_row(entry, theme, ui_font, view_id));
    }
    for notice in automations.iter().take(MAX_AUTOMATION_NOTICES) {
        rows = rows.with_child(automation_notice_row(notice, theme, ui_font, view_id));
    }
    if automations.len() > MAX_AUTOMATION_NOTICES {
        rows = rows.with_child(automation_inbox_row(
            automations.len() - MAX_AUTOMATION_NOTICES,
            theme,
            ui_font,
            view_id,
        ));
    }
    let menu = ConstrainedBox::new(
        Container::new(rows.finish())
            .with_background_color(theme.popover_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .with_padding_left(4.0)
            .with_padding_right(4.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish(),
    )
    .with_width(380.0)
    .finish();
    (menu, catcher, offset)
}

fn attention_menu_row(
    entry: &AttentionOverlayEntry,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let item_id = entry.item.id;
    let kind = super::execution_workspace::attention_label(entry.item.kind).to_string();
    let summary = entry.item.summary.clone();
    // Row-local hover state like the Coordinate task cards (single-use
    // elements rebuild per frame; no shared key needed).
    let context = match (&entry.work_title, entry.task_title.as_deref()) {
        (Some(work), Some(task)) => format!("{work} · {task}"),
        (Some(work), None) => work.clone(),
        (None, Some(task)) => task.to_string(),
        (None, None) => super::execution_workspace::format_time(entry.item.created_at_unix_ms),
    };
    let row = Hoverable::new(
        super::execution_workspace::stable_mouse(format!("bell:row:{item_id:?}")),
        move |state| {
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(2.0)
                    .with_child(
                        Text::new(summary.clone(), ui_font, crate::theme::type_scale::small())
                            .with_color(theme_owned.main_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .with_child(
                        Text::new(
                            format!("{kind} · {context}"),
                            ui_font,
                            crate::theme::type_scale::caption(),
                        )
                        .with_color(theme_owned.disabled_text())
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                    )
                    .finish(),
            )
            .with_uniform_padding(8.0)
            .with_background_color(if state.is_hovered() {
                theme_owned.surface_1()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| {
        event_ctx.dispatch_typed_action_for(
            view_id,
            WorkspaceAction::SelectWorkspaceAttentionItem {
                attention_item_id: Some(item_id),
            },
        );
    })
    .finish();
    Container::new(row)
        .with_padding_left(2.0)
        .with_padding_right(2.0)
        .with_padding_top(1.0)
        .with_padding_bottom(1.0)
        .finish()
}

/// One unread automation result. Clicking opens its automation and clears it.
fn automation_notice_row(
    notice: &AutomationNotice,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let name = notice.name.clone();
    let detail = notice.detail.clone();
    let action = WorkspaceAction::OpenAutomationNotice {
        run_id: notice.run_id.clone(),
        automation_id: notice.automation_id.clone(),
    };
    let row = Hoverable::new(
        super::execution_workspace::stable_mouse(format!("bell:automation:{}", notice.run_id)),
        move |state| {
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(render_icon(AppIcon::Clock, theme_owned.sub_text(), 13.0))
                    .with_child(
                        Expanded::new(
                            1.0,
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                                .with_spacing(2.0)
                                .with_child(
                                    Text::new(
                                        name.clone(),
                                        ui_font,
                                        crate::theme::type_scale::small(),
                                    )
                                    .with_color(theme_owned.main_text())
                                    .soft_wrap(false)
                                    .with_clip(ClipConfig::ellipsis())
                                    .finish(),
                                )
                                .with_child(
                                    Text::new(
                                        crate::i18n::translate_fmt("workspace.header_menus.automation-detail", "Automation · {detail}", &[("detail", detail.as_str())]),
                                        ui_font,
                                        crate::theme::type_scale::caption(),
                                    )
                                    .with_color(theme_owned.disabled_text())
                                    .soft_wrap(false)
                                    .with_clip(ClipConfig::ellipsis())
                                    .finish(),
                                )
                                .finish(),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .with_uniform_padding(8.0)
            .with_background_color(if state.is_hovered() {
                theme_owned.surface_1()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| {
        event_ctx.dispatch_typed_action_for(view_id, action.clone());
    })
    .finish();
    Container::new(row)
        .with_padding_left(2.0)
        .with_padding_right(2.0)
        .with_padding_top(1.0)
        .with_padding_bottom(1.0)
        .finish()
}

/// More unread results than the list shows: the way to the rest.
fn automation_inbox_row(
    more: usize,
    theme: &Theme,
    ui_font: FamilyId,
    view_id: EntityId,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let row = Hoverable::new(
        super::execution_workspace::stable_mouse("bell:automation-inbox".to_string()),
        move |state| {
            Container::new(
                Text::new(
                    crate::i18n::translate_fmt("workspace.header_menus.more-in-inbox", "{count} more in the Automations inbox", &[("count", &more.to_string())]),
                    ui_font,
                    crate::theme::type_scale::small(),
                )
                .with_color(if state.is_hovered() {
                    theme_owned.main_text()
                } else {
                    theme_owned.sub_text()
                })
                .finish(),
            )
            .with_uniform_padding(8.0)
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| {
        event_ctx.dispatch_typed_action_for(view_id, WorkspaceAction::OpenAutomationInbox);
    })
    .finish();
    Container::new(row)
        .with_padding_left(2.0)
        .with_padding_right(2.0)
        .finish()
}

use super::header::{account_menu_row, LAYOUT_MENU_TAG};
