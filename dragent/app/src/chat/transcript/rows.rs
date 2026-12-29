//! The transcript's rows. Every laid-out line is a row, except a reply, which
//! is a row for each of its Markdown blocks: a finished block is then drawn
//! once and measured once, however long the reply grows.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use dragent_viewer::terminal::render::markdown_stream::{Arriving, MarkdownStream, Piece};

use crate::chat::layout::Line;
use crate::chat::pacing::{Fade, Pacer};

/// What a row draws.
pub struct Row<'a, C> {
    pub line: &'a Line<C>,
    /// The line's key, then `#n` for a reply's later blocks.
    pub key: Rc<str>,
    /// Its place among all rows, and how many there are.
    pub index: usize,
    pub count: usize,
    /// For a reply: the block this row draws.
    pub part: Option<Part<'a>>,
}

/// One block of a reply.
pub struct Part<'a> {
    /// What has been revealed of the block. Draw [`Piece::source`].
    pub piece: Piece<'a>,
    /// The reply's first row and its last: where its margins and footer go.
    pub first: bool,
    pub last: bool,
    /// The block won't change again.
    pub settled: bool,
    /// Words fading in, as bytes of `piece.text`.
    pub fades: Vec<Fade>,
    /// A table or diagram starting here in `piece.text` that isn't whole:
    /// draw a placeholder from there.
    pub arriving: Option<Arriving>,
    /// Footnote numbers across the whole reply, for `render_reply_block`.
    pub notes: HashMap<String, usize>,
}

impl<C> Row<'_, C> {
    /// What the row shows of its text, to tell when a kept drawing is stale.
    pub(super) fn text_stamp(&self) -> Option<(usize, usize, bool, bool)> {
        let part = self.part.as_ref()?;
        Some((
            part.piece.text.len(),
            part.piece.definitions.len(),
            part.first,
            part.last,
        ))
    }

    /// What is drawn of the text, with what it needs.
    pub fn source(&self) -> Option<Cow<'_, str>> {
        self.part.as_ref().map(|part| part.piece.source())
    }
}

struct Reply {
    pacer: Pacer,
    stream: MarkdownStream,
    /// The line's place in `lines`.
    line: usize,
    streaming: bool,
    /// Length of the text once it is all shown and finished.
    done: Option<usize>,
    /// The keys of its rows so far. Naming every row of a long chat anew for
    /// each word that arrives is slow.
    keys: Vec<Rc<str>>,
}

impl Reply {
    fn advance(&mut self, now: Duration, text: &str) {
        if !self.streaming && self.done == Some(text.len()) {
            return;
        }
        let shown = if self.streaming {
            self.pacer.advance(now, text)
        } else if self.pacer.shown() == text.len() {
            text.len()
        } else {
            self.pacer.finish(now, text)
        };
        self.stream.sync(&text[..shown]);
        self.done = None;
        if !self.streaming {
            self.stream.finish();
            self.done = Some(text.len());
        }
    }

    fn parts(&self) -> usize {
        let open = usize::from(!self.stream.open().trim().is_empty());
        (self.stream.blocks() + open).max(1)
    }
}

#[derive(Clone)]
struct Entry {
    line: usize,
    part: usize,
    key: Rc<str>,
}

pub(super) struct RowSet<C> {
    lines: Vec<Line<C>>,
    entries: Vec<Entry>,
    replies: HashMap<String, Reply>,
    /// Changes of length or order, for the list: (old rows, new count).
    splices: Vec<(Range<usize>, usize)>,
    /// Counts additions at the end.
    newest: u64,
    end: (String, usize),
    reduce_motion: bool,
}

impl<C> Default for RowSet<C> {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            entries: Vec::new(),
            replies: HashMap::new(),
            splices: Vec::new(),
            newest: 0,
            end: (String::new(), 0),
            reduce_motion: false,
        }
    }
}

