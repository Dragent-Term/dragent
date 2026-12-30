//! From a chat to a terminal agent and back.
//!
//! To a terminal goes a copy: the agent's own session is copied by the agent
//! itself, and what that session doesn't know is told in words. The chat
//! stays as it is. From a terminal the conversation itself comes: the chat
//! goes on in the same session, so the terminal's agent has to be gone first.

use super::named::title_of;
use super::*;
use crate::agent_accounts::Selection;
use crate::agent_sessions::{self, AgentSession};
use crate::agent_transcript::{self, Row};
use crate::chat::{FromTerminal, TerminalCopy, Tool, ToolStatus, FROM_TERMINAL};

const BUSY: &str = "Wait for the agent to finish, or stop it first.";
const NOTHING_SAID: &str = "Nothing was said in this conversation yet.";
/// The told text is one argument of a command, and those are limited: to
/// 128 KB on Linux, and to 32,767 characters for all of them on Windows.
const MOST_TOLD: usize = if cfg!(windows) { 24_000 } else { 120_000 };
/// Told texts in the chat's folder, read once when the agent starts.
const TOLD_DIR: &str = "to-terminal";
/// So that the agent doesn't start working on what it is only told.
const THEN_WAIT: &str = "The conversation goes on here, in a terminal. Do nothing yet: say in \
one short line that you are ready, and wait for the next message.";

/// Agents that can start in a copy of one of their sessions.
fn copies_sessions(agent: &str) -> bool {
    matches!(agent, "claude" | "codex" | "opencode")
}

/// What a terminal agent starts from.
struct Start {
    copy_of: Option<String>,
    told: Option<String>,
}

fn told(entries: &[Entry], after: u64, heading: &str) -> Option<String> {
    // The limit counts characters, a command's counts bytes.
    let mut limit = MOST_TOLD;
    loop {
        let (text, _) = retell::tell_after(entries, after, limit, heading)?;
        if text.len() <= MOST_TOLD || limit < 2_000 {
            return Some(text);
        }
        limit /= 2;
    }
}

fn start_for(saved: &Saved, entries: &[Entry], agent: &str, account: &str) -> Start {
    let words = || Start {
        copy_of: None,
        told: told(entries, 0, retell::OPENING),
    };
    if !copies_sessions(agent) {
        return words();
    }
    let chat = &saved.chat;
    if agent == chat.agent && account == chat.account {
        // Gone back in, or never given the last message: the session doesn't
        // stand where the chat does.
        let stands = saved.start_from.is_none() && saved.undelivered.is_none();
        let Some(session) = chat.session.clone().filter(|_| stands) else {
            return words();
        };
        // Back in the chat, but not told yet what happened meanwhile.
        let told = saved.opening.as_ref().and_then(|_| {
            let left = saved.left.iter().find(|left| left.session == session)?;
            told(entries, left.seq, retell::RETURNING)
        });
        return Start {
            copy_of: Some(session),
            told,
        };
    }
    match saved
        .left
        .iter()
        .find(|left| left.agent == agent && left.account == account)
    {
        Some(left) => Start {
            copy_of: Some(left.session.clone()),
            told: told(entries, left.seq, retell::RETURNING),
        },
        None => words(),
    }
}

impl LiveChat {
    /// What `agent` (the chat's own when `None`) needs to go on with a copy
    /// of this chat in a terminal.
    pub fn to_terminal(&self, agent: Option<String>) -> Result<TerminalCopy, String> {
        self.settle();
        if !self.is_quiet() {
            return Err(BUSY.into());
        }
        let entries = self.whole_log()?;
        if !retell::has_conversation(&entries) {
            return Err(NOTHING_SAID.into());
        }
        let (saved, folder) = {
            let inner = self.lock();
            (inner.saved.clone(), inner.folder.clone())
        };
        let chat = &saved.chat;
        let own = agent.as_ref().is_none_or(|agent| *agent == chat.agent);
        let agent = agent.unwrap_or_else(|| chat.agent.clone());
        // An earlier agent goes on in the account it had here.
        let account = match own {
            true => chat.account.clone(),
            false => saved
                .left
                .iter()
                .rfind(|left| left.agent == agent)
                .map_or_else(|| "system".to_string(), |left| left.account.clone()),
        };
        let start = start_for(&saved, &entries, &agent, &account);
        let told = match start.told {
            Some(text) => Some(write_told(&folder, &format!("{text}\n\n{THEN_WAIT}"))?),
            None => None,
        };
        Ok(TerminalCopy {
            model: chat.model.clone().filter(|_| own),
            effort: chat.effort.clone().filter(|_| own),
            access: chat.access,
            folder: chat.folder.clone(),
            title: chat.title.clone(),
            copy_of: start.copy_of,
            told,
            agent,
            account,
        })
    }

