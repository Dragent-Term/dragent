//! Your message: a soft bubble on the right with its Markdown drawn, long
//! ones folded, attachments above it and what happened to it underneath.

use std::path::Path;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Shrinkable, Text, Wrap,
};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::composer::answers::Answer;
use super::composer::quotes::split as split_quotes;
use super::line_comment::{self, LineComment};
use super::layout::{first_line, YouNote};
use super::undo::{Look, UndoState};
use super::view::{
    clickable, copy_button, ink, line_text, numeric_id, small_button, text, time_text, with_file_menu, ChatView,
    Extras,
};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown::render_markdown_agent_document;
use dragent_viewer::terminal::render::markdown_find::mark_found;

/// The share of the lane a message may take.
const BUBBLE_SHARE: f32 = 0.8;
/// A message longer than about this many lines folds.
const FOLD_LINES: usize = 10;

fn is_fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

/// The first lines of a long message, or `None` when it is short enough to
/// show whole. `columns`: about how many characters fit one line.
pub fn folded(text: &str, columns: usize) -> Option<String> {
    let columns = columns.max(20);
    let rows = |line: &str| line.chars().count().div_ceil(columns).max(1);
    // Folding away a line or two isn't worth a button.
    if text.trim_end().lines().map(rows).sum::<usize>() <= FOLD_LINES + 2 {
        return None;
    }
    let mut left = FOLD_LINES;
    let mut fenced = false;
    let mut out = String::new();
    for line in text.lines() {
        if rows(line) > left {
            if left > 0 {
                let cut: String = line.chars().take(left * columns).collect();
                let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
                out.push_str(cut);
            }
            break;
        }
        left -= rows(line);
        fenced ^= is_fence(line);
        out.push_str(line);
        out.push('\n');
        if left == 0 {
            break;
        }
    }
    let mut out = out.trim_end().to_string();
    // An opening fence with nothing in it would draw as an empty box.
    if fenced && out.lines().last().is_some_and(is_fence) {
        out.truncate(out.rfind('\n').unwrap_or(0));
        fenced = false;
    }
    // Inside code the mark would read as part of it.
    if fenced {
        out.push_str("\n```");
    } else {
        out.push('…');
    }
    Some(out)
}

/// The message as Markdown to draw, or `None` when it has no formatting and
/// reads best exactly as typed. Line breaks stay as typed, and `<tags>` show
/// instead of being taken for markup.
pub fn as_markdown(text: &str) -> Option<String> {
    let formatted = text.contains('`')
        || text.contains("**")
        || text.contains("](")
        || text.contains("~~~")
        || text.lines().any(|line| {
            let line = line.trim_start();
            let numbered = line
                .split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            numbered
                || ["- ", "* ", "# ", "## ", "### ", "> ", "| "]
                    .iter()
                    .any(|start| line.starts_with(start))
        });
    if !formatted {
        return None;
    }
    let mut fenced = false;
    let mut out = String::with_capacity(text.len() + 16);
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if is_fence(line) {
            fenced = !fenced;
            out.push_str(line);
        } else if fenced {
            out.push_str(line);
        } else {
            let mut code = false;
            for c in line.chars() {
                code ^= c == '`';
                if c == '<' && !code {
                    out.push('\\');
                }
                out.push(c);
            }
            let breaks = !line.trim().is_empty()
                && lines
                    .peek()
                    .is_some_and(|next| !next.trim().is_empty() && !is_fence(next));
            if breaks {
                out.push_str("  ");
            }
        }
        out.push('\n');
    }
    Some(out)
}

/// The command `content` begins with, when it is a known one, and what
/// follows it. A path like `/usr/bin` is not one.
pub fn command_chip<'a>(content: &'a str, known: &[String]) -> Option<(String, &'a str)> {
    let trimmed = content.trim_start();
    let after = trimmed.strip_prefix('/')?;
    let end = after.find(char::is_whitespace).unwrap_or(after.len());
    let name = &after[..end];
    if name.is_empty()
        || name.contains('/')
        || !(crate::chat::composer::is_dragent(name) || known.iter().any(|known| known == name))
    {
        return None;
    }
    Some((name.to_string(), trimmed[1 + end..].trim_start()))
}

