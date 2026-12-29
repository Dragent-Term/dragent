//! The subagents of a conversation, in words for the agent that goes on with
//! it: what each was asked, what it answered, and which never finished. They
//! ended with the agent that sent them out, whichever that was.

use std::collections::HashMap;

use crate::chat::{ChatEvent, Entry, JobKind, JobState, Tool, ToolStatus};

const HEADING: &str = "Subagents sent out so far. They belong to the agent that sent them out: \
none of them runs any more, and you can't write to them. Use what they found. Where one didn't \
finish and its work is still needed, do that work yourself or send out a subagent of your own.";

/// One of them takes this many characters at most.
const MOST: usize = 4_000;

#[derive(Default)]
struct Sent {
    title: String,
    role: String,
    asked: String,
    /// The last thing it said.
    said: String,
    /// What the tool that started it gave back.
    output: String,
    summary: String,
    tool: Option<ToolStatus>,
    job: Option<JobState>,
    background: bool,
    /// The last entry that tells of it.
    seq: u64,
}

impl Sent {
    fn state(&self) -> &'static str {
        match (self.job, self.tool) {
            (Some(JobState::Done), _) | (None, Some(ToolStatus::Done)) => "finished",
            (Some(JobState::Failed), _) | (None, Some(ToolStatus::Failed)) => "failed",
            _ => "didn't finish",
        }
    }

    fn answer(&self) -> &str {
        // One in the background gives back only that it was started.
        let output = if self.background { "" } else { self.output.as_str() };
        let all = [self.said.as_str(), output, self.summary.as_str()];
        all.into_iter().map(str::trim).find(|text| !text.is_empty()).unwrap_or_default()
    }

    fn tell(&self, room: usize) -> String {
        let title = match self.title.trim() {
            "" => "Subagent",
            title => title,
        };
        let role = if self.role.is_empty() { String::new() } else { format!(" ({})", self.role) };
        let mut told = format!("- {}{role}: {}", short(title, 200), self.state());
        let (asked, answer) = (self.asked.trim(), self.answer());
        if !asked.is_empty() {
            told.push_str(&format!("\n  Asked: {}", short(asked, room / 3)));
        }
        if !answer.is_empty() {
            let what = if self.state() == "finished" { "Answered" } else { "Last said" };
            told.push_str(&format!("\n  {what}: {}", short(answer, room - room / 3)));
        }
        told
    }
}

/// `text` in at most `most` characters: its beginning, and its end, where
/// the outcome is.
fn short(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_string();
    }
    let start = most / 2;
    let end: String = text.chars().skip(count - (most - start)).collect();
    format!("{} […] {end}", text.chars().take(start).collect::<String>())
}

fn is_subagent(tool: &Tool) -> bool {
    ["task", "agent", "spawn_agent"].iter().any(|name| tool.name.eq_ignore_ascii_case(name))
}

fn input(tool: &Tool, keys: &[&str]) -> String {
    let find = |input: &serde_json::Value| keys.iter().find_map(|key| input.get(key)?.as_str().map(str::to_string));
    tool.input.as_ref().and_then(find).unwrap_or_default()
}

