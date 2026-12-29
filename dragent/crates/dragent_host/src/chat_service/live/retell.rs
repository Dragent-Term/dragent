//! The conversation so far, in words for an agent that hasn't heard it: the
//! person's messages and its replies whole, each tool on one line, and what
//! stands now — its subagents, the plan, the tasks, the goal and the files changed. What was
//! taken out of the chat stays out.

use std::collections::{HashMap, HashSet};

use crate::chat::{own_words, to_subagent, ChatEvent, Entry, Goal, GoalState, Passed, TaskItem, ToolStatus};

/// Opening told to an agent that goes on with a chat it didn't start.
pub const OPENING: &str = "Another agent worked on this conversation before you. Here is what \
was said and done so far. Go on from there, and check the files yourself instead of \
trusting old contents.";

/// Says where the middle was left out to fit.
const LEFT_OUT: &str = "[Earlier messages were left out to make this fit.]";

/// Changed files named at most.
const MOST_FILES: usize = 300;

/// How much of the conversation an opening may take.
pub const OPENING_LIMIT: usize = 120_000;

/// Opening told to an agent that comes back to a chat it handed over.
pub const RETURNING: &str = "You worked on this conversation before, then another agent went on \
with it. Here is what was said and done since. Go on from there, and check the files yourself \
instead of trusting old contents.";

/// The conversation `entries` holds, for the next agent. Whole turns are
/// dropped from the oldest first when it would pass `limit` characters; the
/// first message of the person and the newest turns stay, and what was left
/// out is said.
pub fn retell(entries: &[Entry], limit: usize) -> String {
    told(entries, limit, OPENING)
}

/// [`retell`] under another `heading`, for an agent that is no newcomer.
pub fn told(entries: &[Entry], limit: usize, heading: &str) -> String {
    tell_fitting(&active(entries), 0, limit, heading).0
}

/// What was said after entry `after`, with what stands now, and what of it
/// that is. `None` when nothing was.
pub fn tell_after(entries: &[Entry], after: u64, limit: usize, heading: &str) -> Option<(String, Passed)> {
    let active = active(entries);
    active
        .iter()
        .any(|entry| entry.seq > after && speaks(entry))
        .then(|| tell_fitting(&active, after, limit, heading))
}

fn tell_fitting(active: &[&Entry], after: u64, limit: usize, heading: &str) -> (String, Passed) {
    let (chunks, counts) = tell(active, after);
    let (suffix, mut passed) = standing(active, after, limit / 4);
    let text = join(heading, &chunks, &suffix);
    if chars(&text) <= limit {
        counts.iter().for_each(|turn| passed.add(turn));
        return (text, passed);
    }
    // Keep the header's first turn whole where it fits, then the newest turns.
    let kept = pick(&chunks, &suffix, limit.saturating_sub(chars(heading)));
    let text = join(heading, &kept.chunks, &suffix);
    for (at, turn) in counts.iter().enumerate() {
        if at == 0 || at >= kept.from {
            passed.add(turn);
        }
    }
    passed.left_out = kept.from.saturating_sub(1) as u32;
    passed.cut = kept.cut || chars(&text) > limit;
    // Nothing takes more than the limit in the end.
    (truncate(&text, limit), passed)
}

