//! The rows of an editor, looked up when they are needed.
//!
//! A source file shows one row per line, so its rows are never listed: a row
//! is found by its number, read from the text and laid out only when it is
//! drawn, clicked or navigated to. An input that wraps knows where its lines
//! break; see `wrapped`.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use dragent_document::{LineWidths, TextStore};
use dragent_editor::{FoldRegion, HighlightState, Language, LexicalHighlighter};
use warpui::fonts::{Cache as FontCache, Properties};
use warpui_core::text_layout::Line;

use super::line_states::LineStates;
use super::text::{bounded_large_source_line, LARGE_SOURCE_MAX_SHAPED_LINE_BYTES};
use super::wrapped::WrappedText;
use super::{InputEditor, SOURCE_EDITOR_RIGHT_PADDING};
use crate::console::input_layout::unwrapped_line_layout;
use crate::workspace::smart_indent::LineStart;

/// Laid out lines kept for clicks and scrolling before starting over.
const LAYOUTS_KEPT: usize = 2_048;

/// One row's text and where it starts in the document.
pub(crate) struct Row<'a> {
    pub(crate) text: Cow<'a, str>,
    pub(crate) start: usize,
    /// Line of the document, from 1.
    pub(crate) source_line: usize,
    /// The row carries on a line that wrapped.
    pub(crate) continuation: bool,
}

/// Every row of the document, folded or not.
#[derive(Clone)]
pub(crate) enum Rows {
    Wrapped(Rc<WrappedText>),
    Source(TextStore),
}

impl Rows {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Wrapped(wrapped) => wrapped.len(),
            Self::Source(text) => text.line_count(),
        }
    }

    pub(crate) fn get(&self, row: usize) -> Option<Row<'_>> {
        match self {
            Self::Wrapped(wrapped) => {
                wrapped.row(row).map(|(line, continuation, chars)| Row {
                    start: chars.start,
                    text: wrapped.text().slice(chars),
                    source_line: line + 1,
                    continuation,
                })
            }
            Self::Source(text) => (row < text.line_count()).then(|| Row {
                text: text.line(row),
                start: text.line_start(row),
                source_line: row + 1,
                continuation: false,
            }),
        }
    }

    pub(crate) fn start(&self, row: usize) -> Option<usize> {
        match self {
            Self::Wrapped(wrapped) => wrapped.row(row).map(|(_, _, chars)| chars.start),
            Self::Source(text) => (row < text.line_count()).then(|| text.line_start(row)),
        }
    }

    /// The row a character position is on.
    fn row_at(&self, position: usize) -> usize {
        match self {
            Self::Wrapped(wrapped) => wrapped.row_at(position),
            Self::Source(text) => text.line_of_char(position),
        }
    }
}

/// The rows on show: all of them but the ones folded away.
pub(crate) struct ShownRows {
    pub(crate) all: Rows,
    pub(crate) hidden: HiddenRows,
}

impl ShownRows {
    pub(crate) fn len(&self) -> usize {
        self.all.len() - self.hidden.total
    }

    pub(crate) fn get(&self, shown: usize) -> Option<Row<'_>> {
        self.all.get(self.hidden.row_of(shown))
    }

    /// The shown row a character position is on. A caret left inside a fold
    /// counts as on the row the fold hangs from.
    pub(crate) fn row_at(&self, position: usize) -> usize {
        self.hidden.shown_at_or_before(self.all.row_at(position))
    }
}

/// Folded away rows, as separate runs in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HiddenRows {
    /// Each run with the number of rows hidden before it.
    runs: Vec<(Range<usize>, usize)>,
    total: usize,
}

impl HiddenRows {
    pub(crate) fn new(mut folds: Vec<Range<usize>>, rows: usize) -> Self {
        folds.sort_by_key(|fold| fold.start);
        let mut hidden = Self::default();
        for fold in folds {
            // Folds may be from before an edit that made the file shorter.
            let end = fold.end.min(rows);
            let start = fold
                .start
                .max(hidden.runs.last().map_or(0, |(run, _)| run.end));
            if start >= end {
                continue;
            }
            match hidden.runs.last_mut() {
                Some((run, _)) if run.end == start => run.end = end,
                _ => hidden.runs.push((start..end, hidden.total)),
            }
            hidden.total += end - start;
        }
        hidden
    }

