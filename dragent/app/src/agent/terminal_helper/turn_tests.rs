//! Turns of the terminal's agent, against a host that only pretends.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use dragent_agent::pipeline::{AgentEventKind, PipelineEvent, StreamError};
use dragent_agent::runtime::StreamLaunchRequest;
use dragent_host::chat::{
    Access, Chat, ChatAnswer, ChatEvent, ChatNews, ChatRequest, ChatState, Choice, Entry, More, NewChat,
    Question, TurnEnd, UndoFile, Waiting,
};
use dragent_host::client::ChatFollow;
use uuid::Uuid;

use super::turn::{answer, cancel, forget_on, launch_on};
use super::{Helper, Told};
use crate::chat::tab::link::Host;

/// What the pretend agent does once it has a message.
pub(super) type Agent = fn(&Fake, Uuid);

pub(super) struct Fake {
    agent: Agent,
    pub(super) chats: Mutex<Vec<Chat>>,
    asked: Mutex<Vec<ChatRequest>>,
    log: Mutex<Vec<Entry>>,
    news: Mutex<VecDeque<ChatNews>>,
    told: Condvar,
    /// What comes while it works waits, as the host lets it.
    pub(super) holds: std::sync::atomic::AtomicBool,
}

impl Fake {
    pub(super) fn new(agent: Agent) -> Arc<Self> {
        Arc::new(Self {
            agent,
            chats: Mutex::default(),
            asked: Mutex::default(),
            log: Mutex::default(),
            news: Mutex::default(),
            told: Condvar::new(),
            holds: Default::default(),
        })
    }

    pub(super) fn say(&self, event: ChatEvent) {
        self.say_in(self.sends() as u64, event);
    }

    pub(super) fn say_in(&self, turn: u64, event: ChatEvent) {
        let mut log = self.log.lock().unwrap();
        let entry = Entry { seq: log.len() as u64 + 1, turn, at_ms: 0, event };
        log.push(entry.clone());
        self.tell(ChatNews::Entries { chat: Uuid::nil(), entries: vec![entry] });
    }

    fn tell(&self, news: ChatNews) {
        self.news.lock().unwrap().push_back(news);
        self.told.notify_all();
    }

    pub(super) fn asked(&self) -> Vec<ChatRequest> {
        self.asked.lock().unwrap().clone()
    }

    /// It gets to the first message that waits.
    pub(super) fn take_up(&self) {
        let (next, chat) = {
            let mut chats = self.chats.lock().unwrap();
            let chat = chats.last_mut().unwrap();
            (chat.waiting.remove(0), chat.clone())
        };
        let Waiting { id, text, files, .. } = next;
        self.say(ChatEvent::You { id, text, files, steered: false, from: None });
        self.tell(ChatNews::Chat(chat));
        (self.agent)(self, id);
    }

    pub(super) fn count(&self, what: impl Fn(&ChatRequest) -> bool) -> usize {
        self.asked().iter().filter(|request| what(request)).count()
    }

    pub(super) fn sends(&self) -> usize {
        self.count(|request| matches!(request, ChatRequest::Send { .. }))
    }

    pub(super) fn sent(&self) -> String {
        let last = self.asked().into_iter().rev().find_map(|request| match request {
            ChatRequest::Send { text, .. } => Some(text),
            _ => None,
        });
        last.expect("nothing was sent")
    }
}

