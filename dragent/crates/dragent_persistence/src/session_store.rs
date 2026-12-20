//! Session persistence: layout/snapshot load and save, plus the
//! per-pane block and conversation storage.
//!
//! Implementation is split into sibling modules under
//! `session_store/` (layout, blocks) to keep every file under
//! the size limit; this file re-exports their public surface.

mod blocks;
mod layout;

pub use blocks::{
    clear_all_session_data, conversation_summaries_for_pane, copy_pane_blocks,
    delete_agent_blocks_for_pane, delete_blocks_for_pane, import_legacy_json,
    load_agent_blocks_for_pane, load_blocks_for_pane, load_conversation,
    max_sort_order_for_pane, pane_has_rows, recent_commands, save_agent_block,
    save_block, save_command_history, trim_agent_blocks_for_pane,
    trim_agent_conversations_for_pane, trim_blocks_for_pane, update_clear_gap,
};
pub use layout::{load_session, load_window_frame, save_session_snapshot, save_window_frame};
