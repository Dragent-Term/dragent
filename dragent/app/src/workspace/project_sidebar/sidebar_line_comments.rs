//! Comments on lines of a file open in the editor, outside any diff. The card
//! is the diffs' own; here it floats under the lines, over the text.

use std::path::Path;

use dragent_document::{DiffHunk, DiffLineKind};
use warpui::elements::{
    AnchorPair, Element, OffsetPositioning, OffsetType, ParentElement, ParentOffsetBounds,
    PositionedElementOffsetBounds, PositioningAxis, Stack, XAxisAnchor, YAxisAnchor,
};
use warpui::{AppContext, ReadModel, UpdateView, ViewContext};

use super::model::ProjectSidebarModel;
use super::sidebar_diff_comments::DiffComment;
use super::view::ProjectSidebarView;
use crate::git_status::diff_head::{GitDiffTarget, GitFileDiff};

/// A line of a diff: its number, and whether it is one that is gone.
type Line = (usize, bool);

/// Around the open file, left of its line numbers.
pub(super) const EDITOR_BODY_PADDING_LEFT: f32 = 4.0;

/// The text of `hunks` from line `from` to line `to`. With added and removed
/// lines among them each says which it is, as a patch does.
fn code_in(hunks: &[DiffHunk], from: Line, to: Line) -> Option<String> {
    let lines: Vec<_> = hunks.iter().flat_map(|hunk| &hunk.lines).collect();
    let at = |(number, gone): Line| {
        lines.iter().position(|line| match line.kind {
            DiffLineKind::Removed => gone && line.old_line == Some(number),
            _ => !gone && line.new_line == Some(number),
        })
    };
    let (a, b) = (at(from)?, at(to)?);
    let lines = &lines[a.min(b)..=a.max(b)];
    let is_gone = |kind: DiffLineKind| matches!(kind, DiffLineKind::Removed);
    let mixed = lines.iter().any(|line| is_gone(line.kind)) && !lines.iter().all(|line| is_gone(line.kind));
    let text: Vec<String> = lines
        .iter()
        .map(|line| {
            let text = line.text.trim_end_matches(['\r', '\n']);
            match line.kind {
                _ if !mixed => text.to_string(),
                DiffLineKind::Removed => format!("-{text}"),
                DiffLineKind::Added => format!("+{text}"),
                _ => format!(" {text}"),
            }
        })
        .collect();
    Some(text.join("\n"))
}

/// The text of a diff's lines, also of those it does not show.
fn code_of(file: &GitFileDiff, from: Line, to: Line) -> String {
    code_in(&file.diff.hunks, from, to).unwrap_or_else(|| {
        let whole = if from.1 && to.1 { &file.old_text } else { &file.new_text };
        let (first, last) = (from.0.min(to.0), from.0.max(to.0));
        let lines = whole.lines().skip(first.saturating_sub(1)).take(last + 1 - first);
        lines.collect::<Vec<_>>().join("\n")
    })
}

/// The file in the editor, when it shows as itself and not as a diff.
fn plain_file(model: &ProjectSidebarModel) -> Option<&Path> {
    let diff = model.git_file_diff.is_some()
        || model.git_multi_diff.is_some()
        || model.global_search_results.is_some();
    let buffer = model.buffer.as_ref().filter(|_| !diff)?;
    Some(&buffer.document().relative_path)
}

impl ProjectSidebarView {
    /// The text of the lines a comment begins on.
    pub(super) fn commented_code(
        &self,
        path: &Path,
        target: Option<GitDiffTarget>,
        from: Line,
        to: Line,
        ctx: &ViewContext<Self>,
    ) -> String {
        let Some(target) = target else {
            let editor = self.document_editor.as_ref(ctx);
            return editor.lines_between(from.0, to.0);
        };
        ctx.read_model(&self.model, |model, _| {
            let many = model.git_multi_diff.iter().flat_map(|diff| &diff.files);
            let mut files = model
                .git_file_diff
                .iter()
                .chain(many.filter_map(|file| file.diff.as_ref().ok()));
            files
                .find(|file| file.relative_path == path && file.target == target)
                .map(|file| code_of(file, from, to))
                .unwrap_or_default()
        })
    }

