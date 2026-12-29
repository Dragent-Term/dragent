//! Small apps that MCP tools come with (MCP Apps, SEP-1865).
//!
//! Claude Code reports a tool's `_meta.ui.resourceUri` in its `mcp_status`
//! answer, and reads a `ui://` resource when asked on the control channel
//! (`mcp_read_resource`). After a tool with one finishes, it is read and
//! sent with the tool's input and result. A read that fails is quiet: the
//! ordinary step stays.

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

use super::tools::text;
use super::{write_line, Output, Waiters};
use crate::rpc::Event;
use crate::tool_apps::{arguments, html, resource_of};
use crate::update::{ToolApp, Update};

/// How long a resource read may take.
const READ_WAIT: Duration = Duration::from_secs(30);
/// An app a tool declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub server: String,
    pub resource: String,
}

/// What is known about apps in one conversation.
#[derive(Default)]
pub struct Apps {
    /// MCP server -> tool -> `ui://` resource.
    servers: BTreeMap<String, BTreeMap<String, String>>,
    /// Tool calls whose input waits for their result, by the call's id.
    calls: HashMap<String, (String, Value)>,
}

/// A finished tool call whose app is to be read.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadRequest {
    pub call: String,
    pub service: String,
    pub title: String,
    pub app: App,
    pub input: Value,
    pub result: Value,
}

impl Apps {
    /// Take the app declarations in an `mcp_status` answer.
    pub fn learn(&mut self, answer: &Value) {
        let servers = answer
            .get("mcpServers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for server in servers {
            let Some(name) = text(server, "name") else {
                continue;
            };
            let tools = server
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            for tool in tools {
                let (Some(tool), Some(resource)) = (text(tool, "name"), resource_of(tool)) else {
                    continue;
                };
                self.servers
                    .entry(name.clone())
                    .or_default()
                    .insert(tool, resource);
            }
        }
    }

    /// Keep a tool call's input until its result comes.
    pub fn calling(&mut self, id: &str, name: &str, input: &Value) {
        if self.find(name).is_some() {
            self.calls
                .insert(id.to_string(), (name.to_string(), input.clone()));
        }
    }

    /// A tool call's result: its app, if it has one, with what the tool
    /// was called with.
    pub fn called(&mut self, id: &str, result: Value) -> Option<ReadRequest> {
        let (name, input) = self.calls.remove(id)?;
        let (server, tool, resource) = self.find(&name)?;
        Some(ReadRequest {
            call: id.to_string(),
            service: server.clone(),
            title: tool,
            app: App { server, resource },
            input,
            result,
        })
    }

    /// The server, tool and resource of the MCP tool called `name`
    /// (`mcp__server__tool`). The status answer has the server's own name.
    fn find(&self, name: &str) -> Option<(String, String, String)> {
        for (server, tools) in &self.servers {
            let prefix = format!("mcp__{}__", in_tool_name(server));
            let Some(tool) = name.strip_prefix(&prefix) else {
                continue;
            };
            if let Some(resource) = tools.get(tool) {
                return Some((server.clone(), tool.to_string(), resource.clone()));
            }
        }
        None
    }
}

/// A server's name as it is in its tools' names.
fn in_tool_name(server: &str) -> String {
    let plain = |c: char| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' };
    server.chars().map(plain).collect()
}

/// The control request that reads `resource` from `server`.
pub fn question(id: &str, server: &str, resource: &str) -> Value {
    json!({
        "type": "control_request",
        "request_id": id,
        "request": {"subtype": "mcp_read_resource", "serverName": server, "uri": resource},
    })
}

