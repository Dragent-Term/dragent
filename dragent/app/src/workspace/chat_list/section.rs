//! Drawing the Chats section: its heading, the newest rows, and Done.

use std::cell::RefCell;
use std::collections::HashMap;

use dragent_host::conversations::ConversationKey;
use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement, SavePosition, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::ViewHandle;
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::super::left_panel::{sidebar_mouse, LeftPanelAction};
use super::super::machine_sidebar::{keeps_project, MachineFilter};
use super::super::panel_nav::{section_heading, SECTION_ARROW, SECTION_ICON};
use super::super::panel_tabs::contains_lowercased;
use super::super::{CustomAgentDefinition, InputEditor};
use super::menu::PROJECTS_ANCHOR;
use super::row::{agent_name, render_row, RowLook, TITLE_LEFT};
use super::state::FIRST;
use super::{ChatListAction, ChatRow, OpenMenu, Part, SectionAction, SectionState, Shown};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

pub(crate) struct SectionProps<'a> {
    pub shown: &'a Shown,
    /// Lowercased; empty shows everything.
    pub search: &'a str,
    pub folded: bool,
    pub state: &'a SectionState,
    pub filter: &'a MachineFilter,
    /// The row whose title is being typed, and where.
    pub renaming: Option<(ConversationKey, &'a ViewHandle<InputEditor>)>,
    pub custom_agents: &'a [CustomAgentDefinition],
    pub now_ms: i64,
    pub ui_font: FamilyId,
    pub theme: &'a Theme,
    pub width: f32,
    pub mouse_states: &'a RefCell<HashMap<String, MouseStateHandle>>,
}

/// The rows of one list that are drawn, and how many there are in all.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Listed<'a> {
    pub rows: Vec<&'a ChatRow>,
    pub total: usize,
}

pub(super) fn listed<'a>(
    rows: &'a [ChatRow],
    limit: usize,
    search: &str,
    filter: &MachineFilter,
    custom_agents: &[CustomAgentDefinition],
) -> Listed<'a> {
    if search.is_empty() && *filter == MachineFilter::All {
        return Listed {
            rows: rows.iter().take(limit).collect(),
            total: rows.len(),
        };
    }
    let mut listed = Listed::default();
    for row in rows {
        if on_computer(row, filter) && matches(row, search, custom_agents) {
            listed.total += 1;
            if listed.rows.len() < limit {
                listed.rows.push(row);
            }
        }
    }
    listed
}

fn on_computer(row: &ChatRow, filter: &MachineFilter) -> bool {
    match filter {
        MachineFilter::All => true,
        MachineFilter::Local => row.machine.is_none(),
        MachineFilter::Machine(_) => {
            row.machine.is_some()
                && keeps_project(filter, &row.conversation.folder.to_string_lossy())
        }
    }
}

fn matches(row: &ChatRow, search: &str, custom_agents: &[CustomAgentDefinition]) -> bool {
    search.is_empty()
        || contains_lowercased(&row.conversation.title, search)
        || contains_lowercased(&row.place, search)
        || contains_lowercased(agent_name(&row.conversation.agent, custom_agents), search)
}

/// The section, or nothing when a search finds nothing in it.
pub(crate) fn render_chats_section(props: SectionProps<'_>) -> Option<Box<dyn Element>> {
    let searching = !props.search.is_empty();
    let column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if props.folded && !searching {
        return Some(spaced(column.with_child(header(&props)), &props));
    }
    let list = |rows, part| {
        listed(
            rows,
            props.state.limit(part),
            props.search,
            props.filter,
            props.custom_agents,
        )
    };
    let rows = list(&props.shown.rows, Part::Rows);
    let done = list(&props.shown.done, Part::Done);
    if searching && rows.total + done.total == 0 {
        return None;
    }

    let mut column = column.with_child(header(&props));
    if rows.total + done.total == 0 {
        let anywhere = props.shown.rows.len() + props.shown.done.len() > 0;
        column = column.with_child(quiet_line(&props, anywhere));
    }
    column = column.with_child(
        ConstrainedBox::new(Empty::new().finish())
            .with_height(SPACE_BEFORE)
            .finish(),
    );
    column = with_rows(column, &props, &rows, Part::Rows);
    if done.total > 0 {
        let open = props.state.done_open || searching;
        column = column.with_child(done_line(&props, done.total, open));
        if open {
            column = with_rows(column, &props, &done, Part::Done);
        }
    }
    Some(spaced(column, &props))
}

