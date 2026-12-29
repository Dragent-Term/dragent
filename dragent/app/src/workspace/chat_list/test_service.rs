//! Made-up chat services on several computers, and a window to list them in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use dragent_host::chat::{Chat, ChatAnswer, ChatNews, ChatRequest, ChatState};
use dragent_host::client::ChatFollow;
use dragent_host::conversations::{Conversation, ConversationKey, Mark};
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{App, UpdateView, ViewContext, ViewHandle};

use super::super::snoozed::Away;
use super::super::view::WorkspaceView;
use super::read::Sources;
use super::Shown;
use crate::chat::tab::link::Host;

pub(super) fn chat(id: u128, folder: &Path, title: &str, updated_at_ms: i64) -> Chat {
    Chat {
        id: Uuid::from_u128(id),
        workspace: None,
        folder: folder.to_path_buf(),
        agent: "codex".into(),
        account: "system".into(),
        session: None,
        title: title.into(),
        model: None,
        effort: None,
        access: Default::default(),
        created_at_ms: 0,
        updated_at_ms,
        state: ChatState::Idle,
        waiting: Vec::new(),
        paused: None,
        sign_ins: Vec::new(),
        more: Default::default(),
    }
}

/// One computer's chat service. With a `file` it keeps its chats there.
#[derive(Default)]
pub(super) struct Service {
    pub chats: Mutex<Vec<Chat>>,
    file: Option<PathBuf>,
    requests: Mutex<Vec<ChatRequest>>,
    pub away: AtomicBool,
    /// Lists are asked for and answered, everything else is refused.
    pub refuses: AtomicBool,
    held: (Mutex<bool>, Condvar),
}

impl Service {
    pub fn with(chats: Vec<Chat>) -> Arc<Self> {
        Arc::new(Self {
            chats: Mutex::new(chats),
            ..Default::default()
        })
    }

    pub fn kept_in(file: &Path) -> Arc<Self> {
        let chats = std::fs::read(file).map(|bytes| serde_json::from_slice(&bytes).unwrap());
        Arc::new(Self {
            chats: Mutex::new(chats.unwrap_or_default()),
            file: Some(file.to_path_buf()),
            ..Default::default()
        })
    }

    /// Answers wait until it is let go.
    pub fn hold(&self, hold: bool) {
        *self.held.0.lock().unwrap() = hold;
        self.held.1.notify_all();
    }

    pub fn asked(&self, wanted: impl Fn(&ChatRequest) -> bool) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| wanted(request))
            .count()
    }

    pub fn lists(&self) -> usize {
        self.asked(|request| matches!(request, ChatRequest::List))
    }

    fn change(&self, chat: Uuid, change: impl FnOnce(&mut Chat)) -> Result<ChatAnswer, String> {
        let mut chats = self.chats.lock().unwrap();
        change(
            chats
                .iter_mut()
                .find(|one| one.id == chat)
                .ok_or("no such chat")?,
        );
        self.keep(&chats);
        Ok(ChatAnswer::Done)
    }

    fn keep(&self, chats: &[Chat]) {
        if let Some(file) = &self.file {
            std::fs::write(file, serde_json::to_vec(chats).unwrap()).unwrap();
        }
    }
}

impl Host for Service {
    fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        self.requests.lock().unwrap().push(request.clone());
        let held = self.held.0.lock().unwrap();
        drop(self.held.1.wait_while(held, |held| *held).unwrap());
        if self.away.load(Ordering::Relaxed) {
            return Err(crate::remote_fs::NOT_CONNECTED.into());
        }
        if matches!(request, ChatRequest::List) {
            return Ok(ChatAnswer::Chats {
                chats: self.chats.lock().unwrap().clone(),
            });
        }
        if self.refuses.load(Ordering::Relaxed) {
            return Err("rpc error: code = Unknown {\"id\":7}".into());
        }
        match request {
            ChatRequest::Rename { chat, title } => self.change(chat, |one| one.title = title),
            ChatRequest::NameAgain { chat } => self.change(chat, |one| one.title = "Named anew".into()),
            ChatRequest::MarkSeen { chat, seq } => {
                self.change(chat, |one| one.more.seen_seq = Some(seq))
            }
            ChatRequest::SetDone { chat, done } => {
                self.change(chat, |one| one.more.done_at_ms = done.then_some(1))
            }
            ChatRequest::Snooze { chat, until_ms } => {
                self.change(chat, |one| one.more.snoozed_until_ms = until_ms)
            }
            ChatRequest::Delete { chat } => {
                let mut chats = self.chats.lock().unwrap();
                chats.retain(|one| one.id != chat);
                self.keep(&chats);
                Ok(ChatAnswer::Done)
            }
            _ => Ok(ChatAnswer::Done),
        }
    }

    fn follow(
        &self,
        _: Uuid,
        _: u64,
        _: &ChatFollow,
        _: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        Ok(())
    }

    fn account(&self, _: &str, _: &Path) -> Result<String, String> {
        Ok("system".into())
    }

    fn installed(&self, _: &str) -> bool {
        true
    }
}

