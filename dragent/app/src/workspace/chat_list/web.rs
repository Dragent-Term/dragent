//! In a browser there is no Chats section: its window shows one session.

use warpui::elements::Element;
use warpui::ViewContext;

use super::super::view::WorkspaceView;
use super::ChatListAction;
use crate::theme::Theme;

impl WorkspaceView {
    pub(crate) fn sync_chat_list(&self, _: &mut ViewContext<Self>) {}
    pub(crate) fn refresh_chat_list(&mut self, _: &mut ViewContext<Self>) {}
    pub(crate) fn handle_chat_list_action(
        &mut self,
        _: &ChatListAction,
        _: &mut ViewContext<Self>,
    ) {
    }
    pub(crate) fn chat_delete_question(&self, _: &Theme) -> Option<Box<dyn Element>> {
        None
    }
}
