//! One chat while the service runs: its record, its log, who is watching it,
//! and the agent working in it.
//!
//! Everything about a chat changes under its one lock, and nothing slow
//! happens there but writing to its own files. Starting an agent and talking
//! to it can take minutes, so that happens on the chat's worker thread, which
//! looks again afterwards whether the turn it works for is still wanted.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dragent_acp::{ChatDriver, Event, PermissionRequest, SessionOptions, SetVia, Update};
use uuid::Uuid;

use super::agent::{access_named, mode_names, name, Closing, Launch, StartAgent, StartError};
use super::store::{self, EventLog, LastTurn, Place, Point, Saved, Stand};
use super::translate::{self, turn_end, Translator};
use crate::chat::{
    Access, Chat, ChatAnswer, ChatEvent, ChatNews, ChatState, Choice, Entry, Form, More, NewChat, Question,
    TurnEnd, Waiting,
};
use crate::client::CHAT_GONE;
use crate::open_now::Told;

use self::choose::{choose, Boosts};
use self::granted::Granted;
use self::undo_files::UndoStore;
use self::work::{plain_end, sign_in_reason};

/// An agent nobody talked to for this long is stopped; the next message
/// starts it again on the same session.
const IDLE_STOP: Duration = Duration::from_secs(30 * 60);
/// The same for one that helps in a terminal: there may be one in every tab.
const IDLE_STOP_TERMINAL: Duration = Duration::from_secs(5 * 60);
/// Test override for [`IDLE_STOP`], in milliseconds.
pub const IDLE_STOP_ENV: &str = "DRAGENT_CHAT_IDLE_STOP_MS";
/// Holds up the start of a turn, for a test about that moment.
#[cfg(test)]
pub const SLOW_START_ENV: &str = "DRAGENT_CHAT_SLOW_START_MS";
#[cfg(test)]
pub const SLOW_END_ENV: &str = "DRAGENT_CHAT_SLOW_END_MS";
/// How long an agent has to stop when asked, before it is made to.
const STOP_GRACE: Duration = Duration::from_secs(10);
/// Test override for [`STOP_GRACE`], in milliseconds.
pub const STOP_GRACE_ENV: &str = "DRAGENT_CHAT_STOP_GRACE_MS";
/// News a subscriber may be behind before it has to subscribe again.
const MAX_BEHIND: usize = 512;
const MAX_BEHIND_BYTES: usize = 16 * 1024 * 1024;
const MAX_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

/// What the agent is asked when a turn that was cut off is taken up again.
const CONTINUE: &str =
    "Your last turn was cut off before it finished. Check what is already done, \
                        then carry on from there without repeating it.";
const RESTARTED: &str = "Dragent's chat service stopped while the agent was working.";

