//! Terminal-session RPCs on [`HostClient`]: create, list, read, resize,
//! colour and close the PTY sessions a home owns. Moved verbatim from
//! `client.rs`; behaviour unchanged.
use super::{HostClient, TerminalChunk};
use crate::protocol::{
    Request, RequestEnvelope, Response, TerminalSession, WorktreeHome, PROTOCOL_VERSION,
};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// Whether each host instance (by endpoint token) accepted the combined
/// create the last time it was probed. One `GetHostInfo` per host lifetime
/// buys every later tab a single round trip.
static COMBINED_CREATE: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

fn combined_create_cached(token: &str) -> Option<bool> {
    COMBINED_CREATE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|map| map.get(token).copied())
}

fn combined_create_remember(token: &str, supported: bool) {
    let mut guard = COMBINED_CREATE.lock().unwrap_or_else(|p| p.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .insert(token.to_string(), supported);
}

impl HostClient {
    // ── Phase 6.2: terminal sessions owned per home ──

    pub fn create_terminal(
        &self,
        workspace_id: &str,
        worktree_id: &str,
        command: Option<&str>,
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<crate::protocol::TerminalSession, String> {
        self.create_terminal_with_shell(workspace_id, worktree_id, command, cwd, cols, rows, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_terminal_with_shell(
        &self,
        workspace_id: &str,
        worktree_id: &str,
        command: Option<&str>,
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
        shell: Option<&str>,
    ) -> Result<crate::protocol::TerminalSession, String> {
        self.create_terminal_with_env(
            workspace_id,
            worktree_id,
            command,
            cwd,
            cols,
            rows,
            shell,
            None,
        )
    }

    /// Like [`Self::create_terminal_with_shell`], plus extra variables in
    /// the new shell's environment.
    #[allow(clippy::too_many_arguments)]
    pub fn create_terminal_with_env(
        &self,
        workspace_id: &str,
        worktree_id: &str,
        command: Option<&str>,
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
        shell: Option<&str>,
        env: Option<std::collections::BTreeMap<String, String>>,
    ) -> Result<crate::protocol::TerminalSession, String> {
        match self.rpc_with_timeout(
            Request::CreateTerminal {
                workspace_id: workspace_id.to_string(),
                worktree_id: worktree_id.to_string(),
                command: command.map(|s| s.to_string()),
                shell: shell.map(str::to_string),
                cwd: cwd.map(|s| s.to_string()),
                cols,
                rows,
                env,
            },
            Duration::from_secs(60),
        )? {
            Response::TerminalOpened { session } => Ok(session),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    /// Whether this host accepts the combined create (see
    /// [`Request::CreateWorkspaceTerminal`]). Probed once per host instance
    /// and cached by endpoint token; a failed probe answers `false` for
    /// this call only (the legacy path then surfaces the real error).
    pub fn supports_combined_create(&self) -> bool {
        let Ok(endpoint) = self.current_endpoint() else {
            return false;
        };
        if let Some(supported) = combined_create_cached(&endpoint.token) {
            return supported;
        }
        match self.host_info() {
            Ok(info) => {
                combined_create_remember(&endpoint.token, info.combined_terminal_create);
                info.combined_terminal_create
            }
            Err(_) => false,
        }
    }

    /// Create a tab's workspace + home + terminal: one round trip when the
    /// host supports the combined request, else the legacy three-call
    /// sequence (what older remote runtimes still speak). A combined
    /// attempt that fails falls back the same way, so a host that answered
    /// the probe but cannot do the work never strands a tab.
    #[allow(clippy::too_many_arguments)]
    pub fn create_tab_terminal(
        &self,
        anchor_root: &str,
        cwd: &str,
        shell: Option<&str>,
        env: Option<std::collections::BTreeMap<String, String>>,
        cols: u16,
        rows: u16,
    ) -> Result<(String, WorktreeHome, TerminalSession), String> {
        // Only a host that advertised the combined request gets it, so a
        // failure is never "older runtime": it is returned as is (the tab's
        // bind retry handles it). Falling back here could open a second shell
        // when the first create landed but its answer was lost, and would
        // switch the fast path off over an ordinary error.
        if self.supports_combined_create() {
            return match self.rpc_pooled(
                Request::CreateWorkspaceTerminal {
                    root: anchor_root.to_string(),
                    local: self.remote_connection().is_none(),
                    command: None,
                    shell: shell.map(str::to_string),
                    cwd: Some(cwd.to_string()),
                    cols,
                    rows,
                    env: env.clone(),
                },
                Duration::from_secs(60),
            )? {
                Response::WorkspaceTerminalOpened {
                    workspace_id,
                    home,
                    session,
                } => Ok((workspace_id, home, session)),
                other => Err(format!("unexpected answer to terminal create: {other:?}")),
            };
        }
        let workspace_id = if self.remote_connection().is_some() {
            self.create_workspace(anchor_root)?
        } else {
            self.create_local_workspace(anchor_root)?
        };
        let home = self.ensure_terminal_home(&workspace_id, anchor_root, cwd)?;
        let session = self.create_terminal_with_env(
            &workspace_id,
            &home.id,
            None,
            Some(cwd),
            cols,
            rows,
            shell,
            env,
        )?;
        Ok((workspace_id, home, session))
    }

    pub fn list_terminals(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<crate::protocol::TerminalSession>, String> {
        match self.rpc(Request::ListTerminals {
            workspace_id: workspace_id.to_string(),
        })? {
            Response::TerminalList { sessions } => Ok(sessions),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn terminal(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<crate::protocol::TerminalSession, String> {
        match self.rpc(Request::GetTerminal {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
        })? {
            Response::TerminalSnapshot(session) => Ok(session),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn send_terminal_input(
        &self,
        workspace_id: &str,
        session_id: &str,
        data: &[u8],
    ) -> Result<(), String> {
        match self.rpc(Request::SendTerminalInput {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
            data: data.to_vec(),
        })? {
            Response::Ack => Ok(()),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    /// Terminal input for the typing hot path. On a remote machine the
    /// bytes go out on a forwarded connection that is already open and
    /// the acknowledgement is not waited for (the host still processes
    /// the frame), so keystrokes neither pay a fresh channel opening nor
    /// serialise behind round trips. Local clients keep the waited RPC.
    pub fn send_terminal_input_fast(
        &self,
        workspace_id: &str,
        session_id: &str,
        data: &[u8],
    ) -> Result<(), String> {
        #[cfg(not(target_family = "wasm"))]
        if let Some(remote) = &self.remote {
            let endpoint = self.current_endpoint()?;
            let envelope = RequestEnvelope {
                version: PROTOCOL_VERSION,
                token: endpoint.token.clone(),
                client_id: self.client_id.clone(),
                request: Request::SendTerminalInput {
                    workspace_id: workspace_id.to_string(),
                    session_id: session_id.to_string(),
                    data: data.to_vec(),
                },
            };
            return remote.input_pool().send(&endpoint, &envelope);
        }
        self.send_terminal_input(workspace_id, session_id, data)
    }

    pub fn read_terminal(
        &self,
        workspace_id: &str,
        session_id: &str,
        max_lines: Option<usize>,
    ) -> Result<(String, bool, Option<i32>), String> {
        match self.rpc(Request::ReadTerminal {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
            max_lines,
        })? {
            Response::TerminalOutput {
                text,
                alive,
                exit_code,
            } => Ok((text, alive, exit_code)),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn read_terminal_screen(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<crate::screen_protocol::TerminalScreen, String> {
        match self.rpc(Request::ReadTerminalScreen {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
        })? {
            Response::TerminalScreen(screen) => Ok(screen),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    /// Like [`Self::read_terminal_screen`], but gives up after `timeout`:
    /// for callers that serve others on the same thread (a phone's requests).
    pub fn read_terminal_screen_within(
        &self,
        workspace_id: &str,
        session_id: &str,
        timeout: Duration,
    ) -> Result<crate::screen_protocol::TerminalScreen, String> {
        match self.rpc_pooled(
            Request::ReadTerminalScreen {
                workspace_id: workspace_id.to_string(),
                session_id: session_id.to_string(),
            },
            timeout,
        )? {
            Response::TerminalScreen(screen) => Ok(screen),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn read_terminal_since(
        &self,
        workspace_id: &str,
        session_id: &str,
        offset: u64,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, u64, u64), String> {
        self.read_terminal_chunk(workspace_id, session_id, offset, max_bytes)
            .map(|chunk| (chunk.data, chunk.base, chunk.total))
    }

    /// Delta read plus the shell's exit status (`None` while running).
    pub fn read_terminal_chunk(
        &self,
        workspace_id: &str,
        session_id: &str,
        offset: u64,
        max_bytes: usize,
    ) -> Result<TerminalChunk, String> {
        match self.rpc(Request::ReadTerminalSince {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
            offset,
            max_bytes,
        })? {
            Response::TerminalData {
                data,
                base,
                total,
                exit_code,
            } => Ok(TerminalChunk {
                resume: None,
                snapshot: None,
                operations: None,
                data,
                base,
                total,
                exit_code,
            }),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn resize_terminal(
        &self,
        workspace_id: &str,
        session_id: &str,
        cols: u16,
        rows: u16,
    ) -> Result<crate::protocol::TerminalSession, String> {
        match self.rpc(Request::ResizeTerminal {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
            cols,
            rows,
        })? {
            Response::TerminalSnapshot(session) => Ok(session),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn set_terminal_colors(
        &self,
        workspace_id: &str,
        session_id: &str,
        colors: crate::screen_protocol::TerminalColors,
    ) -> Result<(), String> {
        match self.rpc(Request::SetTerminalColors {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
            colors,
        })? {
            Response::Ack => Ok(()),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }

    pub fn close_terminal(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> Result<crate::protocol::TerminalSession, String> {
        match self.rpc(Request::CloseTerminal {
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
        })? {
            Response::TerminalSnapshot(session) => Ok(session),
            other => Err(format!("unexpected response: {other:?}")),
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod combined_create_tests {
    use super::*;
    use crate::protocol::{
        HomeKind, HostInfo, ResponseEnvelope, TerminalState, WorktreeHome, WorktreeState,
    };
    use crate::transport::Listener;
    use std::sync::Arc;

    fn dummy_home() -> WorktreeHome {
        WorktreeHome {
            id: "home-1".into(),
            workspace_id: "ws-1".into(),
            flow: "project".into(),
            path: "/tmp".into(),
            repo: None,
            ports: Vec::new(),
            sessions: Vec::new(),
            state: WorktreeState::Live,
            created_at_unix_ms: 0,
            kind: HomeKind::Root,
        }
    }

    fn dummy_session() -> TerminalSession {
        TerminalSession {
            id: "term-1".into(),
            workspace_id: "ws-1".into(),
            worktree_id: "home-1".into(),
            cwd: "/tmp".into(),
            cols: 80,
            rows: 24,
            state: TerminalState::Running,
            created_at_unix_ms: 0,
        }
    }

    /// A stand-in host: one request per connection. `combined` is what its
    /// `GetHostInfo` claims; with `drop_combined` it hangs up on the
    /// combined request the way an older runtime does at decode.
    fn fake_host(
        listener: Listener,
        combined: bool,
        drop_combined: bool,
        seen: Arc<Mutex<Vec<String>>>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || loop {
            let Ok(stream) = listener.accept() else {
                return;
            };
            let seen = seen.clone();
            std::thread::spawn(move || {
                let Ok(env) = crate::protocol::read_message::<RequestEnvelope>(&mut &stream) else {
                    return;
                };
                let (label, reply) = match &env.request {
                    Request::GetHostInfo => (
                        "get-host-info",
                        Response::HostInfo(HostInfo {
                            host_id: "test-host".into(),
                            version: PROTOCOL_VERSION,
                            pid: 0,
                            started_at_unix_ms: 0,
                            combined_terminal_create: combined,
                        }),
                    ),
                    Request::CreateWorkspaceTerminal { .. } => {
                        if drop_combined {
                            seen.lock().unwrap().push("combined".into());
                            return; // hang up: an old runtime's decode failure
                        }
                        (
                            "combined",
                            Response::WorkspaceTerminalOpened {
                                workspace_id: "ws-1".into(),
                                home: dummy_home(),
                                session: dummy_session(),
                            },
                        )
                    }
                    Request::CreateLocalWorkspace { .. } | Request::CreateWorkspace { .. } => (
                        "create-workspace",
                        Response::WorkspaceCreated {
                            workspace_id: "ws-1".into(),
                        },
                    ),
                    Request::EnsureHome { .. } => {
                        ("ensure-home", Response::HomeEnsured { home: dummy_home() })
                    }
                    Request::CreateTerminal { .. } => (
                        "create-terminal",
                        Response::TerminalOpened {
                            session: dummy_session(),
                        },
                    ),
                    _ => ("other", Response::Ack),
                };
                seen.lock().unwrap().push(label.into());
                let env = ResponseEnvelope {
                    version: PROTOCOL_VERSION,
                    result: Ok(reply),
                };
                let mut out = &stream;
                let _ = crate::protocol::write_message(&mut out, &env);
            });
        })
    }

    fn client_for(listener: &Listener, token: &str) -> HostClient {
        HostClient {
            endpoint: crate::protocol::ServiceEndpoint {
                version: PROTOCOL_VERSION,
                build_id: String::new(),
                port: listener.port(),
                socket: None,
                token: token.into(),
                pid: 0,
                host_id: "test-host".into(),
                started_at_unix_ms: 0,
            },
            client_id: "test".into(),
            local_endpoint: None,
            remote: None,
        }
    }

    fn labels(seen: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        seen.lock().unwrap().clone()
    }

    #[test]
    fn combined_capable_host_creates_in_one_round_trip() {
        let listener = Listener::bind_local(None, &[]).expect("bind");
        let client = client_for(&listener, "combined-capable");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let _host = fake_host(listener, true, false, seen.clone());
        let root = std::env::temp_dir();
        let (workspace_id, home, session) = client
            .create_tab_terminal(
                &root.to_string_lossy(),
                &root.to_string_lossy(),
                None,
                None,
                80,
                24,
            )
            .expect("combined create");
        assert_eq!(workspace_id, "ws-1");
        assert_eq!(home.id, "home-1");
        assert_eq!(session.id, "term-1");
        assert_eq!(labels(&seen), vec!["get-host-info", "combined"]);
    }

    #[test]
    fn older_runtime_without_combined_create_uses_three_calls() {
        let listener = Listener::bind_local(None, &[]).expect("bind");
        let client = client_for(&listener, "combined-older");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let _host = fake_host(listener, false, false, seen.clone());
        let root = std::env::temp_dir();
        let (workspace_id, home, session) = client
            .create_tab_terminal(
                &root.to_string_lossy(),
                &root.to_string_lossy(),
                None,
                None,
                80,
                24,
            )
            .expect("legacy create");
        assert_eq!(workspace_id, "ws-1");
        assert_eq!(home.id, "home-1");
        assert_eq!(session.id, "term-1");
        assert_eq!(
            labels(&seen),
            vec![
                "get-host-info",
                "create-workspace",
                "ensure-home",
                "create-terminal"
            ]
        );
    }

    #[test]
    fn a_failed_combined_create_is_returned_without_a_second_create() {
        let listener = Listener::bind_local(None, &[]).expect("bind");
        let client = client_for(&listener, "combined-dropped");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let _host = fake_host(listener, true, true, seen.clone());
        let root = std::env::temp_dir();
        let result = client.create_tab_terminal(
            &root.to_string_lossy(),
            &root.to_string_lossy(),
            None,
            None,
            80,
            24,
        );
        assert!(result.is_err());
        // No legacy create after it: the first may have opened a shell.
        assert_eq!(labels(&seen), vec!["get-host-info", "combined"]);
        // One failure doesn't switch the fast path off.
        assert!(client.supports_combined_create());
    }
}
