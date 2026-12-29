//! What the agent asks of the person: how it reads, where it stands, and what
//! an answer leaves behind.

use super::*;

impl Conversation {
    /// What the agent asks stands at the end, where the next thing is
    /// expected, in place of the line that says it waits. One at a time.
    pub(super) fn ask_last(&self, lines: &mut Vec<Line<ChatCard>>) {
        let Some(ask) = self.asks.first() else {
            return;
        };
        let line = Line::Card {
            key: format!("card:ask:{}", ask.question.id),
            card: ChatCard::Ask(ask.clone()),
        };
        match lines
            .iter()
            .rposition(|line| matches!(line, Line::Clock { clock, .. } if clock.waiting))
        {
            Some(at) => lines[at] = line,
            None => lines.push(line),
        }
    }

    /// Everything the agent waits for an answer to, the oldest first.
    pub fn asks(&self) -> &[Arc<Ask>] {
        &self.asks
    }

    pub(super) fn ask(&self, question: &Question) -> Ask {
        let tool = question.tool.as_ref();
        let mut diffs: Vec<(String, Arc<Diff>)> = tool.map_or_else(Vec::new, |t| {
            t.changes
                .iter()
                .map(|c| (c.path.clone(), Arc::new(Diff::parse(&c.diff))))
                .collect()
        });
        if diffs.is_empty() {
            let held = tool
                .and_then(|t| self.current.get(&t.id))
                .and_then(|key| self.tools.get(key));
            diffs = held.map_or_else(Vec::new, |state| state.diffs.clone());
        }
        let plan = tool
            .filter(|tool| tool.name == "ExitPlanMode")
            .and_then(|tool| input_text(tool, &["plan"]))
            .map(str::to_string);
        let command = tool.filter(|t| t.kind == "execute").map(command_of);
        let file = tool.and_then(|t| {
            diffs
                .first()
                .map(|(p, _)| p.as_str())
                .or(t.files.first().map(String::as_str))
        });
        let name = file.map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string());
        let tr = |k: &str, en: &str| crate::i18n::translate(k, en);
        let what = match (tool.map(|t| t.kind.as_str()), name) {
            (Some("execute"), _) => tr("chat.ask.what-run", "run a command"),
            (Some("edit"), Some(name)) if diffs.len() <= 1 => crate::i18n::translate_fmt(
                "chat.ask.what-edit-name",
                "edit {name}",
                &[("name", name.as_str())],
            ),
            (Some("edit"), _) => tr("chat.ask.what-edit-files", "edit files"),
            (Some("delete"), Some(name)) => crate::i18n::translate_fmt(
                "chat.ask.what-delete-name",
                "delete {name}",
                &[("name", name.as_str())],
            ),
            (Some("read"), Some(name)) => crate::i18n::translate_fmt(
                "chat.ask.what-read-name",
                "read {name}",
                &[("name", name.as_str())],
            ),
            (Some("fetch"), _) => tr("chat.ask.what-fetch", "open a web page"),
            _ => match tool {
                Some(t) => {
                    let label = step_from_tool(t, false, false).label;
                    crate::i18n::translate_fmt(
                        "chat.ask.what-use",
                        "use {label}",
                        &[("label", label.as_str())],
                    )
                }
                None => tr("chat.ask.what-go-on", "go on"),
            },
        };
        let from = question.form.as_ref().and_then(|form| form.from.as_deref());
        let agent = ("agent", from.unwrap_or(&self.agent));
        let title = if question.form.is_some() {
            crate::i18n::translate_fmt("chat.ask.asks", "{agent} asks", &[agent])
        } else if plan.is_some() {
            crate::i18n::translate_fmt("chat.ask.plan", "{agent} has a plan", &[agent])
        } else {
            let what = ("what", what.as_str());
            crate::i18n::translate_fmt(
                "chat.ask.wants-to",
                "{agent} wants to {what}",
                &[agent, what],
            )
        };
        Ask {
            question: question.clone(),
            title,
            plan,
            command,
            diffs,
            reason: tool
                .and_then(|t| input_text(t, &["reason", "description", "justification"]))
                .map(str::to_string),
        }
    }

    pub(super) fn answered(&mut self, question: &str, choice: &str, name: &str) {
        let Some(found) = self.asks.iter().position(|ask| ask.question.id == question) else {
            return;
        };
        let ask = self.asks.remove(found);
        let allowed = ask
            .question
            .choices
            .iter()
            .find(|c| c.id == choice)
            .map_or(true, |c| !c.kind.starts_with("reject"));
        let tool = self.asked_tool(&ask);
        let card = match &ask.plan {
            Some(plan) => Some(ChatCard::Plan(Arc::new(Plan {
                text: plan.clone(),
                said: Some((name.to_string(), allowed)),
                open: false,
            }))),
            // What was allowed shows as the tool's own line.
            None if allowed && tool.is_some() => None,
            None => Some(ChatCard::Answered {
                choice: name.to_string(),
                subject: subject(&ask),
                allowed,
            }),
        };
        self.rows.extend(card.map(|card| Entry::Card {
            id: format!("ask:{question}"),
            card,
            at: None,
        }));
        if let Some(key) = tool {
            if let Some(state) = self.tools.get_mut(&key) {
                // The plan stands for the tool that proposed it.
                state.refused = !allowed || ask.plan.is_some();
            }
            self.redraw(&key);
        }
    }

    /// A form was filled in, or (`None`) put aside.
    pub(super) fn replied(&mut self, question: &str, answers: Option<&[(String, String)]>) {
        let Some(found) = self.asks.iter().position(|ask| ask.question.id == question) else {
            return;
        };
        let ask = self.asks.remove(found);
        let card = match answers {
            Some(answers) => ChatCard::Replied(answers.to_vec()),
            None => ChatCard::Unanswered {
                subject: subject(&ask),
            },
        };
        self.rows.push(Entry::Card {
            id: format!("ask:{question}"),
            card,
            at: None,
        });
        if let Some(key) = self.asked_tool(&ask) {
            if let Some(state) = self.tools.get_mut(&key) {
                state.refused = true;
            }
            self.redraw(&key);
        }
    }

    /// The key of the tool a question was about.
    pub(super) fn asked_tool(&self, ask: &Ask) -> Option<String> {
        let tool = ask.question.tool.as_ref()?;
        self.current.get(&tool.id).cloned()
    }
}

