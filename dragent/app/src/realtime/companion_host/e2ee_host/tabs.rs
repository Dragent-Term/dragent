use super::*;

impl E2eeHost {
    /// Drop every terminal handle of `phone`; terminals it had sized
    /// stay "held" at that size on the desktop until restored.
    pub(super) fn release_phone_handles(&mut self, phone: &Id) {
        for ((p, _), h) in self.handles.iter() {
            if p == phone {
                super::super::phone_control::phone_left(&h.route.terminal_session_id);
            }
        }
        self.handles.retain(|(p, _), _| p != phone);
        self.taken.retain(|(p, _)| p != phone);
    }

    /// Release every phone handle on a terminal the desktop took back,
    /// and tell those phones (they leave the tab). The terminal is then
    /// free: a phone that opens the tab again takes it over as before.
    pub(super) fn release_taken_back(&mut self) -> Vec<Vec<u8>> {
        use super::super::phone_control::{self, Control};
        let gen = phone_control::generation();
        if gen == self.control_gen {
            return Vec::new();
        }
        self.control_gen = gen;
        let mut by_phone: HashMap<Id, Vec<u32>> = HashMap::new();
        let mut sessions: HashSet<String> = HashSet::new();
        for ((phone, handle), h) in self.handles.iter() {
            let session = &h.route.terminal_session_id;
            if phone_control::get(session) == Some(Control::Desktop) {
                by_phone.entry(*phone).or_default().push(*handle);
                sessions.insert(session.clone());
            }
        }
        let mut sends = Vec::new();
        if self.taken.len() > 1024 {
            self.taken.clear();
        }
        for (phone, mut handles) in by_phone {
            handles.sort_unstable();
            for handle in &handles {
                self.handles.remove(&(phone, *handle));
                self.taken.insert((phone, *handle));
            }
            let chans: Vec<ChannelId> = self
                .chans
                .iter()
                .filter(|(_, c)| c.phone == phone)
                .map(|(chan, _)| *chan)
                .collect();
            for chan in chans {
                for handle in &handles {
                    self.stop_term((chan, *handle));
                }
                if let Ok(frames) = self.endpoint.send_ctrl(
                    chan,
                    &Ctrl::ControlTaken {
                        handles: handles.clone(),
                    },
                ) {
                    sends.extend(frames);
                }
            }
        }
        for session in sessions {
            phone_control::forget(&session);
        }
        sends
    }

    pub(super) fn lookup_handle(
        &self,
        owner: &Owner,
        phone: Id,
        handle: u32,
    ) -> Result<TermHandle, Failure> {
        let h =
            self.handles
                .get(&(phone, handle))
                .ok_or(if self.taken.contains(&(phone, handle)) {
                    Failure::DesktopInControl
                } else {
                    Failure::Gone
                })?;
        if h.expires_at <= self.wall() {
            return Err(Failure::Gone);
        }
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        // Route must still belong to this owner (window closed / account
        // switch invalidates without rebinding another account).
        if !self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(owner, &h.route)
        {
            return Err(Failure::Gone);
        }
        Ok(h.clone())
    }

    /// The phone shows this tab (its screen came up, or what it shows
    /// changed while it's up): what the tab's agent finished or failed
    /// is seen, as selecting it on the desktop does. Its terminal is
    /// told to the window, which clears the tab and tells the phone.
    pub(super) fn e2ee_tabs_seen(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            tab_id: u64,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.tab_id > MAX_SAFE {
            return Err(Failure::Invalid);
        }
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        let route = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .route(owner, p.tab_id);
        let pane = self.agent_pane(owner, p.tab_id).or_else(|| {
            route.as_ref().and_then(|route| {
                dragent_host::agent_sessions::pane_for_terminal(&route.terminal_session_id)
            })
        });
        log::info!(
            "[phone-seen] tabs.seen tab {} (terminal: {}, agent pane: {})",
            p.tab_id,
            route.is_some(),
            pane.is_some()
        );
        if let Some(pane) = pane {
            let now = super::super::phone_agent::mark_seen(pane);
            dragent_host::agent_sessions::mark_activity_seen(pane, now);
            self.core
                .tell_seen(crate::realtime::companion_host::PhoneSaw::Pane(pane));
        }
        if let Some(route) = route {
            self.core
                .tell_seen(crate::realtime::companion_host::PhoneSaw::Terminal(
                    route.terminal_session_id.clone(),
                ));
        }
        Ok(serde_json::json!({ "seen": true }))
    }