impl Host for Fake {
    fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        self.asked.lock().unwrap().push(request.clone());
        let mut chats = self.chats.lock().unwrap();
        Ok(match request {
            ChatRequest::Create(new) => {
                let chat = made(new);
                chats.push(chat.clone());
                ChatAnswer::Chat(chat)
            }
            ChatRequest::Undoable { .. } => {
                let files = ["a.py", "b.py"].map(|path| UndoFile { path: path.into(), changed_since: path == "b.py" });
                ChatAnswer::Undoable { files: files.into() }
            }
            ChatRequest::List => ChatAnswer::Chats { chats: chats.clone() },
            ChatRequest::Delete { chat } => {
                chats.retain(|known| known.id != chat);
                ChatAnswer::Done
            }
            ChatRequest::Read { .. } => ChatAnswer::Entries {
                entries: self.log.lock().unwrap().last().cloned().into_iter().collect(),
                more: false,
            },
            ChatRequest::Send { id, text, files, steer, .. }
                if self.holds.load(std::sync::atomic::Ordering::SeqCst) && (!steer || !files.is_empty()) =>
            {
                let chat = chats.last_mut().unwrap();
                chat.waiting.push(Waiting { id, text, files, from: None });
                self.tell(ChatNews::Chat(chat.clone()));
                ChatAnswer::Done
            }
            ChatRequest::RemoveWaiting { id, .. } => {
                let chat = chats.last_mut().unwrap();
                chat.waiting.retain(|waiting| waiting.id != id);
                self.tell(ChatNews::Chat(chat.clone()));
                ChatAnswer::Done
            }
            ChatRequest::Send { id, text, files, .. } => {
                drop(chats);
                self.say(ChatEvent::You { id, text, files, steered: false, from: None });
                (self.agent)(self, id);
                ChatAnswer::Done
            }
            _ => ChatAnswer::Done,
        })
    }

    fn follow(
        &self,
        _: Uuid,
        after: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        while !follow.is_stopped() {
            let news = self.news.lock().unwrap();
            let (mut news, _) =
                self.told.wait_timeout_while(news, Duration::from_millis(10), |news| news.is_empty()).unwrap();
            let next = news.pop_front();
            drop(news);
            match next {
                Some(ChatNews::Entries { entries, .. }) if entries[0].seq <= after => {}
                Some(next) => on_news(next),
                None => {}
            }
        }
        Ok(())
    }

    fn installed(&self, _: &str) -> bool {
        true
    }

    fn account(&self, agent: &str, _: &Path) -> Result<String, String> {
        Ok(format!("{agent}-account"))
    }
}

fn made(new: NewChat) -> Chat {
    Chat {
        id: Uuid::new_v4(),
        workspace: None,
        folder: new.folder,
        agent: new.agent,
        account: new.account,
        session: None,
        title: String::new(),
        model: new.model,
        effort: new.effort,
        access: new.access,
        created_at_ms: 0,
        updated_at_ms: 0,
        state: ChatState::Idle,
        waiting: Vec::new(),
        paused: None,
        sign_ins: Vec::new(),
        more: More { in_terminal: new.in_terminal, secrets_closed: new.secrets_closed, ..Default::default() },
    }
}

pub(super) fn helper(agent: &str) -> Helper {
    Helper {
        pane: Uuid::from_u128(5),
        folder: "/nowhere/project".into(),
        agent: agent.to_string(),
        model: None,
        effort: None,
        access: Access::Full,
        secrets_closed: false,
        alone: false,
        anew: false,
    }
}

fn request(query: &str, told: Told) -> StreamLaunchRequest {
    StreamLaunchRequest {
        model_name: String::new(),
        system: told.packed(),
        query: query.to_string(),
        history: Vec::new(),
        mode: String::new(),
        allowed_tools: None,
        run_id: None,
        mcp_loaded_tools: Vec::new(),
        resume: None,
    }
}

type Stream = Receiver<Result<PipelineEvent, StreamError>>;

/// Start a turn; its task id comes first.
fn start(host: &Arc<Fake>, helper: Helper, query: &str, told: Told) -> (String, Stream) {
    let (tx, rx) = std::sync::mpsc::channel();
    let (host, request) = (host.clone(), request(query, told));
    std::thread::spawn(move || launch_on(host, helper, request, tx));
    let first = next(&rx).expect("no task id").expect("no task id");
    let task = first.error.as_deref().and_then(|mark| mark.strip_prefix("__task_id__")).expect("no task id");
    (task.to_string(), rx)
}

/// `None`: the turn is over.
fn next(rx: &Stream) -> Option<Result<PipelineEvent, StreamError>> {
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(event) => Some(event),
        Err(RecvTimeoutError::Disconnected) => None,
        Err(RecvTimeoutError::Timeout) => panic!("the turn went silent"),
    }
}

/// A whole turn: what it said, and why it failed.
fn whole(host: &Arc<Fake>, helper: Helper, query: &str, told: Told) -> (Vec<PipelineEvent>, Option<String>) {
    rest(&start(host, helper, query, told).1)
}

fn rest(rx: &Stream) -> (Vec<PipelineEvent>, Option<String>) {
    let mut said = Vec::new();
    let mut failed = None;
    while let Some(event) = next(rx) {
        match event {
            Ok(event) => said.push(event),
            Err(error) => failed = Some(error.to_string()),
        }
    }
    (said, failed)
}

fn text(events: &[PipelineEvent]) -> String {
    let words = events.iter().filter(|event| matches!(event.kind, AgentEventKind::TextDelta));
    words.filter_map(|event| event.text.as_deref()).collect()
}

pub(super) fn until(what: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < end, "it never happened");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn replies(host: &Fake, _: Uuid) {
    host.say(ChatEvent::TurnStarted);
    host.say(ChatEvent::Text { reply: "1".into(), text: "The port was taken.".into() });
    host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
}

