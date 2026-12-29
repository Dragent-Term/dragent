//! The agent in a terminal: one card right above the command line, with how
//! far its work is, what it did or suggests, what it wants to be allowed, and
//! a field to write to it in. The agent never writes among the output.

pub(crate) mod account;
pub mod allow;
pub(crate) mod back;
pub(crate) mod block;
pub(crate) mod card;
pub(crate) mod card_work;
pub mod crew;
pub mod change;
pub mod looks;
pub mod offer;
pub(crate) mod settled;
pub(crate) mod shown;
pub mod spoken;
pub mod story;
pub(crate) mod words;
pub mod work;

use change::{Change, Shown};
use crate::chat::workers::Crew;
use offer::{Offer, What};
use work::{Undo, Want, Wanted, Work};
use warpui::keymap::Keystroke;

use crate::terminal::view::actions::SuggestAct;
use crate::workspace::PromptAgent;

/// What came of asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub offer: Offer,
    /// The changes of `offer`, as they fit the files now.
    pub changes: Vec<Change>,
    /// Secrets that were kept from the agent.
    pub hidden: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Only its field: nothing was asked yet.
    Asking,
    /// The agent is at it.
    Looking,
    Ready,
    /// The change is being written, or put back.
    Writing,
    Written,
    /// The person stopped it.
    Stopped,
    /// Why there is no answer.
    Trouble(String),
}

pub struct Suggestion {
    pub agent: Option<PromptAgent>,
    pub stage: Stage,
    pub answer: Option<Answer>,
    /// What it does and did, while it works by itself.
    pub work: Work,
    /// The teams it leads.
    pub crews: Vec<Crew>,
    /// The person put it among the blocks while its team worked: it stays.
    pub hid: bool,
    /// It works by itself: it isn't only asked for a suggestion.
    pub works: bool,
    /// The failed command's block, and the command.
    pub block: Option<(usize, String)>,
    /// What the person asked last.
    pub words: Option<String>,
    /// The files the person sent along.
    pub files: Vec<std::path::PathBuf>,
    /// The person went back to before it: the agent knows nothing of it now.
    pub gone: bool,
    /// Nobody asked for it: the agent looked by itself.
    pub quiet: bool,
    /// Only one line until it is opened.
    pub small: bool,
    /// All of a long change shows.
    pub whole: bool,
    /// The steps that were opened, by the first of each row of them.
    pub opened: Vec<usize>,
    /// What the person said while it worked.
    pub added: Vec<story::Added>,
    /// Which ask this is; an answer to an earlier one is dropped.
    pub turn: u64,
    /// When the agent was asked.
    pub began: Option<web_time::Instant>,
    #[cfg(not(target_family = "wasm"))]
    pub stop: crate::agent::terminal_helper::Stop,
}

impl Suggestion {
    pub fn new(agent: Option<PromptAgent>, stage: Stage) -> Self {
        Self {
            agent,
            stage,
            answer: None,
            work: Work::default(),
            crews: Vec::new(),
            hid: false,
            works: false,
            block: None,
            words: None,
            files: Vec::new(),
            gone: false,
            quiet: false,
            small: false,
            whole: false,
            opened: Vec::new(),
            added: Vec::new(),
            turn: 0,
            began: None,
            #[cfg(not(target_family = "wasm"))]
            stop: Default::default(),
        }
    }

    /// Something of it is on the screen: also that the agent looks by
    /// itself, and that it found nothing. Only when it was stopped there is
    /// nothing to say.
    pub fn shows(&self) -> bool {
        !(self.quiet && matches!(&self.stage, Stage::Trouble(why) if why.is_empty()))
    }

    /// It stands among the commands already, as the last of them: what it
    /// says shows there while it says it. Only the way to steer it is above
    /// the command line.
    pub fn is_live(&self) -> bool {
        let at_it = self.stage == Stage::Looking || (self.stage == Stage::Ready && self.leads());
        at_it && !self.quiet && !self.small && self.turn != 0
    }

    /// The command it suggests, while it can be run.
    pub fn command(&self) -> Option<&str> {
        match &self.answer.as_ref().filter(|_| self.stage == Stage::Ready)?.offer.what {
            What::Run(command) => Some(command),
            _ => None,
        }
    }

    pub fn changes(&self) -> &[Change] {
        self.answer.as_ref().map_or(&[], |answer| &answer.changes)
    }

    /// What the agent waits for the person to allow or say.
    pub fn want(&self) -> Option<&Want> {
        self.work.wants.first().filter(|_| self.stage == Stage::Looking)
    }

    /// The agent is at it, and can be written to meanwhile.
    pub fn is_working(&self) -> bool {
        !self.quiet && self.stage == Stage::Looking
    }

