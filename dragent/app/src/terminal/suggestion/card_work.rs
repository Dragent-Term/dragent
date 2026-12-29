//! What the card shows of an agent at work: what it wants to be allowed, its
//! steps, how it checked itself and what it left running.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement, Shrinkable, Text,
};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::card::Card;
use super::work::{Doing, Step, Want, Wanted, Went};
use super::Stage;
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::{BlockAct, SuggestAct};
use crate::terminal::view::agent_show::AgentShow;
use crate::theme::text_size;

/// What the agent is at, in a few words.
pub(super) fn doing(step: &Step) -> String {
    let what = [("what", step.about.as_str())];
    match step.doing {
        Doing::Read => translate_fmt("terminal.work.reading", "Reading {what}", &what),
        Doing::Change => translate_fmt("terminal.work.changing", "Changing {what}", &what),
        Doing::Run => translate_fmt("terminal.work.running", "Running {what}", &what),
        Doing::Search => translate_fmt("terminal.work.searching", "Searching for {what}", &what),
        Doing::Web => translate_fmt("terminal.work.opening", "Looking up {what}", &what),
        Doing::Other => step.about.clone(),
    }
}

impl Card<'_> {
    /// The line that says what the agent waits for.
    pub(super) fn wanted(&self, want: &Want, name: &str) -> String {
        let agent = [("agent", name)];
        match &want.what {
            Wanted::Run { .. } => translate_fmt("terminal.work.wants-run", "{agent} wants to run this", &agent),
            Wanted::Change(_) => translate_fmt("terminal.work.wants-change", "{agent} wants to make this change", &agent),
            Wanted::Other(what) if what.is_empty() => translate_fmt("agent.helper.asks", "{agent} asks before going on.", &agent),
            Wanted::Other(what) => {
                translate_fmt("agent.helper.wants-to", "{agent} asks: {what}", &[("agent", name), ("what", what)])
            }
            Wanted::Know(_) => match want.asked().map(|asked| asked.question.trim()).filter(|text| !text.is_empty()) {
                Some(question) => question.to_string(),
                None => translate_fmt("terminal.work.asks", "{agent} asks you to choose", &agent),
            },
        }
    }

    /// The wider ways to say yes, or the answers to pick from.
    pub(super) fn permits(&self) -> Option<Box<dyn Element>> {
        let want = self.card.want()?;
        if let Some(asked) = want.asked() {
            let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(4.0);
            for (at, option) in asked.options.iter().enumerate() {
                column = column.with_child(self.option(at, &option.label, &option.about, asked.many.then_some(option.on)));
            }
            return (!asked.options.is_empty()).then(|| column.finish());
        }
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0);
        if let Wanted::Run { always: Some(rule), .. } = &want.what {
            let label = translate_fmt("terminal.work.always", "Always allow {command}", &[("command", rule)]);
            row = row.with_child(self.quiet(&label, SuggestAct::Always));
        }
        if self.card.can(SuggestAct::AllowAll) {
            let label = translate("terminal.work.allow-all", "Allow everything this time");
            row = row.with_child(self.quiet(&label, SuggestAct::AllowAll));
        }
        Some(row.finish())
    }

    fn option(&self, at: usize, label: &str, about: &str, ticked: Option<bool>) -> Box<dyn Element> {
        let (theme, ui) = (self.ctx.theme, self.ui());
        let (label, about) = (label.to_string(), about.to_string());
        let action = self.action(SuggestAct::Pick(at));
        Hoverable::new(self.ctx.mouse_state(&format!("suggest-pick-{at}")), move |state| {
            let mut words = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(2.0)
                .with_child(Text::new(label, ui, text_size(13.0)).with_color(theme.main_text()).finish());
            if !about.is_empty() {
                words = words.with_child(Text::new(about, ui, text_size(12.5)).with_color(theme.sub_text()).finish());
            }
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, words.finish()).finish());
            if ticked == Some(true) {
                row = row.with_child(render_icon(AppIcon::Check, theme.accent_ink(), 14.0));
            }
            let edge = if ticked == Some(true) { theme.accent_ink() } else { theme.outline() };
            Container::new(row.finish())
                .with_background_color(if state.is_hovered() { theme.surface_3() } else { theme.content_background() })
                .with_border(Border::all(1.0).with_border_color(edge))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_horizontal_padding(12.0)
                .with_vertical_padding(8.0)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(action.clone()))
        .finish()
    }

    /// With `show`, a click on one opens what it did.
    pub(super) fn step_rows(&self, steps: &[Step], show: Option<&AgentShow>) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(5.0);
        for step in steps {
            let icon = match step.doing {
                Doing::Read => AppIcon::Eye,
                Doing::Change => AppIcon::Edit,
                Doing::Run => AppIcon::Terminal,
                Doing::Search => AppIcon::Search,
                Doing::Web => AppIcon::Globe,
                Doing::Other => AppIcon::Tool,
            };
            let ink = if step.went == Went::Now { theme.main_text() } else { theme.sub_text() };
            let words = match step.doing {
                Doing::Run => Text::new(step.about.clone(), self.ctx.mono, text_size(12.5)).with_color(ink),
                _ => self.text(step.about.clone(), 12.5, ink),
            };
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(icon, theme.sub_text(), 13.0))
                .with_child(Expanded::new(1.0, words.soft_wrap(false).finish()).finish());
            row = match step.went {
                Went::Now => row,
                Went::Well => row.with_child(render_icon(AppIcon::Check, theme.ui_green(), 12.0)),
                Went::Badly => row.with_child(render_icon(AppIcon::XClose, theme.ui_red(), 12.0)),
            };
            let Some(show) = show.filter(|_| self.card.work.at.is_some()) else {
                column = column.with_child(row.finish());
                continue;
            };
            let open = self.on_block(BlockAct::Step(step.id.clone()));
            let key = self.key(&format!("block-step-{}", step.id));
            let line = Hoverable::new(self.ctx.mouse_state(&key), move |state| {
                let ground = if state.is_hovered() { theme.surface_2() } else { theme.scrim(0) };
                Container::new(row.finish())
                    .with_background_color(ground)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .finish()
            });
            let line = line.with_cursor(Cursor::PointingHand);
            column = column.with_child(line.on_click(move |event, _, _| event.dispatch_typed_action(open.clone())).finish());
            column = column.with_children(self.details(step, show));
        }
        column.finish()
    }

    /// The command that showed whether its change works.
    pub(super) fn checked(&self) -> Option<Box<dyn Element>> {
        let card = self.card;
        if card.stage != Stage::Ready || card.work.undo == super::work::Undo::Done {
            return None;
        }
        let (command, well) = card.work.checked()?;
        let theme = self.ctx.theme;
        let (icon, ink, words) = match well {
            true => (AppIcon::CircleCheck, theme.ui_green(), translate("terminal.work.checked", "Checked, ran without errors:")),
            false => (AppIcon::CircleX, theme.ui_red(), translate("terminal.work.still-fails", "Checked, still fails:")),
        };
        let command = Text::new(command.to_string(), self.ctx.mono, text_size(12.5)).with_color(theme.sub_text()).soft_wrap(false);
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(7.0)
            .with_child(render_icon(icon, ink, 14.0))
            .with_child(self.text(words, 12.5, theme.main_text()).soft_wrap(false).finish())
            .with_child(Shrinkable::new(1.0, command.finish()).finish());
        Some(row.finish())
    }

    /// What goes on running after the agent is done, and a way to end it.
    pub(super) fn background(&self) -> Option<Box<dyn Element>> {
        let jobs = &self.card.work.jobs;
        if jobs.is_empty() || self.card.want().is_some() {
            return None;
        }
        let theme = self.ctx.theme;
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(2.0);
        for (at, job) in jobs.iter().enumerate() {
            let words = translate_fmt("terminal.suggest.still-runs", "Runs in the background: {what}", &[("what", &job.title)]);
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(AppIcon::Terminal, theme.sub_text(), 13.0))
                .with_child(Expanded::new(1.0, self.text(words, 12.5, theme.sub_text()).soft_wrap(false).finish()).finish())
                .with_child(self.quiet(&translate("terminal.suggest.stop", "Stop"), SuggestAct::StopJob(at)));
            column = column.with_child(row.finish());
        }
        Some(column.finish())
    }
}
