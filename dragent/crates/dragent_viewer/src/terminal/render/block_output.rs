//! Interactive block output — links, `ls` entries, tooltips (ported from ConsolePane).

use once_cell::sync::Lazy;
use regex::Regex;

use crate::console::escape_parse::ColoredLine;

use super::block_render_context::sanitize_terminal_url;

pub static URL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"https?://[^\s]+").expect("valid url regex"));

pub static MARKDOWN_LINK_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[([^\]]+)\]\((https?://[^\)]+)\)").expect("valid markdown link regex")
});

// Quotes give paths containing spaces an unambiguous end. Detect the full
// path before the bare-path fallback, including when its text soft-wraps.
static QUOTED_PATH_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r#""((?:(?:~|\.{1,2})?/|[A-Za-z]:[\\/]|https?://)[^"\r\n]+)""#,
        "|",
        r#"'((?:(?:~|\.{1,2})?/|[A-Za-z]:[\\/]|https?://)[^'\r\n]+)'"#,
    ))
    .expect("valid quoted path regex")
});

/// Matches things that look like a file-system path in arbitrary terminal
/// output: a `dir/file.ext`-style relative path, a `dir/sub/` folder (the
/// trailing slash is what tells it apart from prose like "and/or"), an
/// absolute/home path, or a bare filename with a recognized source/config
/// extension — each optionally followed by a `:line` or `:line:col` suffix
/// (compiler/stack-trace style). A fast pre-filter only; see
/// `find_terminal_links` for the token-boundary check and
/// `resolve_terminal_path` for resolution.
pub static FILE_PATH_REGEX: Lazy<Regex> = Lazy::new(|| {
    // A name, and a folder's: `[id]`, `[[...all]]` and `(group)` are routes.
    let name = r"(?:[\w.\-@+$]|\[{1,2}[\w.\-]+\]{1,2})+";
    // `…` stands for folders left out.
    let folders = format!(r"(?:(?:{name}|\([\w.\-]+\)|…)/)");
    let line = r"(?::\d+(?:[:\-]\d+)?)?";
    let rooted = format!(r"(?:~|\.{{1,2}})?/(?:{folders}+(?:{name})?|{name}){line}");
    let relative = format!(r"{folders}+(?:{name})?\.[A-Za-z0-9]{{1,10}}{line}");
    let known = format!(r"{folders}*(?:{WHOLE_NAMES})\b{line}");
    let unmarked = format!(r"{folders}+(?:LICENSE|README|CHANGELOG|NOTICE|CODEOWNERS)\b{line}");
    let bare = format!(r"\b{name}\.(?:{EXTENSIONS}){line}\b");
    Regex::new(&format!("{rooted}|{known}|{unmarked}|{relative}|{folders}+|{bare}"))
        .expect("valid file path regex")
});

/// Files known by their whole name.
const WHOLE_NAMES: &str = concat!(
    r"Makefile|Dockerfile|Gemfile|Rakefile|Procfile|[Jj]ustfile|Jenkinsfile|Vagrantfile|Brewfile|Podfile|",
    r"\.env(?:\.\w+)*|\.(?:gitignore|gitattributes|gitmodules|dockerignore|npmrc|nvmrc|editorconfig|",
    r"prettierrc|prettierignore|eslintrc|eslintignore|babelrc|zshrc|bashrc|bash_profile|profile)",
);

/// Endings that make a name on its own a file.
const EXTENSIONS: &str = concat!(
    "rs|tsx|ts|jsx|jsonc|json5|jsonl|json|js|mjs|cjs|mts|cts|pyi|py|ipynb|go|rb|rake|php|java|kts|kt|scala|groovy|gradle|",
    "swift|dart|cc|cpp|cxx|cs|hpp|hh|c|h|yaml|yml|toml|ini|cfg|conf|mdx|md|rst|adoc|tex|html|htm|css|scss|sass|less|",
    "sh|bash|zsh|fish|ps1|bat|sql|proto|prisma|xml|txt|log|csv|tsv|lock|vue|svelte|astro|lua|exs|ex|hs|cljs|clj|zig|nim|sol|",
    "graphql|gql|tfvars|tf|hcl|plist|wasm|png|jpeg|jpg|gif|svg|webp|avif|ico|bmp|tiff|pdf|docx|xlsx|pptx|zip|mp4|mov|webm|mp3|wav|woff2|woff|ttf|otf",
);

/// A link-like span detected in terminal text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalLinkKind {
    Url(String),
    FilePath {
        /// The raw matched text, including any `:line:col` suffix — this is
        /// what gets resolved against a block's cwd when opened.
        raw: String,
        line: Option<u32>,
        column: Option<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLinkMatch {
    pub start: usize,
    pub end: usize,
    pub kind: TerminalLinkKind,
}

/// Split a `path[:line[:col]]` match into its path and optional position.
/// Of a stretch, `a.rs:12-40` or `a.rs#L12-L40`, that is its first line.
pub fn split_path_suffix(raw: &str) -> (&str, Option<u32>, Option<u32>) {
    if let Some((path, place)) = raw.rsplit_once("#L") {
        let first: String = place.chars().take_while(char::is_ascii_digit).collect();
        let rest = place[first.len()..].trim_start_matches(|c: char| matches!(c, 'L' | 'C' | '-') || c.is_ascii_digit());
        if let (Ok(line), true) = (first.parse(), rest.is_empty()) {
            return (path, Some(line), None);
        }
    }
    let raw = match raw.rsplit_once('-') {
        Some((before, last)) if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) => {
            let line = before.rsplit_once(':').map(|(_, line)| line);
            let stretch = line.is_some_and(|line| !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()));
            if stretch { before } else { raw }
        }
        _ => raw,
    };
    let mut parts = raw.rsplitn(3, ':');
    let last = parts.next().unwrap_or(raw);
    let Ok(last_num) = last.parse::<u32>() else {
        return (raw, None, None);
    };
    let Some(mid) = parts.next() else {
        return (raw, None, None);
    };
    if let Ok(mid_num) = mid.parse::<u32>() {
        if let Some(path) = parts.next() {
            return (path, Some(mid_num), Some(last_num));
        }
    }
    let path_len = raw.len() - last.len() - 1;
    (&raw[..path_len], Some(last_num), None)
}

