//! The box the terminal's agent is written to in: the chat's own message box,
//! in its small form, on the card above the command line. What it holds stays
//! while the card is closed, and is there again after a restart.

use dragent_host::chat::{AgentCommand, Chat};
use warpui::{AppContext, ViewContext, ViewHandle};

use super::terminal_view::TerminalView;
use crate::chat::composer::{ChatComposer, ComposerFonts};
use crate::terminal::view::actions::SuggestAct;
use crate::theme::Theme;

/// What goes with the box.
#[derive(Default)]
pub(crate) struct AgentBox {
    /// The chat behind this terminal, as it was last told: what waits in it,
    /// and what its agent can be told to do.
    pub chat: Option<Chat>,
    /// The agent's commands from before its chat runs, and whose they are.
    pub commands: Option<(String, Vec<AgentCommand>)>,
    #[cfg(not(target_family = "wasm"))]
    keeper: crate::chat::tab::drafts::Keeper,
    /// What is sent goes one after another.
    #[cfg(not(target_family = "wasm"))]
    lane: crate::chat::tab::link::Lane,
}

pub(crate) fn new_box(
    theme: Theme,
    mono: warpui::fonts::FamilyId,
    ctx: &mut ViewContext<TerminalView>,
) -> ViewHandle<ChatComposer> {
    let fonts = ComposerFonts {
        ui: crate::fonts::ui_role(mono),
        mono,
    };
    let agent_box = ctx.add_typed_action_view(|ctx| ChatComposer::new(theme, fonts, ctx));
    ctx.subscribe_to_view(&agent_box, |view, _, event, ctx| {
        view.from_agent_box(event.clone(), ctx)
    });
    agent_box
}

impl TerminalView {
    /// The box is on the screen and can be written in.
    pub(crate) fn agent_box_is_open(&self) -> bool {
        self.suggestion_shown()
            .is_some_and(|card| !card.small && card.can(SuggestAct::Send))
    }

    /// Whether the keyboard is in the box.
    pub(crate) fn in_agent_box(&self, app: &AppContext) -> bool {
        self.agent_box
            .read(app, |agent_box, app| agent_box.holds_focus(app))
    }
}

#[cfg(target_family = "wasm")]
impl TerminalView {
    fn from_agent_box(
        &mut self,
        _: crate::chat::composer::ComposerEvent,
        _: &mut ViewContext<Self>,
    ) {
    }
    pub(crate) fn quote_to_agent(&mut self, _: String, _: &mut ViewContext<Self>) {}
    pub(crate) fn put_in_agent_box(
        &mut self,
        _: &str,
        _: Vec<std::path::PathBuf>,
        _: &mut ViewContext<Self>,
    ) {
    }
    pub(crate) fn attach_to_agent_box(
        &mut self,
        _: Vec<std::path::PathBuf>,
        _: &mut ViewContext<Self>,
    ) {
    }
    pub(crate) fn ask_about_block(&mut self, _: usize, _: &mut ViewContext<Self>) {}
    pub(crate) fn refresh_agent_box(&mut self, _: &mut ViewContext<Self>) {}
}

#[cfg(not(target_family = "wasm"))]
mod filled {
    use std::path::PathBuf;
    use std::time::Duration;

    use dragent_host::chat::{Chat, ChatRequest, Waiting};
    use uuid::Uuid;
    use warpui::r#async::Timer;
    use warpui::{UpdateView, ViewContext};

    use super::TerminalView;
    use crate::agent::terminal_helper::{self, Note};
    use crate::chat::composer::{Compact, ComposerEvent, ComposerState};
    use crate::chat::tab::{drafts, remember};
    use crate::i18n::{translate, translate_fmt};
    use crate::terminal::suggestion::{Stage, Suggestion};

    /// Typing is written this long after it starts, not at every key.
    const SOON: Duration = Duration::from_millis(400);

    impl TerminalView {
        /// Its empty field says whom it asks; what waits shows over it.
        pub(crate) fn refresh_agent_box(&mut self, ctx: &mut ViewContext<Self>) {
            let Some(card) = self.suggestion.as_ref() else {
                return;
            };
            let state = self.agent_box_state(card, self.cwd(ctx));
            ctx.update_view(&self.agent_box, |agent_box, ctx| {
                agent_box.set_state(state, ctx)
            });
        }