pub fn is_image(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "heic", "bmp"].contains(&extension.as_str())
}

/// The type shown on a file card: "PDF", "TS".
pub fn file_badge(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 4)
        .map_or_else(|| "FILE".into(), str::to_ascii_uppercase)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn attachment(
    id: &str,
    index: usize,
    path: &Path,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = &view.theme;
    let rounded = CornerRadius::with_all(Radius::Pixels(10.0));
    let body = if is_image(path) {
        // A plain tile until thumbnails are drawn.
        let tile = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(4.0)
            .with_child(render_icon(AppIcon::File, ink(theme, 0.45), 18.0))
            .with_child(line_text(
                file_badge(path),
                view.mono,
                10.0,
                ink(theme, 0.5),
            ))
            .finish();
        ConstrainedBox::new(
            Container::new(tile)
                .with_background_color(ink(theme, 0.07))
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(rounded)
                .finish(),
        )
        .with_width(64.0)
        .with_height(64.0)
        .finish()
    } else {
        let badge = Container::new(line_text(
            file_badge(path),
            view.mono,
            10.0,
            ink(theme, 0.72),
        ))
        .with_horizontal_padding(6.0)
        .with_vertical_padding(4.0)
        .with_background_color(ink(theme, 0.1))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .finish();
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(8.0)
            .with_child(badge)
            .with_child(line_text(file_name(path), view.ui, 13.0, theme.main_text()))
            .finish();
        Container::new(row)
            .with_horizontal_padding(10.0)
            .with_vertical_padding(8.0)
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(rounded)
            .finish()
    };
    let key = format!("chat-file:{id}:{index}");
    let body = clickable(
        &key,
        body,
        ChatAction::OpenFile(path.to_path_buf()),
        view,
        &extras.emit,
    );
    with_file_menu(&path.to_string_lossy(), body, extras)
}

/// On the person's side: the right, or the left among a terminal's lines.
fn on_your_side(child: Box<dyn Element>, extras: &Extras<'_>) -> Box<dyn Element> {
    if extras.left {
        return Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(Shrinkable::new(1.0, child).finish())
            .finish();
    }
    at_the_right(child)
}

fn at_the_right(child: Box<dyn Element>) -> Box<dyn Element> {
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_child(Shrinkable::new(1.0, child).finish())
        .finish()
}

/// Lines of code a comment's card shows until it is clicked.
const COMMENT_CODE: usize = 6;
const COMMENT_WIDTH: f32 = 560.0;

/// A question of the agent's, and what was picked for it.
fn answered(answer: &Answer, widest: f32, view: &ChatView<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let line = |words: &str, size: f32, color| {
        Text::new(words.to_string(), view.ui, size).with_line_height_ratio(1.4).with_color(color).finish()
    };
    let words = Flex::column()
        .with_spacing(1.0)
        .with_child(line(&answer.question, crate::theme::type_scale::small(), theme.sub_text()))
        .with_children(
            answer.said.iter().map(|said| line(said, crate::theme::type_scale::body(), theme.main_text())),
        );
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(
            Container::new(render_icon(AppIcon::Check, theme.accent, 13.0)).with_padding_top(3.0).finish(),
        )
        .with_child(Shrinkable::new(1.0, words.finish()).finish());
    let card = Container::new(row.finish())
        .with_horizontal_padding(12.0)
        .with_vertical_padding(8.0)
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .finish();
    ConstrainedBox::new(card).with_max_width(widest).finish()
}

