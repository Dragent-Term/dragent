//! The terminal's agent at work: it changes files, runs commands and checks
//! what it did by itself, as far as Settings and the person allow.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dragent_agent::autonomy::TerminalAccess;
use dragent_agent::pipeline::AgentEventKind;
use dragent_host::chat::{Chat, ChatAnswer, ChatEvent, ChatRequest, Entry, FileChange, Question, Tool, ToolStatus, UndoFrom, Waiting};
use uuid::Uuid;

use super::reading::shown_as;
use super::suggest::{message, said_nothing, stands, suggest_on, taken_up};
use super::turn::{launch_watched, project_of, Reply, Watch};
use super::{rules, Ask, Helper, Stop, Told};
use crate::chat::tab::link::{host_of, Host};
use crate::terminal::suggestion::allow::{from_here, is_allowed, must_ask, only_looks, rule_for};
use crate::terminal::suggestion::crew::{as_command, leads_team, made_in, makes_workspace};
use crate::terminal::suggestion::offer::{read, Offer, What, SAY, WORK};
use crate::terminal::suggestion::work::{Asked, Background, Doing, Edited, LivePage, Pick, Step, Undo, Want, Wanted, Went, Work};
use crate::terminal::suggestion::Answer;

/// What a card hears while the agent works.
#[derive(Clone, Debug)]
pub(crate) enum News {
    /// How far it is.
    At(Work),
    /// More of its words, as it writes them; `anew`: they don't go on from
    /// the last ones.
    Said { words: String, anew: bool },
    /// The chat's record: what waits in it, and the agent's commands.
    Stands(Box<Chat>),
    /// It took up what the person wrote while it worked.
    TookUp { words: String, files: Vec<PathBuf> },
    /// These never reached it, and are the person's again.
    GaveBack(Vec<Waiting>),
    /// Nothing more comes of the ask.
    End,
    /// It is done for now, or why it isn't. With work left running, it may
    /// come back with more.
    Over(Result<Answer, String>),
}

/// The most of a file's change a card is told: all of it is in the file.
const MAX_DIFF: usize = 64 * 1024;

pub(super) type Tell = Arc<dyn Fn(News) + Send + Sync>;

/// Works until it is done, and on while something it started runs. Waits for
/// the agent: background threads only.
pub(crate) fn work(ask: Ask, stop: &Stop, tell: impl Fn(News) + Send + Sync + 'static) {
    let access = super::agent().map(|agent| super::access_of(agent.command_key()));
    let looks = access == Some(TerminalAccess::ReadOnly);
    let helper = match super::of(ask.pane, &ask.folder, looks) {
        Ok(helper) => helper,
        Err(why) => return tell(News::Over(Err(why))),
    };
    let told = super::told(&ask.failures);
    let host = host_of(&ask.folder);
    let tell: Tell = Arc::new(tell);
    if looks {
        return tell(News::Over(suggest_on(host, helper, ask, told, stop, &tell)));
    }
    let access = access.unwrap_or_default();
    work_on(host, helper, access, ask, told, stop, tell);
}

pub(super) fn work_on(
    host: Arc<dyn Host>,
    helper: Helper,
    access: TerminalAccess,
    ask: Ask,
    told: Told,
    stop: &Stop,
    tell: Tell,
) {
    const FAILED: &str = "This command failed in my terminal. Find out why, put it right, and check that it works.";
    let seen = Seen {
        work: Work { hidden: told.hidden, jobs: ask.jobs.clone(), folder: Some(project_of(&ask.folder)), ..Work::default() },
        access,
        top: project_of(&ask.folder),
        said: String::new(),
        moved: false,
        changes: Vec::new(),
        named: HashMap::new(),
        leads: ask.leads,
        outputs: HashMap::new(),
        own: Vec::new(),
    };
    let watch = Watcher { seen: Arc::new(Mutex::new(seen)), stop: stop.clone(), tell: tell.clone() };
    let query = ask.query(FAILED, WORK);
    let mut helper = Helper { anew: ask.anew, ..helper };
    let mut over = turn(&host, &helper, message(query, &ask.attached(), &told), stop, &watch);
    helper.anew = false;
    if matches!(over, Ok(false)) && !stop.is_set() {
        // It worked, and forgot to say what came of it.
        over = turn(&host, &helper, message(SAY.to_string(), &[], &Told::default()), stop, &watch);
    }
    match over {
        _ if stop.is_set() => {}
        Ok(true) => {}
        Ok(false) => tell(News::Over(watch.nothing_said(helper.name()))),
        Err(why) => tell(News::Over(Err(why))),
    }
    watch.look_what_can_be_undone(host.as_ref());
}

