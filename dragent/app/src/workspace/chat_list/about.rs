//! What a chat's one-line row leaves out: a card beside it while the
//! pointer is on the row.

use dragent_host::conversations::ConversationKey;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement, Text,
};
use warpui_core::elements::{DispatchEventResult, EventHandler};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::super::agent_now::Says;
use super::row::{agent_icon, agent_name, short_age, status, title, RowLook};
use super::ChatRow;
use crate::icons::{render_icon, AppIcon};
use crate::i18n::{translate, translate_fmt};

const ICON: f32 = 12.0;

pub(super) fn about_card(row: &ChatRow, look: &RowLook<'_>) -> Box<dyn Element> {
    let (theme, ui) = (look.theme, look.ui);
    let conversation = &row.conversation;
    let words = |words: String, size: f32, color| -> Box<dyn Element> {
        Text::new(words, ui, crate::theme::text_size(size))
            .with_color(color)
            .soft_wrap(true)
            .finish()
    };
    let line = |icon: Box<dyn Element>, said: String| -> Box<dyn Element> {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(6.0)
            .with_child(Container::new(icon).with_padding_top(1.5).finish())
            .with_child(Expanded::new(1.0, words(said, 11.0, theme.sub_text())).finish())
            .finish()
    };
    let glyph = |icon| render_icon(icon, theme.disabled_text(), ICON);

    let agent = agent_name(&conversation.agent, look.custom_agents).to_string();
    let says = Says::of(&status(conversation.mark), &conversation.now, &conversation.folder);
    let mut content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(7.0)
        .with_child(words(
            title(conversation, look.custom_agents).into_owned(),
            12.5,
            theme.main_text(),
        ))
        .with_children(says.map(|says| words(says.words().to_string(), 11.0, theme.sub_text())))
        .with_child(line(agent_icon(&conversation.agent, look, 1.0), agent))
        .with_child(line(glyph(AppIcon::Folder), row.place.clone()));
    if let Some(machine) = &row.machine {
        let said = if row.offline {
            translate_fmt(
                "workspace.chat_list.machine-offline",
                "{machine} · can't be reached",
                &[("machine", machine)],
            )
        } else {
            machine.clone()
        };
        content = content.with_child(line(glyph(AppIcon::Monitor), said));
    }
    // Says what a click opens.
    let (icon, opens) = match conversation.key {
        ConversationKey::Terminal(_) => (
            AppIcon::Terminal,
            translate("workspace.chat_list.in-terminal", "In a terminal"),
        ),
        ConversationKey::Chat(_) => (
            AppIcon::MessageSquare,
            translate("workspace.chat_list.in-chat", "In a chat"),
        ),
    };
    let opens = format!(
        "{opens} · {}",
        short_age(conversation.updated_at_ms, look.now_ms)
    );
    let content = content.with_child(line(glyph(icon), opens));

    let card = Container::new(
        ConstrainedBox::new(content.finish())
            .with_width(crate::theme::scaled(236.0))
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(12.0)
    .with_padding_top(10.0)
    .with_padding_bottom(10.0)
    .with_background_color(theme.popover_background())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
    .finish();
    EventHandler::new(card)
        .on_mouse_in(|_, _, _| DispatchEventResult::StopPropagation, None)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .on_left_mouse_up(|_, _, _| DispatchEventResult::StopPropagation)
        .finish()
}

/// The card on its own, for the screen previews.
pub(crate) fn about_preview(
    row: &ChatRow,
    ui: warpui::fonts::FamilyId,
    theme: &crate::theme::Theme,
) -> Box<dyn Element> {
    about_card(
        row,
        &RowLook {
            done: false,
            now_ms: row.conversation.updated_at_ms + 5 * 3_600_000,
            ui,
            theme,
            custom_agents: &[],
            mouse_states: &Default::default(),
        },
    )
}
