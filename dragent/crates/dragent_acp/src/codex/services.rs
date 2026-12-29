//! Outside services (MCP servers) Codex can't use until the person signs in
//! to them.

use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use super::items::text;
use super::{Codex, State};
use crate::rpc::{Event, RpcError};
use crate::update::Update;

/// Those a `mcpServerStatus/list` says wait for a sign-in.
fn read(answer: &Value) -> Vec<String> {
    let servers = answer.get("data").and_then(Value::as_array).into_iter().flatten();
    let mut names: Vec<String> = servers
        .filter(|server| text(server, "authStatus").as_deref() == Some("notLoggedIn"))
        .filter_map(|server| text(server, "name"))
        .collect();
    names.sort();
    names
}

/// `now` is what waits for a sign-in; told on when that is news.
fn tell(state: &Mutex<State>, events: &mpsc::Sender<Event>, thread: &str, now: Vec<String>) {
    let news = state.lock().is_ok_and(|mut state| {
        let news = state.sign_ins != now;
        state.sign_ins = now.clone();
        news
    });
    if news {
        let _ = events.send(Event::Update { session_id: thread.to_string(), update: Update::SignIns(now) });
    }
}

/// Codex says how a sign-in ended. The services are read again before the
/// next turn, which can then use this one.
pub(super) fn signed_in(state: &Mutex<State>, events: &mpsc::Sender<Event>, params: &Value) {
    if params.get("success").and_then(Value::as_bool) != Some(true) {
        return;
    }
    let Some(name) = text(params, "name") else { return };
    let Some((thread, left)) = state.lock().ok().map(|mut state| {
        state.reload_services = true;
        (state.thread.clone(), state.sign_ins.iter().filter(|held| **held != name).cloned().collect())
    }) else {
        return;
    };
    tell(state, events, &thread, left);
}

impl Codex {
    /// Look which services wait for a sign-in, without holding anything up.
    pub(super) fn look_at_services(&self, thread: &str) {
        let (peer, state, events) = (self.peer.clone(), self.state.clone(), self.events_tx.clone());
        let thread = thread.to_string();
        let looking = std::thread::Builder::new().name("codex-services".into()).spawn(move || {
            let ask = json!({"threadId": thread, "detail": "toolsAndAuthOnly"});
            // An older Codex doesn't know the question: nothing is shown then.
            if let Ok(answer) = peer.request("mcpServerStatus/list", ask, Some(Duration::from_secs(60))) {
                tell(&state, &events, &thread, read(&answer));
                if let Ok(mut state) = state.lock() {
                    state.apps.learn(&answer);
                }
            }
        });
        if let Err(error) = looking {
            log::warn!("[chat] couldn't ask Codex about its services: {error}");
        }
    }

    pub(super) fn begin_sign_in(&self, thread: &str, service: &str) -> Result<String, RpcError> {
        let ask = json!({"name": service, "threadId": thread});
        let answer = self.peer.request("mcpServer/oauth/login", ask, Some(Duration::from_secs(45)))?;
        text(&answer, "authorizationUrl")
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
            .ok_or_else(|| RpcError::other("There is no page to sign in on."))
    }

    /// Have Codex connect to what was signed in to since the last turn.
    pub(super) fn reload_services(&self) {
        let due = self.state.lock().is_ok_and(|mut state| std::mem::take(&mut state.reload_services));
        if due {
            if let Err(error) = self.peer.request("config/mcpServer/reload", Value::Null, Some(Duration::from_secs(30))) {
                log::warn!("[chat] Codex couldn't read its services again: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_waits_until_its_sign_in_went_through() {
        let answer = json!({"data": [
            {"name": "linear", "authStatus": "notLoggedIn"},
            {"name": "files", "authStatus": "unsupported"},
            {"name": "github", "authStatus": "oAuth"},
        ]});
        assert_eq!(read(&answer), ["linear"]);

        let (events, heard) = mpsc::channel();
        let state = Mutex::new(State { thread: "t".into(), ..State::default() });
        tell(&state, &events, "t", read(&answer));
        signed_in(&state, &events, &json!({"name": "linear", "success": false}));
        signed_in(&state, &events, &json!({"name": "linear", "success": true}));
        let lists: Vec<Vec<String>> = heard
            .try_iter()
            .filter_map(|event| match event {
                Event::Update { update: Update::SignIns(names), .. } => Some(names),
                _ => None,
            })
            .collect();
        assert_eq!(lists, [vec!["linear".to_string()], Vec::new()]);
        assert!(state.lock().unwrap().reload_services);
    }
}
