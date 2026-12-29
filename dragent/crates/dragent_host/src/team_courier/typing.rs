//! When something may be typed into an agent: whether the person has a
//! message half written there, and how soon to look again.

use std::time::Duration;

use super::*;

/// What the last thing typed into a terminal was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Typed {
    pub at_ms: i64,
    /// It sent (or cleared) what was in the input box.
    pub sent: bool,
    /// It ended with a backslash, after which Enter only makes a new line.
    pub backslash: bool,
}

/// What `data` does to the input box: `Some(true)` sends or clears it,
/// `Some(false)` writes in it. `None` when nobody typed: the terminal tells
/// the agent about focus, the mouse, or answers its questions.
pub(super) fn reads_as(data: &[u8], after_backslash: bool) -> Option<bool> {
    let mut sent = None;
    let mut backslash = after_backslash;
    let mut pasting = false;
    let mut at = 0;
    while at < data.len() {
        let rest = &data[at..];
        if rest.starts_with(b"\x1b[M") && !pasting {
            // The mouse, in its old form: three bytes follow.
            at += 6;
            continue;
        }
        if let Some(body) = rest.strip_prefix(b"\x1b[") {
            let Some(end) = body.iter().position(|byte| (0x40..=0x7e).contains(byte)) else {
                return Some(false);
            };
            at += 2 + end + 1;
            let (parameters, last) = (&body[..end], body[end]);
            match (parameters, last) {
                (b"200", b'~') => {
                    pasting = true;
                    sent = Some(false);
                }
                (b"201", b'~') => pasting = false,
                _ if pasting => {}
                // Focus, the mouse, and answers about the cursor, the
                // terminal and its modes.
                (b"", b'I' | b'O') | (_, b'c' | b'R' | b'n' | b'y') => {}
                (_, b'M' | b'm') if parameters.starts_with(b"<") => {}
                (_, b'u') if parameters.starts_with(b"?") => {}
                // A key let go.
                _ if parameters.ends_with(b":3") => {}
                (b"13" | b"13;1" | b"13;1:1", b'u') => sent = Some(!backslash),
                (b"99;5" | b"99;5:1", b'u') => sent = Some(true),
                _ => sent = Some(false),
            }
            backslash = false;
            continue;
        }
        if !pasting && matches!(rest, [0x1b, b']' | b'P' | b'_' | b'^', ..]) {
            // An answer: up to its end.
            let end = rest.iter().position(|byte| *byte == 0x07).map(|end| end + 1);
            let closed = rest.windows(2).skip(1).position(|two| two == b"\x1b\\").map(|end| end + 3);
            at += end.into_iter().chain(closed).min().unwrap_or(rest.len());
            continue;
        }
        match rest[0] {
            _ if pasting => {}
            // Alt+Enter: a new line.
            0x1b if rest.get(1) == Some(&b'\r') => {
                sent = Some(false);
                at += 1;
            }
            b'\r' => sent = Some(!backslash),
            0x03 => sent = Some(true),
            _ => sent = Some(false),
        }
        backslash = rest[0] == b'\\';
        at += 1;
    }
    sent
}

fn inputs() -> &'static Mutex<HashMap<String, Typed>> {
    static INPUTS: std::sync::OnceLock<Mutex<HashMap<String, Typed>>> = std::sync::OnceLock::new();
    INPUTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Terminal `terminal_id` just got `data`.
pub(super) fn note(terminal_id: &str, data: &[u8], at_ms: i64) {
    let Ok(mut inputs) = inputs().lock() else { return };
    let after = inputs.get(terminal_id).is_some_and(|typed| typed.backslash);
    if let Some(sent) = reads_as(data, after) {
        let backslash = data.last() == Some(&b'\\');
        inputs.insert(terminal_id.to_string(), Typed { at_ms, sent, backslash });
    }
}

pub(super) fn last(terminal_id: &str) -> Option<Typed> {
    inputs().lock().ok()?.get(terminal_id).copied()
}

/// Nobody is in the middle of a message there: they sent it and the agent
/// has answered since, or nothing was typed for a while. (Sent alone isn't
/// enough: Enter may have picked from a menu.)
pub(super) fn quiet(session: &SessionView, now: i64) -> bool {
    let Some(typed) = session.last_input_ms else { return true };
    let answered = session.input_sent && idle(session).is_some_and(|at| at as i64 > typed);
    answered || now - typed >= QUIET_MS
}

/// Between rounds when nothing waits.
const ROUND: Duration = Duration::from_secs(2);
/// Something waits for a working agent: its turn may end any moment.
const WAITED_FOR: Duration = Duration::from_secs(1);
/// Something waits for an idle agent, which takes it in a moment.
const SOON: Duration = Duration::from_millis(250);

/// How soon to look at `team` again, by what waits for its agents.
pub(super) fn next_look(team: &Team, sessions: &dyn Sessions) -> Duration {
    let app_lead = |lead: &Member| lead.agent.as_deref() == Some(crate::team::DRAGENT_AGENT);
    let news = team.lead.as_ref().is_some_and(|lead| !app_lead(lead))
        && (!lead_news_events(team).is_empty() || !person_messages(team).is_empty());
    let lead = news.then(|| lead_session(team, sessions)).flatten().map(|(_, session)| session);
    let workers = team
        .tasks
        .iter()
        .filter(|task| matches!(task.status, TaskStatus::Running | TaskStatus::Blocked))
        .filter(|task| !unread_for(team, &Party::Task(task.id.clone())).is_empty())
        .filter_map(|task| sessions.session(task.worker.as_ref()?.pane.as_deref()?));
    lead.into_iter()
        .chain(workers)
        .filter(|session| session.active && session.reachable && !session.asleep && !session.held)
        .map(|session| if idle(&session).is_some() { SOON } else { WAITED_FOR })
        .min()
        .unwrap_or(ROUND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_typing_counts_and_enter_sends_it() {
        let reads = |data: &str| reads_as(data.as_bytes(), false);
        // Clicking into the window, moving the mouse, and the terminal's answers.
        for told in ["\x1b[I", "\x1b[O", "\x1b[<35;10;4M", "\x1b[<0;10;4m", "\x1b[M !!", "\x1b[?62;c",
            "\x1b[12;40R", "\x1b[?2026;2$y", "\x1b]11;rgb:00/00/00\x07", "\x1b]11;rgb:00/00/00\x1b\\", "\x1b[13;1:3u"]
        {
            assert_eq!(reads(told), None, "{told:?}");
        }
        for draft in ["h", "hello", "\x1b[A", "\x7f", "\x1b\r", "\x1b[13;2u", "\x1b[200~a\rb\x1b[201~", "a\\\r", "\n"] {
            assert_eq!(reads(draft), Some(false), "{draft:?}");
        }
        for sent in ["\r", "hi\r", "\x1b[13u", "\x03", "\x1b[99;5u", "\x1b[200~a\x1b[201~\r", "\r\x1b[I"] {
            assert_eq!(reads(sent), Some(true), "{sent:?}");
        }
        assert_eq!(reads_as(b"\r", true), Some(false), "a line carried on with a backslash");
    }
}
