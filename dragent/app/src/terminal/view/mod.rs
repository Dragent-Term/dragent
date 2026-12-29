// `actions` (pure action/hint enums) moved to the shared `dragent_viewer` crate.
pub use dragent_viewer::terminal::view::actions;
mod agent_box;
mod driven;
pub(crate) mod copied_toast;
pub(crate) mod copy_confirmation;
pub(crate) mod terminal_agent;
pub(crate) mod terminal_astrips;
pub(crate) mod terminal_blocks;
pub(crate) mod terminal_confirm;
pub(crate) mod terminal_gitops;
pub mod terminal_helpers;
pub(crate) mod terminal_keyhandler;
pub(crate) mod terminal_overlays;
mod quote_bar;
mod terminal_phone_agent;
mod terminal_account;
mod terminal_suggestion;
pub(crate) mod terminal_tour;
pub(crate) mod agent_back;
pub(crate) mod agent_pages;
pub(crate) mod agent_show;
mod terminal_open;

pub(crate) mod terminal_chips;
pub(crate) mod terminal_gitdiff;
pub(crate) mod terminal_panels;
pub(crate) mod terminal_pictures;
pub(crate) mod terminal_panels_model;

pub(crate) mod terminal_history;
pub(crate) mod terminal_host_wait;
pub(crate) mod terminal_mouse;
pub(crate) mod terminal_render_a;

pub(crate) mod terminal_command;
pub(crate) mod terminal_scan;
pub(crate) mod terminal_voice;

pub(crate) mod height_sync;
pub(crate) mod terminal_input;
pub(crate) mod terminal_input_position;
pub(crate) mod terminal_input_position_agent;
pub(crate) mod terminal_lifecycle;
pub(crate) mod terminal_viewport;

pub(crate) mod terminal_session;
pub(crate) mod terminal_session_impl;

pub(crate) mod terminal_side_shell;
mod paint_index;

pub mod terminal_agent_actions;
pub(crate) mod terminal_blocks_actions;
pub(crate) mod terminal_correction_actions;
pub(crate) mod terminal_git_actions;
pub(crate) mod terminal_history_actions;
pub(crate) mod terminal_input_actions;
pub(crate) mod terminal_side_actions;
pub(crate) mod terminal_viewer_actions;

pub mod terminal_view;
pub(crate) mod terminal_view_impl;

#[cfg(test)]
mod agent_box_tests;
#[cfg(test)]
mod agent_show_tests;
#[cfg(test)]
mod terminal_copy_tests;
#[cfg(test)]
mod terminal_flood_tests;
#[cfg(test)]
mod terminal_open_tests;
#[cfg(test)]
mod terminal_focus_tests;
#[cfg(test)]
mod terminal_host_alt_tests;

pub(crate) use terminal_panels_model::effort_slider_preview;
pub use terminal_view::TerminalView;

pub(crate) mod acp_conversation;
pub(crate) mod agent_launch_choices;
pub(crate) mod chat_mentions;
pub(crate) mod chat_menu;
pub(crate) mod cli_question;
pub(crate) mod terminal_acp_chat;
mod terminal_agent_reply;
pub(crate) mod terminal_agent_transcript;
pub(crate) mod terminal_cli_chat;
pub(crate) mod terminal_cli_chat_composer;
pub(crate) mod terminal_cli_chat_conversation;
pub(crate) mod terminal_cli_chat_pickers;
pub(crate) mod terminal_cli_chat_prompt;
