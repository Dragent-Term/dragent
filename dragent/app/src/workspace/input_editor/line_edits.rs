//! Commands on whole lines: indent, comment, move, delete, duplicate.
//!
//! Each reads the lines it touches and the one on either side, never the rest
//! of the document.

use std::time::Duration;

use dragent_editor::{comment_style_at, comments_follow_structure, CommentStyle, SyntaxTree};
use warpui::ViewContext;

use super::model::*;
use super::InputEditor;
use crate::console::input_editing::line_start;

/// How long a key press may wait for the structure around it to be read.
const COMMENT_WAIT: Duration = Duration::from_millis(25);

/// The touched lines and one more on either side. Positions in `chars` count
/// from `start`.
struct Lines {
    start: usize,
    chars: Vec<char>,
    /// The selection, or the caret twice.
    from: usize,
    to: usize,
}

impl Lines {
    /// Where each touched line starts. One the selection only reaches the
    /// start of is not touched.
    fn starts(&self) -> Vec<usize> {
        let first = line_start(&self.chars, self.from);
        let end = if self.to > self.from && self.chars[self.to - 1] == '\n' {
            self.to - 1
        } else {
            self.to
        };
        std::iter::once(first)
            .chain((first..end).filter_map(|at| (self.chars[at] == '\n').then_some(at + 1)))
            .collect()
    }

    fn block(&self) -> (usize, usize) {
        touched_line_block(&self.chars, self.from, self.to)
    }

    /// Where a position of the document ends up after `edits`.
    fn moved(&self, position: usize, edits: &[(usize, isize)]) -> usize {
        edits.iter().fold(position as isize, |value, (at, delta)| {
            let at = at + self.start;
            if at < position || (at == position && *delta > 0) {
                (value + delta).max(at as isize)
            } else {
                value
            }
        }) as usize
    }
}

/// Add one level of indentation to each line, or take one away. The edits are
/// `(position, characters added)`.
pub(crate) fn compute_indent(
    chars: &[char],
    starts: &[usize],
    unit: &str,
    tab_size: usize,
    outdent: bool,
) -> (Vec<char>, Vec<(usize, isize)>) {
    let mut next = Vec::with_capacity(chars.len() + starts.len() * unit.len());
    let mut edits = Vec::new();
    let mut copied = 0;
    for &start in starts {
        next.extend(&chars[copied..start]);
        copied = start;
        if !outdent {
            next.extend(unit.chars());
            edits.push((start, unit.chars().count() as isize));
            continue;
        }
        let remove = if chars.get(start) == Some(&'\t') {
            1
        } else {
            let most = if unit == "\t" { tab_size } else { unit.len() };
            chars[start..]
                .iter()
                .take(most)
                .take_while(|character| **character == ' ')
                .count()
        };
        if remove > 0 {
            copied += remove;
            edits.push((start, -(remove as isize)));
        }
    }
    next.extend(&chars[copied..]);
    (next, edits)
}

impl InputEditor {
    fn touched_lines(&self) -> Lines {
        let cursor = self.cursor.min(self.buffer.len_chars());
        let (from, to) = self.active_selection_range().unwrap_or((cursor, cursor));
        let first = self.buffer.line_of_char(from).saturating_sub(1);
        let last = (self.buffer.line_of_char(to) + 1).min(self.buffer.line_count() - 1);
        let start = self.buffer.line_start(first);
        let end = self.buffer.line_range(last).end;
        Lines {
            start,
            chars: self.buffer.slice(start..end).chars().collect(),
            from: from - start,
            to: to - start,
        }
    }

    fn put_lines(&mut self, lines: &Lines, next: Vec<char>) {
        let text: String = next.into_iter().collect();
        self.buffer
            .replace_chars(lines.start..lines.start + lines.chars.len(), &text);
        self.invalidate_buffer_content();
    }

    fn line_edit_done(&mut self, ctx: &mut ViewContext<Self>) {
        self.drag_anchor = None;
        self.publish_buffer_change(true, ctx);
        ctx.notify();
    }

