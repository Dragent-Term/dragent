//! Terminal cell grid: visible screen, cursor, scroll region, and scrollback.
//!
//! The visible screen is a plain `Vec<Row>` (random access needed).
//! The scrollback is backed by a `Scrollback` (B+ tree) giving O(log n)
//! seeks and O(log n) eviction without copying data.

use unicode_width::UnicodeWidthChar;

use crate::cell::{Cell, Style, StyledLine, StyledSpan};
use crate::color::Color;
use crate::flags::Flags;
use crate::scrollback::Scrollback;
use crate::tab_stops::TabStops;

// ─────────────────────────────────────────────────────────────────────────────
// Row
// ─────────────────────────────────────────────────────────────────────────────

/// One row of cells in the grid.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// True when this row ended by auto-wrap (soft newline). Used for reflow
    /// on resize and for logical-line selection.
    pub wrapped: bool,
    /// True when this row is part of a collapsed block and should be hidden
    /// from the rendered view.  The `RowSummary::visible_row_count` field is
    /// set to 0 for collapsed rows, letting `FilterPath` skip entire
    /// collapsed subtrees in O(log n).
    pub collapsed: bool,
}

impl Row {
    pub fn blank(cols: usize) -> Self {
        Self {
            cells: vec![Cell::default(); cols],
            wrapped: false,
            collapsed: false,
        }
    }

    pub fn blank_styled(cols: usize, style: Style) -> Self {
        Self {
            cells: (0..cols).map(|_| Cell::blank(style.fg, style.bg)).collect(),
            wrapped: false,
            collapsed: false,
        }
    }

    pub fn resize(&mut self, new_cols: usize, fill_style: Style) {
        if new_cols > self.cells.len() {
            let extra = new_cols - self.cells.len();
            self.cells
                .extend((0..extra).map(|_| Cell::blank(fill_style.fg, fill_style.bg)));
        } else {
            self.cells.truncate(new_cols);
        }
    }

    /// Build a `StyledLine` from this row's cells (trailing blanks trimmed).
    pub fn styled_line(&self) -> StyledLine {
        let mut end = self.cells.len();
        // A soft-wrapped row keeps its trailing blanks: they are real spaces
        // inside a longer line, and joining the row with the next one (to
        // re-wrap finished output at another width) must not glue words.
        while end > 0 && !self.wrapped {
            let c = &self.cells[end - 1];
            if c.ch == ' ' && c.fg == Color::Default && c.bg == Color::Default && c.flags.is_empty()
            {
                end -= 1;
            } else {
                break;
            }
        }
        let mut spans: Vec<StyledSpan> = Vec::new();
        for cell in &self.cells[..end] {
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let mut style = Style {
                fg: cell.fg,
                bg: cell.bg,
                flags: cell.flags & Flags::SGR_MASK,
                underline_color: cell.extra().and_then(|e| e.underline_color),
            };
            // Normalize legacy flag combos to the cell's explicit style so
            // spans always carry the exact pattern for their flavour.
            style.set_underline_style(cell.underline_style());
            let text = cell.grapheme();
            let hyperlink_id = cell.hyperlink_id();
            match spans.last_mut() {
                Some(span) if span.style == style && span.hyperlink_id == hyperlink_id => {
                    span.text.push_str(&text)
                }
                _ => spans.push(StyledSpan {
                    text,
                    style,
                    hyperlink_id,
                }),
            }
        }
        StyledLine {
            spans,
            wrapped: self.wrapped,
        }
    }

    pub fn plain_text(&self) -> String {
        self.styled_line().plain_text()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Grid
// ─────────────────────────────────────────────────────────────────────────────

/// A 2-D terminal screen with cursor, scroll region, and B+ tree scrollback.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    /// Visible rows (always exactly `rows` long, random-access).
    pub(crate) screen: Vec<Row>,
    pub cursor_row: usize,
    pub cursor_col: usize,
    saved_cursor: Option<(usize, usize)>,
    scroll_top: usize,
    scroll_bottom: usize,
    /// Pending-wrap: cursor is logically past the last column; wraps on next print.
    pub(crate) pending_wrap: bool,
    /// B+ tree scrollback (oldest-first).
    scrollback: Scrollback,
    /// Tab stop configuration.
    tab_stops: TabStops,
    /// Fill style for newly created (blank / erased) cells.
    pub fill_style: Style,
    /// DECAWM — auto-wrap at right margin (default on).
    pub auto_wrap: bool,
}

impl Grid {
    pub(crate) fn valid_checkpoint(&self) -> bool {
        self.rows > 0
            && self.cols > 0
            && self.rows.saturating_mul(self.cols) <= 65_536
            && self.screen.len() == self.rows
            && self.screen.iter().all(|row| row.cells.len() == self.cols)
            && self.cursor_row < self.rows
            && self.cursor_col < self.cols
            && self.scroll_top <= self.scroll_bottom
            && self.scroll_bottom < self.rows
    }