/// The path a `file://` address names, or `None` for anything else.
pub fn file_address_path(address: &str) -> Option<String> {
    let rest = address.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let mut bytes = Vec::with_capacity(path.len());
    let mut left = path.as_bytes();
    while let Some((&byte, after)) = left.split_first() {
        let code = (byte == b'%').then(|| after.get(..2)).flatten();
        let code = code.and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        (left, _) = match code {
            Some(code) => (&after[2..], bytes.push(code)),
            None => (after, bytes.push(byte)),
        };
    }
    String::from_utf8(bytes).ok()
}

/// A match of [`FILE_PATH_REGEX`].
struct PathMatch<'a> {
    at: usize,
    text: &'a str,
}

impl<'a> PathMatch<'a> {
    fn start(&self) -> usize {
        self.at
    }
    fn end(&self) -> usize {
        self.at + self.text.len()
    }
    fn as_str(&self) -> &'a str {
        self.text
    }
}

/// Every match of [`FILE_PATH_REGEX`], a word at a time. A path has no spaces,
/// so the matches are the same, and most words can't be one. It matters: over
/// text with any letter outside ASCII, a dash or an arrow in a long reply, the
/// regex can't use its fast engine and takes a hundred times longer.
fn file_paths(text: &str) -> impl Iterator<Item = PathMatch<'_>> {
    text.split_whitespace()
        .filter(|word| word.contains(['/', '.']) || word.contains("file"))
        .flat_map(move |word| {
            let from = word.as_ptr() as usize - text.as_ptr() as usize;
            FILE_PATH_REGEX
                .find_iter(word)
                .map(move |found| PathMatch { at: from + found.start(), text: found.as_str() })
        })
}

/// Find URL, Markdown-link, and file-path matches in `text`, in priority
/// order (Markdown links, then bare URLs, then file paths), skipping any
/// span already claimed by a higher-priority match.
pub fn find_terminal_links(text: &str) -> Vec<TerminalLinkMatch> {
    let mut matches: Vec<TerminalLinkMatch> = Vec::new();
    let mut claimed: Vec<std::ops::Range<usize>> = Vec::new();

    for caps in QUOTED_PATH_REGEX.captures_iter(text) {
        let whole = caps.get(0).unwrap();
        let path = caps.get(1).or_else(|| caps.get(2)).unwrap();
        let (_, line, column) = split_path_suffix(path.as_str());
        claimed.push(whole.start()..whole.end());
        matches.push(TerminalLinkMatch {
            start: path.start(),
            end: path.end(),
            kind: if path.as_str().starts_with("https://") || path.as_str().starts_with("http://") {
                TerminalLinkKind::Url(path.as_str().to_string())
            } else {
                TerminalLinkKind::FilePath {
                    raw: path.as_str().to_string(),
                    line,
                    column,
                }
            },
        });
    }

    for caps in MARKDOWN_LINK_REGEX.captures_iter(text) {
        let whole = caps.get(0).unwrap();
        let url = caps
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        claimed.push(whole.start()..whole.end());
        matches.push(TerminalLinkMatch {
            start: whole.start(),
            end: whole.end(),
            kind: TerminalLinkKind::Url(url),
        });
    }

    for mat in URL_REGEX.find_iter(text) {
        if claimed
            .iter()
            .any(|r| r.start < mat.end() && mat.start() < r.end)
        {
            continue;
        }
        let url = sanitize_terminal_url(mat.as_str());
        claimed.push(mat.start()..mat.end());
        matches.push(TerminalLinkMatch {
            start: mat.start(),
            end: mat.end(),
            kind: TerminalLinkKind::Url(url),
        });
    }

    for mat in file_paths(text) {
        // The full stop of a sentence isn't the file's.
        let raw = match mat.as_str().trim_end_matches('.') {
            "" => mat.as_str(),
            cut if cut.ends_with('/') => mat.as_str(),
            cut => cut,
        };
        let end = mat.start() + raw.len();
        if raw == "console.log" {
            continue;
        }
        if claimed
            .iter()
            .any(|r| r.start < mat.end() && mat.start() < r.end)
        {
            continue;
        }
        // A path starts at a token boundary. Without this, when the leading
        // relative form fails to match (e.g. a row cut off before the
        // extension), the absolute form would match from the first `/` in
        // the middle of the word — `dragent/crates/x` becoming `/crates/x`.
        if text[..mat.start()]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/' | '~'))
        {
            continue;
        }
        // …and ends at one: the folder form must not claim the `dir/` prefix
        // of a longer word (`and/` in "and/or", or `a/b/` of a cut-off
        // `a/b/file`). A trailing `.` is allowed — it's sentence punctuation.
        if text[mat.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/'))
        {
            continue;
        }
        let (path, line, column) = split_path_suffix(raw);
        if path.is_empty() {
            continue;
        }
        matches.push(TerminalLinkMatch {
            start: mat.start(),
            end,
            kind: TerminalLinkKind::FilePath {
                raw: raw.to_string(),
                line,
                column,
            },
        });
    }

    matches.sort_by_key(|m| m.start);
    matches
}

/// Resolve a raw terminal file-path match (as captured by
/// [`FILE_PATH_REGEX`]/[`split_path_suffix`]) against a block's cwd. Expands
/// `~`, leaves absolute paths untouched, and joins everything else onto
/// `cwd`. Does not touch the filesystem — callers decide how to handle a
/// path that doesn't actually exist.
pub fn resolve_terminal_path(raw_path: &str, cwd: &std::path::Path) -> std::path::PathBuf {
    use std::path::PathBuf;
    if let Some(home_relative) = raw_path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(home_relative);
        }
    }
    let candidate = PathBuf::from(raw_path);
    if candidate.is_absolute() {
        candidate
    } else {
        cwd.join(candidate)
    }
}

