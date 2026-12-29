//! What an editor needs to know about every line without laying any of them
//! out: which lines differ between two versions of a text, and how wide each
//! line is. Both follow an edit instead of reading the file again.

use crate::TextStore;

/// Columns a tab counts for when lines are compared by width.
const TAB_CELLS: u32 = 4;
/// How many of the widest lines are named: characters are counted, not
/// measured, so the widest by count may be a hair narrower than the next.
const WIDEST_KEPT: usize = 8;

/// The lines from `first` on that one version has in place of another's.
/// Every line before them is the same; so is every line after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub old_lines: usize,
    pub new_lines: usize,
}

impl TextStore {
    /// Whether both are the very same version, without comparing any text.
    pub fn is_same_version(&self, other: &TextStore) -> bool {
        self.rope().is_instance(other.rope())
    }

    /// The lines that differ from an `old` version, `None` when none do.
    /// Pieces the two versions share are skipped unread.
    pub fn lines_changed_since(&self, old: &TextStore) -> Option<LineChange> {
        let (new, old) = (self.rope(), old.rope());
        if new.is_instance(old) {
            return None;
        }
        let shorter = new.len_bytes().min(old.len_bytes());
        let before = same_bytes(new.chunks(), old.chunks(), first_difference);
        if before == shorter && new.len_bytes() == old.len_bytes() {
            return None;
        }
        fn from_end(rope: &ropey::Rope) -> ropey::iter::Chunks<'_> {
            rope.chunks_at_byte(rope.len_bytes()).0.reversed()
        }
        let after = same_bytes(from_end(new), from_end(old), last_difference).min(shorter - before);
        let first = new.byte_to_line(before);
        Some(LineChange {
            first,
            old_lines: old.byte_to_line(old.len_bytes() - after) + 1 - first,
            new_lines: new.byte_to_line(new.len_bytes() - after) + 1 - first,
        })
    }
}

/// Bytes two runs of pieces have in common before they first differ.
/// `compare` drops what matches from both, and says how many bytes did and
/// whether there may be more.
fn same_bytes<'a>(
    mut left: impl Iterator<Item = &'a str>,
    mut right: impl Iterator<Item = &'a str>,
    compare: fn(&mut &[u8], &mut &[u8]) -> (usize, bool),
) -> usize {
    let (mut a, mut b): (&[u8], &[u8]) = (&[], &[]);
    let mut same = 0;
    loop {
        while a.is_empty() {
            match left.next() {
                Some(piece) => a = piece.as_bytes(),
                None => return same,
            }
        }
        while b.is_empty() {
            match right.next() {
                Some(piece) => b = piece.as_bytes(),
                None => return same,
            }
        }
        let (matched, more) = compare(&mut a, &mut b);
        same += matched;
        if !more {
            return same;
        }
    }
}

fn alike(a: &[u8], b: &[u8]) -> bool {
    std::ptr::eq(a.as_ptr(), b.as_ptr()) || a == b
}

fn first_difference(a: &mut &[u8], b: &mut &[u8]) -> (usize, bool) {
    let len = a.len().min(b.len());
    let (x, y) = (&a[..len], &b[..len]);
    if alike(x, y) {
        *a = &a[len..];
        *b = &b[len..];
        return (len, true);
    }
    (x.iter().zip(y).take_while(|(x, y)| x == y).count(), false)
}

fn last_difference(a: &mut &[u8], b: &mut &[u8]) -> (usize, bool) {
    let len = a.len().min(b.len());
    let (x, y) = (&a[a.len() - len..], &b[b.len() - len..]);
    if alike(x, y) {
        *a = &a[..a.len() - len];
        *b = &b[..b.len() - len];
        return (len, true);
    }
    let same = x.iter().rev().zip(y.iter().rev());
    (same.take_while(|(x, y)| x == y).count(), false)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LineWidth {
    chars: u32,
    /// Columns taken, with blanks at the end counted twice: a laid out line
    /// reports them in its width and once more on their own.
    cells: u32,
    /// Columns of blanks the line ends in.
    trailing: u32,
}

impl LineWidth {
    fn add(&mut self, character: char) {
        let cells = match character {
            '\t' => TAB_CELLS,
            // Chinese, Japanese, Korean and emoji draw about twice as wide.
            '\u{1100}'.. => 2,
            _ => 1,
        };
        self.chars += 1;
        if character.is_whitespace() {
            self.trailing += cells;
            self.cells += 2 * cells;
        } else {
            self.cells += cells;
            self.cells -= self.trailing;
            self.trailing = 0;
        }
    }
}

/// How wide every line of a document is, counted in characters.
#[derive(Clone, Debug, Default)]
pub struct LineWidths {
    lines: Vec<LineWidth>,
    longest_chars: usize,
    widest: Vec<usize>,
}

impl LineWidths {
    pub fn new(text: &TextStore) -> Self {
        let mut widths = Self {
            lines: measure(text, 0, text.line_count()),
            ..Self::default()
        };
        widths.rank();
        widths
    }

    /// Take over a new version whose lines differ from the last by `change`.
    pub fn follow(&mut self, text: &TextStore, change: LineChange) {
        self.lines.splice(
            change.first..change.first + change.old_lines,
            measure(text, change.first, change.new_lines),
        );
        self.rank();
    }

    /// Characters in the longest line.
    pub fn longest_chars(&self) -> usize {
        self.longest_chars
    }

    /// The few lines that may be the widest once drawn, widest first.
    pub fn widest(&self) -> &[usize] {
        &self.widest
    }

    fn rank(&mut self) {
        self.widest.clear();
        let mut longest = 0;
        for (line, width) in self.lines.iter().enumerate() {
            longest = longest.max(width.chars);
            let narrowest = self.widest.last().map_or(0, |last| self.lines[*last].cells);
            if self.widest.len() < WIDEST_KEPT || width.cells > narrowest {
                let place = self
                    .widest
                    .partition_point(|kept| self.lines[*kept].cells >= width.cells);
                self.widest.insert(place, line);
                self.widest.truncate(WIDEST_KEPT);
            }
        }
        self.longest_chars = longest as usize;
    }
}

fn measure(text: &TextStore, first: usize, count: usize) -> Vec<LineWidth> {
    let start = text.line_start(first);
    let end = text.line_start(first + count);
    let mut widths = Vec::with_capacity(count);
    let mut width = LineWidth::default();
    for piece in text.rope().slice(start..end).chunks() {
        for character in piece.chars() {
            if character == '\n' {
                widths.push(std::mem::take(&mut width));
            } else {
                width.add(character);
            }
        }
    }
    // Only the document's last line has no `\n` to close it.
    if widths.len() < count {
        widths.push(width);
    }
    widths
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
