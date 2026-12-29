//! The agent menu: the creation screen's own, choosing for this chat.

use std::collections::HashSet;
use std::rc::Rc;

use dragent_host::agent_accounts::Selection;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Flex, ParentElement, Text,
};
use warpui::{AppContext, EventContext, UpdateView as _, ViewAsRef, ViewContext};
use warpui_core::units::IntoPixels as _;

use super::menu::{self, Menu, Pick};
use super::{Account, ChatComposer, ComposerAction, ComposerEvent};
use crate::automations::executor::prompt_agent;
use crate::settings::AgentModelFavorite;
use crate::workspace::project_prompt::{render_agent_menu_with, AgentMenuAct, AgentMenuProps};
use crate::workspace::{PickerAccount, PromptAgent};

/// About how tall a model's row is, to keep the highlighted one in sight.
const ROW: f32 = 27.0;

fn selection(id: &str) -> Selection {
    Selection::parse(id).unwrap_or_default()
}

fn account_id(selection: &Selection) -> String {
    match selection {
        Selection::Profile(id) => id.to_string(),
        Selection::System | Selection::Inherit => "system".to_string(),
    }
}

impl ChatComposer {
    fn favorites() -> Vec<AgentModelFavorite> {
        crate::settings::AppSettings::global()
            .agent_model_favorites
            .clone()
    }

    /// The model rows: what the search leaves, favourites first. `None` is
    /// the agent's own default.
    pub(super) fn model_rows(&self, app: &impl ViewAsRef) -> Vec<(Option<String>, String)> {
        let all = self.state.models.iter().map(|model| {
            let id = Some(model.id.clone()).filter(|id| !id.is_empty());
            (id, model.name.clone())
        });
        let search = self.filter_editor.as_ref(app).get_text().to_string();
        let agent = &self.state.agent;
        crate::workspace::arranged_models(all.collect(), agent, &search, &Self::favorites(), |id| {
            crate::cli::model::check(agent, id).is_ok()
        })
    }

    /// The agent the search names, when it isn't the one chosen.
    fn named_agent(&self, app: &impl ViewAsRef) -> Option<String> {
        let search = self
            .filter_editor
            .as_ref(app)
            .get_text()
            .trim()
            .to_lowercase();
        let free = self.state.chat.is_none() || !self.state.working;
        let installed = &self.state.installed_agents;
        let other = |id: &str| {
            free && id != self.state.agent
                && installed.as_ref().is_none_or(|known| known.iter().any(|one| one == id))
        };
        (!search.is_empty())
            .then(|| {
                let mut agents = self.state.agents.iter();
                agents.find(|a| other(&a.id) && a.name.to_lowercase().contains(&search))
            })?
            .map(|agent| agent.id.clone())
    }

    /// Enter in the menu.
    pub(super) fn pick_highlighted(&mut self, at: usize, ctx: &mut ViewContext<Self>) {
        if let Some(agent) = self.named_agent(ctx) {
            self.pick(Pick::Agent(agent), ctx);
        } else if let Some((model, _)) = self.model_rows(ctx).into_iter().nth(at) {
            self.pick(Pick::Model(model.unwrap_or_default()), ctx);
        }
    }

    /// Show a pick and tell the tab. The agent's menu stays, so its model,
    /// effort and account can all be picked: a click outside closes it.
    pub(super) fn pick(&mut self, pick: Pick, ctx: &mut ViewContext<Self>) {
        // An uninstalled agent is never picked: its install opens instead.
        if let Pick::Agent(id) = &pick {
            if let Some(installed) = &self.state.installed_agents {
                if !installed.iter().any(|one| one == id) {
                    ctx.emit(ComposerEvent::InstallAgent(id.clone()));
                    return self.close_menu(ctx);
                }
            }
            if !crate::agent_offer::is_on(id) {
                crate::agent_offer::switch(id, true);
            }
            // Nor is one that isn't signed in: that opens instead.
            if self.state.signed_out_agents.contains(id) {
                ctx.emit(ComposerEvent::SignInAgent(id.clone()));
                return self.close_menu(ctx);
            }
        }
        let stays = !matches!(pick, Pick::Access(_) | Pick::Snooze(_) | Pick::Project(_));
        let agent = matches!(pick, Pick::Agent(_));
        if let Some(event) = menu::choose(&mut self.state, pick) {
            ctx.emit(event);
        }
        if !stays {
            return self.close_menu(ctx);
        }
        if agent {
            ctx.update_view(&self.filter_editor, |editor, ectx| {
                editor.set_text("", ectx)
            });
            if let Some(open) = &mut self.menu {
                open.highlight = 0;
            }
        }
        ctx.notify();
    }

