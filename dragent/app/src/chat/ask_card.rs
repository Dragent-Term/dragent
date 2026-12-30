//! The cards of an agent chat: something to approve, what you chose, and the
//! plain lines about the turn itself.

use dragent_host::chat::{Choice, Question, TaskItem};
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement,
    Shrinkable, Wrap,
};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::detail_view;
use super::from_events::{Ask, ChatCard, Conversation};
use super::{form_card, plan_card};
use super::layout::Line;
use super::view::{self, clickable, ink, line_text, text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};

const CARD_DIFF_ROWS: usize = 16;

/// The choices in the order they are offered and numbered: allow once, allow
/// for longer, then refusals.
pub fn ordered_choices(question: &Question) -> Vec<&Choice> {
    let mut choices: Vec<&Choice> = question.choices.iter().collect();
    choices.sort_by_key(|choice| match choice.kind.as_str() {
        "allow_once" => 0,
        "allow_always" => 1,
        "reject_once" => 3,
        "reject_always" => 4,
        _ => 2,
    });
    choices
}

/// Draw an agent chat's lines, its cards included.
pub fn render(
    chat: &Conversation,
    lines: &[Line<ChatCard>],
    view: &ChatView<'_>,
    emit: super::actions::Emit,
) -> Box<dyn Element> {
    let extras = Extras {
        emit,
        chat: Some(chat),
        agent: "",
        commands: &[],
        agents: Some(chat.subagents()),
        fill: None,
        undo: None,
        left: false,
        turn_of: None,
        reading: None,
        commenting: None,
        answering: None,
    };
    view::render_with(lines, view, &extras, &|c| card(c, view, &extras))
}

pub(super) fn framed(body: Box<dyn Element>, view: &ChatView<'_>) -> Box<dyn Element> {
    filled(body, view.theme.surface_1(), view)
}

/// [`framed`] for a card that waits for the person's answer.
pub(super) fn asking(body: Box<dyn Element>, view: &ChatView<'_>) -> Box<dyn Element> {
    filled(body, view.theme.asking_card(), view)
}

