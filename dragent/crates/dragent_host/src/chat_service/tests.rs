//! Chats from the app's side, through a real host and a real chat service.
//! Both are this test program again, running only `serve_host` or
//! `serve_chats`; the agent is the scripted one in `fake.rs`.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::fake::FakeAgents;
use super::store::{EventLog, CHATS_DIR};
use super::{live, wire, EMPTY_EXIT_ENV};
use crate::chat::*;
use crate::client::{ChatFollow, HostClient, CHAT_GONE};
use crate::protocol::{
    read_message, write_message, Request, RequestEnvelope, Response, ResponseEnvelope,
    ServiceEndpoint, ENDPOINT_FILE_ENV, PROTOCOL_VERSION, SERVICE_ARG,
};
use crate::transport::Stream;

/// Arguments that make this test program run just `test`.
pub fn only(test: &str) -> Vec<String> {
    let name = format!("chat_service::tests::{test}");
    [name.as_str(), "--exact", "--ignored", "--nocapture", "--"]
        .map(str::to_string)
        .into()
}

#[test]
#[ignore = "the chat service itself, started by the tests"]
fn serve_chats() {
    if std::env::args().any(|arg| arg == wire::CHAT_SERVICE_ARG) {
        let _ = env_logger::try_init();
        super::run_with(Arc::new(FakeAgents)).expect("chat service");
    }
}

#[test]
#[ignore = "a host, started by the tests"]
fn serve_host() {
    if std::env::args().any(|arg| arg == SERVICE_ARG) {
        let _ = env_logger::try_init();
        crate::server::run_service().expect("host");
    }
}

const PATIENCE: Duration = Duration::from_secs(30);

#[track_caller]
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn kill(pid: u32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output();
}

/// A computer of its own: a data folder, a host, and a folder to work in.
struct Rig {
    dir: PathBuf,
    env: Vec<(&'static str, &'static str)>,
    host: Child,
}

impl Rig {
    fn new() -> Self {
        Self::with(&[])
    }

    fn with(env: &[(&'static str, &'static str)]) -> Self {
        // Short: a socket's path has little room.
        let dir =
            std::env::temp_dir().join(format!("dc-{}", &Uuid::new_v4().simple().to_string()[..8]));
        std::fs::create_dir_all(dir.join("work")).unwrap();
        let host = Self::start_host(&dir, env);
        let rig = Self {
            dir,
            env: env.to_vec(),
            host,
        };
        rig.wait_for_host();
        rig
    }

