//! One conversation on one line; what it leaves out is in [`super::about`].

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use dragent_host::conversations::{Conversation, ConversationKey, Mark};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, SavePosition, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::ViewHandle;
use warpui_core::elements::{DispatchEventResult, EventHandler, Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::super::agent_definition::shellexpand_home;
use super::super::agent_now::{self, Press, Says};
use super::super::left_panel::{sidebar_mouse, LeftPanelAction};
use super::super::machine_sidebar::dimmed_theme;
use super::super::panel_nav::tree_lead;
use super::super::workspace_activity::{activity_mark, agent_badge_tile, TILE_SIDE};
use super::super::worktree_status::WorktreeAgentStatus;
use super::super::{custom_id, CustomAgentDefinition, InputEditor, PromptAgent};
use super::about::about_card;
use super::section::wash;
use super::{ChatListAction, ChatRow, OpenMenu, SectionAction};
use crate::icons::{render_icon, AppIcon};
use crate::shared_input::{shared_input, SharedInputOpts};
use crate::theme::Theme;

const PADDING: f32 = 8.0;
const GAP: f32 = 8.0;
/// One-line rows sit closer together than the workspaces' cards.
const ROW_GAP: f32 = 2.0;
/// Where the titles start, from the sidebar's edge.
pub(super) const TITLE_LEFT: f32 = 14.0 + PADDING + TILE_SIDE + GAP;
const AGENT_ICON: f32 = 12.0;

pub(super) struct RowLook<'a> {
    pub done: bool,
    pub now_ms: i64,
    pub ui: FamilyId,
    pub theme: &'a Theme,
    pub custom_agents: &'a [CustomAgentDefinition],
    pub mouse_states: &'a RefCell<HashMap<String, MouseStateHandle>>,
}

fn builtin(agent: &str) -> Option<PromptAgent> {
    PromptAgent::ALL
        .into_iter()
        .find(|known| known.cli() == Some(agent) || known.command_key() == agent)
}

fn custom<'a>(
    agent: &str,
    custom_agents: &'a [CustomAgentDefinition],
) -> Option<&'a CustomAgentDefinition> {
    custom_agents
        .iter()
        .find(|custom| custom_id(&custom.id) == agent)
}

pub(super) fn agent_name<'a>(
    agent: &'a str,
    custom_agents: &'a [CustomAgentDefinition],
) -> &'a str {
    if let Some(known) = builtin(agent) {
        return known.label();
    }
    match custom(agent, custom_agents) {
        Some(custom) => &custom.name,
        None => agent.strip_prefix("custom:").unwrap_or(agent),
    }
}

pub(super) fn agent_icon(agent: &str, look: &RowLook<'_>, opacity: f32) -> Box<dyn Element> {
    use warpui_core::assets::asset_cache::AssetSource;
    use warpui_core::image_cache::CacheOption;
    if let Some(known) = builtin(agent) {
        return super::super::agent_image(known, look.theme, AGENT_ICON, opacity);
    }
    let plain = || render_icon(AppIcon::Agent, look.theme.sub_text(), AGENT_ICON);
    let image = custom(agent, look.custom_agents).and_then(|custom| custom.image.as_deref());
    match image {
        Some(path) => ConstrainedBox::new(
            warpui::elements::Image::new(
                AssetSource::LocalFile {
                    path: shellexpand_home(path),
                },
                CacheOption::BySize,
            )
            .contain()
            .with_opacity(opacity)
            .on_load_failure(plain())
            .finish(),
        )
        .with_width(AGENT_ICON)
        .with_height(AGENT_ICON)
        .finish(),
        None => plain(),
    }
}

/// Its title on one line, or its agent's name while it has none.
pub(super) fn title<'a>(
    conversation: &'a Conversation,
    custom_agents: &'a [CustomAgentDefinition],
) -> Cow<'a, str> {
    let title = conversation.title.trim();
    if title.is_empty() {
        agent_name(&conversation.agent, custom_agents).into()
    } else if title.contains(char::is_control) {
        title.replace(char::is_control, " ").into()
    } else {
        title.into()
    }
}

