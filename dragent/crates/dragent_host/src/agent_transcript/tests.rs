use super::*;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

#[test]
fn a_claude_question_keeps_its_options_until_answered() {
    let ask = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"q1","name":"AskUserQuestion","input":{"questions":[{"question":"Which database?","header":"DB","multiSelect":false,"options":[{"label":"Postgres","description":"x"},{"label":"SQLite","description":"y"}]}]}}]}}"#;
    let rows = parse_claude(&lines(&format!("{ask}\n")));
    let row = rows.last().unwrap();
    assert!(row.running, "not answered yet");
    let ask = row.ask.clone().unwrap();
    assert_eq!(ask.questions.len(), 1);
    let q = &ask.questions[0];
    assert_eq!(
        (
            q.header.as_str(),
            q.question.as_str(),
            q.multi_select,
            q.custom
        ),
        ("DB", "Which database?", false, true)
    );
    assert_eq!(
        q.options,
        vec![
            AskOption {
                label: "Postgres".into(),
                description: "x".into()
            },
            AskOption {
                label: "SQLite".into(),
                description: "y".into()
            },
        ]
    );
    // A form keeps every question, in order.
    let form = AgentAsk::from_input(&serde_json::json!({"questions":[
        {"header":"Color","question":"Pick a color","options":[{"label":"Red"},{"label":"Blue"}]},
        {"header":"Tools","question":"Pick tools","multiSelect":true,"options":["Hammer","Saw"]}
    ]}))
    .unwrap();
    assert_eq!(
        form.questions
            .iter()
            .map(|q| (q.question.as_str(), q.multi_select))
            .collect::<Vec<_>>(),
        vec![("Pick a color", false), ("Pick tools", true)]
    );
    // OpenCode: `multiple`, `custom: false` (no own words).
    let open = AgentAsk::from_input(&serde_json::json!({"questions":[
            {"header":"H","question":"Pick","multiple":true,"custom":false,"options":[{"label":"A","description":"a"}]}
        ]})).unwrap();
    assert!(open.questions[0].multi_select && !open.questions[0].custom);
    // Gemini: a question answered only in words.
    let words = AgentAsk::from_input(
        &serde_json::json!({"questions":[{"question":"Your name?","type":"text"}]}),
    )
    .unwrap();
    assert!(words.questions[0].options.is_empty() && words.questions[0].custom);
    // Codex's async form: `title`, plain-string options.
    let codex = AgentAsk::from_input(&serde_json::json!({"questions":[
        {"title":"Tools","question":"Which tools do you use?","options":["Git","Docker"]},
        {"title":"Which size?","options":["S","M"]}
    ]}))
    .unwrap();
    assert_eq!(
        (
            codex.questions[0].header.as_str(),
            codex.questions[0].question.as_str()
        ),
        ("Tools", "Which tools do you use?")
    );
    assert_eq!(
        (
            codex.questions[1].header.as_str(),
            codex.questions[1].question.as_str()
        ),
        ("", "Which size?")
    );
    assert_eq!(codex.questions[0].options[1].label, "Docker");
    // Other tools carry no question.
    let bash = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"b","name":"Bash","input":{"command":"ls"}}]}}"#;
    assert_eq!(
        parse_claude(&lines(&format!("{bash}\n")))
            .last()
            .unwrap()
            .ask,
        None
    );
    // A malformed question is no question.
    assert_eq!(
        AgentAsk::from_input(&serde_json::json!({"questions":[{"question":"?","options":[]}]})),
        None
    );
}

#[test]
fn claude_transcripts_read_as_a_conversation() {
    let rows = parse_claude(&lines(concat!(
        r#"{"type":"custom-title","customTitle":"x"}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":"Fix the login bug"}}"#,
        "\n",
        r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"<system-reminder>x</system-reminder>"}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"Looking at auth.ts."}]}}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","name":"Bash","input":{"command":"npm test\nmore"}}]}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","is_error":true,"content":"fail"}]}}"#,
        "\n",
        r#"{"type":"assistant","isSidechain":true,"message":{"role":"assistant","content":"subagent"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Fixed."}]}}"#,
    )));
    let view: Vec<(&str, &str, Option<&str>, bool)> = rows
        .iter()
        .map(|r| (r.role, r.text.as_str(), r.tool.as_deref(), r.error))
        .collect();
    assert_eq!(
        view,
        vec![
            ("user", "Fix the login bug", None, false),
            ("assistant", "Looking at auth.ts.", None, false),
            ("tool", "npm test", Some("Bash"), true),
            ("assistant", "Fixed.", None, false),
        ]
    );
}

