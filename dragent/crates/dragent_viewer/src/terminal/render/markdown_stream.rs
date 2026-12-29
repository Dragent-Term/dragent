//! Splits a reply that is still arriving into blocks that are finished and a
//! tail that may still change, so a finished block is drawn once.
//!
//! The text is read a line at a time as it arrives, and a block is closed only
//! where nothing later can reach back into it: at a blank line followed by
//! text that cannot continue it, or right after a top-level code fence closes.
//! A block that uses a link or footnote label nothing has defined yet is
//! closed but not finished. When unsure, text stays in the tail.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

/// One block of a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    /// The block's own text. All pieces in order are exactly the reply.
    pub text: &'a str,
    /// Definitions elsewhere in the reply that `text` needs.
    pub definitions: &'a str,
}

impl<'a> Piece<'a> {
    /// What to draw: the block, with the definitions it needs.
    pub fn source(&self) -> Cow<'a, str> {
        if self.definitions.is_empty() {
            return Cow::Borrowed(self.text);
        }
        // Before the block, so that code left open can't swallow them; after
        // it when its first line is indented and would join a footnote.
        if self
            .text
            .trim_start_matches(['\r', '\n'])
            .starts_with([' ', '\t'])
        {
            Cow::Owned(format!("{}\n\n{}", self.text, self.definitions))
        } else {
            Cow::Owned(format!("{}\n{}", self.definitions, self.text))
        }
    }
}

/// Something at the end of the reply that only reads right once whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visual {
    Table,
    Diagram,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arriving {
    /// Where it starts, as a byte offset in the reply.
    pub at: usize,
    pub kind: Visual,
}

#[derive(Debug)]
struct Block {
    range: Range<usize>,
    /// Labels used here and defined outside this block, if at all.
    labels: Vec<String>,
    definitions: String,
}

#[derive(Clone, Copy, Debug)]
struct Fence {
    mark: u8,
    length: usize,
    /// Lines indented less than this have left the list item holding it.
    container: usize,
    /// Indentation of the opening line, after any list or quote markers.
    indent: usize,
    quote: bool,
    /// Not inside a list or a quote: nothing can follow it in the same block.
    top: bool,
    diagram: bool,
    start: usize,
}

/// What is known about the block still being read.
#[derive(Debug, Default)]
struct Open {
    start: usize,
    has_text: bool,
    after_blank: bool,
    fence: Option<Fence>,
    /// Closing text of HTML that blank lines don't end.
    until: Option<&'static str>,
    /// Inside display maths: its closing line. Lines are still read as
    /// Markdown, which is what they are to anything that doesn't draw maths.
    maths: Option<&'static str>,
    /// HTML containers opened and not yet closed.
    html: usize,
    /// In HTML that runs to the next blank line and is not read as Markdown.
    raw: bool,
    insight: bool,
    /// Column where the first list item's text starts.
    list: Option<usize>,
    quote: bool,
    /// Where a table starts, and whether its divider row has arrived.
    table: Option<(usize, bool)>,
    /// Lines that are not code, where labels and definitions can be.
    prose: Vec<Line>,
}

#[derive(Debug)]
struct Line {
    range: Range<usize>,
    /// Part of an HTML block: not read as Markdown.
    html: bool,
}

#[derive(Debug, Default)]
pub struct MarkdownStream {
    text: String,
    /// Start of the first line not yet read.
    line_start: usize,
    /// No newline lies between `line_start` and here.
    searched: usize,
    open: Open,
    blocks: Vec<Block>,
    finished: usize,
    definitions: HashMap<String, Range<usize>>,
    /// Footnotes in the order they are first used or defined.
    notes: Vec<String>,
    ended: bool,
    scanned: u64,
}

impl MarkdownStream {
    pub fn new() -> Self {
        Self::default()
    }

