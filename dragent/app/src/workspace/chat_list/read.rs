//! Making the list, in the background. Each computer is asked by itself, so
//! one that is slow or away never holds up the others.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dragent_host::chat::{Chat, ChatAnswer, ChatRequest};
use dragent_host::conversations::{Conversation, ConversationKey};
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{EntityId, SingletonEntity, UpdateView, ViewContext, WindowId};
use warpui_core::windowing::{StateEvent, WindowManager};

use super::super::pane::WorkspacePane;
use super::super::view::WorkspaceView;
use super::show::{Live, Pending};
use super::ChatRow;
use crate::chat::tab::link::{host_of, Host};
use crate::chat::tab::looked::in_front;
use crate::settings::machines_store::MachinesStore;

/// Chats of closed tabs, and those on other computers, report nothing.
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// A computer that takes longer counts as away until it answers.
const LIMIT: Duration = Duration::from_secs(6);

/// Where the list comes from, and what changes it. Everything here waits:
/// background threads only.
pub(super) trait Sources: Send + Sync {
    fn host(&self, folder: &Path) -> Arc<dyn Host> {
        host_of(folder)
    }
    fn terminals(&self) -> Vec<Conversation> {
        dragent_host::conversations::terminal_conversations()
    }
    fn merged(
        &self,
        chats: &[Chat],
        terminals: Vec<Conversation>,
        now_ms: i64,
    ) -> Vec<Conversation> {
        dragent_host::conversations::merged(chats, terminals, now_ms)
    }
    /// The agent in this terminal, and its own id for the conversation.
    fn session_in(&self, pane: Uuid) -> Option<(String, String)> {
        let record = dragent_host::agent_sessions::load(pane)?;
        Some((record.provider, record.conversation_id?))
    }
    fn snooze(
        &self,
        away: super::super::snoozed::Away,
        until_ms: Option<i64>,
    ) -> Result<(), String> {
        super::super::snoozed::snooze(away, until_ms)
    }
    fn set_terminal_done(&self, pane: Uuid, done: bool) -> Result<(), String> {
        dragent_host::conversations::set_terminal_done(pane, done)
    }
    fn rename_terminal(&self, pane: Uuid, title: &str) -> Result<(), String> {
        dragent_host::conversations::rename_terminal(pane, title)
    }
    fn name_terminal(&self, row: &Conversation) -> Result<String, String> {
        super::super::naming::name_terminal(row)
    }
    fn remove_terminal(&self, pane: Uuid) -> Result<(), String> {
        dragent_host::conversations::remove_terminal(pane)
    }
}

struct Everywhere;
impl Sources for Everywhere {}

/// A computer by its machine id; `None` is this one.
type ComputerId = Option<String>;

/// What is known of one computer's conversations.
#[derive(Default)]
struct Computer {
    rows: Vec<ChatRow>,
    /// What its chat service said last.
    chats: Arc<Vec<Chat>>,
    offline: bool,
    /// The question it hasn't answered yet.
    asked: Option<u64>,
    /// It was asked again meanwhile, about these folders.
    again: Option<Vec<Root>>,
}

/// When the list was read last, and what it is waiting for.
pub(crate) struct Reader {
    pub(super) sources: Arc<dyn Sources>,
    computers: BTreeMap<ComputerId, Computer>,
    /// It is being worked out which computers to ask.
    finding: bool,
    again: bool,
    /// Counts the questions.
    pub(super) clock: u64,
    /// Counts what the person did.
    pub(super) acts: u64,
    limit: Duration,
    /// Every computer's rows, newest first.
    pub(super) rows: Vec<ChatRow>,
    pub(super) pending: Vec<Pending>,
    /// The row each open terminal's conversation is, when it has the key of
    /// another pane that resumed it too.
    same: HashMap<Uuid, ConversationKey>,
    /// Rows resumed in a new pane, until the agent there has said which
    /// conversation it is in.
    pub(super) resumed: HashMap<Uuid, ConversationKey>,
    pub(super) live: RefCell<Live>,
    pub(super) folded: Cell<bool>,
    /// `rows` or `pending` changed and isn't shown yet.
    pub(super) stale: Cell<bool>,
    soon: Cell<bool>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            sources: Arc::new(Everywhere),
            computers: BTreeMap::new(),
            finding: false,
            again: false,
            clock: 0,
            acts: 0,
            limit: LIMIT,
            rows: Vec::new(),
            pending: Vec::new(),
            same: HashMap::new(),
            resumed: HashMap::new(),
            live: Default::default(),
            folded: Cell::new(false),
            stale: Cell::new(false),
            soon: Cell::new(false),
        }
    }
}

