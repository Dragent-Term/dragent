//! A question form, a plan, and subagents at work, for the chat tab's scenes.

use dragent_host::chat::{
    ChatEvent, Choice, Field, FieldOption, Form, Job, JobKind, JobState, Member, Phase, Question,
    TaskItem, Tool,
};
use uuid::Uuid;

use super::chat_rows::{command, read, tool, Log};

const YOU: Uuid = Uuid::from_u128(1);

pub(super) fn form() -> Log {
    let mut log = Log::new();
    log.you(YOU, "Add a way to export the report", &[]);
    log.tool(read("r1", "src/report/report.ts")).done("r1", "", None);
    log.say("p1", "The report is built in one place, so any format can start from there. Two things to settle first.");
    let option = |label: &str, about: &str| FieldOption {
        value: label.into(),
        label: label.into(),
        about: about.into(),
    };
    let field = |title: &str, question: &str, options| Field {
        id: question.into(),
        title: title.into(),
        question: question.into(),
        options,
        other: true,
        required: true,
        ..Field::default()
    };
    let formats = vec![
        option("PDF", "One file that looks the same everywhere"),
        option("Spreadsheet", "Opens in Excel and Google Sheets"),
        option("Web page", "A link to share"),
    ];
    let places = vec![option("In the report’s menu", ""), option("As a button", "")];
    let form = Form {
        fields: vec![
            field("Format", "Which format should come first?", formats),
            field("Place", "Where should people find it?", places),
        ],
        ..Form::default()
    };
    let asked = tool("q", "AskUserQuestion", "other", serde_json::json!({}));
    let question = Question { id: "q1".into(), tool: Some(asked), choices: Vec::new(), form: Some(form) };
    log.after(1, ChatEvent::Asked(question));
    log
}

const PLAN: &str = "## Export the report\n\n1. Add `exportReport(format)` beside `buildReport`\n2. Write the spreadsheet with the library the invoices use\n3. Put **Export** in the report’s menu\n\nThe page itself stays as it is. I’ll add a test for an empty report.";

pub(super) fn plan() -> Log {
    let mut log = Log::new();
    log.you(YOU, "Plan the export before you change anything", &[]);
    log.tool(read("r1", "src/report/report.ts")).done("r1", "", None);
    let asked = tool("p", "ExitPlanMode", "other", serde_json::json!({ "plan": PLAN }));
    let choice = |id: &str, name: &str, kind: &str| Choice {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    };
    let choices = vec![
        choice("allow", "Approve", "allow_once"),
        choice("approve_edits", "Approve and accept edits", "allow_always"),
        choice("keep_planning", "Keep planning", "reject_once"),
    ];
    log.after(1, ChatEvent::Asked(Question { id: "q1".into(), tool: Some(asked), choices, form: None }));
    log
}

fn agent(id: &str, what: &str, role: &str, prompt: &str) -> Tool {
    let input = serde_json::json!({ "description": what, "subagent_type": role, "prompt": prompt });
    tool(id, "Task", "think", input)
}

fn job(log: &mut Log, id: &str, call: Option<&str>, title: &str, doing: Option<&str>, state: JobState) {
    let started_ms = log.entries.last().map_or(0, |entry| entry.at_ms);
    log.after(
        1,
        ChatEvent::Job(Job {
            id: id.into(),
            call: call.map(str::to_string),
            kind: if call.is_some_and(|call| call != "b1c") { JobKind::Agent } else { JobKind::Command },
            title: title.into(),
            doing: doing.map(str::to_string),
            role: None,
            model: call.map(|_| "Haiku 5.5".into()),
            tokens: 18_400,
            steps: 6,
            background: true,
            state,
            started_ms,
            ended_ms: None,
            summary: None,
            phases: Vec::new(),
        }),
    );
}

