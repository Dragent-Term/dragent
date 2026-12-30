//! Reading a file for its preview: what it is, and as much of it as is worth
//! showing. Everything here waits for the disk, so it runs in the background.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use dragent_editor::{HighlightSpan, HighlightState, Language, LexicalHighlighter};

use crate::chat::media::is_audio_path;

/// The most text read from a file.
const MOST_TEXT: u64 = 2 * 1024 * 1024;
const MOST_LINES: usize = 20_000;
/// The most Markdown drawn: it is laid out whole.
const MOST_MARKDOWN: usize = 60 * 1024;
pub(super) const MOST_ROWS: usize = 5_000;
pub(super) const MOST_COLUMNS: usize = 24;
const MOST_CELL: usize = 200;
/// The most files of an archive listed, and the longest list read for them.
const MOST_ENTRIES: usize = 5_000;
const MOST_DIRECTORY: u64 = 8 * 1024 * 1024;

/// One line on the screen; a long line of the file takes several.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The line's number in the file, on its first piece.
    pub number: Option<usize>,
    pub text: String,
    pub spans: Vec<HighlightSpan>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub folder: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub png: Arc<Vec<u8>>,
    pub size: (u32, u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Contents {
    Lines(Arc<Vec<Line>>),
    Markdown(String),
    /// The first row names the columns.
    Table(Arc<Vec<Vec<String>>>),
    Archive(Arc<Vec<Entry>>),
    Pages(Vec<Page>),
    Audio,
}

/// A file as its preview shows it, and what was left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub contents: Contents,
    pub note: Option<String>,
}

fn all(contents: Contents) -> Preview {
    Preview {
        contents,
        note: None,
    }
}

pub fn ending(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

/// What `path` holds, with lines at most `columns` characters long. `None`
/// when there is nothing to show here: a folder, a kind of file only another
/// program opens, or one that can't be read.
pub fn read(path: &Path, columns: usize) -> Option<Preview> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    match ending(path).as_str() {
        _ if is_audio_path(path) => return Some(all(Contents::Audio)),
        "pdf" => return super::pdf::pages(path),
        "docx" | "pptx" | "xlsx" | "ipynb" => return super::office::read(path),
        "zip" => return archive(path),
        _ => {}
    }
    let mut bytes = Vec::new();
    let mut file = std::fs::File::open(path).ok()?;
    file.by_ref().take(MOST_TEXT).read_to_end(&mut bytes).ok()?;
    let cut = bytes.len() as u64 == MOST_TEXT && file.read(&mut [0; 1]).ok()? > 0;
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut shown = match ending(path).as_str() {
        "md" | "markdown" | "mdx" => markdown(text),
        "csv" => table(text, separator(text)),
        "tsv" => table(text, '\t'),
        "json" if !cut && serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok() => {
            lines(&laid_out(text), Language::from_path(path), columns)
        }
        _ => lines(text, Language::from_path(path), columns),
    };
    if cut {
        shown.note = Some(first_part());
    }
    Some(shown)
}

pub(super) fn first_part() -> String {
    crate::i18n::translate(
        "chat.preview.first-part",
        "This is the first part. Open the file to see all of it.",
    )
}

fn lines(text: &str, language: Language, columns: usize) -> Preview {
    let columns = columns.max(20);
    let mut state = HighlightState::default();
    let mut shown = Vec::new();
    let mut cut = false;
    for (at, line) in text.lines().enumerate() {
        if shown.len() >= MOST_LINES {
            cut = true;
            break;
        }
        // Tabs have no width of their own here.
        let line = line.replace('\t', "    ");
        // Colouring a line as long as a whole program takes too long.
        let spans = if line.len() <= 4_000 {
            LexicalHighlighter::highlight_line_with_state(language, &line, &mut state)
        } else {
            Vec::new()
        };
        let mut number = Some(at + 1);
        let mut from = 0;
        loop {
            let rest = &line[from..];
            let to = rest
                .char_indices()
                .nth(columns)
                .map_or(line.len(), |(end, _)| from + end);
            let spans = spans
                .iter()
                .filter(|span| span.range.start < to && span.range.end > from)
                .map(|span| HighlightSpan {
                    range: span.range.start.max(from) - from..span.range.end.min(to) - from,
                    ..span.clone()
                })
                .collect();
            shown.push(Line {
                number: number.take(),
                text: line[from..to].to_string(),
                spans,
            });
            from = to;
            if from >= line.len() || shown.len() >= MOST_LINES {
                cut |= from < line.len();
                break;
            }
        }
    }
    Preview {
        contents: Contents::Lines(Arc::new(shown)),
        note: cut.then(first_part),
    }
}

