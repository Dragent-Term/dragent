//! Session persistence — SQLite via `dragent_persistence` (async writer thread writer thread).

pub use dragent_persistence::{
    PersistedAgentBlock, PersistedBlock, PersistedColor, PersistedColoredLine, PersistedRunStatus,
    PersistedSession, PersistedTextSpan, RestoredAgentBlockLists, RestoredBlockLists,
    SerializedDockedTerminal, SerializedDocumentSession, SerializedHostTerminalBinding,
    SerializedSession, SerializedTab, SerializedWorkspaceTab, SerializedWorkspaceTabWorkItem,
    WindowChrome, WriterHandles,
};

use std::sync::Arc;
use std::time::Duration;
use web_time::{SystemTime, UNIX_EPOCH};
// Matches `Block::created_at` (std on native, browser clock on wasm).
use web_time::Instant;

use crate::console::escape_parse::{SemanticHyperlink, SemanticLine, SemanticSpan};
use crate::terminal::model::block::{Block, BlockStatus};
use dragent_terminal::Color as TermColor;
use dragent_viewer::terminal::model::finished_rows::FinishedRows;

pub fn persist_snapshot(writer: &WriterHandles, session: SerializedSession) {
    writer.snapshot(session);
}

pub fn clear_pane_data(
    writer: &WriterHandles,
    pane_uuid: uuid::Uuid,
    project_root: Option<std::path::PathBuf>,
) {
    writer.clear_pane_data(pane_uuid, project_root);
}

pub fn clear_agent_blocks(
    writer: &WriterHandles,
    pane_uuid: uuid::Uuid,
    project_root: Option<std::path::PathBuf>,
) {
    writer.clear_agent_blocks(pane_uuid, project_root);
    #[cfg(not(target_family = "wasm"))]
    {
        crate::terminal::suggestion::settled::forget(pane_uuid);
        crate::bg::detach(move || crate::chat::tab::drafts::forget(pane_uuid));
    }
}

/// A command as it is written to the disk: without the passwords in it.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn saved_command(command: &str) -> String {
    crate::agent::terminal_helper::typed::hidden(command)
}

#[cfg(target_family = "wasm")]
pub(crate) fn saved_command(command: &str) -> String {
    command.to_string()
}

pub fn block_to_persisted(block: &Block) -> PersistedBlock {
    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let elapsed_ms = block.created_at.elapsed().as_millis() as i64;
    let created_at_unix_ms = if block.created_at_unix_ms > 0 {
        block.created_at_unix_ms
    } else {
        now_unix_ms - elapsed_ms
    };
    PersistedBlock {
        command: saved_command(&block.command),
        cwd: block.cwd.clone(),
        lines: block
            .finished
            .all_semantic()
            .iter()
            .map(|line| semantic_line_to_persisted(line, block.finished.semantic_fallback()))
            .collect(),
        status: block_status_to_persisted(block.status),
        exit_code: block.status.exit_code(),
        started_at_unix_ms: None,
        duration_ms: block.duration_ms,
        expanded: block.expanded,
        bookmarked: block.bookmarked,
        created_at_unix_ms,
    }
}

pub fn persisted_block_to_block(block: PersistedBlock, id: usize) -> Block {
    let created_at_unix_ms = block.created_at_unix_ms;
    let created_at = if block.created_at_unix_ms > 0 {
        let now_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let elapsed_ms = (now_unix_ms - block.created_at_unix_ms).max(0) as u64;
        Instant::now()
            .checked_sub(Duration::from_millis(elapsed_ms))
            .unwrap_or_else(Instant::now)
    } else {
        Instant::now()
    };
    let mut b = Block {
        id,
        command: block.command,
        remote_filesystem: crate::remote_fs::is_remote(&block.cwd),
        cwd: block.cwd,
        status: persisted_status_to_block(block.status, block.exit_code),
        started_at: None,
        created_at,
        created_at_unix_ms,
        duration_ms: block.duration_ms,
        expanded: block.expanded,
        bookmarked: block.bookmarked,
        finished: {
            let persisted_lines = block.lines;
            let semantic_fallback = persisted_lines.first().is_some_and(|l| l.semantic_fallback);
            let mut semantic: Vec<SemanticLine> = crate::console::escape_parse::join_soft_wrapped(
                persisted_lines
                    .into_iter()
                    .map(persisted_line_to_semantic)
                    .collect(),
            );
            let max = crate::terminal::model::COMPLETED_BLOCK_MAX_LINES;
            let start = semantic.len().saturating_sub(max);
            if start > 0 {
                semantic.drain(0..start);
            }
            Arc::new(FinishedRows::from_semantic_lines(
                &semantic,
                semantic_fallback,
            ))
        },
        emulator: None,
        live_line_count: 0,
        cut_rows: 0,
        completion: None,
        // Restored blocks re-derive their listing locally.
        dir_entries: None,
    };
    b.recompute_completion();
    b
}

