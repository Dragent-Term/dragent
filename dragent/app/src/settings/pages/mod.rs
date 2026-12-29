//! Settings page content renderers.

mod about;
pub(crate) mod account;
mod agent;
mod appearance;
mod appearance_chat;
mod appearance_themes;
mod code_index;
mod computer_use;
mod dev_permissions;
pub(crate) mod integrations;
mod keyboard;
mod mobile;
mod models;
pub(crate) mod notifications;
mod org;
mod privacy;
pub(crate) mod quick_commands;
mod skills;
mod stub;
mod system_new;
mod terminal;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod terminal_agent;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod commit_agent;
pub(crate) mod voice;
mod workflow;

pub use super::projects::render_projects;
pub use about::render_about;
pub use account::render_account;
pub(crate) use agent::agent_page_menu;
pub use agent::{render_agent_general, render_agent_mcp};
pub use appearance::render_appearance;
pub(crate) use appearance_themes::{render_theme_dialog, render_theme_editor};
pub use code_index::render_code_index;
pub use computer_use::render_computer_use;
pub use dev_permissions::render_developer_permissions;
pub use integrations::{render_integration_dialog, render_integrations};
pub use keyboard::render_keyboard_shortcuts;
pub use mobile::render_mobile;
pub use mobile::render_mobile_overlay;
pub use models::render_agent_models;
pub use notifications::render_notifications;
pub use org::{render_billing, render_members, render_teams};
pub use privacy::render_privacy;
pub use quick_commands::render_quick_commands;
pub use skills::render_skills;
pub(crate) use skills::{render_skill_menu, SKILL_MENU_TAG};
pub use system_new::render_remote_access;
pub use terminal::render_terminal_input;
pub use voice::render_voice;
pub use workflow::{render_agent_commands, render_editor, render_general, render_version_control};
