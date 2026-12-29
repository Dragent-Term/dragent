//! What a chat says, as the terminal's agent blocks take it.

use std::collections::HashMap;
use std::time::Instant;

use dragent_agent::edit_diff::{self, EditDiff};
use dragent_agent::pipeline::{AgentEventKind, PipelineEvent, StreamError};
use dragent_host::chat::{
    Answers, ChatEvent, Entry, Field, FileChange, Form, Question, Tool, ToolStatus, TurnEnd,
};
use serde_json::json;
use uuid::Uuid;

/// The most of a tool's output a block keeps.
const MAX_OUTPUT: usize = 16 * 1024;
/// A question card holds no more questions than this.
pub(super) const MAX_FIELDS: usize = 4;

pub(super) fn event(kind: AgentEventKind) -> PipelineEvent {
    PipelineEvent {
        kind,
        text: None,
        tool_id: None,
        tool_name: None,
        tool_icon: None,
        args_summary: None,
        tool_args: None,
        requires_approval: None,
        server_executed: None,
        result_summary: None,
        duration_ms: None,
        tool_output: None,
        tool_is_error: None,
        assistant_content: None,
        compacted_messages: None,
        total_input_tokens: None,
        total_cached_input_tokens: None,
        total_output_tokens: None,
        rounds: None,
        context_tokens: None,
        error: None,
    }
}

fn say(text: String) -> PipelineEvent {
    PipelineEvent {
        text: Some(text),
        ..event(AgentEventKind::TextDelta)
    }
}

/// What came of a turn's news.
pub(super) enum Heard {
    Event(PipelineEvent),
    /// To be shown as a question card and kept until it is answered.
    Asked(Question, PipelineEvent),
    /// It asks for something the terminal has no way to give.
    CannotAsk(Question),
    Ended(Result<(), StreamError>),
}

struct Step {
    since: Instant,
    output: String,
    changes: Vec<FileChange>,
}

/// Reads one turn: from the person's message to the end of what it started.
pub(super) struct Reader {
    message: Uuid,
    agent: String,
    turn: Option<u64>,
    /// The reply its last words belong to; `None` after anything else.
    reply: Option<String>,
    steps: HashMap<String, Step>,
    lists: usize,
    memory: Option<i64>,
    /// It said or did something.
    answered: bool,
}

impl Reader {
    pub fn new(message: Uuid, agent: &str) -> Self {
        Self {
            message,
            agent: agent.to_string(),
            turn: None,
            reply: None,
            steps: HashMap::new(),
            lists: 0,
            memory: None,
            answered: false,
        }
    }

    pub fn began(&self) -> bool {
        self.turn.is_some()
    }

    /// `entry` belongs to what it reads.
    pub fn holds(&self, entry: &Entry) -> bool {
        self.turn == Some(entry.turn)
    }

    /// Turn `turn` is a part of this too.
    pub fn go_on(&mut self, turn: u64) {
        self.turn = Some(turn);
    }