    /// The last printed character filled the right edge; the next printable
    /// one wraps first (or overwrites it when autowrap is off).
    pub fn pending_wrap(&self) -> bool {
        self.pending_wrap
    }

    pub fn scroll_region_bottom(&self) -> usize {
        self.scroll_bottom
    }

    /// The emulator saves position only; attributes and charsets are not stored.
    pub fn saved_cursor(&self) -> Option<(usize, usize)> {
        self.saved_cursor
    }

    pub fn scroll_region_top(&self) -> usize {
        self.scroll_top
    }

    pub fn new(rows: usize, cols: usize, max_scrollback: usize) -> Self {
        Self {
            cols,
            rows,
            screen: (0..rows).map(|_| Row::blank(cols)).collect(),
            cursor_row: 0,
            cursor_col: 0,
            saved_cursor: None,
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
            pending_wrap: false,
            scrollback: Scrollback::new(max_scrollback),
            tab_stops: TabStops::new(cols),
            fill_style: Style::default(),
            auto_wrap: true,
        }
    }

    /// Clear and reset the grid contents, cursor, scroll regions, pending wrap, and tab stops.
    pub fn clear(&mut self) {
        let style = Style::default();
        for row in self.screen.iter_mut() {
            for cell in row.cells.iter_mut() {
                cell.reset(style);
            }
        }
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.saved_cursor = None;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows.saturating_sub(1);
        self.pending_wrap = false;
        self.tab_stops = TabStops::new(self.cols);
        self.fill_style = style;
        self.auto_wrap = true;
        self.scrollback.clear();
    }

    // ── Public metrics ───────────────────────────────────────────────────────

    /// Version counter of the scrollback tree — increments on every mutation.
    /// Use this to detect changes without diffing the content.
    pub fn scrollback_rewrite_version(&self) -> u64 {
        self.scrollback.rewrite_version()
    }

    pub fn scrollback_version(&self) -> u64 {
        self.scrollback.version()
    }

    /// Number of rows evicted from scrollback when it was full.
    pub fn evicted(&self) -> usize {
        self.scrollback.evicted
    }

    /// Oldest scrollback rows past the cap, still held but not to be shown.
    pub fn scrollback_overshoot(&self) -> usize {
        self.scrollback.overshoot()
    }

    /// Rows that have left the shown history: evicted, or past the cap.
    pub fn dropped_rows(&self) -> usize {
        self.scrollback.evicted + self.scrollback.overshoot()
    }

    /// Number of rows currently stored in the scrollback buffer.
    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }

    // ── Cursor movement ──────────────────────────────────────────────────────

    pub fn move_to(&mut self, row: usize, col: usize) {
        self.cursor_row = row.min(self.rows - 1);
        self.cursor_col = col.min(self.cols - 1);
        self.pending_wrap = false;
    }

    pub fn move_rows(&mut self, delta: isize) {
        let new_row = (self.cursor_row as isize + delta)
            .max(0)
            .min(self.rows as isize - 1) as usize;
        self.cursor_row = new_row;
        self.pending_wrap = false;
    }

    pub fn move_cols(&mut self, delta: isize) {
        let new_col = (self.cursor_col as isize + delta)
            .max(0)
            .min(self.cols as isize - 1) as usize;
        self.cursor_col = new_col;
        self.pending_wrap = false;
    }

    pub fn carriage_return(&mut self) {
        self.cursor_col = 0;
        self.pending_wrap = false;
    }

    pub fn save_cursor(&mut self) {
        self.saved_cursor = Some((self.cursor_row, self.cursor_col));
    }

    pub fn restore_cursor(&mut self) {
        if let Some((r, c)) = self.saved_cursor {
            self.cursor_row = r.min(self.rows - 1);
            self.cursor_col = c.min(self.cols - 1);
            self.pending_wrap = false;
        }
    }

    // ── Linefeed / scroll ────────────────────────────────────────────────────

    pub fn linefeed(&mut self) {
        if self.cursor_row == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor_row < self.rows - 1 {
            self.cursor_row += 1;
        }
        self.pending_wrap = false;
    }

