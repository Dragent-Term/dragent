//! Making room: the agent sums up the older part of the conversation, as a
//! turn of its own with nothing sent to it, and the `Compacted` divider
//! shows what came of it.

use super::*;

impl LiveChat {
    /// Have the agent sum up the older part of the conversation.
    pub fn compact(self: &Arc<Self>) -> Result<(), String> {
        self.settle();
        let number = {
            let mut inner = self.lock();
            if inner.deleted {
                return Err(CHAT_GONE.into());
            }
            if inner.turn.is_some() || inner.worker {
                return Err("Wait for the agent to finish this turn first.".into());
            }
            // Nothing said yet, or an agent that has yet to hear of it.
            if inner.log()?.newest_turn() == 0
                || inner.saved.opening.is_some()
                || !new_session::has_begun(&inner.saved)
            {
                return Err("There's nothing to sum up yet.".into());
            }
            if inner.saved.undelivered.is_some() {
                return Err("Continue first: your last message hasn't reached the agent.".into());
            }
            let saved = "The chat couldn't be saved, so nothing was summed up.";
            let number = inner.begin(None).ok_or(saved)?;
            if !inner.record(number, vec![ChatEvent::TurnStarted]) {
                inner.turn = None;
                return Err(saved.into());
            }
            inner.changed();
            number
        };
        let chat = self.clone();
        std::thread::spawn(move || chat.run_compact(number));
        Ok(())
    }

    /// Start the agent if it is asleep, and ask it to make room.
    fn run_compact(self: &Arc<Self>, turn: u64) {
        let number = match self.agent_for(turn) {
            Ok(Some(number)) => number,
            Ok(None) => return,
            Err(error) => return self.could_not_start(turn, error),
        };
        let (driver, session) = {
            let mut inner = self.lock();
            if !inner.running(turn) {
                return;
            }
            let Some(agent) = inner.agent.as_ref().filter(|agent| agent.number == number) else {
                return;
            };
            let (driver, session) = (agent.driver.clone(), agent.session.clone());
            if let Some(running) = inner.turn.as_mut() {
                running.sent = true;
            }
            inner.saved.chat.session = Some(session.clone());
            inner.saved.cut_off = false;
            inner.saved.chat.state = ChatState::Working;
            inner.changed();
            (driver, session)
        };
        if let Err(error) = driver.compact(&session, turn) {
            let mut inner = self.lock();
            if inner.running(turn) {
                let (end, state) = turn_end(Err(error), driver.error_output());
                inner.end_turn(end, state);
                self.go_on(&mut inner);
            }
        }
    }
}
