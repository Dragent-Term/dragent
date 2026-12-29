//! What opens under a step: a command and what it printed, a file's diff, a
//! thought, a subagent's own steps. Pure data, parsed once when it arrives so
//! drawing does no work.

use std::sync::{Arc, OnceLock};

use super::layout::Step;

/// Output kept per step; older text is dropped from the front.
const KEEP_BYTES: usize = 256 * 1024;
/// Diff rows kept per file.
const KEEP_ROWS: usize = 3_000;
/// Unchanged lines shown either side of a change.
const CONTEXT: usize = 3;

/// What a command or tool printed, newest end kept.
#[derive(Clone, Debug, Default)]
pub struct Output {
    text: String,
    /// Older text was let go.
    pub trimmed: bool,
    /// What the text turned out to be, read once when first looked at.
    shape: OnceLock<Shape>,
}

impl PartialEq for Output {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.trimmed == other.trimmed
    }
}

/// Past this much text the shape is not looked for: it is drawn plain.
const SHAPE_BYTES: usize = 128 * 1024;

impl Output {
    pub fn push(&mut self, more: &str) {
        self.text.push_str(more);
        if self.text.len() > KEEP_BYTES {
            let mut cut = self.text.len() - KEEP_BYTES;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            // Start at a whole line when there is one.
            if let Some(end) = self.text[cut..].find('\n') {
                if cut + end + 1 < self.text.len() {
                    cut += end + 1;
                }
            }
            self.text.drain(..cut);
            self.trimmed = true;
        }
        self.shape.take();
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// What the text turned out to be. Ask once it is all there.
    pub fn shape(&self) -> &Shape {
        self.shape.get_or_init(|| {
            if self.text.len() > SHAPE_BYTES {
                return Shape::Plain;
            }
            recognise(&self.text).unwrap_or_default()
        })
    }

    /// The last `lines` lines, and how many are above them.
    pub fn tail(&self, lines: usize) -> (&str, usize) {
        tail_lines(&self.text, lines)
    }
}

/// One line of a file the agent read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLine {
    /// The file's own line number; `None` for a line that stands for a cut.
    pub number: Option<u32>,
    pub text: String,
}

/// A file the agent read: its lines, numbered as the file numbers them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadLines {
    pub lines: Vec<FileLine>,
    /// The first line's number.
    pub first: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub line: u32,
    pub text: String,
}

/// One file a search found, with its matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFile {
    pub path: String,
    pub matches: Vec<Match>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebHit {
    pub title: String,
    pub url: String,
}

/// A web search: what was asked and what came back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebSearch {
    pub query: String,
    pub hits: Vec<WebHit>,
    /// What the agent said about them, if anything.
    pub answer: String,
}

/// A result's shape, recognised once as it arrives.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Shape {
    #[default]
    Plain,
    /// A file's lines, as an agent sends them numbered.
    Read(ReadLines),
    /// Search matches, grouped by file.
    Search(Vec<SearchFile>),
    /// Files a search or listing named, without matches.
    Paths(Vec<String>),
    /// A web search's hits.
    Web(WebSearch),
    /// Anything else that is JSON, pretty-printed.
    Json(String),
}

/// A line standing for lines left out: "… 12 lines left out …".
fn left_out(line: &str) -> Option<usize> {
    let rest = line.trim().strip_prefix('…')?.trim();
    if !rest.contains("left out") {
        return None;
    }
    rest.split_whitespace().next()?.parse().ok()
}

/// "  12\ttext" or "  12→text" → (12, "text").
fn numbered(line: &str) -> Option<(u32, &str)> {
    let line = line.trim_start();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let number = line[..digits].parse().ok()?;
    let rest = &line[digits..];
    let rest = rest.strip_prefix('\t').or_else(|| rest.strip_prefix('→'))?;
    Some((number, rest))
}

