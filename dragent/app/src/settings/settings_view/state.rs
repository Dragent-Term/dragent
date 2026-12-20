//! Draft and page-local state structs for the settings pane (MCP server
//! form, custom model form, skill form, organisation pages). Moved
//! verbatim from `settings_view.rs`; behaviour unchanged.
use crate::settings::app_settings::McpTransport;
use crate::workspace::InputEditor;
use warpui::ViewHandle;

/// Live draft state while the MCP add/edit form is open.
pub(crate) struct McpServerDraft {
    pub name_editor: ViewHandle<InputEditor>,
    pub command_editor: ViewHandle<InputEditor>,
    pub args_editor: ViewHandle<InputEditor>,
    pub env_editor: ViewHandle<InputEditor>,
    pub bearer_token_editor: ViewHandle<InputEditor>,
    // Mirror values kept in sync by UpdateMcpDraftField actions.
    pub name: String,
    pub command: String,
    pub args_raw: String, // one arg per line
    pub env_raw: String,  // KEY=VALUE lines
    pub bearer_token: String,
    pub transport: McpTransport,
    /// None = creating a new server; Some(i) = editing server at index i.
    pub editing_index: Option<usize>,
    /// Other agents to also write this server into (agent keys).
    pub sync_agents: Vec<String>,
}

/// Live draft state while the custom model add/edit modal is open.
pub(crate) struct CustomModelDraft {
    pub name_editor: ViewHandle<InputEditor>,
    pub base_url_editor: ViewHandle<InputEditor>,
    pub model_id_editor: ViewHandle<InputEditor>,
    pub api_key_editor: ViewHandle<InputEditor>,
    // Mirror values kept in sync by UpdateProviderKey actions from the editors.
    pub name: String,
    pub base_url: String,
    pub model_id: String,
    pub api_key: String,
    /// Wire protocol for the endpoint. No picker in the modal yet (UI
    /// follow-up) — preserved across edits, settable via config, defaulting
    /// to chat completions for new entries.
    pub endpoint_style: dragent_agent::direct::CustomEndpointStyle,
    /// None = creating a new model; Some(i) = editing model at index i.
    pub editing_index: Option<usize>,
}

/// Text fields on the Organisation pages, created on first visit.
pub(crate) struct OrgEditors {
    pub invite_email: ViewHandle<InputEditor>,
    pub team_name: ViewHandle<InputEditor>,
    pub new_org_name: ViewHandle<InputEditor>,
}

/// View-local state of the Organisation pages (server data lives in `OrgStore`).
pub(crate) struct OrgPageState {
    pub editors: Option<OrgEditors>,
    pub switcher_open: bool,
    pub create_open: bool,
    /// Plan list shows annual prices (the dashboard's default) or monthly.
    pub show_annual: bool,
    pub invite_role: String,
    pub invite_email: String,
    pub team_name: String,
    pub new_org_name: String,
    /// Destructive action awaiting its second click (e.g. "remove:<user>").
    pub confirm: Option<String>,
    /// Remaining 5 s refreshes after a checkout opened in the browser.
    pub purchase_watch: u32,
    /// Credit balance and plan when that checkout opened.
    pub purchase_baseline: Option<(i64, Option<String>)>,
}

impl Default for OrgPageState {
    fn default() -> Self {
        Self {
            editors: None,
            switcher_open: false,
            create_open: false,
            show_annual: true,
            invite_role: "member".to_string(),
            invite_email: String::new(),
            team_name: String::new(),
            new_org_name: String::new(),
            confirm: None,
            purchase_watch: 0,
            purchase_baseline: None,
        }
    }
}

pub(crate) struct SkillDraft {
    pub name_editor: ViewHandle<InputEditor>,
    pub description_editor: ViewHandle<InputEditor>,
    pub body_editor: ViewHandle<InputEditor>,
    pub project_scope: bool,
    pub disable_model_invocation: bool,
}
