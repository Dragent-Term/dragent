//! What the person changes about a chat itself: its waiting messages, model,
//! effort, access and name.

use super::*;

impl super::Agent {
    /// The wall it was started behind, or without, is the one `chat` asks for.
    pub(super) fn fits_wall(&self, chat: &crate::chat::Chat) -> bool {
        use crate::chat_service::wall::holds_to_reading;
        let closed = Closing::of(&chat.more);
        self.closed == closed
            && (!closed.files || holds_to_reading(&chat.agent, self.access) == holds_to_reading(&chat.agent, chat.access))
    }
}

impl LiveChat {
    fn change_waiting(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut Vec<Waiting>, usize),
    ) -> Result<(), String> {
        let mut inner = self.lock();
        let waiting = &mut inner.saved.chat.waiting;
        let at = waiting
            .iter()
            .position(|message| message.id == id)
            .ok_or("This message was already sent.")?;
        change(waiting, at);
        inner.changed();
        Ok(())
    }

    pub fn edit_waiting(&self, id: Uuid, text: String) -> Result<(), String> {
        if text.len() > MAX_MESSAGE_BYTES {
            return Err("This message is too long. Attach it as a file instead.".into());
        }
        self.change_waiting(id, |waiting, at| waiting[at].text = text)
    }

    pub fn move_waiting(&self, id: Uuid, to: usize) -> Result<(), String> {
        self.change_waiting(id, |waiting, at| {
            let message = waiting.remove(at);
            waiting.insert(to.min(waiting.len()), message);
        })
    }

    pub fn remove_waiting(&self, id: Uuid) -> Result<(), String> {
        self.change_waiting(id, |waiting, at| drop(waiting.remove(at)))
    }

    pub fn resume_waiting(self: &Arc<Self>) {
        let mut inner = self.lock();
        inner.saved.chat.paused = None;
        inner.changed();
        self.go_on(&mut inner);
    }

    pub(super) fn set(&self, what: &str, value: String, set: impl FnOnce(&mut Chat)) {
        let mut inner = self.lock();
        let before = inner.chat().clone();
        set(&mut inner.saved.chat);
        if *inner.chat() == before {
            return;
        }
        let turn = inner.turn_to_log();
        let mut events: Vec<ChatEvent> = inner.translator.flush().into_iter().collect();
        events.push(ChatEvent::Changed {
            what: what.into(),
            value,
        });
        inner.record(turn, events);
        inner.changed();
    }

    // The agent gets these before its next turn.

    pub fn set_model(&self, model: String) {
        self.set("model", model.clone(), |chat| chat.model = Some(model));
    }

    pub fn set_effort(&self, effort: String) {
        self.set("effort", effort.clone(), |chat| chat.effort = Some(effort));
    }

    pub fn set_access(&self, access: Access) {
        let value = serde_json::to_value(access)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string));
        self.set("access", value.unwrap_or_default(), |chat| {
            chat.access = access
        });
        self.answer_granted(access);
        if access == Access::Plan {
            self.lock().goal_pause_with(super::goal::READ_ONLY, None);
        }
    }

    /// The agent is started again for its next turn when this changed.
    pub fn close_secrets(&self, closed: bool) {
        let mut inner = self.lock();
        let more = &mut inner.saved.chat.more;
        more.secrets_closed = closed;
        more.cannot_close = closed && !crate::chat_service::wall::possible();
        inner.changed();
    }

    pub fn rename(&self, title: String) {
        let mut inner = self.lock();
        inner.saved.chat.title = title.trim().to_string();
        inner.saved.chat.more.unnamed = false;
        inner.changed();
    }

    /// Split big work among many helpers, or work as usual again: kept, and
    /// told to the running agent at once.
    pub fn set_ultracode(&self, on: bool) -> Result<(), String> {
        let (agent, more) = {
            let inner = self.lock();
            let agent = inner.agent.as_ref().map(|agent| (agent.number, agent.driver.clone(), agent.session.clone()));
            (agent, inner.chat().more.clone())
        };
        if more.ultracode == on {
            return Ok(());
        }
        if on && !more.can_ultracode {
            return Err("This model has no Ultracode. Pick another one.".into());
        }
        if let Some((number, driver, session)) = agent {
            match driver.set_ultracode(&session, on) {
                Ok(()) => {
                    let mut inner = self.lock();
                    if let Some(agent) = inner.agent.as_mut().filter(|agent| agent.number == number) {
                        agent.boosts.ultracode = on;
                    }
                }
                Err(error) if on => return Err(error.words()),
                Err(error) => log::warn!("[chat] Ultracode couldn't be turned off: {error}"),
            }
        }
        let mut inner = self.lock();
        inner.saved.chat.more.ultracode = on;
        let turn = inner.turn_to_log();
        let mut events: Vec<ChatEvent> = inner.translator.flush().into_iter().collect();
        events.push(ChatEvent::Changed { what: "ultracode".into(), value: if on { "on" } else { "off" }.into() });
        inner.record(turn, events);
        inner.changed();
        Ok(())
    }

    /// Kept in the record and applied to the running agent at once when
    /// there is one; a later agent gets it before its first turn.
    pub fn set_fast(&self, fast: bool) -> Result<(), String> {
        let (agent, can, already) = {
            let inner = self.lock();
            (
                inner
                    .agent
                    .as_ref()
                    .map(|agent| (agent.number, agent.driver.clone(), agent.session.clone())),
                inner.chat().more.can_go_fast,
                inner.chat().more.fast,
            )
        };
        if already == fast {
            return Ok(());
        }
        if fast && !can {
            return Err("This agent can't work faster with the model it has.".into());
        }
        if let Some((number, driver, session)) = agent {
            match driver.set_fast(&session, fast) {
                Ok(()) => {
                    let mut inner = self.lock();
                    if let Some(agent) = inner.agent.as_mut().filter(|agent| agent.number == number) {
                        agent.boosts.fast = fast;
                    }
                }
                Err(error) if fast => return Err(error.words()),
                Err(error) => log::warn!("[chat] fast mode couldn't be turned off: {error}"),
            }
        }
        // Recorded here, not through `set`: the driver's own news may land
        // first and set the same value, which must not swallow the entry.
        let mut inner = self.lock();
        inner.saved.chat.more.fast = fast;
        let turn = inner.turn_to_log();
        let mut events: Vec<ChatEvent> = inner.translator.flush().into_iter().collect();
        events.push(ChatEvent::Changed {
            what: "fast".into(),
            value: if fast { "on".into() } else { "off".into() },
        });
        inner.record(turn, events);
        inner.changed();
        Ok(())
    }
}
