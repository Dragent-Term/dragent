//! What the agent did in a terminal, as blocks among those of the commands:
//! once it is done, its card takes its place where that happened. Kept on
//! disk by tab, so that the blocks are there after a restart.

use super::crew::Made;
use super::offer::{Offer, What};
use super::story::Added;
use super::work::{Background, Edited, LivePage, Said, Step, Taken, Undo, Work};
use super::{Answer, Stage, Suggestion};
use std::path::PathBuf;

use crate::chat::workers::Crew;
use crate::workspace::PromptAgent;

/// Rows of these are told from other agents' rows by their number.
const FIRST_ROW: usize = 1 << 30;
/// Blocks a tab keeps.
const MOST: usize = 200;
/// The height of one that wasn't drawn yet.
const GUESS: f32 = 150.0;

pub struct Settled {
    pub card: Suggestion,
    /// When it was done, which is where it stands.
    pub at_ms: i64,
    pub took_ms: Option<u64>,
}

/// The blocks of one tab, in their order.
#[derive(Default)]
pub struct Blocks {
    all: Vec<Settled>,
    /// Nothing happened in the terminal since the last one: its keys work.
    pub fresh: bool,
    /// The terminal was cleared since: what comes next is a new matter.
    pub cleared: bool,
}

/// The row of the block whose card has this turn.
pub fn row_of(turn: u64) -> usize {
    FIRST_ROW + turn as usize
}

/// The turn of the block in `row`, when it is one of these.
pub fn turn_of(row: usize) -> Option<u64> {
    row.checked_sub(FIRST_ROW).map(|turn| turn as u64)
}

impl Blocks {
    pub fn add(&mut self, settled: Settled) {
        self.all.push(settled);
        if self.all.len() > MOST {
            self.all.remove(0);
        }
        self.fresh = true;
    }

    pub fn get(&self, turn: u64) -> Option<&Settled> {
        self.all.iter().find(|one| one.card.turn == turn)
    }

    pub fn get_mut(&mut self, turn: u64) -> Option<&mut Settled> {
        self.all.iter_mut().find(|one| one.card.turn == turn)
    }

    pub fn take(&mut self, turn: u64) -> Option<Settled> {
        let at = self.all.iter().position(|one| one.card.turn == turn)?;
        Some(self.all.remove(at))
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn last(&self) -> Option<&Settled> {
        self.all.last()
    }

    /// The one the keys work on.
    pub fn at_hand(&self) -> Option<&Settled> {
        self.last().filter(|_| self.fresh)
    }

    pub fn seen(&self) -> impl Iterator<Item = &Suggestion> {
        self.all.iter().map(|one| &one.card)
    }

    pub fn cards(&mut self) -> impl DoubleEndedIterator<Item = &mut Suggestion> {
        self.all.iter_mut().map(|one| &mut one.card)
    }

    /// The conversation goes on elsewhere, with what is still at work: the
    /// teams, and what runs in the background.
    pub fn hand_on(&mut self) -> (Vec<Crew>, Vec<Background>) {
        let (mut crews, mut jobs) = (Vec::new(), Vec::new());
        for card in self.cards() {
            #[cfg(not(target_family = "wasm"))]
            card.stop.leave();
            crews.extend(card.crews.extract_if(.., |crew| crew.running));
            jobs.append(&mut card.work.jobs);
        }
        (crews, jobs)
    }

    /// The person went back to before `turn`: it and what came after it in
    /// that conversation are gone from it. Commands stay.
    pub fn take_back(&mut self, turn: u64) {
        let Some(at) = self.all.iter().position(|one| one.card.turn == turn) else {
            return;
        };
        let chat = self.all[at].card.work.at.map(|(chat, _)| chat);
        for card in self.all[at..].iter_mut().map(|one| &mut one.card) {
            if card.turn == turn || (chat.is_some() && card.work.at.map(|(chat, _)| chat) == chat) {
                card.gone = true;
            }
        }
        self.fresh = false;
    }

    /// The agent went on in a newer conversation about the same project since
    /// block `turn`: nothing asked now goes to that one.
    pub fn left_behind(&self, turn: u64) -> bool {
        let Some(at) = self.all.iter().position(|one| one.card.turn == turn) else {
            return false;
        };
        let work = &self.all[at].card.work;
        let chat = |work: &Work| work.at.map(|(chat, _)| chat);
        let later = self.all[at..].iter().map(|one| &one.card.work);
        later.filter(|later| later.folder == work.folder).any(|later| chat(later).is_some() && chat(later) != chat(work))
    }

    /// Its row, a height for it until it is drawn, and when it happened.
    pub fn rows(&self) -> impl Iterator<Item = (usize, f32, i64)> + '_ {
        self.all.iter().map(|one| (row_of(one.card.turn), GUESS, one.at_ms))
    }