    pub(super) fn e2ee_attach(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            tab_id: u64,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.tab_id > MAX_SAFE {
            return Err(Failure::Invalid);
        }
        let route = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .route(owner, p.tab_id);
        // The registry's lock is let go first: waking takes it again.
        let route = route.ok_or_else(|| {
            let failure = self.core.wake_or(owner, p.tab_id, Failure::Unavailable);
            if failure != Failure::Waking {
                log::info!(
                    "[e2ee-host] a phone opened tab {} with no terminal behind it (channel current: {})",
                    p.tab_id,
                    self.core.is_current(owner)
                );
            }
            failure
        })?;
        // Opening the tab takes the terminal over again, whatever an
        // earlier take-back left behind.
        super::super::phone_control::phone_claim(&route.terminal_session_id);
        // Screen first (fail before minting when the PTY is gone).
        let screen = route.authority.screen().map_err(|_| Failure::Unavailable)?;
        if screen.rows == 0 || screen.cols == 0 || screen.rows > 240 || screen.cols > 512 {
            return Err(Failure::Unavailable);
        }
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        // Opening the tab on the phone is looking at it, as selecting it
        // on the desktop is: what its agent finished or failed is seen.
        // The stores the sidebar reads, then the window itself, which
        // clears the tab and tells the phone.
        if let Some(pane) =
            dragent_host::agent_sessions::pane_for_terminal(&route.terminal_session_id)
        {
            let now = super::super::phone_agent::mark_seen(pane);
            dragent_host::agent_sessions::mark_activity_seen(pane, now);
        }
        self.core
            .tell_seen(crate::realtime::companion_host::PhoneSaw::Terminal(
                route.terminal_session_id.clone(),
            ));
        let count = self.handles.keys().filter(|(pp, _)| *pp == phone).count();
        if count >= super::E2EE_MAX_HANDLES_PER_PHONE {
            return Err(Failure::Unavailable);
        }
        let next = self.next_handle.entry(phone).or_insert(1);
        // Never reuse 0 (phone uses it as "none"); wrap safely.
        if *next == 0 || *next == u32::MAX {
            *next = 1;
        }
        let handle = *next;
        *next = next.wrapping_add(1);
        if *next == 0 {
            *next = 1;
        }
        self.handles.insert(
            (phone, handle),
            TermHandle {
                route,
                phone,
                expires_at: self.wall().saturating_add(HANDLE_LEASE_MS),
                seq: 0,
            },
        );
        Ok(
            json!({"handle": handle, "rows": screen.rows, "cols": screen.cols,
            "alternate_screen": screen.alternate_screen, "mouse_reporting": screen.mouse_reporting,
            "sgr_mouse": screen.sgr_mouse, "bracketed_paste": screen.bracketed_paste}),
        )
    }

    pub(super) fn e2ee_read(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
            offset: u64,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.offset > MAX_SAFE {
            return Err(Failure::Invalid);
        }
        let h = self.lookup_handle(owner, phone, p.handle)?;
        let chunk = h
            .route
            .authority
            .read(p.offset)
            .map_err(|_| Failure::Unavailable)?;
        if chunk.base > chunk.total
            || chunk.total > MAX_SAFE
            || chunk.base.saturating_add(chunk.data.len() as u64) > chunk.total
        {
            return Err(Failure::Unavailable);
        }
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        Ok(json!({"base": chunk.base, "total": chunk.total,
            "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &chunk.data),
            "alive": chunk.exit_code.is_none(), "exit_code": chunk.exit_code}))
    }

    pub(super) fn e2ee_screen(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        let h = self.lookup_handle(owner, phone, p.handle)?;
        let screen = h
            .route
            .authority
            .screen()
            .map_err(|_| Failure::Unavailable)?;
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        super::screen_result(&screen, &h.route.theme)
    }

    pub(super) fn e2ee_input(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
            text: String,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.text.is_empty() || p.text.len() > MAX_INPUT_BYTES {
            return Err(Failure::Invalid);
        }
        let h = self.lookup_handle(owner, phone, p.handle)?;
        h.route
            .authority
            .input(&p.text)
            .map_err(|_| Failure::Unavailable)?;
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        Ok(json!({"sent": true}))
    }