    /// The whole reply so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Add what has arrived.
    pub fn push(&mut self, added: &str) {
        if added.is_empty() {
            return;
        }
        if self.ended {
            // More text after the end: the last block may not be whole.
            let mut full = std::mem::take(&mut self.text);
            full.push_str(added);
            self.reset();
            self.push(&full);
            return;
        }
        self.text.push_str(added);
        while let Some(found) = self.text[self.searched..].find('\n') {
            let end = self.searched + found + 1;
            self.read_line(self.line_start..end);
            self.line_start = end;
            self.searched = end;
        }
        self.searched = self.text.len();
    }

    /// Catch up with `full`, which normally only adds to what is here; anything
    /// else starts over.
    pub fn sync(&mut self, full: &str) {
        if full.as_bytes().starts_with(self.text.as_bytes()) {
            self.push(&full[self.text.len()..]);
        } else {
            self.reset();
            self.push(full);
        }
    }

    /// The reply is complete: everything left becomes finished.
    pub fn finish(&mut self) {
        if self.ended {
            return;
        }
        if self.line_start < self.text.len() {
            self.read_line(self.line_start..self.text.len());
            self.line_start = self.text.len();
        }
        if self.open.start < self.text.len() {
            self.close(self.text.len());
        }
        while self.finished < self.blocks.len() {
            self.seal(self.finished);
        }
        self.ended = true;
    }

    /// How many leading blocks can never change.
    pub fn finished(&self) -> usize {
        self.finished
    }

    /// Blocks that are closed. Those from [`Self::finished`] on wait for a
    /// definition and change only if one arrives.
    pub fn blocks(&self) -> usize {
        self.blocks.len()
    }

