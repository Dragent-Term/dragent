//! Remote alt-screen behaviour through the real terminal view: daemon-parsed
//! frames applied by `host_output_sink`, mirror feed flushing, and the
//! reconnecting notice lifecycle. No daemon, network, or shell is started.

use super::TerminalView;
use crate::realtime::manager::SessionManager;
use crate::terminal::manager::pty_writer::HostPtyBinding;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use warpui::elements::{ChildView, ConstrainedBox, Element};
use warpui::geometry::vector::Vector2F;
use warpui::platform::WindowStyle;
use warpui::{
    App, AppContext, Entity, ReadView, TypedActionView, UpdateView, View, ViewContext, ViewHandle,
};
use warpui_core::WindowInvalidation;

struct AltRoot {
    pane: ViewHandle<TerminalView>,
}

impl Entity for AltRoot {
    type Event = ();
}

impl TypedActionView for AltRoot {
    type Action = ();
}

impl View for AltRoot {
    fn ui_name() -> &'static str {
        "TerminalHostAltRegression"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        ConstrainedBox::new(ChildView::new(&self.pane).finish())
            .with_width(480.0)
            .with_height(360.0)
            .finish()
    }
}

#[derive(Clone, Copy)]
enum PaneKind {
    Host,
    Mirror,
}

fn with_alt_pane(kind: PaneKind, test: impl FnOnce(&mut App, &ViewHandle<TerminalView>) + 'static) {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let directory = tempfile::tempdir().unwrap();
        let root_path = directory.path().to_path_buf();
        app.update(|ctx| {
            ctx.add_singleton_model(crate::auth::AuthManager::preview);
            ctx.add_singleton_model(crate::settings::AccountStore::new);
            ctx.add_singleton_model(|_| SessionManager {
                session: None,
                forwards: Vec::new(),
                forward_error: None,
                forward_busy: false,
                #[cfg(not(target_family = "wasm"))]
                _forward_tunnel: None,
                idle_epoch: 0,
                share_busy: None,
                viewer_theme_id: None,
            });
        });
        let (window, view) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            let pane =
                ctx.add_typed_action_view(|ctx: &mut ViewContext<TerminalView>| match kind {
                    PaneKind::Host => TerminalView::new_host(
                        root_path.clone(),
                        Arc::new(HostPtyBinding::new()),
                        ctx,
                    ),
                    PaneKind::Mirror => {
                        TerminalView::new_remote(root_path.clone(), Arc::new(|_| {}), ctx)
                    }
                });
            AltRoot { pane }
        });
        let pane = view.read(&app, |root, _| root.pane.clone());
        let presenter = app.presenter(window).unwrap();
        app.update(|ctx| {
            let mut presenter = presenter.borrow_mut();
            presenter.invalidate(
                WindowInvalidation {
                    updated: [view.id(), pane.id()].into_iter().collect(),
                    ..Default::default()
                },
                ctx,
            );
            presenter.build_scene(Vector2F::new(480.0, 360.0), 1.0, None, ctx);
        });
        test(&mut app, &pane);
    });
}

fn resume_chunk(
    resume: dragent_host::screen_protocol::TerminalResume,
) -> dragent_host::TerminalChunk {
    dragent_host::TerminalChunk {
        resume: Some(resume),
        snapshot: None,
        operations: Some(Arc::new(Vec::new())),
        data: Vec::new(),
        base: 0,
        total: 0,
        exit_code: None,
    }
}

fn alt_resume(
    daemon: &dragent_terminal::Emulator,
) -> dragent_host::screen_protocol::TerminalResume {
    dragent_host::screen_protocol::TerminalResume {
        display: daemon.display_checkpoint().unwrap(),
        cwd: "/repo".into(),
        command: Some("claude".into()),
        shell_ready: true,
        starting: None,
        answered_colors: None,
    }
}

#[test]
fn host_sink_resume_alt_then_live_exit_drives_view() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));

        let mut daemon = dragent_terminal::Emulator::new(24, 80);
        daemon.feed(b"\x1b]7979;preexec;claude\x07\x1b[?1049h\x1b[2J\x1b[HAgent TUI");
        assert!(
            sink(&resume_chunk(alt_resume(&daemon))),
            "resume chunk must apply"
        );
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        assert!(
            pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "an alt-screen resume must put the host pane in the alt screen"
        );

        let bytes = b"\x1b[?1049l\x1b]7979;precmd;0;/repo\x07$ ";
        let operations = daemon.feed_recorded(bytes);
        let chunk = dragent_host::TerminalChunk {
            resume: None,
            snapshot: None,
            operations: Some(Arc::new(operations)),
            data: bytes.to_vec(),
            base: 0,
            total: 0,
            exit_code: None,
        };
        assert!(sink(&chunk), "exit chunk must apply");
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        assert!(
            !pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "leaving the alt screen must return the pane to the block list"
        );
    });
}

