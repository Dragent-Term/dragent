//! An agent's work among a terminal's commands: what was asked, one line
//! saying who is on it, its steps and answer in the chat's own layout, and a
//! button to write back. The terminal's input stays the terminal's.

use std::collections::HashSet;
use std::rc::Rc;

use warpui::elements::{
    ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable,
    MainAxisSize, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui::ViewHandle;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::{ChatAction, Emit};
use super::dragent::{entries_from_blocks, waiting_on_you};
use super::from_events::Conversation;
use super::layout::{layout_with, running_time, Activity, Clock, Line, Options};
use super::view::{
    clickable, copy_button, ink, line_text, render_line, time_text, ChatView, Extras,
};
use crate::agent::controller::block::{AgentBlock, AgentBlockKind};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::BlockRenderContext;
use crate::terminal::view::actions::{SuggestAct, TerminalAction};
use crate::theme::{text_size, Theme};
use crate::workspace::InputEditor;

/// What the agent's call did, as the chat opens it under its line. `None`
/// when the conversation has nothing of it.
pub fn call_details(
    conversation: &Conversation,
    call: &str,
    agent: &str,
    ctx: &BlockRenderContext<'_>,
    open: &HashSet<String>,
    emit: Emit,
) -> Option<Box<dyn Element>> {
    let ui = crate::fonts::ui_role(ctx.mono);
    let view = ChatView { ctx, theme: ctx.theme, ui, mono: ctx.mono, now_ms: 0, open, you_extras: None };
    let extras = Extras { emit, chat: Some(conversation), agent, left: true, ..Extras::terminal() };
    let steps = conversation.steps_of(call).iter();
    let parts: Vec<_> = steps
        .filter_map(|step| Some(super::detail_view::draw(step, &conversation.detail(&step.id)?, &view, &extras)))
        .collect();
    (!parts.is_empty()).then(|| {
        let column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(6.0);
        column.with_children(parts).finish()
    })
}

/// Wider than this and an answer is hard to read.
const LANE: f32 = 820.0;

/// What a terminal's agent blocks need from the tab around them.
pub struct Turns<'a> {
    pub ctx: BlockRenderContext<'a>,
    /// All of the tab's blocks.
    pub blocks: &'a [AgentBlock],
    /// Keys of the lines the person opened.
    pub open: &'a HashSet<String>,
    /// The newest turn's block.
    pub latest: Option<usize>,
    /// An agent works in this tab.
    pub busy: bool,
    /// The person may stop it and write to it: not someone only watching.
    pub may_act: bool,
}

/// The newest turn in `blocks`, unless something was asked after it.
pub(crate) fn latest_turn(blocks: &[AgentBlock]) -> Option<usize> {
    blocks
        .iter()
        .rev()
        .find(|block| matches!(block.kind, AgentBlockKind::TurnGroup { .. } | AgentBlockKind::UserQuery { .. }))
        .filter(|block| matches!(block.kind, AgentBlockKind::TurnGroup { .. }))
        .map(|block| block.id)
}

/// More than one person has written here: a shared terminal.
pub(crate) fn several_people(blocks: &[AgentBlock]) -> bool {
    let mut names = blocks.iter().filter_map(|block| match &block.kind {
        AgentBlockKind::UserQuery { author: Some(author), .. } => Some(&author.display_name),
        _ => None,
    });
    let first = names.next();
    names.any(|name| Some(name) != first)
}

/// The turn's block and what was said right after it: a turn that ended has
/// its answer beside it.
fn with_answer(blocks: &[AgentBlock], turn: usize) -> &[AgentBlock] {
    let Some(at) = blocks.iter().position(|block| block.id == turn) else {
        return &[];
    };
    let said = blocks[at + 1..]
        .iter()
        .take_while(|block| matches!(block.kind, AgentBlockKind::AgentMessage { .. }))
        .count();
    &blocks[at..=at + said]
}