fn read_lines(text: &str) -> Option<ReadLines> {
    let mut read = ReadLines::default();
    let mut any = false;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if let Some(count) = left_out(line) {
            read.lines.push(FileLine {
                number: None,
                text: crate::i18n::translate_fmt(
                    "chat.detail.left-out",
                    "… {count} lines left out …",
                    &[("count", &count.to_string())],
                ),
            });
            continue;
        }
        let (number, rest) = numbered(line)?;
        if !any {
            read.first = number;
            any = true;
        }
        read.lines.push(FileLine {
            number: Some(number),
            text: rest.to_string(),
        });
    }
    (any && !read.lines.is_empty() && read.first > 0).then_some(read)
}

/// Something that looks like a file a search could name.
fn file_like(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(' ')
        && !path.contains("://")
        && (path.contains('/') || path.contains('\\') || path.contains('.'))
}

/// "path:12:text" (or with a column) → its parts.
fn match_line(line: &str) -> Option<(String, u32, String)> {
    let mut from = 0;
    while let Some(at) = line[from..].find(':') {
        let at = from + at;
        let after = &line[at + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            if let Ok(number) = after[..digits].parse() {
                let rest = &after[digits..];
                let text = match rest.strip_prefix(':') {
                    Some(text) => {
                        let column = text.bytes().take_while(u8::is_ascii_digit).count();
                        text[column..].strip_prefix(':').unwrap_or(text).to_string()
                    }
                    None => String::new(),
                };
                let path = &line[..at];
                if file_like(path) {
                    return Some((path.to_string(), number, text));
                }
            }
        }
        from = at + 1;
    }
    None
}

fn search_files(text: &str) -> Option<Vec<SearchFile>> {
    let mut files: Vec<SearchFile> = Vec::new();
    let mut seen = 0;
    let mut lines = 0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if line.trim() == "--" || left_out(line).is_some() {
            continue;
        }
        lines += 1;
        let Some((path, number, text)) = match_line(line) else {
            continue;
        };
        seen += 1;
        // Matches in one file come together.
        match files.last_mut().filter(|file| file.path == path) {
            Some(file) => file.matches.push(Match { line: number, text }),
            None => files.push(SearchFile {
                path,
                matches: vec![Match { line: number, text }],
            }),
        }
    }
    (seen > 0 && seen * 2 >= lines).then_some(files)
}

fn web_search(text: &str) -> Option<WebSearch> {
    let rest = text.strip_prefix("Web search results for query:")?;
    let (query, rest) = rest.split_once('\n').unwrap_or((rest, ""));
    let mut search = WebSearch {
        query: query.trim().trim_matches('"').to_string(),
        ..WebSearch::default()
    };
    let after = &rest[rest.find("Links:")? + "Links:".len()..];
    let start = after.find('[')?;
    let mut values = serde_json::Deserializer::from_str(&after[start..]).into_iter();
    let list: serde_json::Value = values.next()?.ok()?;
    let end = start + values.byte_offset();
    for hit in list.as_array().into_iter().flatten() {
        let field = |key| hit.get(key).and_then(|v| v.as_str()).unwrap_or_default();
        if !field("url").is_empty() {
            search.hits.push(WebHit {
                title: field("title").to_string(),
                url: field("url").to_string(),
            });
        }
    }
    search.answer = after[end..].trim().to_string();
    (!search.hits.is_empty()).then_some(search)
}

fn paths(text: &str) -> Option<Vec<String>> {
    let mut found = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let line = line.trim();
        if line.contains(char::is_whitespace) || !file_like(line) {
            return None;
        }
        found.push(line.to_string());
    }
    (found.len() > 1 || found.first().is_some_and(|path| path.contains('/'))).then_some(found)
}

