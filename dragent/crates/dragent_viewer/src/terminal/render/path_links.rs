//! Finding file paths in prose and inline code.
//!
//! [`find_paths`] only reads the text: it never touches the disk. Checking
//! whether a path exists is a separate step ([`existing_paths`]), meant to run
//! in the background so the interface thread never waits on the filesystem.

use std::ops::Range;
use std::path::{Path, PathBuf};

/// One path found in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathSpan {
    /// The path as written, without its line suffix or trailing punctuation.
    pub text: String,
    /// `text` resolved against the base folder: `~` expanded, absolute paths
    /// kept, everything else joined onto the base.
    pub path: PathBuf,
    /// The line after the path (`:12`, `#L12`), if it has one.
    pub line: Option<u32>,
    /// The column after the line (`:12:5`), if it has one.
    pub column: Option<u32>,
    /// Byte range of the whole match in the input, line suffix included.
    pub range: Range<usize>,
}

// ── Public API ───────────────────────────────────────────────────────────────

/// Find the file paths in `text`, resolving relative ones against `base`.
///
/// Web addresses, versions, dates, word pairs like `and/or` and bare words
/// without a known extension are not paths. Trailing punctuation and brackets
/// are left out. Inside inline code (`\`…\``) a path may contain spaces.
pub fn find_paths(text: &str, base: &Path) -> Vec<PathSpan> {
    let code = inline_code_ranges(text);
    let mut out = Vec::new();
    let mut at = 0;
    for range in code {
        if range.start > at {
            scan_prose(text, at..range.start, base, &mut out);
        }
        scan_code(text, range.clone(), base, &mut out);
        at = range.end;
    }
    if at < text.len() {
        scan_prose(text, at..text.len(), base, &mut out);
    }
    out
}

/// Which of `candidates` exist on disk, in the same order.
///
/// This reads the filesystem (existence only), so call it off the interface
/// thread. Network shares (`\\server\share`) are never looked at: on Windows
/// that alone would contact, and sign in to, a server an agent named.
pub fn existing_paths(candidates: &[PathBuf]) -> Vec<bool> {
    candidates
        .iter()
        .map(|path| !is_network_share(path) && path.exists())
        .collect()
}

/// A Windows network path, written either way.
pub fn is_network_share(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.starts_with("\\\\") || text.starts_with("//")
}

// ── Scanning ────────────────────────────────────────────────────────────────

/// Byte ranges of the text inside inline code spans.
fn inline_code_ranges(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let mut open = 0;
        while i + open < bytes.len() && bytes[i + open] == b'`' {
            open += 1;
        }
        let content_start = i + open;
        let mut j = content_start;
        let mut found = None;
        while j < bytes.len() {
            if bytes[j] == b'`' {
                let mut close = 0;
                while j + close < bytes.len() && bytes[j + close] == b'`' {
                    close += 1;
                }
                if close >= open {
                    found = Some((content_start, j, j + close));
                    break;
                }
                j += close;
            } else {
                j += 1;
            }
        }
        match found {
            Some((start, end, after)) => {
                ranges.push(start..end);
                i = after;
            }
            None => i = content_start,
        }
    }
    ranges
}

/// Each whitespace-separated word with its byte offset in `text`.
fn words_with_offsets(text: &str) -> Vec<(&str, usize)> {
    let mut out = Vec::new();
    let mut search = 0;
    for word in text.split_whitespace() {
        let Some(at) = text[search..].find(word) else {
            break;
        };
        let start = search + at;
        out.push((word, start));
        search = start + word.len();
    }
    out
}

fn scan_prose(text: &str, range: Range<usize>, base: &Path, out: &mut Vec<PathSpan>) {
    let segment = &text[range.clone()];
    for (word, offset) in words_with_offsets(segment) {
        if let Some(span) = parse_token(word, range.start + offset, base, false) {
            out.push(span);
        }
    }
}

fn scan_code(text: &str, range: Range<usize>, base: &Path, out: &mut Vec<PathSpan>) {
    let content = &text[range.clone()];
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return;
    }
    let start = range.start + (content.len() - content.trim_start().len());
    if let Some(span) = parse_token(trimmed, start, base, true) {
        out.push(span);
        return;
    }
    // Code can hold several paths, or a sentence around one.
    for (word, offset) in words_with_offsets(trimmed) {
        if let Some(span) = parse_token(word, start + offset, base, true) {
            out.push(span);
        }
    }
}