/// One message and all that comes of it. False when it ended without a word.
fn turn(
    host: &Arc<dyn Host>,
    helper: &Helper,
    request: dragent_agent::runtime::StreamLaunchRequest,
    stop: &Stop,
    watch: &Watcher,
) -> Result<bool, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (on, who, eyes) = (host.clone(), helper.clone(), watch.clone());
    crate::bg::detach(move || launch_watched(on, who, request, tx, Some(Box::new(eyes))));
    let mut answered = false;
    for event in rx {
        let event = event.map_err(|error| error.to_string())?;
        if let Some(id) = event.error.as_deref().and_then(|mark| mark.strip_prefix("__task_id__")) {
            stop.began(id.to_string());
        }
        if matches!(event.kind, AgentEventKind::Done) && !stop.is_set() {
            if let Some(answer) = watch.answer() {
                answered = true;
                (watch.tell)(News::Over(Ok(answer)));
                watch.look_what_can_be_undone(host.as_ref());
            }
        }
    }
    Ok(answered)
}

struct Seen {
    work: Work,
    access: TerminalAccess,
    /// The project: what it changes outside of it is asked.
    top: PathBuf,
    said: String,
    /// It did something since it last spoke.
    moved: bool,
    /// What each step changed.
    changes: Vec<(String, Vec<FileChange>)>,
    /// Its tools by step: a question about one may say less.
    named: HashMap<String, Tool>,
    /// It leads a team, whose news it is told in turns of their own.
    leads: bool,
    /// What the commands said that make a workspace.
    outputs: HashMap<String, String>,
    /// Messages of this ask itself.
    own: Vec<Uuid>,
}

#[derive(Clone)]
struct Watcher {
    seen: Arc<Mutex<Seen>>,
    stop: Stop,
    tell: Tell,
}

impl Watcher {
    fn held(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn show(&self, seen: &Seen) {
        (self.tell)(News::At(seen.work.clone()));
    }

    fn answer(&self) -> Option<Answer> {
        let mut seen = self.held();
        let mut offer = read(&seen.said)?;
        seen.said.clear();
        if let Some(last) = seen.work.said.last_mut() {
            // Its command has a place and a button of its own.
            last.text = offer.text.clone();
        }
        self.show(&seen);
        if let What::Edit(edits) = &offer.what {
            // It suggested what it could have done; still to be accepted.
            match crate::terminal::suggestion::change::prepare(&seen.top, &seen.top, edits) {
                Ok(changes) => return Some(Answer { offer, changes, hidden: seen.work.hidden }),
                Err(_) => offer.what = What::Words,
            }
        }
        Some(Answer { offer, changes: Vec::new(), hidden: seen.work.hidden })
    }

    /// Asked twice, it didn't say; what it changed says it then.
    fn nothing_said(&self, agent: &str) -> Result<Answer, String> {
        let mut seen = self.held();
        if seen.work.edited.is_empty() {
            return Err(said_nothing(agent));
        }
        let names: Vec<_> = seen.work.edited.iter().map(|edited| edited.name.as_str()).collect();
        let title = crate::i18n::translate_fmt("terminal.suggest.written", "Changed {files}", &[("files", &names.join(", "))]);
        seen.work.say(&title, true);
        self.show(&seen);
        let offer = Offer { text: title.clone(), title, what: What::Words };
        Ok(Answer { offer, changes: Vec::new(), hidden: seen.work.hidden })
    }

    /// Only what its own edits changed: what a command changed may be the
    /// person's.
    fn look_what_can_be_undone(&self, host: &dyn Host) {
        let Some((chat, message)) = self.held().work.at else {
            return;
        };
        let from = UndoFrom::Message { id: message };
        let Ok(ChatAnswer::Undoable { files }) = host.chat(ChatRequest::Undoable { chat, from }) else {
            return;
        };
        let mut seen = self.held();
        seen.work.undo = match files.iter().any(|file| !file.changed_since) {
            true => Undo::Can,
            false => Undo::No,
        };
        self.show(&seen);
    }
}

impl Watch for Watcher {
    fn began(&mut self, chat: &Chat, message: Uuid) {
        let mut seen = self.held();
        // Asked again what came of it: undoing still means all of it.
        let first = seen.work.at.map_or(message, |(_, first)| first);
        seen.work.at = Some((chat.id, first));
        seen.work.busy = true;
        seen.own.push(message);
    }

