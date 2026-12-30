//! Going on with the same chat in another agent, or another account of it.

use super::*;
use super::store::Left;
use crate::chat::{Handing, Successor};

const BUSY: &str = "Stop the agent first, then go on with another one.";
/// The opening's size, in characters.
const LIMIT: usize = retell::OPENING_LIMIT;

impl LiveChat {
    pub fn hand_over(self: &Arc<Self>, to: Successor) -> Result<(), String> {
        self.settle();
        // What the chat is now, for refusals that need no agent.
        let (now, busy) = {
            let inner = self.lock();
            (
                inner.chat().clone(),
                inner.turn.is_some()
                    || inner.worker
                    || !inner.questions.is_empty()
                    || inner.continue_asked,
            )
        };
        if busy {
            return Err(BUSY.into());
        }
        if dragent_acp::driver_for(&to.agent).is_none() {
            return Err(format!(
                "{} can't be used in an agent chat.",
                name(&to.agent)
            ));
        }
        if to.agent == now.agent
            && to.account == now.account
            && to.model == now.model
            && to.effort == now.effort
        {
            return Err(format!(
                "This chat already goes on with {} as it is.",
                name(&now.agent)
            ));
        }
        let launch = Launch {
            chat: now.id,
            agent: to.agent.clone(),
            account: to.account.clone(),
            folder: now.folder.clone(),
            access: now.access,
            closed: Closing::of(&now.more),
            model: to.model.clone(),
            effort: to.effort.clone(),
        };
        let state = match self.starter.check(&launch) {
            Ok(()) => ChatState::Idle,
            Err(StartError::NotInstalled(_)) => ChatState::NotInstalled,
            Err(StartError::SignIn(_)) => ChatState::NeedsSignIn,
            Err(StartError::Other(why)) => return Err(why),
        };
        let entries = self.whole_log()?;
        let limit_paused = paused_by_limit(&entries, &now);
        let agents = {
            let mut inner = self.lock();
            if inner.turn.is_some()
                || inner.worker
                || !inner.questions.is_empty()
                || inner.continue_asked
            {
                return Err(BUSY.into());
            }
            let from = inner.chat().agent.clone();
            if to.agent == from
                && to.account == inner.chat().account
                && to.model == inner.chat().model
                && to.effort == inner.chat().effort
            {
                return Err(format!(
                    "This chat already goes on with {} as it is.",
                    name(&from)
                ));
            }
            inner.note_left();
            let agents = inner.take_agent();
            // One that worked on this chat before goes on in its own session,
            // told only what came after.
            let back = inner.saved.left.iter().find(|left| left.agent == to.agent && left.account == to.account);
            let back = back.map(|left| (left.session.clone(), left.seq));
            let after = back.as_ref().map_or(0, |(_, seq)| *seq);
            let heading = if back.is_some() { retell::RETURNING } else { retell::OPENING };
            let told = retell::tell_after(&entries, after, LIMIT, heading);
            let more = Handing {
                from_model: inner.chat().model.clone(),
                to_model: to.model.clone(),
                from_account: inner.chat().account.clone(),
                to_account: to.account.clone(),
                remembers: back.is_some(),
                passed: told.as_ref().map_or_else(Default::default, |(_, passed)| *passed),
            };
            inner.point = None;
            inner.continue_asked = false;
            inner.goal_pause_with("Another agent goes on with this chat.", None);
            let chat = &mut inner.saved.chat;
            chat.more.earlier.retain(|agent| *agent != from && *agent != to.agent);
            if from != to.agent {
                chat.more.earlier.push(from.clone());
            }
            chat.agent = to.agent.clone();
            chat.account = to.account.clone();
            chat.model = to.model.clone();
            chat.effort = to.effort.clone();
            chat.session = back.map(|(session, _)| session);
            chat.state = state.clone();
            chat.sign_ins.clear();
            chat.more.commands.clear();
            // The person is here: nothing of the agent before is news.
            chat.more.ended_seq = None;
            chat.more.ended_badly = false;
            chat.more.done_at_ms = None;
            chat.more.fast = false;
            chat.more.can_go_fast = false;
            chat.more.ultracode = false;
            chat.more.can_ultracode = false;
            chat.more.efforts = None;
            chat.more.goes_on_at_ms = None;
            if limit_paused {
                chat.paused = None;
            }
            inner.saved.start_from = None;
            inner.saved.opening = told.map(|(text, _)| text);
            inner.saved.undelivered = None;
            inner.saved.cut_off = false;
            let turn = inner.turn_to_log();
            if !inner.record(
                turn,
                vec![ChatEvent::HandedOver {
                    from,
                    to: to.agent.clone(),
                    more: Some(more),
                }],
            ) {
                return Err("The chat couldn't be saved.".into());
            }
            inner.changed();
            if state == ChatState::Idle {
                self.go_on(&mut inner);
            }
            agents
        };
        stop_all(agents);
        Ok(())
    }

    /// Hand the chat over to `to`, unless it has it already, and send it
    /// `message`.
    pub fn send_on(self: &Arc<Self>, to: Successor, message: Waiting) -> Result<(), String> {
        can_be_sent(&message)?;
        let handed = {
            let mut inner = self.lock();
            // Sent twice, it counts once.
            if inner.received.contains(&message.id) || inner.log()?.has_message(message.id) {
                return Ok(());
            }
            let now = inner.chat();
            now.agent == to.agent && now.account == to.account
        };
        if !handed {
            self.hand_over(to)?;
        }
        self.send(message, false)
    }
}

impl Inner {
    /// Keep the session of the agent that hands the chat over, with what it
    /// knows of it.
    fn note_left(&mut self) {
        // An agent that never heard its opening knows what it knew before.
        if self.saved.opening.is_some() {
            return;
        }
        let (agent, account) = (self.chat().agent.clone(), self.chat().account.clone());
        let Some(session) = self.chat().session.clone() else { return };
        self.saved.left.retain(|left| left.agent != agent || left.account != account);
        // The last message never reached it: it is told all of it again.
        if self.saved.undelivered.is_some() {
            return;
        }
        let Ok((turn, seq)) = self.log().map(|log| (log.newest_turn(), log.last_seq())) else {
            return;
        };
        self.saved.left.push(Left { agent, account, session, turn, seq });
    }
}

/// Waiting messages are paused by a usage limit: the last turn ended on one.
fn paused_by_limit(entries: &[Entry], chat: &Chat) -> bool {
    let Some(paused) = chat.paused.as_deref() else {
        return false;
    };
    entries
        .iter()
        .rev()
        .find_map(|entry| match &entry.event {
            ChatEvent::TurnEnded {
                end: TurnEnd::LimitReached { message, .. },
            } => Some(message == paused),
            ChatEvent::TurnStarted | ChatEvent::You { .. } => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}
