//! The agent set-up over this window: who opens it, and what happens once
//! an agent can be used or projects were picked.

use std::path::PathBuf;

use warpui::elements::{ChildView, Element};
use warpui::{UpdateView as _, ViewContext, ViewHandle};

use super::view::WorkspaceView;
use super::{ProjectFolderIntent, PromptAgent};
use crate::agent_setup::{alone, AgentSetupView, Place, SetupEvent};

/// The screen stays, unseen, once it was opened: what goes on in it is heard.
#[derive(Default)]
pub(crate) struct AgentSetUp {
    view: Option<ViewHandle<AgentSetupView>>,
    open: bool,
    /// A chat opened it for this agent: it goes on by itself once it is ready.
    for_chat: Option<PromptAgent>,
}

impl AgentSetUp {
    pub(super) fn shown(&self) -> Option<Box<dyn Element>> {
        self.view.as_ref().filter(|_| self.open).map(|view| ChildView::new(view).finish())
    }

    #[cfg(test)]
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

impl WorkspaceView {
    /// Open the set-up; with an agent, it begins at once.
    pub(crate) fn set_up_agent(&mut self, agent: Option<PromptAgent>, ctx: &mut ViewContext<Self>) {
        self.prompt_menu = None;
        if let Some(agent) = agent.filter(|agent| !alone(*agent)) {
            return self.set_up_in_terminal(agent, ctx);
        }
        let theme = self.theme;
        let view = match &self.agent_set_up.view {
            Some(view) => view.clone(),
            None => {
                let view = ctx.add_typed_action_view(|ctx| AgentSetupView::new(Place::Window, theme, ctx));
                ctx.subscribe_to_view(&view, |workspace, _, event, ctx| workspace.on_set_up(event, ctx));
                self.agent_set_up.view = Some(view.clone());
                view
            }
        };
        let known = self.open_project_roots.iter().cloned().collect();
        ctx.update_view(&view, |view, ctx| {
            view.set_theme(theme, ctx);
            view.open(agent, known, ctx);
        });
        self.agent_set_up.open = true;
        self.agent_set_up.for_chat = None;
        ctx.notify();
    }

    /// A chat's agent isn't signed in. Whether it can be set up here.
    pub(super) fn set_up_for_chat(&mut self, agent: &str, ctx: &mut ViewContext<Self>) -> bool {
        let known = PromptAgent::ALL.into_iter().find(|known| known.cli() == Some(agent));
        let Some(agent) = known.filter(|agent| alone(*agent)) else { return false };
        self.set_up_agent(Some(agent), ctx);
        self.agent_set_up.for_chat = Some(agent);
        true
    }

    fn on_set_up(&mut self, event: &SetupEvent, ctx: &mut ViewContext<Self>) {
        match event {
            SetupEvent::Ready(agent) => self.agent_is_ready(*agent, ctx),
            SetupEvent::InTerminal(agent) => {
                self.agent_set_up.open = false;
                self.set_up_in_terminal(*agent, ctx);
            }
            SetupEvent::BringIn(projects) => {
                self.agent_set_up.open = false;
                self.bring_in_projects(projects.clone(), ctx);
            }
            SetupEvent::Close | SetupEvent::Back | SetupEvent::Next => self.agent_set_up.open = false,
        }
        ctx.notify();
    }

    fn agent_is_ready(&mut self, agent: PromptAgent, ctx: &mut ViewContext<Self>) {
        if self.agent_set_up.for_chat == Some(agent) {
            self.agent_set_up.for_chat = None;
            self.agent_set_up.open = false;
        }
        self.refresh_prompt_agents(ctx);
        self.offer_agents(ctx);
        for chat in self.chats() {
            chat.update(ctx, |chat, ctx| {
                if chat.agent() == agent.command_key() {
                    chat.check_installed(ctx);
                    chat.look_again(ctx);
                    chat.signed_in(ctx);
                }
            });
        }
    }

    /// The way of the agents that only sign in inside a terminal: install
    /// them out of sight, then their own sign-in in its window.
    fn set_up_in_terminal(&mut self, agent: PromptAgent, ctx: &mut ViewContext<Self>) {
        let key = agent.command_key();
        let how = dragent_host::provider_accounts::sign_in(key);
        if !self.prompt_installed_agents.contains(&agent) || how.is_none() {
            return self.open_prompt_agent_install(agent, ctx);
        }
        let words = std::iter::once(key).chain(how.into_iter().flat_map(|how| how.args.iter().copied()));
        let request = super::SignInRequest {
            machine_id: None,
            provider: key.to_string(),
            target: None,
            label: String::new(),
            command: words.collect::<Vec<_>>().join(" "),
            baseline: None,
            close_when_connected: true,
            chat: None,
        };
        self.start_provider_sign_in(request, ctx);
    }

    /// Open the projects the person picked, the first in front. Picking them
    /// under the words about what agents do there was trusting them.
    pub(crate) fn bring_in_projects(&mut self, projects: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
        let projects: Vec<_> = projects.into_iter().filter(|root| root.is_dir()).collect();
        let Some(first) = projects.first().cloned() else { return };
        // The last one touched is the most recent.
        for root in projects.iter().rev() {
            self.workspace_trust.trust(root);
            if !self.open_project_roots.contains(root) {
                self.open_project_roots.push(root.clone());
            }
        }
        self.receive_project_folder(first, ProjectFolderIntent::OpenFolder, ctx);
    }
}

#[cfg(test)]
#[path = "agent_set_up_tests.rs"]
mod tests;
