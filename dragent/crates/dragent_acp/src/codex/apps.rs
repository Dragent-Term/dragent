//! Small apps that MCP tools come with (MCP Apps, SEP-1865).
//!
//! Codex's `mcpToolCall` item says which `ui://` resource its app uses
//! (`mcpAppUi.resourceUri`, or the older `mcpAppResourceUri`), what the tool was
//! called with and what it answered. The app-server reads the resource
//! (`mcpServer/resource/read`); it is read after each call and sent with
//! the tool's input and result. A read that fails is quiet.

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use super::items::text;
use super::State;
use crate::rpc::Event;
use crate::tool_apps::{arguments, html, resource_of, result};
use crate::update::{ToolApp, Update};

/// How long a resource read may take.
const READ_WAIT: Duration = Duration::from_secs(30);
/// What is known about apps in one conversation.
#[derive(Default)]
pub struct Apps {
    /// MCP server -> tool -> `ui://` resource, from `mcpServerStatus/list`.
    servers: BTreeMap<String, BTreeMap<String, String>>,
}

impl Apps {
    /// Take the app declarations in an `mcpServerStatus/list` answer.
    pub fn learn(&mut self, answer: &Value) {
        let servers = answer
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for server in servers {
            let Some(name) = text(server, "name") else {
                continue;
            };
            let Some(tools) = server.get("tools").and_then(Value::as_object) else {
                continue;
            };
            for (tool, meta) in tools {
                if let Some(resource) = resource_of(meta) {
                    self.servers
                        .entry(name.clone())
                        .or_default()
                        .insert(tool.clone(), resource);
                }
            }
        }
    }

    /// The app of `server`'s `tool`, when the status answer named one.
    pub fn resource(&self, server: &str, tool: &str) -> Option<&str> {
        self.servers.get(server)?.get(tool).map(String::as_str)
    }
}

/// The `ui://` resource an item came with.
fn item_resource(item: &Value) -> Option<String> {
    if let Some(uri) = item
        .pointer("/mcpAppUi/resourceUri")
        .and_then(Value::as_str)
    {
        return uri.starts_with("ui://").then(|| uri.to_string());
    }
    let older = text(item, "mcpAppResourceUri")?;
    older.starts_with("ui://").then_some(older)
}

