//! The line between a chat tab and the host. Everything here runs on
//! background threads; what comes back waits in an inbox the tab empties
//! once a frame.

use crate::chat::composer::Account;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dragent_host::chat::{
    Chat, ChatAnswer, ChatNews, ChatRequest, Entry, NewChat, UndoFile, UndoFrom, Waiting,
};
use dragent_host::client::{ChatFollow, CHAT_GONE};
use dragent_host::provider_accounts::Probe;
use dragent_host::HostClient;
use uuid::Uuid;

use super::state::{News, Page};

/// Entries read when a chat opens, and each time more of the past is shown.
pub const PAGE: usize = 400;
/// Entries taken in per frame, so catching up on hours never freezes it.
pub const PER_FRAME: usize = 300;

/// The host as the tab uses it. Every call waits for its answer.
pub trait Host: Send + Sync + 'static {
    fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String>;
    fn follow(
        &self,
        chat: Uuid,
        after: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String>;
    /// The account `agent` uses in `folder`: "system", or a profile's id.
    fn account(&self, agent: &str, folder: &Path) -> Result<String, String>;
    /// The accounts `agent` can be used with, the computer's own sign-in
    /// first.
    fn accounts(&self, _agent: &str) -> Vec<Account> {
        Vec::new()
    }
    /// `chat`'s agent leads `team`.
    fn lead(&self, _team: &str, _chat: &Chat, _model: Option<&str>) -> Result<(), String> {
        Err("There are no teams here.".to_string())
    }
    /// What to run in a terminal to sign `agent` in.
    fn sign_in(&self, _agent: &str, _account: Option<Uuid>) -> Result<String, String> {
        Err("There is no terminal here.".to_string())
    }
    /// What is known of `agent`'s sign-in. `None`: it couldn't be asked.
    fn signed_in(&self, _agent: &str, _account: Option<Uuid>) -> Option<Probe> {
        None
    }
    /// The same, made sure of: an agent whose status can't tell is opened to
    /// see. `again`: don't go by an earlier answer.
    fn lets_in(&self, agent: &str, account: Option<Uuid>, _again: bool) -> Option<Probe> {
        self.signed_in(agent, account)
    }
    /// Whether `agent`'s program is where the chat runs.
    fn installed(&self, agent: &str) -> bool;
    /// The same, for many agents in one lookup where the host can.
    fn installed_many(&self, agents: &[String]) -> Vec<(String, bool)> {
        agents.iter().map(|agent| (agent.clone(), self.installed(agent))).collect()
    }
}

/// The host that runs chats in `folder`.
#[cfg(target_family = "wasm")]
pub fn host_of(_folder: &Path) -> Arc<dyn Host> {
    Arc::new(LocalHost::default())
}
#[cfg(not(target_family = "wasm"))]
pub use super::remote::host_of;

/// The host on this computer, started when it isn't running.
#[derive(Default)]
pub struct LocalHost {
    client: Mutex<Option<HostClient>>,
}

impl LocalHost {
    fn client(&self) -> Result<HostClient, String> {
        // Tests never start or reach a real host.
        if cfg!(test) {
            return Err("There is no host in tests.".to_string());
        }
        if let Some(client) = held(&self.client).clone() {
            return Ok(client);
        }
        let client = HostClient::ensure_host()?;
        *held(&self.client) = Some(client.clone());
        Ok(client)
    }

    /// After an error the host is looked up anew: it may have restarted.
    fn with<T>(&self, ask: impl FnOnce(&HostClient) -> Result<T, String>) -> Result<T, String> {
        let answer = self.client().and_then(|client| ask(&client));
        if answer.is_err() {
            *held(&self.client) = None;
        }
        answer
    }
}

