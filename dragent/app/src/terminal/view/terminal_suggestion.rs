//! The agent's suggestion in a terminal: asking for it, and what is done
//! with it. See [`crate::terminal::suggestion`].

use std::collections::HashMap;

use warpui::elements::{CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement, SavePosition};
use warpui::{AppContext, ReadModel, UpdateView, ViewContext};

use super::actions::{SuggestAct, TeamAct};
use super::terminal_view::TerminalView;
use crate::terminal::suggestion::card::{ask_button, Card};
use crate::terminal::render::BlockRenderContext;
use crate::terminal::suggestion::settled::{row_of, turn_of, Settled};
use crate::terminal::suggestion::spoken::{self, Meant};
use crate::terminal::suggestion::{Stage, Suggestion};
use crate::terminal::viewport::{VisibleEntry, VisibleEntryKind};

/// The height of a block that has just begun, until it is drawn.
const LIVE: f32 = 60.0;

impl TerminalView {
    pub(crate) fn render_suggestion(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let card = self.suggestion_shown()?;
        let mut ctx = self.block_render_context(app);
        ctx.content_width_px = self.dir_listing_viewport_width(app);
        let running = self.model.read(app, |model, _| model.is_command_running());
        let scroll = self.suggestion_scroll.clone();
        Some(Card { card, ctx: &ctx, field: &self.agent_box, scroll, running, on: None, keys: true }.render())
    }