    pub(crate) fn handle_source_tab(&mut self, outdent: bool, ctx: &mut ViewContext<Self>) {
        let unit = self.indent_unit();
        if self.active_selection_range().is_none() && !outdent {
            if unit == "\t" {
                self.insert_text_at_cursor("\t", ctx);
            } else {
                let cursor = self.cursor.min(self.buffer.len_chars());
                let column = cursor - self.buffer.line_range_at(cursor).start;
                let tab = unit.len().max(1);
                self.insert_text_at_cursor(&" ".repeat(tab - column % tab), ctx);
            }
            return;
        }

        let lines = self.touched_lines();
        self.snapshot_undo();
        let (next, edits) = compute_indent(
            &lines.chars,
            &lines.starts(),
            &unit,
            super::text::source_tab_size(),
            outdent,
        );
        if edits.is_empty() {
            return;
        }
        self.put_lines(&lines, next);
        self.cursor = lines.moved(self.cursor, &edits);
        self.selection_anchor = self
            .selection_anchor
            .map(|anchor| lines.moved(anchor, &edits));
        self.line_edit_done(ctx);
    }

    /// The comment syntax at a character position; outer `None` while the
    /// structure it depends on is still being read, which ends by toggling
    /// the comment again.
    fn comment_style(
        &mut self,
        position: usize,
        ctx: &mut ViewContext<Self>,
    ) -> Option<Option<CommentStyle>> {
        let language = self.source_language;
        if comments_follow_structure(language) {
            let known = self.syntax_tree.as_ref();
            match SyntaxTree::parse(language, &self.buffer, known, Some(COMMENT_WAIT)) {
                Some(tree) => self.syntax_tree = Some(tree),
                None => {
                    self.read_structure_then_comment(ctx);
                    return None;
                }
            }
        }
        Some(comment_style_at(
            language,
            &self.buffer,
            self.buffer.byte_of_char(position),
            self.syntax_tree.as_ref(),
        ))
    }

    fn read_structure_then_comment(&mut self, ctx: &mut ViewContext<Self>) {
        if self.comment_waits.is_some() {
            return;
        }
        let language = self.source_language;
        let text = self.buffer.snapshot();
        let known = self.syntax_tree.clone();
        self.comment_waits = Some(ctx.spawn(
            async move { SyntaxTree::parse(language, &text, known.as_ref(), None) },
            |editor, tree, ctx| {
                editor.comment_waits = None;
                if tree.is_some() {
                    editor.syntax_tree = tree;
                    editor.handle_toggle_line_comment(ctx);
                }
            },
        ));
    }

    /// Toggle line/block comment syntax over the current line or selection
    /// (Cmd+/ on macOS, Ctrl+/ elsewhere) — matches VS Code: if every
    /// touched non-blank line is already commented, uncomment; otherwise
    /// comment every touched line. Languages with no comment syntax that's
    /// safe to insert (strict JSON, plain text) are a no-op. The character
    /// math lives in the pure `compute_*_comment_toggle` helpers (see
    /// `model.rs`) so it's unit-testable without a live `ViewContext`.
    ///
    /// The comment syntax itself is resolved from where the selection starts
    /// against the parsed structure of the text (`comment_style_at`), not from
    /// the file's language alone: a `.tsx` file is mostly TypeScript (`//`)
    /// but JSX markup inside it needs `{/* */}`, and an HTML
    /// `<script>`/`<style>` body comments like JS/CSS, not like HTML. A single
    /// per-file answer would insert a comment token that's invalid at the
    /// cursor's actual position.
    pub(crate) fn handle_toggle_line_comment(&mut self, ctx: &mut ViewContext<Self>) {
        if self.kept_as_it_is() {
            return;
        }
        let lines = self.touched_lines();
        let Some(Some(style)) = self.comment_style(lines.start + lines.from, ctx) else {
            return;
        };
        match style {
            CommentStyle::Line(prefix) => {
                let Some((next, edits)) =
                    compute_line_comment_toggle(&lines.chars, &lines.starts(), prefix)
                else {
                    return;
                };
                self.snapshot_undo();
                self.put_lines(&lines, next);
                self.cursor = lines.moved(self.cursor, &edits);
                self.selection_anchor = self
                    .selection_anchor
                    .map(|anchor| lines.moved(anchor, &edits));
            }
            CommentStyle::Block(open, close) => {
                let (from, to) = if lines.from < lines.to {
                    (lines.from, lines.to)
                } else {
                    lines.block()
                };
                let Some((next, from, to, delta)) =
                    compute_block_comment_toggle(&lines.chars, from, to, open, close)
                else {
                    return;
                };
                self.snapshot_undo();
                self.put_lines(&lines, next);
                let (from, to) = (lines.start + from, lines.start + to);
                let moved = |position: usize| {
                    if position <= from {
                        position
                    } else if position >= to {
                        (position as isize + delta).max(from as isize) as usize
                    } else {
                        from
                    }
                };
                self.cursor = moved(self.cursor);
                self.selection_anchor = self.selection_anchor.map(moved);
            }
        }
        self.line_edit_done(ctx);
    }

