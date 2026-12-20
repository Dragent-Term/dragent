//! MCP server settings shared by the desktop and headless host.
use serde::{Deserialize, Serialize};
fn default_true() -> bool {
    true
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    #[default]
    Stdio,
    Sse,
}

impl McpTransport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Sse => "SSE",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpServerEntry {
    pub name: String,
    /// stdio: the executable to run. SSE: the HTTP endpoint URL.
    pub command: String,
    #[serde(default)]
    pub transport: McpTransport,
    /// Extra CLI arguments (stdio only).
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables injected into the server process (stdio only).
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    /// Whether this server is active. Disabled servers are saved but not started.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional Bearer token for SSE servers that require HTTP Authorization headers.
    #[serde(default)]
    pub bearer_token: Option<String>,
    /// OAuth 2.0 authorization endpoint (SSE servers that use browser-based auth).
    #[serde(default)]
    pub auth_url: Option<String>,
    /// OAuth 2.0 token exchange endpoint.
    #[serde(default)]
    pub token_url: Option<String>,
    /// Space-separated OAuth scopes to request (e.g. "read write").
    #[serde(default)]
    pub oauth_scope: Option<String>,
    /// Other coding agents this server is also written into (their keys,
    /// e.g. "claude", "codex"); see `agent::mcp::agent_sync`.
    #[serde(default)]
    pub sync_agents: Vec<String>,
    /// Tools hidden from the agent for this server, by the server's own tool
    /// name. Empty means every tool is offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_tools: Vec<String>,
}

impl McpServerEntry {
    /// Full command string for display (command + args joined).
    pub fn display_command(&self) -> String {
        if self.args.is_empty() {
            self.command.clone()
        } else {
            format!("{} {}", self.command, self.args.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_tools_round_trip_and_old_entries_still_load() {
        // A file written before the field existed loads with it empty.
        let old: McpServerEntry =
            serde_json::from_str(r#"{"name":"linear","command":"npx"}"#).unwrap();
        assert!(old.disabled_tools.is_empty());

        let with: McpServerEntry = serde_json::from_str(
            r#"{"name":"linear","command":"npx","disabled_tools":["get_or_create_issue"]}"#,
        )
        .unwrap();
        assert_eq!(with.disabled_tools, vec!["get_or_create_issue"]);

        let json = serde_json::to_value(&with).unwrap();
        assert_eq!(json["disabled_tools"][0], "get_or_create_issue");
        let back: McpServerEntry = serde_json::from_value(json).unwrap();
        assert_eq!(back.disabled_tools, with.disabled_tools);

        // An empty list is not written at all.
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("disabled_tools").is_none());
    }
}