    fn start_host(dir: &std::path::Path, env: &[(&'static str, &'static str)]) -> Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(only("serve_host"))
            .arg(SERVICE_ARG)
            .env(ENDPOINT_FILE_ENV, dir.join("host-v1.json"))
            .env("DRAGENT_HOME", dir)
            .env("DRAGENT_DEV_HOME", dir)
            .env("DRAGENT_WORKSPACE_DB", dir.join("workspaces.sqlite"))
            .env("HOME", dir)
            .env("ZDOTDIR", dir)
            .env(
                crate::service_lifecycle::EXIT_WITH_PID_ENV,
                std::process::id().to_string(),
            )
            .env(crate::service_lifecycle::CHECK_EVERY_ENV, "200")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        if std::env::var_os("DRAGENT_CHAT_TEST_LOUD").is_none() {
            command.stderr(Stdio::null());
        }
        command.spawn().unwrap()
    }

    fn wait_for_host(&self) {
        let record = self.dir.join("host-v1.json");
        wait_for("the host", || {
            let raw = std::fs::read(&record).unwrap_or_default();
            serde_json::from_slice::<ServiceEndpoint>(&raw).is_ok_and(|e| e.pid == self.host.id())
                && self.client().rpc(Request::Ping).is_ok()
        });
    }

    fn replace_host(&mut self) {
        self.host.kill().unwrap();
        self.host.wait().unwrap();
        self.host = Self::start_host(&self.dir, &self.env);
        self.wait_for_host();
    }

    fn client(&self) -> HostClient {
        HostClient::at(&self.dir.join("host-v1.json")).unwrap()
    }

    fn ask(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        self.client().chat(request)
    }

    #[track_caller]
    fn done(&self, request: ChatRequest) {
        assert_eq!(self.ask(request), Ok(ChatAnswer::Done));
    }

    fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    fn touch(&self, name: &str) {
        std::fs::write(self.work().join(name), "").unwrap();
    }

    fn create(&self, agent: &str) -> Chat {
        let new = NewChat {
            workspace: None,
            folder: self.work(),
            agent: agent.into(),
            account: "system".into(),
            model: None,
            effort: None,
            access: Access::Ask,
            fast: false,
            ultracode: false,
            in_terminal: None,
            secrets_closed: false,
        };
        match self.ask(ChatRequest::Create(new)) {
            Ok(ChatAnswer::Chat(chat)) => chat,
            other => panic!("{other:?}"),
        }
    }

    fn new_chat(&self) -> Uuid {
        self.create("claude").id
    }

    #[track_caller]
    fn send(&self, chat: Uuid, text: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.done(ChatRequest::Send {
            chat,
            id,
            text: text.into(),
            files: Vec::new(),
            steer: false,
            from: None,
        });
        id
    }

    fn chat(&self, id: Uuid) -> Chat {
        match self.ask(ChatRequest::List) {
            Ok(ChatAnswer::Chats { chats }) => chats
                .into_iter()
                .find(|chat| chat.id == id)
                .expect("listed"),
            other => panic!("{other:?}"),
        }
    }

    #[track_caller]
    fn wait_state(&self, chat: Uuid, state: ChatState) -> Chat {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let now = self.chat(chat);
            if now.state == state {
                return now;
            }
            assert!(
                Instant::now() < deadline,
                "still {:?}, not {state:?}; {:?}",
                now.state,
                self.agent_log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Wait until `turns` turns have ended.
    #[track_caller]
    fn wait_ends(&self, chat: Uuid, turns: usize) -> Vec<TurnEnd> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let ends = ends(&self.entries(chat));
            if ends.len() >= turns {
                return ends;
            }
            assert!(
                Instant::now() < deadline,
                "only {ends:?}; {:?}",
                self.agent_log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn entries(&self, chat: Uuid) -> Vec<Entry> {
        let mut all: Vec<Entry> = Vec::new();
        loop {
            let before = all.first().map(|entry| entry.seq);
            match self.ask(ChatRequest::Read {
                chat,
                before,
                limit: 1000,
            }) {
                Ok(ChatAnswer::Entries { mut entries, more }) => {
                    entries.append(&mut all);
                    all = entries;
                    if !more {
                        return all;
                    }
                }
                other => panic!("{other:?}"),
            }
        }
    }

    fn service(&self) -> Option<ServiceEndpoint> {
        wire::read_record(&self.dir)
    }

    fn service_pid(&self) -> u32 {
        self.service().expect("a chat service").pid
    }

    /// Everything the agents were asked, in order.
    fn agent_log(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.work().join("agent.log")).unwrap_or_default();
        log.lines().map(str::to_string).collect()
    }

    fn agent_heard(&self, start: &str) -> Vec<String> {
        self.agent_log()
            .into_iter()
            .filter(|line| line.starts_with(start))
            .collect()
    }

    fn folder(&self, chat: Uuid) -> PathBuf {
        self.dir.join(CHATS_DIR).join(chat.to_string())
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.host.kill();
        let _ = self.host.wait();
        if let Some(service) = self.service() {
            kill(service.pid);
        }
        if let Some(pid) = std::fs::read_to_string(self.work().join("child"))
            .ok()
            .and_then(|pid| pid.parse().ok())
        {
            kill(pid);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn ends(entries: &[Entry]) -> Vec<TurnEnd> {
    let ends = entries.iter().filter_map(|entry| match &entry.event {
        ChatEvent::TurnEnded { end } => Some(end.clone()),
        _ => None,
    });
    ends.collect()
}

fn said(entries: &[Entry]) -> String {
    let words = entries.iter().filter_map(|entry| match &entry.event {
        ChatEvent::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    words.collect()
}

fn yours(entries: &[Entry]) -> Vec<String> {
    let texts = entries.iter().filter_map(|entry| match &entry.event {
        ChatEvent::You { text, .. } => Some(text.clone()),
        _ => None,
    });
    texts.collect()
}

fn counted(to: u32) -> String {
    (1..=to).map(|n| format!("{n} ")).collect()
}

#[track_caller]
fn assert_in_order(entries: &[Entry]) {
    let seqs: Vec<u64> = entries.iter().map(|entry| entry.seq).collect();
    assert_eq!(seqs, (1..=entries.len() as u64).collect::<Vec<_>>());
}

/// Reads a chat's log on to the line that holds `entry`, and stops there: going
/// over a long log again for every piece of news takes longer than the chat.
struct SavedLog {
    path: PathBuf,
    lines: Option<BufReader<std::fs::File>>,
}

impl SavedLog {
    fn has(&mut self, entry: &Entry) -> bool {
        let entry = serde_json::to_string(entry).unwrap();
        // From where it was, then once more from the start.
        self.reads_on_to(&entry) || {
            self.lines = std::fs::File::open(&self.path).ok().map(BufReader::new);
            self.reads_on_to(&entry)
        }
    }

    fn reads_on_to(&mut self, entry: &str) -> bool {
        let Some(lines) = &mut self.lines else {
            return false;
        };
        lines.lines().map_while(Result::ok).any(|line| line == entry)
    }
}

/// The app's side of one open chat.
struct Follower {
    heard: Arc<Mutex<Vec<Entry>>>,
    follow: ChatFollow,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Follower {
    fn new(rig: &Rig, chat: Uuid, after: u64) -> Self {
        let (heard, follow) = (Arc::<Mutex<Vec<Entry>>>::default(), ChatFollow::new());
        let (client, into, until) = (rig.client(), heard.clone(), follow.clone());
        let mut log = SavedLog {
            path: rig.folder(chat).join("events.jsonl"),
            lines: None,
        };
        let thread = std::thread::spawn(move || {
            client.follow_chat(chat, after, &until, |news| {
                let ChatNews::Entries { entries, .. } = news else {
                    return;
                };
                // Whatever is shown is saved already.
                if let Some(newest) = entries.last() {
                    assert!(log.has(newest), "shown before it was saved");
                }
                into.lock().unwrap().extend(entries);
            })
        });
        Self {
            heard,
            follow,
            thread: Some(thread),
        }
    }

    fn heard(&self) -> Vec<Entry> {
        self.heard.lock().unwrap().clone()
    }

    #[track_caller]
    fn wait_ends(&self, turns: usize) {
        wait_for("the turn's end to be heard", || {
            ends(&self.heard.lock().unwrap()).len() >= turns
        });
    }

    fn stop(mut self) -> Vec<Entry> {
        self.follow.stop();
        self.thread
            .take()
            .unwrap()
            .join()
            .expect("follower")
            .expect("stopped");
        self.heard()
    }
}

#[test]
fn chat_goes_on_while_the_app_restarts() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let app = Follower::new(&rig, chat, 0);
    rig.send(chat, "count 200 10");
    wait_for("some words", || said(&app.heard()).len() > 60);
    let mut heard = app.stop();
    assert!(ends(&heard).is_empty(), "stopped listening mid-turn");
    std::thread::sleep(Duration::from_millis(300));
    let app = Follower::new(&rig, chat, heard.last().unwrap().seq);
    app.wait_ends(1);
    heard.extend(app.stop());
    assert_in_order(&heard);
    assert_eq!(said(&heard), counted(200));
    assert_eq!(heard, rig.entries(chat));
    assert_eq!(rig.chat(chat).title, "count 200 10");
}

#[test]
fn chat_goes_on_while_the_host_is_replaced() {
    let mut rig = Rig::new();
    let chat = rig.new_chat();
    let app = Follower::new(&rig, chat, 0);
    rig.send(chat, "count 300 10");
    wait_for("some words", || said(&app.heard()).len() > 60);
    let service = rig.service_pid();
    rig.replace_host();
    assert!(ends(&app.heard()).is_empty(), "replaced mid-turn");
    app.wait_ends(1);
    let heard = app.stop();
    assert_in_order(&heard);
    assert_eq!(said(&heard), counted(300));
    assert_eq!(ends(&heard), vec![TurnEnd::Finished]);
    assert_eq!(
        rig.service_pid(),
        service,
        "the new host uses the running service"
    );
    assert_eq!(rig.agent_heard("start").len(), 1);
}

#[test]
fn chat_continues_after_its_agent_dies() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "half done\ndie");
    rig.send(chat, "later");
    let cut = rig.wait_state(chat, ChatState::Interrupted);
    assert_eq!(cut.waiting.len(), 1, "what waits is held: {cut:?}");
    assert!(cut.paused.is_some());
    let ends = rig.wait_ends(chat, 1);
    assert_eq!(
        ends,
        vec![TurnEnd::Interrupted {
            reason: "The scripted agent crashed.".into()
        }]
    );
    // Never sent again by itself.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.agent_heard("send").len(), 1);

    rig.done(ChatRequest::Continue { chat });
    rig.wait_state(chat, ChatState::Idle);
    let session = cut.session.expect("a session");
    assert_eq!(
        rig.agent_heard("open"),
        vec!["open new".to_string(), format!("open {session}")]
    );
    let sent = rig.agent_heard("send");
    assert!(
        sent[1].contains("cut off") && !sent[1].contains("die"),
        "{sent:?}"
    );
    assert_eq!(yours(&rig.entries(chat)), vec!["half done\ndie"]);
    assert!(
        rig.ask(ChatRequest::Continue { chat }).is_err(),
        "nothing left to continue"
    );

    rig.done(ChatRequest::ResumeWaiting { chat });
    rig.wait_ends(chat, 3);
    assert_eq!(rig.agent_heard("send").last().unwrap(), "send 3 later");
}

#[test]
fn chat_says_it_was_cut_off_when_the_service_dies() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let app = Follower::new(&rig, chat, 0);
    rig.send(chat, "child\nbefore\nwait go");
    rig.send(chat, "next");
    wait_for("words", || said(&app.heard()) == "before");
    let session = rig.chat(chat).session.expect("a session");
    let killed = rig.service_pid();
    let child: u32 = std::fs::read_to_string(rig.work().join("child"))
        .unwrap()
        .parse()
        .unwrap();
    kill(killed);
    // The host puts it back without being asked anything.
    wait_for("a new service", || {
        rig.service().is_some_and(|service| service.pid != killed)
    });
    app.wait_ends(1);
    let cut = rig.chat(chat);
    assert_eq!(cut.state, ChatState::Interrupted);
    assert!(cut.paused.is_some());
    assert_eq!(
        cut.waiting
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>(),
        vec!["next"]
    );
    assert!(matches!(
        ends(&app.heard())[..],
        [TurnEnd::Interrupted { .. }]
    ));
    #[cfg(unix)]
    wait_for("the agent left behind to stop", || {
        !crate::stale::process_may_be_alive(child)
    });
    let _ = child;
    rig.touch("go");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        rig.agent_heard("send").len(),
        1,
        "nothing is sent again by itself"
    );

    rig.done(ChatRequest::Continue { chat });
    app.wait_ends(2);
    assert_eq!(
        rig.agent_heard("open").last().unwrap(),
        &format!("open {session}")
    );
    assert!(rig.agent_heard("send").last().unwrap().contains("cut off"));
    let heard = app.stop();
    assert_in_order(&heard);
    assert_eq!(heard, rig.entries(chat));
}

#[test]
fn chat_counts_a_message_once() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let send = |id: Uuid, text: &str| {
        rig.done(ChatRequest::Send {
            chat,
            id,
            text: text.into(),
            files: Vec::new(),
            steer: false,
            from: None,
        });
    };
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| send(first, "wait go"));
        }
    });
    send(second, "after");
    send(second, "after");
    assert_eq!(rig.chat(chat).waiting.len(), 1);
    rig.touch("go");
    rig.wait_ends(chat, 2);
    send(first, "wait go");
    send(second, "after");
    // Also when it was taken back before it was sent.
    rig.send(chat, "wait gone");
    let removed = rig.send(chat, "never");
    rig.done(ChatRequest::RemoveWaiting { chat, id: removed });
    send(removed, "never");
    rig.touch("gone");
    rig.wait_ends(chat, 3);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        yours(&rig.entries(chat)),
        vec!["wait go", "after", "wait gone"]
    );
    assert_eq!(rig.agent_heard("send").len(), 3);
}

