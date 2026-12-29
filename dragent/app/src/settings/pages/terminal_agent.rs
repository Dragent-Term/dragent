//! Settings → Agent → "Help in the terminal": who "Fix with agent" calls in,
//! and what it may see.

use std::collections::HashSet;
use std::rc::Rc;

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement, SavePosition, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::ViewContext;

use dragent_agent::autonomy::TerminalAccess;
use warpui_core::scene::{CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{card_rows, info_row, secondary_button, setting_row, toggle_row};
use super::super::SettingsEvent;
use crate::agent::terminal_helper;
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::settings::AgentModelFavorite;
use crate::teams::{efforts, models, usual_model};
use crate::theme::{type_scale, Theme};
use crate::workspace::project_prompt::{menu_caption, render_agent_menu_with, AgentMenuAct};
use crate::workspace::PromptAgent;

/// What a control of this card asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalAgentAct {
    Toggle,
    Agent(PromptAgent),
    Model(String),
    /// The effort slider was pressed or dragged at this window x.
    EffortAt(f32),
    Access(TerminalAccess),
    /// Ask again before commands like this one.
    ForgetRule(String),
    ToggleSecrets,
    ToggleFiles,
    Favorite(AgentModelFavorite),
}

pub(crate) const CHIP_TAG: &str = "settings_terminal_agent_chip";
/// The menu under the chip, with all there is to choose.
pub(crate) const MENU: &str = "terminal_agent";

/// A level's name, and what it means.
fn access_words(access: TerminalAccess) -> (String, String) {
    match access {
        TerminalAccess::ReadOnly => (
            translate("settings.terminal-agent.access-suggest", "Only suggest"),
            translate("settings.terminal-agent.access-suggest-desc", "It looks and suggests. Nothing happens until you accept it."),
        ),
        TerminalAccess::Ask => (
            translate("settings.terminal-agent.access-ask", "Ask every time"),
            translate("settings.terminal-agent.access-ask-desc", "It asks before each command and each change to a file."),
        ),
        TerminalAccess::AcceptEdits => (
            translate("settings.terminal-agent.access-edits", "Ask before commands"),
            translate("settings.terminal-agent.access-edits-desc", "It changes files in the project by itself and asks before each command."),
        ),
        TerminalAccess::Risky => (
            translate("settings.terminal-agent.access-risky", "Ask when it’s risky"),
            translate(
                "settings.terminal-agent.access-risky-desc",
                "It works by itself. It asks before commands that can delete, publish, deploy or need sudo, and before changes outside the project.",
            ),
        ),
        TerminalAccess::Full => (
            translate("settings.terminal-agent.access-full", "Full access"),
            translate("settings.terminal-agent.access-full-desc", "It does everything without asking, also in the background."),
        ),
    }
}

/// The agent that helps now, and its model as saved for it.
fn in_use(view: &SettingsView) -> Option<(PromptAgent, Option<String>)> {
    let agent = terminal_helper::agent()?;
    let saved = &view.app_settings.agent.terminal_agent;
    let own = saved.agent.as_deref() == Some(agent.command_key());
    Some((agent, saved.model.clone().filter(|_| own)))
}

/// How long it thinks, where its model leaves that open.
fn effort_of(view: &SettingsView, agent: PromptAgent, model: Option<&str>) -> Option<String> {
    let (key, saved) = (agent.command_key(), &view.app_settings.agent.terminal_agent);
    let own = saved.effort.as_deref().filter(|_| saved.agent.as_deref() == Some(key));
    efforts::in_use(key, model, own)
}

