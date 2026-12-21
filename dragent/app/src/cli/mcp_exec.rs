//! `dragent mcp exec <server>`: start a stdio MCP server from the person's
//! Dragent settings with the environment Dragent holds, so an agent's own
//! config file never carries its secrets.
//!
//! Agents' entries point here (see `mcp_agent_sync`); stdio is the agent's
//! channel, so nothing is printed to stdout except the server's own messages.

use std::process::Command;

use crate::settings::{McpServerEntry, McpTransport};

pub fn run(args: &[String]) -> Result<String, String> {
    let name = args.first().ok_or_else(|| usage().to_string())?;
    if args.len() > 1 {
        return Err(format!("unexpected argument “{}”.\n{}", args[1], usage()));
    }
    let entries = crate::settings::mcp_config::load_from_path(
        &crate::settings::mcp_config::global_mcp_path(),
    );
    let entry = server_named(&entries, name)?;

    let mut environment = entry.env.clone();
    // Like the in-app client: an empty value means "fill in the signed-in
    // token", and GitHub's server reads GITHUB_TOKEN.
    if let Some(token) = crate::agent::local_tools::load_mcp_token(&entry.name)
        .as_ref()
        .and_then(|stored| stored["access_token"].as_str())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
    {
        if entry.name.eq_ignore_ascii_case("github") {
            environment
                .entry("GITHUB_TOKEN".into())
                .or_insert(token.clone());
        }
        for value in environment.values_mut() {
            if value.is_empty() {
                *value = token.clone();
            }
        }
    }

    let status = Command::new(&entry.command)
        .args(&entry.args)
        .envs(&environment)
        .status()
        .map_err(|error| format!("Couldn't start “{name}” ({}): {error}", entry.command))?;
    std::process::exit(status.code().unwrap_or(1));
}

fn server_named<'a>(
    entries: &'a [McpServerEntry],
    name: &str,
) -> Result<&'a McpServerEntry, String> {
    let entry = entries
        .iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| {
            format!("No MCP server named “{name}” in Dragent → Settings → MCP Servers.")
        })?;
    if entry.transport != McpTransport::Stdio {
        return Err(format!(
            "“{name}” is a remote server: agents reach it through Dragent's MCP gateway."
        ));
    }
    if !entry.enabled {
        return Err(format!(
            "“{name}” is turned off in Dragent → Settings → MCP Servers."
        ));
    }
    Ok(entry)
}

fn usage() -> &'static str {
    "usage: dragent mcp exec <server>"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, transport: &str, enabled: bool) -> McpServerEntry {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "command": "npx",
            "transport": transport,
            "enabled": enabled,
        }))
        .unwrap()
    }

    #[test]
    fn only_an_enabled_stdio_server_can_be_started() {
        let entries = [
            entry("files", "stdio", true),
            entry("off", "stdio", false),
            entry("web", "sse", true),
        ];
        assert_eq!(server_named(&entries, "files").unwrap().name, "files");
        assert!(server_named(&entries, "off")
            .unwrap_err()
            .contains("turned off"));
        assert!(server_named(&entries, "web")
            .unwrap_err()
            .contains("remote server"));
        assert!(server_named(&entries, "missing")
            .unwrap_err()
            .contains("No MCP server named"));
    }
}