impl Host for LocalHost {
    fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        self.with(|client| client.chat(request))
    }

    fn follow(
        &self,
        chat: Uuid,
        after: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        self.with(|client| client.follow_chat(chat, after, follow, on_news))
    }

    #[cfg(target_family = "wasm")]
    fn account(&self, _agent: &str, _folder: &Path) -> Result<String, String> {
        Ok("system".to_string())
    }

    #[cfg(target_family = "wasm")]
    fn installed(&self, _agent: &str) -> bool {
        true
    }

    #[cfg(not(target_family = "wasm"))]
    fn lead(&self, team: &str, chat: &Chat, model: Option<&str>) -> Result<(), String> {
        crate::cli::team::set_lead(team, &chat.id.to_string(), &chat.agent, model)
    }

    #[cfg(not(target_family = "wasm"))]
    fn sign_in(&self, agent: &str, account: Option<Uuid>) -> Result<String, String> {
        use dragent_host::agent_accounts::{host_shell_kind, sign_in_command};
        sign_in_command(agent, account, host_shell_kind())
    }

    #[cfg(not(target_family = "wasm"))]
    fn signed_in(&self, agent: &str, account: Option<Uuid>) -> Option<Probe> {
        use dragent_host::development::AccountsRequest;
        account_answer(AccountsRequest::Status { provider: agent.to_string(), target: account })
    }

    #[cfg(not(target_family = "wasm"))]
    fn lets_in(&self, agent: &str, account: Option<Uuid>, again: bool) -> Option<Probe> {
        use dragent_host::development::AccountsRequest;
        account_answer(AccountsRequest::LetsIn { provider: agent.to_string(), target: account, again })
    }

    #[cfg(not(target_family = "wasm"))]
    fn account(&self, agent: &str, folder: &Path) -> Result<String, String> {
        use dragent_host::agent_accounts::{project_for, Registry, Selection};
        if crate::workspace::home::is_home(folder) {
            return Ok("system".to_string());
        }
        let registry = Registry::load()?;
        let project = project_for(folder, &registry);
        let binding = registry.resolve(agent, project.as_deref(), &Selection::Inherit)?;
        Ok(match binding.selection {
            Selection::Profile(id) => id.to_string(),
            Selection::System | Selection::Inherit => "system".to_string(),
        })
    }

    #[cfg(not(target_family = "wasm"))]
    fn accounts(&self, agent: &str) -> Vec<Account> {
        let name = dragent_host::provider_accounts::provider_name(agent);
        let registry = dragent_host::agent_accounts::Registry::load().unwrap_or_default();
        let own = Account {
            id: "system".to_string(),
            name: format!("{name} · Default"),
            accent: registry.system.get(agent).and_then(|entry| entry.accent.clone()),
        };
        let mut profiles: Vec<_> = registry
            .profiles
            .iter()
            .filter(|profile| profile.provider == agent && profile.enabled)
            .collect();
        profiles.sort_by_key(|profile| profile.label.to_lowercase());
        let profiles = profiles.into_iter().map(|profile| Account {
            id: profile.id.to_string(),
            name: format!("{name} · {}", profile.label),
            accent: profile.accent.clone(),
        });
        std::iter::once(own).chain(profiles).collect()
    }

    #[cfg(not(target_family = "wasm"))]
    fn installed(&self, agent: &str) -> bool {
        let program = dragent_acp::program_for(agent).unwrap_or(agent);
        dragent_host::host_tools::lookup(&[program.to_string()])
            .iter()
            .any(|(_, found)| *found)
    }

    #[cfg(not(target_family = "wasm"))]
    fn installed_many(&self, agents: &[String]) -> Vec<(String, bool)> {
        // One shell probe for every program, not one per agent.
        let programs: Vec<String> = agents
            .iter()
            .map(|agent| dragent_acp::program_for(agent).unwrap_or(agent).to_string())
            .collect();
        let found: std::collections::HashMap<String, bool> =
            dragent_host::host_tools::lookup(&programs).into_iter().collect();
        agents
            .iter()
            .map(|agent| {
                let program = dragent_acp::program_for(agent).unwrap_or(agent);
                (agent.clone(), found.get(program).copied().unwrap_or(false))
            })
            .collect()
    }
}

