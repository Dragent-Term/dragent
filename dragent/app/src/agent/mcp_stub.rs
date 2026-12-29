//! Wasm stub for the MCP (Model Context Protocol) client.
//!
//! MCP spawns local processes and opens network connections to tool servers —
//! none of which the web viewer does. This module mirrors the public API of the
//! native `mcp` module (path-swapped in `agent/mod.rs`) so every `crate::agent::
//! mcp::*` call site type-checks on wasm and reports "no servers, no tools".
#![allow(dead_code, unused_variables)]

use once_cell::sync::Lazy;
use std::sync::RwLock;

/// No-op stand-in for the native runtime manager. Never constructed on wasm
/// (`MCP_MANAGER` stays `None`), so its methods are unreachable.
pub struct McpRuntimeManager {
    _private: (),
}

impl McpRuntimeManager {
    pub fn remove_server(&mut self, _name: &str) {}
}

pub static MCP_MANAGER: Lazy<RwLock<Option<McpRuntimeManager>>> = Lazy::new(|| RwLock::new(None));

/// Mirrors the native module's per-server state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpServerState {
    Connected,
    Connecting,
    NeedsSignIn,
    CommandNotFound,
    Unreachable,
    Failed(String),
}

impl McpServerState {
    pub fn label(&self) -> String {
        match self {
            Self::Connected => "Connected".to_string(),
            Self::Connecting => "Connecting…".to_string(),
            Self::NeedsSignIn => "Needs sign-in".to_string(),
            Self::CommandNotFound => "Command not found".to_string(),
            Self::Unreachable => "Can't reach".to_string(),
            Self::Failed(reason) if reason.is_empty() => "Failed".to_string(),
            Self::Failed(reason) => format!("Failed: {reason}"),
        }
    }
}

pub fn server_state(_server_name: &str) -> Option<McpServerState> {
    None
}

pub fn register_reconnect_notifier(_tx: async_channel::Sender<String>) {}

pub fn reinit_server(_name: &str, _on_done: Option<Box<dyn FnOnce() + Send + 'static>>) {}

pub fn is_mcp_oauth_callback(_url: &str) -> bool {
    false
}

pub fn handle_mcp_oauth_callback(_url: &str) {}

pub fn call_tool(_prefixed_name: &str, _args_json: &str) -> (String, bool) {
    (
        crate::i18n::translate(
            crate::agent::ids::MCP_WEB_UNAVAILABLE,
            "MCP is unavailable in the web viewer",
        ),
        false,
    )
}

pub fn call_prompt(_prefixed_name: &str, _args_json: &str) -> (String, bool) {
    (
        crate::i18n::translate(
            crate::agent::ids::MCP_WEB_UNAVAILABLE,
            "MCP is unavailable in the web viewer",
        ),
        false,
    )
}

pub fn call_resource(_prefixed_name: &str) -> (String, bool) {
    (
        crate::i18n::translate(
            crate::agent::ids::MCP_WEB_UNAVAILABLE,
            "MCP is unavailable in the web viewer",
        ),
        false,
    )
}

pub fn tool_count_for(_server_name: &str) -> usize {
    0
}

pub fn tool_annotations(
    _prefixed_name: &str,
) -> Option<dragent_agent::approval_policy::McpToolAnnotations> {
    None
}

pub fn prompt_count_for(_server_name: &str) -> usize {
    0
}

pub fn resource_count_for(_server_name: &str) -> usize {
    0
}

pub fn tools_for(_server_name: &str) -> Vec<String> {
    Vec::new()
}

pub fn prompts_for(_server_name: &str) -> Vec<String> {
    Vec::new()
}

pub fn resources_for(_server_name: &str) -> Vec<String> {
    Vec::new()
}

pub fn all_tool_defs() -> Vec<(String, String, String)> {
    Vec::new()
}

pub fn all_prompt_defs() -> Vec<(String, String, String)> {
    Vec::new()
}

pub fn all_resource_defs() -> Vec<(String, String, String)> {
    Vec::new()
}

// ── On-demand tool exposure (nothing to load in the web viewer) ─────────────

pub const MCP_ON_DEMAND_THRESHOLD: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolSearchHit {
    pub name: String,
    pub server: String,
    pub description: String,
    pub schema_json: String,
}

pub fn on_demand_setting_enabled() -> bool {
    false
}

pub fn on_demand_active(_tool_count: usize) -> bool {
    false
}

pub fn on_demand_active_for(_setting_enabled: bool, _tool_count: usize) -> bool {
    false
}

pub fn mcp_tool_search_def() -> (String, String, String) {
    (
        "mcp_tool_search".to_string(),
        "Search MCP tools.".to_string(),
        r#"{"type":"object","properties":{}}"#.to_string(),
    )
}

pub fn mcp_tool_call_def() -> (String, String, String) {
    (
        "mcp_tool_call".to_string(),
        "Call an MCP tool.".to_string(),
        r#"{"type":"object","properties":{}}"#.to_string(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerSummary {
    pub name: String,
    pub tool_count: usize,
    pub sample_tools: Vec<String>,
}

pub fn summarise_servers(_defs: &[(String, String, String)]) -> Vec<McpServerSummary> {
    Vec::new()
}

pub fn on_demand_prompt_line(_defs: &[(String, String, String)]) -> Option<String> {
    None
}

pub fn search_tools(_query: &str, _server: Option<&str>, _max: usize) -> Vec<McpToolSearchHit> {
    Vec::new()
}

pub fn tool_info(_name: &str) -> Option<McpToolSearchHit> {
    None
}
