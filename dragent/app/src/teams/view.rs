//! `TeamsView` behaviour: construction, refresh, voice input, answering
//! and waking workers. Moved verbatim from `mod.rs` (pure move, private
//! methods raised to `pub(super)`); the view types and remaining trait
//! impls stay in `mod.rs`.

use super::*;

impl TeamsView {
    pub fn new(
        ctx: &mut ViewContext<Self>,
        ui_font: FamilyId,
        mono_font: FamilyId,
        theme: Theme,
    ) -> Self {
        let message_editor = ctx.add_typed_action_view(move |inner| {
            // As the new workspace's prompt: the same face, size and height.
            InputEditor::new(
                &crate::i18n::translate("teams.composer.message-lead", "Message the lead…"),
                mono_font,
                crate::theme::text_size(crate::theme::INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                // Grows with the text, up to three lines, then scrolls.
                InputMode::MultiLine {
                    key: "team_message".into(),
                    max_height: (crate::console::input_layout::line_height_with_spacing(
                        crate::theme::text_size(crate::theme::INPUT_FONT_SIZE),
                    ) * 3.0)
                        .ceil() as u32,
                },
                inner.focus_handle(),
            )
            .into_prompt()
        });
        ctx.subscribe_to_view(&message_editor, |view, editor, _event, ctx| {
            let text = ctx.update_view(&editor, |editor, _| editor.get_text().to_string());
            if text != view.message {
                view.message = text;
                ctx.notify();
            }
        });
        let model_editor = ctx.add_typed_action_view(move |inner| {
            InputEditor::new(
                &crate::i18n::translate("teams.models.search", "Search models"),
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "team_model".into(),
                },
                inner.focus_handle(),
            )
        });
        ctx.subscribe_to_view(&model_editor, |view, editor, _, ctx| {
            view.model_query = ctx.update_view(&editor, |editor, _| editor.get_text().to_string());
            ctx.notify();
        });
        let task_title_editor = ctx.add_typed_action_view(move |inner| {
            InputEditor::new(
                &crate::i18n::translate("teams.board.title-placeholder", "Title, e.g. Add a dark mode toggle"),
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "team_task_title".into(),
                },
                inner.focus_handle(),
            )
        });
        let task_prompt_editor = ctx.add_typed_action_view(move |inner| {
            InputEditor::new(
                &crate::i18n::translate("teams.board.prompt-placeholder", "What should be done, and how you'll know it's done"),
                ui_font,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "team_task_prompt".into(),
                    max_height: 160,
                },
                inner.focus_handle(),
            )
        });
        Self {
            adding_task: false,
            adding_busy: false,
            task_title_editor,
            task_prompt_editor,
            new_task_agent: None,
            new_task_after: Vec::new(),
            board_scroll: ClippedScrollStateHandle::new(),
            column_scrolls: std::array::from_fn(|_| ClippedScrollStateHandle::new()),
            model_task: None,
            model_tab: models::ModelTab::Agent(crate::workspace::PromptAgent::Dragent),
            model_editor,
            model_query: String::new(),
            model_scroll: ClippedScrollStateHandle::new(),
            view_id: ctx.view_id(),
            ui_font,
            mono_font,
            theme,
            visible: false,
            teams: Vec::new(),
            selected: None,
            team: None,
            workers: HashMap::new(),
            asleep_workers: Default::default(),
            lead: LeadState::default(),
            replies: AgentReplies::default(),
            expanded: Default::default(),
            cleanup: None,
            confirm_cleanup: false,
            confirm_delete: None,
            loading: true,
            error: None,
            confirm_stop: false,
            message_editor,
            message: String::new(),
            sending: false,
            voice_session: None,
            voice_ui: crate::voice::VoiceUiState::Idle,
            voice_gen: 0,
            voice_spin: 0,
            starting_lead: None,
            dismissed_waiting: None,
            lead_spin: 0,
            voice_fold: Default::default(),
            voice_pending: None,
            voice_notice: None,
            generation: 0,
            refresh_scheduled: false,
            filter: ListFilter::All,
            list_collapsed: false,
            tab: DetailTab::Overview,
            width: std::cell::Cell::new(1100.0),
            mouse: RefCell::new(HashMap::new()),
            list_scroll: ClippedScrollStateHandle::new(),
            detail_scroll: ClippedScrollStateHandle::new(),
            card_scroll: ClippedScrollStateHandle::new(),
            rail_scroll: ClippedScrollStateHandle::new(),
        }
    }

    pub(crate) fn mouse(&self, key: &str) -> MouseStateHandle {
        self.mouse
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    /// The page came on screen (`team`: open on that one).
    pub fn show(&mut self, theme: Theme, team: Option<String>, ctx: &mut ViewContext<Self>) {
        self.set_theme(theme, ctx);
        self.visible = true;
        if team.is_some() {
            if self.selected != team {
                self.sending = false;
            }
            self.selected = team;
            self.confirm_stop = false;
        }
        self.refresh(ctx);
    }

    /// The page and its message box follow the app's theme.
    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        ctx.update_view(&self.model_editor, |editor, ctx| {
            editor.set_theme(theme, ctx)
        });
        let editor = self.message_editor.clone();
        ctx.update_view(&editor, |editor, editor_ctx| {
            editor.set_theme(theme, editor_ctx)
        });
    }

    /// Open on this coordination's Board: a team just started there, and
    /// its lead's planning shows first.
    pub fn show_board(&mut self, theme: Theme, team: String, ctx: &mut ViewContext<Self>) {
        self.tab = DetailTab::Board;
        self.show(theme, Some(team), ctx);
    }

    pub fn hide(&mut self) {
        if let Some(session) = self.voice_session.take() {
            session.stop();
        }
        self.clear_voice();
        self.visible = false;
        self.confirm_stop = false;
    }

    /// Look at the store again, off the main thread.
    pub(super) fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let selected = self.selected.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || load(selected))
                    .await
                    .map_err(|e| e.to_string())?
            },
            move |view, loaded, ctx| {
                if view.generation != generation {
                    return;
                }
                view.loading = false;
                match loaded {
                    Ok(loaded) => {
                        view.error = None;
                        view.selected = loaded.team.as_ref().map(|team| team.id.clone());
                        view.teams = loaded.teams;
                        view.team = loaded.team;
                        view.workers = loaded.workers;
                        view.asleep_workers = loaded.asleep_workers;
                        view.lead = loaded.lead;
                        view.cleanup = loaded.cleanup;
                        view.replies = loaded.replies;
                    }
                    // In words, never the form programs read.
                    Err(error) => view.error = Some(dragent_host::outcome::Failure::from_error(&error).message),
                }
                ctx.notify();
                view.schedule_refresh(ctx);
            },
        );
    }

    pub(super) fn schedule_refresh(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.visible || self.refresh_scheduled {
            return;
        }
        self.refresh_scheduled = true;
        ctx.spawn(Timer::after(REFRESH), |view, _, ctx| {
            view.refresh_scheduled = false;
            if view.visible {
                view.refresh(ctx);
            }
        });
    }

    /// Run team operation `tool` as the person, then look again.
    pub(super) fn act(
        &mut self,
        tool: &'static str,
        args: serde_json::Value,
        ctx: &mut ViewContext<Self>,
    ) {
        let selected = self.selected.clone();
        let sent_message = self.message.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    crate::team_source::call(tool, &args, &crate::cli::team::Caller::person())
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |view, result, ctx| {
                if view.selected != selected {
                    return;
                }
                view.sending = false;
                match result {
                    Ok(_) if tool == "msg_send" && view.message == sent_message => {
                        view.message.clear();
                        let editor = view.message_editor.clone();
                        ctx.update_view(&editor, |editor, ectx| editor.set_text("", ectx));
                    }
                    Ok(_) => {}
                    // In words, never the form programs read.
                    Err(error) => view.error = Some(dragent_host::outcome::Failure::from_error(&error).message),
                }
                view.refresh(ctx);
            },
        );
    }

    // ── Dictation, as the new workspace's prompt does it ──

    pub(super) fn clear_voice(&mut self) {
        self.voice_ui = crate::voice::VoiceUiState::Idle;
        self.voice_gen = self.voice_gen.wrapping_add(1);
        self.voice_session = None;
        self.voice_fold = Default::default();
        self.voice_pending = None;
    }

    pub(super) fn apply_voice(&mut self, text: &str, is_final: bool, ctx: &mut ViewContext<Self>) {
        let current = self
            .message_editor
            .read(ctx, |editor, _| editor.get_text().to_string());
        let updated = if is_final {
            Some(self.voice_fold.apply(&current, text, false))
        } else {
            self.voice_fold.apply_partial(&current, text, false)
        };
        let Some(updated) = updated else {
            self.voice_notice = Some(crate::i18n::translate_fmt("teams.voice.dictating", "Dictating: {text}", &[("text", &format!("{text}"))]));
            return;
        };
        self.message = updated.clone();
        let editor = self.message_editor.clone();
        ctx.update_view(&editor, |editor, editor_ctx| {
            editor.set_text(&updated, editor_ctx)
        });
    }

    pub(super) fn on_voice(
        &mut self,
        event: crate::voice::VoiceEvent,
        generation: u64,
        ctx: &mut ViewContext<Self>,
    ) {
        if generation != self.voice_gen {
            return;
        }
        match event {
            crate::voice::VoiceEvent::Live => self.voice_ui = crate::voice::VoiceUiState::Recording,
            crate::voice::VoiceEvent::Finishing => {
                self.voice_ui = crate::voice::VoiceUiState::Finishing;
                self.tick_voice_spinner(generation, ctx);
            }
            crate::voice::VoiceEvent::Partial(text) => self.apply_voice(&text, false, ctx),
            crate::voice::VoiceEvent::Final(text) => {
                match self.voice_fold.final_disposition(text) {
                    crate::voice::FinalDisposition::Insert(text) => {
                        self.apply_voice(&text, true, ctx);
                        self.clear_voice();
                    }
                    crate::voice::FinalDisposition::AwaitingConfirm(text) => {
                        self.voice_session = None;
                        self.voice_gen = self.voice_gen.wrapping_add(1);
                        self.voice_ui = crate::voice::VoiceUiState::Idle;
                        self.voice_notice = Some(crate::voice::review_notice(&text));
                        self.voice_pending = Some(text);
                    }
                }
            }
            crate::voice::VoiceEvent::Error(message) => {
                self.voice_notice = Some(message);
                self.clear_voice();
            }
        }
        ctx.notify();
    }

    /// Turn the new lead's loader until the lead runs, or give the button
    /// back after a while (a start that failed says so in its own notice).
    pub(super) fn tick_lead_spinner(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            Timer::after(std::time::Duration::from_millis(80)),
            move |view, _, ctx| {
                let Some(started) = view.starting_lead else {
                    return;
                };
                let running = view.lead.state.is_some() || view.lead.asleep.is_some();
                if running || started.elapsed() > std::time::Duration::from_secs(30) {
                    view.starting_lead = None;
                } else {
                    view.lead_spin = (view.lead_spin + 1) % crate::icons::SPINNER_FRAMES;
                    view.tick_lead_spinner(ctx);
                }
                ctx.notify();
            },
        );
    }

    pub(super) fn tick_voice_spinner(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            Timer::after(std::time::Duration::from_millis(80)),
            move |view, _, ctx| {
                if view.voice_gen != generation
                    || !view.voice_ui.waits()
                {
                    return;
                }
                view.voice_spin = (view.voice_spin + 1) % crate::icons::SPINNER_FRAMES;
                view.tick_voice_spinner(generation, ctx);
                ctx.notify();
            },
        );
    }

    pub(crate) fn toggle_voice(&mut self, ctx: &mut ViewContext<Self>) {
        use crate::voice::VoiceUiState;
        // A held dictation is confirmed by the next press: put it in now.
        if self.voice_session.is_none() && self.voice_ui == VoiceUiState::Idle {
            if let Some(pending) = self.voice_pending.take() {
                self.apply_voice(&pending, true, ctx);
                self.voice_fold = Default::default();
                self.voice_notice = None;
                ctx.notify();
                return;
            }
        }
        if self.voice_ui == VoiceUiState::Finishing {
            return;
        }
        if let Some(session) = self.voice_session.take() {
            // Before anything could be said, it is thrown away instead.
            if self.voice_ui != VoiceUiState::Connecting {
                session.stop();
            }
            if self.voice_ui == VoiceUiState::Connecting {
                self.clear_voice();
            } else {
                let generation = self.voice_gen;
                ctx.spawn(
                    Timer::after(crate::voice::finish_wait()),
                    move |view, _, ctx| {
                        if view.voice_gen == generation && view.voice_ui != VoiceUiState::Idle {
                            view.clear_voice();
                            ctx.notify();
                        }
                    },
                );
            }
            ctx.notify();
            return;
        }
        if self.voice_ui != VoiceUiState::Idle {
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        match crate::voice::start(tx, ctx.view_id()) {
            Ok(session) => {
                self.voice_gen = self.voice_gen.wrapping_add(1);
                let generation = self.voice_gen;
                self.voice_session = Some(session);
                self.voice_ui = VoiceUiState::Connecting;
                self.voice_spin = 0;
                self.voice_notice = None;
                let existing = self
                    .message_editor
                    .read(ctx, |editor, _| editor.get_text().to_string());
                self.voice_fold = crate::voice::new_fold(existing);
                self.voice_pending = None;
                self.tick_voice_spinner(generation, ctx);
                ctx.spawn_stream_local(
                    rx,
                    move |view, event, ctx| view.on_voice(event, generation, ctx),
                    |_, _| {},
                );
                ctx.spawn(
                    Timer::after(crate::voice::CONNECT_WAIT),
                    move |view, _, ctx| {
                        if view.voice_gen == generation && view.voice_ui == VoiceUiState::Connecting
                        {
                            view.voice_session = None;
                            view.voice_notice =
                                Some(crate::i18n::translate("teams.voice.connect-failed", "The dictation engine did not connect.").into());
                            view.clear_voice();
                            ctx.notify();
                        }
                    },
                );
            }
            Err(message) => self.voice_notice = Some(message),
        }
        ctx.notify();
    }

    /// A one-click answer (a choice, a permission prompt) as the person.
    /// Unlike typing a message, it leaves the message box's draft alone.
    pub(super) fn answer(
        &mut self,
        tool: &'static str,
        args: serde_json::Value,
        ctx: &mut ViewContext<Self>,
    ) {
        let selected = self.selected.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    crate::team_source::call(tool, &args, &crate::cli::team::Caller::person())
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |view, result, ctx| {
                if view.selected != selected {
                    return;
                }
                if let Err(error) = result {
                    view.error = Some(error);
                }
                view.refresh(ctx);
            },
        );
    }

    /// Press Enter (allow) or Esc (deny) at the lead's permission prompt,
    /// in its terminal, as the phone's answer does.
    pub(super) fn answer_lead(&mut self, team: String, allow: bool, ctx: &mut ViewContext<Self>) {
        let Some(pane) = self
            .team
            .as_ref()
            .and_then(|team| team.lead.as_ref())
            .and_then(|lead| lead.pane.clone())
        else {
            return;
        };
        let selected = self.selected.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || -> Result<(), String> {
                    let session = pane
                        .parse()
                        .ok()
                        .and_then(dragent_host::agent_sessions::load)
                        .filter(|record| record.active)
                        .ok_or(crate::i18n::translate("teams.lead.not-running", "The lead isn't running any more."))?;
                    let client = crate::team_source::client(&team)?;
                    client.send_terminal_input(
                        &session.workspace_id,
                        &session.terminal_id,
                        if allow { b"\r" } else { b"\x1b" },
                    )
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |view, result, ctx| {
                if view.selected != selected {
                    return;
                }
                if let Err(error) = result {
                    view.error = Some(error);
                }
                view.refresh(ctx);
            },
        );
    }

    /// Ask for a sleeping agent to be woken. The app's sleep sweep answers
    /// the request within a few seconds, the same way the team's courier does.
    pub(super) fn wake(&mut self, pane: String, ctx: &mut ViewContext<Self>) {
        let Ok(uuid) = uuid::Uuid::parse_str(&pane) else {
            return;
        };
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    if !dragent_host::agent_sessions::is_asleep(uuid) {
                        return Err(crate::i18n::translate("teams.worker.not-asleep", "That agent isn't asleep any more.").to_string());
                    }
                    dragent_host::agent_sessions::request_wake(uuid, "Woken from the Teams page")
                        .map_err(|e| e.to_string())
                        .map(|()| {
                            crate::remote_agent_sync::push_state_file(
                                uuid,
                                &format!("wake-requests/{uuid}.json"),
                                None,
                            )
                        })
                })
                .await
                .map_err(|e| e.to_string())?
            },
            |view, result, ctx| {
                if let Err(error) = result {
                    view.error = Some(error);
                }
                view.refresh(ctx);
            },
        );
    }

    /// Add the person's task to the plan, then tell the lead about it.
    pub(super) fn add_task(&mut self, team: String, ctx: &mut ViewContext<Self>) {
        let title = self
            .task_title_editor
            .read(ctx, |e, _| e.get_text().trim().to_string());
        let prompt = self
            .task_prompt_editor
            .read(ctx, |e, _| e.get_text().trim().to_string());
        if title.is_empty() || prompt.is_empty() {
            self.error = Some(crate::i18n::translate("teams.board.need-title-prompt", "Give the task a title and say what should be done.").into());
            ctx.notify();
            return;
        }
        self.adding_busy = true;
        self.error = None;
        let mut args =
            json!({"team": team, "title": title, "prompt": prompt, "after": self.new_task_after});
        if let Some(agent) = &self.new_task_agent {
            args["agent"] = json!(agent);
        }
        let selected = self.selected.clone();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    let person = crate::cli::team::Caller::person();
                    let added = crate::team_source::call("task_add", &args, &person)?;
                    let id = added.get("id").or_else(|| added.pointer("/task/id")).and_then(|v| v.as_str()).unwrap_or(&crate::i18n::translate("teams.board.new-task-fallback", "the new task")).to_string();
                    // The lead plans and integrates: it needs to know.
                    let note = crate::i18n::translate_fmt(
                        "teams.board.added-note",
                        "I added {id} “{title}” to the plan from the board. It starts once what it waits for is done; check and integrate it like the others. What it asks: {prompt}",
                        &[("id", &id), ("title", &title), ("prompt", &prompt)],
                    );
                    let _ = crate::team_source::call("msg_send", &json!({"team": team, "to": "lead", "text": note, "kind": "note"}), &person);
                    Ok::<_, String>(())
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |view, result, ctx| {
                view.adding_busy = false;
                if view.selected != selected {
                    return;
                }
                match result {
                    Ok(()) => view.adding_task = false,
                    // In words, never the form programs read.
                    Err(error) => view.error = Some(dragent_host::outcome::Failure::from_error(&error).message),
                }
                view.refresh(ctx);
            },
        );
    }

    /// The message to the person a reply answers: the latest one.
    pub(crate) fn answering(&self) -> Option<&dragent_host::team::Message> {
        self.team
            .as_ref()?
            .messages
            .iter()
            .rev()
            .find(|message| message.to == Party::User)
    }
}
