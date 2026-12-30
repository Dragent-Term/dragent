//! An agent chat's rows with a made-up conversation, one state per scene.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use dragent_host::agent_transcript::Row;
use dragent_host::chat::{
    ChatEvent, Choice, Entry, FileChange, Question, Tool, ToolStatus, TurnEnd,
};
use uuid::Uuid;
use warpui::elements::{Align, ConstrainedBox, Container, Element, Empty};

use super::Preview;
use crate::chat::ask_card;
use crate::chat::from_events::{Conversation, Pending};
use crate::chat::layout::{self, YouNote};
use crate::chat::steps;
use crate::chat::view::{self as chat_view, ChatView};
use crate::theme::Theme;

const YOU: Uuid = Uuid::from_u128(1);
const ASKED: &str = "The product tour skips step 3 when the sidebar is closed. Find out why and fix it, then run the tour tests.";

pub(super) struct Log {
    pub(super) entries: Vec<Entry>,
    at: i64,
    pub(super) turn: u64,
}

impl Log {
    pub(super) fn new() -> Self {
        // 3:05 PM on an ordinary day.
        Log {
            entries: Vec::new(),
            at: 1_766_415_900_000,
            turn: 1,
        }
    }

    pub(super) fn after(&mut self, seconds: i64, event: ChatEvent) -> &mut Self {
        self.at += seconds * 1_000;
        self.entries.push(Entry {
            seq: self.entries.len() as u64 + 1,
            at_ms: self.at,
            turn: self.turn,
            event,
        });
        self
    }

    pub(super) fn you(&mut self, id: Uuid, text: &str, files: &[&str]) -> &mut Self {
        let files = files.iter().map(PathBuf::from).collect();
        self.after(
            1,
            ChatEvent::You {
                id,
                text: text.into(),
                files,
                steered: false,
                from: None,
            },
        )
        .after(0, ChatEvent::TurnStarted)
    }

    pub(super) fn say(&mut self, reply: &str, text: &str) -> &mut Self {
        self.after(
            3,
            ChatEvent::Text {
                reply: reply.into(),
                text: text.into(),
            },
        )
    }

    pub(super) fn tool(&mut self, tool: Tool) -> &mut Self {
        self.after(2, ChatEvent::Tool(tool))
    }

    pub(super) fn done(&mut self, id: &str, output: &str, exit: Option<i32>) -> &mut Self {
        let status = match exit {
            Some(code) if code != 0 => ToolStatus::Failed,
            _ => ToolStatus::Done,
        };
        self.update(id, Some(status), output, exit)
    }

    fn update(
        &mut self,
        id: &str,
        status: Option<ToolStatus>,
        output: &str,
        exit_code: Option<i32>,
    ) -> &mut Self {
        self.after(
            2,
            ChatEvent::ToolUpdate {
                id: id.into(),
                title: None,
                status,
                output: (!output.is_empty()).then(|| output.into()),
                exit_code,
                changes: Vec::new(),
                images: Vec::new(),
            },
        )
    }
}

pub(super) fn tool(id: &str, name: &str, kind: &str, input: serde_json::Value) -> Tool {
    Tool {
        id: id.into(),
        title: String::new(),
        kind: kind.into(),
        status: ToolStatus::Running,
        name: name.into(),
        files: Vec::new(),
        changes: Vec::new(),
        parent: None,
        input: Some(input),
    }
}

pub(super) fn read(id: &str, path: &str) -> Tool {
    tool(id, "Read", "read", serde_json::json!({ "file_path": path }))
}

pub(super) fn command(id: &str, command: &str) -> Tool {
    tool(
        id,
        "Bash",
        "execute",
        serde_json::json!({ "command": command }),
    )
}

fn tour_diff() -> &'static str {
    "--- a/src/tour/tour.ts\n+++ b/src/tour/tour.ts\n@@ -18,9 +18,12 @@ export function steps(app: App) {\n   return [\n     { target: 'new-tab', text: 'Open a tab' },\n     { target: 'pane', text: 'Split it' },\n-    { target: 'sidebar', text: 'Your files' },\n+    {\n+      target: 'sidebar',\n+      text: 'Your files',\n+      before: () => app.sidebar.open(),\n+    },\n     { target: 'composer', text: 'Ask anything' },\n   ];\n }\n@@ -41,4 +44,4 @@ export function visible(step: Step) {\n export function visible(step: Step) {\n-  return document.querySelector(step.target) !== null;\n+  return step.before !== undefined || find(step.target) !== null;\n }\n \n"
}

