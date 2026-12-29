//! A relay that behaves like the Go session hub, for tests only. Host delta
//! frames are recorded in a 2,048-frame history and replayed to a viewer that
//! joins late. A viewer's frames reach the host only when the viewer holds the
//! control role and stay under 64 KiB, as `handleAgentQuery` checks. Frames
//! over the 6 MiB limit are refused.

use dragent_session_protocol::{
    Message, ParticipantId, Role, ServerToHost, ServerToViewer, TerminalDelta,
};
use uuid::Uuid;

/// The largest frame the app's session controller sends.
pub const LIMIT: usize = 6 * 1024 * 1024;
/// Frames replayed to a late viewer (`hub.go` keeps 2,048).
pub const HISTORY: usize = 2048;
/// `maxRemoteAgentQueryBytes` in `hub.go`.
pub const AGENT_QUERY_LIMIT: usize = 64 * 1024;

pub struct Viewer {
    pub id: Uuid,
    pub name: String,
    pub role: Role,
    pub inbox: Vec<String>,
    pub removed: bool,
}

#[derive(Default)]
pub struct Hub {
    history: Vec<String>,
    host: Vec<String>,
    pub viewers: Vec<Viewer>,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    /// A viewer joins as a controller, like a link created for editing: it
    /// gets the history first, as the hub does.
    pub fn join(&mut self, name: &str) -> usize {
        self.join_as(name, Role::Controller)
    }

    /// A viewer joins with `role` and gets the history first.
    pub fn join_as(&mut self, name: &str, role: Role) -> usize {
        let id = Uuid::new_v4();
        let inbox = self.history.clone();
        self.viewers.push(Viewer {
            id,
            name: name.to_string(),
            role,
            inbox,
            removed: false,
        });
        self.viewers.len() - 1
    }

    /// A host delta for viewers: recorded for late ones, then delivered.
    pub fn host_frame(&mut self, delta: TerminalDelta) -> Result<(), String> {
        let envelope = dragent_session_protocol::HostToServer::Delta {
            delta: delta.clone(),
        };
        let envelope = envelope.to_json().map_err(|error| error.to_string())?;
        if envelope.len() > LIMIT {
            return Err("the relay refuses a frame over its limit".to_string());
        }
        let frame = ServerToViewer::Delta { delta }
            .to_json()
            .map_err(|error| error.to_string())?;
        self.history.push(frame.clone());
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
        for viewer in &mut self.viewers {
            if !viewer.removed {
                viewer.inbox.push(frame.clone());
            }
        }
        Ok(())
    }

    /// A host delta for viewers, as the app sends it.
    pub fn host_to_viewers(&mut self, data: String) {
        self.host_frame(TerminalDelta::Sealed { data })
            .expect("a sealed frame fits the relay");
    }

    /// A viewer's agent query for the host. Returns whether the hub let it
    /// through, following `hub.go`: only a controller, and a bounded non-empty
    /// query.
    pub fn viewer_to_host(&mut self, at: usize, query: &str) -> bool {
        let Some(viewer) = self.viewers.get(at) else {
            return false;
        };
        if viewer.removed || viewer.role != Role::Controller {
            return false;
        }
        let query = query.trim();
        if query.is_empty() || query.len() > AGENT_QUERY_LIMIT {
            return false;
        }
        let frame = ServerToHost::AgentQueryRequested {
            request_id: Uuid::new_v4(),
            from: ParticipantId::new(),
            query: query.to_string(),
        }
        .to_json()
        .expect("encode");
        self.host.push(frame);
        true
    }

    pub fn host_inbox(&mut self) -> Vec<String> {
        std::mem::take(&mut self.host)
    }

    /// Everything waiting for viewer `at`, as the JSON frames it receives.
    pub fn take(&mut self, at: usize) -> Vec<String> {
        std::mem::take(&mut self.viewers[at].inbox)
    }

    /// The sealed delta payloads waiting for viewer `at`.
    pub fn take_sealed(&mut self, at: usize) -> Vec<String> {
        self.take(at)
            .into_iter()
            .filter_map(|json| match ServerToViewer::from_json(&json) {
                Ok(ServerToViewer::Delta {
                    delta: TerminalDelta::Sealed { data },
                }) => Some(data),
                _ => None,
            })
            .collect()
    }

    /// The queries waiting for the host.
    pub fn host_queries(&mut self) -> Vec<String> {
        self.host_inbox()
            .into_iter()
            .filter_map(|json| match ServerToHost::from_json(&json) {
                Ok(ServerToHost::AgentQueryRequested { query, .. }) => Some(query),
                _ => None,
            })
            .collect()
    }

    pub fn remove(&mut self, at: usize) {
        self.viewers[at].removed = true;
    }

    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }
}