pub(super) fn millis_from(name: &str, default: Duration) -> Duration {
    std::env::var(name)
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map_or(default, Duration::from_millis)
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// The agent process behind a chat, with an open session.
struct Agent {
    /// Tells its events from those of the one before it.
    number: u64,
    driver: Arc<dyn ChatDriver>,
    session: String,
    options: SessionOptions,
    /// The access it was started with.
    access: Access,
    closed: Closing,
    /// What was switched on in this driver.
    boosts: Boosts,
    told: Told,
}

struct Turn {
    number: u64,
    /// The agent began it itself.
    own: bool,
    /// The agent has the message (or may have it).
    sent: bool,
    /// The person asked it to stop, then.
    stopping: Option<Instant>,
    /// What it was sent, when that was a message of the person.
    message: Option<Uuid>,
}

/// A turn for the worker to run.
struct Job {
    turn: u64,
    text: String,
    files: Vec<PathBuf>,
    /// Waited before the agent is told, so turns don't come too fast.
    wait: Duration,
}

struct Asked {
    /// What the driver needs to pass the answer on.
    request: serde_json::Value,
    choices: Vec<Choice>,
    form: Option<Form>,
    granted: Granted,
}

struct Subscriber {
    news: SyncSender<(ChatNews, usize)>,
    behind_bytes: Arc<AtomicUsize>,
    lagged: Arc<AtomicBool>,
}

/// One subscriber's side: news as it comes.
pub struct Subscription {
    news: Receiver<(ChatNews, usize)>,
    behind_bytes: Arc<AtomicUsize>,
    lagged: Arc<AtomicBool>,
}

pub enum Heard {
    News(ChatNews),
    Quiet,
    /// Too slow: news was dropped.
    Lagged,
    /// The chat was deleted.
    Gone,
}

impl Subscription {
    pub fn next(&self, wait: Duration) -> Heard {
        match self.news.recv_timeout(wait) {
            Ok((news, bytes)) => {
                self.behind_bytes.fetch_sub(bytes, Ordering::SeqCst);
                Heard::News(news)
            }
            Err(RecvTimeoutError::Timeout) => Heard::Quiet,
            Err(RecvTimeoutError::Disconnected) if self.lagged.load(Ordering::SeqCst) => {
                Heard::Lagged
            }
            Err(RecvTimeoutError::Disconnected) => Heard::Gone,
        }
    }
}

struct Inner {
    folder: PathBuf,
    saved: Saved,
    /// Pictures of the workspace's files, for undoing.
    undo: UndoStore,
    log: Option<EventLog>,
    subscribers: Vec<Subscriber>,
    agent: Option<Agent>,
    /// An agent still opening its session.
    opening: Option<Arc<dyn ChatDriver>>,
    agents_started: u64,
    /// Raised to disown an agent that is still starting.
    starts_dropped: u64,
    turn: Option<Turn>,
    /// The worker thread is running.
    worker: bool,
    /// Messages sent while nothing ran: they go even when older ones are held.
    first: VecDeque<Uuid>,
    continue_asked: bool,
    /// Ids of messages received, for ones that left the waiting list unsent.
    received: HashSet<Uuid>,
    questions: HashMap<String, Asked>,
    translator: Translator,
    /// What the goal knows between turns.
    goal_run: goal::GoalRun,
    naming: named::Trying,
    /// The last place known in the agent's conversation.
    point: Option<Point>,
    quiet_since: Instant,
    deleted: bool,
}

pub struct LiveChat {
    starter: Arc<dyn StartAgent>,
    inner: Mutex<Inner>,
    /// The clock snoozes are judged by; tests give their own.
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

fn system_clock() -> Arc<dyn Fn() -> i64 + Send + Sync> {
    Arc::new(now_ms)
}

impl Inner {
    fn new(folder: PathBuf, mut saved: Saved) -> Self {
        // What the last agent said, before the service stopped.
        now::forget_agent(&mut saved.chat);
        // Chats from before it was kept.
        if saved.chat.more.earlier.is_empty() {
            let mut earlier: Vec<String> = saved.left.iter().map(|left| left.agent.clone()).collect();
            earlier.dedup();
            earlier.retain(|agent| *agent != saved.chat.agent);
            saved.chat.more.earlier = earlier;
        }
        let undo = UndoStore::new(saved.chat.id, saved.chat.folder.clone());
        Self {
            translator: Translator::saving_images_in(folder.join("images")),
            folder,
            undo,
            point: last_point(&saved),
            saved,
            log: None,
            subscribers: Vec::new(),
            agent: None,
            opening: None,
            agents_started: 0,
            starts_dropped: 0,
            turn: None,
            worker: false,
            first: VecDeque::new(),
            continue_asked: false,
            received: HashSet::new(),
            questions: HashMap::new(),
            goal_run: goal::GoalRun::default(),
            naming: named::Trying::default(),
            quiet_since: Instant::now(),
            deleted: false,
        }
    }

    fn chat(&self) -> &Chat {
        &self.saved.chat
    }

    /// The log, opened on first use.
    fn log(&mut self) -> Result<&mut EventLog, String> {
        if self.log.is_none() {
            let log = EventLog::open(&self.folder)
                .map_err(|e| format!("Couldn't read this chat: {e}"))?;
            self.log = Some(log);
        }
        self.log.as_mut().ok_or_else(|| CHAT_GONE.to_string())
    }

    /// Remember how far the agent's conversation has got.
    fn note_point(&mut self) {
        let Some(agent) = &self.agent else { return };
        if let Some(at) = agent.driver.point() {
            self.point = Some(Point {
                session: agent.session.clone(),
                at,
            });
        }
    }

    fn running(&self, turn: u64) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|running| running.number == turn)
    }

    fn is_agent(&self, number: u64) -> bool {
        self.agent
            .as_ref()
            .is_some_and(|agent| agent.number == number)
    }

    fn tell(&mut self, news: ChatNews, bytes: usize) {
        self.subscribers.retain(|subscriber| {
            let behind = subscriber.behind_bytes.fetch_add(bytes, Ordering::SeqCst);
            // One big entry alone is never "too far behind".
            let sent = if behind > 0 && behind + bytes > MAX_BEHIND_BYTES {
                Err(true)
            } else {
                subscriber
                    .news
                    .try_send((news.clone(), bytes))
                    .map_err(|e| matches!(e, TrySendError::Full(_)))
            };
            if let Err(lagged) = sent {
                subscriber.lagged.store(lagged, Ordering::SeqCst);
            }
            sent.is_ok()
        });
    }

    /// Save what happened, then tell the subscribers. False when it couldn't
    /// be saved: the chat has stopped working then.
    fn record(&mut self, turn: u64, events: Vec<ChatEvent>) -> bool {
        if events.is_empty() {
            return true;
        }
        self.heard(&events);
        let saved = self.log().and_then(|log| {
            log.append(turn, events, now_ms())
                .map_err(|e| e.to_string())
        });
        match saved {
            Ok((entries, bytes)) => {
                let chat = self.chat().id;
                self.tell(ChatNews::Entries { chat, entries }, bytes);
                true
            }
            Err(error) => {
                self.cannot_save(&error);
                false
            }
        }
    }

    fn cannot_save(&mut self, error: &str) {
        log::error!("[chat] couldn't save chat {}: {error}", self.chat().id);
        self.drop_agent();
        self.turn = None;
        self.first.clear();
        self.questions.clear();
        self.saved.chat.state = ChatState::Interrupted;
        self.saved.cut_off = true;
        self.saved.chat.paused = Some(format!(
            "This chat couldn't be saved, so the agent was stopped: {error}"
        ));
        self.ended(true, true);
        self.save();
        let chat = self.chat().clone();
        self.tell(ChatNews::Chat(chat), 0);
    }

    fn save(&self) {
        if let Err(error) = store::write_saved(&self.folder, &self.saved) {
            log::warn!(
                "[chat] couldn't save the record of chat {}: {error}",
                self.chat().id
            );
        }
    }

    /// The record changed: save it and say so.
    fn changed(&mut self) {
        let chat = &mut self.saved.chat;
        chat.updated_at_ms = now_ms();
        if chat.waiting.is_empty() {
            chat.paused = None;
        }
        self.save();
        let chat = self.chat().clone();
        self.tell(ChatNews::Chat(chat), 0);
    }

    /// Let go of the agent, also one that is still starting.
    fn take_agent(&mut self) -> Vec<Arc<dyn ChatDriver>> {
        self.note_point();
        self.starts_dropped += 1;
        self.jobs_over();
        self.wait_for_sign_ins(Vec::new());
        self.offered_commands(Vec::new());
        self.agent
            .take()
            .map(|agent| agent.driver)
            .into_iter()
            .chain(self.opening.take())
            .collect()
    }

    fn drop_agent(&mut self) {
        stop_all(self.take_agent());
    }

    /// Whether the worker has something to run.
    fn has_next(&self) -> bool {
        !self.deleted
            && self.turn.is_none()
            && (self.continue_asked
                || !self.first.is_empty()
                || (self.chat().paused.is_none() && !self.chat().waiting.is_empty())
                || self.goal_wants_turn())
    }

    /// Begin the next turn, if there is one: it is on disk when this returns.
    fn begin_next(&mut self) -> Option<Job> {
        if !self.has_next() {
            return None;
        }
        if std::mem::take(&mut self.continue_asked) {
            return self.begin_continue();
        }
        let waiting = &self.saved.chat.waiting;
        let held = self.saved.chat.paused.is_some() || waiting.is_empty();
        // One that isn't waiting was removed by the person meanwhile.
        let place = |id: Uuid| waiting.iter().position(|message| message.id == id);
        let wanted = std::iter::from_fn(|| self.first.pop_front()).find_map(place);
        let Some(at) = wanted.or((!held).then_some(0)) else {
            return self.begin_goal_turn();
        };
        let Waiting {
            id,
            text,
            files,
            from,
        } = self.chat().waiting[at].clone();
        // The state goes first: found on disk after a crash, it says to look
        // at how the log ends. The message leaves the waiting list last, so
        // it is always in one place or the other.
        let turn = self.begin(Some(id))?;
        self.call_it(crate::chat::own_words(&text));
        let you = ChatEvent::You {
            id,
            text: text.clone(),
            files: files.clone(),
            steered: false,
            from,
        };
        if !self.record(turn, vec![you, ChatEvent::TurnStarted]) {
            return None;
        }
        self.saved.chat.waiting.retain(|message| message.id != id);
        self.changed();
        Some(Job { turn, text, files, wait: Duration::ZERO })
    }

    /// Take up the turn that was cut off, or send the message that never
    /// reached the agent.
    fn begin_continue(&mut self) -> Option<Job> {
        let undelivered = self.saved.undelivered;
        let message = undelivered.and_then(|id| self.log().ok()?.message(id));
        let (text, files) = message.unwrap_or_else(|| (CONTINUE.to_string(), Vec::new()));
        let turn = self.begin(undelivered)?;
        if !self.record(turn, vec![ChatEvent::TurnStarted]) {
            return None;
        }
        self.changed();
        Some(Job { turn, text, files, wait: Duration::ZERO })
    }

    fn begin(&mut self, message: Option<Uuid>) -> Option<u64> {
        let number = match self.log() {
            Ok(log) => log.newest_turn() + 1,
            Err(error) => {
                self.cannot_save(&error);
                return None;
            }
        };
        self.saved.chat.state = ChatState::Starting;
        self.saved.undelivered = message;
        self.saved.chat.more.goes_on_at_ms = None;
        self.save();
        self.turn = Some(Turn {
            number,
            own: false,
            sent: false,
            stopping: None,
            message,
        });
        Some(number)
    }

    /// The running turn is over.
    fn end_turn(&mut self, end: TurnEnd, state: ChatState) {
        self.note_point();
        let Some(turn) = self.turn.take() else { return };
        // As the turn left the files, also when it stopped or was cut off.
        self.undo.after(turn.number);
        self.goal_ended(&end);
        let point = self.point.clone();
        self.saved.stands.push(Stand {
            turn: turn.number,
            point,
            agent: self.saved.chat.agent.clone(),
        });
        let mut events: Vec<ChatEvent> = self.translator.finish().into_iter().collect();
        let held_because = match &end {
            TurnEnd::Finished => None,
            TurnEnd::Stopped => Some("You stopped the agent.".to_string()),
            TurnEnd::Interrupted { reason } | TurnEnd::Failed { reason } => Some(dragent_acp::plain_words(reason)),
            TurnEnd::LimitReached { message, .. } => Some(dragent_acp::plain_words(message)),
        };
        self.saved.cut_off |= matches!(end, TurnEnd::Interrupted { .. });
        let news = !matches!(end, TurnEnd::Stopped);
        let badly = news && !matches!(end, TurnEnd::Finished);
        // A turn that ended brings a snoozed chat back.
        let snoozed = self.saved.chat.more.snoozed_until_ms.take().is_some();
        if snoozed || state == ChatState::NeedsSignIn {
            self.back_from_done();
        }
        events.push(ChatEvent::TurnEnded { end });
        self.questions.clear();
        self.quiet_since = Instant::now();
        if held_because.is_some() {
            self.saved.chat.paused = held_because;
        }
        let locked_out = state == ChatState::NeedsSignIn;
        self.saved.chat.state = state;
        if self.record(turn.number, events) {
            self.ended(news, badly);
            if locked_out {
                self.keep_for_sign_in(&turn);
            }
            self.changed();
        }
    }

    fn stop_now(&mut self) {
        if self.turn.is_none() {
            return;
        }
        self.saved.undelivered = None;
        self.end_turn(TurnEnd::Stopped, ChatState::Idle);
    }

    /// The agent's process is gone.
    fn agent_gone(&mut self) {
        self.note_point();
        let last_words = self
            .agent
            .take()
            .and_then(|agent| agent.driver.error_output());
        self.jobs_over();
        self.wait_for_sign_ins(Vec::new());
        let Some(turn) = self.turn.as_ref().filter(|turn| turn.sent) else {
            return;
        };
        if turn.stopping.is_some() {
            return self.stop_now();
        }
        let reason = last_words.filter(|words| !words.trim().is_empty());
        let reason =
            reason.unwrap_or_else(|| format!("{} stopped running.", name(&self.saved.chat.agent)));
        self.end_turn(TurnEnd::Interrupted { reason }, ChatState::Interrupted);
    }

    fn turn_to_log(&mut self) -> u64 {
        match &self.turn {
            Some(turn) => turn.number,
            None => self.log().map_or(0, |log| log.newest_turn()),
        }
    }
}

