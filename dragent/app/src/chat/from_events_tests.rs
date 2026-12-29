use super::*;
use dragent_host::chat::Choice;

struct Log {
    seq: u64,
    turn: u64,
    chat: Conversation,
}

impl Log {
    fn new() -> Self {
        Log {
            seq: 0,
            turn: 1,
            chat: Conversation::new("Codex"),
        }
    }

    fn at(&mut self, ms: i64, event: ChatEvent) -> &mut Self {
        self.seq += 1;
        self.chat.apply(&Event {
            seq: self.seq,
            at_ms: ms,
            turn: self.turn,
            event,
        });
        self
    }

    fn push(&mut self, event: ChatEvent) -> &mut Self {
        let ms = self.seq as i64 * 1_000 + 1_000;
        self.at(ms, event)
    }

    fn you(&mut self, text: &str) -> &mut Self {
        self.push(ChatEvent::You {
            id: Uuid::new_v4(),
            text: text.into(),
            files: vec![],
            steered: false,
            from: None,
        });
        self.push(ChatEvent::TurnStarted)
    }

    fn say(&mut self, reply: &str, text: &str) -> &mut Self {
        self.push(ChatEvent::Text {
            reply: reply.into(),
            text: text.into(),
        })
    }

    fn lines(&self) -> Vec<Line<ChatCard>> {
        self.chat.lines(&HashSet::new(), true)
    }

    fn shape(&self) -> Vec<String> {
        shape(&self.lines())
    }
}

fn shape(lines: &[Line<ChatCard>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| match line {
            Line::You { note, .. } => match note {
                Some(YouNote::Steered) => "steered".into(),
                _ => "you".into(),
            },
            Line::Clock { .. } => "clock".into(),
            Line::Woke { .. } => "woke".into(),
            Line::Reply { text, .. } => format!("reply:{text}"),
            Line::Run { steps, .. } => format!("run({})", steps.len()),
            Line::Step { step, .. } => format!(
                "{}{}{}",
                step.verb.clone().unwrap_or_default(),
                step.file
                    .as_deref()
                    .map_or_else(|| format!(" {}", step.label), |f| format!(" {f}")),
                if step.failed {
                    "!"
                } else if step.running {
                    "…"
                } else {
                    ""
                }
            ),
            Line::Card { card, .. } => match card {
                ChatCard::Ask(_) => "ask".into(),
                ChatCard::Answered {
                    choice, subject, ..
                } => format!("answered:{choice}:{subject}"),
                ChatCard::Unanswered { .. } => "unanswered".into(),
                ChatCard::Note(note) => format!("note:{note}"),
                ChatCard::Divider(note) => note.clone(),
                ChatCard::Worker(worker) => format!("worker:{}", worker.task),
                ChatCard::TeamOver(over) => format!("over:{}", over.team),
                ChatCard::Tasks(_) => "tasks".into(),
                ChatCard::Replied(answers) => format!("replied:{answers:?}"),
                ChatCard::Plan(plan) => match &plan.said {
                    Some((said, _)) => format!("plan:{said}"),
                    None => format!("plan:open={}", plan.open),
                },
                ChatCard::Stopped { can_continue, .. } => format!("stopped:{can_continue}"),
                ChatCard::Limit { .. } => "limit".into(),
                ChatCard::HandedOver { agent, .. } => format!("handed-over:{agent}"),
                ChatCard::Page(page) => format!("page:{}", page.title),
                ChatCard::Pull(pull) => format!("pull:{}", pull.number),
            },
            Line::Changes { files, .. } => format!("changes({})", files.len()),
        })
        .collect()
}

fn tool(id: &str, name: &str, kind: &str, input: serde_json::Value) -> Tool {
    Tool {
        id: id.into(),
        title: String::new(),
        kind: kind.into(),
        status: ToolStatus::Running,
        name: name.into(),
        files: vec![],
        changes: vec![],
        parent: None,
        input: Some(input),
    }
}

fn command(id: &str, command: &str) -> Tool {
    tool(
        id,
        "shell",
        "execute",
        serde_json::json!({ "command": command }),
    )
}

fn update(id: &str, status: Option<ToolStatus>, output: Option<&str>) -> ChatEvent {
    ChatEvent::ToolUpdate {
        id: id.into(),
        title: None,
        status,
        output: output.map(str::to_string),
        exit_code: None,
        changes: vec![],
        images: vec![],
    }
}