/// Read a finished MCP tool's app in the background and send it as
/// [`Update::App`].
pub(super) fn read(
    state: &Mutex<State>,
    events: &mpsc::Sender<Event>,
    session_id: &str,
    thread: &str,
    item: &Value,
) {
    if item.get("type").and_then(Value::as_str) != Some("mcpToolCall") {
        return;
    }
    let (Some(server), Some(tool)) = (text(item, "server"), text(item, "tool")) else {
        return;
    };
    let (peer, resource) = {
        let Ok(mut state) = state.lock() else { return };
        let resource =
            item_resource(item).or_else(|| state.apps.resource(&server, &tool).map(str::to_string));
        let Some(resource) = resource.filter(|uri| uri.starts_with("ui://")) else {
            return;
        };
        let Some(peer) = state.peer.upgrade() else {
            return;
        };
        (peer, resource)
    };
    let call = text(item, "id").unwrap_or_default();
    let input = arguments(item.get("arguments").cloned().unwrap_or_default());
    let answer = item.get("result").filter(|answer| answer.is_object());
    let failure = item.pointer("/error/message");
    let result = result(
        answer.and_then(|answer| answer.get("content")).or(failure).unwrap_or(&Value::Null),
        answer.and_then(|answer| answer.get("structuredContent")),
        failure.is_some(),
    );
    let (events, session_id, thread) = (events.clone(), session_id.to_string(), thread.to_string());
    let spawned = std::thread::Builder::new().name("codex-app".into()).spawn(move || {
        let ask = json!({"server": server, "uri": resource, "threadId": thread, "originCallId": call});
        let Ok(answer) = peer.request("mcpServer/resource/read", ask, Some(READ_WAIT)) else { return };
        let Some(html) = html(&answer) else { return };
        let app = ToolApp {
            call,
            service: server,
            title: tool,
            resource,
            html,
            input,
            result,
        };
        let _ = events.send(Event::Update { session_id, update: Update::App(app) });
    });
    if let Err(error) = spawned {
        log::warn!("[chat] couldn't read an app: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Value {
        json!({"data": [
            {"name": "maps", "authStatus": "oAuth", "tools": {
                "route": {"name": "route", "_meta": {"ui": {"resourceUri": "ui://maps/route.html"}}},
                "plain": {"name": "plain"},
                "legacy": {"name": "legacy", "_meta": {"ui/resourceUri": "ui://maps/old.html"}},
                "web": {"name": "web", "_meta": {"ui": {"resourceUri": "https://x/y"}}}
            }},
            {"name": "clock", "authStatus": "oAuth", "tools": {
                "route": {"name": "route", "_meta": {"ui": {"resourceUri": "ui://clock/route.html"}}}
            }}
        ]})
    }

    #[test]
    fn tool_meta_names_the_app_under_either_key() {
        let mut apps = Apps::default();
        apps.learn(&status());
        assert_eq!(apps.resource("maps", "route"), Some("ui://maps/route.html"));
        assert_eq!(apps.resource("maps", "legacy"), Some("ui://maps/old.html"));
        assert_eq!(apps.resource("maps", "plain"), None);
        assert_eq!(apps.resource("maps", "web"), None);
        assert_eq!(
            apps.resource("clock", "route"),
            Some("ui://clock/route.html")
        );
        assert_eq!(apps.resource("nothing", "route"), None);
    }

    #[test]
    fn an_item_says_its_app_and_an_older_one_says_it_flat() {
        assert_eq!(
            item_resource(&json!({"mcpAppUi": {"resourceUri": "ui://a/b.html"}})),
            Some("ui://a/b.html".into())
        );
        assert_eq!(
            item_resource(&json!({"mcpAppResourceUri": "ui://a/c.html"})),
            Some("ui://a/c.html".into())
        );
        assert_eq!(
            item_resource(&json!({"mcpAppResourceUri": "file:///x"})),
            None
        );
        assert_eq!(item_resource(&json!({})), None);
    }

    #[test]
    fn a_tools_app_is_read_after_each_call() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        use crate::tests::scripted;
        use crate::{ChatDriver, Codex, Event, Update};

        let reads = Arc::new(AtomicUsize::new(0));
        let counted = reads.clone();
        let (reader, writer) = scripted(move |m| {
            let id = m["id"].clone();
            let answer = |result: Value| json!({"id": id, "result": result});
            match m["method"].as_str() {
                Some("initialize") => vec![answer(json!({"userAgent": "codex"}))],
                Some("model/list") => vec![answer(json!({"data": []}))],
                Some("thread/start") => vec![answer(json!({"thread": {"id": "t1"}}))],
                Some("mcpServerStatus/list") => vec![answer(json!({"data": []}))],
                Some("mcpServer/resource/read") => {
                    counted.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(m["params"]["server"], "maps");
                    assert_eq!(m["params"]["uri"], "ui://maps/route.html");
                    vec![answer(
                        json!({"contents": [{"uri": "ui://maps/route.html", "text": "<p>app</p>"}]}),
                    )]
                }
                Some("turn/start") => {
                    let item = |id: &str| json!({
                        "type": "mcpToolCall", "id": id, "server": "maps", "tool": "route",
                        "status": "completed", "arguments": {"from": "a"}, "result": {"content": [], "structuredContent": {"ok": true}},
                        "mcpAppUi": {"resourceUri": "ui://maps/route.html", "preferredModelDisplayMode": "inline"}
                    });
                    vec![
                        answer(json!({"turn": {"id": "u1", "status": "inProgress"}})),
                        json!({"method": "turn/started", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "inProgress"}}}),
                        json!({"method": "item/completed", "params": {"threadId": "t1", "turnId": "u1", "item": item("c1")}}),
                        json!({"method": "item/completed", "params": {"threadId": "t1", "turnId": "u1", "item": item("c2")}}),
                        json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "completed"}}}),
                    ]
                }
                _ => vec![],
            }
        });
        let codex = Codex::over(reader, writer);
        let events = codex.take_events().unwrap();
        let session = codex.open(std::path::Path::new("/tmp"), None).unwrap();
        codex.prompt(&session.id, "route it").unwrap();
        let mut apps = Vec::new();
        while let Ok(event) = events.recv_timeout(Duration::from_secs(2)) {
            if let Event::Update {
                update: Update::App(app),
                ..
            } = event
            {
                apps.push(app);
            }
        }
        apps.sort_by(|a, b| a.call.cmp(&b.call));
        let calls: Vec<_> = apps.iter().map(|app| app.call.as_str()).collect();
        assert_eq!(calls, ["c1", "c2"]);
        assert_eq!(apps[0].service, "maps");
        assert_eq!(apps[0].title, "route");
        assert_eq!(apps[0].html, "<p>app</p>");
        assert_eq!(apps[0].input, json!({"from": "a"}));
        assert_eq!(apps[0].result, json!({"content": [], "structuredContent": {"ok": true}}));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }
}
