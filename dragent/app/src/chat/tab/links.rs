//! Links in replies: where a click goes, and the card over one the pointer
//! rests on.

use std::time::Duration;

use dragent_host::chat::{ChatAnswer, ChatRequest};
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::ViewContext;

use super::address::Address;
use super::state::SEEN_ALL;
use super::view::{in_background, ChatTabEvent, ChatTabView};
use crate::terminal::render::block_output::{resolve_terminal_path, split_path_suffix};

/// How long the pointer rests on a link before its card opens.
const LINK_REST: Duration = Duration::from_millis(500);
/// How long a card waits for the pointer to reach it.
const LINK_GRACE: Duration = Duration::from_millis(350);

impl ChatTabView {
    /// Files, pull requests or pages were looked up.
    pub(super) fn links_found(&mut self, ctx: &mut ViewContext<Self>) {
        if self.links.poll() {
            self.rows.redraw();
        }
        if self.active {
            ctx.notify();
        }
    }

    pub(super) fn link_hovered(&mut self, target: &str, at: (f32, f32), entered: bool, ctx: &mut ViewContext<Self>) {
        self.links.set_window(super::picture_host::viewport(ctx));
        if !entered {
            self.links.hover_leave(target);
            return self.close_link_card_later(target.to_string(), ctx);
        }
        if self.links.hover_enter(target, at) {
            let target = target.to_string();
            ctx.spawn(Timer::after(LINK_REST), move |view, _, ctx| view.link_rested(&target, ctx));
        }
    }

    pub(super) fn link_card_hovered(&mut self, on: bool, ctx: &mut ViewContext<Self>) {
        self.links.card_hover(on);
        if let Some(target) = self.links.hover_target().filter(|_| !on) {
            self.close_link_card_later(target, ctx);
        }
    }

    fn close_link_card_later(&self, target: String, ctx: &mut ViewContext<Self>) {
        ctx.spawn(Timer::after(LINK_GRACE), move |view, _, ctx| view.link_leave(&target, ctx));
    }

    pub(super) fn open_linked_chat(&self, chat: Uuid, ctx: &mut ViewContext<Self>) {
        let host = self.host.clone();
        in_background(
            ctx,
            move || match host.chat(ChatRequest::List) {
                Ok(ChatAnswer::Chats { chats }) => chats
                    .into_iter()
                    .find(|found| found.id == chat)
                    .ok_or_else(|| dragent_host::client::CHAT_GONE.to_string()),
                Ok(_) => Err(dragent_host::client::CHAT_GONE.to_string()),
                Err(why) => Err(why),
            },
            |view, found, ctx| match found {
                Ok(chat) => {
                    let address = Address {
                        chat: Some(chat.id),
                        agent: chat.agent,
                        reading: None,
                        seen: SEEN_ALL,
                    };
                    ctx.emit(ChatTabEvent::OpenChat(address, Some(chat.folder)));
                }
                Err(why) => {
                    view.notice = Some(why);
                    ctx.notify();
                }
            },
        );
    }

    /// The pointer rested on a link long enough: its card opens.
    pub(super) fn link_rested(&mut self, target: &str, ctx: &mut ViewContext<Self>) {
        if self.links.rest(target) && self.active {
            ctx.notify();
        }
    }

    /// The grace after leaving a link and its card ran out.
    pub(super) fn link_leave(&mut self, target: &str, ctx: &mut ViewContext<Self>) {
        if self.links.leave_check(target) && self.active {
            ctx.notify();
        }
    }

    /// The file `target`, a link of a reply, names.
    pub(super) fn path_of(&self, target: &str) -> std::path::PathBuf {
        resolve_terminal_path(split_path_suffix(target).0, &self.folder)
    }

    /// A link in a reply: a web page, another chat, or a file the agent named.
    pub(super) fn open_target(&self, target: &str, ctx: &mut ViewContext<Self>) {
        if let Some(chat) = crate::chat::chat_links::chat_of(target) {
            return self.open_linked_chat(chat, ctx);
        }
        let event = if target.contains("://") || target.starts_with("mailto:") {
            ChatTabEvent::OpenLink(target.to_string())
        } else {
            let (path, line, column) = split_path_suffix(target);
            ChatTabEvent::OpenFile {
                path: resolve_terminal_path(path, &self.folder),
                line,
                column,
            }
        };
        ctx.emit(event);
    }
}
