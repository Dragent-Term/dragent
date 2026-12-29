//! The team this chat leads, over the message box: one line that says how far
//! it is and opens its board, and what a worker asks that only the person can
//! allow. The workers themselves have lines in the conversation.

use std::time::Duration;

use web_time::Instant;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement,
    Shrinkable,
};
use warpui::platform::Cursor;
use warpui::ViewContext;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::acts::Act;
use super::pinned::words;
use super::view::{ChatTabEvent, ChatTabView};
use super::welcome::{button, mouse, Look};
use crate::chat::layout::first_line;
use crate::chat::workers::{entries, Ask, Crew, Standing, Worker};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

/// How long an answer has to reach the worker. Asking still after that, it is
/// something new.
const ANSWER_TAKES: Duration = Duration::from_secs(12);

/// More questions than this are not listed at once: the box must stay in sight.
const MOST: usize = 3;

/// The teams a chat leads, newest first, and the answers just given.
#[derive(Default)]
pub struct Lead {
    crews: Vec<Crew>,
    /// Workers answered (team, task), until the news of it is here.
    answered: Vec<(String, String, Instant)>,
    /// Its own questions answered (team, message).
    told: Vec<(String, u64)>,
}

impl Lead {
    /// Someone is at work, so times move on.
    pub fn at_work(&self) -> bool {
        self.crews.iter().flat_map(|crew| &crew.workers).any(|worker| worker.ended_ms.is_none())
    }

    fn asking(&self) -> impl Iterator<Item = &Worker> {
        let workers = self.crews.iter().filter(|crew| crew.running).flat_map(|crew| &crew.workers);
        workers.filter(|worker| {
            let is = |(team, task, _): &(String, String, Instant)| *team == worker.team && *task == worker.task;
            worker.standing == Standing::NeedsYou && !self.answered.iter().any(is)
        })
    }

    /// The question of the lead that waits for the person.
    fn open_ask(&self) -> Option<(&str, &Ask)> {
        let asks = self.crews.iter().flat_map(|crew| crew.asks.iter().map(move |ask| (crew.team.as_str(), ask)));
        let told = |team: &str, ask: &Ask| self.told.iter().any(|(of, id)| of == team && *id == ask.id);
        asks.filter(|(team, ask)| ask.open && !told(team, ask)).last()
    }