fn edit(id: &str, path: &str, diff: &str) -> Tool {
    let mut tool = tool(id, "Edit", "edit", serde_json::json!({ "file_path": path }));
    tool.changes = vec![FileChange {
        path: path.into(),
        diff: diff.into(),
    }];
    tool
}

/// The turn up to the edits.
fn work(log: &mut Log) {
    log.you(YOU, ASKED, &[]);
    log.after(
        2,
        ChatEvent::Thought {
            text: "**Looking for how the tour picks its steps**\nSteps with no target on screen are probably dropped.".into(),
        },
    );
    log.tool(read("r1", "src/tour/tour.ts"))
        .done("r1", "", None);
    log.tool(read("r2", "src/tour/tour-anchor.ts"))
        .done("r2", "", None);
    log.tool(read("r3", "src/sidebar/sidebar.ts"))
        .done("r3", "", None);
    let search = |id: &str, pattern: &str| {
        tool(
            id,
            "Grep",
            "search",
            serde_json::json!({ "pattern": pattern }),
        )
    };
    log.tool(search("s1", "anchor")).done("s1", "", None);
    log.tool(search("s2", "sidebar.open")).done("s2", "", None);
    log.say("p1", "The tour drops any step whose target isn’t on screen, and step 3 points at the sidebar. With the sidebar closed there is nothing to point at, so the step disappears without a word.");
}

fn edits(log: &mut Log) {
    log.tool(edit("e1", "src/tour/tour.ts", tour_diff()))
        .done("e1", "", None);
    log.tool(edit(
        "e2",
        "src/tour/tour-anchor.ts",
        "@@ -4,3 +4,4 @@\n export function find(name: string) {\n-  return document.querySelector(name);\n+  const hit = document.querySelector(name);\n+  return hit ?? null;\n }\n",
    ))
    .done("e2", "", None);
}

const PASSED: &str = "> acme-web@1.4.0 test\n> vitest run tour\n\n \u{1b}[32m✓\u{1b}[0m step 1 points at the new tab button\n \u{1b}[32m✓\u{1b}[0m step 2 points at the pane\n \u{1b}[32m✓\u{1b}[0m step 3 opens the sidebar when it is closed\n \u{1b}[32m✓\u{1b}[0m step 4 points at the message box\n\n  Tests  \u{1b}[32m14 passed\u{1b}[0m (14)\n";

const ANSWER: &str = "Fixed. Step 3 now opens the sidebar before pointing at it, and closes it again afterwards if it was closed. All 14 tour tests pass, including a new one for this case.";

/// A message with a comment on a file's lines, and an edit in answer.
pub(super) fn commented() -> Log {
    let mut log = Log::new();
    let comment = crate::chat::line_comment::LineComment {
        path: "src/tour/tour.ts".into(),
        lines: Some((18, 21)),
        code: "return [\n  { target: 'new-tab', text: 'Open a tab' },\n  { target: 'pane', text: 'Split it' },\n  { target: 'sidebar', text: 'Your files' },".into(),
        text: "The sidebar has to be open for this step.".into(),
        ..Default::default()
    };
    let asked = crate::chat::composer::quotes::joined(&[comment.to_words()], "Can you fix this one first?");
    log.you(YOU, &asked, &[]);
    log.tool(edit("e1", "src/tour/tour.ts", tour_diff())).done("e1", "", None);
    log
}

