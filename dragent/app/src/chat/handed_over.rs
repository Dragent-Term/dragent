//! The line where another agent, or another account of it, went on with the
//! chat: who from, who to, and behind a click what it was told.

use dragent_host::chat::Handing;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement, Shrinkable, Text,
};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::view::{clickable, ink, line_text, text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};

/// "Codex · GPT-5.4". The account is named only when it is what changed.
fn who(agent: &str, account: Option<&str>, model: Option<&str>) -> String {
    let name = account.map_or_else(|| super::tab::state::agent_name(agent), str::to_string);
    let Some(id) = model.filter(|id| !id.is_empty()) else {
        return name;
    };
    let known = crate::teams::models::choices_for_key(agent);
    let model = known.into_iter().find(|(known, _)| known == id);
    format!("{name} · {}", model.map_or_else(|| id.to_string(), |(_, name)| name))
}

/// What was passed on, by name, with how much of it.
fn told(more: &Handing) -> Vec<(String, Option<u32>)> {
    use crate::i18n::translate;
    let passed = &more.passed;
    let mut lines = vec![
        (translate("chat.hand-over.your-messages", "Your messages"), Some(passed.messages)),
        (translate("chat.hand-over.replies", "Replies"), Some(passed.replies)),
        (translate("chat.hand-over.steps", "Steps, a line each"), Some(passed.steps)),
        (translate("chat.hand-over.subagents", "Subagents and what they found"), Some(passed.subagents)),
        (translate("chat.hand-over.tasks", "Tasks"), Some(passed.tasks)),
        (translate("chat.hand-over.files", "Names of changed files"), Some(passed.files)),
    ];
    lines.retain(|(_, count)| *count != Some(0));
    if passed.plan {
        lines.push((translate("chat.hand-over.plan", "The plan"), None));
    }
    if passed.goal {
        lines.push((translate("chat.hand-over.goal", "The goal"), None));
    }
    lines
}

/// What to know about it, in sentences.
fn notes(more: &Handing) -> Vec<String> {
    use crate::i18n::{translate, translate_fmt};
    let passed = &more.passed;
    let nothing = passed.messages + passed.replies == 0;
    let mut notes = Vec::new();
    match (more.remembers, nothing) {
        (true, true) => notes.push(translate(
            "chat.hand-over.remembers-all",
            "It has its own memory of this chat. Nothing was said since.",
        )),
        (true, false) => notes.push(translate(
            "chat.hand-over.remembers",
            "It has its own memory of this chat, so it was told only what came after.",
        )),
        (false, true) => notes.push(translate("chat.hand-over.nothing", "There was nothing to pass on yet.")),
        (false, false) => {}
    }
    if nothing {
        return notes;
    }
    notes.push(match passed.left_out {
        0 if passed.cut => translate("chat.hand-over.cut", "A very long part was shortened to make it fit."),
        0 => translate("chat.hand-over.all", "Nothing was left out to make it fit."),
        turns => translate_fmt(
            "chat.hand-over.left-out",
            "Older turns left out to make it fit: {count}",
            &[("count", turns.to_string().as_str())],
        ),
    });
    notes.push(translate("chat.hand-over.no-output", "What commands printed isn't passed on."));
    notes
}

pub(super) fn draw(
    key: &str,
    from: &str,
    to: &str,
    more: Option<&Handing>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let account = |id: Option<&String>| {
        let changed = from == to && more.is_some_and(|more| more.from_account != more.to_account);
        id.filter(|_| changed).and_then(|id| extras.chat?.account_name(id))
    };
    let before = who(from, account(more.map(|more| &more.from_account)), more.and_then(|more| more.from_model.as_deref()));
    let after = who(to, account(more.map(|more| &more.to_account)), more.and_then(|more| more.to_model.as_deref()));
    let rule = || {
        let line = ConstrainedBox::new(Empty::new().finish()).with_height(1.0).finish();
        Container::new(line).with_background_color(theme.outline()).finish()
    };
    // Long names give way to each other, never to the edge.
    let most = view.ctx.content_width_px * 0.36;
    let name = |words: String| {
        let words = Text::new(words, view.ui, crate::theme::text_size(12.0))
            .with_color(ink(&theme, 0.55))
            .soft_wrap(false)
            .with_clip(warpui::text_layout::ClipConfig::ellipsis())
            .finish();
        ConstrainedBox::new(words).with_max_width(most).finish()
    };
    let open = view.open.contains(key);
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(Expanded::new(1.0, rule()).finish())
        .with_child(super::tab::agent_icon(from, &theme, 14.0))
        .with_child(name(before))
        .with_child(render_icon(AppIcon::ArrowRight, ink(&theme, 0.45), 12.0))
        .with_child(super::tab::agent_icon(to, &theme, 14.0))
        .with_child(name(after));
    if more.is_some() {
        let chevron = if open { AppIcon::ChevronDown } else { AppIcon::ChevronRight };
        row = row.with_child(render_icon(chevron, ink(&theme, 0.45), 12.0));
    }
    let row = row.with_child(Expanded::new(1.0, rule()).finish()).finish();
    let Some(more) = more else { return row };
    let row = Container::new(row).with_padding_top(4.0).with_padding_bottom(4.0).finish();
    let head = clickable(key, row, ChatAction::Toggle(key.to_string()), view, &extras.emit);
    if !open {
        return head;
    }
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0);
    let told = told(more);
    if !told.is_empty() {
        let title = crate::i18n::translate_fmt(
            "chat.hand-over.told",
            "What {agent} was told",
            &[("agent", super::tab::state::agent_name(to).as_str())],
        );
        body = body.with_child(text(title, view.ui, 13.0, theme.main_text()));
    }
    for (what, count) in told {
        let mut line = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(12.0)
            .with_child(Expanded::new(1.0, text(what, view.ui, 12.5, theme.sub_text())).finish());
        line = line.with_child(match count {
            Some(count) => line_text(count.to_string(), view.ui, 12.5, theme.main_text()),
            None => render_icon(AppIcon::Check, theme.main_text(), 12.0),
        });
        body = body.with_child(line.finish());
    }
    for note in notes(more) {
        body = body.with_child(text(note, view.ui, 12.0, ink(&theme, 0.5)));
    }
    let card = Container::new(body.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(10.0)
        .with_padding_bottom(10.0)
        .finish();
    let card = ConstrainedBox::new(card).with_max_width(400.0).finish();
    let centred = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(warpui::elements::MainAxisAlignment::Center)
        .with_child(Shrinkable::new(1.0, card).finish())
        .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(head)
        .with_child(centred)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::Passed;

    #[test]
    fn it_says_what_was_told_and_what_was_left_out() {
        let mut more = Handing {
            passed: Passed { messages: 3, replies: 2, plan: true, left_out: 4, ..Passed::default() },
            ..Handing::default()
        };
        let names: Vec<String> = told(&more).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["Your messages", "Replies", "The plan"]);
        assert_eq!(notes(&more)[0], "Older turns left out to make it fit: 4");
        more.passed.left_out = 0;
        assert_eq!(notes(&more)[0], "Nothing was left out to make it fit.");
        more.remembers = true;
        assert!(notes(&more)[0].contains("only what came after"));
        more.passed = Passed::default();
        assert_eq!(notes(&more).len(), 1);
        assert_eq!(who("codex", None, Some("some-new-model")), "Codex · some-new-model");
        assert_eq!(who("codex", Some("Codex · Work"), None), "Codex · Work");
    }
}
