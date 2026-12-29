//! Markdown drawn as it is typed, for the message box of a chat. Only the look
//! changes: the text stays exactly what was typed, with every marker in it.
//! Markers go faint until the caret is in what they mark. Every other field
//! has this off.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use dragent_document::TextStore;
use warpui::color::ColorU;
use warpui::elements::Text;
use warpui::fonts::{Cache as FontCache, FamilyId, Properties, Style, Weight};
use warpui::{AppContext, ViewContext};
use warpui_core::text_layout::{StyleAndFont, TextStyle};

use super::wrapped::WrappedText;
use super::InputEditor;
use crate::console::input_layout::{caret_x_in_layout, styled_line_layout};
use crate::theme::Theme;

/// A longer text is a pasted document: it is shown as it is.
const MOST_TEXT: usize = 20_000;
/// One line longer than this is not looked through.
const MOST_LINE: usize = 4_000;

/// What a line is, which depends on the lines above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LineKind {
    #[default]
    Words,
    /// The marks around a code block.
    Fence,
    Code,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Look {
    bold: bool,
    italic: bool,
    code: bool,
    /// Part of the punctuation, not of the words.
    marker: bool,
    /// The dot or number of a list.
    list: bool,
    quoted: bool,
}

impl Look {
    fn properties(self) -> Properties {
        let mut properties = Properties::default();
        if self.bold {
            properties = properties.weight(Weight::Bold);
        }
        if self.italic {
            properties = properties.style(Style::Italic);
        }
        properties
    }
}

/// Characters that look the same, and the part of the line whose markers show
/// while the caret is in it.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    chars: Range<usize>,
    look: Look,
    within: Range<usize>,
}

/// Every line of `text`: whether it is words, code, or the marks around code.
pub(crate) fn line_kinds(text: &TextStore) -> Vec<LineKind> {
    let mut open: Option<(char, usize)> = None;
    (0..text.line_count())
        .map(|line| {
            let line = text.line(line);
            let line = line.trim();
            let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'));
            let count = mark.map_or(0, |mark| line.chars().take_while(|c| *c == mark).count());
            match (open, mark) {
                (None, Some(mark)) if count >= 3 && !line[count..].contains(mark) => {
                    open = Some((mark, count));
                    LineKind::Fence
                }
                (Some((with, least)), Some(mark))
                    if mark == with && count >= least && line.len() == count =>
                {
                    open = None;
                    LineKind::Fence
                }
                (Some(_), _) => LineKind::Code,
                (None, _) => LineKind::Words,
            }
        })
        .collect()
}

/// What stands before the words of a line: a heading, a quote or a list.
fn opening(chars: &[char]) -> Option<(Range<usize>, Look)> {
    let start = chars
        .iter()
        .take_while(|c| **c == ' ' || **c == '\t')
        .count();
    let rest = &chars[start..];
    let spaced = |at: usize| rest.get(at).is_some_and(|c| *c == ' ');
    let of = |length: usize, look: Look| Some((start..start + length, look));
    let marker = Look {
        marker: true,
        ..Look::default()
    };
    let hashes = rest.iter().take_while(|c| **c == '#').count();
    if (1..=6).contains(&hashes) && spaced(hashes) {
        let bold = true;
        return of(hashes + 1, Look { bold, ..marker });
    }
    if rest.first() == Some(&'>') {
        let quoted = true;
        return of(1 + usize::from(spaced(1)), Look { quoted, ..marker });
    }
    let list = Look {
        list: true,
        ..Look::default()
    };
    if matches!(rest.first(), Some('-' | '*' | '+')) && spaced(1) {
        return of(2, list);
    }
    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if (1..=4).contains(&digits)
        && matches!(rest.get(digits), Some('.' | ')'))
        && spaced(digits + 1)
    {
        return of(digits + 2, list);
    }
    None
}

struct Line<'a> {
    chars: &'a [char],
    looks: Vec<(Look, Range<usize>)>,
    /// Marks that have no partner further on, so none is looked for again.
    alone: Vec<(char, usize)>,
}

