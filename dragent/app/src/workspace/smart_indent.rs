//! Smart, language-aware indentation for Enter and closing delimiters.
//!
//! Architecture (per the smart-indent spec): a lightweight lexical scanner.
//! `dragent_editor` does have real tree-sitter grammars (via `arborium`,
//! see `folding.rs`), but its parses run asynchronously and can briefly lag
//! the buffer right after an edit — fine for folding, wrong for a per-
//! keystroke, latency-critical path like "what should Enter do right now".
//! So indentation stays on this disciplined scanner instead: it classifies
//! every character as code / string / comment, so delimiters inside
//! literals and comments never affect structure ("syntax wins", not raw
//! characters). Indentation for a new line comes from the unclosed
//! delimiter stack at the reference line — which naturally handles blank
//! lines, nesting depth, JSX tags (TS/JS) and Python colon blocks — with the
//! previous line's literal indentation preserved so existing file style is
//! respected. Closing delimiters dedent their blank line to the opener's
//! indentation.
//!
//! (Comment-toggle used to live here too, reusing this same scanner for its
//! JSX-awareness — that's not a per-keystroke path, so it was moved to
//! `dragent_editor::comment_style_at`, which asks the real parsed tree
//! instead. See that function's doc comment for why.)
//!
//! What a line begins with (`LineStart`) comes from the line above it. The
//! editor keeps those through edits, so Enter reads the lines around the
//! cursor and not the file from its top.

use std::rc::Rc;

use dragent_document::TextStore;
use dragent_editor::Language;

/// One indentation level from settings (Editor → Tab size): spaces, or a tab
/// character when Insert Spaces is off. Read live on every call so a
/// settings change applies to all open files immediately — never cached.
pub fn indent_unit() -> String {
    let prefs = crate::console::editor_settings::EditorSettings::global();
    indent_unit_for(prefs.editor.clamped_tab_size(), prefs.editor.insert_spaces)
}

/// Pure constructor for one indent level (testable without globals).
pub fn indent_unit_for(tab_size: usize, insert_spaces: bool) -> String {
    if insert_spaces {
        " ".repeat(tab_size.clamp(1, 8))
    } else {
        "\t".to_string()
    }
}

