use super::*;

#[cfg(not(feature = "e2ee"))]
pub(super) fn daemon_workers(
    engine: Arc<Engine>,
) -> (
    async_channel::Sender<Job>,
    async_channel::Receiver<Completed>,
) {
    let (send, receive) = async_channel::bounded::<Job>(MAX_PENDING);
    let (completed, responses) = async_channel::bounded::<Completed>(MAX_PENDING);
    for index in 0..4 {
        let (engine, receive, completed) = (engine.clone(), receive.clone(), completed.clone());
        let _ = std::thread::Builder::new()
            .name(format!("companion-daemon-{index}"))
            .spawn(move || {
                while let Ok(job) = receive.recv_blocking() {
                    let result = if Instant::now() >= job.deadline {
                        Err(Failure::Unavailable)
                    } else {
                        engine.execute(
                            &job.owner,
                            job.connection,
                            &job.request.method,
                            job.request.params,
                        )
                    };
                    let result = if Instant::now() >= job.deadline {
                        Err(Failure::Unavailable)
                    } else {
                        result
                    };
                    let _ = completed.send_blocking(Completed {
                        owner: job.owner,
                        connection: job.connection,
                        text: reply(job.request.id, result),
                    });
                }
            });
    }
    (send, responses)
}

#[cfg(not(feature = "e2ee"))]
pub(super) fn run(core: Arc<Core>) {
    let engine = Arc::new(Engine::new(core.clone()));
    let (jobs, responses) = daemon_workers(engine.clone());
    let event_rx = StreamEvents::new(MAX_EVENTS);
    engine.set_events(event_rx.clone());
    let device_id = crate::settings::AppSettings::device_id();
    let mut connection = 0u64;
    let mut backoff = Duration::from_millis(500);
    loop {
        let Some(owner) = core.current() else {
            core.pause(Duration::from_secs(1));
            continue;
        };
        let Some(url) = host_url() else {
            core.pause(Duration::from_secs(1));
            continue;
        };
        if owner.account.user_id.is_empty()
            || crate::api::API_CLIENT.current_refresh_token().is_none()
        {
            core.pause(Duration::from_secs(1));
            continue;
        }
        let Ok(token) = crate::api::API_CLIENT.get_access_token() else {
            core.pause(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(30));
            continue;
        };
        if !core.is_current(&owner) {
            continue;
        }
        let Ok(mut socket) = super::dial(&url, &token) else {
            core.pause(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(30));
            continue;
        };
        super::set_socket_read_timeout(&mut socket, POLL);
        let auth = host_auth_json(&token, &device_id, &owner.account.user_id);
        if socket
            .send(tungstenite::Message::Text(auth.to_string().into()))
            .is_err()
        {
            core.pause(backoff);
            continue;
        }
        let opened = Instant::now();
        let mut admitted = false;
        connection = connection.wrapping_add(1);
        engine.connection(connection);
        let mut last_message = Instant::now();
        let mut last_ping = Instant::now();
        let mut pending = 0usize;
        let mut used_ids = ReplayWindow::default();
        'serve: while core.is_current(&owner)
            && crate::api::API_CLIENT.current_refresh_token().is_some()
        {
            for _ in 0..32 {
                let Ok(event) = event_rx.try_recv() else {
                    break;
                };
                if admitted
                    && engine
                        .deliver_event(event, &owner, connection, |frame| {
                            socket
                                .send(tungstenite::Message::Text(frame.to_string().into()))
                                .map_err(|_| ())
                        })
                        .is_err()
                {
                    break 'serve;
                }
            }
            {
                let mut state = engine.state.lock().unwrap_or_else(|e| e.into_inner());
                let ended: Vec<_> = state
                    .subscriptions
                    .iter()
                    .filter_map(|(id, sub)| {
                        let gone = state.handles.get(id).is_none_or(|h| {
                            h.expires_at <= (engine.now)()
                                || !core
                                    .registry
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .contains(&owner, &h.route)
                        });
                        (gone || sub.stalled).then_some((*id, if gone { "gone" } else { "failed" }))
                    })
                    .collect();
                for (id, reason) in ended {
                    if let Some(sub) = state.subscriptions.remove(&id) {
                        sub.stop.store(true, Ordering::Release);
                    }
                    if socket.send(tungstenite::Message::Text(json!({"type":"host-event","v":1,"handle":id,"event":"terminal.end","payload":{"reason":reason}}).to_string().into())).is_err() { break 'serve; }
                }
            }
            if admitted {
                for notify in take_queued_notifies() {
                    let frame = json!({"type":"host-notify","v":1,"phone_id":notify.phone_id,"blob":notify.blob});
                    if socket
                        .send(tungstenite::Message::Text(frame.to_string().into()))
                        .is_err()
                    {
                        break 'serve;
                    }
                }
            }
            while let Ok(done) = responses.try_recv() {
                if !core.is_current(&owner) {
                    break 'serve;
                }
                if admitted && done.connection == connection && done.owner == owner {
                    pending = pending.saturating_sub(1);
                    if socket
                        .send(tungstenite::Message::Text(done.text.into()))
                        .is_err()
                    {
                        break 'serve;
                    }
                }
            }
            if (!admitted && opened.elapsed() > DEADLINE) || last_message.elapsed() > STALE {
                break;
            }
            if admitted && last_ping.elapsed() >= HEARTBEAT {
                if socket
                    .send(tungstenite::Message::Text(
                        json!({"type":"relay-ping","v":1}).to_string().into(),
                    ))
                    .is_err()
                {
                    break;
                }
                last_ping = Instant::now();
            }
            super::set_socket_read_timeout(
                &mut socket,
                if pending > 0 || engine.has_subscriptions() {
                    Duration::from_millis(2)
                } else {
                    POLL
                },
            );
            match socket.read() {
                Ok(tungstenite::Message::Text(text)) => {
                    last_message = Instant::now();
                    if text.len() > MAX_FRAME {
                        break;
                    }
                    let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                        break;
                    };
                    if frame["type"] == "relay-host-ready" && frame["v"] == 1 {
                        admitted = true;
                        continue;
                    }
                    if frame["type"] == "relay-pong" && frame["v"] == 1 {
                        continue;
                    }
                    if !admitted {
                        break;
                    }
                    let Ok(request) = serde_json::from_value::<HostRequest>(frame) else {
                        break;
                    };
                    if request.kind != "host-request"
                        || request.v != 1
                        || request.id.is_nil()
                        || !used_ids.insert(request.id)
                    {
                        break;
                    }
                    pending += 1;
                    let id = request.id;
                    if jobs
                        .try_send(Job {
                            owner: owner.clone(),
                            connection,
                            deadline: Instant::now() + DEADLINE,
                            request,
                        })
                        .is_err()
                    {
                        pending = pending.saturating_sub(1);
                        if socket
                            .send(tungstenite::Message::Text(
                                reply(id, Err(Failure::Unavailable)).into(),
                            ))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                Ok(tungstenite::Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        engine.connection(connection.wrapping_add(1));
        let _ = socket.close(None);
        if admitted && opened.elapsed() >= STALE {
            backoff = Duration::from_millis(500);
        }
        if core.is_current(&owner) {
            core.pause(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(30));
        } else {
            backoff = Duration::from_millis(500);
        }
    }
}

