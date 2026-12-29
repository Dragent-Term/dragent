//! A plan the agent proposes: read it, keep it, let it go ahead.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement, Wrap,
};

use super::actions::ChatAction;
use super::ask_card::{button, choice_buttons, column, asking, framed, heading, receipt, Weighting};
use super::from_events::{Ask, Plan};
use super::layout::first_line;
use super::view::{clickable, copy_button, ink, line_text, numeric_id, small_button, ChatView, Extras};
use crate::icons::AppIcon;
use crate::terminal::render::markdown::render_markdown_agent_document;

/// A longer plan starts cut short once it was answered.
const LINES: usize = 14;

/// The plan with its buttons. `whole`: all of it, always.
fn body(
    key: &str,
    title: String,
    plan: &str,
    whole: bool,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Flex {
    let theme = view.theme;
    let all_key = format!("chat-all:{key}");
    let hidden = plan.lines().count().saturating_sub(LINES);
    let all = whole || hidden == 0 || view.open.contains(&all_key);
    let shown: String = if all {
        plan.to_string()
    } else {
        plan.lines().take(LINES).collect::<Vec<_>>().join("\n")
    };
    let save = ChatAction::SavePlan(plan.to_string());
    let head = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0)
        .with_child(Expanded::new(1.0, heading(AppIcon::TaskList, theme.accent, title, view)).finish())
        .with_child(copy_button(key, plan, view, extras))
        .with_child(small_button(
            &format!("chat-save:{key}"),
            AppIcon::Download,
            &crate::i18n::translate("chat.plan.save", "Save as a file"),
            false,
            save,
            view,
            extras,
        ))
        .finish();
    let mut body = column(10.0).with_child(head).with_child(render_markdown_agent_document(
        &shown,
        numeric_id(key),
        view.ctx,
        view.theme,
        view.ui,
        view.mono,
        true,
    ));
    if !whole && hidden > 0 {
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
        body = body.with_child(clickable(&all_key.clone(), link, ChatAction::Toggle(all_key), view, &extras.emit));
    }
    body
}

/// Waiting for your word.
pub(super) fn ask(ask: &Ask, plan: &str, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let key = format!("plan:{}", ask.question.id);
    let body = body(&key, ask.title.clone(), plan, true, view, extras);
    asking(body.with_child(choice_buttons(&ask.question, view, extras)).finish(), view)
}

pub(super) fn draw(plan: &Plan, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let key = format!("plan:{:x}", numeric_id(&plan.text));
    let title = crate::i18n::translate("chat.plan.title", "Plan");
    let resting = extras.chat.is_some_and(|chat| !chat.turn_running() && !chat.is_beside());
    let mut body = body(&key, title, &plan.text, plan.open, view, extras);
    if plan.open && resting {
        let mut row = Wrap::row().with_spacing(8.0).with_run_spacing(8.0);
        let words = crate::i18n::translate("chat.plan.carry-out", "Carry it out");
        let go = button(&format!("chat-go:{key}"), &words, None, Weighting::Primary, ChatAction::CarryOutPlan, view, extras);
        row.extend([go]);
        body = body.with_child(row.finish());
    }
    if let Some((choice, allowed)) = &plan.said {
        let theme = view.theme;
        let (icon, color) = if *allowed {
            (AppIcon::Check, theme.ui_green())
        } else {
            (AppIcon::Edit, ink(&theme, 0.45))
        };
        let words = first_line(&super::ask_card::choice_words(choice), 80);
        body = body.with_child(Container::new(receipt(icon, color, words, view)).finish());
    }
    framed(body.finish(), view)
}