fn block_status_to_persisted(status: BlockStatus) -> PersistedRunStatus {
    match status {
        BlockStatus::Pending | BlockStatus::Running => PersistedRunStatus::Running,
        BlockStatus::Completed {
            exit_code: Some(0) | None,
        } => PersistedRunStatus::Success,
        BlockStatus::Completed { exit_code: Some(_) } => PersistedRunStatus::Error,
    }
}

fn persisted_status_to_block(status: PersistedRunStatus, exit_code: Option<i32>) -> BlockStatus {
    match status {
        PersistedRunStatus::Running => BlockStatus::Completed { exit_code: None },
        PersistedRunStatus::Success => BlockStatus::Completed { exit_code },
        PersistedRunStatus::Error => BlockStatus::Completed {
            exit_code: exit_code.or(Some(1)),
        },
    }
}

fn term_to_persisted(color: TermColor) -> PersistedColor {
    match color {
        TermColor::Default => PersistedColor::Default,
        TermColor::Named(n) => PersistedColor::Named(n.index()),
        TermColor::Indexed(i) => PersistedColor::Indexed(i),
        TermColor::Rgb(r, g, b) => PersistedColor::Rgb(r, g, b),
    }
}

fn persisted_to_term(color: PersistedColor) -> TermColor {
    match color {
        PersistedColor::Default => TermColor::Default,
        PersistedColor::Named(i) => dragent_terminal::NamedColor::from_index(i)
            .map_or(TermColor::Indexed(i), TermColor::Named),
        PersistedColor::Indexed(i) => TermColor::Indexed(i),
        PersistedColor::Rgb(r, g, b) => TermColor::Rgb(r, g, b),
    }
}

/// Legacy baked-RGB fill: only direct RGB survives without a theme to
/// resolve named/indexed colours against (semantic fields carry those).
fn legacy_rgb(color: TermColor) -> Option<[u8; 4]> {
    match color {
        TermColor::Rgb(r, g, b) => Some([r, g, b, 255]),
        _ => None,
    }
}

fn semantic_line_to_persisted(
    line: &SemanticLine,
    semantic_fallback: bool,
) -> PersistedColoredLine {
    PersistedColoredLine {
        spans: line
            .spans
            .iter()
            .map(|s| PersistedTextSpan {
                text: s.text.clone(),
                color: legacy_rgb(s.fg),
                underline_color: s.underline_color.and_then(legacy_rgb),
                semantic_fg: Some(term_to_persisted(s.fg)),
                semantic_bg: Some(term_to_persisted(s.bg)),
                flags: s.flags,
                semantic_underline: s.underline_color.map(term_to_persisted),
                hyperlink_id: s.hyperlink.as_ref().map(|l| l.id.clone()),
                hyperlink_uri: s.hyperlink.as_ref().map(|l| l.uri.clone()),
            })
            .collect(),
        wrapped: line.wrapped,
        semantic_fallback,
    }
}

