//! What a workspace and its branch are called: the agent at work there says,
//! once the person said what the work is. Until then it is "New work", and a
//! name the person typed is never changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use dragent_host::agent_transcript::{self, Extent, Row};
use dragent_host::chat::{ChatAnswer, ChatEvent, ChatRequest, Entry};
use dragent_host::chat_service::aside::{ask, Aside};
use dragent_host::chat_service::InstalledAgents;
use dragent_host::conversations::{self, Conversation, ConversationKey};
use dragent_host::naming::{self, Answer, Names, Said, NOTHING_SAID};
use uuid::Uuid;
use warpui::ViewContext;

use super::action::PromptAgent;
use super::project_workspace_creation::{self as creation, name_with_cli, WorkspaceNames};
use super::view::WorkspaceView;
use super::ErrorNotice;
use crate::agent::terminal_helper::masked;
use crate::agent::writer;
use crate::chat::tab::link::host_of;
use crate::i18n::translate;

/// Requests spent on a workspace whose messages stay unclear.
const MOST_TRIES: u8 = 5;
/// Entries of a chat that are looked at.
const MOST_ENTRIES: usize = 1_000;

/// How far the naming of the workspaces is, by their folder.
#[derive(Default)]
struct Trying {
    seen: HashMap<PathBuf, Tried>,
    /// Being named anew, because the person asked.
    now: HashSet<PathBuf>,
    looking: bool,
}

#[derive(Clone, Copy, Default)]
struct Tried {
    updated_at_ms: i64,
    messages: usize,
    times: u8,
}

fn trying() -> MutexGuard<'static, Trying> {
    static TRYING: LazyLock<Mutex<Trying>> = LazyLock::new(Mutex::default);
    TRYING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a workspace is called before anyone knows what it is about.
pub(super) fn new_work() -> String {
    translate("workspace.project_workspace_creation.new-work", "New work")
}

fn has_no_name(title: &str) -> bool {
    title == "New work" || title == new_work()
}

/// The branch of such a workspace.
pub(super) fn new_branch() -> String {
    let suffix = Uuid::new_v4().simple().to_string();
    format!("new-work-{}", &suffix[..6])
}

/// `branch` was made by [`new_branch`], with any prefix or number.
fn is_new_branch(branch: &str) -> bool {
    let name = branch.rsplit('/').next().unwrap_or(branch).to_lowercase();
    name.strip_prefix("new-work-").is_some_and(|rest| {
        let (suffix, number) = rest.split_once('-').unwrap_or((rest, "2"));
        suffix.len() == 6
            && suffix.chars().all(|c| c.is_ascii_hexdigit())
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
    })
}

/// Asks `agent` what `said` in `folder` is to be called; for Dragent's own
/// agent, the one that writes there. Waits: background threads only.
fn names(said: Said, agent: PromptAgent, folder: &Path) -> Result<Answer, String> {
    if !said.is_enough() {
        return Ok(Answer::Unclear);
    }
    let writer = match agent {
        PromptAgent::Dragent => match writer::who(folder) {
            writer::Who::Ready(writer) => writer,
            other => return Err(other.refusal().unwrap_or_default()),
        },
        agent => writer::small(agent),
    };
    let question = said.without(|text| masked(text, folder)).question(true);
    let key = writer.agent.command_key();
    let answer = if dragent_acp::agents::is_chat_agent(key) {
        let account = host_of(folder).account(key, folder).unwrap_or_else(|_| "system".to_string());
        ask(&InstalledAgents, &Aside::quick(key, &account, writer.model, question))?
    } else {
        name_with_cli(&question, agent).ok_or("it gave no name")?
    };
    naming::read(&answer).ok_or_else(|| "it gave no name".to_string())
}

fn project_of(folder: &Path) -> Option<String> {
    let project = super::project_naming::known_sidebar_project_root(folder);
    Some(super::project_naming::sidebar_project_label(&project))
}

/// [`names`] for a workspace that starts with `prompt`.
pub(super) async fn names_for(prompt: &str, agent: PromptAgent, folder: &Path) -> Option<Answer> {
    let said = Said { person: vec![prompt.to_string()], project: project_of(folder), ..Said::default() };
    let folder = folder.to_path_buf();
    let answer = tokio::task::spawn_blocking(move || names(said, agent, &folder)).await.ok()?;
    answer.inspect_err(|why| log::info!("[workspace] {} gave no name: {why}", agent.label())).ok()
}