#[test]
fn chat_messages_wait_their_turn_and_are_held_when_one_goes_wrong() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "wait go");
    let ids: Vec<Uuid> = ["b", "c", "d", "e"]
        .iter()
        .map(|text| rig.send(chat, text))
        .collect();
    rig.done(ChatRequest::MoveWaiting {
        chat,
        id: ids[3],
        to: 0,
    });
    rig.done(ChatRequest::EditWaiting {
        chat,
        id: ids[1],
        text: "fail Usage limit reached".into(),
    });
    rig.done(ChatRequest::RemoveWaiting { chat, id: ids[2] });
    let waiting: Vec<String> = rig.chat(chat).waiting.into_iter().map(|w| w.text).collect();
    assert_eq!(waiting, vec!["e", "b", "fail Usage limit reached"]);
    rig.send(chat, "f");
    rig.touch("go");
    let ends = rig.wait_ends(chat, 4);
    assert!(
        matches!(&ends[3], TurnEnd::LimitReached { message, .. } if message == "Usage limit reached"),
        "{ends:?}"
    );
    std::thread::sleep(Duration::from_millis(200));
    let held = rig.chat(chat);
    assert_eq!(held.paused.as_deref(), Some("Usage limit reached"));
    assert_eq!(held.waiting.len(), 1);
    assert!(
        rig.ask(ChatRequest::EditWaiting {
            chat,
            id: ids[0],
            text: "x".into()
        })
        .is_err(),
        "sent already"
    );

    rig.done(ChatRequest::ResumeWaiting { chat });
    rig.wait_ends(chat, 5);
    rig.send(chat, "wait never");
    rig.wait_state(chat, ChatState::Working);
    rig.send(chat, "g");
    rig.done(ChatRequest::Stop { chat });
    let ends = rig.wait_ends(chat, 6);
    assert_eq!(ends[5], TurnEnd::Stopped);
    std::thread::sleep(Duration::from_millis(200));
    let held = rig.chat(chat);
    assert_eq!((held.waiting.len(), held.state), (1, ChatState::Idle));
    assert!(held.paused.is_some());
    // What the person sends now goes now; the held one stays.
    rig.send(chat, "h");
    rig.wait_ends(chat, 7);
    assert_eq!(rig.chat(chat).waiting.len(), 1);
    rig.done(ChatRequest::ResumeWaiting { chat });
    rig.wait_ends(chat, 8);
    let sent: Vec<String> = rig
        .agent_heard("send")
        .iter()
        .map(|line| line.splitn(3, ' ').nth(2).unwrap().to_string())
        .collect();
    assert_eq!(
        sent,
        vec![
            "wait go",
            "e",
            "b",
            "fail Usage limit reached",
            "f",
            "wait never",
            "h",
            "g"
        ]
    );
    assert_eq!(rig.agent_heard("start").len(), 1, "one agent did it all");
}

