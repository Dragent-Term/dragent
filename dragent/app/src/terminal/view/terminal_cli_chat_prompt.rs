use super::terminal_cli_chat::{agent_display_name, CliAskProgress};
use super::terminal_view::TerminalView;
use std::time::Duration;
use warpui::elements::Element;
use warpui::r#async::Timer;
use warpui::{AppContext, UpdateView, ViewContext};

impl TerminalView {
    /// The agent is being restarted for a new access level or model: keep
    /// the chat and its input, say so above it, and hold sending until the
    /// agent is back.
    pub(crate) fn begin_chat_relaunch(&mut self, notice: String, ctx: &mut ViewContext<Self>) {
        self.chat_relaunch = Some(web_time::Instant::now());
        self.input_notice = Some(notice.clone());
        // Look again while it comes back, so the notice and the held send
        // end without waiting for some other redraw.
        fn check(view: &mut TerminalView, notice: String, ctx: &mut ViewContext<TerminalView>) {
            // Over once the agent is back and drawing (or after 30 s).
            let timed_out = view
                .chat_relaunch
                .is_some_and(|since| since.elapsed() > Duration::from_secs(30));
            if !timed_out
                && (view.chat_relaunching(ctx) || view.active_ai_tool_inner(ctx).is_none())
            {
                ctx.spawn(
                    Timer::after(Duration::from_millis(500)),
                    move |view, _, ctx| check(view, notice, ctx),
                );
                return;
            }
            view.chat_relaunch = None;
            if view.input_notice.as_deref() == Some(notice.as_str()) {
                view.input_notice = None;
            }
            ctx.notify();
        }
        ctx.spawn(
            Timer::after(Duration::from_millis(500)),
            move |view, _, ctx| check(view, notice, ctx),
        );
        ctx.notify();
    }

    /// The restart is still under way: the agent hasn't drawn its screen
    /// since it was stopped (at most 30 s, so a restart that never comes
    /// back doesn't hold the input forever).
    pub(crate) fn chat_relaunching<C: warpui::ReadModel>(&self, ctx: &C) -> bool {
        let Some(since) = self.chat_relaunch else {
            return false;
        };
        if since.elapsed() > Duration::from_secs(30) {
            return false;
        }
        let output_at = self.session_core.lock().output_at;
        // Back once its own screen is drawing: output well after the stop
        // (the shell's prompt and the typed command come first).
        let running = self.model.read(ctx, |model, _| model.is_command_running());
        let drawn = running && output_at.is_some_and(|at| at > since + Duration::from_millis(1500));
        !drawn
    }

    /// What the chat's agent is waiting on the person for, if anything: a
    /// question it asked (with its options), or a permission prompt (with
    /// what it wants to do).
    pub(crate) fn chat_prompt<C: warpui::ReadModel>(&self, ctx: &C) -> Option<ChatPrompt> {
        if self.acp_chat.is_some() || !self.showing_cli_chat(ctx) {
            return None;
        }
        let chat = self.cli_chat.as_ref()?;
        let last_tool = chat.rows.iter().rev().find(|row| row.role == "tool");
        if let Some(row) = last_tool.filter(|row| row.running && row.ask.is_some()) {
            return Some(ChatPrompt::Question {
                id: row.id.clone(),
                ask: row.ask.clone()?,
                by_message: false,
            });
        }
        // A question the agent asked without waiting, at the end of its
        // turn: nothing said since, and it isn't working.
        let asked_at = chat.rows.iter().rposition(|row| {
            row.ask.is_some()
                && row.tool.as_deref().is_some_and(|tool| {
                    dragent_host::agent_transcript::ASYNC_QUESTION_TOOLS.contains(&tool)
                })
        });
        if let Some(at) = asked_at {
            let answered = chat.rows[at + 1..].iter().any(|row| row.role == "user")
                || self.cli_chat_sent.is_some();
            if !answered && !self.cli_chat_busy(ctx) {
                let row = &chat.rows[at];
                return Some(ChatPrompt::Question {
                    id: row.id.clone(),
                    ask: row.ask.clone()?,
                    by_message: true,
                });
            }
        }
        if chat.waiting {
            let provider = self.cli_chat_provider(ctx)?;
            // What it wants to run: the tool step still waiting.
            let what = last_tool
                .filter(|row| row.running)
                .map(|row| match &row.tool {
                    Some(tool) if !row.text.is_empty() => format!("{tool}: {}", row.text),
                    Some(tool) => tool.clone(),
                    None => row.text.clone(),
                })
                .filter(|text| !text.trim().is_empty());
            // Allow / Deny are the keys the agent's own prompt takes; the
            // agents whose prompts are known to take them (as the phone's).
            let answerable = matches!(provider.as_str(), "claude" | "codex" | "gemini" | "qwen");
            return Some(ChatPrompt::Permission { what, answerable });
        }
        None
    }

