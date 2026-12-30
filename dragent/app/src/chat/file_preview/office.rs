//! Word, PowerPoint and Excel files, and notebooks: their words as Markdown,
//! their sheets as tables. All but notebooks are archives of XML. No program
//! is needed for them, and nothing in them is run.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use roxmltree::{Document, Node};
use serde_json::Value;

use super::numbers;
use super::read::{ending, first_part, four, markdown, short, table_of, two, Preview, MOST_COLUMNS, MOST_ROWS};

/// The largest file looked into, and the largest part unpacked.
const MOST_FILE: u64 = 40 * 1024 * 1024;
const MOST_PART: u64 = 24 * 1024 * 1024;
/// Rows of each sheet when there are several.
const ROWS_EACH: usize = 60;
/// Lines of what one cell of a notebook printed.
const OUTPUT_LINES: usize = 40;

pub fn read(path: &Path) -> Option<Preview> {
    let length = std::fs::metadata(path).ok()?.len();
    if length > MOST_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let kind = ending(path);
    if kind == "ipynb" {
        return notebook(&bytes);
    }
    let parts = Parts::of(&bytes)?;
    match kind.as_str() {
        "docx" => document(&parts),
        "pptx" => slides(&parts),
        "xlsx" => sheets(&parts),
        _ => None,
    }
}

/// The parts of an archive, unpacked when asked for.
struct Parts<'a> {
    bytes: &'a [u8],
    /// Name to where it begins, its packed length and how it is packed.
    at: HashMap<String, (usize, usize, u16)>,
}

impl<'a> Parts<'a> {
    fn of(bytes: &'a [u8]) -> Option<Self> {
        let last = bytes.len().checked_sub(22)?;
        let from = last.saturating_sub(66 * 1024);
        let end = (from..=last).rev().find(|at| bytes[*at..].starts_with(b"PK\x05\x06"))?;
        let mut entry = four(bytes, end + 16)? as usize;
        let mut at = HashMap::new();
        while bytes.get(entry..entry + 46).is_some_and(|head| head.starts_with(b"PK\x01\x02")) {
            let (how, packed) = (two(bytes, entry + 10)?, four(bytes, entry + 20)? as usize);
            let [name, extra, comment] = [28, 30, 32].map(|place| usize::from(two(bytes, entry + place).unwrap_or(0)));
            let local = four(bytes, entry + 42)? as usize;
            let words = String::from_utf8_lossy(bytes.get(entry + 46..entry + 46 + name)?).into_owned();
            at.insert(words, (local, packed, how));
            entry += 46 + name + extra + comment;
        }
        Some(Self { bytes, at })
    }

    fn text(&self, name: &str) -> Option<String> {
        let (local, packed, how) = *self.at.get(name)?;
        let head = [26, 28].map(|place| usize::from(two(self.bytes, local + place).unwrap_or(0)));
        let from = local + 30 + head[0] + head[1];
        let packed = self.bytes.get(from..from.checked_add(packed)?)?;
        let mut text = String::new();
        match how {
            0 => text = String::from_utf8(packed.to_vec()).ok()?,
            8 => {
                let mut open = flate2::read::DeflateDecoder::new(packed).take(MOST_PART + 1);
                open.read_to_string(&mut text).ok()?;
            }
            _ => return None,
        }
        (text.len() as u64 <= MOST_PART).then_some(text)
    }

    /// What `r:id`s in `part` name.
    fn links(&self, part: &str) -> HashMap<String, String> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let Some(text) = self.text(&format!("{folder}/_rels/{file}.rels")) else {
            return HashMap::new();
        };
        let Ok(xml) = Document::parse(&text) else {
            return HashMap::new();
        };
        let named = |node: Node<'_, '_>| {
            let to = node.attribute("Target")?;
            let to = to.strip_prefix('/').map_or_else(|| format!("{folder}/{to}"), str::to_string);
            Some((node.attribute("Id")?.to_string(), to))
        };
        xml.descendants().filter_map(named).collect()
    }
}

fn is(node: &Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|node| is(node, name))
}

/// The attribute `name`, whatever its namespace.
fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|attribute| attribute.name() == name).map(|attribute| attribute.value())
}

/// `words` as they are, not as Markdown.
fn plain(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    for c in words.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '$' | '~') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn on(properties: Option<Node<'_, '_>>, name: &str) -> bool {
    let found = properties.and_then(|properties| child(properties, name));
    found.is_some_and(|node| !matches!(attribute(node, "val"), Some("0" | "false" | "none")))
}

