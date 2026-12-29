//! Per-connection request handling for the host service (split from `server`).
use super::protocol::*;
use super::server::{broadcast, now_ms, reply, Shared};
use super::server_agents::*;
use super::server_service::ActiveConnection;
use super::transport::Stream;
use std::sync::{atomic::Ordering, Arc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) fn handle_connection(stream: Stream, shared: Arc<Shared>) {
    // Accepted sockets inherit the listener's non-blocking mode on
    // macOS/BSD; streams need blocking writes with timeouts.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = match super::protocol::read_frame(&mut &stream) {
        Ok(payload) => payload,
        Err(_) => return,
    };
    if let Some(token) = payload.strip_prefix(super::protocol::HOST_UPDATE_MAGIC) {
        if !super::protocol::tokens_equal(&String::from_utf8_lossy(token), &shared.token) {
            let _ = super::protocol::write_frame(&mut &stream, b"ERR unauthorized");
            return;
        }
        // Preserve the separate PTY owner; ordinary Shutdown remains explicit
        // and destructive. This handshake is independent of RPC versions.
        shared.preserve_pty_on_exit.store(true, Ordering::SeqCst);
        shared.shutdown.store(true, Ordering::SeqCst);
        let _ = super::protocol::write_frame(&mut &stream, b"OK");
        broadcast(&shared, &Event::ShutdownNotice);
        return;
    }
    let envelope: RequestEnvelope = match super::protocol::decode_message(&payload) {
        Ok(envelope) => envelope,
        Err(_) => return super::server::refuse_unknown(&stream, &shared, &payload),
    };
    if !super::protocol::tokens_equal(&envelope.token, &shared.token) {
        reply(&stream, Err("unauthorized".to_string()));
        return;
    }
    // Shutdown is honored across versions when the token matches (lets a new
    // client evict a stale host), like the index service.
    if matches!(envelope.request, Request::Shutdown) {
        reply(&stream, Ok(Response::Ack));
        broadcast(&shared, &Event::ShutdownNotice);
        shared.shutdown.store(true, Ordering::SeqCst);
        return;
    }
    if envelope.version != PROTOCOL_VERSION {
        reply(
            &stream,
            Err(format!(
                "protocol mismatch (host {}, client {})",
                PROTOCOL_VERSION, envelope.version
            )),
        );
        return;
    }
    {
        let mut clients = shared.clients.lock().unwrap_or_else(|p| p.into_inner());
        clients.insert(envelope.client_id.clone(), now_ms());
    }
    let _active = ActiveConnection::new(&shared);
    match envelope.request {
        #[cfg(not(target_family = "wasm"))]
        Request::Development(request) => reply(
            &stream,
            super::development::execute(request).map(Response::Development),
        ),
        #[cfg(target_family = "wasm")]
        Request::Development(_) => reply(
            &stream,
            Err("development host operations unavailable on wasm".into()),
        ),
        #[cfg(not(target_family = "wasm"))]
        Request::Team(request) => {
            let changes = request.changes();
            let result = super::team::execute(request);
            if let (Some(team_id), Ok(response)) = (changes, &result) {
                let team_id = match response {
                    super::team::TeamResponse::Team(team) => team.id.clone(),
                    _ => team_id,
                };
                broadcast(&shared, &Event::TeamChanged { team_id });
            }
            // A seat that followed its conversation to a new pane.
            for team_id in super::team::take_reseated() {
                broadcast(&shared, &Event::TeamChanged { team_id });
            }
            reply(&stream, result.map(Response::Team))
        }
        #[cfg(target_family = "wasm")]
        Request::Team(_) => reply(&stream, Err("teams unavailable on wasm".into())),
        #[cfg(not(target_family = "wasm"))]
        Request::Chat(request) => shared.chats.serve(&stream, request),
        #[cfg(target_family = "wasm")]
        Request::Chat(_) => reply(&stream, Err("chats unavailable on wasm".into())),
        Request::Coordination {
            tool,
            arguments,
            caller,
        } => {
            #[cfg(not(target_family = "wasm"))]
            let result = serde_json::from_value::<super::team_commands::Caller>(caller)
                .map_err(|e| e.to_string())
                .and_then(|caller| {
                    super::service_relay::dispatch(&tool, &arguments, &caller)
                        .unwrap_or_else(|| super::team_runtime::call(&tool, &arguments, &caller))
                });
            #[cfg(target_family = "wasm")]
            let result: Result<serde_json::Value, String> =
                Err("Coordination unavailable on wasm".into());
            reply(&stream, result.map(Response::Coordination));
        }
        Request::Ping => reply(&stream, Ok(Response::Pong)),
        Request::GetHostInfo => reply(&stream, Ok(Response::HostInfo(shared.info.clone()))),
        Request::GetRuntimeState => {
            #[cfg(not(target_family = "wasm"))]
            let state = {
                let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
                let count = workspaces.as_ref().map(|w| w.list().len()).unwrap_or(0) as u32;
                // Daemon census (empty workspace lists all); degraded to
                // zero when the daemon cannot serve.
                let terminals = match daemon_call(
                    &shared,
                    DaemonRequest::ListTerminals {
                        workspace_id: String::new(),
                    },
                ) {
                    Ok(DaemonResponse::TerminalList { sessions }) => sessions.len() as u32,
                    _ => 0,
                };
                let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                let agent_runs = agents.as_ref().map(|r| r.run_count()).unwrap_or(0) as u32;
                crate::protocol::RuntimeState {
                    workspaces: count,
                    agents: agent_runs,
                    terminals,
                }
            };
            #[cfg(target_family = "wasm")]
            let state = crate::protocol::RuntimeState::default();
            reply(&stream, Ok(Response::RuntimeState(state)))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::RunGit {
            root,
            args,
            stdin,
            env,
            env_remove,
        } => match run_git_process(&root, &args, &stdin, &env, &env_remove) {
            Ok(output) => reply(
                &stream,
                Ok(Response::GitOutput {
                    status: output.status.code().unwrap_or(-1),
                    stdout: output.stdout,
                    stderr: output.stderr,
                }),
            ),
            Err(error) => reply(&stream, Err(format!("git execution failed: {error}"))),
        },
        Request::Heartbeat => {
            broadcast(
                &shared,
                &Event::HeartbeatAck {
                    client_id: envelope.client_id.clone(),
                },
            );
            reply(&stream, Ok(Response::Ack))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ListWorkspaces => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => reply(
                    &stream,
                    Ok(Response::WorkspaceList {
                        workspace_ids: registry.list(),
                    }),
                ),
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CreateWorkspace { root } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.create(&root) {
                    Ok(id) => {
                        drop(workspaces);
                        broadcast(
                            &shared,
                            &Event::WorkspaceCreated {
                                workspace_id: id.clone(),
                            },
                        );
                        reply(&stream, Ok(Response::WorkspaceCreated { workspace_id: id }));
                    }
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CreateLocalWorkspace { root } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.create_local(&root) {
                    Ok(id) => {
                        drop(workspaces);
                        broadcast(
                            &shared,
                            &Event::WorkspaceCreated {
                                workspace_id: id.clone(),
                            },
                        );
                        reply(&stream, Ok(Response::WorkspaceCreated { workspace_id: id }));
                    }
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::GetWorkspaceState { workspace_id } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref().and_then(|r| r.snapshot(&workspace_id)) {
                Some(snapshot) => reply(&stream, Ok(Response::WorkspaceStateSnapshot(snapshot))),
                None => reply(&stream, Err(format!("unknown workspace {workspace_id}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AcceptWorkspaceCommand {
            workspace_id,
            command,
        } => {
            let accepted = {
                let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
                match workspaces.as_ref() {
                    Some(registry) => registry.accept(&workspace_id, &command),
                    None => Err(anyhow::anyhow!("workspace authority unavailable")),
                }
            };
            match accepted {
                Ok(envelopes) => {
                    broadcast(
                        &shared,
                        &Event::WorkspaceUpdated {
                            workspace_id: workspace_id.clone(),
                        },
                    );
                    // Immediate scheduler pass on state change (the tick
                    // covers the rest). Decisions broadcast only on change.
                    let decision = {
                        let workspaces =
                            shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
                        workspaces.as_ref().and_then(|registry| {
                            registry
                                .state_cloned(&workspace_id)
                                .and_then(|state| shared.scheduler.evaluate(&workspace_id, &state))
                        })
                    };
                    if let Some(projection) = decision {
                        broadcast(
                            &shared,
                            &Event::SchedulerEvaluated {
                                workspace_id: workspace_id.clone(),
                                ready_tasks: projection.ready_task_ids.len(),
                                launchable_tasks: projection.launchable_task_ids.len(),
                                work_complete: projection.work_complete,
                            },
                        );
                    }
                    reply(
                        &stream,
                        Ok(Response::WorkspaceEventsAccepted {
                            count: envelopes.len(),
                        }),
                    );
                }
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::SaveWorkspaceProject { project } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.save_project(&project) {
                    Ok(()) => reply(&stream, Ok(Response::Ack)),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::SaveWorkspaceWorkItem { work_item } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.save_work_item(&work_item) {
                    Ok(()) => reply(&stream, Ok(Response::Ack)),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::SaveWorkspaceEvent { event } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.save_event(&event) {
                    Ok(()) => reply(&stream, Ok(Response::Ack)),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::LoadWorkspaceProject { project_id } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.load_project(&project_id) {
                    Ok(project) => reply(&stream, Ok(Response::WorkspaceProjectLoaded { project })),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::LoadRecentWorkspaceEvents { limit } => {
            let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            match workspaces.as_ref() {
                Some(registry) => match registry.load_recent_events(limit) {
                    Ok(events) => reply(&stream, Ok(Response::WorkspaceEventList { events })),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("workspace authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::GetSchedulerStatus { workspace_id } => {
            // Live evaluation against current canonical state (no UI needed).
            let status = {
                let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
                workspaces.as_ref().and_then(|registry| {
                    registry.state_cloned(&workspace_id).and_then(|state| {
                        crate::scheduler::evaluate_workspace(&state).map(|projection| {
                            crate::protocol::SchedulerStatus::from_projection(
                                &workspace_id,
                                &projection,
                            )
                        })
                    })
                })
            };
            // Distinguish "unknown workspace" (None) from "no plan yet" by
            // re-checking membership when there is no projection.
            let status = match status {
                Some(status) => Some(status),
                None => {
                    let known = shared
                        .workspaces
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .as_ref()
                        .map(|r| r.list().contains(&workspace_id))
                        .unwrap_or(false);
                    known.then(|| crate::protocol::SchedulerStatus::no_plan(&workspace_id))
                }
            };
            reply(&stream, Ok(Response::SchedulerStatusReport { status }))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CreateWorktree {
            workspace_id,
            flow,
            repo_root,
            branch,
        } => {
            let created = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => {
                        manager.create_worktree(&workspace_id, &flow, &repo_root, &branch)
                    }
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match created {
                Ok(home) => {
                    broadcast(
                        &shared,
                        &Event::WorktreeCreated {
                            workspace_id: home.workspace_id.clone(),
                            worktree_id: home.id.clone(),
                        },
                    );
                    reply(&stream, Ok(Response::WorktreeCreated { home }));
                }
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::EnsureHome { workspace_id, root } => {
            let ensured = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.ensure_root_home(&workspace_id, &root),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match ensured {
                Ok(home) => {
                    reply(&stream, Ok(Response::HomeEnsured { home }));
                }
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(target_family = "wasm")]
        Request::AdoptCheckout { .. } => {
            reply(&stream, Err("worktrees unavailable on wasm".to_string()))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AdoptCheckout {
            workspace_id,
            repo_root,
            path,
            flow,
        } => {
            let adopted = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => {
                        manager.adopt_checkout(&workspace_id, &repo_root, &path, &flow)
                    }
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match adopted {
                Ok(home) => reply(&stream, Ok(Response::HomeEnsured { home })),
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ListWorktrees { workspace_id } => {
            let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
            match worktrees.as_ref() {
                Some(manager) => reply(
                    &stream,
                    Ok(Response::WorktreeList {
                        homes: manager.list(&workspace_id),
                    }),
                ),
                None => reply(&stream, Err("worktree authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::GetWorktree {
            workspace_id,
            worktree_id,
        } => match owned_home(&shared, &workspace_id, &worktree_id) {
            Ok(home) => reply(&stream, Ok(Response::WorktreeSnapshot(home))),
            Err(error) => reply(&stream, Err(error)),
        },
        #[cfg(not(target_family = "wasm"))]
        Request::TeardownWorktree {
            workspace_id,
            worktree_id,
        } => {
            let home = match owned_home(&shared, &workspace_id, &worktree_id) {
                Ok(home) => home,
                Err(error) => {
                    reply(&stream, Err(error));
                    return;
                }
            };
            let torn_down = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.teardown(&worktree_id, "rpc-teardown", |sessions| {
                        // PTY split: fan out to attached terminal sessions
                        // through the daemon (idempotent, errors swallowed).
                        for id in sessions {
                            shared.pty.close_session(id);
                        }
                        // Cold restore must not resurrect torn-down work:
                        // purge this home's disk histories (best-effort).
                        let _ = daemon_call(
                            &shared,
                            DaemonRequest::PurgeHomeHistory {
                                home_id: worktree_id.clone(),
                            },
                        );
                        // Phase 6.3: agent runs die with their home.
                        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(registry) = agents.as_ref() {
                            registry.drop_runs_for_sessions(sessions);
                        }
                    }),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match torn_down {
                Ok(report) => {
                    forget_index(std::path::PathBuf::from(&home.path));
                    broadcast(
                        &shared,
                        &Event::WorktreeTornDown {
                            workspace_id: home.workspace_id,
                            worktree_id: worktree_id.clone(),
                        },
                    );
                    reply(&stream, Ok(Response::WorktreeTornDown { report }));
                }
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CreateStandaloneSession {
            workspace_id,
            label,
        } => {
            let created = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.create_standalone_session(&workspace_id, &label),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match created {
                Ok(home) => {
                    broadcast(
                        &shared,
                        &Event::WorktreeCreated {
                            workspace_id: home.workspace_id.clone(),
                            worktree_id: home.id.clone(),
                        },
                    );
                    reply(&stream, Ok(Response::StandaloneSessionCreated { home }));
                }
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::TeardownStandaloneSession {
            workspace_id,
            session_id,
        } => {
            let home = match owned_home(&shared, &workspace_id, &session_id) {
                Ok(home) => home,
                Err(error) => {
                    reply(&stream, Err(error));
                    return;
                }
            };
            let torn_down = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.teardown(&session_id, "rpc-teardown", |sessions| {
                        // PTY split: fan out to attached terminal sessions
                        // through the daemon (idempotent, errors swallowed).
                        for id in sessions {
                            shared.pty.close_session(id);
                        }
                        // Cold restore must not resurrect torn-down work:
                        // purge this home's disk histories (best-effort).
                        let _ = daemon_call(
                            &shared,
                            DaemonRequest::PurgeHomeHistory {
                                home_id: session_id.clone(),
                            },
                        );
                        // Phase 6.3: agent runs die with their home.
                        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(registry) = agents.as_ref() {
                            registry.drop_runs_for_sessions(sessions);
                        }
                    }),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match torn_down {
                Ok(report) => {
                    forget_index(std::path::PathBuf::from(&home.path));
                    broadcast(
                        &shared,
                        &Event::WorktreeTornDown {
                            workspace_id: home.workspace_id,
                            worktree_id: report.worktree_id.clone(),
                        },
                    );
                    reply(
                        &stream,
                        Ok(Response::StandaloneSessionTornDown {
                            worktree_id: report.worktree_id,
                        }),
                    );
                }
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AttachSession {
            workspace_id,
            worktree_id,
            session_id,
        } => {
            if let Err(error) = owned_home(&shared, &workspace_id, &worktree_id) {
                reply(&stream, Err(error));
                return;
            }
            let attached = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.attach_session(&worktree_id, &session_id),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match attached {
                Ok(home) => reply(&stream, Ok(Response::WorktreeSnapshot(home))),
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::DetachSession {
            workspace_id,
            worktree_id,
            session_id,
        } => {
            if let Err(error) = owned_home(&shared, &workspace_id, &worktree_id) {
                reply(&stream, Err(error));
                return;
            }
            let detached = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.detach_session(&worktree_id, &session_id),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match detached {
                Ok(home) => reply(&stream, Ok(Response::WorktreeSnapshot(home))),
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AllocatePort {
            workspace_id,
            worktree_id,
        } => {
            if let Err(error) = owned_home(&shared, &workspace_id, &worktree_id) {
                reply(&stream, Err(error));
                return;
            }
            let allocated = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.allocate_port(&worktree_id),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match allocated {
                Ok(port) => reply(&stream, Ok(Response::PortAllocated { port })),
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ReleasePort {
            workspace_id,
            worktree_id,
            port,
        } => {
            if let Err(error) = owned_home(&shared, &workspace_id, &worktree_id) {
                reply(&stream, Err(error));
                return;
            }
            let released = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.release_port(&worktree_id, port),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match released {
                Ok(()) => reply(&stream, Ok(Response::Ack)),
                Err(error) => reply(&stream, Err(format!("{error:#}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CreateTerminal {
            workspace_id,
            worktree_id,
            command,
            shell,
            cwd,
            cols,
            rows,
            env,
        } => {
            // Resolve + validate the home first, then drop the worktree lock
            // before the (slow, gated) daemon spawn.
            let home = match owned_home(&shared, &workspace_id, &worktree_id) {
                Ok(home) => home,
                Err(error) => {
                    reply(&stream, Err(error));
                    return;
                }
            };
            let created = daemon_call(
                &shared,
                DaemonRequest::CreateTerminal {
                    home,
                    workspace_id: workspace_id.clone(),
                    command,
                    shell,
                    cwd,
                    cols,
                    rows,
                    env,
                },
            );
            match created {
                Ok(DaemonResponse::TerminalOpened { session }) => {
                    let attached = {
                        let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                        match worktrees.as_ref() {
                            Some(manager) => manager.attach_session(&worktree_id, &session.id),
                            None => Err(anyhow::anyhow!("worktree authority unavailable")),
                        }
                    };
                    match attached {
                        Ok(_) => {
                            broadcast(
                                &shared,
                                &Event::TerminalOpened {
                                    workspace_id: workspace_id.clone(),
                                    session_id: session.id.clone(),
                                },
                            );
                            reply(&stream, Ok(Response::TerminalOpened { session }));
                        }
                        Err(error) => {
                            // Attach failed: dispose the orphaned PTY.
                            shared.pty.close_session(&session.id);
                            reply(&stream, Err(format!("{error:#}")));
                        }
                    }
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ListTerminals { workspace_id } => {
            match daemon_call(
                &shared,
                DaemonRequest::ListTerminals {
                    workspace_id: workspace_id.clone(),
                },
            ) {
                Ok(DaemonResponse::TerminalList { sessions }) => {
                    reply(&stream, Ok(Response::TerminalList { sessions }))
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::GetTerminal {
            workspace_id,
            session_id,
        } => match daemon_session(&shared, &workspace_id, &session_id) {
            Ok(session) => reply(&stream, Ok(Response::TerminalSnapshot(session))),
            Err(error) => reply(&stream, Err(error)),
        },
        #[cfg(not(target_family = "wasm"))]
        Request::SendTerminalInput {
            workspace_id,
            session_id,
            data,
        } => {
            // Ownership gate first, then the write.
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            // Someone may be typing: the team courier waits for a pause.
            super::team_courier::note_input(&session_id, &data);
            super::agent_quiet::note_input(
                &session_id,
                &data,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_millis() as i64)
                    .unwrap_or(0),
            );
            // A submitted line means an agent running there got a prompt.
            let submitted = data.iter().any(|b| matches!(b, b'\r' | b'\n'));
            match daemon_call(
                &shared,
                DaemonRequest::SendTerminalInput {
                    session_id: session_id.clone(),
                    data,
                },
            ) {
                Ok(DaemonResponse::Ack) => {
                    reply(&stream, Ok(Response::Ack));
                    if submitted {
                        std::thread::spawn(move || {
                            crate::agent_sessions::note_submitted_input(&session_id)
                        });
                    }
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ReadTerminal {
            workspace_id,
            session_id,
            max_lines,
        } => {
            // Ownership gate first, then the tail read.
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            match daemon_call(
                &shared,
                DaemonRequest::ReadTerminal {
                    session_id: session_id.clone(),
                    max_lines,
                },
            ) {
                Ok(DaemonResponse::TerminalOutput {
                    text,
                    alive,
                    exit_code,
                    ..
                }) => reply(
                    &stream,
                    Ok(Response::TerminalOutput {
                        text,
                        alive,
                        exit_code,
                    }),
                ),
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ReadTerminalScreen {
            workspace_id,
            session_id,
        } => {
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            match daemon_call(&shared, DaemonRequest::ReadTerminalScreen { session_id }) {
                Ok(DaemonResponse::TerminalScreen(screen)) => {
                    reply(&stream, Ok(Response::TerminalScreen(screen)))
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ReadTerminalSince {
            workspace_id,
            session_id,
            offset,
            max_bytes,
        } => {
            // Ownership gate first, then the delta read.
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            match daemon_call(
                &shared,
                DaemonRequest::ReadTerminalSince {
                    session_id: session_id.clone(),
                    offset,
                    max_bytes,
                },
            ) {
                Ok(DaemonResponse::TerminalData {
                    data,
                    base_offset,
                    total_bytes,
                    exit_code,
                    ..
                }) => reply(
                    &stream,
                    Ok(Response::TerminalData {
                        data,
                        base: base_offset,
                        total: total_bytes,
                        exit_code,
                    }),
                ),
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ResizeTerminal {
            workspace_id,
            session_id,
            cols,
            rows,
        } => {
            // Ownership gate first, then the resize.
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            match daemon_call(
                &shared,
                DaemonRequest::ResizeTerminal {
                    session_id: session_id.clone(),
                    cols,
                    rows,
                },
            ) {
                Ok(DaemonResponse::TerminalSnapshot(session)) => {
                    reply(&stream, Ok(Response::TerminalSnapshot(session)))
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::SetTerminalColors {
            workspace_id,
            session_id,
            colors,
        } => {
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            match daemon_call(
                &shared,
                DaemonRequest::SetTerminalColors { session_id, colors },
            ) {
                Ok(DaemonResponse::Ack) => reply(&stream, Ok(Response::Ack)),
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CreateWorkspaceTerminal {
            root,
            local,
            command,
            shell,
            cwd,
            cols,
            rows,
            env,
        } => super::server_terminal::handle_create_workspace_terminal(
            &shared, &stream, root, local, command, shell, cwd, cols, rows, env,
        ),
        #[cfg(not(target_family = "wasm"))]
        Request::CloseTerminal {
            workspace_id,
            session_id,
        } => super::server_terminal::handle_close_terminal(
            &shared,
            &stream,
            workspace_id,
            session_id,
        ),
        #[cfg(not(target_family = "wasm"))]
        Request::ReadSessionHistory {
            session_id,
            max_bytes,
        } => {
            match daemon_call(
                &shared,
                DaemonRequest::ReadSessionHistory {
                    session_id: session_id.clone(),
                    max_bytes,
                },
            ) {
                Ok(DaemonResponse::SessionHistory { record, tail }) => {
                    reply(&stream, Ok(Response::SessionHistory { record, tail }))
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ListSessionHistory => {
            match daemon_call(&shared, DaemonRequest::ListSessionHistory) {
                Ok(DaemonResponse::SessionHistoryList { records }) => {
                    reply(&stream, Ok(Response::SessionHistoryList { records }))
                }
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::PurgeHomeHistory { home_id } => {
            match daemon_call(
                &shared,
                DaemonRequest::PurgeHomeHistory {
                    home_id: home_id.clone(),
                },
            ) {
                Ok(DaemonResponse::Ack) => reply(&stream, Ok(Response::Ack)),
                Ok(other) => reply(&stream, Err(format!("unexpected response: {other:?}"))),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(target_family = "wasm")]
        Request::CreateTerminal { .. }
        | Request::ListTerminals { .. }
        | Request::GetTerminal { .. }
        | Request::SendTerminalInput { .. }
        | Request::ReadTerminal { .. }
        | Request::ReadTerminalScreen { .. }
        | Request::ReadTerminalSince { .. }
        | Request::SubscribeTerminal { .. }
        | Request::SubscribeTerminalOperations { .. }
        | Request::ResizeTerminal { .. }
        | Request::SetTerminalColors { .. }
        | Request::CloseTerminal { .. }
        | Request::CreateWorkspaceTerminal { .. }
        | Request::ReadSessionHistory { .. }
        | Request::ListSessionHistory
        | Request::PurgeHomeHistory { .. } => {
            reply(&stream, Err("terminals unavailable on wasm".to_string()))
        }
        // ── Phase 6.3: agent runs in terminal sessions ──
        #[cfg(not(target_family = "wasm"))]
        Request::ListAgentConfigs => {
            let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
            match agents.as_ref() {
                Some(registry) => reply(
                    &stream,
                    Ok(Response::AgentConfigList {
                        configs: registry.list_configs(),
                    }),
                ),
                None => reply(&stream, Err("agent authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AddAgentConfig {
            label,
            command,
            args,
            prompt_transport,
            prompt_args,
            env,
        } => {
            let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
            match agents.as_ref() {
                Some(registry) => match registry.add_config(
                    &label,
                    &command,
                    args,
                    prompt_transport,
                    prompt_args,
                    env,
                ) {
                    Ok(config) => reply(&stream, Ok(Response::AgentConfigAdded { config })),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err("agent authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::RunAgent {
            workspace_id,
            worktree_id,
            agent,
            prompt,
            dispatch,
        } => {
            // Resolve + validate the home first (ownership gate), then drop
            // locks before the (slow, gated) PTY spawn — same order as
            // CreateTerminal.
            let home = match owned_home(&shared, &workspace_id, &worktree_id) {
                Ok(home) => home,
                Err(error) => {
                    reply(&stream, Err(error));
                    return;
                }
            };
            match run_agent_inner(&shared, &home, &agent, &prompt, &dispatch) {
                Ok(run) => {
                    broadcast(
                        &shared,
                        &Event::AgentRunStarted {
                            workspace_id: workspace_id.clone(),
                            worktree_id: worktree_id.clone(),
                            run_id: run.id.clone(),
                        },
                    );
                    reply(&stream, Ok(Response::AgentRunStarted { run }));
                }
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::GetAgentRun { run_id } => {
            let base = {
                let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                match agents.as_ref() {
                    Some(registry) => registry.get_record(&run_id),
                    None => {
                        reply(&stream, Err("agent authority unavailable".to_string()));
                        return;
                    }
                }
            };
            match base {
                Some(base) => match agent_snapshot(&shared, &base) {
                    Some(run) => reply(&stream, Ok(Response::AgentRunSnapshot { run })),
                    None => {
                        // Terminal is gone (closed out of band): drop the
                        // stale record and report unknown.
                        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(registry) = agents.as_ref() {
                            registry.drop_run(&run_id);
                        }
                        reply(&stream, Err(format!("unknown agent run {run_id}")));
                    }
                },
                None => reply(&stream, Err(format!("unknown agent run {run_id}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ListAgentRuns { workspace_id } => {
            let bases = {
                let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                match agents.as_ref() {
                    Some(registry) => registry.list_records(&workspace_id),
                    None => {
                        reply(&stream, Err("agent authority unavailable".to_string()));
                        return;
                    }
                }
            };
            let mut runs = Vec::new();
            let mut stale = Vec::new();
            for base in bases {
                match agent_snapshot(&shared, &base) {
                    Some(run) => runs.push(run),
                    None => stale.push(base.id.clone()),
                }
            }
            if !stale.is_empty() {
                let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(registry) = agents.as_ref() {
                    registry.drop_runs_for_sessions(&stale);
                }
            }
            reply(&stream, Ok(Response::AgentRunList { runs }))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AskToStart(ask) => {
            let answer = answer_start(&shared, ask);
            reply(&stream, Ok(Response::StartAnswer(answer)))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::StartAnyway { id } => {
            shared
                .start_gate
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .start_anyway(&id, std::time::Instant::now());
            reply(&stream, Ok(Response::Ack))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::LeaveStartLine { id } => {
            shared
                .start_gate
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .leave(&id);
            reply(&stream, Ok(Response::Ack))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::AgentResources => reply(
            &stream,
            Ok(Response::AgentResources(agent_resources(&shared))),
        ),
        #[cfg(not(target_family = "wasm"))]
        Request::ResumeAgent { id } => {
            let resumed = shared.paused_agents.resume(&id);
            reply(&stream, resumed.map(|_| Response::Ack))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::CheckAgentReadiness { agent } => {
            let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
            match agents.as_ref() {
                Some(registry) => reply(
                    &stream,
                    Ok(Response::AgentReadinessReport {
                        readiness: super::agents::check_readiness(registry, &agent),
                    }),
                ),
                None => reply(&stream, Err("agent authority unavailable".to_string())),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ProposeAgentRuns { workspace_id } => {
            // Unknown workspaces propose nothing (not an error — the UI
            // polls this for workspaces that may not exist yet).
            let proposals = {
                let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
                match workspaces
                    .as_ref()
                    .and_then(|r| r.state_cloned(&workspace_id))
                {
                    Some(state) => super::router::route_launchable(&state),
                    None => Vec::new(),
                }
            };
            reply(&stream, Ok(Response::AgentRouteList { proposals }));
        }
        #[cfg(not(target_family = "wasm"))]
        Request::WatchWorkspace { workspace_id } => {
            // Resolve the project root from canonical state; watching is
            // meaningless (and refused) for unknown workspaces.
            let root = {
                let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
                workspaces
                    .as_ref()
                    .and_then(|r| r.state_cloned(&workspace_id))
                    .map(|state| state.project().root.clone())
            };
            match root {
                Some(root) => match shared.watch.watch(&workspace_id, &root) {
                    Ok(()) => reply(&stream, Ok(Response::Ack)),
                    Err(error) => reply(&stream, Err(format!("{error:#}"))),
                },
                None => reply(&stream, Err(format!("unknown workspace {workspace_id}"))),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::UnwatchWorkspace { workspace_id } => {
            shared.watch.unwatch(&workspace_id);
            reply(&stream, Ok(Response::Ack));
        }
        #[cfg(not(target_family = "wasm"))]
        Request::ListWatches => {
            reply(
                &stream,
                Ok(Response::WatchList {
                    workspace_ids: shared.watch.watched_workspaces(),
                }),
            );
        }
        #[cfg(target_family = "wasm")]
        Request::ListAgentConfigs
        | Request::AddAgentConfig { .. }
        | Request::RunAgent { .. }
        | Request::AskToStart(_)
        | Request::StartAnyway { .. }
        | Request::LeaveStartLine { .. }
        | Request::AgentResources
        | Request::ResumeAgent { .. }
        | Request::GetAgentRun { .. }
        | Request::ListAgentRuns { .. }
        | Request::CheckAgentReadiness { .. }
        | Request::ProposeAgentRuns { .. }
        | Request::WatchWorkspace { .. }
        | Request::UnwatchWorkspace { .. }
        | Request::ListWatches => reply(&stream, Err("agents unavailable on wasm".to_string())),
        #[cfg(not(target_family = "wasm"))]
        Request::GetRestorePlan {
            workspace_id,
            known_session_ids,
            max_tail_lines,
        } => {
            // One call re-attaches a whole workspace: live homes, live
            // sessions with bounded tails, and the known ids that are gone.
            let tail_lines = max_tail_lines.unwrap_or(200).clamp(1, 2000);
            let homes = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.list(&workspace_id),
                    None => {
                        reply(&stream, Err("worktree authority unavailable".to_string()));
                        return;
                    }
                }
            };
            let listed = match daemon_call(
                &shared,
                DaemonRequest::ListTerminals {
                    workspace_id: workspace_id.clone(),
                },
            ) {
                Ok(DaemonResponse::TerminalList { sessions }) => sessions,
                Ok(other) => {
                    reply(&stream, Err(format!("unexpected response: {other:?}")));
                    return;
                }
                Err(error) => {
                    reply(&stream, Err(error));
                    return;
                }
            };
            let mut sessions = Vec::new();
            let mut gone: Vec<String> = Vec::new();
            for record in listed {
                match daemon_call(
                    &shared,
                    DaemonRequest::ReadTerminal {
                        session_id: record.id.clone(),
                        max_lines: Some(tail_lines),
                    },
                ) {
                    Ok(DaemonResponse::TerminalOutput {
                        text: tail,
                        alive,
                        exit_code,
                        ..
                    }) => {
                        sessions.push(crate::protocol::RestoreSession {
                            session: record,
                            tail,
                            alive,
                            exit_code,
                        });
                    }
                    _ => gone.push(record.id),
                }
            }
            let live: std::collections::HashSet<&str> =
                sessions.iter().map(|s| s.session.id.as_str()).collect();
            for known in &known_session_ids {
                if !live.contains(known.as_str()) && !gone.iter().any(|g| g == known) {
                    gone.push(known.clone());
                }
            }
            gone.sort();
            // Cold restore: workspace-filtered disk tombstones. Best-effort
            // — history failures never fail the plan.
            let history = match daemon_call(&shared, DaemonRequest::ListSessionHistory) {
                Ok(DaemonResponse::SessionHistoryList { records }) => records
                    .into_iter()
                    .filter(|r| r.workspace_id == workspace_id)
                    .collect(),
                _ => Vec::new(),
            };
            reply(
                &stream,
                Ok(Response::RestorePlanSnapshot(
                    crate::protocol::RestorePlan {
                        workspace_id,
                        homes,
                        sessions,
                        gone_session_ids: gone,
                        history,
                    },
                )),
            );
        }
        #[cfg(target_family = "wasm")]
        Request::GetRestorePlan { .. } => {
            reply(&stream, Err("restore unavailable on wasm".to_string()))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::RestartPtyDaemon => match shared.pty.restart() {
            Ok(_) => reply(&stream, Ok(Response::Ack)),
            Err(error) => reply(&stream, Err(error)),
        },
        #[cfg(not(target_family = "wasm"))]
        Request::GetPtyStatus => {
            let status = shared.pty.status();
            reply(
                &stream,
                Ok(Response::PtyStatusReport {
                    daemon_pid: status.daemon_pid,
                    daemon_id: status.daemon_id,
                    owned: status.owned,
                    circuit_open: status.circuit_open,
                    crash_attempts: status.crash_attempts,
                }),
            )
        }
        #[cfg(target_family = "wasm")]
        Request::RestartPtyDaemon | Request::GetPtyStatus => {
            reply(&stream, Err("pty unavailable on wasm".to_string()))
        }
        #[cfg(not(target_family = "wasm"))]
        Request::SubscribeTerminal {
            workspace_id,
            session_id,
            offset,
        } => {
            // Ownership gate first, then relay the daemon's stream.
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            let daemon = shared
                .pty
                .ensure()
                .and_then(|conn| {
                    conn.open_stream(DaemonRequest::SubscribeTerminal {
                        session_id: session_id.clone(),
                        offset,
                    })
                })
                .map_err(|e| format!("pty daemon unavailable: {e}"));
            match daemon {
                Ok(daemon) => relay_terminal_stream(&stream, &daemon),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        Request::SubscribeTerminalOperations {
            workspace_id,
            session_id,
            offset,
        } => {
            // Ownership gate first, then relay the daemon's stream.
            if let Err(error) = daemon_session(&shared, &workspace_id, &session_id) {
                reply(&stream, Err(error));
                return;
            }
            let daemon = shared
                .pty
                .ensure()
                .and_then(|conn| {
                    conn.open_stream(DaemonRequest::SubscribeTerminalOperations {
                        session_id: session_id.clone(),
                        offset,
                    })
                })
                .map_err(|e| format!("pty daemon unavailable: {e}"));
            match daemon {
                Ok(daemon) => relay_terminal_stream(&stream, &daemon),
                Err(error) => reply(&stream, Err(error)),
            }
        }
        Request::Subscribe => {
            // Long-lived stream: ack is implicit — the client reads event
            // lines until EOF. Send HostReady first so the client can confirm
            // the subscription without a second round trip.
            let first = super::protocol::encode_message(&EventEnvelope {
                event: Event::HostReady {
                    host_id: shared.info.host_id.clone(),
                },
            })
            .unwrap_or_default();
            let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
            {
                let mut subs = shared.subscribers.lock().unwrap_or_else(|p| p.into_inner());
                subs.push(tx);
            }
            if super::protocol::write_frame(&mut &stream, &first).is_err() {
                return;
            }
            // Keep the stream alive during quiet periods and detect clients
            // that disconnected without another event to broadcast.
            loop {
                let next = match rx.recv_timeout(Duration::from_secs(10)) {
                    Ok(queued) => queued,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        super::protocol::encode_message(&EventEnvelope {
                            event: Event::HeartbeatAck {
                                client_id: envelope.client_id.clone(),
                            },
                        })
                        .unwrap_or_default()
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if super::protocol::write_frame(&mut &stream, &next).is_err()
                    || shared.shutdown.load(Ordering::SeqCst)
                {
                    break;
                }
            }
        }
        Request::Shutdown => unreachable!(),
    }
}