    /// The row at a place on show.
    pub(crate) fn row_of(&self, shown: usize) -> usize {
        let passed = self
            .runs
            .partition_point(|(run, before)| run.start - before <= shown);
        match passed.checked_sub(1).map(|last| &self.runs[last]) {
            Some((run, before)) => shown + before + run.len(),
            None => shown,
        }
    }

    /// Where a row is shown, `None` while it is folded away.
    pub(crate) fn shown(&self, row: usize) -> Option<usize> {
        let passed = self.runs.partition_point(|(run, _)| run.start <= row);
        match passed.checked_sub(1).map(|last| &self.runs[last]) {
            Some((run, _)) if row < run.end => None,
            Some((run, before)) => Some(row - before - run.len()),
            None => Some(row),
        }
    }

    fn shown_at_or_before(&self, row: usize) -> usize {
        let holding = self.runs.iter().find(|(run, _)| run.contains(&row));
        let row = holding.map_or(row, |(run, _)| run.start.saturating_sub(1));
        self.shown(row).unwrap_or(0)
    }
}

/// What is known about every line of a source file, kept in step with its
/// text by looking at the lines that changed.
pub(crate) struct LineFacts {
    text: TextStore,
    language: Language,
    widths: LineWidths,
    /// Whether each line begins inside a comment or a string.
    states: LineStates<HighlightState>,
    /// The brackets each line begins inside of, once Enter first asked.
    nesting: Option<LineStates<LineStart>>,
}

impl LineFacts {
    fn new(text: &TextStore, language: Language) -> Self {
        Self {
            text: text.snapshot(),
            language,
            widths: LineWidths::new(text),
            states: LineStates::new(text.line_count()),
            nesting: None,
        }
    }

    fn follow(&mut self, text: &TextStore, language: Language) {
        if self.language != language {
            *self = Self::new(text, language);
            return;
        }
        if self.text.is_same_version(text) {
            return;
        }
        let change = text.lines_changed_since(&self.text);
        self.text = text.snapshot();
        let Some(change) = change else {
            return;
        };
        self.widths.follow(text, change);
        self.states.follow(change);
        if let Some(nesting) = &mut self.nesting {
            nesting.follow(change);
        }
    }

    fn state_at(&mut self, line: usize) -> HighlightState {
        let Self {
            text,
            language,
            states,
            ..
        } = self;
        *states.at(line, |line, state| {
            let _ = LexicalHighlighter::highlight_line_with_state(*language, &text.line(line), state);
        })
    }

    fn nesting_at(&mut self, line: usize) -> LineStart {
        let Self {
            text,
            language,
            nesting,
            ..
        } = self;
        nesting
            .get_or_insert_with(|| LineStates::new(text.line_count()))
            .at(line, |line, state| state.read_line(&text.line(line), *language))
            .clone()
    }
}

/// A line whose fold is closed, with the fold's placeholder in place of what
/// it hides. `None` when the fold no longer fits the text.
pub(crate) fn folded_line(region: &FoldRegion, text: &TextStore) -> Option<String> {
    let first = region.start_line.checked_sub(1)?;
    let last = region.end_line.checked_sub(1)?;
    if last >= text.line_count() || region.end_byte < region.start_byte {
        return None;
    }
    let (line_start, line_end) = (text.line_start(first), text.line_range(last).end);
    let (fold_start, fold_end) = (
        text.char_of_byte(region.start_byte),
        text.char_of_byte(region.end_byte),
    );
    let fits = region.start_byte >= text.byte_of_char(line_start)
        && region.end_byte <= text.byte_of_char(line_end);
    fits.then(|| {
        format!(
            "{}{}{}",
            text.slice(line_start..fold_start),
            region.placeholder,
            text.slice(fold_end..line_end)
        )
    })
}