// ── One token ───────────────────────────────────────────────────────────────

const TRIM_START: &[char] = &['(', '[', '{', '<', '"', '\'', '`'];
const TRIM_END: &[char] = &[',', ';', '!', '?', ')', ']', '}', '>', '"', '\'', '`', '.'];

fn parse_token(raw: &str, offset: usize, base: &Path, in_code: bool) -> Option<PathSpan> {
    let trimmed_start = raw.len() - raw.trim_start_matches(TRIM_START).len();
    let mut s = raw.trim_start_matches(TRIM_START);
    loop {
        let before = s;
        s = s.trim_end_matches(TRIM_END);
        // A colon is punctuation unless digits follow it (a line suffix).
        if s.ends_with(':') {
            s = &s[..s.len() - 1];
        }
        if s == before {
            break;
        }
    }
    // `file.py::test_name` names a path and then a symbol.
    if let Some(at) = s.find("::") {
        s = &s[..at];
    }
    if s.is_empty() {
        return None;
    }

    let mut path_text = s;
    let mut line = None;
    let mut column = None;
    if let Some((path, parsed_line, parsed_column)) = hash_suffix(path_text) {
        path_text = path;
        line = Some(parsed_line);
        column = parsed_column;
    } else if let Some((path, parsed_line, parsed_column)) = colon_suffix(path_text) {
        if looks_like_path(path, in_code) {
            path_text = path;
            line = Some(parsed_line);
            column = parsed_column;
        }
    }

    if !looks_like_path(path_text, in_code) {
        return None;
    }

    Some(PathSpan {
        text: path_text.to_string(),
        path: resolve(path_text, base),
        line,
        column,
        range: offset + trimmed_start..offset + trimmed_start + s.len(),
    })
}

/// `path#L12`, `path#L12-L20` or `path#L12C5`.
fn hash_suffix(s: &str) -> Option<(&str, u32, Option<u32>)> {
    let (path, tail) = s.rsplit_once('#')?;
    let rest = tail.strip_prefix('L')?;
    let mut parts = rest.split('-');
    let first = parts.next()?;
    let (line_part, column_part) = match first.split_once('C') {
        Some((line, column)) => (line, Some(column)),
        None => (first, None),
    };
    let line: u32 = line_part.parse().ok()?;
    if let Some(end) = parts.next() {
        end.strip_prefix('L').unwrap_or(end).parse::<u32>().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    let column = column_part.and_then(|column| column.parse().ok());
    Some((path, line, column))
}

/// `path:12` or `path:12:5`.
fn colon_suffix(s: &str) -> Option<(&str, u32, Option<u32>)> {
    let (before_last, last) = s.rsplit_once(':')?;
    if last.is_empty() || !last.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let last: u32 = last.parse().ok()?;
    if let Some((path, middle)) = before_last.rsplit_once(':') {
        if !middle.is_empty() && middle.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(line) = middle.parse() {
                return Some((path, line, Some(last)));
            }
        }
    }
    Some((before_last, last, None))
}

// ── What counts as a path ───────────────────────────────────────────────────

fn looks_like_path(p: &str, in_code: bool) -> bool {
    if p.is_empty() || p.chars().any(char::is_control) {
        return false;
    }
    if !in_code && p.contains(char::is_whitespace) {
        return false;
    }
    if p.contains("://") && !p.starts_with("file://") {
        return false;
    }
    if is_domain_like(p) {
        return false;
    }
    let body = p.strip_prefix("file://").unwrap_or(p);

    if body.starts_with('/') {
        return body.split('/').any(|part| !part.is_empty());
    }
    if is_windows_absolute(body) {
        return body.trim_end_matches(['\\', '/']).len() > 3;
    }
    if body.starts_with("~/") {
        return body.len() > 2;
    }
    if body == "~" {
        return true;
    }
    if body.starts_with("./") || body.starts_with("../") {
        return body.trim_end_matches('/').len() > 2
            && body
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .is_some_and(|name| name != "." && name != "..");
    }

    if has_known_extension(body) {
        return true;
    }
    // In code, a folder path with no extension is still a path: `src/components`.
    if in_code && (body.contains('/') || body.contains('\\')) {
        let parts: Vec<&str> = body
            .split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .collect();
        let all_numeric = parts.iter().all(|part| {
            part.chars()
                .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '-' | ':'))
        });
        return parts.len() >= 2
            && parts.iter().all(|part| *part != "." && *part != "..")
            && !all_numeric;
    }
    false
}