/// Sent in the moment before the first turn begins, which is made longer here,
/// messages still wait in the order the person gave them.
#[test]
fn chat_messages_sent_before_the_first_turn_begins_keep_their_order() {
    let rig = Rig::with(&[(live::SLOW_START_ENV, "400")]);
    let chat = rig.new_chat();
    let ids: Vec<Uuid> = ["a", "b", "c", "d"].map(|text| rig.send(chat, text)).into();
    rig.done(ChatRequest::MoveWaiting {
        chat,
        id: ids[3],
        to: 1,
    });
    rig.wait_ends(chat, 4);
    assert_eq!(yours(&rig.entries(chat)), ["a", "d", "b", "c"]);
}

#[test]
fn chat_question_is_answered_once() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "ask rm");
    rig.wait_state(chat, ChatState::NeedsYou);
    let entries = rig.entries(chat);
    let question = entries.iter().find_map(|entry| match &entry.event {
        ChatEvent::Asked(question) => Some(question.clone()),
        _ => None,
    });
    let question = question.expect("a question");
    assert_eq!(question.tool.as_ref().unwrap().title, "rm");
    // Lists know what it asks, without reading the chat.
    let asks = rig.chat(chat).more.now.asks;
    assert_eq!((asks.len(), &asks[0].id), (1, &question.id));
    let answer = |choice: &str| {
        rig.ask(ChatRequest::Answer {
            chat,
            question: question.id.clone(),
            choice: choice.into(),
        })
    };
    assert!(answer("something else").is_err());
    let answers = std::thread::scope(|scope| {
        let both = [
            scope.spawn(|| answer("allow_once")),
            scope.spawn(|| answer("reject_once")),
        ];
        both.map(|thread| thread.join().unwrap())
    });
    assert_eq!(
        answers.iter().filter(|answer| answer.is_ok()).count(),
        1,
        "{answers:?}"
    );
    rig.wait_ends(chat, 1);
    assert_eq!(
        answer("allow_once"),
        Err("This question was already answered.".into())
    );
    assert_eq!(rig.chat(chat).more.now, Default::default());
    assert_eq!(rig.agent_heard("answer").len(), 1);
    let answered = rig
        .entries(chat)
        .iter()
        .filter(|e| matches!(e.event, ChatEvent::Answered { .. }))
        .count();
    assert_eq!(answered, 1);

    // One that nobody answers goes away with its turn.
    rig.send(chat, "ask again");
    rig.wait_state(chat, ChatState::NeedsYou);
    rig.done(ChatRequest::Stop { chat });
    assert_eq!(rig.wait_ends(chat, 2)[1], TurnEnd::Stopped);
    assert_eq!(
        rig.agent_heard("answer").last().unwrap(),
        "answer again nothing"
    );
}

