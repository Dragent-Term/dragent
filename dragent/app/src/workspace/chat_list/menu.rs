//! The section's menus: a row's, and the projects a new chat can start in.
//! The workspace draws them over the whole window, so the sidebar never cuts
//! them off.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use dragent_host::conversations::{Conversation, ConversationKey};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
    Text,
};
use warpui::geometry::vector::vec2f;
use warpui::EntityId;
use warpui_core::elements::{DispatchEventResult, EventHandler};
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::super::left_panel::{
    sidebar_mouse, LeftPanelAction, LeftPanelView, FONT_MENU, FONT_MENU_SECTION, MENU_ICON_SIZE,
};
use super::super::panel_nav::{menu_row, menu_separator, project_badge};
use super::super::worktree_status::now_ms;
use super::row::{menu_anchor, snoozed};
use super::{ChatListAction, OpenMenu, SectionAction};
use crate::chat::snooze::{self, When};
use crate::icons::{render_icon, AppIcon};

/// Where the projects menu hangs: the arrow beside the +.
pub(super) const PROJECTS_ANCHOR: &str = "chats_new_in_btn";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Entry {
    Rename,
    NameAgain,
    MoveToDone,
    MoveOutOfDone,
    Snooze(When, DateTime<Local>),
    BringBack,
    Delete,
}

pub(super) fn entries(conversation: &Conversation, now: DateTime<Local>) -> Vec<Entry> {
    let mut entries = vec![
        Entry::Rename,
        Entry::NameAgain,
        if conversation.done {
            Entry::MoveOutOfDone
        } else {
            Entry::MoveToDone
        },
    ];
    if matches!(conversation.key, ConversationKey::Chat(_)) {
        if snoozed(conversation, now.timestamp_millis()) {
            entries.push(Entry::BringBack);
        } else {
            entries.extend(
                snooze::choices(now)
                    .into_iter()
                    .map(|(when, at)| Entry::Snooze(when, at)),
            );
        }
    }
    entries.push(Entry::Delete);
    entries
}

impl Entry {
    fn label(self) -> String {
        use crate::i18n::translate;
        match self {
            Entry::Rename => translate("workspace.view_overlays.rename", "Rename"),
            Entry::NameAgain => translate("workspace.naming.again", "Regenerate title"),
            Entry::MoveToDone => translate("workspace.chat_list.move-to-done", "Move to Done"),
            Entry::MoveOutOfDone => {
                translate("workspace.chat_list.move-out-of-done", "Move out of Done")
            }
            Entry::Snooze(when, at) => format!("{} · {}", when.label(), when.time_label(at)),
            Entry::BringBack => translate("workspace.panel_tabs.bring-back-now", "Bring back now"),
            Entry::Delete => translate("workspace.common.delete", "Delete"),
        }
    }

    fn icon(self) -> AppIcon {
        match self {
            Entry::Rename => AppIcon::Edit,
            Entry::NameAgain => AppIcon::RefreshCw,
            Entry::MoveToDone => AppIcon::Check,
            Entry::MoveOutOfDone => AppIcon::ArrowUp,
            Entry::Snooze(..) => AppIcon::SleepMoon,
            Entry::BringBack => AppIcon::Clock,
            Entry::Delete => AppIcon::Trash,
        }
    }

    pub(super) fn action(self, row: ConversationKey) -> SectionAction {
        let set_done = |done| SectionAction::Choose(ChatListAction::SetDone { row, done });
        let snooze = |until_ms| SectionAction::Choose(ChatListAction::Snooze { row, until_ms });
        match self {
            Entry::Rename => SectionAction::StartRename(row),
            Entry::NameAgain => SectionAction::Choose(ChatListAction::NameAgain(row)),
            Entry::MoveToDone => set_done(true),
            Entry::MoveOutOfDone => set_done(false),
            Entry::Snooze(_, at) => snooze(Some(at.timestamp_millis())),
            Entry::BringBack => snooze(None),
            Entry::Delete => SectionAction::Choose(ChatListAction::Delete(row)),
        }
    }

    fn is_snooze(self) -> bool {
        matches!(self, Entry::Snooze(..) | Entry::BringBack)
    }
}