    fn stands(&mut self, chat: &Chat) {
        let own = self.held().own.clone();
        (self.tell)(stands(chat, &own));
    }

    fn gave_back(&mut self, waiting: Vec<Waiting>) {
        (self.tell)(News::GaveBack(waiting));
    }

    fn heard(&mut self, entry: &Entry) {
        let mut seen = self.held();
        if let ChatEvent::Text { text, .. } = &entry.event {
            let anew = seen.hears(text);
            return (self.tell)(News::Said { words: text.clone(), anew });
        }
        if let Some(news) = taken_up(entry, &seen.own) {
            // What it says next doesn't go on from what it said.
            seen.moved = true;
            return (self.tell)(news);
        }
        if seen.heard(&entry.event) {
            self.show(&seen);
        }
    }

    fn asked(&mut self, question: &Question) -> Option<Reply> {
        let mut seen = self.held();
        let want = seen.want(question);
        if let Some(allow) = want.allow.clone() {
            let tool = question.tool.as_ref().map(|tool| seen.whole(tool));
            let granted = self.stop.allows_all()
                || seen.access == TerminalAccess::Full
                || tool.is_some_and(|tool| goes_unasked(&tool, seen.access, &seen.tops(), &rules::all()));
            if granted {
                return Some(Reply::Choice(allow));
            }
        }
        seen.work.wants.push(want);
        self.show(&seen);
        None
    }

    fn stays(&self) -> bool {
        let seen = self.held();
        !seen.work.jobs.is_empty() || (seen.leads && !self.stop.is_team_over())
    }
}

/// Dragent's own tools are the commands they stand for.
fn seen_as(tool: &Tool) -> (String, String) {
    match [&tool.name, &tool.title].into_iter().find_map(|name| as_command(name)).filter(|_| tool.kind != "execute") {
        Some(command) => ("run_command".into(), command),
        None => shown_as(tool),
    }
}

/// The command `tool` runs, if it is one.
pub(super) fn command_of(tool: &Tool) -> Option<String> {
    let (name, about) = seen_as(tool);
    (name == "run_command").then_some(about)
}

/// Whether `tool` may go on without the person. `tops`: the project, and the
/// workspaces it made.
fn goes_unasked(tool: &Tool, access: TerminalAccess, tops: &[PathBuf], rules: &[String]) -> bool {
    let free = access == TerminalAccess::Risky;
    let (name, about) = seen_as(tool);
    let here = || {
        let files = tool.files.iter().chain(tool.changes.iter().map(|change| &change.path));
        let mut files = files.peekable();
        files.peek().is_some() && files.all(|file| tops.iter().any(|top| is_inside(Path::new(file), top)))
    };
    match name.as_str() {
        "run_command" => {
            let command = tops.iter().fold(about.as_str(), |command, top| from_here(command, top));
            is_allowed(command, rules) || only_looks(command) || (free && !must_ask(&about))
        }
        "edit_file" => tool.kind == "edit" && here() && !tool.changes.iter().any(leaves_nothing) && (free || access == TerminalAccess::AcceptEdits),
        "read_file" | "grep" | "fetch_url" => free,
        // Its helpers ask for themselves.
        "spawn_subagent" => free,
        _ => false,
    }
}

/// It deletes the file: asked like a command that does.
fn leaves_nothing(change: &FileChange) -> bool {
    change.diff.lines().any(|line| line.trim_end() == "+++ /dev/null" || (line.starts_with("@@ ") && line.contains(" +0,0 @@")))
}

/// Without following what `..` hides.
fn is_inside(file: &Path, top: &Path) -> bool {
    let up = file.components().any(|part| part == std::path::Component::ParentDir);
    !up && (file.is_relative() || file.starts_with(top))
}

impl Seen {
    fn tops(&self) -> Vec<PathBuf> {
        let made = self.work.made.iter().map(|made| made.path.clone());
        std::iter::once(self.top.clone()).chain(made).collect()
    }