/// A reply with questions to click, and the message that answers them.
pub(super) fn asks(answered: bool) -> Log {
    let mut log = Log::new();
    log.you(YOU, "Improve the design of my site.", &[]);
    log.say("q1", "Two things before I start.\n\n```dragent\n{\"type\":\"choices\",\"question\":\"Which vibe fits you best?\",\"options\":[{\"label\":\"Calm and minimal\",\"note\":\"Lots of space, one accent colour, quiet type.\"},{\"label\":\"Vibe and playful\",\"note\":\"Bright colours, big type and small animations.\"},{\"label\":\"Dark and technical\",\"note\":\"Close to a code editor, for engineers.\"}]}\n```\n\n```dragent\n{\"type\":\"choices\",\"question\":\"What should the page show?\",\"many\":true,\"options\":[\"Selected work\",\"About me\",\"Writing\",\"Contact form\"]}\n```\n");
    log.after(9, ChatEvent::TurnEnded { end: TurnEnd::Finished });
    if answered {
        log.turn += 1;
        let quotes = ["Which vibe fits you best?\n\n**Answer:** Vibe and playful", "What should the page show?\n\n**Answer:** Selected work\n**Answer:** Writing"];
        log.you(Uuid::from_u128(31), &crate::chat::composer::quotes::joined(&quotes.map(String::from), "Keep my photo."), &[]);
        log.say("q2", "Playful it is. Starting with the front page.");
    }
    log
}

pub(super) fn finished() -> Log {
    let mut log = Log::new();
    work(&mut log);
    edits(&mut log);
    log.say("p2", "The step now opens the sidebar first, then points at it. I’m running the tour tests to check that.");
    log.tool(command("c1", "pnpm test tour"))
        .done("c1", PASSED, Some(0));
    log.say("p3", ANSWER);
    log.after(
        40,
        ChatEvent::TurnEnded {
            end: TurnEnd::Finished,
        },
    );
    log
}

pub(super) fn running() -> Log {
    let mut log = Log::new();
    work(&mut log);
    edits(&mut log);
    log.after(
        1,
        ChatEvent::You {
            id: Uuid::from_u128(2),
            text: "Also check it at a narrow window width".into(),
            files: Vec::new(),
            steered: true,
            from: None,
        },
    );
    log.say(
        "p2",
        "The step now opens the sidebar first. I’m running the tour tests to check that.",
    );
    log.tool(command("c1", "pnpm test tour"));
    let lines: String = (1..=9)
        .map(|n| format!(" ✓ step {n} points at its target\n"))
        .collect();
    log.update("c1", None, &lines, None);
    log
}

pub(super) fn failed() -> Log {
    let mut log = Log::new();
    work(&mut log);
    log.tool(command("c0", "pnpm test tour")).done(
        "c0",
        " \u{1b}[31m✗\u{1b}[0m step 3 opens the sidebar when it is closed\n   expected true, got false\n     at tour.test.ts:42:18\n\n  Tests  \u{1b}[31m1 failed\u{1b}[0m | 13 passed (14)\n",
        Some(1),
    );
    let refused = r#"{"code":"signed_out","message":"You're not signed in to Dragent. Open Dragent and sign in, then run this again.","ok":false,"status":"needs_auth"}"#;
    log.tool(tool("m1", "mcp__dragent__services", "other", serde_json::json!({})));
    log.update("m1", Some(ToolStatus::Failed), refused, None);
    let found = r#"{"title":"Tour skips step 3","state":"open","comments":4,"assigned":true}"#;
    log.tool(tool("m2", "mcp__github__get_issue", "other", serde_json::json!({ "number": 12 }))).done("m2", found, None);
    edits(&mut log);
    // What a service answers to a wrong key, JSON inside JSON.
    let answer = r#"{"error":{"message":"{\n  \"error\": {\n    \"code\": 400,\n    \"message\": \"API key not valid. Please pass a valid API key.\",\n    \"status\": \"INVALID_ARGUMENT\"\n  }\n}\n","code":400,"status":"Bad Request"}}"#;
    log.after(20, ChatEvent::TurnEnded { end: TurnEnd::Failed { reason: answer.into() } });
    log
}

fn question(id: &str, tool: Tool) -> ChatEvent {
    let choice = |id: &str, name: &str, kind: &str| Choice {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    };
    ChatEvent::Asked(Question {
        id: id.into(),
        tool: Some(tool),
        choices: vec![
            choice("no", "Don’t allow", "reject_once"),
            choice("yes", "Allow", "allow_once"),
            choice("chat", "Allow for this chat", "allow_always"),
        ],
        form: None,
    })
}

fn install() -> Tool {
    let mut tool = command("i1", "pnpm install --save-dev @testing-library/user-event");
    tool.status = ToolStatus::Waiting;
    tool.input = Some(serde_json::json!({
        "command": "pnpm install --save-dev @testing-library/user-event",
        "description": "Adds a package this project doesn’t have yet.",
    }));
    tool
}

