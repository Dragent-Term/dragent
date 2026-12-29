//! A goal the agent keeps working towards, turn after turn.
//!
//! The person says what must be reached. After every turn the goal is active
//! for, the service starts another one with a private text for the agent:
//! the goal, what counts as reached, and how to say it is reached or stuck.
//! That turn is marked in the log only by its `TurnStarted`; it is not a
//! message of the person.
//!
//! It pauses by itself when the person stops the agent, when a turn fails,
//! is cut off or hits a usage limit (and goes on after the limit resets, when
//! that is known), after three turns in a row that changed nothing, and after
//! too many turns or too much work. Every change is one `ChatEvent::Goal`.

use super::*;
use crate::chat::{Goal, GoalState};

/// How much of a goal's text is kept.
const LIMIT: usize = 4_000;
/// The least time between two turns the goal starts.
const SPACING: Duration = Duration::from_secs(2);
/// Test override for [`SPACING`], in milliseconds.
pub const SPACING_ENV: &str = "DRAGENT_CHAT_GOAL_SPACING_MS";
/// Turns the goal may take before it stops by itself.
const MOST_TURNS: u32 = 50;
/// Test override for [`MOST_TURNS`].
pub const TURNS_ENV: &str = "DRAGENT_CHAT_GOAL_TURNS";
/// Work the goal may take before it stops by itself.
const MOST_WORK: Duration = Duration::from_secs(8 * 60 * 60);
/// Test override for [`MOST_WORK`], in milliseconds.
pub const MOST_WORK_ENV: &str = "DRAGENT_CHAT_GOAL_WORK_MS";
/// Turns in a row that change nothing before it stops by itself.
const IDLE_TURNS: u32 = 3;

const NO_GOAL: &str = "There is no goal in this chat.";
pub(super) const READ_ONLY: &str =
    "A goal can't run while the agent is read-only. Change the access first.";

/// What the goal knows between turns that needn't be saved.
#[derive(Default)]
pub(super) struct GoalRun {
    /// The running turn is the goal's.
    turn: bool,
    /// It changed a file or ran a new command.
    worked: bool,
    /// The commands run since a file last changed.
    ran: std::collections::HashSet<String>,
    /// Turns in a row that did nothing, or only what was done before.
    idle: u32,
    /// When the last turn it started began.
    last_turn: Option<Instant>,
    /// A thread waits for a usage limit to reset.
    waiting: bool,
    /// Work already behind it when the person last resumed.
    base_worked_ms: i64,
}

impl GoalRun {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// This app's own `dragent`, for the agent's shell. By its path: the person's
/// shell set-up may put another copy of Dragent first.
fn command() -> String {
    match crate::agent_skills::dragent_launcher() {
        Some(path) => format!("\"{}\"", path.display()),
        None => "dragent".into(),
    }
}

/// The private text of a turn the goal started.
fn prompt(text: &str) -> String {
    let dragent = command();
    format!(
        "You are working towards a goal the person set, on your own, turn after turn.\n\
         The goal: {text}\n\
         Do the work that makes it true, going on from where the conversation is: change \
         files and run commands as needed. It counts as reached only when it is true of \
         the actual state: check it with evidence, reading the files and running the checks, \
         instead of trusting what you did before or what an earlier turn said. Effort alone \
         is not progress: if nothing changed, say what blocked you.\n\
         When it is reached, call Dragent's goal_reached tool with a short note of what proves \
         it, or run `{dragent} chat goal reached --note \"what proves it\"`. If you truly \
         cannot go on without the person, call goal_stuck, or run `{dragent} chat goal stuck \
         --note \"why\"`. Do not claim either otherwise. Only these end this goal: a goal \
         feature of your own knows nothing of it.\n\
         When you wait for something that still runs, wait for it within this turn: ending \
         the turn starts the next one at once."
    )
}

impl GoalRun {
    /// Whether `event` is work: a file changed, or a command that wasn't run
    /// since one did. The same look at the same files again is no progress.
    fn is_work(&mut self, event: &ChatEvent) -> bool {
        let (kind, changes) = match event {
            ChatEvent::Tool(tool) => (tool.kind.as_str(), !tool.changes.is_empty()),
            ChatEvent::ToolUpdate { changes, .. } => ("", !changes.is_empty()),
            _ => return false,
        };
        if changes || matches!(kind, "edit" | "delete" | "move") {
            self.ran.clear();
            return true;
        }
        match event {
            ChatEvent::Tool(tool) if kind == "execute" => self.ran.insert(tool.title.clone()),
            _ => false,
        }
    }
}

impl Inner {
    fn goal_mut(&mut self) -> Option<&mut Goal> {
        self.saved.chat.more.goal.as_mut()
    }