    /// What there is to know of `tool`: agents tell some of it only in its
    /// step, or only in the question.
    fn whole(&self, tool: &Tool) -> Tool {
        let mut tool = tool.clone();
        if let Some(known) = self.named.get(&tool.id) {
            if tool.kind.is_empty() || tool.kind == "other" {
                tool.kind = known.kind.clone();
            }
            if tool.name.is_empty() {
                tool.name = known.name.clone();
            }
            if tool.title.is_empty() {
                tool.title = known.title.clone();
            }
            if tool.files.is_empty() {
                tool.files = known.files.clone();
            }
            if tool.input.is_none() {
                tool.input = known.input.clone();
            }
            if tool.changes.is_empty() {
                let changes = self.changes.iter().find(|(id, _)| *id == tool.id);
                tool.changes = changes.map(|(_, changes)| changes.clone()).unwrap_or_default();
            }
        }
        tool
    }

    /// More of its words. True when they don't go on from the last ones.
    fn hears(&mut self, words: &str) -> bool {
        let anew = self.work.said.is_empty() || (self.moved && !words.trim().is_empty());
        if self.moved && !words.trim().is_empty() {
            self.said.clear();
            self.moved = false;
        }
        self.said += words;
        self.work.say(words, anew);
        anew
    }

    /// True when the card changes.
    fn heard(&mut self, event: &ChatEvent) -> bool {
        match event {
            ChatEvent::Plan { text } => {
                self.said = text.clone();
                self.moved = false;
                self.work.say(text, true);
                true
            }
            ChatEvent::Tool(tool) if tool.parent.is_none() => {
                self.moved = true;
                self.tool(tool);
                true
            }
            ChatEvent::ToolUpdate { id, title, status, changes, exit_code, output, images, .. } => {
                let changed = self.update(id, title.as_deref(), *status, changes, *exit_code) | self.work.took(id, images);
                self.set_going(id, output.as_deref()) || changed
            }
            ChatEvent::Page { id, title } => {
                let (after, said) = (self.work.steps.len(), self.work.said.len());
                self.work.pages.push(LivePage { after, said, id: *id, title: title.clone() });
                true
            }
            ChatEvent::Answered { question, .. } | ChatEvent::Replied { question, .. } => {
                let before = self.work.wants.len();
                self.work.wants.retain(|want| want.id != *question);
                self.work.wants.len() != before
            }
            ChatEvent::Job(job) => {
                let before = self.work.jobs.clone();
                let now = Background { id: job.id.clone(), title: crate::chat::layout::first_line(&job.title, 120) };
                let at = self.work.jobs.iter().position(|known| known.id == job.id);
                match (at, job.background && job.running()) {
                    (Some(at), true) => self.work.jobs[at] = now,
                    (None, true) => self.work.jobs.push(now),
                    (Some(at), false) => drop(self.work.jobs.remove(at)),
                    (None, false) => {}
                }
                self.work.jobs != before
            }
            ChatEvent::TurnStarted => {
                self.moved = true;
                self.work.busy = true;
                true
            }
            ChatEvent::TurnEnded { .. } => {
                self.work.busy = false;
                self.work.wants.clear();
                for step in self.work.steps.iter_mut().filter(|step| step.went == Went::Now) {
                    step.went = Went::Well;
                }
                true
            }
            _ => false,
        }
    }

