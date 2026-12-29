//! A host, a chat service and an app of their own, for trying a real agent.
#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dragent_host::chat::{
    Access, Chat, ChatAnswer, ChatEvent, ChatNews, ChatRequest, Entry, NewChat, TurnEnd,
};
use dragent_host::client::ChatFollow;
use dragent_host::HostClient;
use uuid::Uuid;

pub const LONG: Duration = Duration::from_secs(150);

pub struct Rig {
    _services: Option<dragent_host::testing::ServiceGuard>,
    pub base: PathBuf,
    pub agent: String,
}

/// The app's side of one chat: what it heard, until it is dropped.
pub struct App {
    pub host: HostClient,
    pub chat: Uuid,
    pub heard: Arc<Mutex<Vec<Entry>>>,
    pub follow: ChatFollow,
}

impl Drop for App {
    fn drop(&mut self) {
        self.follow.stop();
    }
}

impl Rig {
    pub fn new() -> Self {
        let agent = std::env::var("CHAT_LIVE").expect("CHAT_LIVE names the agent");
        // Short: a Unix socket's path has a limit.
        let base =
            std::env::temp_dir().join(format!("cl-{}", &Uuid::new_v4().simple().to_string()[..8]));
        std::fs::create_dir_all(base.join("work")).unwrap();
        std::fs::create_dir_all(base.join("data")).unwrap();
        // SAFETY: each live test is the only one in its program.
        unsafe {
            std::env::set_var("DRAGENT_HOME", base.join("data"));
            std::env::set_var("DRAGENT_DEV_HOME", base.join("data"));
            std::env::set_var("DRAGENT_WORKSPACE_DB", base.join("db.sqlite"));
            std::env::set_var(dragent_host::ENDPOINT_FILE_ENV, base.join("data/host.json"));
            // Finding the host again must not take this program for it.
            std::env::set_var("DRAGENT_HOST_EXE", env!("CARGO_BIN_EXE_dragent-host"));
            for name in [
                "CLAUDECODE",
                "CLAUDE_CODE_ENTRYPOINT",
                "CLAUDE_CODE_SSE_PORT",
            ] {
                std::env::remove_var(name);
            }
        }
        // The app's own program, for the tools Dragent gives the agent.
        if let Ok(app) = std::env::var("CHAT_LIVE_APP") {
            use std::os::unix::fs::PermissionsExt as _;
            let launcher = base.join("data/bin/dragent");
            std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
            let script = format!("#!/bin/sh\nexec '{app}' --dragent-cli \"$@\"\n");
            std::fs::write(&launcher, script).unwrap();
            std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self {
            _services: Some(dragent_host::testing::ServiceGuard::new()),
            base,
            agent,
        }
    }

    /// In the data folder of a Dragent that runs, named by `CHAT_LIVE_HOME`:
    /// for what only the app can do.
    pub fn in_running_app() -> Self {
        let agent = std::env::var("CHAT_LIVE").expect("CHAT_LIVE names the agent");
        let home = PathBuf::from(std::env::var("CHAT_LIVE_HOME").expect("CHAT_LIVE_HOME names the app's data folder"));
        let base = home.join(format!("live-{agent}"));
        std::fs::create_dir_all(base.join("work")).unwrap();
        // SAFETY: each live test is the only one in its program.
        unsafe {
            std::env::set_var("DRAGENT_HOME", &home);
            std::env::set_var("DRAGENT_DEV_HOME", &home);
        }
        Self { _services: None, base, agent }
    }

    pub fn host(&self) -> HostClient {
        if self._services.is_none() {
            return HostClient::connect_existing().expect("the app's host");
        }
        HostClient::ensure_host_with(&PathBuf::from(env!("CARGO_BIN_EXE_dragent-host"))).unwrap()
    }

    pub fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    pub fn create(&self, access: Access) -> Uuid {
        let new = NewChat {
            workspace: None,
            folder: self.work(),
            agent: self.agent.clone(),
            account: "system".into(),
            model: (self.agent == "claude").then(|| "haiku".into()),
            effort: None,
            access,
            fast: false,
            ultracode: false,
            in_terminal: None,
            secrets_closed: false,
        };
        match self.host().chat(ChatRequest::Create(new)) {
            Ok(ChatAnswer::Chat(chat)) => chat.id,
            other => panic!("{other:?}"),
        }
    }

    /// The app, just opened, showing `chat`.
    pub fn open(&self, chat: Uuid) -> App {
        let (host, follow) = (self.host(), ChatFollow::new());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (client, stop, into) = (host.clone(), follow.clone(), heard.clone());
        std::thread::spawn(move || {
            let _ = client.follow_chat(chat, 0, &stop, |news| {
                if let ChatNews::Entries { entries, .. } = news {
                    into.lock().unwrap().extend(entries);
                }
            });
        });
        App {
            host,
            chat,
            heard,
            follow,
        }
    }

    pub fn pid_in(&self, file: &str) -> u32 {
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(self.base.join("data").join(file)).unwrap()).unwrap();
        record["pid"].as_u64().unwrap() as u32
    }
}

pub fn kill(pid: u32) {
    assert!(pid > 1);
    let done = Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .unwrap();
    assert!(done.success(), "{pid} was not there");
}

pub fn children(pid: u32) -> Vec<u32> {
    let out = Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.parse().ok())
        .collect()
}

pub fn until<T>(what: &str, limit: Duration, mut found: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + limit;
    loop {
        if let Some(found) = found() {
            return found;
        }
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl App {
    pub fn ask(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        self.host.chat(request)
    }

    pub fn send(&self, text: &str) {
        self.ask(ChatRequest::Send {
            chat: self.chat,
            id: Uuid::new_v4(),
            text: text.into(),
            files: vec![],
            steer: false,
            from: None,
        })
        .unwrap();
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.heard.lock().unwrap().clone()
    }

    pub fn now(&self) -> Option<Chat> {
        match self.ask(ChatRequest::List) {
            Ok(ChatAnswer::Chats { chats }) => chats.into_iter().find(|chat| chat.id == self.chat),
            _ => None,
        }
    }

    pub fn wait_for(&self, what: &str, is: impl Fn(&ChatEvent) -> bool) -> Entry {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            until(what, LONG, || {
                self.entries().into_iter().find(|entry| is(&entry.event))
            })
        }));
        found.unwrap_or_else(|why| {
            for entry in self.entries() {
                eprintln!("{entry:?}");
            }
            std::panic::resume_unwind(why)
        })
    }

    pub fn end_of(&self, turn: usize) -> TurnEnd {
        until(&format!("end of turn {turn}"), LONG, || {
            let ends = self
                .entries()
                .into_iter()
                .filter_map(|entry| match entry.event {
                    ChatEvent::TurnEnded { end } => Some(end),
                    _ => None,
                });
            ends.skip(turn - 1).next()
        })
    }

    /// Once each, none left out, and as they are saved.
    pub fn whole(&self) {
        let entries = self.entries();
        let seqs: Vec<u64> = entries.iter().map(|entry| entry.seq).collect();
        assert_eq!(seqs, (1..=seqs.len() as u64).collect::<Vec<_>>());
    }

    pub fn said(&self) -> String {
        let text = self
            .entries()
            .into_iter()
            .filter_map(|entry| match entry.event {
                ChatEvent::Text { text, .. } => Some(text),
                _ => None,
            });
        text.collect()
    }
}