pub(super) fn status(mark: Mark) -> WorktreeAgentStatus {
    match mark {
        Mark::Quiet => WorktreeAgentStatus::Idle,
        Mark::Working => WorktreeAgentStatus::Working {
            label: String::new(),
        },
        Mark::NeedsYou => WorktreeAgentStatus::Permission,
        Mark::Failed => WorktreeAgentStatus::Failed,
        Mark::Unread => WorktreeAgentStatus::Review,
    }
}

pub(super) fn snoozed(conversation: &Conversation, now_ms: i64) -> bool {
    conversation
        .snoozed_until_ms
        .is_some_and(|until| until > now_ms)
}

/// "5m", "2h", "3d", "2w".
pub(super) fn short_age(at_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    let in_words = |key, english, count: i64| {
        crate::i18n::translate_fmt(key, english, &[("count", &count.to_string())])
    };
    match minutes {
        0 => crate::i18n::translate("workspace.chat_list.now", "now"),
        1..=59 => in_words("workspace.chat_list.minutes", "{count}m", minutes),
        60..=1439 => in_words("workspace.chat_list.hours", "{count}h", minutes / 60),
        1440..=10_079 => in_words("workspace.chat_list.days", "{count}d", minutes / 1440),
        _ => in_words("workspace.chat_list.weeks", "{count}w", minutes / 10_080),
    }
}

/// What a row's pointer states and positions are kept under.
pub(super) fn row_id(key: ConversationKey) -> String {
    match key {
        ConversationKey::Chat(id) => format!("chat-row-{id}"),
        ConversationKey::Terminal(pane) => format!("chat-row-pane-{pane}"),
    }
}

/// The row's ⋮, where its menu hangs.
pub(super) fn menu_anchor(key: ConversationKey) -> String {
    format!("{}-menu", row_id(key))
}