    /// Its work is over; only what it left running goes on.
    fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Ready | Stage::Stopped | Stage::Trouble(_))
    }

    /// What its keys do now.
    pub fn can(&self, act: SuggestAct) -> bool {
        if self.gone {
            return false;
        }
        let ready = self.stage == Stage::Ready;
        if let Some(want) = self.want() {
            let asked = want.asked();
            return match act {
                SuggestAct::Do => match asked {
                    Some(asked) => asked.many,
                    None => want.allow.is_some(),
                },
                SuggestAct::AllowAll => want.allow.is_some(),
                SuggestAct::Always => matches!(&want.what, Wanted::Run { always: Some(_), .. }),
                SuggestAct::Pick(at) => asked.is_some_and(|asked| at < asked.options.len()),
                SuggestAct::Details => self.is_long(),
                SuggestAct::Send | SuggestAct::Ask | SuggestAct::Close => true,
                _ => false,
            };
        }
        match act {
            SuggestAct::Do if self.small => ready || matches!(self.stage, Stage::Trouble(_)),
            SuggestAct::Do => match self.stage {
                Stage::Ready => self.command().is_some() || !self.changes().is_empty() || self.runs_again(),
                Stage::Written => self.block.is_some(),
                Stage::Trouble(_) => self.block.as_ref().is_some_and(|(block, _)| *block != usize::MAX) || self.words.is_some(),
                _ => false,
            },
            SuggestAct::Edit => !self.small && self.command().is_some(),
            SuggestAct::Details => !self.small && (self.is_over() || self.is_working()) && self.is_long(),
            SuggestAct::Undo => self.stage == Stage::Written || (self.is_over() && self.work.undo == Undo::Can),
            SuggestAct::Ask | SuggestAct::Send => {
                self.is_working() || !matches!(self.stage, Stage::Looking | Stage::Writing)
            }
            SuggestAct::StopJob(at) => at < self.work.jobs.len(),
            SuggestAct::Steps(at) => at < self.work.steps.len(),
            SuggestAct::Close => true,
            SuggestAct::AllowAll | SuggestAct::Always | SuggestAct::Pick(_) => false,
        }
    }

    /// The failed command can be run again, to see that it works now.
    pub fn runs_again(&self) -> bool {
        self.works && self.block.is_some() && !self.work.edited.is_empty() && self.work.undo != Undo::Done
    }

    /// The changes to show, by file.
    pub fn pictures(&self) -> Vec<(String, Vec<Shown>)> {
        let edited = match self.want().map(|want| &want.what) {
            Some(Wanted::Change(edited)) => edited,
            Some(_) => return Vec::new(),
            None if !self.changes().is_empty() => {
                return self.changes().iter().map(|change| (change.name.clone(), change.lines())).collect();
            }
            None => &self.work.edited,
        };
        edited.iter().map(|edited| (edited.name.clone(), edited.lines.clone())).collect()
    }

    /// More lines than show at first.
    pub fn is_long(&self) -> bool {
        self.pictures().iter().map(|(_, lines)| lines.len()).sum::<usize>() > card::FEW_LINES
    }
}

/// What a key asks of the card. `card`: the one that shows; `typing`: in its
/// field; `running`: a command has the keyboard.
pub fn key(keystroke: &Keystroke, card: Option<&Can>, typing: bool, running: bool) -> Option<SuggestAct> {
    if typing && keystroke.key == "escape" {
        return Some(SuggestAct::Close);
    }
    let mac = cfg!(target_os = "macos");
    let command = if mac { keystroke.cmd && !keystroke.ctrl } else { keystroke.ctrl && !keystroke.cmd };
    if !command || keystroke.alt || keystroke.meta {
        return None;
    }
    // Elsewhere Ctrl+I and Ctrl+E are the shell's own.
    let letters = keystroke.shift != mac;
    match keystroke.key.to_lowercase().as_str() {
        "i" if letters && (mac || !running) => Some(SuggestAct::Ask),
        // A program that runs has no use for ⌘⏎, the agent waits for it.
        "enter" if !keystroke.shift && (!running || (mac && card?.wants)) => card?.go.then_some(SuggestAct::Do),
        "e" if letters && !running => match card? {
            Can { edit: true, .. } => Some(SuggestAct::Edit),
            Can { details: true, .. } => Some(SuggestAct::Details),
            _ => None,
        },
        _ => None,
    }
}

/// What the card's keys can do, taken along to where keys are heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Can {
    pub go: bool,
    /// The agent waits to be allowed something.
    pub wants: bool,
    pub edit: bool,
    pub details: bool,
}

