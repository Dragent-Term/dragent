//! Step timings for an agent launch, measured from the click. Each step is
//! logged once at info level ("[agent-launch] …"), so a slow launch can be
//! read from the log without a debug build. Keyed by the terminal pane.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// A launch nobody finished is forgotten after this long.
const FORGET_AFTER: Duration = Duration::from_secs(60);

struct Launch {
    agent: String,
    started: Instant,
    marked: Vec<&'static str>,
}

fn launches() -> MutexGuard<'static, HashMap<uuid::Uuid, Launch>> {
    static LAUNCHES: OnceLock<Mutex<HashMap<uuid::Uuid, Launch>>> = OnceLock::new();
    LAUNCHES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// The click: starts timing the launch shown in `pane`.
pub(crate) fn start(pane: uuid::Uuid, agent: &str, started: Instant) {
    let mut launches = launches();
    launches.retain(|_, launch| launch.started.elapsed() < FORGET_AFTER);
    launches.insert(
        pane,
        Launch {
            agent: agent.to_string(),
            started,
            marked: Vec::new(),
        },
    );
}

/// Logs `step` for the launch in `pane`, once. Nothing when the pane has no
/// launch being timed.
pub(crate) fn mark(pane: uuid::Uuid, step: &'static str) {
    let mut launches = launches();
    let Some(launch) = launches.get_mut(&pane) else {
        return;
    };
    if launch.marked.contains(&step) {
        return;
    }
    launch.marked.push(step);
    log::info!(
        "[agent-launch] {} {step} at {} ms",
        launch.agent,
        launch.started.elapsed().as_millis()
    );
}

/// Logs the final step and stops timing the launch.
pub(crate) fn finish(pane: uuid::Uuid, step: &'static str) {
    mark(pane, step);
    launches().remove(&pane);
}

/// Whether a launch is being timed in `pane`.
pub(crate) fn timing(pane: uuid::Uuid) -> bool {
    launches().contains_key(&pane)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_logged_once_and_finish_forgets_the_launch() {
        let pane = uuid::Uuid::new_v4();
        start(pane, "claude", Instant::now());
        assert!(timing(pane));
        mark(pane, "tab_shown");
        mark(pane, "tab_shown");
        assert_eq!(launches().get(&pane).map(|l| l.marked.len()), Some(1));
        finish(pane, "agent_output");
        assert!(!timing(pane));
    }
}