    pub fn block(&self, index: usize) -> Piece<'_> {
        let block = &self.blocks[index];
        Piece {
            text: &self.text[block.range.clone()],
            definitions: &block.definitions,
        }
    }

    pub fn block_range(&self, index: usize) -> Range<usize> {
        self.blocks[index].range.clone()
    }

    /// What follows the last closed block: still being written.
    pub fn open(&self) -> &str {
        &self.text[self.open.start..]
    }

    /// Everything after the last finished block.
    pub fn tail(&self) -> &str {
        let start = match self.finished {
            0 => 0,
            n => self.blocks[n - 1].range.end,
        };
        &self.text[start..]
    }

    /// The table or diagram at the end that is not whole yet.
    pub fn arriving(&self) -> Option<Arriving> {
        if self.ended {
            return None;
        }
        if let Some(fence) = self.open.fence.filter(|f| f.diagram) {
            return Some(Arriving {
                at: fence.start,
                kind: Visual::Diagram,
            });
        }
        let table = |at| {
            Some(Arriving {
                at,
                kind: Visual::Table,
            })
        };
        if let Some((at, _)) = self.open.table {
            return table(at);
        }
        let starts_block = !self.open.has_text || self.open.after_blank;
        let partial = &self.text[self.line_start..];
        if self.open.fence.is_none() && starts_block && partial.starts_with('|') {
            return table(self.line_start);
        }
        None
    }

    /// Each defined footnote's number in the whole reply, by [`note_name`].
    /// A finished block's numbers never change.
    pub fn note_numbers(&self) -> HashMap<String, usize> {
        self.notes
            .iter()
            .filter(|note| self.definitions.contains_key(*note))
            .enumerate()
            .map(|(index, note)| (note[1..].to_string(), index + 1))
            .collect()
    }

    /// Bytes read so far, to show that work follows what was added.
    pub fn scanned(&self) -> u64 {
        self.scanned
    }

    fn reset(&mut self) {
        let scanned = self.scanned;
        *self = Self {
            scanned,
            ..Self::default()
        };
    }

    fn read_line(&mut self, range: Range<usize>) {
        self.scanned += range.len() as u64;
        let start = range.start;
        let text = std::mem::take(&mut self.text);
        let line = text[range.clone()].trim_end_matches(['\n', '\r']);
        let cut = self.take_line(line, range.clone(), &text);
        self.text = text;
        match cut {
            Cut::Before => {
                self.close(start);
                // The line belongs to the new block: read it again there.
                self.scanned -= range.len() as u64;
                self.read_line(range);
            }
            Cut::After => self.close(range.end),
            Cut::None => {}
        }
    }

    fn take_line(&mut self, line: &str, range: Range<usize>, text: &str) -> Cut {
        let open = &mut self.open;
        let blank = line.trim().is_empty();
        let indent = line.len() - line.trim_start().len();

        if let Some(fence) = open.fence {
            let left_container = (!blank && indent < fence.container)
                || (fence.quote && !line.trim_start().starts_with('>'));
            if !left_container {
                let body = if fence.quote {
                    strip_quote(line).0
                } else {
                    line
                };
                if fence.closed_by(body) {
                    open.fence = None;
                    open.after_blank = false;
                    if fence.top && open.html == 0 && !open.insight && open.maths.is_none() {
                        return Cut::After;
                    }
                }
                return Cut::None;
            }
            open.fence = None;
        }

        if let Some(until) = open.until {
            if contains_ignoring_case(line, until) {
                open.until = None;
            }
            open.prose.push(Line { range, html: true });
            return Cut::None;
        }

        if blank {
            open.raw = false;
            open.after_blank = true;
            open.table = None;
            open.prose.push(Line { range, html: false });
            return Cut::None;
        }

        if open.after_blank && open.has_text && open.can_end_before(line, indent) {
            return Cut::Before;
        }
        let starts_block = !open.has_text || open.after_blank;
        if indent == 0
            && strip_list_markers(line).1.is_none()
            && (open.after_blank || ends_list(line))
        {
            open.list = None;
        }
        open.after_blank = false;
        open.has_text = true;

        if open.raw {
            if line.trim_start().starts_with('<') || open.html > 0 {
                open.read_html(line.trim());
                // Only the blank line ends this.
                open.until = None;
            }
            open.prose.push(Line { range, html: true });
            return Cut::None;
        }

        let (quoted, quote_depth) = strip_quote(line);
        if quote_depth > 0 {
            open.quote = true;
        }
        let (body, column) = strip_list_markers(quoted);
        if let Some(column) = column {
            open.list.get_or_insert(column);
        }

        if let Some((mark, length, info)) = fence_opener(body) {
            let body_indent = quoted.len() - quoted.trim_start().len();
            let in_list = column.is_some() || (open.list.is_some() && body_indent > 0);
            let container = match (column, open.list) {
                (Some(column), _) => column,
                (None, Some(list)) if body_indent > 0 => list.min(body_indent),
                _ => 0,
            };
            let lang = info.split_whitespace().next().unwrap_or("");
            open.fence = Some(Fence {
                mark,
                length,
                container: if quote_depth > 0 { 0 } else { container },
                indent: column.unwrap_or(body_indent),
                quote: quote_depth > 0,
                top: quote_depth == 0 && !in_list && body_indent == 0,
                diagram: ["mermaid", "chart", "dragent"].iter().any(|kind| lang.eq_ignore_ascii_case(kind)),
                start: range.start,
            });
            open.table = None;
            return Cut::None;
        }

        let trimmed = body.trim();
        if open.maths.is_some_and(|end| trimmed.ends_with(end)) {
            open.maths = None;
        } else if trimmed == "$$" {
            open.maths = Some("$$");
        } else if trimmed == "\\[" {
            open.maths = Some("\\]");
        } else if trimmed.starts_with("`★ Insight") {
            open.insight = true;
        } else if trimmed.starts_with("`──") {
            open.insight = false;
        }
        if trimmed.starts_with('<') || open.html > 0 {
            open.raw = starts_raw_html(trimmed, starts_block);
            open.read_html(trimmed);
            // Comments and `<pre>` end at their closing text, not at a blank line.
            open.raw &= open.until.is_none();
        }

        let previous = open.prose.last().map(|l| &text[l.range.clone()]);
        if is_table_divider(quoted) && previous.is_some_and(|p| p.contains('|')) {
            let header = open.prose.last().map_or(range.start, |l| l.range.start);
            open.table = Some((header, true));
        } else if open.table.is_some_and(|(_, divided)| divided) && quoted.contains('|') {
        } else if starts_block && quoted.trim_start().starts_with('|') {
            open.table = Some((range.start, false));
        } else {
            open.table = None;
        }

        let html = open.raw;
        open.prose.push(Line { range, html });
        Cut::None
    }

    /// End the open block at `at`.
    fn close(&mut self, at: usize) {
        let start = self.open.start;
        let prose = std::mem::take(&mut self.open.prose);
        self.open = Open {
            start: at,
            ..Open::default()
        };
        let found = read_labels(&self.text, &prose);
        self.scanned += found.scanned;
        let mut labels = found.used;
        for note in labels.iter().chain(found.defined.iter().map(|(name, _)| name)) {
            if note.len() > 1 && note.starts_with('^') && !self.notes.contains(note) {
                self.notes.push(note.clone());
            }
        }
        labels.retain(|label| !found.defined.iter().any(|(name, _)| name == label));
        let mut seen = std::collections::HashSet::new();
        labels.retain(|label| seen.insert(label.clone()));
        let new_definitions = !found.defined.is_empty();
        for (name, range) in found.defined {
            // The first definition of a label is the one that counts.
            self.definitions.entry(name).or_insert(range);
        }
        self.blocks.push(Block {
            range: start..at,
            labels,
            definitions: String::new(),
        });
        // Waiting blocks show the definitions that have arrived so far.
        let changed = if new_definitions {
            self.finished
        } else {
            self.blocks.len() - 1
        };
        for index in changed..self.blocks.len() {
            let definitions = self.definitions_for(index);
            self.blocks[index].definitions = definitions;
        }
        while self.finished < self.blocks.len()
            && self.blocks[self.finished]
                .labels
                .iter()
                .all(|l| self.definitions.contains_key(l))
        {
            self.seal(self.finished);
        }
    }

    fn definitions_for(&self, index: usize) -> String {
        let mut joined = String::new();
        for range in self.blocks[index]
            .labels
            .iter()
            .filter_map(|l| self.definitions.get(l))
        {
            joined.push_str(self.text[range.clone()].trim_end());
            joined.push('\n');
        }
        joined
    }

    fn seal(&mut self, index: usize) {
        let definitions = self.definitions_for(index);
        self.blocks[index].definitions = definitions;
        self.finished = index + 1;
    }
}

