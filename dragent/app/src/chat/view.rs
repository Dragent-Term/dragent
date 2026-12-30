//! Draws laid-out chat lines on the desktop: your message as a soft bubble on
//! the right, replies in full, steps hanging from a thin guide line on the
//! left (a vertical stroke with a rounded elbow into each step), a tally over
//! a group of steps that expands, the live line or the turn's time, and the
//! changed-files card. Work still in progress shimmers.
//!
//! Expand state lives with the caller (`open` keys). Rows only emit
//! [`ChatAction`]s; [`Extras`] says who receives them.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use warpui::color::ColorU;
use warpui::elements::shimmering_text::{ShimmerConfig, ShimmeringTextElement};
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, Hoverable,
    MainAxisSize, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::{terminal_emit, ChatAction, Emit};
use super::composer::answers;
use super::detail_view;
use super::message;
use super::passed_on;
use super::{subagent_view, turn_diff, workflow_card};
use super::form_card::Fill;
use super::from_events::Conversation;
use super::subagents::Subagents;
use super::layout::{
    clock_label, day_of, dominant_kind, duration_words, run_summary, running_time, ChangedFile, Clock,
    Line, Step, StepKind, YouNote,
};
use super::step_detail::{Body, Detail};
use crate::icons::{render_icon, AppIcon};
use super::transcript::Part;
use crate::terminal::render::{markdown::render_markdown_agent_document, BlockRenderContext};
use dragent_viewer::terminal::render::markdown_agent::render_reply_block;
use dragent_viewer::terminal::render::cards::choices::choices_open;
use dragent_viewer::terminal::render::markdown_run::commands_run;
use dragent_viewer::terminal::render::markdown_stream::Visual;
use crate::theme::{text_size, Theme};

/// The newest steps a running group keeps listed while folded.
const ACTIVE_TAIL: usize = 3;

/// Everything the chat lines need from the screen around them.
pub struct ChatView<'a> {
    pub ctx: &'a BlockRenderContext<'a>,
    pub theme: Theme,
    pub ui: FamilyId,
    pub mono: FamilyId,
    /// Unix ms, for running timers.
    pub now_ms: i64,
    /// Keys of the groups and steps the person opened.
    pub open: &'a HashSet<String>,
    /// What goes under one of your messages (by its id): restore, attachments.
    pub you_extras: Option<&'a dyn Fn(&str) -> Option<Box<dyn Element>>>,
}

/// What an agent chat adds: who receives the rows' actions, and the
/// conversation the step details and attachments come from.
pub struct Extras<'a> {
    pub emit: Emit,
    pub chat: Option<&'a Conversation>,
    /// Whose chat it is, for its icon: "claude", "codex".
    pub agent: &'a str,
    /// Names a message may begin a command with, for its chip.
    pub commands: &'a [String],
    /// The chat's subagents, also while one of them is shown.
    pub agents: Option<&'a Subagents>,
    /// The question form being filled in.
    pub fill: Option<Fill<'a>>,
    /// What the host said about undoing files, for the chat's own rows.
    pub undo: Option<&'a super::undo::UndoState>,
    /// Your messages stand on the left, among a terminal's lines.
    pub left: bool,
    /// The turn a changes card names.
    pub turn_of: Option<&'a dyn Fn(&str) -> Option<u64>>,
    /// The reply being read aloud, by its line.
    pub reading: Option<&'a str>,
    /// Lines of its diffs can be commented on.
    pub commenting: Option<super::diff_comment::Commenting<'a>>,
    /// Questions in its replies can be answered.
    pub answering: Option<super::composer::answers::Answering<'a>>,
}

impl Extras<'_> {
    /// The quick chat and Dragent's own agent.
    pub fn terminal() -> Self {
        Extras {
            emit: terminal_emit(),
            chat: None,
            agent: "",
            commands: &[],
            agents: None,
            fill: None,
            undo: None,
            left: false,
            turn_of: None,
            reading: None,
            commenting: None,
            answering: None,
        }
    }
}

/// `amount` of the text colour over the background, opaque.
pub(super) fn ink(theme: &Theme, amount: f32) -> ColorU {
    // A fill or a line, not words.
    if amount <= 0.2 {
        return theme.wash(amount);
    }
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    let (bg, fg) = (theme.background, theme.foreground);
    ColorU::new(mix(bg.r, fg.r), mix(bg.g, fg.g), mix(bg.b, fg.b), 255)
}

pub(super) fn text(content: impl Into<String>, font: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(content.into(), font, text_size(size))
        .with_color(color)
        .finish()
}

