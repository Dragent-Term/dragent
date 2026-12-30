//! Giving a session the model, effort, access and speed its chat has.

use super::*;
use crate::chat::Efforts;

/// What came of setting the chat's choices.
pub(super) struct Chosen {
    /// What didn't work, for the person.
    pub problems: Vec<String>,
    pub access_set: bool,
    pub boosts: Boosts,
}

/// What costs more of the plan's usage and was asked of a driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Boosts {
    pub fast: bool,
    pub ultracode: bool,
}

/// The levels in `options`, for a chat with `model`. Some agents list "their
/// own choice" beside the levels: that isn't one.
pub(super) fn efforts_of(options: &SessionOptions, model: &Option<String>, usual: Option<String>) -> Efforts {
    let real = |level: &str| !level.is_empty() && level != "default";
    let picker = options.effort.as_ref();
    let current = options.model.as_ref().map(|picker| picker.current.clone());
    Efforts {
        uses: current.filter(|model| real(model)).or(usual).filter(|_| model.is_none()),
        model: model.clone(),
        levels: picker
            .into_iter()
            .flat_map(|picker| &picker.choices)
            .map(|choice| choice.id.clone())
            .filter(|level| real(level))
            .collect(),
        now: picker.map(|picker| picker.current.clone()).filter(|level| real(level)),
    }
}

impl Inner {
    /// What the agent offers now that it is set to the choices of `chat`.
    pub(super) fn offered_efforts(&mut self, driver: &dyn ChatDriver, options: &SessionOptions, chat: &Chat) {
        let efforts = Some(efforts_of(options, &chat.model, driver.usual_model()));
        if self.saved.chat.more.efforts != efforts && !self.deleted {
            self.saved.chat.more.efforts = efforts;
            self.changed();
        }
    }

    /// The agent said whether it can work faster, and whether it does.
    pub(super) fn heard_fast(&mut self, can: bool, on: bool) {
        let on = on && can;
        if let Some(agent) = &mut self.agent {
            agent.boosts.fast = on;
        }
        if self.saved.chat.more.can_go_fast != can || self.saved.chat.more.fast != on {
            self.saved.chat.more.can_go_fast = can;
            self.saved.chat.more.fast = on;
            self.quiet_since = Instant::now();
            self.save();
            let chat = self.chat().clone();
            self.tell(ChatNews::Chat(chat), 0);
        }
    }

    /// The agent said whether it can work in Ultracode, and whether it does.
    pub(super) fn heard_ultracode(&mut self, can: bool, on: bool) {
        // Asked for before it was known: the agent is told once it is open.
        let waits = self.agent.as_ref().is_none_or(|agent| !agent.boosts.ultracode) && self.saved.chat.more.ultracode;
        let on = can && (on || waits);
        let more = &mut self.saved.chat.more;
        if more.can_ultracode != can || more.ultracode != on {
            more.can_ultracode = can;
            more.ultracode = on;
            self.save();
            let chat = self.chat().clone();
            self.tell(ChatNews::Chat(chat), 0);
        }
    }
}

/// Bring the agent's model, effort and access to what the chat wants.
pub(super) fn choose(
    driver: &dyn ChatDriver,
    session: &str,
    options: &mut SessionOptions,
    chat: &Chat,
    boosts: &mut Boosts,
) -> Chosen {
    let mut problems = Vec::new();
    if let Some(model) = &chat.model {
        if let Err(error) = dragent_acp::pick_model(driver, session, options, model) {
            problems.push(format!("Couldn't change the model to {model}: {error}"));
        }
    }
    let mut set = |options: &mut SessionOptions, via: SetVia, what: &str, value: &str| {
        match driver.set_option(session, &via, value) {
            Ok(Some(new)) => *options = new,
            Ok(None) => {
                if let Some(picker) = options.picker_mut(&via) {
                    picker.current = value.to_string();
                }
            }
            Err(error) => {
                problems.push(format!("Couldn't change the {what} to {value}: {error}"));
                return false;
            }
        }
        true
    };
    let mut access_set = true;
    let differs = |picker: &Option<dragent_acp::Picker>, want: &str| {
        picker
            .as_ref()
            .filter(|picker| picker.current != want)
            .map(|picker| picker.via.clone())
    };
    // After the model: another model may bring its own effort.
    if let Some(effort) = &chat.effort {
        if let Some(via) = differs(&options.effort, effort) {
            set(options, via, "effort", effort);
        }
    }
    if let Some(mode) = mode_for(options, chat.access) {
        if let Some(via) = differs(&options.mode, &mode) {
            access_set = set(options, via, "access", &mode);
        }
    }
    // Fast mode is asked for once per driver; the driver itself says no
    // when its model can't, and that is not asked again on this driver.
    if chat.more.fast && !boosts.fast {
        match driver.set_fast(session, true) {
            Ok(()) => boosts.fast = true,
            Err(error) => {
                boosts.fast = true;
                problems.push(format!("Couldn't work faster: {error}"));
            }
        }
    }
    if chat.more.ultracode && !boosts.ultracode {
        boosts.ultracode = true;
        if let Err(error) = driver.set_ultracode(session, true) {
            problems.push(format!("Ultracode is off: {error}"));
        }
    }
    Chosen {
        problems,
        access_set,
        boosts: *boosts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_levels_are_offered() {
        let level = |id: &str| dragent_acp::Choice { id: id.into(), name: id.into(), description: None };
        let mut options = SessionOptions::default();
        let none = efforts_of(&options, &None, Some("big".into()));
        assert_eq!(none.uses.as_deref(), Some("big"));
        assert!(none.levels.is_empty() && none.now.is_none());
        options.effort = Some(dragent_acp::Picker {
            current: "default".into(),
            choices: ["low", "high", "default"].map(level).to_vec(),
            via: SetVia::ConfigOption("effort".into()),
        });
        let said = efforts_of(&options, &Some("m1".into()), Some("big".into()));
        assert_eq!(said.uses, None, "it chose one");
        assert_eq!((said.model.as_deref(), said.levels, said.now), (Some("m1"), vec!["low".to_string(), "high".to_string()], None));
    }
}