    pub fn reverse_index(&mut self) {
        if self.cursor_row == self.scroll_top {
            self.scroll_down(1);
        } else if self.cursor_row > 0 {
            self.cursor_row -= 1;
        }
        self.pending_wrap = false;
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        self.scroll_top = top.min(self.rows - 1);
        self.scroll_bottom = bottom.min(self.rows - 1);
        if self.scroll_top > self.scroll_bottom {
            self.scroll_bottom = self.scroll_top;
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        for _ in 0..n {
            let evicted = self.screen.remove(self.scroll_top);
            if self.scroll_top == 0 {
                self.scrollback.push(evicted);
            }
            let blank = Row::blank_styled(self.cols, self.fill_style);
            self.screen.insert(self.scroll_bottom, blank);
        }
    }

    pub fn scroll_down(&mut self, n: usize) {
        for _ in 0..n {
            if self.scroll_bottom + 1 <= self.screen.len() {
                self.screen.remove(self.scroll_bottom);
            }
            let blank = Row::blank_styled(self.cols, self.fill_style);
            self.screen.insert(self.scroll_top, blank);
        }
    }

    // ── Tab handling ─────────────────────────────────────────────────────────

    pub fn tab(&mut self) {
        self.cursor_col = self.tab_stops.next_tab_stop(self.cursor_col);
        self.pending_wrap = false;
    }

    pub fn tab_forward(&mut self, n: usize) {
        self.cursor_col = self.tab_stops.advance_n(self.cursor_col, n);
        self.pending_wrap = false;
    }

    pub fn tab_backward(&mut self, n: usize) {
        self.cursor_col = self.tab_stops.retreat_n(self.cursor_col, n);
        self.pending_wrap = false;
    }

    pub fn set_tab_stop(&mut self) {
        self.tab_stops.set(self.cursor_col);
    }

    pub fn clear_tab_stop(&mut self) {
        self.tab_stops.clear(self.cursor_col);
    }

    pub fn clear_all_tab_stops(&mut self) {
        self.tab_stops.clear_all();
    }

    // ── Character output ─────────────────────────────────────────────────────

    pub fn backspace(&mut self) {
        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        }
        self.pending_wrap = false;
    }

    /// Write a character, handling wide Unicode, combining chars, and wrap.
    pub fn put_char(&mut self, ch: char, style: Style) {
        let char_width = UnicodeWidthChar::width(ch).unwrap_or(1);

        // Zero-width combining character: attach to previous cell.
        if char_width == 0 {
            self.put_combining(ch);
            return;
        }

        // Pending soft-wrap.
        if self.pending_wrap {
            if self.auto_wrap {
                self.screen[self.cursor_row].wrapped = true;
                self.linefeed();
                self.cursor_col = 0;
            }
            // With auto_wrap off: cursor stays at last column; overwrite it.
        }

        if char_width == 2 {
            // If only 1 col remains and auto_wrap is on, fill and wrap first.
            if self.auto_wrap && self.cursor_col + 1 >= self.cols {
                let blank = Cell::blank(style.fg, style.bg);
                self.screen[self.cursor_row].cells[self.cursor_col] = blank;
                self.screen[self.cursor_row].wrapped = true;
                self.linefeed();
                self.cursor_col = 0;
            }
            self.clear_wide_spacer(self.cursor_col);
            let mut wide_cell = Cell::from_char_style(ch, style);
            wide_cell.flags.insert(Flags::WIDE_CHAR);
            self.screen[self.cursor_row].cells[self.cursor_col] = wide_cell;

            if self.cursor_col + 1 < self.cols {
                let mut spacer = Cell::blank(style.fg, style.bg);
                spacer.flags.insert(Flags::WIDE_CHAR_SPACER);
                self.screen[self.cursor_row].cells[self.cursor_col + 1] = spacer;
            }

            if self.cursor_col + 2 >= self.cols {
                self.pending_wrap = true;
                self.cursor_col = self.cols.saturating_sub(1);
            } else {
                self.cursor_col += 2;
            }
        } else {
            self.clear_wide_spacer(self.cursor_col);
            self.screen[self.cursor_row].cells[self.cursor_col] = Cell::from_char_style(ch, style);
            if self.cursor_col + 1 >= self.cols {
                self.pending_wrap = true;
            } else {
                self.cursor_col += 1;
            }
        }
    }

    fn clear_wide_spacer(&mut self, col: usize) {
        if col < self.cols
            && self.screen[self.cursor_row].cells[col]
                .flags
                .contains(Flags::WIDE_CHAR_SPACER)
        {
            if col > 0 {
                self.screen[self.cursor_row].cells[col - 1]
                    .flags
                    .remove(Flags::WIDE_CHAR);
            }
        }
    }

    fn put_combining(&mut self, ch: char) {
        let col = if self.cursor_col > 0 {
            self.cursor_col - 1
        } else {
            0
        };
        self.screen[self.cursor_row].cells[col].push_combining(ch);
    }

    // ── Erase ────────────────────────────────────────────────────────────────