    fn tool(&mut self, tool: &Tool) {
        let whole = self.whole(tool);
        self.named.insert(tool.id.clone(), whole.clone());
        let (doing, about) = self.about(&whole);
        match self.work.steps.iter_mut().find(|step| step.id == tool.id) {
            Some(step) => (step.doing, step.about) = (doing, about),
            None => self.work.steps.push(Step { id: tool.id.clone(), doing, about, went: Went::Now }),
        }
        self.update(&tool.id, None, Some(tool.status), &tool.changes, None);
        self.set_going(&tool.id, None);
    }

    /// What step `id` began beside the agent. True when the card changes.
    fn set_going(&mut self, id: &str, output: Option<&str>) -> bool {
        let step = self.work.steps.iter().find(|step| step.id == id && step.doing == Doing::Run);
        let (Some(step), Some(tool)) = (step, self.named.get(id)) else {
            return false;
        };
        // All of it: the step shows only its first line.
        let (command, well) = (seen_as(tool).1, step.went == Went::Well);
        self.leads |= well && leads_team(&command);
        if !makes_workspace(&command) {
            return false;
        }
        let said = self.outputs.entry(id.to_string()).or_default();
        *said += output.unwrap_or_default();
        let made = made_in(said).filter(|made| well && made.path != self.top && self.work.made.iter().all(|known| known.path != made.path));
        let is_new = made.is_some();
        self.work.made.extend(made);
        is_new
    }

    fn update(
        &mut self,
        id: &str,
        title: Option<&str>,
        status: Option<ToolStatus>,
        changes: &[FileChange],
        exit_code: Option<i32>,
    ) -> bool {
        if !changes.is_empty() {
            let changes = changes.to_vec();
            match self.changes.iter_mut().find(|(known, _)| known == id) {
                Some((_, known)) => *known = changes,
                None => self.changes.push((id.to_string(), changes)),
            }
        }
        // Some name what they do only once they are at it.
        let renamed = title.filter(|title| !title.trim().is_empty()).and_then(|title| {
            let tool = self.named.get_mut(id)?;
            tool.title = title.to_string();
            Some(tool.clone())
        });
        let renamed = renamed.map(|tool| self.about(&tool));
        let Some(step) = self.work.steps.iter_mut().find(|step| step.id == id) else {
            return false;
        };
        let before = step.clone();
        if let Some((doing, about)) = renamed {
            (step.doing, step.about) = (doing, about);
        }
        match status {
            Some(ToolStatus::Done) => step.went = Went::Well,
            Some(ToolStatus::Failed) => step.went = Went::Badly,
            _ => {}
        }
        if exit_code.is_some_and(|code| code != 0) {
            step.went = Went::Badly;
        }
        let changed = *step != before;
        if changed || !changes.is_empty() {
            self.work.edited = self.edited();
        }
        changed || !changes.is_empty()
    }

    fn about(&self, tool: &Tool) -> (Doing, String) {
        let (name, about) = seen_as(tool);
        let doing = match name.as_str() {
            "read_file" => Doing::Read,
            "edit_file" | "move_file" => Doing::Change,
            "run_command" => Doing::Run,
            "grep" => Doing::Search,
            "fetch_url" => Doing::Web,
            _ => Doing::Other,
        };
        let about = match doing {
            Doing::Read | Doing::Change if !tool.files.is_empty() || !tool.changes.is_empty() => self.name(&about),
            Doing::Run => from_here(&about, &self.top).to_string(),
            Doing::Other if about.is_empty() => name,
            _ => about,
        };
        (doing, crate::chat::layout::first_line(&about, 200))
    }

    /// A file, from the project's folder.
    fn name(&self, file: &str) -> String {
        Path::new(file).strip_prefix(&self.top).map_or(file.to_string(), |file| file.display().to_string())
    }

    /// What it changed: not what it was refused, or failed at.
    fn edited(&self) -> Vec<Edited> {
        let well = |id: &str| self.work.steps.iter().any(|step| step.id == id && step.went == Went::Well);
        let changes = self.changes.iter().filter(|(id, _)| well(id)).flat_map(|(_, changes)| changes);
        self.shown(changes)
    }