/// Room between the heading's line and the first row.
const SPACE_BEFORE: f32 = 4.0;
/// Room before the Projects heading, which then stands as far from the last
/// chat as "Hidden projects" from the last project.
const SPACE_AFTER: f32 = 3.0;

fn spaced(column: Flex, props: &SectionProps<'_>) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(column.finish())
            .with_padding_bottom(SPACE_AFTER)
            .finish(),
    )
    .with_width(props.width)
    .finish()
}

fn with_rows(mut column: Flex, props: &SectionProps<'_>, listed: &Listed<'_>, part: Part) -> Flex {
    let look = RowLook {
        done: part == Part::Done,
        now_ms: props.now_ms,
        ui: props.ui_font,
        theme: props.theme,
        custom_agents: props.custom_agents,
        mouse_states: props.mouse_states,
    };
    for row in &listed.rows {
        let key = row.conversation.key;
        let editor = props
            .renaming
            .and_then(|(renamed, editor)| (renamed == key).then_some(editor));
        let menu_open = props.state.menu == Some(OpenMenu::Row(key));
        column = column.with_child(render_row(row, &look, editor, menu_open));
    }
    let limit = props.state.limit(part);
    let (more, fewer) = (listed.total > limit, limit > FIRST && listed.total > FIRST);
    if more || fewer {
        let mut line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        if more {
            let label = crate::i18n::translate("chat.message.show-more", "Show more");
            line = line.with_child(text_button(props, label, SectionAction::ShowMore(part)));
        }
        if fewer {
            let label = crate::i18n::translate("workspace.task_detail.show-fewer", "Show fewer");
            line = line.with_child(text_button(props, label, SectionAction::ShowFewer(part)));
        }
        column = column.with_child(
            Container::new(line.finish())
                // The words start under the titles.
                .with_padding_left(TITLE_LEFT - TEXT_BUTTON_PADDING)
                .with_padding_bottom(4.0)
                .finish(),
        );
    }
    column
}

const TEXT_BUTTON_PADDING: f32 = 6.0;

fn text_button(props: &SectionProps<'_>, label: String, action: SectionAction) -> Box<dyn Element> {
    let (ui, theme) = (props.ui_font, *props.theme);
    let mouse = sidebar_mouse(props.mouse_states, format!("chats-{action:?}"));
    Hoverable::new(mouse, move |state| {
        let color = if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        Container::new(small_text(label, ui, color))
            .with_background_color(wash(state.is_hovered(), &theme))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .with_padding_left(TEXT_BUTTON_PADDING)
            .with_padding_right(TEXT_BUTTON_PADDING)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(LeftPanelAction::Chats(action.clone()));
    })
    .finish()
}

pub(super) fn wash(hovered: bool, theme: &Theme) -> ColorU {
    if hovered {
        theme.sidebar_row_hover()
    } else {
        ColorU::transparent_black()
    }
}

fn small_text(text: String, ui: FamilyId, color: ColorU) -> Box<dyn Element> {
    Text::new(text, ui, crate::theme::type_scale::small())
        .with_color(color)
        .finish()
}

