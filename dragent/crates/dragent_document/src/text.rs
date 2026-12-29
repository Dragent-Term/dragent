//! The text of an open document, kept in small shared pieces.
//!
//! A keystroke in a big file changes one piece instead of moving the whole
//! file, a copy for undo shares every piece that did not change, and turning
//! a character position into a byte or a line walks a short tree instead of
//! the file. Lines end at `\n` only: a `\r` before it belongs to the line.
//!
//! Older code still reads a document as one `&str`. [`TextStore`] derefs to that,
//! by joining the pieces once per version and keeping the result for whoever
//! asks next. That costs as much as the file is long, so nothing that runs on
//! a key press may do it: [`TextStore::is_joined`] lets tests hold that line.

use crate::{DocumentCapabilities, LANGUAGE_SERVER_MAX_LINE_CHARS};
use ropey::Rope;
use std::borrow::Cow;
use std::ops::{Deref, Range};
use std::sync::{Arc, OnceLock};

/// Lines at least this long make a file an extreme one.
pub(crate) const EXTREME_LINE_CHARS: usize = 100_000;

#[derive(Clone, Default)]
pub struct TextStore {
    rope: Rope,
    /// The same version as one string, made when first asked for and shared
    /// by every clone of this version.
    joined: Arc<OnceLock<Arc<str>>>,
    /// Never shorter than the longest line, and always on the same side of
    /// the two limits that matter. Exact right after loading.
    longest_line: usize,
}

/// Which of the long-line limits a line has passed.
fn length_class(chars: usize) -> u8 {
    u8::from(chars > LANGUAGE_SERVER_MAX_LINE_CHARS) + u8::from(chars >= EXTREME_LINE_CHARS)
}

impl TextStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A document whose text is already one shared string: nothing is copied
    /// again when that string is asked for.
    pub fn from_shared(text: Arc<str>) -> Self {
        let longest_line = longest_line(&text);
        let rope = Rope::from_str(&text);
        Self {
            rope,
            joined: Arc::new(OnceLock::from(text)),
            longest_line,
        }
    }

    pub(crate) fn rope(&self) -> &Rope {
        &self.rope
    }

    /// Bytes.
    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Lines, counting the one after a final `\n`. An empty text has one.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Byte where a character starts; the end for a position past it.
    pub fn byte_of_char(&self, char_index: usize) -> usize {
        self.rope.char_to_byte(char_index.min(self.len_chars()))
    }

    /// Character containing a byte; the end for a position past it.
    pub fn char_of_byte(&self, byte_index: usize) -> usize {
        self.rope.byte_to_char(byte_index.min(self.len()))
    }

    /// Line, from 0, that a character position is on.
    pub fn line_of_char(&self, char_index: usize) -> usize {
        self.rope.char_to_line(char_index.min(self.len_chars()))
    }

    /// First character of a line; the end for a line past the last.
    pub fn line_start(&self, line: usize) -> usize {
        self.rope.line_to_char(line.min(self.line_count()))
    }

    /// Characters of a line, without its `\n`.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.line_start(line);
        let end = if line + 1 < self.line_count() {
            self.line_start(line + 1) - 1
        } else {
            self.len_chars()
        };
        start..end
    }

    /// Characters of the line a position is on, without its `\n`.
    pub fn line_range_at(&self, char_index: usize) -> Range<usize> {
        self.line_range(self.line_of_char(char_index))
    }

    /// A line's text, without its `\n`.
    pub fn line(&self, line: usize) -> Cow<'_, str> {
        self.slice(self.line_range(line))
    }

    pub fn char_at(&self, char_index: usize) -> Option<char> {
        self.rope.get_char(char_index)
    }

    /// The text between two character positions, clipped to the document.
    pub fn slice(&self, chars: Range<usize>) -> Cow<'_, str> {
        self.rope.slice(self.clip(chars)).into()
    }

    /// The bytes from a position to the end of the piece holding it; empty at
    /// the end of the document.
    pub fn piece_at(&self, byte_index: usize) -> &[u8] {
        if byte_index >= self.len() {
            return &[];
        }
        let (piece, start, _, _) = self.rope.chunk_at_byte(byte_index);
        &piece.as_bytes()[byte_index - start..]
    }

    /// Characters from a position to the end.
    pub fn chars_from(&self, char_index: usize) -> impl Iterator<Item = char> + '_ {
        self.rope.chars_at(char_index.min(self.len_chars()))
    }

    /// Characters before a position, nearest first.
    pub fn chars_before(&self, char_index: usize) -> impl Iterator<Item = char> + '_ {
        self.rope
            .chars_at(char_index.min(self.len_chars()))
            .reversed()
    }

    /// Put `text` in place of the characters in `chars`.
    pub fn replace_chars(&mut self, chars: Range<usize>, text: &str) {
        let chars = self.clip(chars);
        if chars.is_empty() && text.is_empty() {
            return;
        }
        let first = self.rope.char_to_line(chars.start);
        let last = self.rope.char_to_line(chars.end);
        let before = self.longest_between(first, last);
        self.rope.remove(chars.clone());
        self.rope.insert(chars.start, text);
        let added_lines = text.bytes().filter(|byte| *byte == b'\n').count();
        let after = self.longest_between(first, first + added_lines);
        self.joined = Arc::default();

        if after >= self.longest_line {
            self.longest_line = after;
        } else {
            // Only when a line past a limit came back under it can the limit
            // stop applying to the document; look at every line then.
            let class = length_class(self.longest_line);
            if length_class(before) == class && length_class(after) < class {
                self.longest_line = self.longest_between(0, self.line_count() - 1);
            }
        }
    }

    pub fn insert(&mut self, char_index: usize, text: &str) {
        self.replace_chars(char_index..char_index, text);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// This version for the undo history: it shares its pieces with the
    /// document and does not keep a joined copy alive.
    pub fn snapshot(&self) -> Self {
        Self {
            rope: self.rope.clone(),
            joined: Arc::default(),
            longest_line: self.longest_line,
        }
    }

    /// The whole text as one shared string, joined at most once per version.
    pub fn joined(&self) -> &Arc<str> {
        self.joined.get_or_init(|| {
            let mut text = String::with_capacity(self.len());
            for chunk in self.rope.chunks() {
                text.push_str(chunk);
            }
            Arc::from(text)
        })
    }

    /// Whether this version was already joined into one string.
    pub fn is_joined(&self) -> bool {
        self.joined.get().is_some()
    }

    pub fn as_str(&self) -> &str {
        self
    }

    pub fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities::for_size(self.len(), self.line_count(), self.longest_line)
    }

    fn clip(&self, chars: Range<usize>) -> Range<usize> {
        let end = chars.end.min(self.len_chars());
        chars.start.min(end)..end
    }

    fn longest_between(&self, first: usize, last: usize) -> usize {
        let mut start = self.line_start(first);
        let mut longest = 0;
        for line in first..=last {
            let next = self.line_start(line + 1);
            let ends = usize::from(line + 1 < self.line_count());
            longest = longest.max(next - start - ends);
            start = next;
        }
        longest
    }
}