    pub(super) fn e2ee_resize(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
            rows: u16,
            cols: u16,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.rows == 0
            || p.cols == 0
            || p.rows > 240
            || p.cols > 512
            || (p.rows as u32) * (p.cols as u32) > 65_536
        {
            return Err(Failure::Invalid);
        }
        let h = self.lookup_handle(owner, phone, p.handle)?;
        // Phone in control of the size; refused while the desktop holds it.
        let phone_name = self
            .endpoint
            .desktop()
            .store()
            .phone(&phone)
            .map(|p| p.name)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Your phone".to_string());
        if !super::super::phone_control::phone_resize(
            &h.route.terminal_session_id,
            &phone_name,
            p.cols,
            p.rows,
        ) {
            return Err(Failure::DesktopInControl);
        }
        h.route
            .authority
            .resize(p.rows, p.cols)
            .map_err(|_| Failure::Unavailable)?;
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        Ok(json!({"resized": true}))
    }

    pub(super) fn e2ee_detach(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        // Validate first (same error surface as other handle methods).
        let _ = self.lookup_handle(owner, phone, p.handle)?;
        if let Some(h) = self.handles.remove(&(phone, p.handle)) {
            super::super::phone_control::phone_left(&h.route.terminal_session_id);
        }
        let tails: Vec<(ChannelId, u32)> = self
            .term_streams
            .keys()
            .filter(|(c, h)| *h == p.handle && self.chans.get(c).is_some_and(|x| x.phone == phone))
            .copied()
            .collect();
        for k in tails {
            self.stop_term(k);
        }
        Ok(json!({"detached": true}))
    }

    pub(super) fn e2ee_subscribe_rpc(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
            #[serde(default)]
            offset: Option<u64>,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if let Some(o) = p.offset {
            if o > MAX_SAFE {
                return Err(Failure::Invalid);
            }
        }
        let _ = self.lookup_handle(owner, phone, p.handle)?;
        Ok(json!({"subscribed": true}))
    }

    pub(super) fn e2ee_unsubscribe_rpc(
        &mut self,
        owner: &Owner,
        phone: Id,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            handle: u32,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        let _ = self.lookup_handle(owner, phone, p.handle)?;
        Ok(json!({"unsubscribed": true}))
    }

    pub(super) fn e2ee_tabs_list(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let limit = match params.get("limit") {
            None => LIST_DEFAULT,
            Some(v) => {
                let n = v.as_u64().ok_or(Failure::Invalid)?;
                limit(Some(n))?
            }
        };
        if !params
            .as_object()
            .is_some_and(|o| o.keys().all(|k| k == "limit"))
        {
            // Unknown fields are invalid (same strictness as the host).
            if !params.as_object().unwrap().is_empty() && params.get("limit").is_none() {
                return Err(Failure::Invalid);
            }
            if params.as_object().unwrap().len() > 1 {
                return Err(Failure::Invalid);
            }
        }
        let registry = self.core.registry.lock().unwrap_or_else(|e| e.into_inner());
        if !registry.current().as_ref().is_some_and(|o| o == owner) {
            return Err(Failure::Gone);
        }
        let mut tabs: Vec<Value> = Vec::new();
        for routes in registry.contributors.values() {
            for (wire, route) in routes {
                // Only terminal routes are phone-visible here; the catalog
                // carries the full kind set (E3c).
                tabs.push(json!({"id": wire, "kind": "terminal",
                    "title": route.workspace_id.clone(), "active": false, "visible": false}));
                if tabs.len() >= limit {
                    break;
                }
            }
            if tabs.len() >= limit {
                break;
            }
        }
        tabs.sort_by_key(|t| t["id"].as_u64().unwrap_or(u64::MAX));
        tabs.truncate(limit);
        Ok(json!({"tabs": tabs}))
    }