/// Words the message quotes: two lines of them, all of them when clicked.
fn quoted(
    key: &str,
    words: &str,
    widest: f32,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    if let Some(comment) = LineComment::read(words) {
        let all = view.open.contains(key);
        let look = line_comment::Look {
            theme,
            ui: view.ui,
            mono: view.mono,
            code_lines: (!all).then_some(COMMENT_CODE),
            text_lines: None,
        };
        let card = ConstrainedBox::new(line_comment::card(&comment, &look))
            .with_max_width(widest.min(COMMENT_WIDTH))
            .finish();
        return clickable(key, card, ChatAction::Toggle(key.to_string()), view, &extras.emit);
    }
    if let Some(answer) = super::composer::answers::read(words) {
        return answered(&answer, widest, view);
    }
    let (words, comment) = super::composer::quotes::commented(words);
    let size = crate::theme::type_scale::body();
    let lines = 2.0 * (widest - 46.0) / (size * 0.52);
    let short = first_line(
        &words.split_whitespace().collect::<Vec<_>>().join(" "),
        lines.max(20.0) as usize,
    );
    let shown = if view.open.contains(key) { words.to_string() } else { short };
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(
            Container::new(render_icon(AppIcon::Quote, ink(&theme, 0.45), 12.0))
                .with_padding_top(3.0)
                .finish(),
        )
        .with_child(
            Shrinkable::new(
                1.0,
                Flex::column()
                    .with_spacing(4.0)
                    .with_child(
                        Text::new(shown, view.ui, size)
                            .with_line_height_ratio(1.4)
                            .with_color(theme.sub_text())
                            .finish(),
                    )
                    .with_children(comment.map(|comment| {
                        Text::new(comment.to_string(), view.ui, size)
                            .with_line_height_ratio(1.4)
                            .with_color(theme.main_text())
                            .finish()
                    }))
                    .finish(),
            )
            .finish(),
        )
        .finish();
    let card = Container::new(row)
        .with_horizontal_padding(12.0)
        .with_vertical_padding(8.0)
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .finish();
    let card = ConstrainedBox::new(card).with_max_width(widest).finish();
    clickable(key, card, ChatAction::Toggle(key.to_string()), view, &extras.emit)
}