/// A step that runs just over the live line names itself: the live line then
/// only tells how long the whole turn takes.
pub(super) fn name_once(lines: &mut [Line<ChatCard>]) {
    let Some(at) = lines
        .iter()
        .rposition(|line| matches!(line, Line::Clock { clock, .. } if clock.running))
    else {
        return;
    };
    // What a lead's team adds may stand between the step and the live line.
    let of_team = |line: &&Line<ChatCard>| {
        line.key().starts_with(crate::chat::workers::KEY) || line.key().starts_with("reply:asked:")
    };
    let shown = match lines[..at].iter().rev().find(|line| !of_team(line)) {
        Some(Line::Step { step, .. }) => step.running,
        Some(Line::Run {
            steps,
            active: true,
            ..
        }) => steps.last().is_some_and(|step| step.running),
        _ => false,
    };
    if let (true, Line::Clock { clock, .. }) = (shown, &mut lines[at]) {
        clock.now = None;
    }
}

/// What a question was about, in a few words.
pub(super) fn subject(ask: &Ask) -> String {
    if let Some(form) = &ask.question.form {
        let titles: Vec<&str> = form
            .fields
            .iter()
            .map(|field| field.title.as_str())
            .collect();
        let words = if titles.is_empty() {
            form.message.clone()
        } else {
            titles.join(", ")
        };
        return first_line(&words, 90);
    }
    if let Some(command) = &ask.command {
        return first_line(command, 90);
    }
    if let Some((path, _)) = ask.diffs.first() {
        return path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
    }
    ask.question
        .tool
        .as_ref()
        .map(|t| first_line(&t.title, 90))
        .unwrap_or_default()
}
