use super::*;

#[cfg(not(feature = "e2ee"))]
#[derive(Clone)]
pub(super) struct Handle {
    companion: Uuid,
    pub(super) expires_at: u64,
    pub(super) route: Route,
}
#[cfg(not(feature = "e2ee"))]
#[derive(Default)]
pub(super) struct EngineState {
    connection: u64,
    pub(super) handles: HashMap<Uuid, Handle>,
    pub(super) subscriptions: HashMap<Uuid, Subscription>,
    generation: u64,
    pub(super) workers: usize,
}
#[cfg(not(feature = "e2ee"))]
pub(super) struct Subscription {
    pub(super) generation: u64,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) stalled: bool,
}
#[cfg(not(feature = "e2ee"))]
pub(super) struct Engine {
    pub(super) core: Arc<Core>,
    pub(super) state: Arc<Mutex<EngineState>>,
    pub(super) now: Arc<dyn Fn() -> u64 + Send + Sync>,
    events: Mutex<Option<Arc<StreamEvents>>>,
}
#[cfg(not(feature = "e2ee"))]
pub(super) struct StreamEvent {
    pub(super) owner: Owner,
    pub(super) connection: u64,
    pub(super) handle: Uuid,
    pub(super) generation: u64,
    pub(super) frame: Value,
}
#[cfg(not(feature = "e2ee"))]
/// The PTY reader applies backpressure here, rather than dropping burst output.
pub(super) struct StreamEvents {
    pub(super) frames: Mutex<VecDeque<StreamEvent>>,
    space: Condvar,
    capacity: usize,
}
#[cfg(not(feature = "e2ee"))]
impl StreamEvents {
    pub(super) fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            frames: Mutex::new(VecDeque::new()),
            space: Condvar::new(),
            capacity,
        })
    }
    pub(super) fn try_recv(&self) -> Result<StreamEvent, ()> {
        let event = self
            .frames
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        if event.is_some() {
            self.space.notify_one();
        }
        event.ok_or(())
    }
}
#[cfg(not(feature = "e2ee"))]
impl Engine {
    pub(super) fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: Arc::new(Mutex::new(EngineState::default())),
            now: Arc::new(epoch_ms),
            events: Mutex::new(None),
        }
    }
    pub(super) fn connection(&self, generation: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.connection = generation;
        state.handles.clear();
        for (_, sub) in state.subscriptions.drain() {
            sub.stop.store(true, Ordering::Release);
        }
    }
    pub(super) fn set_events(&self, queue: Arc<StreamEvents>) {
        *self.events.lock().unwrap_or_else(|e| e.into_inner()) = Some(queue);
    }
    pub(super) fn emit(&self, event: StreamEvent) -> bool {
        let Some(queue) = self
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return false;
        };
        let deadline = Instant::now() + EVENT_STALL;
        let mut frames = queue.frames.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            // Cancellation must also interrupt a producer blocked by a slow relay.
            // Never hold the subscription lock while waiting for queue space.
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let Some(sub) = state.subscriptions.get_mut(&event.handle).filter(|s| {
                    s.generation == event.generation && !s.stop.load(Ordering::Acquire)
                }) else {
                    return false;
                };
                if Instant::now() >= deadline {
                    sub.stalled = true;
                    sub.stop.store(true, Ordering::Release);
                    return false;
                }
            }
            if frames.len() < queue.capacity {
                frames.push_back(event);
                return true;
            }
            // The consumer signals whenever it removes a frame. A bounded wait
            // also observes unsubscribe/connection changes without daemon output.
            frames = queue
                .space
                .wait_timeout(
                    frames,
                    Duration::from_millis(50)
                        .min(deadline.saturating_duration_since(Instant::now())),
                )
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    /// Validate and write under the subscription lock: replacement or detach
    /// cannot race the generation check and let an old frame escape afterward.
    pub(super) fn deliver_event(
        &self,
        event: StreamEvent,
        owner: &Owner,
        connection: u64,
        send: impl FnOnce(&Value) -> Result<(), ()>,
    ) -> Result<(), ()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if event.connection != connection
            || &event.owner != owner
            || !self.core.is_current(owner)
            || !state
                .subscriptions
                .get(&event.handle)
                .is_some_and(|s| s.generation == event.generation && !s.stalled)
            || !state.handles.get(&event.handle).is_some_and(|h| {
                h.expires_at > (self.now)()
                    && self
                        .core
                        .registry
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains(owner, &h.route)
            })
        {
            return Ok(());
        }
        send(&event.frame)?;
        if event.frame["event"] == "terminal.end" {
            state.subscriptions.remove(&event.handle);
        }
        Ok(())
    }
    pub(super) fn live(&self, owner: &Owner, connection: u64, route: &Route) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .connection
            == connection
            && self
                .core
                .registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(owner, route)
    }
    pub(super) fn lookup(
        &self,
        owner: &Owner,
        connection: u64,
        id: Uuid,
        companion: Uuid,
    ) -> Result<Handle, Failure> {
        let now = (self.now)();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.handles.retain(|_, handle| handle.expires_at > now);
        if state.connection != connection {
            return Err(Failure::Gone);
        }
        let handle = state
            .handles
            .get(&id)
            .filter(|h| h.companion == companion)
            .cloned()
            .ok_or(Failure::Gone)?;
        drop(state);
        if !self.live(owner, connection, &handle.route) {
            return Err(Failure::Gone);
        }
        Ok(handle)
    }
    pub(super) fn execute(
        &self,
        owner: &Owner,
        connection: u64,
        method: &str,
        params: Value,
    ) -> Result<Value, Failure> {
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        // Coordination reads use their own owner/allowlist (sidebar
        // projects noted alongside terminal routes). They still ride this
        // host socket for framing, but must not require a terminal route.
        if method == "coordination.list" {
            return super::companion_coordination::execute_list(&owner.account, params);
        }
        if method == "coordination.get" {
            return super::companion_coordination::execute_get(&owner.account, params);
        }
        if method == "workspace.newTab" {
            return self.new_tab(owner, params);
        }
        match method {
            "terminal.attach" => {
                let args: AttachParams = parse(params)?;
                let now = (self.now)();
                if args.handle.is_nil()
                    || args.session_id.is_nil()
                    || args.tab_id > MAX_SAFE_INTEGER
                    || args.expires_at <= now
                    || args.expires_at > now.saturating_add(MAX_LEASE_MS)
                {
                    return Err(Failure::Invalid);
                }
                let route = self
                    .core
                    .registry
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .route(owner, args.tab_id);
                // The registry's lock is let go first: waking takes it again.
                let route = route
                    .ok_or_else(|| self.core.wake_or(owner, args.tab_id, Failure::Unavailable))?;
                {
                    let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.handles.retain(|_, h| h.expires_at > now);
                    check_attach(&state, connection, &args)?;
                }
                let screen = route.authority.screen().map_err(|_| Failure::Unavailable)?;
                if !valid_grid(screen.rows, screen.cols) {
                    return Err(Failure::Unavailable);
                }
                if !self.live(owner, connection, &route) || args.expires_at <= (self.now)() {
                    return Err(Failure::Gone);
                }
                // Opening an agent's tab on the phone is looking at it, as
                // selecting it on the desktop is: what it finished is seen.
                // Both stores: the hook activity file (sidebar/CLI status)
                // and the phone-seen instant (stop-state Review/Failed).
                if let Some(pane) =
                    dragent_host::agent_sessions::pane_for_terminal(&route.terminal_session_id)
                {
                    dragent_host::agent_sessions::mark_activity_seen(pane, now.max(0) as u64);
                    crate::realtime::phone_agent::mark_seen(pane);
                }
                // The window finds the tab by its terminal itself: an agent
                // with no session record (a restored tab) is seen too.
                self.core
                    .tell_seen(PhoneSaw::Terminal(route.terminal_session_id.clone()));
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                check_attach(&state, connection, &args)?;
                state.handles.insert(
                    args.handle,
                    Handle {
                        companion: args.session_id,
                        expires_at: args.expires_at,
                        route,
                    },
                );
                Ok(
                    json!({"handle":args.handle,"rows":screen.rows,"cols":screen.cols,"alternate_screen":screen.alternate_screen,"mouse_reporting":screen.mouse_reporting,"sgr_mouse":screen.sgr_mouse,"bracketed_paste":screen.bracketed_paste}),
                )
            }
            "terminal.read" => {
                let args: ReadParams = parse(params)?;
                if args.offset > MAX_SAFE_INTEGER {
                    return Err(Failure::Invalid);
                }
                let handle = self.lookup(owner, connection, args.handle, args.session_id)?;
                let chunk = handle
                    .route
                    .authority
                    .read(args.offset)
                    .map_err(|_| Failure::Unavailable)?;
                if !self.live(owner, connection, &handle.route) || handle.expires_at <= (self.now)()
                {
                    return Err(Failure::Gone);
                }
                if chunk.data.len() > MAX_READ
                    || chunk.base > chunk.total
                    || chunk.total > MAX_SAFE_INTEGER
                    || chunk.base.saturating_add(chunk.data.len() as u64) > chunk.total
                {
                    return Err(Failure::Unavailable);
                }
                Ok(
                    json!({"base":chunk.base,"total":chunk.total,"data":base64::engine::general_purpose::STANDARD.encode(&chunk.data),"alive":chunk.exit_code.is_none(),"exit_code":chunk.exit_code}),
                )
            }
            "terminal.screen" => {
                let args: HandleParams = parse(params)?;
                let handle = self.lookup(owner, connection, args.handle, args.session_id)?;
                let screen = handle
                    .route
                    .authority
                    .screen()
                    .map_err(|_| Failure::Unavailable)?;
                if !self.live(owner, connection, &handle.route) || handle.expires_at <= (self.now)()
                {
                    return Err(Failure::Gone);
                }
                screen_result(&screen, &handle.route.theme)
            }
            "terminal.subscribe" => {
                let args: SubscribeParams = parse(params)?;
                if args.offset.is_some_and(|offset| offset > MAX_SAFE_INTEGER) {
                    return Err(Failure::Invalid);
                }
                let handle = self.lookup(owner, connection, args.handle, args.session_id)?;
                let (generation, stop) = {
                    let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if state.connection != connection || !state.handles.contains_key(&args.handle) {
                        return Err(Failure::Gone);
                    }
                    // Count cancelled workers until they actually return. Repeated
                    // replacement cannot accumulate unbounded idle daemon threads.
                    if state.workers >= MAX_HANDLES {
                        return Err(Failure::Unavailable);
                    }
                    if let Some(old) = state.subscriptions.remove(&args.handle) {
                        old.stop.store(true, Ordering::Release);
                    }
                    state.generation = state.generation.wrapping_add(1);
                    let generation = state.generation;
                    let stop = Arc::new(AtomicBool::new(false));
                    state.subscriptions.insert(
                        args.handle,
                        Subscription {
                            generation,
                            stop: stop.clone(),
                            stalled: false,
                        },
                    );
                    state.workers += 1;
                    (generation, stop)
                };
                let engine = Arc::new(self.clone_for_stream());
                let stream_owner = owner.clone();
                let spawned = std::thread::Builder::new()
                    .name("companion-terminal".into())
                    .spawn(move || {
                        let reason = engine.stream_subscription(&stream_owner, connection, args.handle, generation, &handle, args.offset, &stop);
                        if !stop.load(Ordering::Acquire) && engine.is_generation(args.handle, generation) {
                            engine.emit(StreamEvent { owner: stream_owner, connection, handle: args.handle, generation,
                                frame: json!({"type":"host-event","v":1,"handle":args.handle,"event":"terminal.end","payload":{"reason":reason}}) });
                        }
                        engine.state.lock().unwrap_or_else(|e| e.into_inner()).workers -= 1;
                    });
                if spawned.is_err() {
                    let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.workers -= 1;
                    if state
                        .subscriptions
                        .get(&args.handle)
                        .is_some_and(|s| s.generation == generation)
                    {
                        state.subscriptions.remove(&args.handle);
                    }
                    return Err(Failure::Unavailable);
                }
                Ok(json!({"subscribed":true}))
            }
            "terminal.unsubscribe" => {
                let args: HandleParams = parse(params)?;
                self.lookup(owner, connection, args.handle, args.session_id)?;
                self.unsubscribe_inner(args.handle);
                Ok(json!({"unsubscribed":true}))
            }
            "terminal.input" => {
                let args: InputParams = parse(params)?;
                if args.text.is_empty() || args.text.len() > MAX_INPUT {
                    return Err(Failure::Invalid);
                }
                let handle = self.lookup(owner, connection, args.handle, args.session_id)?;
                handle
                    .route
                    .authority
                    .input(&args.text)
                    .map_err(|_| Failure::Unavailable)?;
                if !self.live(owner, connection, &handle.route) || handle.expires_at <= (self.now)()
                {
                    return Err(Failure::Gone);
                }
                Ok(json!({"sent":true}))
            }
            "terminal.resize" => {
                let args: ResizeParams = parse(params)?;
                if !valid_grid(args.rows, args.cols) {
                    return Err(Failure::Invalid);
                }
                let handle = self.lookup(owner, connection, args.handle, args.session_id)?;
                handle
                    .route
                    .authority
                    .resize(args.rows, args.cols)
                    .map_err(|_| Failure::Unavailable)?;
                if !self.live(owner, connection, &handle.route) || handle.expires_at <= (self.now)()
                {
                    return Err(Failure::Gone);
                }
                Ok(json!({"resized":true}))
            }
            "terminal.detach" => {
                let args: HandleParams = parse(params)?;
                self.lookup(owner, connection, args.handle, args.session_id)?;
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.connection != connection {
                    return Err(Failure::Gone);
                }
                state.handles.remove(&args.handle);
                if let Some(sub) = state.subscriptions.remove(&args.handle) {
                    sub.stop.store(true, Ordering::Release);
                }
                Ok(json!({"detached":true}))
            }
            _ => Err(Failure::Invalid),
        }
    }
    /// A phone's "+ New tab": open `kind` in a workspace this account's
    /// catalog published, in the window that owns it, without switching to
    /// it. Answers the new tab's catalog wire id.
    pub(super) fn new_tab(&self, owner: &Owner, params: Value) -> Result<Value, Failure> {
        let args: NewTabParams = parse(params)?;
        let kind = NewTabKind::parse(&args.kind).ok_or(Failure::Invalid)?;
        if args.workspace_id.is_empty()
            || args.workspace_id.len() > MAX_WORKSPACE_ID
            || !args.workspace_id.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(Failure::Invalid);
        }
        let target = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace(owner, &args.workspace_id)
            .ok_or(Failure::Gone)?;
        let opener = self
            .core
            .opener(&target.contributor)
            .ok_or(Failure::Unavailable)?;
        let local = opener.open(&owner.account, target.workspace_id, kind)?;
        // The account or window may have changed while the UI thread worked.
        let still = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace(owner, &args.workspace_id);
        if still.as_ref() != Some(&target) {
            return Err(Failure::Gone);
        }
        let id =
            super::desktop_catalog::tab_wire_id(target.index, local).ok_or(Failure::Unavailable)?;
        Ok(json!({ "id": id }))
    }
    pub(super) fn stream_subscription(
        &self,
        owner: &Owner,
        connection: u64,
        id: Uuid,
        generation: u64,
        handle: &Handle,
        requested: Option<u64>,
        stop: &AtomicBool,
    ) -> &'static str {
        let current = || {
            !stop.load(Ordering::Acquire)
                && handle.expires_at > (self.now)()
                && self.is_generation(id, generation)
                && self.live(owner, connection, &handle.route)
        };
        let output = |chunk: TerminalChunk| {
            let alive = chunk.exit_code.is_none();
            self.send_output(
                owner.clone(),
                connection,
                id,
                generation,
                chunk.base,
                chunk.total,
                chunk.data,
                false,
                0,
                0,
                alive,
                chunk.exit_code,
            );
            alive
        };
        let mut offset = requested;
        // Reopen from a new seed if the daemon ring advances between the screen
        // read and subscription. Never append bytes from before that seed.
        for _ in 0..4 {
            if !current() {
                return "gone";
            }
            if let Some(start) = offset {
                let chunk = match handle.route.authority.read(start) {
                    Ok(c) => c,
                    Err(_) => return "failed",
                };
                if chunk.base == start && start <= chunk.total {
                    offset = Some(chunk.base + chunk.data.len() as u64);
                    if !current() {
                        return "gone";
                    }
                    if !output(chunk) {
                        return "exited";
                    }
                } else {
                    offset = None;
                }
            }
            if offset.is_none() {
                let screen = match handle.route.authority.screen() {
                    Ok(s) => s,
                    Err(_) => return "failed",
                };
                let data = match terminal_seed(&screen) {
                    Ok(d) => d,
                    Err(_) => return "failed",
                };
                if !current() {
                    return "gone";
                }
                self.send_output(
                    owner.clone(),
                    connection,
                    id,
                    generation,
                    screen.output_offset,
                    screen.output_offset,
                    data,
                    true,
                    screen.rows,
                    screen.cols,
                    true,
                    None,
                );
                offset = Some(screen.output_offset);
            }
            let mut next = offset.unwrap();
            let mut gap = false;
            let mut exited = false;
            let result = handle.route.authority.stream(
                next,
                Box::new(|chunk| {
                    if !current() {
                        return false;
                    }
                    if chunk.base != next || chunk.total < next {
                        gap = true;
                        return false;
                    }
                    next += chunk.data.len() as u64;
                    if chunk.data.is_empty() && chunk.exit_code.is_none() {
                        return true;
                    }
                    exited = !output(chunk);
                    !exited
                }),
            );
            if !current() {
                return "gone";
            }
            if result.is_err() {
                return "failed";
            }
            if exited {
                return "exited";
            }
            if !gap {
                return "failed";
            }
            offset = None;
        }
        "failed"
    }
    pub(super) fn unsubscribe_inner(&self, handle: Uuid) {
        if let Some(sub) = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscriptions
            .remove(&handle)
        {
            sub.stop.store(true, Ordering::Release);
        }
    }
    pub(super) fn is_generation(&self, handle: Uuid, generation: u64) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscriptions
            .get(&handle)
            .is_some_and(|s| s.generation == generation)
    }
    pub(super) fn has_subscriptions(&self) -> bool {
        !self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subscriptions
            .is_empty()
    }
    pub(super) fn clone_for_stream(&self) -> Self {
        Self {
            core: self.core.clone(),
            state: self.state.clone(),
            now: self.now.clone(),
            events: Mutex::new(
                self.events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
        }
    }
    pub(super) fn send_output(
        &self,
        owner: Owner,
        connection: u64,
        handle: Uuid,
        generation: u64,
        base: u64,
        total: u64,
        data: Vec<u8>,
        reset: bool,
        rows: u16,
        cols: u16,
        alive: bool,
        exit_code: Option<i32>,
    ) {
        // A seed is one atomic reset frame. Raw exit status belongs only to
        // the final split, and an empty initial/final frame must still be sent.
        let parts: Vec<&[u8]> = if reset || data.is_empty() {
            vec![&data]
        } else {
            data.chunks(MAX_READ).collect()
        };
        for (index, part) in parts.iter().enumerate() {
            let last = index + 1 == parts.len();
            let part_base = if reset {
                base
            } else {
                base + (index * MAX_READ) as u64
            };
            let mut payload = json!({"base":part_base,"total":total,"data":base64::engine::general_purpose::STANDARD.encode(part),"alive":alive || !last,"reset":reset});
            if reset {
                payload["rows"] = json!(rows);
                payload["cols"] = json!(cols);
            }
            if last {
                if let Some(code) = exit_code {
                    payload["exit_code"] = json!(code);
                }
            }
            if !self.emit(StreamEvent { owner: owner.clone(), connection, handle, generation, frame: json!({"type":"host-event","v":1,"handle":handle,"event":"terminal.output","payload":payload}) }) {
                break;
            }
        }
    }
}
#[cfg(not(feature = "e2ee"))]
pub(super) fn check_attach(
    state: &EngineState,
    connection: u64,
    args: &AttachParams,
) -> Result<(), Failure> {
    if state.connection != connection {
        return Err(Failure::Gone);
    }
    if state.handles.contains_key(&args.handle) {
        return Err(Failure::Invalid);
    }
    if state.handles.len() >= MAX_HANDLES
        || state
            .handles
            .values()
            .filter(|h| h.companion == args.session_id)
            .count()
            >= MAX_HANDLES_PER_SESSION
    {
        return Err(Failure::Unavailable);
    }
    Ok(())
}
#[cfg(not(feature = "e2ee"))]
pub(super) fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    if serde_json::to_vec(&value)
        .map_err(|_| Failure::Invalid)?
        .len()
        > MAX_PARAMS
    {
        return Err(Failure::Invalid);
    }
    serde_json::from_value(value).map_err(|_| Failure::Invalid)
}
#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AttachParams {
    handle: Uuid,
    tab_id: u64,
    session_id: Uuid,
    expires_at: u64,
}
#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NewTabParams {
    workspace_id: String,
    kind: String,
}
#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HandleParams {
    handle: Uuid,
    session_id: Uuid,
}
#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadParams {
    handle: Uuid,
    session_id: Uuid,
    offset: u64,
}
#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SubscribeParams {
    handle: Uuid,
    session_id: Uuid,
    offset: Option<u64>,
}

