//! Chats in folders on an SSH machine: its own host service runs them, and
//! goes on when this computer is away. Here a machine's folder has a local
//! stand-in, so paths are changed both ways, and what is attached goes over
//! with the message.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dragent_host::agent_accounts::Selection;
use dragent_host::chat::{Chat, ChatAnswer, ChatEvent, ChatNews, ChatRequest, Entry, Tool};
use dragent_host::client::ChatFollow;
use dragent_host::development::{
    AccountProfileView, AccountsRequest, AccountsResponse, DevelopmentRequest, DevelopmentResponse,
};
use dragent_host::provider_accounts::Probe;
use dragent_host::HostClient;
use uuid::Uuid;

use super::link::{Host, LocalHost};
use crate::chat::composer::Account;
use crate::remote_fs;

/// Where attached files go in the machine's home folder.
const FILES: &str = ".dragent/chat-files";

/// The host that runs chats in `folder`.
pub fn host_of(folder: &Path) -> Arc<dyn Host> {
    match remote_fs::resolve(folder) {
        Some(at) => Arc::new(RemoteHost {
            machine: at.machine_id,
            cache: Mutex::new(None),
        }),
        None => Arc::new(LocalHost::default()),
    }
}

struct RemoteHost {
    machine: String,
    /// A machine's accounts and agents, asked for at most once a while:
    /// every agent's accounts share one answer.
    cache: Mutex<Option<(Instant, Accounts)>>,
}

/// What a machine has: its profiles, each agent's usual account, and the
/// agents installed.
#[derive(Clone)]
struct Accounts {
    profiles: Vec<AccountProfileView>,
    defaults: std::collections::BTreeMap<String, Selection>,
    installed: Vec<String>,
}

impl RemoteHost {
    /// Looked up each time: a machine that reconnects has another one.
    fn client(&self) -> Result<HostClient, String> {
        remote_fs::client(&self.machine)
    }

    fn ask_accounts(&self, request: AccountsRequest) -> Result<AccountsResponse, String> {
        match self.client()?.development(DevelopmentRequest::Accounts(request))? {
            DevelopmentResponse::Accounts(answer) => Ok(answer),
            _ => Err(crate::i18n::translate(
                "chat.tab.remote.unexpected",
                "The machine gave an answer that couldn't be read.",
            )),
        }
    }

    fn list(&self) -> Result<Accounts, String> {
        {
            let cache = self.cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((at, accounts)) = cache.as_ref() {
                if at.elapsed() < Duration::from_secs(15) {
                    return Ok(accounts.clone());
                }
            }
        }
        let fresh = match self.ask_accounts(AccountsRequest::List)? {
            AccountsResponse::List {
                profiles,
                defaults,
                installed,
                ..
            } => Accounts {
                profiles,
                defaults,
                installed,
            },
            _ => {
                return Err(crate::i18n::translate(
                    "chat.tab.remote.unexpected",
                    "The machine gave an answer that couldn't be read.",
                ))
            }
        };
        *self.cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((Instant::now(), fresh.clone()));
        Ok(fresh)
    }