#[test]
fn host_sink_reconnect_resume_clears_notice_and_restores_idle() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        pane.update(app, |view, ctx| {
            view.set_host_notice(
                Some("Reconnecting to the original terminal session…".into()),
                ctx,
            );
        });
        assert!(
            pane.read(app, |view, _| view.input_notice.is_some()),
            "the reconnecting notice must show while the stream is down"
        );

        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));
        let mut daemon = dragent_terminal::Emulator::new(24, 80);
        daemon.feed(b"$ ");
        let resume = dragent_host::screen_protocol::TerminalResume {
            display: daemon.display_checkpoint().unwrap(),
            cwd: "/repo".into(),
            command: None,
            shell_ready: true,
            starting: None,
            answered_colors: None,
        };
        assert!(sink(&resume_chunk(resume)), "reconnect resume must apply");
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        assert!(
            pane.read(app, |view, _| view.input_notice.is_none()
                && view.host_wait.is_none()),
            "reattach must clear the reconnecting state"
        );
        assert!(
            !pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "an idle resume must not leave the pane in the alt screen"
        );
    });
}

fn idle_resume(
    daemon: &dragent_terminal::Emulator,
) -> dragent_host::screen_protocol::TerminalResume {
    dragent_host::screen_protocol::TerminalResume {
        display: daemon.display_checkpoint().unwrap(),
        cwd: "/repo".into(),
        command: None,
        shell_ready: true,
        starting: None,
        answered_colors: None,
    }
}

fn ops_chunk(daemon: &mut dragent_terminal::Emulator, bytes: &[u8]) -> dragent_host::TerminalChunk {
    let operations = daemon.feed_recorded(bytes);
    dragent_host::TerminalChunk {
        resume: None,
        snapshot: None,
        operations: Some(Arc::new(operations)),
        data: bytes.to_vec(),
        base: 0,
        total: 0,
        exit_code: None,
    }
}

fn disconnect(pane: &ViewHandle<TerminalView>, app: &mut App) {
    pane.update(app, |view, ctx| {
        view.set_host_notice(
            Some("Reconnecting to the original terminal session…".into()),
            ctx,
        );
        view.set_host_wait(
            Some(crate::terminal::view::terminal_host_wait::HostWait {
                machine_id: "machine-1".into(),
                title: "Reconnecting".into(),
                detail: None,
            }),
            ctx,
        );
    });
}

/// The command input (not the host-session panel, not an alt-screen canvas,
/// not a wait card) is what an idle prompt shows.
fn assert_input_visible(app: &App, pane: &ViewHandle<TerminalView>) {
    let state = pane.read(app, |view, ctx| {
        (
            view.host_session_lost(),
            view.host_notice_active,
            view.input_notice.is_some(),
            view.host_wait.is_some(),
            view.is_running(ctx),
            view.is_alt_screen_active(ctx),
            view.current_running_command.clone(),
            view.command_input_passthrough
                .load(std::sync::atomic::Ordering::Relaxed),
            view.rich_input_active,
        )
    });
    assert!(
        state == (false, false, false, false, false, false, None, false, false),
        "input must be visible at an idle prompt after reattach, got \
         (host_session_lost, host_notice_active, notice, wait, running, alt, \
         current_command, passthrough, rich_active) = {state:?}"
    );
}

