//! Importing MCP servers from another agent's config, plus the stored
//! OAuth token-file helpers. Moved verbatim from `settings_view.rs`;
//! behaviour unchanged.
use super::{SettingsEvent, SettingsView};
use crate::settings::app_settings::{McpServerEntry, McpTransport};
use warpui::ViewContext;

impl SettingsView {
    pub(crate) fn import_claude_desktop(&mut self, ctx: &mut ViewContext<Self>) {
        let config_path =
            dirs::config_dir().map(|d| d.join("claude").join("claude_desktop_config.json"));
        let Some(path) = config_path else {
            self.mcp_status_message = Some(crate::i18n::translate("settings.view.no-config-dir", "Could not locate config directory.").to_string());
            return;
        };
        let Ok(content) = std::fs::read_to_string(&path) else {
            self.mcp_status_message =
                Some(crate::i18n::translate("settings.view.no-claude-config", "No Claude Desktop config found. Install Claude Desktop first.").to_string());
            return;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) else {
            self.mcp_status_message = Some(crate::i18n::translate("settings.view.parse-failed", "Failed to parse Claude Desktop config.").to_string());
            return;
        };

        let mut added = 0usize;
        let mut skipped = 0usize;
        if let Some(servers) = json.get("mcpServers").and_then(|v| v.as_object()) {
            for (name, cfg) in servers {
                if self
                    .app_settings
                    .mcp_servers
                    .iter()
                    .any(|s| &s.name == name)
                {
                    skipped += 1;
                    continue;
                }
                let command = cfg
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let args: Vec<String> = cfg
                    .get("args")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let env: std::collections::HashMap<String, String> = cfg
                    .get("env")
                    .and_then(|v| v.as_object())
                    .map(|o| {
                        o.iter()
                            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();

                if command.is_empty() {
                    skipped += 1;
                    continue;
                }

                self.app_settings.mcp_servers.push(McpServerEntry {
                    name: name.clone(),
                    command,
                    transport: McpTransport::Stdio,
                    args,
                    env,
                    enabled: true,
                    bearer_token: None,
                    auth_url: None,
                    token_url: None,
                    oauth_scope: None,
                    sync_agents: Vec::new(),
                    disabled_tools: Vec::new(),
                });
                added += 1;
            }
        }

        if added > 0 {
            self.persist_mcp_servers(ctx);
            ctx.emit(SettingsEvent::AppSettingsChanged);
        }
        self.mcp_status_message = Some(match (added, skipped) {
            (0, 0) => crate::i18n::translate("settings.view.no-servers-found", "No MCP servers found in Claude Desktop config.").to_string(),
            (a, 0) => crate::i18n::translate_fmt("settings.mcp_import.imported-a-server-s-from-claude-desktop", "Imported {a} server(s) from Claude Desktop.", &[("a", a.to_string().as_str())]),
            (0, s) => crate::i18n::translate_fmt("settings.mcp_import.all-s-claude-desktop-server-s-already-configured", "All {s} Claude Desktop server(s) already configured.", &[("s", s.to_string().as_str())]),
            (a, s) => crate::i18n::translate_fmt("settings.mcp_import.imported-a-server-s-skipped-s-already-present", "Imported {a} server(s); skipped {s} already present.", &[("a", a.to_string().as_str()), ("s", s.to_string().as_str())]),
        });
    }
}

/// Remove the stored OAuth token file for an MCP server.
pub(crate) fn clear_mcp_token_file(server_name: &str) {
    let safe: String = server_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = dragent_paths::platform_support()
        .join("mcp-tokens")
        .join(format!("{safe}.json"));
    let _ = std::fs::remove_file(path);
}

/// Returns true if a stored OAuth token exists for this MCP server name.
pub fn mcp_token_exists(server_name: &str) -> bool {
    let safe: String = server_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    dragent_paths::platform_support()
        .join("mcp-tokens")
        .join(format!("{safe}.json"))
        .exists()
}
