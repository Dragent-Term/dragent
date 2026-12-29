//! What a step opens to: the command and its output, a file's diff, a
//! thought, or a subagent's own steps.

use std::path::Path;

use warpui::color::ColorU;
use warpui::fonts::FamilyId;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement, Text,
};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::detail;
use super::diff_comment;
use super::layout::{duration_words, Step};
use super::step_detail::{tail_lines, Body, Detail, Diff, DiffRow, Output, RowKind};
use super::view::{clickable, copy_button, ink, line_text, step_block, text, ChatView, Extras};
use dragent_viewer::terminal::render::ansi_text;

use crate::terminal::render::term_colors::{command_output, painted_text};
use crate::theme::{type_scale, Theme};

/// Output lines shown while a command runs, and once it has ended.
const RUNNING_TAIL: usize = 6;
pub(super) const DONE_TAIL: usize = 12;
/// The most drawn after "Show all".
pub(super) const ALL_LINES: usize = 2_000;
/// One output or diff line is cut here: a minified file must not stall a frame.
const LINE_CHARS: usize = 400;
const DIFF_ROWS: usize = 60;
const COMMAND_LINES: usize = 6;
/// A working subagent's newest steps.
const AGENT_TAIL: usize = 3;

fn all_key(id: &str) -> String {
    format!("chat-all:{id}")
}

/// Lines as a terminal would leave them: a line redrawn with `\r` shows its
/// last drawing, and very long ones are cut.
pub(super) fn tidy(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let line = line.trim_end_matches('\r');
            let line = line.rsplit('\r').next().unwrap_or(line);
            match line.char_indices().nth(LINE_CHARS) {
                Some((cut, _)) => format!("{}…", &line[..cut]),
                None => line.to_string(),
            }
        })
        .collect();
    lines.join("\n")
}

fn link(key: String, words: String, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let body = line_text(words, view.ui, 12.0, view.theme.sub_text());
    let body = Container::new(body).with_vertical_padding(2.0).finish();
    clickable(
        &key.clone(),
        body,
        ChatAction::Toggle(key),
        view,
        &extras.emit,
    )
}