    pub fn read(&mut self, entry: &Entry) -> Vec<Heard> {
        if let ChatEvent::You { id, .. } = &entry.event {
            if *id == self.message {
                self.turn = Some(entry.turn);
            }
            return Vec::new();
        }
        if self.turn != Some(entry.turn) {
            return Vec::new();
        }
        let said = match &entry.event {
            ChatEvent::Text { reply, text } => {
                let fresh = self.reply.as_ref().is_some_and(|last| last != reply);
                self.reply = Some(reply.clone());
                self.answered = true;
                return vec![Heard::Event(say(if fresh {
                    format!("\n\n{text}")
                } else {
                    text.clone()
                }))];
            }
            ChatEvent::Plan { text } => vec![Heard::Event(say(format!("\n\n{text}\n\n")))],
            ChatEvent::Notice { text } => vec![Heard::Event(say(format!("\n\n_{text}_\n\n")))],
            ChatEvent::Thought { text } => vec![Heard::Event(PipelineEvent {
                text: Some(text.clone()),
                ..event(AgentEventKind::Thinking)
            })],
            ChatEvent::Tool(tool) => self.tool(tool),
            ChatEvent::ToolUpdate {
                id,
                status,
                output,
                changes,
                ..
            } => self.update(id, *status, output.as_deref(), changes),
            ChatEvent::Tasks { items } => {
                self.lists += 1;
                let todos: Vec<_> = items
                    .iter()
                    .map(|item| json!({"content": item.text, "status": item.status, "priority": "medium"}))
                    .collect();
                vec![Heard::Event(PipelineEvent {
                    tool_id: Some(format!("{}-tasks-{}", self.message, self.lists)),
                    tool_name: Some("todowrite".to_string()),
                    tool_args: Some(json!({ "todos": todos }).to_string()),
                    ..event(AgentEventKind::ToolCall)
                })]
            }
            ChatEvent::Asked(question) => {
                let mut question = question.clone();
                // Some agents say what changes only in the step itself.
                if let Some(tool) = question.tool.as_mut() {
                    if let Some(step) = self.steps.get(&tool.id).filter(|_| tool.changes.is_empty())
                    {
                        tool.changes = step.changes.clone();
                    }
                    // What is to be allowed is on screen before it is.
                    if !tool.changes.is_empty() {
                        show_changes(&tool.id, &tool.changes);
                    }
                }
                vec![match card(&question, &self.agent) {
                    Some(args) => Heard::Asked(
                        question.clone(),
                        PipelineEvent {
                            tool_id: Some(question.id.clone()),
                            tool_name: Some("ask_user".to_string()),
                            tool_args: Some(args),
                            ..event(AgentEventKind::ToolCall)
                        },
                    ),
                    None => Heard::CannotAsk(question.clone()),
                }]
            }
            ChatEvent::ContextUsed { used, .. } => {
                self.memory = i64::try_from(*used).ok();
                return Vec::new();
            }
            ChatEvent::TurnEnded { end } => return self.ended(end),
            _ => return Vec::new(),
        };
        if !said.is_empty() {
            self.reply = None;
            self.answered = true;
        }
        said
    }

    fn tool(&mut self, tool: &Tool) -> Vec<Heard> {
        // A subagent's own steps are in its answer.
        if tool.parent.is_some() || self.steps.contains_key(&tool.id) {
            return Vec::new();
        }
        let step = Step {
            since: Instant::now(),
            output: String::new(),
            changes: tool.changes.clone(),
        };
        self.steps.insert(tool.id.clone(), step);
        let (name, about) = shown_as(tool);
        let mut heard = vec![Heard::Event(PipelineEvent {
            tool_id: Some(tool.id.clone()),
            tool_name: Some(name),
            args_summary: Some(about),
            tool_args: Some("{}".to_string()),
            server_executed: Some(true),
            ..event(AgentEventKind::ToolCall)
        })];
        heard.extend(self.update(&tool.id, Some(tool.status), None, &[]));
        heard
    }

    fn update(
        &mut self,
        id: &str,
        status: Option<ToolStatus>,
        output: Option<&str>,
        changes: &[FileChange],
    ) -> Vec<Heard> {
        let Some(step) = self.steps.get_mut(id) else {
            return Vec::new();
        };
        if let Some(more) = output {
            step.output.push_str(more);
            // Its end says how it went.
            if step.output.len() > 2 * MAX_OUTPUT {
                step.output = tail(&step.output);
            }
        }
        if !changes.is_empty() {
            step.changes = changes.to_vec();
        }
        let Some(status @ (ToolStatus::Done | ToolStatus::Failed)) = status else {
            return Vec::new();
        };
        let Some(step) = self.steps.remove(id) else {
            return Vec::new();
        };
        show_changes(id, &step.changes);
        vec![Heard::Event(PipelineEvent {
            tool_id: Some(id.to_string()),
            result_summary: Some(tail(step.output.trim_end())),
            duration_ms: i64::try_from(step.since.elapsed().as_millis()).ok(),
            tool_is_error: Some(status == ToolStatus::Failed),
            ..event(AgentEventKind::ToolEnd)
        })]
    }

