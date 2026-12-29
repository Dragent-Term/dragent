//! The chat view of an agent conversation: the layout rules ([`layout`]),
//! how a terminal agent's tool calls read as steps ([`steps`]), the desktop
//! elements that draw it ([`view`]), and how a long or streaming one is paced
//! ([`pacing`]) and scrolled ([`transcript`]). An agent chat's saved entries
//! become rows in [`from_events`]; its rows emit [`actions`]. [`tab`] is
//! the workspace tab that shows one.

pub mod actions;
pub mod ask_card;
pub mod composer;
mod detail;
mod detail_view;
pub mod diff_comment;
pub mod dragent;
pub(crate) mod in_terminal;
pub mod file_preview;
pub mod form;
pub mod form_card;
pub mod form_files;
pub mod from_events;
pub mod layout;
pub mod line_comment;
mod limit_card;
pub mod link_cards;
pub mod look;
pub mod media;
pub(crate) mod message;
pub(crate) mod undo;
pub mod pacing;
pub mod pages;
pub mod chat_links;
pub mod prompt_links;
mod handed_over;
mod passed_on;
#[cfg(not(target_family = "wasm"))]
pub mod read_aloud;
mod plan_card;
pub mod snooze;
pub mod step_detail;
pub mod steps;
pub mod subagent_view;
mod workflow_card;
pub mod subagents;
pub mod tab;
pub mod transcript;
mod turn_diff;
pub mod view;
mod went_wrong;
pub mod words;
pub mod work_shown;
pub mod workers;

/// Stable catalog IDs for chat surfaces (`chat.*`).
/// English fallbacks are the current UI copy (the bundled `en` catalog).
pub mod ids {
    pub const TALLY_COMMAND_ONE: &str = "chat.tally.command-one";
    pub const TALLY_COMMAND_OTHER: &str = "chat.tally.command-other";
    pub const TALLY_EDIT_ONE: &str = "chat.tally.edit-one";
    pub const TALLY_EDIT_OTHER: &str = "chat.tally.edit-other";
    pub const TALLY_READ_ONE: &str = "chat.tally.read-one";
    pub const TALLY_READ_OTHER: &str = "chat.tally.read-other";
    pub const TALLY_SEARCH_ONE: &str = "chat.tally.search-one";
    pub const TALLY_SEARCH_OTHER: &str = "chat.tally.search-other";
    pub const TALLY_FETCH_ONE: &str = "chat.tally.fetch-one";
    pub const TALLY_FETCH_OTHER: &str = "chat.tally.fetch-other";
    pub const TALLY_OTHER_ONE: &str = "chat.tally.other-step-one";
    pub const TALLY_OTHER_OTHER: &str = "chat.tally.other-step-other";
    pub const TALLY_REASONING: &str = "chat.tally.reasoning";
    pub const CLOCK_WAITING: &str = "chat.clock.waiting";
    pub const CLOCK_WORKING: &str = "chat.clock.working";
    pub const CLOCK_WORKING_ELAPSED: &str = "chat.clock.working-elapsed";
    pub const CLOCK_DONE: &str = "chat.clock.done";
    pub const CLOCK_SECONDS: &str = "chat.clock.seconds";
    pub const CLOCK_MINUTES_SECONDS: &str = "chat.clock.minutes-seconds";
    pub const YOU_SENDING: &str = "chat.you.sending";
    pub const YOU_QUEUED: &str = "chat.you.queued";
    pub const YOU_NOT_DELIVERED: &str = "chat.you.not-delivered";
    pub const STEP_FAILED: &str = "chat.step.failed";
    pub const CHANGES_ONE: &str = "chat.changes.one";
    pub const CHANGES_OTHER: &str = "chat.changes.other";
    pub const VERB_READING: &str = "chat.verb.reading";
    pub const VERB_READ: &str = "chat.verb.read";
    pub const VERB_SEARCHING: &str = "chat.verb.searching";
    pub const VERB_SEARCHED: &str = "chat.verb.searched";
    pub const VERB_LISTING: &str = "chat.verb.listing";
    pub const VERB_LISTED: &str = "chat.verb.listed";
    pub const VERB_DELETING: &str = "chat.verb.deleting";
    pub const VERB_DELETED: &str = "chat.verb.deleted";
    pub const VERB_WRITING: &str = "chat.verb.writing";
    pub const VERB_WROTE: &str = "chat.verb.wrote";
    pub const VERB_EDITING: &str = "chat.verb.editing";
    pub const VERB_EDITED: &str = "chat.verb.edited";
    pub const VERB_FETCHING: &str = "chat.verb.fetching";
    pub const VERB_FETCHED: &str = "chat.verb.fetched";
    pub const VERB_WEB_SEARCHING: &str = "chat.verb.web-searching";
    pub const VERB_WEB_SEARCHED: &str = "chat.verb.web-searched";
    pub const VERB_RUNNING: &str = "chat.verb.running";
    pub const VERB_TOOL: &str = "chat.verb.tool-fallback";
    pub const VERB_AGENT: &str = "chat.verb.agent-fallback";
    pub const VERB_PLAN_UPDATING: &str = "chat.verb.plan-updating";
    pub const VERB_PLAN_UPDATED: &str = "chat.verb.plan-updated";
    pub const VERB_THINKING: &str = "chat.verb.thinking";
    pub const VERB_THOUGHT: &str = "chat.verb.thought";
}