/// This computer's service, and the other computers' by machine id.
#[derive(Default)]
pub(super) struct Services {
    pub here: Arc<Service>,
    pub there: HashMap<String, Arc<Service>>,
    pub terminals: Mutex<Vec<Conversation>>,
}

impl Sources for Services {
    fn host(&self, folder: &Path) -> Arc<dyn Host> {
        match crate::remote_fs::resolve(folder) {
            Some(at) => self.there[&at.machine_id].clone(),
            None => self.here.clone(),
        }
    }

    fn terminals(&self) -> Vec<Conversation> {
        self.terminals.lock().unwrap().clone()
    }

    /// Without the rules of the real one: those are tested where they are.
    fn merged(&self, chats: &[Chat], terminals: Vec<Conversation>, _: i64) -> Vec<Conversation> {
        let mut all: Vec<Conversation> = chats
            .iter()
            .map(|chat| Conversation {
                key: ConversationKey::Chat(chat.id),
                agent: chat.agent.clone(),
                account: chat.account.clone(),
                session: chat.session.clone(),
                title: chat.title.clone(),
                folder: chat.folder.clone(),
                updated_at_ms: chat.updated_at_ms,
                mark: match chat.more.ended_seq {
                    Some(ended) if ended > chat.more.seen_seq.unwrap_or(0) => Mark::Unread,
                    _ => Mark::Quiet,
                },
                done: chat.more.done_at_ms.is_some(),
                snoozed_until_ms: chat.more.snoozed_until_ms,
                now: chat.more.now.clone(),
            })
            .chain(terminals)
            .collect();
        all.sort_by_key(|one| std::cmp::Reverse(one.updated_at_ms));
        all
    }

    fn session_in(&self, _: Uuid) -> Option<(String, String)> {
        None
    }

    fn snooze(&self, away: Away, until_ms: Option<i64>) -> Result<(), String> {
        let request = ChatRequest::Snooze {
            chat: away.chat,
            until_ms,
        };
        self.host(&away.folder).chat(request).map(|_| ())
    }

    fn set_terminal_done(&self, pane: Uuid, done: bool) -> Result<(), String> {
        let mut terminals = self.terminals.lock().unwrap();
        for one in terminals
            .iter_mut()
            .filter(|one| one.key == ConversationKey::Terminal(pane))
        {
            one.done = done;
        }
        Ok(())
    }

    fn name_terminal(&self, _: &Conversation) -> Result<String, String> {
        Err(dragent_host::naming::NOTHING_SAID.into())
    }

    fn rename_terminal(&self, _: Uuid, _: &str) -> Result<(), String> {
        Err("not in tests".into())
    }

    fn remove_terminal(&self, pane: Uuid) -> Result<(), String> {
        self.terminals
            .lock()
            .unwrap()
            .retain(|one| one.key != ConversationKey::Terminal(pane));
        Ok(())
    }
}

/// Run the ignored test `name` in a process and home folder of its own.
pub(super) fn run_alone(name: &str) {
    let home = tempfile::tempdir().unwrap();
    let output = home.path().join("test.log");
    let log = std::fs::File::create(&output).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("workspace::chat_list::{name}")])
        .args(["--ignored", "--nocapture", "--test-threads=1"])
        .env("DRAGENT_HOME", home.path())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let said = std::fs::read_to_string(output).unwrap();
    assert!(
        status.is_some_and(|status| status.success()) && said.contains("1 passed"),
        "{said}"
    );
}

