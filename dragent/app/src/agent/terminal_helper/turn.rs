//! One turn of the terminal's agent, from the person's words to its end.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dragent_agent::attachments::MessageAttachment;
use dragent_agent::pipeline::{AgentEventKind, PipelineEvent, StreamError};
use dragent_agent::runtime::{StreamLaunchRequest, StreamSender};
use dragent_host::chat::{
    Chat, ChatAnswer, ChatEvent, ChatNews, ChatRequest, ChatState, Entry, NewChat, Question, Successor, Waiting,
};
use dragent_host::client::ChatFollow;
use uuid::Uuid;

pub(crate) use super::reading::Reply;
use super::reading::{event, reply, Heard, Reader};
use super::{Helper, Stop, Told};
use crate::terminal::suggestion::looks::only_reads;
use crate::agent::pipeline::stream::{keepalive_event, send_task_id_event};
use crate::chat::tab::link::{host_of, Host};

/// The engine gives a silent turn up after two minutes; an agent running a
/// long command says nothing for longer than that.
const STILL_HERE: Duration = Duration::from_secs(20);

/// The turns running now, by task id.
static TURNS: Mutex<Option<HashMap<String, Arc<Turn>>>> = Mutex::new(None);

struct Turn {
    host: Arc<dyn Host>,
    follow: ChatFollow,
    stopped: AtomicBool,
    chat: Mutex<Option<Uuid>>,
    asked: Mutex<HashMap<String, Question>>,
    added: Mutex<Added>,
}

/// Messages sent while it worked that it hasn't taken up yet.
#[derive(Default)]
struct Added {
    ids: Vec<Uuid>,
    /// Nobody listens any more: what comes now is for another turn.
    closed: bool,
}

/// What the person writes while the agent works.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Note {
    pub id: Uuid,
    pub words: String,
    pub files: Vec<PathBuf>,
    /// Into what it does now, when the agent can; else it waits its turn.
    pub steer: bool,
}

/// Follows all that happens in a turn, and what the agent does by itself
/// after it.
pub(super) trait Watch: Send {
    fn began(&mut self, chat: &Chat, message: Uuid);
    fn heard(&mut self, entry: &Entry);
    /// How the chat stands: what waits in it, and why.
    fn stands(&mut self, chat: &Chat);
    /// These never reached the agent, and are the person's again.
    fn gave_back(&mut self, waiting: Vec<Waiting>);
    /// `Some`: that is the answer. `None`: the person is asked.
    fn asked(&mut self, question: &Question) -> Option<Reply>;
    /// Something it asked for was turned down, unseen by the person.
    fn turned_down(&mut self) {}
    /// Work goes on in the background: the turn's end isn't the end.
    fn stays(&self) -> bool;
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn running(task: &str) -> Option<Arc<Turn>> {
    held(&TURNS).as_ref()?.get(task).cloned()
}

impl Turn {
    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Asks in the background: this is called from the screen.
    fn stop(self: &Arc<Self>) {
        self.stopped.store(true, Ordering::SeqCst);
        let turn = self.clone();
        crate::bg::detach(move || {
            turn.follow.stop();
            turn.stop_agent();
        });
    }

    /// Takes a message in, unless nobody listens any more.
    fn expect(&self, id: Uuid) -> bool {
        let mut added = held(&self.added);
        if !added.closed {
            added.ids.push(id);
        }
        !added.closed
    }

    fn drop_added(&self, id: Uuid) -> bool {
        let mut added = held(&self.added);
        let before = added.ids.len();
        added.ids.retain(|known| *known != id);
        added.ids.len() != before
    }

    /// True once nothing is left to take up; nothing is taken in after that.
    fn is_through(&self) -> bool {
        let mut added = held(&self.added);
        added.closed = added.closed || added.ids.is_empty();
        added.closed
    }

