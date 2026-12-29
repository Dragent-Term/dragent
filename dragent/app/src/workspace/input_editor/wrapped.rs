//! Where the lines of an input that wraps break into rows.
//!
//! A pasted script can be thousands of lines long, so an edit wraps only the
//! lines it touched, and a line that cannot reach the edge is not measured.
//! The rows themselves are read from the text when they are drawn.

use std::ops::Range;
use std::rc::Rc;

use dragent_document::TextStore;
use warpui::fonts::{Cache as FontCache, FamilyId, Properties};
use warpui_core::text_layout::Line;

use super::formatting::{self, LineKind};
use super::InputEditor;
use crate::console::input_bar::style_runs_for_command;
use crate::console::input_layout::{unwrapped_line_layout, visual_subline_layouts};
use crate::theme::Theme;

/// Past this width nothing wraps: it stands for "not laid out yet".
const UNBOUNDED: f32 = 9_999.0;

/// What decides where a line breaks.
#[derive(Clone, Copy, PartialEq)]
struct Measure {
    width: f32,
    font: FamilyId,
    size: f32,
    /// Bold and italic words are drawn, and take the room they need.
    formatted: bool,
    /// No printable ASCII character is wider than this.
    widest: f32,
}

impl Measure {
    fn new(width: f32, font: FamilyId, size: f32, formatted: bool, fonts: &FontCache) -> Self {
        let every = formatting::shapes();
        let shapes = if formatted { &every[..] } else { &[Properties::default()] };
        let widest = (b' '..=b'~')
            .flat_map(|byte| shapes.iter().map(move |shape| (byte, *shape)))
            .map(|(byte, shape)| {
                let text = char::from(byte).to_string();
                let line = unwrapped_line_layout(&text, font, size, shape, fonts);
                line.width + line.trailing_whitespace_width
            })
            .fold(0.0, f32::max);
        Self {
            width,
            font,
            size,
            formatted,
            widest,
        }
    }

    fn is_for(&self, width: f32, font: FamilyId, size: f32, formatted: bool) -> bool {
        (self.width - width).abs() < 0.5
            && self.font == font
            && self.size == size
            && self.formatted == formatted
    }

    fn surely_fits(&self, line: &str) -> bool {
        self.width >= UNBOUNDED
            || (line.len() as f32 * self.widest < self.width
                && line.bytes().all(|byte| matches!(byte, b' '..=b'~')))
    }

    fn lay_out(
        &self,
        line: &str,
        kind: LineKind,
        theme: &Theme,
        fonts: &FontCache,
    ) -> Vec<(usize, Line)> {
        let styles = if self.formatted {
            formatting::line_runs(line, kind, self.font)
        } else {
            style_runs_for_command(line, self.font, theme)
        };
        visual_subline_layouts(line, self.width, self.font, self.size, &styles, fonts)
    }

    /// Characters where a line's second and later rows start.
    fn breaks(
        &self,
        line: &str,
        kind: LineKind,
        theme: &Theme,
        fonts: &FontCache,
    ) -> Box<[usize]> {
        if self.surely_fits(line) {
            return Box::default();
        }
        let rows = self.lay_out(line, kind, theme, fonts);
        let mut breaks: Vec<usize> = rows.into_iter().skip(1).map(|(start, _)| start).collect();
        // Text that runs right to left can report its rows out of order.
        breaks.sort_unstable();
        breaks.dedup();
        breaks.retain(|start| *start > 0);
        breaks.into()
    }
}

/// A text and where each of its lines breaks.
#[derive(Clone, Default)]
pub(crate) struct WrappedText {
    text: TextStore,
    /// Character of each line where its second and later rows start.
    breaks: Vec<Box<[usize]>>,
    /// Rows above each line, and after the last one the number of rows.
    rows_above: Vec<usize>,
}

/// A wrapped text with what it was wrapped to.
pub(crate) struct KeptWrap {
    measure: Measure,
    wrapped: Rc<WrappedText>,
    /// What each line is, when the text is formatted.
    kinds: Vec<LineKind>,
}

impl KeptWrap {
    pub(super) fn kind_of(&self, line: usize) -> Option<LineKind> {
        self.kinds.get(line).copied()
    }
}

impl WrappedText {
    pub(crate) fn len(&self) -> usize {
        self.rows_above.last().copied().unwrap_or(0)
    }

    /// The line a row belongs to and which of that line's rows it is.
    fn place(&self, row: usize) -> Option<(usize, usize)> {
        (row < self.len()).then(|| {
            let line = self.rows_above.partition_point(|above| *above <= row) - 1;
            (line, row - self.rows_above[line])
        })
    }