    pub(super) fn goal_active(&self) -> bool {
        self.saved
            .chat
            .more
            .goal
            .as_ref()
            .is_some_and(|goal| goal.state == GoalState::Active)
    }

    pub(super) fn goal_waiting(&self) -> bool {
        self.goal_run.waiting
    }

    /// The goal should start a turn now.
    pub(super) fn goal_wants_turn(&self) -> bool {
        self.goal_active() && self.saved.chat.access != Access::Plan
    }

    /// Start a turn for the goal: only its `TurnStarted` is in the log.
    pub(super) fn begin_goal_turn(&mut self) -> Option<Job> {
        let text = self.saved.chat.more.goal.as_ref()?.text.clone();
        let spacing = millis_from(SPACING_ENV, SPACING);
        let wait = self
            .goal_run
            .last_turn
            .map_or(Duration::ZERO, |at| spacing.saturating_sub(at.elapsed()));
        let turn = self.begin(None)?;
        self.call_it(&text);
        self.goal_run.turn = true;
        self.goal_run.worked = false;
        if let Some(goal) = self.goal_mut() {
            goal.turns += 1;
        }
        if wait.is_zero() {
            self.goal_began(turn);
        }
        Some(Job {
            turn,
            text: prompt(&text),
            files: Vec::new(),
            wait,
        })
    }

    /// The agent is about to hear the goal turn `turn`, after any wait.
    pub(super) fn goal_began(&mut self, turn: u64) {
        if !self.goal_run.turn || !self.running(turn) {
            return;
        }
        self.goal_run.last_turn = Some(Instant::now());
        if let Some(goal) = self.goal_mut() {
            goal.since_ms = Some(now_ms());
        }
        if self.record(turn, vec![ChatEvent::TurnStarted]) {
            self.changed();
        }
    }

    /// Entries recorded: a goal turn may have changed something.
    pub(super) fn goal_heard(&mut self, events: &[ChatEvent]) {
        if !self.goal_run.turn {
            return;
        }
        for event in events {
            if self.goal_run.is_work(event) {
                self.goal_run.worked = true;
            }
        }
    }

    /// The running turn is over: the goal may go on, or pause.
    pub(super) fn goal_ended(&mut self, end: &TurnEnd) {
        if self.goal_run.turn {
            if let Some(goal) = self.goal_mut() {
                if let Some(since) = goal.since_ms.take() {
                    goal.worked_ms += (now_ms() - since).max(0);
                }
            }
            self.goal_run.turn = false;
            if self.goal_run.worked {
                self.goal_run.idle = 0;
            } else {
                self.goal_run.idle += 1;
            }
        }
        let why = match end {
            TurnEnd::Finished => None,
            TurnEnd::Stopped => Some("You stopped the agent.".to_string()),
            TurnEnd::Interrupted { reason } | TurnEnd::Failed { reason } => Some(dragent_acp::plain_words(reason)),
            TurnEnd::LimitReached { message, .. } => Some(dragent_acp::plain_words(message)),
        };
        if let Some(why) = why {
            let resets = match end {
                TurnEnd::LimitReached { resets_at_ms, .. } => *resets_at_ms,
                _ => None,
            };
            return self.goal_pause_with(&why, resets);
        }
        if !self.goal_active() {
            return;
        }
        let turns = self
            .saved
            .chat
            .more
            .goal
            .as_ref()
            .map_or(0, |goal| goal.turns);
        let worked = self
            .saved
            .chat
            .more
            .goal
            .as_ref()
            .map_or(0, |goal| goal.worked_ms);
        let most_work = millis_from(MOST_WORK_ENV, MOST_WORK).as_millis() as i64;
        let most_turns: u32 = std::env::var(TURNS_ENV)
            .ok()
            .and_then(|turns| turns.parse().ok())
            .unwrap_or(MOST_TURNS);
        if self.goal_run.idle >= IDLE_TURNS {
            self.goal_pause_with(
                "Three turns in a row changed nothing. Resume when there is a way on.",
                None,
            );
        } else if turns >= most_turns {
            self.goal_pause_with(
                &format!("This goal took {most_turns} turns. Resume to go on."),
                None,
            );
        } else if worked - self.goal_run.base_worked_ms >= most_work {
            self.goal_pause_with("This goal took 8 hours of work. Resume to go on.", None);
        }
    }