#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InputParams {
    handle: Uuid,
    session_id: Uuid,
    text: String,
}
#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResizeParams {
    handle: Uuid,
    session_id: Uuid,
    rows: u16,
    cols: u16,
}

#[cfg(not(feature = "e2ee"))]
/// Recent request IDs are sufficient for replay protection on one connection.
/// Keep the session alive indefinitely without retaining its entire history.
#[derive(Default)]
pub(super) struct ReplayWindow {
    pub(super) ids: HashSet<Uuid>,
    pub(super) order: VecDeque<Uuid>,
}
#[cfg(not(feature = "e2ee"))]
impl ReplayWindow {
    pub(super) fn insert(&mut self, id: Uuid) -> bool {
        if !self.ids.insert(id) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > 32768 {
            if let Some(old) = self.order.pop_front() {
                self.ids.remove(&old);
            }
        }
        true
    }
}

#[cfg(not(feature = "e2ee"))]
#[derive(Deserialize)]
pub(super) struct HostRequest {
    #[serde(rename = "type")]
    pub(super) kind: String,
    pub(super) v: u8,
    pub(super) id: Uuid,
    pub(super) method: String,
    pub(super) params: Value,
}
#[cfg(not(feature = "e2ee"))]
pub(super) struct Job {
    pub(super) owner: Owner,
    pub(super) connection: u64,
    pub(super) deadline: Instant,
    pub(super) request: HostRequest,
}
#[cfg(not(feature = "e2ee"))]
pub(super) struct Completed {
    pub(super) owner: Owner,
    pub(super) connection: u64,
    pub(super) text: String,
}
#[cfg(not(feature = "e2ee"))]
pub(super) fn reply(id: Uuid, result: Result<Value, Failure>) -> String {
    let frame = match result {
        Ok(value) => json!({"type":"host-reply","v":1,"id":id,"ok":true,"result":value}),
        Err(error) => {
            json!({"type":"host-reply","v":1,"id":id,"ok":false,"error":{"code":error.code()}})
        }
    };
    let text = frame.to_string();
    if text.len() > MAX_RESPONSE {
        return json!({"type":"host-reply","v":1,"id":id,"ok":false,"error":{"code":"unavailable"}}).to_string();
    }
    text
}
