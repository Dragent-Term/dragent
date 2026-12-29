//! What the box's menus hold, and what picking from one does.

use std::path::PathBuf;

use dragent_host::chat::Access;

use super::{ComposerEvent, ComposerState, MenuChoice};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// The agent with its model, account and effort.
    Agent,
    Access,
    /// When to bring a snoozed chat back.
    Snooze,
    /// The project a new chat will work in.
    Project,
    /// The messages put aside.
    Aside,
    /// Models that get the message too.
    Others,
}

/// Something picked in a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Agent(String),
    /// Empty for the agent's own default; may be an id typed by hand.
    Model(String),
    Effort(String),
    Account(String),
    Access(Access),
    Fast(bool),
    Ultracode(bool),
    /// Bring the chat back at this time (ms since the epoch).
    Snooze(i64),
    /// Work in this project, or in none.
    Project(Option<PathBuf>),
}

/// A row of the access menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub access: Access,
    pub name: String,
    pub about: String,
}

/// Each level: its id in the menu, its name, its short name and what it does.
const LEVELS: [(Access, &str, &str, &str, &str); 4] = [
    (
        Access::Plan,
        "plan",
        "Plan",
        "Plan",
        "Reads only, then proposes a plan.",
    ),
    (
        Access::Ask,
        "ask",
        "Ask for approval",
        "Ask",
        "Asks before commands and edits.",
    ),
    (
        Access::AcceptEdits,
        "accept-edits",
        "Accept edits",
        "Accept edits",
        "Edits files freely. Asks before commands.",
    ),
    (
        Access::Full,
        "full",
        "Full access",
        "Full access",
        "Does anything without asking.",
    ),
];

/// The short name on the menu's button.
pub fn access_label(access: Access) -> String {
    match LEVELS.iter().find(|level| level.0 == access) {
        Some(level) => crate::i18n::translate(&format!("chat.access.{}.short", level.1), level.3),
        None => crate::i18n::translate("chat.access.ask.short", "Ask"),
    }
}

pub fn available(state: &ComposerState, menu: Menu) -> bool {
    match menu {
        Menu::Agent => {
            !(state.agents.is_empty() && state.models.is_empty() && state.efforts.is_empty())
        }
        Menu::Access => state.compact.is_none(),
        Menu::Aside => true,
        Menu::Others => state.can_ask_others && !state.is_side() && state.compact.is_none(),
        Menu::Snooze => state.chat.is_some() && state.compact.is_none(),
        Menu::Project => {
            state.chat.is_none() && state.place.as_ref().is_some_and(|place| place.can_move)
        }
    }
}

/// The levels `agent` can be held to.
pub fn levels(agent: &str) -> Vec<Level> {
    LEVELS
        .iter()
        .filter(|level| level.0.kept_by(agent))
        .map(|(access, id, name, _, about)| Level {
            access: *access,
            name: crate::i18n::translate(&format!("chat.access.{id}.name"), name),
            about: crate::i18n::translate(&format!("chat.access.{id}.about"), about),
        })
        .collect()
}

/// What the agent's button says after its icon: the model, and the effort
/// when one is picked.
pub fn model_label(state: &ComposerState) -> String {
    let id = state.model.as_deref().unwrap_or("");
    match state.models.iter().find(|model| model.id == id) {
        Some(model) => model.name.clone(),
        // It hasn't said which one it uses: then the agent is named.
        None if id.is_empty() => {
            let agent = state.agents.iter().find(|agent| agent.id == state.agent);
            let name = agent.map_or(&state.agent, |agent| &agent.name);
            crate::teams::usual_model::unknown(&state.agent, name)
        }
        None => id.to_string(),
    }
}

pub fn effort_label(state: &ComposerState) -> Option<String> {
    let id = state.effort.as_deref().filter(|id| !id.is_empty())?;
    let known = state.efforts.iter().find(|effort| effort.id == id);
    Some(known.map_or(id, |effort| &effort.name).to_string())
}

/// Take a pick: the box shows it at once, and the tab is told. `None` when it
/// was already chosen or is not offered.
pub fn choose(state: &mut ComposerState, pick: Pick) -> Option<ComposerEvent> {
    let offered = |choices: &[MenuChoice], id: &str| choices.iter().any(|c| c.id == id);
    let fresh = state.chat.is_none();
    match pick {
        Pick::Agent(id) => {
            if id == state.agent || !offered(&state.agents, &id) {
                return None;
            }
            if !fresh {
                // A running chat goes on with another agent from the next
                // message; while it works, not at all.
                if state.working {
                    return None;
                }
                return Some(ComposerEvent::HandOverAgent(id));
            }
            state.agent = id.clone();
            // The other agent's models, levels and accounts are not this one's.
            state.model = None;
            state.effort = None;
            state.models.clear();
            state.efforts.clear();
            state.accounts.clear();
            Some(ComposerEvent::Agent(id))
        }
        Pick::Model(id) => {
            let now = state.model.as_deref().unwrap_or("");
            // Typed by hand, it needn't be in the list; no model must be.
            if id == now || (id.is_empty() && !offered(&state.models, "")) {
                return None;
            }
            state.model = Some(id.clone()).filter(|id| !id.is_empty());
            Some(ComposerEvent::Model(id))
        }
        Pick::Effort(id) => {
            let now = state.effort.as_deref().unwrap_or("");
            if id == now || !offered(&state.efforts, &id) {
                return None;
            }
            state.effort = Some(id.clone()).filter(|id| !id.is_empty());
            Some(ComposerEvent::Effort(id))
        }
        Pick::Account(id) => {
            let known = state.accounts.iter().any(|account| account.id == id);
            if id == state.account || !known {
                return None;
            }
            if !fresh {
                if state.working {
                    return None;
                }
                return Some(ComposerEvent::HandOverAccount(id));
            }
            state.account = id.clone();
            Some(ComposerEvent::Account(id))
        }
        Pick::Access(access) => {
            if access == state.access {
                return None;
            }
            state.access = access;
            Some(ComposerEvent::Access(access))
        }
        Pick::Fast(fast) => {
            if fast == state.fast {
                return None;
            }
            state.fast = fast;
            Some(ComposerEvent::Fast(fast))
        }
        Pick::Ultracode(on) => {
            if on == state.ultracode {
                return None;
            }
            state.ultracode = on;
            Some(ComposerEvent::Ultracode(on))
        }
        Pick::Project(root) => {
            // The box says so once the chat is there.
            let now = state.place.as_ref().map(|place| &place.root);
            (available(state, Menu::Project) && now != Some(&root))
                .then_some(ComposerEvent::Project(root))
        }
        Pick::Snooze(until_ms) => Some(ComposerEvent::Snooze(until_ms)),
    }
}

