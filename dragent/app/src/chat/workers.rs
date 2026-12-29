//! The team a chat leads, in its conversation: a line for each worker where
//! it was started, with what it is doing or came back with, and the way to it.

use std::path::PathBuf;
use std::sync::Arc;

use dragent_host::chat::JobState;
use warpui::elements::Element;
use warpui_core::color::ColorU;

use super::actions::ChatAction;
use super::from_events::ChatCard;
use super::layout::{duration_words, first_line, running_time, Entry};
use super::subagent_view::{line, state_sign, AgentLine, Doing};
use super::view::{ink, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

/// How the keys of their lines begin.
pub(super) const KEY: &str = "card:worker:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Standing {
    Working,
    /// Its turn is over, and its task isn't.
    Quiet,
    /// It waits for the person.
    NeedsYou,
    /// Its task goes on only once the lead or the person decides.
    Undecided,
    Done,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Worker {
    pub team: String,
    pub task: String,
    /// Its session, or its chat's id.
    pub session: String,
    pub folder: Option<PathBuf>,
    pub agent: String,
    pub title: String,
    /// "working", "asking the lead", or what it came back with.
    pub doing: String,
    /// What it wants to do and has to be allowed.
    pub asks: Option<String>,
    pub standing: Standing,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
}

impl Worker {
    pub fn open(&self) -> ChatAction {
        ChatAction::OpenWorker {
            session: self.session.clone(),
            folder: self.folder.clone(),
        }
    }

    fn time(&self, now_ms: i64) -> String {
        match self.ended_ms {
            Some(ended) => duration_words((ended - self.started_ms).max(0)),
            None => running_time(self.started_ms, now_ms),
        }
    }
}

/// Something the lead asked the person: the plan, or a choice of theirs.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ask {
    pub id: u64,
    pub text: String,
    /// Answers they can pick, the likeliest first.
    pub choices: Vec<String>,
    pub at_ms: i64,
    /// Nothing they sent has followed it yet.
    pub open: bool,
}

impl Ask {
    /// The question itself, out of what may be a whole plan.
    pub fn question(&self) -> String {
        let mut lines = self.text.lines().map(str::trim).filter(|line| !line.is_empty()).rev();
        let last = lines.clone().next().unwrap_or_default();
        first_line(lines.find(|line| line.ends_with('?')).unwrap_or(last), 200)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Crew {
    pub team: String,
    /// The team is at work.
    pub running: bool,
    pub done: usize,
    pub total: usize,
    /// What the lead left for the person to read.
    pub messages: usize,
    /// Everyone who was started, in the plan's order.
    pub workers: Vec<Worker>,
    /// What the lead asked, oldest first.
    pub asks: Vec<Ask>,
    /// Set once the team is over: its place in the conversation.
    pub over: Option<Over>,
}

/// A team that finished or was stopped.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Over {
    pub team: String,
    /// "All 6 tasks finished."
    pub said: String,
    pub at_ms: i64,
}

/// What `crews` add to their lead's conversation, oldest first: a line for
/// each worker, what the lead asked in its own words, and where the team ended.
pub fn entries(crews: &[Crew]) -> Vec<(i64, Entry<ChatCard>)> {
    let asked = crews.iter().flat_map(|crew| crew.asks.iter().map(move |ask| (crew, ask))).map(|(crew, ask)| {
        let id = format!("asked:{}:{}", crew.team, ask.id);
        (ask.at_ms, Entry::Reply { id, text: ask.text.clone(), at: None, streaming: false })
    });
    let mut lines: Vec<_> = crews
        .iter()
        .flat_map(|crew| &crew.workers)
        .map(|worker| {
            let id = format!("worker:{}:{}", worker.team, worker.task);
            // No time of its own: it must not count towards the turn's.
            let entry = Entry::Card { id, card: ChatCard::Worker(Arc::new(worker.clone())), at: None };
            (worker.started_ms, entry)
        })
        .chain(asked)
        .chain(crews.iter().filter_map(|crew| crew.over.as_ref()).map(|over| {
            let id = format!("worker:{}:over", over.team);
            (over.at_ms, Entry::Card { id, card: ChatCard::TeamOver(over.clone()), at: None })
        }))
        .collect();
    lines.sort_by_key(|(started, _)| *started);
    lines
}

/// `rows` with each worker's line where it was started. One from before the
/// part that is loaded shows on top while it works, and otherwise once that
/// part comes (`whole`: there is none).
pub fn among<'a>(
    rows: &'a [Entry<ChatCard>],
    lines: &'a [(i64, Entry<ChatCard>)],
    whole: bool,
) -> Vec<&'a Entry<ChatCard>> {
    let mut all: Vec<&Entry<ChatCard>> = rows.iter().collect();
    let mut end = all.len();
    // From the newest back, so the places found stay right.
    for (started, line) in lines.iter().rev() {
        let before = all[..end].iter().rposition(|row| row.at().is_some_and(|at| at <= *started));
        let at_work = matches!(line, Entry::Card { card: ChatCard::Worker(held), .. } if held.ended_ms.is_none());
        end = match before {
            Some(at) => at + 1,
            None if whole || at_work => 0,
            None => break,
        };
        all.insert(end, line);
    }
    all
}

pub fn sign(standing: Standing, theme: &Theme) -> Box<dyn Element> {
    match standing {
        Standing::Working => state_sign(JobState::Running, theme),
        Standing::Done => state_sign(JobState::Done, theme),
        Standing::Failed => state_sign(JobState::Failed, theme),
        Standing::Stopped => state_sign(JobState::Stopped, theme),
        Standing::Quiet => super::subagent_view::boxed(render_icon(AppIcon::Clock, ink(theme, 0.45), 12.0)),
        Standing::NeedsYou | Standing::Undecided => {
            super::subagent_view::boxed(render_icon(AppIcon::TriangleAlert, theme.ui_yellow(), 12.0))
        }
    }
}