impl From<&Suggestion> for Can {
    fn from(card: &Suggestion) -> Self {
        Self {
            go: card.can(SuggestAct::Do),
            wants: card.want().is_some(),
            edit: card.can(SuggestAct::Edit),
            details: card.can(SuggestAct::Details),
        }
    }
}

/// How an act's key is written on its button.
pub fn key_name(act: SuggestAct) -> &'static str {
    let mac = cfg!(target_os = "macos");
    match act {
        SuggestAct::Do if mac => "⌘⏎",
        SuggestAct::Do => "Ctrl ⏎",
        SuggestAct::Edit | SuggestAct::Details if mac => "⌘E",
        SuggestAct::Edit | SuggestAct::Details => "Ctrl ⇧ E",
        SuggestAct::Ask if mac => "⌘I",
        SuggestAct::Ask => "Ctrl ⇧ I",
        SuggestAct::Close if mac => "⌃C",
        SuggestAct::Close => "Ctrl C",
        SuggestAct::Send => "⏎",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(what: What) -> Suggestion {
        let offer = Offer { title: "t".into(), text: String::new(), what };
        Suggestion { answer: Some(Answer { offer, changes: Vec::new(), hidden: 0 }), ..Suggestion::new(None, Stage::Ready) }
    }

    #[test]
    fn the_card_offers_what_it_has() {
        let run = ready(What::Run("ls".into()));
        assert_eq!(Can::from(&run), Can { go: true, edit: true, ..Can::default() });
        assert_eq!(Can::from(&ready(What::Words)), Can::default(), "words have nothing to run");
        let small = Suggestion { small: true, ..ready(What::Words) };
        assert!(small.can(SuggestAct::Do), "it opens");
        let mut quiet = Suggestion { quiet: true, ..Suggestion::new(None, Stage::Looking) };
        assert!(quiet.shows() && !quiet.is_live() && !quiet.can(SuggestAct::Send), "it is seen to look");
        quiet.stage = Stage::Trouble("no".into());
        quiet.small = true;
        assert!(quiet.shows() && quiet.can(SuggestAct::Do), "one line, which opens to say why");
        quiet.stage = Stage::Trouble(String::new());
        assert!(!quiet.shows(), "it was stopped");
    }

    #[test]
    fn work_can_be_steered_allowed_and_undone() {
        use work::{Edited, Undo, Want, Wanted, Work};
        let mut card = Suggestion { works: true, block: Some((1, "npm test".into())), ..Suggestion::new(None, Stage::Looking) };
        assert!(card.can(SuggestAct::Send) && !card.can(SuggestAct::Do) && !card.can(SuggestAct::AllowAll));
        let what = Wanted::Run { command: "npm install".into(), always: Some("npm install".into()) };
        card.work.wants = vec![Want { id: "q".into(), what, allow: Some("yes".into()), refuse: None }];
        for act in [SuggestAct::Do, SuggestAct::AllowAll, SuggestAct::Always, SuggestAct::Send] {
            assert!(card.can(act), "{act:?}");
        }
        card.stage = Stage::Ready;
        assert!(card.want().is_none() && !card.can(SuggestAct::Undo) && !card.can(SuggestAct::Do));
        let edited = vec![Edited { name: "a.js".into(), lines: Vec::new() }];
        card.work = Work { edited, undo: Undo::Can, ..Work::default() };
        assert!(card.can(SuggestAct::Undo) && card.can(SuggestAct::Do), "run it again to see");
        card.work.undo = Undo::Done;
        assert!(!card.can(SuggestAct::Undo) && !card.can(SuggestAct::Do));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn its_keys_leave_the_shell_and_programs_theirs() {
        let press = |keys: &str| Keystroke::parse(keys).unwrap();
        let can = Can { go: true, edit: true, ..Can::default() };
        assert_eq!(key(&press("cmd-enter"), Some(&can), false, false), Some(SuggestAct::Do));
        assert_eq!(key(&press("cmd-enter"), Some(&can), false, true), None, "a program runs");
        let wants = Can { wants: true, ..can };
        assert_eq!(key(&press("cmd-enter"), Some(&wants), false, true), Some(SuggestAct::Do), "the agent waits");
        assert_eq!(key(&press("cmd-enter"), None, false, false), None);
        assert_eq!(key(&press("cmd-e"), Some(&can), false, false), Some(SuggestAct::Edit));
        assert_eq!(key(&press("ctrl-e"), Some(&can), false, false), None, "the shell's");
        assert_eq!(key(&press("cmd-i"), None, false, false), Some(SuggestAct::Ask));
        assert_eq!(key(&press("escape"), Some(&can), false, false), None);
        assert_eq!(key(&press("escape"), Some(&can), true, false), Some(SuggestAct::Close));
        assert_eq!(key(&press("enter"), Some(&can), false, false), None, "Enter runs what is typed");
    }
}
