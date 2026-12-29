//! Who a worker's permission prompt waits for. In a team whose lead answers
//! them the lead gets it first, and the person hears of it only when it
//! stays unanswered or the lead can't: a prompt that isn't important never
//! reaches them.

use std::collections::HashMap;
use std::sync::Mutex;

use super::WorkerState;

/// How long the lead has before the prompt is the person's too.
const LEAD_HAS_MS: i64 = 120_000;

/// What the worker is doing, for the person: a prompt its lead still has is
/// not theirs. `led`: the lead answers prompts, and is at work.
pub(super) fn seen(state: WorkerState, since_ms: i64, led: bool, now_ms: i64) -> WorkerState {
    if state == WorkerState::NeedsApproval && led && now_ms - since_ms < LEAD_HAS_MS {
        WorkerState::AsksLead
    } else {
        state
    }
}

/// A worker, as an alert names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    pub agent: String,
    pub task: String,
}

pub(crate) fn agent_name(agent: &str) -> String {
    super::page::agent_label(agent)
}

#[derive(Default)]
struct Desk {
    /// Workers whose prompts go to their lead first, by session.
    led: HashMap<String, Worker>,
    /// Prompts the person wasn't told about, and since when.
    held: HashMap<String, (Worker, i64)>,
}

impl Desk {
    fn hold(&mut self, pane: &str, now_ms: i64) -> bool {
        let Some(worker) = self.led.get(pane) else {
            return false;
        };
        self.held.entry(pane.to_string()).or_insert((worker.clone(), now_ms));
        true
    }

    /// The held prompts that are the person's now. One answered meanwhile
    /// is forgotten.
    fn overdue(&mut self, now_ms: i64, asking: impl Fn(&str) -> bool) -> Vec<(String, Worker)> {
        self.held.retain(|pane, _| asking(pane));
        let led = &self.led;
        let late: Vec<String> = self
            .held
            .iter()
            .filter(|(pane, (_, since))| now_ms - since >= LEAD_HAS_MS || !led.contains_key(*pane))
            .map(|(pane, _)| pane.clone())
            .collect();
        late.into_iter()
            .filter_map(|pane| self.held.remove(&pane).map(|(worker, _)| (pane, worker)))
            .collect()
    }
}

fn desk() -> &'static Mutex<Desk> {
    static DESK: std::sync::OnceLock<Mutex<Desk>> = std::sync::OnceLock::new();
    DESK.get_or_init(Default::default)
}

/// The workers whose lead answers for the person, as last looked up.
pub(super) fn note_led(led: HashMap<String, Worker>) {
    if let Ok(mut desk) = desk().lock() {
        desk.led = led;
    }
}

/// Session `pane` stopped at a permission prompt: `true` when its lead has
/// it, so the person isn't told yet.
pub fn lead_has(pane: &str) -> bool {
    desk().lock().is_ok_and(|mut desk| desk.hold(pane, super::now_ms()))
}

/// Prompts held back that nobody answered. Reads files: background only.
pub(super) fn overdue() -> Vec<(String, Worker)> {
    let held = desk().lock().is_ok_and(|desk| !desk.held.is_empty());
    if !held {
        return Vec::new();
    }
    let panes: Vec<String> = desk()
        .lock()
        .map(|desk| desk.held.keys().cloned().collect())
        .unwrap_or_default();
    let asking: std::collections::HashSet<String> = panes
        .into_iter()
        .filter(|pane| super::worker_report(pane).0 == WorkerState::NeedsApproval)
        .collect();
    desk()
        .lock()
        .map(|mut desk| desk.overdue(super::now_ms(), |pane| asking.contains(pane)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_the_leads_until_it_waits_too_long() {
        let asks = WorkerState::NeedsApproval;
        assert_eq!(seen(asks, 0, true, 5_000), WorkerState::AsksLead);
        assert_eq!(seen(asks, 0, true, LEAD_HAS_MS), asks);
        assert_eq!(seen(asks, 0, false, 5_000), asks);
        assert_eq!(seen(WorkerState::Working, 0, true, 5_000), WorkerState::Working);
    }

    #[test]
    fn the_person_hears_only_of_prompts_the_lead_left() {
        let worker = Worker { agent: "claude".into(), task: "t1 · Login".into() };
        let mut desk = Desk::default();
        assert!(!desk.hold("a", 0), "nobody leads it: the person is told at once");
        for pane in ["a", "b"] {
            desk.led.insert(pane.into(), worker.clone());
            assert!(desk.hold(pane, 0));
        }
        // The lead answered b.
        assert!(desk.overdue(10_000, |pane| pane == "a").is_empty());
        let late = desk.overdue(LEAD_HAS_MS, |_| true);
        assert_eq!(late, [("a".to_string(), worker.clone())]);
        assert!(desk.overdue(LEAD_HAS_MS * 2, |_| true).is_empty(), "told once");
        // The lead stopped: the person has it now.
        assert!(desk.hold("b", 0));
        desk.led.clear();
        assert_eq!(desk.overdue(1_000, |_| true).len(), 1);
    }
}