    /// The answers in progress for form `id` (fresh when it's a new form).
    fn ask_progress(&mut self, id: &str, questions: usize) -> &mut CliAskProgress {
        use super::cli_question::Answer;
        if self
            .cli_ask
            .as_ref()
            .is_none_or(|p| p.id != id || p.answers.len() != questions)
        {
            self.cli_ask = Some(CliAskProgress {
                id: id.to_string(),
                current: 0,
                answers: vec![Answer::Options(Vec::new()); questions],
                sending: false,
            });
        }
        self.cli_ask.as_mut().expect("just set")
    }

    /// A terminal agent's question form is open in the chat.
    pub(crate) fn cli_ask_open<C: warpui::ReadModel>(&self, ctx: &C) -> bool {
        matches!(self.chat_prompt(ctx), Some(ChatPrompt::Question { .. }))
    }

    /// The chat's agent, when its question form can be filled in from here.
    fn ask_form<C: warpui::ReadModel>(&self, ctx: &C) -> Option<super::cli_question::Form> {
        self.cli_chat_provider(ctx)
            .and_then(|provider| super::cli_question::Form::of(&provider))
    }

    /// A click in the chat's prompt card. A question: option `n` answers
    /// the current question (one choice: and moves on; several: toggles it).
    /// A permission prompt: `Some(_)` allows (Enter), `None` denies (Esc).
    pub(crate) fn answer_chat_prompt(&mut self, option: Option<u32>, ctx: &mut ViewContext<Self>) {
        use super::cli_question::{Answer, ENTER, ESC};
        match self.chat_prompt(ctx) {
            None => {
                self.show_chat_notice(crate::i18n::translate(crate::terminal::ids::CHAT_NOT_WAITING, "It isn't waiting for an answer any more."), ctx);
            }
            Some(ChatPrompt::Permission { .. }) => {
                let key = if option.is_some() { ENTER } else { ESC };
                self.type_into_agent(vec![(key.to_string(), 0, None)], ctx);
            }
            Some(ChatPrompt::Question {
                id,
                ask,
                by_message,
            }) => {
                if !by_message && self.ask_form(ctx).is_none() {
                    return;
                }
                let Some(pick) = option.map(|n| n as usize) else {
                    return;
                };
                let progress = self.ask_progress(&id, ask.questions.len());
                if progress.sending {
                    return;
                }
                let current = progress.current.min(ask.questions.len().saturating_sub(1));
                let Some(question) = ask.questions.get(current) else {
                    return;
                };
                if pick >= question.options.len() {
                    return;
                }
                // A reply by message can name any number of options: tick,
                // then Send (the agent's tool may not say it takes several).
                if question.multi_select || by_message {
                    let mut chosen = match &progress.answers[current] {
                        Answer::Options(chosen) => chosen.clone(),
                        Answer::Words(_) => Vec::new(),
                    };
                    if let Some(at) = chosen.iter().position(|&i| i == pick) {
                        chosen.remove(at);
                    } else {
                        chosen.push(pick);
                    }
                    progress.answers[current] = Answer::Options(chosen);
                    ctx.notify();
                } else {
                    progress.answers[current] = Answer::Options(vec![pick]);
                    self.continue_chat_question(ctx);
                }
            }
        }
    }

    /// The words typed in the question's field answer the current question.
    pub(crate) fn answer_chat_question_words(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(ChatPrompt::Question {
            id,
            ask,
            by_message,
        }) = self.chat_prompt(ctx)
        else {
            return;
        };
        if !by_message && self.ask_form(ctx).is_none() {
            return;
        }
        let words = self
            .question_editor
            .read(ctx, |e, _| e.get_text().to_string());
        if words.trim().is_empty() {
            return;
        }
        let progress = self.ask_progress(&id, ask.questions.len());
        if progress.sending {
            return;
        }
        let current = progress.current.min(ask.questions.len().saturating_sub(1));
        if ask
            .questions
            .get(current)
            .is_none_or(|q| !q.custom || (q.multi_select && !by_message))
        {
            return;
        }
        progress.answers[current] = super::cli_question::Answer::Words(words.trim().to_string());
        ctx.update_view(&self.question_editor, |e, ectx| e.set_text("", ectx));
        self.continue_chat_question(ctx);
    }