fn filled(body: Box<dyn Element>, fill: warpui::color::ColorU, view: &ChatView<'_>) -> Box<dyn Element> {
    Container::new(body)
        .with_horizontal_padding(14.0)
        .with_vertical_padding(12.0)
        .with_background_color(fill)
        .with_border(Border::all(1.0).with_border_color(view.theme.card_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .finish()
}

pub(super) fn column(spacing: f32) -> Flex {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(spacing)
}

pub(super) fn heading(
    icon: AppIcon,
    color: warpui::color::ColorU,
    words: String,
    view: &ChatView<'_>,
) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(render_icon(icon, color, 14.0))
        .with_child(
            Shrinkable::new(1.0, text(words, view.ui, 14.0, view.theme.main_text())).finish(),
        )
        .finish()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Weighting {
    Primary,
    Plain,
    Quiet,
}

pub(super) fn button(
    key: &str,
    label: &str,
    number: Option<usize>,
    weight: Weighting,
    action: ChatAction,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let (ui, mono) = (view.ui, view.mono);
    let label = label.to_string();
    let emit = extras.emit.clone();
    Box::new(
        Hoverable::new(view.ctx.mouse_state(key), move |state| {
            let hovered = state.is_hovered();
            let (fill, border, color) = match weight {
                Weighting::Primary => {
                    let fill = if hovered {
                        ink(&theme, 0.85)
                    } else {
                        theme.main_text()
                    };
                    (Some(fill), fill, theme.solid_bg())
                }
                Weighting::Plain => (
                    hovered.then(|| ink(&theme, 0.08)),
                    theme.border(),
                    theme.main_text(),
                ),
                Weighting::Quiet => (
                    hovered.then(|| ink(&theme, 0.08)),
                    warpui::color::ColorU::transparent_black(),
                    theme.sub_text(),
                ),
            };
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0);
            if let Some(number) = number {
                let faded = warpui::color::ColorU { a: 150, ..color };
                row = row.with_child(line_text(number.to_string(), mono, 11.0, faded));
            }
            row = row.with_child(line_text(label.clone(), ui, 13.0, color));
            let mut button = Container::new(row.finish())
                .with_horizontal_padding(12.0)
                .with_vertical_padding(6.0)
                .with_border(Border::all(1.0).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
            if let Some(fill) = fill {
                button = button.with_background_color(fill);
            }
            button.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| emit(event, action.clone())),
    )
}

fn ask(ask: &Ask, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let question = &ask.question;
    if let Some(form) = &question.form {
        return form_card::draw(ask, form, view, extras);
    }
    if let Some(plan) = &ask.plan {
        return plan_card::ask(ask, plan, view, extras);
    }
    let icon = if ask.command.is_some() {
        AppIcon::Terminal
    } else if !ask.diffs.is_empty() {
        AppIcon::Edit
    } else {
        AppIcon::Tool
    };
    let mut title = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(Expanded::new(1.0, heading(icon, theme.accent, ask.title.clone(), view)).finish());
    let waiting = extras.chat.map_or(0, |chat| chat.asks().len());
    if waiting > 1 {
        title = title.with_child(line_text(format!("1/{waiting}"), view.ui, 12.0, theme.sub_text()));
    }
    let mut body = column(9.0).with_child(title.finish());
    if let Some(reason) = &ask.reason {
        body = body.with_child(text(reason.clone(), view.ui, 13.0, theme.sub_text()));
    }
    if let Some(command) = &ask.command {
        let key = format!("chat-all:ask:{}", question.id);
        let all = view.open.contains(&key);
        let (row, hidden) = detail_view::command_line(command, all, view);
        let mut parts = column(4.0).with_child(row);
        if hidden > 0 || all {
            let words = if all {
                crate::i18n::translate("chat.message.show-less", "Show less")
            } else {
                crate::i18n::translate_fmt(
                    "chat.message.show-all-lines",
                    "Show all ({hidden} more lines)",
                    &[("hidden", &hidden.to_string())],
                )
            };
            let link = line_text(words, view.ui, 12.0, theme.sub_text());
            parts = parts.with_child(clickable(
                &key.clone(),
                link,
                ChatAction::Toggle(key),
                view,
                &extras.emit,
            ));
        }
        body = body.with_child(detail_view::well(parts.finish(), view));
    }
    for (index, (path, changes)) in ask.diffs.iter().enumerate() {
        let key = format!("chat-all:ask:{}:{index}", question.id);
        if ask.diffs.len() > 1 {
            body = body.with_child(line_text(path.clone(), view.mono, 12.0, ink(&theme, 0.72)));
        }
        body = body.with_child(detail_view::diff(
            changes,
            path,
            &key,
            CARD_DIFF_ROWS,
            view,
            extras,
        ));
    }
    body = body.with_child(choice_buttons(question, view, extras));
    asking(body.finish(), view)
}

/// What the agents' own choices are called, in the person's language.
pub(super) fn choice_words(name: &str) -> String {
    match name {
        "Allow" => crate::i18n::translate("chat.choice.allow", "Allow"),
        "Allow for this chat" => crate::i18n::translate("chat.choice.allow-chat", "Allow for this chat"),
        "Reject" => crate::i18n::translate("chat.choice.reject", "Reject"),
        "Approve" => crate::i18n::translate("chat.choice.approve", "Approve"),
        "Approve and accept edits" => {
            crate::i18n::translate("chat.choice.approve-edits", "Approve and accept edits")
        }
        "Keep planning" => crate::i18n::translate("chat.choice.keep-planning", "Keep planning"),
        other => other.to_string(),
    }
}

pub(super) fn choice_buttons(question: &Question, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    // Number keys answer the oldest open question only.
    let numbered = extras
        .chat
        .and_then(|chat| chat.pending_question())
        .is_some_and(|q| q.id == question.id);
    let mut buttons = Wrap::row().with_spacing(8.0).with_run_spacing(8.0);
    buttons.extend(
        ordered_choices(question)
            .into_iter()
            .enumerate()
            .map(|(index, choice)| {
                let weight = match (index, choice.kind.starts_with("reject")) {
                    (_, true) => Weighting::Quiet,
                    (0, false) => Weighting::Primary,
                    _ => Weighting::Plain,
                };
                let action = ChatAction::Answer {
                    question: question.id.clone(),
                    choice: choice.id.clone(),
                };
                let key = format!("chat-answer:{}:{}", question.id, choice.id);
                button(
                    &key,
                    &choice_words(&choice.name),
                    numbered.then_some(index + 1),
                    weight,
                    action,
                    view,
                    extras,
                )
            }),
    );
    Container::new(buttons.finish()).with_padding_top(3.0).finish()
}

/// One quiet line with an icon.
pub(super) fn receipt(
    icon: AppIcon,
    color: warpui::color::ColorU,
    words: String,
    view: &ChatView<'_>,
) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(render_icon(icon, color, 13.0))
        .with_child(
            Shrinkable::new(1.0, line_text(words, view.ui, 13.0, ink(&view.theme, 0.5))).finish(),
        )
        .finish()
}

fn tasks(items: &[TaskItem], view: &ChatView<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let done = items.iter().filter(|i| i.status == "completed").count();
    let mut body = column(6.0).with_child(heading(
        AppIcon::TaskList,
        ink(&theme, 0.45),
        crate::i18n::translate_fmt(
            "chat.tasks.done-of",
            "{done} of {total} tasks done",
            &[("done", &done.to_string()), ("total", &items.len().to_string())],
        ),
        view,
    ));
    for item in items {
        let (icon, color) = match item.status.as_str() {
            "completed" => (AppIcon::CircleCheck, ink(&theme, 0.45)),
            "in_progress" => (AppIcon::ArrowRight, theme.accent),
            _ => (AppIcon::Square, ink(&theme, 0.35)),
        };
        let words = if item.status == "completed" {
            theme.sub_text()
        } else {
            theme.main_text()
        };
        body = body.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(icon, color, 12.0))
                .with_child(
                    Shrinkable::new(1.0, text(item.text.clone(), view.ui, 13.0, words)).finish(),
                )
                .finish(),
        );
    }
    framed(body.finish(), view)
}

