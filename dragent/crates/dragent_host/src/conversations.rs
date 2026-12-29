//! Every conversation with an agent, in one list: chats, and agents working in
//! terminals.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use uuid::Uuid;

use crate::chat::{Chat, ChatState};
use crate::now::Now;

#[cfg(not(target_family = "wasm"))]
mod terminals;
#[cfg(not(target_family = "wasm"))]
pub use terminals::{remove_terminal, rename_terminal, set_terminal_done, terminal_conversations};

/// Unused for this long, a conversation counts as done.
const DONE_AFTER_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Which conversation a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConversationKey {
    Chat(Uuid),
    /// The agent of this terminal pane, open or closed.
    Terminal(Uuid),
}

/// What a row says about its agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Quiet,
    Working,
    NeedsYou,
    /// Ended badly, and not looked at since.
    Failed,
    /// Finished, and not looked at since.
    Unread,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conversation {
    pub key: ConversationKey,
    /// CLI name: "claude", or `custom:<slug>`.
    pub agent: String,
    /// "system", or an account profile's id.
    pub account: String,
    /// The agent's own id for it.
    pub session: Option<String>,
    /// Empty when it has no name yet.
    pub title: String,
    pub folder: PathBuf,
    pub updated_at_ms: i64,
    pub mark: Mark,
    pub done: bool,
    pub snoozed_until_ms: Option<i64>,
    /// Means something only while it works or needs the person.
    pub now: Now,
}

/// Whether one nobody put away is done by its age. `kept_at_ms`: when the
/// person last took it out of Done.
fn done_by_age(mark: Mark, updated_at_ms: i64, kept_at_ms: Option<i64>, now_ms: i64) -> bool {
    let used = updated_at_ms.max(kept_at_ms.unwrap_or(i64::MIN));
    mark == Mark::Quiet && now_ms.saturating_sub(used) >= DONE_AFTER_MS
}

fn mark_of(chat: &Chat) -> Mark {
    let more = &chat.more;
    match chat.state {
        ChatState::Starting | ChatState::Working => Mark::Working,
        ChatState::NeedsYou | ChatState::NeedsSignIn => Mark::NeedsYou,
        ChatState::Idle | ChatState::Interrupted | ChatState::NotInstalled => {
            match more.ended_seq > more.seen_seq {
                true if more.ended_badly => Mark::Failed,
                true => Mark::Unread,
                false => Mark::Quiet,
            }
        }
    }
}

/// One row for each conversation, newest first: a chat's own agent session and
/// panes that resumed the same conversation are the same one. Side chats and
/// chats without a message are left out. Terminals come with `done` decided.
pub fn merged(chats: &[Chat], terminals: Vec<Conversation>, now_ms: i64) -> Vec<Conversation> {
    // Of the chats left out too: their sessions aren't terminals' either.
    let taken: HashSet<(&str, &str)> = chats
        .iter()
        .filter_map(|chat| Some((chat.agent.as_str(), chat.session.as_deref()?)))
        .collect();
    let mut rows: Vec<Conversation> = chats
        .iter()
        .filter(|chat| chat.more.listed() && !chat.title.trim().is_empty())
        .map(|chat| {
            let (mark, more) = (mark_of(chat), &chat.more);
            let by_age = more.snoozed_until_ms.is_none()
                && done_by_age(mark, chat.updated_at_ms, more.kept_at_ms, now_ms);
            Conversation {
                key: ConversationKey::Chat(chat.id),
                agent: chat.agent.clone(),
                account: chat.account.clone(),
                session: chat.session.clone(),
                title: chat.title.clone(),
                folder: chat.folder.clone(),
                updated_at_ms: chat.updated_at_ms,
                mark,
                done: more.done_at_ms.is_some() || by_age,
                snoozed_until_ms: more.snoozed_until_ms,
                now: more.now.clone(),
            }
        })
        .collect();
    let mut newest: HashMap<(String, String), usize> = HashMap::new();
    for terminal in terminals {
        let Some(session) = terminal.session.clone() else {
            rows.push(terminal);
            continue;
        };
        if taken.contains(&(terminal.agent.as_str(), session.as_str())) {
            continue;
        }
        match newest.get(&(terminal.agent.clone(), session.clone())) {
            Some(at) if rows[*at].updated_at_ms < terminal.updated_at_ms => rows[*at] = terminal,
            Some(_) => {}
            None => {
                newest.insert((terminal.agent.clone(), session), rows.len());
                rows.push(terminal);
            }
        }
    }
    rows.sort_by_key(|row| {
        let (ConversationKey::Chat(id) | ConversationKey::Terminal(id)) = row.key;
        (Reverse(row.updated_at_ms), id)
    });
    rows
}

#[cfg(test)]
mod tests;