/// Clicking the heading folds the section, as the Projects heading does.
fn header(props: &SectionProps<'_>) -> Box<dyn Element> {
    let projects_open = props.state.menu == Some(OpenMenu::Projects);
    let buttons = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(header_button(
            props,
            "chats-new",
            (AppIcon::Plus, SECTION_ICON, 6.0),
            false,
            crate::i18n::translate("workspace.chat_list.new", "New chat"),
            SectionAction::Choose(ChatListAction::New),
        ))
        .with_child(
            SavePosition::new(
                header_button(
                    props,
                    "chats-new-in",
                    (AppIcon::ChevronDown, SECTION_ARROW, 6.0),
                    projects_open,
                    crate::i18n::translate(
                        "workspace.chat_list.new-in-project",
                        "New chat in a project",
                    ),
                    SectionAction::ToggleMenu(OpenMenu::Projects),
                ),
                PROJECTS_ANCHOR,
            )
            .finish(),
        );
    let row = section_heading(
        props.ui_font,
        props.theme,
        sidebar_mouse(props.mouse_states, "chats-header"),
        crate::i18n::translate("workspace.chat_list.title", "Chats"),
        props.folded && props.search.is_empty(),
        buttons,
        LeftPanelAction::Chats(SectionAction::ToggleFold),
    );
    SavePosition::new(row, crate::workspace::tour::steps::CHATS_HEADER)
        .for_single_frame()
        .finish()
}

/// `icon` is the glyph, its size, and the space on each side of it.
fn header_button(
    props: &SectionProps<'_>,
    key: &str,
    (icon, size, side): (AppIcon, f32, f32),
    active: bool,
    tooltip: String,
    action: SectionAction,
) -> Box<dyn Element> {
    let (ui, theme) = (props.ui_font, *props.theme);
    Hoverable::new(sidebar_mouse(props.mouse_states, key), move |state| {
        let color = if active {
            theme.accent
        } else if state.is_hovered() {
            theme.main_text()
        } else {
            theme.disabled_text()
        };
        let button = Container::new(render_icon(icon, color, size))
            .with_padding_left(side)
            .with_padding_right(side)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish();
        let hovered = state.is_hovered() && !active;
        super::super::ide_chrome::tooltip_below(button, hovered, tooltip, &theme, ui)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(LeftPanelAction::Chats(action.clone()));
    })
    .finish()
}

fn fold_label(
    props: &SectionProps<'_>,
    key: &str,
    label: String,
    count: usize,
    folded: bool,
    action: SectionAction,
) -> Box<dyn Element> {
    let (ui, theme) = (props.ui_font, *props.theme);
    Hoverable::new(sidebar_mouse(props.mouse_states, key), move |state| {
        let chevron = if folded {
            AppIcon::ChevronRight
        } else {
            AppIcon::ChevronDown
        };
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(chevron, theme.disabled_text(), 10.0))
            .with_child(
                Text::new(label, ui, crate::theme::type_scale::small())
                    .with_color(theme.sub_text())
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
            )
            .with_child(small_text(count.to_string(), ui, theme.disabled_text()));
        Container::new(row.finish())
            .with_background_color(wash(state.is_hovered(), &theme))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .with_uniform_padding(6.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(LeftPanelAction::Chats(action.clone()));
    })
    .finish()
}

/// Its arrow stands under the middle of the agents' tiles.
fn done_line(props: &SectionProps<'_>, count: usize, open: bool) -> Box<dyn Element> {
    let label = crate::i18n::translate("workspace.chat_list.done", "Done");
    let fold = fold_label(
        props,
        "chats-done",
        label,
        count,
        !open,
        SectionAction::ToggleDone,
    );
    Container::new(Flex::row().with_child(fold).finish())
        .with_padding_left(20.0)
        .with_padding_bottom(4.0)
        .finish()
}

fn quiet_line(props: &SectionProps<'_>, elsewhere: bool) -> Box<dyn Element> {
    let text = if elsewhere {
        crate::i18n::translate("workspace.chat_list.none-here", "No chats here")
    } else {
        crate::i18n::translate("workspace.chat_list.empty", "No chats yet")
    };
    Container::new(small_text(text, props.ui_font, props.theme.disabled_text()))
        // Under the heading's word, past its arrow.
        .with_padding_left(32.0)
        .with_padding_right(10.0)
        .with_padding_top(8.0)
        .with_padding_bottom(6.0)
        .finish()
}
