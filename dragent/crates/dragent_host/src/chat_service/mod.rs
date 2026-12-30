//! The chat service: a small process, one per organisation, that runs agent
//! chats and saves everything that happens in them.
//!
//! The host starts it on first use and finds it again after its own restart,
//! so a turn goes on while the app is closed or updated. It closes when no
//! agent is running and nobody is connected.
//!
//! [`supervisor`]: the host's side. [`wire`]: what the two say. [`live`]: one
//! chat. [`store`]: a chat on disk. [`agent`]: starting agents.
//! [`translate`]: what agents say, as chat entries.

pub mod agent;
mod closing;
mod jobs;
pub mod lets_in;
mod live;
mod resets;
mod seen;
mod store;
mod task_tools;
mod tools;
pub mod supervisor;
mod translate;
pub mod wall;
pub mod wire;

pub use agent::InstalledAgents;
pub use live::aside;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod named_tests;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::chat::{Chat, ChatAnswer, ChatNews, ChatRequest, Waiting};
use crate::client::CHAT_GONE;
use crate::protocol::{read_message, tokens_equal, write_message, ServiceEndpoint};
use crate::server::{generate_host_id, generate_token, now_ms};
use crate::service_lifecycle as life;
use crate::transport::{Listener, Stream};
use agent::StartAgent;
use live::{Heard, LiveChat};
use wire::{Ask, Envelope, Reply};

/// How long the service stays with nothing to do.
const EMPTY_EXIT: Duration = Duration::from_secs(60);
/// Test override for [`EMPTY_EXIT`], in milliseconds.
pub const EMPTY_EXIT_ENV: &str = "DRAGENT_CHAT_EMPTY_EXIT_MS";
/// Chat `id`'s record as last saved, read without asking the service.
pub fn saved_chat(id: Uuid) -> Option<Chat> {
    let chats = dragent_paths::organisation_dir().join(store::CHATS_DIR);
    let saved = store::read_saved(&chats.join(id.to_string())).ok()?;
    Some(saved.chat)
}

/// Held for the service's whole life: two must never write the same chats.
const LOCK_FILE: &str = "chat-service.lock";
/// How long the service before this one gets to finish closing.
const PREDECESSOR_WAIT: Duration = Duration::from_secs(10);
/// Most entries one `Read` returns.
const MAX_READ: usize = 1000;

struct Service {
    org_dir: PathBuf,
    record: ServiceEndpoint,
    starter: Arc<dyn StartAgent>,
    chats: Mutex<HashMap<Uuid, Arc<LiveChat>>>,
    /// Shared by requests; closing takes it alone, so no request is cut off.
    gate: RwLock<()>,
    /// Decided to close: requests are sent to the next service.
    closing: AtomicBool,
    /// Held to write or remove the record.
    record_file: Mutex<()>,
    /// A newer build waits for this one to finish its work.
    make_way: AtomicBool,
    subscribers: AtomicUsize,
    requests: AtomicU64,
}

/// Run the chat service until it has nothing left to do.
pub fn run_service() -> anyhow::Result<()> {
    run_with(Arc::new(agent::InstalledAgents))
}

pub(crate) fn run_with(starter: Arc<dyn StartAgent>) -> anyhow::Result<()> {
    let org_dir = crate::pty_supervisor::org_dir();
    let _only_one = take_lock(&org_dir)?;
    own_group();
    if let Some(before) = wire::read_record(&org_dir) {
        stop_leftovers(&before);
    }
    let chats_dir = org_dir.join(store::CHATS_DIR);
    store::private_dir(&chats_dir)?;
    let chats = load_chats(&chats_dir, &starter);
    let listener = Listener::bind_local(Some(&org_dir.join(wire::SOCKET_FILE)), &[])?;
    let record = ServiceEndpoint {
        version: wire::CHAT_SERVICE_VERSION,
        build_id: crate::build_identity::current().to_owned(),
        port: listener.port(),
        socket: listener.socket_path(),
        token: generate_token(),
        pid: std::process::id(),
        host_id: generate_host_id(),
        started_at_unix_ms: now_ms(),
    };
    store::write_json(&wire::record_path(&org_dir), &record)?;
    log::info!(
        "[chat] service up pid={} with {} chats",
        record.pid,
        chats.len()
    );
    let service = Arc::new(Service {
        org_dir,
        record,
        starter,
        chats: Mutex::new(chats),
        gate: RwLock::new(()),
        closing: AtomicBool::new(false),
        record_file: Mutex::new(()),
        make_way: AtomicBool::new(false),
        subscribers: AtomicUsize::new(0),
        requests: AtomicU64::new(0),
    });
    {
        let service = service.clone();
        std::thread::spawn(move || service.keep_house());
    }
    listener.set_nonblocking(true)?;
    while !service.closing.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok(stream) if stream.is_local_peer() => {
                let service = service.clone();
                std::thread::spawn(move || service.serve(stream));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                #[cfg(unix)]
                if listener.wait_readable(Duration::from_millis(100)).is_err() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                #[cfg(not(unix))]
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    // Answers on their way out get a moment.
    std::thread::sleep(Duration::from_millis(100));
    for chat in service.all() {
        chat.shut_down();
    }
    listener.remove_socket_file();
    log::info!("[chat] service closed pid={}", service.record.pid);
    Ok(())
}

fn take_lock(org_dir: &Path) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(org_dir)?;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(org_dir.join(LOCK_FILE))?;
    let deadline = Instant::now() + PREDECESSOR_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => anyhow::bail!("another chat service is running: {error}"),
        }
    }
}