    pub(super) fn on_agent_menu(&mut self, act: &AgentMenuAct, ctx: &mut ViewContext<Self>) {
        match act.clone() {
            AgentMenuAct::Model(model) => self.pick(Pick::Model(model.unwrap_or_default()), ctx),
            AgentMenuAct::Favorite(favorite) => {
                crate::teams::models::toggle_favorite(favorite);
                ctx.focus(&self.filter_editor);
            }
            AgentMenuAct::Account(account) => self.pick(Pick::Account(account_id(&account)), ctx),
            AgentMenuAct::Fast => self.pick(Pick::Fast(!self.state.fast), ctx),
            AgentMenuAct::Ultracode => self.pick(Pick::Ultracode(!self.state.ultracode), ctx),
            AgentMenuAct::Close => self.close_menu(ctx),
            AgentMenuAct::EffortAt(x) => {
                let levels = self.levels();
                let found = ctx
                    .element_position_by_id("prompt-effort-track")
                    .and_then(|track| crate::workspace::picker_effort_at(&levels, x, track));
                if let Some(level) = found {
                    self.pick(Pick::Effort(level), ctx);
                }
            }
        }
    }

    fn levels(&self) -> Vec<String> {
        self.state.efforts.iter().map(|e| e.id.clone()).collect()
    }

