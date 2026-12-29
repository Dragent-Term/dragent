//! Sending one message to several models at once: which other ones get it too.
//! Each answers in a chat of its own, so they can be read side by side.

use std::path::PathBuf;
use std::rc::Rc;

use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement};
use warpui::{AppContext, ViewAsRef, ViewContext};
use warpui_core::units::IntoPixels as _;

use super::menu::Menu;
use super::render::ringed;
use super::render_menus::agent_icon;
use super::view::Stop;
use super::{ChatComposer, ComposerAction, ComposerEvent};
use crate::icons::{render_icon, AppIcon};
use crate::workspace::project_prompt::{agent_search_field, entry_row, menu_caption, menu_card};

/// More at once than this is hard to read, and costly.
pub(super) const MOST: usize = 5;
/// About how tall a row is, to keep the highlighted one in sight.
const ROW: f32 = 31.0;
const MAX_HEIGHT: f32 = 280.0;
const WIDTH: f32 = 380.0;

/// A model that gets the message too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Other {
    pub agent: String,
    /// `None` when the agent picks its model itself.
    pub model: Option<String>,
    /// What the person knows it by.
    pub name: String,
}

impl ChatComposer {
    /// Every model that could get the message too, and that the search leaves.
    pub(super) fn askable(&self, app: &impl ViewAsRef) -> Vec<Other> {
        let state = &self.state;
        let search = self
            .filter_editor
            .as_ref(app)
            .get_text()
            .trim()
            .to_lowercase();
        let ready = |id: &String| {
            let installed = &state.installed_agents;
            installed.as_ref().is_none_or(|known| known.contains(id))
                && !state.signed_out_agents.contains(id)
                && crate::agent_offer::is_on(id)
        };
        let mut rows = Vec::new();
        for agent in state.agents.iter().filter(|agent| ready(&agent.id)) {
            let models = crate::teams::usual_model::first(
                &agent.id,
                crate::teams::models::choices_for_key(&agent.id),
            );
            let mut models: Vec<(Option<String>, String)> = models
                .into_iter()
                .filter(|(id, _)| !id.is_empty())
                .map(|(id, name)| (Some(id), name))
                .collect();
            if models.is_empty() {
                models.push((None, agent.name.clone()));
            }
            for (model, name) in models {
                // The one the box is set to gets it anyway.
                let own = agent.id == state.agent && (model.is_none() || model == state.model);
                let words = format!("{} {}", agent.name, name).to_lowercase();
                if !own && search.split_whitespace().all(|word| words.contains(word)) {
                    rows.push(Other {
                        agent: agent.id.clone(),
                        model,
                        name,
                    });
                }
            }
        }
        rows
    }

    pub(super) fn toggle_other(&mut self, other: Other, ctx: &mut ViewContext<Self>) {
        if let Some(at) = self.others.iter().position(|had| *had == other) {
            self.others.remove(at);
        } else if self.others.len() < MOST {
            self.others.push(other);
        } else {
            self.notice = Some(crate::i18n::translate_fmt(
                "chat.others.most",
                "At most {max} others at once.",
                &[("max", &MOST.to_string())],
            ));
        }
        self.changed(ctx);
    }

    /// Enter in the list.
    pub(super) fn toggle_highlighted_other(&mut self, at: usize, ctx: &mut ViewContext<Self>) {
        if let Some(other) = self.askable(ctx).into_iter().nth(at) {
            self.toggle_other(other, ctx);
        }
    }

    /// The message goes: tell the tab who else gets it.
    pub(super) fn send_to_others(
        &mut self,
        text: &str,
        files: &[PathBuf],
        ctx: &mut ViewContext<Self>,
    ) {
        let to = std::mem::take(&mut self.others);
        // The box may have been set to one of them since.
        let own =
            |other: &Other| other.agent == self.state.agent && other.model == self.state.model;
        let to: Vec<Other> = to.into_iter().filter(|other| !own(other)).collect();
        if !to.is_empty() {
            ctx.emit(ComposerEvent::AlsoAsk {
                to,
                text: text.to_string(),
                files: files.to_vec(),
            });
        }
    }