    /// Those of an earlier run go before what happened since.
    pub fn restore(&mut self, kept: Vec<Kept>, mut next: impl FnMut() -> u64) {
        let mut all: Vec<_> = kept.into_iter().map(|kept| kept.into_settled(next())).collect();
        all.append(&mut self.all);
        self.all = all;
    }

    pub fn kept(&self) -> Vec<Kept> {
        self.all.iter().map(Kept::of).collect()
    }
}

/// A block as it is written down.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Kept {
    at_ms: i64,
    took_ms: Option<u64>,
    agent: Option<String>,
    words: Option<String>,
    /// What went with them.
    files: Vec<PathBuf>,
    /// The failed command it was about.
    command: Option<String>,
    title: String,
    text: String,
    /// Blocks written before their words were kept whole.
    more: String,
    said: Vec<Said>,
    added: Vec<Added>,
    run: Option<String>,
    /// Why there was no answer.
    trouble: Option<String>,
    stopped: bool,
    hidden: usize,
    steps: Vec<Step>,
    edited: Vec<Edited>,
    undo: Undo,
    at: Option<(uuid::Uuid, uuid::Uuid)>,
    crews: Vec<Crew>,
    made: Vec<Made>,
    hid: bool,
    folder: Option<PathBuf>,
    taken: Vec<Taken>,
    pages: Vec<LivePage>,
    /// The person went back to before it.
    gone: bool,
}

/// Lines of a change that are written down: more is in the project's history.
const LINES: usize = 400;

impl Kept {
    fn of(one: &Settled) -> Self {
        let card = &one.card;
        let offer = card.answer.as_ref().map(|answer| &answer.offer);
        let written = card.stage == Stage::Written;
        let mut edited = match card.changes() {
            // One that was only suggested is no work of its.
            [] => card.work.edited.clone(),
            changes if written => {
                changes.iter().map(|change| Edited { name: change.name.clone(), lines: change.lines() }).collect()
            }
            _ => Vec::new(),
        };
        edited.iter_mut().for_each(|edited| edited.lines.truncate(LINES));
        Self {
            at_ms: one.at_ms,
            took_ms: one.took_ms,
            agent: card.agent.map(|agent| agent.command_key().to_string()),
            words: card.words.clone(),
            files: card.files.clone(),
            command: card.block.as_ref().map(|(_, command)| command.clone()),
            title: offer.map(|offer| offer.title.clone()).unwrap_or_default(),
            text: offer.map(|offer| offer.text.clone()).unwrap_or_default(),
            more: String::new(),
            said: card.work.said.clone(),
            added: card.added.clone(),
            run: offer.and_then(|offer| match &offer.what {
                What::Run(command) => Some(command.clone()),
                _ => None,
            }),
            trouble: match &card.stage {
                Stage::Trouble(why) => Some(why.clone()),
                _ => None,
            },
            stopped: card.stage == Stage::Stopped,
            hidden: offer.map_or(0, |_| card.answer.as_ref().map_or(0, |answer| answer.hidden)),
            steps: card.work.steps.clone(),
            edited,
            undo: card.work.undo,
            at: card.work.at,
            crews: card.crews.clone(),
            made: card.work.made.clone(),
            hid: card.hid,
            folder: card.work.folder.clone(),
            taken: card.work.taken.clone(),
            pages: card.work.pages.clone(),
            gone: card.gone,
        }
    }