pub(super) fn render_card(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let (ui, id) = (view.ui_font, view.view_id);
    let settings = &view.app_settings.agent;
    let saved = &settings.terminal_agent;
    let act = SettingsAction::TerminalAgent;
    let mut rows = vec![toggle_row(
        theme,
        ui,
        id,
        view.hover("terminal_agent_on"),
        &translate("settings.terminal-agent.on", "Your agent in the terminal"),
        Some(&translate(
            "settings.terminal-agent.on-desc",
            "Fix on a command that failed, and Ask at any time. Your own agent finds the cause, changes files, runs commands and checks that it works, on a card above the command line.",
        )),
        saved.enabled,
        act(TerminalAgentAct::Toggle),
    )];
    if !saved.enabled {
        return card_rows(theme, rows);
    }
    let Some((agent, model)) = in_use(view) else {
        rows.push(info_row(
            theme,
            ui,
            &translate("settings.terminal-agent.nobody", "No agent is ready"),
            &translate("settings.terminal-agent.nobody-desc", "Sign in to one and switch it on under Agents offered."),
        ));
        return card_rows(theme, rows);
    };
    let key = agent.command_key();
    let label = match usual_model::name_of_choice(key, model.as_deref()) {
        Some(model) => format!("{} · {model}", agent.label()),
        None => agent.label().to_string(),
    };
    let access = terminal_helper::access_of(key);
    let chip = crate::workspace::labelled_agent_chip(
        theme,
        ui,
        crate::workspace::prompt_agent_image(agent, theme, 16.0, 1.0),
        label,
        Some(match effort_of(view, agent, model.as_deref()) {
            Some(level) => format!("{} · {}", crate::workspace::effort_stop_label(&level), access_words(access).0),
            None => access_words(access).0,
        }),
        None,
        view.hover("terminal_agent_btn"),
        move |ectx| ectx.dispatch_typed_action_for(id, SettingsAction::TogglePicker(MENU.to_string())),
    );
    rows.push(setting_row(
        theme,
        ui,
        &translate("settings.terminal-agent.agent", "Agent and model"),
        Some(&translate(
            "settings.terminal-agent.agent-desc",
            "It uses your own sign-in with that agent. It starts when first needed and stops after a few quiet minutes.",
        )),
        SavePosition::new(chip, CHIP_TAG).finish(),
    ));
    // With the other levels nothing is asked, or nothing runs.
    if matches!(access, TerminalAccess::Ask | TerminalAccess::AcceptEdits | TerminalAccess::Risky) {
        for rule in terminal_helper::rules::all() {
            let forget = secondary_button(
                theme,
                ui,
                id,
                view.hover(&format!("terminal_agent_rule_{rule}")),
                &translate("settings.terminal-agent.ask-again", "Ask again"),
                act(TerminalAgentAct::ForgetRule(rule.clone())),
            );
            rows.push(setting_row(
                theme,
                ui,
                &rule,
                Some(&translate("settings.terminal-agent.rule-desc", "Runs without asking. You chose “Always allow” for it.")),
                forget,
            ));
        }
    }
    rows.push(toggle_row(
        theme,
        ui,
        id,
        view.hover("terminal_agent_secrets"),
        &translate("settings.terminal-agent.secrets", "Hide passwords and keys"),
        Some(&translate(
            "settings.terminal-agent.secrets-desc",
            "Takes the passwords and keys Dragent finds out of a command's output before your agent gets it.",
        )),
        saved.protect_secrets,
        act(TerminalAgentAct::ToggleSecrets),
    ));
    let about_files = if dragent_host::chat_service::wall::HERE {
        translate(
            "settings.terminal-agent.files-desc",
            "Your agent, and anything it runs, can't open .env files, SSH keys or cloud logins. A command that needs one is left for you to run.",
        )
    } else {
        translate(
            "settings.terminal-agent.files-asked-desc",
            "Your agent is asked to leave .env files, SSH keys and cloud logins alone. This computer can't stop it from opening them.",
        )
    };
    rows.push(toggle_row(
        theme,
        ui,
        id,
        view.hover("terminal_agent_files"),
        &translate("settings.terminal-agent.files", "Close files with secrets"),
        Some(&about_files),
        saved.close_secrets,
        act(TerminalAgentAct::ToggleFiles),
    ));
    rows.push(toggle_row(
        theme,
        ui,
        id,
        view.hover("proactive_scan"),
        &translate("settings.terminal-agent.by-itself", "Look at failed commands by itself"),
        Some(&translate(
            "settings.terminal-agent.by-itself-desc",
            "Off, nothing is sent until you click. On, your agent looks at each command that fails and shows one line when it knows a fix. This uses your plan with that agent.",
        )),
        settings.proactive_error_scanning,
        SettingsAction::ToggleProactiveErrorScanning,
    ));
    if settings.proactive_error_scanning {
        rows.push(toggle_row(
            theme,
            ui,
            id,
            view.hover("auto_fix"),
            &translate("settings.terminal-agent.open-fix", "Open the suggestion at once"),
            Some(&translate("settings.terminal-agent.open-fix-desc", "Shows the whole card instead of one line.")),
            settings.auto_fix_on_failure,
            SettingsAction::ToggleAutoFixOnFailure,
        ));
    }
    card_rows(theme, rows)
}

type Models = Vec<(Option<String>, String)>;

/// The models the search leaves of `all`, favourites first. A search that
/// names one of the agents `able` to help is about that one: the models of
/// the agent in use stay as they are.
fn found(all: Models, agent: &str, able: &HashSet<PromptAgent>, search: &str, favorites: &[AgentModelFavorite]) -> Models {
    let words = search.trim().to_lowercase();
    let names_agent = !words.is_empty() && able.iter().any(|one| one.label().to_lowercase().contains(&words));
    let arranged = |search: &str| {
        let valid = |id: &str| !names_agent && crate::cli::model::check(agent, id).is_ok();
        crate::workspace::arranged_models(all.clone(), agent, search, favorites, valid)
    };
    match arranged(search) {
        rows if rows.is_empty() && names_agent => arranged(""),
        rows => rows,
    }
}

