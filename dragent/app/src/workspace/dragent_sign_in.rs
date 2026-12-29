//! An agent was refused Dragent's tools because nobody is signed in to
//! Dragent: the way in shows where it was asked. A chat and a terminal's own
//! agent go on once the person signed in; an agent program in a terminal is
//! never typed to for them.

use uuid::Uuid;
use warpui::{ReadView, SingletonEntity, TypedActionView, UpdateView, ViewContext, ViewHandle};

use super::app_update::{NoticeButton, UpdateNotice};
use super::installs::InstallAct;
use super::pane::WorkspacePane;
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::autoupdate::NoticeTone;
use crate::chat::tab::ChatTabView;
use crate::i18n::translate;
use crate::terminal::TerminalView;

impl WorkspaceView {
    fn every_pane(&self) -> impl Iterator<Item = &WorkspacePane> {
        let parked = self
            .parked_workspace_tabs
            .iter()
            .flat_map(|surface| &surface.panes);
        self.tabs.iter().chain(parked).map(|tab| &tab.pane)
    }

    pub(super) fn every_chat(&self) -> Vec<ViewHandle<ChatTabView>> {
        let chats = self.every_pane().filter_map(|pane| match pane {
            WorkspacePane::Chat(chat) => Some(chat.clone()),
            _ => None,
        });
        chats.collect()
    }

    pub(super) fn every_terminal(&self) -> Vec<ViewHandle<TerminalView>> {
        let terminals = self.every_pane().filter_map(|pane| match pane {
            WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
            _ => None,
        });
        terminals.collect()
    }

    pub(super) fn agent_needs_account(&mut self, asked: Uuid, away: bool, ctx: &mut ViewContext<Self>) {
        for chat in self.every_chat() {
            if chat.read(ctx, |chat, _| chat.chat_id()) == Some(asked) {
                return chat.update(ctx, |chat, ctx| chat.needs_account(ctx));
            }
        }
        for terminal in self.every_terminal() {
            if terminal.update(ctx, |terminal, ctx| terminal.needs_account(asked, ctx)) {
                return;
            }
        }
        if !away && self.tab_with_pane(&asked.to_string(), ctx).is_none() {
            // In another window. One on another machine may have no tab.
            return;
        }
        let notice = UpdateNotice {
            title: translate("chat.account.title", "Sign in to Dragent"),
            detail: translate(
                "workspace.dragent-sign-in.about",
                "An agent in a terminal needs your Dragent account, so nothing was done yet. Sign in, then ask it again.",
            ),
            tone: NoticeTone::Neutral,
            id: 0,
            button: Some(NoticeButton {
                label: translate("chat.missing.sign-in", "Sign in"),
                act: InstallAct::DragentSignIn,
            }),
        };
        self.install_notice(notice, ctx);
    }

    pub(super) fn signed_in_for_agents(&mut self, ctx: &mut ViewContext<Self>) {
        for chat in self.every_chat() {
            chat.update(ctx, |chat, ctx| chat.has_account(ctx));
        }
        for terminal in self.every_terminal() {
            terminal.update(ctx, |terminal, ctx| terminal.has_account(ctx));
        }
        let ours = |notice: &UpdateNotice| {
            notice
                .button
                .as_ref()
                .is_some_and(|button| button.act == InstallAct::DragentSignIn)
        };
        if self.update_notice.as_ref().is_some_and(ours) {
            self.dismiss_update_notice(ctx);
        }
    }

    pub(super) fn sign_in_to_dragent(&mut self, ctx: &mut ViewContext<Self>) {
        self.handle_action(&WorkspaceAction::SignInFromHeader, ctx);
    }

    /// Several agents work together through Dragent, which needs its account:
    /// true when the person has to sign in first, which then opens.
    pub(super) fn team_needs_account(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        if crate::auth::AuthManager::as_ref(ctx).is_logged_in() {
            return false;
        }
        self.project_start_error = Some(translate(
            "workspace.dragent-sign-in.team",
            "Sign in to Dragent first: agents work together through your Dragent account.",
        ));
        self.sign_in_to_dragent(ctx);
        true
    }
}