    /// Pause an active goal, saying why; `resets_at_ms`: when a limit ends.
    pub(super) fn goal_pause_with(&mut self, why: &str, resets_at_ms: Option<i64>) {
        {
            let Some(goal) = self
                .goal_mut()
                .filter(|goal| goal.state == GoalState::Active)
            else {
                return;
            };
            if let Some(since) = goal.since_ms.take() {
                goal.worked_ms += (now_ms() - since).max(0);
            }
            goal.state = GoalState::Paused;
            goal.note = Some(why.to_string());
            goal.resets_at_ms = resets_at_ms;
        }
        self.goal_run.turn = false;
        self.goal_record();
    }

    /// Go on after a usage limit, if its time has come. True when it did.
    fn goal_resume_from_limit(&mut self) -> bool {
        let now = now_ms();
        let worked = {
            let Some(goal) = self.goal_mut().filter(|goal| {
                goal.state == GoalState::Paused && goal.resets_at_ms.is_some_and(|at| at <= now)
            }) else {
                return false;
            };
            goal.state = GoalState::Active;
            goal.note = None;
            goal.resets_at_ms = None;
            goal.turns = 0;
            goal.worked_ms
        };
        self.goal_run.idle = 0;
        self.goal_run.ran.clear();
        self.goal_run.base_worked_ms = worked;
        self.goal_record();
        true
    }

