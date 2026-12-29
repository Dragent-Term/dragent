//! What the chat's access level already allows is never asked: the agent gets
//! its yes at once, also when the level is raised while it waits for one.
//! An agent told its level only at its next start goes on asking until then.

use super::*;

/// How a request is let through, and by which levels.
#[derive(Default)]
pub(super) struct Granted {
    /// The choice that allows it. `None`: only the person can answer it.
    choice: Option<String>,
    edits: bool,
}

impl Granted {
    pub(super) fn of(request: &PermissionRequest) -> Granted {
        let tool = &request.tool;
        // Questions and plans are for the person, whatever the agent may do.
        let theirs = request.form.is_some()
            || tool.kind == "switch_mode"
            || matches!(tool.name.as_str(), "ExitPlanMode" | "AskUserQuestion");
        Granted {
            choice: request
                .allowing()
                .filter(|_| !theirs)
                .map(|option| option.id.clone()),
            edits: tool.kind == "edit",
        }
    }

    /// The answer when `access` allows it.
    pub(super) fn under(&self, access: Access) -> Option<String> {
        let allowed = match access {
            Access::Full => true,
            Access::AcceptEdits => self.edits,
            Access::Plan | Access::Ask => false,
        };
        self.choice.clone().filter(|_| allowed)
    }
}

impl LiveChat {
    /// Say yes to what waits and `access` allows.
    pub(super) fn answer_granted(&self, access: Access) {
        let ready: Vec<(String, String)> = self
            .lock()
            .questions
            .iter()
            .filter_map(|(id, asked)| Some((id.clone(), asked.granted.under(access)?)))
            .collect();
        for (question, choice) in ready {
            // The person may have answered it in the meantime.
            let _ = self.answer(&question, &choice);
        }
    }

    /// Tell the agent what was chosen.
    pub(super) fn pass_on(
        &self,
        number: u64,
        driver: &dyn ChatDriver,
        request: &serde_json::Value,
        choice: &str,
    ) {
        let Err(error) = driver.answer_permission(request, Some(choice)) else {
            return;
        };
        let mut inner = self.lock();
        if inner.is_agent(number) {
            let turn = inner.turn_to_log();
            let text = format!("The answer didn't reach the agent: {error}");
            inner.record(turn, vec![ChatEvent::Notice { text }]);
        }
    }
}
