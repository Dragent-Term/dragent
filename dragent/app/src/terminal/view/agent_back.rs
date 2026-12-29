//! Going back to before what was asked of a terminal's agent: the
//! conversation forgets it and all after it, the agent's files are kept or
//! put back, and the words and files are in the message box again. The
//! commands the person ran stay as they are.

use dragent_host::chat::UndoFile;
use warpui::ViewContext;

use super::actions::BlockAct;
use super::TerminalView;
use crate::chat::tab::picture_host::in_background;
use crate::i18n::translate;

/// The question under a block, whether to go back to before it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Back {
    pub turn: u64,
    pub how: How,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum How {
    /// What the agent changed is being looked up.
    Looking,
    Ask(Vec<UndoFile>),
    Going,
    /// Why it can't be done. `afresh`: a new conversation is the way on.
    No {
        why: String,
        afresh: bool,
    },
}

/// What this asks of the agent's chat.
#[cfg(not(target_family = "wasm"))]
pub(super) use crate::agent::terminal_helper::back as host;

#[cfg(target_family = "wasm")]
pub(super) mod host {
    use std::path::Path;

    use dragent_host::chat::UndoFile;
    use uuid::Uuid;

    use crate::chat::from_events::Conversation;

    /// The agent is on the computer the terminal is on.
    fn elsewhere<T>() -> Result<T, String> {
        Err(crate::i18n::translate(
            "terminal.block.elsewhere",
            "Do this on the computer the agent works on.",
        ))
    }
    pub fn undoable(_: &Path, _: Uuid, _: Uuid) -> Result<Vec<UndoFile>, String> {
        elsewhere()
    }
    pub fn go_back(_: &Path, _: Uuid, _: Uuid, _: bool) -> Result<(), String> {
        elsewhere()
    }
    pub fn read(
        _: &Path,
        _: &str,
        _: Uuid,
        _: Uuid,
        _: Option<Uuid>,
    ) -> Result<Conversation, String> {
        elsewhere()
    }
    pub fn page(_: &Path, _: Uuid, _: Uuid) -> Result<String, String> {
        elsewhere()
    }
}

impl TerminalView {
    pub(super) fn back_act(&mut self, turn: u64, act: BlockAct, ctx: &mut ViewContext<Self>) {
        let going = self
            .agent_show
            .back
            .as_ref()
            .is_some_and(|back| back.how == How::Going);
        match act {
            _ if going => {}
            BlockAct::AskBack
                if self
                    .agent_show
                    .back
                    .as_ref()
                    .is_some_and(|back| back.turn == turn) =>
            {
                self.agent_show.back = None
            }
            BlockAct::AskBack => self.ask_back(turn, ctx),
            BlockAct::Stay => self.agent_show.back = None,
            BlockAct::Back { undo } => self.go_back_to(turn, undo, ctx),
            BlockAct::Afresh => {
                self.agent_show.back = None;
                self.agent_did.cleared = true;
                self.say_again(turn, ctx);
            }
            _ => {}
        }
        ctx.notify();
    }

    /// Why nothing can be taken back now, in plain words.
    fn why_not_back(&self, turn: u64) -> Option<String> {
        let at = self.agent_card(turn)?.work.at.map(|(chat, _)| chat);
        let all = self.agent_did.seen().chain(self.suggestion.as_ref());
        let same: Vec<_> = all
            .filter(|card| card.work.at.map(|(chat, _)| chat) == at)
            .collect();
        // One that only just began doesn't know its chat yet.
        let new = self.suggestion.as_ref().is_some_and(|card| {
            card.stage == crate::terminal::suggestion::Stage::Looking && !card.quiet
        });
        if new || same.iter().any(|card| card.work.busy) {
            return Some(translate(
                "terminal.back.busy",
                "The agent is still working. Stop it first, then go back.",
            ));
        }
        same.iter().any(|card| card.leads()).then(|| {
            translate(
                "terminal.back.team",
                "Its team is still working. End the team first, then go back.",
            )
        })
    }

    fn ask_back(&mut self, turn: u64, ctx: &mut ViewContext<Self>) {
        let Some((chat, from)) = self.agent_card(turn).and_then(|card| card.work.at) else {
            return;
        };
        if let Some(why) = self.why_not_back(turn) {
            self.agent_show.back = Some(Back {
                turn,
                how: How::No { why, afresh: false },
            });
            return;
        }
        if self.agent_did.left_behind(turn) {
            let why = translate("terminal.back.earlier", "This is from an earlier conversation. The agent is in a newer one now, so it can't go back to here.");
            self.agent_show.back = Some(Back {
                turn,
                how: How::No { why, afresh: true },
            });
            return;
        }
        self.agent_show.back = Some(Back {
            turn,
            how: How::Looking,
        });
        let folder = self.folder_of(turn, ctx);
        in_background(
            ctx,
            move || host::undoable(&folder, chat, from),
            move |view, files, ctx| {
                let back = view.agent_show.back.as_mut();
                if let Some(back) =
                    back.filter(|back| back.turn == turn && back.how == How::Looking)
                {
                    // Without an answer the files are left as they are.
                    back.how = How::Ask(files.unwrap_or_else(|why| {
                        log::info!("[helper] couldn't look up what can be put back: {why}");
                        Vec::new()
                    }));
                    ctx.notify();
                }
            },
        );
    }

    fn go_back_to(&mut self, turn: u64, undo: bool, ctx: &mut ViewContext<Self>) {
        let Some((chat, to)) = self.agent_card(turn).and_then(|card| card.work.at) else {
            return;
        };
        if let Some(why) = self.why_not_back(turn) {
            self.agent_show.back = Some(Back {
                turn,
                how: How::No { why, afresh: false },
            });
            return;
        }
        self.agent_show.back = Some(Back {
            turn,
            how: How::Going,
        });
        let folder = self.folder_of(turn, ctx);
        in_background(
            ctx,
            move || host::go_back(&folder, chat, to, undo),
            move |view, gone, ctx| view.went_back_to(turn, undo, gone, ctx),
        );
    }

    pub(super) fn went_back_to(
        &mut self,
        turn: u64,
        undo: bool,
        gone: Result<(), String>,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Err(why) = gone {
            log::info!("[helper] couldn't go back in a terminal's conversation: {why}");
            self.agent_show.back = Some(Back {
                turn,
                how: How::No { why, afresh: true },
            });
            return ctx.notify();
        }
        self.agent_show.back = None;
        self.agent_show.chosen = None;
        self.agent_did.take_back(turn);
        // The agent saw the last command in what it forgot.
        self.suggestion_told = None;
        // What is asked next goes on from here, however long ago this was.
        self.suggestion_asked_at = Some(web_time::Instant::now());
        self.agent_did.cleared = false;
        self.rebuild_height_index(ctx);
        self.keep_blocks();
        if undo {
            self.refresh_changed_files(ctx);
        }
        self.say_again(turn, ctx);
        ctx.notify();
    }

    /// What was asked in block `turn` is in the message box again.
    fn say_again(&mut self, turn: u64, ctx: &mut ViewContext<Self>) {
        let Some(card) = self.agent_card(turn) else {
            return;
        };
        let (words, files) = (card.request_words(), card.files.clone());
        self.put_in_box(&words, files, ctx);
    }
}
