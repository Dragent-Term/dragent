//! Fast mode, as Claude Code reports it: the chosen model must offer it
//! (`supportsFastMode` in `initialize`'s answer), and no reason may be
//! blocking it. The one reason applying the flag settings clears is
//! `sdk_opt_in_required`; the state itself (`fast_mode_state`) is what a
//! cooldown turns off again.

use serde_json::Value;

use crate::update::Update;

/// Why fast mode is off, when the agent said so.
pub(super) const OPT_IN: &str = "sdk_opt_in_required";

/// Whether fast mode is on, as a message says: a boolean, or one of the
/// words the agent uses for it.
pub(super) fn parse_state(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(on) => Some(*on),
        Value::String(words) => match words.to_lowercase().as_str() {
            "on" | "enabled" | "active" | "fast" | "true" => Some(true),
            "off" | "disabled" | "inactive" | "false" | "none" | "normal" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// The disabled reason a message carries: `None` when it carries none, or
/// `Some(None)` when it carries an empty one.
pub(super) fn reason_in(message: &Value) -> Option<Option<String>> {
    let reason = message.get("fast_mode_disabled_reason")?;
    match reason.as_str() {
        Some(text) if !text.is_empty() => Some(Some(text.to_string())),
        _ => Some(None),
    }
}

/// Whether the chosen model can work faster now. A reason other than the
/// opt-in one means it cannot (the organisation turned it off, or there is
/// no extra usage to spend).
pub(super) fn can(supported: bool, reason: &Option<String>) -> bool {
    supported
        && match reason {
            None => true,
            Some(reason) => reason == OPT_IN,
        }
}

/// Whether the chosen model offers fast mode, it is on, and why it may not.
#[derive(Clone, Default)]
pub(super) struct State {
    pub supported: bool,
    pub on: bool,
    pub reason: Option<String>,
}

/// Take the fast news in `message` into `state`; the update to report, when
/// what can be done or is done changed.
pub(super) fn take(message: &Value, state: &mut State) -> Option<Update> {
    let before = (
        can(state.supported, &state.reason),
        state.on && can(state.supported, &state.reason),
    );
    if let Some(next) = reason_in(message) {
        state.reason = next;
    }
    if let Some(on) = message.get("fast_mode_state").and_then(parse_state) {
        state.on = on;
    }
    let now_can = can(state.supported, &state.reason);
    if !now_can {
        state.on = false;
    }
    ((before.0, before.1) != (now_can, state.on)).then_some(Update::Fast {
        can: now_can,
        on: state.on,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_state_is_read_as_words_or_a_flag() {
        assert_eq!(parse_state(&json!(true)), Some(true));
        assert_eq!(parse_state(&json!("on")), Some(true));
        assert_eq!(parse_state(&json!("off")), Some(false));
        assert_eq!(parse_state(&json!("cooldown")), None);
        assert_eq!(parse_state(&json!(1)), None);
    }

    #[test]
    fn only_the_opt_in_reason_can_be_cleared_by_applying_the_flag() {
        assert!(can(true, &None));
        assert!(
            can(true, &Some(OPT_IN.into())),
            "applying the flag is the opt-in"
        );
        assert!(!can(true, &Some("organization_disabled".into())));
        assert!(!can(true, &Some("no_extra_usage".into())));
        assert!(!can(false, &None), "a model without fast mode never can");
    }

    #[test]
    fn news_is_reported_when_it_changes_and_a_block_clears_the_state() {
        let mut state = State {
            supported: true,
            ..Default::default()
        };
        let hello =
            json!({"fast_mode_state": "off", "fast_mode_disabled_reason": "sdk_opt_in_required"});
        assert_eq!(
            take(&hello, &mut state),
            None,
            "can with the opt-in to clear is still can"
        );
        assert_eq!(take(&hello, &mut state), None, "the same news twice");
        let on_now = json!({"fast_mode_state": "on", "fast_mode_disabled_reason": null});
        assert_eq!(
            take(&on_now, &mut state),
            Some(Update::Fast {
                can: true,
                on: true
            })
        );
        let blocked = json!({"fast_mode_disabled_reason": "organization_disabled"});
        assert_eq!(
            take(&blocked, &mut state),
            Some(Update::Fast {
                can: false,
                on: false
            }),
            "a block turns it off"
        );
        assert_eq!(take(&json!({"type": "result"}), &mut state), None);
    }
}