fn json(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if !trimmed.starts_with(['{', '[']) {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    Some(serde_json::to_string_pretty(&value).unwrap_or_else(|_| trimmed.to_string()))
}

/// The shape of a whole result, or `None` while it is still plain.
fn recognise(text: &str) -> Option<Shape> {
    if text.trim().is_empty() {
        return None;
    }
    if let Some(search) = web_search(text) {
        return Some(Shape::Web(search));
    }
    if let Some(read) = read_lines(text) {
        return Some(Shape::Read(read));
    }
    if let Some(files) = search_files(text) {
        return Some(Shape::Search(files));
    }
    if let Some(found) = paths(text) {
        return Some(Shape::Paths(found));
    }
    json(text).map(Shape::Json)
}

/// The last `lines` lines of `text` and how many were left out.
pub fn tail_lines(text: &str, lines: usize) -> (&str, usize) {
    let text = text.trim_end_matches(['\n', '\r']);
    let total = text.lines().count();
    if total <= lines {
        return (text, 0);
    }
    let start = text
        .rmatch_indices('\n')
        .nth(lines.saturating_sub(1))
        .map_or(0, |(at, _)| at + 1);
    (&text[start..], total - lines)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffRow {
    /// Unchanged lines left out (0: how many isn't known).
    Gap(usize),
    Line {
        kind: RowKind,
        old: Option<usize>,
        new: Option<usize>,
        text: String,
    },
}

/// One file's unified diff, ready to draw.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub rows: Vec<DiffRow>,
    pub added: u32,
    pub removed: u32,
    /// The file didn't exist before.
    pub created: bool,
    pub trimmed: bool,
}

/// "-12,3" → (12, 3).
fn range(part: &str) -> Option<(usize, usize)> {
    let mut numbers = part[1..].split(',');
    let start = numbers.next()?.parse().ok()?;
    let count = match numbers.next() {
        Some(count) => count.parse().ok()?,
        None => 1,
    };
    Some((start, count))
}

fn hunk_header(line: &str) -> Option<((usize, usize), (usize, usize))> {
    let mut parts = line.strip_prefix("@@ ")?.split_whitespace();
    let old = parts.next().filter(|p| p.starts_with('-'))?;
    let new = parts.next().filter(|p| p.starts_with('+'))?;
    Some((range(old)?, range(new)?))
}

impl Diff {
    /// Read a unified diff. Text without hunk headers is read as bare
    /// added and removed lines, without numbers.
    pub fn parse(unified: &str) -> Self {
        let mut diff = Diff {
            created: unified
                .lines()
                .take(6)
                .any(|l| l == "--- /dev/null" || l.starts_with("@@ -0,0 ")),
            ..Default::default()
        };
        let numbered = unified.lines().any(|l| hunk_header(l).is_some());
        let (mut old, mut new, mut old_left, mut new_left) = (1, 1, 0, 0);
        // First line number after the previous hunk, for the gap before this one.
        let mut next_new = 1;
        let mut hunk: Vec<DiffRow> = Vec::new();
        for line in unified.lines() {
            if let Some(((old_start, old_count), (new_start, new_count))) = hunk_header(line) {
                diff.close(&mut hunk);
                let gap = new_start.saturating_sub(next_new);
                if gap > 0 {
                    diff.rows.push(DiffRow::Gap(gap));
                }
                (old, new, old_left, new_left) = (old_start, new_start, old_count, new_count);
                next_new = new_start + new_count;
                continue;
            }
            if numbered && old_left == 0 && new_left == 0 {
                continue;
            }
            if !numbered && (line.starts_with("+++") || line.starts_with("---")) {
                continue;
            }
            let (kind, text) = match line.chars().next() {
                Some('+') => (RowKind::Added, &line[1..]),
                Some('-') => (RowKind::Removed, &line[1..]),
                Some(' ') => (RowKind::Context, &line[1..]),
                // "\ No newline at end of file"
                Some('\\') => continue,
                None => (RowKind::Context, line),
                _ => continue,
            };
            let row = DiffRow::Line {
                kind,
                old: (numbered && kind != RowKind::Added).then_some(old),
                new: (numbered && kind != RowKind::Removed).then_some(new),
                text: text.to_string(),
            };
            match kind {
                RowKind::Added => {
                    diff.added += 1;
                    new += 1;
                    new_left = new_left.saturating_sub(1);
                }
                RowKind::Removed => {
                    diff.removed += 1;
                    old += 1;
                    old_left = old_left.saturating_sub(1);
                }
                RowKind::Context => {
                    old += 1;
                    new += 1;
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                }
            }
            if diff.rows.len() + hunk.len() < KEEP_ROWS {
                hunk.push(row);
            } else {
                diff.trimmed = true;
            }
        }
        diff.close(&mut hunk);
        diff
    }

    /// Add a hunk's rows, folding long unchanged stretches.
    fn close(&mut self, hunk: &mut Vec<DiffRow>) {
        let changed =
            |row: &DiffRow| matches!(row, DiffRow::Line { kind, .. } if *kind != RowKind::Context);
        let near: Vec<bool> = (0..hunk.len())
            .map(|at| {
                let from = at.saturating_sub(CONTEXT);
                let to = (at + CONTEXT + 1).min(hunk.len());
                hunk[from..to].iter().any(changed)
            })
            .collect();
        let mut skipped = 0;
        for (row, near) in std::mem::take(hunk).into_iter().zip(near) {
            if near {
                if skipped > 0 {
                    self.rows.push(DiffRow::Gap(skipped));
                    skipped = 0;
                }
                self.rows.push(row);
            } else {
                skipped += 1;
            }
        }
        if skipped > 0 {
            self.rows.push(DiffRow::Gap(skipped));
        }
    }
}

/// What a step opens to.
#[derive(Debug)]
pub enum Body<'a> {
    Command {
        command: &'a str,
        output: &'a Output,
    },
    Diff {
        path: &'a str,
        diff: &'a Arc<Diff>,
    },
    Thought(&'a str),
    Output {
        input: Option<String>,
        output: &'a Output,
    },
    Agent {
        children: Vec<&'a Step>,
        output: &'a Output,
    },
    /// A file's lines, as read.
    Read {
        path: &'a str,
        lines: &'a ReadLines,
    },
    /// Search matches, grouped by file.
    Search {
        query: Option<&'a str>,
        files: &'a [SearchFile],
    },
    /// Files named without matches.
    Paths {
        files: &'a [String],
    },
    /// A web search's hits.
    Web {
        search: &'a WebSearch,
    },
    /// A page read: its address and the answer.
    Page {
        url: &'a str,
        text: &'a str,
    },
    /// A tool from an MCP server.
    Mcp {
        server: &'a str,
        tool: &'a str,
        input: Option<&'a serde_json::Value>,
        output: &'a Output,
    },
    /// A browser or computer step.
    Browser {
        words: &'a str,
        output: &'a Output,
        /// It worked on a page, not the desktop.
        on_page: bool,
    },
}

#[derive(Debug)]
pub struct Detail<'a> {
    pub body: Body<'a>,
    pub exit_code: Option<i32>,
    pub took_ms: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(diff: &Diff) -> Vec<String> {
        diff.rows
            .iter()
            .map(|row| match row {
                DiffRow::Gap(n) => format!("~{n}"),
                DiffRow::Line {
                    kind,
                    old,
                    new,
                    text,
                } => {
                    let sign = match kind {
                        RowKind::Added => '+',
                        RowKind::Removed => '-',
                        RowKind::Context => ' ',
                    };
                    let n = |n: &Option<usize>| n.map_or(String::new(), |n| n.to_string());
                    format!("{}/{} {sign}{text}", n(old), n(new))
                }
            })
            .collect()
    }

    #[test]
    fn a_unified_diff_reads_with_line_numbers_and_folded_context() {
        let diff = Diff::parse(
            "--- a/x\n+++ b/x\n@@ -10,6 +10,6 @@ fn a\n one\n two\n three\n four\n-old\n+new\n five\n@@ -30,1 +30,2 @@\n six\n+seven\n",
        );
        assert_eq!(
            view(&diff),
            [
                "~9",
                "~1",
                "11/11  two",
                "12/12  three",
                "13/13  four",
                "14/ -old",
                "/14 +new",
                "15/15  five",
                "~14",
                "30/30  six",
                "/31 +seven"
            ]
        );
        assert_eq!((diff.added, diff.removed, diff.created), (2, 1, false));
    }

    #[test]
    fn a_new_file_and_a_diff_without_headers_still_read() {
        let new = Diff::parse("--- /dev/null\n+++ b/n\n@@ -0,0 +1,2 @@\n+a\n+--- not a header\n");
        assert_eq!(view(&new), ["/1 +a", "/2 +--- not a header"]);
        assert!(new.created);
        let bare = Diff::parse("-a\n+b\n");
        assert_eq!(view(&bare), ["/ -a", "/ +b"]);
    }

    #[test]
    fn a_files_lines_are_read_without_their_numbers() {
        let mut output = Output::default();
        output.push("  12\tfirst\n  13\tsecond\n");
        let Shape::Read(read) = output.shape() else {
            panic!("{:?}", output.shape());
        };
        assert_eq!(read.first, 12);
        assert_eq!(
            read.lines,
            [
                FileLine { number: Some(12), text: "first".into() },
                FileLine { number: Some(13), text: "second".into() },
            ]
        );
        // Text that isn't all numbered stays plain.
        let mut plain = Output::default();
        plain.push("first\nsecond\n");
        assert_eq!(plain.shape(), &Shape::Plain);
    }

    #[test]
    fn search_matches_group_by_file() {
        let mut output = Output::default();
        output.push("src/a.rs:3:use Theme;\nsrc/a.rs:9:theme();\nsrc/b.rs:1:Theme::new()\n");
        let Shape::Search(files) = output.shape() else {
            panic!("{:?}", output.shape());
        };
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "src/a.rs");
        assert_eq!(
            files[0].matches,
            [
                Match { line: 3, text: "use Theme;".into() },
                Match { line: 9, text: "theme();".into() },
            ]
        );
        assert_eq!(files[1].matches[0].line, 1);
    }

    #[test]
    fn a_web_search_reads_as_hits_and_an_answer() {
        let mut output = Output::default();
        output.push(
            "Web search results for query: \"rust async\"\n\nLinks: [{\"title\":\"Async in Rust\",\"url\":\"https://example.com/async\"},{\"title\":\"Book\",\"url\":\"https://example.com/book\"}]\n\nStart with the book.\n",
        );
        let Shape::Web(search) = output.shape() else {
            panic!("{:?}", output.shape());
        };
        assert_eq!(search.query, "rust async");
        assert_eq!(search.hits.len(), 2);
        assert_eq!(search.hits[0].title, "Async in Rust");
        assert_eq!(search.hits[0].url, "https://example.com/async");
        assert_eq!(search.answer, "Start with the book.");
    }

    #[test]
    fn a_json_result_is_pretty_printed_once() {
        let mut output = Output::default();
        output.push("{\"ok\":true,\"items\":[1,2]}");
        let Shape::Json(pretty) = output.shape() else {
            panic!("{:?}", output.shape());
        };
        assert!(pretty.contains("\n  \"ok\": true"));
    }

    #[test]
    fn output_keeps_the_end() {
        assert_eq!(tail_lines("a\nb\nc\n", 2), ("b\nc", 1));
        assert_eq!(tail_lines("a\nb", 8), ("a\nb", 0));
        let mut output = Output::default();
        for i in 0..40_000 {
            output.push(&format!("line {i}\n"));
        }
        assert!(output.trimmed);
        assert!(output.text().len() <= KEEP_BYTES);
        assert!(output.text().starts_with("line "));
        assert_eq!(
            output.tail(1),
            ("line 39999", output.text().lines().count() - 1)
        );
    }
}