/// Read the app in the background and send it as [`Update::App`].
pub(super) fn ask(
    out: &Output,
    waiters: &Waiters,
    events: mpsc::Sender<Event>,
    session: String,
    read: ReadRequest,
) {
    let id = format!("app-{}", uuid::Uuid::new_v4());
    let (tx, rx) = mpsc::channel();
    let Ok(mut waiting) = waiters.lock() else {
        return;
    };
    waiting.insert(id.clone(), tx);
    drop(waiting);
    if let Err(error) = write_line(out, &question(&id, &read.app.server, &read.app.resource)) {
        if let Ok(mut waiting) = waiters.lock() {
            waiting.remove(&id);
        }
        log::warn!("[chat] couldn't read an app: {error}");
        return;
    }
    let waiters = waiters.clone();
    let reading = std::thread::Builder::new()
        .name("claude-app".into())
        .spawn(move || {
            let answer = rx.recv_timeout(READ_WAIT);
            // One that never answers isn't waited for any longer.
            if let Ok(mut waiting) = waiters.lock() {
                waiting.remove(&id);
            }
            let Ok(Ok(answer)) = answer else { return };
            let Some(html) = html(&answer) else { return };
            let app = ToolApp {
                call: read.call,
                service: read.service,
                title: read.title,
                resource: read.app.resource,
                html,
                input: arguments(read.input),
                result: read.result,
            };
            let _ = events.send(Event::Update {
                session_id: session,
                update: Update::App(app),
            });
        });
    if let Err(error) = reading {
        log::warn!("[chat] couldn't read an app: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Value {
        json!({"mcpServers": [
            {"name": "maps", "status": "connected", "tools": [
                {"name": "route", "_meta": {"ui": {"resourceUri": "ui://maps/route.html"}}},
                {"name": "plain"},
                {"name": "legacy", "_meta": {"ui/resourceUri": "ui://maps/old.html"}},
                {"name": "other", "_meta": {"ui": {"resourceUri": "https://not.ui/x"}}}
            ]},
            {"name": "clock", "status": "connected", "tools": [
                {"name": "route", "_meta": {"ui": {"resourceUri": "ui://clock/route.html"}}}
            ]}
        ]})
    }

    #[test]
    fn tool_meta_names_the_app_under_either_key() {
        let mut apps = Apps::default();
        apps.learn(&status());
        assert_eq!(
            apps.find("mcp__maps__route"),
            Some(("maps".into(), "route".into(), "ui://maps/route.html".into()))
        );
        assert_eq!(
            apps.find("mcp__maps__legacy"),
            Some(("maps".into(), "legacy".into(), "ui://maps/old.html".into()))
        );
        assert_eq!(apps.find("mcp__maps__plain"), None);
        assert_eq!(apps.find("mcp__maps__other"), None);
        // The same tool name on another server is that server's.
        assert_eq!(
            apps.find("mcp__clock__route")
                .map(|(_, _, resource)| resource),
            Some("ui://clock/route.html".into())
        );
        assert_eq!(apps.find("Bash"), None);
    }

    #[test]
    fn a_tool_with_an_app_is_read_each_time_it_finishes() {
        let mut apps = Apps::default();
        apps.learn(&status());
        apps.calling("c1", "mcp__maps__route", &json!({"from": "a"}));
        // A tool without an app is not kept.
        apps.calling("c2", "mcp__maps__plain", &json!({}));
        let read = apps
            .called("c1", json!({"ok": true}))
            .expect("read the app");
        assert_eq!(read.service, "maps");
        assert_eq!(read.title, "route");
        assert_eq!(read.input, json!({"from": "a"}));
        assert_eq!(read.result, json!({"ok": true}));
        // Another call has other data to show.
        apps.calling("c3", "mcp__maps__route", &json!({"from": "b"}));
        let again = apps.called("c3", Value::Null).expect("read it again");
        assert_eq!(again.input, json!({"from": "b"}));
        assert_eq!(apps.called("c3", Value::Null), None);
        assert_eq!(apps.called("c2", Value::Null), None);
    }

    #[test]
    fn a_servers_own_name_may_have_spaces_and_dots() {
        let mut apps = Apps::default();
        apps.learn(&json!({"mcpServers": [{"name": "claude.ai My Maps", "tools": [
            {"name": "route", "_meta": {"ui": {"resourceUri": "ui://maps/route.html"}}}
        ]}]}));
        let found = apps.find("mcp__claude_ai_My_Maps__route").expect("the app");
        // It is asked by the name the server has.
        assert_eq!(found.0, "claude.ai My Maps");
    }

    #[test]
    fn the_read_question_names_the_server_and_resource() {
        let asked = question("app-1", "maps", "ui://maps/route.html");
        assert_eq!(asked["request_id"], "app-1");
        assert_eq!(asked["request"]["subtype"], "mcp_read_resource");
        assert_eq!(asked["request"]["serverName"], "maps");
        assert_eq!(asked["request"]["uri"], "ui://maps/route.html");
    }

    #[test]
    fn a_tools_app_is_read_after_it_finishes() {
        use std::sync::Arc;
        use std::time::Duration;

        use crate::tests::scripted;
        use crate::{ChatDriver, Claude, Event, Update};

        let (reader, writer) = scripted(|m| match m["type"].as_str() {
            Some("control_request") => {
                let id = m["request_id"].clone();
                let ok = |response: Value| json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}});
                match m["request"]["subtype"].as_str() {
                    Some("initialize") => vec![ok(
                        json!({"models": [{"value": "default", "displayName": "Default"}]}),
                    )],
                    Some("mcp_status") => vec![ok(json!({"mcpServers": [
                        {"name": "maps", "status": "connected", "tools": [
                            {"name": "route", "_meta": {"ui": {"resourceUri": "ui://maps/route.html"}}}
                        ]}
                    ]}))],
                    Some("mcp_read_resource") => {
                        assert_eq!(m["request"]["serverName"], "maps");
                        assert_eq!(m["request"]["uri"], "ui://maps/route.html");
                        vec![ok(
                            json!({"contents": [{"uri": "ui://maps/route.html", "mimeType": "text/html", "text": "<p>app</p>"}]}),
                        )]
                    }
                    _ => vec![],
                }
            }
            Some("user") => vec![
                json!({"type": "assistant", "message": {"id": "m1", "content": [
                    {"type": "tool_use", "id": "c1", "name": "mcp__maps__route", "input": {"from": "a"}}
                ]}}),
                json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": "c1", "content": [{"type": "text", "text": "ok"}], "is_error": false}
                ]}, "mcp_meta": {"structuredContent": {"km": 3}}}),
                json!({"type": "result", "subtype": "success", "is_error": false}),
            ],
            _ => vec![],
        });
        let claude = Arc::new(Claude::over(reader, writer));
        let events = claude.take_events().unwrap();
        let session = claude.open(std::path::Path::new("/tmp"), None).unwrap();
        claude.prompt(&session.id, "route it").unwrap();
        let mut app = None;
        while let Ok(event) = events.recv_timeout(Duration::from_secs(2)) {
            if let Event::Update {
                update: Update::App(found),
                ..
            } = event
            {
                app = Some(found);
            }
        }
        let app = app.expect("the app was read");
        assert_eq!(app.service, "maps");
        assert_eq!(app.title, "route");
        assert_eq!(app.html, "<p>app</p>");
        assert_eq!(app.input, json!({"from": "a"}));
        assert_eq!(
            app.result,
            json!({"content": [{"type": "text", "text": "ok"}], "structuredContent": {"km": 3}})
        );
    }
}
