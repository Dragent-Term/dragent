//! The chat share's own connections to the shared-session relay. Each shared
//! chat (and each guest) gets its own [`SessionController`]; the terminal
//! session manager's one session is never used.

use dragent_session_protocol::{Message, TerminalDelta, ViewerToServer};
use uuid::Uuid;

use super::keys::ChatShareLink;
use crate::realtime::controller::SessionController;
use crate::realtime::RealtimeEvent;

/// The title the relay sees: a fixed neutral word, never the chat's own.
pub const SESSION_TITLE: &str = "Shared chat";
/// The role of the server link. The Go hub only relays a viewer's agent query
/// from a controller; read and write are enforced end to end.
pub const LINK_ACCESS: &str = crate::realtime::rest::ACCESS_EDIT;

/// Start the owner's side of a share.
pub fn start_host(events: async_channel::Sender<RealtimeEvent>) -> SessionController {
    SessionController::start_host(
        crate::settings::AppSettings::device_id(),
        SESSION_TITLE,
        events,
    )
}

/// Join as a guest with the link's session and secret.
pub fn start_guest(
    link: &ChatShareLink,
    name: &str,
    events: async_channel::Sender<RealtimeEvent>,
) -> Result<SessionController, uuid::Error> {
    SessionController::start_viewer(
        crate::settings::AppSettings::device_id(),
        &link.session,
        &link.secret,
        name,
        events,
    )
}

/// Send a sealed frame for the relay to pass on to viewers.
pub fn broadcast_sealed(controller: Option<&SessionController>, data: String) {
    if let Some(controller) = controller {
        controller.broadcast_delta(TerminalDelta::Sealed { data });
    }
}

/// Send one text frame from a guest to the owner as the relay's agent query.
/// The relay trims it and refuses one over 64 KiB; sealed guest frames are
/// far smaller than that.
pub fn send_query(controller: Option<&SessionController>, query: String) {
    let Some(controller) = controller else {
        return;
    };
    let message = ViewerToServer::AgentQuery {
        request_id: Uuid::new_v4(),
        query,
    };
    if let Ok(json) = message.to_json() {
        controller.transport_handle().send(json);
    }
}
