//! Ultracode: Claude Code splits big work among many helpers that run at the
//! same time. It needs a model that can think as hard as `xhigh`, and
//! Claude Code's workflows, which some plans have off until asked for.

use std::time::Duration;

use serde_json::{json, Value};

use super::Claude;
use crate::rpc::RpcError;
use crate::update::Update;
use crate::Event;

/// The effort level every model that can do it has.
const NEEDS: &str = "xhigh";

/// Ask for it in `settings`, or stop asking.
pub(super) fn switch(settings: &mut Value, on: bool) {
    settings["ultracode"] = json!(on);
    if on {
        settings["enableWorkflows"] = json!(true);
    }
}

/// What `get_settings` says of it: whether this Claude Code knows it at all,
/// and whether it is in effect.
fn said(answer: &Value) -> (bool, bool) {
    let applied = answer.get("applied");
    let known = applied.is_some_and(|applied| applied.get("ultracodeAvailable").is_some());
    let on = applied.and_then(|applied| applied.get("ultracode")).and_then(Value::as_bool);
    (known, on == Some(true))
}

impl Claude {
    fn ultracode_now(&self) -> Option<(bool, bool)> {
        let answer = self.control(json!({"subtype": "get_settings"}), Duration::from_secs(5)).ok()?;
        Some(said(&answer))
    }

    /// Whether the chosen model can do it, told when that is news.
    pub(super) fn look_at_ultracode(&self) {
        let strong = self.models.lock().is_ok_and(|models| models.levels().iter().any(|level| level == NEEDS));
        let can = strong && self.ultracode_now().is_some_and(|(known, _)| known);
        let Ok(mut shared) = self.shared.lock() else { return };
        if shared.can_ultracode == can {
            return;
        }
        shared.can_ultracode = can;
        let on = can && shared.settings.ultracode;
        let session_id = shared.session.clone();
        drop(shared);
        let _ = self.events_tx.send(Event::Update { session_id, update: Update::Ultracode { can, on } });
    }

    pub(super) fn switch_ultracode(&self, on: bool) -> Result<(), RpcError> {
        let (can, was) = {
            let shared = self.shared()?;
            (shared.can_ultracode, shared.settings.ultracode)
        };
        if on && !can {
            return Err(RpcError::other("This model has no Ultracode. Pick another one."));
        }
        if on || was {
            let mut settings = json!({});
            switch(&mut settings, on);
            let request = json!({"subtype": "apply_flag_settings", "settings": settings});
            let applied = self.control(request, Duration::from_secs(30));
            if on {
                applied?;
                // An organisation can have it switched off.
                if self.ultracode_now().is_some_and(|(_, on)| !on) {
                    let off = json!({"subtype": "apply_flag_settings", "settings": {"ultracode": false}});
                    let _ = self.control(off, Duration::from_secs(30));
                    return Err(RpcError::other("Claude Code doesn't allow Ultracode with this account."));
                }
            }
        }
        let mut shared = self.shared()?;
        shared.settings.ultracode = on;
        let (can, session_id) = (shared.can_ultracode, shared.session.clone());
        drop(shared);
        let _ = self.events_tx.send(Event::Update { session_id, update: Update::Ultracode { can, on } });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_claude_code_does_not_know_it() {
        assert_eq!(said(&json!({"applied": {"effort": "high"}})), (false, false));
        assert_eq!(said(&json!({"applied": {"ultracodeAvailable": false, "ultracode": false}})), (true, false));
        assert_eq!(said(&json!({"applied": {"ultracodeAvailable": true, "ultracode": true}})), (true, true));
    }

    #[test]
    fn asking_for_it_asks_for_workflows_too() {
        let mut settings = json!({"fastMode": true});
        switch(&mut settings, true);
        assert_eq!(settings, json!({"fastMode": true, "ultracode": true, "enableWorkflows": true}));
        let mut settings = json!({});
        switch(&mut settings, false);
        assert_eq!(settings, json!({"ultracode": false}));
    }
}
