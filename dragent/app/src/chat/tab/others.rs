//! A message that goes to other models too: a chat for each, set up as this
//! one is.

use std::path::PathBuf;

use warpui::ViewContext;

use super::remember::Setup;
use super::view::{Beginning, ChatTabEvent, ChatTabView};
use crate::chat::composer::Other;

impl ChatTabView {
    pub(super) fn ask_others(
        &mut self,
        to: Vec<Other>,
        text: String,
        files: Vec<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        let access = self.box_state().access;
        let chats = to.into_iter().map(|other| {
            let beginning = Beginning {
                setup: Setup {
                    model: other.model,
                    access: access.for_agent(&other.agent),
                    ..Setup::default()
                },
                text: text.clone(),
                files: files.clone(),
                ..Beginning::default()
            };
            (other.agent, beginning)
        });
        ctx.emit(ChatTabEvent::AskOthers(chats.collect()));
    }
}