/// The branch `names` asks for, as Settings shapes it.
pub(super) fn shaped(names: Names) -> WorkspaceNames {
    let branch = names.branch.as_deref().and_then(creation::clean_branch);
    let branch = branch.or_else(|| creation::clean_branch(&names.title)).unwrap_or_else(new_branch);
    WorkspaceNames { title: names.title, branch: crate::settings::git_consumers::final_branch_name(&branch) }
}

/// Give the workspace in `root` its names: its branch while it is still
/// `from`, and the title of the team led there.
pub(super) fn carry_out(root: &Path, from: &str, team: Option<String>, names: &WorkspaceNames) {
    if let Err(reason) = creation::rename_worktree_branch(root, from, &names.branch) {
        log::info!("[workspace] keeping branch name: {reason}");
    }
    let Some(team) = team else {
        return;
    };
    let title = dragent_host::team::TeamRequest::SetTitle { team, title: names.title.clone() };
    if let Err(error) = dragent_host::HostClient::ensure_host().and_then(|client| client.team(title)) {
        log::info!("[workspace] keeping the team's title: {error}");
    }
}

// ── What was said ──

fn said_in_chat(entries: Vec<Entry>) -> Said {
    let mut said = Said::default();
    let mut turn = None;
    for entry in entries {
        match entry.event {
            ChatEvent::You { text, .. } => said.person.push(dragent_host::chat::own_words(&text).to_string()),
            ChatEvent::Text { text, .. } => {
                match said.agent.last_mut().filter(|_| turn == Some(entry.turn)) {
                    Some(answer) => *answer += &text,
                    None => said.agent.push(text),
                }
                turn = Some(entry.turn);
            }
            _ => {}
        }
    }
    said
}

fn said_in_terminal(rows: Vec<Row>) -> Said {
    let mut said = Said::default();
    for row in rows {
        match row.role {
            "user" => said.person.push(row.text),
            "assistant" => said.agent.push(row.text),
            _ => {}
        }
    }
    said
}

/// What was said in `conversation`. Reads the disk or asks its computer.
fn said_in(conversation: &Conversation) -> Result<Said, String> {
    let said = match conversation.key {
        ConversationKey::Chat(chat) => {
            let read = ChatRequest::Read { chat, before: None, limit: MOST_ENTRIES };
            match host_of(&conversation.folder).chat(read)? {
                ChatAnswer::Entries { entries, .. } => said_in_chat(entries),
                _ => return Err("it said something else".into()),
            }
        }
        ConversationKey::Terminal(pane) => {
            let record = dragent_host::agent_sessions::load(pane).ok_or("its record is gone")?;
            let source = agent_transcript::source(&record).ok_or("its conversation wasn't found")?;
            said_in_terminal(agent_transcript::read_source(&source, Extent::Full).map_err(|error| error.to_string())?)
        }
    };
    Ok(Said { project: project_of(&conversation.folder), ..said })
}

/// The conversations held in `root`, the newest first.
fn held_in(root: &Path) -> Vec<Conversation> {
    let chats = match host_of(root).chat(ChatRequest::List) {
        Ok(ChatAnswer::Chats { chats }) => chats,
        _ => Vec::new(),
    };
    let now = super::worktree_status::now_ms();
    let mut held = conversations::merged(&chats, conversations::terminal_conversations(), now);
    held.retain(|one| one.folder.starts_with(root));
    held
}

/// No other agent is told what was said to this one.
fn agent_of(conversation: &Conversation) -> Result<PromptAgent, String> {
    let known = crate::automations::executor::prompt_agent(&conversation.agent);
    known.ok_or_else(|| format!("{} can't be asked", conversation.agent))
}

/// A name for the terminal agent's conversation in `row`, from all that was
/// said in it. Waits for its agent.
pub(super) fn name_terminal(row: &Conversation) -> Result<String, String> {
    let said = Said { title: Some(row.title.clone()), ..said_in(row)? };
    match names(said, agent_of(row)?, &row.folder)? {
        Answer::Names(names) => Ok(names.title),
        Answer::Unclear => Err(NOTHING_SAID.to_string()),
    }
}