impl Line<'_> {
    fn run(&self, at: usize, to: usize) -> usize {
        let mark = self.chars[at];
        self.chars[at..to]
            .iter()
            .take_while(|c| **c == mark)
            .count()
    }

    /// Where the `count` backticks at `from` or later close.
    fn code_end(&mut self, from: usize, to: usize, count: usize) -> Option<usize> {
        if self.alone.contains(&('`', count)) {
            return None;
        }
        let mut at = from;
        while at < to {
            if self.chars[at] != '`' {
                at += 1;
                continue;
            }
            let run = self.run(at, to);
            if run == count {
                return Some(at);
            }
            at += run;
        }
        self.alone.push(('`', count));
        None
    }

    /// Where the emphasis `count` of `mark` opens at `from` ends.
    fn emphasis_end(&mut self, mark: char, from: usize, to: usize, count: usize) -> Option<usize> {
        if self.alone.contains(&(mark, count)) {
            return None;
        }
        let mut at = from;
        while at < to {
            match self.chars[at] {
                '\\' => at += 2,
                '`' => {
                    let run = self.run(at, to);
                    at = self
                        .code_end(at + run, to, run)
                        .map_or(at + run, |end| end + run);
                }
                c if c == mark => {
                    let run = self.run(at, to);
                    let after = self.chars.get(at + run);
                    let closes = !self.chars[at - 1].is_whitespace()
                        && !after.is_some_and(|c| c.is_alphanumeric());
                    if run == count && closes && at > from {
                        return Some(at);
                    }
                    at += run;
                }
                _ => at += 1,
            }
        }
        self.alone.push((mark, count));
        None
    }

    fn mark(&mut self, chars: Range<usize>, within: &Range<usize>, change: impl Fn(&mut Look)) {
        for (look, place) in &mut self.looks[chars] {
            change(look);
            *place = within.clone();
        }
    }

    /// Bold, italic and code between `at` and `to`.
    fn read(&mut self, mut at: usize, to: usize) {
        while at < to {
            let mark = self.chars[at];
            if mark == '\\' {
                at += 2;
                continue;
            }
            if !matches!(mark, '`' | '*' | '_') {
                at += 1;
                continue;
            }
            let run = self.run(at, to);
            let inside = at + run;
            let end = if mark == '`' {
                self.code_end(inside, to, run)
            } else {
                // `2 * 3`, `*.rs`, `snake_case` and `__init__` mean something else.
                let opens = run <= if mark == '_' { 1 } else { 3 }
                    && !(at > 0 && self.chars[at - 1].is_alphanumeric())
                    && self
                        .chars
                        .get(inside)
                        .is_some_and(|c| c.is_alphanumeric() || "\"'`([{_*~$@#/“‘".contains(*c));
                opens
                    .then(|| self.emphasis_end(mark, inside, to, run))
                    .flatten()
            };
            let Some(end) = end else {
                at = inside;
                continue;
            };
            let within = at..end + run;
            if mark == '`' {
                self.mark(within.clone(), &within, |look| look.code = true);
            } else {
                self.mark(within.clone(), &within, |look| {
                    look.bold |= run >= 2;
                    look.italic |= run != 2;
                });
            }
            self.mark(at..inside, &within, |look| look.marker = true);
            self.mark(end..end + run, &within, |look| look.marker = true);
            if mark != '`' {
                // What fails in here may still have a partner after it.
                let alone = std::mem::take(&mut self.alone);
                self.read(inside, end);
                self.alone = alone;
            }
            at = end + run;
        }
    }
}