fn notices(lines: Vec<String>) -> Vec<ChatEvent> {
    lines
        .into_iter()
        .map(|text| ChatEvent::Notice { text })
        .collect()
}

/// Stop agents without waiting for them.
fn stop_all(agents: Vec<Arc<dyn ChatDriver>>) {
    if !agents.is_empty() {
        std::thread::spawn(move || agents.iter().for_each(|agent| agent.shutdown()));
    }
}

/// The agent's own name for `access`, when it can change it while running.
fn mode_for(options: &SessionOptions, access: Access) -> Option<String> {
    let choices = &options.mode.as_ref()?.choices;
    mode_names(access)
        .iter()
        .find(|name| choices.iter().any(|c| c.id == **name))
        .map(|name| name.to_string())
}

impl LiveChat {
    pub fn create(
        chats: &Path,
        new: NewChat,
        starter: Arc<dyn StartAgent>,
    ) -> Result<Arc<Self>, String> {
        let launch = Launch {
            chat: Uuid::nil(),
            agent: new.agent.clone(),
            account: new.account.clone(),
            folder: new.folder.clone(),
            access: new.access,
            closed: Closing::wanted(new.secrets_closed, new.in_terminal.is_some()),
            model: None,
            effort: None,
        };
        let state = match starter.check(&launch) {
            Ok(()) => ChatState::Idle,
            Err(StartError::NotInstalled(_)) => ChatState::NotInstalled,
            Err(StartError::SignIn(_)) => ChatState::NeedsSignIn,
            Err(StartError::Other(why)) => return Err(why),
        };
        let now = now_ms();
        let chat = Chat {
            id: Uuid::new_v4(),
            workspace: new.workspace,
            folder: new.folder,
            agent: new.agent,
            account: new.account,
            session: None,
            title: String::new(),
            model: new.model,
            effort: new.effort,
            access: new.access,
            created_at_ms: now,
            updated_at_ms: now,
            state,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more: More {
                fast: new.fast,
                ultracode: new.ultracode,
                in_terminal: new.in_terminal,
                secrets_closed: new.secrets_closed,
                cannot_close: new.secrets_closed && !super::wall::possible(),
                ..More::default()
            },
        };
        let folder = chats.join(chat.id.to_string());
        let saved = Saved {
            chat,
            undelivered: None,
            cut_off: false,
            stands: Vec::new(),
            start_from: None,
            opening: None,
            left: Vec::new(),
            from_terminal: 0,
        };
        store::private_dir(&folder)
            .and_then(|()| store::write_saved(&folder, &saved))
            .map_err(|e| format!("Couldn't save the chat: {e}"))?;
        Ok(Arc::new(Self {
            starter,
            inner: Mutex::new(Inner::new(folder, saved)),
            clock: system_clock(),
        }))
    }