    fn into_settled(self, turn: u64) -> Settled {
        let agent = self.agent.and_then(|key| PromptAgent::ALL.into_iter().find(|agent| agent.command_key() == key));
        let stage = match (self.trouble, self.stopped) {
            (Some(why), _) => Stage::Trouble(why),
            (None, true) => Stage::Stopped,
            _ => Stage::Ready,
        };
        let mut card = Suggestion::new(agent, stage);
        let what = self.run.map_or(What::Words, What::Run);
        if !self.title.is_empty() {
            let text = match self.text.is_empty() {
                true => format!("{}\n\n{}", self.title, self.more).trim().to_string(),
                false => self.text,
            };
            let offer = Offer { title: self.title, text, what };
            card.answer = Some(Answer { offer, changes: Vec::new(), hidden: self.hidden });
        }
        // The blocks of an earlier run have other numbers now.
        card.block = self.command.map(|command| (usize::MAX, command));
        (card.words, card.files) = (self.words, self.files);
        card.gone = self.gone;
        (card.works, card.turn) = (true, turn);
        (card.crews, card.hid, card.added) = (self.crews, self.hid, self.added);
        card.work = Work {
            folder: self.folder,
            taken: self.taken,
            pages: self.pages,
            steps: self.steps,
            said: self.said,
            edited: self.edited,
            undo: self.undo,
            at: self.at,
            made: self.made,
            hidden: self.hidden,
            ..Work::default()
        };
        Settled { card, at_ms: self.at_ms, took_ms: self.took_ms }
    }
}

#[cfg(not(target_family = "wasm"))]
mod disk {
    use std::path::PathBuf;

    use uuid::Uuid;

    use super::Kept;

    fn path(pane: Uuid) -> PathBuf {
        dragent_paths::home().join("terminal-blocks").join(format!("{pane}.json"))
    }