/// How the characters of one line look, all of them, in order.
fn pieces(line: &str, kind: LineKind) -> Vec<Piece> {
    let chars: Vec<char> = line.chars().collect();
    let whole = 0..chars.len();
    let mut look = Look::default();
    match kind {
        LineKind::Fence => (look.marker, look.code) = (true, true),
        LineKind::Code => look.code = true,
        LineKind::Words => {}
    }
    let mut read = Line {
        chars: &chars,
        looks: vec![(look, whole.clone()); chars.len()],
        alone: Vec::new(),
    };
    if kind == LineKind::Words && chars.len() <= MOST_LINE {
        let mut from = 0;
        if let Some((prefix, look)) = opening(&chars) {
            from = prefix.end;
            for (held, _) in &mut read.looks[from..] {
                held.bold = look.bold;
                held.quoted = look.quoted;
            }
            for (held, _) in &mut read.looks[prefix] {
                *held = look;
            }
        }
        read.read(from, chars.len());
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for (at, (look, within)) in read.looks.into_iter().enumerate() {
        match pieces.last_mut() {
            Some(last) if last.look == look && last.within == within => last.chars.end = at + 1,
            _ => pieces.push(Piece {
                chars: at..at + 1,
                look,
                within,
            }),
        }
    }
    pieces
}

/// How each part of a line is shaped. Colours don't change that, so where a
/// line wraps never depends on where the caret is.
fn runs(pieces: &[Piece], from: usize, font: FamilyId) -> Vec<(Range<usize>, StyleAndFont)> {
    pieces
        .iter()
        .map(|piece| {
            let style = StyleAndFont::new(font, piece.look.properties(), TextStyle::default());
            (piece.chars.start - from..piece.chars.end - from, style)
        })
        .collect()
}

pub(super) fn line_runs(
    line: &str,
    kind: LineKind,
    font: FamilyId,
) -> Vec<(Range<usize>, StyleAndFont)> {
    runs(&pieces(line, kind), 0, font)
}

/// The shapes formatted text is drawn in, for the widest letter of any.
pub(super) fn shapes() -> [Properties; 4] {
    let look = |bold, italic| {
        Look {
            bold,
            italic,
            ..Look::default()
        }
        .properties()
    };
    [
        look(false, false),
        look(true, false),
        look(false, true),
        look(true, true),
    ]
}

/// Wrap a formatted text for the first time.
pub(super) fn wrap(
    kinds: &mut Vec<LineKind>,
    text: &TextStore,
    breaks: impl Fn(&str, LineKind) -> Box<[usize]>,
) -> WrappedText {
    *kinds = line_kinds(text);
    let kinds = &*kinds;
    let lines = Cell::new(0);
    // Lines are asked for in order.
    WrappedText::new(text, |line| {
        let at = lines.replace(lines.get() + 1);
        breaks(line, kinds.get(at).copied().unwrap_or_default())
    })
}

/// Bring `wrapped` to `text` again. Only the lines that changed are wrapped
/// anew, unless a code block began or ended above others.
pub(super) fn follow(
    wrapped: &mut Rc<WrappedText>,
    kinds: &mut Vec<LineKind>,
    text: &TextStore,
    breaks: impl Fn(&str, LineKind) -> Box<[usize]>,
) {
    let now = line_kinds(text);
    let first = match text.lines_changed_since(wrapped.text()) {
        None => None,
        Some(change) => {
            let same = kinds.get(..change.first) == now.get(..change.first)
                && kinds.get(change.first + change.old_lines..)
                    == now.get(change.first + change.new_lines..);
            same.then_some(change.first)
        }
    };
    let Some(first) = first else {
        *wrapped = Rc::new(wrap(kinds, text, breaks));
        return;
    };
    *kinds = now;
    let kinds = &*kinds;
    let lines = Cell::new(first);
    Rc::make_mut(wrapped).follow(text, |line| {
        let at = lines.replace(lines.get() + 1);
        breaks(line, kinds.get(at).copied().unwrap_or_default())
    });
}

/// What a new line after `line` begins with: the next item of its list, or
/// its quote mark. `Some("")` when the item is empty: the list ends there.
fn carried_on(line: &str) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let (prefix, look) = opening(&chars)?;
    if !(look.list || look.quoted) {
        return None;
    }
    let words: String = chars[prefix.end..].iter().collect();
    let (task, words) = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .find_map(|task| words.strip_prefix(task))
        .filter(|_| look.list)
        .map_or((false, words.as_str()), |rest| (true, rest));
    if words.trim().is_empty() {
        return Some(String::new());
    }
    let mark: String = chars[prefix.clone()].iter().collect();
    let digits = mark.chars().take_while(char::is_ascii_digit).count();
    let mark = match mark[..digits].parse::<u32>() {
        Ok(number) => format!("{}{}", number + 1, &mark[digits..]),
        Err(_) => mark,
    };
    let indent: String = chars[..prefix.start].iter().collect();
    let task = if task { "[ ] " } else { "" };
    Some(format!("{indent}{} {task}", mark.trim_end()))
}

impl InputEditor {
    /// Draw Markdown as it is typed in this field.
    pub fn set_formatting(&mut self, on: bool, ctx: &mut ViewContext<Self>) {
        if self.formatting != on {
            self.formatting = on;
            ctx.notify();
        }
    }

    /// Whether the text, as it is now, is drawn formatted.
    pub(super) fn formats(&self) -> bool {
        self.formatting && !self.secure && self.buffer.len() <= MOST_TEXT
    }

