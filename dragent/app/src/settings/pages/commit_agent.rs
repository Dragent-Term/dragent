//! Settings → Version Control → who writes commit messages and pull request
//! descriptions: the agent used in the workspace, or one picked here.

use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement, SavePosition};
use warpui::ViewContext;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{secondary_button, setting_row};
use super::super::SettingsEvent;
use super::terminal_agent::{agent_menu, level_at, TerminalAgentAct};
use crate::agent::terminal_helper;
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::settings::WriterChoice;
use crate::teams::{efforts, usual_model};
use crate::theme::Theme;
use crate::workspace::PromptAgent;

pub(crate) const CHIP_TAG: &str = "settings_commit_agent_chip";
pub(crate) const MENU: &str = "commit_agent";

/// The agent picked here, ready or not.
fn picked(view: &SettingsView) -> Option<(PromptAgent, &WriterChoice)> {
    let choice = view.app_settings.git.writer.as_ref()?;
    let agent = PromptAgent::ALL.into_iter().find(|agent| agent.command_key() == choice.agent)?;
    Some((agent, choice))
}

fn effort_of(agent: PromptAgent, choice: &WriterChoice) -> Option<String> {
    efforts::in_use(agent.command_key(), choice.model.as_deref(), choice.effort.as_deref())
}

pub(super) fn render_row(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let (ui, id) = (view.ui_font, view.view_id);
    let picked = picked(view);
    let (icon, label, effort) = match picked {
        Some((agent, choice)) => {
            let label = match usual_model::name_of_choice(agent.command_key(), choice.model.as_deref()) {
                Some(model) => format!("{} · {model}", agent.label()),
                None => agent.label().to_string(),
            };
            let effort = effort_of(agent, choice).map(|level| crate::workspace::effort_stop_label(&level));
            (crate::workspace::prompt_agent_image(agent, theme, 16.0, 1.0), label, effort)
        }
        None => (
            render_icon(AppIcon::Agent, theme.accent, 14.0),
            translate("settings.version-control.writer-in-use", "The one you use there"),
            None,
        ),
    };
    let chip = crate::workspace::labelled_agent_chip(
        theme,
        ui,
        icon,
        label,
        effort,
        None,
        view.hover("commit_agent_btn"),
        move |ectx| ectx.dispatch_typed_action_for(id, SettingsAction::TogglePicker(MENU.to_string())),
    );
    let mut control = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(SavePosition::new(chip, CHIP_TAG).finish());
    if picked.is_some() {
        control = control.with_child(secondary_button(
            theme,
            ui,
            id,
            view.hover("commit_agent_clear"),
            &translate("settings.version-control.writer-clear", "Use the workspace’s"),
            SettingsAction::ClearCommitAgent,
        ));
    }
    setting_row(
        theme,
        ui,
        &translate("settings.version-control.writer", "Written by"),
        Some(&translate(
            "settings.version-control.writer-desc",
            "Your own agent writes commit messages and pull request descriptions, with your sign-in: the one you use in that workspace, or the one you pick here. Passwords and keys are hidden from it.",
        )),
        control.finish(),
    )
}

pub(crate) fn render_menu(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let now = match picked(view) {
        Some((agent, choice)) => (agent, choice.model.clone(), effort_of(agent, choice)),
        None => (terminal_helper::agent().or_else(|| terminal_helper::able().next()).unwrap_or(PromptAgent::Claude), None, None),
    };
    agent_menu(view, theme, now, None, MENU, SettingsAction::CommitAgent)
}

impl SettingsView {
    pub(crate) fn handle_commit_agent(&mut self, act: &TerminalAgentAct, ctx: &mut ViewContext<Self>) {
        // The menu shows this agent's models while nobody is picked.
        let shown = picked(self).map(|(agent, choice)| (agent, choice.clone())).or_else(|| {
            let agent = terminal_helper::agent().or_else(|| terminal_helper::able().next())?;
            Some((agent, WriterChoice { agent: agent.command_key().to_string(), ..WriterChoice::default() }))
        });
        match act {
            TerminalAgentAct::Agent(agent) => {
                // Its own models are what is looked for next.
                self.handle_nav(&SettingsAction::ClearAgentMenuSearch, ctx);
                let key = agent.command_key();
                let saved = &mut self.app_settings.git.writer;
                if saved.as_ref().is_none_or(|choice| choice.agent != key) {
                    *saved = Some(WriterChoice { agent: key.to_string(), ..WriterChoice::default() });
                }
            }
            TerminalAgentAct::Model(model) => {
                self.app_settings.git.writer =
                    shown.map(|(_, choice)| WriterChoice { model: Some(model.clone()), ..choice });
            }
            TerminalAgentAct::EffortAt(x) => {
                let Some((agent, choice)) = shown else {
                    return;
                };
                let Some(level) = level_at(agent, choice.model.as_deref(), *x, ctx) else {
                    return;
                };
                self.app_settings.git.writer = Some(WriterChoice { effort: Some(level), ..choice });
            }
            TerminalAgentAct::Favorite(favorite) => self.turn_favorite(favorite),
            // The menu here shows none of the others.
            _ => return,
        }
        self.app_settings.save();
        ctx.emit(SettingsEvent::AppSettingsChanged);
        ctx.notify();
    }
}