impl<C> RowSet<C> {
    /// Take new lines. `opening`: they were all there before anyone looked.
    pub fn set(&mut self, lines: Vec<Line<C>>, now: Duration, opening: bool) {
        let mut present = HashSet::new();
        for (index, line) in lines.iter().enumerate() {
            let Line::Reply {
                key,
                text,
                streaming,
                ..
            } = line
            else {
                continue;
            };
            present.insert(key.clone());
            let reduce = self.reduce_motion;
            let reply = self.replies.entry(key.clone()).or_insert_with(|| {
                let mut pacer = if *streaming {
                    Pacer::new()
                } else {
                    Pacer::settled(text)
                };
                pacer.set_reduce_motion(reduce);
                Reply {
                    pacer,
                    stream: MarkdownStream::new(),
                    line: index,
                    streaming: *streaming,
                    done: None,
                    keys: Vec::new(),
                }
            });
            reply.line = index;
            reply.streaming = *streaming;
            if opening {
                reply.pacer.catch_up(text);
            }
            reply.advance(now, text);
        }
        self.replies.retain(|key, _| present.contains(key));
        self.lines = lines;

        let mut entries = Vec::with_capacity(self.entries.len() + 4);
        for index in 0..self.lines.len() {
            self.entries_of(index, &mut entries);
        }
        let same = |(a, b): &(&Entry, &Entry)| Rc::ptr_eq(&a.key, &b.key) || a.key == b.key;
        let head = self.entries.iter().zip(&entries).take_while(same).count();
        let tail = self.entries[head..]
            .iter()
            .rev()
            .zip(entries[head..].iter().rev())
            .take_while(same)
            .count();
        let (old, new) = (self.entries.len(), entries.len());
        if head < old || head < new {
            self.splices.push((head..old - tail, new - tail - head));
        }
        self.entries = entries;
        self.note_end();
    }

    /// Reveal more of the replies still being paced. True if a row changed.
    pub fn advance(&mut self, now: Duration) -> bool {
        let mut changed = Vec::new();
        for (key, reply) in &mut self.replies {
            let Some(Line::Reply { text, .. }) = self.lines.get(reply.line) else {
                continue;
            };
            if reply.streaming && reply.pacer.moving(now) {
                let before = reply.pacer.shown();
                reply.advance(now, text);
                if reply.pacer.shown() != before {
                    changed.push(key.clone());
                }
            }
        }
        for key in &changed {
            self.replace(self.replies[key].line);
        }
        if !changed.is_empty() {
            self.note_end();
        }
        !changed.is_empty()
    }

    /// Whether another frame would reveal or fade something.
    pub fn moving(&self, now: Duration) -> bool {
        self.replies.values().any(|reply| reply.pacer.moving(now))
    }

    /// Show everything at once, without fading.
    pub fn catch_up(&mut self, now: Duration) {
        for reply in self.replies.values_mut() {
            if let Some(Line::Reply { text, .. }) = self.lines.get(reply.line) {
                reply.pacer.catch_up(text);
                reply.advance(now, text);
            }
        }
        let streaming: Vec<usize> = self
            .replies
            .values()
            .filter(|r| r.streaming)
            .map(|r| r.line)
            .collect();
        for line in streaming {
            self.replace(line);
        }
        self.note_end();
    }

    pub fn set_reduce_motion(&mut self, reduce: bool) {
        self.reduce_motion = reduce;
        for reply in self.replies.values_mut() {
            reply.pacer.set_reduce_motion(reduce);
        }
    }

    pub fn take_splices(&mut self) -> Vec<(Range<usize>, usize)> {
        std::mem::take(&mut self.splices)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Bytes of replies read so far.
    #[cfg(test)]
    pub fn scanned(&self) -> u64 {
        self.replies
            .values()
            .map(|reply| reply.stream.scanned())
            .sum()
    }

    pub fn key(&self, index: usize) -> Rc<str> {
        self.entries[index].key.clone()
    }

    pub fn index_of(&self, key: &str) -> Option<usize> {
        // From the end: that is where the view nearly always is.
        self.entries.iter().rposition(|entry| &*entry.key == key)
    }

    pub fn holds_place(&self, index: usize) -> bool {
        !matches!(self.lines[self.entries[index].line], Line::Clock { .. })
    }

    pub fn newest(&self) -> u64 {
        self.newest
    }

    /// The row holding the toggled step or group `key`, as the chat lines name them.
    pub fn row_for_toggle(&self, key: &str) -> Option<Rc<str>> {
        if let Some(line) = key.strip_prefix("chat-run:") {
            return self.index_of(line).map(|at| self.key(at));
        }
        let step = key.strip_prefix("chat-step:");
        self.entries
            .iter()
            .rev()
            .find(|entry| match (&self.lines[entry.line], step) {
                (Line::Step { step: own, .. }, Some(id)) => own.id == id,
                (Line::Run { steps, .. }, Some(id)) => steps.iter().any(|s| s.id == id),
                _ => &*entry.key == key,
            })
            .map(|entry| entry.key.clone())
    }

    /// The rows of line `key` with the Markdown each shows.
    pub fn of_line(&self, key: &str) -> Vec<(Rc<str>, String)> {
        let Some(first) = self.index_of(key) else {
            return Vec::new();
        };
        let line = self.entries[first].line;
        let Line::Reply { .. } = &self.lines[line] else {
            return Vec::new();
        };
        let reply = self.replies.get(key);
        self.entries[first..]
            .iter()
            .take_while(|entry| entry.line == line)
            .map(|entry| {
                let text = reply.map_or("", |reply| part_text(reply, entry.part));
                (entry.key.clone(), text.to_string())
            })
            .collect()
    }

    /// The line of row `key`, and the message of yours at or above it.
    pub fn yours_before(&self, key: &str) -> Option<&str> {
        let line = self.entries[self.index_of(key)?].line;
        self.lines[..=line].iter().rev().find_map(|line| match line {
            Line::You { key, .. } => Some(key.as_str()),
            _ => None,
        })
    }

    pub fn row(&self, index: usize, now: Duration) -> Row<'_, C> {
        let entry = &self.entries[index];
        let line = &self.lines[entry.line];
        let part = match line {
            Line::Reply { key, .. } => self
                .replies
                .get(key)
                .map(|reply| part(reply, entry.part, now)),
            _ => None,
        };
        Row {
            line,
            key: entry.key.clone(),
            index,
            count: self.entries.len(),
            part,
        }
    }