fn told(id: &str, script: &str, purpose: &str) -> Tool {
    let mut tool = command(id, script);
    tool.input = Some(serde_json::json!({ "command": script, "description": purpose }));
    tool
}

/// Three commands at once, one of which has to be allowed first.
pub(super) fn approval() -> Log {
    let mut log = Log::new();
    work(&mut log);
    edits(&mut log);
    log.say("p2", "Next I’m checking the riskiest parts of the tour, with a few searches at the same time.");
    log.tool(install()).after(0, question("q1", install()));
    let long = "T=src/tour; grep -nE \"^  (private |public )?(async )?[a-zA-Z]+\\(\" $T/tour.ts; ls $T src/sidebar; cat src/sidebar/*.ts | head -330; for l in 10 20 30; do sed -n \"$l,$((l+70))p\" $T/tour-anchor.ts; done";
    log.tool(told("c5", long, "List the tour's functions")).done("c5", PASSED, Some(0));
    log.tool(told("c6", long, "Read the sidebar and its anchors")).done("c6", PASSED, Some(0));
    log.tool(command("c7", long)).done("c7", "No such file\n", Some(1));
    log
}

fn edit_approval() -> Log {
    let mut log = Log::new();
    work(&mut log);
    let mut asked = edit("e1", "src/tour/tour.ts", tour_diff());
    asked.status = ToolStatus::Waiting;
    log.tool(asked.clone()).after(0, question("q1", asked));
    log
}

fn answered() -> Log {
    let mut log = approval();
    log.after(
        8,
        ChatEvent::Answered {
            question: "q1".into(),
            choice: "yes".into(),
            name: "Allow".into(),
        },
    );
    log.done("i1", "+ @testing-library/user-event 14.6.1\n", Some(0));
    log.say("p3", ANSWER);
    log.after(
        12,
        ChatEvent::TurnEnded {
            end: TurnEnd::Finished,
        },
    );
    log
}

/// A chat of a few turns that was branched off another.
pub(super) fn several() -> Log {
    let mut log = Log::new();
    let turns = [
        ("What does the tour do on the first page?", "It opens with `welcome.ts`, then points at the sidebar. The **tour** has four steps."),
        ("Which step is skipped?", "Step 3: its target is inside the sidebar, which is closed at that point."),
    ];
    for (n, (asked, answer)) in turns.into_iter().enumerate() {
        log.you(Uuid::from_u128(20 + n as u128), asked, &[]);
        log.say(&format!("s{n}"), answer);
        log.after(9, ChatEvent::TurnEnded { end: TurnEnd::Finished });
        log.turn += 1;
    }
    log.turn -= 1;
    log.after(1, ChatEvent::Branched { title: "Shorten the tour".into() });
    log.turn += 1;
    log.after(86_400, ChatEvent::Notice { text: "Model set to Opus".into() });
    log.you(YOU, "Now make the tour open the sidebar first, and add a test for it.", &[]);
    log.say("s9", "The tour opens the sidebar before step 3 now.\n\n```ts\nsidebar.open();\nawait tour.next();\n```\n\nI added a test for the closed sidebar.");
    log.after(20, ChatEvent::TurnEnded { end: TurnEnd::Finished });
    log.after(1, ChatEvent::Suggested { text: "Run the whole test suite".into() });
    log
}

fn messages() -> Log {
    let mut log = Log::new();
    let long = "Here is what I **need** from this pass:\n\n- keep the tour at four steps\n- open the sidebar for step 3\n- close it again afterwards\n\nThis is how it looks today:\n\n```ts\nexport function visible(step: Step) {\n  return document.querySelector(step.target) !== null;\n}\n```\n\nThen run the tests and tell me what changed. Please also note anything else you find that looks off, even if it isn’t part of this.";
    log.you(
        YOU,
        long,
        &["shot.png", "tour-spec.pdf", "src/tour/tour.ts"],
    );
    log.say("p1", "I’ll start with the tour’s step list.");
    log.after(
        2,
        ChatEvent::Changed {
            what: "model".into(),
            value: "gpt-5-codex".into(),
        },
    );
    log.after(
        5,
        ChatEvent::TurnEnded {
            end: TurnEnd::Interrupted {
                reason: "The conversation is saved, and so are its file changes. Continue picks up the same session.".into(),
            },
        },
    );
    log
}