fn change(path: &str) -> FileChange {
    FileChange {
        path: path.into(),
        diff: "@@ -1,1 +1,2 @@\n-a\n+b\n+c\n".into(),
    }
}

fn output_of(chat: &Conversation, id: &str) -> String {
    match chat.detail(id).map(|d| d.body) {
        Some(Body::Command { output, .. }) => output.text().to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn reply_pieces_join_and_a_finished_turn_folds_to_its_answer() {
    let mut log = Log::new();
    log.you("fix it").say("a", "Look").say("a", "ing.");
    log.push(ChatEvent::Tool(command("1", "ls")))
        .push(update("1", Some(ToolStatus::Done), None));
    log.say("b", "Fixed.");
    assert_eq!(
        log.shape(),
        ["you", "reply:Looking.", " ls", "reply:Fixed.", "clock"]
    );
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Finished,
    });
    assert_eq!(log.shape(), ["you", "clock", "reply:Fixed."]);
    assert!(!log.chat.turn_running());
}

#[test]
fn updates_land_on_their_tool_even_before_it_or_after_others() {
    let mut log = Log::new();
    log.you("go").push(update("2", None, Some("early ")));
    log.push(ChatEvent::Tool(command("1", "one")))
        .push(ChatEvent::Tool(command("2", "two")));
    log.push(update("1", None, Some("first"))).push(update(
        "2",
        Some(ToolStatus::Done),
        Some("late"),
    ));
    log.push(update("1", Some(ToolStatus::Failed), Some(" line")));
    assert_eq!(output_of(&log.chat, "tool:1"), "first line");
    assert_eq!(output_of(&log.chat, "tool:2"), "early late");
    assert_eq!(log.chat.printed_by("2"), Some("early late"));
    assert_eq!(log.chat.printed_by("3"), None);
    // A late "running" doesn't undo the end.
    log.push(update("1", Some(ToolStatus::Running), None));
    assert_eq!(log.shape(), ["you", "run(2)", "clock"]);
    // A resent entry counts once.
    let seq = log.seq;
    log.chat.apply(&Event {
        seq,
        at_ms: 0,
        turn: 1,
        event: update("1", None, Some("again")),
    });
    assert_eq!(output_of(&log.chat, "tool:1"), "first line");
    assert!(log
        .chat
        .detail("tool:1")
        .is_some_and(|d| d.took_ms.is_some()));
}

#[test]
fn an_edit_of_two_files_is_two_steps_and_lists_both() {
    let mut log = Log::new();
    log.you("go").push(ChatEvent::Tool(tool(
        "1",
        "apply_patch",
        "edit",
        serde_json::json!({}),
    )));
    log.say("a", "Done.");
    log.push(ChatEvent::ToolUpdate {
        id: "1".into(),
        title: None,
        status: Some(ToolStatus::Done),
        output: None,
        exit_code: None,
        changes: vec![change("/x/a.ts"), change("/x/b.ts")],
        images: vec![],
    });
    assert_eq!(log.shape(), ["you", "run(2)", "reply:Done.", "clock"]);
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Finished,
    });
    assert_eq!(log.shape(), ["you", "clock", "reply:Done.", "changes(2)"]);
    assert!(matches!(
        log.chat.detail("tool:1#1").map(|d| d.body),
        Some(Body::Diff {
            path: "/x/b.ts",
            ..
        })
    ));
}

#[test]
fn an_interrupted_turn_keeps_its_work_and_offers_to_continue() {
    let mut log = Log::new();
    log.you("go").push(ChatEvent::Tool(command("1", "sleep")));
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Interrupted {
            reason: "The computer restarted.".into(),
        },
    });
    assert_eq!(log.shape(), ["you", " sleep", "stopped:true"]);
}

#[test]
fn a_steered_message_stays_in_its_turn() {
    let mut log = Log::new();
    log.you("go").push(ChatEvent::Tool(command("1", "one")));
    log.push(ChatEvent::You {
        id: Uuid::new_v4(),
        text: "also".into(),
        files: vec![],
        steered: true,
        from: None,
    });
    log.say("a", "Both done.").push(ChatEvent::TurnEnded {
        end: TurnEnd::Finished,
    });
    assert_eq!(log.shape(), ["you", "clock", "steered", "reply:Both done."]);
}

