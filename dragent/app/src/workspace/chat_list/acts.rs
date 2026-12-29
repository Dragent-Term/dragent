//! What happens when a row is clicked, or something is chosen in its menu.

use std::path::Path;
use std::rc::Rc;

use dragent_host::agent_history::PastSession;
use dragent_host::chat::ChatRequest;
use dragent_host::conversations::{Conversation, ConversationKey};
use uuid::Uuid;
use warpui::elements::Element;
use warpui::{UpdateView, ViewContext};
use warpui_core::elements::MouseStateHandle;

use super::super::agent_now::{self, Pass};
use super::super::pane::WorkspacePane;
use super::super::view::WorkspaceView;
use super::super::{ErrorNotice, WorkspaceAction};
use super::read::{in_background, Sources};
use super::show::{Change, Pending};
use super::{ChatListAction, ChatRow};
use crate::chat::tab::state::SEEN_ALL;
use crate::chat::tab::{close_prompt, Address};
use crate::i18n::{translate, translate_fmt};
use crate::theme::Theme;

/// Agents whose conversations "Past sessions" can go on with. The others go
/// on the way they were started.
const PAST_SESSIONS: [&str; 7] = [
    "claude",
    "codex",
    "gemini",
    "opencode",
    "mimo",
    "copilot",
    "cursor-agent",
];

/// "Delete this?", while it is asked.
#[derive(Default)]
pub(super) struct Question {
    pub about: Option<Conversation>,
    buttons: [MouseStateHandle; 2],
}

/// Have the service do it. Waits.
fn carry_out(sources: &dyn Sources, row: &Conversation, change: &Change) -> Result<(), String> {
    let chat = match row.key {
        ConversationKey::Chat(chat) => chat,
        ConversationKey::Terminal(pane) => {
            return match change {
                Change::Title(title) => sources.rename_terminal(pane, title),
                Change::NameAgain => sources.rename_terminal(pane, &sources.name_terminal(row)?),
                Change::Done(done) => sources.set_terminal_done(pane, *done),
                Change::Gone => sources.remove_terminal(pane),
                Change::Snoozed(_) => Err("a terminal agent can't be snoozed".into()),
            }
        }
    };
    let request = match change {
        Change::Title(title) => ChatRequest::Rename {
            chat,
            title: title.clone(),
        },
        Change::NameAgain => ChatRequest::NameAgain { chat },
        Change::Done(done) => ChatRequest::SetDone { chat, done: *done },
        Change::Gone => ChatRequest::Delete { chat },
        Change::Snoozed(until) => {
            let away = super::super::snoozed::Away {
                chat,
                folder: row.folder.clone(),
                agent: row.agent.clone(),
                title: row.title.clone(),
                until_ms: until.unwrap_or_default(),
            };
            return sources.snooze(away, *until);
        }
    };
    sources.host(&row.folder).chat(request).map(|_| ())
}

/// Why `change` didn't happen, for the person. What the service said goes to
/// the log.
fn refusal(row: &ChatRow, change: &Change, why: &str) -> String {
    if let Some(machine) = &row.machine {
        if row.offline || why == crate::remote_fs::NOT_CONNECTED {
            return translate_fmt(
                "workspace.chat_list.machine-away",
                "{machine} can't be reached right now. Try again once it is connected.",
                &[("machine", machine)],
            );
        }
    }
    let title: [(&str, &str); 1] = [("title", &row.conversation.title)];
    match change {
        Change::Title(_) => translate_fmt(
            "workspace.chat_list.not-renamed",
            "“{title}” couldn't be renamed. Try again in a moment.",
            &title,
        ),
        Change::NameAgain => super::super::naming::refusal(&row.conversation.title, why),
        Change::Snoozed(_) => translate_fmt(
            "workspace.chat_list.not-snoozed",
            "“{title}” couldn't be snoozed. Try again in a moment.",
            &title,
        ),
        Change::Done(_) => translate_fmt(
            "workspace.chat_list.not-moved",
            "“{title}” couldn't be moved. Try again in a moment.",
            &title,
        ),
        Change::Gone => translate_fmt(
            "workspace.chat_list.not-deleted",
            "“{title}” couldn't be deleted. Try again in a moment.",
            &title,
        ),
    }
}

