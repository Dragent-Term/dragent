//! What the person may want to say next, offered once a turn is over. Claude
//! says it by itself when asked at the start; Codex is asked after each turn.

use std::sync::{mpsc, Arc};
use std::time::Duration;

use serde_json::{json, Value};

use crate::jsonrpc::Peer;
use crate::{Event, Update};

/// In the agent's environment when the person switched suggestions off.
const VARIABLE: &str = "DRAGENT_NO_SUGGESTIONS";
/// A longer one is an answer, not something a person would type.
const LONGEST: usize = 300;

const ASK: &str = "Don't continue the work and don't use tools. Guess the one short message I'm \
most likely to send you next, given what you just finished and what I asked for so far. Write it \
as I would type it, in my language and tone, in at most twelve words. Reply with those words \
only, no quotes and no explanation. If there is no likely next message, reply with nothing.";

/// Put in the agent's environment by whoever starts it.
pub fn no_suggestions() -> (String, String) {
    (VARIABLE.to_string(), "1".to_string())
}

pub(crate) fn wanted_in(env: &[(String, String)]) -> bool {
    !env.iter().any(|(key, _)| key == VARIABLE)
}

/// The words an agent answered with, when a person could send them as they
/// are.
fn words(answer: &str) -> Option<String> {
    let answer = answer.trim().trim_matches(['"', '“', '”', '`']).trim();
    let one = !answer.is_empty() && !answer.contains('\n') && answer.chars().count() <= LONGEST;
    one.then(|| answer.to_string())
}

/// Ask Codex, in the background. One too old to know the question, or already
/// in its next turn, only refuses.
pub(crate) fn ask_codex(
    peer: Arc<Peer>,
    thread: String,
    turn: String,
    events: mpsc::Sender<Event>,
) {
    let ask = move || {
        let params =
            json!({"threadId": thread, "expectedTurnId": turn, "prompt": ASK, "effort": "low"});
        let Ok(answer) = peer.request("thread/sample", params, Some(Duration::from_secs(45)))
        else {
            return;
        };
        if let Some(words) = answer.get("text").and_then(Value::as_str).and_then(words) {
            let _ = events.send(Event::Update {
                session_id: thread,
                update: Update::Suggestion(words),
            });
        }
    };
    let _ = std::thread::Builder::new()
        .name("codex-suggest".into())
        .spawn(ask);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_short_line_is_offered() {
        assert_eq!(words(" \"Run the tests\" "), Some("Run the tests".into()));
        assert_eq!(words("  "), None);
        assert_eq!(words("Two\nlines"), None);
        assert_eq!(words(&"long ".repeat(80)), None);
    }

    #[test]
    fn they_are_wanted_unless_switched_off() {
        assert!(wanted_in(&[]));
        assert!(!wanted_in(&[no_suggestions()]));
    }
}
