//! The agent isn't installed or signed in: what is missing, and its repair.

use dragent_host::chat::{ChatRequest, ChatState};
use warpui::ViewContext;

use super::signed::{is_out, Who};
use super::view::{in_background, ChatTabView};
#[cfg(not(target_family = "wasm"))]
use super::view::ChatTabEvent;
use super::welcome::Missing;

/// How the person installs what a chat with `agent` runs.
pub(super) fn install_command_for(agent: &str) -> Option<&'static str> {
    // The adapter is what is looked for, so it is what is missing.
    if let Some(adapter) = dragent_acp::chat_agent(agent).and_then(|known| known.adapter) {
        return Some(adapter);
    }
    crate::workspace::PromptAgent::ALL
        .into_iter()
        .find(|known| known.cli() == Some(agent))?
        .install_command()
}

impl ChatTabView {
    pub(super) fn missing(&self) -> Option<Missing> {
        let agent = match self.installing {
            true => Missing::Installing,
            false => Missing::Agent { can_install: self.install_command().is_some() },
        };
        match self.chat.state() {
            ChatState::NotInstalled => Some(agent),
            ChatState::NeedsSignIn => Some(Missing::SignIn {
                key: self.chat.conversation().key_refused(),
            }),
            _ if !self.chat.is_new() => None,
            _ if self.installed.get(self.chat.agent()) == Some(&false) => Some(agent),
            // Known before anything is sent, so the person needn't find out.
            _ if self.signed_out.contains(&self.signs_in_as()) => Some(Missing::SignIn { key: false }),
            _ => None,
        }
    }

    pub(super) fn install_command(&self) -> Option<&'static str> {
        install_command_for(self.chat.agent())
    }

    /// Look for this chat's agent, then for the others, which a usage limit
    /// and the agent menu offer instead.
    pub fn check_installed(&mut self, ctx: &mut ViewContext<Self>) {
        let current = self.chat.agent().to_string();
        let others = dragent_acp::agents::AGENTS.iter().map(|agent| agent.id.to_string());
        let others = others.filter(|agent| *agent != current).collect();
        self.find_agents(vec![current], ctx);
        self.find_agents(others, ctx);
        self.check_signed_in(ctx);
    }

    /// The agent and the account it is used with.
    fn signs_in_as(&self) -> Who {
        let agent = self.chat.agent().to_string();
        let chats = self.chat.chat().map(|chat| chat.account.clone());
        let usual = || self.accounts.get(&agent).map(|(_, usual)| usual.clone());
        let account = chats.or_else(|| self.account.clone()).or_else(usual);
        (agent, account.unwrap_or_else(|| "system".into()))
    }

    /// Ask a new chat's agent whether it is signed in, so the person needn't
    /// find out by sending something.
    pub(super) fn check_signed_in(&mut self, ctx: &mut ViewContext<Self>) {
        let agent = self.chat.agent().to_string();
        if !self.chat.is_new() || self.installed.get(&agent) == Some(&false) {
            return;
        }
        let (host, folder, chosen) = (self.host.clone(), self.folder.clone(), self.account.clone());
        in_background(
            ctx,
            move || {
                let account = chosen.or_else(|| host.account(&agent, &folder).ok());
                let who = (agent, account.unwrap_or_else(|| "system".into()));
                let out = is_out(&*host, &who, false);
                (who, out)
            },
            |view, told, ctx| view.told_signed_in(vec![told], ctx),
        );
    }

    /// Whether the agent isn't let in: not when it isn't installed.
    pub(super) fn needs_sign_in(&self) -> bool {
        matches!(self.missing(), Some(Missing::SignIn { .. }))
    }

    /// Try again what the agent couldn't do.
    pub(super) fn try_again(&mut self, ctx: &mut ViewContext<Self>) {
        match (self.chat.id(), self.missing()) {
            // The first message is kept there, and goes out again.
            (Some(chat), Some(_)) => self.link.ask(ChatRequest::Continue { chat }),
            _ => self.check_installed(ctx),
        }
    }

    /// The person signed in to this chat's agent: what waited for it goes on.
    pub fn signed_in(&mut self, ctx: &mut ViewContext<Self>) {
        if self.needs_sign_in() {
            let who = self.signs_in_as();
            self.signed_out.remove(&who);
            self.try_again(ctx);
            self.settle(ctx);
        }
        self.look_after_sign_in(ctx);
        if let Some(side) = self.side.view.clone() {
            side.update(ctx, |side, ctx| side.signed_in(ctx));
        }
    }

    /// Whether this chat's agent is being installed now.
    pub fn set_installing(&mut self, installing: bool, ctx: &mut ViewContext<Self>) {
        if self.installing != installing {
            self.installing = installing;
            ctx.notify();
        }
        let agent = self.chat.agent().to_string();
        if let Some(side) = self.side.view.clone() {
            side.update(ctx, |side, ctx| side.set_installing(installing && side.agent() == agent, ctx));
        }
    }

    /// Something was run that may have installed this chat's agent.
    #[cfg(not(target_family = "wasm"))]
    pub fn look_again(&mut self, ctx: &mut ViewContext<Self>) {
        if matches!(self.missing(), Some(Missing::Agent { .. })) {
            let (host, agent) = (self.host.clone(), self.chat.agent().to_string());
            in_background(
                ctx,
                move || (host.installed(&agent), agent),
                |view, (installed, agent), ctx| {
                    if installed && agent == view.chat.agent() {
                        view.try_again(ctx);
                    }
                },
            );
        }
        if let Some(side) = self.side.view.clone() {
            side.update(ctx, |side, ctx| side.look_again(ctx));
        }
    }

    fn find_agents(&mut self, agents: Vec<String>, ctx: &mut ViewContext<Self>) {
        let (host, folder) = (self.host.clone(), self.folder.clone());
        in_background(
            ctx,
            move || {
                let installed: std::collections::HashMap<String, bool> =
                    host.installed_many(&agents).into_iter().collect();
                agents
                    .into_iter()
                    .map(|agent| {
                        let account = host.account(&agent, &folder).unwrap_or_default();
                        let accounts = (host.accounts(&agent), account);
                        (installed.get(&agent).copied().unwrap_or(false), accounts, agent)
                    })
                    .collect::<Vec<_>>()
            },
            |view, found, ctx| {
                let mut agents = Vec::new();
                for (installed, accounts, agent) in found {
                    view.accounts.insert(agent.clone(), accounts);
                    view.installed.insert(agent.clone(), installed);
                    agents.push(agent);
                }
                view.settle(ctx);
                view.ask_signed_in(agents, ctx);
            },
        );
    }

    #[cfg(target_family = "wasm")]
    pub(super) fn repair(&mut self, _ctx: &mut ViewContext<Self>) {}

    #[cfg(not(target_family = "wasm"))]
    pub(super) fn repair(&mut self, ctx: &mut ViewContext<Self>) {
        match self.missing() {
            Some(Missing::Agent { .. }) => {
                if self.install_command().is_some() {
                    ctx.emit(ChatTabEvent::Install { agent: self.chat.agent().to_string() });
                }
            }
            Some(Missing::SignIn { .. }) => self.open_sign_in(self.signs_in_as(), ctx),
            Some(Missing::Installing) | None => {}
        }
    }
}