    /// A chat saved earlier. One that was working when the last service went
    /// away says so from here on.
    pub fn load(folder: PathBuf, starter: Arc<dyn StartAgent>) -> Result<Arc<Self>, String> {
        let saved = store::read_saved(&folder).map_err(|e| e.to_string())?;
        let was_working = matches!(
            saved.chat.state,
            ChatState::Starting | ChatState::Working | ChatState::NeedsYou
        );
        let mut inner = Inner::new(folder, saved);
        let mut changed = false;
        if was_working {
            changed = true;
            let last_turn = inner.log()?.last_turn().clone();
            inner.saved.chat.state = match last_turn {
                LastTurn::Open(turn) => {
                    inner.saved.cut_off = true;
                    let reason = RESTARTED.to_string();
                    let point = inner.point.clone();
                    let agent = inner.saved.chat.agent.clone();
                    inner.saved.stands.push(Stand { turn, point, agent });
                    inner.record(
                        turn,
                        vec![ChatEvent::TurnEnded {
                            end: TurnEnd::Interrupted { reason },
                        }],
                    );
                    inner.ended(true, true);
                    ChatState::Interrupted
                }
                LastTurn::Ended { interrupted: true } => {
                    inner.ended(true, true);
                    ChatState::Interrupted
                }
                _ => {
                    inner.saved.undelivered = None;
                    ChatState::Idle
                }
            };
        }
        if !inner.chat().waiting.is_empty() {
            let mut waiting = std::mem::take(&mut inner.saved.chat.waiting);
            let before = waiting.len();
            let log = inner.log()?;
            waiting.retain(|message| !log.has_message(message.id));
            changed |= waiting.len() != before;
            if !waiting.is_empty() && inner.chat().paused.is_none() {
                inner.saved.chat.paused = Some(RESTARTED.into());
                changed = true;
            }
            inner.saved.chat.waiting = waiting;
        }
        // A snooze that ran out while no service was up ends now.
        if inner
            .chat()
            .more
            .snoozed_until_ms
            .is_some_and(|until| until <= now_ms())
        {
            inner.saved.chat.more.snoozed_until_ms = None;
            inner.back_from_done();
            let turn = inner.turn_to_log();
            if !inner.record(
                turn,
                vec![ChatEvent::Notice {
                    text: crate::chat::SNOOZED_BACK.into(),
                }],
            ) {
                return Err(CHAT_GONE.into());
            }
            changed = true;
        }
        if changed {
            inner.changed();
        }
        let chat = Arc::new(Self {
            starter,
            inner: Mutex::new(inner),
            clock: system_clock(),
        });
        chat.goal_after_load(was_working);
        Ok(chat)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn chat(&self) -> Chat {
        self.lock().chat().clone()
    }

    /// An agent process is running for this chat, or about to.
    pub fn is_live(&self) -> bool {
        let inner = self.lock();
        inner.agent.is_some() || inner.worker || inner.turn.is_some() || inner.goal_waiting()
    }

    /// Something is to happen in it at a time that hasn't come yet.
    pub fn is_snoozed(&self) -> bool {
        self.lock().chat().more.wakes()
    }

    /// Nothing is running and nothing is about to.
    pub fn is_quiet(&self) -> bool {
        let inner = self.lock();
        !inner.worker
            && inner.turn.is_none()
            && !inner.has_next()
            && !inner.translator.jobs.any_running()
    }

    // ── Requests ──

    pub fn send(self: &Arc<Self>, message: Waiting, steer: bool) -> Result<(), String> {
        can_be_sent(&message)?;
        let mut inner = self.lock();
        if inner.log()?.has_message(message.id) || !inner.received.insert(message.id) {
            return Ok(());
        }
        if inner
            .chat()
            .waiting
            .iter()
            .any(|waiting| waiting.id == message.id)
        {
            return Ok(());
        }
        // Sending a message ends a snooze, and brings the chat back from Done.
        let done = inner.back_from_done();
        if inner.saved.chat.more.snoozed_until_ms.take().is_some() || done {
            inner.changed();
        }
        // Drivers take no files into a running turn: such a message waits.
        let joins = match (&inner.turn, &inner.agent) {
            (Some(turn), Some(agent))
                if steer && turn.sent && turn.stopping.is_none() && message.files.is_empty() =>
            {
                Some((turn.number, agent.driver.clone(), agent.session.clone()))
            }
            _ => None,
        };
        if let Some((turn, driver, session)) = joins {
            drop(inner);
            let text = self.with_open(turn, &message.text);
            let joined = driver.steer(&session, turn, &text);
            inner = self.lock();
            match joined {
                Ok(()) => {
                    let mut events: Vec<ChatEvent> = inner.translator.flush().into_iter().collect();
                    let Waiting {
                        id,
                        text,
                        files,
                        from,
                    } = message;
                    events.push(ChatEvent::You {
                        id,
                        text,
                        files,
                        steered: true,
                        from,
                    });
                    inner.record(turn, events);
                    return Ok(());
                }
                Err(error) => {
                    log::info!("[chat] a message waits instead of joining the turn: {error}")
                }
            }
        }
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        if inner.turn.is_none() && !inner.tries_held_first() && !inner.about_to_begin() {
            inner.first.push_back(message.id);
        }
        inner.saved.chat.waiting.push(message);
        inner.changed();
        self.go_on(&mut inner);
        Ok(())
    }

    pub fn stop(&self) {
        let mut inner = self.lock();
        // Asked for, but its thread hasn't begun it yet: begin it here, so
        // that there is a turn to stop. The thread then finds nothing to do.
        if inner.turn.is_none() && inner.worker {
            inner.begin_next();
        }
        let Some(turn) = inner.turn.as_mut() else {
            return;
        };
        if !turn.sent {
            // The agent hasn't heard of it, so nothing has to stop but the
            // start itself.
            if let Some(opening) = inner.opening.take() {
                stop_all(vec![opening]);
            }
            inner.starts_dropped += 1;
            return inner.stop_now();
        }
        turn.stopping.get_or_insert_with(Instant::now);
        let asked: Vec<Asked> = inner.questions.drain().map(|(_, asked)| asked).collect();
        let Some((driver, session)) = inner
            .agent
            .as_ref()
            .map(|a| (a.driver.clone(), a.session.clone()))
        else {
            return inner.stop_now();
        };
        drop(inner);
        for asked in asked {
            let _ = match asked.form {
                Some(_) => driver.answer_form(&asked.request, None),
                None => driver.answer_permission(&asked.request, None),
            };
        }
        if let Err(error) = driver.cancel(&session) {
            log::warn!("[chat] the agent couldn't be asked to stop: {error}");
        }
    }

    pub fn continue_turn(self: &Arc<Self>) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.turn.is_some() || inner.continue_asked {
            return Err("The agent is already working.".into());
        }
        let nothing = !inner.saved.cut_off && inner.saved.undelivered.is_none();
        if !inner.let_in(nothing) && nothing {
            return Err("There is nothing to continue.".into());
        }
        inner.continue_asked = !nothing;
        inner.back_from_done();
        self.go_on(&mut inner);
        Ok(())
    }