    fn ended(&mut self, end: &TurnEnd) -> Vec<Heard> {
        let failed =
            |said: &str| Heard::Ended(Err(StreamError::Said(dragent_acp::plain_words(said))));
        let end = match end {
            // What some do when nobody is signed in to them.
            TurnEnd::Finished if !self.answered => Heard::Ended(Err(StreamError::Said(crate::i18n::translate_fmt(
                "agent.helper.no-answer",
                "{agent} ended without an answer. You may not be signed in to it: run `{command}` in a terminal, then try again.",
                &[("agent", &self.agent), ("command", sign_in(&self.agent))],
            )))),
            TurnEnd::Finished | TurnEnd::Stopped => Heard::Ended(Ok(())),
            TurnEnd::Interrupted { reason } | TurnEnd::Failed { reason } => failed(reason),
            TurnEnd::LimitReached { message, .. } => failed(message),
        };
        // Steps nothing more was heard of ended with the turn.
        let open: Vec<String> = self.steps.keys().cloned().collect();
        let mut heard: Vec<Heard> = open
            .iter()
            .flat_map(|id| self.update(id, Some(ToolStatus::Done), None, &[]))
            .collect();
        if matches!(end, Heard::Ended(Ok(()))) {
            heard.push(Heard::Event(PipelineEvent {
                context_tokens: self.memory,
                ..event(AgentEventKind::Done)
            }));
        }
        heard.push(end);
        heard
    }
}

/// What signs in to the agent called `name`.
fn sign_in(name: &str) -> &'static str {
    let known = dragent_acp::agents::AGENTS.iter().find(|agent| agent.name == name);
    known.map_or("", |agent| agent.sign_in.unwrap_or(agent.program))
}

fn show_changes(step: &str, changes: &[FileChange]) {
    let files = changes
        .iter()
        .map(|change| edit_diff::from_unified(&change.path, &change.diff))
        .collect();
    edit_diff::record(step, EditDiff { files });
}

fn tail(text: &str) -> String {
    let mut from = text.len().saturating_sub(MAX_OUTPUT);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    text[from..].to_string()
}

/// The terminal's word for a tool, and what it works on.
pub(super) fn shown_as(tool: &Tool) -> (String, String) {
    let input = |key: &str| {
        tool.input
            .as_ref()
            .and_then(|input| input.get(key))
            .and_then(|value| value.as_str())
            .map(str::to_string)
    };
    let file = || {
        tool.files
            .first()
            .or(tool.changes.first().map(|change| &change.path))
            .cloned()
    };
    let title = || tool.title.clone();
    if matches!(tool.name.as_str(), "Task" | "Agent" | "spawn_agent") {
        return ("spawn_subagent".to_string(), title());
    }
    let (name, about) = match tool.kind.as_str() {
        "read" => ("read_file", file().unwrap_or_else(title)),
        "edit" | "delete" => ("edit_file", file().unwrap_or_else(title)),
        "move" => ("move_file", title()),
        "execute" => ("run_command", input("command").unwrap_or_else(title)),
        "search" => (
            "grep",
            input("pattern")
                .or_else(|| input("query"))
                .unwrap_or_else(title),
        ),
        "fetch" => (
            "fetch_url",
            input("url")
                .or_else(|| input("query"))
                .unwrap_or_else(title),
        ),
        _ => return (title(), String::new()),
    };
    (name.to_string(), about)
}

// ── Questions ─────────────────────────────────────────────────────────────

fn skip() -> String {
    crate::i18n::translate("agent.helper.skip", "Skip this one")
}

fn you_decide() -> String {
    crate::i18n::translate("agent.helper.you-decide", "You decide")
}

/// `question` as the terminal's question card; `None` when it can't be one.
fn card(question: &Question, agent: &str) -> Option<String> {
    let questions = match &question.form {
        Some(form) => {
            let asks = |field: &Field| !field.secret;
            let fits = form.url.is_none()
                && !form.fields.is_empty()
                && form.fields.len() <= MAX_FIELDS
                && form.fields.iter().all(asks);
            if !fits {
                return None;
            }
            form.fields
                .iter()
                .map(|field| field_card(form, field))
                .collect()
        }
        None => {
            if question.choices.len() < 2 {
                return None;
            }
            let options: Vec<_> = question
                .choices
                .iter()
                .map(|choice| json!({ "label": choice.name }))
                .collect();
            vec![json!({
                "header": "",
                "question": wants(question.tool.as_ref(), agent),
                "options": options,
                "custom": false,
            })]
        }
    };
    Some(json!({ "questions": questions }).to_string())
}