    /// The current question is answered: show the next, or after the last
    /// type every answer into the agent's form and submit it.
    pub(crate) fn continue_chat_question(&mut self, ctx: &mut ViewContext<Self>) {
        use super::cli_question::answer_keys;
        let Some(ChatPrompt::Question {
            id,
            ask,
            by_message,
        }) = self.chat_prompt(ctx)
        else {
            return;
        };
        let form = self.ask_form(ctx);
        if !by_message && form.is_none() {
            return;
        }
        let progress = self.ask_progress(&id, ask.questions.len());
        if progress.sending
            || progress
                .answers
                .get(progress.current)
                .is_none_or(|a| !a.is_given())
        {
            return;
        }
        if progress.current + 1 < ask.questions.len() {
            progress.current += 1;
            ctx.notify();
            return;
        }
        if by_message {
            // The agent asked and ended its turn: the answers go back as an
            // ordinary message, sent the way the chat sends anything typed.
            let message = answers_message(&ask, &progress.answers);
            progress.sending = true;
            ctx.update_view(&self.rich_input_editor, |e, ectx| {
                e.set_text(&message, ectx)
            });
            warpui::TypedActionView::handle_action(
                self,
                &crate::terminal::view::actions::TerminalAction::SubmitRichInput,
                ctx,
            );
            ctx.notify();
            return;
        }
        let Some(form) = form else { return };
        let Some(keys) = answer_keys(form, &ask, &progress.answers) else {
            self.show_chat_notice(
                crate::i18n::translate(
                    crate::terminal::ids::CHAT_ANSWERS_MISMATCH,
                    "Those answers don't fit its form: answer it in its terminal.",
                ).into(),
                ctx,
            );
            return;
        };
        progress.sending = true;
        let answers = progress.answers.clone();
        // Ticks wait to be confirmed: allow for that before the review.
        let typing: u64 = keys
            .iter()
            .map(|(_, wait, ticks)| (*wait).max(40) + if ticks.is_some() { 800 } else { 0 })
            .sum();
        self.type_into_agent(keys, ctx);
        if let super::cli_question::Finish::Review(marker) = super::cli_question::finish(form, &ask)
        {
            // The agent shows the answers for review: submitted only once
            // that screen lists exactly the person's picks. Anything else
            // (a pick the agent missed or added) is never sent.
            fn submit_review(
                view: &mut TerminalView,
                marker: &'static str,
                ask: dragent_host::agent_transcript::AgentAsk,
                answers: Vec<super::cli_question::Answer>,
                tries: u32,
                ctx: &mut ViewContext<TerminalView>,
            ) {
                // Submitted once the review shows (as before). Whether it lists
                // exactly the picks is logged, not enforced: the chat's read
                // of an agent's screen isn't trusted to block an answer.
                let screen = view.agent_screen_text(ctx);
                match super::cli_question::review_matches(&screen, marker, &ask, &answers) {
                    Some(matches) => {
                        if !matches {
                            log::warn!("[chat-question] the review on screen doesn't read as the picks; submitting anyway");
                        }
                        view.manager
                            .writer()
                            .write(super::cli_question::ENTER.as_bytes());
                    }
                    None if tries > 0 => {
                        ctx.spawn(
                            Timer::after(Duration::from_millis(250)),
                            move |view, _, ctx| {
                                submit_review(view, marker, ask, answers, tries - 1, ctx)
                            },
                        );
                    }
                    None => {
                        log::warn!(
                            "[chat-question] the agent's review never showed; not submitted"
                        );
                        view.show_chat_notice(
                            crate::i18n::translate(
                                crate::terminal::ids::CHAT_FORM_WAIT_SUBMIT,
                                "Its form is waiting for you to submit: finish it in its terminal.",
                            )
                                .into(),
                            ctx,
                        );
                    }
                }
            }
            let ask = ask.clone();
            ctx.spawn(
                Timer::after(Duration::from_millis(typing + 300)),
                move |view, _, ctx| submit_review(view, marker, ask, answers, 16, ctx),
            );
        }
        ctx.notify();
    }

