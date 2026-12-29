//! What stays in sight over the message box while the agent works: its task
//! list, and the work that goes on in the background. And the bar over a
//! subagent's conversation.

use std::collections::HashSet;

use dragent_host::chat::{Job, JobKind, TaskItem};
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui_core::color::ColorU;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::acts::Act;
use super::job_output;
use super::welcome::{mouse, Look};
use crate::chat::actions::ChatAction;
use crate::chat::layout::{first_line, running_time};
use crate::chat::subagent_view;
use crate::chat::subagents::Subagent;
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

const TASKS_KEY: &str = "pinned:tasks";
const JOBS_KEY: &str = "pinned:jobs";
/// More tasks than this are not listed at once: the box must stay in sight.
const MOST: usize = 9;
/// Background work beyond this folds into one line.
const JOBS: usize = 3;

pub(super) fn words(look: &Look<'_>, content: String, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(content, look.ui, size)
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish()
}

fn row() -> Flex {
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
}

fn column(spacing: f32) -> Flex {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(spacing)
}

fn clickable(look: &Look<'_>, key: &str, body: Box<dyn Element>, action: ChatAction) -> Box<dyn Element> {
    let tell = look.tell.clone();
    Hoverable::new(mouse(look, key), move |_| body)
        .with_cursor(Cursor::PointingHand)
        .on_click(move |_, _, _| tell.act(Act::Row(action.clone())))
        .finish()
}

pub(super) fn small(look: &Look<'_>, key: &str, icon: AppIcon, name: String, action: ChatAction) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, key), move |state| {
        let color = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
        let icon = Container::new(render_icon(icon, color, 13.0)).with_uniform_padding(4.0).finish();
        crate::workspace::ide_chrome::tooltip_above(icon, state.is_hovered(), name, &theme, ui)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| tell.act(Act::Row(action.clone())))
    .finish()
}

fn task(look: &Look<'_>, item: &TaskItem) -> Box<dyn Element> {
    let theme = look.theme;
    let (icon, color, ink) = match item.status.as_str() {
        "completed" => (AppIcon::CircleCheck, theme.disabled_text(), theme.sub_text()),
        "in_progress" => (AppIcon::ArrowRight, theme.accent, theme.main_text()),
        _ => (AppIcon::Square, theme.disabled_text(), theme.main_text()),
    };
    row()
        .with_child(render_icon(icon, color, 12.0))
        .with_child(Expanded::new(1.0, words(look, first_line(&item.text, 200), type_scale::body(), ink)).finish())
        .finish()
}

/// Which `MOST` of the tasks to list: around the first one not done.
fn window(items: &[TaskItem]) -> std::ops::Range<usize> {
    if items.len() <= MOST {
        return 0..items.len();
    }
    let current = items.iter().position(|item| item.status != "completed").unwrap_or(0);
    let from = current.saturating_sub(2).min(items.len() - MOST);
    from..from + MOST
}

fn tasks(look: &Look<'_>, items: &[TaskItem], open: bool) -> Box<dyn Element> {
    let theme = look.theme;
    let done = items.iter().filter(|item| item.status == "completed").count();
    let current = items
        .iter()
        .find(|item| item.status == "in_progress")
        .or_else(|| items.iter().find(|item| item.status != "completed"));
    let count = crate::i18n::translate_fmt(
        "chat.pinned.tasks",
        "{done} of {total}",
        &[("done", &done.to_string()), ("total", &items.len().to_string())],
    );
    let title = current.map_or_else(String::new, |item| first_line(&item.text, 200));
    let head = row()
        .with_child(render_icon(AppIcon::TaskList, theme.sub_text(), 13.0))
        .with_child(words(look, count, type_scale::small(), theme.sub_text()))
        .with_child(Expanded::new(1.0, words(look, title, type_scale::body(), theme.main_text())).finish())
        .with_child(render_icon(
            if open { AppIcon::ChevronDown } else { AppIcon::ChevronUp },
            theme.sub_text(),
            12.0,
        ))
        .finish();
    let mut body = column(5.0).with_child(clickable(look, TASKS_KEY, head, ChatAction::Toggle(TASKS_KEY.into())));
    if open {
        for item in &items[window(items)] {
            body = body.with_child(task(look, item));
        }
    }
    body.finish()
}

fn job(
    look: &Look<'_>,
    job: &Job,
    can_open: bool,
    output: Option<Box<dyn Element>>,
    now_ms: i64,
) -> Box<dyn Element> {
    let theme = look.theme;
    let icon = match job.kind {
        JobKind::Agent => AppIcon::Agent,
        JobKind::Command => AppIcon::Terminal,
        JobKind::Workflow => AppIcon::Agent,
        JobKind::Other => AppIcon::Activity,
    };
    let doing = job.doing.as_deref().map(|doing| first_line(doing, 160)).filter(|d| !d.is_empty());
    let mut line = row()
        .with_child(render_icon(icon, theme.sub_text(), 13.0))
        .with_child(Shrinkable::new(2.0, words(look, first_line(&job.title, 200), type_scale::body(), theme.main_text())).finish());
    if let Some(doing) = doing {
        line = line.with_child(Shrinkable::new(1.0, words(look, doing, type_scale::small(), theme.sub_text())).finish());
    }
    let time = running_time(job.started_ms, now_ms);
    line = line.with_child(words(look, time, type_scale::small(), theme.disabled_text()));
    if job_output::has(job) {
        let icon = if output.is_some() { AppIcon::ChevronDown } else { AppIcon::ChevronUp };
        line = line.with_child(render_icon(icon, theme.sub_text(), 12.0));
    }
    let line = line.finish();
    let line = match (&job.call, can_open) {
        _ if job_output::has(job) => {
            let open = ChatAction::Toggle(job_output::key(&job.id));
            clickable(look, &format!("job:{}", job.id), line, open)
        }
        (Some(call), true) => {
            clickable(look, &format!("job:{}", job.id), line, ChatAction::OpenAgent(call.clone()))
        }
        _ => line,
    };
    let stop = crate::i18n::translate("chat.pinned.stop", "Stop");
    let line = row()
        .with_child(Expanded::new(1.0, line).finish())
        .with_child(small(look, &format!("stop:{}", job.id), AppIcon::XClose, stop, ChatAction::StopJob(job.id.clone())))
        .finish();
    match output {
        Some(output) => column(4.0).with_child(line).with_child(output).finish(),
        None => line,
    }
}