    /// "Ask", at the end of the row above the command line.
    pub(crate) fn with_ask_button(&self, row: Box<dyn Element>, app: &AppContext) -> Box<dyn Element> {
        #[cfg(not(target_family = "wasm"))]
        if self.suggests() {
            let agent = crate::agent::terminal_helper::agent();
            let typed = self.command_editor.read(app, |editor, _| editor.get_text().to_string());
            let button = ask_button(agent, &self.block_render_context(app), self.meant(&typed, app));
            let button = SavePosition::new(button, super::terminal_tour::ASK_BUTTON).for_single_frame().finish();
            return Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, row).finish())
                .with_child(button)
                .finish();
        }
        let _ = app;
        row
    }

    pub(crate) fn suggestion_shown(&self) -> Option<&Suggestion> {
        self.suggestion.as_ref().filter(|card| card.shows())
    }

    /// The failed block the agent looks at now, when the person asked.
    pub(crate) fn fixing_block(&self) -> Option<usize> {
        let card = self.suggestion_shown().filter(|card| card.stage == Stage::Looking && card.words.is_none())?;
        card.block.as_ref().map(|(block, _)| *block)
    }

    /// Failed blocks get their suggestion on the card: the person's own agent
    /// answers here.
    pub(crate) fn suggests(&self) -> bool {
        !self.is_remote && self.helper_answers()
    }

    /// The card its keys work on: the one above the command line, else the
    /// block that was just done.
    pub(crate) fn suggestion_at_hand(&self) -> Option<&Suggestion> {
        self.suggestion_shown().or_else(|| self.agent_did.at_hand().map(|one| &one.card))
    }

    /// Whether `typed` is for the shell or for the agent.
    pub(crate) fn meant(&self, typed: &str, app: &AppContext) -> Meant {
        if !self.suggests() || self.uses_agent_transcript() || self.model.read(app, |model, _| model.is_command_running()) {
            return Meant::Shell;
        }
        spoken::read(typed, |name| {
            crate::console::command_intel::is_known(name) || self.shell_aliases.get(name).is_some()
        })
    }

    /// What was typed at the command line is asked, and can be called back
    /// there like a command.
    pub(crate) fn say_to_agent(&mut self, words: String, ctx: &mut ViewContext<Self>) {
        self.clear_input_after_submit(ctx);
        if self.command_history.last() != Some(&words) {
            self.command_history.push(words.clone());
        }
        (self.command_history_idx, self.history_recall_prefix) = (None, None);
        self.ask_words(words, ctx);
    }

    pub(crate) fn act_on_suggestion(&mut self, act: SuggestAct, ctx: &mut ViewContext<Self>) {
        match act {
            SuggestAct::Ask => {
                let typed = self.command_editor.read(ctx, |editor, _| editor.get_text().trim().to_string());
                match self.meant(&typed, ctx) {
                    // What is highlighted is what it is about.
                    Meant::Shell if self.suggests() && typed.is_empty() => match self.highlighted_words(ctx) {
                        Some(words) => self.quote_to_agent(words, ctx),
                        None => self.open_ask(ctx),
                    },
                    Meant::Shell => self.open_ask(ctx),
                    // It is written already.
                    _ => self.say_to_agent(typed, ctx),
                }
            }
            SuggestAct::Send => ctx.update_view(&self.agent_box, |agent_box, ctx| agent_box.send(true, ctx)),
            SuggestAct::Close => self.close_suggestion(ctx),
            _ if self.suggestion_shown().is_none() => {
                let turn = self.agent_did.at_hand().map(|one| one.card.turn);
                if let Some(turn) = turn {
                    self.act_on_block(turn, act, ctx);
                }
            }
            _ if !self.suggestion.as_ref().is_some_and(|card| card.can(act)) => {}
            SuggestAct::Pick(_) | SuggestAct::AllowAll | SuggestAct::Always => self.answer_want(act, ctx),
            SuggestAct::Do if self.suggestion.as_ref().is_some_and(|card| card.want().is_some()) => {
                self.answer_want(act, ctx);
            }
            SuggestAct::Details => {
                if let Some(card) = &mut self.suggestion {
                    card.whole = !card.whole;
                }
                ctx.notify();
            }
            SuggestAct::Do if self.suggestion.as_ref().is_some_and(|card| card.small) => {
                if let Some(card) = &mut self.suggestion {
                    card.small = false;
                }
                ctx.notify();
            }
            // What was found unasked is taken up: it belongs to the history.
            _ => {
                if let Some(turn) = self.settle(ctx) {
                    self.act_on_block(turn, act, ctx);
                }
            }
        }
    }

    /// What a test run asks of the card; "state" writes it to the log.
    pub(crate) fn drive_suggestion(&mut self, act: &str, ctx: &mut ViewContext<Self>) {
        if let Some((what, with)) = act.split_once('=') {
            return self.drive_agent_box(what, with, ctx);
        }
        let act = match act {
            "do" => SuggestAct::Do,
            "edit" => SuggestAct::Edit,
            "undo" => SuggestAct::Undo,
            "close" => SuggestAct::Close,
            "ask" => SuggestAct::Ask,
            "details" => SuggestAct::Details,
            "steps" => SuggestAct::Steps(0),
            "all" => SuggestAct::AllowAll,
            "always" => SuggestAct::Always,
            "job" => SuggestAct::StopJob(0),
            _ if act.starts_with("pick") => SuggestAct::Pick(act[4..].parse().unwrap_or(0)),
            _ => {
                let card = self.suggestion.as_ref().or_else(|| self.agent_did.last().map(|one| &one.card));
                let card = card.map(|card| (&card.stage, card.small, &card.answer, &card.work, &card.crews));
                log::info!("[automation] card {card:?}, {} blocks", self.agent_did.rows().count());
                return;
            }
        };
        self.act_on_suggestion(act, ctx);
    }

    /// The same for what is done with the pointer: files dropped, words
    /// highlighted, and the block `with` counted from the last.
    fn drive_agent_box(&mut self, what: &str, with: &str, ctx: &mut ViewContext<Self>) {
        use crate::terminal::view::actions::BlockAct;
        let back: usize = with.parse().unwrap_or(0);
        let turns: Vec<u64> = self.agent_did.seen().map(|card| card.turn).collect();
        let turn = turns.iter().rev().nth(back).copied();
        let act = match what {
            "file" => return self.attach_to_agent_box(vec![with.into()], ctx),
            "quote" => return self.quote_to_agent(with.to_string(), ctx),
            "send" => {
                use crate::chat::composer::ComposerAction;
                use warpui::TypedActionView as _;
                return ctx.update_view(&self.agent_box, |agent_box, ctx| {
                    agent_box.insert_text(with, ctx);
                    agent_box.handle_action(&ComposerAction::Send, ctx);
                });
            }
            "back" => BlockAct::AskBack,
            "keep" => BlockAct::Back { undo: false },
            "undo" => BlockAct::Back { undo: true },
            _ => return,
        };
        if let Some(turn) = turn {
            self.act_on_agent_block(turn, act, ctx);
        }
    }

    /// What a click on the block of `turn` asks, however long ago it was.
    pub(crate) fn act_on_block(&mut self, turn: u64, act: SuggestAct, ctx: &mut ViewContext<Self>) {
        let live = self.suggestion.as_ref().is_some_and(|card| card.turn == turn);
        if live && !matches!(act, SuggestAct::Details | SuggestAct::Steps(_) | SuggestAct::StopJob(_)) {
            self.act_on_suggestion(act, ctx);
            return;
        }
        let Some(card) = self.card_of(turn).filter(|card| card.can(act)) else {
            return;
        };
        match act {
            SuggestAct::Details => card.whole = !card.whole,
            SuggestAct::Steps(at) => match card.opened.iter().position(|open| *open == at) {
                Some(open) => drop(card.opened.remove(open)),
                None => card.opened.push(at),
            },
            SuggestAct::Edit => {
                let command = card.command().unwrap_or_default().to_string();
                ctx.update_view(&self.command_editor, |editor, ectx| editor.set_text(&command, ectx));
                self.ensure_command_input_focused(ctx);
            }
            SuggestAct::Undo if card.stage == Stage::Written => self.write_suggestion(turn, false, ctx),
            SuggestAct::Undo => self.undo_work(turn, ctx),
            SuggestAct::StopJob(at) => self.stop_job(turn, at, ctx),
            SuggestAct::Do => self.do_suggestion(turn, ctx),
            _ => {}
        }
        ctx.notify();
    }

    fn do_suggestion(&mut self, turn: u64, ctx: &mut ViewContext<Self>) {
        let Some(card) = self.agent_did.get(turn).map(|one| &one.card) else {
            return;
        };
        let failed = card.block.as_ref().map(|(_, command)| command.clone());
        let run = match card.stage {
            Stage::Ready => {
                let again = failed.filter(|_| card.runs_again() && card.changes().is_empty());
                card.command().map(str::to_string).or(again)
            }
            Stage::Written => failed,
            Stage::Trouble(_) => {
                let (words, files) = (card.words.clone(), card.files.clone());
                let block = card.block.as_ref().map(|(block, _)| *block);
                // The new try takes its place.
                self.agent_did.take(turn);
                self.rebuild_height_index(ctx);
                match (words, block) {
                    (Some(words), _) => self.ask_again(words, files, ctx),
                    (None, Some(block)) => self.suggest_fix(block, false, ctx),
                    (None, None) => {}
                }
                return;
            }
            _ => return,
        };
        match run {
            // Typed keys belong to what runs now.
            Some(_) if self.model.read(ctx, |model, _| model.is_command_running()) => {}
            Some(command) => self.submit_shell_command_inner(command, ctx),
            None => self.write_suggestion(turn, true, ctx),
        }
    }

    /// Turns down what the agent wants, or stops it; what it did until then
    /// is kept. Else the card goes.
    fn close_suggestion(&mut self, ctx: &mut ViewContext<Self>) {
        if self.suggestion.as_ref().is_some_and(|card| card.want().is_some()) {
            self.answer_want(SuggestAct::Close, ctx);
            return;
        }
        if let Some(card) = &mut self.suggestion {
            if card.stage == Stage::Looking && card.quiet {
                // Nobody asked for it: no block is left of it.
                #[cfg(not(target_family = "wasm"))]
                card.stop.now();
                self.suggestion = None;
                self.rebuild_height_index(ctx);
            } else if card.stage == Stage::Looking {
                self.stop_and_settle(ctx);
            } else if card.leads() {
                // Its team goes on, and so does the block it becomes.
                card.hid = true;
                self.settle(ctx);
            } else {
                #[cfg(not(target_family = "wasm"))]
                card.stop.leave();
                self.suggestion = None;
                self.rebuild_height_index(ctx);
            }
        }
        self.ensure_command_input_focused(ctx);
        ctx.notify();
    }

    /// The agent at work is stopped, and its card becomes a block that says
    /// so.
    pub(crate) fn stop_and_settle(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(card) = &mut self.suggestion else {
            return;
        };
        #[cfg(not(target_family = "wasm"))]
        card.stop.now();
        card.stage = Stage::Stopped;
        self.settle(ctx);
    }

    /// The card above the command line takes its place among the blocks. Its
    /// turn, by which it is found there.
    pub(crate) fn settle(&mut self, ctx: &mut ViewContext<Self>) -> Option<u64> {
        let mut card = self.suggestion.take()?;
        if card.turn == 0 {
            self.suggestion_turns += 1;
            card.turn = self.suggestion_turns;
        }
        (card.quiet, card.small) = (false, false);
        // A short change shows at once.
        card.whole = !card.is_long();
        let turn = card.turn;
        let took_ms = card.began.map(|began| began.elapsed().as_millis() as u64);
        self.agent_did.add(Settled { card, at_ms: now_ms(), took_ms });
        self.rebuild_height_index(ctx);
        self.keep_blocks();
        self.follow_output_if_auto_scroll(ctx);
        ctx.notify();
        Some(turn)
    }

    /// A command was started: what the agent did last is history now. An
    /// agent at work goes on beside it.
    pub(crate) fn command_starts_beside_suggestion(&mut self) {
        self.agent_did.fresh = false;
        self.quote_bar = None;
        let Some(card) = &mut self.suggestion else {
            return;
        };
        let asked = card.stage == Stage::Looking && (card.works || card.words.is_some());
        if card.stage == Stage::Asking || asked || card.leads() {
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        match card.stage {
            Stage::Looking => card.stop.now(),
            _ => card.stop.leave(),
        }
        self.suggestion = None;
    }

    /// The blocks in `visible` rows, drawn.
    pub(crate) fn agent_block_elements(
        &self,
        visible: &[VisibleEntry],
        ctx: &BlockRenderContext<'_>,
        running: bool,
    ) -> HashMap<usize, Box<dyn Element>> {
        let at_hand = match self.suggestion_shown() {
            Some(_) => None,
            None => self.agent_did.at_hand().map(|one| one.card.turn),
        };
        let mut elements = HashMap::new();
        for entry in visible {
            let VisibleEntryKind::AgentBlock { agent_block_id: row } = entry.kind else {
                continue;
            };
            let Some(turn) = turn_of(row) else {
                continue;
            };
            let live = self.suggestion.as_ref().filter(|card| card.turn == turn && card.is_live());
            let settled = self.agent_did.get(turn).map(|one| (&one.card, one.took_ms));
            let Some((card, took_ms)) = live.map(|card| (card, None)).or(settled) else {
                continue;
            };
            let scroll = self.suggestion_scroll.clone();
            let keys = at_hand == Some(turn);
            let card = Card { card, ctx, field: &self.agent_box, scroll, running, on: Some(turn), keys };
            elements.insert(row, card.block(took_ms, Some(&self.agent_show)));
        }
        elements
    }

    /// The card of `turn`, above the command line or among the blocks.
    fn card_of(&mut self, turn: u64) -> Option<&mut Suggestion> {
        if self.suggestion.as_ref().is_some_and(|card| card.turn == turn) {
            return self.suggestion.as_mut();
        }
        self.agent_did.get_mut(turn).map(|one| &mut one.card)
    }

    /// Every block's row, for the list's heights. That of an agent at work
    /// is the last, whatever is run beside it.
    pub(crate) fn agent_did_rows(&self) -> impl Iterator<Item = (usize, f32, i64)> + '_ {
        let live = self.suggestion.as_ref().filter(|card| card.is_live());
        self.agent_did.rows().chain(live.map(|card| (row_of(card.turn), LIVE, i64::MAX)))
    }

    /// Whether `chat` is the agent that answers here, or led `team` from here.
    pub(crate) fn holds_agent(&self, chat: uuid::Uuid, team: Option<&str>) -> bool {
        self.agent_did.seen().chain(self.suggestion.as_ref()).any(|card| {
            card.work.at.is_some_and(|(at, _)| at == chat) || card.crews.iter().any(|crew| Some(crew.team.as_str()) == team)
        })
    }
}