/// The string a link opens: the URL itself, or the raw matched path text
/// (including any `:line:col` suffix).
pub fn link_target(kind: &TerminalLinkKind) -> String {
    match kind {
        TerminalLinkKind::Url(url) => url.clone(),
        TerminalLinkKind::FilePath { raw, .. } => raw.clone(),
    }
}

/// Upper bound on how many soft-wrapped rows are joined into one logical
/// line for link detection, so a pathological never-ending wrapped line
/// can't make every hover scan the whole block.
const MAX_WRAPPED_RUN: usize = 64;

/// A quoted path on a card row has a fixed, repeated gutter. Removing only
/// that exact prefix preserves literal spaces in the path itself.
fn card_path_prefix(text: &str) -> Option<(&str, char)> {
    let rail = text.find('│')?;
    if !text[..rail].chars().all(char::is_whitespace) {
        return None;
    }
    let tail = &text[rail + '│'.len_utf8()..];
    let value = tail.trim_start_matches(' ');
    let quote = value.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let path = &value[quote.len_utf8()..];
    if !(path.starts_with('/')
        || path.starts_with("~/")
        || path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with("https://")
        || path.starts_with("http://")
        || path
            .as_bytes()
            .get(1..3)
            .is_some_and(|v| v == b":/" || v == b":\\"))
    {
        return None;
    }
    Some((&text[..text.len() - value.len()], quote))
}

fn card_path_bounds(lines: &[ColoredLine], idx: usize) -> Option<(usize, usize)> {
    for first in (idx.saturating_sub(MAX_WRAPPED_RUN)..=idx).rev() {
        let text = lines.get(first)?.plain_text();
        let Some((prefix, quote)) = card_path_prefix(&text) else {
            continue;
        };
        // This row must actually start a multi-row quoted value.
        if text[prefix.len() + quote.len_utf8()..].contains(quote) {
            continue;
        }
        for last in first + 1..lines.len().min(first + MAX_WRAPPED_RUN + 1) {
            let row = lines[last].plain_text();
            let content = if lines[last - 1].wrapped {
                row.as_str()
            } else if let Some(content) = row.strip_prefix(prefix) {
                content
            } else {
                break;
            };
            if content.contains(quote) {
                if idx <= last {
                    return Some((first, last));
                }
                break;
            }
        }
    }
    None
}

/// `[first, last]` indices of the soft-wrap run containing `idx`: rows the
/// terminal auto-wrapped (no real newline) belong to the same logical line.
pub fn wrapped_run_bounds(lines: &[ColoredLine], idx: usize) -> (usize, usize) {
    if let Some(bounds) = card_path_bounds(lines, idx) {
        return bounds;
    }
    let mut first = idx;
    while first > 0 && lines[first - 1].wrapped && idx - first < MAX_WRAPPED_RUN {
        first -= 1;
    }
    let mut last = idx;
    while last + 1 < lines.len() && lines[last].wrapped && last - first < MAX_WRAPPED_RUN {
        last += 1;
    }
    (first, last)
}

/// A link found in a soft-wrap run, located as `(line index, char index)`
/// pairs. `end` is exclusive and sits on the line holding the link's last
/// character, so a path that wraps has `start.0 < end.0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunLink {
    pub kind: TerminalLinkKind,
    pub start: (usize, usize),
    pub end: (usize, usize),
    /// Actual text segments; gutter/indent cells are never interactive.
    pub segments: Vec<(usize, usize, usize)>,
}