    pub fn answer(&self, question: &str, choice: &str) -> Result<(), String> {
        let mut inner = self.lock();
        let Some(asked) = inner.questions.get(question) else {
            return Err(match inner.log()?.was_answered(question) {
                true => "This question was already answered.",
                false => "The agent is no longer waiting for this answer.",
            }
            .into());
        };
        if asked.form.is_some() {
            return Err("This question has more than one answer.".into());
        }
        let chosen = asked
            .choices
            .iter()
            .find(|c| c.id == choice)
            .ok_or("That isn't one of the choices.")?;
        let event = ChatEvent::Answered {
            question: question.into(),
            choice: chosen.id.clone(),
            name: chosen.name.clone(),
        };
        let request = asked.request.clone();
        inner.questions.remove(question);
        let turn = inner.turn_to_log();
        if !inner.record(turn, vec![event]) {
            return Err("The answer couldn't be saved, so the agent was stopped.".into());
        }
        if inner.questions.is_empty() && inner.chat().state == ChatState::NeedsYou {
            inner.saved.chat.state = ChatState::Working;
        }
        inner.changed();
        let Some((number, driver)) = inner.agent.as_ref().map(|a| (a.number, a.driver.clone()))
        else {
            return Ok(());
        };
        drop(inner);
        self.pass_on(number, &*driver, &request, choice);
        Ok(())
    }

    /// Stop the agent and free its process; the chat stays saved.
    pub fn close(&self) {
        let agents = {
            let mut inner = self.lock();
            let agents = inner.take_agent();
            inner.stop_now();
            agents
        };
        agents.iter().for_each(|agent| agent.shutdown());
    }

    /// The service is going away: a running turn is cut off.
    pub fn shut_down(&self) {
        let agents = {
            let mut inner = self.lock();
            let agents = inner.take_agent();
            let end = TurnEnd::Interrupted {
                reason: RESTARTED.into(),
            };
            inner.end_turn(end, ChatState::Interrupted);
            agents
        };
        agents.iter().for_each(|agent| agent.shutdown());
    }

    /// Stop everything and remove the chat from disk.
    pub fn delete(&self) -> Result<(), String> {
        let (agents, folder, pictures) = {
            let mut inner = self.lock();
            inner.deleted = true;
            inner.turn = None;
            inner.questions.clear();
            inner.log = None;
            inner.subscribers.clear();
            (inner.take_agent(), inner.folder.clone(), inner.undo.clone())
        };
        agents.iter().for_each(|agent| agent.shutdown());
        pictures.forget_all();
        std::fs::remove_dir_all(&folder).map_err(|e| format!("Couldn't delete the chat: {e}"))
    }