impl Passed {
    fn add(&mut self, turn: &Passed) {
        self.messages += turn.messages;
        self.replies += turn.replies;
        self.steps += turn.steps;
    }
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

fn truncate(text: &str, limit: usize) -> String {
    if chars(text) <= limit {
        return text.to_string();
    }
    text.chars().take(limit).collect()
}

/// What the agent is to know of: nothing from before its newest session.
fn active(entries: &[Entry]) -> Vec<&Entry> {
    let mut kept = still_there(entries);
    let began = kept.iter().rposition(|entry| entry.event == ChatEvent::NewSession);
    kept.drain(..began.map_or(0, |at| at + 1));
    kept
}

/// `entries` with what `WentBack` took out of them left out, and the
/// `WentBack` entries themselves with it.
pub(super) fn still_there(entries: &[Entry]) -> Vec<&Entry> {
    let mut kept: Vec<&Entry> = Vec::new();
    for entry in entries {
        match &entry.event {
            ChatEvent::WentBack { to } => {
                let at = kept
                    .iter()
                    .position(|held| matches!(&held.event, ChatEvent::You { id, .. } if id == to));
                if let Some(at) = at {
                    kept.truncate(at);
                }
            }
            _ => kept.push(entry),
        }
    }
    kept.iter()
        .filter(|entry| !matches!(entry.event, ChatEvent::WentBack { .. }))
        .copied()
        .collect()
}

/// One chunk a turn, of what came after entry `after`, and what is in each.
fn tell(active: &[&Entry], after: u64) -> (Vec<String>, Vec<Passed>) {
    let mut chunks: Vec<String> = Vec::new();
    let mut counts: Vec<Passed> = Vec::new();
    let mut count = Passed::default();
    let mut turn_of = 0u64;
    let mut lines: Vec<String> = Vec::new();
    let mut replies: HashMap<String, usize> = HashMap::new();
    let mut tools: HashMap<String, usize> = HashMap::new();
    for entry in active.iter().filter(|entry| entry.seq > after) {
        if entry.turn != turn_of {
            if !lines.is_empty() {
                chunks.push(lines.join("\n"));
                counts.push(count);
            }
            count = Passed::default();
            lines.clear();
            replies.clear();
            tools.clear();
            turn_of = entry.turn;
        }
        match &entry.event {
            ChatEvent::You {
                text, files, from, ..
            } => {
                let mut line = match from {
                    Some(name) => format!("Message from {name}: {}", own_words(text)),
                    None => match to_subagent(text) {
                        Some(to) => format!("User, to the subagent “{}”: {}", to.title, to.words),
                        None => format!("User: {}", own_words(text)),
                    },
                };
                if !files.is_empty() {
                    let paths: Vec<String> =
                        files.iter().map(|f| f.display().to_string()).collect();
                    line.push_str(&format!(" (attached: {})", paths.join(", ")));
                }
                count.messages += 1;
                lines.push(line);
            }
            ChatEvent::Text { reply, text } => match replies.get(reply) {
                Some(&at) => lines[at].push_str(text),
                None => {
                    replies.insert(reply.clone(), lines.len());
                    count.replies += 1;
                    lines.push(format!("Assistant: {text}"));
                }
            },
            // A subagent's own steps: what came of them is told with it.
            ChatEvent::Tool(tool) if tool.parent.is_some() => {}
            ChatEvent::Tool(tool) => {
                count.steps += 1;
                tools.insert(tool.id.clone(), lines.len());
                lines.push(tool_line(
                    tool.title.trim(),
                    &tool.name,
                    tool.kind.as_str(),
                    &tool.files,
                    tool.status,
                ));
            }
            ChatEvent::ToolUpdate { id, status, .. } => {
                if let (Some(&at), Some(status)) = (tools.get(id), status) {
                    if *status == ToolStatus::Failed && !lines[at].ends_with("(failed)") {
                        lines[at].push_str(" (failed)");
                    }
                }
            }
            ChatEvent::Replied {
                answers: Some(answers),
                ..
            } => {
                for (question, answer) in answers {
                    // What a form kept secret is in the log as dots.
                    if !answer.contains('•') {
                        lines.push(format!("User answered \"{question}\": {answer}"));
                    }
                }
            }
            _ => {}
        }
    }
    if !lines.is_empty() {
        chunks.push(lines.join("\n"));
        counts.push(count);
    }
    (chunks, counts)
}

fn tool_line(title: &str, name: &str, kind: &str, files: &[String], status: ToolStatus) -> String {
    let what = if title.is_empty() {
        if name.is_empty() {
            kind
        } else {
            name
        }
    } else {
        title
    };
    let mut line = format!("- {what}");
    if let Some(file) = files.first() {
        line.push_str(&format!(" ({file})"));
    }
    if status == ToolStatus::Failed {
        line.push_str(" (failed)");
    }
    line
}

/// The plan, tasks, goal and files changed as they stand at the end.
/// Of the subagents, those heard of after entry `after`, in `room` characters.
fn standing(active: &[&Entry], after: u64, room: usize) -> (String, Passed) {
    let mut plan: Option<&str> = None;
    let mut tasks: Option<&[TaskItem]> = None;
    let mut goal: Option<&Goal> = None;
    let mut files: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let take = |path: &str, files: &mut Vec<String>, seen: &mut HashSet<String>| {
        if seen.insert(path.to_string()) {
            files.push(path.to_string());
        }
    };
    for entry in active {
        match &entry.event {
            ChatEvent::Plan { text } => plan = Some(text),
            ChatEvent::Tasks { items } => tasks = Some(items),
            ChatEvent::Goal { goal: held } => goal = held.as_ref(),
            ChatEvent::Tool(tool) => {
                for change in &tool.changes {
                    take(&change.path, &mut files, &mut seen);
                }
            }
            ChatEvent::ToolUpdate { changes, .. } => {
                for change in changes {
                    take(&change.path, &mut files, &mut seen);
                }
            }
            ChatEvent::Undone { files: undone, .. } => {
                files.retain(|path| !undone.contains(path));
                for path in undone {
                    seen.remove(path);
                }
            }
            _ => {}
        }
    }
    let subagents = super::retell_agents::tell(active, after, room);
    let passed = Passed {
        plan: plan.is_some(),
        tasks: tasks.map_or(0, |items| items.len() as u32),
        goal: goal.is_some(),
        files: files.len().min(MOST_FILES) as u32,
        subagents: subagents.as_ref().map_or(0, |(_, count)| *count),
        ..Passed::default()
    };
    let mut parts: Vec<String> = subagents.into_iter().map(|(text, _)| text).collect();
    if let Some(plan) = plan {
        parts.push(format!("Plan:\n{plan}"));
    }
    if let Some(items) = tasks {
        if !items.is_empty() {
            parts.push(format!("Tasks:\n{}", task_lines(items)));
        }
    }
    if let Some(goal) = goal {
        parts.push(format!("Goal ({}): {}", goal_state(goal), goal.text));
    }
    if !files.is_empty() {
        parts.push(format!(
            "Files changed:\n{}",
            files
                .iter()
                .take(MOST_FILES)
                .map(|f| format!("- {f}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    let text = if parts.is_empty() {
        String::new()
    } else {
        format!("\n\n{}", parts.join("\n\n"))
    };
    (text, passed)
}

fn task_lines(items: &[TaskItem]) -> String {
    items
        .iter()
        .map(|item| {
            let mark = match item.status.as_str() {
                "completed" => "[done]",
                "in_progress" => "[doing]",
                _ => "[ ]",
            };
            format!("- {mark} {}", item.text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn goal_state(goal: &Goal) -> &'static str {
    match goal.state {
        GoalState::Active => "active",
        GoalState::Paused => "paused",
        GoalState::Reached => "reached",
        GoalState::Stuck => "stuck",
    }
}

fn join(heading: &str, chunks: &[String], suffix: &str) -> String {
    let mut text = heading.to_string();
    if !chunks.is_empty() {
        text.push_str("\n\n");
        text.push_str(&chunks.join("\n\n"));
    }
    text.push_str(suffix);
    text
}

/// The part of a conversation that fits.
struct Kept {
    chunks: Vec<String>,
    /// Of the turns after the first, those from here on were kept.
    from: usize,
    cut: bool,
}

/// The first turn and the newest ones that fit, with where the rest went. A
/// turn too long for its part is cut: the first keeps its beginning, the
/// newest keeps its end.
fn pick(chunks: &[String], suffix: &str, limit: usize) -> Kept {
    let Some((first, rest)) = chunks.split_first() else {
        return Kept { chunks: Vec::new(), from: 0, cut: false };
    };
    let base = chars(suffix) + 2 * chars(LEFT_OUT) + 12;
    let room = limit.saturating_sub(base);
    let Some((newest, middle)) = rest.split_last() else {
        // One long turn: how it began and how it ended.
        let start = room / 4;
        let chunks = vec![truncate(first, start), LEFT_OUT.into(), tail(first, room - start)];
        return Kept { chunks, from: 1, cut: true };
    };
    let start = truncate(first, room / 4);
    let mut left = room.saturating_sub(chars(&start));
    let end = tail(newest, left);
    left -= chars(&end);
    let mut kept = vec![end];
    for chunk in middle.iter().rev() {
        let size = chars(chunk) + 2;
        if size > left {
            break;
        }
        left -= size;
        kept.push(chunk.clone());
    }
    let from = chunks.len() - kept.len();
    let cut = start != *first || kept[0] != *newest;
    if cut || from > 1 {
        kept.push(LEFT_OUT.into());
    }
    kept.push(start);
    kept.reverse();
    Kept { chunks: kept, from, cut }
}

/// The last `limit` characters of `text`.
fn tail(text: &str, limit: usize) -> String {
    text.chars().skip(chars(text).saturating_sub(limit)).collect()
}

/// Whether the conversation in `entries` has anything to tell.
pub fn has_conversation(entries: &[Entry]) -> bool {
    active(entries).into_iter().any(speaks)
}

fn speaks(entry: &Entry) -> bool {
    matches!(entry.event, ChatEvent::You { .. } | ChatEvent::Text { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{ChatEvent, Entry, FileChange, Goal, GoalState, TaskItem, Tool, ToolStatus};

    fn entry(seq: u64, turn: u64, event: ChatEvent) -> Entry {
        Entry {
            seq,
            at_ms: 0,
            turn,
            event,
        }
    }

    fn you(seq: u64, turn: u64, id: u128, text: &str) -> Entry {
        entry(
            seq,
            turn,
            ChatEvent::You {
                id: Uuid::from_u128(id),
                text: text.into(),
                files: Vec::new(),
                steered: false,
                from: None,
            },
        )
    }

    use uuid::Uuid;

    #[test]
    fn retell_tells_the_conversation_and_what_stands() {
        let tool = Tool {
            id: "t1".into(),
            title: "Read tour.ts".into(),
            kind: "read".into(),
            status: ToolStatus::Done,
            name: "Read".into(),
            files: vec!["src/tour.ts".into()],
            changes: vec![FileChange {
                path: "src/tour.ts".into(),
                diff: "x".into(),
            }],
            parent: None,
            input: None,
        };
        let goal = Goal {
            text: "Ship the tour".into(),
            state: GoalState::Active,
            started_ms: 0,
            worked_ms: 0,
            since_ms: Some(1),
            turns: 1,
            note: None,
            resets_at_ms: None,
        };
        let entries = vec![
            entry(
                1,
                1,
                ChatEvent::You {
                    id: Uuid::from_u128(1),
                    text: "Fix the tour".into(),
                    files: vec!["notes.md".into()],
                    steered: false,
                    from: None,
                },
            ),
            entry(2, 1, ChatEvent::TurnStarted),
            entry(3, 1, ChatEvent::Tool(tool)),
            entry(
                4,
                1,
                ChatEvent::Text {
                    reply: "r".into(),
                    text: "I read it. ".into(),
                },
            ),
            entry(
                5,
                1,
                ChatEvent::Text {
                    reply: "r".into(),
                    text: "It jumps.".into(),
                },
            ),
            entry(
                6,
                1,
                ChatEvent::Plan {
                    text: "1. Fix fonts\n2. Test".into(),
                },
            ),
            entry(
                7,
                1,
                ChatEvent::Tasks {
                    items: vec![
                        TaskItem {
                            text: "Fix fonts".into(),
                            status: "completed".into(),
                        },
                        TaskItem {
                            text: "Test".into(),
                            status: "in_progress".into(),
                        },
                    ],
                },
            ),
            entry(8, 1, ChatEvent::Goal { goal: Some(goal) }),
            entry(
                9,
                1,
                ChatEvent::TurnEnded {
                    end: crate::chat::TurnEnd::Finished,
                },
            ),
            you(10, 2, 2, "and the menu"),
            entry(
                11,
                2,
                ChatEvent::Text {
                    reply: "r2".into(),
                    text: "Done.".into(),
                },
            ),
        ];
        let text = retell(&entries, OPENING_LIMIT);
        assert!(text.starts_with(OPENING), "{text}");
        assert!(
            text.contains("User: Fix the tour (attached: notes.md)"),
            "{text}"
        );
        assert!(text.contains("Assistant: I read it. It jumps."), "{text}");
        assert!(text.contains("- Read tour.ts (src/tour.ts)"), "{text}");
        assert!(text.contains("Plan:\n1. Fix fonts"), "{text}");
        assert!(text.contains("- [done] Fix fonts"), "{text}");
        assert!(text.contains("- [doing] Test"), "{text}");
        assert!(text.contains("Goal (active): Ship the tour"), "{text}");
        assert!(text.contains("Files changed:\n- src/tour.ts"), "{text}");
        assert!(text.contains("User: and the menu"), "{text}");
    }

    #[test]
    fn retell_leaves_out_what_was_taken_out_and_failed_tools_say_so() {
        let tool = |id: &str| Tool {
            id: id.into(),
            title: "Run tests".into(),
            kind: "execute".into(),
            status: ToolStatus::Running,
            name: "Bash".into(),
            files: Vec::new(),
            changes: Vec::new(),
            parent: None,
            input: None,
        };
        let entries = vec![
            you(1, 1, 1, "keep this"),
            entry(
                2,
                1,
                ChatEvent::Text {
                    reply: "r".into(),
                    text: "kept".into(),
                },
            ),
            you(3, 2, 2, "take this out"),
            entry(
                4,
                2,
                ChatEvent::Text {
                    reply: "r".into(),
                    text: "gone".into(),
                },
            ),
            entry(
                5,
                3,
                ChatEvent::WentBack {
                    to: Uuid::from_u128(2),
                },
            ),
            you(6, 3, 3, "instead"),
            entry(7, 3, ChatEvent::Tool(tool("t9"))),
            entry(
                8,
                3,
                ChatEvent::ToolUpdate {
                    id: "t9".into(),
                    title: None,
                    status: Some(ToolStatus::Failed),
                    output: None,
                    exit_code: Some(1),
                    changes: Vec::new(),
                    images: Vec::new(),
                },
            ),
        ];
        let text = retell(&entries, OPENING_LIMIT);
        assert!(
            text.contains("keep this") && text.contains("instead"),
            "{text}"
        );
        assert!(
            !text.contains("take this out") && !text.contains("gone"),
            "{text}"
        );
        assert!(text.contains("- Run tests (failed)"), "{text}");
    }

    #[test]
    fn retell_never_tells_a_form_secret() {
        let entries = vec![
            you(1, 1, 1, "sign me in"),
            entry(
                2,
                1,
                ChatEvent::Replied {
                    question: "q".into(),
                    answers: Some(vec![("Key".into(), "••••••".into())]),
                },
            ),
            entry(
                3,
                1,
                ChatEvent::Text {
                    reply: "r".into(),
                    text: "in".into(),
                },
            ),
        ];
        let text = retell(&entries, OPENING_LIMIT);
        assert!(!text.contains("••••••"), "{text}");
        assert!(text.contains("sign me in"), "{text}");
    }

    #[test]
    fn retell_fits_the_limit_keeping_first_and_newest() {
        let big = "x".repeat(400);
        let mut entries = vec![you(1, 1, 1, "the first ask")];
        let mut seq = 1;
        for turn in 2..40u64 {
            seq += 1;
            entries.push(you(seq, turn, turn as u128, &format!("ask {turn} {big}")));
            seq += 1;
            entries.push(entry(
                seq,
                turn,
                ChatEvent::Text {
                    reply: "r".into(),
                    text: format!("answer {turn}"),
                },
            ));
        }
        let text = retell(&entries, 2_000);
        assert!(chars(&text) <= 2_000, "{}", chars(&text));
        assert!(text.contains("the first ask"), "{text}");
        assert!(text.contains("answer 39"), "{text}");
        assert!(text.contains(LEFT_OUT), "{text}");

        // What it says was passed on is what is in it.
        let (told, passed) = tell_after(&entries, 0, 2_000, OPENING).unwrap();
        assert_eq!(told, text);
        assert_eq!(passed.messages as usize, told.matches("User: ").count());
        assert_eq!(passed.messages + passed.left_out, 39);
        assert!(passed.left_out > 0 && !passed.cut, "{passed:?}");
    }

    #[test]
    fn only_what_came_after_is_told_to_one_that_knows_the_rest() {
        let said = |seq, turn, text: &str| entry(seq, turn, ChatEvent::Text { reply: "r".into(), text: text.into() });
        let entries = vec![
            you(1, 1, 1, "old ask"),
            said(2, 1, "old answer"),
            entry(3, 1, ChatEvent::Plan { text: "the plan".into() }),
            you(4, 2, 2, "new ask"),
            said(5, 2, "new answer"),
        ];
        let (text, passed) = tell_after(&entries, 3, OPENING_LIMIT, RETURNING).unwrap();
        assert!(text.starts_with(RETURNING) && !text.contains("old a"), "{text}");
        assert!(text.contains("new ask") && text.contains("new answer"), "{text}");
        assert!(text.contains("the plan"), "what stands is always told: {text}");
        let all = Passed { messages: 1, replies: 1, plan: true, ..Passed::default() };
        assert_eq!(passed, all);
        assert_eq!(tell_after(&entries, 5, OPENING_LIMIT, RETURNING), None);
    }

    #[test]
    fn a_very_long_first_turn_never_pushes_out_the_newest() {
        let said = |seq, turn, text: String| entry(seq, turn, ChatEvent::Text { reply: "r".into(), text });
        let first = vec![you(1, 1, 1, "the first ask"), said(2, 1, format!("{} the end of one", "x".repeat(9_000)))];
        let alone = retell(&first, 2_000);
        assert!(chars(&alone) <= 2_000);
        assert!(alone.contains("the first ask") && alone.contains("the end of one"), "{alone}");

        let mut both = first;
        both.push(you(3, 2, 2, "the newest ask"));
        both.push(entry(
            4,
            2,
            ChatEvent::Replied {
                question: "q".into(),
                answers: Some(vec![("Which font?".into(), "Inter".into())]),
            },
        ));
        both.push(said(5, 2, "the newest answer".into()));
        let text = retell(&both, 2_000);
        assert!(chars(&text) <= 2_000);
        for kept in ["the first ask", LEFT_OUT, "the newest ask", "\"Which font?\": Inter", "the newest answer"] {
            assert!(text.contains(kept), "{kept}: {text}");
        }
    }
}
