//! Closed agent chats among the Past sessions.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use dragent_host::agent_history::{Deleted, PastSession};
use dragent_host::chat::{Chat, ChatAnswer, ChatRequest};
use uuid::Uuid;
use warpui::ViewContext;

use super::view::WorkspaceView;
use crate::chat::tab::link::host_of;
use crate::chat::tab::state::SEEN_ALL;
use crate::chat::tab::Address;

const PAST_CHAT: &str = "chat:";

/// The chat behind a Past sessions row, when it is one.
pub(super) fn past_chat(session: &PastSession) -> Option<Uuid> {
    Uuid::parse_str(session.id.strip_prefix(PAST_CHAT)?).ok()
}

impl WorkspaceView {
    /// `true` when `session` was a chat, which opens as one.
    pub(super) fn reopen_past_chat(
        &mut self,
        session: &PastSession,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let Some(chat) = past_chat(session) else {
            return false;
        };
        let address = Address {
            chat: Some(chat),
            agent: session.provider.clone(),
            reading: None,
            seen: SEEN_ALL,
        };
        self.open_chat_in_its_place(address, session.cwd.clone(), ctx);
        true
    }
}

/// `sessions` with the closed chats of `folders`, newest first. An agent
/// saves a chat's conversation too: only the chat is listed. Waits for the
/// host: background threads only.
pub(super) fn with_past_chats(
    sessions: Vec<PastSession>,
    folders: &[PathBuf],
    limit: usize,
) -> Vec<PastSession> {
    if !crate::chat::tab::enabled() {
        return sessions;
    }
    let mut chats = Vec::new();
    for place in places(folders) {
        match host_of(place).chat(ChatRequest::List) {
            Ok(ChatAnswer::Chats { chats: theirs }) => chats.extend(theirs),
            Ok(_) => {}
            Err(error) => log::warn!("[chat] couldn't list past chats: {error}"),
        }
    }
    let open = super::chat_tabs::open_chats();
    let profiles = dragent_host::agent_accounts::Registry::load()
        .map(|registry| registry.profiles)
        .unwrap_or_default();
    let account = |id: &str| {
        profiles
            .iter()
            .find(|profile| profile.id.to_string() == id)
            .map(|profile| profile.label.clone())
    };
    merged(sessions, chats, folders, &open, account, limit)
}

/// One folder for each computer among `folders`: each has its own chats.
fn places(folders: &[PathBuf]) -> Vec<&Path> {
    let mut seen = HashSet::new();
    let machine = |folder: &Path| crate::remote_fs::resolve(folder).map(|at| at.machine_id);
    folders
        .iter()
        .map(PathBuf::as_path)
        .filter(|folder| seen.insert(machine(folder)))
        .collect()
}

fn merged(
    mut sessions: Vec<PastSession>,
    chats: Vec<Chat>,
    folders: &[PathBuf],
    open: &HashSet<Uuid>,
    account: impl Fn(&str) -> Option<String>,
    limit: usize,
) -> Vec<PastSession> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let folders: Vec<PathBuf> = folders.iter().map(|folder| real(folder)).collect();
    let theirs: HashSet<&str> = chats
        .iter()
        .filter_map(|chat| chat.session.as_deref())
        .collect();
    sessions.retain(|session| !theirs.contains(session.id.as_str()));
    sessions.extend(
        chats
            .iter()
            .filter(|chat| !open.contains(&chat.id))
            .filter(|chat| chat.more.listed())
            .filter(|chat| !chat.title.trim().is_empty())
            .filter(|chat| folders.contains(&real(&chat.folder)))
            .map(|chat| {
                let label = account(&chat.account);
                PastSession {
                    provider: chat.agent.clone(),
                    id: format!("{PAST_CHAT}{}", chat.id),
                    title: chat.title.clone(),
                    cwd: chat.folder.clone(),
                    updated_at: chat.updated_at_ms / 1000,
                    // An account that is gone has no name to show.
                    account: label
                        .as_ref()
                        .map_or_else(|| "system".to_string(), |_| chat.account.clone()),
                    account_label: label.unwrap_or_default(),
                    files: Vec::new(),
                    size: None,
                    snoozed_until_ms: chat.more.snoozed_until_ms,
                }
            }),
    );
    sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
    sessions.truncate(limit);
    sessions
}

/// Delete a listed conversation, whichever kind it is. Waits.
pub(super) fn delete_past(session: &PastSession) -> Result<Deleted, String> {
    let Some(chat) = past_chat(session) else {
        return dragent_host::agent_history::delete(session);
    };
    host_of(&session.cwd).chat(ChatRequest::Delete { chat })?;
    Ok(Deleted {
        freed: 0,
        reusable: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::{Access, ChatState};

    fn chat(id: u128, folder: &str, title: &str, updated_at_ms: i64) -> Chat {
        Chat {
            id: Uuid::from_u128(id),
            workspace: None,
            folder: folder.into(),
            agent: "codex".into(),
            account: "system".into(),
            session: Some(format!("session-{id}")),
            title: title.into(),
            model: None,
            effort: None,
            access: Access::Ask,
            created_at_ms: 0,
            updated_at_ms,
            state: ChatState::Idle,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
        }
    }

    fn session(id: &str, updated_at: i64) -> PastSession {
        PastSession {
            provider: "codex".into(),
            id: id.into(),
            title: id.into(),
            updated_at,
            account: "system".into(),
            ..Default::default()
        }
    }

    #[test]
    fn each_computer_is_asked_once_for_its_chats() {
        let there = crate::remote_fs::alias("box-1", "/home/me/app");
        let also = crate::remote_fs::alias("box-1", "/home/me/web");
        let folders = [PathBuf::from("/a"), there.clone(), "/b".into(), also];
        assert_eq!(places(&folders), [Path::new("/a"), there.as_path()]);
    }

    #[test]
    fn past_sessions_list_closed_chats_of_this_folder_once() {
        let sessions = vec![session("session-1", 50), session("terminal", 20)];
        let chats = vec![
            chat(1, "/work/app", "Fix the login", 30_000),
            chat(2, "/work/app", "Open right now", 40_000),
            chat(3, "/work/other", "Elsewhere", 60_000),
            chat(4, "/work/app", "", 70_000),
        ];
        let open = HashSet::from([Uuid::from_u128(2)]);
        let listed = merged(sessions, chats, &["/work/app".into()], &open, |_| None, 40);
        let titles: Vec<&str> = listed.iter().map(|s| s.title.as_str()).collect();
        // Its own saved conversation doesn't show beside the chat.
        assert_eq!(titles, ["Fix the login", "terminal"]);
        assert_eq!(past_chat(&listed[0]), Some(Uuid::from_u128(1)));
        assert_eq!(past_chat(&listed[1]), None);
    }
}