pub(super) fn render_row(
    row: &ChatRow,
    look: &RowLook<'_>,
    rename: Option<&ViewHandle<InputEditor>>,
    menu_open: bool,
) -> Box<dyn Element> {
    let conversation = &row.conversation;
    let key = conversation.key;
    let theme = if row.offline {
        dimmed_theme(look.theme)
    } else {
        *look.theme
    };
    let (title_color, icon_opacity) = match (row.offline, look.done) {
        (true, _) => (theme.main_text(), 0.45),
        (false, true) => (theme.sub_text(), 0.7),
        (false, false) => (theme.main_text(), 1.0),
    };
    let ui = look.ui;
    let text = |text: String, size: f32, color: ColorU| -> Box<dyn Element> {
        Text::new(text, ui, crate::theme::text_size(size))
            .with_color(color)
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish()
    };

    let tile = agent_badge_tile(
        agent_icon(&conversation.agent, look, icon_opacity),
        theme.surface_2(),
        &WorktreeAgentStatus::Idle,
        &theme,
    );
    let heading = match rename {
        Some(editor) => shared_input(
            &theme,
            editor,
            SharedInputOpts {
                height: Some(crate::theme::scaled(TILE_SIDE + 3.0)),
                radius: 5.0,
                pad_left: 5.0,
                pad_right: 5.0,
                pad_top: 0.0,
                pad_bottom: 0.0,
                ..Default::default()
            },
        ),
        None => text(
            title(conversation, look.custom_agents).into_owned(),
            13.0,
            title_color,
        ),
    };
    // One thing at the end: what it is doing, else when it last did.
    let end = activity_mark(&status(conversation.mark), &theme).unwrap_or_else(|| {
        if snoozed(conversation, look.now_ms) {
            return render_icon(
                AppIcon::Asset("icons/moon.svg"),
                theme.disabled_text(),
                11.0,
            );
        }
        text(
            short_age(conversation.updated_at_ms, look.now_ms),
            10.5,
            theme.disabled_text(),
        )
    });
    let about = about_card(row, look);
    let doing = status(conversation.mark);
    let says = Some(&conversation.now)
        .filter(|_| !row.offline)
        .and_then(|now| Says::of(&doing, now, &conversation.folder));
    let asked = matches!(says, Some(Says::MayAllow(..))) && matches!(key, ConversationKey::Chat(_));
    let under: Option<Box<dyn Element>> = match (says, key) {
        (Some(Says::MayAllow(words, pass)), ConversationKey::Chat(chat)) => {
            let press = |action: ChatListAction| -> Press {
                std::rc::Rc::new(move |ctx| {
                    ctx.dispatch_typed_action(LeftPanelAction::Chats(SectionAction::Choose(action.clone())))
                })
            };
            let mouse = |button: &str| sidebar_mouse(look.mouse_states, format!("{}-{button}", row_id(key)));
            let allow = ChatListAction::Allow { chat, folder: conversation.folder.clone(), pass };
            let buttons = [
                (mouse("allow"), press(allow)),
                (mouse("open"), press(ChatListAction::Open(key))),
            ];
            Some(agent_now::question(words, buttons, ui, &theme))
        }
        (Some(Says::Doing(words)), _) => Some(text(words, 11.0, theme.disabled_text())),
        (Some(says), _) => {
            let color = WorktreeAgentStatus::Permission.mark_color(&theme);
            Some(text(says.words().to_string(), 11.0, color.unwrap_or(theme.sub_text())))
        }
        // Two lines from the start of its work to the end: rows below don't
        // jump with every step.
        (None, _) if matches!(conversation.mark, Mark::Working) && !row.offline => Some(text(
            crate::i18n::translate("workspace.work_stage.working", "Working"),
            11.0,
            theme.disabled_text(),
        )),
        _ => None,
    };

    let id = row_id(key);
    let more_mouse = sidebar_mouse(look.mouse_states, menu_anchor(key));
    let active = row.active;
    let renaming = rename.is_some();
    let name = title(conversation, look.custom_agents).into_owned();
    let card = Hoverable::new(sidebar_mouse(look.mouse_states, id), move |state| {
        let hovered = state.is_hovered();
        let mut first = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(GAP)
            .with_child(tile)
            .with_child(Expanded::new(1.0, heading).finish());
        first = first.with_child(end);
        if (hovered || menu_open) && !renaming {
            first = first.with_child(more_button(key, more_mouse, menu_open, &theme));
        }
        let mut lines = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(if asked { 4.0 } else { 0.0 })
            .with_child(first.finish());
        if let Some(under) = under {
            lines = lines.with_child(Container::new(under).with_padding_left(TILE_SIDE + GAP).finish());
        }
        let card = Container::new(lines.finish())
        .with_background_color(wash(active || hovered || menu_open, &theme))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_border(Border::all(1.0).with_border_color(if asked {
            agent_now::waiting_border(&theme)
        } else {
            ColorU::transparent_black()
        }))
        .with_padding_left(PADDING - 1.0)
        .with_padding_right(PADDING - 1.0)
        .with_padding_top(4.0)
        .with_padding_bottom(if asked { 7.0 } else { 4.0 })
        .with_margin_left(tree_lead(0))
        .with_margin_right(8.0)
        .with_margin_bottom(ROW_GAP)
        .finish();
        if !hovered || menu_open || renaming {
            return card;
        }
        Stack::new()
            .with_child(card)
            .with_positioned_overlay_child(
                about,
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 0.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopLeft,
                ),
            )
            .finish()
    })
    .with_defer_events_to_children()
    .with_cursor(Cursor::PointingHand)
    .on_right_click(move |ctx, _, _| {
        if !renaming {
            ctx.dispatch_typed_action(LeftPanelAction::Chats(SectionAction::ToggleMenu(
                OpenMenu::Row(key),
            )));
        }
    })
    .on_click(move |ctx, _, _| {
        if !renaming {
            ctx.dispatch_typed_action(LeftPanelAction::Chats(SectionAction::Choose(
                ChatListAction::Open(key),
            )));
        }
    })
    .finish();
    let card = match key {
        ConversationKey::Chat(id) if !renaming => {
            crate::agent::file_drag::draggable_chat(card, id, name)
        }
        _ => card,
    };
    EventHandler::new(card)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish()
}

fn more_button(
    key: ConversationKey,
    mouse: MouseStateHandle,
    open: bool,
    theme: &Theme,
) -> Box<dyn Element> {
    let color = if open {
        theme.main_text()
    } else {
        theme.disabled_text()
    };
    let button = Hoverable::new(mouse, move |_| {
        ConstrainedBox::new(Align::new(render_icon(AppIcon::DotsVertical, color, 12.0)).finish())
            .with_width(14.0)
            .with_height(TILE_SIDE)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(LeftPanelAction::Chats(SectionAction::ToggleMenu(
            OpenMenu::Row(key),
        )));
    })
    .finish();
    SavePosition::new(button, &menu_anchor(key)).finish()
}