fn quiet(host: &Fake, _: Uuid) {
    host.say(ChatEvent::TurnStarted);
}

#[test]
fn a_tab_has_one_chat_and_a_follow_up_goes_on_in_it() {
    let host = Fake::new(replies);
    let (said, failed) = whole(&host, helper("claude"), "Fix it", Told::default());
    assert_eq!((text(&said).as_str(), failed), ("The port was taken.", None));
    assert!(said.iter().any(|event| matches!(event.kind, AgentEventKind::Done)));

    let (said, _) = whole(&host, helper("claude"), "And the other one", Told::default());
    assert_eq!(text(&said), "The port was taken.", "only its own turn");
    assert_eq!(host.sent(), "And the other one");
    assert_eq!(host.count(|request| matches!(request, ChatRequest::Create(_))), 1);
    assert_eq!(host.chats.lock().unwrap()[0].more.in_terminal, Some(Uuid::from_u128(5)));

    // Another tab has its own.
    let other = Helper { pane: Uuid::from_u128(6), ..helper("claude") };
    whole(&host, other, "Fix it", Told::default());
    assert_eq!(host.chats.lock().unwrap().len(), 2);
    forget_on(host.as_ref(), Uuid::from_u128(5));
    assert_eq!(host.chats.lock().unwrap()[0].more.in_terminal, Some(Uuid::from_u128(6)));
}

#[test]
fn files_with_secrets_are_closed_as_settings_say() {
    let host = Fake::new(replies);
    let closed = || Helper { secrets_closed: true, ..helper("claude") };
    whole(&host, closed(), "Fix it", Told::default());
    whole(&host, closed(), "And now?", Told::default());
    whole(&host, helper("claude"), "Open again", Told::default());
    let made = |request: &ChatRequest| matches!(request, ChatRequest::Create(new) if new.secrets_closed);
    assert_eq!(host.count(made), 1);
    assert_eq!(host.count(|request| matches!(request, ChatRequest::CloseSecrets { closed: true, .. })), 0);
    assert_eq!(host.count(|request| matches!(request, ChatRequest::CloseSecrets { closed: false, .. })), 1);
    let told = |request: &ChatRequest| matches!(request, ChatRequest::Send { text, .. } if text.contains("are closed to"));
    assert_eq!(host.count(told), 1, "once is enough");
}

#[test]
fn another_agent_or_model_goes_on_in_the_same_chat() {
    let host = Fake::new(replies);
    whole(&host, helper("claude"), "Fix it", Told::default());
    let other = Helper { model: Some("small".into()), access: Access::Plan, ..helper("claude") };
    whole(&host, other, "Go on", Told::default());
    assert_eq!(host.count(|request| matches!(request, ChatRequest::SetModel { model, .. } if model == "small")), 1);
    assert_eq!(host.count(|request| matches!(request, ChatRequest::SetAccess { access: Access::Plan, .. })), 1);
    whole(&host, helper("codex"), "Go on", Told::default());
    let over = |request: &ChatRequest| {
        matches!(request, ChatRequest::HandOver { to, .. } if to.agent == "codex" && to.account == "codex-account")
    };
    assert_eq!(host.count(over), 1);
}

#[test]
fn what_the_terminal_shows_goes_along_and_says_what_was_hidden() {
    let host = Fake::new(replies);
    let told = Told { text: "Command: deploy\nTOKEN=[hidden token]\n".into(), hidden: 1 };
    let (said, _) = whole(&host, helper("claude"), "Fix it", told);
    let sent = host.sent();
    assert!(sent.starts_with("Fix it\n\nWhat the terminal shows:\n\nCommand: deploy"), "{sent}");
    assert!(sent.contains("Don't ask for it"), "{sent}");
    let step = said.iter().find_map(|event| event.tool_name.clone());
    assert_eq!(step.as_deref(), Some("Hid 1 secret from Claude Code"));
}

pub(super) fn asks(host: &Fake, _: Uuid) {
    let choice = |id: &str, kind: &str| Choice { id: id.into(), name: id.into(), kind: kind.into() };
    host.say(ChatEvent::TurnStarted);
    host.say(ChatEvent::Asked(Question {
        id: "q1".into(),
        tool: None,
        choices: vec![choice("Allow", "allow_once"), choice("Deny", "reject_once")],
        form: None,
    }));
}