#[test]
fn a_subagents_steps_stay_with_it() {
    let mut log = Log::new();
    log.you("go").push(ChatEvent::Tool(tool(
        "p",
        "Task",
        "other",
        serde_json::json!({"description": "Find the steps"}),
    )));
    let mut child = command("c", "rg step");
    child.parent = Some("p".into());
    log.push(ChatEvent::Tool(child))
        .push(update("c", Some(ToolStatus::Done), Some("9 found")));
    assert_eq!(log.shape(), ["you", " Find the steps…", "clock"]);
    let Some(Body::Agent { children, .. }) = log.chat.detail("tool:p").map(|d| d.body) else {
        panic!()
    };
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].label, "rg step");
    assert_eq!(output_of(&log.chat, &children[0].id), "9 found");
}

fn question(tool: Tool) -> ChatEvent {
    let choice = |id: &str, name: &str, kind: &str| Choice {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    };
    ChatEvent::Asked(Question {
        id: "q".into(),
        tool: Some(tool),
        choices: vec![
            choice("no", "Don’t allow", "reject_once"),
            choice("yes", "Allow", "allow_once"),
        ],
        form: None,
    })
}

#[test]
fn a_question_stays_last_until_answered_then_its_tool_shows() {
    let mut log = Log::new();
    let mut install = command("1", "pnpm install");
    install.status = ToolStatus::Waiting;
    log.you("go")
        .push(ChatEvent::Tool(install.clone()))
        .push(question(install));
    assert_eq!(log.shape(), ["you", "ask"]);
    assert_eq!(
        log.chat.pending_question().map(|q| q.id.as_str()),
        Some("q")
    );
    // What goes on beside it stays over it.
    log.push(ChatEvent::Tool(command("2", "pnpm lint")));
    log.push(update("2", Some(ToolStatus::Done), None));
    assert_eq!(log.shape(), ["you", " pnpm lint", "ask"]);
    log.push(ChatEvent::Answered {
        question: "q".into(),
        choice: "yes".into(),
        name: "Allow".into(),
    });
    assert_eq!(
        log.shape(),
        [
            "you",
            "run(2)",
            "clock"
        ]
    );
    log.push(update("1", Some(ToolStatus::Done), None))
        .say("a", "Installed.");
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Finished,
    });
    assert_eq!(
        log.shape(),
        [
            "you",
            "clock",
            "reply:Installed."
        ]
    );
}

#[test]
fn a_question_left_open_at_the_end_says_so() {
    let mut log = Log::new();
    log.you("go").push(question(command("1", "rm -rf build")));
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Stopped,
    });
    assert_eq!(
        log.shape(),
        ["you", "unanswered", "note:You stopped this turn."]
    );
    assert!(log.chat.pending_question().is_none());
}

#[test]
fn a_thought_grows_then_settles_and_unknown_tools_still_show() {
    let mut log = Log::new();
    log.you("go")
        .push(ChatEvent::Thought {
            text: "**Checking the".into(),
        })
        .push(ChatEvent::Thought {
            text: " tour**\nmore".into(),
        });
    let Some(Line::Step { step, .. }) = log.lines().into_iter().nth(1) else {
        panic!()
    };
    assert_eq!(
        (step.label.as_str(), step.running),
        ("Checking the tour", true)
    );
    log.push(ChatEvent::Tool(tool(
        "1",
        "Frobnicate",
        "mystery",
        serde_json::Value::Null,
    )));
    let Some(Line::Run { steps, .. }) = log.lines().into_iter().nth(1) else {
        panic!()
    };
    assert!(!steps[0].running);
    assert_eq!(steps[1].label, "Frobnicate");
}

#[test]
fn a_message_on_its_way_is_replaced_by_its_saved_self() {
    let mut log = Log::new();
    let id = Uuid::new_v4();
    let pending = Pending {
        id,
        text: "hi".into(),
        files: vec!["/a.png".into()],
        note: YouNote::Sending,
        at_ms: 1,
    };
    log.chat.set_pending(std::slice::from_ref(&pending));
    assert_eq!(log.shape(), ["you", "clock"]);
    assert_eq!(log.chat.files(&id.to_string()).len(), 1);
    log.push(ChatEvent::You {
        id,
        text: "hi".into(),
        files: vec!["/a.png".into()],
        steered: false,
        from: None,
    });
    assert_eq!(log.shape(), ["you"]);
    log.chat.set_pending(std::slice::from_ref(&pending));
    assert_eq!(log.shape(), ["you"]);
    assert_eq!(log.chat.files(&id.to_string()).len(), 1);
}

#[test]
fn a_late_end_of_an_older_turn_leaves_the_running_one() {
    let mut log = Log::new();
    log.you("one");
    log.turn = 2;
    log.you("two").say("a", "Working on it");
    log.turn = 1;
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Finished,
    });
    assert!(log.chat.turn_running());
}