pub(super) fn line_text(
    content: impl Into<String>,
    font: FamilyId,
    size: f32,
    color: ColorU,
) -> Box<dyn Element> {
    Text::new(content.into(), font, text_size(size))
        .with_color(color)
        .soft_wrap(false)
        .finish()
}

pub(super) fn shimmer(view: &ChatView<'_>, key: &str, content: String, size: f32) -> Box<dyn Element> {
    ShimmeringTextElement::new(
        content,
        view.ui,
        text_size(size),
        ink(&view.theme, 0.5),
        view.theme.main_text(),
        ShimmerConfig {
            period: Duration::from_millis(1600),
            shimmer_radius: 5,
            padding: 6,
        },
        view.ctx.shimmer_state(key),
    )
    .finish()
}

pub(super) fn numeric_id(key: &str) -> usize {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish() as usize
}

/// `body` as something to click that emits `action`.
pub(super) fn clickable(
    key: &str,
    body: Box<dyn Element>,
    action: ChatAction,
    view: &ChatView<'_>,
    emit: &Emit,
) -> Box<dyn Element> {
    let emit = emit.clone();
    Box::new(
        Hoverable::new(view.ctx.mouse_state(key), move |_| body)
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event, _, _| emit(event, action.clone())),
    )
}

/// `body` stands for the file `path`: a right click on it opens its menu.
pub(super) fn with_file_menu(path: &str, body: Box<dyn Element>, extras: &Extras<'_>) -> Box<dyn Element> {
    // Only a chat has one.
    if extras.chat.is_none() {
        return body;
    }
    let (path, emit) = (path.to_string(), extras.emit.clone());
    warpui_core::elements::EventHandler::new(body)
        .on_right_mouse_down(move |event, _, at| {
            emit(event, ChatAction::FileMenu { path: path.clone(), at });
            warpui_core::elements::DispatchEventResult::StopPropagation
        })
        .finish()
}

/// Draw `lines`; `card` draws what only the caller knows (approvals, questions…).
pub fn render<C>(
    lines: &[Line<C>],
    view: &ChatView<'_>,
    card: &dyn Fn(&C) -> Box<dyn Element>,
) -> Box<dyn Element> {
    render_with(lines, view, &Extras::terminal(), card)
}

pub fn render_with<C>(
    lines: &[Line<C>],
    view: &ChatView<'_>,
    extras: &Extras<'_>,
    card: &dyn Fn(&C) -> Box<dyn Element>,
) -> Box<dyn Element> {
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for line in lines {
        column = column.with_child(render_line(line, view, extras, card));
    }
    column.finish()
}

/// One line with its spacing, for a list that draws only what is on screen.
pub fn render_line<C>(
    line: &Line<C>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
    card: &dyn Fn(&C) -> Box<dyn Element>,
) -> Box<dyn Element> {
    let (body, top, bottom) = match line {
        Line::You { key, id, text, at, note, turn_start, new_day } => {
            let bubble = match note {
                Some(YouNote::From { name, .. }) => match passed_on::guest(name) {
                    Some(who) => {
                        let bubble = message::draw(key, id, text, *at, note.as_ref(), view, extras);
                        passed_on::named(who, bubble, view)
                    }
                    None => passed_on::draw(key, name, text, view, extras),
                },
                Some(YouNote::ToAgent { call, title, .. }) => {
                    passed_on::to_agent(key, call, title, text, view, extras)
                }
                note => message::draw(key, id, text, *at, note.as_ref(), view, extras),
            };
            let body = match at.filter(|_| *new_day) {
                Some(at) => Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(16.0)
                    .with_child(divider(&day_words(at, view.now_ms), view))
                    .with_child(bubble)
                    .finish(),
                None => bubble,
            };
            // The row of buttons under a message takes its lower margin.
            let bottom = if message::has_buttons(note.as_ref(), extras) { 0.0 } else { 10.0 };
            (body, if *turn_start { 20.0 } else { 10.0 }, bottom)
        }
        Line::Woke { key, turn_start } => {
            let words = if key.starts_with("woke:goal:") {
                crate::i18n::translate("chat.goal.continuing", "Continuing towards the goal")
            } else {
                let agent = extras.chat.map_or("", |chat| chat.agent());
                crate::i18n::translate_fmt(
                    "chat.woke",
                    "{agent} went on by itself",
                    &[("agent", agent)],
                )
            };
            (divider(&words, view), if *turn_start { 20.0 } else { 10.0 }, 8.0)
        }
        Line::Clock { key, clock } => (timer(key, clock, view, extras), 0.0, 4.0),
        Line::Reply { key, id, text, streaming, last_reply, at, after_work } => (
            reply(key, id, text, *streaming, *last_reply, *at, view, extras),
            reply_top(*after_work),
            4.0,
        ),
        Line::Run { key, steps, active } => (run(key, steps, *active, view, extras), 0.0, 4.0),
        Line::Step { step, .. } => {
            let (body, gap, below) = if let Some(agent) = extras.agents.and_then(|agents| agents.of_step(&step.id)) {
                (subagent_view::row(agent, view, extras), 0.0, 1.0)
            } else if let Some(job) = extras.agents.and_then(|agents| agents.workflow_of(&step.id)) {
                (workflow_card::card(job, view, extras), 4.0, 4.0)
            } else {
                (step_line(step, view, extras), 0.0, 4.0)
            };
            (body, gap, below)
        }
        Line::Changes { files, turn_id, .. } => {
            (changes(files, turn_id, view, extras), 4.0, 8.0)
        }
        // The workers' lines stand together, like a list.
        Line::Card { key, card: c } if key.starts_with(super::workers::KEY) => (card(c), 1.0, 1.0),
        Line::Card { card: c, .. } => (card(c), 6.0, 6.0),
    };
    Container::new(body)
        .with_padding_top(top)
        .with_padding_bottom(bottom)
        .finish()
}

