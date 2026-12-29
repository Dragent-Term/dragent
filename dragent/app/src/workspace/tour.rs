//! The guided tour: a dimmed window with a spotlight on one control at a time
//! and a small card explaining it.
//!
//! Each place (see [`steps::Place`]) has its own part, which starts by itself
//! the first time that place is in front with nothing over it. Steps are
//! remembered one by one, so a step added later is shown to people who took
//! the tour before. A step whose control is not on screen waits for next time.

mod card;
pub(crate) mod steps;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use warpui::elements::Element;
use warpui::fonts::FamilyId;
use warpui::geometry::rect::RectF;
use warpui::r#async::Timer;
use warpui::{AppContext, ReadView, TypedActionView, UpdateView, ViewContext};
use warpui_core::elements::MouseStateHandle;

use super::action::{PromptMenu, WorkspaceAction};
use super::pane::WorkspacePane;
use super::view::WorkspaceView;
use crate::setup::settings::UiSettings;
use crate::theme::Theme;

use super::chat_list::{OpenMenu, SectionAction};
use super::left_panel::LeftPanelAction;
pub(crate) use card::Shown;
use steps::{Menu, Place, Step};

/// After an action, so the screen it opened is drawn.
const SETTLE: Duration = Duration::from_millis(500);
/// A menu a step opens is on screen by then.
const MENU: Duration = Duration::from_millis(700);
/// How often, and how many times, a launch looks for a place to start.
const LAUNCH: Duration = Duration::from_millis(1500);
const LAUNCH_TRIES: usize = 40;

#[derive(Default)]
pub(crate) struct Tour {
    run: Option<Run>,
    /// A look at whether to start is due.
    looking: bool,
    /// Counts the steps shown, so a late timer knows its step has gone.
    shown: usize,
    /// The tour opened the agent's box in the terminal, and closes it.
    ask_box: bool,
    hovers: RefCell<HashMap<String, MouseStateHandle>>,
}

struct Run {
    place: Place,
    steps: Vec<&'static Step>,
    index: usize,
    /// The person took the first tour, before these steps were added.
    returning: bool,
}

impl Run {
    fn step(&self) -> &'static Step {
        self.steps[self.index]
    }
}

/// Never by itself in tests, nor for someone watching a shared session.
fn starts_by_itself() -> bool {
    !cfg!(any(test, target_family = "wasm"))
}

fn seen(settings: &UiSettings, step: &Step) -> bool {
    (step.first_tour && settings.app_tour_seen)
        || settings.tour_steps_seen.iter().any(|id| id == step.id)
}