/// The subagents something was heard of after entry `after`, in at most about
/// `limit` characters, and how many they are.
pub(super) fn tell(active: &[&Entry], after: u64, limit: usize) -> Option<(String, u32)> {
    let mut order: Vec<&str> = Vec::new();
    let mut all: HashMap<&str, Sent> = HashMap::new();
    let mut tools: HashMap<&str, &Tool> = HashMap::new();
    for entry in active {
        // Which subagent it is about: whatever the agent calls its tool, one
        // that others work for, that speaks or that has a job is one.
        let about = match &entry.event {
            ChatEvent::Tool(tool) => {
                tools.insert(&tool.id, tool);
                [tool.parent.as_deref(), is_subagent(tool).then_some(tool.id.as_str())]
            }
            ChatEvent::ToolUpdate { id, .. } if all.contains_key(id.as_str()) => [Some(id.as_str()), None],
            ChatEvent::SubagentText { call, .. } => [Some(call.as_str()), None],
            ChatEvent::Job(job) if job.kind != JobKind::Command => [job.call.as_deref(), None],
            _ => continue,
        };
        for call in about.into_iter().flatten() {
            let sent = all.entry(call).or_insert_with(|| {
                order.push(call);
                Sent::default()
            });
            sent.seq = entry.seq;
            if let Some(tool) = tools.get(call) {
                let or = |new: String, old: &mut String| if !new.trim().is_empty() { *old = new };
                or(tool.title.clone(), &mut sent.title);
                or(input(tool, &["description"]), &mut sent.title);
                or(input(tool, &["subagent_type", "agent_type"]), &mut sent.role);
                or(input(tool, &["prompt", "message"]), &mut sent.asked);
                sent.tool.get_or_insert(tool.status);
            }
        }
        match &entry.event {
            ChatEvent::Tool(tool) => {
                if let Some(sent) = all.get_mut(tool.id.as_str()) {
                    sent.tool = Some(tool.status);
                }
            }
            ChatEvent::ToolUpdate { id, status, output, .. } => {
                if let Some(sent) = all.get_mut(id.as_str()) {
                    sent.tool = status.or(sent.tool);
                    if let Some(output) = output {
                        sent.output = output.to_string();
                    }
                }
            }
            ChatEvent::SubagentText { call, text } if !text.trim().is_empty() => {
                if let Some(sent) = all.get_mut(call.as_str()) {
                    sent.said = text.clone();
                }
            }
            ChatEvent::Job(job) => {
                if let Some(sent) = job.call.as_deref().and_then(|call| all.get_mut(call)) {
                    sent.job = Some(job.state);
                    sent.background = job.background;
                    if !job.title.trim().is_empty() {
                        sent.title = job.title.clone();
                    }
                    if let Some(role) = &job.role {
                        sent.role = role.clone();
                    }
                    let said = job.phases.iter().flat_map(|phase| &phase.agents);
                    let said: Vec<String> =
                        said.filter_map(|one| Some(format!("{}: {}", one.name, one.said.as_ref()?))).collect();
                    sent.summary = job.summary.clone().unwrap_or_else(|| said.join("; "));
                }
            }
            _ => {}
        }
    }
    let told: Vec<&Sent> = order.iter().map(|call| &all[call]).filter(|sent| sent.seq > after).collect();
    if told.is_empty() {
        return None;
    }
    let room = (limit.saturating_sub(HEADING.len()) / told.len()).min(MOST);
    let lines: Vec<String> = told.iter().map(|sent| sent.tell(room)).collect();
    Some((format!("{HEADING}\n{}", lines.join("\n")), told.len() as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Job;

    fn entry(seq: u64, event: ChatEvent) -> Entry {
        Entry { seq, at_ms: 0, turn: 1, event }
    }

    fn tool(id: &str, name: &str, parent: Option<&str>, input: serde_json::Value) -> ChatEvent {
        ChatEvent::Tool(Tool {
            id: id.into(),
            title: String::new(),
            kind: "other".into(),
            status: ToolStatus::Running,
            name: name.into(),
            files: Vec::new(),
            changes: Vec::new(),
            parent: parent.map(str::to_string),
            input: Some(input),
        })
    }

    fn sent(id: &str, name: &str, what: &str) -> ChatEvent {
        tool(id, name, None, serde_json::json!({"description": what, "prompt": format!("Please: {what}"), "subagent_type": "Explore"}))
    }

    fn said(call: &str, text: &str) -> ChatEvent {
        ChatEvent::SubagentText { call: call.into(), text: text.into() }
    }

    fn job(call: &str, state: JobState) -> ChatEvent {
        ChatEvent::Job(Job {
            id: format!("job-{call}"),
            call: Some(call.into()),
            kind: JobKind::Agent,
            title: String::new(),
            doing: None,
            role: None,
            model: None,
            tokens: 0,
            steps: 0,
            background: true,
            state,
            started_ms: 0,
            ended_ms: None,
            summary: None,
            phases: Vec::new(),
        })
    }

    fn told(entries: &[Entry], after: u64, limit: usize) -> Option<(String, u32)> {
        tell(&entries.iter().collect::<Vec<_>>(), after, limit)
    }

    #[test]
    fn each_is_told_with_its_task_its_answer_and_how_it_ended() {
        let entries = [
            entry(1, sent("a", "Task", "Measure the server")),
            entry(2, sent("b", "spawn_agent", "Read the page")),
            // An agent that calls it something else.
            entry(3, tool("c", "delegate", None, serde_json::json!({"message": "Look for leaks"}))),
            entry(4, tool("r", "Read", Some("c"), serde_json::json!({}))),
            entry(5, said("a", "Timing it")),
            entry(6, said("a", "The home route asks four times.")),
            entry(7, job("a", JobState::Done)),
            entry(8, job("b", JobState::Running)),
            entry(9, said("b", "Three scripts so far")),
        ];
        let (text, count) = told(&entries, 0, 30_000).unwrap();
        assert_eq!(count, 3);
        for part in [
            "- Measure the server (Explore): finished\n  Asked: Please: Measure the server\n  Answered: The home route asks four times.",
            "- Read the page (Explore): didn't finish\n  Asked: Please: Read the page\n  Last said: Three scripts so far",
            "- Subagent: didn't finish\n  Asked: Look for leaks",
        ] {
            assert!(text.contains(part), "{part}\n---\n{text}");
        }
        // One that knows of the first two is told only of what is new.
        let (text, count) = told(&entries, 7, 30_000).unwrap();
        assert!(count == 1 && text.contains("Read the page") && !text.contains("Measure"), "{text}");
        assert_eq!(told(&entries, 9, 30_000), None);
    }

    #[test]
    fn many_long_answers_share_the_room() {
        let mut entries = Vec::new();
        for at in 0..40u64 {
            entries.push(entry(at * 2 + 1, sent(&format!("a{at}"), "Task", &format!("job {at}"))));
        }
        for at in 0..40u64 {
            entries.push(entry(100 + at, said(&format!("a{at}"), &format!("{} outcome {at}.", "x".repeat(20_000)))));
        }
        let (text, count) = told(&entries, 0, 30_000).unwrap();
        assert_eq!(count, 40);
        assert!(text.chars().count() < 36_000, "{}", text.chars().count());
        assert!(text.contains("outcome 0.") && text.contains("outcome 39."));
    }
}
