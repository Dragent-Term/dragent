//! Comments on lines of the conversation's diffs: which lines, and what is
//! being written about them.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use warpui::fonts::FamilyId;
use warpui::{ViewContext, ViewHandle};

use super::view::ChatTabView;
use crate::chat::actions::ChatAction;
use crate::chat::diff_comment::{self, Range};
use crate::chat::line_comment::LineComment;
use crate::theme::{type_scale, Theme};
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};

pub(super) struct Commenting {
    on: Option<Range>,
    field: ViewHandle<InputEditor>,
    written: String,
    /// The button is down on a +, for whoever sees it let go.
    pub dragging: Rc<Cell<bool>>,
}

impl Commenting {
    pub fn new(theme: Theme, ui: FamilyId, ctx: &mut ViewContext<ChatTabView>) -> Self {
        let key = format!("chat-line-comment-{:?}", ctx.view_id());
        let field = ctx.add_typed_action_view(move |ctx| {
            InputEditor::new(
                &crate::i18n::translate(
                    "chat.comment.placeholder",
                    "What should change here?",
                ),
                ui,
                type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine { key, max_height: 160 },
                ctx.focus_handle(),
            )
        });
        ctx.subscribe_to_view(&field, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                let was = std::mem::replace(&mut view.commenting.written, text.to_string());
                // The card grows with the lines, and its button wakes up.
                let shape = |text: &str| (text.trim().is_empty(), text.lines().count(), text.ends_with('\n'));
                if shape(&was) != shape(&view.commenting.written) {
                    view.rows.redraw();
                    ctx.notify();
                }
            }
        });
        Commenting { on: None, field, written: String::new(), dragging: Default::default() }
    }

    pub fn set_theme(&self, theme: Theme, ctx: &mut ViewContext<ChatTabView>) {
        self.field.update(ctx, |field, ctx| field.set_theme(theme, ctx));
    }

    pub fn offered(&self) -> diff_comment::Commenting<'_> {
        diff_comment::Commenting {
            on: self.on.as_ref(),
            field: &self.field,
            ready: !self.written.trim().is_empty(),
        }
    }

    #[cfg(test)]
    pub fn field(&self) -> &ViewHandle<InputEditor> {
        &self.field
    }
}

/// `path` from `folder`, when it is inside.
fn inside(path: &str, folder: &Path) -> String {
    Path::new(path)
        .strip_prefix(folder)
        .map_or_else(|_| path.to_string(), |path| path.to_string_lossy().into_owned())
}

impl ChatTabView {
    /// Not in a chat someone else shared, nor on a subagent's page: its own
    /// box takes no quotes.
    pub(super) fn takes_comments(&self) -> bool {
        !self.is_share_guest() && self.chat.viewing().is_none()
    }

    pub(super) fn comment_action(&mut self, action: ChatAction, ctx: &mut ViewContext<Self>) {
        match action {
            ChatAction::CommentFrom { diff, row } if self.takes_comments() => {
                self.rows.stay(&diff);
                self.commenting.dragging.set(true);
                self.commenting.on = Some(Range { diff, from: row, to: row, dragging: true });
            }
            ChatAction::CommentTo { diff, row } => {
                let Some(on) = self.commenting.on.as_mut() else { return };
                if !on.dragging || on.diff != diff || on.to == row {
                    return;
                }
                on.to = row;
            }
            ChatAction::CommentWrite => {
                self.commenting.dragging.set(false);
                let Some(on) = self.commenting.on.as_mut().filter(|on| on.dragging) else {
                    return;
                };
                on.dragging = false;
                // What was written about other lines stays: they may have
                // picked the wrong ones first.
                ctx.focus(&self.commenting.field);
            }
            ChatAction::CommentCancel => self.end_comment(ctx),
            ChatAction::CommentAdd(comment) => {
                let text = self.commenting.written.trim().to_string();
                if text.is_empty() {
                    return;
                }
                let path = inside(&comment.path, &self.folder);
                let added = self.add_comment(&LineComment { path, text, ..comment }, ctx);
                match added {
                    Ok(()) => self.end_comment(ctx),
                    Err(why) => self.notice = Some(why),
                }
            }
            _ => return,
        }
        self.rows.redraw();
        ctx.notify();
    }

    /// The first edit's lines with a comment being written, or one in the box.
    pub(super) fn preview_comment(&mut self, writing: bool, ctx: &mut ViewContext<Self>) {
        self.chat.toggle("chat-step:tool:e1".into());
        let words = "Close it again afterwards";
        if writing {
            let diff = "chat-all:tool:e1".to_string();
            self.comment_action(ChatAction::CommentFrom { diff: diff.clone(), row: 4 }, ctx);
            self.comment_action(ChatAction::CommentTo { diff, row: 8 }, ctx);
            self.comment_action(ChatAction::CommentWrite, ctx);
            self.commenting.field.update(ctx, |field, ctx| field.insert_text_at_cursor(words, ctx));
        } else {
            let comment = LineComment {
                path: "src/tour/tour.ts".into(),
                lines: Some((21, 25)),
                code: "{\n  target: 'sidebar',\n  text: 'Your files',\n}".into(),
                text: words.into(),
                ..Default::default()
            };
            let _ = self.add_comment(&comment, ctx);
        }
        self.settle(ctx);
        self.rows.redraw();
    }

    fn end_comment(&mut self, ctx: &mut ViewContext<Self>) {
        self.commenting.on = None;
        self.commenting.dragging.set(false);
        self.commenting.written.clear();
        self.commenting.field.update(ctx, |field, ctx| field.set_text("", ctx));
        self.focus_box(ctx);
    }

    /// Put a comment on a file's lines in the message box, to be sent with
    /// what the person writes next.
    pub fn add_comment(
        &mut self,
        comment: &LineComment,
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        let added = self
            .message_box
            .update(ctx, |message_box, ctx| message_box.add_comment(comment, ctx));
        ctx.notify();
        added
    }
}