pub(super) fn stopped(
    title: &str,
    detail: &str,
    action: Option<Box<dyn Element>>,
    view: &ChatView<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let mut words =
        column(2.0).with_child(text(title.to_string(), view.ui, 14.0, theme.main_text()));
    if !detail.trim().is_empty() {
        words = words.with_child(text(detail.to_string(), view.ui, 12.0, theme.sub_text()));
    }
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(render_icon(AppIcon::TriangleAlert, theme.ui_yellow(), 15.0))
        .with_child(Expanded::new(1.0, words.finish()).finish());
    if let Some(action) = action {
        row = row.with_child(action);
    }
    framed(row.finish(), view)
}

pub fn card(card: &ChatCard, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    match card {
        ChatCard::Ask(question) => ask(question, view, extras),
        ChatCard::Answered {
            choice,
            subject,
            allowed,
        } => {
            let (icon, color) = if *allowed {
                (AppIcon::Check, theme.ui_green())
            } else {
                (AppIcon::XClose, theme.ui_red())
            };
            receipt(
                icon,
                color,
                crate::i18n::translate_fmt(
                    "chat.answer.chose",
                    "You chose “{choice}” · {subject}",
                    &[("choice", choice_words(choice).as_str()), ("subject", subject)],
                ),
                view,
            )
        }
        ChatCard::Replied(answers) => form_card::answered(answers, view),
        ChatCard::Plan(plan) => plan_card::draw(plan, view, extras),
        ChatCard::Unanswered { subject } => receipt(
            AppIcon::XClose,
            ink(&theme, 0.45),
            crate::i18n::translate_fmt(
                "chat.answer.not-answered",
                "Not answered · {subject}",
                &[("subject", subject)],
            ),
            view,
        ),
        ChatCard::Note(note) => receipt(AppIcon::Info, ink(&theme, 0.45), note.clone(), view),
        // The tab draws the full card: only it knows how the request stands.
        // The tab draws these itself; a line anywhere else.
        ChatCard::Page(page) => receipt(AppIcon::Globe, ink(&theme, 0.45), page.title.clone(), view),
        ChatCard::Pull(pull) => receipt(AppIcon::PullRequest, ink(&theme, 0.45), pull.url.clone(), view),
        ChatCard::Worker(worker) => super::workers::row(worker, view, extras),
        ChatCard::TeamOver(over) => super::workers::over_row(over, view, extras),
        ChatCard::Divider(words) => view::divider(words, view),
        ChatCard::Tasks(items) => tasks(items, view),
        ChatCard::Stopped {
            title,
            detail,
            can_continue,
        } => {
            let action = (*can_continue && extras.chat.is_none_or(|chat| !chat.is_beside()))
                .then(|| {
                button(
                    "chat-continue",
                    &crate::i18n::translate(crate::terminal::ids::APPROVAL_CONTINUE, "Continue"),
                    None,
                    Weighting::Primary,
                    ChatAction::Continue,
                    view,
                    extras,
                )
            });
            stopped(title, detail, action, view)
        }
        ChatCard::Limit {
            message,
            resets_at_ms,
            open,
        } => {
            super::limit_card::draw(message, *resets_at_ms, *open, view, extras)
        }
        ChatCard::HandedOver { key, cli, from, more, .. } => {
            super::handed_over::draw(key, from, cli, more.as_ref(), view, extras)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_offered_allow_first_and_refusals_last() {
        let choice = |id: &str, kind: &str| Choice {
            id: id.into(),
            name: id.into(),
            kind: kind.into(),
        };
        let question = Question {
            id: "q".into(),
            tool: None,
            choices: vec![
                choice("no", "reject_once"),
                choice("never", "reject_always"),
                choice("chat", "allow_always"),
                choice("yes", "allow_once"),
            ],
            form: None,
        };
        let order: Vec<&str> = ordered_choices(&question)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(order, ["yes", "chat", "no", "never"]);
    }
}
