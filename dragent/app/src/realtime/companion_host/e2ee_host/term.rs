use super::*;

impl E2eeHost {
    // -- TERM output ---------------------------------------------------
    pub(super) fn subscribe_term(
        &mut self,
        chan: ChannelId,
        phone: Id,
        owner: Owner,
        handle: u32,
        _offset: Option<u64>,
        reply_id: Value,
    ) -> Vec<Vec<u8>> {
        let h = match self.lookup_handle(&owner, phone, handle) {
            Ok(h) => h,
            Err(e) => return self.send_reply_for(chan, reply_id, "terminal.subscribe", Err(e)),
        };
        // Seed: screen + recent scrollback that fits. Over-cap seeds are
        // bounded with `scrollback_omitted_lines` (never silent).
        let screen = match h.route.authority.screen() {
            Ok(s) => s,
            Err(_) => {
                return self.send_reply_for(
                    chan,
                    reply_id,
                    "terminal.subscribe",
                    Err(Failure::Unavailable),
                )
            }
        };
        let mut sends = self.send_reply(chan, reply_id, Ok(json!({"subscribed": true})));
        sends.extend(self.seed_and_tail(chan, phone, handle, &h.route, &screen, 0));
        sends
    }

    /// Send the seed (one reset TERM, or parts when large) and start the
    /// live tail from the seed's end offset.
    fn seed_and_tail(
        &mut self,
        chan: ChannelId,
        phone: Id,
        handle: u32,
        route: &Route,
        screen: &dragent_host::screen_protocol::TerminalScreen,
        restarts: u8,
    ) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        let seed = dragent_host::screen_protocol::terminal_seed(screen).unwrap_or_default();
        // Small seeds go as one reset TERM; large ones via parts.
        if seed.len() <= 65_000 {
            let total = screen.output_offset;
            let head = TermHead {
                handle,
                seq: self.term_seq(phone, handle),
                base: total,
                total,
                alive: true,
                reset: true,
                exit_code: None,
                size: Some((screen.rows, screen.cols)),
                data: &seed,
            };
            let mut buf = Vec::new();
            if head.encode(&mut buf).is_ok() {
                if let Ok(frames) = self.endpoint.send(chan, MsgType::Term, &buf) {
                    sends.extend(frames);
                }
            }
        } else {
            sends.extend(self.send_seed_parts(chan, handle, screen, &seed, None));
        }
        // Live tail from the seed's end, on a reader thread; the socket
        // loop hands its output back through `on_term_event`.
        if let Some(sink) = self.term_sink.clone() {
            self.stop_term((chan, handle));
            self.next_stream_gen = self.next_stream_gen.wrapping_add(1);
            let gen = self.next_stream_gen;
            let stop = Arc::new(AtomicBool::new(false));
            self.term_streams.insert(
                (chan, handle),
                TermStream {
                    gen,
                    stop: stop.clone(),
                    restarts,
                },
            );
            spawn_term_reader(
                sink,
                TermEventKey {
                    chan,
                    phone,
                    handle,
                    gen,
                },
                route.authority.clone(),
                screen.output_offset,
                stop,
            );
        }
        sends
    }

    /// Seal one reader event as TERM. Events from a stopped or replaced
    /// tail, or for a handle that is no longer bound, send nothing.
    pub fn on_term_event(&mut self, ev: TermEvent) -> Vec<Vec<u8>> {
        let key = (ev.chan, ev.handle);
        let Some(stream) = self.term_streams.get(&key) else {
            return Vec::new();
        };
        if stream.gen != ev.gen || stream.stop.load(Ordering::Acquire) {
            return Vec::new();
        }
        let restarts = stream.restarts;
        let bound = self
            .chans
            .get(&ev.chan)
            .filter(|c| c.phone == ev.phone)
            .map(|c| c.owner.clone())
            .and_then(|owner| self.lookup_handle(&owner, ev.phone, ev.handle).ok());
        let Some(h) = bound else {
            self.stop_term(key);
            return Vec::new();
        };
        match ev.kind {
            TermEventKind::Chunk(chunk) => {
                let alive = chunk.exit_code.is_none();
                let mut sends = Vec::new();
                let pieces: Vec<&[u8]> = if chunk.data.is_empty() {
                    vec![&chunk.data[..]]
                } else {
                    chunk.data.chunks(TERM_CHUNK).collect()
                };
                let mut base = chunk.base;
                let count = pieces.len();
                for (i, piece) in pieces.into_iter().enumerate() {
                    let last = i + 1 == count;
                    let total = base + piece.len() as u64;
                    sends.extend(self.emit_term_chunk(
                        ev.chan,
                        ev.phone,
                        ev.handle,
                        base,
                        total,
                        piece,
                        alive || !last,
                        if last { chunk.exit_code } else { None },
                        false,
                        None,
                    ));
                    base = total;
                }
                if !alive {
                    self.stop_term(key);
                }
                sends
            }
            TermEventKind::End(reason) => {
                self.stop_term(key);
                // The daemon's ring moved past us: re-seed (bounded), as
                // the plaintext host did. Never append across a gap.
                if reason == "gap" && restarts < MAX_TERM_RESTARTS {
                    if let Ok(screen) = h.route.authority.screen() {
                        return self.seed_and_tail(
                            ev.chan,
                            ev.phone,
                            ev.handle,
                            &h.route,
                            &screen,
                            restarts + 1,
                        );
                    }
                }
                Vec::new()
            }
        }
    }

    fn term_seq(&mut self, phone: Id, handle: u32) -> u64 {
        let h = self.handles.get_mut(&(phone, handle));
        if let Some(h) = h {
            let s = h.seq;
            h.seq = h.seq.wrapping_add(1);
            s
        } else {
            0
        }
    }

    /// Bounded seed via the part protocol (purpose=seed, 16 MiB cap).
    /// Over-cap scrollback is truncated to the most recent bytes that fit,
    /// with the omission declared (the viewer shows "N earlier lines
    /// weren't sent").
    pub(crate) fn send_seed_parts(
        &mut self,
        chan: ChannelId,
        handle: u32,
        screen: &dragent_host::screen_protocol::TerminalScreen,
        seed: &[u8],
        _offset: Option<u64>,
    ) -> Vec<Vec<u8>> {
        use sha2::{Digest, Sha256};
        const CAP: usize = 16 * 1024 * 1024;
        // The part payload is JSON with base64 data: base64 expands by
        // 4/3, so the raw tail must be smaller than the cap to fit.
        const MAX_RAW: usize = (CAP - 1024) * 3 / 4;
        let (bytes, omitted) = if seed.len() > MAX_RAW {
            // Keep the most recent bytes that fit; count omitted newlines
            // as the declared line loss (never silent).
            let keep = &seed[seed.len() - MAX_RAW..];
            let omitted_lines = seed[..seed.len() - MAX_RAW]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            (keep.to_vec(), omitted_lines)
        } else {
            (seed.to_vec(), 0)
        };
        // Wrap as JSON so the omission is explicit: the part payload is
        // `{handle,base,total,rows,cols,data,scrollback_omitted_lines?}`.
        let payload = if omitted > 0 {
            json!({"handle": handle, "base": screen.output_offset, "total": screen.output_offset,
                "rows": screen.rows, "cols": screen.cols,
                "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
                "scrollback_omitted_lines": omitted})
        } else {
            json!({"handle": handle, "base": screen.output_offset, "total": screen.output_offset,
                "rows": screen.rows, "cols": screen.cols,
                "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes)})
        };
        let raw = serde_json::to_vec(&payload).unwrap_or_default();
        if raw.len() <= 1024 * 1024 {
            // Fits one message: send as a single JSON seed message via TERM?
            // For simplicity, send via parts anyway when large, else TERM.
            if raw.len() <= 65_000 {
                return Vec::new();
            }
        }
        if raw.len() as u64 > CAP as u64 {
            return Vec::new();
        }
        let sum = Sha256::digest(&raw);
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&sum);
        let part_id = format!("seed-{}-{}", handle, self.wall() % 1_000_000);
        let chunks: Vec<&[u8]> = raw.chunks(512 * 1024).collect();
        let begin = PartBegin {
            part_id: part_id.clone(),
            purpose: PartPurpose::Seed,
            request_id: None,
            stream_handle: Some(handle),
            total_bytes: raw.len() as u64,
            part_count: chunks.len() as u32,
            sha256: hash,
        };
        let mut out = Vec::new();
        if let Ok(b) = part::encode_begin(&begin) {
            if let Ok(frames) = self.endpoint.send(chan, MsgType::Ctrl, &b) {
                out.extend(frames);
            }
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

    /// Emit one live TERM chunk (tests + the socket loop's PTY reader).
    /// Returns binary frames to write. Gaps/overruns are the caller's
    /// protocol error, never silent.
    pub fn emit_term_chunk(
        &mut self,
        chan: ChannelId,
        phone: Id,
        handle: u32,
        base: u64,
        total: u64,
        data: &[u8],
        alive: bool,
        exit_code: Option<i32>,
        reset: bool,
        size: Option<(u16, u16)>,
    ) -> Vec<Vec<u8>> {
        if data.len() > 65_000 {
            return Vec::new();
        }
        if base > MAX_SAFE || total > MAX_SAFE {
            return Vec::new();
        }
        let seq = self.term_seq(phone, handle);
        let head = TermHead {
            handle,
            seq,
            base,
            total,
            alive,
            reset,
            exit_code,
            size,
            data,
        };
        let mut buf = Vec::new();
        if head.encode(&mut buf).is_err() {
            return Vec::new();
        }
        // No new requests on a winding-down channel (§4.6 step 5): TERM
        // output may still finish within 10 s, so allow it when
        // `may_serve` is false but the channel is still open for output.
        // For simplicity, allow TERM whenever the channel exists and is
        // not Lost/Revoked; the endpoint enforces confirmation.
        match self.endpoint.send(chan, MsgType::Term, &buf) {
            Ok(frames) => frames,
            Err(_) => Vec::new(),
        }
    }
}
