//! What an open agent chat knows, without drawing or talking to the host:
//! news goes in, rows and requests come out.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dragent_host::chat::{
    to_subagent,
    Answers, Chat, ChatEvent, ChatRequest, ChatState, Entry, Form, Goal, GoalState, Question,
    Successor, TurnEnd, UndoFile, UndoFrom, Waiting,
};
use dragent_host::now::Now;
use uuid::Uuid;

use crate::chat::composer::Memory;
use crate::chat::form::Filling;
use crate::chat::from_events::{ChatCard, Conversation, Pending};
use crate::chat::subagents::Subagent;
use crate::chat::layout::{Line, YouNote};
use crate::chat::undo::UndoState;
use crate::chat::work_shown::{self, WorkShown};

/// What the host said, as the tab takes it in.
pub enum News {
    /// The newest part of the log, laid out in the background.
    Loaded(Page),
    /// An older part, joined to what was already there.
    Earlier(Page),
    EarlierFailed(String),
    Entries(Vec<Entry>),
    Chat(Chat),
    /// The chat is gone from the host.
    Gone,
    /// The host can't be reached, or can again (`None`).
    Unreachable(Option<String>),
}

pub struct Page {
    pub entries: Vec<Arc<Entry>>,
    pub conversation: Conversation,
    pub pictures: Pictures,
    /// The log goes on before this.
    pub more: bool,
}

impl Page {
    pub fn new(agent: &str, entries: Vec<Arc<Entry>>, more: bool) -> Self {
        let mut conversation = Conversation::new(agent_name(agent));
        let mut pictures = Pictures::default();
        for entry in &entries {
            take_in(&mut conversation, &mut pictures, entry);
        }
        Page {
            entries,
            conversation,
            pictures,
            more,
        }
    }
}

/// How full the agent's memory is, when `event` says so.
fn memory(event: &ChatEvent) -> Option<Memory> {
    let ChatEvent::ContextUsed { used, size, parts } = event else {
        return None;
    };
    Some(Memory {
        used: *used,
        size: *size,
        parts: parts.clone(),
    })
}

/// Attached pictures are drawn as thumbnails of their own, so the rows only
/// hear of the other files.
fn take_in(conversation: &mut Conversation, pictures: &mut Pictures, entry: &Entry) {
    pictures.apply(entry);
    match &entry.event {
        ChatEvent::You {
            id,
            text,
            files,
            steered,
            from,
        } if files.iter().any(|file| is_image(file)) => conversation.apply(&Entry {
            event: ChatEvent::You {
                id: *id,
                text: text.clone(),
                files: files.iter().filter(|f| !is_image(f)).cloned().collect(),
                steered: *steered,
                from: from.clone(),
            },
            ..entry.clone()
        }),
        _ => conversation.apply(entry),
    }
}

pub fn is_image(path: &Path) -> bool {
    crate::chat::media::accepted_extension(path)
}

pub fn agent_name(agent: &str) -> String {
    crate::workspace::PromptAgent::ALL
        .into_iter()
        .find(|known| known.cli() == Some(agent))
        .map_or(agent, |known| known.label())
        .to_string()
}

/// What a turn came to, for the marks and notifications around the tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Happened {
    Finished {
        reply: Option<String>,
    },
    Failed,
    NeedsYou,
    /// A turn ended while the app was closed.
    EndedBefore {
        failed: bool,
    },
    /// A snoozed chat came back while watched.
    SnoozedBack,
    /// A snoozed chat came back while the app was closed.
    SnoozedBackBefore,
    /// The person has looked at how it ended, here or in another window.
    Seen,
}

/// Something for the host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Create,
    Ask(ChatRequest),
}

/// Pictures by the tool that made them, and those attached to your messages.
#[derive(Default)]
pub struct Pictures {
    by_message: HashMap<String, Vec<PathBuf>>,
    by_tool: HashMap<String, Vec<PathBuf>>,
    /// The key an agent's id means now, and the turn it began in.
    current: HashMap<String, (String, u64)>,
    early: HashMap<String, Vec<PathBuf>>,
}

