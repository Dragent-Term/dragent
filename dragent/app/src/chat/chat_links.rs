//! Links from one chat to another. In a message a chat is named
//! `[title](dragent://chat/<id>)`: the person clicks it, and an agent reads
//! the chat with `dragent agents read <id>`.

use dragent_host::chat::Chat;
use uuid::Uuid;

use crate::console::mention_popup::{MentionEntry, MentionKind};

const START: &str = "dragent://chat/";
/// Chats shown among an `@` search's results at most.
const SHOWN: usize = 4;

pub fn link_to(chat: Uuid) -> String {
    format!("{START}{chat}")
}

/// The chat `link` names, when it names one.
pub fn chat_of(link: &str) -> Option<Uuid> {
    Uuid::parse_str(link.strip_prefix(START)?).ok()
}

/// Rows of the `@` menu for the chats whose title has `query` in it, newest
/// first, leaving out `own`. None before something is typed: files are what
/// is usually looked for.
pub fn rows(mut chats: Vec<Chat>, query: &str, own: Option<Uuid>) -> Vec<MentionEntry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    chats.retain(|chat| {
        Some(chat.id) != own
            && chat.more.listed()
            && chat.title.to_lowercase().contains(&query)
    });
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at_ms));
    chats
        .into_iter()
        .take(SHOWN)
        .map(|chat| MentionEntry {
            path: link_to(chat.id).into(),
            // Brackets would end the link early.
            label: chat.title.trim().replace(['[', ']'], ""),
            kind: MentionKind::Chat,
            detail: super::tab::state::agent_name(&chat.agent),
            ..Default::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::{Access, ChatState};

    fn chat(id: u128, title: &str, updated_at_ms: i64) -> Chat {
        Chat {
            id: Uuid::from_u128(id),
            workspace: None,
            folder: "/work".into(),
            agent: "codex".into(),
            account: "system".into(),
            session: None,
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

    #[test]
    fn a_link_names_its_chat() {
        let id = Uuid::from_u128(7);
        assert_eq!(chat_of(&link_to(id)), Some(id));
        assert_eq!(chat_of("https://example.com"), None);
        assert_eq!(chat_of("dragent://chat/nonsense"), None);
    }

    #[test]
    fn chats_are_found_by_title_newest_first_without_this_one() {
        let chats = vec![
            chat(1, "Fix the login", 1),
            chat(2, "Login [again]", 3),
            chat(3, "Login page", 2),
            chat(4, "Docs", 9),
        ];
        let found = rows(chats.clone(), "login", Some(Uuid::from_u128(3)));
        let labels: Vec<_> = found.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["Login again", "Fix the login"]);
        assert!(rows(chats, " ", None).is_empty());
    }
}