impl InputEditor {
    /// Every row of the document.
    pub(crate) fn rows(&self, available_width: f32, font_cache: &FontCache) -> Rows {
        if self.is_source_editor() {
            Rows::Source(self.buffer.clone())
        } else {
            Rows::Wrapped(self.wrapped_text(available_width, font_cache))
        }
    }

    /// The rows on show at the current width.
    pub(crate) fn shown_rows(&self, font_cache: &FontCache) -> ShownRows {
        ShownRows {
            all: self.rows(self.layout_width.get(), font_cache),
            hidden: self.hidden_rows(),
        }
    }

    pub(crate) fn hidden_rows(&self) -> HiddenRows {
        // Only documents small enough to be parsed whole can be folded.
        if !self.is_source_editor() || !self.document_capabilities.folding {
            return HiddenRows::default();
        }
        HiddenRows::new(
            self.fold_state.hidden_lines(&self.fold_index()),
            self.buffer.line_count(),
        )
    }

    fn line_facts<R>(&self, read: impl FnOnce(&mut LineFacts) -> R) -> R {
        let mut facts = self.line_facts.borrow_mut();
        let facts = facts.get_or_insert_with(|| LineFacts::new(&self.buffer, self.source_language));
        facts.follow(&self.buffer, self.source_language);
        read(facts)
    }

    /// The brackets a line, from 0, begins inside of.
    pub(crate) fn nesting_at(&self, line: usize) -> LineStart {
        self.line_facts(|facts| facts.nesting_at(line))
    }

    /// Whether a line, from 1, begins inside a comment or a string.
    pub(crate) fn lexical_state_at(&self, source_line: usize) -> HighlightState {
        self.line_facts(|facts| facts.state_at(source_line.saturating_sub(1)))
    }

    /// A source line, from 0, as it is laid out: a large file's longest
    /// lines are cut short, since one of them can hold the whole file.
    pub(crate) fn source_line_text(&self, line: usize) -> Cow<'_, str> {
        let text = self.buffer.line(line);
        if !self.document_capabilities.large_file {
            return text;
        }
        match text {
            Cow::Borrowed(text) => Cow::Borrowed(bounded_large_source_line(text)),
            Cow::Owned(mut text) => {
                text.truncate(bounded_large_source_line(&text).len());
                Cow::Owned(text)
            }
        }
    }

    /// A source line laid out on one row, kept for the next time it is asked.
    pub(crate) fn source_line_layout(&self, text: &str, font_cache: &FontCache) -> Rc<Line> {
        // Reading the size first drops layouts made under older typography.
        let font_size = self.font_size();
        if let Some(layout) = self.line_layout_cache.borrow().get(text) {
            return Rc::clone(layout);
        }
        let layout = Rc::new(unwrapped_line_layout(
            text,
            self.ui_font,
            font_size,
            Properties::default().weight(self.font_weight),
            font_cache,
        ));
        let mut layouts = self.line_layout_cache.borrow_mut();
        if layouts.len() >= LAYOUTS_KEPT {
            layouts.clear();
        }
        layouts.insert(text.to_string(), Rc::clone(&layout));
        layout
    }

    /// How wide the document's widest line draws. Only the few lines with
    /// the most characters are measured. A large file is never measured.
    pub(crate) fn source_text_width(&self, font_cache: &FontCache) -> f32 {
        if self.document_capabilities.large_file {
            return self.large_source_text_width();
        }
        let widest = self.line_facts(|facts| facts.widths.widest().to_vec());
        widest
            .into_iter()
            .map(|line| {
                let layout = self.source_line_layout(&self.source_line_text(line), font_cache);
                layout.width + layout.trailing_whitespace_width
            })
            .fold(0.0_f32, f32::max)
    }

    pub(crate) fn large_source_text_width(&self) -> f32 {
        let longest = self.line_facts(|facts| facts.widths.longest_chars());
        longest.min(LARGE_SOURCE_MAX_SHAPED_LINE_BYTES) as f32 * (self.font_size() * 0.62)
    }

    /// The full width a source document scrolls sideways over.
    pub(crate) fn source_content_width(&self, font_cache: &FontCache) -> f32 {
        self.source_text_width(font_cache) + SOURCE_EDITOR_RIGHT_PADDING
    }
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