    pub(super) fn render(&self, look: &Look<'_>) -> Option<Box<dyn Element>> {
        let crew = self.crews.iter().find(|crew| crew.running)?;
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(team_line(look, crew));
        if let Some((team, ask)) = self.open_ask() {
            body = body.with_child(lead_asks(look, team, ask));
        }
        for worker in self.asking().take(MOST) {
            body = body.with_child(question(look, worker));
        }
        let theme = look.theme;
        Some(
            Container::new(body.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
                .with_horizontal_padding(6.0)
                .with_vertical_padding(4.0)
                .finish(),
        )
    }
}

fn row() -> Flex {
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
}

/// "2 of 7 done · 3 at work".
pub(crate) fn far(crew: &Crew) -> String {
    if crew.total == 0 {
        return translate("workspace.panel_coordination.state-planning", "planning");
    }
    let (done, total) = (crew.done.to_string(), crew.total.to_string());
    let mut far = translate_fmt("chat.crew.done", "{done} of {total} done", &[("done", &done), ("total", &total)]);
    let busy = crew.workers.iter().filter(|worker| worker.ended_ms.is_none()).count();
    if busy > 0 {
        let busy = busy.to_string();
        far = format!("{far} · {}", translate_fmt("chat.crew.at-work", "{count} at work", &[("count", &busy)]));
    }
    far
}

fn team_line(look: &Look<'_>, crew: &Crew) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    let act = Act::OpenTeam(crew.team.clone());
    let far = words(look, far(crew), type_scale::small(), theme.sub_text());
    let mut head = row()
        .with_child(render_icon(AppIcon::Layers, theme.sub_text(), 13.0))
        .with_child(words(look, translate("chat.crew.team", "Team"), type_scale::body(), theme.main_text()))
        .with_child(Expanded::new(1.0, far).finish());
    // A question has a line of its own.
    if crew.messages > 0 && !crew.asks.iter().any(|ask| ask.open) {
        let count = crew.messages.to_string();
        let left = translate_fmt("teams.list.waiting", "{count} for you", &[("count", &count)]);
        head = head.with_child(words(look, left, type_scale::small(), theme.ui_yellow()));
    }
    let board = translate("chat.crew.board", "Board");
    Hoverable::new(mouse(look, "crew"), move |state| {
        let hot = state.is_hovered();
        let color = if hot { theme.main_text() } else { theme.sub_text() };
        let label = warpui::elements::Text::new(board, ui, type_scale::small()).with_color(color).finish();
        let body = head.with_child(label).with_child(render_icon(AppIcon::ChevronRight, color, 12.0)).finish();
        let line = Container::new(body)
            .with_horizontal_padding(6.0)
            .with_vertical_padding(4.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
        match hot {
            true => line.with_background_color(theme.surface_2()).finish(),
            false => line.finish(),
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| tell.act(act.clone()))
    .finish()
}

/// Answers longer than this together go under the question.
const BESIDE: usize = 40;

/// What the lead waits for the person to say. The whole of it is in the
/// conversation; this is the question, with its answers.
fn lead_asks(look: &Look<'_>, team: &str, ask: &Ask) -> Box<dyn Element> {
    let theme = look.theme;
    let question = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(super::agent_icon(look.agent, &theme, 14.0))
        .with_child(Expanded::new(1.0, words(look, ask.question(), type_scale::body(), theme.ui_yellow())).finish());
    // The likeliest answer stands last, where the hand goes.
    let answers = ask.choices.iter().enumerate().rev().map(|(at, choice)| {
        let act = Act::AnswerLead(team.to_string(), ask.id, choice.clone());
        button(look, &format!("ask:{team}:{}:{at}", ask.id), first_line(choice, 60), at == 0, act)
    });
    let long = ask.choices.iter().map(|choice| choice.chars().count()).sum::<usize>() > BESIDE;
    let body = if long {
        let answers = warpui::elements::Wrap::row().with_spacing(8.0).with_run_spacing(6.0).with_children(answers);
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(question.finish())
            .with_child(answers.finish())
            .finish()
    } else {
        question.with_children(answers).finish()
    };
    Container::new(body).with_horizontal_padding(6.0).with_vertical_padding(5.0).finish()
}

/// What a worker waits to be allowed, with the two answers. The words open
/// its own conversation.
fn question(look: &Look<'_>, worker: &Worker) -> Box<dyn Element> {
    let theme = look.theme;
    let key = format!("{}:{}", worker.team, worker.task);
    let wants = match &worker.asks {
        Some(asks) => first_line(asks, 200),
        None => translate("chat.crew.asks", "asks for your permission"),
    };
    let said = row()
        .with_child(super::agent_icon(&worker.agent, &theme, 14.0))
        .with_child(
            Shrinkable::new(2.0, words(look, worker.title.clone(), type_scale::body(), theme.main_text())).finish(),
        )
        .with_child(Shrinkable::new(3.0, words(look, wants, type_scale::small(), theme.ui_yellow())).finish())
        .finish();
    let (tell, open) = (look.tell.clone(), Act::Row(worker.open()));
    let said = Hoverable::new(mouse(look, &format!("asks:{key}")), move |_| said)
        .with_cursor(Cursor::PointingHand)
        .on_click(move |_, _, _| tell.act(open.clone()))
        .finish();
    let answer = |allow: bool| {
        let words = match allow {
            true => translate("teams.approval.allow", "Allow"),
            false => translate("teams.approval.deny", "Deny"),
        };
        let act = Act::AnswerWorker(worker.team.clone(), worker.task.clone(), allow);
        button(look, &format!("answer:{key}:{allow}"), words, allow, act)
    };
    let body = row()
        .with_child(Expanded::new(1.0, said).finish())
        .with_child(answer(false))
        .with_child(answer(true))
        .finish();
    Container::new(body).with_horizontal_padding(6.0).with_vertical_padding(5.0).finish()
}

impl ChatTabView {
    /// The teams this chat leads now, newest first.
    pub fn show_crews(&mut self, crews: Vec<Crew>, ctx: &mut ViewContext<Self>) {
        let lead = &mut self.crew;
        let answered = lead.answered.len();
        // Heard of once it no longer asks: the next question is another one.
        lead.answered.retain(|(team, task, at)| {
            let same = |worker: &&Worker| worker.team == *team && worker.task == *task;
            let held = crews.iter().flat_map(|crew| &crew.workers).find(same);
            at.elapsed() < ANSWER_TAKES && held.is_some_and(|worker| worker.standing == Standing::NeedsYou)
        });
        if lead.crews == crews {
            if lead.answered.len() != answered {
                ctx.notify();
            }
            return;
        }
        lead.crews = crews;
        self.chat.lead(entries(&self.crew.crews));
        self.settle(ctx);
    }

    /// What the person wrote goes to the lead as the answer it waits for;
    /// `false` when it waits for none.
    pub(crate) fn answer_open_ask(&mut self, text: &str, ctx: &mut ViewContext<Self>) -> bool {
        let Some((team, asked)) = self.crew.open_ask().map(|(team, ask)| (team.to_string(), ask.id)) else {
            return false;
        };
        self.answer_lead(team, asked, text.to_string(), ctx);
        true
    }

    pub(super) fn answer_lead(&mut self, team: String, asked: u64, text: String, ctx: &mut ViewContext<Self>) {
        self.crew.told.push((team.clone(), asked));
        let (to, words) = (team.clone(), text.clone());
        ctx.spawn(async move { crate::teams::answer_lead(&to, asked, &words) }, move |view, said, ctx| {
            if let Err(why) = said {
                view.crew.told.retain(|told| *told != (team.clone(), asked));
                view.went_back(&text, Vec::new(), ctx);
                view.notice = Some(why);
            }
            ctx.notify();
        });
        ctx.notify();
    }

    pub(crate) fn answer_worker(&mut self, team: String, task: String, allow: bool, ctx: &mut ViewContext<Self>) {
        self.crew.answered.push((team.clone(), task.clone(), Instant::now()));
        let mut all = self.crew.crews.iter().flat_map(|crew| &crew.workers);
        let worker = all.find(|worker| worker.team == team && worker.task == task);
        let worker = worker.map(|worker| (worker.session.clone(), worker.folder.clone()));
        ctx.spawn(
            async move { crate::teams::answer_worker(&team, &task, allow) },
            move |view, answered, ctx| {
                // Not a yes or no question: the person sees it for themselves.
                if let (Err(why), Some((session, folder))) = (answered, worker) {
                    log::info!("[team] couldn't answer a worker from its lead's chat: {why}");
                    view.crew.answered.clear();
                    ctx.emit(ChatTabEvent::OpenWorker(session, folder));
                }
                ctx.notify();
            },
        );
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::workers::sample;

    #[test]
    fn a_team_says_how_far_it_is_and_who_asks() {
        let crew = Crew {
            team: "team-1".into(),
            running: true,
            done: 1,
            total: 4,
            messages: 0,
            workers: vec![
                sample("t1", Standing::Done, 1, Some(2)),
                sample("t2", Standing::Working, 1, None),
                sample("t3", Standing::NeedsYou, 1, None),
            ],
            asks: Vec::new(),
            over: None,
        };
        assert_eq!(far(&crew), "1 of 4 done · 2 at work");
        let mut lead = Lead { crews: vec![crew], ..Default::default() };
        let asking = |lead: &Lead| lead.asking().map(|worker| worker.task.clone()).collect::<Vec<_>>();
        assert!(lead.at_work());
        assert_eq!(asking(&lead), ["t3"]);
        lead.answered.push(("team-1".into(), "t3".into(), Instant::now()));
        assert!(asking(&lead).is_empty());
    }
}