/// The next highlighted row, wrapping at both ends.
pub fn step(at: usize, len: usize, down: bool) -> usize {
    match (len, down) {
        (0, _) => 0,
        (_, true) => (at + 1) % len,
        (_, false) => (at + len - 1) % len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: &str) -> MenuChoice {
        MenuChoice {
            id: id.into(),
            name: id.to_uppercase(),
            about: None,
        }
    }

    fn state() -> ComposerState {
        ComposerState {
            agent: "claude".into(),
            agents: vec![choice("claude"), choice("codex")],
            models: vec![choice(""), choice("opus")],
            efforts: vec![choice(""), choice("low"), choice("high")],
            ..Default::default()
        }
    }

    #[test]
    fn a_pick_shows_at_once_and_is_told_once() {
        let mut state = state();
        let opus = Pick::Model("opus".into());
        assert_eq!(
            choose(&mut state, opus.clone()),
            Some(ComposerEvent::Model("opus".into()))
        );
        assert_eq!(model_label(&state), "OPUS");
        assert_eq!(choose(&mut state, opus), None);
        assert_eq!(
            choose(&mut state, Pick::Model(String::new())),
            Some(ComposerEvent::Model(String::new()))
        );
        assert_eq!(state.model, None);
        assert_eq!(effort_label(&state), None);
        choose(&mut state, Pick::Effort("high".into())).unwrap();
        assert_eq!(effort_label(&state).as_deref(), Some("HIGH"));
        assert_eq!(choose(&mut state, Pick::Effort("huge".into())), None);
        assert_eq!(
            choose(&mut state, Pick::Access(Access::Full)),
            Some(ComposerEvent::Access(Access::Full))
        );
        assert_eq!(access_label(state.access), "Full access");
    }

    #[test]
    fn a_model_typed_by_hand_is_taken() {
        let mut state = state();
        choose(&mut state, Pick::Model("claude-next-9".into())).unwrap();
        assert_eq!(model_label(&state), "claude-next-9");
    }

    #[test]
    fn another_agent_brings_its_own_models_until_the_chat_starts() {
        let mut state = state();
        choose(&mut state, Pick::Model("opus".into())).unwrap();
        let codex = Pick::Agent("codex".into());
        assert_eq!(
            choose(&mut state, codex),
            Some(ComposerEvent::Agent("codex".into()))
        );
        assert!(state.models.is_empty() && state.model.is_none());
        state.chat = Some(crate::chat::composer::tests::chat());
        // In a running chat the tab decides who goes on with it.
        state.agent = "codex".into();
        assert_eq!(
            choose(&mut state, Pick::Agent("claude".into())),
            Some(ComposerEvent::HandOverAgent("claude".into()))
        );
        assert_eq!(state.agent, "codex");
        state.working = true;
        assert_eq!(choose(&mut state, Pick::Agent("claude".into())), None);
        assert!(available(&state, Menu::Agent));
    }

    #[test]
    fn a_fast_pick_shows_at_once_and_is_told_once() {
        let mut state = state();
        assert_eq!(choose(&mut state, Pick::Fast(true)), Some(ComposerEvent::Fast(true)));
        assert!(state.fast);
        assert_eq!(choose(&mut state, Pick::Fast(true)), None);
        assert_eq!(choose(&mut state, Pick::Fast(false)), Some(ComposerEvent::Fast(false)));
        assert_eq!(
            choose(&mut state, Pick::Snooze(1_700_000_000_000)),
            Some(ComposerEvent::Snooze(1_700_000_000_000))
        );
    }

    #[test]
    fn the_project_can_change_until_the_first_message() {
        let mut state = state();
        let shop = Pick::Project(Some("/work/shop".into()));
        assert_eq!(choose(&mut state, shop.clone()), None, "nowhere yet");
        state.place = Some(crate::chat::composer::Place {
            computer: "Mac".into(),
            project: "No project".into(),
            branch: None,
            root: None,
            can_move: true,
        });
        assert_eq!(choose(&mut state, Pick::Project(None)), None, "it is there");
        assert_eq!(
            choose(&mut state, shop.clone()),
            Some(ComposerEvent::Project(Some("/work/shop".into())))
        );
        state.chat = Some(crate::chat::composer::tests::chat());
        assert!(!available(&state, Menu::Project));
        assert_eq!(choose(&mut state, shop), None);
    }

    #[test]
    fn the_highlight_wraps() {
        assert_eq!(step(0, 3, false), 2);
        assert_eq!(step(2, 3, true), 0);
        assert_eq!(step(0, 0, true), 0);
    }
}