/// "Show all (120 earlier lines)" / "Show less", under `key`.
pub(super) fn more(
    key: &str,
    all: bool,
    hidden: usize,
    what: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Option<Box<dyn Element>> {
    if !all && hidden > 0 {
        let (k, english) = match (what, hidden == 1) {
            ("step", true) => ("chat.more.show-all-step-one", "Show all ({hidden} more step)"),
            ("step", false) => ("chat.more.show-all-step-other", "Show all ({hidden} more steps)"),
            (_, true) => ("chat.more.show-all-line-one", "Show all ({hidden} more line)"),
            (_, false) => ("chat.more.show-all-line-other", "Show all ({hidden} more lines)"),
        };
        let words = crate::i18n::translate_fmt(k, english, &[("hidden", &hidden.to_string())]);
        Some(link(key.to_string(), words, view, extras))
    } else if all {
        Some(link(
            key.to_string(),
            crate::i18n::translate("chat.message.show-less", "Show less"),
            view,
            extras,
        ))
    } else {
        None
    }
}

/// The tinted box commands and output sit in.
pub(super) fn well(child: Box<dyn Element>, view: &ChatView<'_>) -> Box<dyn Element> {
    Container::new(child)
        .with_horizontal_padding(12.0)
        .with_vertical_padding(9.0)
        .with_background_color(ink(&view.theme, 0.06))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

/// Printed text in its own colours, or in ours where it has none.
pub(super) fn painted(raw: &str, color: ColorU, theme: Theme, mono: FamilyId) -> Box<dyn Element> {
    // Colours the program chose itself win over ours.
    if raw.contains('\u{1b}') {
        let lines = ansi_text::parse(raw);
        return ansi_text::ansi_lines_element(&lines, theme, mono, type_scale::small());
    }
    let (text, paint) = command_output(raw, &theme);
    painted_text(text, &paint, mono, type_scale::small(), color).finish()
}

/// The end of what was printed, with a way to see the rest.
pub(super) fn output_lines(
    output: &Output,
    tail: usize,
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Vec<Box<dyn Element>> {
    if output.is_empty() {
        return Vec::new();
    }
    let all = view.open.contains(key);
    let (shown, hidden) = output.tail(if all { ALL_LINES } else { tail });
    let mut parts = Vec::new();
    parts.extend(more(key, all, hidden, "line", view, extras));
    if all && (hidden > 0 || output.trimmed) {
        parts.push(text(
            &crate::i18n::translate("chat.detail.earlier-output", "Earlier output isn't kept here."),
            view.ui,
            11.5,
            ink(&view.theme, 0.4),
        ));
    }
    parts.push(painted(&tidy(shown), view.theme.sub_text(), view.theme, view.mono));
    parts
}

/// "$ command", cut to a few lines unless `all`.
pub(super) fn command_line(
    command: &str,
    all: bool,
    view: &ChatView<'_>,
) -> (Box<dyn Element>, usize) {
    let lines = command.trim_end().lines().count();
    let hidden = if all {
        0
    } else {
        lines.saturating_sub(COMMAND_LINES)
    };
    let shown: Vec<&str> = command.trim_end().lines().take(lines - hidden).collect();
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(line_text("$", view.mono, 12.0, ink(&view.theme, 0.45)))
        .with_child(
            Expanded::new(
                1.0,
                Text::new(tidy(&shown.join("\n")), view.mono, type_scale::small())
                    .with_color(view.theme.main_text())
                    .finish(),
            )
            .finish(),
        )
        .finish();
    (row, hidden)
}

pub(super) fn column(parts: Vec<Box<dyn Element>>) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0);
    column.extend(parts);
    column.finish()
}

fn marks(row: &DiffRow, width: usize) -> (String, &'static str) {
    match row {
        DiffRow::Gap(_) => (" ".repeat(width), " "),
        DiffRow::Line { kind, old, new, .. } => {
            let number = if *kind == RowKind::Removed {
                *old
            } else {
                *new
            };
            let number = number.map_or_else(String::new, |n| n.to_string());
            let sign = match kind {
                RowKind::Added => "+",
                RowKind::Removed => "−",
                RowKind::Context => " ",
            };
            (format!("{number:>width$}"), sign)
        }
    }
}

/// A file's changes: numbered, added and removed lines tinted, the unchanged
/// stretches folded.
pub(super) fn diff(
    diff: &Diff,
    path: &str,
    key: &str,
    limit: usize,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let all = view.open.contains(key);
    let shown = diff.rows.len().min(if all { ALL_LINES } else { limit });
    let language = dragent_editor::Language::from_path(Path::new(path));
    let size = type_scale::small();
    let width = diff
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Line { old, new, .. } => (*old).max(*new),
            DiffRow::Gap(_) => None,
        })
        .max()
        .map_or(0, |n| n.to_string().len());
    let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for (at, row) in diff.rows[..shown].iter().enumerate() {
        let line = match row {
            DiffRow::Gap(count) => {
                let words = match count {
                    0 => "⋯".to_string(),
                    1 => crate::i18n::translate("chat.detail.unchanged-line-one", "⋯ 1 unchanged line"),
                    n => crate::i18n::translate_fmt(
                        "chat.detail.unchanged-lines-other",
                        "⋯ {n} unchanged lines",
                        &[("n", &n.to_string())],
                    ),
                };
                Container::new(line_text(words, view.mono, 11.0, ink(&theme, 0.4)))
                    .with_horizontal_padding(10.0)
                    .with_vertical_padding(3.0)
                    .with_background_color(ink(&theme, 0.03))
                    .finish()
            }
            DiffRow::Line {
                kind, text: source, ..
            } => {
                let (number, sign) = marks(row, width);
                let (mark, tint) = match kind {
                    RowKind::Added => (
                        theme.ui_green(),
                        ColorU {
                            a: 30,
                            ..theme.ui_green()
                        },
                    ),
                    RowKind::Removed => (
                        theme.ui_red(),
                        ColorU {
                            a: 30,
                            ..theme.ui_red()
                        },
                    ),
                    RowKind::Context => (ink(&theme, 0.4), ColorU::transparent_black()),
                };
                let source = tidy(source);
                let code = crate::workspace::highlighted_source(
                    &source,
                    language,
                    &theme,
                    view.mono,
                    size,
                    warpui::fonts::Weight::Normal,
                    false,
                )
                .finish();
                let gutter = if width > 0 {
                    format!("{number}  {sign} ")
                } else {
                    format!("{sign} ")
                };
                let row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_child(
                        Text::new(gutter, view.mono, size)
                            .with_color(mark)
                            .soft_wrap(false)
                            .finish(),
                    )
                    .with_child(Expanded::new(1.0, code).finish())
                    .finish();
                Container::new(row)
                    .with_horizontal_padding(10.0)
                    .with_background_color(tint)
                    .finish()
            }
        };
        let Some(commenting) = extras.commenting else {
            body.add_child(line);
            continue;
        };
        body.add_child(match row {
            DiffRow::Line { .. } => diff_comment::row(line, key, at, commenting, view, extras),
            DiffRow::Gap(_) => line,
        });
        if let Some(card) = diff_comment::card(diff, path, key, at, commenting, view, extras) {
            body.add_child(card);
        }
    }
    let hidden = diff.rows.len() - shown;
    let mut below = Vec::new();
    below.extend(more(key, all, hidden, "line", view, extras));
    if all && (hidden > 0 || diff.trimmed) {
        let words = crate::i18n::translate("chat.detail.rest-not-shown", "The rest of this change isn't shown.");
        below.push(text(&words, view.ui, 11.5, ink(&theme, 0.4)));
    }
    for child in below {
        body.add_child(Container::new(child).with_horizontal_padding(10.0).finish());
    }
    Container::new(body.finish())
        .with_vertical_padding(4.0)
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

