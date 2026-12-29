//! A turn that failed, in words: what happened, and what to do about it.

use dragent_acp::{plain_error, ErrorKind};

use crate::i18n::{translate, translate_fmt};

/// The title and the detail for `agent` failing with `reason`, which may be
/// the raw answer of its service.
pub(super) fn words(agent: &str, reason: &str) -> (String, String) {
    let error = plain_error(reason);
    let agent = [("agent", agent)];
    let title = match error.kind {
        ErrorKind::Key => translate_fmt("chat.failed.key", "{agent}'s API key wasn't accepted", &agent),
        ErrorKind::SignIn => translate_fmt("chat.failed.sign-in", "{agent} needs you to sign in", &agent),
        ErrorKind::Limit => translate_fmt("chat.failed.limit", "{agent} has reached its limit", &agent),
        ErrorKind::Busy => translate_fmt("chat.failed.busy", "{agent}'s service is having trouble", &agent),
        ErrorKind::Network => translate_fmt("chat.failed.network", "{agent} couldn't reach its service", &agent),
        ErrorKind::TooLong => translate_fmt("chat.failed.too-long", "This conversation is too long for {agent}", &agent),
        ErrorKind::Model => translate_fmt("chat.failed.model", "{agent} can't use this model", &agent),
        ErrorKind::Other => translate_fmt("chat.turn.ran-into-error", "{agent} ran into an error", &agent),
    };
    let advice = match error.kind {
        ErrorKind::Busy => Some(translate("chat.failed.busy-advice", "Wait a moment, then send your message again.")),
        ErrorKind::Network => Some(translate(
            "chat.failed.network-advice",
            "Check your internet connection, then send your message again.",
        )),
        ErrorKind::TooLong => Some(translate(
            "chat.failed.too-long-advice",
            "Start a new chat, or choose a model with more room.",
        )),
        ErrorKind::Model => Some(translate("chat.failed.model-advice", "Choose another model, then send your message again.")),
        ErrorKind::Key => Some(translate("chat.failed.key-advice", "Replace the key or sign in, then try again.")),
        ErrorKind::SignIn | ErrorKind::Limit => None,
        ErrorKind::Other if error.words.is_empty() => Some(match error.status {
            Some(status) => translate_fmt(
                "chat.failed.no-reason-status",
                "It gave no reason (error {status}).",
                &[("status", &status.to_string())],
            ),
            None => translate("chat.failed.no-reason", "It gave no reason."),
        }),
        ErrorKind::Other => None,
    };
    // "fetch failed" tells nobody anything the title doesn't. Nor does the
    // agent's own word on signing in, which sends people to a terminal: the
    // chat signs them in itself, right below.
    let said = match error.kind {
        ErrorKind::Network | ErrorKind::SignIn => String::new(),
        _ => error.words,
    };
    let detail = [Some(said).filter(|words| !words.is_empty()), advice];
    (title, detail.into_iter().flatten().collect::<Vec<_>>().join("\n"))
}

/// `agent` ended its turn without a word, as some do when nobody is signed
/// in to them.
pub(super) fn silent(agent: &str) -> (String, String) {
    (
        translate_fmt("chat.failed.silent", "{agent} ended without an answer", &[("agent", agent)]),
        translate(
            "chat.failed.silent-advice",
            "It may not be signed in, or the model isn't available. Check that, then send your message again.",
        ),
    )
}

pub(super) fn key_refused(reason: &str) -> bool {
    plain_error(reason).kind == ErrorKind::Key
}

/// `text` for the chat, without the JSON an error came wrapped in.
pub(super) fn unwrapped(text: &str) -> String {
    match dragent_acp::is_wrapped(text) {
        true => dragent_acp::plain_words(text),
        false => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn signing_in_never_sends_anyone_to_a_terminal() {
        for reason in [dragent_acp::sign_in_words("claude").as_str(), "Not logged in · Please run /login"] {
            let (title, detail) = words("Claude Code", reason);
            assert_eq!(title, "Claude Code needs you to sign in", "{reason}");
            assert_eq!(detail, "", "{reason}");
        }
    }
}