fn remember(steps: &[&'static Step]) {
    let mut settings = UiSettings::load();
    for step in steps {
        if !seen(&settings, step) {
            settings.tour_steps_seen.push(step.id.to_string());
        }
    }
    settings.save();
}

impl WorkspaceView {
    /// The place in front, when it has a part of the tour.
    fn tour_place(&self) -> Option<Place> {
        if self.full_window_screen() || self.kanban_open {
            None
        } else if self.agent_account_picker.is_some() {
            Some(Place::LaunchCard)
        } else if self.project_start_visible {
            Some(Place::Creation)
        } else {
            Some(Place::Workspace)
        }
    }

    /// Something is open over the window, or the person is in the middle of
    /// writing a prompt.
    fn tour_would_interrupt(&self, app: &AppContext) -> bool {
        self.prompt_menu.is_some()
            || self
                .left_panel_view
                .read(app, |panel, _| panel.chats_state.menu.is_some())
            || self.org_menu_open
            || self.help_menu_open
            || self.usage_menu_open
            || self.share_open
            || self.new_tab_picker_open
            || self.login_prompt_open
            || self.create_project_open
            || self.worktree_prompt_open
            || self.logout_confirm_open
            || self.stop_confirm_open
            || self.idle_warning_open
            || self.attention_bell_open
            || self.language_services_open
            || self.agent_rail_expanded
            || self.search_palette.is_some()
            || self.agent_sleep_prompt.is_some()
            || self.pending_close_workspace_tab.is_some()
            || self.pending_close_document.is_some()
            || self.project_start_busy
            || (self.project_start_visible && !self.prompt_text.trim().is_empty())
    }

    fn tour_target(&self, app: &AppContext, anchor: &str) -> Option<RectF> {
        app.element_position_by_id_at_last_frame(self.window_id, anchor)
            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
    }

    fn tour_can_show(&self, app: &AppContext, step: &Step) -> bool {
        match step.opens {
            Some(Menu::Agent) => {
                super::can_chat(self.prompt_agent)
                    && self.tour_target(app, "prompt_agent_chip").is_some()
            }
            // The button that opens it is there; whether the agent can be
            // asked shows when it opens.
            Some(Menu::AskBox) => self.tour_target(app, crate::terminal::view::terminal_tour::ASK_BUTTON).is_some(),
            Some(Menu::ChatProjects) => self.tour_target(app, steps::CHATS_HEADER).is_some(),
            // Its position is remembered after it closes.
            None if step.id == "sidebar" && !self.right_panel_visible => false,
            None => self.tour_target(app, step.anchor).is_some(),
        }
    }

    /// Replay from Settings: every step again.
    pub(crate) fn tour_start(&mut self, ctx: &mut ViewContext<Self>) {
        let mut settings = UiSettings::load();
        settings.app_tour_seen = false;
        settings.tour_steps_seen.clear();
        settings.save();
        self.close_settings(ctx);
        self.tour_look_soon(ctx);
        ctx.notify();
    }

    /// At launch the window may still be loading, or asking for a sign-in.
    pub(crate) fn tour_watch_launch(&mut self, ctx: &mut ViewContext<Self>) {
        if starts_by_itself() {
            self.tour_watch(LAUNCH_TRIES, ctx);
        }
    }

    fn tour_watch(&mut self, tries: usize, ctx: &mut ViewContext<Self>) {
        ctx.spawn(Timer::after(LAUNCH), move |view, _, ctx| {
            if view.tour.shown == 0 && !view.tour_look(ctx) && tries > 1 {
                view.tour_watch(tries - 1, ctx);
            }
        });
    }

    /// After every action: another place may be in front.
    pub(crate) fn tour_follow(&mut self, ctx: &mut ViewContext<Self>) {
        let place = self.tour_place();
        if let Some(run) = &self.tour.run {
            if place != Some(run.place) {
                self.tour.run = None;
                self.tour_ask_box(false, ctx);
                self.tour_chat_projects(false, ctx);
                ctx.notify();
            }
            return;
        }
        let settings = UiSettings::global();
        let more = steps::STEPS
            .iter()
            .any(|step| Some(step.place) == place && !seen(&settings, step));
        if starts_by_itself() && more {
            self.tour_look_soon(ctx);
        }
    }

    fn tour_look_soon(&mut self, ctx: &mut ViewContext<Self>) {
        if std::mem::replace(&mut self.tour.looking, true) {
            return;
        }
        ctx.spawn(Timer::after(SETTLE), |view, _, ctx| {
            view.tour.looking = false;
            view.tour_look(ctx);
        });
    }

    /// Starts the part of the place in front, in the window in use.
    fn tour_look(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        ctx.windows().active_window() == Some(self.window_id) && self.tour_begin(ctx)
    }

    fn tour_begin(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        if self.tour.run.is_some() || self.tour_would_interrupt(ctx) {
            return false;
        }
        let Some(place) = self.tour_place() else {
            return false;
        };
        let settings = UiSettings::global();
        let steps = steps::to_show(
            place,
            |step| seen(&settings, step),
            |step| self.tour_can_show(ctx, step),
        );
        if steps.is_empty() {
            return false;
        }
        self.tour.run = Some(Run {
            place,
            steps,
            index: 0,
            returning: settings.app_tour_seen,
        });
        self.tour_show(ctx);
        true
    }

    /// The step in turn: opens or closes the menu it needs.
    fn tour_show(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(step) = self.tour.run.as_ref().map(Run::step) else {
            return;
        };
        self.tour.shown += 1;
        self.tour_close_menus(ctx);
        if let Some(menu) = step.opens {
            match menu {
                Menu::Agent => self.handle_action(
                    &WorkspaceAction::OpenPromptMenu {
                        menu: PromptMenu::Agent,
                    },
                    ctx,
                ),
                Menu::ChatProjects => self.tour_chat_projects(true, ctx),
                Menu::AskBox => self.tour_ask_box(true, ctx),
            }
            let shown = self.tour.shown;
            // Drawn once the menu has a position.
            ctx.spawn(Timer::after(Duration::from_millis(60)), |_, _, ctx| {
                ctx.notify()
            });
            ctx.spawn(Timer::after(MENU), move |view, _, ctx| {
                let here = view.tour.run.is_some() && view.tour.shown == shown;
                if here && view.tour_target(ctx, step.anchor).is_none() {
                    view.tour_step_on(ctx);
                } else {
                    ctx.notify();
                }
            });
        }
        ctx.notify();
    }

    fn tour_close_menus(&mut self, ctx: &mut ViewContext<Self>) {
        if self.prompt_menu.is_some() {
            self.handle_action(&WorkspaceAction::ClosePromptMenus, ctx);
        }
        self.tour_ask_box(false, ctx);
        self.tour_chat_projects(false, ctx);
    }

    /// The agent's box in the terminal in front.
    fn tour_ask_box(&mut self, open: bool, ctx: &mut ViewContext<Self>) {
        if self.tour.ask_box == open {
            return;
        }
        let terminal = self
            .tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .and_then(|tab| match &tab.pane {
                WorkspacePane::Terminal(terminal) => Some(terminal.clone()),
                _ => None,
            });
        self.tour.ask_box = terminal.is_some_and(|terminal| {
            ctx.update_view(&terminal, |terminal, ctx| {
                if open {
                    return terminal.tour_opens_ask(ctx);
                }
                terminal.tour_closes_ask(ctx);
                false
            })
        });
    }

    fn tour_chat_projects(&self, open: bool, ctx: &mut ViewContext<Self>) {
        let menu = self
            .left_panel_view
            .read(ctx, |panel, _| panel.chats_state.menu);
        let action = match (open, menu) {
            (true, menu) if menu != Some(OpenMenu::Projects) => {
                SectionAction::ToggleMenu(OpenMenu::Projects)
            }
            (false, Some(_)) => SectionAction::CloseMenu,
            _ => return,
        };
        ctx.update_view(&self.left_panel_view, |panel, ctx| {
            panel.handle_action(&LeftPanelAction::Chats(action), ctx);
        });
    }

    pub(crate) fn tour_next(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(run) = &self.tour.run {
            remember(&[run.step()]);
            self.tour_step_on(ctx);
        }
    }

    fn tour_step_on(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(run) = &mut self.tour.run else {
            return;
        };
        if run.index + 1 < run.steps.len() {
            run.index += 1;
            self.tour_show(ctx);
        } else {
            self.tour_end(ctx);
        }
    }

    pub(crate) fn tour_back(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(run) = &mut self.tour.run {
            run.index = run.index.saturating_sub(1);
            self.tour_show(ctx);
        }
    }

    /// Skips the rest of this place's part.
    pub(crate) fn tour_dismiss(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(run) = &self.tour.run {
            remember(&run.steps);
            self.tour_end(ctx);
        }
    }

    fn tour_end(&mut self, ctx: &mut ViewContext<Self>) {
        self.tour.run = None;
        self.tour_close_menus(ctx);
        ctx.notify();
    }

    pub(crate) fn render_tour_overlay(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        root: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let Some(run) = &self.tour.run else {
            return root;
        };
        let step = run.step();
        let (Some(target), Some(window)) = (
            self.tour_target(app, step.anchor),
            app.windows().platform_window(self.window_id),
        ) else {
            return root;
        };
        Shown {
            theme,
            ui,
            view_id: self.workspace_view_id,
            hovers: &self.tour.hovers,
            step,
            index: run.index,
            total: run.steps.len(),
            is_new: run.returning && !step.first_tour,
            target,
            window: window.size(),
        }
        .over(root)
    }
}
