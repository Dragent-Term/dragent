use super::*;

impl E2eeHost {
    pub fn new(
        core: Arc<Core>,
        desktop: Arc<E2eDesktop>,
        account: Id,
        desktop_name: String,
        caps: Vec<String>,
    ) -> Result<Self, String> {
        let endpoint = E2eEndpoint::new(
            desktop,
            EndpointConfig {
                account,
                desktop_name,
                caps,
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            core,
            endpoint,
            account,
            ledgers: HashMap::new(),
            chans: HashMap::new(),
            handles: HashMap::new(),
            next_handle: HashMap::new(),
            provider: Arc::new(CliRunner::default()),
            now_wall: Arc::new(super::super::e2e_store::wall_ms),
            term_streams: HashMap::new(),
            taken: HashSet::new(),
            control_gen: 0,
            term_sink: None,
            next_stream_gen: 0,
            catalog_source: Arc::new(|_| None),
            catalog_subs: HashMap::new(),
            jobs: Vec::new(),
            agent_subs: HashMap::new(),
            agents_checked_ms: None,
            catalog_checked_ms: None,
            allowlist_source: Arc::new(super::super::companion_coordination::allowlist_for_test),
            recipients_changed: Arc::new(|| {}),
        })
    }

    #[cfg(test)]
    pub fn with_provider(mut self, p: Arc<dyn ProviderRunner>) -> Self {
        self.provider = p;
        self
    }

    /// Live terminal output: subscribed terminals get a reader thread
    /// that sends the daemon's output here (without a sink only the seed
    /// is sent).
    pub fn with_term_sink(mut self, sink: TermSink) -> Self {
        self.term_sink = Some(sink);
        self
    }

    /// Where `catalog.read` and the `catalog` stream read the catalog.
    pub fn with_catalog_source(mut self, source: CatalogSource) -> Self {
        self.catalog_source = source;
        self
    }

    /// Where `files.*` read the sidebar-project allowlist.
    pub fn with_allowlist_source(mut self, source: AllowlistSource) -> Self {
        self.allowlist_source = source;
        self
    }

    /// Called when the catalog's recipients change (re-seal now).
    pub fn with_recipients_changed(mut self, hook: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.recipients_changed = hook;
        self
    }

    // -- Settings → Mobile (§6.2, §6.4, §6.6) ----------------------------

    /// §6.2 step 2: register a fresh pairing secret `P` with the live
    /// endpoint and return what the QR carries (`d`, `k`, `p`). Replaces
    /// any earlier offer. `P` is wiped by the endpoint when pairing
    /// commits, is cancelled, fails three times or lapses (10 minutes).
    pub fn begin_pairing(
        &mut self,
        now_ms: u64,
    ) -> Result<(super::super::e2e_channel::PairingQr, Vec<Vec<u8>>), dragent_e2ee::RandomError>
    {
        let (qr, outs) = self.endpoint.begin_pairing(now_ms)?;
        let sends = self.handle_outputs(outs, now_ms);
        Ok((qr, sends))
    }

    /// Discard `P` and any tentative pairing record.
    pub fn cancel_pairing(&mut self) -> Vec<Vec<u8>> {
        let outs = self.endpoint.cancel_pairing();
        self.handle_outputs(outs, 0)
    }

    /// §6.4 revocation, reporting whether the tombstone was written. The
    /// revocation holds in memory either way (fail closed).
    pub fn revoke_phone_checked(
        &mut self,
        phone: &Id,
    ) -> (
        Result<bool, super::super::e2e_store::StoreFailure>,
        Vec<Vec<u8>>,
    ) {
        let open = self.endpoint.channels_of(phone);
        let (result, outs) = self.endpoint.revoke_phone(phone);
        let mut sends = self.handle_outputs(outs, 0);
        sends.extend(self.forget_phone(phone));
        sends.extend(open.into_iter().map(close_unknown_peer));
        (result, sends)
    }