pub(super) fn draw(
    key: &str,
    id: &str,
    content: &str,
    at: Option<i64>,
    note: Option<&YouNote>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let settling = matches!(note, Some(YouNote::Sending | YouNote::Queued));
    let size = crate::theme::chat_font_size();
    let widest = view.ctx.content_width_px * BUBBLE_SHARE;
    let width = widest - 28.0;
    // An average character is about half as wide as the text is tall.
    let columns = (width / (size * 0.5)).max(0.0) as usize;
    let (quotes, own) = split_quotes(content);
    let chip = command_chip(own, extras.commands);
    let source = chip.as_ref().map_or(own, |(_, rest)| rest);
    let short = folded(source, columns);
    let open = view.open.contains(key);
    let shown = match &short {
        Some(short) if !open => short.as_str(),
        _ => source,
    };

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::End)
        .with_spacing(4.0);

    let files = extras.chat.map_or(&[][..], |chat| chat.files(id));
    if !files.is_empty() {
        let mut row = Wrap::row()
            .with_spacing(6.0)
            .with_run_spacing(6.0)
            .with_main_axis_alignment(MainAxisAlignment::End);
        row.extend(
            files
                .iter()
                .enumerate()
                .map(|(index, path)| attachment(id, index, path, view, extras)),
        );
        column = column.with_child(on_your_side(row.finish(), extras));
    }

    for (at, words) in quotes.iter().enumerate() {
        column = column.with_child(on_your_side(
            quoted(&format!("{key}:quote:{at}"), words, widest, view, extras),
            extras,
        ));
    }

    if let Some((name, _)) = &chip {
        let label = text(format!("/{name}"), view.mono, 11.5, theme.main_text());
        let chip = Container::new(label)
            .with_background_color(ink(&theme, 0.12))
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_padding_left(7.0)
            .with_padding_right(7.0)
            .with_padding_top(3.0)
            .with_padding_bottom(3.0)
            .finish();
        column = column.with_child(on_your_side(chip, extras));
    }

    if !shown.trim().is_empty() {
        let body = match as_markdown(shown) {
            Some(markdown) => render_markdown_agent_document(
                &markdown,
                numeric_id(key),
                view.ctx,
                theme,
                view.ui,
                view.mono,
                false,
            ),
            None => mark_found(Text::new(shown.to_string(), view.ui, size)
                .with_line_height_ratio(1.5)
                .with_color(if settling {
                    theme.sub_text()
                } else {
                    theme.main_text()
                }))
                .finish(),
        };
        let mut inside = Flex::column().with_spacing(6.0).with_child(body);
        if short.is_some() {
            let words = if open {
                crate::i18n::translate("chat.message.show-less", "Show less")
            } else {
                crate::i18n::translate("chat.message.show-more", "Show more")
            };
            let toggle = line_text(&words, view.ui, 12.0, theme.sub_text());
            let action = ChatAction::Toggle(key.to_string());
            inside = inside.with_child(clickable(
                &format!("{key}:more"),
                toggle,
                action,
                view,
                &extras.emit,
            ));
        }
        let bubble = Container::new(inside.finish())
            .with_horizontal_padding(14.0)
            .with_vertical_padding(10.0)
            .with_background_color(theme.own_message())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(20.0)))
            .finish();
        let bubble = ConstrainedBox::new(bubble)
            .with_max_width(widest)
            .finish();
        column = column.with_child(on_your_side(bubble, extras));
    }

    if let Some(note) = note {
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        row = match note {
            YouNote::Sending => row.with_child(text(
                &crate::i18n::translate("chat.note.sending", "Sending…"),
                view.ui,
                11.5,
                theme.sub_text(),
            )),
            YouNote::Queued => row.with_child(text(
                &crate::i18n::translate("chat.note.queued", "Waiting"),
                view.ui,
                11.5,
                theme.sub_text(),
            )),
            YouNote::Steered => row
                .with_child(render_icon(
                    AppIcon::CornerDownLeft,
                    ink(&theme, 0.45),
                    11.0,
                ))
                .with_child(text(
                    &crate::i18n::translate("chat.note.steered", "Added to the running turn"),
                    view.ui,
                    11.5,
                    ink(&theme, 0.45),
                )),
            // Drawn as a line of its own.
            YouNote::From { .. } | YouNote::ToAgent { .. } => row,
            YouNote::Failed(reason) => {
                let words = text(
                    &crate::i18n::translate_fmt("chat.note.not-sent", "Not sent · {reason}", &[("reason", reason.as_str())]),
                    view.ui,
                    11.5,
                    theme.ui_red(),
                );
                let mut row = row.with_child(Shrinkable::new(1.0, words).finish());
                if extras.chat.is_some() {
                    let retry = text(
                        &crate::i18n::translate("chat.note.retry", "Retry"),
                        view.ui,
                        11.5,
                        theme.main_text(),
                    );
                    let action = ChatAction::Retry { id: id.to_string() };
                    row = row.with_child(clickable(
                        &format!("{key}:retry"),
                        retry,
                        action,
                        view,
                        &extras.emit,
                    ));
                }
                row
            }
        };
        column = column.with_child(row.finish());
    }
    if let Some(extra) = view.you_extras.and_then(|f| f(id)) {
        column = column.with_child(extra);
    }
    if !has_buttons(note, extras) {
        return column.finish();
    }
    let asking = view.open.contains(&asking_key(id));
    let row = if asking {
        ask_going_back(id, view, extras)
    } else {
        buttons(key, id, content, at, view, extras)
    };
    // Its room is always kept, so nothing moves when it shows.
    Hoverable::new(view.ctx.mouse_state(&format!("{key}:row")), move |state| {
        let shown = if asking || state.is_hovered() { row } else { Empty::new().finish() };
        let under = ConstrainedBox::new(shown);
        let under = if asking { under } else { under.with_height(BUTTONS_HEIGHT) };
        column.with_child(on_your_side(under.finish(), extras)).finish()
    })
    .finish()
}

/// The room under a message for what can be done with it.
const BUTTONS_HEIGHT: f32 = 24.0;