#[test]
fn a_running_command_is_named_once() {
    let mut log = Log::new();
    log.you("go").push(ChatEvent::Tool(command("1", "pnpm test")));
    let now = |log: &Log| match log.lines().pop() {
        Some(Line::Clock { clock, .. }) => clock.now.is_some(),
        other => panic!("{other:?}"),
    };
    assert!(!now(&log));
    // Nor when the workers it started stand under it.
    let worker = crate::chat::workers::sample("t1", crate::chat::workers::Standing::Working, i64::MAX - 1, None);
    let crew = crate::chat::workers::Crew {
        team: "team-1".into(),
        running: true,
        done: 0,
        total: 1,
        messages: 0,
        workers: vec![worker],
        asks: Vec::new(),
        over: None,
    };
    let mut lines = log.chat.lines_with(&crate::chat::workers::entries(&[crew]), true, &Default::default(), true);
    assert!(matches!(lines.pop(), Some(Line::Clock { clock, .. }) if clock.now.is_none()));
    assert!(matches!(lines.pop(), Some(Line::Card { .. })));
    log.push(update("1", Some(ToolStatus::Done), None));
    assert!(now(&log), "it says what comes next");
}

#[test]
fn a_refused_command_leaves_only_what_you_chose() {
    let mut log = Log::new();
    let mut install = command("1", "pnpm install");
    install.status = ToolStatus::Waiting;
    log.you("go")
        .push(ChatEvent::Tool(install.clone()))
        .push(question(install));
    log.push(ChatEvent::Answered {
        question: "q".into(),
        choice: "no".into(),
        name: "Don’t allow".into(),
    });
    log.push(update("1", Some(ToolStatus::Failed), Some("refused")));
    assert_eq!(
        log.shape(),
        ["you", "answered:Don’t allow:pnpm install", "clock"]
    );
}

#[test]
fn a_command_never_answered_does_not_read_as_run() {
    let mut log = Log::new();
    let mut remove = command("1", "rm -rf build");
    remove.status = ToolStatus::Waiting;
    log.you("go")
        .push(ChatEvent::Tool(remove.clone()))
        .push(question(remove));
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Stopped,
    });
    assert_eq!(
        log.shape(),
        ["you", "unanswered", "note:You stopped this turn."]
    );
}

#[test]
fn only_the_latest_cut_off_turn_offers_to_continue() {
    let mut log = Log::new();
    log.you("go");
    log.push(ChatEvent::TurnEnded {
        end: TurnEnd::Interrupted {
            reason: "gone".into(),
        },
    });
    assert_eq!(log.shape(), ["you", "stopped:true"]);
    log.turn = 2;
    log.you("again");
    assert_eq!(log.shape()[1], "stopped:false");
}

#[test]
fn a_message_sent_while_a_turn_runs_waits_below_it() {
    let mut log = Log::new();
    log.you("go").say("a", "On it");
    let pending = Pending {
        id: Uuid::new_v4(),
        text: "and".into(),
        files: vec![],
        note: YouNote::Sending,
        at_ms: 1,
    };
    log.chat.set_pending(&[pending]);
    assert_eq!(log.shape(), ["you", "reply:On it", "clock", "you"]);
}

#[test]
fn going_back_takes_a_message_and_all_that_followed_out() {
    let mut chat = Log::new();
    chat.you("One").say("a", "First.").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    let id = |chat: &Log| match chat.chat.rows().last() {
        Some(Entry::You { id, .. }) => id.clone(),
        other => panic!("{other:?}"),
    };
    chat.turn += 1;
    chat.you("Two");
    let two = id(&chat);
    assert!(!chat.chat.can_go_back_to(&two), "its turn runs");
    chat.say("b", "Second.").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert!(chat.chat.can_go_back_to(&two));
    chat.push(ChatEvent::WentBack { to: Uuid::parse_str(&two).unwrap() });
    assert_eq!(chat.shape(), ["you", "clock", "reply:First."]);
    // The chat goes on from there.
    chat.turn += 1;
    chat.you("Two, better").say("c", "Third.").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert_eq!(chat.shape(), ["you", "clock", "reply:First.", "you", "clock", "reply:Third."]);
    // To a message older than the part of the log that is loaded: all of it goes.
    chat.push(ChatEvent::WentBack { to: Uuid::from_u128(999_999) });
    assert!(chat.chat.is_empty());
}