impl WorkspaceView {
    pub(crate) fn handle_chat_list_action(
        &mut self,
        action: &ChatListAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            ChatListAction::Open(row) => self.open_conversation(*row, ctx),
            ChatListAction::New => self.open_home_chat(ctx),
            ChatListAction::NewIn(folder) => {
                let address = Address {
                    chat: None,
                    agent: dragent_acp::agents::AGENTS[0].id.to_string(),
                    reading: None,
                    seen: 0,
                };
                self.open_chat_in_its_place(address, folder.clone(), ctx);
            }
            ChatListAction::Refresh => self.refresh_chat_list(ctx),
            ChatListAction::Rename { row, title } => {
                let title = title.trim().to_string();
                let same = |held: &ChatRow| held.conversation.title == title;
                if !title.is_empty() && !self.chat_list.reader.row(*row).is_some_and(same) {
                    self.change_conversation(*row, Change::Title(title), ctx);
                }
            }
            ChatListAction::NameAgain(row) => self.change_conversation(*row, Change::NameAgain, ctx),
            ChatListAction::Snooze { row, until_ms } => {
                if matches!(row, ConversationKey::Chat(_)) {
                    self.change_conversation(*row, Change::Snoozed(*until_ms), ctx);
                }
            }
            ChatListAction::SetDone { row, done } => {
                self.change_conversation(*row, Change::Done(*done), ctx)
            }
            ChatListAction::Delete(row) => {
                let row = self.chat_list.reader.row(*row);
                self.chat_list.question.about = row.map(|row| row.conversation.clone());
                ctx.notify();
            }
            ChatListAction::DeleteCancelled => {
                self.chat_list.question.about = None;
                ctx.notify();
            }
            ChatListAction::DeleteConfirmed(row) => {
                self.chat_list.question.about = None;
                self.change_conversation(*row, Change::Gone, ctx);
                ctx.notify();
            }
            ChatListAction::Allow { chat, folder, pass } => self.allow(*chat, folder, pass, ctx),
        }
    }

    // ── Opening ──

    /// Answers exactly the question that was shown: the chat's service refuses
    /// when the agent no longer waits for it.
    fn allow(&mut self, chat: Uuid, folder: &Path, pass: &Pass, ctx: &mut ViewContext<Self>) {
        if !agent_now::note_answered(&pass.question) {
            return;
        }
        ctx.notify();
        let sources = self.chat_list.reader.sources.clone();
        let (folder, question) = (folder.to_path_buf(), pass.question.clone());
        let request = ChatRequest::Answer {
            chat,
            question: pass.question.clone(),
            choice: pass.choice.clone(),
        };
        ctx.spawn(
            in_background(move || sources.host(&folder).chat(request).map(|_| ())),
            move |view, done, ctx| {
                let done = done.unwrap_or_else(|| Err("it was never sent".into()));
                if let Err(why) = done {
                    log::warn!("[chats] chat {chat} didn't get its answer: {why}");
                    agent_now::not_answered(&question);
                    let words = translate(
                        "workspace.agent_now.not-allowed",
                        "Your answer didn't get through. Open the chat to answer there.",
                    );
                    view.show_error_notice(ErrorNotice::AgentChat, words, ctx);
                }
                view.refresh_chat_list(ctx);
                view.schedule_left_panel_sync(ctx);
            },
        );
    }

    fn open_conversation(&mut self, key: ConversationKey, ctx: &mut ViewContext<Self>) {
        let Some(row) = self.chat_list.reader.row(key).cloned() else {
            return self.refresh_chat_list(ctx);
        };
        let conversation = row.conversation;
        if let ConversationKey::Chat(chat) = key {
            let address = Address {
                chat: Some(chat),
                agent: conversation.agent,
                reading: None,
                seen: SEEN_ALL,
            };
            return self.open_chat_in_its_place(address, conversation.folder, ctx);
        }
        let open = self
            .agent_panes(ctx)
            .into_iter()
            .find(|(_, _, pane)| self.chat_list.reader.key_of(*pane) == key);
        if let Some(place) = open {
            self.go_to_pane(place, ctx);
            return;
        }
        self.resume_agent(conversation, ctx);
    }

    /// Go on with a closed terminal agent's conversation, in a new pane of
    /// the workspace it was in.
    fn resume_agent(&mut self, conversation: Conversation, ctx: &mut ViewContext<Self>) {
        let ConversationKey::Terminal(pane) = conversation.key else {
            return;
        };
        let Some(session) = conversation.session.clone() else {
            return self.could_not_open(
                &conversation,
                "its agent never named its conversation",
                ctx,
            );
        };
        let past = PastSession {
            provider: conversation.agent.clone(),
            id: session,
            title: conversation.title.clone(),
            cwd: conversation.folder.clone(),
            updated_at: conversation.updated_at_ms / 1000,
            account: conversation.account.clone(),
            ..Default::default()
        };
        if PAST_SESSIONS.contains(&past.provider.as_str()) {
            return self.resume_in_its_place(conversation, ctx, |view, ctx| {
                view.resume_session(past, ctx)
            });
        }
        ctx.spawn(
            in_background(move || dragent_host::agent_sessions::load(pane)),
            move |view, record, ctx| {
                let Some(mut record) = record.flatten() else {
                    return view.could_not_open(&conversation, "its agent's record is gone", ctx);
                };
                // It resumes only agents that were still running.
                record.active = true;
                let command = move |shell: &str| {
                    dragent_host::agent_sessions::resume_command(&record, &record.cwd, shell)
                        .ok_or_else(|| "this agent can't go on with a conversation".to_string())
                };
                // Known before a tab opens for it.
                if let Err(why) = command("/bin/sh") {
                    return view.could_not_open(&conversation, &why, ctx);
                }
                view.resume_in_its_place(conversation, ctx, move |view, ctx| {
                    view.open_session(past, &command, ctx)
                });
            },
        );
    }

    fn resume_in_its_place(
        &mut self,
        conversation: Conversation,
        ctx: &mut ViewContext<Self>,
        resume: impl FnOnce(&mut Self, &mut ViewContext<Self>) -> Result<(), String> + 'static,
    ) {
        if self.go_to_resumed(conversation.key, ctx) {
            return;
        }
        let folder = conversation.folder.clone();
        self.with_folder_in_front(&folder, ctx, move |view, there, ctx| {
            if !there {
                return view.could_not_open(&conversation, "no workspace for its folder", ctx);
            }
            if !view.go_to_resumed(conversation.key, ctx) {
                view.resume_in_front(conversation, resume, ctx);
            }
        });
    }

    /// The tab an earlier click resumed `key` in, now in front.
    fn go_to_resumed(&mut self, key: ConversationKey, ctx: &mut ViewContext<Self>) -> bool {
        // Clicked twice: the first click opened it.
        let resumed = &self.chat_list.reader.resumed;
        let open = self
            .agent_panes(ctx)
            .into_iter()
            .find(|(_, _, pane)| resumed.get(pane) == Some(&key));
        open.is_some_and(|place| self.go_to_pane(place, ctx))
    }

    fn resume_in_front(
        &mut self,
        conversation: Conversation,
        resume: impl FnOnce(&mut Self, &mut ViewContext<Self>) -> Result<(), String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let before: Vec<Uuid> = self
            .agent_panes(ctx)
            .into_iter()
            .map(|(_, _, pane)| pane)
            .collect();
        if let Err(why) = resume(self, ctx) {
            return self.could_not_open(&conversation, &why, ctx);
        }
        let front = self
            .tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .filter(|tab| matches!(tab.pane, WorkspacePane::Terminal(_)))
            .map(|tab| tab.pane.pane_uuid(ctx));
        if let Some(pane) = front.filter(|pane| !before.contains(pane)) {
            let reader = &mut self.chat_list.reader;
            reader.resumed.insert(pane, conversation.key);
            reader.stale.set(true);
        }
        self.sync_chat_list(ctx);
    }

    fn could_not_open(&mut self, row: &Conversation, why: &str, ctx: &mut ViewContext<Self>) {
        log::warn!("[chats] couldn't open {:?}: {why}", row.key);
        let folder_gone = |folder: &Path| !super::super::canonical_memo::is_dir(folder);
        let words = if folder_gone(&row.folder) {
            translate_fmt(
                "workspace.past_sessions.path-no-longer-exists",
                "{path} no longer exists.",
                &[("path", &row.folder.display().to_string())],
            )
        } else {
            translate_fmt(
                "workspace.chat_list.not-opened",
                "“{title}” can't be continued here.",
                &[("title", &row.title)],
            )
        };
        self.show_error_notice(ErrorNotice::AgentChat, words, ctx);
    }

    // ── Changing ──

    /// Show `change` at once and have the service do it. Refused, the row is
    /// put right.
    fn change_conversation(
        &mut self,
        key: ConversationKey,
        change: Change,
        ctx: &mut ViewContext<Self>,
    ) {
        let reader = &mut self.chat_list.reader;
        let Some(row) = reader.row(key).cloned() else {
            return self.refresh_chat_list(ctx);
        };
        let computer = reader.computer_of(key);
        reader.acts += 1;
        let id = reader.acts;
        reader.pending.push(Pending {
            id,
            key,
            computer,
            change: change.clone(),
            done_at: None,
        });
        reader.stale.set(true);
        let (sources, asked, wanted) = (
            reader.sources.clone(),
            row.conversation.clone(),
            change.clone(),
        );
        self.sync_chat_list(ctx);
        ctx.spawn(
            in_background(move || carry_out(&*sources, &asked, &wanted)),
            move |view, done, ctx| {
                let done = done.unwrap_or_else(|| Err("it was never carried out".into()));
                view.conversation_changed(id, row, change, done, ctx)
            },
        );
    }

    fn conversation_changed(
        &mut self,
        id: u64,
        row: ChatRow,
        change: Change,
        done: Result<(), String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let reader = &mut self.chat_list.reader;
        reader.stale.set(true);
        if let Err(why) = done {
            log::warn!(
                "[chats] {:?} was refused for {:?}: {why}",
                change,
                row.conversation.key
            );
            reader.pending.retain(|act| act.id != id);
            let words = refusal(&row, &change, &why);
            self.sync_chat_list(ctx);
            self.show_error_notice(ErrorNotice::AgentChat, words, ctx);
            return self.refresh_chat_list(ctx);
        }
        // Lists asked for from now on have it.
        let clock = reader.clock;
        if let Some(act) = reader.pending.iter_mut().find(|act| act.id == id) {
            act.done_at = Some(clock);
        }
        if let ConversationKey::Chat(chat) = row.conversation.key {
            match change {
                Change::Gone => self.close_chat_tab(chat, true, ctx),
                // Put away, as from its tab's own menu.
                Change::Snoozed(Some(_)) => self.close_chat_tab(chat, false, ctx),
                _ => {}
            }
        }
        self.sync_chat_list(ctx);
        self.refresh_chat_list(ctx);
    }

    /// Close the tab `chat` is open in, in whichever window. Its agent stops
    /// with it: one at work stays open unless `at_work`.
    fn close_chat_tab(&mut self, chat: Uuid, at_work: bool, ctx: &mut ViewContext<Self>) {
        let Some((view, window, pane)) = super::super::chat_tabs::place_of(chat, ctx) else {
            return;
        };
        if view == ctx.view_id() {
            return self.close_chat_pane(pane, at_work, ctx);
        }
        let views = ctx
            .views_of_type::<WorkspaceView>(window)
            .unwrap_or_default();
        if let Some(other) = views.into_iter().find(|other| other.id() == view) {
            ctx.update_view(&other, |other, ctx| {
                other.close_chat_pane(pane, at_work, ctx)
            });
        }
    }

    fn close_chat_pane(&mut self, pane: Uuid, at_work: bool, ctx: &mut ViewContext<Self>) {
        let working = self
            .surfaces()
            .flat_map(|(_, panes)| panes)
            .any(|tab| match &tab.pane {
                WorkspacePane::Chat(chat) => {
                    chat.read(ctx, |chat, _| chat.pane_uuid() == pane && chat.working())
                }
                _ => false,
            });
        if at_work || !working {
            self.close_agent_tab(pane, ctx);
        }
    }

    /// The question before a row is deleted, over the window.
    pub(crate) fn chat_delete_question(&self, theme: &Theme) -> Option<Box<dyn Element>> {
        let question = &self.chat_list.question;
        let row = question.about.as_ref()?;
        let body = match row.key {
            ConversationKey::Chat(_) => translate(
                "workspace.chat_list.delete-chat-body",
                "Its agent stops and the saved chat is deleted. Your files stay as they are.",
            ),
            ConversationKey::Terminal(_) => translate(
                "workspace.chat_list.delete-terminal-body",
                "It is taken off this list. The agent keeps its own saved conversation.",
            ),
        };
        let words = [
            translate_fmt(
                "workspace.past_sessions.delete-title",
                "Delete “{title}”?",
                &[("title", &row.title)],
            ),
            body,
            translate("workspace.common.cancel", "Cancel"),
            translate("workspace.common.delete", "Delete"),
        ];
        let (view, key) = (self.workspace_view_id, row.key);
        let answer: close_prompt::Answer = Rc::new(move |event, yes| {
            let action = if yes {
                ChatListAction::DeleteConfirmed(key)
            } else {
                ChatListAction::DeleteCancelled
            };
            event.dispatch_typed_action_for(view, WorkspaceAction::ChatList(action))
        });
        Some(close_prompt::ask(
            words,
            theme,
            self.ui_font,
            question.buttons.clone(),
            answer,
        ))
    }
}