/// `block` is an answer its turn shows.
pub(crate) fn shown_with_its_turn(blocks: &[AgentBlock], block: &AgentBlock) -> bool {
    if !matches!(block.kind, AgentBlockKind::AgentMessage { .. }) {
        return false;
    }
    let Some(at) = blocks.iter().position(|other| other.id == block.id) else {
        return false;
    };
    blocks[..at]
        .iter()
        .rev()
        .find(|before| !matches!(before.kind, AgentBlockKind::AgentMessage { .. }))
        .is_some_and(|before| matches!(before.kind, AgentBlockKind::TurnGroup { .. }))
}

/// `None`: `block` is drawn by its own renderer (a decision, an error…).
pub(crate) fn render(
    block: &AgentBlock,
    turns: &Turns<'_>,
    theme: Theme,
    mono: FamilyId,
    checkpoints: &HashSet<usize>,
    card: &dyn Fn(&AgentBlock) -> Box<dyn Element>,
) -> Option<Box<dyn Element>> {
    let mine = matches!(
        block.kind,
        AgentBlockKind::UserQuery { .. }
            | AgentBlockKind::TurnGroup { .. }
            | AgentBlockKind::ActivityGroup { .. }
            | AgentBlockKind::AgentMessage { .. }
            | AgentBlockKind::ToolStep { .. }
            | AgentBlockKind::ThinkingStep { .. }
            | AgentBlockKind::ActionResult { .. }
    );
    if !mine {
        return None;
    }
    if shown_with_its_turn(turns.blocks, block) {
        return Some(warpui::elements::Empty::new().finish());
    }
    let ui = crate::fonts::ui_role(mono);
    let several_people = several_people(turns.blocks);
    let you_extras = |_: &str| {
        crate::terminal::view::terminal_agent_transcript::you_extras(
            block,
            checkpoints.contains(&block.id),
            several_people,
            &turns.ctx,
            theme,
            ui,
        )
    };
    let view = ChatView {
        ctx: &turns.ctx,
        theme,
        ui,
        mono,
        now_ms: chrono::Utc::now().timestamp_millis(),
        open: turns.open,
        you_extras: Some(&you_extras),
    };
    let extras = Extras { emit: emit(block.id), left: true, ..Extras::terminal() };
    let body = match &block.kind {
        AgentBlockKind::TurnGroup { agent, started_at_ms, duration_ms, status_note, .. } => {
            let turn = Turn {
                id: block.id,
                agent: agent.as_deref(),
                started_at: *started_at_ms,
                running: duration_ms.is_none() && turns.busy,
                note: status_note.as_deref(),
            };
            turn.draw(block, turns, &view, &extras, card)
        }
        _ => {
            let lines = layout_with(&entries_from_blocks(std::slice::from_ref(block)), &[], Options::default());
            let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
            for line in lines.iter().filter(|line| !matches!(line, Line::Clock { .. })) {
                column = column.with_child(render_line(line, &view, &extras, card));
            }
            column.finish()
        }
    };
    let lane = ConstrainedBox::new(body).with_max_width(lane_width(turns.ctx.content_width_px)).finish();
    Some(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(Shrinkable::new(1.0, lane).finish())
            .finish(),
    )
}

/// How wide an agent's work is drawn in `width`.
pub(crate) fn lane_width(width: f32) -> f32 {
    width.min(LANE)
}

fn emit(block_id: usize) -> Emit {
    let terminal = super::actions::terminal_emit();
    Rc::new(move |event, action| match action {
        // A file it changed opens like a path the terminal printed.
        ChatAction::OpenDiff { path } => {
            event.dispatch_typed_action(TerminalAction::OpenLink { block_id, url: path })
        }
        action => terminal(event, action),
    })
}

struct Turn<'a> {
    id: usize,
    agent: Option<&'a str>,
    started_at: i64,
    running: bool,
    note: Option<&'a str>,
}

