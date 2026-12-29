//! Keeping the agents on offer right: who is signed in is asked in the
//! background whenever the installed agents were looked up, and after a
//! sign-in.

use warpui::{UpdateView as _, ViewContext};

use super::view::WorkspaceView;
use super::PromptAgent;

impl WorkspaceView {
    /// Ask the agents that are switched on whether they are signed in.
    /// `again`: whatever they said a moment ago.
    pub(crate) fn look_who_is_signed_in(&mut self, again: bool, ctx: &mut ViewContext<Self>) {
        if cfg!(test) {
            return;
        }
        let installed: Vec<PromptAgent> = self.prompt_installed_agents.iter().copied().collect();
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    crate::agent_offer::carry_over();
                    let on = installed.into_iter().map(PromptAgent::command_key).filter(|agent| crate::agent_offer::is_on(agent));
                    let on: Vec<&str> = on.collect();
                    // Its model is wanted before any menu is opened. Saved,
                    // so this starts an agent only the first time.
                    for agent in on.iter().filter(|agent| crate::teams::usual_model::of(agent).is_none()) {
                        crate::teams::live_models::models(agent);
                    }
                    on.into_iter().fold(false, |news, agent| crate::agent_offer::ask(agent, again) || news)
                })
                .await
                .unwrap_or(false)
            },
            |view, _, ctx| view.offer_agents(ctx),
        );
    }

    /// Show the agents that are on offer now.
    pub(crate) fn offer_agents(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.update_view(&self.settings_view, |page, ctx| page.take_switched_agents(ctx));
        self.sync_automation_agents(ctx);
        ctx.notify();
    }
}