    pub fn read(&self, before: Option<u64>, limit: usize) -> Result<ChatAnswer, String> {
        let (path, places, more) = {
            let mut inner = self.lock();
            let log = inner.log()?;
            let (places, more) = log.before(before, limit);
            (log.path().to_path_buf(), places, more)
        };
        Ok(ChatAnswer::Entries {
            entries: read(&path, &places)?,
            more,
        })
    }

    /// Entries just after `after`, up to `until`.
    pub fn read_after(&self, after: u64, until: u64) -> Result<Vec<Entry>, String> {
        const PAGE: usize = 500;
        let (path, mut places) = {
            let mut inner = self.lock();
            let log = inner.log()?;
            (log.path().to_path_buf(), log.after(after, PAGE))
        };
        places.retain(|place| place.seq <= until);
        read(&path, &places)
    }

    /// Hear everything from now on. Also the chat as it is, and the newest
    /// entry it already has: later ones all come as news.
    pub fn subscribe(&self) -> Result<(Subscription, Chat, u64), String> {
        let mut inner = self.lock();
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        let last = inner.log()?.last_seq();
        let (tx, news) = sync_channel(MAX_BEHIND);
        let (behind_bytes, lagged) = (Arc::<AtomicUsize>::default(), Arc::<AtomicBool>::default());
        inner.subscribers.push(Subscriber {
            news: tx,
            behind_bytes: behind_bytes.clone(),
            lagged: lagged.clone(),
        });
        Ok((
            Subscription {
                news,
                behind_bytes,
                lagged,
            },
            inner.chat().clone(),
            last,
        ))
    }

    // ── The worker: starts turns ──

    /// Start the worker if there is a turn to run and it isn't at it.
    fn go_on(self: &Arc<Self>, inner: &mut Inner) {
        self.goal_plan(inner);
        if inner.worker || !inner.has_next() {
            return;
        }
        inner.worker = true;
        let chat = self.clone();
        std::thread::spawn(move || {
            #[cfg(test)]
            std::thread::sleep(millis_from(SLOW_START_ENV, Duration::ZERO));
            loop {
                let job = {
                    let mut inner = chat.lock();
                    let job = inner.begin_next();
                    // Under the lock, so nothing asked from here on is missed.
                    inner.worker = job.is_some();
                    job
                };
                match job {
                    Some(job) => {
                        if !job.wait.is_zero() {
                            std::thread::sleep(job.wait);
                            let mut inner = chat.lock();
                            inner.goal_began(job.turn);
                        }
                        chat.run(job);
                        #[cfg(test)]
                        std::thread::sleep(millis_from(SLOW_END_ENV, Duration::ZERO));
                    }
                    None => return,
                }
            }
        });
    }

    fn run(self: &Arc<Self>, job: Job) {
        // An agent that was asleep may turn out to be gone just now.
        for _ in 0..2 {
            let number = match self.agent_for(job.turn) {
                Ok(Some(number)) => number,
                Ok(None) => return,
                Err(error) => return self.could_not_start(job.turn, error),
            };
            // The picture comes first: it is what undo puts back. Taken before
            // the message counts as sent, so stopping meanwhile sends nothing.
            let pictures = self.lock().undo.clone();
            pictures.before(job.turn);
            let (driver, session, opening) = {
                let mut inner = self.lock();
                if !inner.running(job.turn) {
                    return;
                }
                let Some(agent) = inner.agent.as_ref().filter(|agent| agent.number == number)
                else {
                    continue;
                };
                let (driver, session) = (agent.driver.clone(), agent.session.clone());
                if let Some(turn) = inner.turn.as_mut() {
                    turn.sent = true;
                }
                inner.saved.chat.session = Some(session.clone());
                inner.saved.start_from = None;
                inner.saved.undelivered = None;
                inner.saved.cut_off = false;
                inner.saved.chat.state = ChatState::Working;
                inner.changed();
                let opening = inner.saved.opening.clone();
                (driver, session, opening)
            };
            // What an opening tells this agent goes before the message, and
            // only to it: the log keeps the message as it was sent.
            let text = match &opening {
                Some(opening) => format!("{opening}\n\n{}", job.text),
                None => job.text.clone(),
            };
            let text = self.with_open(job.turn, &text);
            let sent = driver.send(&session, job.turn, &text, &job.files);
            let mut inner = self.lock();
            if sent.is_ok() && opening.is_some() && inner.saved.opening == opening {
                // The agent has it now: it is never told again.
                inner.saved.opening = None;
                inner.save();
            }
            if !inner.running(job.turn) {
                return;
            }
            let stopping = inner
                .turn
                .as_ref()
                .is_some_and(|turn| turn.stopping.is_some());
            match sent {
                Ok(()) if stopping => {
                    // Asked to stop before it had begun: ask again.
                    drop(inner);
                    let _ = driver.cancel(&session);
                }
                Ok(()) => {
                    drop(inner);
                    self.name_it();
                }
                Err(_) if stopping => inner.stop_now(),
                Err(error) => {
                    let (end, state) = plain_end(inner.chat().agent.clone(), Err(error), driver.error_output());
                    inner.end_turn(end, state);
                }
            }
            return;
        }
        self.could_not_start(
            job.turn,
            StartError::Other("The agent stopped while starting.".into()),
        );
    }

    fn could_not_start(&self, turn: u64, error: StartError) {
        let mut inner = self.lock();
        if !inner.running(turn) {
            return;
        }
        let (reason, state) = match error {
            StartError::NotInstalled(why) => (why, ChatState::NotInstalled),
            StartError::SignIn(why) => (why, ChatState::NeedsSignIn),
            StartError::Other(why) if inner.saved.cut_off => (why, ChatState::Interrupted),
            StartError::Other(why) => (why, ChatState::Idle),
        };
        inner.end_turn(TurnEnd::Failed { reason }, state);
    }

