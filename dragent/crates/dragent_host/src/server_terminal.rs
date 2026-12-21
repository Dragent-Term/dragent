//! Terminal create/close handlers for the host service (split from
//! `server_connection` so that file stays bounded).

use super::protocol::*;
use super::server::{broadcast, reply, Shared};
use super::server_agents::{daemon_call, daemon_session};
use super::transport::Stream;

/// `CreateWorkspaceTerminal`: workspace + home + terminal in one round
/// trip. Each step is exactly the standalone RPC's work (same locks, same
/// drop order, same error strings); doing them back to back here only
/// saves the client's two extra connections and round trips.
#[cfg(not(target_family = "wasm"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_create_workspace_terminal(
    shared: &Shared,
    stream: &Stream,
    root: String,
    local: bool,
    command: Option<String>,
    shell: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    env: Option<std::collections::BTreeMap<String, String>>,
) {
    // Workspace (same authority and errors as the standalone RPCs).
    let workspace_id = {
        let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
        match workspaces.as_ref() {
            Some(registry) => {
                let created = if local {
                    registry.create_local(&root)
                } else {
                    registry.create(&root)
                };
                match created {
                    Ok(id) => id,
                    Err(error) => {
                        reply(stream, Err(format!("{error:#}")));
                        return;
                    }
                }
            }
            None => {
                reply(stream, Err("workspace authority unavailable".to_string()));
                return;
            }
        }
    };
    broadcast(
        shared,
        &Event::WorkspaceCreated {
            workspace_id: workspace_id.clone(),
        },
    );
    // Home: canonicalize root and cwd; the home is the root when cwd lives
    // inside it, else the cwd directory itself. This mirrors the client's
    // `ensure_terminal_home` selection, done where the paths exist.
    let root_path = match std::path::Path::new(&root).canonicalize() {
        Ok(path) => path,
        Err(error) => {
            reply(stream, Err(format!("project root unavailable: {error}")));
            return;
        }
    };
    let requested = match &cwd {
        Some(dir) => {
            let raw = std::path::PathBuf::from(dir);
            if raw.is_absolute() {
                raw
            } else {
                root_path.join(raw)
            }
        }
        None => root_path.clone(),
    };
    let cwd_path = match requested.canonicalize() {
        Ok(path) => path,
        Err(error) => {
            reply(stream, Err(format!("cwd unavailable: {error}")));
            return;
        }
    };
    let home_path = if cwd_path.starts_with(&root_path) {
        root_path
    } else {
        cwd_path
    };
    let home = {
        let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
        match worktrees.as_ref() {
            Some(manager) => {
                match manager.ensure_root_home(&workspace_id, &home_path.to_string_lossy()) {
                    Ok(home) => home,
                    Err(error) => {
                        reply(stream, Err(format!("{error:#}")));
                        return;
                    }
                }
            }
            None => {
                reply(stream, Err("worktree authority unavailable".to_string()));
                return;
            }
        }
    };
    // Terminal through the daemon, then attach — the CreateTerminal arm's
    // steps, unchanged.
    let created = daemon_call(
        shared,
        DaemonRequest::CreateTerminal {
            home: home.clone(),
            workspace_id: workspace_id.clone(),
            command,
            shell,
            cwd,
            cols,
            rows,
            env,
        },
    );
    let session = match created {
        Ok(DaemonResponse::TerminalOpened { session }) => session,
        Ok(other) => {
            reply(stream, Err(format!("unexpected response: {other:?}")));
            return;
        }
        Err(error) => {
            reply(stream, Err(error));
            return;
        }
    };
    let attached = {
        let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
        match worktrees.as_ref() {
            Some(manager) => manager.attach_session(&home.id, &session.id),
            None => Err(anyhow::anyhow!("worktree authority unavailable")),
        }
    };
    match attached {
        Ok(_) => {
            broadcast(
                shared,
                &Event::TerminalOpened {
                    workspace_id: workspace_id.clone(),
                    session_id: session.id.clone(),
                },
            );
            reply(
                stream,
                Ok(Response::WorkspaceTerminalOpened {
                    workspace_id,
                    home,
                    session,
                }),
            );
        }
        Err(error) => {
            // Attach failed: dispose the orphaned PTY.
            shared.pty.close_session(&session.id);
            reply(stream, Err(format!("{error:#}")));
        }
    }
}

/// `CloseTerminal`, moved verbatim from `server_connection`.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn handle_close_terminal(
    shared: &Shared,
    stream: &Stream,
    workspace_id: String,
    session_id: String,
) {
    // Fetch metadata first (ownership gate) so we can detach after.
    let meta = match daemon_session(shared, &workspace_id, &session_id) {
        Ok(meta) => meta,
        Err(error) => {
            reply(stream, Err(error));
            return;
        }
    };
    // Daemon close is idempotent (Ack even when unknown); teardown
    // races stay silent.
    if let Err(error) = daemon_call(
        shared,
        DaemonRequest::CloseTerminal {
            session_id: session_id.clone(),
        },
    ) {
        reply(stream, Err(error));
        return;
    }
    shared
        .start_gate
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .terminal_closed(&session_id, std::time::Instant::now());
    // Best-effort detach from the home (already gone after teardown).
    {
        let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(manager) = worktrees.as_ref() {
            let _ = manager.detach_session(&meta.worktree_id, &session_id);
        }
    }
    // Phase 6.3: a closed terminal also drops its agent run
    // record (best-effort — plain terminals simply miss).
    {
        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(registry) = agents.as_ref() {
            registry.drop_run(&session_id);
        }
    }
    broadcast(
        shared,
        &Event::TerminalClosed {
            workspace_id: workspace_id.clone(),
            session_id: session_id.clone(),
        },
    );
    reply(stream, Ok(Response::TerminalSnapshot(meta)));
}