impl Pictures {
    /// Tools are told apart exactly as [`Conversation`] does, whose step ids
    /// carry these keys.
    pub fn apply(&mut self, entry: &Entry) {
        match &entry.event {
            ChatEvent::You { id, files, .. } => self.attach(*id, files),
            ChatEvent::Tool(tool) => {
                let key = match self.current.get(&tool.id) {
                    Some((_, turn)) if *turn == entry.turn => return,
                    Some(_) => format!("{}@{}", tool.id, entry.seq),
                    None => tool.id.clone(),
                };
                self.current
                    .insert(tool.id.clone(), (key.clone(), entry.turn));
                if let Some(early) = self.early.remove(&tool.id) {
                    self.add(&key, &early);
                }
            }
            ChatEvent::ToolUpdate { id, images, .. } if !images.is_empty() => {
                match self.current.get(id).map(|(key, _)| key.clone()) {
                    Some(key) => self.add(&key, images),
                    None => self
                        .early
                        .entry(id.clone())
                        .or_default()
                        .extend(images.iter().cloned()),
                }
            }
            _ => {}
        }
    }

    fn attach(&mut self, message: Uuid, files: &[PathBuf]) {
        let images: Vec<PathBuf> = files.iter().filter(|f| is_image(f)).cloned().collect();
        if !images.is_empty() {
            self.by_message.insert(message.to_string(), images);
        }
    }

    /// Pictures attached to your message `id`.
    pub fn of_message(&self, id: &str) -> &[PathBuf] {
        self.by_message.get(id).map_or(&[], Vec::as_slice)
    }

    fn add(&mut self, key: &str, images: &[PathBuf]) {
        let held = self.by_tool.entry(key.to_string()).or_default();
        for image in images {
            if !held.contains(image) {
                held.push(image.clone());
            }
        }
    }

    /// Pictures of the step with this id (`tool:<key>`, `tool:<key>#<n>`).
    pub fn of_step(&self, step: &str) -> &[PathBuf] {
        let Some(key) = step.strip_prefix("tool:") else {
            return &[];
        };
        let found = self.by_tool.get(key).or_else(|| {
            // Of a tool's several files, only the last shows them.
            let (key, _) = key.rsplit_once('#')?;
            self.by_tool.get(key)
        });
        found.map_or(&[], Vec::as_slice)
    }

    pub fn of_line(&self, line: &Line<ChatCard>) -> Vec<PathBuf> {
        let mut pictures: Vec<PathBuf> = Vec::new();
        let steps: Vec<&str> = match line {
            Line::Step { step, .. } => vec![step.id.as_str()],
            Line::Run { steps, .. } => steps.iter().map(|step| step.id.as_str()).collect(),
            _ => return pictures,
        };
        for step in steps {
            for picture in self.of_step(step) {
                if !pictures.contains(picture) {
                    pictures.push(picture.clone());
                }
            }
        }
        pictures
    }
}

fn busy(state: &ChatState) -> bool {
    matches!(
        state,
        ChatState::Starting | ChatState::Working | ChatState::NeedsYou
    )
}

/// Messages kept for going back to one.
const SAID: usize = 50;

/// [`ChatTab::reopened`]: nothing in it is news.
pub const SEEN_ALL: u64 = u64::MAX;

struct Sent {
    message: Pending,
    steer: bool,
    /// Who it hands the chat over to.
    to: Option<Successor>,
}

#[derive(Default)]
pub struct ChatTab {
    agent: String,
    chat: Option<Chat>,
    /// The chat this tab is to show, before its record has arrived.
    wanted: Option<Uuid>,
    creating: bool,
    conversation: Conversation,
    entries: Vec<Arc<Entry>>,
    pictures: Pictures,
    loaded: bool,
    more: bool,
    loading_earlier: bool,
    /// Your messages that neither the log nor the waiting list has yet.
    sent: Vec<Sent>,
    answered: HashSet<String>,
    context: Option<Memory>,
    /// Your messages, oldest first, for going back to one.
    said: Vec<String>,
    /// Entries up to here were shown to the person.
    seen: u64,
    gone: bool,
    trouble: Option<String>,
    open: HashSet<String>,
    /// What the host said about undoing files, asked for lazily.
    undo: UndoState,
    /// The form of the oldest open question, by the question's id.
    filling: Option<(String, Filling)>,
    /// The subagent whose conversation is shown instead, by its call.
    viewing: Option<String>,
    /// A goal to set once the chat exists.
    pending_goal: Option<String>,
    revision: u64,
    /// How much of the work is listed, when it isn't what Settings says.
    work: Option<WorkShown>,
    /// Lines of the workers it leads, by when each was started.
    workers: Vec<(i64, crate::chat::layout::Entry<ChatCard>)>,
    now: Now,
}

impl ChatTab {
    /// A new chat with `agent`.
    pub fn new(agent: &str) -> Self {
        ChatTab {
            agent: agent.to_string(),
            conversation: Conversation::new(agent_name(agent)),
            loaded: true,
            ..Default::default()
        }
    }