/// While the turn runs, what the agent is doing and for how long; after, how
/// long it took, opening to the folded work.
fn timer(key: &str, clock: &Clock, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = &view.theme;
    let quiet = ink(theme, 0.5);
    if let Some(now) = clock.now.as_ref().filter(|_| clock.running) {
        let icon = match now.kind {
            _ if clock.waiting => AppIcon::Clock,
            Some(kind) => kind_icon(kind),
            None => AppIcon::Sparkle,
        };
        let label = if clock.waiting {
            line_text(now.label.clone(), view.ui, 13.0, quiet)
        } else {
            shimmer(view, key, now.label.clone(), 13.0)
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(7.0)
            .with_child(render_icon(icon, ink(theme, 0.45), 13.0))
            .with_child(Shrinkable::new(1.0, label).finish());
        if let Some(since) = now.since {
            row = row.with_child(line_text(running_time(since, view.now_ms), view.ui, 11.0, ink(theme, 0.4)));
        }
        return Container::new(row.finish())
            .with_padding_top(8.0)
            .with_padding_bottom(4.0)
            .finish();
    }
    let Some(label) = clock_label(clock, view.now_ms) else {
        return Empty::new().finish();
    };
    if clock.running && !clock.waiting {
        return Container::new(shimmer(view, key, label, 13.0))
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish();
    }
    let words = line_text(label, view.ui, 13.0, quiet);
    let Some(fold) = clock.fold.filter(|fold| fold.hides) else {
        return Container::new(words)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish();
    };
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(words)
        .with_child(render_icon(
            if fold.open { AppIcon::ChevronDown } else { AppIcon::ChevronRight },
            ink(theme, 0.45),
            12.0,
        ))
        .finish();
    let row = Container::new(row)
        .with_padding_top(5.0)
        .with_padding_bottom(9.0)
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish();
    Container::new(clickable(key, row, ChatAction::Toggle(key.to_string()), view, &extras.emit))
        .with_padding_bottom(4.0)
        .finish()
}

/// The space over a reply.
fn reply_top(after_work: bool) -> f32 {
    if after_work { 4.0 } else { 12.0 }
}

/// Block `part` of the reply in `line`, for a list with a row for each. Nothing
/// for any other line.
pub fn render_reply_part<C>(
    line: &Line<C>,
    key: &str,
    part: &Part<'_>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let Line::Reply { id, text: full, streaming, last_reply, at, after_work, .. } = line else {
        return Empty::new().finish();
    };
    let mut piece = part.piece;
    if let Some(arriving) = &part.arriving {
        piece.text = &piece.text[..arriving.at];
    }
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0);
    if !piece.text.trim().is_empty() {
        let fades: Vec<_> = part.fades.iter().map(|f| (f.range.clone(), f.opacity)).collect();
        // Not while it is being written: half a command is another command.
        let _runs = part.settled.then(|| {
            let emit = extras.emit.clone();
            commands_run(move |command, event| {
                emit(event, ChatAction::RunCommand(command.to_string()))
            })
        });
        let answers = extras.chat.zip(extras.answering.as_ref()).filter(|_| part.settled);
        let _choices = answers
            .map(|(chat, now)| choices_open(answers::of_reply(id, full, chat, now, &extras.emit)));
        column = column.with_child(render_reply_block(
            &piece,
            &part.notes,
            &fades,
            numeric_id(key),
            view.ctx,
            view.theme,
            view.ui,
            view.mono,
            part.settled,
        ));
    }
    if let Some(arriving) = &part.arriving {
        let words: String = match arriving.kind {
            Visual::Table => {
                crate::i18n::translate("chat.arriving.table", "Writing a table…")
            }
            Visual::Diagram => {
                crate::i18n::translate("chat.arriving.diagram", "Drawing a diagram…")
            }
        };
        column = column.with_child(shimmer(view, &format!("arriving:{key}"), words.into(), 13.0));
    }
    if part.last && *last_reply && !*streaming {
        column = column.with_child(reply_footer(line.key(), id, full, *at, view, extras));
    }
    Container::new(column.finish())
        .with_padding_top(if part.first { reply_top(*after_work) } else { 12.0 })
        .with_padding_bottom(if part.last { 4.0 } else { 0.0 })
        .finish()
}