/// Lead a process group of our own: agents belong to it, so the next service
/// can find any that outlive a crash, and a Ctrl-C meant for the app that
/// started all this passes them by.
fn own_group() {
    #[cfg(unix)]
    unsafe {
        libc::setpgid(0, 0);
    }
}

/// Agents of a service that crashed may go on working where nobody sees it.
/// Stop them before their sessions are opened again.
fn stop_leftovers(before: &ServiceEndpoint) {
    #[cfg(unix)]
    {
        let group = before.pid as libc::pid_t;
        // A group outliving its leader keeps that number from being reused,
        // until the computer restarts.
        let same_boot = before.started_at_unix_ms / 1000 >= sysinfo::System::boot_time();
        if group <= 1 || !same_boot || crate::stale::process_may_be_alive(before.pid) {
            return;
        }
        let signal = |signal| unsafe { libc::kill(-group, signal) == 0 };
        if !signal(libc::SIGTERM) {
            return;
        }
        log::warn!("[chat] stopping agents left behind by the chat service before this one");
        let deadline = Instant::now() + Duration::from_secs(2);
        while signal(0) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        signal(libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = before;
}

fn load_chats(dir: &Path, starter: &Arc<dyn StartAgent>) -> HashMap<Uuid, Arc<LiveChat>> {
    let mut chats = HashMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<Uuid>().ok())
            .is_none()
        {
            continue;
        }
        match LiveChat::load(entry.path(), starter.clone()) {
            Ok(chat) => {
                chats.insert(chat.chat().id, chat);
            }
            Err(error) => log::warn!(
                "[chat] couldn't read the chat in {}: {error}",
                entry.path().display()
            ),
        }
    }
    chats
}

/// Counts one subscriber for as long as it is served.
struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn send(stream: &Stream, reply: Result<Reply, String>) -> bool {
    write_message(&mut &*stream, &reply).is_ok()
}

impl Service {
    fn chats(&self) -> MutexGuard<'_, HashMap<Uuid, Arc<LiveChat>>> {
        self.chats.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn all(&self) -> Vec<Arc<LiveChat>> {
        self.chats().values().cloned().collect()
    }

    fn chat(&self, id: Uuid) -> Result<Arc<LiveChat>, String> {
        self.chats()
            .get(&id)
            .cloned()
            .ok_or_else(|| CHAT_GONE.to_string())
    }