/// Names for the workspace in `root` from its newest conversation that says
/// what it is about. `title`: it has one, and the person wants another.
fn names_from_talk(root: &Path, title: Option<String>) -> Result<WorkspaceNames, String> {
    for conversation in held_in(root) {
        let Ok(said) = said_in(&conversation) else {
            continue;
        };
        if said.is_enough() {
            return match names(Said { title, ..said }, agent_of(&conversation)?, root)? {
                Answer::Names(names) => Ok(shaped(names)),
                Answer::Unclear => Err(NOTHING_SAID.to_string()),
            };
        }
    }
    Err(NOTHING_SAID.to_string())
}

/// The person said something in `root` that wasn't looked at yet, and it is
/// worth asking about.
fn news_in(root: &Path) -> bool {
    let Some(newest) = held_in(root).into_iter().next() else {
        return false;
    };
    let before = trying().seen.get(root).copied().unwrap_or_default();
    if before.updated_at_ms == newest.updated_at_ms || before.times >= MOST_TRIES {
        return false;
    }
    let said = said_in(&newest).unwrap_or_default();
    let news = said.is_enough() && said.person.len() != before.messages;
    let now = Tried {
        updated_at_ms: newest.updated_at_ms,
        messages: said.person.len(),
        times: before.times + u8::from(news),
    };
    trying().seen.insert(root.to_path_buf(), now);
    news
}

/// Renames the branch only while it is one nobody named.
fn rename_new_branch(root: &Path, names: &WorkspaceNames) {
    let branch = super::project_naming::local_branch_name(root);
    if let Some(branch) = branch.filter(|branch| is_new_branch(branch)) {
        carry_out(root, &branch, None, names);
    }
}

/// "Naming…" in place of `title`, while the person waits for another.
pub(super) fn shown_title(root: &Path, title: &str) -> String {
    match trying().now.contains(root) {
        true => being_named(),
        false => title.to_string(),
    }
}

pub(super) fn being_named() -> String {
    translate("workspace.naming.being-named", "Naming…")
}

impl WorkspaceView {
    /// Look whether a workspace that is still "New work" can be named now.
    pub(super) fn name_new_workspaces(&mut self, ctx: &mut ViewContext<Self>) {
        let unnamed = self.workspaces.iter().filter(|workspace| has_no_name(&workspace.title));
        let roots: Vec<PathBuf> = unnamed.map(|workspace| workspace.root.clone()).collect();
        if roots.is_empty() || std::mem::replace(&mut trying().looking, true) {
            return;
        }
        let look = super::chat_list::in_background(move || {
            let mut named = Vec::new();
            for root in roots.into_iter().filter(|root| news_in(root)) {
                match names_from_talk(&root, None) {
                    Ok(names) => {
                        rename_new_branch(&root, &names);
                        named.push((root, names.title));
                    }
                    Err(why) => log::info!("[workspace] {} stays unnamed: {why}", root.display()),
                }
            }
            named
        });
        ctx.spawn(look, |view, named, ctx| {
            trying().looking = false;
            for (root, title) in named.unwrap_or_default() {
                view.workspace_named(&root, title, |held| has_no_name(held), ctx);
            }
        });
    }

    /// "Regenerate title": name the workspace in `root` anew.
    pub(super) fn name_workspace_again(&mut self, root: &Path, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.workspaces.iter().find(|workspace| workspace.root == root) else {
            return;
        };
        if !trying().now.insert(root.to_path_buf()) {
            return;
        }
        let (root, title) = (root.to_path_buf(), workspace.title.clone());
        self.sync_left_panel(ctx);
        let (folder, shown) = (root.clone(), title.clone());
        let work = super::chat_list::in_background(move || {
            let names = names_from_talk(&folder, Some(shown).filter(|title| !has_no_name(title)))?;
            rename_new_branch(&folder, &names);
            Ok::<_, String>(names.title)
        });
        ctx.spawn(work, move |view, named, ctx| {
            trying().now.remove(&root);
            match named.unwrap_or_else(|| Err("it was never asked".into())) {
                // Not over a name typed meanwhile.
                Ok(new) => view.workspace_named(&root, new, |held| held == title, ctx),
                Err(why) => {
                    log::warn!("[workspace] {} got no new title: {why}", root.display());
                    view.show_error_notice(ErrorNotice::AgentChat, refusal(&title, &why), ctx);
                }
            }
            view.sync_left_panel(ctx);
        });
    }