#[test]
fn chat_survives_a_torn_log_line() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "hello");
    rig.wait_ends(chat, 1);
    let before = rig.entries(chat);
    let killed = rig.service_pid();
    kill(killed);
    let mut log = std::fs::OpenOptions::new()
        .append(true)
        .open(rig.folder(chat).join("events.jsonl"))
        .unwrap();
    std::io::Write::write_all(
        &mut log,
        br#"{"seq":99,"at_ms":1,"turn":2,"event":{"type":"te"#,
    )
    .unwrap();
    wait_for("a new service", || {
        rig.service().is_some_and(|service| service.pid != killed)
    });
    assert_eq!(rig.entries(chat), before);
    assert_eq!(rig.chat(chat).state, ChatState::Idle);
    rig.send(chat, "more");
    rig.wait_ends(chat, 2);
    let after = rig.entries(chat);
    assert_in_order(&after);
    assert_eq!(after[..before.len()], before[..]);
}

#[test]
fn chat_with_thousands_of_entries_is_read_in_pages() {
    let rig = Rig::with(&[(EMPTY_EXIT_ENV, "200")]);
    let chat = rig.new_chat();
    wait_for("the service to close", || rig.service().is_none());
    let mut log = EventLog::open(&rig.folder(chat)).unwrap();
    for n in 1..=5000 {
        log.append(
            1,
            vec![ChatEvent::Notice {
                text: format!("line {n}"),
            }],
            n,
        )
        .unwrap();
    }
    let mut before = None;
    let mut newest_first = Vec::new();
    loop {
        let (entries, more) = match rig.ask(ChatRequest::Read {
            chat,
            before,
            limit: 150,
        }) {
            Ok(ChatAnswer::Entries { entries, more }) => (entries, more),
            other => panic!("{other:?}"),
        };
        assert!(entries.len() <= 150 && !entries.is_empty());
        assert!(entries
            .windows(2)
            .all(|pair| pair[0].seq + 1 == pair[1].seq));
        before = Some(entries[0].seq);
        newest_first.extend(entries.into_iter().rev().map(|entry| entry.seq));
        if !more {
            break;
        }
    }
    assert_eq!(newest_first, (1..=5000).rev().collect::<Vec<u64>>());
    // A follower gets them all too, then goes on live.
    let app = Follower::new(&rig, chat, 0);
    wait_for("all of it", || app.heard.lock().unwrap().len() >= 5000);
    rig.send(chat, "live");
    app.wait_ends(1);
    assert_in_order(&app.stop());
}