    /// Chat `chat`, seen up to entry `seen`.
    pub fn reopened(chat: Uuid, agent: &str, seen: u64) -> Self {
        ChatTab {
            wanted: Some(chat),
            loaded: false,
            seen,
            ..Self::new(agent)
        }
    }

    pub fn agent(&self) -> &str {
        &self.agent
    }

    pub fn agent_name(&self) -> String {
        agent_name(&self.agent)
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    /// Entries taken in so far, oldest first.
    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.entries
    }

    /// The name shown for the agent's replies (a guest sees the owner's agent).
    pub fn set_agent_label(&mut self, label: &str) {
        self.conversation.set_agent(label);
    }

    /// A guest's copy: no owner controls on its rows.
    pub fn set_read_only(&mut self) {
        self.conversation.set_read_only(true);
    }

    pub fn id(&self) -> Option<Uuid> {
        self.chat.as_ref().map(|chat| chat.id).or(self.wanted)
    }

    pub fn state(&self) -> ChatState {
        self.chat
            .as_ref()
            .map(|chat| chat.state.clone())
            .unwrap_or_default()
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    pub fn set_hand_over_offers(&mut self, offers: Vec<(String, dragent_host::chat::Successor)>) {
        self.conversation.set_hand_over_offers(offers);
    }

    /// The limit card says when the chat goes on by itself.
    pub fn note_goes_on(&mut self) {
        let at = self.chat.as_ref().and_then(|chat| chat.more.goes_on_at_ms);
        self.conversation.set_goes_on_at(at);
    }

    pub fn set_account_names(&mut self, names: HashMap<String, String>) {
        self.conversation.set_account_names(names);
    }

    /// For the interface previews: `used` tokens, and all of it `ago` ms.
    pub(crate) fn preview_idle(&mut self, used: u64, ago: i64) {
        let Some(last) = self.entries.last().map(|entry| (entry.seq + 1, entry.turn, entry.at_ms)) else {
            return;
        };
        let event = ChatEvent::ContextUsed { used, size: used * 4, parts: Vec::new() };
        self.take_entry(Entry { seq: last.0, turn: last.1, at_ms: last.2.min(chrono::Utc::now().timestamp_millis() - ago), event });
    }

    /// The subagent the person is looking at.
    pub fn viewing(&self) -> Option<&Subagent> {
        self.conversation.subagents().get(self.viewing.as_deref()?)
    }

    pub fn view_agent(&mut self, call: Option<String>) {
        self.viewing = call;
        self.revision += 1;
    }

    /// What is on screen: the chat, or one of its subagents'.
    pub fn shown(&self) -> &Conversation {
        self.viewing().map_or(&self.conversation, Subagent::conversation)
    }

    /// The form to fill in now.
    pub fn form(&self) -> Option<(&Question, &Form, &Filling)> {
        let (id, filling) = self.filling.as_ref()?;
        let question = self.conversation.pending_question().filter(|q| q.id == *id)?;
        Some((question, question.form.as_ref()?, filling))
    }

    /// Change what is filled in.
    pub fn fill<T>(&mut self, change: impl FnOnce(&Form, &mut Filling) -> T) -> Option<T> {
        let (id, filling) = self.filling.as_mut()?;
        let question = self.conversation.pending_question().filter(|q| q.id == *id)?;
        let done = change(question.form.as_ref()?, filling);
        self.revision += 1;
        Some(done)
    }

    /// Start on the form that is open now, when it is another one.
    fn take_form(&mut self) {
        let open = self.conversation.pending_question();
        let form = open.and_then(|question| Some((&question.id, question.form.as_ref()?)));
        match form {
            Some((id, form)) => {
                if self.filling.as_ref().is_none_or(|(held, _)| held != id) {
                    self.filling = Some((id.clone(), Filling::new(form)));
                }
            }
            None => self.filling = None,
        }
    }

    /// Send the form's answers; `None` puts the question aside.
    pub fn reply(&mut self, question: &str, answers: Option<Answers>) -> Option<ChatRequest> {
        let chat = self.id()?;
        if !self.answered.insert(question.to_string()) {
            return None;
        }
        Some(ChatRequest::Reply { chat, question: question.to_string(), answers })
    }

    pub fn pictures(&self) -> &Pictures {
        &self.pictures
    }

    pub fn open(&self) -> &HashSet<String> {
        &self.open
    }

    pub fn context(&self) -> Option<Memory> {
        self.context.clone()
    }

    /// Your last messages, oldest first.
    pub fn said(&self) -> &[String] {
        &self.said
    }

    /// The last turn that finished, for branching from it.
    pub fn last_finished_turn(&self) -> Option<u64> {
        let (mut asked, mut finished) = (HashMap::new(), Vec::new());
        for entry in &self.entries {
            match &entry.event {
                ChatEvent::You { id, .. } => {
                    asked.insert(*id, entry.turn);
                }
                ChatEvent::TurnEnded { end: TurnEnd::Finished } => finished.push(entry.turn),
                // Taken out of the chat: nothing to branch from.
                ChatEvent::WentBack { to } => {
                    let first = asked.get(to).copied().unwrap_or(0);
                    finished.retain(|turn| *turn < first);
                }
                _ => {}
            }
        }
        finished.last().copied()
    }

    fn note_said(&mut self, text: &str) {
        if !text.trim().is_empty() && self.said.last().is_none_or(|last| last != text) {
            self.said.push(text.to_string());
            if self.said.len() > SAID {
                self.said.remove(0);
            }
        }
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn gone(&self) -> bool {
        self.gone
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub fn has_earlier(&self) -> bool {
        self.more
    }

    #[cfg(test)]
    pub fn first_seq(&self) -> Option<u64> {
        self.entries.first().map(|entry| entry.seq)
    }

    pub fn loading_earlier(&self) -> bool {
        self.loading_earlier
    }

    /// Changes whenever the lines might.
    pub fn revision(&self) -> (u64, WorkShown) {
        (self.revision, self.work_shown())
    }

    /// How much of the agent's work is listed.
    pub fn work_shown(&self) -> WorkShown {
        self.work.unwrap_or_else(WorkShown::chosen)
    }

    /// List `work` whatever Settings says; `None` goes by Settings again.
    pub fn show_work(&mut self, work: Option<WorkShown>) {
        self.work = work;
    }

    pub fn seen(&self) -> u64 {
        self.seen
    }

    pub fn saw_everything(&mut self) {
        self.seen = self.seen.max(self.conversation.last_seq());
    }

    /// Nothing was said yet: the welcome screen shows.
    pub fn is_new(&self) -> bool {
        self.id().is_none() && self.sent.is_empty()
    }

    /// The agent is on a turn, or about to be.
    pub fn working(&self) -> bool {
        self.creating || busy(&self.state())
    }

    /// The chat for the message box: without messages that are only passing
    /// through its waiting list.
    pub fn chat_for_box(&self) -> Option<Chat> {
        let mut chat = self.chat.clone()?;
        chat.waiting
            .retain(|w| !self.sent.iter().any(|sent| sent.message.id == w.id));
        for held in &mut chat.waiting {
            if let Some(words) = to_subagent(&held.text).map(|to| to.words.to_string()) {
                held.text = words;
            }
        }
        Some(chat)
    }

    pub fn can_change_agent(&self) -> bool {
        self.is_new()
    }

    pub fn set_agent(&mut self, agent: &str) -> bool {
        if !self.can_change_agent() || agent == self.agent {
            return false;
        }
        self.agent = agent.to_string();
        self.conversation = Conversation::new(agent_name(agent));
        self.revision += 1;
        true
    }

    pub fn undo(&self) -> &UndoState {
        &self.undo
    }

    /// The turn a changes card names: by its first message, or its number.
    pub fn turn_of(&self, turn_id: &str) -> Option<u64> {
        if let Ok(number) = turn_id.parse::<u64>() {
            if self.entries.iter().any(|entry| entry.turn == number) {
                return Some(number);
            }
        }
        self.entries.iter().find_map(|entry| match &entry.event {
            ChatEvent::You { id, .. } if id.to_string() == turn_id => Some(entry.turn),
            _ => None,
        })
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.open.contains(key)
    }

    /// Note that `from` is being asked about. True when it is new.
    pub fn ask_undo(&mut self, from: &UndoFrom) -> bool {
        let new = self.undo.ask(from);
        if new {
            self.revision += 1;
        }
        new
    }

    /// The question about going back opened: the files may be others now.
    pub fn look_again(&mut self, from: &UndoFrom) {
        self.undo.forget(from);
    }

    pub fn undo_heard(&mut self, from: UndoFrom, answer: Result<Vec<UndoFile>, String>) {
        self.undo.heard(from, answer);
        self.revision += 1;
    }

    pub fn toggle(&mut self, key: String) {
        if !self.open.remove(&key) {
            self.open.insert(key);
        }
        self.revision += 1;
    }

    pub fn lines(&self) -> Vec<Line<ChatCard>> {
        match self.viewing() {
            Some(agent) => agent.conversation().lines(&self.open, true),
            None => {
                let mut lines =
                    self.conversation.lines_with(&self.workers, !self.more, &self.open, true);
                work_shown::trim(&mut lines, self.work_shown(), |card| {
                    matches!(card, ChatCard::Tasks(_))
                });
                lines
            }
        }
    }

    /// The words of your messages the conversation doesn't have yet.
    pub fn on_the_way(&self) -> Vec<&str> {
        let waiting = self.chat.iter().flat_map(|chat| &chat.waiting).map(|held| held.text.as_str());
        waiting.chain(self.sent.iter().map(|sent| sent.message.text.as_str())).collect()
    }

    /// The workers of the teams it leads, for their lines.
    pub fn lead(&mut self, workers: Vec<(i64, crate::chat::layout::Entry<ChatCard>)>) {
        self.workers = workers;
        self.revision += 1;
    }

    // ── What the person does ──

    pub fn send(&mut self, id: Uuid, text: String, files: Vec<PathBuf>, steer: bool, now_ms: i64) -> Vec<Order> {
        self.send_to(None, id, text, files, steer, now_ms)
    }

    /// [`Self::send`], handing the chat over to `to` with it.
    pub fn send_to(
        &mut self,
        to: Option<Successor>,
        id: Uuid,
        text: String,
        files: Vec<PathBuf>,
        steer: bool,
        now_ms: i64,
    ) -> Vec<Order> {
        if (text.trim().is_empty() && files.is_empty())
            || self.gone
            || self.sent.iter().any(|sent| sent.message.id == id)
        {
            return Vec::new();
        }
        self.sent.push(Sent {
            message: Pending {
                id,
                text,
                files,
                note: YouNote::Sending,
                at_ms: now_ms,
            },
            steer,
            to,
        });
        self.show_sent();
        self.deliver(id)
    }

    /// Make a goal the first thing of a new chat: the chat is made, the goal
    /// set, and its first turn starts.
    pub fn goal_first(&mut self, text: String) -> Vec<Order> {
        self.pending_goal = Some(text);
        match self.id() {
            Some(chat) => self.goal_order(chat),
            None if self.creating => Vec::new(),
            None => {
                self.creating = true;
                vec![Order::Create]
            }
        }
    }

    fn goal_order(&mut self, chat: Uuid) -> Vec<Order> {
        self.pending_goal
            .take()
            .map(|text| {
                vec![Order::Ask(ChatRequest::SetGoal {
                    chat,
                    text: Some(text),
                })]
            })
            .unwrap_or_default()
    }

    /// Send message `id` as soon as there is a chat to send it to.
    fn deliver(&mut self, id: Uuid) -> Vec<Order> {
        match self.id() {
            Some(chat) => self.sending(chat, |sent| sent.message.id == id),
            // Whatever is held goes out once the one chat exists.
            None if self.creating => Vec::new(),
            None => {
                self.creating = true;
                vec![Order::Create]
            }
        }
    }

    /// Change the waiting list at once, as the host was asked to; its next
    /// news has the final word.
    pub fn change_waiting(&mut self, change: impl FnOnce(&mut Chat)) {
        if let Some(chat) = &mut self.chat {
            change(chat);
        }
    }

    fn sending(&self, chat: Uuid, which: impl Fn(&Sent) -> bool) -> Vec<Order> {
        self.sent
            .iter()
            .filter(|sent| which(sent))
            .map(|sent| {
                let Pending { id, text, files, .. } = sent.message.clone();
                Order::Ask(match sent.to.clone() {
                    Some(to) => ChatRequest::SendOn { chat, to, id, text, files },
                    None => ChatRequest::Send { chat, id, text, files, steer: sent.steer, from: None },
                })
            })
            .collect()
    }

    pub fn created(&mut self, chat: Chat) -> Vec<Order> {
        self.creating = false;
        let id = chat.id;
        self.take_chat(chat);
        let mut orders = self.goal_order(id);
        orders.extend(self.sending(id, |sent| sent.message.note == YouNote::Sending));
        orders
    }

    pub fn could_not_create(&mut self, why: String) {
        self.creating = false;
        self.pending_goal = None;
        for sent in &mut self.sent {
            sent.message.note = YouNote::Failed(why.clone());
        }
        self.show_sent();
    }

    pub fn could_not_send(&mut self, id: Uuid, why: String) {
        if let Some(sent) = self.sent.iter_mut().find(|sent| sent.message.id == id) {
            sent.message.note = YouNote::Failed(why);
        }
        self.show_sent();
    }

    /// Send a message that didn't arrive again.
    pub fn retry(&mut self, id: &str) -> Vec<Order> {
        let failed = self.sent.iter_mut().find(|sent| {
            sent.message.id.to_string() == id && matches!(sent.message.note, YouNote::Failed(_))
        });
        let Some(sent) = failed else {
            return Vec::new();
        };
        sent.message.note = YouNote::Sending;
        let id = sent.message.id;
        self.show_sent();
        self.deliver(id)
    }

    /// Your message `id`, when the chat can go back to before it.
    pub fn going_back(&mut self, id: &str) -> Option<(Uuid, Waiting)> {
        let chat = self.id()?;
        if self.open.remove(&crate::chat::message::asking_key(id)) {
            self.revision += 1;
        }
        if self.working() || !self.conversation.can_go_back_to(id) {
            return None;
        }
        let message = self.entries.iter().rev().find_map(|entry| match &entry.event {
            ChatEvent::You { id: held, text, files, .. } if held.to_string() == id => {
                Some(Waiting {
                    id: *held,
                    text: text.clone(),
                    files: files.clone(),
                    from: None,
                })
            }
            _ => None,
        })?;
        Some((chat, message))
    }

    /// Show row `line` when it is folded away or cut short.
    pub fn reveal(&mut self, line: &str) {
        let mut open = Vec::new();
        if line.starts_with("you:") {
            open.push(line.to_string());
        } else if !self.lines().iter().any(|shown| shown.key() == line) {
            let all = self.conversation.lines(&self.open, false);
            let at = all.iter().position(|held| held.key() == line);
            let clock = all[..at.unwrap_or(0)]
                .iter()
                .rev()
                .find(|held| matches!(held, Line::Clock { .. }));
            open.extend(clock.map(|clock| clock.key().to_string()));
        }
        for key in open {
            if self.open.insert(key) {
                self.revision += 1;
            }
        }
        // In a turn without a line to open, the setting itself hides it.
        if self.work_shown() != WorkShown::All
            && !self.lines().iter().any(|shown| shown.key() == line)
        {
            self.work = Some(WorkShown::All);
        }
    }

    /// The conversation has nothing in it: it is new, or went back to its
    /// first message.
    pub fn is_blank(&self) -> bool {
        self.loaded && !self.more && self.trouble.is_none() && self.conversation.is_empty()
    }

    /// Answers `question` the first time it is asked to.
    pub fn answer(&mut self, question: &str, choice: &str) -> Option<ChatRequest> {
        let chat = self.id()?;
        let waiting = self.conversation.pending_question()?;
        // Several questions can be open: any of them may be answered.
        let known = waiting.id == question
            || self.entries.iter().rev().any(
                |entry| matches!(&entry.event, ChatEvent::Asked(asked) if asked.id == question),
            );
        if !known || !self.answered.insert(question.to_string()) {
            return None;
        }
        Some(ChatRequest::Answer {
            chat,
            question: question.to_string(),
            choice: choice.to_string(),
        })
    }

    /// The answer didn't get through: it may be given again.
    pub fn could_not_answer(&mut self, question: &str) {
        self.answered.remove(question);
    }

    /// The choice number key `number` (from 1) makes now.
    pub fn numbered_choice(&self, number: usize) -> Option<(String, String)> {
        let question = self.conversation.pending_question()?;
        if question.form.is_some() || self.viewing.is_some() {
            return None;
        }
        if self.answered.contains(&question.id) {
            return None;
        }
        let choices = crate::chat::ask_card::ordered_choices(question);
        let choice = choices.get(number.checked_sub(1)?)?;
        Some((question.id.clone(), choice.id.clone()))
    }

    /// What to read to show more of the past, once at a time.
    pub fn earlier(&mut self) -> Option<(Uuid, u64, Vec<Arc<Entry>>)> {
        if !self.more || self.loading_earlier || !self.loaded {
            return None;
        }
        let chat = self.id()?;
        let before = self.entries.first()?.seq;
        self.loading_earlier = true;
        Some((chat, before, self.entries.clone()))
    }

    // ── What the host says ──

    fn show_sent(&mut self) {
        let mut pending: Vec<Pending> = self.sent.iter().map(|sent| sent.message.clone()).collect();
        for message in &mut pending {
            self.pictures.attach(message.id, &message.files);
            message.files.retain(|file| !is_image(file));
        }
        // What waits its turn shows on the subagent's page too.
        let waiting = self.chat.iter().flat_map(|chat| &chat.waiting);
        let waiting = waiting.filter(|held| !pending.iter().any(|message| message.id == held.id));
        let waiting = waiting.map(|held| Pending {
            id: held.id,
            text: held.text.clone(),
            files: Vec::new(),
            note: YouNote::Queued,
            at_ms: 0,
        });
        let for_agents: Vec<(String, Pending)> = pending
            .iter()
            .cloned()
            .chain(waiting)
            .filter_map(|message| {
                let to = to_subagent(&message.text)?;
                Some((to.call.to_string(), Pending { text: to.words.to_string(), ..message.clone() }))
            })
            .collect();
        pending.retain(|message| to_subagent(&message.text).is_none());
        self.conversation.set_pending(&pending);
        self.conversation.set_pending_for_agents(&for_agents);
        self.revision += 1;
    }

    fn take_chat(&mut self, chat: Chat) {
        let held = self.sent.len();
        let for_agents = |chat: &Chat| {
            let waiting = chat.waiting.iter().filter(|held| to_subagent(&held.text).is_some());
            waiting.map(|held| held.id).collect::<Vec<_>>()
        };
        let waited = self.chat.as_ref().map(for_agents).unwrap_or_default() != for_agents(&chat);
        // Now it waits above the message box instead. With no turn running it
        // is on the waiting list for a moment only, so it stays where it is.
        if busy(&chat.state) {
            self.sent
                .retain(|sent| !chat.waiting.iter().any(|w| w.id == sent.message.id));
        }
        self.agent = chat.agent.clone();
        self.wanted = Some(chat.id);
        self.trouble = None;
        self.chat = Some(chat);
        if held != self.sent.len() || waited {
            self.show_sent();
        }
    }

    /// Whether anything new was in it.
    fn take_entry(&mut self, entry: Entry) -> bool {
        if entry.seq <= self.conversation.last_seq() {
            return false;
        }
        match &entry.event {
            ChatEvent::You { id, text, from, .. } => {
                self.sent.retain(|sent| sent.message.id != *id);
                if from.is_none() && to_subagent(text).is_none() {
                    self.note_said(text);
                }
            }
            ChatEvent::ContextUsed { .. } => self.context = memory(&entry.event),
            // That was how full the other agent's was.
            ChatEvent::HandedOver { .. } | ChatEvent::NewSession => self.context = None,
            // The files are others now, so what undoing would do is too.
            ChatEvent::TurnStarted
            | ChatEvent::TurnEnded { .. }
            | ChatEvent::Undone { .. }
            | ChatEvent::WentBack { .. } => self.undo.stale(),
            _ => {}
        }
        take_in(&mut self.conversation, &mut self.pictures, &entry);
        self.hear_now(&entry.event);
        self.entries.push(Arc::new(entry));
        true
    }

    /// Take in what arrived since the last frame. What happened live comes
    /// back, for marks and notifications: the past is only drawn.
    pub fn take(&mut self, news: News) -> Vec<Happened> {
        let mut happened = Vec::new();
        match news {
            News::Loaded(page) => {
                let seen = self.seen;
                self.show(page);
                self.loaded = true;
                self.trouble = None;
                if seen == SEEN_ALL {
                    self.seen = self.conversation.last_seq();
                }
                if self.entries.iter().any(|entry| {
                    entry.seq > seen
                        && matches!(&entry.event, ChatEvent::Notice { text } if text == dragent_host::chat::SNOOZED_BACK)
                }) {
                    happened.push(Happened::SnoozedBackBefore);
                } else {
                    happened.extend(self.ended_since(seen));
                }
            }
            News::Earlier(page) => {
                self.loading_earlier = false;
                // What arrived while the page was being laid out.
                let newer: Vec<Arc<Entry>> = self
                    .entries
                    .iter()
                    .filter(|entry| entry.seq > page.conversation.last_seq())
                    .cloned()
                    .collect();
                self.show(page);
                for entry in newer {
                    take_in(&mut self.conversation, &mut self.pictures, &entry);
                    self.entries.push(entry);
                }
            }
            News::EarlierFailed(why) => {
                self.loading_earlier = false;
                self.trouble = Some(why);
            }
            News::Entries(entries) => happened.extend(self.take_live(entries)),
            News::Chat(chat) => {
                happened.extend(self.seen_elsewhere(chat.more.seen_seq));
                self.take_chat(chat);
            }
            News::Gone => {
                self.gone = true;
                self.creating = false;
            }
            News::Unreachable(why) => self.trouble = why,
        }
        self.take_form();
        self.revision += 1;
        happened
    }

    fn hear_now(&mut self, event: &ChatEvent) {
        let folder = self.chat.as_ref().map(|chat| chat.folder.as_path());
        self.now.heard(event, folder.unwrap_or(std::path::Path::new("")));
    }

    /// What its agent is doing, and what it asks.
    pub fn now(&self) -> &Now {
        &self.now
    }

    fn show(&mut self, page: Page) {
        self.more = page.more;
        self.entries = page.entries;
        self.now = Now::default();
        for entry in self.entries.clone() {
            self.hear_now(&entry.event);
        }
        self.conversation = page.conversation;
        self.pictures = page.pictures;
        // Before a hand-over it was how full the other agent's was.
        let newest = self.entries.iter().rev().map(|entry| &entry.event);
        let own = newest.take_while(|event| !matches!(event, ChatEvent::HandedOver { .. } | ChatEvent::NewSession));
        if let Some(memory) = own.filter_map(memory).next() {
            self.context = Some(memory);
        }
        let said: HashSet<Uuid> = self
            .entries
            .iter()
            .filter_map(|entry| match &entry.event {
                ChatEvent::You { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        self.sent.retain(|sent| !said.contains(&sent.message.id));
        self.said.clear();
        for entry in self.entries.clone() {
            if let ChatEvent::You { text, from: None, .. } = &entry.event {
                self.note_said(text);
            }
        }
        self.show_sent();
    }

    /// The chat's record says it was seen up to `upto`, which this tab may not
    /// know: it was looked at in another window, or closed and opened again.
    fn seen_elsewhere(&mut self, upto: Option<u64>) -> Option<Happened> {
        let upto = upto.filter(|upto| *upto > self.seen)?;
        let was_news = self.ended_since(self.seen).is_some();
        self.seen = upto;
        (was_news && self.ended_since(upto).is_none()).then_some(Happened::Seen)
    }

    /// How the last turn ended, when the person hasn't seen that yet.
    fn ended_since(&self, seen: u64) -> Option<Happened> {
        let last = self
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.event {
                ChatEvent::TurnStarted => Some(None),
                ChatEvent::TurnEnded { end } => Some(Some((entry.seq, end))),
                _ => None,
            })??;
        let (seq, end) = last;
        (seq > seen && *end != TurnEnd::Stopped).then(|| Happened::EndedBefore {
            failed: *end != TurnEnd::Finished,
        })
    }

    fn take_live(&mut self, entries: Vec<Entry>) -> Vec<Happened> {
        let mut ended: Option<TurnEnd> = None;
        let mut asked: Vec<String> = Vec::new();
        let mut snoozed_back = false;
        let mut goal_ended: Option<Goal> = None;
        let mut was_goal = false;
        let sent = self.sent.len();
        for entry in entries {
            let (event, turn) = (entry.event.clone(), entry.turn);
            if !self.take_entry(entry) {
                continue;
            }
            if let ChatEvent::Goal { goal: Some(goal) } = &event {
                if matches!(goal.state, GoalState::Reached | GoalState::Stuck) {
                    goal_ended = Some(goal.clone());
                }
            }
            match event {
                ChatEvent::TurnStarted => ended = None,
                ChatEvent::TurnEnded { end } => {
                    asked.clear();
                    was_goal = self.conversation.is_goal_turn(turn);
                    ended = Some(end);
                }
                ChatEvent::Notice { text } if text == dragent_host::chat::SNOOZED_BACK => {
                    snoozed_back = true;
                }
                ChatEvent::Asked(question) => asked.push(question.id),
                ChatEvent::Answered { question, .. } | ChatEvent::Replied { question, .. } => asked.retain(|id| *id != question),
                _ => {}
            }
        }
        if sent != self.sent.len() {
            self.show_sent();
        }
        let mut happened = Vec::new();
        match ended {
            // The goal's own turns are quiet: it notifies when it ends.
            Some(TurnEnd::Finished) if was_goal || goal_ended.is_some() => {}
            Some(TurnEnd::Finished) => happened.push(Happened::Finished {
                reply: self.last_reply(),
            }),
            // The person stopped it: they know.
            Some(TurnEnd::Stopped) | None => {}
            Some(_) => happened.push(Happened::Failed),
        }
        if let Some(goal) = goal_ended {
            happened.push(match goal.state {
                GoalState::Reached => Happened::Finished { reply: goal.note },
                _ => Happened::Failed,
            });
        }
        if !asked.is_empty() {
            happened.push(Happened::NeedsYou);
        }
        if snoozed_back {
            happened.push(Happened::SnoozedBack);
        }
        happened
    }

    fn last_reply(&self) -> Option<String> {
        self.conversation
            .rows()
            .iter()
            .rev()
            .find_map(|row| match row {
                crate::chat::layout::Entry::Reply { text, .. } => Some(text.clone()),
                _ => None,
            })
    }
}