/// Detect links across `lines[first..=last]` joined as one logical line, so
/// a path the terminal wrapped mid-way is found whole instead of as two
/// unrelated fragments.
pub fn find_links_in_run(lines: &[ColoredLine], first: usize, last: usize) -> Vec<RunLink> {
    let mut joined = String::new();
    let mut line_starts: Vec<usize> = Vec::with_capacity(last + 1 - first);
    let mut chars = 0usize;
    let first_text = lines[first].plain_text();
    let prefix = card_path_prefix(&first_text).map(|(prefix, _)| prefix.to_string());
    let mut skipped = Vec::new();
    let mut lengths = Vec::new();
    for (index, line) in lines[first..=last].iter().enumerate() {
        line_starts.push(chars);
        let full = line.plain_text();
        let text = if index > 0 && !lines[first + index - 1].wrapped {
            prefix
                .as_deref()
                .and_then(|prefix| full.strip_prefix(prefix))
                .unwrap_or(&full)
        } else {
            &full
        };
        skipped.push(full.chars().count() - text.chars().count());
        lengths.push(text.chars().count());
        chars += text.chars().count();
        joined.push_str(text);
    }
    let locate = |char_idx: usize| -> (usize, usize) {
        let i = line_starts
            .partition_point(|&s| s <= char_idx)
            .saturating_sub(1);
        (first + i, skipped[i] + char_idx - line_starts[i])
    };
    // OSC 8 spans first: the app declared these links explicitly, so they
    // win over text-pattern detection. Consecutive spans sharing a URI
    // (including across a soft wrap) form one link.
    let mut osc8_links: Vec<RunLink> = Vec::new();
    let mut claimed_joined: Vec<(usize, usize)> = Vec::new();
    {
        let mut current: Option<(String, Vec<(usize, usize, usize)>)> = None;
        let flush = |current: &mut Option<(String, Vec<(usize, usize, usize)>)>,
                     links: &mut Vec<RunLink>| {
            if let Some((uri, segments)) = current.take() {
                if let (Some(&(sl, sc, _)), Some(&(el, _, ec))) =
                    (segments.first(), segments.last())
                {
                    links.push(RunLink {
                        kind: TerminalLinkKind::Url(uri),
                        start: (sl, sc),
                        end: (el, ec),
                        segments,
                    });
                }
            }
        };
        for (index, line) in lines[first..=last].iter().enumerate() {
            let mut char_cursor = 0usize;
            for span in &line.spans {
                let span_chars = span.text.chars().count();
                let span_start = char_cursor;
                char_cursor += span_chars;
                let Some(link) = &span.hyperlink else {
                    flush(&mut current, &mut osc8_links);
                    continue;
                };
                if link.uri.is_empty() || span_chars == 0 {
                    flush(&mut current, &mut osc8_links);
                    continue;
                }
                let continues = current.as_ref().is_some_and(|(uri, _)| uri == &link.uri);
                if !continues {
                    flush(&mut current, &mut osc8_links);
                    current = Some((link.uri.clone(), Vec::new()));
                }
                let segments = &mut current.as_mut().unwrap().1;
                let seg_start = span_start;
                let seg_end = span_start + span_chars;
                match segments.last_mut() {
                    Some(last_seg) if last_seg.0 == first + index && last_seg.2 == seg_start => {
                        last_seg.2 = seg_end;
                    }
                    _ => segments.push((first + index, seg_start, seg_end)),
                }
                let joined_start = line_starts[index] + seg_start.saturating_sub(skipped[index]);
                let joined_end = line_starts[index] + seg_end.saturating_sub(skipped[index]);
                if joined_end > joined_start {
                    claimed_joined.push((joined_start, joined_end));
                }
            }
        }
        flush(&mut current, &mut osc8_links);
    }
    let mut links: Vec<RunLink> = osc8_links;
    links.extend(
        find_terminal_links(&joined)
            .into_iter()
            .filter(|found| found.end > found.start)
            .filter(|found| {
                let start_char = joined[..found.start].chars().count();
                let end_char = start_char + joined[found.start..found.end].chars().count();
                !claimed_joined
                    .iter()
                    .any(|&(s, e)| start_char < e && s < end_char)
            })
            .map(|found| {
                let start_char = joined[..found.start].chars().count();
                let end_char = start_char + joined[found.start..found.end].chars().count();
                let (end_line, last_char) = locate(end_char - 1);
                RunLink {
                    kind: found.kind,
                    start: locate(start_char),
                    end: (end_line, last_char + 1),
                    segments: line_starts
                        .iter()
                        .enumerate()
                        .filter_map(|(index, &start)| {
                            let left = start_char.max(start);
                            let right = end_char.min(start + lengths[index]);
                            (left < right).then(|| {
                                (
                                    first + index,
                                    skipped[index] + left - start,
                                    skipped[index] + right - start,
                                )
                            })
                        })
                        .collect(),
                }
            })
            .collect::<Vec<_>>(),
    );
    links
}

/// A link on a full-screen app's grid, as `(row, start_col, end_col)`
/// terminal-column segments — more than one when the link continues onto
/// following rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridLink {
    pub kind: TerminalLinkKind,
    pub segments: Vec<(usize, usize, usize)>,
}

/// Most rows one grid link may span.
const MAX_GRID_LINK_ROWS: usize = 8;
/// A row whose content ends this close to the right edge is "full": the app
/// broke it for width, not because the text ended.
const GRID_EDGE_MARGIN_COLS: usize = 6;

fn is_link_continuation_char(c: char) -> bool {
    c.is_alphanumeric() || "/._-~%?=&#:+@".contains(c)
}

/// Box-drawing / block glyphs TUIs use as gutters and borders (`│`, `▌`).
fn is_gutter_glyph(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259F}' | '|' | '>')
}

/// Char index where a continuation row's text starts: past its indent and
/// an optional gutter glyph (Codex/Claude Code indent or border wrapped text).
fn continuation_start(chars: &[char]) -> usize {
    let mut i = chars.iter().take_while(|c| c.is_whitespace()).count();
    if chars.get(i).copied().is_some_and(is_gutter_glyph)
        && chars.get(i + 1).is_none_or(|c| c.is_whitespace())
    {
        i += 1;
        i += chars[i..].iter().take_while(|c| c.is_whitespace()).count();
    }
    i
}

/// Char index just past a row's content: trailing blanks and a right-hand
/// border glyph are not part of the text.
fn content_end(chars: &[char]) -> usize {
    let mut end = chars.len();
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if end > 0 && is_gutter_glyph(chars[end - 1]) && end >= 2 && chars[end - 2].is_whitespace() {
        end -= 1;
        while end > 0 && chars[end - 1].is_whitespace() {
            end -= 1;
        }
    }
    end
}

/// Could row `r`'s text continue on row `r + 1`? Structural only: the
/// terminal soft-wrapped it, or it ends mid-token and the next row resumes
/// with a token. Whether a specific link really crosses is decided later.
fn grid_rows_may_join(lines: &[String], wrapped: &[bool], r: usize) -> bool {
    if wrapped.get(r).copied().unwrap_or(false) {
        return true;
    }
    let (Some(this), Some(next)) = (lines.get(r), lines.get(r + 1)) else {
        return false;
    };
    let this: Vec<char> = this.chars().collect();
    let end = content_end(&this);
    if end == 0 || !is_link_continuation_char(this[end - 1]) {
        return false;
    }
    let next: Vec<char> = next.chars().collect();
    next.get(continuation_start(&next))
        .copied()
        .is_some_and(is_link_continuation_char)
}

