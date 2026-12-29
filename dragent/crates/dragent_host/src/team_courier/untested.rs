//! A team whose work is finished but was never tested as a whole. Its lead
//! is asked for a QA pass; one that has gone quiet without adding it won't,
//! and the team mustn't look at work for good.

use super::*;

/// How long the lead stays quiet after it was asked for a QA pass before the
/// team counts as finished without one.
pub(super) const UNTESTED_AFTER_MS: i64 = 5 * 60_000;

/// `team` finishes without a QA pass now: everything in its plan is done,
/// and its lead heard that a test is missing and then sat idle (or is gone).
pub(super) fn finishes_untested(team: &Team, now: i64, sessions: &dyn Sessions) -> bool {
    if team.status != TeamStatus::Running || !team.awaits_qa() {
        return false;
    }
    let asked = team
        .events
        .iter()
        .rev()
        .find(|event| event.change == Change::QaNeeded)
        .map_or(team.updated_at_ms, |event| event.at_ms);
    let mark = team
        .courier
        .get(&Party::Lead.label())
        .cloned()
        .unwrap_or_default();
    let mut since = asked.max(mark.last_typed_ms).max(mark.heard_ms);
    if let Some((_, session)) = lead_session(team, sessions)
        && !session.lost
        && !unanswered(&mark, now)
    {
        // It still has news to get, or can't take any in at the moment.
        if session.held || !lead_news_events(team).is_empty() || !person_messages(team).is_empty() {
            return false;
        }
        if !session.asleep {
            match (&session.activity, idle(&session)) {
                (_, Some(at)) => since = since.max(at as i64),
                // Working, or waiting for an approval.
                (Some(_), None) => return false,
                // It doesn't say: its output does, when it can be read.
                (None, None) => {
                    if let Some(quiet) = session.output_quiet_ms {
                        since = since.max(now - quiet);
                    }
                }
            }
            since = since.max(session.last_input_ms.unwrap_or_default());
        }
    }
    now - since >= UNTESTED_AFTER_MS
}