impl Reader {
    /// The row of the conversation in terminal `pane`.
    pub(super) fn key_of(&self, pane: Uuid) -> ConversationKey {
        let known = self.same.get(&pane).or_else(|| self.resumed.get(&pane));
        known.copied().unwrap_or(ConversationKey::Terminal(pane))
    }

    pub(super) fn row(&self, key: ConversationKey) -> Option<&ChatRow> {
        self.rows.iter().find(|row| row.conversation.key == key)
    }

    /// The computer row `key` is on.
    pub(super) fn computer_of(&self, key: ConversationKey) -> ComputerId {
        let holds =
            |computer: &Computer| computer.rows.iter().any(|row| row.conversation.key == key);
        let found = self.computers.iter().find(|(_, computer)| holds(computer));
        found.and_then(|(id, _)| id.clone())
    }

    fn put_together(&mut self) {
        let mut rows: Vec<ChatRow> = Vec::new();
        for computer in self.computers.values() {
            rows.extend(computer.rows.iter().map(|row| ChatRow {
                offline: computer.offline,
                ..row.clone()
            }));
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.conversation.updated_at_ms));
        note_used(rows.iter().map(|row| &row.conversation));
        if rows != self.rows {
            self.rows = rows;
            self.stale.set(true);
        }
    }

    #[cfg(test)]
    pub(super) fn use_sources(&mut self, sources: Arc<dyn Sources>, limit: Duration) {
        self.sources = sources;
        self.limit = limit;
    }

    #[cfg(test)]
    pub(super) fn waits(&self) -> bool {
        self.finding
            || self.again
            || self.soon.get()
            || self
                .computers
                .get(&None)
                .is_none_or(|computer| computer.asked.is_some())
    }
}

/// A folder of the sidebar and the project it is under.
#[derive(Clone, Debug)]
pub(super) struct Root {
    pub folder: PathBuf,
    pub project: PathBuf,
}

/// Names folders after the projects that hold them.
pub(super) struct Places {
    held: Vec<(PathBuf, String)>,
    /// Projects, for a worktree that has no workspace any more.
    projects: Vec<(PathBuf, String)>,
}

