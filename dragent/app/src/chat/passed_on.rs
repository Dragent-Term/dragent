//! A message another agent, a team or an automation wrote to the agent: one
//! line across the conversation, whole when clicked. A bubble is the
//! person's own.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Flex, MainAxisAlignment, MainAxisSize, ParentElement, Shrinkable,
};
use warpui_core::scene::Border;

use super::actions::ChatAction;
use super::view::{clickable, ink, line_text, numeric_id, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown::render_markdown_agent_document;

/// "Message from your team".
fn heading(from: &str) -> String {
    if from == dragent_host::chat::TEAM {
        return crate::i18n::translate("chat.passed-on.team", "Message from the team").to_string();
    }
    if let Some(name) = guest(from) {
        return name;
    }
    crate::i18n::translate_fmt("chat.passed-on.from", "Message from {name}", &[("name", from)])
}

/// Begins the sender of a message a guest of a shared chat wrote.
pub const GUEST: &str = "guest:";

/// "Ada (guest)", when a guest of a shared chat wrote it.
pub(super) fn guest(from: &str) -> Option<String> {
    let name = from.strip_prefix(GUEST)?;
    Some(crate::i18n::translate_fmt("chat.share.from-guest", "{name} (guest)", &[("name", name)]))
}

/// A guest is a person: a bubble like the owner's, with the name over it.
pub(super) fn named(name: String, bubble: Box<dyn Element>, view: &ChatView<'_>) -> Box<dyn Element> {
    let name = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_child(line_text(name, view.ui, 12.0, ink(&view.theme, 0.6)))
        .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(name)
        .with_child(bubble)
        .finish()
}

/// The first line with something in it, without its markdown.
fn gist(text: &str) -> String {
    text.lines()
        .map(|line| line.trim().trim_start_matches(['#', '>', '*', '-', ' ']))
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// Your message to a subagent: one line, and the way to that subagent's
/// page, where it is answered.
pub(super) fn to_agent(
    key: &str,
    call: &str,
    title: &str,
    text: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let who = crate::i18n::translate_fmt("chat.agents.you-wrote", "You to “{title}”", &[("title", title)]);
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(super::tab::agent_icon(extras.agent, &theme, 14.0))
        .with_child(line_text(who, view.ui, 13.0, ink(&theme, 0.7)))
        .with_child(Shrinkable::new(1.0, line_text(gist(text), view.ui, 13.0, ink(&theme, 0.45))).finish())
        .with_child(render_icon(AppIcon::ChevronRight, ink(&theme, 0.45), 12.0))
        .finish();
    clickable(
        key,
        Container::new(row).with_padding_top(4.0).with_padding_bottom(4.0).finish(),
        ChatAction::OpenAgent(call.to_string()),
        view,
        &extras.emit,
    )
}

pub(super) fn draw(
    key: &str,
    from: &str,
    text: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let open = view.open.contains(key);
    let chevron = if open { AppIcon::ChevronDown } else { AppIcon::ChevronRight };
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(render_icon(AppIcon::Agent, ink(&theme, 0.45), 13.0))
        .with_child(line_text(heading(from), view.ui, 13.0, ink(&theme, 0.7)));
    if !open {
        let gist = line_text(gist(text), view.ui, 13.0, ink(&theme, 0.45));
        row = row.with_child(Shrinkable::new(1.0, gist).finish());
    }
    let row = row.with_child(render_icon(chevron, ink(&theme, 0.45), 12.0)).finish();
    let head = clickable(
        key,
        Container::new(row).with_padding_top(4.0).with_padding_bottom(4.0).finish(),
        ChatAction::Toggle(key.to_string()),
        view,
        &extras.emit,
    );
    if !open {
        return head;
    }
    let body = render_markdown_agent_document(
        text,
        numeric_id(key),
        view.ctx,
        theme,
        view.ui,
        view.mono,
        false,
    );
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(head)
        .with_child(
            Container::new(body)
                .with_padding_left(12.0)
                .with_padding_top(4.0)
                .with_padding_bottom(6.0)
                .with_border(Border::left(2.0).with_border_color(theme.outline()))
                .finish(),
        )
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_says_who_wrote_and_what_it_is_about() {
        assert_eq!(heading("team"), "Message from the team");
        assert_eq!(heading("Codex"), "Message from Codex");
        assert_eq!(heading("guest:Owner"), "Owner (guest)");
        assert_eq!(gist("\n## Task t2: fix the login\n\nDetails"), "Task t2: fix the login");
        assert_eq!(gist(""), "");
    }
}