    /// Put `next` in place of `lines`, whose text moved by `delta` as one.
    fn put_moved_lines(
        &mut self,
        lines: &Lines,
        next: Vec<char>,
        delta: isize,
        ctx: &mut ViewContext<Self>,
    ) {
        let selection = self.active_selection_range();
        let cursor = self.cursor.min(self.buffer.len_chars());
        self.snapshot_undo();
        self.put_lines(lines, next);
        let moved = |position: usize| (position as isize + delta) as usize;
        self.cursor = moved(cursor);
        if let Some((start, end)) = selection {
            self.selection_anchor = Some(moved(start));
            self.cursor = moved(end);
        }
        self.line_edit_done(ctx);
    }

    /// Move the current line, or every line touched by the selection, up or
    /// down past its neighbor (Alt+Up / Alt+Down). No-op at a buffer edge.
    pub(crate) fn handle_move_line(&mut self, up: bool, ctx: &mut ViewContext<Self>) {
        let lines = self.touched_lines();
        let (start, end) = lines.block();
        if let Some((next, delta)) = compute_move_line(&lines.chars, start, end, up) {
            self.put_moved_lines(&lines, next, delta, ctx);
        }
    }

    /// Delete the current line, or every line touched by the selection,
    /// entirely (Cmd+Shift+K / Ctrl+Shift+K). The cursor lands at the start
    /// of whichever line now occupies that position.
    pub(crate) fn handle_delete_line(&mut self, ctx: &mut ViewContext<Self>) {
        let lines = self.touched_lines();
        let (start, end) = lines.block();
        let next = compute_delete_line(&lines.chars, start, end);
        self.snapshot_undo();
        self.put_lines(&lines, next);
        self.cursor = (lines.start + start).min(self.buffer.len_chars());
        self.selection_anchor = None;
        self.line_edit_done(ctx);
    }

    /// Duplicate the current line, or every line touched by the selection,
    /// immediately below (Shift+Alt+Down) or above (Shift+Alt+Up) itself.
    pub(crate) fn handle_duplicate_line(&mut self, below: bool, ctx: &mut ViewContext<Self>) {
        let lines = self.touched_lines();
        let (start, end) = lines.block();
        let (next, delta) = compute_duplicate_line(&lines.chars, start, end, below);
        self.put_moved_lines(&lines, next, delta, ctx);
    }

    /// The selected text, without the indentation all its lines share.
    pub(crate) fn selection_to_copy(&self) -> Option<String> {
        let (from, to) = self.active_selection_range()?;
        let start = self.buffer.line_range_at(from).start;
        let chars: Vec<char> = self.buffer.slice(start..to).chars().collect();
        let (from, to) = (from - start, to - start);
        Some(
            trim_copy_indentation(&chars, from, to)
                .unwrap_or_else(|| chars[from..to].iter().collect()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indenting_and_back_leaves_the_lines_as_they_were() {
        let text: Vec<char> = "one\n  two\n\n\tthree".chars().collect();
        let (next, edits) = compute_indent(&text, &[0, 4, 10, 11], "    ", 4, false);
        assert_eq!(
            next.iter().collect::<String>(),
            "    one\n      two\n    \n    \tthree"
        );
        assert_eq!(edits, [(0, 4), (4, 4), (10, 4), (11, 4)]);
        let (back, edits) = compute_indent(&next, &[0, 8, 18, 23], "    ", 4, true);
        assert_eq!(back, text);
        assert_eq!(edits, [(0, -4), (8, -4), (18, -4), (23, -4)]);
        // Fewer blanks than a level, or a tab, go as far as they reach.
        let (back, _) = compute_indent(&text, &[0, 4, 10, 11], "    ", 4, true);
        assert_eq!(back.iter().collect::<String>(), "one\ntwo\n\nthree");
    }
}