    /// The pieces of the row that begins at `start` of the text and is
    /// `length` characters long, counted from the start of the line, and
    /// where in the line the row starts.
    fn row_pieces(&self, start: usize, length: usize) -> (Vec<Piece>, usize) {
        let line = self.buffer.line_of_char(start);
        let from = start - self.buffer.line_start(line);
        let kept = self.wrapped.borrow();
        let kind = kept
            .as_ref()
            .and_then(|kept| kept.kind_of(line))
            .unwrap_or_default();
        let row = from..from + length;
        let mut pieces = pieces(&self.buffer.line(line), kind);
        pieces.retain_mut(|piece| {
            piece.chars.start = piece.chars.start.max(row.start);
            piece.chars.end = piece.chars.end.min(row.end);
            piece.chars.start < piece.chars.end
        });
        (pieces, from)
    }

    /// A formatted row, to be drawn.
    pub(super) fn formatted_row(&self, row: &str, start: usize, app: &AppContext) -> Text {
        let theme = &self.theme;
        let (pieces, from) = self.row_pieces(start, row.chars().count());
        let line_start = start - from;
        let caret = self
            .focus_handle
            .is_focused(app)
            .then(|| self.cursor.checked_sub(line_start))
            .flatten();
        let mut text = Text::new("", self.ui_font, self.font_size());
        let mut behind: Vec<(Range<usize>, ColorU)> = Vec::new();
        // The space a row wraps at may stand past the edge, and would fade the
        // end of the row out.
        let wraps = start + row.chars().count() < self.buffer.line_range_at(start).end;
        let drawn = if wraps { row.trim_end() } else { row };
        let shown = drawn.chars().count();
        let mut letters = drawn.chars();
        for piece in pieces {
            let words: String = letters.by_ref().take(piece.chars.len()).collect();
            let look = piece.look;
            let near =
                caret.is_some_and(|at| (piece.within.start..=piece.within.end).contains(&at));
            text.add_text_with_highlights(&words, ink(look, near, theme), look.properties());
            if look.code {
                behind.push((
                    piece.chars.start - from..(piece.chars.end - from).min(shown),
                    theme.surface_3(),
                ));
            }
        }
        if behind.is_empty() {
            text
        } else {
            text.with_marks(&behind)
        }
    }

    /// Where the caret stands before character `col` of a row that begins at
    /// `start` of the text.
    pub(super) fn caret_x_in_row(
        &self,
        row: &str,
        start: usize,
        col: usize,
        app: &AppContext,
        syntax_highlighted: bool,
    ) -> f32 {
        if !self.formats() || syntax_highlighted || self.is_source_editor() {
            return self.caret_x_on_line(row, col, app, syntax_highlighted);
        }
        let layout = self.formatted_layout(row, start, app.font_cache());
        caret_x_in_layout(row, &layout, col)
    }

    pub(super) fn formatted_layout(
        &self,
        row: &str,
        start: usize,
        fonts: &FontCache,
    ) -> warpui_core::text_layout::Line {
        let (pieces, from) = self.row_pieces(start, row.chars().count());
        let runs = runs(&pieces, from, self.ui_font);
        styled_line_layout(row, self.ui_font, self.font_size(), &runs, fonts)
    }

    /// A new line, which goes on with the list or quote it is in. On an empty
    /// item it ends the list instead.
    pub fn insert_line(&mut self, ctx: &mut ViewContext<Self>) {
        let next = (self.formats() && self.active_selection_range().is_none())
            .then(|| {
                let line = self.buffer.line_of_char(self.cursor);
                let kind = line_kinds(&self.buffer).get(line).copied();
                let range = self.buffer.line_range(line);
                // Before its words, a new line only moves the item down.
                let text = self.buffer.slice(range.start..self.cursor).into_owned();
                let whole = self.buffer.slice(range.clone());
                let next = carried_on(&text)?;
                let ends = next.is_empty() && carried_on(&whole).is_some_and(|w| w.is_empty());
                (kind == Some(LineKind::Words) && (ends || !next.is_empty()))
                    .then_some((range, next))
            })
            .flatten();
        match next {
            Some((range, next)) if next.is_empty() => {
                self.delete_range(range.start, range.end, ctx);
            }
            Some((_, next)) => self.insert_with_chips(&format!("\n{next}"), Vec::new(), ctx),
            None => self.insert_text_at_cursor("\n", ctx),
        }
    }
}

fn ink(look: Look, near: bool, theme: &Theme) -> ColorU {
    match look {
        Look { marker: true, .. } if near => theme.sub_text(),
        Look { marker: true, .. } => theme.disabled_text(),
        Look { list: true, .. } => theme.accent,
        Look { quoted: true, .. } => theme.sub_text(),
        _ => theme.main_text(),
    }
}

#[cfg(test)]
#[path = "formatting_tests.rs"]
mod tests;