    /// The agent for `turn`, started if it isn't running (or runs with other
    /// access) and set to the chat's choices. `None`: the turn is over.
    fn agent_for(self: &Arc<Self>, turn: u64) -> Result<Option<u64>, StartError> {
        let (chat, start_from, running, old, start) = {
            let mut inner = self.lock();
            if !inner.running(turn) {
                return Ok(None);
            }
            let chat = inner.chat().clone();
            let usable = inner.agent.as_ref().is_some_and(|agent| {
                agent.fits_wall(&chat) && (agent.access == chat.access || mode_for(&agent.options, chat.access).is_some())
            });
            let running = inner.agent.as_ref().filter(|_| usable);
            let running = running.map(|a| {
                (
                    a.number,
                    a.driver.clone(),
                    a.session.clone(),
                    a.options.clone(),
                    a.boosts,
                )
            });
            let old = if usable { None } else { inner.agent.take() };
            if old.is_some() {
                inner.jobs_over();
            }
            let start_from = inner.saved.start_from.clone();
            (chat, start_from, running, old, inner.starts_dropped)
        };
        if let Some((number, driver, session, mut options, mut boosts)) = running {
            let chosen = choose(driver.as_ref(), &session, &mut options, &chat, &mut boosts);
            let mut inner = self.lock();
            if chosen.access_set {
                inner.offered_efforts(driver.as_ref(), &options, &chat);
                if let Some(agent) = inner.agent.as_mut().filter(|agent| agent.number == number) {
                    agent.options = options;
                    agent.boosts = chosen.boosts;
                }
                if inner.running(turn) {
                    inner.record(turn, notices(chosen.problems));
                }
                return Ok(Some(number));
            }
            // It must never work with more access than was chosen: start it
            // again with the right one.
            inner.agent = None;
            drop(inner);
            driver.shutdown();
        }
        // Gone before the next one opens the same session.
        if let Some(old) = old {
            old.driver.shutdown();
        }
        self.start_agent(turn, chat, start_from, start)
    }

    fn start_agent(
        self: &Arc<Self>,
        turn: u64,
        chat: Chat,
        start_from: Option<Point>,
        start: u64,
    ) -> Result<Option<u64>, StartError> {
        let launch = Launch {
            chat: chat.id,
            agent: chat.agent.clone(),
            account: chat.account.clone(),
            folder: chat.folder.clone(),
            access: chat.access,
            closed: Closing::of(&chat.more),
            model: chat.model.clone(),
            effort: chat.effort.clone(),
        };
        let driver = self.starter.start(&launch)?;
        {
            let mut inner = self.lock();
            if inner.starts_dropped != start {
                drop(inner);
                driver.shutdown();
                return Ok(None);
            }
            inner.opening = Some(driver.clone());
        }
        let events = driver.take_events();
        let mut forgot = false;
        let opened = match &start_from {
            None => driver.open(&chat.folder, chat.session.as_deref()),
            Some(Point { session, at }) => driver
                .fork(&chat.folder, session, Some(at))
                .or_else(|error| {
                    if error.needs_login() {
                        return Err(error);
                    }
                    log::warn!("[chat] the agent couldn't go on from {at}: {error}");
                    forgot = true;
                    driver.open(&chat.folder, None)
                }),
        };
        if driver.replays_history() {
            // The log has all of it.
            while events
                .as_ref()
                .is_some_and(|events| events.try_recv().is_ok())
            {}
        }
        let opened = opened.map(|mut session| {
            let mut boosts = Boosts::default();
            let chosen = choose(driver.as_ref(), &session.id, &mut session.options, &chat, &mut boosts);
            (session, chosen.problems, chosen.boosts)
        });
        let mut inner = self.lock();
        let wanted = inner.starts_dropped == start;
        if wanted {
            inner.opening = None;
        }
        let (session, problems, boosts, events) = match (opened, events) {
            (Ok((session, problems, boosts)), Some(events)) if wanted => (session, problems, boosts, events),
            (opened, _) => {
                drop(inner);
                let last_words = driver
                    .error_output()
                    .filter(|words| !words.trim().is_empty());
                driver.shutdown();
                return match opened {
                    _ if !wanted => Ok(None),
                    Err(error) if error.needs_login() => {
                        Err(StartError::SignIn(sign_in_reason(&chat.agent, error.message)))
                    }
                    Err(error) => {
                        // One that never answered said nothing of why.
                        let said = last_words.filter(|_| !error.is_timeout());
                        let why = dragent_acp::plain_words(&said.unwrap_or(error.message));
                        Err(StartError::Other(format!(
                            "{} stopped while starting: {why}",
                            name(&chat.agent)
                        )))
                    }
                    Ok(_) => Err(StartError::Other("The agent has nothing to say.".into())),
                };
            }
        };
        inner.agents_started += 1;
        let number = inner.agents_started;
        let mut problems = problems;
        let earlier = chat.session.as_ref().filter(|_| start_from.is_none());
        if forgot || earlier.is_some_and(|earlier| *earlier != session.id) {
            let told = inner.tell_instead(turn);
            // A side question never depended on the copy: nothing to report.
            if chat.more.side_of.is_none() {
                let then = match told {
                    true => "so it was told again in words what was said and done",
                    false => "so it goes on without remembering what came before",
                };
                problems.push(format!("{} couldn't reopen this conversation, {then}.", name(&chat.agent)));
            }
        }
        inner.offered_efforts(driver.as_ref(), &session.options, &chat);
        inner.agent = Some(Agent {
            number,
            driver,
            session: session.id,
            options: session.options,
            access: chat.access,
            closed: launch.closed,
            boosts,
            told: Told::knows_how(),
        });
        inner.quiet_since = Instant::now();
        inner.record(turn, notices(problems));
        let chat = self.clone();
        std::thread::spawn(move || chat.listen(number, events));
        Ok(Some(number))
    }

