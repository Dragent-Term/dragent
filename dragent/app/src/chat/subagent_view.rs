//! A subagent in the conversation that started it: its name, what it is
//! doing, and the way into its own conversation.

use dragent_host::chat::JobState;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, Hoverable,
    MainAxisSize, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui_core::color::ColorU;
use warpui_core::scene::{CornerRadius, Radius};

use super::actions::ChatAction;
use super::layout::{duration_words, first_line, running_time, Entry};
use super::subagents::Subagent;
use super::view::{ink, line_text, shimmer, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

const ROW: f32 = 28.0;

/// "12.4k tokens".
pub fn tokens_words(tokens: u64) -> String {
    let count = match tokens {
        ..1_000 => tokens.to_string(),
        1_000..1_000_000 => format!("{:.1}k", tokens as f64 / 1_000.0),
        _ => format!("{:.1}M", tokens as f64 / 1_000_000.0),
    };
    crate::i18n::translate_fmt("chat.agents.tokens", "{count} tokens", &[("count", &count)])
}

pub fn title(agent: &Subagent) -> String {
    if agent.title.is_empty() {
        crate::i18n::translate(super::ids::VERB_AGENT, "Agent")
    } else {
        first_line(&agent.title, 120)
    }
}

/// "Explore · Haiku 5.5 · 12.4k tokens · 1m 3s".
pub fn about(agent: &Subagent, now_ms: i64) -> String {
    let mut parts: Vec<String> = agent.about().into_iter().map(str::to_string).collect();
    if agent.tokens() > 0 {
        parts.push(tokens_words(agent.tokens()));
    }
    parts.push(match agent.took_ms() {
        Some(ms) => duration_words(ms),
        None => running_time(agent.started_ms(), now_ms),
    });
    match agent.state() {
        JobState::Failed => parts.push(crate::i18n::translate("chat.agents.failed", "Failed")),
        JobState::Stopped => parts.push(crate::i18n::translate("chat.agents.stopped", "Stopped")),
        JobState::Running | JobState::Done => {}
    }
    parts.join(" · ")
}

/// What a finished agent came back with: the start of its last words, as
/// plain text.
fn said(agent: &Subagent) -> Option<String> {
    let last = agent.conversation().rows().iter().rev().find_map(|row| match row {
        Entry::Reply { text, .. } if !text.trim().is_empty() => Some(text),
        _ => None,
    })?;
    let words = first_line(last, 200).replace("**", "").replace('`', "");
    Some(words.trim_start_matches(['#', '-', ' ']).to_string()).filter(|words| !words.is_empty())
}

/// The sign at the end of a line about work.
pub(super) fn state_sign(state: JobState, theme: &Theme) -> Box<dyn Element> {
    use crate::workspace::{workspace_activity::activity_mark, worktree_status::WorktreeAgentStatus};
    let working = WorktreeAgentStatus::Working { label: String::new() };
    let sign = match state {
        JobState::Running => activity_mark(&working, theme).unwrap_or_else(|| Empty::new().finish()),
        JobState::Done => render_icon(AppIcon::Check, theme.ui_green(), 12.0),
        JobState::Failed => render_icon(AppIcon::XClose, theme.ui_red(), 12.0),
        JobState::Stopped => render_icon(AppIcon::XClose, ink(theme, 0.45), 12.0),
    };
    boxed(sign)
}

pub(super) fn boxed(sign: Box<dyn Element>) -> Box<dyn Element> {
    ConstrainedBox::new(Align::new(sign).finish()).with_width(14.0).with_height(14.0).finish()
}

/// What an agent is at, after its name.
pub(super) enum Doing {
    Now(String),
    Said(String, ColorU),
    Nothing,
}

pub(super) struct AgentLine {
    pub key: String,
    /// Whose agent it is.
    pub icon: Box<dyn Element>,
    pub title: String,
    pub doing: Doing,
    pub time: String,
    /// Stands for the time under the pointer.
    pub about: String,
    pub sign: Box<dyn Element>,
    /// What a click asks for.
    pub action: ChatAction,
}

/// One line: whose agent it is, what it was sent for, what it is doing or
/// came back with, and how long it takes. Under the pointer the time gives
/// way to its kind, model and tokens.
pub(super) fn row(agent: &Subagent, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let failed = agent.state() == JobState::Failed;
    let ended = || said(agent).filter(|_| !agent.running());
    let doing = match agent.doing() {
        Some(doing) => Doing::Now(first_line(doing, 160)),
        None => ended().map_or(Doing::Nothing, |said| {
            Doing::Said(said, if failed { theme.ui_red() } else { ink(&theme, 0.5) })
        }),
    };
    let time = match agent.took_ms() {
        Some(ms) => duration_words(ms),
        None => running_time(agent.started_ms(), view.now_ms),
    };
    let agent_line = AgentLine {
        key: format!("chat-agent:{}", agent.call),
        icon: super::tab::agent_icon(agent.whose(extras.agent), &theme, 14.0),
        title: title(agent),
        doing,
        time,
        about: about(agent, view.now_ms),
        sign: state_sign(agent.state(), &theme),
        action: ChatAction::OpenAgent(agent.call.clone()),
    };
    line(agent_line, view, extras)
}

pub(super) fn line(held: AgentLine, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let AgentLine { key, icon, title, doing, time, about, sign, action } = held;
    let name = Text::new(title, view.ui, text_size(13.0))
        .with_color(ink(&theme, 0.85))
        .with_style(Properties::default().weight(Weight::Medium))
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
    let mut words = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(Shrinkable::new(3.0, name).finish());
    let doing = match doing {
        Doing::Now(doing) => Some(shimmer(view, &key, doing, 12.5)),
        Doing::Said(said, color) => Some(line_text(said, view.ui, 12.5, color)),
        Doing::Nothing => None,
    };
    if let Some(doing) = doing {
        words = words.with_child(Shrinkable::new(2.0, doing).finish());
    }
    let words = words.finish();
    let (ui, emit) = (view.ui, extras.emit.clone());
    Hoverable::new(view.ctx.mouse_state(&key), move |state| {
        let hovered = state.is_hovered();
        let end = line_text(if hovered { about } else { time }, ui, 12.0, ink(&theme, 0.45));
        let line = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(icon)
            .with_child(Expanded::new(1.0, words).finish())
            .with_child(end)
            .with_child(sign)
            .finish();
        let line = Container::new(line)
            .with_horizontal_padding(6.0)
            .with_background_color(ink(&theme, if hovered { 0.06 } else { 0.0 }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish();
        ConstrainedBox::new(line).with_height(ROW).finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event, _, _| emit(event, action.clone()))
    .finish()
}