pub(super) struct Window {
    pub app: App,
    pub workspace: ViewHandle<WorkspaceView>,
}

impl Window {
    /// A window on project `root`, its first list read and nothing in it.
    pub async fn open(mut app: App, root: &Path) -> Self {
        use crate::realtime::manager::SessionManager;
        std::fs::create_dir_all(root).unwrap();
        app.update(|ctx| {
            ctx.add_singleton_model(crate::auth::AuthManager::preview);
            ctx.add_singleton_model(crate::settings::AccountStore::new);
            ctx.add_singleton_model(crate::settings::OrgStore::new);
            ctx.add_singleton_model(crate::organisation_context::OrganisationContext::preview);
            ctx.add_singleton_model(crate::settings::machines_store::MachinesStore::preview);
            ctx.add_singleton_model(crate::automations::AutomationRuntime::preview);
            ctx.add_singleton_model(crate::cli::inbox::CliInbox::preview);
            ctx.add_singleton_model(|_| SessionManager {
                session: None,
                forwards: Vec::new(),
                forward_error: None,
                forward_busy: false,
                _forward_tunnel: None,
                idle_epoch: 0,
                share_busy: None,
                viewer_theme_id: None,
            });
        });
        let fixture = dragent_persistence::PersistedSession {
            session: dragent_persistence::SerializedSession {
                tabs: Vec::new(),
                active_tab_id: 0,
                active_pane_uuid: None,
                chrome: Default::default(),
                layouts: Default::default(),
                document: dragent_persistence::SerializedDocumentSession {
                    root: root.to_path_buf(),
                    ..Default::default()
                },
            },
            blocks: Default::default(),
            agent_blocks: Default::default(),
            working_copies: Vec::new(),
            workspace_work_items: Vec::new(),
            workspace_events: Vec::new(),
            canonical_workspace_events: Vec::new(),
        };
        let (_, workspace) = app.add_window(warpui::platform::WindowStyle::NotStealFocus, |ctx| {
            WorkspaceView::build_prepared(
                ctx,
                true,
                (Some(fixture), dragent_persistence::WriterHandles::noop()),
            )
        });
        let mut window = Self { app, workspace };
        window.with(|view, _| view.persists_session_snapshot = false);
        window.settled().await;
        window
    }

    pub fn with<R>(
        &mut self,
        act: impl FnOnce(&mut WorkspaceView, &mut ViewContext<WorkspaceView>) -> R,
    ) -> R {
        let workspace = self.workspace.clone();
        workspace.update(&mut self.app, act)
    }

    /// From now on `services` are asked.
    pub fn use_services(&mut self, services: &Arc<Services>, limit: Duration) {
        let services = services.clone();
        self.with(|view, _| view.chat_list.reader.use_sources(services, limit));
    }

    pub async fn read_again(&mut self) {
        self.with(|view, ctx| view.refresh_chat_list(ctx));
        self.settled().await;
    }

    /// Until this computer has answered everything.
    pub async fn settled(&mut self) {
        self.until("the list was read", |view| !view.chat_list.reader.waits())
            .await;
    }

    pub async fn until(&mut self, what: &str, done: impl Fn(&WorkspaceView) -> bool) {
        for _ in 0..1000 {
            if self.with(|view, _| done(view)) {
                return;
            }
            Timer::after(Duration::from_millis(5)).await;
        }
        panic!("never: {what}");
    }

    /// What the left panel draws.
    pub fn shown(&mut self) -> Shown {
        self.with(|view, ctx| {
            let drawn = view
                .left_panel_view
                .read(ctx, |panel, _| panel.chats.clone());
            assert!(std::rc::Rc::ptr_eq(&drawn, &view.chat_list.shown.borrow()));
            (*drawn).clone()
        })
    }

    pub fn titles(&mut self) -> Vec<String> {
        self.shown()
            .rows
            .into_iter()
            .map(|row| row.conversation.title)
            .collect()
    }
}