    /// §6.6 compromise recovery: new keys, every pin tombstoned, every
    /// channel closed and zeroised, every handle and stream released.
    pub fn reset_keys(
        &mut self,
    ) -> (
        Result<Vec<Id>, super::super::e2e_store::StoreFailure>,
        Vec<Vec<u8>>,
    ) {
        let open: Vec<ChannelId> = self
            .chans
            .values()
            .map(|c| c.phone)
            .collect::<BTreeSet<Id>>()
            .iter()
            .flat_map(|p| self.endpoint.channels_of(p))
            .collect();
        let (result, outs) = self.endpoint.reset_keys();
        let mut sends = self.handle_outputs(outs, 0);
        sends.extend(open.into_iter().map(close_unknown_peer));
        let phones: BTreeSet<Id> = self
            .chans
            .values()
            .map(|c| c.phone)
            .chain(self.handles.keys().map(|(p, _)| *p))
            .collect();
        for p in phones {
            self.forget_phone(&p);
        }
        (result, sends)
    }

    /// Host-side cleanup when a phone loses access: gates, held DATA,
    /// handles, streams and dead-channel progress all go. Unwritten
    /// input never reaches a PTY.
    fn forget_phone(&mut self, phone: &Id) -> Vec<Vec<u8>> {
        let gone: Vec<ChannelId> = self
            .chans
            .iter()
            .filter(|(_, c)| c.phone == *phone)
            .map(|(c, _)| *c)
            .collect();
        for c in gone {
            self.drop_channel_state(c);
        }
        self.release_phone_handles(phone);
        self.next_handle.remove(phone);
        if let Some(l) = self.ledgers.get_mut(phone) {
            l.lease_expired();
        }
        Vec::new()
    }

    /// Forget one channel's gate, parts, streams and catalog stream.
    fn drop_channel_state(&mut self, chan: ChannelId) {
        self.chans.remove(&chan);
        self.catalog_subs.remove(&chan);
        self.agent_subs.retain(|(c, _), _| *c != chan);
        self.jobs.retain(|job| job.chan != chan);
        let keys: Vec<(ChannelId, u32)> = self
            .term_streams
            .keys()
            .filter(|(c, _)| *c == chan)
            .copied()
            .collect();
        for k in keys {
            self.stop_term(k);
        }
    }

    pub(super) fn stop_term(&mut self, key: (ChannelId, u32)) {
        if let Some(s) = self.term_streams.remove(&key) {
            s.stop.store(true, Ordering::Release);
        }
    }

    /// Stop every live tail (the host socket went away).
    pub fn stop_all_streams(&mut self) {
        for (_, s) in self.term_streams.drain() {
            s.stop.store(true, Ordering::Release);
        }
        self.catalog_subs.clear();
        self.agent_subs.clear();
    }

    /// Whether any terminal tail is live (the socket loop reads faster).
    pub fn has_streams(&self) -> bool {
        !self.term_streams.is_empty()
    }

    #[cfg(test)]
    pub fn set_wall(&mut self, f: Arc<dyn Fn() -> u64 + Send + Sync>) {
        self.now_wall = f;
    }

    pub(super) fn wall(&self) -> u64 {
        (self.now_wall)()
    }

    pub fn endpoint_mut(&mut self) -> &mut E2eEndpoint {
        &mut self.endpoint
    }

    // -- frames --------------------------------------------------------
    /// One binary frame from the host socket. Returns binary frames to
    /// write, in order.
    pub fn on_frame(&mut self, bytes: &[u8], now_ms: u64) -> Vec<Vec<u8>> {
        let outs = self.endpoint.on_frame(bytes, now_ms);
        self.handle_outputs(outs, now_ms)
    }

    pub fn on_relay_chan_closed(&mut self, chan: ChannelId) -> Vec<Vec<u8>> {
        let outs = self.endpoint.on_relay_chan_closed(chan);
        self.handle_outputs(outs, 0)
    }

    pub fn on_socket_lost(&mut self) -> Vec<Vec<u8>> {
        let outs = self.endpoint.on_socket_lost();
        self.handle_outputs(outs, 0)
    }

    pub fn poll(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        // Drain timers on gates first (10 s §4.6): a timed-out drain sends
        // `input_lost` and holds new input until the ack.
        let chans: Vec<ChannelId> = self.chans.keys().copied().collect();
        for c in chans {
            let actions = {
                let Some(ctx) = self.chans.get_mut(&c) else {
                    continue;
                };
                let Some(g) = ctx.gate.as_mut() else { continue };
                let ledger = self.ledgers.entry(ctx.phone).or_default();
                g.poll(now_ms, ledger)
            };
            sends.extend(self.apply_gate_actions(c, actions, now_ms));
        }
        let outs = self.endpoint.poll(now_ms);
        sends.extend(self.handle_outputs(outs, now_ms));
        sends.extend(self.poll_catalog(now_ms));
        sends.extend(self.poll_agents(now_ms));
        sends.extend(self.poll_jobs());
        sends.extend(self.release_taken_back());
        sends.extend(self.close_stale_owner_channels(now_ms));
        sends
    }