fn is_windows_absolute(p: &str) -> bool {
    let bytes = p.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn has_known_extension(p: &str) -> bool {
    let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && KNOWN_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(ext))
}

/// Whether the first part reads as a host name (`example.com/a.rs`,
/// `127.0.0.1:8080/x`), which makes the token a web address, not a file.
fn is_domain_like(p: &str) -> bool {
    if p.starts_with("www.") {
        return true;
    }
    let Some((first, _)) = p.split_once(['/', '\\']) else {
        return false;
    };
    let host = first.rsplit('@').next().unwrap_or(first);
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) && !port.is_empty() => {
            (host, Some(port))
        }
        _ => (host, None),
    };
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return port.is_some();
    }
    let all_numeric = labels
        .iter()
        .all(|label| !label.is_empty() && label.chars().all(|ch| ch.is_ascii_digit()));
    let last = labels.last().copied().unwrap_or_default();
    let name_ok = labels.iter().all(|label| {
        !label.is_empty()
            && label
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    });
    all_numeric || (name_ok && last.len() >= 2 && last.chars().all(|ch| ch.is_ascii_alphabetic()))
}

const KNOWN_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "pyi", "go", "rb", "rake", "php", "java",
    "kt", "kts", "swift", "dart", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "cs", "fs", "fsx",
    "vb", "json", "jsonc", "json5", "yaml", "yml", "toml", "ini", "cfg", "conf", "env", "md",
    "mdx", "rst", "txt", "html", "htm", "css", "scss", "sass", "less", "sh", "bash", "zsh", "fish",
    "ps1", "bat", "cmd", "sql", "proto", "xml", "lock", "vue", "svelte", "lua", "ex", "exs", "hs",
    "lhs", "clj", "cljs", "cljc", "zig", "nim", "sol", "graphql", "gql", "tf", "tfvars", "hcl",
    "gradle", "groovy", "pl", "pm", "r", "jl", "scala", "sc", "erl", "hrl", "elm", "ml", "mli",
    "tex", "bib", "csv", "tsv", "pdf", "png", "jpg", "jpeg", "gif", "svg", "webp", "ico", "mp3",
    "mp4", "wav", "mov", "avi", "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "dmg", "pkg",
    "exe", "dll", "so", "dylib", "a", "o", "obj", "wasm", "ipynb", "patch", "diff", "log", "out",
    "dat", "bin", "db", "sqlite", "sqlite3", "parquet", "arrow", "avro", "cmake", "mk", "make",
];

// ── Turning a written path into a real one (no disk access) ─────────────────