impl Turn<'_> {
    fn draw(
        &self,
        block: &AgentBlock,
        turns: &Turns<'_>,
        view: &ChatView<'_>,
        extras: &Extras<'_>,
        card: &dyn Fn(&AgentBlock) -> Box<dyn Element>,
    ) -> Box<dyn Element> {
        let blocks = match with_answer(turns.blocks, block.id) {
            [] => std::slice::from_ref(block),
            blocks => blocks,
        };
        let options = Options {
            working: self.running,
            waiting: self.running && waiting_on_you(blocks),
            fold: true,
            open: Some(view.open),
            ..Options::default()
        };
        let mut lines = layout_with(&entries_from_blocks(blocks), &[], options);
        if self.running && lines.is_empty() {
            lines.push(self.starting());
        }
        let done = lines.iter().find_map(|line| match line {
            Line::Clock { key, clock } if !clock.running => Some((key.clone(), clock.clone())),
            _ => None,
        });
        // The answer's buttons go under all of the turn, beside Reply.
        let mut answer = None;
        for line in &mut lines {
            if let Line::Reply { key, text, last_reply, at, .. } = line {
                if std::mem::take(last_reply) {
                    answer = Some((key.clone(), text.clone(), *at));
                }
            }
        }
        if let Some(Line::Reply { after_work, .. }) = lines.iter_mut().find(|line| !finished_clock(line)) {
            // Right under who says it.
            *after_work = true;
        }
        if shows_running_step(&lines) {
            lines.retain(|line| !matches!(line, Line::Clock { .. }));
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.header(done, turns, view, extras));
        for line in lines.iter().filter(|line| !finished_clock(line)) {
            column = column.with_child(render_line(line, view, extras, card));
        }
        if !self.running {
            column = column.with_child(self.footer(answer, turns, view, extras));
        }
        column.finish()
    }

    /// Before the first word or step.
    fn starting(&self) -> Line<AgentBlock> {
        Line::Clock {
            key: format!("clock:start:{}", self.id),
            clock: Clock {
                started_at: Some(self.started_at),
                completed_at: None,
                running: true,
                waiting: false,
                now: Some(Activity {
                    label: crate::i18n::translate(crate::terminal::ids::BLOCK_THINKING, "Thinking"),
                    since: Some(self.started_at),
                    kind: None,
                }),
                fold: None,
            },
        }
    }

    /// Who works, for how long, and Stop; after, how long it took, which
    /// opens to the steps.
    fn header(
        &self,
        done: Option<(String, Clock)>,
        turns: &Turns<'_>,
        view: &ChatView<'_>,
        extras: &Extras<'_>,
    ) -> Box<dyn Element> {
        let theme = &view.theme;
        let quiet = ink(theme, 0.5);
        let (name, icon) = crate::terminal::render::agent_transcript::speaker(self.agent, theme);
        let name = Text::new(name, view.ui, text_size(13.0))
            .with_color(theme.main_text())
            .with_style(Properties { weight: Weight::Medium, ..Default::default() })
            .soft_wrap(false)
            .finish();
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(icon)
            .with_child(name);
        if self.running {
            row = row.with_child(line_text(running_time(self.started_at, view.now_ms), view.ui, 12.0, quiet));
            if turns.may_act {
                row = row
                    .with_child(Expanded::new(1.0, warpui::elements::Empty::new().finish()).finish())
                    .with_child(pill(
                        &format!("turn-stop:{}", self.id),
                        AppIcon::Square,
                        &crate::i18n::translate("terminal.turn.stop", "Stop"),
                        TerminalAction::StopAgentStream,
                        view,
                    ));
            }
            return Container::new(row.finish()).with_padding_bottom(4.0).finish();
        }
        let mut words = done
            .as_ref()
            .and_then(|(_, clock)| super::layout::clock_label(clock, view.now_ms))
            .unwrap_or_default();
        if let Some(note) = self.note.filter(|note| !note.is_empty()) {
            words = if words.is_empty() { note.to_string() } else { format!("{words} · {note}") };
        }
        if !words.is_empty() {
            row = row.with_child(Shrinkable::new(1.0, line_text(words, view.ui, 12.0, quiet)).finish());
        }
        let fold = done.and_then(|(key, clock)| Some((key, clock.fold.filter(|fold| fold.hides)?)));
        let Some((key, fold)) = fold else {
            return Container::new(row.finish()).with_padding_bottom(4.0).finish();
        };
        let chevron = if fold.open { AppIcon::ChevronDown } else { AppIcon::ChevronRight };
        let row = row.with_child(render_icon(chevron, ink(theme, 0.45), 12.0)).finish();
        let row = clickable(&key, row, ChatAction::Toggle(key.clone()), view, &extras.emit);
        Container::new(row).with_padding_bottom(4.0).finish()
    }

    /// Reply, copy, and when it was said.
    fn footer(
        &self,
        answer: Option<(String, String, Option<i64>)>,
        turns: &Turns<'_>,
        view: &ChatView<'_>,
        extras: &Extras<'_>,
    ) -> Box<dyn Element> {
        let can_reply = turns.latest == Some(self.id) && turns.may_act && !turns.busy;
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0);
        if can_reply {
            let reply = pill(
                &format!("turn-reply:{}", self.id),
                AppIcon::CornerDownLeft,
                &crate::i18n::translate("terminal.turn.reply", "Reply"),
                TerminalAction::Suggest(SuggestAct::Ask),
                view,
            );
            row = row.with_child(Container::new(reply).with_padding_right(4.0).finish());
        }
        if let Some((key, text, at)) = answer {
            row = row.with_child(copy_button(&key, &text, view, extras));
            if let Some(at) = at {
                row = row.with_child(Container::new(time_text(at, view)).with_padding_left(4.0).finish());
            }
        }
        Container::new(row.finish()).with_padding_top(6.0).finish()
    }
}