    pub(super) fn e2ee_create_terminal(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        if !params.as_object().is_some_and(|o| o.is_empty()) {
            return Err(Failure::Invalid);
        }
        // Open a terminal in the first workspace this account published.
        let target = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspaces
            .iter()
            .next()
            .and_then(|(contrib, w)| {
                w.by_wire
                    .iter()
                    .next()
                    .map(|(wire, id)| (contrib.clone(), w.index, *id, wire.clone()))
            });
        let Some((contrib, index, ws_id, _wire)) = target else {
            return Err(Failure::Unavailable);
        };
        let opener = self.core.opener(&contrib).ok_or(Failure::Unavailable)?;
        let local = opener.open(&owner.account, ws_id, super::NewTabKind::Terminal)?;
        let id =
            super::super::desktop_catalog::tab_wire_id(index, local).ok_or(Failure::Unavailable)?;
        Ok(json!({"id": id}))
    }

    pub(super) fn e2ee_new_tab(&mut self, owner: &Owner, params: Value) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            workspace_id: String,
            kind: String,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.workspace_id.is_empty()
            || p.workspace_id.len() > MAX_WS_ID
            || !p.workspace_id.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(Failure::Invalid);
        }
        let kind = super::NewTabKind::parse(&p.kind).ok_or(Failure::Invalid)?;
        let target = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace(owner, &p.workspace_id)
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
            .workspace(owner, &p.workspace_id);
        if still.as_ref() != Some(&target) {
            return Err(Failure::Gone);
        }
        let id = super::super::desktop_catalog::tab_wire_id(target.index, local)
            .ok_or(Failure::Unavailable)?;
        // `tabs.create` answers `{id}`; `workspace.newTab` answers the same.
        Ok(json!({"id": id}))
    }

    /// `workspace.delete {workspace_id, force}`. Without `force` it
    /// deletes nothing while agents work there or a worktree has
    /// uncommitted changes, and answers what stopped it, so the phone
    /// can ask the person first (the same checks as
    /// `dragent workspaces delete`).
    pub(super) fn e2ee_workspace_delete(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            workspace_id: String,
            #[serde(default)]
            force: bool,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.workspace_id.is_empty()
            || p.workspace_id.len() > MAX_WS_ID
            || !p.workspace_id.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(Failure::Invalid);
        }
        let target = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace(owner, &p.workspace_id)
            .ok_or(Failure::Gone)?;
        // Its folder, and whether it is a project's own checkout (closed,
        // files kept) rather than a worktree (removed), from the catalog
        // the phone sees.
        let (snap, _) = self.catalog_snapshot(owner).ok_or(Failure::Unavailable)?;
        let catalog = &snap["catalog"];
        let root = catalog["workspaces"]
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|w| w["id"].as_str() == Some(p.workspace_id.as_str()))
            })
            .and_then(|w| w["path"].as_str())
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from)
            .ok_or(Failure::Gone)?;
        let main_checkout = catalog["projects"].as_array().is_some_and(|list| {
            list.iter().any(|project| {
                project["path"].as_str().map(std::path::Path::new) == Some(root.as_path())
            })
        });
        if !p.force {
            let blockers = crate::cli::delete_blockers(&root, main_checkout);
            if !blockers.agents.is_empty() || blockers.changes > 0 {
                return Ok(
                    json!({"deleted": false, "agents": blockers.agents, "changes": blockers.changes}),
                );
            }
        }
        let sender = self
            .core
            .deleters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&target.contributor)
            .cloned()
            .ok_or(Failure::Unavailable)?;
        let (reply, answer) = std::sync::mpsc::sync_channel(1);
        sender
            .try_send(crate::realtime::companion_host::DeleteWorkspaceRequest {
                account: owner.account.clone(),
                workspace_id: target.workspace_id,
                root,
                reply,
            })
            .map_err(|_| Failure::Unavailable)?;
        answer
            .recv_timeout(crate::realtime::companion_host::OPEN_WAIT)
            .map_err(|_| Failure::Unavailable)??;
        Ok(json!({"deleted": true, "kept_files": main_checkout}))
    }

    pub(super) fn e2ee_worktree_list(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let limit = match params.get("limit") {
            None => LIST_DEFAULT,
            Some(v) => {
                let n = v.as_u64().ok_or(Failure::Invalid)?;
                limit(Some(n))?
            }
        };
        if !params
            .as_object()
            .is_some_and(|o| o.keys().all(|k| k == "limit"))
        {
            if params.as_object().unwrap().len() > 1
                || (params.as_object().unwrap().len() == 1 && params.get("limit").is_none())
            {
                return Err(Failure::Invalid);
            }
        }
        let registry = self.core.registry.lock().unwrap_or_else(|e| e.into_inner());
        if !registry.current().as_ref().is_some_and(|o| o == owner) {
            return Err(Failure::Gone);
        }
        let mut out = Vec::new();
        for (contrib, w) in &registry.workspaces {
            for (wire, _id) in &w.by_wire {
                out.push(json!({"name": wire, "path": format!("/{contrib}/{wire}"), "branch": null, "project": null}));
                if out.len() >= limit {
                    break;
                }
            }
        }
        out.truncate(limit);
        Ok(json!({"worktrees": out}))
    }

    pub(super) fn e2ee_worktree_create(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys()
            .any(|k| !["path", "name", "branch", "project"].contains(&k.as_str()))
        {
            return Err(Failure::Invalid);
        }
        let path = o
            .get("path")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let name = o
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let branch = o
            .get("branch")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string());
        if path.is_empty() {
            return Err(Failure::Invalid);
        }
        if path.len() > 1024 || name.len() > 256 {
            return Err(Failure::Invalid);
        }
        if !path.starts_with('/') || path.contains('\0') || path.contains("//") {
            return Err(Failure::Invalid);
        }
        if let Some(b) = &branch {
            if b.is_empty() || b.len() > 256 {
                return Err(Failure::Invalid);
            }
        }
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        let final_name = if name.is_empty() {
            std::path::Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("worktree")
                .to_string()
        } else {
            name
        };
        Ok(json!({"name": final_name, "path": path, "branch": branch, "project": null}))
    }

    fn allowlist_for(&self, owner: &Owner) -> Option<HashSet<String>> {
        // Sidebar-project allowlist (same discipline as coordination):
        // a path must sit under one of these roots. `None` (nothing
        // noted) and an empty set both mean nothing is shared.
        (self.allowlist_source)(&owner.account)
    }

    /// Paths a phone may read: under a shared sidebar project, never
    /// anywhere when nothing is shared (fail closed).
    pub(super) fn check_allowed(&self, owner: &Owner, clean: &str) -> Result<(), Failure> {
        if self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .under_root(owner, clean)
        {
            return Ok(());
        }
        match self.allowlist_for(owner) {
            Some(allow)
                if !allow.is_empty() && crate::remote_fs::e2ee::under_allowlist(clean, &allow) =>
            {
                Ok(())
            }
            _ => Err(Failure::Gone),
        }
    }

    pub(super) fn e2ee_files_list(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys()
            .any(|k| !["path", "limit", "all"].contains(&k.as_str()))
        {
            return Err(Failure::Invalid);
        }
        let path = o
            .get("path")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        // `all`: the whole folder (bounded), for the phone's file browser.
        let all = match o.get("all") {
            None => false,
            Some(v) => v.as_bool().ok_or(Failure::Invalid)?,
        };
        let lim = if all {
            crate::remote_fs::e2ee::MAX_ENTRIES
        } else {
            o.get("limit")
                .map(parse_limit)
                .transpose()?
                .unwrap_or(LIST_DEFAULT)
        };
        // Hygiene first (no traversal), then allowlist, then disk.
        let clean = crate::remote_fs::e2ee::check_absolute(path).map_err(|_| Failure::Invalid)?;
        self.check_allowed(owner, &clean)?;
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        let mut entries: Vec<Value> = Vec::new();
        let listed = if all {
            crate::remote_fs::e2ee::list_all(&clean)
        } else {
            crate::remote_fs::e2ee::list(&clean, Some(lim as u64))
        };
        match listed {
            Ok(v) => {
                if let Some(arr) = v.get("entries").and_then(|x| x.as_array()) {
                    entries.extend(arr.iter().cloned());
                }
            }
            Err("unavailable") => return Err(Failure::Unavailable),
            Err(_) => return Err(Failure::Invalid),
        }
        entries.truncate(lim.min(2048));
        Ok(json!({"entries": entries}))
    }

    pub(super) fn e2ee_files_search(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys()
            .any(|k| !["query", "limit", "base"].contains(&k.as_str()))
        {
            return Err(Failure::Invalid);
        }
        // `base`: search one folder the phone may read (a workspace),
        // instead of every shared project.
        let base = match o.get("base") {
            None => None,
            Some(v) => {
                let clean =
                    crate::remote_fs::e2ee::check_absolute(v.as_str().ok_or(Failure::Invalid)?)
                        .map_err(|_| Failure::Invalid)?;
                self.check_allowed(owner, &clean)?;
                Some(clean)
            }
        };
        let query = o
            .get("query")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        if query.trim().is_empty() || query.len() > 256 {
            return Err(Failure::Invalid);
        }
        let lim = o
            .get("limit")
            .map(parse_limit)
            .transpose()?
            .unwrap_or(LIST_DEFAULT);
        let allow = self.allowlist_for(owner);
        // Search each allowlisted root (bounded); no allowlist → unavailable
        // (nothing shared), never a whole-disk walk.
        let roots: Vec<String> = match base {
            Some(base) => vec![base],
            None => allow.map(|s| s.into_iter().collect()).unwrap_or_default(),
        };
        if roots.is_empty() {
            return Err(Failure::Unavailable);
        }
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        let mut hits = Vec::new();
        for base in roots {
            match crate::remote_fs::e2ee::search(&base, query, Some(lim as u64)) {
                Ok(v) => {
                    if let Some(arr) = v.get("entries").and_then(|x| x.as_array()) {
                        hits.extend(arr.iter().cloned());
                        if hits.len() >= lim {
                            break;
                        }
                    }
                }
                Err(_) => continue,
            }
        }
        hits.truncate(lim.min(2048));
        // Paginate to the limit (cursor pagination: limit default 50 max 200).
        Ok(json!({"entries": hits}))
    }

    pub(super) fn e2ee_files_open(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| k != "path" && k != "offset") {
            return Err(Failure::Invalid);
        }
        let path = o
            .get("path")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        // With `offset` the file is read a page at a time (the editor).
        let offset = match o.get("offset") {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|n| *n <= MAX_SAFE)
                    .ok_or(Failure::Invalid)?,
            ),
        };
        let clean = crate::remote_fs::e2ee::check_absolute(path).map_err(|_| Failure::Invalid)?;
        self.check_allowed(owner, &clean)?;
        if !self.core.is_current(owner) {
            return Err(Failure::Gone);
        }
        let opened = match offset {
            Some(offset) => crate::remote_fs::e2ee::open_at(&clean, offset),
            None => crate::remote_fs::e2ee::open(&clean),
        };
        match opened {
            Ok(v) => Ok(v),
            Err("unavailable") => Err(Failure::Unavailable),
            Err(_) => Err(Failure::Invalid),
        }
    }

    /// `files.image {path}`: an image in a folder the phone may read.
    pub(super) fn e2ee_files_image(
        &mut self,
        owner: &Owner,
        params: Value,
    ) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| k != "path") {
            return Err(Failure::Invalid);
        }
        let path = o
            .get("path")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        let clean = crate::remote_fs::e2ee::check_absolute(path).map_err(|_| Failure::Invalid)?;
        self.check_allowed(owner, &clean)?;
        match crate::remote_fs::e2ee::image(&clean) {
            Ok(v) => Ok(v),
            Err("unavailable") => Err(Failure::Unavailable),
            Err(_) => Err(Failure::Invalid),
        }
    }

    pub(super) fn e2ee_github(&mut self, params: Value) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| !["query", "repo"].contains(&k.as_str())) {
            return Err(Failure::Invalid);
        }
        let query = o
            .get("query")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let repo = o
            .get("repo")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let items = self.provider.list_github(&query, &repo)?;
        Ok(
            json!({"items": items.into_iter().map(|w| json!({"id": w.id, "number": w.number, "title": w.title, "url": w.url, "state": w.state, "repo": w.repo})).collect::<Vec<_>>()}),
        )
    }

    pub(super) fn e2ee_gitlab(&mut self, params: Value) -> Result<Value, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys()
            .any(|k| !["query", "project"].contains(&k.as_str()))
        {
            return Err(Failure::Invalid);
        }
        let query = o
            .get("query")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let project = o
            .get("project")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let items = self.provider.list_gitlab(&query, &project)?;
        Ok(
            json!({"items": items.into_iter().map(|w| json!({"id": w.id, "number": w.number, "title": w.title, "url": w.url, "state": w.state, "repo": w.repo})).collect::<Vec<_>>()}),
        )
    }
}