    fn serve(&self, stream: Stream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let Ok(envelope) = read_message::<Envelope>(&mut &stream) else {
            return;
        };
        if !tokens_equal(&envelope.token, &self.record.token) {
            send(&stream, Err("unauthorized".into()));
            return;
        }
        let request = match envelope.ask {
            Ask::Hello => {
                let reply = match self.closing.load(Ordering::SeqCst) {
                    true => Err(wire::ASK_AGAIN.into()),
                    false => Ok(Reply::Hello {
                        id: self.record.host_id.clone(),
                    }),
                };
                send(&stream, reply);
                return;
            }
            Ask::MakeWay => {
                self.make_way.store(true, Ordering::SeqCst);
                let leaving = self.close_if(|service| service.is_quiet());
                send(&stream, Ok(Reply::Leaving(leaving)));
                return;
            }
            Ask::Shutdown => {
                send(&stream, Ok(Reply::Done));
                self.close();
                return;
            }
            Ask::Chat(_) if envelope.version != wire::CHAT_SERVICE_VERSION => {
                send(
                    &stream,
                    Err("The chat service is from another version of Dragent.".into()),
                );
                return;
            }
            Ask::Chat(request) => request,
        };
        let request: ChatRequest = match serde_json::from_value(request) {
            Ok(request) => request,
            Err(error) => {
                send(
                    &stream,
                    Err(format!(
                        "The chat service doesn't know this request: {error}"
                    )),
                );
                return;
            }
        };
        self.requests.fetch_add(1, Ordering::SeqCst);
        let gate = self.gate.read().unwrap_or_else(|p| p.into_inner());
        if self.closing.load(Ordering::SeqCst) {
            send(&stream, Err(wire::ASK_AGAIN.into()));
            return;
        }
        if let ChatRequest::Subscribe { chat, after } = request {
            let _counted = Counted::new(&self.subscribers);
            drop(gate);
            if let Err(error) = self.stream(&stream, chat, after) {
                send(&stream, Err(error));
            }
            return;
        }
        let answer = self.answer(request);
        drop(gate);
        send(&stream, answer.map(Reply::Chat));
    }

    fn chats_dir(&self) -> PathBuf {
        self.org_dir.join(store::CHATS_DIR)
    }

    /// Remove a chat and what belongs to it: its side chats go with it.
    fn delete_chat(&self, id: Uuid) -> Result<(), String> {
        let gone = self.chats().remove(&id).ok_or(CHAT_GONE)?;
        let sides: Vec<Uuid> = self
            .chats()
            .values()
            .filter(|chat| chat.chat().more.side_of == Some(id))
            .map(|chat| chat.chat().id)
            .collect();
        for side in sides {
            let _ = self.delete_chat(side);
        }
        gone.delete()
    }

    /// A chat made from another one is served from here on.
    fn added(&self, chat: Arc<LiveChat>) -> ChatAnswer {
        let record = chat.chat();
        self.chats().insert(record.id, chat);
        ChatAnswer::Chat(record)
    }