fn now_ms() -> i64 {
    let since = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

#[cfg(target_family = "wasm")]
impl TerminalView {
    pub(crate) fn open_ask(&mut self, _: &mut ViewContext<Self>) {}
    pub(crate) fn act_on_team(&mut self, _: TeamAct, _: &mut ViewContext<Self>) {}
    pub(crate) fn ask_words(&mut self, _: String, _: &mut ViewContext<Self>) {}
    fn ask_again(&mut self, _: String, _: Vec<std::path::PathBuf>, _: &mut ViewContext<Self>) {}
    pub(crate) fn suggest_fix(&mut self, _: usize, _: bool, _: &mut ViewContext<Self>) {}
    fn write_suggestion(&mut self, _: u64, _: bool, _: &mut ViewContext<Self>) {}
    fn undo_work(&mut self, _: u64, _: &mut ViewContext<Self>) {}
    pub(crate) fn keep_blocks(&self) {}
    pub(crate) fn refresh_changed_files(&mut self, _: &mut ViewContext<Self>) {}
    pub(crate) fn load_blocks(&mut self, _: &mut ViewContext<Self>) {}
    fn answer_want(&mut self, _: SuggestAct, _: &mut ViewContext<Self>) {}
    fn stop_job(&mut self, _: u64, _: usize, _: &mut ViewContext<Self>) {}
}

#[cfg(not(target_family = "wasm"))]
mod asking {
    use std::path::PathBuf;
    use std::time::Duration;

    use dragent_agent::attachments::MessageAttachment;
    use warpui::{ReadModel, UpdateModel, UpdateView, ViewContext};
    use web_time::Instant;

    use dragent_host::chat::Answers;

    use super::{Stage, SuggestAct, Suggestion, TeamAct, TerminalView};
    use crate::agent::attachments::LoadedAttachment;
    use crate::agent::terminal_helper::{self, Ask, Failure, News, Note, Reply};
    use crate::chat::workers::Standing;
    use crate::teams::crew::Crews;
    use crate::terminal::suggestion::story::Added;
    use crate::terminal::suggestion::{change, settled};
    use crate::terminal::suggestion::work::{Undo, Want, Wanted};

    /// What an ask is about.
    #[derive(Default)]
    struct About {
        words: Option<String>,
        failures: Vec<Failure>,
        images: Vec<MessageAttachment>,
        files: Vec<PathBuf>,
        /// The words are a command of the agent's own.
        bare: bool,
    }

    /// The agent may do more than suggest.
    fn works() -> bool {
        use dragent_agent::autonomy::TerminalAccess;
        let agent = terminal_helper::agent();
        agent.is_some_and(|agent| terminal_helper::access_of(agent.command_key()) != TerminalAccess::ReadOnly)
    }

    /// What was picked in `want`, as the agent takes it.
    fn picked(want: &Want) -> Reply {
        let Wanted::Know(all) = &want.what else {
            return Reply::Form(None);
        };
        // Choices of the agent's own: the one picked is the whole answer.
        if let [asked] = &all[..] {
            if asked.field.is_empty() {
                let choice = asked.given.as_ref().and_then(|given| given.first());
                return choice.map_or(Reply::Form(None), |choice| Reply::Choice(choice.clone()));
            }
        }
        let given = all.iter().filter_map(|asked| Some((asked.field.clone(), asked.given.clone()?)));
        let answers: Answers = given.filter(|(_, given)| !given.is_empty()).collect();
        Reply::Form(Some(answers).filter(|answers| !answers.is_empty()))
    }

    /// After this long a tab's next question is a new matter; so it is once
    /// the terminal was cleared.
    const OLD: Duration = Duration::from_secs(12 * 60 * 60);

    impl TerminalView {
        /// Opens the card's field, or goes to it.
        pub(crate) fn open_ask(&mut self, ctx: &mut ViewContext<Self>) {
            if self.is_remote || self.is_builtin_agent_tab() || !crate::settings::AppSettings::global().agent.terminal_agent.enabled {
                return;
            }
            // What it looks at by itself gives way to the person.
            let shown = self.suggestion_shown().filter(|card| !(card.quiet && card.stage == Stage::Looking));
            if shown.is_none() {
                let stage = match terminal_helper::of(self.pane_uuid, &self.cwd(ctx), true) {
                    Ok(_) => Stage::Asking,
                    Err(why) => Stage::Trouble(why),
                };
                self.show_suggestion(Suggestion::new(terminal_helper::agent(), stage), ctx);
            }
            if let Some(card) = &mut self.suggestion {
                card.small = false;
            }
            self.take_attached_into_agent_box(ctx);
            self.learn_agent_commands(ctx);
            self.refresh_agent_box(ctx);
            ctx.update_view(&self.agent_box, |agent_box, ctx| agent_box.focus(ctx));
            self.follow_output_if_auto_scroll(ctx);
            ctx.notify();
        }

        /// Why nobody can be asked, over what the person wrote.
        pub(crate) fn say_agent_cannot(&mut self, why: String, ctx: &mut ViewContext<Self>) {
            self.show_suggestion(Suggestion::new(terminal_helper::agent(), Stage::Trouble(why)), ctx);
        }

        fn show_suggestion(&mut self, card: Suggestion, ctx: &mut ViewContext<Self>) {
            match &self.suggestion {
                Some(before) if before.stage == Stage::Looking && !before.quiet => self.stop_and_settle(ctx),
                Some(before) if before.stage == Stage::Looking => before.stop.now(),
                // Its team is handed on to this one.
                Some(before) if before.leads() => drop(self.settle(ctx)),
                Some(before) => before.stop.leave(),
                None => {}
            }
            self.suggestion = Some(card);
            self.refresh_agent_box(ctx);
            self.follow_output_if_auto_scroll(ctx);
            ctx.notify();
        }

        /// Asks what puts the failed command of `block` right. `quiet`: by
        /// itself, so only what is found shows.
        pub(crate) fn suggest_fix(&mut self, block: usize, quiet: bool, ctx: &mut ViewContext<Self>) {
            let Some(shown) = self.build_block_snapshot(block, ctx) else {
                return;
            };
            // What was found by itself is of an earlier command. What the
            // person asked for stays.
            if quiet && self.suggestion.as_ref().is_some_and(|card| !card.quiet) {
                return;
            }
            let card = Suggestion {
                block: Some((block, shown.command.clone())),
                quiet,
                small: quiet && !crate::settings::AppSettings::global().agent.auto_fix_on_failure,
                works: !quiet && works(),
                ..Suggestion::new(terminal_helper::agent(), Stage::Looking)
            };
            self.show_suggestion(card, ctx);
            self.suggestion_told = Some(block);
            self.ask_agent(About { failures: vec![Failure::of(&shown, None, false)], ..About::default() }, ctx);
        }

        /// Asks what the person wrote, along with what the terminal shows.
        pub(crate) fn ask_words(&mut self, words: String, ctx: &mut ViewContext<Self>) {
            self.ask_again(words, Vec::new(), ctx);
        }

        pub(super) fn ask_again(&mut self, words: String, files: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
            self.ask_note(Note { id: uuid::Uuid::new_v4(), words, files, steer: true }, ctx);
        }

        pub(crate) fn ask_note(&mut self, note: Note, ctx: &mut ViewContext<Self>) {
            if self.suggestion.as_ref().is_some_and(Suggestion::is_working) {
                self.say_meanwhile(note, ctx);
                return;
            }
            let bare = note.files.is_empty() && self.is_agents_command(&note.words, ctx);
            let Note { words, files: with, .. } = note;
            let asked = self.suggestion.as_ref().filter(|card| with.is_empty() && card.stop.task().is_some());
            let asked = asked.and_then(|card| card.open_ask()).map(|(team, ask)| (team.to_string(), ask.id));
            if let Some((team, ask)) = asked {
                // The lead waits for just this.
                self.act_on_team(TeamAct::Tell { team, ask, words }, ctx);
                self.ensure_command_input_focused(ctx);
                return;
            }
            let (mut images, mut files) = (Vec::new(), Vec::new());
            for attached in std::mem::take(&mut self.pending_attachments) {
                match attached {
                    LoadedAttachment::Image(image) => images.push(image),
                    LoadedAttachment::Text { name, content, .. } => files.push((name, content)),
                }
            }
            let mut told: Vec<Failure> = std::mem::take(&mut self.attached_blocks)
                .iter()
                .map(|block| Failure::of(&block.snapshot, None, false))
                .collect();
            // The last command, unless the agent has seen it.
            let last = self.model.read(ctx, |model, _| {
                model.with_core(|core| {
                    core.blocks().blocks().iter().rev().find(|block| block.completion.is_some()).map(|block| block.id)
                })
            });
            // A command of the agent's own is not about the terminal.
            if let Some(last) = last.filter(|last| !bare && told.is_empty() && self.suggestion_told != Some(*last)) {
                told.extend(self.build_block_snapshot(last, ctx).map(|shown| Failure::of(&shown, None, false)));
                self.suggestion_told = Some(last);
            }
            // What was found unasked, and is written back to, came first.
            match self.suggestion.as_ref().map(|card| card.stage == Stage::Ready && !card.small) {
                Some(true) => drop(self.settle(ctx)),
                _ => self.suggestion = None,
            }
            let pictures = images.iter().filter_map(|image: &MessageAttachment| image.source_path.clone());
            let card = Suggestion {
                words: Some(words.clone()),
                files: with.iter().cloned().chain(pictures).collect(),
                block: self.agent_did.at_hand().and_then(|one| one.card.block.clone()),
                works: works(),
                ..Suggestion::new(terminal_helper::agent(), Stage::Looking)
            };
            self.show_suggestion(card, ctx);
            let words = crate::agent::attachments::inline_text_files(&words, &files);
            let about = About { words: Some(words), failures: told, images, files: with, bare };
            self.ask_agent(about, ctx);
            self.ensure_command_input_focused(ctx);
        }

        fn ask_agent(&mut self, about: About, ctx: &mut ViewContext<Self>) {
            // After a restart the last block says when that was.
            let last = self.agent_did.last().map(|one| super::now_ms().saturating_sub(one.at_ms) as u128);
            let since = self.suggestion_asked_at.map(|at| at.elapsed().as_millis()).into_iter().chain(last).min();
            let anew = std::mem::take(&mut self.agent_did.cleared) || since.is_none_or(|since| since > OLD.as_millis());
            self.suggestion_asked_at = Some(Instant::now());
            self.suggestion_turns += 1;
            let turn = self.suggestion_turns;
            let (crews, jobs) = if anew { Default::default() } else { self.agent_did.hand_on() };
            let leads = !crews.is_empty();
            let About { words, failures, images, files, bare } = about;
            let ask = Ask { pane: self.pane_uuid, folder: self.cwd(ctx), words, failures, images, files, bare, anew, jobs, leads };
            let Some(card) = &mut self.suggestion else {
                return;
            };
            (card.turn, card.began, card.crews) = (turn, Some(Instant::now()), crews);
            let (stop, alone) = (card.stop.clone(), !card.works);
            let (tx, rx) = async_channel::unbounded();
            crate::bg::detach(move || {
                let over = tx.clone();
                let tell = move |news| drop(tx.send_blocking(news));
                match alone {
                    true => drop(over.send_blocking(News::Over(terminal_helper::suggest(ask, &stop, tell)))),
                    false => terminal_helper::work(ask, &stop, tell),
                }
                stop.finish();
                drop(over.send_blocking(News::End));
            });
            ctx.spawn_stream_local(rx, move |view, news, ctx| view.hear(turn, news, ctx), |_, _| {});
            // It stands among the commands from now on.
            self.rebuild_height_index(ctx);
            self.refresh_agent_box(ctx);
            self.follow_output_if_auto_scroll(ctx);
            ctx.notify();
        }

        pub(crate) fn hear(&mut self, turn: u64, news: News, ctx: &mut ViewContext<Self>) {
            let newest = turn == self.suggestion_turns;
            let news = match news {
                News::Stands(chat) => {
                    if newest {
                        self.agent_chat_stands(*chat, ctx);
                    }
                    return ctx.notify();
                }
                News::GaveBack(waiting) => {
                    self.agent_gave_back(waiting, ctx);
                    return ctx.notify();
                }
                News::End => {
                    if newest {
                        self.nothing_waits();
                    }
                    // It was only held for what waited, which was taken out.
                    let held = self.suggestion.as_mut().filter(|card| card.turn == turn && card.stage == Stage::Looking);
                    if let Some(card) = held.filter(|card| card.answer.is_some()) {
                        card.stage = Stage::Ready;
                        self.settle(ctx);
                    }
                    self.refresh_agent_box(ctx);
                    return ctx.notify();
                }
                news => news,
            };
            let more = newest && self.agent_has_more();
            let free = self.suggestion.as_ref().is_none_or(|card| card.quiet);
            let busy = matches!(&news, News::At(work) if work.busy);
            if busy && free && self.agent_did.get(turn).is_some_and(|one| one.card.stage == Stage::Ready) {
                // It took something up again by itself: back to where it works.
                self.suggestion = self.agent_did.take(turn).map(|one| one.card);
                self.rebuild_height_index(ctx);
            }
            let above = self.suggestion.as_ref().is_some_and(|card| card.turn == turn);
            let Some(card) = self.card_of(turn) else {
                return;
            };
            let stage = card.stage.clone();
            let waited = card.want().is_some();
            let changed = card.work.edited.len();
            match news {
                News::At(work) => {
                    let undone = card.work.undo == Undo::Done;
                    card.work = work;
                    if undone && !card.work.busy {
                        card.work.undo = Undo::Done;
                    }
                    if above && card.work.busy && card.stage == Stage::Ready {
                        (card.stage, card.answer) = (Stage::Looking, None);
                    }
                    if card.want().is_some() && !waited {
                        // Never on one line, or behind the list of steps.
                        (card.small, card.whole) = (false, false);
                    }
                }
                News::Said { words, anew } => {
                    card.work.say(&words, anew);
                    return ctx.notify();
                }
                News::TookUp { words, files } => {
                    let (steps, said) = (card.work.steps.len(), card.work.said.len());
                    card.added.push(Added { steps, said, words, files });
                    if card.stage == Stage::Looking {
                        card.answer = None;
                    }
                }
                News::Stands(_) | News::GaveBack(_) | News::End => {}
                // Stopped by the person: how it ended is no news.
                News::Over(_) if card.stage == Stage::Stopped => {}
                News::Over(Ok(answer)) => {
                    if let Some(last) = card.work.said.last_mut().filter(|_| !card.works) {
                        last.text = answer.offer.text.clone();
                    }
                    card.answer = Some(answer);
                    // It goes on with what waits for it.
                    if !(more && above) {
                        card.stage = Stage::Ready;
                    }
                }
                News::Over(Err(why)) => card.stage = Stage::Trouble(why),
            }
            card.work.at = card.work.at.or(card.stop.at());
            let over = card.stage != Stage::Looking;
            let wrote = card.works && (over || card.work.edited.len() != changed);
            // Found nothing by itself: that is one line, never a whole card.
            card.small |= card.quiet && matches!(card.stage, Stage::Trouble(_));
            let nothing = !card.shows();
            let moved = card.stage != stage || card.want().is_some() != waited;
            let done = above && over && !card.quiet;
            // While its team works its card stays where one works.
            let leads = card.stage == Stage::Ready && card.leads();
            if nothing {
                self.suggestion = None;
            } else if done && !leads {
                self.settle(ctx);
            } else if !above {
                self.keep_blocks();
            }
            if moved {
                self.refresh_agent_box(ctx);
                self.follow_output_if_auto_scroll(ctx);
            }
            if wrote {
                self.refresh_changed_files(ctx);
            }
            ctx.notify();
        }

        /// How the teams stand that agents of this terminal lead. The card of
        /// one at work stands above the command line, until its team is done.
        pub(crate) fn show_crews(&mut self, crews: &Crews, ctx: &mut ViewContext<Self>) {
            let all = || crews.values().flatten();
            let mut news = false;
            for card in self.agent_did.cards().chain(self.suggestion.as_mut()) {
                news |= card.hear_of_crews(all());
            }
            for (chat, crew) in crews.iter().flat_map(|(chat, led)| led.iter().map(move |crew| (chat, crew))) {
                let holds = |card: &mut Suggestion| card.crews.iter().any(|known| known.team == crew.team);
                if !crew.running || self.agent_did.cards().chain(self.suggestion.as_mut()).any(holds) {
                    continue;
                }
                let led = |card: &&mut Suggestion| card.work.at.is_some_and(|(at, _)| at == *chat);
                let newest = self.agent_did.cards().chain(self.suggestion.as_mut()).rev().find(led);
                if let Some(card) = newest {
                    card.crews.push(crew.clone());
                    news = true;
                }
            }
            if !news {
                return;
            }
            for card in self.agent_did.cards().chain(self.suggestion.as_mut()).filter(|card| !card.crews.is_empty()) {
                card.stop.team_works(card.leads());
            }
            if self.suggestion.as_ref().is_none_or(|card| card.quiet) {
                let works = |card: &&mut Suggestion| card.leads() && !card.hid && card.stage == Stage::Ready;
                let turn = self.agent_did.cards().rev().find(works).map(|card| card.turn);
                if let Some(turn) = turn {
                    self.suggestion = self.agent_did.take(turn).map(|one| one.card);
                    self.rebuild_height_index(ctx);
                    self.refresh_agent_box(ctx);
                }
            }
            if self.suggestion.as_ref().is_some_and(|card| card.stage == Stage::Ready && !card.quiet && !card.leads()) {
                self.settle(ctx);
            }
            self.keep_blocks();
            self.follow_output_if_auto_scroll(ctx);
            ctx.notify();
        }

        /// What the person decided for a team. It shows at once; the team's
        /// own news puts it right should it not have arrived.
        pub(crate) fn act_on_team(&mut self, act: TeamAct, ctx: &mut ViewContext<Self>) {
            use crate::workspace::{team_place::TeamPlaceAction, WorkspaceAction};
            let mut crews = self.agent_did.cards().chain(self.suggestion.as_mut()).flat_map(|card| &mut card.crews);
            let mut open = None;
            match &act {
                TeamAct::Allow { team, task, .. } => {
                    let mut workers = crews.filter(|crew| crew.team == *team).flat_map(|crew| &mut crew.workers);
                    if let Some(worker) = workers.find(|worker| worker.task == *task) {
                        (worker.standing, worker.asks) = (Standing::Working, None);
                        worker.doing.clear();
                        open = Some(TeamPlaceAction::Worker { session: worker.session.clone(), folder: worker.folder.clone() });
                    }
                }
                TeamAct::Tell { team, ask, .. } => {
                    let asks = crews.find(|crew| crew.team == *team).map(|crew| &mut crew.asks);
                    if let Some(asked) = asks.and_then(|asks| asks.iter_mut().find(|asked| asked.id == *ask)) {
                        asked.open = false;
                    }
                }
            }
            let (tx, rx) = async_channel::bounded(1);
            let told = act.clone();
            crate::bg::detach(move || {
                drop(tx.send_blocking(match &told {
                    TeamAct::Allow { team, task, allow } => crate::teams::answer_worker(team, task, *allow),
                    TeamAct::Tell { team, ask, words } => crate::teams::answer_lead(team, *ask, words),
                }))
            });
            ctx.spawn(async move { rx.recv().await }, move |view, done, ctx| {
                let Ok(Err(why)) = done else {
                    return;
                };
                log::info!("[helper] couldn't answer a team from the terminal: {why}");
                match (act, open) {
                    // Not a yes or no question: the person sees it for themselves.
                    (_, Some(open)) => ctx.dispatch_typed_action(&WorkspaceAction::TeamPlace(open)),
                    // Nothing the person wrote is lost.
                    (TeamAct::Tell { words, .. }, _) => {
                        view.put_in_agent_box(&words, Vec::new(), ctx);
                    }
                    _ => {}
                }
                ctx.notify();
            });
            ctx.notify();
        }

        /// Writes the blocks down, so that they are there after a restart.
        pub(crate) fn keep_blocks(&self) {
            if !self.is_remote {
                settled::save(self.pane_uuid, self.agent_did.kept());
            }
        }

        /// The blocks this tab had before the app was started again.
        pub(crate) fn load_blocks(&mut self, ctx: &mut ViewContext<Self>) {
            self.load_agent_draft(ctx);
            let pane = self.pane_uuid;
            let (tx, rx) = async_channel::bounded(1);
            crate::bg::detach(move || drop(tx.send_blocking(settled::load(pane))));
            ctx.spawn(async move { rx.recv().await }, move |view, kept, ctx| {
                let Some(kept) = kept.ok().filter(|kept| !kept.is_empty() && view.pane_uuid == pane) else {
                    return;
                };
                let turns = &mut view.suggestion_turns;
                view.agent_did.restore(kept, || {
                    *turns += 1;
                    *turns
                });
                view.rebuild_height_index(ctx);
                view.follow_output_if_auto_scroll(ctx);
                ctx.notify();
            });
        }

        pub(crate) fn refresh_changed_files(&mut self, ctx: &mut ViewContext<Self>) {
            let folder = self.git_repo_status.read(ctx, |model, _| model.cwd.clone());
            ctx.update_model(&self.git_repo_status, |model, mctx| model.refresh_bypass_throttle(folder, mctx));
        }

        /// The person writes while the agent works: to what it asks, or to
        /// what it does.
        fn say_meanwhile(&mut self, note: Note, ctx: &mut ViewContext<Self>) {
            let Some(card) = &mut self.suggestion else {
                return;
            };
            let (turn, waits) = (card.turn, card.want().is_some() && note.files.is_empty());
            match card.work.wants.first_mut().filter(|_| waits) {
                Some(want) => match want.say(&note.words) {
                    Some(true) => self.send_want(None, ctx),
                    Some(false) => {}
                    // Not that, but this.
                    None => {
                        let choice = want.refuse.clone();
                        self.send_want(Some(Reply::Instead { choice, words: note.words }), ctx);
                    }
                },
                None => self.tell_agent(turn, note, ctx),
            }
            self.ensure_command_input_focused(ctx);
            ctx.notify();
        }

        /// What the person decided about what the agent waits for.
        pub(super) fn answer_want(&mut self, act: SuggestAct, ctx: &mut ViewContext<Self>) {
            let Some(card) = &mut self.suggestion else {
                return;
            };
            if card.want().is_none() {
                return;
            }
            let Some(want) = card.work.wants.first_mut() else {
                return;
            };
            let reply = match act {
                SuggestAct::Pick(at) => match want.answer(Some(at)) {
                    true => None,
                    false => return ctx.notify(),
                },
                SuggestAct::Do if want.allow.is_none() => match want.answer(None) {
                    true => None,
                    false => return ctx.notify(),
                },
                SuggestAct::Close => Some(match &want.refuse {
                    Some(no) if want.allow.is_some() => Reply::Choice(no.clone()),
                    _ => Reply::Form(None),
                }),
                _ => {
                    if let (SuggestAct::Always, Wanted::Run { always: Some(rule), .. }) = (act, &want.what) {
                        terminal_helper::rules::allow(rule.clone());
                    }
                    if act == SuggestAct::AllowAll {
                        card.stop.allow_all();
                    }
                    want.allow.clone().map(Reply::Choice)
                }
            };
            self.send_want(reply, ctx);
            // What waits behind it is allowed with it.
            while act == SuggestAct::AllowAll {
                let next = self.suggestion.as_ref().and_then(|card| card.want()?.allow.clone());
                match next {
                    Some(allow) => self.send_want(Some(Reply::Choice(allow)), ctx),
                    None => break,
                }
            }
        }

        /// Answers what is first in line; `None`: with what was picked.
        fn send_want(&mut self, reply: Option<Reply>, ctx: &mut ViewContext<Self>) {
            let Some(card) = &mut self.suggestion else {
                return;
            };
            if card.work.wants.is_empty() {
                return;
            }
            let want = card.work.wants.remove(0);
            let reply = reply.unwrap_or_else(|| picked(&want));
            if let Some(task) = card.stop.task() {
                crate::bg::detach(move || terminal_helper::choose(&task, &want.id, reply));
            }
            card.whole = false;
            self.refresh_agent_box(ctx);
            ctx.notify();
        }

        /// Puts back what the agent changed.
        pub(super) fn undo_work(&mut self, turn: u64, ctx: &mut ViewContext<Self>) {
            let folder = self.cwd(ctx);
            let Some(card) = self.card_of(turn) else {
                return;
            };
            let Some((chat, from)) = card.work.at else {
                return;
            };
            let before = card.stage.clone();
            card.stage = Stage::Writing;
            let (tx, rx) = async_channel::bounded(1);
            crate::bg::detach(move || drop(tx.send_blocking(terminal_helper::undo(&folder, chat, from))));
            ctx.spawn(async move { rx.recv().await }, move |view, done, ctx| {
                if let Some(card) = view.card_of(turn) {
                    card.stage = match done {
                        Ok(Err(why)) => Stage::Trouble(why),
                        _ => {
                            card.work.undo = Undo::Done;
                            before
                        }
                    };
                }
                view.keep_blocks();
                view.refresh_changed_files(ctx);
                ctx.notify();
            });
            ctx.notify();
        }

        pub(super) fn stop_job(&mut self, turn: u64, at: usize, ctx: &mut ViewContext<Self>) {
            let folder = self.cwd(ctx);
            let Some(card) = self.card_of(turn) else {
                return;
            };
            if let (Some(job), Some((chat, _))) = (card.work.jobs.get(at), card.work.at) {
                let job = job.id.clone();
                crate::bg::detach(move || terminal_helper::end_job(&folder, chat, job));
            }
        }

        /// Writes the change, or puts the files back (`forward` false).
        pub(super) fn write_suggestion(&mut self, turn: u64, forward: bool, ctx: &mut ViewContext<Self>) {
            let Some(card) = self.card_of(turn) else {
                return;
            };
            card.stage = Stage::Writing;
            let changes = card.changes().to_vec();
            let (tx, rx) = async_channel::bounded(1);
            crate::bg::detach(move || {
                drop(tx.send_blocking(if forward { change::apply(&changes) } else { change::undo(&changes) }))
            });
            ctx.spawn(async move { rx.recv().await }, move |view, done, ctx| {
                if let Some(card) = view.card_of(turn) {
                    card.stage = match done {
                        Ok(Err(why)) => Stage::Trouble(why),
                        _ if forward => Stage::Written,
                        _ => Stage::Ready,
                    };
                }
                view.keep_blocks();
                view.refresh_changed_files(ctx);
                ctx.notify();
            });
            ctx.notify();
        }
    }
}