#[test]
fn codex_sessions_read_as_a_conversation() {
    let rows = parse_codex(&lines(concat!(
        r#"{"type":"session_meta","payload":{"id":"x"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"rules"}]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>cwd</environment_context>"}]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Add a test"}]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","input":"cargo test -p app"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":\"ls\"}"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"reasoning","summary":[]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Added."}]}}"#,
    )));
    let view: Vec<(&str, &str)> = rows.iter().map(|r| (r.role, r.text.as_str())).collect();
    assert_eq!(
        view,
        vec![
            ("user", "Add a test"),
            ("tool", "cargo test -p app"),
            ("tool", "ls"),
            ("assistant", "Added.")
        ]
    );
}

#[test]
fn steps_carry_their_time_file_counts_and_whether_they_finished() {
    let rows = parse_claude(&lines(concat!(
        r#"{"type":"user","timestamp":"2026-11-14T10:00:00.000Z","message":{"role":"user","content":"Fix it"}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-11-14T10:00:02.500Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"a","name":"Edit","input":{"file_path":"/x/src/auth.ts","old_string":"one","new_string":"one\ntwo\nthree"}},{"type":"tool_use","id":"b","name":"Bash","input":{"command":"npm test"}}]}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":"ok"}]}}"#,
    )));
    assert_eq!(rows[0].at, Some(1_794_650_400_000));
    let edit = &rows[1];
    assert_eq!(
        (edit.path.as_deref(), edit.added, edit.removed, edit.running),
        (Some("/x/src/auth.ts"), Some(3), Some(1), false)
    );
    assert_eq!(edit.at, Some(1_794_650_402_500));
    let bash = &rows[2];
    assert!(bash.running && bash.path.is_none() && bash.added.is_none());

    let codex = parse_codex(&lines(concat!(
        r#"{"timestamp":"2026-11-14T10:00:00Z","type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","call_id":"p","input":"*** Begin Patch\n*** Update File: src/a.rs\n@@\n-old\n+new\n+more\n*** End Patch"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"s","arguments":"{\"command\":[\"bash\",\"-lc\",\"cargo test\"]}"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"p","output":"done"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"s","output":"{\"output\":\"fail\",\"metadata\":{\"exit_code\":101}}"}}"#,
    )));
    let view: Vec<_> = codex
        .iter()
        .map(|r| {
            (
                r.text.as_str(),
                r.path.as_deref(),
                r.added,
                r.removed,
                r.running,
                r.error,
            )
        })
        .collect();
    assert_eq!(
        view,
        vec![
            ("src/a.rs", Some("src/a.rs"), Some(2), Some(1), false, false),
            ("cargo test", None, None, None, false, true),
        ]
    );
}