/// The words of a paragraph, with what is bold and slanted.
fn runs(paragraph: Node<'_, '_>) -> String {
    let mut out = String::new();
    for run in paragraph.descendants().filter(|node| is(node, "r")) {
        let mut words = String::new();
        for node in run.children() {
            match node.tag_name().name() {
                "t" => words.push_str(&plain(node.text().unwrap_or_default())),
                "tab" => words.push(' '),
                "br" | "cr" => words.push(' '),
                _ => {}
            }
        }
        let properties = child(run, "rPr");
        let mark = match (on(properties, "b"), on(properties, "i")) {
            _ if words.trim() != words || words.is_empty() => "",
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            (false, false) => "",
        };
        // Two bold runs in a row are one.
        match out.strip_suffix(mark).filter(|before| !mark.is_empty() && !before.ends_with('*') && !before.is_empty()) {
            Some(before) if out.ends_with(mark) => out = format!("{before}{words}{mark}"),
            _ => out.push_str(&format!("{mark}{words}{mark}")),
        }
    }
    out
}

fn document(parts: &Parts<'_>) -> Option<Preview> {
    let text = parts.text("word/document.xml")?;
    let xml = Document::parse(&text).ok()?;
    let body = xml.descendants().find(|node| is(node, "body"))?;
    let mut out = String::new();
    blocks(body, &mut out);
    Some(markdown(out.trim()))
}

fn blocks(parent: Node<'_, '_>, out: &mut String) {
    for node in parent.children() {
        match node.tag_name().name() {
            "p" => paragraph(node, out),
            "tbl" => {
                let rows = node.children().filter(|row| is(row, "tr")).map(|row| {
                    let cells = row.children().filter(|cell| is(cell, "tc"));
                    cells
                        .map(|cell| {
                            let paragraphs = cell.descendants().filter(|node| is(node, "p"));
                            paragraphs.map(runs).filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" ")
                        })
                        .collect()
                });
                let rows: Vec<Vec<String>> = rows.collect();
                out.push_str(&grid(&rows));
            }
            "sdt" => {
                if let Some(inside) = child(node, "sdtContent") {
                    blocks(inside, out);
                }
            }
            _ => {}
        }
    }
}

fn paragraph(node: Node<'_, '_>, out: &mut String) {
    let words = runs(node);
    if words.trim().is_empty() {
        return;
    }
    let properties = child(node, "pPr");
    let style = properties.and_then(|node| child(node, "pStyle")).and_then(|node| attribute(node, "val"));
    let style = style.unwrap_or_default().to_lowercase();
    let level = match style.strip_prefix("heading").map(|level| level.trim().parse::<usize>()) {
        Some(Ok(level)) => level.clamp(1, 6),
        _ if style == "title" => 1,
        _ => 0,
    };
    let list = properties.and_then(|node| child(node, "numPr"));
    if level > 0 {
        out.push_str(&format!("{} {}\n\n", "#".repeat(level), words.replace("**", "")));
    } else if let Some(list) = list {
        let deep = child(list, "ilvl").and_then(|node| attribute(node, "val")).and_then(|deep| deep.parse().ok());
        out.push_str(&format!("{}- {words}\n", "  ".repeat(deep.unwrap_or(0usize).min(8))));
    } else {
        // Out of the list before it.
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str(&format!("{words}\n\n"));
    }
}

/// `rows` as a Markdown table under a first row of names. Its cells are
/// Markdown already.
fn grid(rows: &[Vec<String>]) -> String {
    let wide = rows.iter().map(Vec::len).max().unwrap_or(0).min(MOST_COLUMNS);
    if wide == 0 {
        return String::new();
    }
    let line = |row: &[String]| {
        let cells: Vec<&str> = (0..wide).map(|at| row.get(at).map_or("", String::as_str)).collect();
        format!("| {} |\n", cells.join(" | "))
    };
    let mut out = String::from("\n");
    out.push_str(&line(&rows[0]));
    out.push_str(&format!("|{}\n", " --- |".repeat(wide)));
    rows[1..].iter().for_each(|row| out.push_str(&line(row)));
    out.push('\n');
    out
}

/// `slide12.xml` goes after `slide2.xml`.
fn number(name: &str) -> usize {
    name.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
}