#[test]
fn chat_is_not_held_up_by_a_stalled_subscriber() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "hello");
    rig.wait_ends(chat, 1);
    let host: ServiceEndpoint =
        serde_json::from_slice(&std::fs::read(rig.dir.join("host-v1.json")).unwrap()).unwrap();
    let stalled = Stream::connect(&host.address(), Duration::from_secs(2)).unwrap();
    let envelope = RequestEnvelope {
        version: PROTOCOL_VERSION,
        token: host.token,
        client_id: "stalled".into(),
        request: Request::Chat(ChatRequest::Subscribe { chat, after: 0 }),
    };
    write_message(&mut &stalled, &envelope).unwrap();
    let mut last = 0;
    let read = |last: &mut u64| match read_message::<ResponseEnvelope>(&mut &stalled)
        .map(|envelope| envelope.result)
    {
        Ok(Ok(Response::ChatNews(news))) => {
            if let ChatNews::Entries { entries, .. } = &news {
                for entry in entries {
                    assert_eq!(entry.seq, *last + 1);
                    *last = entry.seq;
                }
            }
            Some(news)
        }
        _ => None,
    };
    while last == 0 {
        read(&mut last).expect("news");
    }

    // About 24 MB, far more than anything between the two may hold.
    let app = Follower::new(&rig, chat, 0);
    let started = Instant::now();
    rig.send(chat, "tools 3000");
    app.wait_ends(2);
    let took = started.elapsed();
    assert!(
        took < crate::fanout::STUCK_SUBSCRIBER_TIMEOUT,
        "others waited for the stalled one: {took:?}"
    );
    let heard = app.stop();
    assert_in_order(&heard);

    // The stalled one is told it missed something, and where to go on.
    stalled.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut lagged = false;
    while let Some(news) = read(&mut last) {
        lagged |= matches!(news, ChatNews::Lagged { .. });
    }
    assert!(lagged, "stopped at {last}");
    assert!(last < heard.last().unwrap().seq);
    let app = Follower::new(&rig, chat, last);
    app.wait_ends(1);
    assert_eq!(app.stop()[..], heard[last as usize..]);
}