    /// Leave the agent's form to talk it over (Claude's "Chat about this")
    /// or reject it (OpenCode's Dismiss); then the chat's input is yours.
    pub(crate) fn leave_chat_question(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(ChatPrompt::Question {
            id,
            ask,
            by_message,
        }) = self.chat_prompt(ctx)
        else {
            return;
        };
        if by_message {
            return;
        }
        let Some(form) = self.ask_form(ctx) else {
            return;
        };
        let progress = self.ask_progress(&id, ask.questions.len());
        if progress.sending {
            return;
        }
        let current = progress.current.min(ask.questions.len().saturating_sub(1));
        let Some(keys) = super::cli_question::leave_keys(form, &ask, &progress.answers, current)
        else {
            return;
        };
        progress.sending = true;
        self.type_into_agent(keys, ctx);
        ctx.focus(&self.rich_input_editor);
        ctx.notify();
    }

    /// Type `keys` into the agent's terminal one at a time, as a person
    /// does (a burst can read as a paste), waiting after each as given. A
    /// tick in a several-choices list is confirmed on screen before going
    /// on; one the screen plainly shows unticked is pressed once more.
    pub(crate) fn type_into_agent(
        &mut self,
        keys: Vec<super::cli_question::Key>,
        ctx: &mut ViewContext<Self>,
    ) {
        use super::cli_question::{tick_state, Key};
        use std::collections::VecDeque;
        fn send(
            view: &mut TerminalView,
            mut keys: VecDeque<Key>,
            ctx: &mut ViewContext<TerminalView>,
        ) {
            let Some((key, wait, ticks)) = keys.pop_front() else {
                return;
            };
            view.manager.writer().write(key.as_bytes());
            match ticks {
                Some(label) => {
                    let started = web_time::Instant::now();
                    ctx.spawn(
                        Timer::after(Duration::from_millis(wait.max(40))),
                        move |view, _, ctx| confirm(view, key, label, false, started, keys, ctx),
                    );
                }
                None if !keys.is_empty() => {
                    ctx.spawn(
                        Timer::after(Duration::from_millis(wait.max(40))),
                        move |view, _, ctx| send(view, keys, ctx),
                    );
                }
                None => {}
            }
        }
        /// Wait for the tick to show (up to ~2 s); a plainly unticked box
        /// gets the key once more. Then the rest of the keys.
        fn confirm(
            view: &mut TerminalView,
            key: String,
            label: String,
            retried: bool,
            started: web_time::Instant,
            keys: VecDeque<Key>,
            ctx: &mut ViewContext<TerminalView>,
        ) {
            let state = tick_state(&view.agent_screen_text(ctx), &label);
            let waited = started.elapsed();
            if state == Some(true) || waited > Duration::from_millis(1500) {
                if state != Some(true) {
                    log::info!("[chat-question] the tick on {label:?} hasn't shown yet; going on");
                }
                send(view, keys, ctx);
                return;
            }
            // Never pressed again: a tick that's merely slow to show would be
            // undone. The review check before submitting catches a lost one.
            let _ = retried;
            ctx.spawn(
                Timer::after(Duration::from_millis(100)),
                move |view, _, ctx| confirm(view, key, label, retried, started, keys, ctx),
            );
        }
        send(self, keys.into_iter().collect(), ctx);
        self.agent_transcript_follow.set(true);
        ctx.notify();
    }

    /// What the agent waits on, as a card at the end of the conversation:
    /// its question (option rows to pick from) or its permission prompt
    /// (Allow / Deny), drawn like Dragent's own.
    pub(crate) fn render_chat_prompt(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        use crate::terminal::render::agent_block_approval::{
            build_cli_permission, build_cli_question,
        };
        use crate::terminal::view::actions::TerminalAction;
        let prompt = self.chat_prompt(app)?;
        let agent = self
            .cli_chat_provider(app)
            .map(|provider| agent_display_name(&provider).to_string())
            .unwrap_or_else(|| crate::i18n::translate("terminal.cli.the-agent", "The agent"));
        let ctx = self.block_render_context(app);
        let mono = self.mono_family;
        let terminal = TerminalAction::SetChatView { chat: false };
        Some(match prompt {
            ChatPrompt::Question {
                id,
                ask,
                by_message,
            } => {
                use super::cli_question::Answer;
                // Answers in progress for this form (none yet: the first question).
                let progress = self
                    .cli_ask
                    .as_ref()
                    .filter(|p| p.id == id && p.answers.len() == ask.questions.len())
                    .cloned()
                    .unwrap_or_else(|| CliAskProgress {
                        id,
                        current: 0,
                        answers: vec![Answer::Options(Vec::new()); ask.questions.len()],
                        sending: false,
                    });
                build_cli_question(
                    &agent,
                    &ask,
                    &progress,
                    if by_message {
                        super::terminal_cli_chat::QuestionWay::Message
                    } else {
                        self.ask_form(app)
                            .map(super::terminal_cli_chat::QuestionWay::Form)
                            .unwrap_or(super::terminal_cli_chat::QuestionWay::Terminal)
                    },
                    &|i| TerminalAction::AnswerChatPrompt {
                        option: Some(i as u32),
                    },
                    terminal,
                    &ctx,
                    self.theme,
                    mono,
                )
            }
            ChatPrompt::Permission { what, answerable } => build_cli_permission(
                &agent,
                what.as_deref(),
                answerable.then_some((
                    TerminalAction::AnswerChatPrompt { option: Some(0) },
                    TerminalAction::AnswerChatPrompt { option: None },
                )),
                terminal,
                &ctx,
                self.theme,
                mono,
            ),
        })
    }