#[test]
fn a_branched_chat_says_where_it_came_from() {
    let mut chat = Log::new();
    chat.you("One").say("a", "First.").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    chat.push(ChatEvent::Branched { title: "The tour".into() });
    assert_eq!(chat.shape().last().map(String::as_str), Some("Branched from “The tour”"));
}

fn asks(id: &str, tool: Option<Tool>, form: Option<dragent_host::chat::Form>) -> ChatEvent {
    let choices = vec![Choice { id: "allow".into(), name: "Approve".into(), kind: "allow_once".into() }];
    ChatEvent::Asked(Question { id: id.into(), tool, choices, form })
}

#[test]
fn a_form_leaves_what_was_answered() {
    use dragent_host::chat::{Field, Form};
    let mut log = Log::new();
    let asking = tool("t", "AskUserQuestion", "other", serde_json::json!({}));
    let field = Field { id: "c".into(), title: "Colour".into(), ..Field::default() };
    let form = Form { fields: vec![field], ..Form::default() };
    log.you("Paint it").push(ChatEvent::Tool(asking.clone())).push(asks("q", Some(asking), Some(form)));
    assert_eq!(log.shape(), ["you", "ask"]);
    let answers = Some(vec![("Colour".to_string(), "Red".to_string())]);
    log.push(ChatEvent::Replied { question: "q".into(), answers });
    assert_eq!(log.shape(), ["you", "replied:[(\"Colour\", \"Red\")]", "clock"]);
    assert!(log.chat.pending_question().is_none());
}

#[test]
fn a_plan_stays_with_what_was_said_to_it() {
    let mut log = Log::new();
    let plan = tool("p", "ExitPlanMode", "other", serde_json::json!({"plan": "1. Look"}));
    log.you("Plan it").push(ChatEvent::Tool(plan.clone())).push(asks("q", Some(plan), None));
    log.push(ChatEvent::Answered { question: "q".into(), choice: "allow".into(), name: "Approve".into() });
    assert_eq!(log.shape(), ["you", "plan:Approve", "clock"]);
}

#[test]
fn a_proposed_plan_can_be_carried_out_until_something_is_said() {
    let mut log = Log::new();
    log.you("Plan it").push(ChatEvent::Plan { text: "1. Look".into() });
    log.push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert_eq!(log.shape().last().unwrap(), "plan:open=true");
    log.turn = 2;
    log.you("Something else");
    assert!(log.shape().contains(&"plan:open=false".to_string()));
}

#[test]
fn a_turn_nobody_asked_for_says_so_but_a_continued_one_does_not() {
    let mut log = Log::new();
    log.you("Build it").say("a", "Started").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    log.turn = 2;
    log.push(ChatEvent::TurnStarted).say("b", "It is built");
    assert_eq!(log.shape(), ["you", "clock", "reply:Started", "woke", "reply:It is built", "clock"]);
    let reason = String::new();
    log.push(ChatEvent::TurnEnded { end: TurnEnd::Interrupted { reason } });
    log.turn = 3;
    log.push(ChatEvent::TurnStarted).say("c", "Going on");
    assert_eq!(log.shape().iter().filter(|line| *line == "woke").count(), 1);
}

#[test]
fn tasks_leave_the_conversation_while_they_are_pinned() {
    let mut log = Log::new();
    let item = |status: &str| TaskItem { text: "Look".into(), status: status.into() };
    log.you("Go").push(ChatEvent::Tasks { items: vec![item("in_progress")] });
    assert_eq!(log.shape(), ["you", "clock"]);
    assert_eq!(log.chat.tasks_now().map(<[TaskItem]>::len), Some(1));
    log.push(ChatEvent::Tasks { items: vec![item("completed")] });
    assert_eq!(log.shape(), ["you", "tasks", "clock"]);
    assert!(log.chat.tasks_now().is_none());
}

#[test]
fn a_teams_message_starts_a_turn_but_is_not_yours() {
    let mut log = Log::new();
    let from_team = |steered| ChatEvent::You {
        id: Uuid::new_v4(),
        text: "Task t2: fix the login".into(),
        files: Vec::new(),
        steered,
        from: Some(dragent_host::chat::TEAM.into()),
    };
    log.push(from_team(false));
    log.push(ChatEvent::TurnStarted);
    log.push(from_team(true));
    let notes: Vec<_> = log
        .lines()
        .into_iter()
        .filter_map(|line| match line {
            Line::You { note, turn_start, .. } => Some((note.unwrap(), turn_start)),
            Line::Woke { .. } => panic!("somebody did send something"),
            _ => None,
        })
        .collect();
    let name = || dragent_host::chat::TEAM.to_string();
    assert_eq!(notes[0].0, YouNote::From { name: name(), steered: false });
    assert_eq!(notes[1].0, YouNote::From { name: name(), steered: true });
}

