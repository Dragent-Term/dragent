use super::*;

pub(super) fn party_label(party: &Party) -> String {
    match party {
        Party::Lead => crate::i18n::translate("teams.party.lead", "The lead"),
        Party::User => crate::i18n::translate("teams.party.you", &crate::i18n::translate("workspace.view_render.actor-you", "You")).into(),
        Party::Task(id) => crate::i18n::translate_fmt("teams.party.worker", "Worker {id}", &[("id", &format!("{id}"))]),
        Party::Dragent => "Dragent".into(),
    }
}

/// One stop on the timeline: its mark, what happened, and (for a message
/// or a result) its words in a card.
pub(super) struct Stop {
    pub(super) icon: AppIcon,
    pub(super) color: ColorU,
    pub(super) who: String,
    pub(super) what: String,
    pub(super) at_ms: i64,
    pub(super) card: Option<String>,
}

pub(super) fn stop_for(theme: &Theme, team: &Team, event: &TeamEvent) -> Option<Stop> {
    let task = |id: &str| team.task(id);
    let named = |id: &str| {
        task(id)
            .map(|task| format!("{id} {}", task.title))
            .unwrap_or_else(|| id.to_string())
    };
    let stop = |icon, color, who: String, what: String, card: Option<String>| {
        Some(Stop {
            icon,
            color,
            who,
            what,
            at_ms: event.at_ms,
            card,
        })
    };
    match &event.change {
        Change::Team {
            status: TeamStatus::Planning,
        } => stop(
            AppIcon::Layers,
            theme.accent,
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            crate::i18n::translate("teams.activity.started-planning", "started planning").into(),
            None,
        ),
        Change::Team {
            status: TeamStatus::Running,
        } => None,
        Change::Team {
            status: TeamStatus::Done,
        } => stop(
            AppIcon::CircleCheck,
            theme.ansi_blue(),
            crate::i18n::translate("teams.activity.every-task", "Every task").into(),
            crate::i18n::translate("teams.activity.is-finished", "is finished").into(),
            None,
        ),
        Change::Team {
            status: TeamStatus::Stopped,
        } => stop(
            AppIcon::CircleX,
            theme.disabled_text(),
            crate::i18n::translate("teams.activity.the-work", "The work").into(),
            crate::i18n::translate("teams.activity.was-stopped", "was stopped").into(),
            None,
        ),
        Change::TaskAdded { task: id } => stop(
            AppIcon::TaskList,
            theme.sub_text(),
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            crate::i18n::translate_fmt("teams.activity.planned", "planned {task}", &[("task", &named(id))]),
            None,
        ),
        Change::TaskEdited { task: id } => stop(
            AppIcon::Sliders,
            theme.sub_text(),
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            crate::i18n::translate_fmt("teams.activity.changed", "changed {task}", &[("task", &named(id))]),
            None,
        ),
        Change::Task { task: id, status } => {
            let current = task(id);
            let agent = current
                .and_then(|task| task.agent.as_deref())
                .map(agent_label)
                .unwrap_or_else(|| crate::i18n::translate("teams.activity.a-worker", "A worker").into());
            match status {
                TaskStatus::Starting | TaskStatus::Pending => None,
                TaskStatus::Running => stop(
                    AppIcon::Play,
                    theme.accent,
                    agent,
                    crate::i18n::translate_fmt("teams.activity.started", "started {task}", &[("task", &named(id))]),
                    None,
                ),
                TaskStatus::Done => stop(
                    AppIcon::CircleCheck,
                    theme.ui_green(),
                    agent,
                    crate::i18n::translate_fmt("teams.activity.finished", "finished {task}", &[("task", &named(id))]),
                    current
                        .and_then(|task| task.result.as_ref())
                        .map(|result| result.summary.clone()),
                ),
                TaskStatus::Blocked => stop(
                    AppIcon::TriangleAlert,
                    theme.ui_yellow(),
                    agent,
                    crate::i18n::translate_fmt("teams.activity.blocked-on", "is blocked on {task}", &[("task", &named(id))]),
                    current.and_then(|task| task.reason.clone()),
                ),
                TaskStatus::Failed => stop(
                    AppIcon::CircleX,
                    theme.ui_red(),
                    named(id),
                    crate::i18n::translate("teams.activity.failed", "failed"),
                    current.and_then(|task| task.reason.clone()),
                ),
                TaskStatus::NeedsDecision => stop(
                    AppIcon::MessageSquare,
                    theme.ui_yellow(),
                    named(id),
                    crate::i18n::translate("teams.activity.needs-decision", "needs a decision").into(),
                    current.and_then(|task| task.reason.clone()),
                ),
                TaskStatus::Cancelled => stop(
                    AppIcon::XClose,
                    theme.disabled_text(),
                    named(id),
                    crate::i18n::translate("teams.activity.was-cancelled", "was cancelled").into(),
                    None,
                ),
            }
        }
        // QA of the integrated work: the lead decides what goes back.
        Change::ChangesAsked {
            review,
            task: target,
        } if target.is_empty() => stop(
            AppIcon::RotateCcw,
            theme.ui_yellow(),
            crate::i18n::translate_fmt("teams.activity.qa-review", "QA {review}", &[("review", &format!("{review}"))]),
            crate::i18n::translate("teams.activity.found-problems-integrated", "found problems in the integrated work").into(),
            task(review)
                .and_then(|review| review.result.as_ref())
                .map(|result| result.summary.clone()),
        ),
        Change::ChangesAsked {
            review,
            task: target,
        } => stop(
            AppIcon::RotateCcw,
            theme.ui_yellow(),
            if task(review).is_some_and(|review| review.qa) {
                crate::i18n::translate_fmt("teams.activity.qa-review", "QA {review}", &[("review", &format!("{review}"))])
            } else {
                crate::i18n::translate_fmt("teams.activity.review", "Review {review}", &[("review", &format!("{review}"))])
            },
            crate::i18n::translate_fmt("teams.activity.sent-back", "sent {task} back for changes", &[("task", &named(target))]),
            None,
        ),
        // On the record: what the worker asked and what the lead pressed.
        Change::PromptAnswered {
            task: id,
            keys,
            prompt,
        } => stop(
            AppIcon::Key,
            theme.ui_yellow(),
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            crate::i18n::translate_fmt("teams.activity.answered-prompt", "answered {task}'s permission prompt ({keys})", &[("task", &named(id)), ("keys", &keys.join(" "))]),
            Some(
                prompt
                    .lines()
                    .map(str::trim_end)
                    .filter(|line| !line.trim().is_empty())
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        ),
        Change::AgentsAdded { agents } => stop(
            AppIcon::Plus,
            theme.accent,
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            crate::i18n::translate_fmt("teams.activity.added-to-team", "added {agents} to the team", &[("agents", &agents.join(", "))]),
            None,
        ),
        Change::Reassigned { task: id, from, to } => stop(
            AppIcon::RotateCcw,
            theme.accent,
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            match from {
                Some(from) => crate::i18n::translate_fmt("teams.activity.moved-from-to", "moved {task} from {from} to {to}", &[("task", &named(id)), ("from", from), ("to", to)]),
                None => crate::i18n::translate_fmt("teams.activity.moved-to", "moved {task} to {to}", &[("task", &named(id)), ("to", to)]),
            },
            None,
        ),
        Change::Reseated { party, reason, .. } => stop(
            AppIcon::RotateCcw,
            theme.accent,
            match party {
                Party::Lead => crate::i18n::translate("teams.party.lead", "The lead"),
                Party::Task(id) => crate::i18n::translate_fmt("teams.activity.task-worker", "{task}'s worker", &[("task", &named(id))]),
                other => other.label(),
            },
            match reason {
                ReseatReason::Contact | ReseatReason::Resume => {
                    crate::i18n::translate("teams.activity.resumed-session", "carries on in its resumed session").into()
                }
                ReseatReason::Taken => crate::i18n::translate("teams.activity.took-seat-back", "took its seat back in another session").into(),
            },
            None,
        ),
        Change::Integrated { task: id } => stop(
            AppIcon::GitBranch,
            theme.ansi_blue(),
            crate::i18n::translate("teams.activity.the-lead", "The lead"),
            crate::i18n::translate_fmt("teams.activity.brought-checkout", "brought {task} into your checkout", &[("task", &named(id))]),
            task(id)
                .and_then(|task| task.integrated.as_ref())
                .filter(|integration| !integration.files.is_empty())
                .map(|integration| crate::i18n::translate_fmt("teams.activity.uncommitted", "Uncommitted: {files}", &[("files", &integration.files.join(", "))])),
        ),
        Change::QaNeeded => stop(
            AppIcon::Monitor,
            theme.ui_yellow(),
            "Dragent".into(),
            crate::i18n::translate("teams.activity.qa-needed", "asked for a QA pass: the work isn't done until the whole feature is tested").into(),
            None,
        ),
        Change::Message { id, .. } => {
            let message = team.messages.iter().find(|message| message.id == *id)?;
            let to = match &message.to {
                Party::User => crate::i18n::translate("teams.activity.to-you", "you").to_string(),
                other => party_label(other).to_lowercase(),
            };
            let kind = match message.kind {
                MessageKind::Note => crate::i18n::translate("teams.activity.wrote-to", "wrote to"),
                MessageKind::Question => crate::i18n::translate("teams.activity.asked", "asked"),
                MessageKind::Answer => crate::i18n::translate("teams.activity.answered", "answered"),
                MessageKind::Handoff => crate::i18n::translate("teams.activity.handed-off", "handed off to"),
                MessageKind::Finding => crate::i18n::translate("teams.activity.told", "told"),
                MessageKind::NeedsUser => crate::i18n::translate("teams.activity.needs", "needs"),
            };
            stop(
                AppIcon::MessageSquare,
                if message.to == Party::User {
                    theme.accent
                } else {
                    theme.sub_text()
                },
                party_label(&message.from),
                crate::i18n::translate_fmt("teams.activity.message-kind-to", "{kind} {to}", &[("kind", &format!("{kind}")), ("to", &format!("{to}"))]),
                Some(message.body.clone()),
            )
        }
    }
}

pub(super) fn activity(view: &TeamsView, theme: &Theme, team: &Team) -> Box<dyn Element> {
    let ui = view.ui_font;
    let stops: Vec<Stop> = team
        .events
        .iter()
        .filter_map(|event| stop_for(theme, team, event))
        .collect();
    let start = stops.len().saturating_sub(120);
    let stops = &stops[start..];
    if stops.is_empty() {
        return label(ui, &crate::i18n::translate("teams.activity.empty", "Nothing has happened yet."), 12.5, theme.sub_text());
    }
    // The rail is the left border of the list; each stop's mark sits on it.
    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(16.0);
    for stop in stops {
        let node = Container::new(render_icon(stop.icon, stop.color, 12.0))
            .with_background_color(theme.surface_2())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(11.0)))
            .with_padding_left(4.0)
            .with_padding_right(4.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_margin_left(-11.5)
            .finish();
        let mut content = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(medium(ui, &stop.who, 12.0, theme.main_text()))
                        .with_child(
                            Expanded::new(1.0, one_line(ui, &stop.what, 12.0, theme.sub_text()))
                                .finish(),
                        )
                        .with_child(label(ui, &ago(stop.at_ms), 11.0, theme.disabled_text()))
                        .finish(),
                )
                .with_padding_top(3.0)
                .finish(),
            );
        if let Some(card) = stop
            .card
            .as_deref()
            .map(str::trim)
            .filter(|card| !card.is_empty())
        {
            content = content.with_child(
                Container::new(prose(view, theme, card, 12.5))
                    .with_background_color(theme.surface_1())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
                    .with_padding_left(12.0)
                    .with_padding_right(12.0)
                    .with_padding_top(9.0)
                    .with_padding_bottom(10.0)
                    .finish(),
            );
        }
        list = list.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(12.0)
                .with_child(node)
                .with_child(Expanded::new(1.0, content.finish()).finish())
                .finish(),
        );
    }
    let list = Container::new(list.finish())
        .with_border(Border::left(1.0).with_border_color(theme.outline()))
        .with_margin_left(11.5)
        .finish();
    ConstrainedBox::new(list).with_max_width(820.0).finish()
}