    /// A channel keeps the owner (account and generation) it opened
    /// under, and nothing is served to it once that changes: every tab
    /// it opens fails while the catalog, sealed separately, still lists
    /// them all. That's what a phone saw after the desktop's windows were
    /// noted again (a sign-in, an organisation switch, the last window
    /// closing and another opening) until the app was restarted. Say
    /// goodbye instead, so the phone reconnects at once; its new channel
    /// opens under the current owner. While no one is signed in, channels
    /// are left alone: a reconnect then would only be refused.
    fn close_stale_owner_channels(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        let Some(current) = self.core.current() else {
            return Vec::new();
        };
        // The same account noted again (a window re-registering after a
        // brief sign-in hiccup): the channel carries on under the new
        // generation. Closing these made phones' channels flap.
        for ctx in self.chans.values_mut() {
            if ctx.owner != current && ctx.owner.account == current.account {
                ctx.owner = current.clone();
            }
        }
        // Another account now: nothing may be served to the old one.
        let stale: Vec<ChannelId> = self
            .chans
            .iter()
            .filter(|(_, ctx)| ctx.owner != current)
            .map(|(chan, _)| *chan)
            .collect();
        let mut sends = Vec::new();
        for chan in stale {
            log::info!(
                "[e2ee-host] a phone's channel predates the desktop's current account state; \
                 closing it so the phone reconnects"
            );
            if let Ok(frames) = self.endpoint.send_ctrl(
                chan,
                &Ctrl::Bye {
                    reason: "owner_changed".to_string(),
                },
            ) {
                sends.extend(frames);
            }
            self.drop_channel_state(chan);
            let outs = self.endpoint.close(chan);
            sends.extend(self.handle_outputs(outs, now_ms));
        }
        sends
    }