    /// `file` as the machine knows it, copied there when it is from here.
    fn sent_file(&self, file: &Path) -> Result<PathBuf, String> {
        if let Some(at) = remote_fs::resolve(file) {
            return Ok(at.path.into());
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let failed = |why: String| {
            crate::i18n::translate_fmt(
                "chat.tab.remote.file-not-sent",
                "“{name}” couldn't be copied to the machine: {why}",
                &[("name", name.as_str()), ("why", why.as_str())],
            )
        };
        let home = remote_fs::home(&self.machine).ok_or_else(|| remote_fs::NOT_CONNECTED.to_string())?;
        let data = std::fs::read(file).map_err(|error| failed(error.to_string()))?;
        let folder = remote_fs::alias(&self.machine, &format!("{home}/{FILES}/{}", Uuid::new_v4()));
        remote_fs::create_dir_all(&folder).map_err(failed)?;
        // Names a stand-in can't hold would be refused.
        let there = folder.join(name.replace(['\\', ':', '/'], "-"));
        remote_fs::write(&there, &data).map_err(failed)?;
        remote_fs::resolve(&there)
            .map(|at| at.path.into())
            .ok_or_else(|| failed(String::new()))
    }

    fn outward(&self, request: &mut ChatRequest) -> Result<(), String> {
        match request {
            ChatRequest::Create(new) => {
                if let Some(at) = remote_fs::resolve(&new.folder) {
                    new.folder = at.path.into();
                }
            }
            ChatRequest::Send { files, .. } => {
                for file in files {
                    *file = self.sent_file(file)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn here(&self, path: &mut PathBuf) {
        *path = remote_fs::alias_remote_path(&self.machine, path);
    }

    fn name_here(&self, path: &mut String) {
        // Not every tool names a file by its whole path.
        if path.starts_with('/') {
            *path = remote_fs::alias(&self.machine, path).to_string_lossy().into_owned();
        }
    }

    fn chat_here(&self, chat: &mut Chat) {
        self.here(&mut chat.folder);
        for waiting in &mut chat.waiting {
            waiting.files.iter_mut().for_each(|file| self.here(file));
        }
    }

    fn tool_here(&self, tool: &mut Tool) {
        tool.files.iter_mut().for_each(|file| self.name_here(file));
        for change in &mut tool.changes {
            self.name_here(&mut change.path);
        }
    }

    fn entry_here(&self, entry: &mut Entry) {
        match &mut entry.event {
            ChatEvent::You { files, .. } => files.iter_mut().for_each(|file| self.here(file)),
            ChatEvent::Tool(tool) => self.tool_here(tool),
            ChatEvent::ToolUpdate {
                changes, images, ..
            } => {
                for change in changes {
                    self.name_here(&mut change.path);
                }
                images.iter_mut().for_each(|image| self.here(image));
            }
            ChatEvent::Asked(question) => {
                if let Some(tool) = &mut question.tool {
                    self.tool_here(tool);
                }
            }
            _ => {}
        }
    }
}

/// `found` names programs ("vibe-acp"); the picker names agents ("vibe").
fn found_by_agent(
    agents: &[String],
    found: &std::collections::HashMap<String, bool>,
) -> Vec<(String, bool)> {
    agents
        .iter()
        .map(|agent| {
            let program = dragent_acp::program_for(agent).unwrap_or(agent);
            (agent.clone(), found.get(program).copied().unwrap_or(false))
        })
        .collect()
}

impl Host for RemoteHost {
    fn chat(&self, mut request: ChatRequest) -> Result<ChatAnswer, String> {
        self.outward(&mut request)?;
        let mut answer = self.client()?.chat(request)?;
        match &mut answer {
            ChatAnswer::Done | ChatAnswer::Page { .. } | ChatAnswer::Link { .. } => {}
            ChatAnswer::Chat(chat) => self.chat_here(chat),
            ChatAnswer::Chats { chats } => chats.iter_mut().for_each(|chat| self.chat_here(chat)),
            ChatAnswer::Entries { entries, .. } => {
                entries.iter_mut().for_each(|entry| self.entry_here(entry))
            }
            ChatAnswer::Terminal(copy) => self.here(&mut copy.folder),
            ChatAnswer::Undoable { files } => {
                files.iter_mut().for_each(|file| self.name_here(&mut file.path))
            }
        }
        Ok(answer)
    }

    fn follow(
        &self,
        chat: Uuid,
        after: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        self.client()?.follow_chat(chat, after, follow, |mut news| {
            match &mut news {
                ChatNews::Entries { entries, .. } => {
                    entries.iter_mut().for_each(|entry| self.entry_here(entry))
                }
                ChatNews::Chat(chat) => self.chat_here(chat),
                ChatNews::Lagged { .. } => {}
            }
            on_news(news)
        })
    }

    fn lead(&self, team: &str, chat: &Chat, model: Option<&str>) -> Result<(), String> {
        crate::cli::team::set_lead(team, &chat.id.to_string(), &chat.agent, model)
    }

    fn account(&self, agent: &str, _folder: &Path) -> Result<String, String> {
        Ok(match self.list()?.defaults.get(agent) {
            Some(Selection::Profile(id)) => id.to_string(),
            _ => "system".into(),
        })
    }

    fn accounts(&self, agent: &str) -> Vec<Account> {
        let name = dragent_host::provider_accounts::provider_name(agent);
        let own = Account {
            id: "system".into(),
            name: format!("{name} · Default"),
            accent: None,
        };
        let mut profiles = self.list().map(|list| list.profiles).unwrap_or_default();
        profiles.retain(|profile| profile.provider == agent && profile.enabled);
        profiles.sort_by_key(|profile| profile.label.to_lowercase());
        let profiles = profiles.into_iter().map(|profile| Account {
            id: profile.id.to_string(),
            name: format!("{name} · {}", profile.label),
            accent: profile.accent,
        });
        std::iter::once(own).chain(profiles).collect()
    }

    fn installed(&self, agent: &str) -> bool {
        self.installed_many(&[agent.to_string()]).into_iter().next().map_or(true, |(_, found)| found)
    }

    fn installed_many(&self, agents: &[String]) -> Vec<(String, bool)> {
        let programs: Vec<String> = agents
            .iter()
            .map(|agent| dragent_acp::program_for(agent).unwrap_or(agent).to_string())
            .collect();
        let asked = self
            .client()
            .and_then(|client| client.development(DevelopmentRequest::Which { tools: programs }));
        match asked {
            Ok(DevelopmentResponse::Tools(found)) => {
                found_by_agent(agents, &found.into_iter().collect())
            }
            // Out of reach, it isn't known to be missing: the chat says it can't
            // be reached. (An older host closes on `Which`: same answer.)
            _ => agents.iter().map(|agent| (agent.clone(), true)).collect(),
        }
    }

    fn signed_in(&self, agent: &str, account: Option<Uuid>) -> Option<Probe> {
        let status = AccountsRequest::Status { provider: agent.into(), target: account };
        match self.ask_accounts(status) {
            Ok(AccountsResponse::Status(who)) => {
                Some(crate::workspace::provider_sign_in::probe_of(&who))
            }
            _ => None,
        }
    }

    fn lets_in(&self, agent: &str, account: Option<Uuid>, again: bool) -> Option<Probe> {
        let request = AccountsRequest::LetsIn { provider: agent.into(), target: account, again };
        match self.ask_accounts(request) {
            Ok(AccountsResponse::Status(who)) => Some(crate::workspace::provider_sign_in::probe_of(&who)),
            // An older host doesn't know the question. Its status proves
            // something only for the agents that answer it themselves.
            _ if ["claude", "codex", "cursor-agent"].contains(&agent) => self.signed_in(agent, account),
            _ => None,
        }
    }

    fn sign_in(&self, agent: &str, account: Option<Uuid>) -> Result<String, String> {
        let request = AccountsRequest::SignInCommand {
            provider: agent.into(),
            target: account,
        };
        match self.ask_accounts(request)? {
            AccountsResponse::SignInCommand { command, .. } => Ok(command),
            _ => Err(crate::i18n::translate(
                "chat.tab.remote.unexpected",
                "The machine gave an answer that couldn't be read.",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::{Access, FileChange, NewChat, ToolStatus};

    fn there() -> RemoteHost {
        RemoteHost {
            machine: "box-1".into(),
            cache: Mutex::new(None),
        }
    }

    #[test]
    fn a_folder_on_a_machine_is_named_as_the_machine_knows_it() {
        let folder = remote_fs::alias("box-1", "/home/me/app");
        let mut request = ChatRequest::Create(NewChat {
            workspace: None,
            folder: folder.clone(),
            agent: "claude".into(),
            account: "system".into(),
            model: None,
            effort: None,
            access: Access::Ask,
            fast: false,
            ultracode: false,
            in_terminal: None,
            secrets_closed: false,
        });
        there().outward(&mut request).unwrap();
        let ChatRequest::Create(new) = request else {
            unreachable!()
        };
        assert_eq!(new.folder, Path::new("/home/me/app"));
        let mut back = new.folder;
        there().here(&mut back);
        assert_eq!(back, folder);
    }

    #[test]
    fn files_the_agent_touched_open_from_the_machine() {
        let mut entry = Entry {
            seq: 1,
            at_ms: 0,
            turn: 1,
            event: ChatEvent::Tool(Tool {
                id: "t".into(),
                title: "Edit".into(),
                kind: "edit".into(),
                status: ToolStatus::Done,
                name: "Edit".into(),
                files: vec!["/home/me/app/a.rs".into(), "b.rs".into()],
                changes: vec![FileChange {
                    path: "/home/me/app/a.rs".into(),
                    diff: String::new(),
                }],
                parent: None,
                input: None,
            }),
        };
        there().entry_here(&mut entry);
        let ChatEvent::Tool(tool) = entry.event else {
            unreachable!()
        };
        let a = remote_fs::alias("box-1", "/home/me/app/a.rs").to_string_lossy().into_owned();
        assert_eq!(tool.files, [a.clone(), "b.rs".to_string()]);
        assert_eq!(tool.changes[0].path, a);
    }

    #[test]
    fn a_machines_answer_names_programs_not_agents() {
        let found: std::collections::HashMap<String, bool> =
            [("vibe-acp".to_string(), true), ("claude".to_string(), false)]
                .into_iter()
                .collect();
        assert_eq!(
            found_by_agent(&["vibe".into(), "claude".into(), "grok".into()], &found),
            [("vibe".into(), true), ("claude".into(), false), ("grok".into(), false)]
        );
        // Out of reach: nothing is known to be missing.
        assert_eq!(
            there().installed_many(&["vibe".into()]),
            [("vibe".to_string(), true)]
        );
    }

    #[test]
    fn a_machine_out_of_reach_says_so_and_sends_nothing() {
        let error = there().chat(ChatRequest::List).unwrap_err();
        assert_eq!(error, remote_fs::NOT_CONNECTED);
        assert!(there().installed("claude"));
    }
}