    /// Reads the disk: background threads only.
    pub(crate) fn load(pane: Uuid) -> Vec<Kept> {
        let Ok(bytes) = std::fs::read(path(pane)) else {
            return Vec::new();
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            log::warn!("[helper] couldn't read the blocks of {pane}: {error}");
            Vec::new()
        })
    }

    /// Written in the order it is asked, beside whoever asks.
    pub(crate) fn save(pane: Uuid, blocks: Vec<Kept>) {
        writer(Some((pane, blocks)));
    }

    /// The tab is closed for good.
    pub(crate) fn forget(pane: Uuid) {
        writer(Some((pane, Vec::new())));
    }

    fn writer(what: Option<(Uuid, Vec<Kept>)>) {
        use std::sync::{mpsc, Mutex, OnceLock};
        static TO: OnceLock<Mutex<mpsc::Sender<(Uuid, Vec<Kept>)>>> = OnceLock::new();
        let to = TO.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(Uuid, Vec<Kept>)>();
            crate::bg::detach(move || rx.into_iter().for_each(|(pane, blocks)| write(pane, &blocks)));
            Mutex::new(tx)
        });
        if let Some(what) = what {
            drop(to.lock().unwrap_or_else(|poison| poison.into_inner()).send(what));
        }
    }

    pub(super) fn write(pane: Uuid, blocks: &[Kept]) {
        let path = path(pane);
        if blocks.is_empty() {
            drop(std::fs::remove_file(path));
            return;
        }
        let written = serde_json::to_vec(blocks).map_err(std::io::Error::other).and_then(|bytes| {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            let beside = path.with_extension("new");
            std::fs::write(&beside, bytes)?;
            std::fs::rename(beside, &path)
        });
        if let Err(error) = written {
            log::warn!("[helper] couldn't keep the blocks of {pane}: {error}");
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use disk::{forget, load, save};

#[cfg(test)]
mod tests {
    use super::super::work::{Doing, Went};
    use super::*;

    fn done(turn: u64, title: &str) -> Settled {
        let offer = Offer { title: title.into(), text: format!("{title}\n\nBecause."), what: What::Run("npm start".into()) };
        let mut card = Suggestion::new(PromptAgent::ALL.first().copied(), Stage::Ready);
        card.answer = Some(Answer { offer, changes: Vec::new(), hidden: 1 });
        (card.turn, card.works, card.words) = (turn, true, Some("add a page".into()));
        card.block = Some((3, "npm test".into()));
        card.work.steps = vec![Step { id: "a".into(), doing: Doing::Run, about: "npm test".into(), went: Went::Well }];
        let mut edited = Edited { name: "a.js".into(), lines: Vec::new() };
        edited.add("@@ -1 +1 @@\n-a\n+b\n");
        (card.work.edited, card.work.undo) = (vec![edited], Undo::Can);
        card.files = vec!["/w/sketch.png".into()];
        card.work.took("a", &["/w/shot.png".into()]);
        card.work.pages = vec![LivePage { after: 1, said: 0, id: uuid::Uuid::from_u128(4), title: "Sales".into() }];
        card.work.folder = Some("/w".into());
        card.work.made = vec![Made { name: "Page".into(), path: "/w/page".into(), agent: None }];
        Settled { card, at_ms: turn as i64 * 10, took_ms: Some(1200) }
    }

    #[test]
    fn blocks_come_back_as_they_were() {
        let mut blocks = Blocks::default();
        blocks.add(done(1, "Added a page"));
        let kept = blocks.kept();
        let kept: Vec<Kept> = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
        let mut again = Blocks::default();
        again.add(done(1, "Something since"));
        let mut turn = 1;
        again.restore(kept.clone(), || {
            turn += 1;
            turn
        });
        assert!(again.last().unwrap().card.turn == 1, "what happened since stays last");
        let back = again.get(2).unwrap();
        assert_eq!(back.card.command(), Some("npm start"));
        assert_eq!(back.card.block.as_ref().unwrap().1, "npm test");
        assert_eq!(Kept::of(back), kept[0]);
        assert_eq!(back.card.files, [PathBuf::from("/w/sketch.png")]);
        let older: Kept = serde_json::from_str(r#"{"words":"hi","added":[{"steps":0,"said":0,"words":"and"}]}"#).unwrap();
        assert!(older.files.is_empty() && older.added[0].files.is_empty(), "written before files were kept");
        assert_eq!(turn_of(row_of(2)), Some(2));
        assert_eq!(turn_of(7), None, "another agent's row");
    }

    #[test]
    fn going_back_takes_the_rest_of_that_conversation_along() {
        let mut blocks = Blocks::default();
        for (turn, chat) in [(1, 7), (2, 7), (3, 8), (4, 7)] {
            let mut one = done(turn, "t");
            one.card.work.at = Some((uuid::Uuid::from_u128(chat), uuid::Uuid::from_u128(turn.into())));
            blocks.add(one);
        }
        assert!(blocks.left_behind(1) && blocks.left_behind(3) && !blocks.left_behind(4));
        blocks.take_back(2);
        let gone: Vec<_> = blocks.seen().map(|card| card.gone).collect();
        assert_eq!(gone, [false, true, false, true]);
        assert!(blocks.at_hand().is_none(), "its keys are off");
        let kept = blocks.kept();
        let mut again = Blocks::default();
        again.restore(kept, || 9);
        assert_eq!(again.seen().map(|card| card.gone).collect::<Vec<_>>(), gone);
    }

    #[test]
    fn blocks_of_an_earlier_version_are_read() {
        let kept: Kept = serde_json::from_str(r#"{"at_ms":1,"title":"t","text":"t","steps":[]}"#).unwrap();
        let card = kept.into_settled(1).card;
        assert!(card.files.is_empty() && card.work.taken.is_empty() && !card.gone);
    }

    #[test]
    fn a_change_that_was_only_suggested_is_not_kept_as_made() {
        let mut one = done(1, "t");
        one.card.work.edited.clear();
        let change = super::super::change::Change {
            file: "/a".into(),
            name: "a".into(),
            before: Some("1\n".into()),
            after: "2\n".into(),
        };
        one.card.answer.as_mut().unwrap().changes = vec![change];
        assert!(Kept::of(&one).edited.is_empty());
        one.card.stage = Stage::Written;
        assert_eq!(Kept::of(&one).edited.len(), 1);
    }
}
