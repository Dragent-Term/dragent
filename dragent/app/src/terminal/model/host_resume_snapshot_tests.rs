//! Foreign display checkpoint + version-independent screen snapshot fallback:
//! an older daemon's checkpoint cannot be decoded here, so the stream worker
//! fetches a `TerminalScreen` snapshot and the core seeds from it (lenient
//! parser boundary, as old daemons omit `parser_ground`/`parser_prefix`).

use super::input_mode::InputMode;
use super::{SizeInfo, SizeReason, SizeUpdate, TerminalSessionCore};
use std::path::PathBuf;

fn size(rows: u16, cols: u16) -> SizeInfo {
    SizeInfo {
        cols,
        rows,
        cell_width: 8.0,
        cell_height: 14.0,
        viewport_width_px: cols as f32 * 8.0,
        viewport_height_px: rows as f32 * 14.0,
    }
}

/// A 2x20 snapshot as an older daemon would send it: no parser boundary
/// fields (both default off/empty on the wire).
fn snapshot_screen(alternate: bool, first_line: &str) -> dragent_host::screen_protocol::TerminalScreen {
    use dragent_host::screen_protocol::{
        ScreenColor, ScreenCursorShape, ScreenRow, ScreenSpan, TerminalScreen,
    };
    let line = |text: &str| ScreenRow {
        spans: if text.is_empty() {
            Vec::new()
        } else {
            vec![ScreenSpan::plain(
                text.to_string(),
                ScreenColor::Default,
                ScreenColor::Default,
                0,
                None,
            )]
        },
        wrapped: false,
    };
    TerminalScreen {
        revision: 1,
        output_offset: 42,
        complete: true,
        rows: 2,
        cols: 20,
        cursor_row: 0,
        cursor_col: first_line.len().min(19) as u16,
        cursor_visible: true,
        cursor_shape: ScreenCursorShape::Default,
        alternate_screen: alternate,
        mouse_reporting: false,
        sgr_mouse: false,
        bracketed_paste: false,
        parser_ground: false,
        parser_prefix: Vec::new(),
        scroll_region: None,
        saved_cursor: None,
        pen: Default::default(),
        pending_wrap: None,
        modes: 0,
        title: String::new(),
        cwd: "/repo".into(),
        lines: vec![line(first_line), line("")],
    }
}

fn foreign_resume(
    command: Option<&str>,
) -> dragent_host::screen_protocol::TerminalResume {
    let mut daemon = dragent_terminal::Emulator::new(2, 20);
    daemon.feed(b"checkpoint body the snapshot replaces");
    let bytes = daemon.display_checkpoint().unwrap();
    dragent_host::screen_protocol::TerminalResume {
        // An older build wrote no format header.
        display: bytes[6..].to_vec(),
        cwd: "/repo".into(),
        command: command.map(str::to_string),
        shell_ready: true,
        starting: None,
        answered_colors: None,
    }
}

#[test]
fn foreign_checkpoint_with_alt_snapshot_leaves_core_alt_active() {
    let theme = crate::theme::Theme::dark();
    let snapshot = snapshot_screen(true, "Agent TUI snapshot");
    let resume = foreign_resume(Some("claude"));
    let mut core = TerminalSessionCore::new(PathBuf::from("/tmp"), size(2, 20), true);

    let decoded = TerminalSessionCore::decode_host_resume_with_snapshot(
        &resume,
        2,
        20,
        Some(&snapshot),
    )
    .expect("snapshot seed must decode");
    assert!(!decoded.blank && decoded.from_snapshot);
    core.apply_host_resume(&resume, decoded, &theme)
        .expect("snapshot-seeded resume must apply");

    assert!(core.alt_screen_active(), "seeded alt screen must be active");
    assert!(core.is_command_running());
    assert_eq!(core.running_command().as_deref(), Some("claude"));
    let text = core
        .alt_screen_emulator()
        .alt_screen_all_lines()
        .iter()
        .map(|line| line.plain_text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Agent TUI snapshot"), "alt grid: {text}");

    // The one-time repaint nudge fires on the next live size, even unchanged.
    core.acknowledge_host_restore();
    let mut sent = Vec::new();
    core.apply_size_update(SizeUpdate::new(size(2, 20), SizeReason::WindowResize), |r, c| {
        sent.push((r, c))
    });
    assert_eq!(sent, vec![(1, 20), (2, 20)]);
    sent.clear();
    core.apply_size_update(SizeUpdate::new(size(2, 20), SizeReason::WindowResize), |r, c| {
        sent.push((r, c))
    });
    assert!(sent.is_empty(), "repaint nudge happens once: {sent:?}");
}

#[test]
fn foreign_checkpoint_with_idle_snapshot_leaves_normal_prompt() {
    let theme = crate::theme::Theme::dark();
    let snapshot = snapshot_screen(false, "$ ");
    let resume = foreign_resume(None);
    let mut core = TerminalSessionCore::new(PathBuf::from("/tmp"), size(2, 20), true);

    let decoded = TerminalSessionCore::decode_host_resume_with_snapshot(
        &resume,
        2,
        20,
        Some(&snapshot),
    )
    .expect("snapshot seed must decode");
    assert!(!decoded.blank && decoded.from_snapshot);
    core.apply_host_resume(&resume, decoded, &theme)
        .expect("snapshot-seeded resume must apply");

    assert!(!core.alt_screen_active());
    assert!(!core.is_command_running());
    assert!(matches!(core.input_mode, InputMode::Idle), "prompt input mode");
    let text = core
        .emulator()
        .grid()
        .screen_styled_lines()
        .iter()
        .map(|line| line.plain_text())
        .collect::<Vec<_>>()
        .join("\n");
    // Trailing blanks are trimmed from plain lines, so the prompt reads "$".
    assert!(text.contains('$'), "prompt grid: {text}");
}