/// What is known of an account on this computer.
#[cfg(not(target_family = "wasm"))]
fn account_answer(request: dragent_host::development::AccountsRequest) -> Option<Probe> {
    use dragent_host::development::{execute, AccountsResponse, DevelopmentRequest, DevelopmentResponse};
    match execute(DevelopmentRequest::Accounts(request)) {
        Ok(DevelopmentResponse::Accounts(AccountsResponse::Status(who))) => {
            Some(crate::workspace::provider_sign_in::probe_of(&who))
        }
        _ => None,
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Something for the tab to take in.
pub enum Heard {
    News(News),
    Created(Result<Chat, String>),
    CouldNotSend {
        id: Uuid,
        why: String,
    },
    CouldNotAnswer {
        question: String,
        why: String,
    },
    /// A message left the waiting list, to go into the running turn.
    Unqueued {
        text: String,
        files: Vec<PathBuf>,
    },
    /// The chat went back; what the message there said, to change and send again.
    WentBack {
        text: String,
        files: Vec<PathBuf>,
    },
    /// The new chat that starts with a part of this one.
    Branched(Result<Chat, String>),
    /// The side chat that knows this one's conversation.
    Sided(Result<Chat, String>),
    /// The page to sign in to an outside service on, or why there is none.
    SignInPage(Result<String, String>),
    /// What undoing `from` would do.
    Undoable {
        from: UndoFrom,
        files: Result<Vec<UndoFile>, String>,
    },
    /// Anything else that was asked for and refused.
    Refused(String),
}

struct Inbox {
    heard: Mutex<VecDeque<Heard>>,
    wake: async_channel::Sender<()>,
}

impl Inbox {
    fn put(&self, heard: Heard) {
        held(&self.heard).push_back(heard);
        // One waiting wake-up is enough.
        let _ = self.wake.try_send(());
    }
}

/// Which chat a tab shows, for closing it when the tab is already gone.
#[derive(Clone)]
pub struct CloseHandle {
    host: Arc<dyn Host>,
    chat: Arc<Mutex<Closing>>,
}

#[derive(Default)]
struct Closing {
    chat: Option<Uuid>,
    closed: bool,
}

impl CloseHandle {
    pub fn chat(&self) -> Option<Uuid> {
        held(&self.chat).chat
    }

    /// Stop the agent and free its process; the chat stays saved.
    pub fn close(&self) {
        let chat = {
            let mut closing = held(&self.chat);
            closing.closed = true;
            closing.chat
        };
        let Some(chat) = chat else { return };
        let host = self.host.clone();
        crate::bg::detach(move || {
            if let Err(error) = host.chat(ChatRequest::Close { chat }) {
                log::warn!("[chat] couldn't close chat {chat}: {error}");
            }
        });
    }

    fn is_closed(&self) -> bool {
        held(&self.chat).closed
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs jobs one after another, in the order they came.
#[derive(Clone, Default)]
pub(crate) struct Lane {
    jobs: Arc<Mutex<(VecDeque<Job>, bool)>>,
}

impl Lane {
    pub(crate) fn run(&self, job: Job) {
        {
            let mut jobs = held(&self.jobs);
            jobs.0.push_back(job);
            if std::mem::replace(&mut jobs.1, true) {
                return;
            }
        }
        let lane = self.jobs.clone();
        crate::bg::detach(move || loop {
            let job = {
                let mut jobs = held(&lane);
                match jobs.0.pop_front() {
                    Some(job) => job,
                    None => {
                        jobs.1 = false;
                        return;
                    }
                }
            };
            job();
        });
    }
}

/// A new chat, but for the account, which is looked up on the way.
#[derive(Clone, Debug)]
pub struct Start {
    pub folder: PathBuf,
    pub agent: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: dragent_host::chat::Access,
    /// Work faster from the first turn, when the agent can.
    pub fast: bool,
    pub ultracode: bool,
    /// The one picked; `None` takes what the project uses.
    pub account: Option<String>,
    /// The team its agent leads.
    pub leads: Option<String>,
}

pub struct Link {
    host: Arc<dyn Host>,
    inbox: Arc<Inbox>,
    lane: Lane,
    follow: Option<ChatFollow>,
    closing: CloseHandle,
}

impl Link {
    /// The receiver gets a word whenever [`Self::heard`] has something.
    pub fn new(host: Arc<dyn Host>) -> (Self, async_channel::Receiver<()>) {
        let (wake, woken) = async_channel::bounded(1);
        let link = Link {
            closing: CloseHandle {
                host: host.clone(),
                chat: Default::default(),
            },
            host,
            inbox: Arc::new(Inbox {
                heard: Default::default(),
                wake,
            }),
            lane: Lane::default(),
            follow: None,
        };
        (link, woken)
    }

    pub fn close_handle(&self) -> CloseHandle {
        self.closing.clone()
    }

    /// What arrived, at most [`PER_FRAME`] entries of it; `true` when more
    /// is waiting.
    pub fn heard(&self) -> (Vec<Heard>, bool) {
        let mut waiting = held(&self.inbox.heard);
        let mut taken: Vec<Heard> = Vec::new();
        let mut room = PER_FRAME;
        while room > 0 {
            match waiting.pop_front() {
                None => break,
                Some(Heard::News(News::Entries(mut entries))) => {
                    if entries.len() > room {
                        let rest = entries.split_off(room);
                        waiting.push_front(Heard::News(News::Entries(rest)));
                    }
                    room -= entries.len().min(room);
                    match taken.last_mut() {
                        Some(Heard::News(News::Entries(held))) => held.append(&mut entries),
                        _ => taken.push(Heard::News(News::Entries(entries))),
                    }
                }
                Some(other) => taken.push(other),
            }
        }
        (taken, !waiting.is_empty())
    }

    /// Hear chat `chat` from entry `after` on; its newest entries first when
    /// `None`.
    pub fn follow(&mut self, chat: Uuid, agent: &str, after: Option<u64>) {
        if self.follow.is_some() {
            return;
        }
        held(&self.closing.chat).chat = Some(chat);
        let follow = ChatFollow::new();
        self.follow = Some(follow.clone());
        let (host, inbox, agent) = (self.host.clone(), self.inbox.clone(), agent.to_string());
        crate::bg::detach(move || {
            follow_until_stopped(&*host, &inbox, chat, &agent, after, &follow)
        });
    }

    pub fn create(&self, start: Start) {
        let (host, inbox, closing) = (self.host.clone(), self.inbox.clone(), self.closing.clone());
        self.lane.run(Box::new(move || {
            let (leads, model) = (start.leads, start.model.clone());
            let made = match start.account {
                Some(account) => Ok(account),
                None => host.account(&start.agent, &start.folder),
            }
                .and_then(|account| {
                    let access = start.access.for_agent(&start.agent);
                    host.chat(ChatRequest::Create(NewChat {
                        workspace: None,
                        folder: start.folder,
                        agent: start.agent,
                        account,
                        model: start.model,
                        effort: start.effort,
                        access,
                        fast: start.fast,
                        ultracode: start.ultracode,
                        in_terminal: None,
                        secrets_closed: false,
                    }))
                })
                .and_then(|answer| match answer {
                    ChatAnswer::Chat(chat) => Ok(chat),
                    _ => Err(crate::i18n::translate("chat.tab.start-failed", "The chat couldn't be started.")),
                })
                // Its seat first: what it does with its first message
                // depends on it.
                .and_then(|chat| match &leads {
                    Some(team) => host
                        .lead(team, &chat, model.as_deref())
                        .map(|()| chat.clone())
                        .inspect_err(|_| {
                            let _ = host.chat(ChatRequest::Delete { chat: chat.id });
                        }),
                    None => Ok(chat),
                });
            if let Ok(chat) = &made {
                if closing.is_closed() {
                    // The tab was closed meanwhile, with nothing said in it.
                    let _ = host.chat(ChatRequest::Delete { chat: chat.id });
                    return;
                }
                held(&closing.chat).chat = Some(chat.id);
            }
            inbox.put(Heard::Created(made));
        }));
    }

    /// Ask the host. Only what went wrong comes back: the rest is news.
    pub fn ask(&self, request: ChatRequest) {
        // Stopping and answering never wait behind anything else.
        let urgent = matches!(
            request,
            ChatRequest::Stop { .. }
                | ChatRequest::Answer { .. }
                | ChatRequest::Reply { .. }
                | ChatRequest::StopJob { .. }
                | ChatRequest::SignIn { .. }
                | ChatRequest::Continue { .. }
        );
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        let job: Job = Box::new(move || {
            let heard = |why: String| match &request {
                ChatRequest::Send { id, .. } | ChatRequest::SendOn { id, .. } => Heard::CouldNotSend { id: *id, why },
                ChatRequest::Answer { question, .. } | ChatRequest::Reply { question, .. } => Heard::CouldNotAnswer {
                    question: question.clone(),
                    why,
                },
                ChatRequest::SignIn { .. } => Heard::SignInPage(Err(why)),
                _ => Heard::Refused(why),
            };
            match host.chat(request.clone()) {
                Ok(ChatAnswer::Link { url }) => inbox.put(Heard::SignInPage(Ok(url))),
                Ok(_) => {}
                Err(why) => inbox.put(heard(why)),
            }
        });
        if urgent {
            crate::bg::detach(job);
        } else {
            self.lane.run(job);
        }
    }

    /// Take `message` off the waiting list. Only when it still was there does
    /// it come back, so it is never said twice.
    pub fn unqueue(&self, chat: Uuid, message: Waiting) {
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        self.lane.run(Box::new(move || {
            let Waiting { id, text, files, .. } = message;
            inbox.put(match host.chat(ChatRequest::RemoveWaiting { chat, id }) {
                Ok(_) => Heard::Unqueued { text, files },
                Err(why) => Heard::Refused(why),
            });
        }));
    }

    /// Go back to before `message`, and hear of it only once that is done.
    pub fn go_back(&self, chat: Uuid, message: Waiting) {
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        self.lane.run(Box::new(move || {
            let Waiting { id, text, files, .. } = message;
            inbox.put(match host.chat(ChatRequest::GoBack { chat, to: id }) {
                Ok(_) => Heard::WentBack { text, files },
                Err(why) => Heard::Refused(why),
            });
        }));
    }

    /// Ask what undoing `from` would do; the answer comes as [`Heard::Undoable`].
    pub fn undoable(&self, chat: Uuid, from: UndoFrom) {
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        // Working it out may take a while: nothing sent waits for it.
        crate::bg::detach(move || {
            let files = host
                .chat(ChatRequest::Undoable { chat, from: from.clone() })
                .and_then(|answer| match answer {
                    ChatAnswer::Undoable { files } => Ok(files),
                    _ => Err(crate::i18n::translate(
                        "chat.undo.unknown",
                        "The files couldn't be looked up.",
                    )),
                });
            inbox.put(Heard::Undoable { from, files });
        });
    }

    /// Put the agent's files back, then go back to before `message`. If
    /// undoing fails, the chat stays.
    pub fn undo_then_go_back(&self, chat: Uuid, from: UndoFrom, message: Waiting) {
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        self.lane.run(Box::new(move || {
            let Waiting { id, text, files, .. } = message;
            if let Err(why) = host.chat(ChatRequest::Undo { chat, from }) {
                inbox.put(Heard::Refused(why));
                return;
            }
            inbox.put(match host.chat(ChatRequest::GoBack { chat, to: id }) {
                Ok(_) => Heard::WentBack { text, files },
                Err(why) => Heard::Refused(why),
            });
        }));
    }

    pub fn branch(&self, chat: Uuid, turn: u64) {
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        crate::bg::detach(move || {
            let made = host
                .chat(ChatRequest::Branch { chat, turn })
                .and_then(|answer| match answer {
                    ChatAnswer::Chat(chat) => Ok(chat),
                    _ => Err(crate::i18n::translate("chat.tab.start-failed", "The chat couldn't be started.")),
                });
            inbox.put(Heard::Branched(made));
        });
    }

    /// A side chat that knows `chat`'s conversation.
    pub fn side(&self, chat: Uuid) {
        let (host, inbox) = (self.host.clone(), self.inbox.clone());
        crate::bg::detach(move || {
            let made = host
                .chat(ChatRequest::Side { chat })
                .and_then(|answer| match answer {
                    ChatAnswer::Chat(side) => Ok(side),
                    _ => Err(crate::i18n::translate(
                        "chat.side.failed",
                        "The side question couldn't be opened.",
                    )),
                });
            inbox.put(Heard::Sided(made));
        });
    }

    /// Read what came before entry `before` and lay it out together with
    /// `after` it, all in the background.
    pub fn read_earlier(&self, chat: Uuid, agent: &str, before: u64, after: Vec<Arc<Entry>>) {
        let (host, inbox, agent) = (self.host.clone(), self.inbox.clone(), agent.to_string());
        crate::bg::detach(move || {
            let news = match read(&*host, chat, Some(before)) {
                Ok((mut entries, more)) => {
                    entries.extend(after);
                    News::Earlier(Page::new(&agent, entries, more))
                }
                Err(_) => News::EarlierFailed(crate::i18n::translate("chat.tab.earlier-failed", "Earlier messages couldn't be loaded.")),
            };
            inbox.put(Heard::News(news));
        });
    }
}

impl Drop for Link {
    /// The tab is gone: stop listening. Closing the chat is a separate step,
    /// so quitting the app stops nothing.
    fn drop(&mut self) {
        if let Some(follow) = &self.follow {
            follow.stop();
        }
    }
}

fn read(
    host: &dyn Host,
    chat: Uuid,
    before: Option<u64>,
) -> Result<(Vec<Arc<Entry>>, bool), String> {
    match host.chat(ChatRequest::Read {
        chat,
        before,
        limit: PAGE,
    })? {
        ChatAnswer::Entries { entries, more } => {
            Ok((entries.into_iter().map(Arc::new).collect(), more))
        }
        _ => Err(crate::i18n::translate("chat.tab.read-failed", "The conversation couldn't be read.")),
    }
}

fn follow_until_stopped(
    host: &dyn Host,
    inbox: &Inbox,
    chat: Uuid,
    agent: &str,
    after: Option<u64>,
    follow: &ChatFollow,
) {
    let tell = |news: News| {
        if !follow.is_stopped() {
            inbox.put(Heard::News(news));
        }
    };
    let mut wait = Duration::from_millis(250);
    let mut last = after;
    let mut trouble = false;
    while !follow.is_stopped() {
        let result = match last {
            None => read(host, chat, None).map(|(entries, more)| {
                last = Some(entries.last().map_or(0, |entry| entry.seq));
                tell(News::Loaded(Page::new(agent, entries, more)));
            }),
            Some(from) => {
                let mut newest = from;
                let result = host.follow(chat, from, follow, &mut |news| {
                    if std::mem::take(&mut trouble) {
                        tell(News::Unreachable(None));
                    }
                    match news {
                        ChatNews::Entries { entries, .. } => {
                            if let Some(entry) = entries.last() {
                                newest = newest.max(entry.seq);
                                tell(News::Entries(entries));
                            }
                        }
                        ChatNews::Chat(chat) => tell(News::Chat(chat)),
                        ChatNews::Lagged { .. } => {}
                    }
                });
                last = Some(newest);
                result
            }
        };
        match result {
            Ok(()) => wait = Duration::from_millis(250),
            Err(error) if error == CHAT_GONE => return tell(News::Gone),
            Err(error) => {
                log::warn!("[chat] can't reach chat {chat}: {error}");
                trouble = true;
                tell(News::Unreachable(Some(
                    crate::i18n::translate("chat.tab.unreachable", "Can't reach this chat right now. Trying again…"),
                )));
                let until = Instant::now() + wait;
                while !follow.is_stopped() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(50));
                }
                wait = (wait * 2).min(Duration::from_secs(5));
            }
        }
    }
}