    // ── The listener: what the agent says ──

    /// Hear agent `number` until it is gone or replaced.
    fn listen(self: Arc<Self>, number: u64, events: Receiver<Event>) {
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        let usual = match self.chat().more.in_terminal {
            Some(_) => IDLE_STOP_TERMINAL,
            None => IDLE_STOP,
        };
        let idle_stop = millis_from(IDLE_STOP_ENV, usual);
        let stop_grace = millis_from(STOP_GRACE_ENV, STOP_GRACE);
        let look_again = LOOK_AGAIN
            .min(idle_stop / 2)
            .min(stop_grace / 2)
            .max(Duration::from_millis(10));
        loop {
            let wait = {
                let inner = self.lock();
                if !inner.is_agent(number) {
                    return;
                }
                inner
                    .translator
                    .due_in(Instant::now())
                    .unwrap_or(look_again)
            };
            let event = match events.recv_timeout(wait) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Event::Exited),
            };
            if let Some(event) = event {
                self.hear(number, event);
            }
            // The rest is due by time, however much the agent says.
            let mut inner = self.lock();
            if !inner.is_agent(number) {
                return;
            }
            if inner
                .translator
                .due_in(Instant::now())
                .is_some_and(|due| due.is_zero())
            {
                let turn = inner.turn_to_log();
                let news = inner.translator.flush().into_iter().collect();
                inner.record(turn, news);
            }
            let stopping = inner.turn.as_ref().and_then(|turn| turn.stopping);
            if stopping.is_some_and(|since| since.elapsed() >= stop_grace) {
                log::warn!("[chat] the agent didn't stop when asked; stopping its process");
                inner.drop_agent();
                inner.stop_now();
                self.go_on(&mut inner);
            } else if inner.turn.is_none()
                && !inner.worker
                && inner.quiet_since.elapsed() >= idle_stop
                && !inner.translator.jobs.any_running()
            {
                inner.drop_agent();
            }
        }
    }

    fn hear(self: &Arc<Self>, number: u64, event: Event) {
        let mut inner = self.lock();
        if !inner.is_agent(number) {
            return;
        }
        match event {
            // The agent changed what it may do (a plan was approved): the
            // chat must say so, and later turns must keep it.
            Event::Update {
                update: Update::ModeChanged(mode),
                ..
            } => {
                if let Some(picker) = inner.agent.as_mut().and_then(|a| a.options.mode.as_mut()) {
                    picker.current = mode.clone();
                }
                drop(inner);
                if let Some(access) = access_named(&mode) {
                    self.set_access(access);
                }
            }
            // The next turn began already: it is about the one before.
            Event::Update {
                update: Update::Suggestion(_),
                ..
            } if inner.turn.is_some() => {}
            Event::Update { update: Update::Fast { can, on }, .. } => inner.heard_fast(can, on),
            Event::Update { update: Update::Ultracode { can, on }, .. } => inner.heard_ultracode(can, on),
            Event::Update { update: Update::SignIns(services), .. } => inner.wait_for_sign_ins(services),
            Event::Update { update: Update::Commands(commands), .. } => inner.offered_commands(commands),
            Event::Update { update, .. } => {
                let now = Instant::now();
                inner.quiet_since = now;
                let turn = inner.turn_to_log();
                let news = inner.translator.update(turn, update, now);
                inner.record(turn, news);
            }
            Event::Permission(request) => self.asked(inner, request),
            Event::TurnEnded { turn, result, .. } => {
                let ours = inner
                    .turn
                    .as_ref()
                    .filter(|running| running.number == turn && running.sent);
                // One that was over already, reported late, ends nothing now.
                let Some(stopping) = ours.map(|running| running.stopping.is_some()) else {
                    return;
                };
                if stopping {
                    inner.stop_now();
                } else {
                    let last_words = inner
                        .agent
                        .as_ref()
                        .and_then(|agent| agent.driver.error_output());
                    let (end, state) = plain_end(inner.chat().agent.clone(), result, last_words);
                    inner.end_turn(end, state);
                }
                self.go_on(&mut inner);
            }
            Event::OwnTurnStarted { .. } => inner.begin_own(),
            Event::OwnTurnEnded { result, .. } => {
                inner.end_own(result);
                self.go_on(&mut inner);
            }
            Event::Exited => {
                inner.agent_gone();
                self.go_on(&mut inner);
            }
        }
    }
}

fn can_be_sent(message: &Waiting) -> Result<(), String> {
    if message.text.trim().is_empty() && message.files.is_empty() {
        return Err("Write a message first.".into());
    }
    if message.text.len() > MAX_MESSAGE_BYTES {
        return Err("This message is too long. Attach it as a file instead.".into());
    }
    Ok(())
}

/// The last place known in the session `saved` goes on in. After a hand-over
/// the last stand is another agent's, and no point of it is this one's to use.
fn last_point(saved: &Saved) -> Option<Point> {
    let stand = saved.stands.last().filter(|_| saved.opening.is_none() && new_session::has_begun(saved))?;
    let mine = stand.agent.is_empty() || stand.agent == saved.chat.agent;
    let session = saved.chat.session.as_ref();
    let point = stand.point.as_ref().filter(|_| mine)?;
    session.is_none_or(|session| *session == point.session).then(|| point.clone())
}

fn read(path: &Path, places: &[Place]) -> Result<Vec<Entry>, String> {
    store::read_places(path, places).map_err(|e| format!("Couldn't read this chat: {e}"))
}

mod after_limit;
mod branch;
mod choices;
mod choose;
mod commands;
mod compact;
mod goal;
mod granted;
mod hand_over;
pub(super) mod pages;
mod retell;
mod retell_agents;
mod side;
mod looked;
mod named;
pub mod aside;
mod new_session;
mod now;
mod snooze;
mod terminal;
mod undo;
mod undo_files;
mod whats_open;
mod work;
#[cfg(test)]
mod real_tests;