        fn agent_box_state(&self, card: &Suggestion, folder: PathBuf) -> ComposerState {
            let name = [("agent", card.agent.map_or("", |agent| agent.label()))];
            let agent = card
                .agent
                .map_or("", |agent| agent.command_key())
                .to_string();
            let knows = self
                .agent_did
                .at_hand()
                .is_some_and(|one| one.card.words.is_some() || one.card.works);
            let asks = match card.stage {
                // What was just done can be written back to.
                Stage::Asking if !knows => translate_fmt(
                    "terminal.suggest.ask",
                    "Ask {agent} about this terminal…",
                    &name,
                ),
                Stage::Looking => translate_fmt(
                    "terminal.suggest.steer",
                    "Tell {agent} something while it works…",
                    &name,
                ),
                _ => translate_fmt("terminal.suggest.reply", "Write back to {agent}…", &name),
            };
            // Another agent may have been chosen since.
            let chat = self
                .agent_box_more
                .chat
                .clone()
                .filter(|chat| chat.agent == agent);
            let known = self
                .agent_box_more
                .commands
                .as_ref()
                .filter(|(of, _)| *of == agent);
            let commands = match &chat {
                Some(chat) if !chat.more.commands.is_empty() => chat.more.commands.clone(),
                _ => known
                    .map(|(_, commands)| commands.clone())
                    .unwrap_or_default(),
            };
            let blocks = self
                .attached_blocks
                .iter()
                .map(|block| (block.block_id, block.snapshot.command.clone()));
            let set = crate::settings::AppSettings::global().chat_box;
            ComposerState {
                chat,
                working: card.is_working(),
                can_steer: remember::is_native(&agent),
                steer_on_enter: true,
                live_formatting: set.live_formatting,
                agent,
                folder,
                asks: Some(asks),
                sent: self.said_to_agent(card),
                commands,
                compact: Some(Compact {
                    blocks: blocks.collect(),
                }),
                ..ComposerState::default()
            }
        }

        /// What the person wrote to the agent in this terminal, oldest first.
        fn said_to_agent(&self, now: &Suggestion) -> Vec<String> {
            let cards = self.agent_did.seen().chain(std::iter::once(now));
            let said = cards.flat_map(|card| {
                card.words
                    .iter()
                    .chain(card.added.iter().map(|added| &added.words))
            });
            let own = said.map(|words| crate::chat::composer::quotes::split(words).1.trim());
            own.filter(|words| !words.is_empty())
                .map(str::to_string)
                .collect()
        }

        pub(crate) fn from_agent_box(&mut self, event: ComposerEvent, ctx: &mut ViewContext<Self>) {
            match event {
                ComposerEvent::Drafted => return self.agent_draft_changed(ctx),
                ComposerEvent::Send {
                    id,
                    text,
                    files,
                    steer,
                } => {
                    // A command starts a turn of its own.
                    let steer = steer && !self.is_agents_command(&text, ctx);
                    self.write_to_agent(
                        Note {
                            id,
                            words: text,
                            files,
                            steer,
                        },
                        ctx,
                    );
                }
                ComposerEvent::Stop => {
                    self.stop_and_settle(ctx);
                    self.ensure_command_input_focused(ctx);
                }
                ComposerEvent::EditWaiting { id, text } => self.change_waiting(
                    |waiting| {
                        if let Some(entry) = waiting.iter_mut().find(|entry| entry.id == id) {
                            entry.text = text.clone();
                        }
                    },
                    |chat| ChatRequest::EditWaiting {
                        chat,
                        id,
                        text: text.clone(),
                    },
                ),
                ComposerEvent::MoveWaiting { id, to } => self.change_waiting(
                    |waiting| {
                        if let Some(from) = waiting.iter().position(|entry| entry.id == id) {
                            let entry = waiting.remove(from);
                            waiting.insert(to.min(waiting.len()), entry);
                        }
                    },
                    |chat| ChatRequest::MoveWaiting { chat, id, to },
                ),
                ComposerEvent::RemoveWaiting { id } => self.change_waiting(
                    |waiting| waiting.retain(|entry| entry.id != id),
                    |chat| ChatRequest::RemoveWaiting { chat, id },
                ),
                ComposerEvent::ResumeWaiting => {
                    self.change_waiting(|_| (), |chat| ChatRequest::ResumeWaiting { chat })
                }
                ComposerEvent::SteerWaiting { id } => self.send_waiting_now(id),
                ComposerEvent::OpenFile(path) => self.open_from_agent_box(path, ctx),
                ComposerEvent::Resized => self.follow_output_if_auto_scroll(ctx),
                // The rest is chosen in Settings; the box doesn't offer it.
                _ => {}
            }
            self.refresh_agent_box(ctx);
            ctx.notify();
        }