fn resolve(raw: &str, base: &Path) -> PathBuf {
    let raw = raw.strip_prefix("file://").unwrap_or(raw);
    if is_windows_absolute(raw) {
        return PathBuf::from(raw);
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return match home_dir() {
            Some(home) => home.join(rest),
            None => base.join(rest),
        };
    }
    if raw == "~" {
        return home_dir().unwrap_or_else(|| base.to_path_buf());
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> &'static Path {
        Path::new("/work/project")
    }

    fn one(input: &str) -> PathSpan {
        let found = find_paths(input, base());
        assert_eq!(found.len(), 1, "{input:?} gave {found:?}");
        found.into_iter().next().unwrap()
    }

    #[test]
    fn finds_every_written_form() {
        // (input, text, line, column, matched slice)
        let cases: &[(&str, &str, Option<u32>, Option<u32>, &str)] = &[
            ("src/a.rs", "src/a.rs", None, None, "src/a.rs"),
            ("./a/b.ts", "./a/b.ts", None, None, "./a/b.ts"),
            ("/abs/x.py", "/abs/x.py", None, None, "/abs/x.py"),
            ("~/x", "~/x", None, None, "~/x"),
            ("a.rs:12", "a.rs", Some(12), None, "a.rs:12"),
            ("a.rs:12:5", "a.rs", Some(12), Some(5), "a.rs:12:5"),
            ("a.rs#L12", "a.rs", Some(12), None, "a.rs#L12"),
            ("a.rs#L12-L20", "a.rs", Some(12), None, "a.rs#L12-L20"),
            (r"C:\x\y.cs", r"C:\x\y.cs", None, None, r"C:\x\y.cs"),
            (
                "file:///Users/x/a.rs",
                "file:///Users/x/a.rs",
                None,
                None,
                "file:///Users/x/a.rs",
            ),
            (
                "`my folder/a.rs`",
                "my folder/a.rs",
                None,
                None,
                "my folder/a.rs",
            ),
            (
                "`src/components`",
                "src/components",
                None,
                None,
                "src/components",
            ),
            ("see src/a.rs, then", "src/a.rs", None, None, "src/a.rs"),
            ("(src/a.rs)", "src/a.rs", None, None, "src/a.rs"),
            ("[src/a.rs].", "src/a.rs", None, None, "src/a.rs"),
            ("a.rs.", "a.rs", None, None, "a.rs"),
            ("a.rs:12.", "a.rs", Some(12), None, "a.rs:12"),
            (
                "tests/test_a.py::test_it",
                "tests/test_a.py",
                None,
                None,
                "tests/test_a.py",
            ),
        ];
        for &(input, text, line, column, matched) in cases {
            let span = one(input);
            assert_eq!(span.text, text, "{input:?}");
            assert_eq!(span.line, line, "{input:?}");
            assert_eq!(span.column, column, "{input:?}");
            assert_eq!(&input[span.range.clone()], matched, "{input:?}");
        }
    }

    #[test]
    fn several_paths_in_one_line() {
        let found = find_paths("changed src/a.rs and tests/b.py", base());
        let texts: Vec<&str> = found.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["src/a.rs", "tests/b.py"]);
        assert_eq!(found[0].range, 8..16);
        assert_eq!(found[1].range, 21..31);
    }

    #[test]
    fn leaves_out_things_that_are_not_paths() {
        let not_paths = [
            "https://example.com/a.rs",
            "http://x/y.py",
            "www.example.com",
            "example.com/a.rs",
            "user@example.com",
            "127.0.0.1:8080/foo.rs",
            "1.2.3",
            "v1.2.3",
            "2024-01-02",
            "12/31/2024",
            "and/or",
            "e.g.",
            "hello",
            "README",
            "foo/bar",
            "just some words",
            "a/b",
            "C:",
            ":",
            "mailto:me@example.com",
            "",
        ];
        for input in not_paths {
            assert!(
                find_paths(input, base()).is_empty(),
                "{input:?} matched {:?}",
                find_paths(input, base())
            );
        }
    }

    #[test]
    fn a_url_does_not_hide_the_path_beside_it() {
        let found = find_paths("see https://example.com/a.rs or src/b.rs", base());
        let texts: Vec<&str> = found.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["src/b.rs"]);
    }

    #[test]
    fn resolves_against_the_base_folder() {
        assert_eq!(
            one("src/a.rs").path,
            PathBuf::from("/work/project/src/a.rs")
        );
        assert_eq!(one("/abs/x.py").path, PathBuf::from("/abs/x.py"));
        assert_eq!(
            one("file:///Users/x/a.rs").path,
            PathBuf::from("/Users/x/a.rs")
        );
        assert_eq!(one(r"C:\x\y.cs").path, PathBuf::from(r"C:\x\y.cs"));
        let home = one("~/x").path;
        assert!(home.ends_with("x"), "{home:?}");
        assert!(!home.starts_with("/work/project"), "{home:?}");
    }

    #[test]
    fn finds_nothing_in_plain_prose() {
        let found = find_paths("The quick brown fox jumps over the lazy dog.", base());
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn existence_is_checked_separately() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let here = manifest.join("src/terminal/render/path_links.rs");
        let missing = manifest.join("no/such/file.rs");
        assert_eq!(existing_paths(&[here, missing]), vec![true, false]);
    }

    #[test]
    fn network_shares_are_never_looked_at() {
        let real = std::env::temp_dir();
        assert_eq!(existing_paths(&[real.clone()]), [true]);
        let share = PathBuf::from(format!("/{}", real.display()));
        let named = PathBuf::from("\\\\server\\share\\a.rs");
        assert_eq!(existing_paths(&[share, named]), [false, false]);
    }
}