pub(super) fn row(worker: &Worker, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let still = |color: ColorU| Doing::Said(first_line(&worker.doing, 200), color);
    let doing = match worker.standing {
        _ if worker.doing.is_empty() => Doing::Nothing,
        Standing::Working => Doing::Now(worker.doing.clone()),
        Standing::NeedsYou | Standing::Undecided => still(theme.ui_yellow()),
        Standing::Failed => still(theme.ui_red()),
        Standing::Quiet | Standing::Done | Standing::Stopped => still(ink(&theme, 0.5)),
    };
    let time = worker.time(view.now_ms);
    let name = super::tab::state::agent_name(&worker.agent);
    line(
        AgentLine {
            key: format!("chat-worker:{}:{}", worker.team, worker.task),
            icon: super::tab::agent_icon(&worker.agent, &theme, 14.0),
            title: worker.title.clone(),
            doing,
            about: format!("{name} · {time}"),
            time,
            sign: sign(worker.standing, &theme),
            action: worker.open(),
        },
        view,
        extras,
    )
}

/// The line a team leaves when it is over. The box above the input goes.
pub(super) fn over_row(over: &Over, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    use crate::i18n::translate;
    let theme = view.theme;
    let board = translate("chat.crew.board", "Board");
    line(
        AgentLine {
            key: format!("chat-team-over:{}", over.team),
            icon: render_icon(AppIcon::Layers, ink(&theme, 0.6), 14.0),
            title: translate("chat.crew.team", "Team"),
            doing: Doing::Said(over.said.clone(), ink(&theme, 0.5)),
            about: board.clone(),
            time: board,
            sign: super::subagent_view::boxed(render_icon(AppIcon::ChevronRight, ink(&theme, 0.45), 12.0)),
            action: ChatAction::OpenTeam(over.team.clone()),
        },
        view,
        extras,
    )
}

#[cfg(test)]
pub(crate) fn sample(task: &str, standing: Standing, started_ms: i64, ended_ms: Option<i64>) -> Worker {
    Worker {
        team: "team-1".into(),
        task: task.into(),
        session: task.into(),
        folder: None,
        agent: "codex".into(),
        title: format!("Do {task}"),
        doing: "working".into(),
        asks: None,
        standing,
        started_ms,
        ended_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::layout::Entry;

    fn reply(id: &str, at: i64) -> Entry<ChatCard> {
        Entry::Reply { id: id.into(), text: id.into(), at: Some(at), streaming: false }
    }

    fn crew(workers: Vec<Worker>, asks: Vec<Ask>) -> Crew {
        Crew { team: "team-1".into(), running: true, done: 0, total: 0, messages: 0, workers, asks, over: None }
    }

    #[test]
    fn what_the_lead_asked_stands_in_its_own_words() {
        let text = "The plan:\n1. The store.\n2. The guide.\n\nStart it?\n".to_string();
        let ask = Ask { id: 4, text, choices: vec!["Start".into()], at_ms: 15, open: true };
        assert_eq!(ask.question(), "Start it?");
        assert_eq!(Ask { text: "Tell me the port.".into(), ..ask.clone() }.question(), "Tell me the port.");
        let lines = entries(&[crew(vec![sample("t1", Standing::Working, 25, None)], vec![ask])]);
        let rows = [reply("a", 10), reply("b", 20)];
        let ids: Vec<_> = among(&rows, &lines, true).into_iter().map(|row| row.id().to_string()).collect();
        assert_eq!(ids, ["a", "asked:team-1:4", "b", "worker:team-1:t1"]);
    }

    #[test]
    fn a_team_that_is_over_leaves_a_line_where_it_ended() {
        let over = Over { team: "team-1".into(), said: "All 1 task finished.".into(), at_ms: 20 };
        let mut held = crew(vec![sample("t1", Standing::Done, 10, Some(19))], Vec::new());
        held.over = Some(over);
        let rows = [reply("a", 10), reply("b", 20), reply("c", 30)];
        let lines = entries(&[held]);
        let ids: Vec<_> = among(&rows, &lines, true).into_iter().map(|row| row.id().to_string()).collect();
        assert_eq!(ids, ["a", "worker:team-1:t1", "b", "worker:team-1:over", "c"]);
    }

    fn shown(rows: &[Entry<ChatCard>], workers: &[Worker], whole: bool) -> Vec<String> {
        let lines = entries(&[crew(workers.to_vec(), Vec::new())]);
        among(rows, &lines, whole).into_iter().map(|row| row.id().to_string()).collect()
    }

    #[test]
    fn a_worker_stands_where_it_was_started() {
        let rows = [reply("a", 10), reply("b", 20), reply("c", 30)];
        let done = |task, started| sample(task, Standing::Done, started, Some(99));
        let workers = [done("t3", 31), done("t1", 20), done("t2", 21)];
        assert_eq!(
            shown(&rows, &workers, true),
            ["a", "b", "worker:team-1:t1", "worker:team-1:t2", "c", "worker:team-1:t3"]
        );
        // Older than what is loaded: only the ones still at work.
        let old = [done("t1", 1), sample("t2", Standing::Working, 2, None), done("t3", 25)];
        assert_eq!(shown(&rows, &old, false), ["worker:team-1:t2", "a", "b", "worker:team-1:t3", "c"]);
        assert_eq!(shown(&rows, &old, true).len(), 6);
    }
}