/// The open menu, what closes it when clicked beside it, and where it goes.
pub(crate) fn menu_overlay(
    panel: &LeftPanelView,
    panel_id: EntityId,
) -> Option<(Box<dyn Element>, Box<dyn Element>, OffsetPositioning)> {
    let (list, offset) = match panel.chats_state.menu? {
        OpenMenu::Row(key) => {
            let row = panel
                .chats
                .rows
                .iter()
                .chain(&panel.chats.done)
                .find(|row| row.conversation.key == key)?;
            let offset = OffsetPositioning::offset_from_save_position_element(
                &menu_anchor(key),
                vec2f(0.0, 2.0),
                PositionedElementOffsetBounds::WindowByPosition,
                PositionedElementAnchor::BottomLeft,
                ChildAnchor::TopLeft,
            );
            (row_entries(panel, panel_id, &row.conversation), offset)
        }
        OpenMenu::Projects => {
            let offset = OffsetPositioning::offset_from_save_position_element(
                PROJECTS_ANCHOR,
                vec2f(0.0, 2.0),
                PositionedElementOffsetBounds::WindowByPosition,
                PositionedElementAnchor::BottomRight,
                ChildAnchor::TopRight,
            );
            let list = warpui::elements::SavePosition::new(
                projects(panel, panel_id),
                crate::workspace::tour::steps::CHAT_PROJECTS,
            )
            .for_single_frame();
            (list.finish(), offset)
        }
    };
    let theme = &panel.theme;
    let menu = Container::new(list)
        .with_uniform_padding(3.0)
        .with_background_color(theme.sidebar_menu_background())
        .with_border(Border::all(1.0).with_border_color(theme.border()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .finish();
    let menu = ConstrainedBox::new(menu)
        .with_width(crate::theme::scaled(230.0))
        .finish();
    let menu = EventHandler::new(menu)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish();
    let close = move |ctx: &mut warpui::EventContext| {
        ctx.dispatch_typed_action_for(panel_id, LeftPanelAction::Chats(SectionAction::CloseMenu));
        DispatchEventResult::StopPropagation
    };
    let scrim = EventHandler::new(
        Container::new(Align::new(Empty::new().finish()).finish())
            .with_background_color(ColorU::transparent_black())
            .finish(),
    )
    .on_left_mouse_down(move |ctx, _, _| close(ctx))
    .on_right_mouse_down(move |ctx, _, _| close(ctx))
    .finish();
    Some((menu, scrim, offset))
}

fn pick(
    panel_id: EntityId,
    action: SectionAction,
) -> impl FnMut(&mut warpui::EventContext) + 'static {
    move |ctx| ctx.dispatch_typed_action_for(panel_id, LeftPanelAction::Chats(action.clone()))
}

fn label(panel: &LeftPanelView, text: String, color: ColorU) -> Box<dyn Element> {
    Expanded::new(
        1.0,
        Text::new(text, panel.ui_font, crate::theme::text_size(FONT_MENU))
            .with_color(color)
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish(),
    )
    .finish()
}

fn caption(panel: &LeftPanelView, text: String) -> Box<dyn Element> {
    Container::new(
        Text::new(
            text,
            panel.ui_font,
            crate::theme::text_size(FONT_MENU_SECTION),
        )
        .with_color(panel.theme.sub_text())
        .finish(),
    )
    .with_padding_left(9.0)
    .with_padding_right(9.0)
    .with_padding_top(5.0)
    .with_padding_bottom(4.0)
    .finish()
}

fn row_entries(
    panel: &LeftPanelView,
    panel_id: EntityId,
    conversation: &Conversation,
) -> Box<dyn Element> {
    let theme = &panel.theme;
    let mut menu = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut in_snooze = false;
    for (index, entry) in entries(conversation, snooze::now()).into_iter().enumerate() {
        if entry.is_snooze() && !in_snooze {
            in_snooze = true;
            menu = menu.with_child(menu_separator(theme)).with_child(caption(
                panel,
                crate::i18n::translate("workspace.panel_tabs.snooze", "SNOOZE"),
            ));
        }
        let danger = entry == Entry::Delete;
        if danger {
            menu = menu.with_child(menu_separator(theme));
        }
        let (ink, icon_ink) = if danger {
            (theme.ui_red(), theme.ui_red())
        } else {
            (theme.main_text(), theme.disabled_text())
        };
        menu = menu.with_child(menu_row(
            theme,
            label(panel, entry.label(), ink),
            render_icon(entry.icon(), icon_ink, MENU_ICON_SIZE),
            danger,
            sidebar_mouse(&panel.sidebar_mouse_states, format!("chats-menu-{index}")),
            pick(panel_id, entry.action(conversation.key)),
        ));
    }
    menu.finish()
}

fn projects(panel: &LeftPanelView, panel_id: EntityId) -> Box<dyn Element> {
    let theme = &panel.theme;
    let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for project in &panel.projects {
        rows = rows.with_child(menu_row(
            theme,
            label(panel, project.label.clone(), theme.main_text()),
            project_badge(
                Path::new(&project.key),
                &project.label,
                panel.ui_font,
                theme,
            ),
            false,
            sidebar_mouse(
                &panel.sidebar_mouse_states,
                format!("chats-new-in-{}", project.key),
            ),
            pick(
                panel_id,
                SectionAction::Choose(ChatListAction::NewIn(PathBuf::from(&project.key))),
            ),
        ));
    }
    let heading = if panel.projects.is_empty() {
        crate::i18n::translate("settings.projects-page.empty-title", "No projects yet")
    } else {
        crate::i18n::translate(
            "workspace.chat_list.new-in-project",
            "New chat in a project",
        )
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(caption(panel, heading))
        .with_child(super::super::picker_list(
            theme,
            &panel.chats_state.projects_scroll,
            rows.finish(),
            crate::theme::scaled(320.0),
        ))
        .finish()
}