    pub fn erase_display(&mut self, mode: u16, style: Style) {
        match mode {
            0 => {
                for col in self.cursor_col..self.cols {
                    self.screen[self.cursor_row].cells[col].reset(style);
                }
                for row in (self.cursor_row + 1)..self.rows {
                    for col in 0..self.cols {
                        self.screen[row].cells[col].reset(style);
                    }
                }
            }
            1 => {
                for row in 0..self.cursor_row {
                    for col in 0..self.cols {
                        self.screen[row].cells[col].reset(style);
                    }
                }
                for col in 0..=self.cursor_col {
                    self.screen[self.cursor_row].cells[col].reset(style);
                }
            }
            2 | 3 => {
                for row in self.screen.iter_mut() {
                    for cell in row.cells.iter_mut() {
                        cell.reset(style);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn erase_line(&mut self, mode: u16, style: Style) {
        let row = self.cursor_row;
        match mode {
            0 => {
                for col in self.cursor_col..self.cols {
                    self.screen[row].cells[col].reset(style);
                }
            }
            1 => {
                for col in 0..=self.cursor_col {
                    self.screen[row].cells[col].reset(style);
                }
            }
            2 => {
                for col in 0..self.cols {
                    self.screen[row].cells[col].reset(style);
                }
            }
            _ => {}
        }
    }

    pub fn erase_chars(&mut self, n: usize, style: Style) {
        let end = (self.cursor_col + n).min(self.cols);
        for col in self.cursor_col..end {
            self.screen[self.cursor_row].cells[col].reset(style);
        }
    }

    // ── Insert / delete ──────────────────────────────────────────────────────

    pub fn insert_lines(&mut self, n: usize) {
        for _ in 0..n {
            if self.scroll_bottom + 1 <= self.screen.len() {
                self.screen.remove(self.scroll_bottom);
            }
            let blank = Row::blank_styled(self.cols, self.fill_style);
            self.screen.insert(self.cursor_row, blank);
        }
    }

    pub fn delete_lines(&mut self, n: usize) {
        for _ in 0..n {
            self.screen.remove(self.cursor_row);
            let blank = Row::blank_styled(self.cols, self.fill_style);
            self.screen.insert(self.scroll_bottom, blank);
        }
    }

    pub fn insert_chars(&mut self, n: usize, style: Style) {
        let row = &mut self.screen[self.cursor_row];
        let col = self.cursor_col;
        let end = row.cells.len();
        for i in (col..end).rev() {
            if i + n < end {
                row.cells[i + n] = row.cells[i].clone();
            }
        }
        for i in col..(col + n).min(end) {
            row.cells[i] = Cell::blank(style.fg, style.bg);
        }
    }

    pub fn delete_chars(&mut self, n: usize, style: Style) {
        let row = &mut self.screen[self.cursor_row];
        let col = self.cursor_col;
        let end = row.cells.len();
        row.cells.drain(col..(col + n).min(end));
        while row.cells.len() < end {
            row.cells.push(Cell::blank(style.fg, style.bg));
        }
    }

    // ── Hyperlink cell access ────────────────────────────────────────────────

    pub fn cell_mut(&mut self, row: usize, col: usize) -> Option<&mut Cell> {
        self.screen.get_mut(row)?.cells.get_mut(col)
    }

    pub fn set_cell_hyperlink(&mut self, row: usize, col: usize, id: u32) {
        if let Some(cell) = self.cell_mut(row, col) {
            cell.set_hyperlink_id(id);
        }
    }

    // ── Collapse / expand blocks ─────────────────────────────────────────────

    /// Collapse scrollback rows `[abs_start, abs_end)` so they are hidden
    /// from visible iteration.  Absolute coordinates — scrollback only.
    pub fn collapse_block(&mut self, abs_start: usize, abs_end: usize) {
        let sb_len = self.scrollback.len();
        let start = abs_start.min(sb_len);
        let end = abs_end.min(sb_len);
        self.scrollback.collapse_rows(start, end);
    }

    /// Expand (un-collapse) scrollback rows `[abs_start, abs_end)`.
    pub fn expand_block(&mut self, abs_start: usize, abs_end: usize) {
        let sb_len = self.scrollback.len();
        let start = abs_start.min(sb_len);
        let end = abs_end.min(sb_len);
        self.scrollback.expand_rows(start, end);
    }

    /// Number of currently visible scrollback rows (excludes collapsed).
    pub fn visible_scrollback_len(&self) -> usize {
        self.scrollback.visible_len()
    }

    // ── Live cell edits via update_at ────────────────────────────────────────

    /// Mutate a single cell in **scrollback** in-place via `f`. O(log n).
    ///
    /// This is the `update_at`-based live edit API: use it to apply
    /// asynchronous decorations (link underlines, LSP diagnostics, semantic
    /// highlights) to rows that have already scrolled into history.
    ///
    /// `abs_row` is the absolute row index (scrollback-relative, 0 = oldest).
    /// Returns `true` if the row and column were found.
    pub fn update_scrollback_cell<F>(&mut self, abs_row: usize, col: usize, f: F) -> bool
    where
        F: FnOnce(&mut Cell),
    {
        let sb_len = self.scrollback.len();
        if abs_row >= sb_len {
            return false;
        }
        self.scrollback.update_row(abs_row, |row| {
            if let Some(cell) = row.cells.get_mut(col) {
                f(cell);
            }
        })
    }

    /// Mutate every cell in a column range of a **scrollback** row. O(log n).
    pub fn update_scrollback_span<F>(
        &mut self,
        abs_row: usize,
        col_start: usize,
        col_end: usize,
        f: F,
    ) -> bool
    where
        F: Fn(&mut Cell),
    {
        let sb_len = self.scrollback.len();
        if abs_row >= sb_len {
            return false;
        }
        self.scrollback.update_row(abs_row, |row| {
            let end = col_end.min(row.cells.len());
            for cell in &mut row.cells[col_start.min(end)..end] {
                f(cell);
            }
        })
    }

    // ── Resize with reflow ───────────────────────────────────────────────────

    pub fn resize(&mut self, new_rows: usize, new_cols: usize) {
        if new_cols != self.cols {
            self.resize_cols(new_cols);
        }
        if new_rows != self.rows {
            self.resize_rows(new_rows);
        }
    }

    /// Resize dimensions only, without reflowing content: rows are
    /// truncated/padded in place and any scrollback is dropped. Used for
    /// the alternate screen, whose owner (a TUI) redraws itself at the new
    /// size; reflowing its frames into scrollback would only corrupt them.
    pub fn resize_dims_only(&mut self, new_rows: usize, new_cols: usize) {
        if new_rows == 0 || new_cols == 0 {
            return;
        }
        for row in &mut self.screen {
            row.resize(new_cols, self.fill_style);
        }
        if new_rows > self.rows {
            for _ in 0..(new_rows - self.rows) {
                self.screen.push(Row::blank(new_cols));
            }
        } else {
            self.screen.truncate(new_rows);
        }
        self.rows = new_rows;
        self.cols = new_cols;
        self.cursor_row = self.cursor_row.min(new_rows - 1);
        self.cursor_col = self.cursor_col.min(new_cols - 1);
        if let Some((r, c)) = self.saved_cursor {
            self.saved_cursor = Some((r.min(new_rows - 1), c.min(new_cols - 1)));
        }
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.tab_stops.resize(new_cols);
        self.scrollback.clear();
    }

    fn resize_cols(&mut self, new_cols: usize) {
        if new_cols == 0 {
            return;
        }
        // ── 1. Gather all logical lines from scrollback + screen ──────────────
        // Cursor and saved cursor are remapped by logical-line offset (see
        // step 4) so they stay on the same logical line after rewrap, and
        // each logical line carries the `collapsed` flag of its first
        // physical row so folding survives the reflow.
        let sb_len = self.scrollback.len();
        let cursor_abs = sb_len + self.cursor_row;
        let saved_abs = self.saved_cursor.map(|(r, _)| sb_len + r);
        let mut sb_rows = self.scrollback.all_rows();
        let mut all_rows: Vec<Row> = sb_rows.drain(..).chain(self.screen.drain(..)).collect();

        // ── 2. Concatenate soft-wrapped rows into logical lines ───────────────
        struct LogicalLine {
            cells: Vec<Cell>,
            collapsed: bool,
        }
        let mut logical: Vec<LogicalLine> = Vec::new();
        let mut current: Vec<Cell> = Vec::new();
        let mut current_collapsed = false;
        let mut in_line = false;
        // (logical line index, cell offset within the line) for cursor/saved.
        let mut cursor_pos: Option<(usize, usize)> = None;
        let mut saved_pos: Option<(usize, usize)> = None;
        for (abs_row, row) in all_rows.drain(..).enumerate() {
            if !in_line {
                current_collapsed = row.collapsed;
                in_line = true;
            }
            if abs_row == cursor_abs {
                let extra = usize::from(self.pending_wrap);
                cursor_pos = Some((logical.len(), current.len() + self.cursor_col + extra));
            }
            if Some(abs_row) == saved_abs {
                let col = self.saved_cursor.map_or(0, |(_, c)| c);
                saved_pos = Some((logical.len(), current.len() + col));
            }
            let wrapped = row.wrapped;
            current.extend(row.cells.into_iter());
            if !wrapped {
                // Trim trailing blanks.
                while current.last().is_some_and(|c: &Cell| {
                    c.ch == ' '
                        && c.fg == Color::Default
                        && c.bg == Color::Default
                        && c.flags.is_empty()
                }) {
                    current.pop();
                }
                logical.push(LogicalLine {
                    cells: std::mem::take(&mut current),
                    collapsed: current_collapsed,
                });
                in_line = false;
            }
        }
        if in_line {
            logical.push(LogicalLine {
                cells: current,
                collapsed: current_collapsed,
            });
        }

        // ── 3. Re-wrap at new_cols ────────────────────────────────────────────
        let mut new_rows_vec: Vec<Row> = Vec::new();
        let mut line_start: Vec<usize> = Vec::with_capacity(logical.len());
        for line in &logical {
            line_start.push(new_rows_vec.len());
            if line.cells.is_empty() {
                new_rows_vec.push(Row {
                    cells: {
                        let mut cells = vec![Cell::default(); new_cols];
                        cells.truncate(new_cols);
                        cells
                    },
                    wrapped: false,
                    collapsed: line.collapsed,
                });
                continue;
            }
            let mut offset = 0;
            while offset < line.cells.len() {
                let end = (offset + new_cols).min(line.cells.len());
                let mut chunk: Vec<Cell> = line.cells[offset..end].to_vec();
                while chunk.len() < new_cols {
                    chunk.push(Cell::default());
                }
                let wrapped = end < line.cells.len();
                new_rows_vec.push(Row {
                    cells: chunk,
                    wrapped,
                    collapsed: line.collapsed,
                });
                offset = end;
            }
        }

        // ── 4. Split into scrollback + screen ─────────────────────────────────
        let screen_count = new_rows_vec.len().min(self.rows);
        let sb_count = new_rows_vec.len().saturating_sub(screen_count);

        let new_sb = new_rows_vec.drain(..sb_count);
        let max_sb = self.scrollback.max_rows;
        // Rebuild scrollback.
        let mut new_scrollback = Scrollback::new(max_sb);
        new_scrollback.replace_all(new_sb);
        // Carry over the eviction count.
        new_scrollback.evicted += self.scrollback.evicted;
        self.scrollback = new_scrollback;

        let mut new_screen: Vec<Row> = new_rows_vec;
        while new_screen.len() < self.rows {
            new_screen.push(Row::blank(new_cols));
        }
        new_screen.truncate(self.rows);

        self.screen = new_screen;
        self.cols = new_cols;

        // ── 5. Remap cursor / saved cursor through the reflow ─────────────────
        // `offset` is a cell index into the (trimmed) logical line: the cell
        // under the cursor, or one past the last cell when pending-wrap was
        // set. An offset landing exactly on a new row boundary means the
        // cursor sits past the last cell of the previous row (pending wrap).
        let remap = |pos: Option<(usize, usize)>| -> Option<(usize, usize, bool)> {
            let (line_idx, offset) = pos?;
            let line = logical.get(line_idx)?;
            let offset = offset.min(line.cells.len());
            let start = line_start[line_idx];
            let (row_in_line, col, pending) = if offset > 0 && offset % new_cols == 0 {
                (offset / new_cols - 1, new_cols - 1, true)
            } else {
                (offset / new_cols, offset % new_cols, false)
            };
            let abs = start + row_in_line;
            // A cursor whose line reflowed into scrollback clamps to the
            // top screen row, keeping its column within the line.
            let row = abs.saturating_sub(sb_count);
            Some((row, col, pending))
        };
        if let Some((row, col, pending)) = remap(cursor_pos) {
            self.cursor_row = row.min(self.rows - 1);
            self.cursor_col = col.min(new_cols - 1);
            self.pending_wrap = pending;
        } else {
            self.cursor_col = self.cursor_col.min(new_cols - 1);
        }
        if self.saved_cursor.is_some() {
            self.saved_cursor =
                remap(saved_pos).map(|(r, c, _)| (r.min(self.rows - 1), c.min(new_cols - 1)));
        }
        self.tab_stops.resize(new_cols);
    }

    fn resize_rows(&mut self, new_rows: usize) {
        if new_rows == 0 {
            return;
        }
        if new_rows > self.rows {
            let extra = new_rows - self.rows;
            // Pull from scrollback first, keeping their order above the
            // existing screen. Content shifts down by the pulled count, so
            // the cursor (and saved cursor) shift with it.
            let from_sb = self.scrollback.pop_last_n(extra);
            let pulled = from_sb.len();
            if pulled > 0 {
                let mut screen = from_sb;
                screen.extend(std::mem::take(&mut self.screen));
                self.screen = screen;
                self.cursor_row += pulled;
                if let Some((r, c)) = self.saved_cursor {
                    self.saved_cursor = Some((r + pulled, c));
                }
            }
            // Fill remaining with blanks.
            while self.screen.len() < new_rows {
                self.screen.push(Row::blank(self.cols));
            }
        } else {
            let remove = self.rows - new_rows;
            for _ in 0..remove {
                if self.screen.is_empty() {
                    break;
                }
                let row = self.screen.remove(0);
                self.scrollback.push(row);
            }
            self.cursor_row = self.cursor_row.saturating_sub(remove);
            if let Some((r, c)) = self.saved_cursor {
                self.saved_cursor = Some((r.saturating_sub(remove), c));
            }
        }
        self.rows = new_rows;
        self.cursor_row = self.cursor_row.min(new_rows - 1);
        if let Some((r, c)) = self.saved_cursor {
            self.saved_cursor = Some((r.min(new_rows - 1), c));
        }
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
    }

    // ── Accessors ─────────────────────────────────────────────────────────────

    pub fn total_lines(&self) -> usize {
        self.scrollback.len() + self.rows
    }

    pub fn cursor_abs_line(&self) -> usize {
        self.scrollback.len() + self.cursor_row
    }

    /// Return a row by absolute index (cloned from scrollback, referenced from screen).
    ///
    /// Returns `None` for out-of-range indices.
    pub fn line(&self, abs: usize) -> Option<Row> {
        let sb_len = self.scrollback.len();
        if abs < sb_len {
            self.scrollback.get_cloned(abs)
        } else {
            self.screen.get(abs - sb_len).cloned()
        }
    }

    /// All visible rows as `StyledLine`s.
    pub fn screen_styled_lines(&self) -> Vec<StyledLine> {
        self.screen.iter().map(Row::styled_line).collect()
    }

    /// Exclusive end row of visible screen content.
    ///
    /// Terminal UIs may render content below the cursor (for example Codex puts
    /// its footer and slash-command popup there). Callers that expose the live
    /// primary buffer must therefore not treat the cursor row as the screen's
    /// content boundary.
    pub fn screen_content_end(&self) -> usize {
        self.screen
            .iter()
            .rposition(|row| {
                row.cells.iter().any(|cell| {
                    cell.ch != ' '
                        || cell.fg != Color::Default
                        || cell.bg != Color::Default
                        || !cell.flags.is_empty()
                })
            })
            .map_or(0, |row| row + 1)
    }

    /// Visible rows for renderer adapters such as the browser/WASM bridge.
    /// The native renderer can continue using styled lines; web renderers need
    /// the individual cells so they can preserve colors and attributes.
    pub fn screen_rows(&self) -> &[Row] {
        &self.screen
    }

    /// A range of absolute lines as `StyledLine`s.
    pub fn styled_lines_in(&self, start: usize, end: usize) -> Vec<StyledLine> {
        (start..end)
            .filter_map(|i| self.line(i))
            .map(|r| r.styled_line())
            .collect()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_char_basic() {
        let mut g = Grid::new(3, 10, 0);
        g.put_char('a', Style::default());
        g.put_char('b', Style::default());
        assert_eq!(g.screen[0].cells[0].ch, 'a');
        assert_eq!(g.screen[0].cells[1].ch, 'b');
        assert_eq!(g.cursor_col, 2);
    }

    #[test]
    fn linefeed_pushes_to_scrollback() {
        let mut g = Grid::new(2, 5, 100);
        g.put_char('x', Style::default());
        g.linefeed();
        g.put_char('y', Style::default());
        g.linefeed(); // scrollback receives the evicted row
        assert_eq!(g.scrollback.len(), 1);
    }

    #[test]
    fn tab_stops_advance() {
        let mut g = Grid::new(2, 40, 0);
        g.cursor_col = 0;
        g.tab();
        assert_eq!(g.cursor_col, 8);
        g.tab();
        assert_eq!(g.cursor_col, 16);
    }

    #[test]
    fn wide_char_occupies_two_cols() {
        let mut g = Grid::new(3, 10, 0);
        g.put_char('中', Style::default());
        assert!(g.screen[0].cells[0].flags.contains(Flags::WIDE_CHAR));
        assert!(g.screen[0].cells[1].flags.contains(Flags::WIDE_CHAR_SPACER));
        assert_eq!(g.cursor_col, 2);
    }

    #[test]
    fn scrollback_seek_o_log_n() {
        let mut g = Grid::new(2, 5, 1000);
        for i in 0..100u8 {
            g.put_char(i as char, Style::default());
            g.linefeed();
            g.linefeed();
        }
        // Scroll enough to have meaningful history.
        let sb_len = g.scrollback.len();
        assert!(sb_len > 0, "expected non-empty scrollback");
        // Seek to middle row — should succeed.
        let mid = sb_len / 2;
        let row = g.scrollback.get_cloned(mid);
        assert!(row.is_some(), "expected row at index {mid}");
    }

    #[test]
    fn resize_wider_reflows() {
        let mut g = Grid::new(2, 5, 100);
        for ch in "hello world".chars() {
            g.put_char(ch, Style::default());
        }
        g.resize(2, 20);
        let combined: String = g
            .screen_styled_lines()
            .iter()
            .map(|l| l.plain_text())
            .collect::<Vec<_>>()
            .join("")
            .trim_end()
            .to_string();
        assert!(
            combined.contains("hello"),
            "reflow failed, got: {combined:?}"
        );
    }

    fn write(g: &mut Grid, text: &str) {
        for ch in text.chars() {
            g.put_char(ch, Style::default());
        }
    }

    /// Cursor remaps by logical-line offset: narrowing a wrapped line moves
    /// the cursor down onto the continuation row holding the same cell, and
    /// widening returns it to the original cell.
    #[test]
    fn resize_cols_remaps_cursor_by_logical_offset() {
        let mut g = Grid::new(4, 10, 100);
        write(&mut g, "0123456789ABCDE");
        g.linefeed();
        g.carriage_return();
        write(&mut g, "xy");
        assert_eq!((g.cursor_row, g.cursor_col), (2, 2));
        // Narrow 10 -> 5: line 0 takes 3 rows (the first reflows into
        // scrollback), "xy" lands on screen row 2 with the cursor on it.
        g.resize(4, 5);
        assert_eq!((g.cursor_row, g.cursor_col), (2, 2));
        assert_eq!(g.screen[2].plain_text(), "xy");
        // Widen back: cursor returns to (2, 2) on the same logical line.
        g.resize(4, 10);
        assert_eq!((g.cursor_row, g.cursor_col), (2, 2));
        assert_eq!(g.screen[2].plain_text(), "xy");
    }

    /// A pending-wrap cursor (logically one past the last cell) stays past
    /// the last cell of its logical line after narrowing: it lands on the
    /// new last column of the continuation row, still pending wrap.
    #[test]
    fn resize_cols_remaps_pending_wrap_cursor() {
        let mut g = Grid::new(3, 10, 100);
        write(&mut g, "0123456789");
        assert!(g.pending_wrap());
        assert_eq!((g.cursor_row, g.cursor_col), (0, 9));
        g.resize(3, 5);
        assert!(g.pending_wrap());
        // The line now takes 2 rows; the first reflowed into scrollback, so
        // its continuation row is screen row 0, still pending wrap at col 4.
        assert_eq!((g.cursor_row, g.cursor_col), (0, 4));
        // The next character wraps onto the following row.
        write(&mut g, "Z");
        assert_eq!(g.screen[1].cells[0].ch, 'Z');
    }

    /// A saved cursor is remapped the same way, so restore lands back on
    /// the saved cell after a width change.
    #[test]
    fn resize_cols_remaps_saved_cursor() {
        let mut g = Grid::new(4, 10, 100);
        write(&mut g, "0123456789ABCDE");
        g.move_to(1, 2); // 'C' on the wrapped continuation row
        g.save_cursor();
        g.move_to(0, 0);
        g.resize(4, 5);
        let (row, col) = g.saved_cursor().expect("saved cursor kept");
        // Offset 12 in the logical line: physical row 12/5 = 2, col 2; the
        // first physical row reflowed into scrollback, so the screen row
        // holding it is 1.
        assert_eq!((row, col), (1, 2));
        assert_eq!(g.screen[row].cells[col].ch, 'C');
        g.restore_cursor();
        assert_eq!((g.cursor_row, g.cursor_col), (1, 2));
    }

    /// `collapsed` flags survive a narrow -> widen round trip: rows folded
    /// before the resize are still folded (and visible count matches)
    /// afterwards, including a wrapped logical line folded as a group.
    #[test]
    fn resize_cols_preserves_collapsed_through_round_trip() {
        let mut g = Grid::new(3, 10, 100);
        // Push several logical lines into scrollback.
        for i in 0..6 {
            write(&mut g, &format!("L{i}"));
            g.linefeed();
            g.carriage_return();
            g.linefeed();
        }
        let sb_len = g.scrollback.len();
        assert!(sb_len >= 4, "need folded history, sb={sb_len}");
        g.collapse_block(0, 2);
        let visible_before = g.visible_scrollback_len();
        assert_eq!(visible_before, sb_len - 2);
        assert!(g.line(0).unwrap().collapsed);
        assert!(g.line(1).unwrap().collapsed);
        assert!(!g.line(2).unwrap().collapsed);

        g.resize(3, 5);
        assert!(g.line(0).unwrap().collapsed, "row 0 still collapsed");
        assert!(g.line(1).unwrap().collapsed, "row 1 still collapsed");
        assert!(!g.line(2).unwrap().collapsed);
        assert_eq!(g.visible_scrollback_len(), visible_before);

        g.resize(3, 10);
        assert!(g.line(0).unwrap().collapsed);
        assert!(g.line(1).unwrap().collapsed);
        assert!(!g.line(2).unwrap().collapsed);
        assert_eq!(g.visible_scrollback_len(), visible_before);
    }

    /// Dims-only resize (alternate screen): content is truncated/padded in
    /// place, no rows are reflowed into scrollback, and scrollback is
    /// dropped rather than grown.
    #[test]
    fn resize_dims_only_never_grows_scrollback() {
        let mut g = Grid::new(3, 10, 100);
        write(&mut g, "abcdefghij");
        g.linefeed();
        g.carriage_return();
        write(&mut g, "klm");
        g.linefeed();
        write(&mut g, "nop");
        g.linefeed(); // pushes row 0 into scrollback
        assert!(g.scrollback_len() > 0);
        let cursor = (g.cursor_row, g.cursor_col);
        g.resize_dims_only(2, 5);
        assert_eq!((g.rows, g.cols), (2, 5));
        assert_eq!(g.scrollback_len(), 0, "dims-only resize drops scrollback");
        assert_eq!(g.screen[0].plain_text(), "klm");
        assert_eq!(g.screen.len(), 2);
        assert!(g.cursor_row < 2 && g.cursor_col < 5);
        let _ = cursor;
        g.resize_dims_only(4, 12);
        assert_eq!((g.rows, g.cols), (4, 12));
        assert_eq!(g.screen[0].plain_text(), "klm");
        assert_eq!(g.screen[3].plain_text(), "");
    }
}