fn field_card(form: &Form, field: &Field) -> serde_json::Value {
    let mut options: Vec<_> = crate::chat::form::options(field)
        .into_iter()
        .map(|option| json!({ "label": option.label, "description": option.about }))
        .collect();
    if options.len() < 2 {
        options.push(json!({ "label": you_decide() }));
        options.push(json!({ "label": skip() }));
    }
    let asked = [&field.question, &form.message, &field.title]
        .into_iter()
        .find(|text| !text.trim().is_empty());
    json!({
        "header": field.title,
        "question": asked.map_or("?", |text| text.as_str()),
        "options": options,
        "multiSelect": field.many,
        "custom": field.other || field.options.is_empty(),
    })
}

/// What the agent wants to do, for its approval.
fn wants(tool: Option<&Tool>, agent: &str) -> String {
    let Some(tool) = tool else {
        return crate::i18n::translate_fmt(
            "agent.helper.asks",
            "{agent} asks before going on.",
            &[("agent", agent)],
        );
    };
    let (name, about) = shown_as(tool);
    if name == "run_command" {
        return crate::i18n::translate_fmt(
            "agent.helper.wants-to-run",
            "{agent} wants to run: {command}",
            &[("agent", agent), ("command", &about)],
        );
    }
    if name == "edit_file" {
        let file = std::path::Path::new(&about)
            .file_name()
            .map_or(about.clone(), |name| name.to_string_lossy().into());
        return crate::i18n::translate_fmt(
            "agent.helper.wants-to-change",
            "{agent} wants to change {file}",
            &[("agent", agent), ("file", &file)],
        );
    }
    crate::i18n::translate_fmt(
        "agent.helper.wants-to",
        "{agent} asks: {what}",
        &[("agent", agent), ("what", &tool.title)],
    )
}

/// What the person chose on a card, sent back to the agent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Reply {
    Choice(String),
    Form(Option<Answers>),
    /// Their own words instead of an approval: not that, but this.
    Instead {
        choice: Option<String>,
        words: String,
    },
}