fn real(path: &Path) -> PathBuf {
    // Another computer's folder is only a name here.
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Places {
    /// `members`: look for the repositories of projects that have several.
    pub(super) fn of(roots: &[Root], members: bool) -> Self {
        let (mut held, mut inside, mut projects) = (Vec::new(), Vec::new(), Vec::new());
        for root in roots {
            let name = super::super::project_naming::sidebar_project_label(&root.project);
            projects.push((real(&root.project), name.clone()));
            for folder in [&root.folder, &root.project] {
                held.push((real(folder), name.clone()));
                if members {
                    let repositories =
                        super::super::workspace_repos::workspace_repositories(folder);
                    let named = repositories
                        .iter()
                        .map(|repo| (real(&repo.root), name.clone()));
                    inside.extend(named);
                }
            }
        }
        // A repository that is also a project of its own goes by its own name.
        held.extend(inside);
        Self { held, projects }
    }

    pub(super) fn name(&self, folder: &Path) -> String {
        let there = real(folder);
        let home = super::super::home::folder();
        if super::super::home::is_home(folder) || there.starts_with(real(&home)) {
            return super::super::home::title();
        }
        let mut deepest: Option<(usize, &String)> = None;
        for (root, name) in &self.held {
            let depth = root.components().count();
            if there.starts_with(root) && deepest.is_none_or(|(known, _)| depth > known) {
                deepest = Some((depth, name));
            }
        }
        if let Some((_, name)) = deepest {
            return name.clone();
        }
        if !crate::remote_fs::is_remote(folder) {
            let heading = super::super::project_naming::resolve_sidebar_project_root(folder);
            if let Some((_, name)) = self.projects.iter().find(|(root, _)| *root == heading) {
                return name.clone();
            }
        }
        let last = folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        last.unwrap_or_else(|| folder.to_string_lossy().into_owned())
    }
}

/// What one computer is asked.
struct Question {
    /// Its name, unless it is this one.
    machine: Option<String>,
    here: bool,
    roots: Vec<Root>,
    /// Terminals open in any window.
    panes: Vec<Uuid>,
    /// Its chats as last heard, for when it can't be reached.
    known: Arc<Vec<Chat>>,
    with_chats: bool,
}

struct Answer {
    rows: Vec<ChatRow>,
    chats: Arc<Vec<Chat>>,
    reached: bool,
    same: HashMap<Uuid, ConversationKey>,
}

fn ask(sources: &dyn Sources, question: Question) -> Answer {
    let folder = match question.roots.first() {
        Some(root) if !question.here => root.folder.clone(),
        _ => super::super::home::folder(),
    };
    let said = if question.with_chats {
        sources.host(&folder).chat(ChatRequest::List)
    } else {
        Ok(ChatAnswer::Chats { chats: Vec::new() })
    };
    let (chats, reached) = match said {
        Ok(ChatAnswer::Chats { chats }) => (Arc::new(chats), true),
        Ok(_) => (question.known, true),
        Err(error) => {
            log::debug!(
                "[chats] couldn't list the chats of {:?}: {error}",
                question.machine
            );
            (question.known, false)
        }
    };
    let terminals = if question.here {
        sources.terminals()
    } else {
        Vec::new()
    };
    let now = chrono::Utc::now().timestamp_millis();
    let places = Places::of(&question.roots, question.here || reached);
    let mut named: HashMap<PathBuf, String> = HashMap::new();
    let rows: Vec<ChatRow> = sources
        .merged(&chats, terminals, now)
        .into_iter()
        .map(|conversation| {
            let place = named
                .entry(conversation.folder.clone())
                .or_insert_with(|| places.name(&conversation.folder))
                .clone();
            ChatRow {
                conversation,
                place,
                machine: question.machine.clone(),
                offline: false,
                active: false,
            }
        })
        .collect();
    let by_session: HashMap<(&str, &str), ConversationKey> = rows
        .iter()
        .filter_map(|row| {
            let one = &row.conversation;
            Some(((one.agent.as_str(), one.session.as_deref()?), one.key))
        })
        .collect();
    let same = question
        .panes
        .into_iter()
        .filter_map(|pane| {
            let (agent, session) = sources.session_in(pane)?;
            Some((pane, *by_session.get(&(agent.as_str(), session.as_str()))?))
        })
        .collect();
    Answer {
        rows,
        chats,
        reached,
        same,
    }
}

/// `roots` by the computer they are on; this one always.
fn by_computer(roots: Vec<Root>) -> BTreeMap<ComputerId, Vec<Root>> {
    let mut found: BTreeMap<ComputerId, Vec<Root>> = BTreeMap::from([(None, Vec::new())]);
    for root in roots {
        let computer = crate::remote_fs::resolve(&root.folder).map(|there| there.machine_id);
        found.entry(computer).or_default().push(root);
    }
    found
}

fn note_used<'a>(rows: impl Iterator<Item = &'a Conversation>) {
    crate::agent::writer::note_used(rows.map(|row| (row.folder.clone(), row.agent.clone())));
}

/// `None`: the work ended without an answer.
pub(in crate::workspace) async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (answer, heard) = futures::channel::oneshot::channel();
    crate::bg::detach(move || {
        let _ = answer.send(work());
    });
    heard.await.ok()
}

impl WorkspaceView {
    /// Look at the list when the window comes forward, and every while.
    pub(crate) fn watch_chat_list(&mut self, ctx: &mut ViewContext<Self>) {
        let windows = WindowManager::handle(ctx);
        ctx.subscribe_to_model(&windows, |view, _, event, ctx| {
            let StateEvent::ValueChanged { current, previous } = event;
            let this = Some(ctx.window_id());
            if current.active_window == this && previous.active_window != this {
                view.chats_come_forward(ctx);
            }
        });
        self.refresh_chat_list(ctx);
        self.look_at_chats_later(ctx);
    }