#[test]
fn host_reconnect_idle_resume_after_submitted_command_shows_input() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));
        let mut daemon = dragent_terminal::Emulator::new(24, 80);

        // Live idle prompt, then a command submitted from the input bar.
        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b]7979;precmd;0;/repo\x07$ "
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        pane.update(app, |view, ctx| view.submit_shell_command("echo hi", ctx));
        assert!(
            pane.read(app, |view, ctx| view.is_running(ctx)),
            "the submitted command runs before the disconnect"
        );

        // The stream drops before the command's preexec is ever fed back;
        // it runs and finishes while detached, so reattach brings only an
        // idle checkpoint (no precmd is ever replayed to this core).
        disconnect(pane, app);
        assert!(
            pane.read(app, |view, _| view.host_session_lost()),
            "the input is replaced by the reconnecting state while down"
        );
        let mut detached = dragent_terminal::Emulator::new(24, 80);
        detached.feed(b"$ ");
        assert!(
            sink(&resume_chunk(idle_resume(&detached))),
            "idle resume must apply"
        );
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        assert_input_visible(app, pane);
    });
}

#[test]
fn host_reconnect_after_alt_program_exits_while_detached_shows_input() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));
        let mut daemon = dragent_terminal::Emulator::new(24, 80);

        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b]7979;precmd;0;/repo\x07$ "
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        pane.update(app, |view, ctx| view.submit_shell_command("vim", ctx));
        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b]7979;preexec;vim\x07\x1b[?1049h\x1b[2J\x1b[HVIM SCREEN"
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        assert!(pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)));

        // vim exits while detached; the daemon is back at a prompt.
        disconnect(pane, app);
        let mut detached = dragent_terminal::Emulator::new(24, 80);
        detached.feed(b"\x1b]7979;preexec;vim\x07\x1b[?1049h\x1b[2J\x1b[HOLD\x1b[?1049l\x1b]7979;precmd;0;/repo\x07$ prompt");
        assert!(sink(&resume_chunk(idle_resume(&detached))));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        assert_input_visible(app, pane);
    });
}

#[test]
fn host_reconnect_blank_idle_resume_clears_stale_session_alt_screen() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));
        let mut daemon = dragent_terminal::Emulator::new(24, 80);

        // The alt screen landed on the session display (no block owns it).
        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b[?1049h\x1b[2J\x1b[HSESSION ALT"
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        assert!(pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)));

        // Reattach with a checkpoint this build cannot read: the idle,
        // ready fields still say no program is running.
        disconnect(pane, app);
        let mut resume = idle_resume(&daemon);
        resume.display = b"foreign-checkpoint-bytes".to_vec();
        assert!(sink(&resume_chunk(resume)), "blank idle resume must apply");
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        assert_input_visible(app, pane);
    });
}

#[test]
fn host_reconnect_still_alt_resume_renders_alt_grid() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));
        let mut daemon = dragent_terminal::Emulator::new(24, 80);

        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b]7979;precmd;0;/repo\x07$ "
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        pane.update(app, |view, ctx| view.submit_shell_command("htop", ctx));
        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b]7979;preexec;htop\x07\x1b[?1049h\x1b[2J\x1b[HOLD GRID"
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        assert!(pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)));

        disconnect(pane, app);
        let mut detached = dragent_terminal::Emulator::new(24, 80);
        detached.feed(b"\x1b[?1049h\x1b[2J\x1b[HNEW GRID");
        let mut resume = alt_resume(&detached);
        resume.command = Some("htop".into());
        assert!(sink(&resume_chunk(resume)));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        // Still full-screen: the view takes the alt-grid path (no block
        // list, no scrollbar under it), the command is running, and the
        // disconnect state is gone.
        assert!(
            pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "a still-running full-screen program must keep the pane in the alt screen"
        );
        let text = pane.read(app, |view, ctx| {
            view.model.read(ctx, |m, _| {
                m.with_core(|core| {
                    core.alt_screen_emulator()
                        .alt_screen_all_lines()
                        .iter()
                        .map(|line| line.plain_text())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            })
        });
        assert!(text.contains("NEW GRID"), "alt grid after resume: {text}");
        assert!(
            !text.contains("OLD GRID"),
            "stale grid survived resume: {text}"
        );
        let state = pane.read(app, |view, ctx| {
            (
                view.host_session_lost(),
                view.host_wait.is_some(),
                view.is_running(ctx),
                view.current_running_command.clone(),
            )
        });
        assert_eq!(
            state,
            (false, false, true, Some("htop".to_string())),
            "still-alt resume state (lost, wait, running, command)"
        );
    });
}

