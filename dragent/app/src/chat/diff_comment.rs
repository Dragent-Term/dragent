//! Commenting on the lines of a diff in the conversation: a + on the line
//! under the pointer, dragged over several lines, then a card under them to
//! write in. The comment goes into the message box, as a quote does.

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ChildView, ConstrainedBox, Container, CrossAxisAlignment,
    DispatchEventResult, Element, EventHandler, Expanded, Flex, Hoverable, OffsetPositioning,
    ParentAnchor, ParentElement, ParentOffsetBounds, SavePosition, Shrinkable, Stack,
};
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::ViewHandle;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::ask_card::{button, Weighting};
use super::line_comment::LineComment;
use super::step_detail::{Diff, DiffRow, RowKind};
use super::view::{ink, line_text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};
use crate::workspace::InputEditor;

/// Where the + is drawn: only one line has it at a time.
pub(super) const PLUS: &str = "chat-comment-plus";

/// The lines being commented on, by their place in one diff's rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    /// The diff's key.
    pub diff: String,
    pub from: usize,
    pub to: usize,
    /// The mouse button is still down.
    pub dragging: bool,
}

impl Range {
    fn has(&self, row: usize) -> bool {
        (self.from.min(self.to)..=self.from.max(self.to)).contains(&row)
    }

    fn last(&self) -> usize {
        self.from.max(self.to)
    }
}

/// What the diffs need to offer comments.
#[derive(Clone, Copy)]
pub struct Commenting<'a> {
    pub on: Option<&'a Range>,
    pub field: &'a ViewHandle<InputEditor>,
    /// Something is written.
    pub ready: bool,
}

/// The comment on `range` of `diff`, still without words.
pub fn about(diff: &Diff, path: &str, range: &Range) -> LineComment {
    let rows = diff.rows.iter().enumerate().filter(|(at, _)| range.has(*at));
    let lines: Vec<_> = rows
        .filter_map(|(_, row)| match row {
            DiffRow::Line { kind, old, new, text } => Some((*kind, *old, *new, text)),
            DiffRow::Gap(_) => None,
        })
        .collect();
    let removed = !lines.is_empty() && lines.iter().all(|(kind, ..)| *kind == RowKind::Removed);
    // The file as it is now, unless only what is gone is meant.
    let numbers = || {
        lines
            .iter()
            .filter_map(|(kind, old, new, _)| match (removed, kind) {
                (true, _) => *old,
                (false, RowKind::Removed) => None,
                (false, _) => *new,
            })
    };
    let mixed = !removed && lines.iter().any(|(kind, ..)| *kind == RowKind::Removed);
    let code: Vec<String> = lines
        .iter()
        .map(|(kind, _, _, text)| match (mixed, kind) {
            (false, _) => text.to_string(),
            (true, RowKind::Removed) => format!("-{text}"),
            (true, RowKind::Added) => format!("+{text}"),
            (true, RowKind::Context) => format!(" {text}"),
        })
        .collect();
    LineComment {
        path: path.to_string(),
        lines: numbers().min().zip(numbers().max()),
        removed,
        code: code.join("\n"),
        text: String::new(),
    }
}

fn tint(color: ColorU, a: u8) -> ColorU {
    ColorU { a, ..color }
}