    fn entries_of(&mut self, index: usize, into: &mut Vec<Entry>) {
        let line = &self.lines[index];
        let reply = match line {
            Line::Reply { key, .. } => self.replies.get_mut(key),
            _ => None,
        };
        let Some(reply) = reply else {
            into.push(Entry { line: index, part: 0, key: line.key().into() });
            return;
        };
        let parts = reply.parts();
        while reply.keys.len() < parts {
            reply.keys.push(match reply.keys.len() {
                0 => line.key().into(),
                n => format!("{}#{n}", line.key()).into(),
            });
        }
        let keys = reply.keys[..parts].iter().enumerate();
        into.extend(keys.map(|(part, key)| Entry { line: index, part, key: key.clone() }));
    }

    /// Redo the rows of one line after its reply grew.
    fn replace(&mut self, line: usize) {
        let Some(start) = self
            .entries
            .iter()
            .rposition(|e| e.line == line && e.part == 0)
        else {
            return;
        };
        let end = start
            + self.entries[start..]
                .iter()
                .take_while(|e| e.line == line)
                .count();
        let mut new = Vec::new();
        self.entries_of(line, &mut new);
        if new.len() != end - start {
            self.splices.push((start..end, new.len()));
            self.entries.splice(start..end, new);
        }
    }

    fn note_end(&mut self) {
        let last = (0..self.entries.len()).rev().find(|&i| self.holds_place(i));
        let end = last.map_or_else(Default::default, |i| {
            let line = &self.lines[self.entries[i].line];
            let shown = match line {
                Line::Reply { key, .. } => self.replies.get(key).map_or(0, |r| r.pacer.shown()),
                _ => 0,
            };
            (line.key().to_string(), shown)
        });
        if end != self.end {
            self.end = end;
            self.newest += 1;
        }
    }
}

/// What has been revealed of block `index`.
fn part_text(reply: &Reply, index: usize) -> &str {
    if index < reply.stream.blocks() {
        reply.stream.block(index).text
    } else {
        reply.stream.open()
    }
}

fn part(reply: &Reply, index: usize, now: Duration) -> Part<'_> {
    let stream = &reply.stream;
    let (piece, start) = if index < stream.blocks() {
        (stream.block(index), stream.block_range(index).start)
    } else {
        let open = stream.open();
        (
            Piece {
                text: open,
                definitions: "",
            },
            stream.text().len() - open.len(),
        )
    };
    let end = start + piece.text.len();
    let fades = reply
        .pacer
        .fades(now)
        .filter(|fade| fade.range.start < end && fade.range.end > start)
        .map(|fade| Fade {
            range: fade.range.start.saturating_sub(start)..fade.range.end.min(end) - start,
            opacity: fade.opacity,
        })
        .collect();
    let arriving = stream
        .arriving()
        .filter(|a| a.at >= start && a.at < end)
        .map(|a| Arriving {
            at: a.at - start,
            ..a
        });
    Part {
        piece,
        first: index == 0,
        last: index + 1 == reply.parts(),
        settled: index < stream.finished(),
        fades,
        arriving,
        notes: stream.note_numbers(),
    }
}