    /// Save and tell the change of the goal.
    pub(super) fn goal_record(&mut self) {
        let goal = self.saved.chat.more.goal.clone();
        let turn = self.turn_to_log();
        if self.record(turn, vec![ChatEvent::Goal { goal }]) {
            self.changed();
        }
    }
}

impl LiveChat {
    /// `None` takes the goal away; a running turn goes on.
    pub fn set_goal(self: &Arc<Self>, text: Option<String>) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        let text = text
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty());
        let Some(text) = text else {
            if inner.saved.chat.more.goal.is_none() {
                return Ok(());
            }
            inner.saved.chat.more.goal = None;
            inner.goal_run.clear();
            inner.goal_record();
            return Ok(());
        };
        if text.chars().count() > LIMIT {
            return Err(format!(
                "A goal can be at most {LIMIT} characters. Put the rest in a file."
            ));
        }
        inner.back_from_done();
        let now = now_ms();
        match inner.goal_mut() {
            Some(goal) => {
                goal.text = text;
                if matches!(goal.state, GoalState::Reached | GoalState::Stuck) {
                    goal.state = GoalState::Active;
                    goal.note = None;
                    goal.resets_at_ms = None;
                }
            }
            None => {
                inner.saved.chat.more.goal = Some(Goal {
                    text,
                    state: GoalState::Active,
                    started_ms: now,
                    worked_ms: 0,
                    since_ms: None,
                    turns: 0,
                    note: None,
                    resets_at_ms: None,
                });
            }
        }
        if inner.saved.chat.access == Access::Plan {
            inner.goal_pause_with(READ_ONLY, None);
        } else {
            inner.goal_record();
        }
        self.go_on(&mut inner);
        Ok(())
    }

    pub fn pause_goal(self: &Arc<Self>, paused: bool) -> Result<(), String> {
        let mut inner = self.lock();
        let Some(state) = inner.saved.chat.more.goal.as_ref().map(|goal| goal.state) else {
            return Err(NO_GOAL.into());
        };
        if paused {
            inner.goal_pause_with("You paused the goal.", None);
        } else {
            if state == GoalState::Active {
                return Ok(());
            }
            if inner.saved.chat.access == Access::Plan {
                return Err(READ_ONLY.into());
            }
            let worked = {
                let Some(goal) = inner.goal_mut() else {
                    return Err(NO_GOAL.into());
                };
                goal.state = GoalState::Active;
                goal.note = None;
                goal.resets_at_ms = None;
                goal.turns = 0;
                goal.worked_ms
            };
            inner.goal_run.idle = 0;
            inner.goal_run.ran.clear();
            inner.goal_run.base_worked_ms = worked;
            inner.goal_record();
        }
        self.go_on(&mut inner);
        Ok(())
    }

    /// The agent says the goal is reached, or that it can't go on.
    pub fn end_goal(&self, reached: bool, note: String) -> Result<(), String> {
        let mut inner = self.lock();
        let Some(goal) = inner.saved.chat.more.goal.as_ref() else {
            return Err(NO_GOAL.into());
        };
        if goal.state != GoalState::Active && inner.turn.is_none() {
            return Err("This goal isn't running.".into());
        }
        let note = note.trim().to_string();
        let note = if note.is_empty() {
            if reached {
                "The agent says the goal is reached.".to_string()
            } else {
                "The agent can't go on without you.".to_string()
            }
        } else {
            note
        };
        {
            let Some(goal) = inner.goal_mut() else {
                return Err(NO_GOAL.into());
            };
            if let Some(since) = goal.since_ms.take() {
                goal.worked_ms += (now_ms() - since).max(0);
            }
            goal.state = if reached {
                GoalState::Reached
            } else {
                GoalState::Stuck
            };
            goal.note = Some(note);
            goal.resets_at_ms = None;
        }
        inner.goal_run.turn = false;
        inner.goal_record();
        Ok(())
    }

    /// Start, or plan the start of, what the goal waits for.
    pub(super) fn goal_plan(self: &Arc<Self>, inner: &mut Inner) {
        let resets = inner
            .saved
            .chat
            .more
            .goal
            .as_ref()
            .filter(|goal| goal.state == GoalState::Paused)
            .and_then(|goal| goal.resets_at_ms);
        let Some(resets) = resets else {
            inner.goal_run.waiting = false;
            return;
        };
        let now = now_ms();
        if now >= resets {
            inner.goal_resume_from_limit();
            return;
        }
        if inner.goal_run.waiting {
            return;
        }
        inner.goal_run.waiting = true;
        let chat = self.clone();
        std::thread::spawn(move || {
            // In short steps: a computer that slept wakes up in time, and a
            // goal that was changed meanwhile isn't waited for.
            loop {
                let left = (resets - now_ms()).clamp(0, 30_000) as u64;
                std::thread::sleep(Duration::from_millis(left));
                let mut inner = chat.lock();
                let waits = !inner.deleted
                    && inner.chat().more.goal.as_ref().is_some_and(|goal| {
                        goal.state == GoalState::Paused && goal.resets_at_ms == Some(resets)
                    });
                if waits && now_ms() < resets {
                    continue;
                }
                inner.goal_run.waiting = false;
                if waits && inner.goal_resume_from_limit() {
                    chat.go_on(&mut inner);
                }
                return;
            }
        });
    }

    /// A chat read again when the service starts: an active goal goes on, or
    /// pauses when the last turn was cut off.
    pub(super) fn goal_after_load(self: &Arc<Self>, was_working: bool) {
        let mut inner = self.lock();
        if was_working && inner.goal_active() {
            inner.goal_pause_with(RESTARTED, None);
        }
        self.go_on(&mut inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_goal_counts_a_repeated_command_as_no_progress() {
        let tool = |kind: &str, title: &str| -> ChatEvent {
            serde_json::from_value(serde_json::json!({
                "type": "tool", "id": "t", "title": title, "kind": kind, "status": "running",
            }))
            .unwrap()
        };
        let mut run = GoalRun::default();
        assert!(run.is_work(&tool("execute", "cargo test")));
        assert!(
            !run.is_work(&tool("execute", "cargo test")),
            "the same look again"
        );
        assert!(!run.is_work(&tool("read", "a.rs")));
        assert!(run.is_work(&tool("edit", "a.rs")));
        assert!(
            run.is_work(&tool("execute", "cargo test")),
            "something changed since"
        );
    }
}