#[test]
fn what_the_person_told_the_team_is_their_own_message() {
    let mut log = Log::new();
    let text = "[Dragent team team-1] The person wrote to you from the team's page. This is from them: deal with \
        it first.\n\nMessage #2 (answer):\nStart\n\nAct on it now. Reply on that page only when asked.";
    log.push(ChatEvent::You {
        id: Uuid::new_v4(),
        text: text.into(),
        files: Vec::new(),
        steered: false,
        from: Some(dragent_host::chat::TEAM.into()),
    });
    let lines = log.lines();
    assert!(matches!(&lines[0], Line::You { text, note: None, .. } if text == "Start"));
}

#[test]
fn a_pull_request_the_turn_opened_stands_once_under_its_reply() {
    let mut log = Log::new();
    let url = "https://github.com/acme/app/pull/42";
    log.you("open it").push(ChatEvent::Tool(command("1", "gh pr create --fill")));
    log.push(update("1", Some(ToolStatus::Done), Some(url)));
    log.say("a", "Opened.");
    log.push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert!(log.shape().contains(&"pull:42".to_string()), "{:?}", log.shape());
    log.turn = 2;
    log.you("again").push(ChatEvent::Tool(command("2", "gh pr create --fill")));
    log.push(update("2", Some(ToolStatus::Done), Some(url)));
    log.push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert_eq!(log.shape().iter().filter(|line| *line == "pull:42").count(), 1);
}

#[test]
fn chat_errors_are_said_in_words_never_in_json() {
    let raw = r#"{"error":{"message":"{\n  \"error\": {\n    \"code\": 400,\n    \"message\": \"API key not valid. Please pass a valid API key.\",\n    \"status\": \"INVALID_ARGUMENT\"\n  }\n}\n","code":400,"status":"Bad Request"}}"#;
    let mut log = Log::new();
    log.you("hi").say("r", raw);
    log.push(ChatEvent::TurnEnded { end: TurnEnd::Failed { reason: raw.into() } });
    assert_eq!(log.shape().last().unwrap(), "stopped:false");
    let lines = log.lines();
    assert!(!lines.iter().any(|line| matches!(line, Line::Reply { .. })), "the error is said once");
    let Some(Line::Card { card: ChatCard::Stopped { title, detail, .. }, .. }) = lines.last() else {
        panic!("no card");
    };
    assert_eq!(title, "Codex's API key wasn't accepted");
    assert!(detail.starts_with("API key not valid. Please pass a valid API key.\n"), "{detail}");
    assert!(!detail.contains('{'), "{detail}");
}

#[test]
fn chat_an_agent_that_says_nothing_at_all_is_told_of() {
    let mut log = Log::new();
    log.you("hi").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert_eq!(log.shape().last().unwrap(), "stopped:false");
    // Its own commands may do their work without a word.
    let mut log = Log::new();
    log.you("/clear").push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    assert!(!log.shape().iter().any(|row| row.starts_with("stopped")));
}

#[test]
fn what_one_turn_changed_in_a_file_is_kept_apart_from_the_others() {
    let mut log = Log::new();
    let edit = |id: &str, path: &str| {
        let mut tool = tool(id, "Edit", "edit", serde_json::json!({ "file_path": path }));
        tool.changes = vec![change(path)];
        ChatEvent::Tool(tool)
    };
    log.you("one").push(edit("a", "/work/src/a.rs")).push(update("a", Some(ToolStatus::Done), None));
    log.push(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    log.turn = 2;
    log.you("two")
        .push(edit("b", "/work/src/a.rs"))
        .push(edit("c", "/work/src/b.rs"))
        .push(edit("d", "/work/src/a.rs"))
        .push(edit("e", "/work/src/a.rs"))
        .push(update("e", Some(ToolStatus::Failed), None));
    let calls = |turn, path| log.chat.changes_in(turn, path).map(|(call, _)| call).collect::<Vec<_>>();
    assert_eq!(calls(1, "src/a.rs"), ["a"]);
    assert_eq!(calls(2, "/work/src/a.rs"), ["b", "d"]);
    assert_eq!(calls(2, "/work/src/b.rs"), ["c"]);
    assert!(calls(3, "/work/src/a.rs").is_empty());
}