pub(crate) fn longest_line(text: &str) -> usize {
    text.split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
}

impl Deref for TextStore {
    type Target = str;

    fn deref(&self) -> &str {
        self.joined()
    }
}

impl From<&str> for TextStore {
    fn from(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            joined: Arc::default(),
            longest_line: longest_line(text),
        }
    }
}

impl From<String> for TextStore {
    fn from(text: String) -> Self {
        Self::from(text.as_str())
    }
}

impl From<&String> for TextStore {
    fn from(text: &String) -> Self {
        Self::from(text.as_str())
    }
}

impl FromIterator<char> for TextStore {
    fn from_iter<I: IntoIterator<Item = char>>(chars: I) -> Self {
        Self::from(chars.into_iter().collect::<String>())
    }
}

impl PartialEq for TextStore {
    fn eq(&self, other: &Self) -> bool {
        self.rope.is_instance(&other.rope) || self.rope == other.rope
    }
}

impl Eq for TextStore {}

impl PartialEq<str> for TextStore {
    fn eq(&self, other: &str) -> bool {
        self.rope == *other
    }
}

impl PartialEq<&str> for TextStore {
    fn eq(&self, other: &&str) -> bool {
        self.rope == **other
    }
}

impl PartialEq<String> for TextStore {
    fn eq(&self, other: &String) -> bool {
        self.rope == *other.as_str()
    }
}

impl PartialEq<TextStore> for String {
    fn eq(&self, other: &TextStore) -> bool {
        other == self
    }
}

impl std::fmt::Debug for TextStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.rope.to_string(), f)
    }
}

impl std::fmt::Display for TextStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.rope.chunks().try_for_each(|chunk| f.write_str(chunk))
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
