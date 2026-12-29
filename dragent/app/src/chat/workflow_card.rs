//! A workflow in the conversation that started it: its stages, and the agents
//! at work in each.

use dragent_host::chat::{Job, JobState, Member, Phase};
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::text_layout::ClipConfig;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::layout::{duration_words, first_line, running_time};
use super::subagent_view::tokens_words;
use super::view::{clickable, ink, line_text, ChatView, Extras};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

/// Agents of one stage listed before the rest are only counted.
const MOST: usize = 12;

/// How many of its agents are done with their work, of how many.
fn progress(phases: &[Phase]) -> (usize, usize) {
    let agents = || phases.iter().flat_map(|phase| &phase.agents);
    let over = agents().filter(|agent| matches!(agent.state, Some(state) if state != JobState::Running));
    (over.count(), agents().count())
}

/// Which agents of a stage to list: those at work and those that failed come
/// before the ones that are done or haven't begun.
fn listed(agents: &[Member]) -> Vec<&Member> {
    if agents.len() <= MOST {
        return agents.iter().collect();
    }
    let rank = |agent: &Member| match agent.state {
        Some(JobState::Running) => 0,
        Some(JobState::Failed | JobState::Stopped) => 1,
        Some(JobState::Done) => 2,
        None => 3,
    };
    let mut all: Vec<&Member> = agents.iter().collect();
    all.sort_by_key(|agent| rank(agent));
    all.truncate(MOST);
    all
}

fn mark(state: Option<JobState>, theme: &Theme, size: f32) -> Box<dyn Element> {
    let (icon, color) = match state {
        None => (AppIcon::Clock, ink(theme, 0.35)),
        Some(JobState::Running) => (AppIcon::Agent, theme.accent),
        Some(JobState::Done) => (AppIcon::CircleCheck, theme.ui_green()),
        Some(JobState::Failed) => (AppIcon::CircleX, theme.ui_red()),
        Some(JobState::Stopped) => (AppIcon::CircleX, ink(theme, 0.45)),
    };
    render_icon(icon, color, size)
}

fn row() -> Flex {
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
}

fn agent(member: &Member, job: &Job, view: &ChatView<'_>) -> Box<dyn Element> {
    let theme = &view.theme;
    // One that never got to say it is over ended with the workflow.
    let state = match member.state {
        Some(JobState::Running) if !job.running() => Some(JobState::Stopped),
        state => state,
    };
    let ink_of_name = if state.is_none() { ink(theme, 0.5) } else { theme.main_text() };
    let mut line = row()
        .with_child(mark(state, theme, 12.0))
        .with_child(Shrinkable::new(2.0, line_text(first_line(&member.name, 120), view.ui, 12.5, ink_of_name)).finish());
    if let Some(said) = &member.said {
        let said = line_text(first_line(said, 160), view.ui, 12.0, ink(theme, 0.5));
        line = line.with_child(Expanded::new(3.0, said).finish());
    } else {
        line = line.with_child(Expanded::new(3.0, Empty::new().finish()).finish());
    }
    let mut about: Vec<String> = member.model.iter().cloned().collect();
    if member.tokens > 0 {
        about.push(tokens_words(member.tokens));
    }
    if !about.is_empty() {
        line = line.with_child(line_text(about.join(" · "), view.ui, 11.5, ink(theme, 0.4)));
    }
    line.finish()
}

fn stage(phase: &Phase, job: &Job, view: &ChatView<'_>) -> Box<dyn Element> {
    let theme = &view.theme;
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0);
    if !phase.title.is_empty() {
        body = body.with_child(line_text(first_line(&phase.title, 120), view.ui, 12.0, ink(theme, 0.55)));
    }
    let shown = listed(&phase.agents);
    let more = phase.agents.len() - shown.len();
    for member in shown {
        body = body.with_child(agent(member, job, view));
    }
    if more > 0 {
        let more = translate_fmt("chat.workflow.more", "{count} more", &[("count", &more.to_string())]);
        body = body.with_child(line_text(more, view.ui, 12.0, ink(theme, 0.4)));
    }
    body.finish()
}

fn about(job: &Job, now_ms: i64) -> String {
    let mut parts: Vec<String> = job.role.iter().filter(|name| **name != job.title).cloned().collect();
    let (over, all) = progress(&job.phases);
    if all > 0 {
        let count = [("done", &*over.to_string()), ("total", &*all.to_string())];
        parts.push(translate_fmt("chat.workflow.agents", "{done} of {total} agents", &count));
    }
    if job.tokens > 0 {
        parts.push(tokens_words(job.tokens));
    }
    parts.push(match job.ended_ms {
        Some(end) => duration_words((end - job.started_ms).max(0)),
        None => running_time(job.started_ms, now_ms),
    });
    match job.state {
        JobState::Failed => parts.push(translate("chat.agents.failed", "Failed")),
        JobState::Stopped => parts.push(translate("chat.agents.stopped", "Stopped")),
        JobState::Running | JobState::Done => {}
    }
    parts.join(" · ")
}

/// Open while it runs, folded once it is over; a click flips that.
pub(super) fn card(job: &Job, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let key = format!("workflow:{}:{}", job.id, job.running());
    let open = job.running() != view.open.contains(&key);
    let title = match first_line(&job.title, 120) {
        title if title.is_empty() => translate("chat.workflow.title", "Workflow"),
        title => title,
    };
    let title = Text::new(title, view.ui, text_size(13.5))
        .with_color(theme.main_text())
        .with_style(Properties::default().weight(Weight::Medium))
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
    let words = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0)
        .with_child(title)
        .with_child(line_text(about(job, view.now_ms), view.ui, 12.0, ink(&theme, 0.5)));
    let chevron = if open { AppIcon::ChevronDown } else { AppIcon::ChevronRight };
    let head = row()
        .with_child(mark(Some(job.state), &theme, 15.0))
        .with_child(Expanded::new(1.0, words.finish()).finish())
        .with_child(render_icon(chevron, ink(&theme, 0.45), 13.0))
        .finish();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(clickable(&key, head, ChatAction::Toggle(key.clone()), view, &extras.emit));
    if open && !job.phases.is_empty() {
        let line = ConstrainedBox::new(Empty::new().finish()).with_height(1.0).finish();
        body = body.with_child(Container::new(line).with_background_color(theme.outline()).finish());
        for phase in &job.phases {
            body = body.with_child(stage(phase, job, view));
        }
    }
    Container::new(body.finish())
        .with_horizontal_padding(12.0)
        .with_vertical_padding(9.0)
        .with_background_color(ink(&theme, 0.02))
        .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: usize, state: Option<JobState>) -> Member {
        Member { name: name.to_string(), state, model: None, tokens: 0, said: None }
    }

    #[test]
    fn what_works_now_is_listed_before_what_waits() {
        let waiting = (0..40).map(|at| member(at, None));
        let mut agents: Vec<Member> = waiting.collect();
        agents[30].state = Some(JobState::Running);
        agents[35].state = Some(JobState::Failed);
        let shown = listed(&agents);
        assert_eq!(shown.len(), MOST);
        assert_eq!((shown[0].name.as_str(), shown[1].name.as_str(), shown[2].name.as_str()), ("30", "35", "0"));
        let phases = [Phase { title: String::new(), agents }];
        assert_eq!(progress(&phases), (1, 40));
    }
}
