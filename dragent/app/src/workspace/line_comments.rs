//! Comments on lines of code that go into an open chat's message box, to be
//! sent with what the person writes there next.

use std::path::{Path, PathBuf};

use uuid::Uuid;
use warpui::{UpdateModel, UpdateView, ViewContext, ViewHandle};

use super::action::PromptAgent;
use super::pane::WorkspacePane;
use super::project_sidebar::sidebar_diff_comments::{DiffComment, DiffCommentAgent};
use super::view::{PaneTab, WorkspaceView};
use crate::chat::tab::{Address, ChatTabView};

const CHAT: &str = "chat:";
const NEW_CHAT: &str = "new-chat:";

/// The chat's pane, when a comment's target `key` is one.
pub(crate) fn chat_of(key: &str) -> Option<Uuid> {
    key.strip_prefix(CHAT)?.parse().ok()
}

/// The agent, when a comment's target `key` is a new chat with one.
pub(crate) fn new_chat_of(key: &str) -> Option<&str> {
    key.strip_prefix(NEW_CHAT)
}

/// The comment goes in a message box, to be sent from there.
pub(crate) fn goes_to_chat(key: &str) -> bool {
    chat_of(key).is_some() || new_chat_of(key).is_some()
}

/// A new chat with each of `agents` that can be started and can chat.
pub(super) fn new_chats(agents: &[DiffCommentAgent]) -> Vec<DiffCommentAgent> {
    if !crate::chat::tab::enabled() {
        return Vec::new();
    }
    agents
        .iter()
        .filter(|agent| !agent.existing && chats_as(&agent.agent).is_some())
        .map(|agent| DiffCommentAgent {
            key: format!("{NEW_CHAT}{}", agent.agent),
            detail: crate::i18n::translate("workspace.line_comments.start-a-new-chat", "Start a new chat"),
            ..agent.clone()
        })
        .collect()
}

/// The agent behind the definition `id`, when it can work in a chat.
fn chats_as(id: &str) -> Option<PromptAgent> {
    super::agent_definition::definition_by_id(id, &[], false)?
        .builtin
        .filter(|agent| super::can_chat(*agent))
}

/// How the agent in `folder` finds `path` of the repository at `root`.
fn path_from(folder: &Path, root: &Path, path: &Path) -> String {
    let full = root.join(path);
    let path = full.strip_prefix(folder).unwrap_or(&full);
    path.to_string_lossy().into_owned()
}

impl WorkspaceView {
    fn comment_chats(
        &self,
        root: &Path,
        ctx: &ViewContext<Self>,
    ) -> Vec<(&PaneTab, &ViewHandle<ChatTabView>, bool)> {
        let tabs = self.feedback_tabs(root).into_iter();
        tabs.filter_map(|(tab, open)| match &tab.pane {
            // A chat someone else shared takes no quotes.
            WorkspacePane::Chat(chat) if !chat.as_ref(ctx).is_share_guest() => Some((tab, chat, open)),
            _ => None,
        })
        .collect()
    }

    /// The open chats a comment on `root` can go to, the one in front first.
    pub(super) fn chat_targets(&self, root: &Path, ctx: &ViewContext<Self>) -> Vec<DiffCommentAgent> {
        let mut chats = self.comment_chats(root, ctx);
        chats.sort_by_key(|(tab, _, open)| (tab.id != self.active_tab_id, !open));
        let targets = chats.into_iter().map(|(tab, chat, open)| {
            let chat = chat.as_ref(ctx);
            let name = chat.agent_name();
            DiffCommentAgent {
                key: format!("{CHAT}{}", chat.pane_uuid()),
                title: tab.custom_label.clone().unwrap_or_else(|| chat.title()),
                detail: if open {
                    crate::i18n::translate_fmt("workspace.line_comments.chat", "{name} · chat", &[("name", name.as_str())])
                } else {
                    crate::i18n::translate_fmt("workspace.line_comments.chat-in-another-tab", "{name} · chat in another tab", &[("name", name.as_str())])
                },
                name,
                agent: chat.agent().to_string(),
                existing: true,
                image: super::builtin_image_for_cli(chat.agent(), self.theme.is_dark),
            }
        });
        targets.collect()
    }

    /// Put `comment` in the message box of the chat in pane `pane`.
    pub(super) fn comment_to_chat(
        &mut self,
        pane: Uuid,
        comment: &DiffComment,
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        let chats = self.comment_chats(&comment.root, ctx);
        let chat = chats
            .into_iter()
            .find(|(_, chat, _)| chat.as_ref(ctx).pane_uuid() == pane)
            .map(|(_, chat, _)| chat.clone());
        let Some(chat) = chat else {
            return Err(crate::i18n::translate("workspace.line_comments.chat-closed", "That chat is closed. Choose another."));
        };
        self.put_comment(&chat, comment, ctx)
    }

    /// Open a chat with `agent` in `folder`, with `comment` in its message box.
    pub(super) fn comment_to_new_chat(
        &mut self,
        agent: &str,
        folder: PathBuf,
        comment: &DiffComment,
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        let agent = chats_as(agent).ok_or_else(|| {
            crate::i18n::translate("workspace.line_comments.no-chat", "That agent can't work in a chat. Choose another.")
        })?;
        let address = Address { chat: None, agent: agent.command_key().to_string(), reading: None, seen: 0 };
        let tab = self.chat_tab(address, Uuid::new_v4(), folder.clone(), Some(folder), ctx);
        let WorkspacePane::Chat(chat) = &tab.pane else {
            return Err(crate::i18n::translate("workspace.line_comments.chat-closed", "That chat is closed. Choose another."));
        };
        let chat = chat.clone();
        self.place_feedback_tab(tab, comment.placement, ctx);
        self.put_comment(&chat, comment, ctx)?;
        chat.update(ctx, |chat, ctx| chat.focus_box(ctx));
        ctx.notify();
        Ok(())
    }

    fn put_comment(
        &mut self,
        chat: &ViewHandle<ChatTabView>,
        comment: &DiffComment,
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        let title = ctx.update_view(chat, |chat, ctx| {
            let path = path_from(chat.folder(), &comment.root, &comment.anchor.path);
            chat.add_comment(&comment.for_chat(path), ctx)?;
            Ok::<_, String>(chat.title())
        })?;
        ctx.update_model(&self.project_sidebar_model, |model, ctx| {
            let added = crate::i18n::translate_fmt("workspace.line_comments.added", "Added to the message in “{title}”", &[("title", title.as_str())]);
            model.set_document_notice(true, added, ctx)
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_from_the_folder_the_agent_works_in() {
        let path = |folder: &str| path_from(Path::new(folder), Path::new("/w/app"), Path::new("src/a.rs"));
        assert_eq!(path("/w/app"), "src/a.rs");
        assert_eq!(path("/w"), "app/src/a.rs");
        assert_eq!(path("/elsewhere"), "/w/app/src/a.rs");
    }

    #[test]
    fn only_a_chats_key_is_a_chat() {
        let pane = Uuid::new_v4();
        assert_eq!(chat_of(&format!("chat:{pane}")), Some(pane));
        assert_eq!(chat_of(&format!("existing:{pane}")), None);
        assert_eq!(chat_of("chat:nothing"), None);
        assert_eq!(new_chat_of("new-chat:claude"), Some("claude"));
        assert_eq!(new_chat_of("new:claude"), None);
        assert!(goes_to_chat("new-chat:claude") && !goes_to_chat("new:claude"));
    }
}