fn slides(parts: &Parts<'_>) -> Option<Preview> {
    let listed = || {
        let text = parts.text("ppt/presentation.xml")?;
        let links = parts.links("ppt/presentation.xml");
        let xml = Document::parse(&text).ok()?;
        let ids = xml.descendants().filter(|node| is(node, "sldId"));
        // A slide has two ids: its own number, and the one that names a file.
        let named = |node: Node<'_, '_>| {
            node.attributes().find_map(|attribute| links.get(attribute.value()).cloned())
        };
        let names: Vec<String> = ids.filter_map(named).collect();
        (!names.is_empty()).then_some(names)
    };
    let names = listed().unwrap_or_else(|| {
        let slide = |name: &&String| name.starts_with("ppt/slides/slide");
        let mut names: Vec<String> = parts.at.keys().filter(slide).cloned().collect();
        names.sort_by_key(|name| number(name));
        names
    });
    let mut out = String::new();
    for (at, name) in names.iter().enumerate() {
        let Some(text) = parts.text(name) else { continue };
        let Ok(xml) = Document::parse(&text) else { continue };
        let mut title = None;
        let mut body = String::new();
        for shape in xml.descendants().filter(|node| is(node, "sp") || is(node, "tbl")) {
            if is(&shape, "tbl") {
                let rows = shape.children().filter(|row| is(row, "tr"));
                let cells = |row: Node<'_, '_>| row.children().filter(|cell| is(cell, "tc")).map(runs).collect();
                body.push_str(&grid(&rows.map(cells).collect::<Vec<_>>()));
                continue;
            }
            let role = shape.descendants().find(|node| is(node, "ph")).and_then(|node| attribute(node, "type"));
            let paragraphs: Vec<String> = shape
                .descendants()
                .filter(|node| is(node, "p"))
                .map(runs)
                .filter(|words| !words.trim().is_empty())
                .collect();
            match role {
                Some("title" | "ctrTitle") if title.is_none() => title = Some(paragraphs.join(" ")),
                Some("sldNum" | "dt" | "ftr") => {}
                _ => paragraphs.iter().for_each(|words| body.push_str(&format!("- {words}\n"))),
            }
        }
        let title = title.filter(|title| !title.is_empty());
        let title = title.map(|title| format!(" · {}", title.replace("**", ""))).unwrap_or_default();
        out.push_str(&format!("## {}{title}\n\n{body}\n", at + 1));
    }
    (!out.is_empty()).then(|| markdown(out.trim()))
}

/// The column in a cell's place: `C7` is the third.
fn column(place: &str) -> Option<usize> {
    let letters = place.chars().take_while(char::is_ascii_uppercase);
    let at = letters.fold(0usize, |at, c| at.saturating_mul(26).saturating_add(c as usize - 'A' as usize + 1));
    at.checked_sub(1)
}

fn sheets(parts: &Parts<'_>) -> Option<Preview> {
    let all = |node: Node<'_, '_>| -> String {
        // Not how it is spoken, which some languages keep beside it.
        let words = node.descendants().filter(|node| is(node, "t"));
        let spoken = |node: &Node<'_, '_>| node.ancestors().any(|above| is(&above, "rPh"));
        words.filter(|node| !spoken(node)).filter_map(|node| node.text()).collect()
    };
    let shared = parts.text("xl/sharedStrings.xml").unwrap_or_default();
    let shared: Vec<String> = match Document::parse(&shared) {
        Ok(xml) => xml.root_element().children().filter(|node| is(node, "si")).map(all).collect(),
        Err(_) => Vec::new(),
    };
    let book = parts.text("xl/workbook.xml")?;
    let book = Document::parse(&book).ok()?;
    let links = parts.links("xl/workbook.xml");
    let styles = numbers::styles(&parts.text("xl/styles.xml").unwrap_or_default());
    let from_1904 = book.descendants().any(|node| {
        is(&node, "workbookPr") && matches!(node.attribute("date1904"), Some("1" | "true"))
    });
    let mut found: Vec<(String, Vec<Vec<String>>, bool)> = Vec::new();
    for sheet in book.descendants().filter(|node| is(node, "sheet")) {
        if matches!(sheet.attribute("state"), Some("hidden" | "veryHidden")) {
            continue;
        }
        let file = attribute(sheet, "id").and_then(|id| links.get(id));
        let Some(text) = file.and_then(|file| parts.text(file)) else { continue };
        let Ok(xml) = Document::parse(&text) else { continue };
        let mut rows = Vec::new();
        let mut cut = false;
        for row in xml.descendants().filter(|node| is(node, "row")) {
            if rows.len() > MOST_ROWS {
                cut = true;
                break;
            }
            let mut cells: Vec<String> = Vec::new();
            for cell in row.children().filter(|node| is(node, "c")) {
                let at = cell.attribute("r").and_then(column).unwrap_or(cells.len());
                if at >= MOST_COLUMNS {
                    cut = true;
                    break;
                }
                let value = child(cell, "v").and_then(|node| node.text()).unwrap_or_default();
                let words = match cell.attribute("t") {
                    Some("s") => value.trim().parse().ok().and_then(|at: usize| shared.get(at).cloned()).unwrap_or_default(),
                    Some("inlineStr") => all(cell),
                    Some("b") => if value == "1" { "TRUE" } else { "FALSE" }.into(),
                    Some("str" | "e" | "d") => value.to_string(),
                    // Saved before it was worked out.
                    _ if value.is_empty() => {
                        let formula = child(cell, "f").and_then(|node| node.text());
                        formula.map(|formula| format!("={formula}")).unwrap_or_default()
                    }
                    _ => {
                        let style = cell.attribute("s").and_then(|at| styles.get(at.parse::<usize>().ok()?));
                        style.copied().unwrap_or_default().show(value, from_1904)
                    }
                };
                cells.resize(at.max(cells.len()), String::new());
                cells.truncate(at);
                cells.push(short(&words));
            }
            if cells.iter().any(|cell| !cell.is_empty()) {
                rows.push(cells);
            }
        }
        if !rows.is_empty() {
            found.push((sheet.attribute("name").unwrap_or_default().to_string(), rows, cut));
        }
    }
    if found.len() == 1 {
        let (_, rows, cut) = found.pop()?;
        return Some(table_of(rows, cut));
    }
    let mut cut = false;
    let mut out = String::new();
    for (name, rows, more) in &found {
        cut |= *more || rows.len() > ROWS_EACH;
        let rows: Vec<Vec<String>> =
            rows.iter().take(ROWS_EACH).map(|row| row.iter().map(|cell| plain(cell)).collect()).collect();
        out.push_str(&format!("## {}\n{}", plain(name), grid(&rows)));
    }
    let mut shown = (!out.is_empty()).then(|| markdown(out.trim()))?;
    if cut {
        shown.note = Some(first_part());
    }
    Some(shown)
}