/// The agent's reply in full; Copy and its time under the turn's last one.
#[allow(clippy::too_many_arguments)]
fn reply(
    key: &str,
    id: &str,
    content: &str,
    streaming: bool,
    last_reply: bool,
    at: Option<i64>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0)
        .with_child(render_markdown_agent_document(
            content,
            numeric_id(key),
            view.ctx,
            view.theme,
            view.ui,
            view.mono,
            !streaming,
        ));
    if last_reply && !streaming {
        column = column.with_child(reply_footer(key, id, content, at, view, extras));
    }
    column.finish()
}

/// Copy, a new chat from here, and when the reply was written.
fn reply_footer(
    key: &str,
    id: &str,
    content: &str,
    at: Option<i64>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let mut footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0)
        .with_child(copy_button(key, content, view, extras));
    // A reply's id starts with its turn.
    let turn = id.split(':').next().and_then(|turn| turn.parse::<u64>().ok());
    if let (Some(turn), Some(_)) = (turn, extras.chat.filter(|chat| !chat.is_beside())) {
        footer = footer.with_child(small_button(
            &format!("chat-branch:{key}"),
            AppIcon::GitBranch,
            &crate::i18n::translate("chat.reply.branch", "New chat from here"),
            false,
            ChatAction::Branch { turn },
            view,
            extras,
        ));
    }
    #[cfg(not(target_family = "wasm"))]
    if extras.chat.is_some() {
        let reading = extras.reading == Some(key);
        footer = footer.with_child(small_button(
            &format!("chat-aloud:{key}"),
            if reading { AppIcon::Square } else { AppIcon::Asset("icons/speaker.svg") },
            &if reading {
                crate::i18n::translate("chat.reply.stop-reading", "Stop reading")
            } else {
                crate::i18n::translate("chat.reply.read-aloud", "Read aloud")
            },
            reading,
            ChatAction::ReadAloud { key: key.to_string(), text: content.to_string() },
            view,
            extras,
        ));
    }
    if extras.chat.is_some() {
        footer = footer.with_child(more_button(key, id, view, extras));
    }
    if let Some(at) = at {
        let time = time_text(at, view);
        footer = footer.with_child(Container::new(time).with_padding_left(4.0).finish());
    }
    footer.finish()
}