    /// Write about lines `first` to `last` of the file in the editor.
    pub(crate) fn begin_file_comment(
        &mut self,
        first: usize,
        last: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        let path = ctx.read_model(&self.model, |model, _| plain_file(model).map(Path::to_path_buf));
        let Some(path) = path else {
            return self.sync_commented_lines(ctx);
        };
        // The wrong lines were picked first: what is written stays.
        let written = self
            .diff_comment
            .as_ref()
            .filter(|c| c.anchor.target.is_none() && c.anchor.path == path && !c.sending)
            .map(|c| c.text.clone())
            .filter(|text| !text.trim().is_empty());
        self.begin_diff_comment(path, None, first, last, false, false, ctx);
        if let Some(written) = written {
            ctx.update_view(&self.diff_comment_editor, |editor, ctx| {
                editor.insert_text_at_cursor(&written, ctx)
            });
        }
    }

    /// The comment on the file in the editor, while that file shows.
    fn file_comment(&self, model: &ProjectSidebarModel) -> Option<&DiffComment> {
        let shown = plain_file(model)?;
        self.diff_comment
            .as_ref()
            .filter(|c| c.anchor.target.is_none() && c.anchor.path == shown)
    }

    /// Have the editor show which lines the comment is about, or none.
    pub(crate) fn sync_commented_lines(&self, ctx: &mut ViewContext<Self>) {
        let lines = ctx.read_model(&self.model, |model, _| {
            self.file_comment(model)
                .map(|c| (c.anchor.start, c.anchor.end, c.height()))
        });
        ctx.update_view(&self.document_editor, |editor, ctx| match lines {
            Some((first, last, height)) => editor.set_commented_lines(first, last, height, ctx),
            None => editor.clear_commented_lines(ctx),
        });
    }

    /// `editor` with the card over it, under the lines it is about.
    pub(super) fn with_file_comment(
        &self,
        editor: Box<dyn Element>,
        model: &ProjectSidebarModel,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let Some(comment) = self.file_comment(model) else {
            return editor;
        };
        let editor_view = self.document_editor.as_ref(app);
        let anchor = editor_view.comment_anchor_id();
        let left = EDITOR_BODY_PADDING_LEFT + editor_view.source_gutter_width();
        let place = OffsetPositioning::from_axes(
            // Never wider than what is left of the pane.
            PositioningAxis::relative_to_parent(
                ParentOffsetBounds::ParentBySize,
                OffsetType::Pixel(left),
                AnchorPair::new(XAxisAnchor::Left, XAxisAnchor::Left),
            ),
            // Skipped, not drawn wrong, in a frame that has no lines yet.
            PositioningAxis::relative_to_stack_child(
                anchor,
                PositionedElementOffsetBounds::ParentByPosition,
                OffsetType::Pixel(0.0),
                AnchorPair::new(YAxisAnchor::Top, YAxisAnchor::Top),
            )
            .with_conditional_anchor(),
        );
        Stack::new()
            .with_child(editor)
            .with_positioned_child(self.render_composer(comment), place)
            .finish()
    }
}

#[cfg(test)]
#[path = "sidebar_line_comments_tests.rs"]
mod drawn_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_document::DiffLine;

    fn hunk() -> DiffHunk {
        let line = |kind, old_line, new_line, text: &str| DiffLine {
            kind,
            old_line,
            new_line,
            text: text.into(),
        };
        DiffHunk {
            lines: vec![
                line(DiffLineKind::Context, Some(1), Some(1), "one"),
                line(DiffLineKind::Removed, Some(2), None, "two"),
                line(DiffLineKind::Added, None, Some(2), "deux"),
                line(DiffLineKind::Context, Some(3), Some(3), "three"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_lines_of_a_diff_say_what_became_of_them_only_when_they_differ() {
        let hunks = [hunk()];
        assert_eq!(code_in(&hunks, (2, true), (2, true)).as_deref(), Some("two"));
        assert_eq!(code_in(&hunks, (2, false), (3, false)).as_deref(), Some("deux\nthree"));
        assert_eq!(
            code_in(&hunks, (1, false), (2, false)).as_deref(),
            Some(" one\n-two\n+deux")
        );
        // Dragged upwards.
        assert_eq!(code_in(&hunks, (2, false), (2, true)).as_deref(), Some("-two\n+deux"));
        assert_eq!(code_in(&hunks, (9, false), (9, false)), None);
    }
}
