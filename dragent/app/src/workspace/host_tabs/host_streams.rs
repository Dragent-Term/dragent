use super::*;

/// How long one request for a machine's screen may take, and how many are
/// made. Right after connecting, every tab asks at once over a network that
/// may need seconds per answer; giving up leaves a full-screen program on a
/// blank, scrolling pane without its input, so this waits it out.
const SNAPSHOT_WITHIN: Duration = Duration::from_secs(8);
const SNAPSHOT_TRIES: usize = 3;

fn patient_snapshot<T>(
    cancelled: impl Fn() -> bool,
    mut fetch: impl FnMut(Duration) -> Result<T, String>,
) -> Result<T, String> {
    let mut last = crate::i18n::translate("automations.run-state.cancelled", "cancelled").to_string();
    for attempt in 0..SNAPSHOT_TRIES {
        if cancelled() {
            return Err("cancelled".into());
        }
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        match fetch(SNAPSHOT_WITHIN) {
            Ok(screen) => return Ok(screen),
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[cfg(test)]
mod snapshot_tests {
    use super::patient_snapshot;

    #[test]
    fn a_slow_machines_screen_is_asked_for_again() {
        let mut asked = 0;
        let screen = patient_snapshot(
            || false,
            |_| {
                asked += 1;
                if asked < 3 {
                    Err("timed out".to_string())
                } else {
                    Ok("screen")
                }
            },
        );
        assert_eq!((screen, asked), (Ok("screen"), 3));
        assert_eq!(
            patient_snapshot(|| false, |_| Err::<(), _>("gone".into())),
            Err("gone".into())
        );
    }

    #[test]
    fn a_stream_that_keeps_breaking_is_tried_less_and_less() {
        use super::{attempt_after, stream_retry_delay};
        use std::time::Duration;
        let (mut attempt, mut waited) = (0, Duration::ZERO);
        for _ in 0..6 {
            attempt = attempt_after(attempt, Duration::from_millis(20));
            waited += stream_retry_delay(attempt);
            attempt += 1;
        }
        assert!(waited > Duration::from_secs(10), "{waited:?}");
        // One that worked for a while comes back at once.
        assert_eq!(attempt_after(attempt, Duration::from_secs(60)), 0);
    }

    #[test]
    fn a_closed_tab_stops_asking() {
        assert!(patient_snapshot(|| true, |_| -> Result<(), String> { panic!("asked") }).is_err());
    }
}

/// One tab's output stream: apply decoded operations off the UI thread, and
/// reconnect from the last offset (with backoff) when the stream drops.
/// Stops after the exit message, when the host confirms the session is gone,
/// when cancelled, or when the view is gone. With `detect_crashes`, it
/// also stops when the pane's agent crashed, closing its terminal for the
/// pane to resume the conversation.
pub(super) fn spawn_host_tab_stream(
    tab_id: usize,
    pane_uuid: uuid::Uuid,
    detect_crashes: bool,
    workspace_id: String,
    session_id: String,
    mut offset: u64,
    clicked_at: Instant,
    slot: Arc<HostPtyBinding>,
    authority: Option<dragent_host::HostClient>,
    feed: impl Fn(&dragent_host::TerminalChunk) -> bool + Send + 'static,
    cancel: Arc<AtomicBool>,
    tx: HostStreamSender,
) {
    crate::bg::detach(move || {
        let mut mirror = HostMirror::new(session_id.clone());
        mirror.next_offset = offset;
        let mut attempt = 0u32;
        // Set once the stream dropped: a local host may have restarted under
        // a new endpoint, which the client the tab was bound with doesn't know.
        let mut dropped = false;
        let mut authority = authority;
        let send = |msg: HostStreamMsg| tx.send_blocking((tab_id, session_id.clone(), msg)).is_ok();
        let mut logged_first_output = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let found = match authority.as_ref() {
                Some(bound) if !dropped => Ok(bound.clone()),
                Some(bound) => bound.reconnected().inspect(|fresh| {
                    if fresh.endpoint().token != bound.endpoint().token {
                        // Input and the tab's other requests follow it too.
                        slot.set_client(fresh.clone());
                        let _ = send(HostStreamMsg::Rebound(fresh.clone()));
                    }
                }),
                None => dragent_host::HostClient::ensure_host(),
            };
            if let (Ok(fresh), Some(_)) = (&found, authority.as_ref()) {
                authority = Some(fresh.clone());
            }
            let client = match found {
                Ok(client) => client,
                Err(error) => {
                    log::info!(
                        "[host-tab] host unreachable tab={tab_id} attempt={attempt}: {error}"
                    );
                    if !send(HostStreamMsg::Unavailable) {
                        return;
                    }
                    std::thread::sleep(stream_retry_delay(attempt));
                    attempt = attempt.saturating_add(1);
                    continue;
                }
            };
            let mut exited = false;
            let mut view_gone = false;
            let mut restore_failed = false;
            let mut resume_failed = false;
            let mut crashed = false;
            // Output offset of a snapshot seeded for a foreign checkpoint on
            // this subscription: chunks reflected in it are trimmed by
            // `snapshot_trim` so nothing applies twice. Zero = none.
            let mut snapshot_boundary = 0u64;
            let connected = Instant::now();
            let result =
                client.stream_terminal_operations(&workspace_id, &session_id, offset, |mut chunk| {
                    if cancel.load(Ordering::Relaxed) {
                        return false;
                    }
                    if !chunk.data.is_empty() {
                        crate::terminal::launch_timing::mark(pane_uuid, "first_output");
                    }
                    if !logged_first_output
                        && (chunk.resume.is_some() || !chunk.data.is_empty())
                    {
                        logged_first_output = true;
                        log::debug!(
                            "[host-tab] timing tab={tab_id} click_to_first_output_ms={}",
                            clicked_at.elapsed().as_millis()
                        );
                    }
                    // A resume frame's operations ride with its checkpoint:
                    // the sink applies both, so the unseen-bytes feed below
                    // must not apply the same frame a second time.
                    //
                    // Foreign checkpoint fallback: this closure runs on the
                    // stream worker, so the bounded snapshot RPC here never
                    // touches the UI thread. The snapshot rides on the chunk
                    // for the sink to seed from; on any failure it stays unset
                    // and the sink keeps the historic blank-screen behaviour.
                    let mut chunk_snapshot_offset = 0u64;
                    let foreign_checkpoint = chunk.resume.as_ref().is_some_and(|resume| {
                        dragent_terminal::checkpoint_format::header_is_foreign(&resume.display)
                    });
                    if foreign_checkpoint {
                        let base = chunk.base;
                        let screen = patient_snapshot(
                            || cancel.load(Ordering::Relaxed),
                            |within| {
                                let screen =
                                    client.read_terminal_screen_within(&workspace_id, &session_id, within)?;
                                if screen.output_offset < base {
                                    return Err("older than the stream".into());
                                }
                                dragent_host::screen_protocol::terminal_seed_lenient(&screen)
                                    .map_err(|e| format!("unusable: {e}"))?;
                                Ok(screen)
                            },
                        );
                        match screen {
                            Ok(screen) => {
                                chunk_snapshot_offset = screen.output_offset;
                                chunk.snapshot = Some(screen);
                            }
                            Err(error) => log::warn!(
                                "[host-tab] no screen snapshot for foreign checkpoint tab={tab_id}: {error}"
                            ),
                        }
                        if cancel.load(Ordering::Relaxed) {
                            return false;
                        }
                    }
                    let mut fed_resume = false;
                    if chunk.resume.is_some() {
                        if !feed(&chunk) { restore_failed = true; return false; }
                        fed_resume = true;
                        mirror.next_offset = chunk.base;
                        if chunk_snapshot_offset > 0 {
                            snapshot_boundary = chunk_snapshot_offset;
                        }
                        slot.bind(&workspace_id, &session_id);
                    }
                    // Trim chunks the snapshot already reflects. Operation
                    // frames are atomic, so a straddling frame cannot be
                    // half-applied through its decoded operations: its
                    // post-snapshot suffix is fed raw instead (the sink
                    // parses it onto the seeded screen, starting from the
                    // lenient ground-state assumption). The mirror cursor
                    // only ever lands on frame ends, which are the offsets
                    // a reconnect can safely resume from. Known risk: a
                    // shell hook in the skipped prefix (e.g. the precmd of a
                    // program that exited between the resume frame and the
                    // snapshot) never reaches the core, so its block can
                    // linger until a later hook; the seeded screen and the
                    // repaint nudge still show the right picture meanwhile.
                    let mut trim_handled = false;
                    if !fed_resume && snapshot_boundary > 0 {
                        use crate::workspace::host_mirror::SnapshotTrim;
                        match crate::workspace::host_mirror::snapshot_trim(
                            chunk.base,
                            chunk.data.len() as u64,
                            snapshot_boundary,
                        ) {
                            SnapshotTrim::Live => {
                                snapshot_boundary = 0;
                            }
                            SnapshotTrim::AlreadySeen => {
                                let end =
                                    chunk.base.saturating_add(chunk.data.len() as u64);
                                if chunk.base > mirror.next_offset {
                                    log::error!("[host-tab] gap without checkpoint tab={tab_id} session={session_id}");
                                    return false;
                                }
                                // Overlapping redelivery keeps the cursor where
                                // it is; a fresh chunk advances it to its end.
                                if end > mirror.next_offset {
                                    mirror.next_offset = end;
                                }
                                trim_handled = true;
                            }
                            SnapshotTrim::Straddles { skip } => {
                                if chunk.base != mirror.next_offset {
                                    log::error!("[host-tab] gap without checkpoint tab={tab_id} session={session_id}");
                                    return false;
                                }
                                let boundary = snapshot_boundary;
                                snapshot_boundary = 0;
                                mirror.next_offset =
                                    chunk.base.saturating_add(chunk.data.len() as u64);
                                trim_handled = true;
                                if skip < chunk.data.len() {
                                    let synthetic = dragent_host::TerminalChunk {
                                        resume: None,
                                        snapshot: None,
                                        operations: None,
                                        data: chunk.data[skip..].to_vec(),
                                        base: boundary,
                                        total: chunk.total,
                                        exit_code: chunk.exit_code,
                                    };
                                    if !feed(&synthetic) {
                                        return false;
                                    }
                                }
                            }
                        }
                    }
                    let unseen = if trim_handled {
                        crate::workspace::host_mirror::MirrorFeed {
                            bytes: Vec::new(),
                            gap: false,
                        }
                    } else {
                        mirror.apply_chunk(chunk.base, chunk.total, &chunk.data)
                    };
                    if unseen.gap {
                        log::error!("[host-tab] gap without checkpoint tab={tab_id} session={session_id}");
                        return false;
                    }
                    if !unseen.bytes.is_empty() {
                        // Operation frames are atomic. Never apply a whole decoded
                        // batch to only the unseen suffix of its source bytes.
                        let Some(_operations) = chunk.operations.as_deref() else {
                            return false;
                        };
                        if unseen.bytes.len() != chunk.data.len() {
                            log::error!("[host-tab] unaligned operation replay tab={tab_id}");
                            return false;
                        }
                        if !fed_resume && !feed(&chunk) {
                            return false;
                        }
                    }
                    // Read the durable exit result only at attach or a shell
                    // completion boundary, never on every output/scroll frame.
                    let completed = chunk.operations.as_ref().is_some_and(|checkpoint| {
                        checkpoint.iter().any(|op| {
                            matches!(op, dragent_terminal::operations::Operation::Osc(bytes)
                                if bytes.starts_with(b"7979;precmd;") || bytes.starts_with(b"133;D"))
                        })
                    });
                    let boundary = chunk.resume.is_some() || completed;
                    let record = (boundary || (detect_crashes && chunk.exit_code.is_some()))
                        .then(|| dragent_host::agent_sessions::load(pane_uuid))
                        .flatten()
                        .filter(|r| r.terminal_id == session_id && r.workspace_id == workspace_id);
                    if boundary && record.as_ref().is_some_and(|r| r.resume_failed()) {
                        resume_failed = true;
                        let _ = client.close_terminal(&workspace_id, &session_id);
                        let _ = send(HostStreamMsg::AgentResumeFailed);
                        return false;
                    }
                    // An agent put to sleep was stopped on purpose.
                    // A terminal that won't close would be adopted again by the
                    // recovery, crashed agent and all: leave the pane as it is.
                    if detect_crashes
                        && record.as_ref().is_some_and(|r| r.crashed())
                        && !dragent_host::agent_sessions::is_asleep(pane_uuid)
                    {
                        match client.close_terminal(&workspace_id, &session_id) {
                            Ok(_) => {
                                crashed = true;
                                let _ = send(HostStreamMsg::AgentCrashed);
                                return false;
                            }
                            Err(error) => log::warn!(
                                "[host-tab] crashed agent's terminal didn't close tab={tab_id}: {error}"
                            ),
                        }
                    }
                    offset = mirror.next_offset;
                    exited = chunk.exit_code.is_some();
                    if exited && dragent_host::pty_supervisor::session_interrupted_by_update(&session_id) {
                        let _ = send(HostStreamMsg::RestartedForUpdate);
                        return false;
                    }
                    if !send(HostStreamMsg::Parsed {
                        next_offset: offset,
                        exit_code: chunk.exit_code,
                    }) {
                        view_gone = true;
                        return false;
                    }
                    true
                });
            if restore_failed
                || result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error.contains("terminal state unavailable"))
            {
                let _ = send(HostStreamMsg::RestoreFailed);
                return;
            }
            if resume_failed || crashed || exited || view_gone || cancel.load(Ordering::Relaxed) {
                return;
            }
            attempt = attempt_after(attempt, connected.elapsed());
            if !dropped || attempt > 0 {
                log::info!(
                    "[host-tab] stream ended tab={tab_id} session={session_id} attempt={attempt}: {}",
                    result.as_ref().err().map_or("closed", String::as_str)
                );
            }
            // The stream ended without an exit: is the session gone for good,
            // or was the host just unreachable?
            let gone = result.is_err()
                && client.list_terminals(&workspace_id).is_ok_and(|sessions| {
                    !sessions.iter().any(|s| {
                        s.id == session_id
                            && matches!(s.state, dragent_host::TerminalState::Running)
                    })
                });
            if gone {
                log::info!("[host-tab] session gone tab={tab_id} session={session_id}");
                let message =
                    if dragent_host::pty_supervisor::session_interrupted_by_update(&session_id) {
                        HostStreamMsg::RestartedForUpdate
                    } else {
                        HostStreamMsg::Gone
                    };
                let _ = send(message);
                return;
            }
            if !send(HostStreamMsg::Unavailable) {
                return;
            }
            dropped = true;
            std::thread::sleep(stream_retry_delay(attempt));
            attempt = attempt.saturating_add(1);
        }
    });
}

/// How often the stream was tried in vain, after it held for `held`. One that
/// breaks again as soon as its screen arrived counts: starting over at once
/// would redraw the pane several times a second for as long as it breaks.
fn attempt_after(attempt: u32, held: Duration) -> u32 {
    if held < STREAM_HOLDS {
        attempt
    } else {
        0
    }
}

/// A stream that lasted this long worked.
const STREAM_HOLDS: Duration = Duration::from_secs(5);

/// Reconnect backoff for a dropped stream: 250 ms doubling to 5 s.
pub(super) fn stream_retry_delay(attempt: u32) -> Duration {
    Duration::from_millis((250u64 << attempt.min(5)).min(5_000))
}

/// Backoff between attempts to bind a tab to the host: 1 s, 2 s, 4 s, 8 s,
/// then every 15 s. The tab stays host-backed the whole time.
pub(super) fn host_retry_delay(attempt: u32) -> Duration {
    Duration::from_secs((1u64 << attempt.min(4)).min(15))
}

/// While a remote tab's machine isn't connected, look again every two
/// seconds: it's a local lookup, so the tab attaches as soon as the machine
/// connects (it never connects the machine itself).
pub(super) fn host_retry_delay_for(attempt: u32, error: &str) -> Duration {
    if error == crate::remote_fs::NOT_CONNECTED {
        Duration::from_secs(2)
    } else {
        host_retry_delay(attempt)
    }
}

/// Retrying can't bring a deleted folder back, and a tab that keeps retrying
/// never takes input. It stops and offers its recovery actions instead.
pub(super) fn is_missing_folder(error: &str) -> bool {
    error.starts_with("project root unavailable")
}

pub(super) fn missing_folder_notice(folder: &std::path::Path) -> String {
    format!(
        "This terminal's folder can't be found: {}. Restore it and start a new session, or close this tab.",
        folder.display()
    )
}

/// The tab's notice while it retries: waiting for its machine is not a
/// failure, so it isn't shown as one. For a remote machine the centered wait
/// card repeats the workspace banner's state and offers Try again.
pub(super) fn show_host_retry(
    tv: &mut crate::terminal::TerminalView,
    delay: Duration,
    error: &str,
    machine_id: Option<&str>,
    ctx: &mut warpui::ViewContext<crate::terminal::TerminalView>,
) {
    if error == crate::remote_fs::NOT_CONNECTED {
        tv.set_host_notice(
            Some(
                "Waiting for this machine to connect… If it doesn't, check it in Settings → Machines."
                    .into(),
            ),
            ctx,
        );
        if let Some(machine_id) = machine_id {
            show_machine_wait(tv, machine_id, ctx);
        }
    } else {
        tv.set_host_error_notice(host_retry_notice(delay, error), ctx);
    }
}

/// Show the centered machine-wait card for `machine_id` while its terminal
/// is unreachable. Set AFTER any `set_host_notice`, which clears the card.
pub(super) fn show_machine_wait(
    tv: &mut crate::terminal::TerminalView,
    machine_id: &str,
    ctx: &mut warpui::ViewContext<crate::terminal::TerminalView>,
) {
    let snapshot = crate::workspace::remote_banner::machine_snapshot(ctx, machine_id, false);
    if snapshot.status != crate::settings::machines_store::MachineStatus::Connected {
        if let Some(state) = crate::workspace::remote_banner::banner_state(&snapshot) {
            tv.set_host_wait(
                Some(crate::terminal::view::terminal_host_wait::HostWait {
                    machine_id: machine_id.to_string(),
                    title: state.title,
                    detail: state.detail,
                }),
                ctx,
            );
        }
    }
}

pub(super) fn host_retry_notice(delay: Duration, error: &str) -> String {
    // Classified failures (refused, timed out, sign-in refused…) read as a
    // title plus next step; unclassified errors keep their raw text, which
    // is usually the more specific diagnostic.
    let failure = crate::settings::connect_errors::describe(error, None, None);
    let shown = if failure.kind == crate::settings::connect_errors::ConnectErrorKind::Other {
        error.trim_end_matches('.').to_string()
    } else {
        failure.display().trim_end_matches('.').to_string()
    };
    format!(
        "Terminal connection failed: {shown}. Retrying in {}s…",
        delay.as_secs().max(1)
    )
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn stream_retry_backs_off_and_caps() {
        let ms: Vec<u128> = (0..8).map(|n| stream_retry_delay(n).as_millis()).collect();
        assert_eq!(ms, vec![250, 500, 1000, 2000, 4000, 5000, 5000, 5000]);
    }

    #[test]
    fn host_retry_backs_off_and_caps() {
        let secs: Vec<u64> = (0..7).map(|n| host_retry_delay(n).as_secs()).collect();
        assert_eq!(secs, vec![1, 2, 4, 8, 15, 15, 15]);
        // Waiting for a remote tab's machine polls a local lookup, briefly.
        let waiting: Vec<u64> = (0..7)
            .map(|n| host_retry_delay_for(n, crate::remote_fs::NOT_CONNECTED).as_secs())
            .collect();
        assert_eq!(waiting, vec![2; 7]);
        assert_eq!(host_retry_delay_for(3, "refused").as_secs(), 8);
        assert_eq!(
            host_retry_notice(Duration::from_secs(4), "It went away."),
            "Terminal connection failed: It went away. Retrying in 4s…"
        );
    }

    #[test]
    fn only_a_missing_folder_stops_retrying() {
        assert!(is_missing_folder(
            "project root unavailable: The system cannot find the path specified. (os error 3)"
        ));
        assert!(!is_missing_folder("refused"));
        assert!(!is_missing_folder(crate::remote_fs::NOT_CONNECTED));
    }
}