fn finished_clock<C>(line: &Line<C>) -> bool {
    matches!(line, Line::Clock { clock, .. } if !clock.running)
}

/// The step the agent is on shows with its own time: the live line under it
/// would only say it again.
fn shows_running_step<C>(lines: &[Line<C>]) -> bool {
    let above = lines.iter().rev().find(|line| !matches!(line, Line::Clock { clock, .. } if clock.running));
    let waiting = lines.iter().any(|line| matches!(line, Line::Clock { clock, .. } if clock.waiting));
    !waiting
        && match above {
            Some(Line::Run { steps, active: true, .. }) => steps.last().is_some_and(|step| step.running),
            Some(Line::Step { step, .. }) => step.running,
            _ => false,
        }
}

/// A quiet button with its icon and name.
fn pill(key: &str, icon: AppIcon, name: &str, action: TerminalAction, view: &ChatView<'_>) -> Box<dyn Element> {
    let (theme, font, name) = (view.theme, view.ui, name.to_string());
    Box::new(
        Hoverable::new(view.ctx.mouse_state(key), move |state| {
            let color = if state.is_hovered() { theme.main_text() } else { ink(&theme, 0.7) };
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(icon, color, 12.0))
                    .with_child(line_text(name.clone(), font, 12.0, color))
                    .finish(),
            )
            .with_background_color(ink(&theme, if state.is_hovered() { 0.1 } else { 0.05 }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_horizontal_padding(9.0)
            .with_vertical_padding(4.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(action.clone())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: usize, kind: AgentBlockKind) -> AgentBlock {
        AgentBlock::new(id, uuid::Uuid::nil(), kind)
    }

    #[test]
    fn only_the_newest_turn_is_written_back_to() {
        let turn = |id| {
            block(
                id,
                AgentBlockKind::TurnGroup {
                    agent: None,
                    children: vec![],
                    expanded: false,
                    started_at_ms: 0,
                    duration_ms: Some(1),
                    status_note: None,
                },
            )
        };
        let asked = |id| {
            block(
                id,
                AgentBlockKind::UserQuery {
                    text: "Fix it".into(),
                    author: None,
                    attached_blocks: vec![],
                    attachments: vec![],
                    checkpoint: None,
                },
            )
        };
        let said = |id| block(id, AgentBlockKind::AgentMessage { text: "Done.".into(), is_streaming: false });
        let blocks = [asked(1), turn(2), said(3), asked(4), said(5)];
        assert_eq!(latest_turn(&blocks[..3]), Some(2));
        assert_eq!(with_answer(&blocks, 2).len(), 2);
        assert!(shown_with_its_turn(&blocks, &blocks[2]));
        assert!(!shown_with_its_turn(&blocks, &blocks[4]), "it has no turn to stand in");
        assert_eq!(latest_turn(&[]), None);
        assert_eq!(latest_turn(&[asked(1), turn(2), asked(3), turn(4)]), Some(4));
        assert_eq!(latest_turn(&[asked(1), turn(2), asked(3)]), None, "the last question has no answer yet");
    }
}
