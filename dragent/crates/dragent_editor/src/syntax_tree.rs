//! The parsed structure of one version of a document.
//!
//! Reading a whole file costs hundreds of milliseconds in the largest ones, so
//! that happens in the background. A later version starts from the tree of the
//! one before it and reads again only what changed.

use crate::Language;
use arborium::tree_sitter::{InputEdit, ParseOptions, ParseState, Parser, Point, Tree};
use dragent_document::TextStore;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

/// Documents up to this many bytes are always read from the start. It takes a
/// few milliseconds, and what half-typed code means then never depends on the
/// order it was typed in.
const READ_WHOLE: usize = 64 * 1024;

#[derive(Clone)]
pub struct SyntaxTree {
    language: Language,
    tree: Tree,
    text: TextStore,
}

impl SyntaxTree {
    /// Whether this language has a grammar to parse it with.
    pub fn supports(language: Language) -> bool {
        grammar_name(language).is_some_and(|name| arborium::get_language(name).is_some())
    }

    /// Parse `text`, starting from what is known of an earlier version of it.
    /// `None` without a grammar, or when it took longer than `at_most`.
    pub fn parse(
        language: Language,
        text: &TextStore,
        earlier: Option<&SyntaxTree>,
        at_most: Option<Duration>,
    ) -> Option<Self> {
        let earlier = earlier.filter(|earlier| earlier.language == language);
        if let Some(same) = earlier.filter(|earlier| earlier.is_of(language, text)) {
            return Some(same.clone());
        }
        let grammar = arborium::get_language(grammar_name(language)?)?;
        let mut parser = Parser::new();
        parser.set_language(&grammar).ok()?;
        let earlier = earlier.filter(|_| text.len() > READ_WHOLE);
        let known = earlier.map(|earlier| {
            let mut tree = earlier.tree.clone();
            if let Some(edit) = edit_between(&earlier.text, text) {
                tree.edit(&edit);
            }
            tree
        });
        let started = Instant::now();
        let mut in_time = |_: &ParseState| match at_most {
            Some(limit) if started.elapsed() > limit => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        };
        let tree = parser.parse_with_options(
            &mut |byte, _| text.piece_at(byte),
            known.as_ref(),
            Some(ParseOptions::new().progress_callback(&mut in_time)),
        )?;
        Some(Self {
            language,
            tree,
            text: text.snapshot(),
        })
    }

    /// Whether this is the tree of exactly this version.
    pub fn is_of(&self, language: Language, text: &TextStore) -> bool {
        self.language == language && self.text.is_same_version(text)
    }

    pub(crate) fn tree(&self) -> &Tree {
        &self.tree
    }

    pub(crate) fn language(&self) -> Language {
        self.language
    }
}

/// What separates two versions, as whole lines.
fn edit_between(old: &TextStore, new: &TextStore) -> Option<InputEdit> {
    let change = new.lines_changed_since(old)?;
    let start = Point::new(change.first, 0);
    // The start of the first line both versions share again, or the end.
    let end = |text: &TextStore, line: usize| {
        if line < text.line_count() {
            (
                text.byte_of_char(text.line_start(line)),
                Point::new(line, 0),
            )
        } else {
            let last = text.line_count() - 1;
            let column = text.len() - text.byte_of_char(text.line_start(last));
            (text.len(), Point::new(last, column))
        }
    };
    let (old_end_byte, old_end_position) = end(old, change.first + change.old_lines);
    let (new_end_byte, new_end_position) = end(new, change.first + change.new_lines);
    Some(InputEdit {
        start_byte: new.byte_of_char(new.line_start(change.first)),
        old_end_byte,
        new_end_byte,
        start_position: start,
        old_end_position,
        new_end_position,
    })
}

pub(crate) fn grammar_name(language: Language) -> Option<&'static str> {
    Some(match language {
        Language::Rust => "rust",
        // The current language enum groups .ts and .tsx. TSX accepts both and
        // provides the JSX nodes the editor needs.
        Language::TypeScript => "tsx",
        Language::JavaScript => "javascript",
        Language::Go => "go",
        Language::Json => "json",
        Language::Html => "html",
        Language::Css => "css",
        Language::Shell => "bash",
        Language::Toml => "toml",
        Language::Hcl => "hcl",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn following_edits_gives_the_tree_a_fresh_parse_gives() {
        let start = "export function Añadir() {\n  return <div>\n    hello\n  </div>;\n}\n";
        let edits = [
            (0, 0, "// above\n"),
            (30, 30, "\n const x = {a: [1, 2]};\n"),
            (12, 20, ""),
            (60, 60, "日本"),
            (0, 9, ""),
        ];
        let mut text = TextStore::from(start.repeat(1_200));
        let mut kept = SyntaxTree::parse(Language::TypeScript, &text, None, None).unwrap();
        assert!(text.len() > READ_WHOLE + 100);
        let (length, last) = (text.len_chars(), text.len_chars());
        for (from, to, put) in edits
            .into_iter()
            .chain([(last - 1, last, "x"), (length, length, "\n")])
        {
            text.replace_chars(from..to, put);
            kept = SyntaxTree::parse(Language::TypeScript, &text, Some(&kept), None).unwrap();
            let fresh = SyntaxTree::parse(Language::TypeScript, &text, None, None).unwrap();
            assert_eq!(
                kept.tree.root_node().to_sexp(),
                fresh.tree.root_node().to_sexp()
            );
            assert_eq!(
                kept.tree.root_node().byte_range(),
                fresh.tree.root_node().byte_range()
            );
        }
    }

    #[test]
    fn a_parse_out_of_time_gives_nothing() {
        let text = TextStore::from("const a = [1, 2, 3];\n".repeat(5_000));
        assert!(
            SyntaxTree::parse(Language::TypeScript, &text, None, Some(Duration::ZERO)).is_none()
        );
    }
}