    /// A chat that goes on with the conversation of the agent in terminal
    /// `from.pane`, or an empty one when nothing was said there. `taken` names the chat a session is already open in.
    pub fn from_terminal(
        chats: &Path,
        from: FromTerminal,
        taken: impl Fn(&str) -> Option<String>,
        starter: Arc<dyn StartAgent>,
    ) -> Result<Arc<Self>, String> {
        let record = agent_sessions::load(from.pane)
            .filter(|record| record.conversation_id.as_deref().unwrap_or_default() == from.session)
            .ok_or("The agent in this terminal changed. Try again.")?;
        if dragent_acp::driver_for(&record.provider).is_none() {
            return Err(format!(
                "{} can't be used in an agent chat.",
                name(&record.provider)
            ));
        }
        if let Some(title) = taken(&from.session) {
            return Err(format!(
                "This conversation is already open in the chat “{title}”."
            ));
        }
        let rows = agent_transcript::source(&record)
            .and_then(|source| agent_transcript::read_whole(&source).ok());
        // Some agents save their session as they open, before anything is
        // said. Only what was said and can't be read is worth waiting for.
        let unread = rows.is_none() && record.used;
        let entries = entries_of(&rows.unwrap_or_default(), now_ms());
        if unread {
            return Err(format!(
                "{} hasn't saved this conversation yet. Try again after its first reply.",
                name(&record.provider)
            ));
        }
        let new = NewChat {
            workspace: from.workspace,
            folder: record.cwd.clone(),
            agent: record.provider.clone(),
            account: account_of(&record),
            model: from.model,
            effort: from.effort,
            access: from.access,
            fast: false,
            ultracode: false,
            in_terminal: None,
            secrets_closed: false,
        };
        let chat = Self::create(chats, new, starter)?;
        // Nothing said yet: a new chat, set up as the terminal was.
        let filled = match retell::has_conversation(&entries) {
            true => chat.fill(&entries, from.session),
            false => Ok(()),
        };
        if let Err(error) = filled {
            let _ = chat.delete();
            return Err(format!("Couldn't save the chat: {error}"));
        }
        // Listed as this chat from here on, whichever session it goes on in.
        if let Err(error) = crate::conversations::remove_terminal(from.pane) {
            log::warn!("[chat] a terminal's row stays listed: {error}");
        }
        Ok(chat)
    }

    fn fill(&self, entries: &[Entry], session: String) -> Result<(), String> {
        let mut inner = self.lock();
        let turn = {
            let log = inner.log()?;
            log.copy(entries).map_err(|error| error.to_string())?;
            log.newest_turn()
        };
        let title = entries.iter().find_map(|entry| match &entry.event {
            ChatEvent::You { text, .. } => Some(title_of(persons_words(text))),
            _ => None,
        });
        inner.saved.from_terminal = turn;
        inner.saved.chat.session = Some(session);
        inner.saved.chat.title = title.unwrap_or_default();
        if !inner.record(
            turn,
            vec![ChatEvent::Notice {
                text: FROM_TERMINAL.into(),
            }],
        ) {
            return Err(CHAT_GONE.into());
        }
        inner.changed();
        Ok(())
    }
}

/// A conversation that came out of a chat begins with what its agent was
/// told: the first thing the person said in it.
fn persons_words(text: &str) -> &str {
    let told = text.starts_with(retell::OPENING) || text.starts_with(retell::RETURNING);
    let first = || text.lines().find_map(|line| line.strip_prefix("User: "));
    told.then(first).flatten().unwrap_or(text)
}

fn account_of(record: &AgentSession) -> String {
    match record.account.as_ref().map(|binding| &binding.selection) {
        Some(Selection::Profile(id)) => id.to_string(),
        _ => "system".into(),
    }
}

/// Only the person can read it, and it goes with the chat.
fn write_told(folder: &Path, text: &str) -> Result<PathBuf, String> {
    let dir = folder.join(TOLD_DIR);
    let path = dir.join(format!("{}.md", Uuid::new_v4().simple()));
    store::private_dir(&dir)
        .and_then(|()| store::write_private(&path, text.as_bytes()))
        .map_err(|error| format!("Couldn't save the chat: {error}"))?;
    Ok(path)
}