    fn answer(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        match request {
            ChatRequest::Create(new) => {
                let chat = LiveChat::create(
                    &self.org_dir.join(store::CHATS_DIR),
                    new,
                    self.starter.clone(),
                )?;
                let record = chat.chat();
                self.chats().insert(record.id, chat);
                return Ok(ChatAnswer::Chat(record));
            }
            ChatRequest::List => {
                let mut chats: Vec<_> = self.all().iter().map(|chat| chat.chat()).collect();
                chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at_ms));
                return Ok(ChatAnswer::Chats { chats });
            }
            ChatRequest::Close { chat } => self.chat(chat)?.close(),
            ChatRequest::Delete { chat } => self.delete_chat(chat)?,
            ChatRequest::Read {
                chat,
                before,
                limit,
            } => {
                return self.chat(chat)?.read(before, limit.clamp(1, MAX_READ));
            }
            ChatRequest::Subscribe { .. } => {
                return Err("a subscription needs its own connection".into())
            }
            ChatRequest::Send {
                chat,
                id,
                text,
                files,
                steer,
                from,
            } => {
                let message = Waiting {
                    id,
                    text,
                    files,
                    from,
                };
                self.chat(chat)?.send(message, steer)?
            }
            ChatRequest::ShowPage { chat, title, html } => {
                self.chat(chat)?.show_page(&title, &html)?
            }
            ChatRequest::Page { chat, id } => {
                let html = self.chat(chat)?.page(id)?;
                return Ok(ChatAnswer::Page { html });
            }
            ChatRequest::EditWaiting { chat, id, text } => {
                self.chat(chat)?.edit_waiting(id, text)?
            }
            ChatRequest::MoveWaiting { chat, id, to } => self.chat(chat)?.move_waiting(id, to)?,
            ChatRequest::RemoveWaiting { chat, id } => self.chat(chat)?.remove_waiting(id)?,
            ChatRequest::ResumeWaiting { chat } => self.chat(chat)?.resume_waiting(),
            ChatRequest::Stop { chat } => self.chat(chat)?.stop(),
            ChatRequest::Continue { chat } => self.chat(chat)?.continue_turn()?,
            ChatRequest::Answer {
                chat,
                question,
                choice,
            } => self.chat(chat)?.answer(&question, &choice)?,
            ChatRequest::Reply {
                chat,
                question,
                answers,
            } => self.chat(chat)?.reply(&question, answers)?,
            ChatRequest::StopJob { chat, job } => self.chat(chat)?.stop_job(&job)?,
            ChatRequest::SignIn { chat, service } => {
                let url = self.chat(chat)?.sign_in(&service)?;
                return Ok(ChatAnswer::Link { url });
            }
            ChatRequest::SetModel { chat, model } => self.chat(chat)?.set_model(model),
            ChatRequest::SetEffort { chat, effort } => self.chat(chat)?.set_effort(effort),
            ChatRequest::SetAccess { chat, access } => self.chat(chat)?.set_access(access),
            ChatRequest::CloseSecrets { chat, closed } => self.chat(chat)?.close_secrets(closed),
            ChatRequest::Rename { chat, title } => self.chat(chat)?.rename(title),
            ChatRequest::NameAgain { chat } => self.chat(chat)?.name_again()?,
            ChatRequest::GoBack { chat, to } => self.chat(chat)?.go_back(to)?,
            ChatRequest::Branch { chat, turn } => {
                let branch = self.chat(chat)?.branch(&self.chats_dir(), turn)?;
                return Ok(self.added(branch));
            }
            ChatRequest::Undoable { chat, from } => {
                let files = self.chat(chat)?.undoable(from)?;
                return Ok(ChatAnswer::Undoable { files });
            }
            ChatRequest::Undo { chat, from } => self.chat(chat)?.undo(from)?,
            ChatRequest::Side { chat } => {
                let side = self.chat(chat)?.side(&self.chats_dir())?;
                return Ok(self.added(side));
            }
            ChatRequest::KeepSide { chat } => self.chat(chat)?.keep_side()?,
            ChatRequest::HandOver { chat, to } => self.chat(chat)?.hand_over(to)?,
            ChatRequest::SendOn { chat, to, id, text, files } => {
                let message = Waiting { id, text, files, from: None };
                self.chat(chat)?.send_on(to, message)?
            }
            ChatRequest::ToTerminal { chat, agent } => {
                return Ok(ChatAnswer::Terminal(self.chat(chat)?.to_terminal(agent)?));
            }
            ChatRequest::FromTerminal(from) => {
                let taken = |session: &str| {
                    let held = self.all().into_iter().map(|chat| chat.chat());
                    held.into_iter().find(|chat| chat.session.as_deref() == Some(session)).map(|chat| chat.title)
                };
                let chat = LiveChat::from_terminal(&self.chats_dir(), from, taken, self.starter.clone())?;
                return Ok(self.added(chat));
            }
            ChatRequest::Compact { chat } => self.chat(chat)?.compact()?,
            ChatRequest::NewSession { chat } => self.chat(chat)?.new_session()?,
            ChatRequest::SetFast { chat, fast } => self.chat(chat)?.set_fast(fast)?,
            ChatRequest::SetUltracode { chat, on } => self.chat(chat)?.set_ultracode(on)?,
            ChatRequest::Snooze { chat, until_ms } => self.chat(chat)?.snooze(until_ms)?,
            ChatRequest::GoOnAt { chat, at_ms } => self.chat(chat)?.go_on_at(at_ms)?,
            ChatRequest::MarkSeen { chat, seq } => self.chat(chat)?.mark_seen(seq)?,
            ChatRequest::SetDone { chat, done } => self.chat(chat)?.set_done(done)?,
            ChatRequest::SetGoal { chat, text } => self.chat(chat)?.set_goal(text)?,
            ChatRequest::PauseGoal { chat, paused } => self.chat(chat)?.pause_goal(paused)?,
            ChatRequest::EndGoal {
                chat,
                reached,
                note,
            } => self.chat(chat)?.end_goal(reached, note)?,
        }
        Ok(ChatAnswer::Done)
    }

    /// Send one subscriber everything after `after`, then news as it comes.
    /// Only this connection's thread ever waits for a slow one.
    fn stream(&self, stream: &Stream, id: Uuid, after: u64) -> Result<(), String> {
        let chat = self.chat(id)?;
        let _ = stream.set_write_timeout(Some(crate::fanout::STUCK_SUBSCRIBER_TIMEOUT));
        let (subscription, record, last) = chat.subscribe()?;
        let tell = |news: ChatNews| send(stream, Ok(Reply::News(news)));
        if !tell(ChatNews::Chat(record)) {
            return Ok(());
        }
        let mut seen = after;
        while seen < last {
            let entries = chat.read_after(seen, last)?;
            let Some(newest) = entries.last().map(|entry| entry.seq) else {
                break;
            };
            seen = newest;
            if !tell(ChatNews::Entries { chat: id, entries }) {
                return Ok(());
            }
        }
        // From here on every entry comes as news, and only once.
        while !self.closing.load(Ordering::SeqCst) {
            let mut waited = Duration::ZERO;
            let next = loop {
                let slice = wire::HANG_UP_LOOK.min(wire::KEEPALIVE - waited);
                match subscription.next(slice) {
                    Heard::Quiet if waited + slice < wire::KEEPALIVE => {
                        if stream.hung_up() {
                            { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} service stream: host hung up", std::process::id()); } }
                            return Ok(());
                        }
                        waited += slice;
                    }
                    heard => break heard,
                }
            };
            let heard = match next {
                Heard::News(news) => tell(news),
                Heard::Quiet => tell(ChatNews::Entries {
                    chat: id,
                    entries: Vec::new(),
                }),
                Heard::Lagged => {
                    tell(ChatNews::Lagged { chat: id });
                    false
                }
                Heard::Gone => return Err(CHAT_GONE.into()),
            };
            if !heard {
                { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} service stream: tell failed", std::process::id()); } }
                break;
            }
        }
        { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("dragent-diag.log")) { let _ = writeln!(f, "pid={} service stream: ended", std::process::id()); } }
        Ok(())
    }

    fn is_quiet(&self) -> bool {
        self.all().iter().all(|chat| chat.is_quiet())
    }

    fn close(&self) {
        let _record = self.record_file.lock().unwrap_or_else(|p| p.into_inner());
        self.closing.store(true, Ordering::SeqCst);
        // The next client starts a new service instead of finding this one.
        if wire::read_record(&self.org_dir)
            .is_some_and(|record| record.host_id == self.record.host_id)
        {
            let _ = std::fs::remove_file(wire::record_path(&self.org_dir));
        }
    }

    /// Something removed the record: clients can't find us without it.
    fn restore_record(&self) {
        let path = wire::record_path(&self.org_dir);
        let _record = self.record_file.lock().unwrap_or_else(|p| p.into_inner());
        if !self.closing.load(Ordering::SeqCst) && !path.exists() {
            let _ = store::write_json(&path, &self.record);
        }
    }

    /// Close if `free` still holds with no request in the middle of anything.
    fn close_if(&self, free: impl FnOnce(&Self) -> bool) -> bool {
        let Ok(_gate) = self.gate.try_write() else {
            return false;
        };
        let free = free(self);
        if free {
            self.close();
        }
        free
    }

    /// Close when there is nothing left to do, and keep the record that leads
    /// clients here in place.
    fn keep_house(&self) {
        let empty_exit = live::millis_from(EMPTY_EXIT_ENV, EMPTY_EXIT);
        let tick = life::tick()
            .min(empty_exit / 2)
            .max(Duration::from_millis(20));
        let mut idle = life::IdleClock::new(Instant::now(), tick);
        let mut seen = self.requests.load(Ordering::SeqCst);
        let mut homeless = 0;
        while !self.closing.load(Ordering::SeqCst) {
            std::thread::sleep(tick);
            if life::parent_gone() {
                return self.close();
            }
            // Its folder is gone for good: nothing can be saved or found.
            homeless = if self.org_dir.is_dir() {
                0
            } else {
                homeless + 1
            };
            if homeless > 5 {
                log::warn!("[chat] closing: the data folder is gone");
                return self.close();
            }
            if homeless == 0 {
                self.restore_record();
            }
            // One timer for every snoozed chat, checked on every round:
            // after the computer slept, the first round is right away.
            for chat in self.all() {
                chat.wake_if_due();
                chat.go_on_if_due();
            }
            if self.make_way.load(Ordering::SeqCst) && self.close_if(|service| service.is_quiet()) {
                return;
            }
            let requests = self.requests.load(Ordering::SeqCst);
            let in_use = requests != seen
                || self.subscribers.load(Ordering::SeqCst) > 0
                || self.all().iter().any(|chat| chat.is_live() || chat.is_snoozed());
            seen = requests;
            if idle.look(in_use, Instant::now()) >= empty_exit
                && self.close_if(|service| {
                    service.requests.load(Ordering::SeqCst) == seen
                        && service.subscribers.load(Ordering::SeqCst) == 0
                        && !service.all().iter().any(|chat| chat.is_live())
                })
            {
                return;
            }
        }
    }
}