        /// What was sent, unless nobody can take it now: then it is in the
        /// box again, and the card says why.
        fn write_to_agent(&mut self, note: Note, ctx: &mut ViewContext<Self>) {
            if self
                .suggestion
                .as_ref()
                .is_some_and(|card| !card.can(super::SuggestAct::Send))
            {
                return self.put_in_agent_box(&note.words, note.files, ctx);
            }
            if !self.suggestion.as_ref().is_some_and(Suggestion::is_working) {
                if let Err(why) = terminal_helper::of(self.pane_uuid, &self.cwd(ctx), true) {
                    self.put_in_agent_box(&note.words, note.files, ctx);
                    return self.say_agent_cannot(why, ctx);
                }
            }
            self.ask_note(note, ctx);
        }

        /// `note` goes to the agent while it works. It isn't lost when the
        /// agent is done first.
        pub(crate) fn tell_agent(&mut self, turn: u64, note: Note, ctx: &mut ViewContext<Self>) {
            let Some(stop) = self.suggestion.as_ref().map(|card| card.stop.clone()) else {
                return;
            };
            let (tx, rx) = async_channel::bounded(1);
            self.agent_box_more.lane.run(Box::new(move || {
                let told = terminal_helper::tell(&stop, &note);
                drop(tx.send_blocking((told, note)));
            }));
            ctx.spawn(async move { rx.recv().await }, move |view, told, ctx| {
                if let Ok((false, note)) = told {
                    view.agent_missed(turn, note, ctx);
                }
            });
        }

        fn agent_missed(&mut self, turn: u64, note: Note, ctx: &mut ViewContext<Self>) {
            let still = self
                .suggestion
                .as_ref()
                .filter(|card| card.turn == turn && card.is_working());
            let stopped = self
                .agent_did
                .get(turn)
                .is_some_and(|one| one.card.stage == Stage::Stopped);
            match still.map(|card| card.stop.is_over()) {
                // How it ended is about to be heard.
                Some(true) => {
                    ctx.spawn(
                        Timer::after(Duration::from_millis(50)),
                        move |view, _, ctx| view.agent_missed(turn, note, ctx),
                    );
                }
                // It was done before it heard that: that is the next thing.
                None if !stopped => self.ask_note(note, ctx),
                None => {
                    let Note {
                        id, words, files, ..
                    } = note;
                    self.agent_gave_back(
                        vec![Waiting {
                            id,
                            text: words,
                            files,
                            from: None,
                        }],
                        ctx,
                    );
                }
                Some(false) => {
                    self.put_in_agent_box(&note.words, note.files, ctx);
                    let words = translate(
                        "terminal.suggest.not-sent",
                        "That couldn’t be sent. Try again.",
                    );
                    ctx.update_view(&self.agent_box, |agent_box, ctx| agent_box.say(words, ctx));
                }
            }
        }

        fn change_waiting(
            &mut self,
            change: impl FnOnce(&mut Vec<Waiting>),
            request: impl FnOnce(Uuid) -> ChatRequest,
        ) {
            let Some(chat) = &mut self.agent_box_more.chat else {
                return;
            };
            change(&mut chat.waiting);
            let (request, folder) = (request(chat.id), chat.folder.clone());
            self.agent_box_more.lane.run(Box::new(move || {
                terminal_helper::rearrange(&folder, request)
            }));
        }

        fn send_waiting_now(&mut self, id: Uuid) {
            let stop = self.suggestion.as_ref().map(|card| card.stop.clone());
            let (Some(stop), Some(chat)) = (stop, &mut self.agent_box_more.chat) else {
                return;
            };
            let Some(at) = chat.waiting.iter().position(|entry| entry.id == id) else {
                return;
            };
            let (waiting, chat) = (chat.waiting.remove(at), chat.id);
            self.agent_box_more.lane.run(Box::new(move || {
                if !terminal_helper::tell_now(&stop, chat, waiting) {
                    log::info!("[helper] a message that waited couldn't be sent");
                }
            }));
        }