#[test]
fn opencode_conversations_read_from_messages_and_parts() {
    let user = r#"{"role":"user","time":{"created":1000}}"#;
    let bot = r#"{"role":"assistant","time":{"created":2000}}"#;
    let rows = parse_opencode(vec![
            (user, Some(r#"{"type":"text","text":"Fix the build"}"#)),
            (user, Some(r#"{"type":"text","synthetic":true,"text":"injected"}"#)),
            (bot, Some(r#"{"type":"step-start"}"#)),
            (bot, Some(r#"{"type":"reasoning","text":""}"#)),
            (bot, Some(r#"{"type":"text","text":"Looking."}"#)),
            (bot, Some(r#"{"type":"tool","tool":"edit","state":{"status":"completed","input":{"filePath":"/x/a.ts","oldString":"a","newString":"a\nb"},"time":{"start":2500}}}"#)),
            (bot, Some(r#"{"type":"tool","tool":"bash","state":{"status":"running","input":{"command":"npm test"}}}"#)),
            (bot, Some(r#"{"type":"tool","tool":"read","state":{"status":"error","input":{"filePath":"/x/b.ts"}}}"#)),
            (bot, None),
        ].into_iter());
    let view: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.role,
                r.text.as_str(),
                r.tool.as_deref(),
                r.running,
                r.error,
                r.added,
                r.at,
            )
        })
        .collect();
    assert_eq!(
        view,
        vec![
            (
                "user",
                "Fix the build",
                None,
                false,
                false,
                None,
                Some(1000)
            ),
            (
                "assistant",
                "Looking.",
                None,
                false,
                false,
                None,
                Some(2000)
            ),
            (
                "tool",
                "/x/a.ts",
                Some("edit"),
                false,
                false,
                Some(2),
                Some(2500)
            ),
            (
                "tool",
                "npm test",
                Some("bash"),
                true,
                false,
                None,
                Some(2000)
            ),
            (
                "tool",
                "/x/b.ts",
                Some("read"),
                false,
                true,
                None,
                Some(2000)
            ),
        ]
    );
}

#[test]
fn copilot_events_read_as_a_conversation() {
    let rows = parse_copilot(&lines(concat!(
        r#"{"type":"session.start","data":{},"timestamp":"2026-11-14T10:00:00Z"}"#,
        "\n",
        r#"{"type":"user.message","data":{"content":"Add tests"},"timestamp":"2026-11-14T10:00:01Z"}"#,
        "\n",
        r#"{"type":"assistant.message","data":{"content":"On it.","toolRequests":[{"toolCallId":"t1","name":"bash","arguments":{"command":"cargo test"}}]},"timestamp":"2026-11-14T10:00:02Z"}"#,
        "\n",
        r#"{"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"bash","arguments":{"command":"cargo test"}}}"#,
        "\n",
        r#"{"type":"tool.execution_start","data":{"toolCallId":"t2","toolName":"edit","arguments":{"path":"src/a.rs","old_str":"x","new_str":"y\nz"}}}"#,
        "\n",
        r#"{"type":"tool.execution_complete","data":{"toolCallId":"t1","success":false}}"#,
    )));
    let view: Vec<_> = rows
        .iter()
        .map(|r| (r.role, r.text.as_str(), r.running, r.error, r.added))
        .collect();
    assert_eq!(
        view,
        vec![
            ("user", "Add tests", false, false, None),
            ("assistant", "On it.", false, false, None),
            ("tool", "cargo test", false, true, None),
            ("tool", "src/a.rs", true, false, Some(2)),
        ]
    );
}

#[test]
fn gemini_chats_read_with_updates_by_id() {
    let rows = parse_gemini(concat!(
        r#"{"sessionId":"s","projectHash":"p","startTime":"2026-11-14T10:00:00Z","kind":"main"}"#,
        "\n",
        r#"{"id":"u0","timestamp":"2026-11-14T10:00:00Z","type":"user","content":[{"text":"<session_context>\nsetup"}]}"#,
        "\n",
        r#"{"id":"u1","timestamp":"2026-11-14T10:00:01Z","type":"user","content":[{"text":"Rename the module"}]}"#,
        "\n",
        r#"{"id":"g1","timestamp":"2026-11-14T10:00:02Z","type":"gemini","content":"","toolCalls":[{"id":"c","name":"run_shell_command","args":{"command":"ls"},"status":"executing"}]}"#,
        "\n",
        r#"{"id":"g1","timestamp":"2026-11-14T10:00:02Z","type":"gemini","content":"Done.","toolCalls":[{"id":"c","name":"run_shell_command","args":{"command":"ls"},"status":"success"}]}"#,
        "\n",
        r#"{"$set":{"lastUpdated":"2026-11-14T10:00:03Z"}}"#,
    ));
    let view: Vec<_> = rows
        .iter()
        .map(|r| (r.role, r.text.as_str(), r.running))
        .collect();
    assert_eq!(
        view,
        vec![
            ("user", "Rename the module", false),
            ("assistant", "Done.", false),
            ("tool", "ls", false)
        ]
    );
}

/// Reads this machine's real OpenCode and Gemini history; run by hand.
#[test]
#[ignore]
fn reads_local_history() {
    let home = home().unwrap();
    let db = home.join(".local/share/opencode/opencode.db");
    if db.is_file() {
        let output = std::process::Command::new("sqlite3")
            .args([
                "-readonly",
                db.to_str().unwrap(),
                "select id from session order by time_updated desc limit 1",
            ])
            .output()
            .unwrap();
        let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let rows = read_opencode(&db, &id).unwrap();
        eprintln!("opencode {id}: {} rows", rows.len());
        let output = std::process::Command::new("sqlite3")
                .args(["-readonly", db.to_str().unwrap(), "select directory from session where parent_id is null order by time_updated desc limit 1"])
                .output()
                .unwrap();
        let folder = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let latest = read_latest("opencode", Path::new(&folder)).unwrap();
        eprintln!("opencode latest in {folder}: {} rows", latest.len());
        assert!(!latest.is_empty());
        for row in rows.iter().rev().take(8).rev() {
            eprintln!(
                "  {} {:?} {:.70} run={} err={} +{:?}",
                row.role,
                row.tool,
                row.text.replace('\n', " "),
                row.running,
                row.error,
                row.added
            );
        }
        assert!(!rows.is_empty());
    }
    for path in sorted_dirs(&home.join(".cursor/projects"))
        .into_iter()
        .flat_map(|p| sorted_dirs(&p.join("agent-transcripts")))
        .take(400)
    {
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let file = path.join(format!("{id}.jsonl"));
        if let Ok(lines) = tail_lines(&file) {
            let rows = parse_cursor(&lines);
            if rows.len() > 40 {
                eprintln!("cursor {id}: {} rows", rows.len());
                for row in rows.iter().rev().take(6).rev() {
                    eprintln!(
                        "  {} {:?} {:.70} +{:?}",
                        row.role,
                        row.tool,
                        row.text.replace('\n', " "),
                        row.added
                    );
                }
                break;
            }
        }
    }
    for project in sorted_dirs(&home.join(".gemini/tmp")) {
        for path in std::fs::read_dir(project.join("chats"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
        {
            let rows = parse_gemini(&std::fs::read_to_string(&path).unwrap());
            eprintln!(
                "gemini {}: {} rows; id {:?}",
                path.display(),
                rows.len(),
                gemini_session_id(&path)
            );
        }
    }
}

#[test]
fn cursor_transcripts_read_as_a_conversation() {
    let rows = parse_cursor(&lines(concat!(
        r#"{"role":"user","message":{"content":[{"type":"text","text":"<attached_files>x</attached_files>"},{"type":"text","text":"<timestamp>now</timestamp>\n<user_query>\nFix the header\n</user_query>"}]}}"#,
        "\n",
        r#"{"role":"assistant","message":{"content":[{"type":"text","text":"Looking."},{"type":"tool_use","name":"StrReplace","input":{"path":"src/h.tsx","old_string":"a","new_string":"b\nc"}},{"type":"tool_use","name":"Shell","input":{"description":"Run tests","command":"npm test"}},{"type":"tool_use","name":"ApplyPatch","input":"*** Begin Patch\n*** Update File: src/x.ts\n-a\n+b\n*** End Patch"}]}}"#,
    )));
    let view: Vec<_> = rows
        .iter()
        .map(|r| (r.role, r.text.as_str(), r.added, r.removed))
        .collect();
    assert_eq!(
        view,
        vec![
            ("user", "Fix the header", None, None),
            ("assistant", "Looking.", None, None),
            ("tool", "src/h.tsx", Some(2), Some(1)),
            ("tool", "npm test", None, None),
            ("tool", "src/x.ts", Some(1), Some(1)),
        ]
    );
}

#[test]
fn this_machine_reads_the_whole_conversation_and_a_phone_its_end() {
    let dir = std::env::temp_dir().join(format!("transcript-extent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.jsonl");
    let mut text = String::new();
    for n in 0..(MAX_ROWS + 50) {
        text.push_str(&format!(
            "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"message {n}\"}}}}\n"
        ));
    }
    std::fs::write(&path, text).unwrap();
    let source = Source {
        path: path.clone(),
        provider: "claude".into(),
        session: None,
    };
    let full = read_source(&source, Extent::Full).unwrap();
    let recent = read_source(&source, Extent::Recent).unwrap();
    assert_eq!(full.len(), MAX_ROWS + 50);
    assert_eq!(full[0].text, "message 0");
    assert_eq!(recent.len(), MAX_ROWS);
    assert_eq!(
        recent.last().unwrap().text,
        format!("message {}", MAX_ROWS + 49)
    );
    assert!(signature(&source).is_some());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
#[cfg(unix)]
fn claude_resumes_from_the_spelling_its_folder_was_named_after() {
    // A project reached through a symlink in the home folder, its
    // conversation filed under the link's spelling.
    let home = std::env::temp_dir().join(format!("claude-resume-{}", std::process::id()));
    let real = home.join(".new-name").join("work");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(home.join(".new-name"), home.join(".old-name")).ok();
    let linked = home.join(".old-name").join("work");
    let projects = home
        .join(".claude")
        .join("projects")
        .join(claude_project_folder(&linked));
    std::fs::create_dir_all(&projects).unwrap();
    let file = projects.join("abc.jsonl");
    std::fs::write(&file, "{}").unwrap();
    let saved = std::env::var_os("HOME");
    // SAFETY: tests touching HOME in this module run one at a time below.
    unsafe { std::env::set_var("HOME", &home) };
    let found = claude_resume_dir(&file, &real);
    match saved {
        Some(h) => unsafe { std::env::set_var("HOME", h) },
        None => unsafe { std::env::remove_var("HOME") },
    }
    std::fs::remove_dir_all(&home).ok();
    let found = found.expect("the link's spelling");
    assert_eq!(
        claude_project_folder(&found),
        claude_project_folder(&linked)
    );
}

/// This machine: `PROBE_ID=<claude conversation> PROBE_CWD=<tab folder>
/// cargo test -p dragent_host -- --ignored claude_resume_probe --nocapture`
#[test]
#[ignore]
fn claude_resume_probe() {
    let (Some(id), Some(cwd)) = (std::env::var_os("PROBE_ID"), std::env::var_os("PROBE_CWD"))
    else {
        return;
    };
    let file = claude_conversation_file(&id.to_string_lossy()).expect("conversation file");
    let dir = claude_resume_dir(&file, Path::new(&cwd));
    eprintln!("file: {}\nrun in: {:?}", file.display(), dir);
    assert!(dir.is_some());
}

#[test]
#[cfg(windows)]
fn a_canonical_windows_path_names_the_folder_claude_made() {
    assert_eq!(
        claude_project_folder(Path::new(r"\\?\C:\Users\me\dragent-clean\dragent")),
        "C--Users-me-dragent-clean-dragent"
    );
    assert_eq!(
        claude_project_folder(Path::new(r"C:\Users\me\dragent-clean\dragent")),
        "C--Users-me-dragent-clean-dragent"
    );
}

#[test]
fn transcripts_are_found_without_home() {
    // Windows apps started from the Start menu have no HOME.
    assert_eq!(home_from(None), dirs::home_dir());
    assert!(home_from(None).is_some());
    assert_eq!(home_from(Some("".into())), dirs::home_dir());
    assert_eq!(
        home_from(Some("/set/home".into())),
        Some(PathBuf::from("/set/home"))
    );
}

#[test]
fn cursor_folders_are_named_after_the_cwd() {
    assert_eq!(
        cursor_project_folder(Path::new(
            "/Users/me/.dragent/worktrees/Learning/hip-runner"
        )),
        "Users-me-dragent-worktrees-Learning-hip-runner"
    );
    assert_eq!(
        cursor_project_folder(Path::new("/private/tmp/x/-Users-me/abc")),
        "private-tmp-x-Users-me-abc"
    );
}

#[test]
fn claude_folders_are_named_after_the_cwd() {
    assert_eq!(
        claude_project_folder(Path::new("/Users/me/.dragent/worktrees/Terminal agent/app")),
        "-Users-me--dragent-worktrees-Terminal-agent-app"
    );
    assert!(!safe_id("../x") && !safe_id("") && safe_id("01a1c729-4a5c"));
}