    fn handle_outputs(
        &mut self,
        outs: Vec<super::super::e2e_channel::Output>,
        now_ms: u64,
    ) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        for o in outs {
            match o {
                super::super::e2e_channel::Output::Send(f) => sends.push(f),
                super::super::e2e_channel::Output::Event(e) => {
                    sends.extend(self.on_event(e, now_ms));
                }
            }
        }
        sends
    }

    fn on_event(&mut self, ev: E2eEvent, now_ms: u64) -> Vec<Vec<u8>> {
        match ev {
            E2eEvent::Opened {
                chan,
                phone,
                resume,
                caps: _,
            } => self.on_opened(chan, phone, resume, now_ms),
            E2eEvent::Message {
                chan,
                phone,
                ctr,
                mtype,
                content,
            } => self.on_message(chan, phone, ctr, mtype, &content, now_ms),
            E2eEvent::Closed {
                chan,
                phone,
                end,
                processed_through,
            } => self.on_closed(chan, phone, end, processed_through, now_ms),
            // §6.2 step 8: a new recipient; re-seal the catalog now.
            E2eEvent::Paired { .. } | E2eEvent::IdentityRotated { .. } => {
                (self.recipients_changed)();
                Vec::new()
            }
            E2eEvent::PairingFailed { .. } => Vec::new(),
            E2eEvent::PairingExpired => Vec::new(),
            E2eEvent::StoreWriteFailed(_) => {
                log::warn!("[e2ee] phone security records could not be written");
                Vec::new()
            }
        }
    }

    fn on_opened(
        &mut self,
        chan: ChannelId,
        phone: Id,
        resume: Option<HelloResume>,
        now_ms: u64,
    ) -> Vec<Vec<u8>> {
        // Owner at hello time (account + generation); nothing is served
        // after an account switch or window retire.
        let Some(owner) = self.core.current() else {
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("no owner"));
            return self.drain_endpoint();
        };
        // Live progress for the named old channel (same phone).
        let live: Option<Option<u64>> = match &resume {
            None => None,
            Some(r) => {
                if self.endpoint.channel_phone(&r.chan) == Some(phone) {
                    self.endpoint.processed_through(&r.chan)
                } else {
                    None
                }
            }
        };
        let ledger = self.ledgers.entry(phone).or_default();
        let old = match &resume {
            None => OldChannel::Unknown,
            Some(r) => OldChannel::find(&r.chan, live, ledger),
        };
        // Handles: fresh hello rebinds nothing; resume keeps them.
        if resume.is_none() {
            // Inline (the ledger borrow is live): release, then drop.
            for ((p, _), h) in self.handles.iter() {
                if *p == phone {
                    super::super::phone_control::phone_left(&h.route.terminal_session_id);
                }
            }
            self.handles.retain(|(p, _), _| *p != phone);
            self.next_handle.remove(&phone);
            ledger.lease_expired();
        }
        let handles: BTreeSet<u32> = self
            .handles
            .keys()
            .filter(|(p, _)| *p == phone)
            .map(|(_, h)| *h)
            .collect();
        // What was compared, for a refused resume (counters only).
        let claimed = resume.as_ref().map(|r| r.last_sent_ctr);
        let (gate, actions) = match ResumeGate::on_hello(resume, old, ledger, handles, now_ms) {
            Ok(v) => v,
            Err(_) => {
                log::warn!(
                    "[e2ee] refusing a resume: old channel {old:?}, the phone says it sent through {claimed:?}"
                );
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("inconsistent resume"));
                return self.drain_endpoint();
            }
        };
        self.chans.insert(
            chan,
            ChanCtx {
                phone,
                owner,
                gate: Some(gate),
                parts: HashMap::new(),
            },
        );
        self.apply_gate_actions(chan, actions, now_ms)
    }

    fn on_message(
        &mut self,
        chan: ChannelId,
        phone: Id,
        ctr: u64,
        mtype: MsgType,
        content: &[u8],
        now_ms: u64,
    ) -> Vec<Vec<u8>> {
        // Old-channel progress: notify any gate draining on it.
        // A frame on an old channel that is being drained advances it;
        // frames on unrelated channels are normal messages.
        let mut progress_sends = Vec::new();
        let waiting: Vec<ChannelId> = self
            .chans
            .iter()
            .filter_map(|(c, ctx)| ctx.gate.as_ref().is_some_and(|_| *c != chan).then_some(*c))
            .collect();
        // Actually the gate lives on the *new* channel; old-channel DATA
        // arrives on the old channel id. Find gates whose old_live == chan.
        // We check via held heuristic: if this chan is not the message chan's
        // own gate target, treat as old progress when some gate is draining.
        // Simpler: if this chan has no gate (old channel after resume), any
        // DATA on it advances gates that name it. The endpoint already
        // enforces the resume ceiling, so any Message here is in-bounds.
        // Notify all draining gates of progress on this old channel.
        // (The gate checks `through == Some(ctr)` itself.)
        // To avoid double-processing old DATA as new requests, old-channel
        // messages that belong to a drain are *not* dispatched: they were
        // already dispatched when first received? No: old-channel DATA after
        // hello must still be processed (they are the tail the phone promised).
        // The endpoint delivers them as Messages on the old chan; dispatch
        // them normally *and* advance gates.
        let _ = &waiting;
        // Advance gates waiting on this old channel.
        let mut gate_actions = Vec::new();
        let new_chans: Vec<ChannelId> = self.chans.keys().copied().collect();
        for nc in new_chans {
            // Only gates that are draining on this old channel.
            // We approximate by calling on_old_processed on every draining
            // gate: it only fires when `through == Some(ctr)`.
            if nc == chan {
                continue;
            }
            if let Some(ctx) = self.chans.get_mut(&nc) {
                if ctx.phone != phone {
                    continue;
                }
                if let Some(g) = ctx.gate.as_mut() {
                    if g.is_draining() {
                        let ledger = self.ledgers.entry(phone).or_default();
                        gate_actions
                            .extend(g.on_old_processed(ctr, ledger).into_iter().map(|a| (nc, a)));
                    }
                }
            }
        }
        for (nc, a) in gate_actions {
            progress_sends.extend(self.apply_gate_actions(nc, vec![a], now_ms));
        }

        // Now dispatch this message itself. If its own channel has a gate
        // that is draining or input_lost_pending, route through it.
        let class = self.classify(chan, mtype, content);
        // If this channel has a gate, hold/discard per §4.6 + note 3.
        let gated = {
            let phone_c = self.chans.get(&chan).map(|c| c.phone);
            if phone_c.is_some_and(|p| p == phone) {
                let ctx = self.chans.get_mut(&chan).unwrap();
                if let Some(g) = ctx.gate.as_mut() {
                    let ledger = self.ledgers.entry(phone).or_default();
                    let rec = HeldRec {
                        ctr,
                        mtype,
                        content: content.to_vec(),
                    };
                    let actions = g.on_new_record(rec, class, ledger);
                    Some(actions)
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(actions) = gated {
            // Held while draining → no sends yet. Otherwise process/discard.
            let mut out = Vec::new();
            for a in actions {
                match a {
                    GateAction::Process(recs) => {
                        for r in recs {
                            out.extend(
                                self.dispatch_record(chan, phone, r.ctr, r.mtype, &r.content),
                            );
                        }
                    }
                    GateAction::Discard(_) => {
                        // JSON requests before `input_lost_ack` are dropped
                        // so the phone fails them at once (note 3). Flow
                        // control already passed through as Process.
                    }
                    GateAction::SendInputLost(_)
                    | GateAction::InputLostCleared
                    | GateAction::LimitOld { .. }
                    | GateAction::WindDownOld(_) => {
                        out.extend(self.apply_gate_actions(chan, vec![a], now_ms));
                    }
                }
            }
            let mut all = progress_sends;
            all.extend(out);
            return all;
        }
        // No gate (should not happen for open channels, but be safe):
        // dispatch directly.
        let mut all = progress_sends;
        all.extend(self.dispatch_record(chan, phone, ctr, mtype, content));
        all
    }

    fn classify(&self, _chan: ChannelId, mtype: MsgType, content: &[u8]) -> RecordClass {
        if mtype == MsgType::Ctrl {
            // `input_lost_ack` clears the gate; part acks are flow control.
            if let Ok(Some(Ctrl::InputLostAck)) = Ctrl::decode(content) {
                return RecordClass::InputLostAck;
            }
            if content.starts_with(b"part-") {
                return RecordClass::FlowControl;
            }
            // `bye` from the phone is not input: let it through as Other
            // (ignored below) rather than stalling the gate.
            return RecordClass::Other;
        }
        // JSON part chunks (`{part_id,index,bytes}`) are flow control:
        // never discarded (note 3), or streams may stall.
        if mtype == MsgType::Json {
            if let Ok(v) = serde_json::from_slice::<Value>(content) {
                if v.get("part_id").is_some()
                    && v.get("index").is_some()
                    && v.get("bytes").is_some()
                    && v.get("type").is_none()
                {
                    return RecordClass::FlowControl;
                }
            }
        }
        RecordClass::Other
    }

    fn on_closed(
        &mut self,
        chan: ChannelId,
        phone: Id,
        end: ChannelEnd,
        processed_through: Option<u64>,
        now_ms: u64,
    ) -> Vec<Vec<u8>> {
        // Remember dead progress until resume or lease expiry (note 2).
        if let Some(ledger) = self.ledgers.get_mut(&phone) {
            ledger.channel_died(chan, processed_through);
        } else {
            let mut l = ResumeLedger::new();
            l.channel_died(chan, processed_through);
            self.ledgers.insert(phone, l);
        }
        // Any gate draining on this old channel falls short → input_lost.
        let mut sends = Vec::new();
        let new_chans: Vec<ChannelId> = self.chans.keys().copied().collect();
        for nc in new_chans {
            if nc == chan {
                continue;
            }
            let actions = {
                let Some(ctx) = self.chans.get_mut(&nc) else {
                    continue;
                };
                if ctx.phone != phone {
                    continue;
                }
                match ctx.gate.as_mut() {
                    Some(g) if g.is_draining() => {
                        let ledger = self.ledgers.entry(phone).or_default();
                        g.on_old_closed(ledger)
                    }
                    _ => Vec::new(),
                }
            };
            sends.extend(self.apply_gate_actions(nc, actions, now_ms));
        }
        // Drop this channel's own gate/parts/streams (partials already
        // discarded by the endpoint). On Lost/Revoked, unwritten input is
        // discarded: held new-channel DATA is dropped, never written to a
        // PTY.
        self.drop_channel_state(chan);
        match &end {
            ChannelEnd::Lost(_) | ChannelEnd::Revoked => {
                // Fail closed: handles for this phone are released on
                // Revoked; on Lost they stay for a resume (handles survive
                // a reconnect, §4.6). Pending part sessions on this channel
                // are dropped.
                if matches!(end, ChannelEnd::Revoked) {
                    // Lease ends: forget handles, streams, dead progress
                    // and pending loss.
                    self.forget_phone(&phone);
                }
            }
            ChannelEnd::Rekeyed
            | ChannelEnd::Evicted
            | ChannelEnd::PeerClosed
            | ChannelEnd::Local => {}
        }
        sends
    }

    fn apply_gate_actions(
        &mut self,
        chan: ChannelId,
        actions: Vec<GateAction<HeldRec>>,
        now_ms: u64,
    ) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        for a in actions {
            match a {
                GateAction::LimitOld {
                    chan: old,
                    last_sent_ctr,
                } => {
                    self.endpoint.set_resume_ceiling(&old, last_sent_ctr);
                }
                GateAction::Process(recs) => {
                    // Old-channel tail or held new-channel DATA now safe:
                    // dispatch in order.
                    let phone = self.chans.get(&chan).map(|c| c.phone);
                    if let Some(phone) = phone {
                        for r in recs {
                            // Flow-control held during drain: process now.
                            sends.extend(
                                self.dispatch_record(chan, phone, r.ctr, r.mtype, &r.content),
                            );
                        }
                    }
                }
                GateAction::Discard(_) => {}
                GateAction::SendInputLost(handles) => {
                    let list: Vec<u32> = handles.into_iter().collect();
                    if let Ok(frames) = self
                        .endpoint
                        .send_ctrl(chan, &Ctrl::InputLost { handles: list })
                    {
                        sends.extend(frames);
                    }
                }
                GateAction::InputLostCleared => {}
                GateAction::WindDownOld(old) => {
                    if let Ok(frames) = self.endpoint.send_ctrl(
                        old,
                        &Ctrl::Bye {
                            reason: "rekeyed".to_string(),
                        },
                    ) {
                        sends.extend(frames);
                    }
                    self.endpoint.begin_wind_down(&old, now_ms);
                }
            }
        }
        // Drain endpoint sends produced by send_ctrl above are already
        // collected; any additional endpoint events (none for send_ctrl)
        // need no handling.
        sends
    }

    fn drain_endpoint(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }

    // -- revocation ----------------------------------------------------
    /// §6.4 desktop revocation (Settings → Mobile, or a server-reported
    /// revocation). Removes the pin + tombstone first, then closes and
    /// zeroises every channel with the phone, fails pending requests,
    /// releases handles/subscriptions, discards unwritten input and stops
    /// stream writers. The revocation holds in memory even if the write
    /// fails. The caller re-seals the catalog without the phone (E3c) and
    /// only then calls `DELETE /v1/companion/devices/{id}`.
    pub fn revoke_phone(&mut self, phone: &Id) -> Vec<Vec<u8>> {
        self.revoke_phone_checked(phone).1
    }

    /// A revocation the server reported (accepted: it can only remove
    /// access, §6.4). Same effects as a local revoke; the caller still
    /// re-seals the catalog.
    pub fn revoke_reported(&mut self, phone_hex: &str) -> Result<Vec<Vec<u8>>, &'static str> {
        let id = Id::parse(phone_hex).map_err(|_| "invalid phone")?;
        Ok(self.revoke_phone(&id))
    }

    // -- dispatch ------------------------------------------------------
    fn dispatch_record(
        &mut self,
        chan: ChannelId,
        phone: Id,
        _ctr: u64,
        mtype: MsgType,
        content: &[u8],
    ) -> Vec<Vec<u8>> {
        match mtype {
            MsgType::Json => self.dispatch_json(chan, phone, content),
            MsgType::Term => {
                // The phone never sends TERM (desktop → phone output only).
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("unexpected TERM"));
                self.handle_outputs(Vec::new(), 0)
            }
            MsgType::Ctrl => self.dispatch_ctrl(chan, phone, content),
        }
    }

    fn dispatch_ctrl(&mut self, chan: ChannelId, phone: Id, content: &[u8]) -> Vec<Vec<u8>> {
        // Part framing first (decode returns None for part commands).
        match Ctrl::decode(content) {
            Ok(None) => self.dispatch_part_ctrl(chan, phone, content),
            Ok(Some(Ctrl::InputLostAck)) => {
                // Should have gone through the gate; a stray ack outside a
                // pending loss is ignored (gate discards it).
                Vec::new()
            }
            Ok(Some(Ctrl::Bye { .. })) => Vec::new(),
            Ok(Some(_)) => {
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("unexpected CTRL"));
                Vec::new()
            }
            Err(_) => {
                // Part abort / malformed part framing.
                if content.starts_with(b"part-abort ") {
                    self.chans.get_mut(&chan).map(|c| c.parts.clear());
                    return Vec::new();
                }
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("bad CTRL"));
                Vec::new()
            }
        }
    }

    fn dispatch_part_ctrl(&mut self, chan: ChannelId, _phone: Id, content: &[u8]) -> Vec<Vec<u8>> {
        if content.starts_with(b"part-begin ") {
            match part::decode_begin(content) {
                Ok(begin) => {
                    if self
                        .chans
                        .get(&chan)
                        .is_some_and(|c| c.parts.len() >= super::E2EE_MAX_PARTS_PER_CHANNEL)
                    {
                        let _ = self
                            .endpoint
                            .protocol_error(chan, ProtocolFault::Host("too many parts"));
                        return Vec::new();
                    }
                    // Caps enforced at decode (total ≤ purpose cap).
                    let id = begin.part_id.clone();
                    if let Some(ctx) = self.chans.get_mut(&chan) {
                        ctx.parts.insert(id, PartSession::open(begin));
                    }
                    Vec::new()
                }
                Err(_) => {
                    let _ = self
                        .endpoint
                        .protocol_error(chan, ProtocolFault::Host("bad part-begin"));
                    Vec::new()
                }
            }
        } else if content.starts_with(b"part-end ") {
            match part::decode_end(content) {
                Ok(pid) => {
                    let session = self.chans.get_mut(&chan).and_then(|c| c.parts.remove(&pid));
                    match session {
                        None => {
                            let _ = self
                                .endpoint
                                .protocol_error(chan, ProtocolFault::Host("unknown part"));
                            Vec::new()
                        }
                        Some(s) => match s.end(&pid) {
                            Ok(payload) => {
                                // Atomic apply: a part carrying a JSON
                                // request is dispatched now.
                                self.dispatch_json(chan, _phone, &payload)
                            }
                            Err(_) => {
                                let _ = self
                                    .endpoint
                                    .protocol_error(chan, ProtocolFault::Host("part failed"));
                                Vec::new()
                            }
                        },
                    }
                }
                Err(_) => {
                    let _ = self
                        .endpoint
                        .protocol_error(chan, ProtocolFault::Host("bad part-end"));
                    Vec::new()
                }
            }
        } else if content.starts_with(b"part-abort ") {
            // `{part_id}` abort: drop the session, no reply.
            if let Ok(v) = serde_json::from_slice::<Value>(&content[b"part-abort ".len()..]) {
                if let Some(pid) = v.get("part_id").and_then(|x| x.as_str()) {
                    if let Some(ctx) = self.chans.get_mut(&chan) {
                        ctx.parts.remove(pid);
                    }
                    return Vec::new();
                }
            }
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("bad part-abort"));
            Vec::new()
        } else {
            // `part` chunks arrive as JSON, not CTRL. Anything else here
            // is a protocol error.
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("bad part CTRL"));
            Vec::new()
        }
    }

    fn dispatch_json(&mut self, chan: ChannelId, phone: Id, content: &[u8]) -> Vec<Vec<u8>> {
        // Part chunks (phone → desktop large payloads) arrive as JSON
        // `{part_id,index,bytes}` without a `type`.
        if let Ok(v) = serde_json::from_slice::<Value>(content) {
            if v.get("type").is_none() && v.get("part_id").is_some() {
                return self.dispatch_part_chunk(chan, phone, content);
            }
        }
        let req: Value = match serde_json::from_slice(content) {
            Ok(v) => v,
            Err(_) => {
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("bad JSON"));
                return Vec::new();
            }
        };
        let kind = req.get("type").and_then(|x| x.as_str()).unwrap_or("");
        match kind {
            "rpc-request" => self.dispatch_request(chan, phone, &req),
            "rpc-subscribe" => self.dispatch_subscribe(chan, phone, &req),
            "rpc-unsubscribe" => self.dispatch_unsubscribe(chan, phone, &req),
            _ => {
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("bad envelope"));
                Vec::new()
            }
        }
    }

    fn dispatch_part_chunk(&mut self, chan: ChannelId, _phone: Id, content: &[u8]) -> Vec<Vec<u8>> {
        match part::decode_chunk(content) {
            Ok(chunk) => {
                let pid = chunk.part_id.clone();
                let ctx = match self.chans.get_mut(&chan) {
                    Some(c) => c,
                    None => return Vec::new(),
                };
                let Some(sess) = ctx.parts.get_mut(&pid) else {
                    let _ = self
                        .endpoint
                        .protocol_error(chan, ProtocolFault::Host("unknown part"));
                    return Vec::new();
                };
                if sess.feed(chunk).is_err() {
                    ctx.parts.remove(&pid);
                    let _ = self
                        .endpoint
                        .protocol_error(chan, ProtocolFault::Host("bad part chunk"));
                    return Vec::new();
                }
                Vec::new()
            }
            Err(_) => {
                let _ = self
                    .endpoint
                    .protocol_error(chan, ProtocolFault::Host("bad part chunk"));
                Vec::new()
            }
        }
    }

    pub(super) fn reply_id(req: &Value) -> Value {
        req.get("id").cloned().unwrap_or(Value::Null)
    }

    pub(super) fn send_reply(
        &mut self,
        chan: ChannelId,
        id: Value,
        result: Result<Value, Failure>,
    ) -> Vec<Vec<u8>> {
        self.send_reply_for(chan, id, "", result)
    }

    /// One `rpc-reply`. Errors keep today's payload shape
    /// ([`error_payload`]) so the phone's readers are unchanged.
    pub(super) fn send_reply_for(
        &mut self,
        chan: ChannelId,
        id: Value,
        method: &str,
        result: Result<Value, Failure>,
    ) -> Vec<Vec<u8>> {
        let body = match result {
            Ok(v) => json!({"type":"rpc-reply","v":1,"id":id,"ok":true,"result":v}),
            Err(e) => {
                json!({"type":"rpc-reply","v":1,"id":id,"ok":false,"error":error_payload(method, e)})
            }
        };
        let bytes = serde_json::to_vec(&body).unwrap_or_default();
        // Large replies go via the bounded part protocol (purpose=reply,
        // 1 MiB cap); anything over it is refused cleanly, never silently
        // truncated.
        if bytes.len() > 1024 * 1024 {
            // Try parts; over-cap is an unavailable error, not a stall.
            return self.send_large_reply(chan, id, &bytes);
        }
        match self.endpoint.send(chan, MsgType::Json, &bytes) {
            Ok(frames) => frames,
            Err(_) => Vec::new(),
        }
    }

    fn send_large_reply(&mut self, chan: ChannelId, id: Value, bytes: &[u8]) -> Vec<Vec<u8>> {
        use sha2::{Digest, Sha256};
        if bytes.len() > part::REPLY_CAP {
            // 1 MiB + 1 is paginated or refused cleanly: callers paginate
            // via `limit`; anything still over the cap is unavailable.
            let err = json!({"type":"rpc-reply","v":1,"id":id,"ok":false,"error":error_payload("", Failure::Unavailable)});
            let b = serde_json::to_vec(&err).unwrap_or_default();
            return self
                .endpoint
                .send(chan, MsgType::Json, &b)
                .unwrap_or_default();
        }
        let sum = Sha256::digest(bytes);
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&sum);
        let part_id = format!("reply-{}", self.wall() % 1_000_000);
        let chunks: Vec<&[u8]> = bytes.chunks(512 * 1024).collect();
        let begin = PartBegin {
            part_id: part_id.clone(),
            purpose: PartPurpose::Reply,
            request_id: match &id {
                Value::String(s) => Some(part::RequestId::Str(s.clone())),
                Value::Number(n) => n.as_u64().map(part::RequestId::Num),
                _ => None,
            },
            stream_handle: None,
            total_bytes: bytes.len() as u64,
            part_count: chunks.len() as u32,
            sha256: hash,
        };
        let Ok(begin_bytes) = part::encode_begin(&begin) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(frames) = self.endpoint.send(chan, MsgType::Ctrl, &begin_bytes) {
            out.extend(frames);
        }
        for (i, c) in chunks.iter().enumerate() {
            if let Ok(body) = part::encode_chunk(&part_id, i as u32, c) {
                if let Ok(frames) = self.endpoint.send(chan, MsgType::Json, &body) {
                    out.extend(frames);
                }
            }
        }
        if let Ok(end) = part::encode_end(&part_id) {
            if let Ok(frames) = self.endpoint.send(chan, MsgType::Ctrl, &end) {
                out.extend(frames);
            }
        }
        out
    }
}