/// A small label with a button beside it.
fn head(label: &str, button: Box<dyn Element>, view: &ChatView<'_>) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(line_text(
            label.to_string(),
            view.ui,
            11.5,
            ink(&view.theme, 0.45),
        ))
        .with_child(button)
        .finish()
}

/// "exit 1 · 1m 4s" for a step that ended, when it has either.
fn ended(step: &Step, detail: &Detail<'_>, view: &ChatView<'_>) -> Option<Box<dyn Element>> {
    if step.running {
        return None;
    }
    let parts = [
        detail.exit_code.map(|code| format!("exit {code}")),
        detail.took_ms.map(duration_words),
    ];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        return None;
    }
    let color = if detail.exit_code.is_some_and(|code| code != 0) {
        view.theme.ui_red()
    } else {
        ink(&view.theme, 0.4)
    };
    Some(line_text(parts.join(" · "), view.ui, 11.0, color))
}

/// Under a box: how long it took, and one button to copy what it is about.
/// Commands, diffs and subagents carry their own.
fn footer(
    step: &Step,
    detail: &Detail<'_>,
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Option<Box<dyn Element>> {
    let copied = match &detail.body {
        Body::Read { path, .. } => path.to_string(),
        Body::Page { url, .. } => url.to_string(),
        Body::Mcp { output, .. } | Body::Browser { output, .. } => output.text().to_string(),
        Body::Search { .. } | Body::Paths { .. } | Body::Web { .. } => String::new(),
        _ => return None,
    };
    let took = ended(step, detail, view);
    if took.is_none() && copied.is_empty() {
        return None;
    }
    let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(8.0);
    row.extend(took);
    if !copied.is_empty() {
        row.add_child(copy_button(&format!("{key}:copy"), &copied, view, extras));
    }
    Some(row.finish())
}

/// What `step` opens to.
pub(super) fn draw(
    step: &Step,
    detail: &Detail<'_>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let key = all_key(&step.id);
    let all = view.open.contains(&key);
    let inner: Box<dyn Element> = match &detail.body {
        Body::Command { command, output } => {
            let (command_row, hidden_command) = command_line(command, all, view);
            let copy = copy_button(&format!("{key}:command"), command, view, extras);
            let mut parts = vec![Flex::row()
                .with_child(Expanded::new(1.0, command_row).finish())
                .with_child(copy)
                .finish()];
            let tail = if step.running {
                RUNNING_TAIL
            } else {
                DONE_TAIL
            };
            // The output's own link opens the command too.
            let linked = !output.is_empty() && (all || output.tail(tail).1 > 0);
            if !linked {
                parts.extend(more(&key, all, hidden_command, "line", view, extras));
            }
            if !output.is_empty() {
                parts.push(head(
                    &crate::i18n::translate("chat.detail.output", "Output"),
                    copy_button(&format!("{key}:output"), output.text(), view, extras),
                    view,
                ));
            }
            parts.extend(output_lines(output, tail, &key, view, extras));
            parts.extend(ended(step, detail, view));
            well(column(parts), view)
        }
        Body::Diff {
            path,
            diff: changes,
        } => diff(changes, path, &key, DIFF_ROWS, view, extras),
        Body::Thought(thought) => {
            let (shown, hidden) = tail_lines(thought, if all { ALL_LINES } else { 40 });
            let mut parts = Vec::new();
            parts.extend(more(&key, all, hidden, "line", view, extras));
            parts.push(text(shown.to_string(), view.ui, 13.0, theme.sub_text()));
            Container::new(column(parts))
                .with_padding_left(12.0)
                .with_border(Border::left(1.0).with_border_color(ink(&theme, 0.16)))
                .finish()
        }
        Body::Output { input, output } => {
            let mut parts = Vec::new();
            if let Some(input) = input {
                parts.push(head(
                    &crate::i18n::translate("chat.detail.input", "Input"),
                    copy_button(&format!("{key}:input"), input, view, extras),
                    view,
                ));
                parts.push(text(tidy(input), view.mono, 12.0, theme.main_text()));
            }
            if !output.is_empty() {
                let label = if step.failed {
                    crate::i18n::translate("chat.detail.error", "Error")
                } else {
                    crate::i18n::translate("chat.detail.output", "Output")
                };
                parts.push(head(
                    &label,
                    copy_button(&format!("{key}:output"), output.text(), view, extras),
                    view,
                ));
                parts.extend(output_lines(output, DONE_TAIL, &key, view, extras));
            }
            parts.extend(ended(step, detail, view));
            well(column(parts), view)
        }
        Body::Read { path, lines } => detail::files::read(path, lines, &key, view, extras),
        Body::Search { query, files } => detail::files::search(*query, files, &key, view, extras),
        Body::Paths { files } => detail::files::paths(files, &key, view, extras),
        Body::Web { search } => detail::web::search(search, &key, view, extras),
        Body::Page { url, text } => detail::web::page(url, text, &key, view, extras),
        Body::Mcp {
            server,
            tool,
            input,
            output,
        } => detail::mcp::mcp(&key, extras, server, tool, *input, output, step.failed, view),
        Body::Browser { words, output, on_page } => detail::mcp::browser(&key, extras, words, output, *on_page, view),
        Body::Agent { children, output } => {
            let from = if all || !step.running {
                0
            } else {
                children.len().saturating_sub(AGENT_TAIL)
            };
            let mut parts = Vec::new();
            parts.extend(more(&key, all, from, "step", view, extras).filter(|_| step.running));
            let mut steps = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
            for child in &children[from..] {
                let detail = extras.chat.and_then(|chat| chat.detail(&child.id));
                steps.add_child(step_block(child, detail, view, extras));
            }
            parts.push(steps.finish());
            if !step.running {
                parts.extend(output_lines(output, DONE_TAIL, &key, view, extras));
            }
            column(parts)
        }
    };
    let mut stack = vec![inner];
    stack.extend(footer(step, detail, &key, view, extras));
    Container::new(column(stack))
        .with_padding_top(2.0)
        .with_padding_bottom(6.0)
        .finish()
}