pub(super) fn agents() -> Log {
    let mut log = Log::new();
    log.you(YOU, "Why is the first page slow? Look at the server and the page at the same time.", &[]);
    log.say("p0", "I’ll have one agent look at each side.");
    log.tool(agent("a1", "Measure the server’s answers", "Explore", "Find which requests of the first page take longest on the server. Report the three slowest with their times."));
    log.tool(agent("a2", "Check what the page loads", "Explore", "List what the first page loads and in which order."));
    job(&mut log, "j2", Some("a2"), "Check what the page loads", None, JobState::Running);
    let inside = |mut tool: Tool| {
        tool.parent = Some("a1".into());
        tool
    };
    log.tool(inside(read("r1", "server/routes/home.ts"))).done("r1", "", None);
    let words = |call: &str, text: &str| ChatEvent::SubagentText { call: call.into(), text: text.into() };
    log.after(2, words("a1", "The home route asks the database **four times**, one after another. I’m timing each of them."));
    log.tool(inside(command("c1", "pnpm bench home")));
    job(&mut log, "j1", Some("a1"), "Measure the server’s answers", Some("Running pnpm bench home"), JobState::Running);
    log.after(3, words("a2", "Three scripts are loaded before the first words."));
    job(&mut log, "j2", Some("a2"), "Check what the page loads", None, JobState::Done);
    log.done("a2", "", None);
    for (call, what, doing) in [
        ("a3", "Read how the pictures are stored and which sizes are asked for", "Reading server/images/store.ts"),
        ("a4", "Compare with last week’s numbers", "Running pnpm bench compare --since last-week"),
        ("a5", "Look for the same question asked twice", "Searching for “db.query” in server"),
    ] {
        log.tool(agent(call, what, "Explore", "Look, and report."));
        job(&mut log, &format!("job-{call}"), Some(call), what, Some(doing), JobState::Running);
    }
    let item = |text: &str, status: &str| TaskItem { text: text.into(), status: status.into() };
    log.after(
        1,
        ChatEvent::Tasks {
            items: vec![
                item("Find what is slow", "in_progress"),
                item("Ask the database once", "pending"),
                item("Load the scripts later", "pending"),
            ],
        },
    );
    log.tool(command("b1c", "pnpm dev"));
    log.done("b1c", "$ next dev\n   \u{1b}[1mNext.js\u{1b}[0m 16.1\n   - Local: http://localhost:3000\n\n \u{1b}[32m✓\u{1b}[0m Ready in 1.4s\n GET / 200 in 312ms\n GET /tour 200 in 48ms\n", None);
    job(&mut log, "b1", Some("b1c"), "pnpm dev", None, JobState::Running);
    log
}

pub(super) fn workflow() -> Log {
    let mut log = Log::new();
    log.you(YOU, "Review the last change with several agents.", &[]);
    log.say("p0", "I’ll split it up and check every finding.");
    let input = serde_json::json!({ "name": "review-change" });
    log.tool(tool("w1", "Workflow", "other", input));
    let member = |name: &str, state: Option<JobState>, said: Option<&str>| Member {
        name: name.into(),
        state,
        model: Some("Haiku 5.5".into()),
        tokens: if state.is_some() { 12_300 } else { 0 },
        said: said.map(str::to_string),
    };
    let find = vec![
        member("Correctness", Some(JobState::Done), Some("Two places forget to close the file.")),
        member("Speed", Some(JobState::Running), None),
        member("Tests", Some(JobState::Failed), None),
    ];
    let check = vec![member("Check the findings", None, None)];
    let started_ms = log.entries.last().map_or(0, |entry| entry.at_ms);
    log.after(
        42,
        ChatEvent::Job(Job {
            id: "w".into(),
            call: Some("w1".into()),
            kind: JobKind::Workflow,
            title: "Review the last change".into(),
            doing: Some("Find: Speed".into()),
            role: Some("review-change".into()),
            model: None,
            tokens: 36_900,
            steps: 14,
            background: true,
            state: JobState::Running,
            started_ms,
            ended_ms: None,
            summary: None,
            phases: vec![
                Phase { title: "Find".into(), agents: find },
                Phase { title: "Check".into(), agents: check },
            ],
        }),
    );
    log
}
