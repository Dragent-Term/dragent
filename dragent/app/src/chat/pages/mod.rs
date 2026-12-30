//! Live pages in a chat reply.
//!
//! An agent can answer with a small working page: a chart, a mockup, a
//! comparison with buttons. It is code written by an agent, so it is kept
//! apart from everything else:
//!
//! - [`document`] wraps it in our shell with a strict Content-Security-Policy
//!   and a bridge that reports only its height, a link, an image, Escape and
//!   how it is used.
//! - [`message`] checks those messages; anything else is ignored, and a page
//!   that keeps growing by itself is frozen at its height.
//! - [`web`] runs it in one private web view: no storage, no network, no
//!   downloads, no new windows, no file access, and no navigation but the
//!   first load.
//! - [`pool`] keeps at most three live at once, keeping one the person
//!   clicked in.
//! - [`element`] draws the block in the conversation: a picture until it is
//!   pointed at, then the live page over the visible part only.
//! - [`app_host`] is what an app an MCP tool came with finds around it.
//! - [`beside`] puts it next to the conversation.
//! - [`preview`] draws a page out of sight: its picture in the conversation,
//!   and what the agent's `page_preview` tool answers with.

pub mod app_host;
pub mod beside;
pub mod document;
pub mod element;
pub mod message;
pub mod pool;
pub mod preview;
pub mod screen;
pub mod web;

/// A page in a conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub id: uuid::Uuid,
    pub title: String,
    /// What it is told, when it is an app an MCP tool came with.
    pub app: Option<std::sync::Arc<app_host::AppParts>>,
}