/// A terminal agent's transcript, drawn the way the quick chat draws it.
fn quick(view: &ChatView<'_>) -> Box<dyn Element> {
    let row = |id: &str, role: &'static str, tool: Option<&str>, text: &str| {
        let mut row = Row::new(id.into(), role, text.into());
        row.tool = tool.map(str::to_string);
        row
    };
    let mut edit = row("5", "tool", Some("Edit"), "src/tour/tour.ts");
    edit.path = Some("src/tour/tour.ts".into());
    (edit.added, edit.removed) = (Some(6), Some(2));
    let mut failed = row("6", "tool", Some("Bash"), "pnpm test tour");
    failed.error = true;
    let asked = "Now use `before` in <Tour> and:\n- keep four steps\n- add a test";
    let rows = [
        row("1", "user", None, "The tour skips step 3.\nCan you look?"),
        row("2", "tool", Some("Read"), "src/tour/tour.ts"),
        row("3", "tool", Some("Grep"), "anchor"),
        row(
            "4",
            "assistant",
            None,
            "Step 3 points at the closed sidebar.",
        ),
        edit,
        failed,
        row("7", "tool", Some("Bash"), "pnpm test tour --run"),
        row("8", "assistant", None, "Both pass now."),
        row("9", "user", None, asked),
    ];
    let entries = steps::entries_from_rows(&rows, false);
    let lines = layout::layout(&entries, false, false);
    chat_view::render(&lines, view, &|_: &()| Empty::new().finish())
}

impl Preview {
    pub(super) fn chat_rows_preview(&self, state: &str, dark: bool) -> Box<dyn Element> {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let log = match state {
            "running" => running(),
            "failed" => failed(),
            "approval" => approval(),
            "edit_approval" => edit_approval(),
            "answered" => answered(),
            "messages" => messages(),
            _ => finished(),
        };
        let mut chat = Conversation::from_entries("Codex", &log.entries);
        if state == "messages" {
            let pending = |id, text: &str, note| Pending {
                id: Uuid::from_u128(id),
                text: text.into(),
                files: Vec::new(),
                note,
                at_ms: log.at,
            };
            chat.set_pending(&[
                pending(3, "Then update the changelog", YouNote::Queued),
                pending(
                    4,
                    "And bump the version",
                    YouNote::Failed("the agent isn’t running".into()),
                ),
            ]);
        }
        let mut open = HashSet::new();
        if state == "open" {
            open.insert(format!("clock:{YOU}"));
            open.insert("chat-run:run:think:3".to_string());
            open.insert("chat-run:run:tool:e1".to_string());
            open.insert("chat-step:tool:e1".to_string());
            open.insert("chat-step:tool:c1".to_string());
        }
        if state == "failed" {
            open.insert("chat-run:run:tool:c0".to_string());
            open.insert("chat-step:tool:m1".to_string());
            open.insert("chat-step:tool:m2".to_string());
        }
        if state == "approval" {
            open.insert("chat-run:run:tool:c5".to_string());
            open.insert("chat-step:tool:c6".to_string());
        }
        let shimmers = RefCell::new(HashMap::new());
        let diagrams = RefCell::new(HashMap::new());
        let width = 736.0;
        let context = crate::terminal::render::BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.hovers,
            shimmer_states: &shimmers,
            diagram_states: &diagrams,
            content_width_px: width,
            theme,
            mono: self.code,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: None,
            fixing: None,
        };
        let view = ChatView {
            ctx: &context,
            theme,
            ui: self.ui,
            mono: self.code,
            now_ms: log.at + 7_000,
            open: &open,
            you_extras: None,
        };
        let lines = chat.lines(&open, true);
        let body = if state == "quick" {
            quick(&view)
        } else {
            ask_card::render(&chat, &lines, &view, Rc::new(|_, _| {}))
        };
        let body = ConstrainedBox::new(body).with_width(width).finish();
        Container::new(Align::new(body).top_center().finish())
            .with_vertical_padding(16.0)
            .with_background_color(theme.content_background())
            .finish()
    }
}