/// A notebook keeps its text as one string, or as one for each line.
fn joined(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// `text` between fences longer than any in it.
fn fenced(language: &str, text: &str) -> String {
    let longest = text.lines().map(|line| line.trim_start().chars().take_while(|c| *c == '`').count()).max();
    let fence = "`".repeat(longest.unwrap_or(0).max(2) + 1);
    format!("{fence}{language}\n{}\n{fence}\n\n", text.trim_end())
}

/// `text` without the colours a terminal would show.
fn without_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            while chars.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
        }
    }
    out
}

fn notebook(bytes: &[u8]) -> Option<Preview> {
    let book: Value = serde_json::from_slice(bytes).ok()?;
    let language = book.pointer("/metadata/language_info/name").or_else(|| book.pointer("/metadata/kernelspec/language"));
    let language = language.and_then(Value::as_str).filter(|name| name.chars().all(char::is_alphanumeric));
    let language = language.unwrap_or("python");
    let mut out = String::new();
    for cell in book.get("cells")?.as_array()? {
        let source = joined(cell.get("source"));
        match cell.get("cell_type").and_then(Value::as_str) {
            Some("markdown") => out.push_str(&format!("{}\n\n", source.trim())),
            Some("code") if !source.trim().is_empty() => out.push_str(&fenced(language, &source)),
            _ => {}
        }
        for output in cell.get("outputs").and_then(Value::as_array).into_iter().flatten() {
            let text = match output.get("output_type").and_then(Value::as_str) {
                Some("stream") => joined(output.get("text")),
                Some("error") => {
                    let steps = output.get("traceback").and_then(Value::as_array);
                    let steps: Vec<&str> = steps.into_iter().flatten().filter_map(Value::as_str).collect();
                    match steps.is_empty() {
                        false => steps.join("\n"),
                        true => joined(output.get("evalue")),
                    }
                }
                _ => {
                    let data = |kind: &str| output.get("data").and_then(|data| data.get(kind));
                    match data("text/markdown") {
                        Some(words) => {
                            out.push_str(&format!("{}\n\n", joined(Some(words)).trim()));
                            continue;
                        }
                        None => joined(data("text/plain")),
                    }
                }
            };
            let text = without_colours(&text);
            let mut lines: Vec<&str> = text.trim_end().lines().take(OUTPUT_LINES + 1).collect();
            if lines.len() > OUTPUT_LINES {
                lines[OUTPUT_LINES] = "…";
            }
            if !lines.is_empty() {
                out.push_str(&fenced("text", &lines.join("\n")));
            }
        }
    }
    Some(markdown(out.trim()))
}

#[cfg(test)]
#[path = "office_tests.rs"]
mod tests;