pub(super) fn markdown(text: &str) -> Preview {
    if text.len() <= MOST_MARKDOWN {
        return all(Contents::Markdown(text.to_string()));
    }
    let mut end = MOST_MARKDOWN;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // Between paragraphs when there is one near, so nothing is cut in half.
    let end = text[..end]
        .rfind("\n\n")
        .filter(|at| *at > end / 2)
        .unwrap_or(end);
    Preview {
        contents: Contents::Markdown(text[..end].to_string()),
        note: Some(first_part()),
    }
}

/// `text`, known to be JSON, one value to a line. The numbers and the order
/// stay as they are written.
fn laid_out(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        // However deep it goes, the words stay in sight.
        out.extend(std::iter::repeat_n("  ", depth.min(30)));
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
                match chars.next_if(|next| matches!(next, '}' | ']')) {
                    Some(end) => out.push(end),
                    None => {
                        depth += 1;
                        new_line(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                new_line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                new_line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

/// What parts the columns: some programs write semicolons.
fn separator(text: &str) -> char {
    let first = text.lines().next().unwrap_or_default();
    [',', ';', '\t']
        .into_iter()
        .rev()
        .max_by_key(|mark| first.matches(*mark).count())
        .unwrap_or(',')
}

fn table(text: &str, separator: char) -> Preview {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut left_out = false;
    let mut chars = text.chars().peekable();
    let mut end_cell = |cell: &mut String, row: &mut Vec<String>| {
        let whole = std::mem::take(cell);
        if row.len() < MOST_COLUMNS {
            row.push(short(&whole));
        } else {
            left_out = true;
        }
    };
    let mut cut = false;
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted => match chars.next_if_eq(&'"') {
                Some(_) => cell.push('"'),
                None => quoted = false,
            },
            '"' if cell.is_empty() => quoted = true,
            c if quoted => cell.push(c),
            c if c == separator => end_cell(&mut cell, &mut row),
            '\r' => {}
            '\n' => {
                end_cell(&mut cell, &mut row);
                let done = std::mem::take(&mut row);
                if done.iter().any(|cell| !cell.is_empty()) {
                    rows.push(done);
                }
                if rows.len() > MOST_ROWS {
                    cut = chars.peek().is_some();
                    break;
                }
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        end_cell(&mut cell, &mut row);
        rows.push(row);
    }
    table_of(rows, cut || left_out)
}

/// `rows`, each made as long as the longest; `cut` when there were more.
pub(super) fn table_of(mut rows: Vec<Vec<String>>, cut: bool) -> Preview {
    let widest = rows.iter().map(Vec::len).max().unwrap_or(0);
    for row in &mut rows {
        row.resize(widest, String::new());
    }
    Preview {
        contents: Contents::Table(Arc::new(rows)),
        note: cut.then(first_part),
    }
}

/// One line of a cell.
pub(super) fn short(cell: &str) -> String {
    let mut line: String = cell
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MOST_CELL + 1)
        .collect();
    if line.chars().count() > MOST_CELL {
        line.pop();
        line.push('…');
    }
    line
}

/// The files an archive says it holds. Nothing is unpacked.
fn archive(path: &Path) -> Option<Preview> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    // The list's place is at the very end, before a comment of up to 64 KB.
    let tail_from = length.saturating_sub(66 * 1024);
    file.seek(SeekFrom::Start(tail_from)).ok()?;
    let mut tail = Vec::new();
    file.by_ref().take(66 * 1024).read_to_end(&mut tail).ok()?;
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|at| tail[*at..].starts_with(b"PK\x05\x06"))?;
    let size = u64::from(four(&tail, end + 12)?);
    let from = u64::from(four(&tail, end + 16)?);
    if from.checked_add(size)? > length {
        return None;
    }
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut list = Vec::new();
    file.take(size.min(MOST_DIRECTORY))
        .read_to_end(&mut list)
        .ok()?;
    let mut entries = Vec::new();
    let mut at = 0;
    let mut cut = false;
    while list
        .get(at..at + 46)
        .is_some_and(|head| head.starts_with(b"PK\x01\x02"))
    {
        if entries.len() >= MOST_ENTRIES {
            cut = true;
            break;
        }
        let size = u64::from(four(&list, at + 24)?);
        let [name, extra, comment] =
            [28, 30, 32].map(|place| usize::from(two(&list, at + place).unwrap_or(0)));
        let Some(raw) = list.get(at + 46..at + 46 + name) else {
            break;
        };
        let name = String::from_utf8_lossy(raw).replace('\\', "/");
        entries.push(Entry {
            folder: name.ends_with('/'),
            name: short(name.trim_end_matches('/')),
            size,
        });
        at += 46 + raw.len() + extra + comment;
    }
    cut |= size > MOST_DIRECTORY;
    entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
    Some(Preview {
        contents: Contents::Archive(Arc::new(entries)),
        note: cut.then(first_part),
    })
}

pub(super) fn two(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

pub(super) fn four(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(preview: &Preview) -> Vec<(Option<usize>, &str)> {
        let Contents::Lines(lines) = &preview.contents else {
            panic!("not lines: {preview:?}");
        };
        lines
            .iter()
            .map(|line| (line.number, line.text.as_str()))
            .collect()
    }

    #[test]
    fn a_long_line_goes_on_below_and_keeps_its_colours_in_place() {
        let text = format!("let é = \"{}\";\n\nend", "x".repeat(30));
        let preview = lines(&text, Language::Rust, 20);
        let shown = texts(&preview);
        assert_eq!(shown[0], (Some(1), "let é = \"xxxxxxxxxxx"));
        assert_eq!(shown[1].0, None);
        assert_eq!(shown.last(), Some(&(Some(3), "end")));
        let Contents::Lines(lines) = &preview.contents else {
            unreachable!()
        };
        for line in lines.iter() {
            for span in &line.spans {
                assert!(line.text.get(span.range.clone()).is_some(), "{line:?}");
            }
        }
    }

    #[test]
    fn json_is_laid_out_without_changing_it() {
        let text = r#"{"b":1.50,"a":[ ],"c":["x, {y}\"",{"d":null}]}"#;
        let out = laid_out(text);
        assert_eq!(
            out,
            "{\n  \"b\": 1.50,\n  \"a\": [],\n  \"c\": [\n    \"x, {y}\\\"\",\n    {\n      \"d\": null\n    }\n  ]\n}"
        );
    }

    #[test]
    fn a_table_keeps_quoted_commas_and_fills_short_rows() {
        let text = "name,note\r\nAda,\"one, \"\"two\"\"\nthree\"\n\nBo\n";
        let Contents::Table(rows) = table(text, separator(text)).contents else {
            panic!()
        };
        assert_eq!(
            *rows,
            vec![
                vec!["name".to_string(), "note".into()],
                vec!["Ada".into(), "one, \"two\" three".into()],
                vec!["Bo".into(), String::new()],
            ]
        );
        assert_eq!(separator("a;b;c\n1,5;2;3"), ';');
    }

    #[test]
    fn an_archive_lists_what_is_in_it_and_a_broken_one_shows_nothing() {
        let mut list = Vec::new();
        for (name, size) in [("src/", 0u32), ("src/main.rs", 1200)] {
            let mut head = [0u8; 46];
            head[..4].copy_from_slice(b"PK\x01\x02");
            head[24..28].copy_from_slice(&size.to_le_bytes());
            head[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            list.extend(head);
            list.extend(name.as_bytes());
        }
        let mut whole = b"files here".to_vec();
        let from = whole.len() as u32;
        let size = list.len() as u32;
        whole.extend(list);
        let mut end = [0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[12..16].copy_from_slice(&size.to_le_bytes());
        end[16..20].copy_from_slice(&from.to_le_bytes());
        whole.extend(end);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.zip");
        std::fs::write(&path, &whole).unwrap();
        let Contents::Archive(entries) = read(&path, 80).unwrap().contents else {
            panic!()
        };
        assert_eq!(entries.len(), 2);
        assert!(entries[0].folder && entries[0].name == "src");
        assert_eq!(
            (entries[1].name.as_str(), entries[1].size),
            ("src/main.rs", 1200)
        );

        std::fs::write(&path, &whole[..whole.len() - 30]).unwrap();
        assert_eq!(read(&path, 80), None);
    }

    #[test]
    fn a_program_or_a_folder_has_no_preview() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read(folder.path(), 80), None);
        let path = folder.path().join("tool");
        std::fs::write(&path, [0x7f, b'E', b'L', b'F', 0, 0]).unwrap();
        assert_eq!(read(&path, 80), None);
        assert_eq!(read(&folder.path().join("gone.txt"), 80), None);
    }
}