    fn shown<'a>(&self, changes: impl Iterator<Item = &'a FileChange>) -> Vec<Edited> {
        let mut all: Vec<Edited> = Vec::new();
        for change in changes {
            let name = self.name(&change.path);
            let at = all.iter().position(|edited| edited.name == name).unwrap_or_else(|| {
                all.push(Edited { name, lines: Vec::new() });
                all.len() - 1
            });
            let mut end = change.diff.len().min(MAX_DIFF);
            while !change.diff.is_char_boundary(end) {
                end -= 1;
            }
            all[at].add(&change.diff[..end]);
        }
        all
    }

    fn want(&self, question: &Question) -> Want {
        let choice = |kinds: &[&str]| {
            kinds.iter().find_map(|kind| question.choices.iter().find(|choice| choice.kind == *kind)).map(|choice| choice.id.clone())
        };
        let allow = choice(&["allow_once", "allow_always"]);
        let refuse = choice(&["reject_once", "reject_always"]);
        let ask = |field, text: String, options, many, other| Asked { field, question: text, options, many, other, given: None };
        let what = if let Some(form) = &question.form {
            let asked = form.fields.iter().map(|field| {
                let options = crate::chat::form::options(field).into_iter().map(|option| Pick {
                    value: option.value,
                    label: option.label,
                    about: option.about,
                    on: false,
                });
                let options: Vec<_> = options.collect();
                let text = [&field.question, &form.message, &field.title].into_iter().find(|text| !text.trim().is_empty());
                let other = field.other || options.is_empty();
                ask(field.id.clone(), text.cloned().unwrap_or_default(), options, field.many, other)
            });
            Wanted::Know(asked.collect())
        } else if allow.is_none() {
            // Choices of its own.
            let options = question.choices.iter().map(|choice| Pick {
                value: choice.id.clone(),
                label: choice.name.clone(),
                ..Pick::default()
            });
            let text = question.tool.as_ref().map(|tool| tool.title.clone()).unwrap_or_default();
            Wanted::Know(vec![ask(String::new(), text, options.collect(), false, false)])
        } else {
            match question.tool.as_ref().map(|tool| self.whole(tool)) {
                None => Wanted::Other(String::new()),
                Some(tool) => {
                    let (name, about) = seen_as(&tool);
                    match name.as_str() {
                        "run_command" => Wanted::Run { always: rule_for(from_here(&about, &self.top)), command: about },
                        "edit_file" if !tool.changes.is_empty() => Wanted::Change(self.shown(tool.changes.iter())),
                        "edit_file" => Wanted::Other(self.name(&about)),
                        _ => Wanted::Other(if about.is_empty() { name } else { about }),
                    }
                }
            }
        };
        Want { id: question.id.clone(), what, allow, refuse }
    }
}

/// Put back what the agent changed since message `from` of `chat`. How many
/// files were left alone: changed again since. Waits for the host:
/// background threads only.
pub(crate) fn undo(folder: &Path, chat: Uuid, from: Uuid) -> Result<usize, String> {
    undo_on(host_of(folder).as_ref(), chat, from)
}

pub(super) fn undo_on(host: &dyn Host, chat: Uuid, from: Uuid) -> Result<usize, String> {
    let from = UndoFrom::Message { id: from };
    let files = match host.chat(ChatRequest::Undoable { chat, from })? {
        ChatAnswer::Undoable { files } => files,
        _ => Vec::new(),
    };
    let kept = files.iter().filter(|file| file.changed_since).count();
    if kept == files.len() {
        return Err(crate::i18n::translate("terminal.suggest.nothing-to-undo", "There is nothing left to put back."));
    }
    host.chat(ChatRequest::Undo { chat, from })?;
    Ok(kept)
}

/// Stop work the agent left running. Waits for the host: background threads
/// only.
pub(crate) fn end_job(folder: &Path, chat: Uuid, job: String) {
    if let Err(error) = host_of(folder).chat(ChatRequest::StopJob { chat, job }) {
        log::warn!("[helper] couldn't stop what runs in the background: {error}");
    }
}