/// The link under `(row, col)` on a full-screen app's grid (Codex, Claude
/// Code, vim …). These apps wrap long text themselves — a path is split with
/// a real line break and the next row often starts with an indent or gutter —
/// so the terminal's soft-wrap flag alone would cut the link in half. A row
/// break inside a link is accepted when the terminal soft-wrapped it, when
/// the joined path exists on disk, or when the row is full (the app broke it
/// for width) — unless the part before the break is itself an existing file,
/// which means the next row is unrelated text.
pub fn grid_link_at(
    lines: &[String],
    wrapped: &[bool],
    cols: usize,
    cwd: Option<&std::path::Path>,
    row: usize,
    col: usize,
) -> Option<GridLink> {
    use super::grid_metrics::{char_index_at_terminal_column, terminal_column_at_char_index};

    let row_text = lines.get(row)?;
    let char_col = char_index_at_terminal_column(row_text, col);
    let is_wrapped = |r: usize| wrapped.get(r).copied().unwrap_or(false);

    // Joined text of rows `first..=last`, with each row's piece located as
    // (row, char start in row, char start in joined, char len).
    let build = |first: usize, last: usize| {
        let mut pieces: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut joined = String::new();
        let mut joined_chars = 0usize;
        for r in first..=last {
            let chars: Vec<char> = lines[r].chars().collect();
            let start = if r == first || is_wrapped(r - 1) {
                0
            } else {
                continuation_start(&chars)
            };
            let end = if r == last || is_wrapped(r) {
                chars.len()
            } else {
                content_end(&chars)
            }
            .max(start);
            joined.extend(&chars[start..end]);
            pieces.push((r, start, joined_chars, end - start));
            joined_chars += end - start;
        }
        (joined, pieces)
    };
    // The link covering the pointer in a joined run: (kind, start, end) in
    // joined chars.
    let link_in = |joined: &str, pieces: &[(usize, usize, usize, usize)]| {
        let &(_, row_start, row_joined, row_len) = pieces.iter().find(|p| p.0 == row)?;
        if char_col < row_start || char_col >= row_start + row_len {
            return None;
        }
        let pointer = row_joined + (char_col - row_start);
        find_terminal_links(joined).into_iter().find_map(|f| {
            let s = joined[..f.start].chars().count();
            let e = s + joined[f.start..f.end].chars().count();
            (pointer >= s && pointer < e).then_some((f.kind, s, e))
        })
    };
    // Is an app-made break after row `above`, inside a link spanning
    // `[link_start, link_end)` whose first `head_len` chars sit above the
    // break, a real continuation?
    let confirm_break = |above: usize, kind: &TerminalLinkKind, head: &str| {
        if is_wrapped(above) {
            return true;
        }
        let chars: Vec<char> = lines[above].chars().collect();
        let row_is_full = terminal_column_at_char_index(&lines[above], content_end(&chars))
            + GRID_EDGE_MARGIN_COLS
            >= cols;
        match (kind, cwd) {
            (TerminalLinkKind::FilePath { raw, .. }, Some(cwd)) => {
                let (whole, _, _) = split_path_suffix(raw);
                let (head, _, _) = split_path_suffix(head);
                if resolve_terminal_path(whole, cwd).exists() {
                    true
                } else if !head.is_empty() && resolve_terminal_path(head, cwd).is_file() {
                    false
                } else {
                    row_is_full
                }
            }
            _ => row_is_full,
        }
    };

    let (mut first, mut last) = (row, row);
    let (joined, pieces) = build(first, last);
    let (mut kind, mut link_start, mut link_end) = link_in(&joined, &pieces)?;
    let mut pieces = pieces;
    loop {
        let mut grew = false;
        let run_chars: usize = pieces.iter().map(|p| p.3).sum();
        // Downward: the link runs to the end of the last row.
        if link_end == run_chars
            && last + 1 < lines.len()
            && last + 1 - first < MAX_GRID_LINK_ROWS
            && grid_rows_may_join(lines, wrapped, last)
        {
            let (j, p) = build(first, last + 1);
            let boundary = p.last().map_or(0, |x| x.2);
            if let Some((k, s, e)) = link_in(&j, &p) {
                let head: String = j.chars().skip(s).take(boundary.saturating_sub(s)).collect();
                if s == link_start && e > boundary && confirm_break(last, &k, &head) {
                    (kind, link_start, link_end, pieces) = (k, s, e, p);
                    last += 1;
                    grew = true;
                }
            }
        }
        // Upward: the link starts at the beginning of the first row's text
        // (past any indent/gutter, which the first row's piece still holds).
        let first_chars: Vec<char> = lines[first].chars().collect();
        if link_start == continuation_start(&first_chars)
            && first > 0
            && last + 1 - first < MAX_GRID_LINK_ROWS
            && grid_rows_may_join(lines, wrapped, first - 1)
        {
            let (j, p) = build(first - 1, last);
            let boundary = p.get(1).map_or(0, |x| x.2);
            if let Some((k, s, e)) = link_in(&j, &p) {
                let head: String = j.chars().skip(s).take(boundary.saturating_sub(s)).collect();
                if s < boundary && confirm_break(first - 1, &k, &head) {
                    (kind, link_start, link_end, pieces) = (k, s, e, p);
                    first -= 1;
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }

    let segments = pieces
        .iter()
        .filter_map(|&(r, rs, js, len)| {
            let a = link_start.max(js);
            let b = link_end.min(js + len);
            (a < b).then(|| {
                let text = &lines[r];
                (
                    r,
                    terminal_column_at_char_index(text, rs + a - js),
                    terminal_column_at_char_index(text, rs + b - js),
                )
            })
        })
        .collect();
    Some(GridLink { kind, segments })
}

#[cfg(test)]
mod link_detect_tests {

    fn grid(rows: &[&str], cols: usize) -> Vec<String> {
        rows.iter().map(|r| format!("{r:<cols$}")).collect()
    }

    #[test]
    fn paths_are_the_same_a_word_at_a_time_as_over_the_whole_text() {
        let text = "See src/main.rs:12:4 — “crates/ui/” → Makefile, (group)/[id]/page.tsx and/or ./run.sh. \
            é.rs café.ts -foo.rs x…/deep/file.go\tDockerfile\n~/.zshrc /etc/hosts … .env.local README a/README, \
            e.g. v1.2.3 @scope/pkg.json `lib.rs`\u{a0}justfile; 日本/語.md 日本語.md profile .gitignore";
        let whole: Vec<_> = FILE_PATH_REGEX.find_iter(text).map(|m| (m.start(), m.as_str())).collect();
        let words: Vec<_> = file_paths(text).map(|m| (m.start(), m.as_str())).collect();
        assert_eq!(whole, words);
        assert!(whole.len() > 15, "{whole:?}");
    }

    #[test]
    fn codex_style_hard_wrapped_path_is_one_link_from_both_rows() {
        // Codex breaks a long path with a real newline and indents the rest.
        let cols = 40;
        let lines = grid(
            &[
                "• Edited /Users/me/dev/dragent/crates/dr",
                "  agent_viewer/src/render/block.rs:12",
                "  next paragraph",
            ],
            cols,
        );
        let wrapped = vec![false; lines.len()];
        for (row, col) in [(0, 12), (0, 38), (1, 4), (1, 30)] {
            let link = grid_link_at(&lines, &wrapped, cols, None, row, col)
                .unwrap_or_else(|| panic!("no link at {row},{col}"));
            assert_eq!(
                link_target(&link.kind),
                "/Users/me/dev/dragent/crates/dragent_viewer/src/render/block.rs:12"
            );
            assert_eq!(link.segments.len(), 2, "{:?}", link.segments);
            assert_eq!(link.segments[0], (0, 9, 40));
            assert_eq!(link.segments[1], (1, 2, 37));
        }
    }

    #[test]
    fn gutter_glyph_before_continuation_is_skipped() {
        let cols = 31;
        let lines = grid(
            &["│ see https://example.com/a/b/c", "│ /d/e/f?x=1 done"],
            cols,
        );
        let link = grid_link_at(&lines, &[false, false], cols, None, 1, 4).expect("link");
        assert_eq!(
            link_target(&link.kind),
            "https://example.com/a/b/c/d/e/f?x=1"
        );
    }

    #[test]
    fn short_row_ending_in_a_path_does_not_swallow_the_next_line() {
        // Not full width: the app ended the line, it did not wrap it.
        let cols = 80;
        let lines = grid(&["Updated src/main.rs", "and then ran tests"], cols);
        let link = grid_link_at(&lines, &[false, false], cols, None, 0, 10).expect("link");
        assert_eq!(link_target(&link.kind), "src/main.rs");
        assert_eq!(link.segments, vec![(0, 8, 19)]);
        assert!(grid_link_at(&lines, &[false, false], cols, None, 1, 2).is_none());
    }

    #[test]
    fn existing_file_before_the_break_stops_the_join() {
        let dir = std::env::temp_dir().join(format!("dragent-gridlink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "").unwrap();
        let cols = 12;
        // Full row, but `a.rs` exists on its own and `a.rsnext` does not.
        let lines = grid(&["see ./a.rs", "next"], cols);
        let link = grid_link_at(&lines, &[false, false], 10, Some(&dir), 0, 6).expect("link");
        assert_eq!(link_target(&link.kind), "./a.rs");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn terminal_soft_wrap_joins_without_checks() {
        let cols = 20;
        let lines = vec![
            "x /very/long/path/t".to_string(),
            "hat/wraps.rs".to_string(),
        ];
        let link = grid_link_at(&lines, &[true, false], cols, None, 1, 3).expect("link");
        assert_eq!(link_target(&link.kind), "/very/long/path/that/wraps.rs");
    }

    use super::*;

    /// End to end through a real emulator: a path longer than the terminal
    /// is wide must be found whole from any of its rows, exactly as the hover
    /// path does it (`wrapped_run_bounds` + `find_links_in_run`).
    #[test]
    fn emulator_wrapped_path_is_one_link_from_every_row() {
        let theme = crate::theme::Theme::dark();
        let path =
            "/Users/me/dev/dragent/crates/dragent_viewer/src/terminal/render/block_output.rs";
        for cols in [20usize, 33, 40, 80] {
            let mut emu = dragent_terminal::Emulator::new(40, cols);
            emu.feed(format!("error at {path}:12:4 here\r\nnext line\r\n").as_bytes());
            let lines = crate::console::escape_parse::snapshot_emulator_lines(&emu, &theme);
            let rows: Vec<String> = lines.iter().map(|l| l.plain_text()).collect();
            let flags: Vec<bool> = lines.iter().map(|l| l.wrapped).collect();
            for idx in 0..lines.len() {
                let (first, last) = wrapped_run_bounds(&lines, idx);
                let links = find_links_in_run(&lines, first, last);
                if rows[idx].trim() == "next line" {
                    continue;
                }
                let targets: Vec<String> = links.iter().map(|l| link_target(&l.kind)).collect();
                assert!(
                    targets.iter().any(|t| t.starts_with(path)),
                    "cols={cols} row={idx} rows={rows:?} wrapped={flags:?} targets={targets:?}"
                );
            }
        }
    }
    use crate::console::escape_parse::TextSpan;

    fn line(text: &str, wrapped: bool) -> ColoredLine {
        ColoredLine {
            wrapped,
            spans: vec![TextSpan {
                hyperlink: None,
                text: text.to_string(),
                color: None,
                bg: None,
                flags: 0,
                underline_color: None,
            }],
        }
    }

    #[test]
    fn osc8_spans_are_links_with_the_printed_uri() {
        use crate::console::escape_parse::SemanticHyperlink;
        let mut linked = line("docs page", false);
        linked.spans[0].hyperlink = Some(SemanticHyperlink {
            id: "d1".into(),
            uri: "https://example.com/docs".into(),
        });
        let lines = vec![line("see ", false), linked];
        // Not one run (no wrap): detect per row as the painter does.
        let links = find_links_in_run(&lines, 1, 1);
        assert_eq!(links.len(), 1);
        assert_eq!(link_target(&links[0].kind), "https://example.com/docs");
        assert_eq!(links[0].segments, vec![(1, 0, 9)]);
        assert_eq!(links[0].start, (1, 0));

        // Wrapped OSC 8 text is one link across both rows, and the regex
        // does not also claim the URI-looking text inside it.
        let mut first = line("click https://exa", true);
        first.spans[0].hyperlink = Some(SemanticHyperlink {
            id: "w".into(),
            uri: "https://target.example/x".into(),
        });
        let mut second = line("mple.com here", false);
        second.spans[0].hyperlink = first.spans[0].hyperlink.clone();
        let lines = vec![first, second];
        let links = find_links_in_run(&lines, 0, 1);
        assert_eq!(links.len(), 1, "links: {links:?}");
        assert_eq!(link_target(&links[0].kind), "https://target.example/x");
        assert_eq!(links[0].segments, vec![(0, 0, 17), (1, 0, 13)]);
    }

    #[test]
    fn wrapped_run_bounds_joins_only_soft_wrapped_rows() {
        let lines = vec![
            line("unrelated", false),
            line("dragent/app/src/agent/pipe", true),
            line("line/stream.rs", false),
            line("next", false),
        ];
        assert_eq!(wrapped_run_bounds(&lines, 1), (1, 2));
        assert_eq!(wrapped_run_bounds(&lines, 2), (1, 2));
        assert_eq!(wrapped_run_bounds(&lines, 0), (0, 0));
        assert_eq!(wrapped_run_bounds(&lines, 3), (3, 3));
    }

    #[test]
    fn path_split_by_a_soft_wrap_is_detected_whole() {
        let lines = vec![
            line("dragent/app/src/agent/pipe", true),
            line("line/stream.rs other", false),
        ];
        let found = find_links_in_run(&lines, 0, 1);
        assert_eq!(found.len(), 1);
        assert_eq!(
            link_target(&found[0].kind),
            "dragent/app/src/agent/pipeline/stream.rs"
        );
        assert_eq!(found[0].start, (0, 0));
        assert_eq!(found[0].end, (1, "line/stream.rs".len()));
    }

    #[test]
    fn hard_newline_does_not_join_paths() {
        let lines = vec![line("dragent/app/src/a.rs", false), line("b.rs", false)];
        assert_eq!(wrapped_run_bounds(&lines, 0), (0, 0));
        let found = find_links_in_run(&lines, 0, 0);
        assert_eq!(found.len(), 1);
        assert_eq!(link_target(&found[0].kind), "dragent/app/src/a.rs");
    }

    fn only_path(text: &str) -> String {
        let found = find_terminal_links(text);
        assert_eq!(found.len(), 1, "expected one match in {text:?}: {found:?}");
        link_target(&found[0].kind)
    }

    #[test]
    fn folder_with_trailing_slash_is_matched_whole() {
        assert_eq!(
            only_path("        server/internal/execution/"),
            "server/internal/execution/"
        );
    }

    #[test]
    fn match_never_starts_mid_word() {
        // Cut off before its extension (e.g. a row that wrapped): no match,
        // rather than a truncated `/crates/...` that drops the first segment.
        let found = find_terminal_links(
            "modified:   dragent/crates/dragent_session_protocol/src/workspace_e",
        );
        assert!(found.is_empty(), "unexpected: {found:?}");
    }

    #[test]
    fn prose_slashes_are_not_folders() {
        assert!(find_terminal_links(r#"(use "git add" and/or "git commit -a")"#).is_empty());
    }

    #[test]
    fn absolute_folder_keeps_trailing_slash() {
        assert_eq!(only_path("cd /usr/local/bin/ now"), "/usr/local/bin/");
    }

    #[test]
    fn identical_paths_on_different_rows_have_distinct_starts() {
        let lines = vec![line("src/main.rs", false), line("src/main.rs", false)];
        let a = find_links_in_run(&lines, 0, 0);
        let b = find_links_in_run(&lines, 1, 1);
        assert_ne!(a[0].start, b[0].start);
    }

    #[test]
    fn split_path_suffix_handles_line_and_col() {
        assert_eq!(
            split_path_suffix("src/main.rs:42:10"),
            ("src/main.rs", Some(42), Some(10))
        );
    }

    #[test]
    fn split_path_suffix_handles_line_only() {
        assert_eq!(
            split_path_suffix("src/main.rs:42"),
            ("src/main.rs", Some(42), None)
        );
    }

    #[test]
    fn split_path_suffix_handles_no_suffix() {
        assert_eq!(
            split_path_suffix("src/main.rs"),
            ("src/main.rs", None, None)
        );
    }

    #[test]
    fn split_path_suffix_does_not_mistake_windows_drive_for_a_line_number() {
        // Not a case this codebase's paths hit (no Windows drive letters in
        // these regexes), but a numeric-looking non-suffix tail must not be
        // chopped off a path that doesn't actually have a `:line` suffix.
        assert_eq!(
            split_path_suffix("release-2024.txt"),
            ("release-2024.txt", None, None)
        );
    }

    #[test]
    fn finds_relative_path_with_slash() {
        let found = find_terminal_links("error in src/main.rs near the top");
        assert_eq!(found.len(), 1);
        assert!(
            matches!(&found[0].kind, TerminalLinkKind::FilePath { raw, .. } if raw == "src/main.rs")
        );
    }

    #[test]
    fn finds_path_with_line_and_col_suffix() {
        let found = find_terminal_links("thrown at src/lib.rs:120:5 during init");
        assert_eq!(found.len(), 1);
        match &found[0].kind {
            TerminalLinkKind::FilePath { raw, line, column } => {
                assert_eq!(raw, "src/lib.rs:120:5");
                assert_eq!(*line, Some(120));
                assert_eq!(*column, Some(5));
            }
            _ => panic!("expected a file path match"),
        }
    }

    #[test]
    fn finds_bare_filename_with_known_extension() {
        let found = find_terminal_links("missing field in Cargo.toml");
        assert_eq!(found.len(), 1);
        assert!(
            matches!(&found[0].kind, TerminalLinkKind::FilePath { raw, .. } if raw == "Cargo.toml")
        );
    }

    #[test]
    fn does_not_match_plain_prose_with_a_period() {
        let found = find_terminal_links("i.e. this should not match, nor should e.g. that");
        assert!(found.is_empty(), "unexpected matches: {found:?}");
    }

    #[test]
    fn url_takes_priority_over_overlapping_path_pattern() {
        let found =
            find_terminal_links("see https://github.com/foo/bar/blob/main/src/main.rs for details");
        assert_eq!(found.len(), 1);
        assert!(matches!(&found[0].kind, TerminalLinkKind::Url(u) if u.starts_with("https://")));
    }

    #[test]
    fn markdown_link_takes_priority_over_bare_url() {
        let found = find_terminal_links("[docs](https://example.com/readme.md)");
        assert_eq!(found.len(), 1);
        assert!(
            matches!(&found[0].kind, TerminalLinkKind::Url(u) if u == "https://example.com/readme.md")
        );
    }

    fn files(text: &str) -> Vec<String> {
        let files = find_terminal_links(text).into_iter().filter_map(|found| match found.kind {
            TerminalLinkKind::FilePath { raw, .. } => Some(raw),
            TerminalLinkKind::Url(_) => None,
        });
        files.collect()
    }

    #[test]
    fn finds_files_of_every_kind() {
        assert_eq!(
            files("see app/[id]/page.tsx, app/(shop)/cart.tsx and @/ui/button.tsx:3-9."),
            ["app/[id]/page.tsx", "app/(shop)/cart.tsx", "@/ui/button.tsx:3-9"]
        );
        assert_eq!(files("logo.png report.pdf Makefile docker/Dockerfile"), ["logo.png", "report.pdf", "Makefile", "docker/Dockerfile"]);
        assert_eq!(files("copy .env.local and app/.env, then /etc/hosts."), [".env.local", "app/.env", "/etc/hosts"]);
        assert_eq!(files("docs/größe.md"), ["docs/größe.md"]);
        assert!(files("process.env console.log and/or 1.5 +/-3 v1.2.3").is_empty());
        assert_eq!(files("  main.tsx(4)  src/types.d.ts"), ["main.tsx", "src/types.d.ts"]);
    }

    #[test]
    fn a_stretch_of_lines_starts_at_its_first() {
        assert_eq!(split_path_suffix("a/b.rs:12-40"), ("a/b.rs", Some(12), None));
        assert_eq!(split_path_suffix("a/b.rs#L12-L40"), ("a/b.rs", Some(12), None));
        assert_eq!(split_path_suffix("a/b.rs#L7"), ("a/b.rs", Some(7), None));
        assert_eq!(split_path_suffix("notes-2024"), ("notes-2024", None, None));
        assert_eq!(split_path_suffix("a#Loud.md"), ("a#Loud.md", None, None));
    }

    #[test]
    fn a_file_address_names_a_path() {
        assert_eq!(file_address_path("file:///a/My%20App/x.ts").as_deref(), Some("/a/My App/x.ts"));
        assert_eq!(file_address_path("file://mac.local/a.ts").as_deref(), Some("/a.ts"));
        assert_eq!(file_address_path("https://a.dev/x"), None);
    }

    #[test]
    fn finds_absolute_and_home_paths() {
        let found = find_terminal_links("check /etc/hosts and ~/.zshrc");
        assert_eq!(found.len(), 2);
        assert!(
            matches!(&found[0].kind, TerminalLinkKind::FilePath { raw, .. } if raw == "/etc/hosts")
        );
        assert!(
            matches!(&found[1].kind, TerminalLinkKind::FilePath { raw, .. } if raw == "~/.zshrc")
        );
    }

    #[test]
    fn resolve_terminal_path_joins_relative_against_cwd() {
        let cwd = std::path::Path::new("/home/user/project");
        assert_eq!(
            resolve_terminal_path("src/main.rs", cwd),
            std::path::PathBuf::from("/home/user/project/src/main.rs")
        );
    }

    #[test]
    fn resolve_terminal_path_leaves_absolute_paths_untouched() {
        let cwd = std::path::Path::new("/home/user/project");
        assert_eq!(
            resolve_terminal_path("/etc/hosts", cwd),
            std::path::PathBuf::from("/etc/hosts")
        );
    }
}

pub use super::block_render_context::{BlockRenderContext, DiagramCanvasState, NoEditor};