    /// The workspace in `root` is called `title` now, unless the one it has
    /// isn't to be replaced.
    pub(super) fn workspace_named(
        &mut self,
        root: &Path,
        title: String,
        replaced: impl Fn(&str) -> bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let root = root.canonicalize().unwrap_or(root.to_path_buf());
        // A linked worktree's HEAD lives in the main repository's `.git`, outside
        // what a pane's file watcher sees, so a rename has to be announced.
        self.on_branch_changed(&root, None, None, ctx);
        let Some(workspace) = self.workspaces.iter_mut().find(|workspace| workspace.root == root) else {
            return;
        };
        if !replaced(&workspace.title) {
            return;
        }
        workspace.title = title;
        let record = workspace.clone();
        self.persistence_writer.send(dragent_persistence::ModelEvent::RecordLocalWorkspace(record));
        self.sync_left_panel(ctx);
        self.sync_window_title(ctx);
        self.save_session(ctx);
        ctx.notify();
    }
}

/// Why "`title`" wasn't named anew, for the person.
pub(super) fn refusal(title: &str, why: &str) -> String {
    if why.contains(NOTHING_SAID) {
        return translate(
            "workspace.naming.nothing-said",
            "Nothing here says what the work is yet. Write to the agent what you want, then try again.",
        );
    }
    crate::i18n::translate_fmt(
        "workspace.naming.not-named",
        "“{title}” couldn't be given a new title. Try again in a moment.",
        &[("title", title)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_branch_nobody_named_is_new() {
        for branch in ["new-work-c70cea", "emma/new-work-c70cea", "new-work-c70cea-2"] {
            assert!(is_new_branch(branch), "{branch}");
        }
        assert!(is_new_branch(&new_branch()));
        for branch in ["main", "new-work-flow", "new-work-c70ceax", "new-work-c70cea-b", "add-new-work-c70cea"] {
            assert!(!is_new_branch(branch), "{branch}");
        }
        assert!(has_no_name("New work") && !has_no_name("New work on totals"));
    }

    #[test]
    fn a_terminals_conversation_is_read_like_a_chat() {
        let row = |role, text: &str| Row::new(String::new(), role, text.into());
        let said = said_in_terminal(vec![row("user", "hey"), row("tool", "ls"), row("assistant", "Hello."), row("user", "Fix it")]);
        assert_eq!((said.person, said.agent), (vec!["hey".into(), "Fix it".into()], vec!["Hello.".into()]));
    }

    #[test]
    fn a_name_without_a_branch_makes_its_own() {
        let names = |title: &str, branch: Option<&str>| Names { title: title.into(), branch: branch.map(str::to_string) };
        let branch = |title: &str, branch: Option<&str>| {
            let made = shaped(names(title, branch)).branch;
            made.rsplit('/').next().unwrap().to_string()
        };
        assert_eq!(branch("Fix totals", Some("Fix invoice totals")), "fix-invoice-totals");
        assert_eq!(branch("Fix totals", None), "fix-totals");
        assert!(is_new_branch(&branch("修复总计", None)));
    }

    /// With the agent `CHAT_LIVE` names, signed in on this machine.
    #[test]
    #[ignore = "talks to a real agent"]
    fn a_real_agent_names_the_work() {
        let agent = std::env::var("CHAT_LIVE").unwrap();
        let agent = PromptAgent::ALL.into_iter().find(|one| one.command_key() == agent).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let said = |person: &str| Said { person: vec![person.into()], project: Some("shop".into()), ..Said::default() };
        assert_eq!(names(said("hey"), agent, folder.path()), Ok(Answer::Unclear));
        let since = std::time::Instant::now();
        eprintln!("RESULT vague {:?} {:?}", names(said("fix this"), agent, folder.path()), since.elapsed());
        let since = std::time::Instant::now();
        let request = "hey, the totals on invoices are off by a cent when there is a discount. find out why, fix it and open a PR";
        let Ok(Answer::Names(names)) = names(said(request), agent, folder.path()) else { panic!("names") };
        eprintln!("RESULT {:?} {:?}", shaped(names), since.elapsed());
    }
}