/// A message the agent has, in a chat of its own.
pub(super) fn has_buttons(note: Option<&YouNote>, extras: &Extras<'_>) -> bool {
    extras.chat.is_some() && matches!(note, None | Some(YouNote::Steered))
}

/// In [`ChatView::open`] while the person is asked whether to go back to
/// before message `id`.
pub fn asking_key(id: &str) -> String {
    format!("go-back:{id}")
}

fn buttons(
    key: &str,
    id: &str,
    content: &str,
    at: Option<i64>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0);
    if let Some(at) = at {
        let time = time_text(at, view);
        row = row.with_child(Container::new(time).with_padding_right(4.0).finish());
    }
    if !content.trim().is_empty() {
        row = row.with_child(copy_button(key, content, view, extras));
        // A terminal's own lines have no box to open one in.
        if !extras.left {
            let key = format!("chat-copy-link:{key}");
            let copied = view.ctx.is_copied(&key);
            let name = match copied {
                true => crate::i18n::translate("chat.copy.done", "Copied"),
                false => crate::i18n::translate("chat.copy.prompt-link", "Copy prompt link"),
            };
            let icon = if copied { AppIcon::Check } else { AppIcon::ExternalLink };
            let action = ChatAction::CopyPromptLink { key: key.clone(), text: content.to_string() };
            row = row.with_child(small_button(&key, icon, &name, copied, action, view, extras));
        }
    }
    if extras.chat.is_some_and(|chat| chat.can_go_back_to(id)) {
        row = row.with_child(small_button(
            &format!("{key}:back"),
            AppIcon::Undo2,
            &crate::i18n::translate("chat.message.go-back", "Go back to before this message"),
            false,
            ChatAction::Toggle(asking_key(id)),
            view,
            extras,
        ));
    }
    row.finish()
}