/// One line of the diff `key`, with its + while the pointer is on it.
pub(super) fn row(
    line: Box<dyn Element>,
    key: &str,
    at: usize,
    commenting: Commenting<'_>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let on = commenting.on.filter(|on| on.diff == key);
    let line = if on.is_some_and(|on| on.has(at)) {
        Container::new(line)
            .with_background_color(tint(theme.accent, 42))
            .finish()
    } else {
        line
    };
    let dragging = on.is_some_and(|on| on.dragging);
    let (emit, diff) = (extras.emit.clone(), key.to_string());
    let line = Hoverable::new(view.ctx.mouse_state(&format!("{key}:line:{at}")), move |state| {
        if !state.is_hovered() || dragging {
            return line;
        }
        let mark = Container::new(render_icon(AppIcon::Plus, theme.background, 10.0))
            .with_uniform_padding(3.0)
            .with_background_color(theme.accent)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish();
        let (emit, diff) = (emit.clone(), diff.clone());
        // On the press, so a drag goes on from here and highlights no words.
        let mark = EventHandler::new(mark)
            .on_left_mouse_down(move |event, _, _| {
                emit(event, ChatAction::CommentFrom { diff: diff.clone(), row: at });
                DispatchEventResult::StopPropagation
            })
            .finish();
        Stack::new()
            .with_child(line)
            .with_positioned_child(
                SavePosition::new(mark, PLUS).finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(4.0, 0.0),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::MiddleLeft,
                    ChildAnchor::MiddleLeft,
                ),
            )
            .finish()
    })
    .finish();
    if !dragging {
        return line;
    }
    let (emit, diff) = (extras.emit.clone(), key.to_string());
    EventHandler::new(line)
        .on_mouse_dragged(move |event, _, _| {
            emit(event, ChatAction::CommentTo { diff: diff.clone(), row: at });
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// As wide as the card gets, as in the editor.
const CARD_WIDTH: f32 = 440.0;

/// The card to write in, when it goes under row `at`.
pub(super) fn card(
    diff: &Diff,
    path: &str,
    key: &str,
    at: usize,
    commenting: Commenting<'_>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Option<Box<dyn Element>> {
    let on = commenting.on.filter(|on| on.diff == key && !on.dragging && on.last() == at)?;
    let theme = view.theme;
    let comment = about(diff, path, on);
    let place = comment.place();
    let field = ConstrainedBox::new(ChildView::new(commenting.field).finish())
        .with_min_height(20.0)
        .finish();
    let head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(render_icon(AppIcon::MessageSquare, theme.accent, 12.0))
        .with_child(Shrinkable::new(1.0, line_text(place, view.ui, 12.0, theme.sub_text())).finish())
        .finish();
    let keys = if cfg!(target_os = "macos") { "⌘↵" } else { "Ctrl ↵" };
    let hint = crate::i18n::translate_fmt("chat.comment.hint", "{keys} to add", &[("keys", keys)]);
    let add = ChatAction::CommentAdd(comment);
    let weight = if commenting.ready { Weighting::Primary } else { Weighting::Plain };
    let foot = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(
            Expanded::new(1.0, Align::new(line_text(hint, view.ui, 11.0, ink(&theme, 0.4))).left().finish())
                .finish(),
        )
        .with_child(button(
            &format!("{key}:comment-cancel"),
            &crate::i18n::translate("chat.comment.cancel", "Cancel"),
            None,
            Weighting::Quiet,
            ChatAction::CommentCancel,
            view,
            extras,
        ))
        .with_child(button(
            &format!("{key}:comment-add"),
            &crate::i18n::translate("chat.highlight.add", "Add to chat"),
            None,
            weight,
            add.clone(),
            view,
            extras,
        ))
        .finish();
    let foot = ConstrainedBox::new(foot).with_height(32.0).finish();
    let body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0)
        .with_child(head)
        .with_child(field)
        .with_child(foot)
        .finish();
    let card = Container::new(body)
        .with_uniform_padding(8.0)
        .with_background_color(theme.float_surface())
        .with_border(Border::all(1.0).with_border_color(tint(theme.accent, 110)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .finish();
    let card = Container::new(ConstrainedBox::new(card).with_max_width(CARD_WIDTH).finish())
        .with_horizontal_padding(10.0)
        .with_vertical_padding(4.0)
        .finish();
    // In a row, so it can be narrower than the diff.
    let card = Flex::row().with_child(Shrinkable::new(1.0, card).finish()).finish();
    let emit = extras.emit.clone();
    Some(
        EventHandler::new(card)
            .on_keydown(move |event, _, key| {
                let action = match key.key.as_str() {
                    "escape" => ChatAction::CommentCancel,
                    "enter" | "numpadenter" if key.cmd || key.ctrl => add.clone(),
                    _ => return DispatchEventResult::PropagateToParent,
                };
                emit(event, action);
                DispatchEventResult::StopPropagation
            })
            // A press in the card starts no highlight behind it.
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: RowKind, old: Option<usize>, new: Option<usize>, text: &str) -> DiffRow {
        DiffRow::Line { kind, old, new, text: text.into() }
    }

    fn on(from: usize, to: usize) -> Range {
        Range { diff: "d".into(), from, to, dragging: false }
    }

    #[test]
    fn a_comment_names_the_lines_the_agent_can_find() {
        let diff = Diff {
            rows: vec![
                line(RowKind::Context, Some(8), Some(8), "a"),
                line(RowKind::Removed, Some(9), None, "b"),
                line(RowKind::Removed, Some(10), None, "c"),
                line(RowKind::Added, None, Some(9), "d"),
                DiffRow::Gap(4),
                line(RowKind::Context, Some(15), Some(14), "e"),
            ],
            ..Default::default()
        };
        let gone = about(&diff, "a.rs", &on(2, 1));
        assert_eq!((gone.lines, gone.removed, gone.code.as_str()), (Some((9, 10)), true, "b\nc"));
        let added = about(&diff, "a.rs", &on(3, 3));
        assert_eq!((added.lines, added.removed, added.code.as_str()), (Some((9, 9)), false, "d"));
        // Both kinds: the numbers are the file's now, the signs tell them apart.
        let all = about(&diff, "a.rs", &on(0, 5));
        assert_eq!((all.lines, all.removed), (Some((8, 14)), false));
        assert_eq!(all.code, " a\n-b\n-c\n+d\n e");
    }
}