    /// Which agent is used where, while the section is folded and lists
    /// nothing.
    fn look_who_works_where(&mut self, ctx: &mut ViewContext<Self>) {
        let sources = self.chat_list.reader.sources.clone();
        ctx.spawn(
            in_background(move || {
                let chats = match sources.host(&super::super::home::folder()).chat(ChatRequest::List) {
                    Ok(ChatAnswer::Chats { chats }) => chats,
                    _ => Vec::new(),
                };
                note_used(sources.merged(&chats, sources.terminals(), super::super::worktree_status::now_ms()).iter());
            }),
            |_, _, _| {},
        );
    }

    fn look_at_chats_later(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(Timer::after(LOOK_EVERY), |view, _, ctx| {
            if in_front(ctx) {
                view.name_new_workspaces(ctx);
                match view.left_panel_view.read(ctx, |panel, _| panel.chats_folded) {
                    true => view.look_who_works_where(ctx),
                    false => view.refresh_chat_list(ctx),
                }
            }
            view.look_at_chats_later(ctx);
        });
    }

    fn chats_come_forward(&mut self, ctx: &mut ViewContext<Self>) {
        let chats: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Chat(chat) => Some(chat.clone()),
                _ => None,
            })
            .collect();
        for chat in chats {
            chat.update(ctx, |chat, ctx| chat.window_came_forward(ctx));
        }
        self.sync_chat_list(ctx);
        self.refresh_chat_list(ctx);
    }

    /// [`Self::refresh_chat_list`] for callers that can't change the window.
    pub(super) fn refresh_chat_list_soon(&self, ctx: &mut ViewContext<Self>) {
        if !self.chat_list.reader.soon.replace(true) {
            ctx.spawn(async {}, |view, (), ctx| {
                view.chat_list.reader.soon.set(false);
                view.refresh_chat_list(ctx);
            });
        }
    }

    /// Something may have changed: read the list again soon.
    pub(crate) fn refresh_chat_list(&mut self, ctx: &mut ViewContext<Self>) {
        if self
            .left_panel_view
            .read(ctx, |panel, _| panel.chats_folded)
        {
            return;
        }
        let reader = &mut self.chat_list.reader;
        let asked = |computer: &Computer| computer.asked.is_some();
        if reader.finding || reader.computers.get(&None).is_some_and(asked) {
            reader.again = true;
            return;
        }
        reader.finding = true;
        let roots: Vec<Root> = self
            .workspaces
            .iter()
            .map(|workspace| &workspace.root)
            .chain(&self.open_project_roots)
            .map(|root| Root {
                folder: root.clone(),
                project: self.project_root_of(root),
            })
            .collect();
        ctx.spawn(
            in_background(move || by_computer(roots)),
            |view, found, ctx| {
                let found = found.unwrap_or_default();
                let reader = &mut view.chat_list.reader;
                reader.finding = false;
                reader.computers.retain(|id, _| found.contains_key(id));
                view.ask_computers(found, ctx);
            },
        );
    }

    fn ask_computers(
        &mut self,
        found: BTreeMap<ComputerId, Vec<Root>>,
        ctx: &mut ViewContext<Self>,
    ) {
        let panes: Vec<Uuid> = self
            .agent_panes(ctx)
            .into_iter()
            .map(|(_, _, pane)| pane)
            .collect();
        let names: HashMap<String, String> = {
            let machines = MachinesStore::handle(ctx);
            let machines = machines.as_ref(ctx);
            let ids = found.keys().flatten();
            ids.map(|id| {
                let name = machines
                    .machine(id)
                    .map_or_else(|| id.clone(), |machine| machine.name());
                (id.clone(), name)
            })
            .collect()
        };
        let with_chats = crate::chat::tab::enabled();
        let reader = &mut self.chat_list.reader;
        let limit = reader.limit;
        for (id, roots) in found {
            let computer = reader.computers.entry(id.clone()).or_default();
            if computer.asked.is_some() {
                computer.again = Some(roots);
                continue;
            }
            reader.clock += 1;
            let number = reader.clock;
            computer.asked = Some(number);
            let question = Question {
                machine: id.as_ref().and_then(|id| names.get(id).cloned()),
                here: id.is_none(),
                roots,
                panes: if id.is_none() {
                    panes.clone()
                } else {
                    Vec::new()
                },
                known: computer.chats.clone(),
                with_chats,
            };
            let (sources, answers) = (reader.sources.clone(), id.clone());
            ctx.spawn(
                in_background(move || ask(&*sources, question)),
                move |view, answer, ctx| view.computer_answered(answers, number, answer, ctx),
            );
            if id.is_some() {
                ctx.spawn(Timer::after(limit), move |view, _, ctx| {
                    view.computer_is_slow(&id, number, ctx)
                });
            }
        }
    }

    fn computer_answered(
        &mut self,
        id: ComputerId,
        number: u64,
        answer: Option<Answer>,
        ctx: &mut ViewContext<Self>,
    ) {
        let open: Vec<Uuid> = self
            .agent_panes(ctx)
            .into_iter()
            .map(|(_, _, pane)| pane)
            .collect();
        let reader = &mut self.chat_list.reader;
        let Some(computer) = reader
            .computers
            .get_mut(&id)
            .filter(|one| one.asked == Some(number))
        else {
            return;
        };
        computer.asked = None;
        let again = computer.again.take();
        // This computer asked again reads everything again; another computer
        // is only asked again itself, so the others aren't asked twice.
        let everything = id.is_none() && (std::mem::take(&mut reader.again) | again.is_some());
        if let Some(answer) = answer {
            // This computer is never away: its terminals are read either way.
            computer.offline = id.is_some() && !answer.reached;
            computer.rows = answer.rows;
            computer.chats = answer.chats;
            if id.is_none() {
                reader.same = answer.same;
                reader.resumed.retain(|pane, _| open.contains(pane));
                reader.stale.set(true);
            }
            if answer.reached {
                let held = reader.pending.len();
                reader.pending.retain(|act| {
                    act.computer != id || act.done_at.is_none_or(|done_at| done_at >= number)
                });
                if reader.pending.len() != held {
                    reader.stale.set(true);
                }
            }
        }
        reader.put_together();
        self.sync_chat_list(ctx);
        let folded = self
            .left_panel_view
            .read(ctx, |panel, _| panel.chats_folded);
        if everything {
            self.refresh_chat_list(ctx);
        } else if let Some(roots) = again.filter(|_| id.is_some() && !folded) {
            self.ask_computers(BTreeMap::from([(id, roots)]), ctx);
        }
    }

    fn computer_is_slow(&mut self, id: &ComputerId, number: u64, ctx: &mut ViewContext<Self>) {
        let reader = &mut self.chat_list.reader;
        let Some(computer) = reader
            .computers
            .get_mut(id)
            .filter(|one| one.asked == Some(number))
        else {
            return;
        };
        computer.offline = true;
        reader.put_together();
        self.sync_chat_list(ctx);
    }

    /// Every terminal pane of every window, this one's first.
    pub(super) fn agent_panes(&self, ctx: &ViewContext<Self>) -> Vec<(EntityId, WindowId, Uuid)> {
        let mut found = self.terminals_here(ctx.view_id(), ctx.window_id(), ctx);
        let windows: Vec<WindowId> = ctx.window_ids().collect();
        for window in windows
            .into_iter()
            .filter(|window| *window != ctx.window_id())
        {
            for view in ctx
                .views_of_type::<WorkspaceView>(window)
                .unwrap_or_default()
            {
                let id = view.id();
                found.extend(view.read(ctx, |view, ctx| view.terminals_here(id, window, ctx)));
            }
        }
        found
    }

    fn terminals_here(
        &self,
        view: EntityId,
        window: WindowId,
        ctx: &impl warpui::ReadView,
    ) -> Vec<(EntityId, WindowId, Uuid)> {
        self.surfaces()
            .flat_map(|(_, panes)| panes)
            .filter(|tab| matches!(tab.pane, WorkspacePane::Terminal(_)))
            .map(|tab| (view, window, tab.pane.pane_uuid(ctx)))
            .collect()
    }
}
