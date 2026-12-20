    #[test]
    fn claude_gets_dragent_tools_for_one_session_only() {
        let value: serde_json::Value = serde_json::from_str(&claude_dragent_tools(
            std::path::Path::new("/opt/x/bin/dragent"),
            "pane-1",
        ))
        .unwrap();
        assert_eq!(
            value["mcpServers"]["dragent"]["command"],
            "/opt/x/bin/dragent"
        );
        assert_eq!(value["mcpServers"]["dragent"]["args"][0], "mcp");
        // The bridge serves only with the pane marker Dragent passes it.
        assert_eq!(
            value["mcpServers"]["dragent"]["env"]["DRAGENT_AGENT_PANE"],
            "pane-1"
        );
    }

    #[test]
    fn codex_gets_dragent_for_one_session_only() {
        let launcher = std::path::Path::new("/opt/x/bin/dragent");
        let skills = std::path::Path::new("/opt/x/skills/v1");
        let args = codex_dragent_args(launcher, "pane-1", Some(skills));
        assert_eq!(
            args[..6],
            [
                "-c",
                "mcp_servers.dragent.command=\"/opt/x/bin/dragent\"",
                "-c",
                "mcp_servers.dragent.args=[\"mcp\"]",
                "-c",
                "mcp_servers.dragent.env.DRAGENT_AGENT_PANE=\"pane-1\"",
            ]
        );
        assert_eq!(args[6], "-c");
        assert!(
            args[7].starts_with("developer_instructions=\"You were started from Dragent."),
            "{}",
            args[7]
        );
        assert!(
            args[7].contains("/opt/x/skills/v1") && args[7].contains("dragent-browser/SKILL.md")
        );
        // The person's own instructions are left alone: tools only.
        assert_eq!(codex_dragent_args(launcher, "pane-1", None).len(), 6);
        if let Ok(path) = std::env::var("DRAGENT_TEST_CODEX_ARGS_OUT") {
            fs::write(path, args.join("\n")).unwrap();
        }
    }

    use super::*;

    fn record(provider: &str) -> AgentSession {
        AgentSession {
            organisation_id: dragent_paths::organisation_id(),
            pane_uuid: Uuid::new_v4(),
            generation: Uuid::new_v4(),
            provider: provider.into(),
            account: None,
            cwd: std::env::current_dir().unwrap().canonicalize().unwrap(),
            executable: provider.into(),
            resume_options: Some(vec!["--model".into(), "test-model".into()]),
            conversation_id: Some("session_A-123".into()),
            active: true,
            resumed: false,
            resume_confirmed: false,
            last_exit_code: None,
            workspace_id: "workspace".into(),
            terminal_id: "pty".into(),
            // Records written before descriptors existed resolve built-ins.
            recovery: None,
            used: true,
        }
    }

    fn resume_options(provider: &str, args: &[String]) -> Option<Vec<String>> {
        agent_recovery::builtin(provider)
            .unwrap()
            .resume_options(args)
    }

    fn is_resume(provider: &str, args: &[String]) -> bool {
        agent_recovery::builtin(provider).unwrap().is_resume(args)
    }

    #[test]
    fn only_a_finished_turn_or_an_unused_session_is_between_turns() {
        assert!(between_turns(Some("Stop"), true));
        assert!(between_turns(Some("Failed"), true));
        assert!(!between_turns(Some("Start"), true));
        assert!(!between_turns(Some("PermissionRequest"), true));
        assert!(between_turns(None, false));
        // Used, but nothing reported: its hooks may not be running.
        assert!(!between_turns(None, true));
        // Resumed and asked nothing since: resting, so it may sleep.
        assert!(resting(None, true, true));
        assert!(
            !resting(None, true, false),
            "a fresh launch given a prompt may be working"
        );
        assert!(!resting(Some("Start"), true, true));
    }

    #[test]
    fn exact_resume_commands_never_guess_latest() {
        for provider in ["claude", "codex", "opencode", "mimo"] {
            let r = record(provider);
            let command = resume_command(&r, &r.cwd, "zsh").unwrap();
            assert!(command.contains("'session_A-123'"), "{command}");
            assert!(!command.contains("--last") && !command.contains("--continue"));
            assert!(command.contains(if provider == "claude" {
                "--resume"
            } else if provider == "codex" {
                "'resume'"
            } else {
                "--session"
            }));
            let mut b = r.clone();
            b.conversation_id = Some("session_B-456".into());
            assert_ne!(command, resume_command(&b, &b.cwd, "zsh").unwrap());
        }
    }

    #[test]
    fn no_resume_without_identity_or_matching_directory() {
        let mut r = record("claude");
        assert!(resume_command(&r, Path::new("/not-a-directory"), "sh").is_none());
        r.conversation_id = None;
        assert!(resume_command(&r, &r.cwd, "sh").is_none());
        r.conversation_id = Some("wrong; shell injection".into());
        assert!(resume_command(&r, &r.cwd, "sh").is_none());
        r.conversation_id = Some("valid".into());
        r.active = false;
        assert!(resume_command(&r, &r.cwd, "sh").is_none());
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn strips_prompts_and_selection_but_preserves_launch_options() {
        assert_eq!(
            resume_options(
                "claude",
                &strings(&[
                    "--model",
                    "sonnet",
                    "--resume",
                    "old",
                    "--fork-session",
                    "original prompt"
                ])
            ),
            Some(strings(&["--model", "sonnet"]))
        );
        assert_eq!(
            resume_options(
                "codex",
                &strings(&[
                    "resume",
                    "old",
                    "--last",
                    "-c",
                    "model='custom'",
                    "--",
                    "original prompt"
                ])
            ),
            Some(strings(&["-c", "model='custom'"]))
        );
        for provider in ["opencode", "mimo"] {
            assert_eq!(
                resume_options(
                    provider,
                    &strings(&[
                        "--session=old",
                        "--prompt",
                        "do not replay",
                        "--model",
                        "model"
                    ])
                ),
                Some(strings(&["--model", "model"]))
            );
            assert!(resume_options(provider, &strings(&["run", "one shot"])).is_none());
        }
        assert!(resume_options("claude", &strings(&["--print", "one shot"])).is_none());
        assert!(!is_resume("claude", &strings(&["--session-id", "new-id"])));
    }

    #[test]
    fn remote_wrapper_uses_the_hosts_context_and_preserves_the_command() {
        let pane = Uuid::new_v4();
        let command = "claude --model sonnet 'hello $world'";
        let wrapped = wrap_remote_command(pane, "sh", command);
        assert!(wrapped.starts_with("'dragent' --dragent-agent-run "));
        assert!(wrapped.ends_with(command));
        assert!(!wrapped.contains("--dragent-organisation"));
        assert_eq!(wrap_remote_command(pane, "sh", "echo hello"), "echo hello");
    }

    #[test]
    fn wrapper_preserves_shell_prompt_delivery() {
        let pane = Uuid::new_v4();
        let command = "claude --model sonnet <<'PROMPT'\nhello $world\nPROMPT";
        let wrapped =
            wrap_command_with_helper(pane, "zsh", command, Path::new("/app with spaces/dragent"));
        assert!(wrapped.ends_with(command));
        assert_eq!(
            dragent_terminal::shell_integration::agent_display_command(&wrapped),
            command
        );
        assert_eq!(
            wrap_command_with_helper(pane, "sh", "echo test", Path::new("/app")),
            "echo test"
        );
        assert_eq!(quote("a'b", "pwsh"), "'a''b'");
        assert_eq!(quote("a'b", "fish"), "'a\\'b'");
        assert_eq!(quote("a'b", "zsh"), "'a'\\''b'");
    }

    #[test]
    fn codex_trust_is_scoped_to_the_exact_recorder() {
        let config = codex_capture_config("recorder");
        // One combined trust table: Codex replaces a repeated
        // `hooks.state={...}` override instead of merging it, so separate
        // per-event overrides would leave only the last event trusted.
        let state: Vec<_> = config
            .iter()
            .filter(|arg| arg.starts_with("hooks.state="))
            .collect();
        assert_eq!(state.len(), 1);
        let state = state[0];
        assert!(state.contains("session_start:0:0"));
        assert!(state.contains("sha256:eafbf405e333446b12621d13780049ef013f694548ffc2e98a411654935f45a9"));
        assert_ne!(
            state,
            codex_capture_config("changed recorder")
                .iter()
                .find(|arg| arg.starts_with("hooks.state="))
                .unwrap()
        );
        assert!(!config.join(" ").contains("bypass-hook-trust"));
        // Inline-table spelling only: the dotted-quoted form is an unknown
        // `-c` field to Codex and kills the launch.
        assert!(state.starts_with("hooks.state={"), "{state}");
        assert!(!state.starts_with("hooks.state.\""), "{state}");
        assert!(config.iter().any(|arg| arg.contains("user_prompt_submit:0:0")));
    }

    #[test]
    fn codex_capture_config_is_valid_toml_with_every_event_trusted() {
        let config = codex_capture_config("recorder");
        // Every generated override parses as TOML (what Codex does with `-c`).
        for arg in config.iter().filter(|arg| arg.starts_with("hooks.")) {
            arg.parse::<toml_edit::DocumentMut>()
                .unwrap_or_else(|e| panic!("{arg}: {e}"));
        }
        let state = config
            .iter()
            .find(|arg| arg.starts_with("hooks.state="))
            .unwrap();
        let doc: toml_edit::DocumentMut = state.parse().unwrap();
        let table = doc["hooks"]["state"].as_table_like().unwrap();
        assert_eq!(table.len(), 7);
        for event in [
            "session_start",
            "user_prompt_submit",
            "post_tool_use",
            "permission_request",
            "stop",
            "interrupt",
            "session_end",
        ] {
            let entry = table
                .iter()
                .find(|(source, _)| source.contains(&format!(":{event}:0:0")))
                .unwrap_or_else(|| panic!("no trust for {event}"));
            let hash = entry.1["trusted_hash"].as_str().unwrap();
            assert!(hash.starts_with("sha256:"), "{hash}");
        }
    }

    #[test]
    fn codex_config_rejection_is_detected_and_never_guessed() {
        // The exact refusal a dotted `hooks.state."…"` override produces.
        assert!(config_rejection_in(
            "Error: unknown configuration field `hooks.state.*.toml:user_prompt_submit:0:0\"` for -c/--config. Use a dedicated flag or set the key in config.toml."
        ));
        assert!(config_rejection_in("error: invalid configuration in overrides"));
        assert!(!config_rejection_in("hooks loaded, 3 trusted"));
        assert!(!config_rejection_in("agent_message_board under development false"));
        assert!(!config_rejection_in(""));
    }

    #[test]
    fn codex_probe_carries_the_generated_overrides() {
        let injected = strings(&["-c", "hooks.state={}"]);
        assert_eq!(
            codex_probe_args(&injected),
            strings(&["-c", "hooks.state={}", "features", "list"])
        );
    }

    #[test]
    fn stripping_injection_restores_the_original_argv() {
        let mut args = strings(&["-c", "hooks.state={}", "-c", "hooks.Stop=[]", "--model", "x"]);
        strip_injected(&mut args, 4);
        assert_eq!(args, strings(&["--model", "x"]));
        // A stale length never eats the person's own arguments.
        strip_injected(&mut args, 99);
        assert_eq!(args, strings(&["--model", "x"]));
    }

    #[test]
    fn preserves_prompt_suffix_flags_and_excludes_maintenance_commands() {
        assert_eq!(
            resume_options("claude", &strings(&["original prompt", "--effort", "high"])),
            Some(strings(&["--effort", "high"]))
        );
        for command in ["exec", "login", "app-server", "mcp-server"] {
            assert!(resume_options("codex", &strings(&[command])).is_none());
        }
        assert_eq!(
            resume_options("codex", &strings(&["fork", "source-id", "--model", "test"])),
            Some(strings(&["--model", "test"]))
        );
    }

    #[test]
    fn failed_resume_is_distinct_from_normal_exit() {
        let mut r = record("codex");
        r.active = false;
        r.last_exit_code = Some(2);
        assert!(!r.resume_failed());
        r.resumed = true;
        assert!(r.resume_failed());
        r.last_exit_code = Some(0);
        assert!(!r.resume_failed());
    }

    #[test]
    fn a_crash_after_a_working_resume_is_not_a_failed_resume() {
        let mut r = record("claude");
        r.resumed = true;
        // A hook for another conversation (a nested run) proves nothing.
        assert!(!r.apply_hook(&event("nested", "SessionStart", Some("startup")), true));
        assert!(!r.resume_confirmed);
        assert!(r.apply_hook(
            &event("session_A-123", "SessionStart", Some("resume")),
            false
        ));
        assert!(r.resume_confirmed);
        r.active = false;
        r.last_exit_code = Some(-1);
        assert!(!r.resume_failed());
        assert!(r.crashed());
        // The agent exits before reporting anything: the resume itself failed.
        let mut failed = record("claude");
        failed.resumed = true;
        failed.active = false;
        failed.last_exit_code = Some(1);
        assert!(failed.resume_failed());
        assert!(!failed.crashed());
    }

    #[test]
    fn only_the_panes_own_conversation_confirms_its_resume() {
        let mut r = record("muse");
        r.resumed = true;
        // A nested run of the same agent resumes its own conversation.
        r.apply_hook(&event("nested", "SessionStart", Some("resume")), true);
        assert!(!r.resume_confirmed);
        // The pane's own conversation, reported the same way, does confirm.
        let mut own = record("muse");
        own.resumed = true;
        own.apply_hook(
            &event("session_A-123", "SessionStart", Some("resume")),
            true,
        );
        assert!(own.resume_confirmed);
    }

    #[test]
    fn only_an_error_exit_of_a_used_conversation_is_a_crash() {
        let mut r = record("claude");
        r.last_exit_code = Some(1);
        // Still running, or stopped by a shutdown: not a crash.
        assert!(!r.crashed());
        r.active = false;
        assert!(r.crashed());
        r.last_exit_code = Some(0);
        assert!(!r.crashed(), "the user ended it");
        // Gemini ends on Ctrl+C with the interrupt's status: the user's quit.
        r.last_exit_code = Some(130);
        assert!(!r.crashed(), "quit with Ctrl+C (macOS, Linux)");
        r.last_exit_code = Some(0xC000_013A_u32 as i32);
        assert!(!r.crashed(), "quit with Ctrl+C (Windows)");
        // Killed for memory (SIGKILL) is a crash.
        r.last_exit_code = Some(137);
        assert!(r.crashed());
        r.last_exit_code = Some(1);
        r.used = false;
        assert!(!r.crashed(), "nothing to resume");
        r.used = true;
        r.resume_options = None;
        assert!(!r.crashed(), "a one-shot run");
    }

    #[test]
    fn preassigned_agents_resume_their_own_uuid() {
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        for (provider, shape) in [
            ("gemini", "--resume"),
            ("qwen", "--resume"),
            ("copilot", "--resume"),
            ("codebuddy", "--resume"),
            ("kimi", "--session"),
            ("cursor-agent", "--resume"),
        ] {
            let mut r = record(provider);
            r.conversation_id = Some(id.into());
            let command = resume_command(&r, &r.cwd, "zsh").unwrap();
            assert!(
                command.ends_with(&format!("'{shape}' '{id}'")),
                "{provider}: {command}"
            );
            assert!(command.starts_with(&format!("{provider} '--model' 'test-model'")));
            // Non-UUID ids never reach a UUID agent's resume command.
            if provider != "kimi" {
                r.conversation_id = Some("latest".into());
                assert!(resume_command(&r, &r.cwd, "zsh").is_none(), "{provider}");
            }
        }
    }

    #[test]
    fn fresh_session_reuses_options_without_the_conversation() {
        let mut r = record("gemini");
        r.conversation_id = Some("0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51".into());
        assert_eq!(
            fresh_command(&r, "zsh").unwrap(),
            "gemini '--model' 'test-model'"
        );
        r.resume_options = None;
        assert!(fresh_command(&r, "zsh").is_none());
    }

    #[test]
    fn custom_agents_use_their_recorded_descriptor() {
        let mut r = record("custom:acme");
        r.executable = "acme".into();
        r.conversation_id = Some("0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51".into());
        // Unknown provider without a descriptor: never resumed.
        assert!(resume_command(&r, &r.cwd, "sh").is_none());
        r.recovery = Some(SessionRecovery {
            resume: vec!["--conversation".into(), agent_recovery::ID.into()],
            ..agent_recovery::builtin("gemini").unwrap()
        });
        assert_eq!(
            resume_command(&r, &r.cwd, "sh").unwrap(),
            "acme '--model' 'test-model' '--conversation' '0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51'"
        );
    }

    #[test]
    fn only_agents_with_exact_identity_are_wrapped() {
        let pane = Uuid::new_v4();
        let helper = Path::new("/app");
        for agent in [
            "gemini --approval-mode=auto_edit",
            "qwen",
            "copilot",
            "cursor-agent",
        ] {
            assert_ne!(wrap_command_with_helper(pane, "sh", agent, helper), agent);
        }
        let user_config =
            ["droid", "muse"].map(|agent| wrap_command_with_helper(pane, "sh", agent, helper));
        assert_eq!(user_config != ["droid", "muse"], cfg!(unix));
        for agent in ["crush", "vibe", "auggie", "goose"] {
            assert_eq!(wrap_command_with_helper(pane, "sh", agent, helper), agent);
        }
    }

    fn event(id: &str, name: &str, source: Option<&str>) -> HookEvent {
        HookEvent {
            session_id: id.into(),
            event: name.into(),
            source: source.map(str::to_owned),
            subagent: false,
            last_message: None,
        }
    }

    #[test]
    fn activity_notifications_dedupe_and_do_not_replay_on_reconnect() {
        let activity = AgentActivity {
            generation: Uuid::new_v4(),
            conversation_id: "root".into(),
            event: "Stop".into(),
            at_ms: 20,
        };
        assert_eq!(activity.notification_after(None), None);
        assert_eq!(
            activity.notification_after(Some(&(activity.generation, 20, "Stop".into()))),
            None
        );
        assert_eq!(
            activity.notification_after(Some(&(Uuid::new_v4(), 10, "Start".into()))),
            None
        );
        assert_eq!(
            activity.notification_after(Some(&(activity.generation, 10, "Stop".into()))),
            Some("Finished responding")
        );
        // Going quiet isn't news: nothing says it finished.
        let quiet = AgentActivity {
            generation: activity.generation,
            conversation_id: activity.conversation_id.clone(),
            event: ACTIVITY_QUIET.into(),
            at_ms: 30,
        };
        assert_eq!(
            quiet.notification_after(Some(&(activity.generation, 10, "Start".into()))),
            None
        );
        assert!(!between_turns(Some(ACTIVITY_QUIET), true));
        for event in ["PermissionRequest", "Failed"] {
            let next = AgentActivity {
                event: event.into(),
                ..activity.clone()
            };
            assert!(next
                .notification_after(Some(&(activity.generation, 10, "Start".into())))
                .is_some());
        }
    }

    #[test]
    fn activity_tracks_turns_not_process_lifetime() {
        for (event_name, state) in [
            ("SessionStart", None),
            ("UserPromptSubmit", Some("Start")),
            ("PermissionRequest", Some("PermissionRequest")),
            ("PostToolUse", Some("Start")),
            ("Stop", Some("Stop")),
            ("StopFailure", Some("Failed")),
            ("Interrupt", Some("Stop")),
        ] {
            assert_eq!(activity_event(&event("root", event_name, None)), state);
        }
        let child = HookEvent::parse(
            r#"{"session_id":"root","hook_event_name":"Stop","agent_id":"child"}"#,
        )
        .unwrap();
        assert_eq!(activity_event(&child), None);
    }

    #[test]
    fn codex_installs_activity_hooks_in_addition_to_identity() {
        let config = codex_capture_config("recorder");
        for event in [
            "SessionStart",
            "UserPromptSubmit",
            "Stop",
            "PermissionRequest",
            "Interrupt",
        ] {
            assert!(config
                .iter()
                .any(|arg| arg.starts_with(&format!("hooks.{event}="))));
        }
    }

    #[test]
    fn hook_reports_track_identity_and_use() {
        let mut r = record("claude");
        r.conversation_id = None;
        r.used = false;
        assert!(r.apply_hook(&event("a", "SessionStart", Some("startup")), false));
        assert_eq!(r.conversation_id.as_deref(), Some("a"));
        assert!(!r.used);
        assert!(r.apply_hook(&event("a", "UserPromptSubmit", None), false));
        assert!(r.used);
        // /clear starts an empty conversation; picking one resumes a used one.
        assert!(r.apply_hook(&event("b", "SessionStart", Some("clear")), false));
        assert_eq!((r.conversation_id.as_deref(), r.used), (Some("b"), false));
        assert!(r.apply_hook(&event("c", "SessionStart", Some("resume")), false));
        assert_eq!((r.conversation_id.as_deref(), r.used), (Some("c"), true));
        assert!(!r.apply_hook(&event("c", "SessionStart", Some("compact")), false));
    }

    #[test]
    fn user_level_hooks_ignore_nested_runs_of_the_same_agent() {
        let mut r = record("muse");
        r.conversation_id = None;
        r.used = false;
        assert!(r.apply_hook(&event("own", "SessionStart", Some("startup")), true));
        // A nested run inside the pane reports its own startup and prompts.
        assert!(!r.apply_hook(&event("nested", "SessionStart", Some("startup")), true));
        assert!(!r.apply_hook(&event("nested", "UserPromptSubmit", None), true));
        assert_eq!((r.conversation_id.as_deref(), r.used), (Some("own"), false));
        assert!(r.apply_hook(&event("own", "UserPromptSubmit", None), true));
        assert!(r.used);
        HookEvent::parse(
            r#"{"session_id":"x","hook_event_name":"SessionStart","source":"startup"}"#,
        )
        .unwrap();
        assert!(HookEvent::parse(r#"{"hook_event_name":"Stop"}"#).is_err());
    }

    #[test]
    fn stop_reports_keep_the_last_reply() {
        let stop = HookEvent::parse(
            r#"{"session_id":"x","hook_event_name":"Stop","last_assistant_message":"All clear"}"#,
        )
        .unwrap();
        assert_eq!(stop.last_message.as_deref(), Some("All clear"));
        let blank = HookEvent::parse(
            r#"{"session_id":"x","hook_event_name":"Stop","last_assistant_message":"  "}"#,
        )
        .unwrap();
        assert_eq!(blank.last_message, None);
        assert_eq!(clip("short", 10), "short");
        // Never splits a character.
        assert_eq!(clip("héllo", 2), "h…");
    }

    #[test]
    fn only_unused_conversations_are_started_over() {
        let mut r = record("gemini");
        r.conversation_id = Some("0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51".into());
        r.resumed = true;
        r.active = false;
        r.last_exit_code = Some(1);
        r.used = false;
        assert!(r.nothing_to_resume());
        // A used conversation that fails to resume is reported, never replaced.
        r.used = true;
        assert!(!r.nothing_to_resume());
        // A never-named conversation (created lazily by the agent) was unused.
        let mut lazy = record("opencode");
        lazy.conversation_id = None;
        lazy.used = false;
        assert!(lazy.nothing_to_resume());
        // Records from before usage tracking count as used.
        let legacy: AgentSession = serde_json::from_value({
            let mut v = serde_json::to_value(&lazy).unwrap();
            v.as_object_mut().unwrap().remove("used");
            v
        })
        .unwrap();
        assert!(legacy.used && !legacy.nothing_to_resume());
        // Starting over keeps the id Dragent chose; hook agents get a new one.
        assert!(start_over_command(&r, "zsh")
            .unwrap()
            .ends_with("'--session-id' '0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51'"));
        assert_eq!(
            start_over_command(&record("claude"), "zsh").unwrap(),
            "claude '--model' 'test-model'"
        );
    }

    #[test]
    fn an_npm_shim_names_the_script_it_runs() {
        // What npm writes for a package's bin (trimmed).
        let shim = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";
        let dir = Path::new("/npm");
        assert_eq!(
            npm_shim_target(shim, dir),
            Some(PathBuf::from(
                "/npm/node_modules/@openai/codex/bin/codex.js"
            ))
        );
        // A shim that runs a program directly.
        assert_eq!(
            npm_shim_target("@\"%~dp0\\bin\\tool.exe\" %*", dir),
            Some(PathBuf::from("/npm/bin/tool.exe"))
        );
        // Anything else is left alone.
        assert_eq!(
            npm_shim_target("@echo off\r\nnode %~dp0\\x.js %*", dir),
            None
        );
        assert_eq!(npm_shim_target("IF EXIST \"%dp0%\\node.exe\" (", dir), None);
    }

    #[test]
    fn windows_style_program_resolution_finds_npm_shims() {
        let dirs = vec![PathBuf::from("/a"), PathBuf::from("/npm")];
        let exts = ".COM;.EXE;.BAT;.CMD";
        let exists = |files: &'static [&'static str]| {
            move |p: &Path| files.iter().any(|f| Path::new(f) == p)
        };
        // npm installs `codex.cmd`; the shell found it through PATHEXT.
        assert_eq!(
            resolve_program("codex", dirs.clone(), exts, exists(&["/npm/codex.CMD"])),
            Some(PathBuf::from("/npm/codex.CMD"))
        );
        // PATH order first, then PATHEXT order.
        assert_eq!(
            resolve_program(
                "claude",
                dirs.clone(),
                exts,
                exists(&["/a/claude.CMD", "/npm/claude.EXE"])
            ),
            Some(PathBuf::from("/a/claude.CMD"))
        );
        // Explicit extensions and missing programs are left to the OS.
        assert_eq!(
            resolve_program("claude.exe", dirs.clone(), exts, exists(&[])),
            None
        );
        assert_eq!(
            resolve_program("missing", dirs.clone(), exts, exists(&[])),
            None
        );
        assert_eq!(
            resolve_program("/tools/kimi", dirs, exts, exists(&["/tools/kimi.EXE"])),
            Some(PathBuf::from("/tools/kimi.EXE"))
        );
    }

    fn wake_scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dragent-wake-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn wake_requests_round_trip_and_clear() {
        let dir = wake_scratch();
        let pane = Uuid::new_v4();
        assert!(take_wake_requests_in(&dir).is_empty());
        request_wake_in(&dir, pane, "team news").unwrap();
        let taken = take_wake_requests_in(&dir);
        assert_eq!(taken, vec![(pane, "team news".to_string())]);
        // Taking clears: nothing left.
        assert!(take_wake_requests_in(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wake_requests_keep_only_the_latest_reason() {
        let dir = wake_scratch();
        let pane = Uuid::new_v4();
        request_wake_in(&dir, pane, "first").unwrap();
        request_wake_in(&dir, pane, "second").unwrap();
        let taken = take_wake_requests_in(&dir);
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, pane);
        assert_eq!(taken[0].1, "second");
        assert!(take_wake_requests_in(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wake_requests_cover_many_panes_and_skip_non_panes() {
        let dir = wake_scratch();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        request_wake_in(&dir, a, "a").unwrap();
        request_wake_in(&dir, b, "b").unwrap();
        std::fs::write(dir.join("not-a-uuid.json"), b"{}").unwrap();
        std::fs::write(dir.join(".taken-stale"), b"stale").unwrap();
        let mut taken = take_wake_requests_in(&dir);
        taken.sort_by_key(|(pane, _)| *pane);
        // Sorted the same way as the result, whichever uuid sorts first.
        let mut expected = vec![(a, "a".to_string()), (b, "b".to_string())];
        expected.sort_by_key(|(pane, _)| *pane);
        assert_eq!(taken, expected);
        // A request written after take starts is never lost: it stays for
        // the next take (or is returned now), never deleted unseen.
        request_wake_in(&dir, a, "again").unwrap();
        let taken = take_wake_requests_in(&dir);
        assert_eq!(taken, vec![(a, "again".to_string())]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wake_request_without_a_session_record_is_a_quiet_no_op() {
        // A random pane has no session record: must succeed without writing.
        let pane = Uuid::new_v4();
        assert!(load(pane).is_none());
        assert!(request_wake(pane, "news").is_ok());
        assert!(!is_asleep(pane));
    }
