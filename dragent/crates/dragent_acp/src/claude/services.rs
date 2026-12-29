//! Outside services (MCP servers) Claude Code can't use until the person
//! signs in to them.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};

use super::tools::text;
use super::{write_line, Claude};
use crate::rpc::RpcError;

/// Requests of this kind have no waiter: the answer is news.
const MARK: &str = "services-";
/// How often, and how many times, to look whether a sign-in went through.
const LOOK: Duration = Duration::from_secs(2);
const LOOKS: u32 = 150;

/// Ask which services there are and how they stand.
pub(super) fn question(count: u64) -> Value {
    json!({
        "type": "control_request",
        "request_id": format!("{MARK}{count}"),
        "request": {"subtype": "mcp_status"},
    })
}

/// The answer to [`question`], when `id` is one of its.
pub(super) fn is_answer(id: &str) -> bool {
    id.starts_with(MARK)
}

/// Those that wait for a sign-in. The person's connectors at Claude are left
/// out: they are signed in to there, and most people have some they don't use.
pub(super) fn read(answer: &Value) -> Option<Vec<String>> {
    let servers = answer.get("mcpServers")?.as_array()?;
    let kept_at_claude = |server: &Value| {
        ["source", "scope"].iter().any(|key| text(server, key).as_deref() == Some("claudeai"))
    };
    let mut names: Vec<String> = servers
        .iter()
        .filter(|server| text(server, "status").as_deref() == Some("needs-auth") && !kept_at_claude(server))
        .filter_map(|server| text(server, "name"))
        .collect();
    names.sort();
    Some(names)
}

impl Claude {
    /// Begin a sign-in; the page to open. News follows once it went through.
    pub(super) fn begin_sign_in(&self, service: &str) -> Result<String, RpcError> {
        let request = json!({"subtype": "mcp_authenticate", "serverName": service});
        let answer = self.control(request, Duration::from_secs(45))?;
        let url = text(&answer, "authUrl").filter(|url| url.starts_with("https://") || url.starts_with("http://"));
        let Some(url) = url else {
            return Err(RpcError::other("There is no page to sign in on."));
        };
        let (out, shared, newest) = (self.output()?, self.shared.clone(), self.connection.clone());
        let (connection, service) = (newest.load(Ordering::SeqCst), service.to_string());
        let looking = std::thread::Builder::new().name("claude-sign-in".into()).spawn(move || {
            for count in 0..LOOKS {
                std::thread::sleep(LOOK);
                let waits = shared.lock().is_ok_and(|s| !s.dead && s.sign_ins.contains(&service));
                if !waits || newest.load(Ordering::SeqCst) != connection {
                    return;
                }
                if write_line(&out, &question(u64::from(count))).is_err() {
                    return;
                }
            }
        });
        looking.map(|_| url).map_err(|error| RpcError::other(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_persons_own_servers_ask_for_a_sign_in() {
        let answer = json!({"mcpServers": [
            {"name": "linear", "status": "needs-auth", "scope": "user", "source": "user"},
            {"name": "github", "status": "connected", "scope": "user"},
            {"name": "broken", "status": "failed", "scope": "project"},
            {"name": "claude.ai Canva", "status": "needs-auth", "scope": "claudeai", "source": "claudeai"},
        ]});
        assert_eq!(read(&answer), Some(vec!["linear".to_string()]));
        assert_eq!(read(&json!({"subtype": "error"})), None);
    }
}
