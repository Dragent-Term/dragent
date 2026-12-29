use super::*;

impl E2eeHost {
    pub(super) fn dispatch_request(
        &mut self,
        chan: ChannelId,
        phone: Id,
        req: &Value,
    ) -> Vec<Vec<u8>> {
        let id = Self::reply_id(req);
        let method = req.get("method").and_then(|x| x.as_str()).unwrap_or("");
        if req.get("v").and_then(|x| x.as_u64()) != Some(1) {
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("bad envelope"));
            return Vec::new();
        }
        if method.is_empty()
            || method.len() > 128
            || !method
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        {
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("bad method"));
            return Vec::new();
        }
        let params = req.get("params").cloned().unwrap_or(json!({}));
        if !params.is_object() {
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("bad params"));
            return Vec::new();
        }
        // Owner + lease checks before any PTY/disk/network I/O.
        let (owner, phone_ok) = match self.chans.get(&chan) {
            Some(ctx) => (
                ctx.owner.clone(),
                ctx.phone == phone && self.core.is_current(&ctx.owner),
            ),
            None => return Vec::new(),
        };
        if !phone_ok {
            return self.send_reply(chan, id, Err(Failure::Gone));
        }
        if !self.endpoint.may_serve(&chan) {
            return self.send_reply(chan, id, Err(Failure::Unavailable));
        }
        // Git can take a while on a large checkout: it runs on its own
        // thread so terminals and other requests keep flowing.
        // A browser action waits for the window (and maybe a page load).
        if method == "browser.act" {
            return match self.browser_job(&owner, phone, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // A message for an agent's terminal (a review from the phone):
        // pasted whole, then Enter after a pause, off this thread.
        // A CLI agent's conversation, read from its own transcript.
        if method == "agent.transcript" {
            return match self.transcript_job(&owner, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // A chat's model menu, from the window that shows the tab.
        if method == "chat.models" || method == "chat.set_model" {
            return match self.chat_model_job(&owner, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        if method == "agent.answer" {
            return match self.answer_job(&owner, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        if method == "tabs.send" {
            return match self.send_job(&owner, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // The organisation's Tasks, through this desktop's sign-in.
        if super::super::companion_tasks::METHODS.contains(&method) {
            return match super::super::companion_tasks::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // Connected trackers' items, through this desktop's connections.
        if super::super::companion_trackers::METHODS.contains(&method) {
            return match super::super::companion_trackers::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // The desktop's agent accounts (Claude Code, Codex).
        if super::super::companion_accounts::METHODS.contains(&method) {
            return match super::super::companion_accounts::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // Files a phone attaches to a chat, in pieces.
        if super::super::companion_uploads::METHODS.contains(&method) {
            return match super::super::companion_uploads::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // What the agents on this desktop used, and their accounts' limits.
        // Earlier conversations: list, continue, delete.
        if super::super::companion_history::METHODS.contains(&method) {
            return match super::super::companion_history::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        if super::super::companion_usage::METHODS.contains(&method) {
            return match super::super::companion_usage::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // Work started from the phone, through a window's prompt.
        if super::super::companion_starts::METHODS.contains(&method) {
            return match super::super::companion_starts::job(&owner.account, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        // Changes to a team: message the lead, stop, configure.
        if super::super::companion_coordination::WRITE_METHODS.contains(&method) {
            return match super::super::companion_coordination::write_job(
                &owner.account,
                method,
                &params,
            ) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        if method.starts_with("git.") && super::GIT_METHODS.contains(&method) {
            return match self.git_job(&owner, method, &params) {
                Ok(work) => self.start_job(chan, id, method, work),
                Err(failure) => self.send_reply(chan, id, Err(failure)),
            };
        }
        let result = self.execute_e2ee(&owner, phone, chan, method, params);
        let method = method.to_string();
        self.send_reply_for(chan, id, &method, result)
    }

    /// `agent.transcript {tab_id}`: the conversation of the CLI agent in a
    /// published terminal tab (Claude Code, Codex), from the transcript
    /// the agent writes. `supported: false` for agents without one; the
    /// phone keeps the terminal for those.
    fn transcript_job(
        &self,
        owner: &Owner,
        params: &Value,
    ) -> Result<Box<dyn FnOnce() -> Result<Value, Failure> + Send>, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| k != "tab_id") {
            return Err(Failure::Invalid);
        }
        let tab_id = o
            .get("tab_id")
            .and_then(|x| x.as_u64())
            .filter(|t| *t <= MAX_SAFE)
            .ok_or(Failure::Invalid)?;
        let route = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .route(owner, tab_id);
        let route = route.ok_or_else(|| self.core.wake_or(owner, tab_id, Failure::Unavailable))?;
        let terminal = route.terminal_session_id.clone();
        Ok(Box::new(move || {
            use dragent_host::{agent_sessions, agent_transcript};
            let unsupported = || Ok(json!({"supported": false, "provider": null, "rows": []}));
            let Some(pane) = agent_sessions::pane_for_terminal(&terminal) else {
                return unsupported();
            };
            let Some(record) = agent_sessions::load(pane) else {
                return unsupported();
            };
            if !agent_transcript::supported(&record.provider) {
                return unsupported();
            }
            let rows = match agent_transcript::locate(&record) {
                Some(path) => {
                    agent_transcript::read(&path, &record).map_err(|_| Failure::Unavailable)?
                }
                // Not written yet (nothing asked so far).
                None => Vec::new(),
            };
            Ok(json!({"supported": true, "provider": record.provider, "rows": rows}))
        }))
    }

    /// `tabs.send {tab_id, text}`: type a message into a published
    /// terminal tab and submit it. Pasted as one block (bracketed when the
    /// program asks for that, so a multi-line message isn't sent line by
    /// line), then Enter on its own after a pause, as the phone's own
    /// composer does.
    /// `chat.models {tab_id}` / `chat.set_model {tab_id, id, effort?}`:
    /// the tab's model menu as the desktop shows it, and a pick from it.
    /// Answered by the tab's own view; the phone gets the menu after.
    fn chat_model_job(
        &self,
        owner: &Owner,
        method: &str,
        params: &Value,
    ) -> Result<Box<dyn FnOnce() -> Result<Value, Failure> + Send>, Failure> {
        use super::super::phone_agent::{self, Command, Reply};
        let o = params.as_object().ok_or(Failure::Invalid)?;
        let allowed: &[&str] = if method == "chat.models" {
            &["tab_id"]
        } else {
            &["tab_id", "id", "effort"]
        };
        if o.keys().any(|k| !allowed.contains(&k.as_str())) {
            return Err(Failure::Invalid);
        }
        let tab_id = o
            .get("tab_id")
            .and_then(|x| x.as_u64())
            .filter(|t| *t <= MAX_SAFE)
            .ok_or(Failure::Invalid)?;
        let pick = if method == "chat.set_model" {
            let id = o
                .get("id")
                .and_then(|x| x.as_str())
                .filter(|id| !id.is_empty() && id.len() <= 200)
                .ok_or(Failure::Invalid)?;
            let effort = match o.get("effort") {
                None | Some(Value::Null) => None,
                Some(Value::String(level))
                    if ["low", "medium", "high"].contains(&level.as_str()) =>
                {
                    Some(level.clone())
                }
                _ => return Err(Failure::Invalid),
            };
            Some((id.to_string(), effort))
        } else {
            None
        };
        // Dragent's own agent tabs are noted with their pane; an agent
        // CLI's pane is found from its terminal (off this thread).
        let (agent, route) = {
            let registry = self.core.registry.lock().unwrap_or_else(|e| e.into_inner());
            (registry.agent(owner, tab_id), registry.route(owner, tab_id))
        };
        if agent.is_none() && route.is_none() {
            return Err(Failure::Unavailable);
        }
        Ok(Box::new(move || {
            let pane = agent
                .or_else(|| {
                    route.and_then(|r| {
                        dragent_host::agent_sessions::pane_for_terminal(&r.terminal_session_id)
                    })
                })
                .ok_or(Failure::Unavailable)?;
            let (reply, answer) = Reply::new();
            let command = match pick {
                Some((id, effort)) => Command::SetModel { id, effort, reply },
                None => Command::Models(reply),
            };
            if !phone_agent::send(pane, command) {
                return Err(Failure::Unavailable);
            }
            answer
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| Failure::Unavailable)
        }))
    }

    fn send_job(
        &self,
        owner: &Owner,
        params: &Value,
    ) -> Result<Box<dyn FnOnce() -> Result<Value, Failure> + Send>, Failure> {
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| k != "tab_id" && k != "text") {
            return Err(Failure::Invalid);
        }
        let tab_id = o
            .get("tab_id")
            .and_then(|x| x.as_u64())
            .filter(|t| *t <= MAX_SAFE)
            .ok_or(Failure::Invalid)?;
        let text = o
            .get("text")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        if text.trim().is_empty()
            || text.len() > super::SEND_TEXT_MAX
            || text.contains('\0')
            || text.contains('\x1b')
        {
            return Err(Failure::Invalid);
        }
        let route = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .route(owner, tab_id);
        let route = route.ok_or_else(|| self.core.wake_or(owner, tab_id, Failure::Unavailable))?;
        let text = text.replace("\r\n", "\n");
        Ok(Box::new(move || {
            let bracketed = route
                .authority
                .screen()
                .map(|screen| screen.bracketed_paste)
                .unwrap_or(false);
            let body = if bracketed {
                format!("\x1b[200~{text}\x1b[201~")
            } else {
                text
            };
            route
                .authority
                .input(&body)
                .map_err(|_| Failure::Unavailable)?;
            std::thread::sleep(Duration::from_millis(super::SEND_SUBMIT_GAP_MS));
            route
                .authority
                .input("\r")
                .map_err(|_| Failure::Unavailable)?;
            Ok(json!({"sent": true}))
        }))
    }

    /// `agent.answer {pane, answer}`: answer an agent's permission prompt
    /// from the phone's notification. Only agents whose prompts take
    /// Enter for "yes, once" and Esc for "no", and only while that pane's
    /// latest event is still the permission request (so Esc can never
    /// stop an agent at work). `{answered, reason?}`.
    fn answer_job(
        &self,
        owner: &Owner,
        params: &Value,
    ) -> Result<Box<dyn FnOnce() -> Result<Value, Failure> + Send>, Failure> {
        const ANSWERABLE: &[&str] = &["claude", "codex", "gemini", "qwen"];
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| k != "pane" && k != "answer") {
            return Err(Failure::Invalid);
        }
        let pane: uuid::Uuid = o
            .get("pane")
            .and_then(|x| x.as_str())
            .and_then(|x| x.parse().ok())
            .ok_or(Failure::Invalid)?;
        let keys = match o.get("answer").and_then(|x| x.as_str()) {
            Some("allow") => "\r",
            Some("deny") => "\x1b",
            _ => return Err(Failure::Invalid),
        };
        let refused = |reason: &str| Ok(json!({"answered": false, "reason": reason}));
        let Some(record) = dragent_host::agent_sessions::load(pane) else {
            return Ok(Box::new(move || {
                refused("That agent's terminal isn't on the desktop any more.")
            }));
        };
        if !ANSWERABLE.contains(&record.provider.as_str()) {
            return Ok(Box::new(move || {
                refused("Answer this agent in its terminal.")
            }));
        }
        let route = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .route_for_terminal(owner, &record.terminal_id);
        let Some(route) = route else {
            return Ok(Box::new(move || {
                refused("Open the desktop to answer: that terminal isn't shared with this phone right now.")
            }));
        };
        Ok(Box::new(move || {
            let waiting = dragent_host::agent_sessions::load_activity(pane)
                .is_some_and(|activity| activity.event == "PermissionRequest");
            if !waiting {
                return refused(&crate::i18n::translate(
                        crate::terminal::ids::CHAT_NOT_WAITING,
                        "It isn't waiting for an answer any more.",
                    ));
            }
            route
                .authority
                .input(keys)
                .map_err(|_| Failure::Unavailable)?;
            Ok(json!({"answered": true}))
        }))
    }

    /// Check a git request (shape, then that the folder is one this
    /// phone may read) and return the work to run off this thread.
    fn git_job(
        &self,
        owner: &Owner,
        method: &str,
        params: &Value,
    ) -> Result<Box<dyn FnOnce() -> Result<Value, Failure> + Send>, Failure> {
        use super::super::phone_git;
        let o = params.as_object().ok_or(Failure::Invalid)?;
        let allowed: &[&str] = match method {
            "git.diff" => &["path", "file", "side"],
            "git.stage" | "git.unstage" => &["path", "files"],
            "git.discard" => &["path", "files", "untracked"],
            "git.commit" => &["path", "message"],
            "git.log" => &["path", "limit"],
            "git.switch" => &["path", "branch"],
            "git.pr_create" => &["path", "title", "body", "draft"],
            _ => &["path"],
        };
        if o.keys().any(|k| !allowed.contains(&k.as_str())) {
            return Err(Failure::Invalid);
        }
        let path = o
            .get("path")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        let root = crate::remote_fs::e2ee::check_absolute(path).map_err(|_| Failure::Invalid)?;
        self.check_allowed(owner, &root)?;
        let failure = |error: &'static str| {
            if error == "unavailable" {
                Failure::Unavailable
            } else {
                Failure::Invalid
            }
        };
        let text = |key: &str| o.get(key).and_then(|x| x.as_str()).map(str::to_string);
        let files = || -> Result<Vec<String>, Failure> {
            let list = o
                .get("files")
                .and_then(|x| x.as_array())
                .ok_or(Failure::Invalid)?;
            let names: Option<Vec<String>> = list
                .iter()
                .map(|f| f.as_str().map(str::to_string))
                .collect();
            phone_git::check_files(&names.ok_or(Failure::Invalid)?).map_err(|_| Failure::Invalid)
        };
        match method {
            "git.status" => return Ok(Box::new(move || phone_git::status(&root).map_err(failure))),
            "git.stage" => {
                let files = files()?;
                return Ok(Box::new(move || {
                    phone_git::stage(&root, &files).map_err(failure)
                }));
            }
            "git.unstage" => {
                let files = files()?;
                return Ok(Box::new(move || {
                    phone_git::unstage(&root, &files).map_err(failure)
                }));
            }
            "git.discard" => {
                let files = files()?;
                let untracked = o
                    .get("untracked")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                return Ok(Box::new(move || {
                    phone_git::discard(&root, &files, untracked).map_err(failure)
                }));
            }
            "git.commit" => {
                let message = text("message").ok_or(Failure::Invalid)?;
                return Ok(Box::new(move || {
                    phone_git::commit(&root, &message).map_err(failure)
                }));
            }
            "git.push" => return Ok(Box::new(move || phone_git::push(&root).map_err(failure))),
            "git.pr_status" => {
                return Ok(Box::new(move || {
                    phone_git::pr_status(&root).map_err(failure)
                }))
            }
            "git.log" => {
                let limit = o.get("limit").and_then(|x| x.as_u64()).unwrap_or(50) as usize;
                return Ok(Box::new(move || {
                    phone_git::log(&root, limit).map_err(failure)
                }));
            }
            "git.branches" => {
                return Ok(Box::new(move || {
                    phone_git::branches(&root).map_err(failure)
                }))
            }
            "git.switch" => {
                let branch = text("branch").ok_or(Failure::Invalid)?;
                phone_git::check_branch(&branch).map_err(|_| Failure::Invalid)?;
                return Ok(Box::new(move || {
                    phone_git::switch(&root, &branch).map_err(failure)
                }));
            }
            "git.pr_create" => {
                let title = text("title").ok_or(Failure::Invalid)?;
                let body = text("body").unwrap_or_default();
                let draft = o.get("draft").and_then(|x| x.as_bool()).unwrap_or(false);
                return Ok(Box::new(move || {
                    phone_git::create_pr(&root, &title, &body, draft).map_err(failure)
                }));
            }
            _ => {}
        }
        let file = o
            .get("file")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        let file = phone_git::check_relative(file)
            .map_err(|_| Failure::Invalid)?
            .to_string();
        let side = o
            .get("side")
            .and_then(|x| x.as_str())
            .and_then(phone_git::Side::parse)
            .ok_or(Failure::Invalid)?;
        Ok(Box::new(move || {
            phone_git::diff(&root, &file, side).map_err(failure)
        }))
    }

    /// `browser.act {tab_id, action, …}`: check the request, find the
    /// window that owns the browser tab, and return the work: do the
    /// action there, then answer with the page as it is now (address,
    /// position and a picture), all in one round trip.
    fn browser_job(
        &self,
        owner: &Owner,
        phone: Id,
        params: &Value,
    ) -> Result<Box<dyn FnOnce() -> Result<Value, Failure> + Send>, Failure> {
        use super::super::phone_browser::{self, Request};
        let o = params.as_object().ok_or(Failure::Invalid)?;
        if o.keys().any(|k| {
            ![
                "tab_id", "action", "claim", "mobile", "url", "x", "y", "by", "top", "text", "key",
            ]
            .contains(&k.as_str())
        }) {
            return Err(Failure::Invalid);
        }
        let tab = o
            .get("tab_id")
            .and_then(|x| x.as_u64())
            .filter(|t| *t <= MAX_SAFE)
            .ok_or(Failure::Invalid)?;
        let action = o
            .get("action")
            .and_then(|x| x.as_str())
            .ok_or(Failure::Invalid)?;
        let claim = match o.get("claim") {
            None => false,
            Some(v) => v.as_bool().ok_or(Failure::Invalid)?,
        };
        // `mobile: {width, height}`: the phone's page area in points.
        let viewport = match o.get("mobile") {
            None => None,
            Some(v) => Some(phone_browser::viewport(v).ok_or(Failure::Invalid)?),
        };
        let request = phone_browser::request(action, params).map_err(|()| Failure::Invalid)?;
        static PICTURES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let picture_path = std::env::temp_dir().join(format!(
            "dragent-phone-page-{}-{}.png",
            std::process::id(),
            PICTURES.fetch_add(1, Ordering::Relaxed)
        ));
        let (contributor, local) = self
            .core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .window_tab(owner, tab)
            .ok_or(Failure::Gone)?;
        let requests = self
            .core
            .browser(&contributor)
            .ok_or(Failure::Unavailable)?;
        let account = owner.account.clone();
        let phone_name = self
            .endpoint
            .desktop()
            .store()
            .phone(&phone)
            .map(|p| p.name)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Your phone".to_string());
        Ok(Box::new(move || {
            // One step in the window, on its UI thread.
            let mut first = true;
            // `cleanup` steps put the page back as it was (pinned elements
            // shown, scroll restored): they run even after the desktop
            // took the tab back, so nothing is left hidden or moved.
            let mut run_step = |step: phone_browser::Step,
                                cleanup: bool|
             -> Result<Result<String, String>, Failure> {
                let (reply, answered) = std::sync::mpsc::sync_channel(1);
                requests
                    .try_send(super::BrowserRequest {
                        account: account.clone(),
                        tab_id: local,
                        tool: step.tool.to_string(),
                        arguments: step.arguments,
                        phone_name: phone_name.clone(),
                        claim: !cleanup && claim && std::mem::take(&mut first),
                        cleanup,
                        viewport,
                        reply,
                    })
                    .map_err(|_| Failure::Unavailable)?;
                let result = answered
                    .recv_timeout(super::BROWSER_WAIT)
                    .map_err(|_| Failure::Unavailable)?;
                if result.as_ref().err().map(String::as_str) == Some(phone_browser::TAKEN_BACK) {
                    return Err(Failure::DesktopInControl);
                }
                Ok(result)
            };
            match request {
                Request::Release => {
                    let _ = run_step(
                        phone_browser::Step {
                            tool: "release",
                            arguments: json!({}),
                        },
                        false,
                    )?;
                    return Ok(json!({"done": true}));
                }
                Request::View => {}
                Request::Peek { top } => {
                    // Scroll there, take the picture, scroll back. The
                    // answer describes the peeked screen, not where the
                    // page is left.
                    let raw = match run_step(phone_browser::peek_script(top), false)? {
                        Ok(raw) => raw,
                        Err(message) => {
                            let message: String = message.chars().take(300).collect();
                            return Ok(json!({"page": false, "message": message}));
                        }
                    };
                    std::thread::sleep(std::time::Duration::from_millis(30));
                    let (_, picture) = phone_browser::look(&picture_path.to_string_lossy());
                    let shot = run_step(picture, false);
                    if let Some(was) = phone_browser::peek_was(&raw) {
                        let _ = run_step(phone_browser::restore_script(was), true);
                    }
                    let shot = shot?;
                    let png = std::fs::read(&picture_path);
                    let _ = std::fs::remove_file(&picture_path);
                    let mut view = phone_browser::info(&raw).ok_or(Failure::Unavailable)?;
                    view["peek"] = json!(true);
                    if let (Ok(_), Ok(png)) = (shot, png) {
                        if let Ok(picture) = phone_browser::picture(&png) {
                            view["image"] = picture["image"].clone();
                            view["image_width"] = picture["width"].clone();
                            view["image_height"] = picture["height"].clone();
                        }
                    }
                    return Ok(view);
                }
                Request::Act { step, settle } => {
                    // A refused action (no page to go back to) still
                    // shows the page as it is.
                    let _ = run_step(step, false)?;
                    std::thread::sleep(settle);
                }
            }
            let (info, picture) = phone_browser::look(&picture_path.to_string_lossy());
            let no_page = |message: String| {
                let message: String = message.chars().take(300).collect();
                Ok(json!({"page": false, "message": message}))
            };
            let looked = match run_step(info, false) {
                Ok(looked) => looked,
                // The page went away while it was asked (a click that
                // opened another page): it is loading, not broken.
                Err(Failure::Unavailable) => return no_page("The page is loading…".to_string()),
                Err(failure) => return Err(failure),
            };
            let (mut view, pinned) = match looked {
                Ok(raw) => (
                    phone_browser::info(&raw).ok_or(Failure::Unavailable)?,
                    phone_browser::pinned(&raw),
                ),
                // No page yet, or it failed to load: the phone shows why.
                Err(message) => return no_page(message),
            };
            let mut shot = run_step(picture.clone(), false)?;
            let mut png = std::fs::read(&picture_path);
            // Elements that stay put while the page scrolls (a sticky
            // header) are sent apart, cut from this picture, and the
            // page is then pictured again without them: the phone keeps
            // them in place over the page it scrolls.
            if !pinned.is_empty() {
                if let (Ok(_), Ok(whole)) = (&shot, &png) {
                    let width = view["width"].as_f64().unwrap_or(0.0);
                    view["overlays"] = json!(phone_browser::overlays(whole, &pinned, width));
                }
                let _ = run_step(phone_browser::hide_pinned_script(), false)?;
                std::thread::sleep(std::time::Duration::from_millis(30));
                let alone = run_step(picture, false);
                let _ = run_step(phone_browser::show_pinned_script(), true);
                shot = alone?;
                png = std::fs::read(&picture_path);
            }
            let _ = std::fs::remove_file(&picture_path);
            if let (Ok(_), Ok(png)) = (shot, png) {
                if let Ok(picture) = phone_browser::picture(&png) {
                    view["image"] = picture["image"].clone();
                    view["image_width"] = picture["width"].clone();
                    view["image_height"] = picture["height"].clone();
                }
            }
            Ok(view)
        }))
    }

    fn start_job(
        &mut self,
        chan: ChannelId,
        id: Value,
        method: &str,
        work: Box<dyn FnOnce() -> Result<Value, Failure> + Send>,
    ) -> Vec<Vec<u8>> {
        if self.jobs.len() >= MAX_JOBS {
            return self.send_reply(chan, id, Err(Failure::Unavailable));
        }
        let (done, result) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("companion-job".into())
            .spawn(move || {
                let _ = done.send(work());
            });
        if spawned.is_err() {
            return self.send_reply(chan, id, Err(Failure::Unavailable));
        }
        self.jobs.push(Job {
            chan,
            id,
            method: method.to_string(),
            started_ms: (self.now_wall)(),
            result,
        });
        Vec::new()
    }

    /// Answer the jobs that finished (or ran out of time).
    pub(super) fn poll_jobs(&mut self) -> Vec<Vec<u8>> {
        if self.jobs.is_empty() {
            return Vec::new();
        }
        let now = (self.now_wall)();
        let mut sends = Vec::new();
        let mut waiting = Vec::new();
        for job in std::mem::take(&mut self.jobs) {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty)
                    if now.saturating_sub(job.started_ms) < JOB_DEADLINE_MS =>
                {
                    waiting.push(job);
                    continue;
                }
                Err(_) => Err(Failure::Unavailable),
            };
            // The channel may have closed meanwhile: nothing to answer.
            if self.chans.contains_key(&job.chan) && self.endpoint.may_serve(&job.chan) {
                sends.extend(self.send_reply_for(job.chan, job.id, &job.method, result));
            }
        }
        self.jobs = waiting;
        sends
    }

    pub(super) fn dispatch_subscribe(
        &mut self,
        chan: ChannelId,
        phone: Id,
        req: &Value,
    ) -> Vec<Vec<u8>> {
        let id = Self::reply_id(req);
        if req.get("v").and_then(|x| x.as_u64()) != Some(1) {
            let _ = self
                .endpoint
                .protocol_error(chan, ProtocolFault::Host("bad envelope"));
            return Vec::new();
        }
        let stream = req.get("stream").and_then(|x| x.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(json!({}));
        let (owner, ok) = match self.chans.get(&chan) {
            Some(ctx) => (
                ctx.owner.clone(),
                ctx.phone == phone && self.core.is_current(&ctx.owner),
            ),
            None => return Vec::new(),
        };
        if !ok {
            return self.send_reply(chan, id, Err(Failure::Gone));
        }
        // `catalog` → seq 1 snapshot now, full replacements on change
        // (§2.1 F4: the live catalog travels inside the channel).
        if stream == "catalog" {
            if !params.as_object().is_some_and(|o| o.is_empty()) {
                return self.send_reply(chan, id, Err(Failure::Invalid));
            }
            return self.subscribe_catalog(chan, &owner, id);
        }
        // `agent.<tab>` → the built-in agent's conversation: everything
        // now, then only the rows that change.
        if let Some(tab_str) = stream.strip_prefix("agent.") {
            let Ok(tab) = tab_str.parse::<u64>() else {
                return self.send_reply(chan, id, Err(Failure::Invalid));
            };
            if tab > MAX_SAFE || !params.as_object().is_some_and(|o| o.is_empty()) {
                return self.send_reply(chan, id, Err(Failure::Invalid));
            }
            return self.subscribe_agent(chan, &owner, tab, id);
        }
        // `terminal.<u32>` → TERM stream (seed + live output).
        if let Some(handle_str) = stream.strip_prefix("terminal.") {
            let handle: u32 = match handle_str.parse() {
                Ok(h) => h,
                Err(_) => {
                    return self.send_reply_for(
                        chan,
                        id,
                        "terminal.subscribe",
                        Err(Failure::Invalid),
                    )
                }
            };
            let offset = params.get("offset").and_then(|x| x.as_u64());
            if let Some(o) = offset {
                if o > MAX_SAFE {
                    return self.send_reply_for(
                        chan,
                        id,
                        "terminal.subscribe",
                        Err(Failure::Invalid),
                    );
                }
            }
            return self.subscribe_term(chan, phone, owner, handle, offset, id);
        }
        self.send_reply(chan, id, Err(Failure::Invalid))
    }

    fn subscribe_catalog(&mut self, chan: ChannelId, owner: &Owner, id: Value) -> Vec<Vec<u8>> {
        let Some((payload, hash)) = self.catalog_snapshot(owner) else {
            return self.send_reply(chan, id, Err(Failure::Unavailable));
        };
        // Like the plaintext relay: success is the stream itself (no
        // reply); a re-subscribe restarts at seq 1 with a fresh snapshot.
        self.catalog_subs.insert(chan, CatalogSub { seq: 1, hash });
        self.send_stream(chan, "catalog", 1, payload)
    }

    pub(super) fn agent_pane(&self, owner: &Owner, tab: u64) -> Option<uuid::Uuid> {
        self.core
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .agent(owner, tab)
    }

    /// Like the catalog: success is the stream itself, starting at seq 1.
    /// A pane that hasn't projected its conversation yet (no phone was
    /// watching) starts with a "not ready" frame; the rows follow.
    fn subscribe_agent(
        &mut self,
        chan: ChannelId,
        owner: &Owner,
        tab: u64,
        id: Value,
    ) -> Vec<Vec<u8>> {
        use super::super::phone_agent;
        let Some(pane) = self.agent_pane(owner, tab) else {
            return self.send_reply(chan, id, Err(Failure::Unavailable));
        };
        phone_agent::watch(pane);
        // Opening the conversation on the phone is looking at the tab,
        // as selecting it on the desktop is: its finished agent counts
        // as seen (hook activity file and stop-state instant alike).
        let now = phone_agent::mark_seen(pane);
        dragent_host::agent_sessions::mark_activity_seen(pane, now);
        self.core
            .tell_seen(crate::realtime::companion_host::PhoneSaw::Pane(pane));
        let mut sent = phone_agent::Sent::default();
        let first = phone_agent::snapshot(pane)
            .and_then(|snapshot| sent.update(&snapshot))
            .unwrap_or_else(phone_agent::waiting_message);
        self.agent_subs
            .insert((chan, tab), AgentSub { pane, seq: 1, sent });
        self.send_stream(chan, &format!("agent.{tab}"), 1, first)
    }

    /// Send each watching phone the rows of its agent conversation that
    /// changed, every [`AGENT_POLL_MS`]. Keeps the pane projecting while
    /// anyone watches.
    pub(super) fn poll_agents(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        use super::super::phone_agent;
        if self.agent_subs.is_empty() {
            return Vec::new();
        }
        if self
            .agents_checked_ms
            .is_some_and(|t| now_ms.saturating_sub(t) < AGENT_POLL_MS)
        {
            return Vec::new();
        }
        self.agents_checked_ms = Some(now_ms);
        let keys: Vec<(ChannelId, u64)> = self.agent_subs.keys().copied().collect();
        let mut sends = Vec::new();
        for key in keys {
            let (chan, tab) = key;
            let Some(owner) = self.chans.get(&chan).map(|c| c.owner.clone()) else {
                self.agent_subs.remove(&key);
                continue;
            };
            if !self.core.is_current(&owner) || !self.endpoint.may_serve(&chan) {
                continue;
            }
            // The tab closed, or it is another pane's now: the stream ends.
            let pane = self.agent_pane(&owner, tab);
            let Some(sub) = self.agent_subs.get_mut(&key) else {
                continue;
            };
            if pane != Some(sub.pane) {
                self.agent_subs.remove(&key);
                continue;
            }
            phone_agent::watch(sub.pane);
            let Some(message) = phone_agent::snapshot(sub.pane).and_then(|s| sub.sent.update(&s))
            else {
                continue;
            };
            sub.seq += 1;
            let seq = sub.seq;
            sends.extend(self.send_stream(chan, &format!("agent.{tab}"), seq, message));
        }
        sends
    }

    /// `agent.send {tab_id, text}`: a prompt for the tab's built-in
    /// agent, queued for its pane like one typed on the desktop.
    fn e2ee_agent_send(&mut self, owner: &Owner, params: Value) -> Result<Value, Failure> {
        use super::super::phone_agent;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            tab_id: u64,
            text: String,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        if p.text.trim().is_empty() || p.text.len() > phone_agent::MAX_PROMPT_BYTES {
            return Err(Failure::Invalid);
        }
        let pane = self
            .agent_pane(owner, p.tab_id)
            .ok_or(Failure::Unavailable)?;
        if !phone_agent::send(pane, phone_agent::Command::Submit(p.text)) {
            return Err(Failure::Unavailable);
        }
        Ok(json!({"sent": true}))
    }

    /// `agent.act {tab_id, action, ref?, option?, text?}`: Stop, or an
    /// answer to one of the conversation's cards (approval, question,
    /// plan, queued prompt), named by the `ref` the card carried.
    fn e2ee_agent_act(&mut self, owner: &Owner, params: Value) -> Result<Value, Failure> {
        use super::super::phone_agent::{self, Command};
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct P {
            tab_id: u64,
            action: String,
            #[serde(default, rename = "ref")]
            reference: Option<String>,
            #[serde(default)]
            option: Option<String>,
            #[serde(default)]
            text: Option<String>,
        }
        let p: P = serde_json::from_value(params).map_err(|_| Failure::Invalid)?;
        let reference = || -> Result<uuid::Uuid, Failure> {
            p.reference
                .as_deref()
                .and_then(|r| uuid::Uuid::parse_str(r).ok())
                .ok_or(Failure::Invalid)
        };
        let bounded = |text: &Option<String>| -> Result<String, Failure> {
            match text {
                Some(t) if !t.trim().is_empty() && t.len() <= phone_agent::MAX_PROMPT_BYTES => {
                    Ok(t.clone())
                }
                _ => Err(Failure::Invalid),
            }
        };
        let command = match p.action.as_str() {
            "stop" => Command::Stop,
            "approve" => Command::Approve(reference()?),
            "approve_always" => Command::ApproveAlways(reference()?),
            "reject" => Command::Reject(reference()?),
            "answer" => Command::Answer {
                id: reference()?,
                option: bounded(&p.option)?,
            },
            "confirm_answer" => Command::ConfirmAnswer(reference()?),
            "answer_text" => Command::AnswerText {
                id: reference()?,
                text: bounded(&p.text)?,
            },
            "approve_plan" => Command::ApprovePlan(reference()?),
            "refine_plan" => Command::RefinePlan(reference()?),
            "cancel_queued" => Command::CancelQueued(reference()?),
            _ => return Err(Failure::Invalid),
        };
        let pane = self
            .agent_pane(owner, p.tab_id)
            .ok_or(Failure::Unavailable)?;
        if !phone_agent::send(pane, command) {
            return Err(Failure::Unavailable);
        }
        Ok(json!({"done": true}))
    }

    /// `{catalog, machine}` from the source, plus a hash of the catalog
    /// part (the machine's `last_seen_at` changes every read).
    pub(super) fn catalog_snapshot(&self, owner: &Owner) -> Option<(Value, u64)> {
        use std::hash::{Hash, Hasher};
        let snap = (self.catalog_source)(&owner.account)?;
        let catalog = snap.get("catalog")?;
        if !catalog.is_object() || !snap.get("machine").is_some_and(|m| m.is_object()) {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(catalog).ok()?.hash(&mut h);
        Some((snap, h.finish()))
    }

    fn send_stream(
        &mut self,
        chan: ChannelId,
        stream: &str,
        seq: u64,
        payload: Value,
    ) -> Vec<Vec<u8>> {
        let body = json!({"type":"rpc-stream","v":1,"stream":stream,"seq":seq,"payload":payload});
        let Ok(bytes) = serde_json::to_vec(&body) else {
            return Vec::new();
        };
        // One message is at most 1 MiB (§4.4); the catalog's own caps keep
        // it far below that. Anything larger is not sent, never cut.
        self.endpoint
            .send(chan, MsgType::Json, &bytes)
            .unwrap_or_default()
    }

    /// Re-read the catalog for live `catalog` streams every
    /// [`CATALOG_POLL_MS`] and send a full replacement when it changed.
    pub(super) fn poll_catalog(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        if self.catalog_subs.is_empty() {
            return Vec::new();
        }
        if self
            .catalog_checked_ms
            .is_some_and(|t| now_ms.saturating_sub(t) < CATALOG_POLL_MS)
        {
            return Vec::new();
        }
        self.catalog_checked_ms = Some(now_ms);
        let chans: Vec<ChannelId> = self.catalog_subs.keys().copied().collect();
        let mut sends = Vec::new();
        for chan in chans {
            let Some(owner) = self.chans.get(&chan).map(|c| c.owner.clone()) else {
                self.catalog_subs.remove(&chan);
                continue;
            };
            if !self.core.is_current(&owner) || !self.endpoint.may_serve(&chan) {
                continue;
            }
            let Some((payload, hash)) = self.catalog_snapshot(&owner) else {
                continue;
            };
            let seq = match self.catalog_subs.get_mut(&chan) {
                Some(sub) if sub.hash != hash => {
                    sub.hash = hash;
                    sub.seq += 1;
                    sub.seq
                }
                _ => continue,
            };
            sends.extend(self.send_stream(chan, "catalog", seq, payload));
        }
        sends
    }

    pub(super) fn dispatch_unsubscribe(
        &mut self,
        chan: ChannelId,
        phone: Id,
        req: &Value,
    ) -> Vec<Vec<u8>> {
        let id = Self::reply_id(req);
        let stream = req.get("stream").and_then(|x| x.as_str()).unwrap_or("");
        let _ = phone;
        if stream == "catalog" {
            self.catalog_subs.remove(&chan);
            return self.send_reply(chan, id, Ok(json!({"unsubscribed": true})));
        }
        if let Some(tab_str) = stream.strip_prefix("agent.") {
            let Ok(tab) = tab_str.parse::<u64>() else {
                return self.send_reply(chan, id, Err(Failure::Invalid));
            };
            self.agent_subs.remove(&(chan, tab));
            return self.send_reply(chan, id, Ok(json!({"unsubscribed": true})));
        }
        if let Some(handle_str) = stream.strip_prefix("terminal.") {
            let Ok(handle) = handle_str.parse::<u32>() else {
                return self.send_reply(chan, id, Err(Failure::Invalid));
            };
            // TERM streams are per-handle sequence state; unsubscribing
            // only stops future output (no PTY teardown).
            self.stop_term((chan, handle));
            return self.send_reply(chan, id, Ok(json!({"unsubscribed": true})));
        }
        self.send_reply(chan, id, Err(Failure::Invalid))
    }

    // -- method table (F1, F2, F5, F6) ----------------------------------
    pub(super) fn execute_e2ee(
        &mut self,
        owner: &Owner,
        phone: Id,
        chan: ChannelId,
        method: &str,
        params: Value,
    ) -> Result<Value, Failure> {
        // Coordination reads use their own owner/allowlist. The channel
        // is the lease, so its fields are filled in when the phone
        // leaves them out.
        if method == "coordination.list" {
            return super::super::companion_coordination::execute_list(
                &owner.account,
                super::super::companion_coordination::with_channel_lease(params),
            );
        }
        if method == "coordination.get" {
            return super::super::companion_coordination::execute_get(
                &owner.account,
                super::super::companion_coordination::with_channel_lease(params),
            );
        }
        if method == "catalog.read" {
            // §2.1 F4: the current catalog, live, inside the channel (a
            // phone after a restart doesn't wait for the sealed blob).
            if !params.as_object().is_some_and(|o| o.is_empty()) {
                return Err(Failure::Invalid);
            }
            return self
                .catalog_snapshot(owner)
                .map(|(snap, _)| snap["catalog"].clone())
                .ok_or(Failure::Unavailable);
        }
        match method {
            // F1 (phone names `tabs.*`, desktop historically `terminal.*`):
            // both spellings are served inside the channel.
            "tabs.attach" | "terminal.attach" => self.e2ee_attach(owner, phone, params),
            "tabs.read" | "terminal.read" => self.e2ee_read(owner, phone, params),
            "tabs.screen" | "terminal.screen" => self.e2ee_screen(owner, phone, params),
            "tabs.input" | "terminal.input" => self.e2ee_input(owner, phone, params),
            "tabs.resize" | "terminal.resize" => self.e2ee_resize(owner, phone, params),
            "tabs.detach" | "terminal.detach" => self.e2ee_detach(owner, phone, params),
            "tabs.subscribe" | "terminal.subscribe" => {
                self.e2ee_subscribe_rpc(owner, phone, params)
            }
            "tabs.unsubscribe" | "terminal.unsubscribe" => {
                self.e2ee_unsubscribe_rpc(owner, phone, params)
            }
            // The built-in agent's conversation (its stream is `agent.<tab>`).
            "agent.send" => self.e2ee_agent_send(owner, params),
            "agent.act" => self.e2ee_agent_act(owner, params),
            // F2
            "tabs.list" => self.e2ee_tabs_list(owner, params),
            "tabs.seen" => self.e2ee_tabs_seen(owner, params),
            "tabs.createTerminal" => self.e2ee_create_terminal(owner, params),
            "tabs.create" | "workspace.newTab" => self.e2ee_new_tab(owner, params),
            "worktree.list" => self.e2ee_worktree_list(owner, params),
            "worktree.create" => self.e2ee_worktree_create(owner, params),
            "workspace.delete" => self.e2ee_workspace_delete(owner, params),
            "files.list" => self.e2ee_files_list(owner, params),
            "files.search" => self.e2ee_files_search(owner, params),
            "files.open" => self.e2ee_files_open(owner, params),
            "files.image" => self.e2ee_files_image(owner, params),
            // F6 (new: desktop's own CLIs)
            "github.listWorkItems" => self.e2ee_github(params),
            "gitlab.listWorkItems" => self.e2ee_gitlab(params),
            // §8 step 6: handled notifications, reconciled on app open (E9a).
            "notifications.done" => {
                super::super::e2e_notify::serve_done(phone, &params).map_err(|_| Failure::Invalid)
            }
            _ => Err(Failure::Invalid),
        }
    }
}