    /// Takes what still waits in `chat` off it.
    fn take_waiting(&self, chat: Uuid) -> Vec<Waiting> {
        let Ok(ChatAnswer::Chats { chats }) = self.host.chat(ChatRequest::List) else {
            return Vec::new();
        };
        let waiting = chats.into_iter().find(|known| known.id == chat).map(|chat| chat.waiting).unwrap_or_default();
        waiting
            .into_iter()
            .filter(|waiting| {
                self.drop_added(waiting.id);
                self.host.chat(ChatRequest::RemoveWaiting { chat, id: waiting.id }).is_ok()
            })
            .collect()
    }

    fn stop_agent(&self) {
        let chat = *held(&self.chat);
        if let Some(chat) = chat {
            if let Err(error) = self.host.chat(ChatRequest::Stop { chat }) {
                log::warn!("[helper] couldn't stop chat {chat}: {error}");
            }
        }
    }
}

/// Stop turn `task`. False when it isn't one of these.
pub(crate) fn cancel(task: &str) -> bool {
    let Some(turn) = running(task) else {
        return false;
    };
    turn.stop();
    true
}

/// Hear no more of turn `task`; what the agent still does goes on.
pub(super) fn leave(task: &str) {
    if let Some(turn) = running(task) {
        turn.follow.stop();
    }
}

/// Give `note` to the agent `stop` holds, while it works. False when that is
/// over: the note is for another turn. Waits for the host: background threads
/// only.
pub(crate) fn tell(stop: &Stop, note: &Note) -> bool {
    loop {
        let turn = stop.task().and_then(|task| running(&task));
        let chat = turn.as_ref().and_then(|turn| *held(&turn.chat));
        if stop.is_set() {
            return false;
        }
        if let (Some(turn), Some(chat)) = (turn, chat) {
            if turn.expect(note.id) {
                return send(&turn, chat, note);
            }
        }
        if stop.is_over() {
            return false;
        }
        // It is only starting, or goes on in a second turn.
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn send(turn: &Turn, chat: Uuid, note: &Note) -> bool {
    let sent = turn.host.chat(ChatRequest::Send {
        chat,
        id: note.id,
        text: note.words.clone(),
        files: note.files.clone(),
        steer: note.steer,
        from: None,
    });
    if let Err(error) = &sent {
        log::warn!("[helper] couldn't send to chat {chat}: {error}");
        turn.drop_added(note.id);
        return false;
    }
    // Everyone stopped listening while it was on its way.
    let left = held(&turn.added).closed && turn.drop_added(note.id);
    !left || turn.host.chat(ChatRequest::RemoveWaiting { chat, id: note.id }).is_err()
}

/// Send message `id`, which waits, into what the agent does now.
pub(crate) fn tell_now(stop: &Stop, chat: Uuid, waiting: Waiting) -> bool {
    let Some(turn) = stop.task().and_then(|task| running(&task)) else {
        return true;
    };
    // Its new self is expected first, so that nobody stops listening.
    let note = Note { id: Uuid::new_v4(), words: waiting.text, files: waiting.files, steer: true };
    if !turn.expect(note.id) {
        return true;
    }
    if turn.host.chat(ChatRequest::RemoveWaiting { chat, id: waiting.id }).is_err() {
        // It was just taken up.
        turn.drop_added(note.id);
        return true;
    }
    turn.drop_added(waiting.id);
    send(&turn, chat, &note)
}

/// Change what waits. Waits for the host: background threads only.
pub(crate) fn rearrange(folder: &Path, request: ChatRequest) {
    if let Err(error) = host_of(folder).chat(request) {
        log::warn!("[helper] couldn't change what waits: {error}");
    }
}

/// Answer question `call` of turn `task`. Waits for the host: background
/// threads only.
pub(crate) fn choose(task: &str, call: &str, reply: Reply) {
    let Some(turn) = running(task) else {
        return;
    };
    let Some(question) = held(&turn.asked).remove(call) else {
        return;
    };
    let chat = *held(&turn.chat);
    if let Some(chat) = chat.filter(|_| !turn.is_stopped()) {
        give(&turn, chat, question.id, reply);
    }
}

fn give(turn: &Turn, chat: Uuid, question: String, reply: Reply) {
    let sent = match reply {
        Reply::Choice(choice) => turn.host.chat(ChatRequest::Answer { chat, question, choice }),
        Reply::Form(answers) => turn.host.chat(ChatRequest::Reply { chat, question, answers }),
        Reply::Instead { choice, words } => {
            // The words first: refused, the agent may end its turn.
            let id = Uuid::new_v4();
            turn.expect(id);
            let said = turn.host.chat(ChatRequest::Send {
                chat,
                id,
                text: words,
                files: Vec::new(),
                steer: true,
                from: None,
            });
            if said.is_err() {
                turn.drop_added(id);
            }
            match choice {
                Some(choice) => said.and(turn.host.chat(ChatRequest::Answer { chat, question, choice })),
                None => said,
            }
        }
    };
    if let Err(error) = sent {
        log::warn!("[helper] couldn't answer in chat {chat}: {error}");
    }
}

/// What the person chose on question card `call`. False when `task` isn't
/// one of these. Waits for the host: background threads only.
pub(crate) fn answer(task: &str, call: &str, output: &str, is_error: bool) -> bool {
    if !task.starts_with(TASK) {
        return false;
    }
    let Some(turn) = running(task) else {
        return true;
    };
    // Task lists are posted back too; nobody waits for those.
    let Some(question) = held(&turn.asked).remove(call) else {
        return true;
    };
    let Some(chat) = *held(&turn.chat) else {
        return true;
    };
    if is_error || turn.is_stopped() {
        return true;
    }
    let words = reply(&question, output);
    give(&turn, chat, question.id, words);
    true
}

const TASK: &str = "helper-";

/// Run one turn. Blocks its thread until the turn is over.
pub(crate) fn launch(helper: Helper, request: StreamLaunchRequest, tx: StreamSender) {
    let host = host_of(&helper.folder);
    launch_on(host, helper, request, tx);
}

pub(super) fn launch_on(host: Arc<dyn Host>, helper: Helper, request: StreamLaunchRequest, tx: StreamSender) {
    launch_watched(host, helper, request, tx, None);
}

pub(super) fn launch_watched(
    host: Arc<dyn Host>,
    helper: Helper,
    request: StreamLaunchRequest,
    tx: StreamSender,
    mut watch: Option<Box<dyn Watch>>,
) {
    let task = format!("{TASK}{}", Uuid::new_v4().simple());
    let turn = Arc::new(Turn {
        host,
        follow: ChatFollow::new(),
        stopped: AtomicBool::new(false),
        chat: Mutex::new(None),
        asked: Mutex::new(HashMap::new()),
        added: Mutex::default(),
    });
    held(&TURNS).get_or_insert_with(HashMap::new).insert(task.clone(), turn.clone());
    let (over, is_over) = std::sync::mpsc::channel::<()>();
    if send_task_id_event(&tx, &task).is_ok() {
        let (alive, watched) = (tx.clone(), turn.clone());
        crate::bg::detach(move || {
            while is_over.recv_timeout(STILL_HERE) == Err(RecvTimeoutError::Timeout) {
                // Nobody listens any more: the tab is gone.
                if alive.send(Ok(keepalive_event())).is_err() {
                    watched.stop();
                    return;
                }
            }
        });
        if let Err(why) = run(&turn, &helper, &request, &tx, &mut watch) {
            if !turn.is_stopped() {
                let _ = tx.send(Err(StreamError::Said(why)));
            }
        }
        held(&turn.added).closed = true;
        let chat = *held(&turn.chat);
        if let (Some(watch), Some(chat)) = (&mut watch, chat) {
            let waiting = turn.take_waiting(chat);
            if !waiting.is_empty() {
                watch.gave_back(waiting);
            }
        }
    }
    drop(over);
    if let Some(turns) = held(&TURNS).as_mut() {
        turns.remove(&task);
    }
}

fn run(
    turn: &Arc<Turn>,
    helper: &Helper,
    request: &StreamLaunchRequest,
    tx: &StreamSender,
    watch: &mut Option<Box<dyn Watch>>,
) -> Result<(), String> {
    let host = &turn.host;
    let told = Told::unpacked(&request.system);
    let (chat, is_new) = chat_of(host.as_ref(), helper)?;
    *held(&turn.chat) = Some(chat.id);
    let after = match host.chat(ChatRequest::Read { chat: chat.id, before: None, limit: 1 })? {
        ChatAnswer::Entries { entries, .. } => entries.last().map_or(0, |entry| entry.seq),
        _ => 0,
    };
    if turn.is_stopped() {
        return Ok(());
    }
    if let Some(watch) = watch.as_mut().filter(|_| !chat.waiting.is_empty()) {
        // From before the app was closed: not to be done unseen.
        watch.gave_back(turn.take_waiting(chat.id));
    }
    let attachments = request.history.last().map(|message| message.attachments.as_slice()).unwrap_or_default();
    let id = Uuid::new_v4();
    if let Some(watch) = watch {
        watch.began(&chat, id);
        watch.stands(&chat);
    }
    host.chat(ChatRequest::Send {
        chat: chat.id,
        id,
        text: words(helper, request, &told, &chat.folder, is_new),
        files: files(attachments)?,
        steer: false,
        from: None,
    })?;
    if turn.is_stopped() {
        // Stopped while it was on its way.
        turn.stop_agent();
    }
    // On a card this would read as the answer; Settings says it too.
    if is_new && chat.more.cannot_close && !helper.alone {
        let _ = tx.send(Ok(could_not_close(helper)));
    }
    if told.hidden > 0 {
        for event in hid(helper, id, told.hidden) {
            let _ = tx.send(Ok(event));
        }
    }

    let mut reader = Reader::new(id, helper.name());
    let mut outcome = Ok(());
    let mut ended = false;
    // The turn it reads is over, and it stays for more.
    let mut over = false;
    let mut resumed = false;
    // Those seen waiting.
    let mut waited: Vec<Uuid> = Vec::new();
    let mut heard_news = |news: ChatNews| {
        if ended || turn.is_stopped() {
            return;
        }
        match news {
            ChatNews::Entries { entries, .. } => {
                let mut all = Vec::new();
                for entry in &entries {
                    match &entry.event {
                        ChatEvent::You { id, .. } if turn.drop_added(*id) => reader.go_on(entry.turn),
                        // The agent began this one itself.
                        ChatEvent::TurnStarted if over && !reader.holds(entry) => reader.go_on(entry.turn),
                        _ => {}
                    }
                    if reader.holds(entry) {
                        // News of its work left running comes after the end.
                        match entry.event {
                            ChatEvent::TurnEnded { .. } => over = true,
                            ChatEvent::TurnStarted | ChatEvent::You { .. } => over = false,
                            _ => {}
                        }
                        if let Some(watch) = watch.as_mut() {
                            watch.heard(entry);
                        }
                    }
                    all.extend(reader.read(entry));
                }
                for heard in all {
                    let sent = match heard {
                        Heard::Event(event) => tx.send(Ok(event)).is_ok(),
                        Heard::Asked(question, _) | Heard::CannotAsk(question) if helper.alone => {
                            // Files with secrets are closed to it, or it
                            // may not read any in a shell.
                            match look(&question, &helper.folder, !chat.more.cannot_close) {
                                Some(choice) => {
                                    let (turn, chat) = (turn.clone(), chat.id);
                                    crate::bg::detach(move || give(&turn, chat, question.id, Reply::Choice(choice)));
                                }
                                None => {
                                    if let Some(watch) = watch.as_mut() {
                                        watch.turned_down();
                                    }
                                    pass_over(turn.clone(), chat.id, question);
                                }
                            }
                            true
                        }
                        // The card has room for every question.
                        Heard::CannotAsk(question) if watch.is_some() && can_be_filled(&question) => {
                            held(&turn.asked).insert(question.id.clone(), question.clone());
                            if let Some(watch) = watch.as_mut() {
                                drop(watch.asked(&question));
                            }
                            continue;
                        }
                        Heard::Asked(question, card) => {
                            if let Some(watch) = watch.as_mut() {
                                // Kept first: the person may be quick.
                                held(&turn.asked).insert(question.id.clone(), question.clone());
                                if let Some(reply) = watch.asked(&question) {
                                    let (turn, chat) = (turn.clone(), chat.id);
                                    held(&turn.asked).remove(&question.id);
                                    crate::bg::detach(move || give(&turn, chat, question.id, reply));
                                }
                                continue;
                            }
                            held(&turn.asked).insert(question.id.clone(), question);
                            tx.send(Ok(card)).is_ok()
                        }
                        Heard::CannotAsk(question) => {
                            pass_over(turn.clone(), chat.id, question);
                            tx.send(Ok(could_not_ask(helper))).is_ok()
                        }
                        // It takes up what was added, or tells how work it
                        // left running came out.
                        Heard::Ended(Ok(()))
                            if watch.as_ref().is_some_and(|watch| watch.stays()) || !turn.is_through() => true,
                        Heard::Ended(end) => {
                            ended = true;
                            let sent = end.map_or_else(|why| tx.send(Err(why)).is_ok(), |()| true);
                            turn.follow.stop();
                            sent
                        }
                    };
                    if !sent {
                        turn.stop();
                        return;
                    }
                }
            }
            ChatNews::Chat(now) => {
                if let Some(watch) = watch.as_mut() {
                    watch.stands(&now);
                }
                let waits = |id: &Uuid| now.waiting.iter().any(|waiting| waiting.id == *id);
                // Taken up they were told of before: these the person removed.
                waited.retain(|id| waits(id) || !turn.drop_added(*id));
                waited.extend(now.waiting.iter().map(|waiting| waiting.id));
                if over && !watch.as_ref().is_some_and(|watch| watch.stays()) && turn.is_through() {
                    ended = true;
                    turn.follow.stop();
                    return;
                }
                let waits = !reader.began() && now.waiting.iter().any(|waiting| waiting.id == id);
                let Some(why) = now.paused.clone().filter(|_| waits) else {
                    return;
                };
                let shut_out = matches!(now.state, ChatState::NeedsSignIn | ChatState::NotInstalled);
                if shut_out || resumed {
                    outcome = Err(why);
                    ended = true;
                    turn.follow.stop();
                } else {
                    // Held since the last turn was stopped or failed.
                    resumed = true;
                    let (host, chat) = (host.clone(), chat.id);
                    crate::bg::detach(move || {
                        let _ = host.chat(ChatRequest::ResumeWaiting { chat });
                    });
                }
            }
            ChatNews::Lagged { .. } => {}
        }
    };
    let followed = host.follow(chat.id, after, &turn.follow, &mut heard_news);
    if turn.is_stopped() {
        let _ = host.chat(ChatRequest::RemoveWaiting { chat: chat.id, id });
        return Ok(());
    }
    if outcome.is_err() {
        let _ = host.chat(ChatRequest::RemoveWaiting { chat: chat.id, id });
        if let Some(watch) = watch {
            watch.gave_back(turn.take_waiting(chat.id));
        }
        if is_new {
            let _ = host.chat(ChatRequest::Delete { chat: chat.id });
        }
        return outcome;
    }
    followed
}

/// The chat of the helper's tab as it is to be now, and whether it is new.
fn chat_of(host: &dyn Host, helper: &Helper) -> Result<(Chat, bool), String> {
    let chats = match host.chat(ChatRequest::List)? {
        ChatAnswer::Chats { chats } => chats,
        _ => Vec::new(),
    };
    // One for each project the terminal went to, and for each new matter;
    // the earlier ones are kept for what they changed.
    let folder = project_of(&helper.folder);
    let own = chats.into_iter().filter(|chat| chat.more.in_terminal == Some(helper.pane) && same(&chat.folder, &folder));
    let Some(chat) = own.max_by_key(|chat| chat.created_at_ms).filter(|_| !helper.anew) else {
        let made = host.chat(ChatRequest::Create(NewChat {
            workspace: None,
            account: host.account(&helper.agent, &folder)?,
            folder,
            agent: helper.agent.clone(),
            model: helper.model.clone(),
            effort: helper.effort.clone(),
            access: helper.access,
            fast: false,
            ultracode: false,
            in_terminal: Some(helper.pane),
            secrets_closed: helper.secrets_closed,
        }))?;
        return match made {
            ChatAnswer::Chat(chat) => Ok((chat, true)),
            _ => Err("The chat couldn't be started.".to_string()),
        };
    };
    let id = chat.id;
    if chat.agent != helper.agent {
        host.chat(ChatRequest::HandOver {
            chat: id,
            to: Successor {
                agent: helper.agent.clone(),
                account: host.account(&helper.agent, &chat.folder)?,
                model: helper.model.clone(),
                effort: helper.effort.clone(),
            },
        })?;
    } else {
        if let Some(model) = helper.model.clone().filter(|model| chat.model.as_ref() != Some(model)) {
            host.chat(ChatRequest::SetModel { chat: id, model })?;
        }
        if let Some(effort) = helper.effort.clone().filter(|effort| chat.effort.as_ref() != Some(effort)) {
            host.chat(ChatRequest::SetEffort { chat: id, effort })?;
        }
    }
    if chat.access != helper.access {
        host.chat(ChatRequest::SetAccess { chat: id, access: helper.access })?;
    }
    if chat.more.secrets_closed != helper.secrets_closed {
        host.chat(ChatRequest::CloseSecrets { chat: id, closed: helper.secrets_closed })?;
    }
    Ok((chat, false))
}

/// `/tmp` and `/private/tmp` are the same folder.
fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The top of the project `folder` is in: what is wrong is often elsewhere.
pub(super) fn project_of(folder: &Path) -> PathBuf {
    let home = dirs::home_dir();
    folder
        .ancestors()
        .take_while(|above| Some(*above) != home.as_deref())
        .find(|above| above.join(".git").exists())
        .unwrap_or(folder)
        .to_path_buf()
}

/// The message: the person's words, then what the terminal shows.
fn words(helper: &Helper, request: &StreamLaunchRequest, told: &Told, chat_folder: &Path, first: bool) -> String {
    const CLOSED: &str = "\n\n(Files that hold secrets, such as .env files, SSH keys and cloud logins, are closed to \
        you and to whatever you run. Leave them closed: don't look for a way around it. When a command needs one, \
        name the command and I'll run it myself.)";
    let mut words = if request.resume.is_some() {
        "Go on where you were cut off.".to_string()
    } else {
        request.query.clone()
    };
    if !told.text.is_empty() {
        words += "\n\nWhat the terminal shows:\n\n";
        words += told.text.trim_end();
    } else if helper.folder != chat_folder {
        words += &format!("\n\n(The terminal is in {}.)", helper.folder.display());
    }
    // Also what was quoted from the terminal.
    if told.hidden > 0 || request.query.contains("[hidden ") {
        words += "\n\n(\"[hidden …]\" stands for a password or key that was taken out. Don't ask for it or look for it.)";
    }
    if helper.secrets_closed && (first || !told.text.is_empty()) {
        words += CLOSED;
    }
    words
}

/// What came with the message, as files the agent can open.
fn files(attachments: &[MessageAttachment]) -> Result<Vec<PathBuf>, String> {
    use base64::Engine;
    attachments
        .iter()
        .map(|image| {
            if let Some(path) = image.source_path.clone().filter(|path| path.is_file() || image.data_b64.is_empty()) {
                return match path.exists() {
                    true => Ok(path),
                    false => Err(crate::i18n::translate_fmt(
                        "terminal.suggest.file-gone",
                        "{file} isn't there any more. Take it out and send again.",
                        &[("file", &image.name)],
                    )),
                };
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&image.data_b64)
                .map_err(|_| format!("{} couldn't be read.", image.name))?;
            let folder = std::env::temp_dir().join("dragent-terminal-images");
            let end = image.media_type.strip_prefix("image/").unwrap_or("png");
            let path = folder.join(format!("{}.{end}", Uuid::new_v4()));
            std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::write(&path, bytes))
                .map_err(|error| format!("{} couldn't be saved: {error}", image.name))?;
            Ok(path)
        })
        .collect()
}

/// Says in the turn how many secrets stayed here.
fn hid(helper: &Helper, id: Uuid, count: usize) -> [PipelineEvent; 2] {
    let step = Some(format!("{id}-hidden"));
    let what = match count {
        1 => crate::i18n::translate_fmt(
            "agent.helper.hid-one",
            "Hid 1 secret from {agent}",
            &[("agent", helper.name())],
        ),
        _ => crate::i18n::translate_fmt(
            "agent.helper.hid-many",
            "Hid {count} secrets from {agent}",
            &[("count", &count.to_string()), ("agent", helper.name())],
        ),
    };
    [
        PipelineEvent {
            tool_id: step.clone(),
            tool_name: Some(what),
            args_summary: Some(String::new()),
            tool_args: Some("{}".to_string()),
            server_executed: Some(true),
            ..event(AgentEventKind::ToolCall)
        },
        PipelineEvent {
            tool_id: step,
            result_summary: Some(String::new()),
            tool_is_error: Some(false),
            ..event(AgentEventKind::ToolEnd)
        },
    ]
}

fn could_not_close(helper: &Helper) -> PipelineEvent {
    let text = crate::i18n::translate_fmt(
        "agent.helper.cannot-close",
        "This computer can't close files with secrets to {agent}, so it was only asked to leave them alone.",
        &[("agent", helper.name())],
    );
    PipelineEvent { text: Some(format!("_{text}_\n\n")), ..event(AgentEventKind::TextDelta) }
}

fn could_not_ask(helper: &Helper) -> PipelineEvent {
    let text = crate::i18n::translate_fmt(
        "agent.helper.cannot-ask",
        "{agent} asked for something that can't be given in the terminal, so it was passed over.",
        &[("agent", helper.name())],
    );
    PipelineEvent { text: Some(format!("\n\n_{text}_\n\n")), ..event(AgentEventKind::TextDelta) }
}

/// Questions alone: no page to sign in on, no password to be typed in sight.
fn can_be_filled(question: &Question) -> bool {
    let form = question.form.as_ref();
    form.is_some_and(|form| form.url.is_none() && !form.fields.is_empty() && form.fields.iter().all(|field| !field.secret))
}

/// The choice that lets `question` go on, when it is a command that only
/// looks.
fn look(question: &Question, folder: &Path, contents: bool) -> Option<String> {
    let command = super::work::command_of(question.tool.as_ref()?)?;
    let choice = question.choices.iter().find(|choice| choice.kind == "allow_once")?;
    only_reads(&command, contents, &project_of(folder)).then(|| choice.id.clone())
}

fn pass_over(turn: Arc<Turn>, chat: Uuid, question: Question) {
    crate::bg::detach(move || {
        let no = question.choices.iter().find(|choice| choice.kind.starts_with("reject"));
        let sent = turn.host.chat(match no {
            Some(no) if question.form.is_none() => {
                ChatRequest::Answer { chat, question: question.id.clone(), choice: no.id.clone() }
            }
            _ => ChatRequest::Reply { chat, question: question.id.clone(), answers: None },
        });
        if let Err(error) = sent {
            log::warn!("[helper] couldn't pass over a question in chat {chat}: {error}");
        }
    });
}

/// The conversation of tab `pane` was cleared: the next turn starts anew.
pub(crate) fn forget(pane: Uuid, folder: PathBuf) {
    if cfg!(test) {
        return;
    }
    crate::bg::detach(move || forget_on(host_of(&folder).as_ref(), pane));
}

pub(super) fn forget_on(host: &dyn Host, pane: Uuid) {
    let Ok(ChatAnswer::Chats { chats }) = host.chat(ChatRequest::List) else {
        return;
    };
    for chat in chats.iter().filter(|chat| chat.more.in_terminal == Some(pane)) {
        if let Err(error) = host.chat(ChatRequest::Delete { chat: chat.id }) {
            log::warn!("[helper] couldn't delete chat {}: {error}", chat.id);
        }
    }
}