/// What else can be done with a reply, its turn and the chat, as a menu.
fn more_button(key: &str, id: &str, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let (theme, font, id, emit) = (view.theme, view.ui, id.to_string(), extras.emit.clone());
    let button = Hoverable::new(view.ctx.mouse_state(&format!("chat-more:{key}")), move |state| {
        let color = if state.is_hovered() { theme.sub_text() } else { ink(&theme, 0.4) };
        let icon = render_icon(AppIcon::Asset("icons/ellipsis.svg"), color, 13.0);
        let icon = Container::new(icon).with_uniform_padding(3.0).finish();
        let name = crate::i18n::translate("chat.reply.more", "More");
        crate::workspace::ide_chrome::tooltip_above(icon, state.is_hovered(), name, &theme, font)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event, _, at| emit(event, ChatAction::ReplyMenu { id: id.clone(), at }));
    Box::new(button)
}

/// Copies `content`, a tick showing for a moment that it did.
pub(super) fn copy_button(
    key: &str,
    content: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let key = format!("chat-copy:{key}");
    let copied = view.ctx.is_copied(&key);
    let action = ChatAction::Copy { key: key.clone(), text: content.to_string() };
    small_button(
        &key,
        if copied { AppIcon::Check } else { AppIcon::Copy },
        &if copied {
            crate::i18n::translate("chat.copy.done", "Copied")
        } else {
            crate::i18n::translate("chat.copy", "Copy")
        },
        copied,
        action,
        view,
        extras,
    )
}

/// A quiet icon under a message, named when the pointer is on it.
pub(super) fn small_button(
    key: &str,
    icon: AppIcon,
    name: &str,
    strong: bool,
    action: ChatAction,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let (theme, font, name) = (view.theme, view.ui, name.to_string());
    let emit = extras.emit.clone();
    let button = Hoverable::new(view.ctx.mouse_state(key), move |state| {
        let color = if strong {
            theme.main_text()
        } else if state.is_hovered() {
            theme.sub_text()
        } else {
            ink(&theme, 0.4)
        };
        let icon = Container::new(render_icon(icon, color, 13.0)).with_uniform_padding(3.0).finish();
        crate::workspace::ide_chrome::tooltip_above(icon, state.is_hovered(), name, &theme, font)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event, _, _| emit(event, action.clone()));
    Box::new(button)
}

/// `words` in the middle of a thin line across the conversation.
pub(super) fn divider(words: &str, view: &ChatView<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let rule = || {
        Container::new(
            ConstrainedBox::new(Empty::new().finish()).with_height(1.0).finish(),
        )
        .with_background_color(theme.outline())
        .finish()
    };
    let words = Text::new(words.to_string(), view.ui, text_size(11.5))
        .with_color(ink(&theme, 0.45))
        .soft_wrap(false)
        .with_clip(warpui::text_layout::ClipConfig::ellipsis())
        .finish();
    let words = ConstrainedBox::new(words)
        .with_max_width(view.ctx.content_width_px * 0.7)
        .finish();
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(Expanded::new(1.0, rule()).finish())
        .with_child(words)
        .with_child(Expanded::new(1.0, rule()).finish())
        .finish()
}

/// "Today", "Yesterday", "Dec 21".
fn day_words(at_ms: i64, now_ms: i64) -> String {
    use chrono::Datelike;
    let (Some(day), Some(today)) = (day_of(at_ms), day_of(now_ms)) else {
        return String::new();
    };
    if day == today {
        crate::i18n::translate("chat.day.today", "Today")
    } else if day.succ_opt() == Some(today) {
        crate::i18n::translate("chat.day.yesterday", "Yesterday")
    } else if day.year() == today.year() {
        day.format("%b %-d").to_string()
    } else {
        day.format("%b %-d, %Y").to_string()
    }
}

/// When something was said, under it: not part of what a selection copies.
pub(super) fn time_text(at_ms: i64, view: &ChatView<'_>) -> Box<dyn Element> {
    Text::new(clock_time(at_ms), view.ui, text_size(11.0))
        .with_color(ink(&view.theme, 0.4))
        .soft_wrap(false)
        .with_selectable(false)
        .finish()
}

/// "3:07 PM", local time.
pub(super) fn clock_time(at_ms: i64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(at_ms).single() {
        Some(time) => time.format("%-I:%M %p").to_string(),
        None => String::new(),
    }
}

pub(super) fn kind_icon(kind: StepKind) -> AppIcon {
    match kind {
        StepKind::Read => AppIcon::File,
        StepKind::Edit => AppIcon::Edit,
        StepKind::Delete => AppIcon::Trash,
        StepKind::Search => AppIcon::Search,
        StepKind::Execute => AppIcon::Terminal,
        StepKind::Fetch => AppIcon::Globe,
        StepKind::Think => AppIcon::Sparkle,
        StepKind::Agent => AppIcon::Agent,
        StepKind::Plan => AppIcon::TaskList,
        StepKind::Other => AppIcon::Tool,
    }
}

/// A step under its group's line: set in, so its icon stands under the
/// group's words.
pub(super) fn under(body: Box<dyn Element>) -> Box<dyn Element> {
    Container::new(body).with_padding_left(19.0).finish()
}

pub(super) fn tally(
    added: Option<u32>,
    removed: Option<u32>,
    view: &ChatView<'_>,
) -> Option<Box<dyn Element>> {
    if added.is_none() && removed.is_none() {
        return None;
    }
    Some(
        Flex::row()
            .with_spacing(4.0)
            .with_child(line_text(
                format!("+{}", added.unwrap_or(0)),
                view.ui,
                12.0,
                view.theme.ui_green(),
            ))
            .with_child(line_text(
                format!("−{}", removed.unwrap_or(0)),
                view.ui,
                12.0,
                view.theme.ui_red(),
            ))
            .finish(),
    )
}

fn step_line(step: &Step, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let detail = extras.chat.and_then(|chat| chat.detail(&step.id));
    step_block(step, detail, view, extras)
}

/// Whether a step shows its details, and the key that flips that. Only a
/// working subagent starts open; the two states have their own keys, so one
/// that finishes folds by itself.
pub(super) fn step_open(step: &Step, detail: Option<&Detail<'_>>, view: &ChatView<'_>) -> (bool, String) {
    let starts_open = step.running && detail.is_some_and(|d| matches!(d.body, Body::Agent { .. }));
    let key = format!("chat-step{}:{}", if starts_open { "-shut" } else { "" }, step.id);
    (view.open.contains(&key) != starts_open, key)
}

/// One step on one line: its icon, the action word, a file chip or what the
/// command is for (else the command itself), line counts for edits. Unfinished steps shimmer and count seconds;
/// finished ones recede into a quieter colour. Click for the details.
pub(super) fn step_block(
    step: &Step,
    detail: Option<Detail<'_>>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let (open, detail_key) = step_open(step, detail.as_ref(), view);
    let plain = step
        .detail
        .clone()
        .or_else(|| (step.label.chars().count() > 72).then(|| step.label.clone()));
    let quiet = ink(&theme, 0.5);
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0);
    let icon = if step.kind == StepKind::Think { AppIcon::Sparkle } else { kind_icon(step.kind) };
    row = row.with_child(render_icon(icon, ink(&theme, 0.45), 13.0));
    if step.running {
        let words = [
            step.verb.as_ref().map(|v| super::steps::verb_label(v)),
            if step.file.is_some() {
                None
            } else if matches!(step.kind, super::layout::StepKind::Plan) {
                Some(super::steps::verb_label(&step.label))
            } else {
                Some(step.label.clone())
            },
        ]
        .into_iter()
        .flatten()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        row =
            row.with_child(Shrinkable::new(1.0, shimmer(view, &detail_key, words, 13.0)).finish());
    } else if let Some(verb) = &step.verb {
        row = row.with_child(line_text(
            super::steps::verb_label(verb),
            view.ui,
            13.0,
            if step.failed { theme.ui_red() } else { quiet },
        ));
    }
    if let Some(file) = step.file.as_ref().filter(|_| extras.chat.is_some()) {
        let name = line_text(file.clone(), view.ui, 13.0, ink(&theme, 0.72));
        row = row.with_child(Shrinkable::new(1.0, name).finish());
    } else if let Some(file) = &step.file {
        row = row.with_child(
            Shrinkable::new(
                1.0,
                Container::new(line_text(file.clone(), view.mono, 12.0, ink(&theme, 0.72)))
                    .with_padding_left(4.0)
                    .with_padding_right(4.0)
                    .with_padding_top(1.0)
                    .with_padding_bottom(1.0)
                    .with_background_color(ink(&theme, 0.07))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .finish(),
            )
            .finish(),
        );
    } else if !step.running && !step.label.is_empty() {
        let font = if step.mono { view.mono } else { view.ui };
        let label = super::layout::first_line(&step.label, 200);
        let label = if matches!(step.kind, super::layout::StepKind::Plan) {
            super::steps::verb_label(&label)
        } else {
            label
        };
        row = row.with_child(
            Shrinkable::new(
                1.0,
                line_text(label, font, if step.mono { 12.5 } else { 13.0 }, quiet),
            )
            .finish(),
        );
    }
    if !step.running {
        if let Some(t) = tally(step.added, step.removed, view) {
            row = row.with_child(t);
        }
    }
    if let (true, Some(start)) = (step.running, step.started_at) {
        row = row.with_child(line_text(
            running_time(start, view.now_ms),
            view.ui,
            11.0,
            ink(&theme, 0.4),
        ));
    }
    let exit = detail.as_ref().and_then(|d| d.exit_code).filter(|code| *code != 0);
    let took = detail
        .as_ref()
        .filter(|d| !open && !step.running && matches!(d.body, Body::Command { .. }))
        .and_then(|d| d.took_ms)
        .filter(|ms| *ms >= 1000);
    if let Some(ms) = took {
        row = row.with_child(line_text(duration_words(ms), view.ui, 11.0, ink(&theme, 0.4)));
    }
    if let Some(code) = exit {
        row = row.with_child(line_text(format!("exit {code}"), view.ui, 11.0, theme.ui_red()));
    } else if step.failed {
        row = row.with_child(line_text(crate::i18n::translate("chat.step.failed", "failed"), view.ui, 12.0, theme.ui_red()));
    }
    let row = Container::new(row.finish())
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .finish();
    let opens = match &detail {
        Some(_) => true,
        // Without stored details, the full command or path is all there is.
        None => plain.is_some(),
    };
    if !opens {
        return row;
    }
    let head = opening(&detail_key, row, open, view, &extras.emit);
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(head);
    if open {
        let body = match (detail, plain) {
            (Some(detail), _) => detail_view::draw(step, &detail, view, extras),
            (None, Some(plain)) => {
                let plain = detail_view::well(text(plain, view.mono, 12.0, quiet), view);
                Container::new(plain).with_padding_top(2.0).with_padding_bottom(6.0).finish()
            }
            (None, None) => Empty::new().finish(),
        };
        column = column.with_child(under(body));
    }
    column.finish()
}

/// A line that opens to more: its chevron shows under the pointer and while
/// open. Its place is always kept, so nothing moves.
fn opening(key: &str, row: Box<dyn Element>, open: bool, view: &ChatView<'_>, emit: &Emit) -> Box<dyn Element> {
    let (color, action, emit) = (ink(&view.theme, 0.45), ChatAction::Toggle(key.to_string()), emit.clone());
    Box::new(
        Hoverable::new(view.ctx.mouse_state(key), move |state| {
            let icon = if open { AppIcon::ChevronDown } else { AppIcon::ChevronRight };
            let mark = if open || state.is_hovered() {
                render_icon(icon, color, 12.0)
            } else {
                ConstrainedBox::new(Empty::new().finish()).with_width(12.0).with_height(12.0).finish()
            };
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(Shrinkable::new(1.0, row).finish())
                .with_child(mark)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| emit(event, action.clone())),
    )
}

/// Back-to-back steps under one tally ("6 commands · 3 edits"). Folded until
/// clicked; while the agent works on them the newest few stay listed.
fn run(
    key: &str,
    steps: &[Step],
    active: bool,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let open_key = format!("chat-run:{key}");
    let open = view.open.contains(&open_key);
    let done: Vec<Step> = steps.iter().filter(|s| !s.running).cloned().collect();
    let live = done.is_empty();
    let summary = run_summary(if live { steps } else { &done });
    let quiet = ink(&theme, 0.5);
    let icon = render_icon(kind_icon(dominant_kind(steps)), ink(&theme, 0.45), 13.0);
    let label = if live {
        shimmer(view, &open_key, summary, 13.0)
    } else {
        line_text(summary, view.ui, 13.0, quiet)
    };
    let chevron = render_icon(
        if open {
            AppIcon::ChevronDown
        } else {
            AppIcon::ChevronRight
        },
        ink(&theme, 0.45),
        12.0,
    );
    let mut header_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(icon)
        .with_child(Shrinkable::new(1.0, label).finish());
    let failed = steps.iter().filter(|step| step.failed).count();
    if failed > 0 {
        header_row = header_row.with_child(line_text(
            crate::i18n::translate_fmt("chat.run.failed", "{count} failed", &[("count", &failed.to_string())]),
            view.ui,
            12.0,
            theme.ui_red(),
        ));
    }
    let header_row = Container::new(header_row.with_child(chevron).finish())
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .finish();
    let header = clickable(
        &open_key,
        header_row,
        ChatAction::Toggle(open_key.clone()),
        view,
        &extras.emit,
    );
    let shown: &[Step] = if open {
        steps
    } else if active {
        &steps[steps.len().saturating_sub(ACTIVE_TAIL)..]
    } else {
        &[]
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header);
    for step in shown {
        column = column.with_child(under(step_line(step, view, extras)));
    }
    column.finish()
}

/// The files a finished turn touched, with what each cost.
fn changes(
    files: &[ChangedFile],
    turn_id: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let border = theme.outline();
    let added: u32 = files.iter().map(|f| f.added).sum();
    let removed: u32 = files.iter().map(|f| f.removed).sum();
    let turn = extras.turn_of.and_then(|turn_of| turn_of(turn_id));
    let from = turn.map(|turn| dragent_host::chat::UndoFrom::Turn { turn });
    let known = from
        .as_ref()
        .and_then(|from| extras.undo.and_then(|undo| undo.look(from)));
    let undoable = known.map_or(0, |look| super::undo::UndoState::undoable(look.files()));
    let undone = extras
        .chat
        .zip(turn)
        .is_some_and(|(chat, turn)| files.iter().all(|file| chat.was_undone(turn, &file.path)));
    let mut header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(render_icon(AppIcon::GitCompare, ink(&theme, 0.45), 13.0))
        .with_child(
            Expanded::new(
                1.0,
                line_text(
                    match files.len() {
                        1 => crate::i18n::translate("chat.changes.one", "1 file changed"),
                        many => crate::i18n::translate_fmt(
                            "chat.changes.files",
                            "{n} files changed",
                            &[("n", &many.to_string())],
                        ),
                    },
                    view.ui,
                    13.0,
                    theme.main_text(),
                ),
            )
            .finish(),
        );
    if let Some(t) = tally(Some(added), Some(removed), view) {
        header = header.with_child(t);
    }
    if undone {
        header = header.with_child(line_text(
            crate::i18n::translate("chat.changes.undone", "Undone"),
            view.ui,
            12.0,
            ink(&theme, 0.45),
        ));
    } else if let Some(turn) = turn.filter(|_| extras.chat.is_none_or(|chat| !chat.is_beside())) {
        if undoable > 0 {
            let confirm = format!("undo:confirm:{turn}");
            if view.open.contains(&confirm) {
                header = header
                    .with_child(line_text(
                        match undoable {
                            1 => crate::i18n::translate(
                                "chat.changes.undo-ask-one",
                                "Undo changes to 1 file?",
                            ),
                            many => crate::i18n::translate_fmt(
                                "chat.changes.undo-ask",
                                "Undo changes to {n} files?",
                                &[("n", &many.to_string())],
                            ),
                        },
                        view.ui,
                        12.0,
                        theme.sub_text(),
                    ))
                    .with_child(clickable(
                        &format!("undo:cancel:{turn}"),
                        line_text(
                            crate::i18n::translate("chat.changes.cancel", "Cancel"),
                            view.ui,
                            12.0,
                            ink(&theme, 0.5),
                        ),
                        ChatAction::Toggle(confirm.clone()),
                        view,
                        &extras.emit,
                    ))
                    .with_child(clickable(
                        &format!("undo:yes:{turn}"),
                        line_text(
                            crate::i18n::translate("chat.changes.undo-yes", "Undo"),
                            view.ui,
                            12.0,
                            theme.main_text(),
                        ),
                        ChatAction::Undo { turn },
                        view,
                        &extras.emit,
                    ));
            } else {
                header = header.with_child(clickable(
                    &format!("undo:{turn}"),
                    line_text(
                        crate::i18n::translate("chat.changes.undo", "Undo"),
                        view.ui,
                        12.0,
                        ink(&theme, 0.5),
                    ),
                    ChatAction::Toggle(confirm),
                    view,
                    &extras.emit,
                ));
            }
        }
    }
    let mut card = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(
            Container::new(header.finish())
                .with_padding_left(12.0)
                .with_padding_right(10.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_corner_radius(CornerRadius::with_top(Radius::Pixels(9.0)))
                .with_border(Border::bottom(1.0).with_border_color(border))
                .finish(),
        );
    for (index, file) in files.iter().enumerate() {
        let fold = turn.and_then(|turn| turn_diff::button(turn, &file.path, view, extras));
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                Expanded::new(
                    1.0,
                    line_text(file.name.clone(), view.ui, 13.0, ink(&theme, 0.72)),
                )
                .finish(),
            );
        if let Some(t) = tally(Some(file.added), Some(file.removed), view) {
            row = row.with_child(t);
        }
        let cell = Container::new(row.finish())
            .with_padding_left(if fold.is_some() { 4.0 } else { 12.0 })
            .with_padding_right(10.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish();
        // Only a chat can open the diff; elsewhere the row is plain.
        let cell = if extras.chat.is_some() {
            let key = format!("chat-diff:{turn_id}:{}", file.path);
            let open = ChatAction::OpenDiff { path: file.path.clone() };
            with_file_menu(&file.path, clickable(&key, cell, open, view, &extras.emit), extras)
        } else {
            cell
        };
        let cell = match fold {
            Some(fold) => Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Container::new(fold).with_padding_left(8.0).finish())
                .with_child(Expanded::new(1.0, cell).finish())
                .finish(),
            None => cell,
        };
        let mut part = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(cell);
        if let Some(under) = turn.and_then(|turn| turn_diff::under(turn, &file.path, view, extras)) {
            part = part.with_child(under);
        }
        let mut part = Container::new(part.finish());
        if index > 0 {
            part = part.with_border(Border::top(1.0).with_border_color(border));
        }
        card = card.with_child(part.finish());
    }
    let card = Container::new(card.finish())
        .with_background_color(theme.surface_1())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .finish();
    // The undo question is asked when the pointer comes in, never for every
    // card at once.
    match turn.filter(|_| known.is_none()) {
        Some(turn) => {
            let emit = extras.emit.clone();
            Hoverable::new(view.ctx.mouse_state(&format!("changes-hover:{turn_id}")), move |_| {
                card
            })
            .on_hover(move |hovered, event, _, _| {
                if hovered {
                    emit(event, ChatAction::UndoAsk { turn });
                }
            })
            .finish()
        }
        None => card,
    }
}

/// Weighted label used by the chat's headings (kept for callers drawing
/// empty states in the same style).
pub fn heading(content: &str, view: &ChatView<'_>) -> Box<dyn Element> {
    Text::new(
        content.to_string(),
        view.ui,
        crate::theme::type_scale::heading(),
    )
    .with_color(view.theme.main_text())
    .with_style(Properties {
        weight: Weight::Semibold,
        ..Default::default()
    })
    .finish()
}
