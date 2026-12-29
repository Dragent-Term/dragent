//! What the message box is told: the agent, its models and settings, and how
//! the chat stands.

use warpui::ViewContext;
use dragent_host::chat::{Chat, ChatRequest};

use super::remember::{self, Setup};
use super::state::agent_name;
use super::view::ChatTabView;
use crate::chat::composer::{ComposerState, MenuChoice};

impl ChatTabView {
    /// An agent says which model it uses, and its levels, after the chat
    /// opened: the box shows them at once.
    pub(super) fn listen_to_models(&self, ctx: &mut ViewContext<Self>) {
        ctx.spawn_stream_local(crate::teams::model_news::listen(), |view, (), ctx| view.settle(ctx), |_, _| {});
    }

    pub(crate) fn box_state(&self) -> ComposerState {
        // With another agent picked to go on, the box is that agent's already.
        let next = self.hand_over.as_ref();
        let agent = next.map_or(self.chat.agent(), |to| &to.agent).to_string();
        let mut chat = self.chat.chat_for_box();
        if let (Some(_), Some(chat)) = (next, &mut chat) {
            chat.more.can_go_fast = false;
            chat.more.fast = false;
            chat.more.can_ultracode = false;
            chat.more.ultracode = false;
            chat.more.commands.clear();
        }
        let setup = match &chat {
            Some(chat) if next.is_some() => Setup {
                model: next.and_then(|to| to.model.clone()),
                effort: next.and_then(|to| to.effort.clone()),
                access: chat.access,
                ..Setup::default()
            },
            Some(chat) => Setup {
                model: chat.model.clone(),
                effort: chat.effort.clone(),
                access: chat.access,
                fast: chat.more.fast,
                ..Setup::default()
            },
            None if self.given.is_some() => self.given.clone().unwrap_or_default(),
            None => self
                .choices
                .as_ref()
                .and_then(|choices| choices.setups.get(&agent).cloned())
                .unwrap_or_default(),
        };
        // A running chat shows what it has; a new one, what it will get.
        let access = match &chat {
            Some(chat) => chat.access,
            None => self.new_access(&agent),
        };
        let (accounts, account) = self.accounts.get(&agent).cloned().unwrap_or_default();
        let choice = |id: String, name: String| MenuChoice {
            id,
            name,
            about: None,
        };
        // Every model by its name, the one the agent uses by itself first.
        let models = crate::teams::usual_model::first(&agent, crate::teams::models::choices_for_key(&agent));
        let models = models.into_iter().map(|(id, name)| choice(id, name)).collect();
        let can_steer = remember::is_native(&agent);
        let running = chat.as_ref().filter(|_| next.is_none());
        let (levels, effort) = efforts(&agent, &setup, running);
        // What a running agent said it uses is nearer than what it usually does.
        let said = running.and_then(|chat| chat.more.efforts.as_ref()?.uses.clone());
        let model = setup.model.clone().or(said).or_else(|| crate::teams::usual_model::of(&agent));
        let no_effort = levels.is_empty() && crate::teams::efforts::has_none(&agent, model.as_deref());
        let efforts = levels
            .into_iter()
            .map(|level| {
                let name = crate::workspace::effort_stop_label(&level);
                choice(level, name)
            })
            .collect();
        // A new chat has no running agent yet: the last known commands stand in.
        let remembered = self
            .choices
            .as_ref()
            .and_then(|choices| choices.setups.get(&agent))
            .map_or_else(Vec::new, |setup| setup.commands.clone());
        let commands = match &chat {
            Some(chat) if !chat.more.commands.is_empty() => chat.more.commands.clone(),
            _ => remembered,
        };
        let set = crate::settings::AppSettings::global().chat_box;
        ComposerState {
            agents: dragent_acp::agents::AGENTS
                .iter()
                .map(|known| choice(known.id.to_string(), agent_name(known.id)))
                .collect(),
            installed_agents: (self.installed.len() >= dragent_acp::agents::AGENTS.len())
                .then(|| {
                    self.installed
                        .iter()
                        .filter(|(_, found)| **found)
                        .map(|(agent, _)| agent.clone())
                        .collect()
                }),
            signed_out_agents: self.signed_out_agents(),
            agent,
            models,
            model,
            no_effort,
            efforts,
            effort,
            access,
            account: next
                .map(|to| to.account.clone())
                .or_else(|| self.account.clone())
                .or_else(|| chat.as_ref().map(|chat| chat.account.clone()))
                .unwrap_or(account),
            accounts,
            place: self.place.clone(),
            projects: self.projects.clone(),
            working: self.chat.working(),
            can_steer,
            context: self.chat.context().filter(|_| next.is_none()),
            folder: self.folder.clone(),
            steer_on_enter: set.steer_on_enter,
            live_formatting: set.live_formatting,
            suggestion: self
                .chat
                .conversation()
                .suggestion()
                .filter(|_| set.suggest_next)
                .map(str::to_string),
            can_ask_others: !self.is_share_guest() && next.is_none(),
            asks: None,
            sent: self.chat.said().to_vec(),
            commands,
            fast: setup.fast,
            ultracode: chat.as_ref().map_or(self.starts_ultracode, |chat| chat.more.ultracode),
            chat,
            compact: None,
        }
    }
}

/// The effort levels to pick from, and the one in use: a real one always.
fn efforts(agent: &str, setup: &Setup, chat: Option<&Chat>) -> (Vec<String>, Option<String>) {
    use crate::teams::efforts::{in_use, levels, settle};
    let model = setup.model.as_deref();
    // What the running agent offers, unless the model changed since.
    let offered = chat.and_then(|chat| chat.more.efforts.as_ref()).filter(|offered| offered.model == setup.model);
    match offered {
        Some(offered) => (
            offered.levels.clone(),
            settle(&offered.levels, setup.effort.as_deref(), offered.now.as_deref()),
        ),
        None => (levels(agent, model), in_use(agent, model, setup.effort.as_deref())),
    }
}

impl ChatTabView {
    /// Keep what the running agent said its model takes, for other chats.
    pub(super) fn learn_efforts(&mut self) {
        use crate::teams::efforts::{learn, Known};
        let Some(chat) = self.chat.chat() else { return };
        if chat.more.efforts == self.learned_efforts {
            return;
        }
        self.learned_efforts = chat.more.efforts.clone();
        if let Some(said) = &chat.more.efforts {
            if let Some(uses) = &said.uses {
                crate::teams::usual_model::learn(&chat.agent, uses);
            }
            // The one it works at is its own choice only when nobody chose.
            let usual = said.now.clone().filter(|_| chat.effort.is_none());
            learn(&chat.agent, vec![(said.model.clone().or_else(|| said.uses.clone()), Known { levels: said.levels.clone(), usual })]);
        }
    }

    /// Another model, for this chat and the next ones. It may not have the
    /// level picked before: then it gets one it has.
    pub(super) fn change_model(&mut self, model: String) {
        let kept = (!model.is_empty()).then(|| model.clone());
        self.choose(move |setup| setup.model = kept.clone());
        let effort = self.chat.chat().and_then(|chat| {
            let now = chat.effort.as_deref();
            crate::teams::efforts::in_use(&chat.agent, Some(&model), now).filter(|level| Some(level.as_str()) != now)
        });
        self.ask(self.chat.id(), |chat| ChatRequest::SetModel { chat, model });
        if let Some(effort) = effort {
            self.ask(self.chat.id(), |chat| ChatRequest::SetEffort { chat, effort });
        }
    }
}