fn persisted_line_to_semantic(line: PersistedColoredLine) -> SemanticLine {
    let legacy =
        |c: Option<[u8; 4]>| c.map_or(TermColor::Default, |[r, g, b, _]| TermColor::Rgb(r, g, b));
    SemanticLine {
        wrapped: line.wrapped,
        spans: line
            .spans
            .into_iter()
            .map(|s| {
                let hyperlink = s.hyperlink_uri.as_ref().map(|uri| SemanticHyperlink {
                    id: s.hyperlink_id.clone().unwrap_or_default(),
                    uri: uri.clone(),
                });
                // Semantic fields (new saves) win; legacy rows restore from
                // baked RGB with no flags, exactly as before.
                if let Some(fg) = s.semantic_fg {
                    SemanticSpan {
                        text: s.text,
                        fg: persisted_to_term(fg),
                        bg: s.semantic_bg.map_or(TermColor::Default, persisted_to_term),
                        flags: s.flags,
                        underline_color: s.semantic_underline.map(persisted_to_term),
                        hyperlink,
                    }
                } else {
                    SemanticSpan {
                        text: s.text,
                        fg: legacy(s.color),
                        bg: TermColor::Default,
                        flags: 0,
                        underline_color: s
                            .underline_color
                            .map(|[r, g, b, _]| TermColor::Rgb(r, g, b)),
                        hyperlink,
                    }
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_persistence::{PersistedColor, PersistedRunStatus};
    use std::path::PathBuf;

    fn persisted_with(lines: Vec<PersistedColoredLine>) -> PersistedBlock {
        PersistedBlock {
            command: "demo".into(),
            cwd: PathBuf::from("/tmp"),
            lines,
            status: PersistedRunStatus::Success,
            exit_code: Some(0),
            started_at_unix_ms: None,
            duration_ms: None,
            expanded: true,
            bookmarked: false,
            created_at_unix_ms: 1,
        }
    }

    #[test]
    fn legacy_persisted_block_loads_with_baked_rgb() {
        // Pre-semantic shape: baked RGB spans, no flags/hyperlinks.
        let block = persisted_block_to_block(
            persisted_with(vec![PersistedColoredLine {
                spans: vec![PersistedTextSpan {
                    text: "error text".into(),
                    color: Some([200, 10, 10, 255]),
                    underline_color: None,
                    semantic_fg: None,
                    semantic_bg: None,
                    flags: 0,
                    semantic_underline: None,
                    hyperlink_id: None,
                    hyperlink_uri: None,
                }],
                wrapped: false,
                semantic_fallback: false,
            }]),
            7,
        );
        assert_eq!(block.finished.line_count(), 1);
        assert_eq!(block.finished.line_text(0), "error text");
        let semantic = block.finished.semantic_line(0);
        assert_eq!(semantic.spans[0].fg, TermColor::Rgb(200, 10, 10));
        assert_eq!(semantic.spans[0].hyperlink, None);
        assert!(!block.finished.semantic_fallback());
    }

    #[test]
    fn semantic_persisted_block_round_trips_link_and_colours() {
        let mut block = Block::new(3, "demo".into(), PathBuf::from("/tmp"), 24, 80);
        block.finished = Arc::new(FinishedRows::from_semantic_lines(
            &[SemanticLine {
                wrapped: false,
                spans: vec![SemanticSpan {
                    text: "docs".into(),
                    fg: TermColor::Named(dragent_terminal::NamedColor::Blue),
                    bg: TermColor::Indexed(17),
                    flags: dragent_terminal::Flags::BOLD.bits(),
                    underline_color: Some(TermColor::Rgb(1, 2, 3)),
                    hyperlink: Some(SemanticHyperlink {
                        id: "docs".into(),
                        uri: "https://example.com/docs".into(),
                    }),
                }],
            }],
            true,
        ));
        let persisted = block_to_persisted(&block);
        assert!(persisted.lines[0].semantic_fallback);
        assert_eq!(
            persisted.lines[0].spans[0].semantic_fg,
            Some(PersistedColor::Named(4))
        );
        assert_eq!(
            persisted.lines[0].spans[0].hyperlink_uri.as_deref(),
            Some("https://example.com/docs")
        );

        let restored = persisted_block_to_block(persisted, 3);
        let semantic = restored.finished.semantic_line(0);
        assert_eq!(
            semantic.spans[0].fg,
            TermColor::Named(dragent_terminal::NamedColor::Blue)
        );
        assert_eq!(semantic.spans[0].bg, TermColor::Indexed(17));
        assert_eq!(
            semantic.spans[0].flags & dragent_terminal::Flags::BOLD.bits(),
            dragent_terminal::Flags::BOLD.bits()
        );
        assert_eq!(
            semantic.spans[0].underline_color,
            Some(TermColor::Rgb(1, 2, 3))
        );
        assert_eq!(
            semantic.spans[0].hyperlink,
            Some(SemanticHyperlink {
                id: "docs".into(),
                uri: "https://example.com/docs".into(),
            })
        );
        assert!(restored.finished.semantic_fallback());
    }
}