/// "What it may do" in the menu: the levels, and what the chosen one means.
fn access_section(view: &SettingsView, theme: &Theme, agent: PromptAgent) -> Box<dyn Element> {
    let (ui, id, theme) = (view.ui_font, view.view_id, *theme);
    let now = terminal_helper::access_of(agent.command_key());
    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(menu_caption(&theme, ui, &translate("settings.terminal-agent.may-do", "What it may do").to_uppercase()));
    for each in terminal_helper::offers(agent.command_key()) {
        let (name, chosen) = (access_words(each).0, each == now);
        let row = Hoverable::new(view.hover(&format!("terminal_agent_access_{each:?}")), move |state| {
            let words = Text::new(name.clone(), ui, type_scale::body())
                .with_color(theme.main_text())
                .with_style(Properties { weight: if chosen { Weight::Semibold } else { Weight::Normal }, ..Default::default() })
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis());
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, words.finish()).finish());
            if chosen {
                row = row.with_child(render_icon(AppIcon::Check, theme.main_text(), 13.0));
            }
            Container::new(row.finish())
                .with_background_color(if state.is_hovered() { theme.surface_3() } else { theme.scrim(0) })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_horizontal_padding(10.0)
                .with_vertical_padding(5.0)
                .finish()
        });
        let pick = move |ectx: &mut warpui::EventContext, _: &warpui::AppContext, _| {
            ectx.dispatch_typed_action_for(id, SettingsAction::TerminalAgent(TerminalAgentAct::Access(each)));
        };
        list = list.with_child(row.with_cursor(Cursor::PointingHand).on_click(pick).finish());
    }
    let about = Text::new(access_words(now).1, ui, type_scale::small()).with_color(theme.sub_text()).soft_wrap(true);
    let about = Container::new(about.finish()).with_horizontal_padding(10.0).with_padding_top(4.0).with_padding_bottom(6.0);
    list.with_child(about.finish()).finish()
}

/// The menu under the chip: the agents that can help, their models, how long
/// one thinks and what it may do.
pub(crate) fn render_menu(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let now = in_use(view);
    let agent = now.as_ref().map_or(PromptAgent::Claude, |(agent, _)| *agent);
    let model = now.and_then(|(_, model)| model);
    let effort = effort_of(view, agent, model.as_deref());
    let own = access_section(view, theme, agent);
    agent_menu(view, theme, (agent, model, effort), Some(own), MENU, SettingsAction::TerminalAgent)
}

/// Picking an agent that can chat, its model and how long it thinks. `tell`:
/// who hears of it.
pub(super) fn agent_menu(
    view: &SettingsView,
    theme: &Theme,
    (agent, saved, effort): (PromptAgent, Option<String>, Option<String>),
    own: Option<Box<dyn Element>>,
    key: &'static str,
    tell: fn(TerminalAgentAct) -> SettingsAction,
) -> Box<dyn Element> {
    let id = view.view_id;
    let able: HashSet<PromptAgent> = terminal_helper::able().collect();
    let model = usual_model::in_use(agent.command_key(), saved.as_deref());
    let all = models::cli_choices(agent).into_iter().map(|(id, name)| (Some(id), name)).collect();
    let favorites = &view.app_settings.agent_model_favorites;
    let models = found(all, agent.command_key(), &able, &view.agent_menu_search, favorites);
    let levels = efforts::levels(agent.command_key(), saved.as_deref());
    let props = crate::workspace::AgentMenuProps {
        view_id: id,
        agent,
        accounts: &[],
        selected_account: &dragent_host::agent_accounts::Selection::Inherit,
        models: &models,
        selected_model: model.as_deref(),
        favorites: &view.app_settings.agent_model_favorites,
        effort_stops: &levels,
        current_effort: effort.as_deref(),
        no_effort: levels.is_empty() && efforts::has_none(agent.command_key(), saved.as_deref()),
        fast: None,
        ultracode: None,
        mode_chat: None,
        theme,
        ui: view.ui_font,
        states: &view.hover_states,
        scroll: &view.agent_menu_scroll,
        strip_scroll: &view.agent_menu_strip_scroll,
        act: Rc::new(move |ectx, asked| {
            let act = match asked {
                AgentMenuAct::Model(Some(model)) => TerminalAgentAct::Model(model),
                AgentMenuAct::Favorite(favorite) => TerminalAgentAct::Favorite(favorite),
                AgentMenuAct::EffortAt(x) => TerminalAgentAct::EffortAt(x),
                AgentMenuAct::Close => {
                    return ectx.dispatch_typed_action_for(id, SettingsAction::TogglePicker(key.to_string()))
                }
                // This menu shows none of the others.
                _ => return,
            };
            ectx.dispatch_typed_action_for(id, tell(act));
        }),
        highlight: None,
        search_editor: &view.agent_menu_search_editor,
        search: &view.agent_menu_search,
        selected: Some(agent),
        installed: &able,
        checking: false,
        installed_only: true,
        signed_out: &crate::agent_offer::all_out(),
        not_installed_from: None,
        with_dragent: false,
        can_set_up: true,
        pick: Rc::new(move |ectx, agent, _| {
            ectx.dispatch_typed_action_for(id, tell(TerminalAgentAct::Agent(agent)));
        }),
        clear_search: Rc::new(move |ectx| {
            ectx.dispatch_typed_action_for(id, SettingsAction::ClearAgentMenuSearch);
        }),
    };
    let menu = render_agent_menu_with(props, own);
    warpui_core::elements::Dismiss::new(menu)
        .on_dismiss(move |ectx, _| {
            ectx.dispatch_typed_action_for(id, SettingsAction::TogglePicker(key.to_string()))
        })
        .prevent_interaction_with_other_elements()
        .finish()
}