/// The card's answer, as the question it was made from takes it.
pub(super) fn reply(question: &Question, answer: &str) -> Reply {
    let answer: serde_json::Value = serde_json::from_str(answer).unwrap_or_default();
    let selected = |at: usize| -> Vec<String> {
        let chosen = answer["answers"][at]["selected"].as_array();
        chosen
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str())
            .map(str::to_string)
            .collect()
    };
    let Some(form) = &question.form else {
        let words = selected(0).join(", ");
        if let Some(choice) = question
            .choices
            .iter()
            .find(|choice| choice.name.trim() == words)
        {
            return Reply::Choice(choice.id.clone());
        }
        let no = question
            .choices
            .iter()
            .find(|choice| choice.kind.starts_with("reject"));
        return Reply::Instead {
            choice: no.map(|choice| choice.id.clone()),
            words,
        };
    };
    let mut answers = Answers::new();
    for (at, field) in form.fields.iter().enumerate() {
        let options = crate::chat::form::options(field);
        let given: Vec<String> = selected(at)
            .into_iter()
            .filter(|label| *label != skip())
            .map(|label| {
                let picked = options.iter().find(|option| option.label.trim() == label);
                picked.map_or(label, |option| option.value.clone())
            })
            .collect();
        if !given.is_empty() {
            answers.insert(field.id.clone(), given);
        }
    }
    Reply::Form(Some(answers).filter(|answers| !answers.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::{Choice, TaskItem};

    fn entry(turn: u64, event: ChatEvent) -> Entry {
        Entry {
            seq: 1,
            at_ms: 0,
            turn,
            event,
        }
    }

    fn tool(id: &str, kind: &str, title: &str) -> Tool {
        Tool {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
            status: ToolStatus::Running,
            name: String::new(),
            files: Vec::new(),
            changes: Vec::new(),
            parent: None,
            input: None,
        }
    }

    fn reader(message: Uuid) -> Reader {
        let mut reader = Reader::new(message, "Claude Code");
        let you = |id| ChatEvent::You {
            id,
            text: String::new(),
            files: vec![],
            steered: false,
            from: None,
        };
        // An earlier message's turn is not ours.
        assert!(reader.read(&entry(1, you(Uuid::new_v4()))).is_empty());
        assert!(reader
            .read(&entry(
                1,
                ChatEvent::TurnEnded {
                    end: TurnEnd::Finished
                }
            ))
            .is_empty());
        assert!(!reader.began());
        reader.read(&entry(2, you(message)));
        assert!(reader.began());
        reader
    }

    fn events(heard: Vec<Heard>) -> Vec<PipelineEvent> {
        heard
            .into_iter()
            .filter_map(|heard| match heard {
                Heard::Event(event) | Heard::Asked(_, event) => Some(event),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn replies_are_kept_apart_and_steps_have_their_output_and_changes() {
        let mut reader = reader(Uuid::new_v4());
        let text = |reply: &str, text: &str| ChatEvent::Text {
            reply: reply.into(),
            text: text.into(),
        };
        let mut said = String::new();
        for event in [text("a", "One"), text("a", " more"), text("b", "Two")] {
            for event in events(reader.read(&entry(2, event))) {
                said += &event.text.unwrap();
            }
        }
        assert_eq!(said, "One more\n\nTwo");

        let mut run = tool("step-1", "execute", "Run the tests");
        run.input = Some(json!({"command": "npm test"}));
        let began = events(reader.read(&entry(2, ChatEvent::Tool(run))));
        assert_eq!(began[0].tool_name.as_deref(), Some("run_command"));
        assert_eq!(began[0].args_summary.as_deref(), Some("npm test"));
        assert_eq!(began[0].server_executed, Some(true));
        let update = |status, output: &str, changes| ChatEvent::ToolUpdate {
            id: "step-1".into(),
            title: None,
            status,
            output: Some(output.into()),
            exit_code: None,
            changes,
            images: vec![],
        };
        assert!(reader
            .read(&entry(2, update(None, "1 passed", vec![])))
            .is_empty());
        let change = FileChange {
            path: "a.js".into(),
            diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
        };
        let ended = events(reader.read(&entry(
            2,
            update(Some(ToolStatus::Failed), ", 1 failed\n", vec![change]),
        )));
        assert_eq!(
            ended[0].result_summary.as_deref(),
            Some("1 passed, 1 failed")
        );
        assert_eq!(ended[0].tool_is_error, Some(true));
        assert_eq!(edit_diff::get("step-1").unwrap().total_added(), 1);

        // After a step the next words start clean.
        let next = events(reader.read(&entry(2, text("c", "Done"))));
        assert_eq!(next[0].text.as_deref(), Some("Done"));
    }

    #[test]
    fn a_change_to_allow_is_on_screen_with_its_question() {
        let mut edit = tool("edit-1", "edit", "/work/src/a.js");
        edit.files = vec!["/work/src/a.js".into()];
        edit.changes = vec![FileChange {
            path: "/work/src/a.js".into(),
            diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
        }];
        assert_eq!(wants(Some(&edit), "Codex"), "Codex wants to change a.js");

        let mut reader = reader(Uuid::new_v4());
        reader.read(&entry(2, ChatEvent::Tool(edit.clone())));
        assert!(edit_diff::get("edit-1").is_none());
        // As one that leaves the file out of its question.
        edit.title = "change files".into();
        edit.files = Vec::new();
        edit.changes = Vec::new();
        let question: Question = serde_json::from_value(json!({
            "id": "q", "tool": edit, "choices": [
                {"id": "yes", "name": "Allow", "kind": "allow_once"},
                {"id": "no", "name": "Reject", "kind": "reject_once"},
            ],
        }))
        .unwrap();
        let heard = reader.read(&entry(2, ChatEvent::Asked(question)));
        let [Heard::Asked(_, card)] = &heard[..] else {
            panic!("not asked");
        };
        assert!(card
            .tool_args
            .as_ref()
            .unwrap()
            .contains("Claude Code wants to change a.js"));
        assert_eq!(edit_diff::get("edit-1").unwrap().total_added(), 1);
    }

    #[test]
    fn a_turn_ends_with_everything_in_it_and_failures_in_plain_words() {
        let mut one = reader(Uuid::new_v4());
        one.read(&entry(
            2,
            ChatEvent::Tool(tool("open", "read", "Read a file")),
        ));
        one.read(&entry(
            2,
            ChatEvent::ContextUsed {
                used: 7,
                size: 9,
                parts: vec![],
            },
        ));
        let heard = one.read(&entry(
            2,
            ChatEvent::TurnEnded {
                end: TurnEnd::Finished,
            },
        ));
        assert!(matches!(heard.last(), Some(Heard::Ended(Ok(())))));
        let kinds: Vec<_> = events(heard)
            .into_iter()
            .map(|event| (event.kind, event.context_tokens))
            .collect();
        assert_eq!(
            kinds,
            [
                (AgentEventKind::ToolEnd, None),
                (AgentEventKind::Done, Some(7))
            ]
        );

        let mut two = reader(Uuid::new_v4());
        let end = TurnEnd::LimitReached {
            message: "Usage limit reached".into(),
            resets_at_ms: None,
        };
        let heard = two.read(&entry(2, ChatEvent::TurnEnded { end }));
        let Some(Heard::Ended(Err(StreamError::Said(why)))) = heard.last() else {
            panic!("no reason")
        };
        assert!(why.contains("limit"), "{why}");
    }

    #[test]
    fn tasks_become_the_list_and_subagents_steps_stay_theirs() {
        let mut reader = reader(Uuid::new_v4());
        let items = vec![TaskItem {
            text: "Find it".into(),
            status: "in_progress".into(),
        }];
        let first = events(reader.read(&entry(
            2,
            ChatEvent::Tasks {
                items: items.clone(),
            },
        )));
        let second = events(reader.read(&entry(2, ChatEvent::Tasks { items })));
        assert_ne!(first[0].tool_id, second[0].tool_id);
        let todos = dragent_agent::controller::question_parse::parse_todo_list(
            first[0].tool_args.as_deref().unwrap(),
        );
        assert_eq!(todos.unwrap()[0].content, "Find it");
        let inner = Tool {
            parent: Some("x".into()),
            ..tool("y", "read", "Read")
        };
        assert!(reader.read(&entry(2, ChatEvent::Tool(inner))).is_empty());
    }

    fn approval() -> Question {
        let choice = |id: &str, name: &str, kind: &str| Choice {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
        };
        let mut run = tool("t", "execute", "Delete the build");
        run.input = Some(json!({"command": "rm -rf build"}));
        Question {
            id: "q".into(),
            tool: Some(run),
            choices: vec![
                choice("1", "Allow", "allow_once"),
                choice("2", "Reject", "reject_once"),
            ],
            form: None,
        }
    }

    fn answered(selected: &[&[&str]]) -> String {
        let answers: Vec<_> = selected
            .iter()
            .map(|labels| json!({ "selected": labels }))
            .collect();
        json!({ "answers": answers }).to_string()
    }

    #[test]
    fn an_approval_is_a_card_with_the_command_and_its_answer_finds_the_choice() {
        let question = approval();
        let args = card(&question, "Codex").unwrap();
        let cards = dragent_agent::controller::question_parse::parse_user_questions(&args).unwrap();
        assert!(cards[0].question.contains("Codex") && cards[0].question.contains("rm -rf build"));
        assert!(!cards[0].custom);
        assert_eq!(
            reply(&question, &answered(&[&["Reject"]])),
            Reply::Choice("2".into())
        );
        let own = reply(&question, &answered(&[&["only the cache"]]));
        assert_eq!(
            own,
            Reply::Instead {
                choice: Some("2".into()),
                words: "only the cache".into()
            }
        );
    }

    #[test]
    fn a_form_is_asked_field_by_field_but_never_for_a_password() {
        let field = |id: &str| Field {
            id: id.into(),
            title: id.into(),
            question: format!("{id}?"),
            ..Field::default()
        };
        let mut form = Form {
            fields: vec![field("name"), field("on")],
            ..Form::default()
        };
        form.fields[1].kind = dragent_host::chat::FieldKind::YesNo;
        let mut question = Question {
            form: Some(form),
            choices: vec![],
            ..approval()
        };
        let args = card(&question, "Codex").unwrap();
        let cards = dragent_agent::controller::question_parse::parse_user_questions(&args).unwrap();
        assert_eq!(cards.len(), 2);
        let answers = Answers::from([
            ("name".to_string(), vec!["Ada".to_string()]),
            ("on".to_string(), vec!["true".to_string()]),
        ]);
        assert_eq!(
            reply(&question, &answered(&[&["Ada"], &["Yes"]])),
            Reply::Form(Some(answers))
        );
        assert_eq!(
            reply(&question, &answered(&[&["Skip this one"], &[]])),
            Reply::Form(None)
        );
        question.form.as_mut().unwrap().fields[0].secret = true;
        assert!(card(&question, "Codex").is_none());
    }
}
