//! Settings → Provider accounts → Full screen: agents that need a setting of
//! their own to take the whole terminal, each with a switch that adds it to
//! that agent's settings file or takes it out. On this computer or a machine.

use dragent_host::agent_screen::{self as screen, Problem};
use dragent_host::development::{DevelopmentRequest, DevelopmentResponse};
use warpui::elements::{Container, CrossAxisAlignment, Element, Flex, ParentElement};
use warpui::ViewContext;

use super::agent_accounts::{snapshot_key, AccountAction, MachineSnapshot};
use super::widgets::{card_rows, group_label_note, toggle_row_with_icon, SECTION_GAP, SECTION_LABEL_GAP};
use super::{SettingsAction, SettingsView};
use crate::i18n::{translate, translate_fmt};
use crate::machine_ui as mui;
use crate::theme::Theme;
use crate::workspace::PromptAgent;

/// The agent started with command `cli`.
pub(crate) fn agent_of(cli: &str) -> Option<PromptAgent> {
    PromptAgent::ALL.into_iter().find(|agent| agent.cli() == Some(cli))
}

/// Does `ask` on `machine`, or on this computer. Not for the UI thread.
fn on_machine<T>(machine: Option<&str>, ask: impl FnOnce(screen::Run) -> T) -> Result<T, String> {
    let Some(machine) = machine else {
        return Ok(ask(&dragent_host::development::execute));
    };
    let client = crate::remote_fs::client(machine)?;
    let run = |request: DevelopmentRequest| -> Result<DevelopmentResponse, String> { client.development(request) };
    Ok(ask(&run))
}

/// Which of `agents` could take the whole terminal and don't. Not for the
/// UI thread.
pub(crate) fn could_be_on(machine: Option<&str>, agents: &[String]) -> Vec<String> {
    let agents: Vec<&str> = agents.iter().map(String::as_str).collect();
    let states = on_machine(machine, |run| screen::states(run, &agents)).unwrap_or_default();
    states.into_iter().filter(|(_, on)| !on).map(|(agent, _)| agent.to_string()).collect()
}

/// Not for the UI thread. The error is for the person.
pub(crate) fn switch(machine: Option<&str>, agent: &str, on: bool) -> Result<(), String> {
    on_machine(machine, |run| screen::switch(run, agent, on))?.map_err(|problem| match problem {
        Problem::Unclear(file) => translate_fmt(
            "settings.agent-screen.unclear",
            "Dragent can't change {file} without risking what else is in it. Change it there yourself.",
            &[("file", &file)],
        ),
        Problem::Other(why) => why,
    })
}

/// The installed agents with such a setting. Not for the UI thread.
fn states(machine: Option<&str>) -> Vec<(&'static str, bool)> {
    let names: Vec<String> = screen::agents().map(str::to_string).collect();
    let tools = match machine.map(crate::remote_fs::client) {
        None => match dragent_host::development::execute(DevelopmentRequest::Which { tools: names }) {
            Ok(DevelopmentResponse::Tools(tools)) => tools,
            _ => return Vec::new(),
        },
        Some(Ok(client)) => super::machines_store::probe_tools(&client, &names, Vec::new()).0,
        Some(Err(_)) => return Vec::new(),
    };
    let installed: Vec<&str> = tools.iter().filter(|(_, found)| *found).map(|(name, _)| name.as_str()).collect();
    on_machine(machine, |run| screen::states(run, &installed)).unwrap_or_default()
}

impl SettingsView {
    /// Read them again for the machine shown.
    pub(super) fn read_full_screen(&mut self, ctx: &mut ViewContext<Self>) {
        let machine = self.agent_accounts.selected.clone();
        let key = snapshot_key(&machine);
        ctx.spawn(async move { states(machine.as_deref()) }, move |view, found, ctx| {
            view.agent_accounts.snapshots.entry(key).or_default().full_screen = found;
            ctx.notify();
        });
    }

    pub(super) fn switch_full_screen(&mut self, agent: String, on: bool, ctx: &mut ViewContext<Self>) {
        let machine = self.agent_accounts.selected.clone();
        let key = snapshot_key(&machine);
        let shown = self.agent_accounts.snapshots.entry(key.clone()).or_default();
        shown.full_screen_error = None;
        for (known, state) in &mut shown.full_screen {
            if *known == agent {
                *state = on;
            }
        }
        ctx.notify();
        ctx.spawn(async move { switch(machine.as_deref(), &agent, on) }, move |view, ended, ctx| {
            if let Err(why) = ended {
                view.agent_accounts.snapshots.entry(key).or_default().full_screen_error = Some(why);
                view.read_full_screen(ctx);
            }
            ctx.notify();
        });
    }
}

/// The section, when an agent there has such a setting.
pub(super) fn render(view: &SettingsView, theme: &Theme, snapshot: &MachineSnapshot) -> Option<Box<dyn Element>> {
    let rows: Vec<Box<dyn Element>> = snapshot
        .full_screen
        .iter()
        .filter_map(|(cli, on)| {
            let agent = agent_of(cli)?;
            Some(toggle_row_with_icon(
                theme,
                view.ui_font,
                view.view_id,
                view.hover(&format!("full-screen-{cli}")),
                Some(crate::workspace::agent_image(agent, theme, 16.0, 1.0)),
                agent.label(),
                None,
                *on,
                SettingsAction::AgentAccount(AccountAction::FullScreen { agent: cli.to_string(), on: !on }),
            ))
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    let mut section = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(SECTION_LABEL_GAP)
        .with_child(group_label_note(
            theme,
            view.ui_font,
            &translate("settings.agent-screen.title", "Full screen in the terminal"),
            &translate(
                "settings.agent-screen.about",
                "These agents fill the whole terminal only when their own settings say so. A switch here changes that setting for you, and counts from the agent's next start.",
            ),
        ))
        .with_child(card_rows(theme, rows));
    if let Some(error) = &snapshot.full_screen_error {
        section = section.with_child(mui::text(view.ui_font, error.clone(), 12.0, theme.ui_red()));
    }
    Some(Container::new(section.finish()).with_padding_top(SECTION_GAP).finish())
}
