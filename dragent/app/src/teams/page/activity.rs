use super::*;

pub(super) fn party_label(party: &Party) -> String {
    match party {
        Party::Lead => "The lead".into(),
        Party::User => "You".into(),
        Party::Task(id) => format!("Worker {id}"),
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
            "The lead".into(),
            "started planning".into(),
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
            "Every task".into(),
            "is finished".into(),
            None,
        ),
        Change::Team {
            status: TeamStatus::Stopped,
        } => stop(
            AppIcon::CircleX,
            theme.disabled_text(),
            "The work".into(),
            "was stopped".into(),
            None,
        ),
        Change::TaskAdded { task: id } => stop(
            AppIcon::TaskList,
            theme.sub_text(),
            "The lead".into(),
            format!("planned {}", named(id)),
            None,
        ),
        Change::TaskEdited { task: id } => stop(
            AppIcon::Sliders,
            theme.sub_text(),
            "The lead".into(),
            format!("changed {}", named(id)),
            None,
        ),
        Change::Task { task: id, status } => {
            let current = task(id);
            let agent = current
                .and_then(|task| task.agent.as_deref())
                .map(agent_label)
                .unwrap_or_else(|| "A worker".into());
            match status {
                TaskStatus::Starting | TaskStatus::Pending => None,
                TaskStatus::Running => stop(
                    AppIcon::Play,
                    theme.accent,
                    agent,
                    format!("started {}", named(id)),
                    None,
                ),
                TaskStatus::Done => stop(
                    AppIcon::CircleCheck,
                    theme.ui_green(),
                    agent,
                    format!("finished {}", named(id)),
                    current
                        .and_then(|task| task.result.as_ref())
                        .map(|result| result.summary.clone()),
                ),
                TaskStatus::Blocked => stop(
                    AppIcon::TriangleAlert,
                    theme.ui_yellow(),
                    agent,
                    format!("is blocked on {}", named(id)),
                    current.and_then(|task| task.reason.clone()),
                ),
                TaskStatus::Failed => stop(
                    AppIcon::CircleX,
                    theme.ui_red(),
                    named(id),
                    "failed".into(),
                    current.and_then(|task| task.reason.clone()),
                ),
                TaskStatus::NeedsDecision => stop(
                    AppIcon::MessageSquare,
                    theme.ui_yellow(),
                    named(id),
                    "needs a decision".into(),
                    current.and_then(|task| task.reason.clone()),
                ),
                TaskStatus::Cancelled => stop(
                    AppIcon::XClose,
                    theme.disabled_text(),
                    named(id),
                    "was cancelled".into(),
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
            format!("QA {review}"),
            "found problems in the integrated work".into(),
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
                format!("QA {review}")
            } else {
                format!("Review {review}")
            },
            format!("sent {} back for changes", named(target)),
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
            "The lead".into(),
            format!(
                "answered {}'s permission prompt ({})",
                named(id),
                keys.join(" ")
            ),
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
            "The lead".into(),
            format!("added {} to the team", agents.join(", ")),
            None,
        ),
        Change::Reassigned { task: id, from, to } => stop(
            AppIcon::RotateCcw,
            theme.accent,
            "The lead".into(),
            match from {
                Some(from) => format!("moved {} from {from} to {to}", named(id)),
                None => format!("moved {} to {to}", named(id)),
            },
            None,
        ),
        Change::Reseated { party, reason, .. } => stop(
            AppIcon::RotateCcw,
            theme.accent,
            match party {
                Party::Lead => "The lead".into(),
                Party::Task(id) => format!("{}'s worker", named(id)),
                other => other.label(),
            },
            match reason {
                ReseatReason::Contact | ReseatReason::Resume => {
                    "carries on in its resumed session".into()
                }
                ReseatReason::Taken => "took its seat back in another session".into(),
            },
            None,
        ),
        Change::Integrated { task: id } => stop(
            AppIcon::GitBranch,
            theme.ansi_blue(),
            "The lead".into(),
            format!("brought {} into your checkout", named(id)),
            task(id)
                .and_then(|task| task.integrated.as_ref())
                .filter(|integration| !integration.files.is_empty())
                .map(|integration| format!("Uncommitted: {}", integration.files.join(", "))),
        ),
        Change::QaNeeded => stop(
            AppIcon::Monitor,
            theme.ui_yellow(),
            "Dragent".into(),
            "asked for a QA pass: the work isn't done until the whole feature is tested".into(),
            None,
        ),
        Change::Message { id, .. } => {
            let message = team.messages.iter().find(|message| message.id == *id)?;
            let to = match &message.to {
                Party::User => "you".to_string(),
                other => party_label(other).to_lowercase(),
            };
            let kind = match message.kind {
                MessageKind::Note => "wrote to",
                MessageKind::Question => "asked",
                MessageKind::Answer => "answered",
                MessageKind::Handoff => "handed off to",
                MessageKind::Finding => "told",
                MessageKind::NeedsUser => "needs",
            };
            stop(
                AppIcon::MessageSquare,
                if message.to == Party::User {
                    theme.accent
                } else {
                    theme.sub_text()
                },
                party_label(&message.from),
                format!("{kind} {to}"),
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
        return label(ui, "Nothing has happened yet.", 12.5, theme.sub_text());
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