        /// The chat's record, as the agent's turn tells of it.
        pub(crate) fn agent_chat_stands(&mut self, chat: Chat, ctx: &mut ViewContext<Self>) {
            self.agent_box_more.chat = Some(chat);
            self.refresh_agent_box(ctx);
        }

        /// The chat this terminal's agent answers in.
        pub(crate) fn agent_chat_id(&self) -> Option<uuid::Uuid> {
            self.agent_box_more.chat.as_ref().map(|chat| chat.id)
        }

        /// Something the person wrote still waits for the agent.
        pub(crate) fn agent_has_more(&self) -> bool {
            self.agent_box_more
                .chat
                .as_ref()
                .is_some_and(|chat| !chat.waiting.is_empty())
        }

        pub(crate) fn nothing_waits(&mut self) {
            if let Some(chat) = &mut self.agent_box_more.chat {
                chat.waiting.clear();
                chat.paused = None;
            }
        }

        /// What never reached the agent is in the box again, to be sent or
        /// thrown away.
        pub(crate) fn agent_gave_back(
            &mut self,
            waiting: Vec<Waiting>,
            ctx: &mut ViewContext<Self>,
        ) {
            self.nothing_waits();
            for entry in waiting.into_iter().rev() {
                self.put_in_agent_box(&entry.text, entry.files, ctx);
            }
            // Where the person sees it, unless they are at something else.
            let busy = self.model.read(ctx, |model, _| model.is_command_running());
            if self.pane_has_focus && !busy && self.suggestion_shown().is_none() {
                self.open_ask(ctx);
            }
            self.refresh_agent_box(ctx);
        }

        /// Puts words and files in the box, before what is written there.
        pub(crate) fn put_in_agent_box(
            &mut self,
            words: &str,
            files: Vec<PathBuf>,
            ctx: &mut ViewContext<Self>,
        ) {
            ctx.update_view(&self.agent_box, |agent_box, ctx| {
                agent_box.put_back(words, files, ctx)
            });
        }

        /// Files dropped on the terminal while the box is open.
        pub(crate) fn attach_to_agent_box(
            &mut self,
            paths: Vec<PathBuf>,
            ctx: &mut ViewContext<Self>,
        ) {
            ctx.update_view(&self.agent_box, |agent_box, ctx| {
                agent_box.attach(paths, ctx);
                agent_box.focus(ctx);
            });
            ctx.notify();
        }

        /// What was attached for the command line goes along in the box.
        pub(crate) fn take_attached_into_agent_box(&mut self, ctx: &mut ViewContext<Self>) {
            let paths: Vec<PathBuf> = self
                .pending_attachments
                .iter()
                .filter_map(|held| held.any_path())
                .map(PathBuf::from)
                .collect();
            if paths.is_empty() {
                return;
            }
            self.pending_attachments
                .retain(|held| held.any_path().is_none());
            ctx.update_view(&self.agent_box, |agent_box, ctx| {
                agent_box.attach(paths, ctx)
            });
        }

        /// Words highlighted in the terminal, to write about. Secrets are
        /// taken out before they are in the box.
        pub(crate) fn quote_to_agent(&mut self, words: String, ctx: &mut ViewContext<Self>) {
            self.quote_bar = None;
            if words.trim().is_empty() || !self.suggests() {
                return;
            }
            let folder = self.cwd(ctx);
            let masked =
                crate::bg::run_result(move || Ok(terminal_helper::masked(&words, &folder)));
            ctx.spawn(masked, |view, masked, ctx| {
                let Ok(masked) = masked else {
                    return;
                };
                view.open_ask(ctx);
                ctx.update_view(&view.agent_box, |agent_box, ctx| {
                    agent_box.quote(&masked, ctx)
                });
                view.clear_block_selection();
                ctx.notify();
            });
        }

        /// The command of `block` and its output go along with what is asked
        /// next. What goes is masked on its way, as always.
        pub(crate) fn ask_about_block(&mut self, block: usize, ctx: &mut ViewContext<Self>) {
            let known = self
                .attached_blocks
                .iter()
                .any(|held| held.block_id == block);
            if let Some(snapshot) = self.build_block_snapshot(block, ctx).filter(|_| !known) {
                self.attached_blocks
                    .push(crate::agent::api::session::AttachedBlock {
                        block_id: block,
                        snapshot,
                    });
            }
            self.open_ask(ctx);
        }

