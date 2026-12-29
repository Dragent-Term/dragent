//! After an agent is installed that fills the whole terminal only with a
//! setting of its own: a button that adds the setting. Settings → Provider
//! accounts has it as a switch.

use warpui::ViewContext;

use super::app_update::{NoticeButton, UpdateNotice};
use super::installs::{InstallAct, What};
use super::view::WorkspaceView;
use crate::autoupdate::NoticeTone;
use crate::i18n::{translate, translate_fmt};
use crate::settings::{agent_screen, tool_catalog};

fn name_of(agent: &str) -> String {
    agent_screen::agent_of(agent).map_or_else(|| tool_catalog::label(agent), |known| known.label().to_string())
}

/// The agents `what` installed, by command, and the machine they are on.
fn installed(what: &What) -> (Vec<String>, Option<String>) {
    match what {
        What::Agent(agent) => (agent.cli().map(str::to_string).into_iter().collect(), None),
        What::Machine(job) => (job.job.tools.clone(), Some(job.machine_id.clone())),
        _ => Default::default(),
    }
}

impl WorkspaceView {
    /// Offer it for what was just installed, unless the agent does so already.
    pub(super) fn offer_full_screen(&mut self, what: &What, ctx: &mut ViewContext<Self>) {
        let (agents, machine) = installed(what);
        if agents.is_empty() {
            return;
        }
        let there = machine.clone();
        let could = async move { agent_screen::could_be_on(there.as_deref(), &agents) };
        ctx.spawn(could, move |view, agents, ctx| {
            let Some(agent) = agents.into_iter().next() else { return };
            let name = name_of(&agent);
            let name = [("agent", name.as_str())];
            let notice = UpdateNotice {
                title: translate_fmt("workspace.installs.agent-installed", "{agent} installed", &name),
                detail: translate_fmt(
                    "workspace.full-screen.offer",
                    "{agent} fills the whole terminal only when its own settings say so. Add that setting?",
                    &name,
                ),
                tone: NoticeTone::Good,
                id: 0,
                button: Some(NoticeButton {
                    label: translate("workspace.full-screen.turn-on", "Use full screen"),
                    act: InstallAct::FullScreen { agent, machine },
                }),
            };
            view.install_notice(notice, ctx);
        });
    }

    pub(super) fn turn_on_full_screen(&mut self, agent: String, machine: Option<String>, ctx: &mut ViewContext<Self>) {
        self.dismiss_update_notice(ctx);
        let name = name_of(&agent);
        ctx.spawn(async move { agent_screen::switch(machine.as_deref(), &agent, true) }, move |view, ended, ctx| {
            let name = [("agent", name.as_str())];
            let (title, detail, tone) = match ended {
                Ok(()) => (
                    translate_fmt("workspace.full-screen.on", "{agent} uses the full screen", &name),
                    translate(
                        "workspace.full-screen.on-about",
                        "From its next start. Change it in Settings → Provider accounts.",
                    ),
                    NoticeTone::Good,
                ),
                Err(why) => (
                    translate_fmt("workspace.full-screen.not-on", "{agent}'s settings weren't changed", &name),
                    why,
                    NoticeTone::Bad,
                ),
            };
            view.install_notice(UpdateNotice { title, detail, tone, id: 0, button: None }, ctx);
        });
    }
}