/// Whether the open block ends at this line.
enum Cut {
    None,
    Before,
    After,
}

impl Open {
    /// Whether `line`, coming after a blank line, starts something new.
    fn can_end_before(&self, line: &str, indent: usize) -> bool {
        indent == 0
            && self.html == 0
            && !self.insight
            && self.maths.is_none()
            && !(self.list.is_some() && strip_list_markers(line).1.is_some())
            && !(self.quote && line.starts_with('>'))
    }

    fn read_html(&mut self, line: &str) {
        for (opening, closing) in [
            ("<!--", "-->"),
            ("<![cdata[", "]]>"),
            ("<?", "?>"),
            ("<pre", "</pre>"),
            ("<script", "</script>"),
            ("<style", "</style>"),
            ("<textarea", "</textarea>"),
        ] {
            if starts_ignoring_case(line, opening) {
                if !contains_ignoring_case(&line[opening.len()..], closing) {
                    self.until = Some(closing);
                }
                return;
            }
        }
        const CONTAINERS: [&str; 17] = [
            "details",
            "div",
            "table",
            "section",
            "article",
            "blockquote",
            "ul",
            "ol",
            "dl",
            "figure",
            "center",
            "nav",
            "aside",
            "header",
            "footer",
            "main",
            "form",
        ];
        let bytes = line.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'`' => index = skip_code_span(bytes, index),
                b'<' => {
                    let closing = bytes.get(index + 1) == Some(&b'/');
                    let name_start = index + 1 + usize::from(closing);
                    let name_end = bytes[name_start.min(bytes.len())..]
                        .iter()
                        .position(|b| !b.is_ascii_alphanumeric())
                        .map_or(bytes.len(), |p| name_start + p);
                    let name = line.get(name_start..name_end).unwrap_or("");
                    if CONTAINERS.iter().any(|tag| name.eq_ignore_ascii_case(tag)) {
                        if closing {
                            self.html = self.html.saturating_sub(1);
                        } else {
                            self.html += 1;
                        }
                    }
                    index += 1;
                }
                _ => index += 1,
            }
        }
    }
}