/// `read`, `edit`… for a tool by the name its agent gives it.
fn kind_of(tool: &str) -> &'static str {
    let tool = tool.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| tool.contains(word));
    if has(&["fetch", "web"]) {
        "fetch"
    } else if has(&["edit", "write", "patch", "replace"]) {
        "edit"
    } else if has(&["grep", "glob", "search", "find"]) {
        "search"
    } else if has(&["bash", "shell", "exec", "command", "terminal"]) {
        "execute"
    } else if has(&["read", "view", "cat"]) {
        "read"
    } else {
        "other"
    }
}

/// A conversation read from an agent's own record, as a chat's entries.
fn entries_of(rows: &[Row], now: i64) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let (mut turn, mut open, mut at) =
        (0, false, rows.iter().find_map(|row| row.at).unwrap_or(now));
    let mut add = |turn: u64, at: i64, event: ChatEvent| {
        entries.push(Entry {
            seq: entries.len() as u64 + 1,
            at_ms: at,
            turn,
            event,
        });
    };
    for row in rows {
        let started = row.at.unwrap_or(at);
        if row.role == "user" || !open {
            if open {
                add(
                    turn,
                    at,
                    ChatEvent::TurnEnded {
                        end: TurnEnd::Finished,
                    },
                );
            }
            turn += 1;
            open = true;
            if row.role == "user" {
                let (id, text) = (Uuid::new_v4(), row.text.clone());
                add(
                    turn,
                    started,
                    ChatEvent::You {
                        id,
                        text,
                        files: Vec::new(),
                        steered: false,
                        from: None,
                    },
                );
            }
            add(turn, started, ChatEvent::TurnStarted);
        }
        at = started;
        let event = match row.role {
            "user" => continue,
            "assistant" => ChatEvent::Text {
                reply: format!("terminal-{}", row.id),
                text: row.text.clone(),
            },
            _ => {
                let tool = row.tool.clone().unwrap_or_default();
                ChatEvent::Tool(Tool {
                    id: format!("terminal-{}", row.id),
                    title: row.text.clone(),
                    kind: kind_of(&tool).into(),
                    status: if row.error {
                        ToolStatus::Failed
                    } else {
                        ToolStatus::Done
                    },
                    name: tool,
                    files: row.path.iter().cloned().collect(),
                    changes: Vec::new(),
                    parent: None,
                    input: None,
                })
            }
        };
        add(turn, at, event);
    }
    if open {
        add(
            turn,
            at,
            ChatEvent::TurnEnded {
                end: TurnEnd::Finished,
            },
        );
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(role: &'static str, text: &str) -> Row {
        Row::new(format!("{role}-{text}"), role, text.into())
    }

    #[test]
    fn each_message_of_the_person_begins_a_turn_and_every_turn_ends() {
        let mut tool = row("tool", "ls");
        (tool.tool, tool.error) = (Some("Bash".into()), true);
        let rows = [
            row("user", "one"),
            tool,
            row("assistant", "done"),
            row("user", "two"),
        ];
        let entries = entries_of(&rows, 5);
        let turns: Vec<u64> = entries.iter().map(|entry| entry.turn).collect();
        assert_eq!(turns, [1, 1, 1, 1, 1, 2, 2, 2]);
        assert!(entries
            .iter()
            .zip(1..)
            .all(|(entry, seq)| entry.seq == seq && entry.at_ms == 5));
        assert!(matches!(&entries[2].event, ChatEvent::Tool(tool)
            if tool.kind == "execute" && tool.status == ToolStatus::Failed));
        let ends = entries
            .iter()
            .filter(|entry| matches!(entry.event, ChatEvent::TurnEnded { .. }));
        assert_eq!(ends.count(), 2);
        assert!(entries_of(&[], 5).is_empty());
    }

    #[test]
    fn what_is_told_fits_in_a_command() {
        let text = "né".repeat(MOST_TOLD);
        let entries = entries_of(
            &[
                row("user", "first"),
                row("assistant", &text),
                row("user", "last"),
            ],
            0,
        );
        let told = told(&entries, 0, retell::OPENING).unwrap();
        assert!(told.len() <= MOST_TOLD, "{}", told.len());
        assert!(told.contains("last"));
    }

    #[test]
    fn a_title_is_never_what_the_agent_was_told() {
        let entries = entries_of(&[row("user", "Fix the menu"), row("assistant", "ok")], 0);
        let told = told(&entries, 0, retell::RETURNING).unwrap();
        assert_eq!(persons_words(&told), "Fix the menu");
        assert_eq!(persons_words("User: hello"), "User: hello");
    }
}