        fn open_from_agent_box(&mut self, path: PathBuf, ctx: &mut ViewContext<Self>) {
            use crate::chat::media::accepted_extension;
            if !accepted_extension(&path) {
                return ctx.dispatch_typed_action_deferred(
                    crate::workspace::WorkspaceAction::OpenTerminalPath {
                        path,
                        line: None,
                        column: None,
                    },
                );
            }
            let files = self
                .agent_box
                .read(ctx, |agent_box, app| agent_box.draft(app).files);
            let pictures: Vec<_> = files
                .into_iter()
                .filter(|file| accepted_extension(file))
                .collect();
            let at = pictures
                .iter()
                .position(|picture| *picture == path)
                .unwrap_or(0);
            self.view_pictures(pictures, at, ctx);
        }

        /// The agent's commands, for the box before its chat runs.
        pub(crate) fn learn_agent_commands(&mut self, ctx: &mut ViewContext<Self>) {
            let Some(agent) = self.suggestion.as_ref().and_then(|card| card.agent) else {
                return;
            };
            let agent = agent.command_key().to_string();
            if self
                .agent_box_more
                .commands
                .as_ref()
                .is_some_and(|(of, _)| *of == agent)
            {
                return;
            }
            let folder = self.cwd(ctx);
            let known = crate::bg::run_result(move || {
                let commands = remember::load(&folder)
                    .setups
                    .remove(&agent)
                    .map(|setup| setup.commands);
                Ok((agent, commands.unwrap_or_default()))
            });
            ctx.spawn(known, |view, known, ctx| {
                view.agent_box_more.commands = known.ok();
                view.refresh_agent_box(ctx);
            });
        }

        /// Whether `words` are a command of the agent's own.
        pub(crate) fn is_agents_command(&self, words: &str, ctx: &ViewContext<Self>) -> bool {
            let Some(name) = words
                .strip_prefix('/')
                .and_then(|rest| rest.split_whitespace().next())
            else {
                return false;
            };
            self.agent_box.read(ctx, |agent_box, _| {
                agent_box
                    .state()
                    .commands
                    .iter()
                    .any(|command| command.name == name)
            })
        }

        // The unsent message, on disk.

        pub(crate) fn load_agent_draft(&mut self, ctx: &mut ViewContext<Self>) {
            let pane = self.pane_uuid;
            let found = crate::bg::run_result(move || Ok(drafts::load(&[pane])));
            ctx.spawn(found, move |view, found, ctx| {
                if view.pane_uuid != pane {
                    return;
                }
                if let Some((key, draft)) = found.ok().flatten() {
                    let typed = view
                        .agent_box
                        .read(ctx, |agent_box, app| !agent_box.draft(app).is_empty());
                    view.agent_box_more.keeper.kept = Some((key, draft.clone()));
                    if !typed {
                        ctx.update_view(&view.agent_box, |agent_box, ctx| {
                            agent_box.restore_draft(draft, ctx)
                        });
                    }
                }
            });
        }

        fn agent_draft_changed(&mut self, ctx: &mut ViewContext<Self>) {
            let keeper = &mut self.agent_box_more.keeper;
            if self.is_remote || std::mem::replace(&mut keeper.busy, true) {
                return;
            }
            ctx.spawn(Timer::after(SOON), |view, _, ctx| {
                view.keep_agent_draft(ctx)
            });
        }

        fn keep_agent_draft(&mut self, ctx: &mut ViewContext<Self>) {
            let now = (
                self.pane_uuid,
                self.agent_box
                    .read(ctx, |agent_box, app| agent_box.draft(app)),
            );
            let same = match &self.agent_box_more.keeper.kept {
                Some(kept) => *kept == now,
                None => now.1.is_empty(),
            };
            if same {
                self.agent_box_more.keeper.busy = false;
                return;
            }
            let kept = crate::bg::run_result(move || {
                drafts::keep(now.0, None, &now.1);
                Ok(now)
            });
            ctx.spawn(kept, |view, kept, ctx| {
                view.agent_box_more.keeper.kept = kept.ok();
                view.agent_box_more.keeper.busy = false;
                // It may have changed while this was written.
                view.agent_draft_changed(ctx);
            });
        }
    }
}