/// The level at window `x` of the menu's slider.
pub(super) fn level_at(agent: PromptAgent, model: Option<&str>, x: f32, ctx: &ViewContext<SettingsView>) -> Option<String> {
    let track = ctx.element_position_by_id("prompt-effort-track")?;
    crate::workspace::picker_effort_at(&efforts::levels(agent.command_key(), model), x, track)
}

impl SettingsView {
    /// Star or unstar a model.
    pub(super) fn turn_favorite(&mut self, favorite: &AgentModelFavorite) {
        let all = &mut self.app_settings.agent_model_favorites;
        let same = |known: &AgentModelFavorite| known.agent == favorite.agent && known.model == favorite.model;
        match all.iter().position(same) {
            Some(at) => drop(all.remove(at)),
            None => all.push(favorite.clone()),
        }
    }

    pub(crate) fn handle_terminal_agent(&mut self, act: &TerminalAgentAct, ctx: &mut ViewContext<Self>) {
        // What is shown is what is meant: a model is picked for that agent.
        let shown = terminal_helper::agent().map(|agent| agent.command_key().to_string());
        let level = match act {
            TerminalAgentAct::EffortAt(x) => {
                in_use(self).and_then(|(agent, model)| level_at(agent, model.as_deref(), *x, ctx))
            }
            // Its own models are what is looked for next.
            TerminalAgentAct::Agent(_) => {
                self.handle_nav(&SettingsAction::ClearAgentMenuSearch, ctx);
                None
            }
            _ => None,
        };
        let saved = &mut self.app_settings.agent.terminal_agent;
        let hold = |saved: &mut dragent_agent::autonomy::TerminalAgentSettings| {
            if saved.agent != shown {
                saved.agent = shown.clone();
                (saved.model, saved.effort) = (None, None);
            }
        };
        match act {
            TerminalAgentAct::Toggle => saved.enabled = !saved.enabled,
            TerminalAgentAct::Agent(agent) => {
                let key = agent.command_key();
                if saved.agent.as_deref() != Some(key) {
                    saved.agent = Some(key.to_string());
                    (saved.model, saved.effort) = (None, None);
                }
            }
            TerminalAgentAct::Model(model) => {
                hold(saved);
                saved.model = Some(model.clone());
            }
            TerminalAgentAct::EffortAt(_) => {
                let Some(level) = level else {
                    return;
                };
                hold(saved);
                saved.effort = Some(level);
            }
            TerminalAgentAct::Access(access) => saved.access = *access,
            TerminalAgentAct::ForgetRule(rule) => terminal_helper::rules::forget(rule),
            TerminalAgentAct::ToggleSecrets => saved.protect_secrets = !saved.protect_secrets,
            TerminalAgentAct::ToggleFiles => saved.close_secrets = !saved.close_secrets,
            TerminalAgentAct::Favorite(favorite) => self.turn_favorite(favorite),
        }
        self.app_settings.save();
        ctx.emit(SettingsEvent::AppSettingsChanged);
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_finds_models_and_agents() {
        let model = |id: &str, name: &str| (Some(id.to_string()), name.to_string());
        let all = vec![model("opus", "Opus 5.6"), model("sonnet", "Sonnet 5.6")];
        let able = HashSet::from([PromptAgent::Claude, PromptAgent::Codex]);
        let star = AgentModelFavorite { agent: "claude".into(), model: "sonnet".into(), label: String::new() };
        let search = |words: &str| found(all.clone(), "claude", &able, words, &[star.clone()]);
        assert_eq!(search("opus"), [model("opus", "Opus 5.6")]);
        assert_eq!(search(""), [model("sonnet", "Sonnet 5.6"), model("opus", "Opus 5.6")], "favourites first");
        assert_eq!(search("Codex").len(), 2, "the words are about the agent");
    }
}
