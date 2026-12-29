//! UI-independent language intelligence shared by editor surfaces.

use dragent_document::TextStore;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPosition {
    pub line: u32,
    /// UTF-16 code-unit offset, as required by the LSP protocol.
    pub character: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: TextRange,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
}

/// A diagnostic paired with the editor's character-index range. Keeping the
/// original payload lets presentation surfaces provide hover details and
/// problem navigation without converting LSP positions while painting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedDiagnostic {
    pub range: std::ops::Range<usize>,
    pub diagnostic: Diagnostic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentDiagnostics {
    pub project_root: PathBuf,
    pub relative_path: PathBuf,
    pub version: Option<i32>,
    pub server_id: String,
    pub items: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageRequestKind {
    Completion,
    Hover,
    Definition,
    TypeDefinition,
    Implementation,
    References { include_declaration: bool },
    SignatureHelp,
    DocumentSymbols,
    CodeActions { range: TextRange },
    Formatting { tab_size: u32, insert_spaces: bool },
    Rename { new_name: String },
    InlayHints { range: TextRange },
    SemanticTokens,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageRequest {
    pub position: TextPosition,
    pub kind: LanguageRequestKind,
}

/// A character index of the native editor as an LSP UTF-16 position. Like the
/// way back, it reads one line and not the document.
pub fn char_index_to_lsp_position(text: &TextStore, char_index: usize) -> TextPosition {
    let char_index = char_index.min(text.len_chars());
    let line = text.line_of_char(char_index);
    let before = text.slice(text.line_start(line)..char_index);
    TextPosition {
        line: line as u32,
        character: before.chars().map(|value| value.len_utf16() as u32).sum(),
    }
}

pub fn lsp_position_to_char_index(text: &TextStore, position: TextPosition) -> usize {
    let line = position.line as usize;
    if line >= text.line_count() {
        return text.len_chars();
    }
    let range = text.line_range(line);
    let mut column = 0_u32;
    let inside = text
        .chars_from(range.start)
        .take(range.len())
        .take_while(|value| {
            column = column.saturating_add(value.len_utf16() as u32);
            column <= position.character
        })
        .count();
    range.start + inside
}

pub fn lsp_range_to_char_range(text: &TextStore, range: TextRange) -> std::ops::Range<usize> {
    let start = lsp_position_to_char_index(text, range.start);
    let end = lsp_position_to_char_index(text, range.end).max(start);
    start..end
}

impl DiagnosticSeverity {
    pub fn from_lsp(value: Option<u64>) -> Self {
        match value {
            Some(1) => Self::Error,
            Some(2) => Self::Warning,
            Some(3) => Self::Information,
            Some(4) => Self::Hint,
            _ => Self::Error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_severity_mapping_is_stable() {
        assert_eq!(
            DiagnosticSeverity::from_lsp(Some(2)),
            DiagnosticSeverity::Warning
        );
        assert_eq!(
            DiagnosticSeverity::from_lsp(None),
            DiagnosticSeverity::Error
        );
    }

    #[test]
    fn cursor_positions_use_utf16_columns() {
        assert_eq!(
            char_index_to_lsp_position(&"a😀b\nnext".into(), 3),
            TextPosition {
                line: 0,
                character: 4
            }
        );
        assert_eq!(
            char_index_to_lsp_position(&"a😀b\nnext".into(), 5),
            TextPosition {
                line: 1,
                character: 1
            }
        );
    }

    #[test]
    fn lsp_ranges_convert_back_to_native_character_offsets() {
        let text = &"a😀b\nnext".into();
        assert_eq!(
            lsp_range_to_char_range(
                text,
                TextRange {
                    start: TextPosition {
                        line: 0,
                        character: 1
                    },
                    end: TextPosition {
                        line: 0,
                        character: 3
                    },
                }
            ),
            1..2
        );
    }

    #[test]
    fn positions_off_the_text_stop_at_its_edges() {
        let text = TextStore::from("a😀b\r\n\nend");
        let at = |line, character| {
            lsp_position_to_char_index(&text, TextPosition { line, character })
        };
        // Halfway through a pair, past a line's end, and past the last line.
        assert_eq!([at(0, 2), at(0, 3), at(0, 99)], [1, 2, 4]);
        assert_eq!([at(1, 0), at(1, 7), at(2, 3), at(9, 0)], [5, 5, 9, 9]);
        for index in 0..=text.len_chars() {
            let position = char_index_to_lsp_position(&text, index);
            assert_eq!(lsp_position_to_char_index(&text, position), index);
        }
    }
}