    pub(super) fn show_other(&self, at: usize) {
        let top = (at as f32 * ROW - MAX_HEIGHT / 2.0).max(0.0);
        self.menu_scroll.scroll_to(top.into_pixels());
    }

    /// The way in, under the models in the agent menu.
    pub(super) fn others_entry(&self) -> Option<Box<dyn Element>> {
        if !super::menu::available(&self.state, Menu::Others) {
            return None;
        }
        let theme = self.theme;
        let row = entry_row(
            self.view_id(),
            &theme,
            self.ui_font(),
            &self.hovers,
            "ask-others",
            render_icon(AppIcon::Agent, theme.sub_text(), 14.0),
            &crate::i18n::translate("chat.others.open", "Send to other models too…"),
            Some(match self.others.len() {
                0 => {
                    crate::i18n::translate("chat.others.about", "Each answers in a chat of its own")
                }
                n => crate::i18n::translate_fmt(
                    "chat.others.picked",
                    "{n} picked",
                    &[("n", &n.to_string())],
                ),
            }),
            !self.others.is_empty(),
            ComposerAction::ToggleMenu(Menu::Others),
        );
        Some(row)
    }

    pub(super) fn render_others_menu(&self, app: &AppContext) -> Box<dyn Element> {
        let theme = self.theme;
        let highlight = self.menu.map(|open| open.highlight);
        let view_id = self.view_id();
        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let found = self.askable(app);
        if found.is_empty() {
            let words = crate::i18n::translate("chat.others.none", "No matching models");
            rows = rows.with_child(menu_caption(&theme, self.ui_font(), &words));
        }
        for (at, other) in found.into_iter().enumerate() {
            let picked = self.others.contains(&other);
            let (key, icon) = (
                format!("other-{}-{:?}", other.agent, other.model),
                agent_icon(&other.agent, &theme, 14.0),
            );
            let name = other.name.clone();
            let row = entry_row(
                view_id,
                &theme,
                self.ui_font(),
                &self.hovers,
                &key,
                icon,
                &name,
                None,
                picked,
                ComposerAction::ToggleOther(other),
            );
            rows = rows.with_child(ringed(row, highlight == Some(at), 7.0, &theme));
        }
        let search = self.filter_editor.as_ref(app).get_text().to_string();
        let search = agent_search_field(
            &theme,
            &self.hovers,
            &self.filter_editor,
            &search,
            Rc::new(move |ctx| ctx.dispatch_typed_action_for(view_id, ComposerAction::ClearSearch)),
        );
        let list =
            crate::workspace::picker_list(&theme, &self.menu_scroll, rows.finish(), MAX_HEIGHT);
        let title = crate::i18n::translate(
            "chat.others.title",
            "Also send to. Each answers in a chat of its own.",
        );
        let body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.0)
            .with_child(search)
            .with_child(menu_caption(&theme, self.ui_font(), &title))
            .with_child(list);
        menu_card(&theme, body.finish(), WIDTH)
    }

    /// Who else gets it, among what goes with the message.
    pub(super) fn other_chips(&self) -> Vec<Box<dyn Element>> {
        let chip = |(at, other): (usize, &Other)| {
            let remove = self.render_remove(
                Stop::RemoveOther(at),
                ComposerAction::RemoveOther(at),
                false,
            );
            let name = crate::i18n::translate_fmt(
                "chat.others.chip",
                "Also {name}",
                &[("name", &other.name)],
            );
            self.render_chip(
                agent_icon(&other.agent, &self.theme, 14.0),
                &name,
                false,
                remove,
            )
        };
        self.others.iter().enumerate().map(chip).collect()
    }

    /// For the preview window: these get it too, the list open.
    pub(crate) fn preview_others(&mut self, others: Vec<Other>, ctx: &mut ViewContext<Self>) {
        self.others = others;
        self.toggle_menu(Menu::Others, ctx);
    }
}