#[test]
fn the_agents_question_is_answered_from_the_terminal() {
    let host = Fake::new(asks);
    let (task, rx) = start(&host, helper("claude"), "Fix it", Told::default());
    let card = loop {
        let event = next(&rx).unwrap().unwrap();
        if event.tool_name.as_deref() == Some("ask_user") {
            break event;
        }
    };
    assert_eq!(card.tool_id.as_deref(), Some("q1"));
    let args: serde_json::Value = serde_json::from_str(card.tool_args.as_deref().unwrap()).unwrap();
    assert!(args.to_string().contains("Allow"), "{args}");
    let allow = r#"{"answers":[{"selected":["Allow"]}]}"#;
    assert!(!answer("another-task", "q1", allow, false));
    assert!(answer(&task, "q1", allow, false));
    let answered = |request: &ChatRequest| matches!(request, ChatRequest::Answer { choice, .. } if choice == "Allow");
    assert_eq!(host.count(answered), 1, "{:?}", host.asked());
    host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert_eq!(rest(&rx).1, None);
}

#[test]
fn stopping_stops_the_agent() {
    let host = Fake::new(quiet);
    let (task, rx) = start(&host, helper("claude"), "Fix it", Told::default());
    until(|| host.sends() == 1);
    assert!(!cancel("another-task"));
    assert!(cancel(&task));
    assert_eq!(rest(&rx).1, None, "being stopped is no failure");
    until(|| host.count(|request| matches!(request, ChatRequest::Stop { .. })) > 0);
    assert!(!cancel(&task), "it is over");
}

/// The message stays waiting, for `why`.
fn holds(host: &Fake, id: Uuid, state: ChatState, why: &str) {
    host.news.lock().unwrap().clear();
    let mut chat = host.chats.lock().unwrap()[0].clone();
    chat.waiting = vec![Waiting { id, text: String::new(), files: Vec::new(), from: None }];
    (chat.state, chat.paused) = (state, Some(why.to_string()));
    host.tell(ChatNews::Chat(chat));
}

#[test]
fn an_agent_that_is_signed_out_says_so_and_leaves_no_chat() {
    let host = Fake::new(|host, id| holds(host, id, ChatState::NeedsSignIn, "Sign in to Claude Code first."));
    let (_, failed) = whole(&host, helper("claude"), "Fix it", Told::default());
    assert_eq!(failed.as_deref(), Some("Sign in to Claude Code first."));
    assert!(host.chats.lock().unwrap().is_empty());
}

#[test]
fn a_message_held_since_the_last_stop_is_sent_on() {
    let host = Fake::new(|host, id| holds(host, id, ChatState::Idle, "You stopped the agent."));
    let (_, rx) = start(&host, helper("claude"), "Fix it", Told::default());
    until(|| host.count(|request| matches!(request, ChatRequest::ResumeWaiting { .. })) == 1);
    // Taken now.
    let id = host.asked().into_iter().find_map(|request| match request {
        ChatRequest::Send { id, .. } => Some(id),
        _ => None,
    });
    host.say(ChatEvent::You { id: id.unwrap(), text: String::new(), files: Vec::new(), steered: false, from: None });
    replies(&host, Uuid::nil());
    let (said, failed) = rest(&rx);
    assert_eq!((text(&said).as_str(), failed), ("The port was taken.", None));
}

#[test]
fn a_failed_turn_says_why() {
    let host = Fake::new(|host, _| {
        host.say(ChatEvent::TurnEnded { end: TurnEnd::Failed { reason: "The model is overloaded.".into() } });
    });
    let (_, failed) = whole(&host, helper("claude"), "Fix it", Told::default());
    assert_eq!(failed.as_deref(), Some("The model is overloaded."));
}

/// A host that can't put files back.
struct Keeps(Arc<Fake>);

impl Host for Keeps {
    fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        match request {
            ChatRequest::Undo { .. } => Err("The files are in use.".into()),
            other => self.0.chat(other),
        }
    }

    fn follow(&self, chat: Uuid, after: u64, follow: &ChatFollow, on_news: &mut dyn FnMut(ChatNews)) -> Result<(), String> {
        self.0.follow(chat, after, follow, on_news)
    }

    fn account(&self, agent: &str, folder: &Path) -> Result<String, String> {
        self.0.account(agent, folder)
    }

    fn installed(&self, agent: &str) -> bool {
        self.0.installed(agent)
    }
}

#[test]
fn files_are_put_back_before_the_conversation_goes_back_or_neither_is() {
    use super::back::go_back_on;
    let (chat, to) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let host = Fake::new(|_, _| {});
    go_back_on(&*host, chat, to, true).unwrap();
    assert!(matches!(&host.asked()[..], [ChatRequest::Undo { .. }, ChatRequest::GoBack { to: back, .. }] if *back == to));
    let host = Fake::new(|_, _| {});
    assert_eq!(go_back_on(&Keeps(host.clone()), chat, to, true).unwrap_err(), "The files are in use.");
    assert!(host.asked().is_empty());
}