    /// A short message over the chat's input (why a pick didn't apply),
    /// gone after a few seconds.
    pub(crate) fn show_chat_notice(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        // A refused pick no longer shows as chosen.
        self.cli_chat_access_pick = None;
        self.cli_chat_model_pick = None;
        self.input_notice = Some(text.clone());
        ctx.spawn(Timer::after(Duration::from_secs(6)), move |view, _, ctx| {
            if view.input_notice.as_deref() == Some(text.as_str()) {
                view.input_notice = None;
                ctx.notify();
            }
        });
        ctx.notify();
    }
}

/// The answers as one message: "Tools: Docker, Make" (one line a question).
pub(crate) fn answers_message(
    ask: &dragent_host::agent_transcript::AgentAsk,
    answers: &[super::cli_question::Answer],
) -> String {
    use super::cli_question::Answer;
    ask.questions
        .iter()
        .zip(answers)
        .map(|(question, answer)| {
            let given = match answer {
                Answer::Words(words) => words.trim().to_string(),
                Answer::Options(chosen) => chosen
                    .iter()
                    .filter_map(|&i| question.options.get(i))
                    .map(|o| o.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            let name = if question.header.is_empty() {
                &question.question
            } else {
                &question.header
            };
            if ask.questions.len() == 1 && question.header.is_empty() {
                given
            } else {
                format!("{name}: {given}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a terminal agent shown as a chat is waiting on the person for.
#[derive(Clone, Debug)]
pub(crate) enum ChatPrompt {
    /// The question(s) it asked (`id`: the transcript row, so answers in
    /// progress belong to this form and no other). `by_message`: the agent
    /// didn't wait for a form (Codex outside Plan mode): the answer goes as
    /// an ordinary message.
    Question {
        id: String,
        ask: dragent_host::agent_transcript::AgentAsk,
        by_message: bool,
    },
    /// A permission prompt: what it wants to do (when known), and whether
    /// its Allow / Deny keys are known.
    Permission {
        what: Option<String>,
        answerable: bool,
    },
}

#[cfg(test)]
mod question_message_tests {
    use super::answers_message;
    use crate::terminal::view::cli_question::Answer;
    use dragent_host::agent_transcript::AgentAsk;

    #[test]
    fn answers_go_back_as_one_plain_message() {
        let ask = AgentAsk::from_input(&serde_json::json!({"questions":[
            {"title":"Tools","question":"Which tools do you use?","options":["Git","Docker","Make","npm"]}
        ]})).unwrap();
        assert_eq!(
            answers_message(&ask, &[Answer::Options(vec![3, 1])]),
            "Tools: npm, Docker"
        );
        let form = AgentAsk::from_input(&serde_json::json!({"questions":[
            {"question":"Pick a color","options":["Red","Blue"]},
            {"header":"Size","question":"Pick a size","options":["S","M"]}
        ]}))
        .unwrap();
        assert_eq!(
            answers_message(
                &form,
                &[Answer::Options(vec![1]), Answer::Words("XL please".into())]
            ),
            "Pick a color: Blue\nSize: XL please"
        );
        let one = AgentAsk::from_input(
            &serde_json::json!({"questions":[{"question":"Pick a fruit","options":["Apple"]}]}),
        )
        .unwrap();
        assert_eq!(
            answers_message(&one, &[Answer::Options(vec![0])]),
            "Apple",
            "a lone question needs no label"
        );
    }
}