impl Fence {
    fn closed_by(&self, line: &str) -> bool {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let run = trimmed.bytes().take_while(|&b| b == self.mark).count();
        indent <= self.indent + 3 && run >= self.length && trimmed[run..].trim().is_empty()
    }
}

/// A line that opens a code fence: its mark, length and info.
fn fence_opener(body: &str) -> Option<(u8, usize, &str)> {
    let trimmed = body.trim_start();
    let mark = *trimmed.as_bytes().first()?;
    if mark != b'`' && mark != b'~' {
        return None;
    }
    let length = trimmed.bytes().take_while(|&b| b == mark).count();
    let info = trimmed[length..].trim();
    (length >= 3 && !(mark == b'`' && info.contains('`'))).then_some((mark, length, info))
}

/// The line without its quote markers, and how many there were.
fn strip_quote(line: &str) -> (&str, usize) {
    let mut rest = line;
    let mut depth = 0;
    loop {
        let trimmed = rest.trim_start_matches(' ');
        if rest.len() - trimmed.len() > 3 {
            return (rest, depth);
        }
        let Some(after) = trimmed.strip_prefix('>') else {
            return (rest, depth);
        };
        rest = after.strip_prefix(' ').unwrap_or(after);
        depth += 1;
    }
}

/// The line without its list markers, and the column of the first item's text.
fn strip_list_markers(line: &str) -> (&str, Option<usize>) {
    let mut rest = line;
    let mut column = None;
    loop {
        let trimmed = rest.trim_start();
        let bytes = trimmed.as_bytes();
        let marker = match bytes.first() {
            Some(b'-' | b'*' | b'+') => 1,
            Some(b'0'..=b'9') => {
                let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
                match bytes.get(digits) {
                    Some(b'.' | b')') if digits <= 9 => digits + 1,
                    _ => return (rest, column),
                }
            }
            _ => return (rest, column),
        };
        let after = &trimmed[marker..];
        if !(after.is_empty() || after.starts_with([' ', '\t'])) {
            return (rest, column);
        }
        column.get_or_insert(line.len() - trimmed.len() + marker + 1);
        rest = after.strip_prefix([' ', '\t']).unwrap_or(after);
        if rest.is_empty() {
            return (rest, column);
        }
    }
}

/// An unindented line that ends a list even with no blank line before it,
/// where a line of plain words would carry on the last item.
fn ends_list(line: &str) -> bool {
    line.starts_with(['#', '>'])
        || fence_opener(line).is_some()
        || starts_raw_html(line, false)
        || ends_block(line)
}