    /// The effort beside the chosen one, for the arrow keys.
    pub(super) fn step_effort(&mut self, up: bool, ctx: &mut ViewContext<Self>) {
        let levels = self.levels();
        let now = self.state.effort.as_ref();
        let at = levels.iter().position(|level| Some(level) == now).unwrap_or(0);
        let next = if up {
            (at + 1).min(levels.len().saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        if let Some(level) = levels.get(next) {
            self.pick(Pick::Effort(level.clone()), ctx);
        }
    }

    /// Keep the highlighted model where it can be seen.
    pub(super) fn show_highlight(&self, at: usize) {
        let top = (at as f32 * ROW - 130.0).max(0.0);
        self.menu_scroll.scroll_to(top.into_pixels());
    }

    pub(super) fn render_agent_menu(&self, app: &AppContext) -> Box<dyn Element> {
        let view_id = self.view_id();
        let theme = self.theme;
        let agent = prompt_agent(&self.state.agent).unwrap_or(PromptAgent::Claude);
        let fresh = self.state.chat.is_none();
        // Only agents a chat can be with: installed ones first, the rest
        // in a search, once the lookup where the chat runs is in.
        // Until then every agent stands as installed, as before.
        let (installed_ids, missing_ids) = agent_groups(&self.state);
        let listed: HashSet<PromptAgent> = installed_ids
            .iter()
            .filter_map(|id| prompt_agent(id))
            .collect();
        let catalog: Vec<PromptAgent> = missing_ids
            .iter()
            .filter_map(|id| prompt_agent(id))
            .collect();
        let signed_out: HashSet<PromptAgent> =
            self.state.signed_out_agents.iter().filter_map(|id| prompt_agent(id)).collect();
        let checked = self.state.installed_agents.is_some();
        let accounts: Vec<PickerAccount> =
            self.state
                .accounts
                .iter()
                .map(|account: &Account| PickerAccount {
                    label: account.name.clone(),
                    short: account.name.clone(),
                    selection: selection(&account.id),
                    accent: account.accent.as_deref().and_then(|name| {
                        crate::settings::agent_accounts::accent_color(&theme, name)
                    }),
                })
                .collect();
        let search = self.filter_editor.as_ref(app).get_text().to_string();
        let send = move |ctx: &mut EventContext, action: ComposerAction| {
            ctx.dispatch_typed_action_for(view_id, action)
        };
        let props = AgentMenuProps {
            view_id,
            agent,
            accounts: &accounts,
            selected_account: &selection(&self.state.account),
            models: &self.model_rows(app),
            selected_model: self.state.model.as_deref(),
            favorites: &Self::favorites(),
            effort_stops: &self.levels(),
            mode_chat: None,
            current_effort: self.state.effort.as_deref(),
            no_effort: self.state.no_effort,
            // Only an existing chat whose model can go faster.
            fast: self
                .state
                .chat
                .as_ref()
                .is_some_and(|chat| chat.more.can_go_fast)
                .then_some(self.state.fast),
            ultracode: self.state.can_ultracode().then_some(self.state.ultracode),
            theme: &theme,
            ui: self.ui_font(),
            states: &self.hovers,
            scroll: &self.menu_scroll,
            strip_scroll: &self.strip_scroll,
            act: Rc::new(move |ctx, act| send(ctx, ComposerAction::AgentMenu(act))),
            highlight: self
                .menu
                .filter(|open| open.menu == Menu::Agent)
                .map(|open| open.highlight),
            search_editor: &self.filter_editor,
            search: &search,
            selected: Some(agent),
            installed: &listed,
            checking: !checked,
            installed_only: !checked,
            signed_out: &signed_out,
            not_installed_from: checked.then_some(catalog.as_slice()),
            with_dragent: false,
            can_set_up: !crate::remote_fs::is_remote(&self.state.folder),
            // What can't be picked opens what is missing.
            pick: Rc::new(move |ctx, agent, _| {
                let id = agent.command_key().to_string();
                send(ctx, ComposerAction::Pick(Pick::Agent(id)))
            }),
            clear_search: Rc::new(move |ctx| send(ctx, ComposerAction::ClearSearch)),
        };
        let body = render_agent_menu_with(props, self.others_entry());
        if !fresh && self.state.working {
            // Another agent or account can only be picked once this one rests.
            let reason = crate::i18n::translate(
                "chat.hand-over.working",
                "Stop the agent first, then go on with another one.",
            );
            return Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(6.0)
                    .with_child(
                        Container::new(
                            Text::new(
                                reason,
                                self.ui_font(),
                                crate::theme::type_scale::small(),
                            )
                            .with_color(theme.sub_text())
                            .soft_wrap(true)
                            .finish(),
                        )
                        .with_padding_left(10.0)
                        .with_padding_right(10.0)
                        .with_background_color(theme.surface_1())
                        .with_border(
                            warpui_core::scene::Border::all(1.0).with_border_color(theme.outline()),
                        )
                        .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                            warpui_core::scene::Radius::Pixels(10.0),
                        ))
                        .with_padding_top(7.0)
                        .with_padding_bottom(7.0)
                        .finish(),
                    )
                    .with_child(body)
                    .finish();
        }
        body
    }
}

/// The picker's agents in order: installed first, then the rest, each in
/// the order the tab offered them. Nothing is missing until looked up.
fn agent_groups(state: &crate::chat::composer::ComposerState) -> (Vec<String>, Vec<String>) {
    match &state.installed_agents {
        None => (state.agents.iter().map(|choice| choice.id.clone()).collect(), Vec::new()),
        Some(installed) => {
            let (mut now, mut later) = (Vec::new(), Vec::new());
            for choice in &state.agents {
                if installed.iter().any(|one| one == &choice.id) {
                    now.push(choice.id.clone());
                } else {
                    later.push(choice.id.clone());
                }
            }
            (now, later)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::agent_groups;
    use crate::chat::composer::{ComposerState, MenuChoice};

    fn state(installed: Option<Vec<&str>>) -> ComposerState {
        ComposerState {
            agents: ["claude", "codex", "grok", "cline"]
                .into_iter()
                .map(|id| MenuChoice { id: id.into(), name: id.into(), about: None })
                .collect(),
            installed_agents: installed.map(|ids| ids.into_iter().map(str::to_string).collect()),
            ..Default::default()
        }
    }

    #[test]
    fn installed_agents_come_first_and_the_rest_follow() {
        assert_eq!(
            agent_groups(&state(Some(vec!["cline", "claude"]))),
            (vec!["claude".to_string(), "cline".to_string()], vec!["codex".to_string(), "grok".to_string()])
        );
        assert_eq!(agent_groups(&state(None)).1, Vec::<String>::new());
        assert_eq!(agent_groups(&state(Some(vec![]))).0, Vec::<String>::new());
    }
}
