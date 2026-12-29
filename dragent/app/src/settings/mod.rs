mod account_store;
mod action;
pub(crate) mod agent_account_detail;
mod agent_account_dialogs;
pub(crate) mod agent_accounts;
mod agent_accounts_page;
pub(crate) mod agent_screen;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod agent_update_optout;
mod api_key_check;
mod app_settings;
pub mod chat_box;
mod config;
pub(crate) mod connect_errors;
pub mod credentials;
pub mod git_consumers;
mod git_settings;
pub mod integrations;
pub mod local_models;
pub(crate) mod logout_confirm;
pub(crate) mod machines;
pub(crate) mod machines_reconnect;
pub(crate) mod machines_store;
pub mod mcp_config;
mod mobile;
mod nav;
pub(crate) mod usage;
pub(crate) use nav::{
    search_entries as settings_search_entries, SearchEntry as SettingsSearchEntry,
};
mod org_store;
pub mod plugin_settings;
pub(crate) mod project_config;
pub(crate) mod project_members;
mod projects;
mod projects_detail;
pub mod quick_commands;
pub(crate) mod render_memo;
mod settings_project_page;
pub(crate) mod settings_tasks_hosts;
pub mod task_settings;
pub(crate) mod tool_catalog;
pub use projects::ProjectSettingsAction;
pub(crate) use projects::{ProjectPageAction, ProjectSection, ProjectSettingsEntry};
pub mod pages;
pub(crate) mod row_split;
mod settings_account;
mod settings_agent;
mod settings_git;
mod settings_index;
mod settings_mcp_actions;
mod settings_misc;
mod settings_models;
mod settings_nav;
mod settings_org;
mod settings_plugins;
mod settings_shortcuts;
mod settings_skills;
mod settings_skills_actions;
mod settings_theme;
mod settings_view;
pub mod shortcut_settings;
pub mod telemetry_outbox;
mod theme_editor;
pub(crate) mod theme_library;
pub mod voice_settings;
pub(crate) mod widgets;
mod widgets_controls;
mod widgets_mcp;
mod widgets_nav;
mod widgets_panels;
mod widgets_rows;
mod widgets_shortcuts;

pub use account_store::{
    AccountData, AccountStore, AccountStoreEvent, ModelInfo as AccountModelInfo,
};
pub(crate) use widgets_rows::card_surface;
pub use action::{SettingsAction, SettingsSection};
pub use agent_accounts::AccountAction;
pub use app_settings::{
    AgentAutonomySettings, AgentBackend, AgentEffort, AgentModelFavorite, AgentUpdates,
    AppSettings, ApprovalMode, ContextScope, CustomModel, EmbeddingsBackend, IndexSettings,
    McpServerEntry, McpTransport, ProviderKeys, RailUsageWindow, AUTO_MODEL_ID, FREE_TIER_MODEL_ID,
};
pub use git_settings::{
    BranchPrefix, DiffView, GeneralSettings, GitSettings, JiraCasing, RepoSettings,
    RepoSettingsStore, ScGroupOrder, ScViewMode, WriterChoice,
};
pub use org_store::{OrgStore, OrgStoreEvent};
pub use plugin_settings::{
    DevPluginManifest, PluginSettings, SharingSettings, PLUGIN_CONSENT_VERSION,
};
pub use project_members::{MemberKind, ProjectMember};
pub use quick_commands::{QuickCommandAction, QuickCommandScope, TerminalQuickCommand};
pub use settings_view::{SettingsEvent, SettingsView};
pub use shortcut_settings::{
    AwakeMode, ComputerUseRequest, ComputerUseSettings, CtrlTabOrder, DevPermissionsSettings,
    PermissionReport, PermissionState, ShortcutSettings, TerminalShortcutPolicy,
};
pub use voice_settings::VoiceSettings;