/// What pressing Enter should insert after the newline.
pub struct NewlineIndent {
    /// Indentation for the new line — the cursor lands right after it.
    pub indent: String,
    /// When the cursor sits directly between a delimiter pair, the closer is
    /// moved to its own line at the opener's indentation (block
    /// expansion). This holds the trailing newline-plus-indent fragment.
    pub closer_line: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Context {
    #[default]
    Code,
    LineComment,
    BlockComment,
    StringLit(char),
}

fn is_block_language(language: Language) -> bool {
    !matches!(language, Language::Markdown | Language::PlainText)
}

fn hash_line_comments(language: Language) -> bool {
    matches!(
        language,
        Language::Python | Language::Shell | Language::Yaml
    )
}

/// Languages whose markup uses JSX-style `<tag> … </tag>` nesting.
fn jsx_tags(language: Language) -> bool {
    matches!(
        language,
        Language::TypeScript | Language::JavaScript | Language::Html
    )
}

fn colon_blocks(language: Language) -> bool {
    language == Language::Python
}

fn matching_closer(open: char) -> Option<char> {
    match open {
        '{' => Some('}'),
        '[' => Some(']'),
        '(' => Some(')'),
        _ => None,
    }
}

fn leading_blanks(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// An opening delimiter in code that nothing closed yet, and the ones around
/// it. `'<'` is a JSX opening tag.
#[derive(Debug)]
struct Opener {
    delimiter: char,
    /// Indentation of the line it is on.
    indent: Rc<str>,
    depth: usize,
    around: Option<Rc<Opener>>,
}

impl Drop for Opener {
    /// One by one: a page of unclosed tags nests far deeper than calls may.
    fn drop(&mut self) {
        let mut around = self.around.take();
        while let Some(mut opener) = around.and_then(|opener| Rc::try_unwrap(opener).ok()) {
            around = opener.around.take();
        }
    }
}

/// How a line begins: inside of what, after what.
#[derive(Clone, Debug, Default)]
pub struct LineStart {
    context: Context,
    open: Option<Rc<Opener>>,
    /// The last code character above that is not blank.
    last_code_char: Option<char>,
}

impl PartialEq for LineStart {
    fn eq(&self, other: &Self) -> bool {
        if self.context != other.context || self.last_code_char != other.last_code_char {
            return false;
        }
        let (mut a, mut b) = (&self.open, &other.open);
        loop {
            match (a, b) {
                (None, None) => return true,
                (Some(x), Some(y)) if Rc::ptr_eq(x, y) => return true,
                (Some(x), Some(y))
                    if x.delimiter == y.delimiter && x.depth == y.depth && x.indent == y.indent =>
                {
                    (a, b) = (&x.around, &y.around);
                }
                _ => return false,
            }
        }
    }
}

impl LineStart {
    fn depth(&self) -> usize {
        self.open.as_ref().map_or(0, |opener| opener.depth)
    }

    fn opened(&mut self, delimiter: char, line: &[char]) {
        let depth = self.depth() + 1;
        let indent: String = line.iter().take_while(|ch| ch.is_whitespace()).collect();
        self.open = Some(Rc::new(Opener {
            delimiter,
            indent: indent.into(),
            depth,
            around: self.open.take(),
        }));
    }

    fn closed(&mut self) {
        self.open = self.open.take().and_then(|opener| opener.around.clone());
    }

    /// Pass over a line, without its `\n`, to the start of the next one.
    pub fn read_line(&mut self, line: &str, language: Language) {
        let chars: Vec<char> = line.chars().collect();
        self.read(&chars, chars.len(), language);
        if self.context == Context::LineComment {
            self.context = Context::Code;
        }
    }

    /// Read `line[..end]`, looking ahead in the rest of the line.
    fn read(&mut self, line: &[char], end: usize, language: Language) {
        let mut index = 0usize;
        while index < end {
            let ch = line[index];
            match self.context {
                Context::Code => match ch {
                    '#' if hash_line_comments(language) => self.context = Context::LineComment,
                    '/' if line.get(index + 1) == Some(&'/') => {
                        self.context = Context::LineComment;
                        index += 1;
                    }
                    '/' if line.get(index + 1) == Some(&'*') => {
                        self.context = Context::BlockComment;
                        index += 1;
                    }
                    '"' | '\'' | '`' => self.context = Context::StringLit(ch),
                    '{' | '[' | '(' => {
                        self.opened(ch, line);
                        self.last_code_char = Some(ch);
                    }
                    '}' | ']' | ')' => {
                        self.closed();
                        self.last_code_char = Some(ch);
                    }
                    '<' if jsx_tags(language) => {
                        index = self.read_jsx_tag(line, index);
                        self.last_code_char = Some('>');
                    }
                    '\\' => {
                        index += 1; // skip escaped character
                    }
                    ch if !ch.is_whitespace() => self.last_code_char = Some(ch),
                    _ => {}
                },
                Context::LineComment => return,
                Context::BlockComment => {
                    if ch == '*' && line.get(index + 1) == Some(&'/') {
                        self.context = Context::Code;
                        index += 1;
                    }
                }
                Context::StringLit(quote) => {
                    if ch == '\\' {
                        index += 1;
                    } else if ch == quote {
                        self.context = Context::Code;
                    }
                }
            }
            index += 1;
        }
    }

    /// Handle `<` in code context for JSX languages. Opens a `'<'` for an
    /// opening tag, closes them for a closing tag, and returns the index of
    /// the closing `>` (or `index` unchanged when this is not a tag — e.g.
    /// generics like `Array<T>`, comparisons).
    fn read_jsx_tag(&mut self, line: &[char], index: usize) -> usize {
        // A `<` directly after an identifier or `>` is a generic parameter
        // (`Array<T>`, `Map<K, V>`), not JSX.
        let prev = index.checked_sub(1).map(|before| line[before]);
        if prev.is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '>') {
            return index;
        }
        // The tag must close on the same line to count.
        let end = line[index..].iter().position(|&ch| ch == '>');
        match (line.get(index + 1), end) {
            (Some('/'), Some(end)) => {
                // Closing tag `</name>` (also `</>`): close the innermost
                // JSX tags.
                while matches!(&self.open, Some(opener) if opener.delimiter == '<') {
                    self.closed();
                }
                index + end
            }
            (Some(ch), Some(end)) if ch.is_alphanumeric() || matches!(ch, '_' | '>') => {
                let self_closing = line[index + end - 1] == '/';
                if !self_closing {
                    self.opened('<', line);
                }
                index + end
            }
            _ => index,
        }
    }
}

/// What pressing Enter at `cursor` inserts, with `unit` as one level of
/// indentation. `start_of` says how a line, from 0, begins.
pub fn newline_indent(
    text: &TextStore,
    cursor: usize,
    language: Language,
    unit: &str,
    mut start_of: impl FnMut(usize) -> LineStart,
) -> NewlineIndent {
    let cursor = cursor.min(text.len_chars());
    let own = text.line_of_char(cursor);
    let own_line: Vec<char> = text.line(own).chars().collect();
    let column = cursor - text.line_start(own);
    let before_cursor = &own_line[..column];
    let own_indent: String = before_cursor
        .iter()
        .take_while(|ch| ch.is_whitespace())
        .collect();
    if !is_block_language(language) {
        return NewlineIndent {
            indent: own_indent,
            closer_line: None,
        };
    }

    // The cursor directly between a delimiter pair (`{|}`, `(|)`, `[|]`):
    // move the closer to its own line at the opener's indentation and indent
    // the inner line one level.
    let between = before_cursor.last().copied().filter(|open| {
        matching_closer(*open).is_some_and(|close| own_line.get(column) == Some(&close))
    });
    if let Some(open) = between {
        let mut state = start_of(own);
        state.read(&own_line, column, language);
        // The opener must be in code, not in a string or comment.
        if state.open.is_some_and(|opener| opener.delimiter == open) {
            return NewlineIndent {
                indent: format!("{own_indent}{unit}"),
                closer_line: Some(format!("\n{own_indent}")),
            };
        }
    }

    // Reference line: the cursor's own line when it already has code before
    // the cursor (line split), otherwise the nearest previous non-blank line
    // — blank lines inside a block keep the structural indentation.
    let own_has_code = before_cursor.iter().any(|ch| !ch.is_whitespace());
    let (reference, base) = if own_has_code {
        (own, own_indent)
    } else {
        let mut line = own;
        while line > 0 {
            line -= 1;
            if !text.line(line).trim().is_empty() {
                break;
            }
        }
        if line == own {
            (own, own_indent)
        } else {
            (line, leading_blanks(&text.line(line)).to_string())
        }
    };

    // The depth that line changes is applied to its literal indentation,
    // which respects the file's existing indent style.
    let mut state = start_of(reference);
    let depth_before = state.depth();
    let line: Vec<char> = text.line(reference).chars().collect();
    state.read(&line, line.len(), language);
    let mut level = state.depth();
    // Python: a trailing colon opens a block (dict/slice colons are rare and
    // the same limitation a lexical fallback has).
    if colon_blocks(language) && state.last_code_char == Some(':') {
        level += 1;
    }

    let mut indent = base;
    if level >= depth_before {
        indent.push_str(&unit.repeat(level - depth_before));
    }
    // Drop trailing indent units; keep whatever literal prefix remains.
    for _ in level..depth_before {
        if !unit.is_empty() && indent.ends_with(unit) {
            indent.truncate(indent.len() - unit.len());
        } else if indent.ends_with('\t') {
            indent.truncate(indent.len() - 1);
        } else {
            break;
        }
    }
    NewlineIndent {
        indent,
        closer_line: None,
    }
}

/// Indentation the line should have when the user types `closer`
/// (`}`, `)`, `]`) on a blank line: the indentation of the line containing
/// the matching opener. Returns `None` when there is no open delimiter.
pub fn closer_line_indent(
    text: &TextStore,
    cursor: usize,
    closer: char,
    language: Language,
    start_of: impl FnOnce(usize) -> LineStart,
) -> Option<String> {
    let open = match closer {
        '}' => '{',
        ')' => '(',
        ']' => '[',
        _ => return None,
    };
    let own = text.line_of_char(cursor);
    let line: Vec<char> = text.line(own).chars().collect();
    let column = cursor.min(text.len_chars()) - text.line_start(own);
    let mut state = start_of(own);
    state.read(&line, column, language);
    let mut opener = state.open.as_ref();
    while let Some(found) = opener {
        if found.delimiter == open {
            return Some(found.indent.to_string());
        }
        opener = found.around.as_ref();
    }
    None
}

/// Indentation for a JSX closing tag (`</div>`) typed on a blank line:
/// the indentation of the line holding the matching opening tag.
pub fn jsx_closing_tag_indent(text: &TextStore, cursor: usize) -> Option<String> {
    let cursor = cursor.min(text.len_chars());
    let own = text.line_of_char(cursor);
    let prefix = text.slice(text.line_start(own)..cursor);
    let tag_name: String = prefix
        .trim_start()
        .strip_prefix("</")?
        .chars()
        .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        .collect();
    if tag_name.is_empty() {
        return None;
    }

    // Walk upward counting same-tag nesting until the matching opener.
    let opening = format!("<{tag_name}");
    let closing = format!("</{tag_name}");
    let mut needed = 1usize;
    for line in (0..own).rev() {
        let content = text.line(line);
        let trimmed = content.trim();
        let opens = trimmed
            .strip_prefix(&opening)
            .is_some_and(|rest| rest.starts_with([' ', '>', '/']));
        if opens {
            needed -= 1;
            if needed == 0 {
                return Some(leading_blanks(&content).to_string());
            }
        } else if trimmed.starts_with(&closing) {
            needed += 1;
        }
    }
    None
}

#[cfg(test)]
#[path = "smart_indent_tests.rs"]
mod tests;