/// Whether `line` starts HTML that swallows the lines after it until a blank
/// one. A tag outside the block list only does so at the start of a block.
fn starts_raw_html(line: &str, starts_block: bool) -> bool {
    const BLOCK_TAGS: &str = " address article aside base basefont blockquote body caption center \
        col colgroup dd details dialog dir div dl dt fieldset figcaption figure footer form frame \
        frameset h1 h2 h3 h4 h5 h6 head header hr html iframe legend li link main menu menuitem \
        nav noframes ol optgroup option p param search section summary table tbody td tfoot th \
        thead title tr track ul ";
    let Some(rest) = line.strip_prefix('<') else {
        return false;
    };
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let length = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .count();
    let (name, after) = rest.split_at(length);
    let ends_name =
        after.is_empty() || after.starts_with([' ', '\t', '>']) || after.starts_with("/>");
    if length == 0 || !ends_name {
        return false;
    }
    let block = BLOCK_TAGS
        .split_whitespace()
        .any(|tag| tag.eq_ignore_ascii_case(name));
    block || (starts_block && after.find('>') == Some(after.len() - 1))
}

fn is_table_divider(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.contains('-')
        && trimmed.contains('|')
        && trimmed
            .bytes()
            .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

fn starts_ignoring_case(line: &str, prefix: &str) -> bool {
    line.len() >= prefix.len()
        && line.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn contains_ignoring_case(line: &str, needle: &str) -> bool {
    line.as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// From a backtick at `at`, the index after its code span, or after the run
/// itself when nothing closes it.
fn skip_code_span(bytes: &[u8], at: usize) -> usize {
    let run = bytes[at..].iter().take_while(|&&b| b == b'`').count();
    let mut index = at + run;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let next = bytes[index..].iter().take_while(|&&b| b == b'`').count();
            if next == run {
                return index + next;
            }
            index += next;
        } else {
            index += 1;
        }
    }
    at + run
}

#[derive(Default)]
struct Labels {
    used: Vec<String>,
    /// Label and the definition's place in the reply.
    defined: Vec<(String, Range<usize>)>,
    scanned: u64,
}

/// The link and footnote labels a block uses and defines.
fn read_labels(text: &str, prose: &[Line]) -> Labels {
    let mut labels = Labels::default();
    if !prose.iter().any(|l| text[l.range.clone()].contains('[')) {
        return labels;
    }
    let mut running = String::new();
    // A definition can only start a block or follow a blank or definition line.
    let mut may_define = true;
    let mut defining: Option<Definition> = None;
    let mut after_blank = false;
    let mut read_to = 0;
    let mut listed = false;
    for Line { range, html } in prose {
        let line = &text[range.clone()];
        labels.scanned += line.len() as u64;
        let blank = line.trim().is_empty();
        // Lines left out in between were a code block.
        may_define |= range.start != read_to;
        read_to = range.end;
        if *html {
            may_define = ends_block(line);
            defining = None;
            continue;
        }
        let definition = definition_label(line)
            .filter(|(label, valid)| label.starts_with('^') || (*valid && may_define));
        if let Some(current) = defining.as_mut() {
            if definition.is_none() && current.continues(line, after_blank) {
                if !blank {
                    current.needs_address = false;
                }
                labels.defined[current.index].1.end = range.end;
                // A link's address or title: another definition may follow.
                if !current.footnote {
                    may_define = true;
                    continue;
                }
            } else if !(blank && current.footnote) {
                defining = None;
            }
        }
        after_blank = blank;
        if let Some((label, _)) = definition {
            labels.defined.push((normalize(label), range.clone()));
            let colon = line.find("]:").map_or(line.len(), |at| at + 2);
            defining = Some(Definition {
                index: labels.defined.len() - 1,
                footnote: label.starts_with('^'),
                needs_address: line[colon..].trim().is_empty(),
            });
            may_define = true;
            // A footnote's own text can use further labels.
            if let Some(colon) = line.find("]:") {
                running.push_str(&line[colon + 2..]);
            }
            continue;
        }
        // Indented code, unlike a paragraph running on, can be followed by one.
        listed |= strip_list_markers(line).1.is_some();
        let code = may_define && !listed && line.starts_with("    ");
        may_define = blank || ends_block(line) || code;
        running.push_str(line);
    }
    used_labels(&running, &mut labels.used);
    labels
}

/// The definition whose following lines are being read.
struct Definition {
    index: usize,
    footnote: bool,
    needs_address: bool,
}

impl Definition {
    /// Whether `line` is still part of it: a footnote runs on like a list item;
    /// a link's takes only its address and title.
    fn continues(&self, line: &str, after_blank: bool) -> bool {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.footnote {
            !after_blank || line.starts_with([' ', '\t'])
        } else {
            !after_blank && (self.needs_address || trimmed.starts_with(['"', '\'', '(']))
        }
    }
}

/// A line a definition may follow with no blank one between.
fn ends_block(line: &str) -> bool {
    let heading = line.trim_start().starts_with('#');
    let marks: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    // A rule, or the line under a title.
    let rule = marks.len() >= 3
        && matches!(marks[0], '-' | '*' | '_' | '=')
        && marks.iter().all(|&c| c == marks[0]);
    heading
        || rule
        || [
            "</pre>",
            "</script>",
            "</style>",
            "</textarea>",
            "-->",
            "?>",
            "]]>",
        ]
        .iter()
        .any(|closing| contains_ignoring_case(line, closing))
}

/// `[label]: …` at the start of a line, and whether what follows the colon can
/// be a link's address and title.
fn definition_label(line: &str) -> Option<(&str, bool)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let inner = trimmed.strip_prefix('[')?;
    let end = inner.find(']')?;
    let label = &inner[..end];
    let rest = inner[end + 1..].strip_prefix(':')?.trim();
    if label.trim().is_empty() || label.contains('[') {
        return None;
    }
    let after_address = match rest.strip_prefix('<') {
        Some(angled) => angled.split_once('>').map_or("x", |(_, after)| after),
        None => rest.find(char::is_whitespace).map_or("", |at| &rest[at..]),
    }
    .trim();
    let valid = after_address.is_empty()
        || [('"', '"'), ('\'', '\''), ('(', ')')]
            .iter()
            .any(|&(a, b)| {
                after_address.len() > 1
                    && after_address.starts_with(a)
                    && after_address.ends_with(b)
            });
    Some((label, valid))
}