fn ask_going_back(id: &str, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let from = uuid::Uuid::parse_str(id)
        .ok()
        .map(|id| dragent_host::chat::UndoFrom::Message { id });
    let look = from
        .as_ref()
        .and_then(|from| extras.undo.and_then(|undo| undo.look(from)));
    let files = look.map_or(&[][..], |look| look.files());
    let kept = UndoState::kept(files).count();
    let count = UndoState::undoable(files);
    let question = match count {
        0 => crate::i18n::translate(
            "chat.go-back.question",
            "Take this message and everything after it out of the chat? Files stay as they are now.",
        ),
        1 => crate::i18n::translate(
            "chat.go-back.question-one",
            "Go back to before this message? The agent changed 1 file.",
        ),
        many => crate::i18n::translate_fmt(
            "chat.go-back.question-files",
            "Go back to before this message? The agent changed {n} files.",
            &[("n", &many.to_string())],
        ),
    };
    let choice = |name: &str, label: String, strong: bool, action: ChatAction| {
        let words = line_text(
            label,
            view.ui,
            12.0,
            if strong { theme.main_text() } else { theme.sub_text() },
        );
        let mut body = Container::new(words)
            .with_horizontal_padding(9.0)
            .with_vertical_padding(4.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
        if strong {
            body = body.with_background_color(ink(&theme, 0.12));
        }
        clickable(&format!("go-back:{name}:{id}"), body.finish(), action, view, &extras.emit)
    };
    let mut choices = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(choice(
            "no",
            crate::i18n::translate("chat.go-back.cancel", "Cancel"),
            false,
            ChatAction::Toggle(asking_key(id)),
        ));
    let rewinds = super::undo::rewinds(extras.agent);
    if !rewinds {
        choices = choices.with_child(choice(
            "afresh",
            crate::i18n::translate("chat.go-back.afresh", "Start a new chat with this"),
            false,
            ChatAction::SayAfresh { id: id.to_string() },
        ));
    }
    if look == Some(&Look::Asking) {
        // The answer changes the choices: none is offered before it is here.
        choices = choices.with_child(line_text(
            crate::i18n::translate("chat.go-back.looking", "Looking at the files…"),
            view.ui,
            12.0,
            ink(&theme, 0.45),
        ));
    } else if count == 0 {
        choices = choices.with_child(choice(
            "yes",
            crate::i18n::translate("chat.go-back.confirm", "Go back"),
            true,
            ChatAction::GoBack { id: id.to_string() },
        ));
    } else {
        choices = choices
            .with_child(choice(
                "keep",
                crate::i18n::translate("chat.go-back.keep", "Go back, keep files"),
                false,
                ChatAction::GoBack { id: id.to_string() },
            ))
            .with_child(choice(
                "undo",
                match count {
                    1 => crate::i18n::translate("chat.go-back.undo-one", "Go back and undo 1 file"),
                    many => crate::i18n::translate_fmt(
                        "chat.go-back.undo",
                        "Go back and undo {n} files",
                        &[("n", &many.to_string())],
                    ),
                },
                true,
                ChatAction::GoBackUndo { id: id.to_string() },
            ));
    }
    let question = text(question, view.ui, 12.0, theme.sub_text());
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::End)
        .with_spacing(6.0)
        .with_child(question);
    if kept > 0 {
        let names = super::undo::some_names(UndoState::kept(files));
        column = column.with_child(text(
            crate::i18n::translate_fmt(
                "chat.go-back.kept",
                "Left alone, changed since or maybe not by the agent: {files}",
                &[("files", &names)],
            ),
            view.ui,
            11.0,
            ink(&theme, 0.45),
        ));
    }
    if !rewinds {
        let words = "This agent can't go back in its own memory. It starts fresh and is told what was said before this.";
        let words = crate::i18n::translate("chat.go-back.retold", words);
        column = column.with_child(text(words, view.ui, 11.0, ink(&theme, 0.45)));
    }
    column = column.with_child(choices.finish());
    Container::new(column.finish()).with_vertical_padding(6.0).finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_fold_and_short_ones_do_not() {
        assert_eq!(folded("one\ntwo", 80), None);
        let lines: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let short = folded(&lines, 80).unwrap();
        assert!(short.ends_with("line 10…"), "{short}");
        // One very long paragraph folds too, at a word.
        let paragraph = "word ".repeat(400);
        let short = folded(&paragraph, 80).unwrap();
        assert!(short.len() <= 810 && short.ends_with("word…"), "{short}");
        // A cut inside code still closes it.
        let code = format!("```\n{}```\n", "x\n".repeat(30));
        assert!(folded(&code, 80).unwrap().ends_with("x\n```"));
        // A cut right after a fence opens drops the empty box.
        let late = format!("{}```\n{}```\n", "a\n".repeat(9), "x\n".repeat(30));
        assert!(folded(&late, 80).unwrap().ends_with("a…"));
    }

    #[test]
    fn a_known_command_at_the_start_is_a_chip_and_a_path_is_not() {
        let known = vec!["reviewer".to_string()];
        assert_eq!(command_chip("/compact", &known), Some(("compact".into(), "")));
        assert_eq!(command_chip("/reviewer look", &known), Some(("reviewer".into(), "look")));
        assert_eq!(command_chip("/usr/bin", &known), None);
        assert_eq!(command_chip("/unknown thing", &known), None);
        assert_eq!(command_chip("just words", &known), None);
    }

    #[test]
    fn only_formatted_messages_are_drawn_as_markdown() {
        assert_eq!(as_markdown("fix the tour 👍\nplease"), None);
        assert_eq!(
            as_markdown("use `a<b>` in <div>\nnow").unwrap(),
            "use `a<b>` in \\<div>  \nnow\n"
        );
        assert_eq!(
            as_markdown("- one\n```\n<x>\n```").unwrap(),
            "- one\n```\n<x>\n```\n"
        );
    }

    #[test]
    fn files_are_badged_by_type() {
        assert_eq!(file_badge(Path::new("/a/spec.pdf")), "PDF");
        assert_eq!(file_badge(Path::new("/a/Makefile")), "FILE");
        assert!(is_image(Path::new("shot.PNG")) && !is_image(Path::new("a.rs")));
    }
}
