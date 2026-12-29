//! What the section has open and unfolded, and what its clicks do to it.

use dragent_host::conversations::ConversationKey;
use warpui::elements::ClippedScrollStateHandle;
use warpui::{UpdateView, ViewContext};

use super::super::left_panel::{LeftPanelEvent, LeftPanelView};
use super::super::{InputEditor, InputMode, SidebarFocus, WorkspaceAction};
use super::ChatListAction;

/// How many rows show at first, and how many more each "Show more" adds.
pub(super) const FIRST: usize = 5;
const MORE: usize = 20;

/// The two lists of the section, each with its own "Show more".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Rows,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenMenu {
    Row(ConversationKey),
    /// The projects a new chat can start in.
    Projects,
}

/// Kept until the app closes; only the fold is saved.
#[derive(Default)]
pub(crate) struct SectionState {
    more_rows: usize,
    more_done: usize,
    pub done_open: bool,
    pub menu: Option<OpenMenu>,
    pub projects_scroll: ClippedScrollStateHandle,
}

impl SectionState {
    pub(super) fn limit(&self, part: Part) -> usize {
        FIRST
            + match part {
                Part::Rows => self.more_rows,
                Part::Done => self.more_done,
            }
    }

    fn more(&mut self, part: Part) -> &mut usize {
        match part {
            Part::Rows => &mut self.more_rows,
            Part::Done => &mut self.more_done,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum SectionAction {
    ToggleFold,
    ToggleDone,
    ShowMore(Part),
    ShowFewer(Part),
    ToggleMenu(OpenMenu),
    CloseMenu,
    /// Close what is open here and pass it on to the workspace.
    Choose(ChatListAction),
    StartRename(ConversationKey),
    CommitRename,
}

impl LeftPanelView {
    pub(crate) fn handle_chats_action(
        &mut self,
        action: &SectionAction,
        ctx: &mut ViewContext<Self>,
    ) {
        let state = &mut self.chats_state;
        match action {
            SectionAction::ToggleFold => {
                self.chats_folded = !self.chats_folded;
                if !self.chats_folded {
                    // It isn't read again while folded.
                    ctx.dispatch_typed_action_deferred(WorkspaceAction::ChatList(
                        ChatListAction::Refresh,
                    ));
                }
                ctx.emit(LeftPanelEvent::PreferencesChanged);
            }
            SectionAction::ToggleDone => state.done_open = !state.done_open,
            SectionAction::ShowMore(part) => *state.more(*part) += MORE,
            SectionAction::ShowFewer(part) => *state.more(*part) = 0,
            SectionAction::ToggleMenu(menu) => {
                state.menu = (state.menu != Some(*menu)).then_some(*menu);
                ctx.emit(LeftPanelEvent::Changed);
            }
            SectionAction::CloseMenu => {
                state.menu = None;
                ctx.emit(LeftPanelEvent::Changed);
            }
            SectionAction::Choose(action) => {
                state.menu = None;
                self.end_chat_rename(ctx);
                ctx.dispatch_typed_action_deferred(WorkspaceAction::ChatList(action.clone()));
                ctx.emit(LeftPanelEvent::Changed);
            }
            SectionAction::StartRename(key) => {
                state.menu = None;
                let title = self
                    .chats
                    .rows
                    .iter()
                    .chain(&self.chats.done)
                    .find(|row| row.conversation.key == *key)
                    .map(|row| row.conversation.title.clone());
                if let Some(title) = title {
                    ctx.update_view(
                        &self.sidebar_rename_editor,
                        |editor: &mut InputEditor, editor_ctx| {
                            editor.set_text(&title, editor_ctx);
                            editor.set_mode(InputMode::RenameChat(*key));
                            editor_ctx.focus_self();
                        },
                    );
                    self.sidebar_focus = SidebarFocus::RenameChat(*key);
                }
                ctx.emit(LeftPanelEvent::Changed);
            }
            SectionAction::CommitRename => {
                let SidebarFocus::RenameChat(row) = self.sidebar_focus else {
                    return;
                };
                let title = self
                    .sidebar_rename_editor
                    .read(ctx, |editor: &InputEditor, _| {
                        editor.get_text().trim().to_string()
                    });
                self.end_chat_rename(ctx);
                if !title.is_empty() {
                    ctx.dispatch_typed_action_deferred(WorkspaceAction::ChatList(
                        ChatListAction::Rename { row, title },
                    ));
                }
                // Gives the keyboard back to the open tab.
                ctx.dispatch_typed_action_deferred(WorkspaceAction::CancelRenameTab);
            }
        }
        ctx.notify();
    }

    fn end_chat_rename(&mut self, ctx: &mut ViewContext<Self>) {
        if !matches!(self.sidebar_focus, SidebarFocus::RenameChat(_)) {
            return;
        }
        self.sidebar_focus = SidebarFocus::None;
        ctx.update_view(
            &self.sidebar_rename_editor,
            |editor: &mut InputEditor, editor_ctx| editor.set_text("", editor_ctx),
        );
    }
}