fn used_labels(prose: &str, used: &mut Vec<String>) {
    let bytes = prose.as_bytes();
    let mut opened: Vec<usize> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'`' => index = skip_code_span(bytes, index),
            b'[' => {
                opened.push(index);
                index += 1;
            }
            b']' => {
                let Some(open) = opened.pop() else {
                    index += 1;
                    continue;
                };
                let label = &prose[open + 1..index];
                index += 1;
                match bytes.get(index) {
                    Some(b'(') => {}
                    Some(b'[') => {
                        if let Some(length) = prose[index + 1..].find(']') {
                            let second = &prose[index + 1..index + 1 + length];
                            push_label(if second.is_empty() { label } else { second }, used);
                            index += length + 2;
                        }
                    }
                    _ => {
                        if !is_task_box(prose, open, label) {
                            push_label(label, used);
                        }
                    }
                }
            }
            _ => index += 1,
        }
    }
}

fn push_label(label: &str, used: &mut Vec<String>) {
    // `[!NOTE]` marks a callout.
    if !label.trim().is_empty()
        && !label.contains('[')
        && !label.starts_with('!')
        && label.len() < 1000
    {
        used.push(normalize(label));
    }
}

/// `- [x]` at the start of a list item.
fn is_task_box(prose: &str, open: usize, label: &str) -> bool {
    if !matches!(label, "x" | "X") {
        return false;
    }
    let line = &prose[prose[..open].rfind('\n').map_or(0, |at| at + 1)..open];
    let (quoted, _) = strip_quote(line);
    let (body, column) = strip_list_markers(quoted);
    column.is_some() && body.trim().is_empty()
}

/// How a footnote's label is compared with others.
pub fn note_name(label: &str) -> String {
    normalize(label)
}

fn normalize(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
#[path = "markdown_stream_tests.rs"]
mod tests;