#[test]
fn chat_service_closes_only_when_it_has_nothing_to_do() {
    let rig = Rig::with(&[(EMPTY_EXIT_ENV, "300"), (live::IDLE_STOP_ENV, "400")]);
    let chat = rig.new_chat();
    let first = rig.service_pid();
    rig.send(chat, "wait go\ndone");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        rig.service_pid(),
        first,
        "a turn is running, though nobody is connected"
    );
    let app = Follower::new(&rig, chat, 0);
    rig.touch("go");
    app.wait_ends(1);
    // The idle agent is stopped, the service stays for its subscriber.
    wait_for("the agent to be stopped", || {
        rig.agent_heard("shutdown").len() == 1
    });
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(rig.service_pid(), first);
    app.stop();
    wait_for("the service to close", || {
        !crate::stale::process_may_be_alive(first)
    });
    assert!(rig.service().is_none());

    // The next message wakes both, on the same session.
    let session = rig.chat(chat).session.expect("a session");
    rig.send(chat, "again");
    rig.wait_ends(chat, 2);
    assert_ne!(rig.service_pid(), first);
    assert_eq!(
        rig.agent_heard("open").last().unwrap(),
        &format!("open {session}")
    );
}

#[test]
fn chat_service_of_an_earlier_build_finishes_its_turn_then_makes_way() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "ready\nwait go");
    wait_for("the turn", || said(&rig.entries(chat)) == "ready");
    let mut service = rig.service().unwrap();
    let old = service.pid;
    service.build_id = "1-1".into();
    super::store::write_json(&wire::record_path(&rig.dir), &service).unwrap();
    assert_eq!(rig.chat(chat).state, ChatState::Working);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(rig.service_pid(), old, "an update never stops a turn");
    let app = Follower::new(&rig, chat, 0);
    rig.touch("go");
    app.wait_ends(1);
    wait_for("the new service", || {
        rig.chat(chat).state == ChatState::Idle && rig.service_pid() != old
    });
    // Whoever was listening goes on listening.
    rig.send(chat, "more");
    app.wait_ends(2);
    assert_in_order(&app.stop());
    let turns = rig.wait_ends(chat, 2);
    assert_eq!(turns, vec![TurnEnd::Finished, TurnEnd::Finished]);
}

#[test]
fn chat_message_joins_a_running_turn_or_waits() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let steer = |text: &str| {
        rig.done(ChatRequest::Send {
            chat,
            id: Uuid::new_v4(),
            text: text.into(),
            files: Vec::new(),
            steer: true,
            from: None,
        });
    };
    rig.send(chat, "ready\nwait go");
    wait_for("the turn", || said(&rig.entries(chat)) == "ready");
    steer("also this");
    assert_eq!(rig.agent_heard("steer"), vec!["steer 1 also this"]);
    assert!(rig.chat(chat).waiting.is_empty());
    let joined = rig.entries(chat).into_iter().any(
        |entry| matches!(&entry.event, ChatEvent::You { text, steered: true, .. } if text == "also this" && entry.turn == 1),
    );
    assert!(joined);
    rig.touch("go");
    rig.wait_ends(chat, 1);

    rig.send(chat, "alone\nready again\nwait went");
    wait_for("the turn", || {
        said(&rig.entries(chat)).ends_with("ready again")
    });
    steer("then this");
    assert_eq!(rig.chat(chat).waiting.len(), 1);
    rig.touch("went");
    rig.wait_ends(chat, 3);
    assert_eq!(rig.agent_heard("send").last().unwrap(), "send 3 then this");
}

#[test]
fn chat_agent_that_ignores_stop_is_stopped() {
    let rig = Rig::with(&[(live::STOP_GRACE_ENV, "300")]);
    let chat = rig.new_chat();
    rig.send(chat, "stubborn\nready\nwait never");
    wait_for("the turn", || said(&rig.entries(chat)) == "ready");
    rig.done(ChatRequest::Stop { chat });
    assert_eq!(rig.wait_ends(chat, 1), vec![TurnEnd::Stopped]);
    rig.send(chat, "hello");
    assert_eq!(rig.wait_ends(chat, 2)[1], TurnEnd::Finished);
    let opened = rig.agent_heard("open");
    assert_eq!(opened.len(), 2);
    assert_ne!(opened[1], "open new");
}