#[test]
fn mirror_block_delta_flushes_deferred_alt_exit_first() {
    with_alt_pane(PaneKind::Mirror, |app, pane| {
        pane.update(app, |view, ctx| {
            view.feed_remote_output(b"\x1b[?1049h\x1b[2J\x1b[Hremote TUI", ctx);
        });
        assert!(
            pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "the mirror enters the alt screen from the raw feed"
        );
        // The exit sequence is queued but not yet parsed (a deferred drain
        // tail): a following authoritative block delta must flush it first.
        pane.update(app, |view, _| {
            view.remote_feed_pending.extend_from_slice(b"\x1b[?1049l");
        });
        assert!(
            pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "unparsed tail must not change the screen yet"
        );

        let delta = dragent_session_protocol::TerminalDelta::BlockCompleted {
            block_id: "7".into(),
            exit_code: Some(0),
            duration_ms: Some(12),
            failed: false,
        };
        pane.update(app, |view, ctx| view.apply_remote_block_delta(&delta, ctx));
        assert!(
            !pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "the block delta must flush the deferred alt-exit before applying"
        );
    });
}

/// A snapshot as an older daemon sends it (no parser-boundary fields).
fn snapshot_screen(
    alternate: bool,
    first_line: &str,
) -> dragent_host::screen_protocol::TerminalScreen {
    use dragent_host::screen_protocol::{
        ScreenColor, ScreenCursorShape, ScreenRow, ScreenSpan, TerminalScreen,
    };
    let lines: Vec<ScreenRow> = (0..24)
        .map(|row| ScreenRow {
            spans: if row == 0 && !first_line.is_empty() {
                vec![ScreenSpan::plain(
                    first_line.to_string(),
                    ScreenColor::Default,
                    ScreenColor::Default,
                    0,
                    None,
                )]
            } else {
                Vec::new()
            },
            wrapped: false,
        })
        .collect();
    TerminalScreen {
        revision: 1,
        output_offset: 42,
        complete: true,
        rows: 24,
        cols: 80,
        cursor_row: 0,
        cursor_col: first_line.len().min(79) as u16,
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
        lines,
    }
}

fn foreign_resume(command: Option<&str>) -> dragent_host::screen_protocol::TerminalResume {
    let mut daemon = dragent_terminal::Emulator::new(24, 80);
    daemon.feed(b"body from another build");
    let bytes = daemon.display_checkpoint().unwrap();
    dragent_host::screen_protocol::TerminalResume {
        display: bytes[6..].to_vec(),
        cwd: "/repo".into(),
        command: command.map(str::to_string),
        shell_ready: true,
        starting: None,
        answered_colors: None,
    }
}

#[test]
fn host_sink_foreign_resume_seeds_alt_snapshot() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));

        let mut chunk = resume_chunk(foreign_resume(Some("claude")));
        chunk.snapshot = Some(snapshot_screen(true, "Snapshot TUI"));
        assert!(sink(&chunk), "foreign resume with snapshot must apply");
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        assert!(
            pane.read(app, |view, ctx| view.is_alt_screen_active(ctx)),
            "a snapshot-seeded alt screen must put the pane in the alt path"
        );
        let text = pane.read(app, |view, ctx| {
            view.model.read(ctx, |m, _| {
                m.with_core(|core| {
                    core.alt_screen_emulator()
                        .alt_screen_all_lines()
                        .iter()
                        .map(|line| line.plain_text())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            })
        });
        assert!(text.contains("Snapshot TUI"), "seeded alt grid: {text}");
        assert!(
            pane.read(app, |view, ctx| view.is_running(ctx)),
            "the resume's running command still owns the pane"
        );
    });
}

#[test]
fn host_sink_foreign_idle_snapshot_shows_input() {
    with_alt_pane(PaneKind::Host, |app, pane| {
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = pane.read(app, |view, _| view.host_output_sink(cancel.clone()));
        let mut daemon = dragent_terminal::Emulator::new(24, 80);

        assert!(sink(&ops_chunk(
            &mut daemon,
            b"\x1b]7979;precmd;0;/repo\x07$ "
        )));
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));
        pane.update(app, |view, ctx| view.submit_shell_command("echo hi", ctx));
        assert!(pane.read(app, |view, ctx| view.is_running(ctx)));

        disconnect(pane, app);
        let mut chunk = resume_chunk(foreign_resume(None));
        chunk.snapshot = Some(snapshot_screen(false, "$ "));
        assert!(sink(&chunk), "foreign idle snapshot resume must apply");
        pane.update(app, |view, ctx| view.handle_terminal_wakeup(ctx));

        assert_input_visible(app, pane);
    });
}