fn jobs(
    look: &Look<'_>,
    running: &[&Job],
    can_open: &dyn Fn(&Job) -> bool,
    output: &dyn Fn(&Job) -> Box<dyn Element>,
    open: &HashSet<String>,
    now_ms: i64,
) -> Box<dyn Element> {
    let theme = look.theme;
    let mut body = column(3.0);
    if running.len() > JOBS {
        let open = open.contains(JOBS_KEY);
        let count = crate::i18n::translate_fmt(
            "chat.pinned.background",
            "{count} running in the background",
            &[("count", &running.len().to_string())],
        );
        let head = row()
            .with_child(render_icon(AppIcon::Activity, theme.sub_text(), 13.0))
            .with_child(Expanded::new(1.0, words(look, count, type_scale::body(), theme.main_text())).finish())
            .with_child(render_icon(
                if open { AppIcon::ChevronDown } else { AppIcon::ChevronUp },
                theme.sub_text(),
                12.0,
            ))
            .finish();
        body = body.with_child(clickable(look, JOBS_KEY, head, ChatAction::Toggle(JOBS_KEY.into())));
        if !open {
            return body.finish();
        }
    }
    for held in running.iter().take(MOST) {
        body = body.with_child({
            let opened = job_output::has(held) && open.contains(&job_output::key(&held.id));
            job(look, held, can_open(held), opened.then(|| output(held)), now_ms)
        });
    }
    body.finish()
}

/// The card over the message box; `None` when there is nothing to keep in
/// sight.
pub fn render(
    look: &Look<'_>,
    items: Option<&[TaskItem]>,
    running: &[&Job],
    can_open: &dyn Fn(&Job) -> bool,
    output: &dyn Fn(&Job) -> Box<dyn Element>,
    open: &HashSet<String>,
    now_ms: i64,
) -> Option<Box<dyn Element>> {
    let theme = look.theme;
    let mut parts = Vec::new();
    if let Some(items) = items {
        parts.push(tasks(look, items, open.contains(TASKS_KEY)));
    }
    if !running.is_empty() {
        parts.push(jobs(look, running, can_open, output, open, now_ms));
    }
    if parts.is_empty() {
        return None;
    }
    let mut body = column(0.0);
    for (index, part) in parts.into_iter().enumerate() {
        let mut cell = Container::new(part).with_horizontal_padding(12.0).with_vertical_padding(7.0);
        if index > 0 {
            cell = cell.with_border(Border::top(1.0).with_border_color(theme.outline()));
        }
        body = body.with_child(cell.finish());
    }
    Some(
        Container::new(body.finish())
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
            .finish(),
    )
}

/// Over a subagent's conversation: the way back, who it is, what it does.
pub fn agent_bar(look: &Look<'_>, agent: &Subagent, now_ms: i64) -> Box<dyn Element> {
    let theme = look.theme;
    let back = crate::i18n::translate("chat.agents.back", "Back to the conversation");
    let name = Text::new(subagent_view::title(agent), look.ui, type_scale::body())
        .with_color(theme.main_text())
        .with_style(Properties::default().weight(Weight::Medium))
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
    let mut about = subagent_view::about(agent, now_ms);
    if let Some(doing) = agent.doing() {
        about = format!("{about} · {}", first_line(doing, 160));
    }
    let who = column(1.0)
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::Center)
        .with_child(name)
        .with_child(words(look, about, type_scale::small(), theme.sub_text()))
        .finish();
    let mut bar = row()
        .with_child(small(look, "agent-back", AppIcon::ArrowLeft, back, ChatAction::CloseAgent))
        .with_child(super::agent_icon(agent.whose(look.agent), &theme, 15.0))
        .with_child(Expanded::new(1.0, who).finish());
    if let Some(job) = agent.job() {
        let stop = crate::i18n::translate("chat.pinned.stop", "Stop");
        bar = bar.with_child(small(look, "agent-stop", AppIcon::XClose, stop, ChatAction::StopJob(job.to_string())));
    }
    let bar = Container::new(bar.finish())
        .with_horizontal_padding(12.0)
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish();
    ConstrainedBox::new(bar).with_height(48.0).finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_task_list_shows_what_is_next() {
        let items = |done: usize, total: usize| -> Vec<TaskItem> {
            let status = |at| if at < done { "completed" } else { "pending" };
            (0..total).map(|at| TaskItem { text: at.to_string(), status: status(at).into() }).collect()
        };
        assert_eq!(window(&items(1, 4)), 0..4);
        assert_eq!(window(&items(0, 30)), 0..MOST);
        assert_eq!(window(&items(12, 30)), 10..10 + MOST);
        assert_eq!(window(&items(29, 30)), 30 - MOST..30);
    }
}