    /// A row's line, from 0, whether it carries that line on, and its
    /// characters in the text.
    pub(crate) fn row(&self, row: usize) -> Option<(usize, bool, Range<usize>)> {
        let (line, nth) = self.place(row)?;
        let whole = self.text.line_range(line);
        let breaks = &self.breaks[line];
        let start = nth
            .checked_sub(1)
            .map_or(whole.start, |before| whole.start + breaks[before]);
        let end = breaks.get(nth).map_or(whole.end, |next| whole.start + next);
        Some((line, nth > 0, start..end))
    }

    pub(crate) fn text(&self) -> &TextStore {
        &self.text
    }

    /// The row a character position is on. The end of a wrapped row is also
    /// the start of the next; the caret belongs to the first of the two.
    pub(crate) fn row_at(&self, position: usize) -> usize {
        let line = self.text.line_of_char(position);
        let column = position.saturating_sub(self.text.line_start(line));
        self.rows_above[line] + self.breaks[line].partition_point(|start| *start < column)
    }

    pub(super) fn new(text: &TextStore, breaks_of: impl Fn(&str) -> Box<[usize]>) -> Self {
        let mut wrapped = Self {
            text: text.clone(),
            breaks: (0..text.line_count())
                .map(|line| breaks_of(&text.line(line)))
                .collect(),
            rows_above: Vec::new(),
        };
        wrapped.count_rows();
        wrapped
    }

    /// Take over an edited text.
    pub(super) fn follow(&mut self, text: &TextStore, breaks_of: impl Fn(&str) -> Box<[usize]>) {
        let change = text.lines_changed_since(&self.text);
        self.text = text.clone();
        let Some(change) = change else {
            return;
        };
        self.breaks.splice(
            change.first..change.first + change.old_lines,
            (change.first..change.first + change.new_lines).map(|line| breaks_of(&text.line(line))),
        );
        self.count_rows();
    }

    fn count_rows(&mut self) {
        let mut above = 0;
        self.rows_above.clear();
        self.rows_above.push(0);
        self.rows_above.extend(self.breaks.iter().map(|breaks| {
            above += breaks.len() + 1;
            above
        }));
    }
}

impl InputEditor {
    /// The rows of an input that wraps. A source file has one row per line
    /// and is never wrapped; see `rows`.
    pub(crate) fn wrapped_text(&self, width: f32, fonts: &FontCache) -> Rc<WrappedText> {
        let (font, size, formatted) = (self.ui_font, self.font_size(), self.formats());
        let mut kept = self.wrapped.borrow_mut();
        if !kept
            .as_ref()
            .is_some_and(|kept| kept.measure.is_for(width, font, size, formatted))
        {
            let measure = Measure::new(width, font, size, formatted, fonts);
            let mut kinds = Vec::new();
            let breaks = |line: &str, kind| measure.breaks(line, kind, &self.theme, fonts);
            let wrapped = Rc::new(if formatted {
                formatting::wrap(&mut kinds, &self.buffer, breaks)
            } else {
                WrappedText::new(&self.buffer, |line| breaks(line, LineKind::Words))
            });
            *kept = Some(KeptWrap {
                measure,
                wrapped,
                kinds,
            });
        }
        let KeptWrap {
            measure,
            wrapped,
            kinds,
        } = kept.as_mut().expect("just wrapped");
        if !wrapped.text.is_same_version(&self.buffer) {
            let breaks = |line: &str, kind| measure.breaks(line, kind, &self.theme, fonts);
            if formatted {
                formatting::follow(wrapped, kinds, &self.buffer, breaks);
            } else {
                Rc::make_mut(wrapped)
                    .follow(&self.buffer, |line| breaks(line, LineKind::Words));
            }
        }
        self.wrapped_revision.set(Some(self.buffer_revision));
        Rc::clone(wrapped)
    }

    /// One row laid out for a click. Its carets count from the start of its
    /// line, not of the row.
    pub(crate) fn wrapped_row_layout(&self, row: usize, fonts: &FontCache) -> Option<Line> {
        let kept = self.wrapped.borrow();
        let kept = kept.as_ref()?;
        let KeptWrap {
            measure, wrapped, ..
        } = kept;
        let (line, nth) = wrapped.place(row)?;
        let kind = kept.kind_of(line).unwrap_or_default();
        let mut rows = measure.lay_out(&wrapped.text.line(line), kind, &self.theme, fonts);
        (nth < rows.len()).then(|| rows.swap_remove(nth).1)
    }

    /// Whether the text as it is now has been wrapped already.
    pub(crate) fn is_wrapped(&self) -> bool {
        self.wrapped_revision.get() == Some(self.buffer_revision)
    }
}

#[cfg(test)]
#[path = "wrapped_tests.rs"]
mod tests;