#[test]
fn chat_choices_reach_the_agent_before_its_next_turn() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::SetModel {
        chat,
        model: "big".into(),
    });
    rig.send(chat, "two");
    rig.wait_ends(chat, 2);
    assert_eq!(
        rig.agent_heard("set"),
        vec![r#"set ConfigOption("model") big"#]
    );
    assert_eq!(rig.agent_heard("start").len(), 1);
    // This agent takes its access only when it starts.
    rig.done(ChatRequest::SetAccess {
        chat,
        access: Access::Plan,
    });
    rig.send(chat, "three");
    rig.wait_ends(chat, 3);
    assert_eq!(rig.agent_heard("start"), vec!["start Ask", "start Plan"]);
    let log = rig.agent_log();
    let at = |line: &str| {
        log.iter()
            .position(|l| l == line)
            .unwrap_or_else(|| panic!("{line}: {log:?}"))
    };
    assert!(at("shutdown") < at("start Plan") && at("start Plan") < at("send 3 three"));
    let changed = rig
        .entries(chat)
        .iter()
        .filter(|e| matches!(e.event, ChatEvent::Changed { .. }))
        .count();
    assert_eq!(changed, 2);
}

#[test]
fn chat_message_that_never_reached_the_agent_is_sent_by_continue() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.touch("no-start");
    rig.send(chat, "do it");
    assert!(matches!(&rig.wait_ends(chat, 1)[0], TurnEnd::Failed { .. }));
    assert!(rig.agent_heard("send").is_empty());
    std::fs::remove_file(rig.work().join("no-start")).unwrap();
    rig.done(ChatRequest::Continue { chat });
    rig.wait_ends(chat, 2);
    assert_eq!(rig.agent_heard("send"), vec!["send 2 do it"]);
    assert_eq!(yours(&rig.entries(chat)), vec!["do it"], "shown once");

    // Stopped while the agent is still starting: it never hears of it.
    rig.done(ChatRequest::Close { chat });
    rig.touch("slow-start");
    rig.send(chat, "not this");
    wait_for("the start", || rig.agent_heard("open").len() == 3);
    rig.done(ChatRequest::Stop { chat });
    assert_eq!(rig.wait_ends(chat, 3)[2], TurnEnd::Stopped);
    std::fs::remove_file(rig.work().join("slow-start")).unwrap();
    rig.send(chat, "but this");
    rig.wait_ends(chat, 4);
    assert_eq!(rig.agent_heard("send").last().unwrap(), "send 4 but this");
    assert_eq!(rig.agent_heard("send").len(), 2);
}

#[test]
fn chat_files_are_private_and_go_when_it_is_deleted() {
    let rig = Rig::new();
    assert_eq!(rig.create("missing").state, ChatState::NotInstalled);
    let chat = rig.new_chat();
    rig.done(ChatRequest::Rename {
        chat,
        title: " Mine ".into(),
    });
    rig.send(chat, "ready\nwait never");
    rig.wait_state(chat, ChatState::Working);
    assert_eq!(rig.chat(chat).title, "Mine");
    let folder = rig.folder(chat);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(folder.clone()), 0o700);
        assert_eq!(mode(folder.join("chat.json")), 0o600);
        assert_eq!(mode(folder.join("events.jsonl")), 0o600);
    }
    let mut app = Follower::new(&rig, chat, 0);
    wait_for("the chat", || !app.heard().is_empty());
    rig.done(ChatRequest::Delete { chat });
    assert_eq!(
        app.thread.take().unwrap().join().unwrap(),
        Err(CHAT_GONE.to_string())
    );
    assert!(!folder.exists());
    assert_eq!(rig.agent_heard("shutdown").len(), 1);
    assert_eq!(
        rig.ask(ChatRequest::Stop { chat }),
        Err(CHAT_GONE.to_string())
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(!folder.exists(), "nothing brings it back");
}

#[path = "branch_tests.rs"]
mod branch;
#[path = "hand_over_tests.rs"]
mod hand_over;
#[path = "terminal_tests.rs"]
mod terminal_tests;
#[path = "compact_tests.rs"]
mod compact_tests;


#[path = "new_session_tests.rs"]
mod new_session_tests;
#[path = "side_tests.rs"]
mod side;
#[path = "sign_in_tests.rs"]
mod sign_in_tests;
#[path = "granted_tests.rs"]
mod granted_tests;
#[path = "work_tests.rs"]
mod work_tests;
#[path = "undo_tests.rs"]
mod undo_tests;
#[path = "looked_tests.rs"]
mod looked_tests;
#[path = "ultracode_tests.rs"]
mod ultracode_tests;
#[path = "fast_snooze_tests.rs"]
mod fast_snooze;
#[path = "goal_tests.rs"]
mod goal_tests;
