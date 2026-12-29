//! The Chats section of the left sidebar: every conversation with an agent,
//! from every project, newest first. [`read`] makes the list in the
//! background, [`section`] draws the last one made.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use dragent_host::conversations::{Conversation, ConversationKey};
use uuid::Uuid;

use super::agent_now::Pass;

mod about;
#[cfg(not(target_family = "wasm"))]
mod acts;
#[cfg(all(test, not(target_family = "wasm")))]
mod acts_tests;
mod menu;
#[cfg(not(target_family = "wasm"))]
mod read;
#[cfg(all(test, not(target_family = "wasm")))]
mod read_tests;
mod row;
mod section;
#[cfg(test)]
mod section_tests;
#[cfg(not(target_family = "wasm"))]
mod show;
mod state;
#[cfg(all(test, not(target_family = "wasm")))]
mod test_service;
#[cfg(target_family = "wasm")]
mod web;

pub(crate) use about::about_preview;
pub(crate) use menu::menu_overlay;
#[cfg(not(target_family = "wasm"))]
pub(super) use read::in_background;
pub(super) use section::{render_chats_section, SectionProps};
pub(crate) use state::{OpenMenu, Part, SectionAction, SectionState};

/// One row, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatRow {
    pub conversation: Conversation,
    /// The project's name, or "No project".
    pub place: String,
    /// The computer it is on, unless it is this one.
    pub machine: Option<String>,
    /// That computer can't be reached now: what it said last.
    pub offline: bool,
    /// It is the one in front.
    pub active: bool,
}

/// What the section shows, newest first; Done apart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub rows: Vec<ChatRow>,
    pub done: Vec<ChatRow>,
}

#[derive(Default)]
pub(crate) struct ChatList {
    /// The left panel has the same one.
    pub shown: RefCell<Rc<Shown>>,
    #[cfg(not(target_family = "wasm"))]
    reader: read::Reader,
    #[cfg(not(target_family = "wasm"))]
    question: acts::Question,
}

/// What a row or the section's header asks of the workspace.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatListAction {
    Open(ConversationKey),
    /// A new chat in Home.
    New,
    /// A new chat in this project's folder.
    NewIn(PathBuf),
    /// Look again now.
    Refresh,
    Rename { row: ConversationKey, title: String },
    /// Have its agent find another title.
    NameAgain(ConversationKey),
    Snooze { row: ConversationKey, until_ms: Option<i64> },
    SetDone { row: ConversationKey, done: bool },
    /// Asks first.
    Delete(ConversationKey),
    DeleteConfirmed(ConversationKey),
    DeleteCancelled,
    /// Let the agent do what it asked for, this once.
    Allow { chat: Uuid, folder: PathBuf, pass: Pass },
}
