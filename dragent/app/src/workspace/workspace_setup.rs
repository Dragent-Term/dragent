//! Workspace setup scripts: automatic init for new worktrees, kept
//! behind a content trust.
//!
//! A project's `.dragent/workspace.json` can run commands when a
//! worktree is created (`init`), start services (`launch` profiles —
//! the sidebar's Start dev) and run steps before its checkout is
//! deleted (`cleanup`). Init runs automatically once the exact config
//! content is trusted: this config's hash was approved in the review
//! dialog, or — for a project trusted whole in the workspace trust
//! store (the original gate) with no hash approval yet — the current
//! split hashes are seeded from that project trust on first encounter
//! (see `resolve_setup_trust`). From then on only the exact hashes
//! gate: editing any step changes the hash and asks again. The
//! sidebar card (see `SetupCardState`) is
//! where an untrusted or not-yet-run setup surfaces; the review
//! dialog shows exactly what would run.
//!
//! Implementation is split into sibling modules under `workspace_setup/`
//! (trust, auto_init, lifecycle, recipes, project_actions, card,
//! detected, setup_run) to keep every file under the size limit;
//! this file re-exports their public surface.

mod auto_init;
mod card;
mod detected;
mod lifecycle;
mod project_actions;
mod recipes;
mod remote_card;
mod setup_run;
mod trust;

pub(crate) use auto_init::{
    anchor_cleanup_trusted, init_at_creation, maybe_init_task_folder, maybe_init_worktree,
};
pub(crate) use card::{setup_card_for, SetupCardState};
pub(crate) use detected::{detect_setup_candidate, SetupCandidate};
pub(crate) use lifecycle::{
    effective_config, effective_config_peek, effective_config_preview,
    effective_config_preview_peek, planned_default_tabs, PlannedDefaultTab,
};
pub(crate) use project_actions::{
    action_run_is_live, claim_settle, completed_block_is_agent, finish_action_run,
    prune_stale_action_runs, settle_hook_plan, take_action_run, ProjectActionRow, ProjectActionRun,
    ProjectActionState,
};
pub(crate) use recipes::run_recipe_mode_gated;
pub(crate) use remote_card::RemoteSetupCache;
pub(crate) use setup_run::{
    clear_setup_running_for_tab, launch_profiles_for, missing_setup_env, prune_setup_running,
    setup_running_alive, LaunchProfileRow, SetupReview,
};
pub(crate) use trust::{
    cleanup_trusted, config_is_trusted, folder_config_trusted, folder_trust_key, state_dir,
};

#[cfg(test)]
mod tests {
    use super::{
        auto_init::*, card::*, detected::*, lifecycle::*, project_actions::*, recipes::*,
        setup_run::*, trust::*,
    };
    use dragent_workspace_setup::config::{cleanup_hash, config_hash, setup_hash, WorkspaceConfig};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    #[test]
    fn trust_covers_current_and_approved_earlier_content() {
        let mut store = TrustedConfigs::default();
        assert!(!store.is_trusted("repo", "sha256:a", "sha256:a"));
        store.trust("repo", "sha256:a");
        assert!(store.is_trusted("repo", "sha256:a", "sha256:a"));
        store.trust("repo", "sha256:b");
        assert!(store.is_trusted("repo", "sha256:b", "sha256:b"));
        // Switching back to the earlier branch content stays approved.
        assert!(store.is_trusted("repo", "sha256:a", "sha256:a"));
        assert!(!store.is_trusted("repo", "sha256:c", "sha256:c"));
        assert!(!store.is_trusted("other", "sha256:b", "sha256:b"));
    }

    #[test]
    fn split_trust_is_independent_per_half() {
        // Editing only cleanup must not re-ask for setup, and vice versa.
        let mut store = TrustedConfigs::default();
        store.trust("repo", "setup:1");
        store.trust_cleanup("repo", "cleanup:1");
        assert!(store.is_trusted("repo", "setup:1", "whole:1"));
        assert!(store.is_cleanup_trusted("repo", "cleanup:1", "whole:1"));
        // Cleanup edited: setup still trusted, cleanup re-asks.
        assert!(store.is_trusted("repo", "setup:1", "whole:2"));
        assert!(!store.is_cleanup_trusted("repo", "cleanup:2", "whole:2"));
        store.trust_cleanup("repo", "cleanup:2");
        assert!(store.is_cleanup_trusted("repo", "cleanup:2", "whole:2"));
        // Setup edited: cleanup still trusted, setup re-asks.
        assert!(store.is_cleanup_trusted("repo", "cleanup:2", "whole:3"));
        assert!(!store.is_trusted("repo", "setup:2", "whole:3"));
        // Approvals never leak across repos.
        assert!(!store.is_cleanup_trusted("other", "cleanup:2", "whole:3"));
    }

    #[test]
    fn legacy_whole_config_approval_seeds_both_halves() {
        // A pre-split entry (no split fields) approves both halves
        // for exactly the content it approved, and nothing else.
        let mut store: TrustedConfigs = serde_json::from_str(
            r#"{"repos":{"repo":{"hash":"sha256:whole","previous":[],"approved_at_ms":1}}}"#,
        )
        .unwrap();
        assert!(store.migrate_legacy());
        assert!(!store.migrate_legacy(), "migration is one-shot");
        assert!(store.is_trusted("repo", "setup:anything", "sha256:whole"));
        assert!(store.is_cleanup_trusted("repo", "cleanup:anything", "sha256:whole"));
        assert!(!store.is_trusted("repo", "setup:anything", "sha256:other"));
        assert!(!store.is_cleanup_trusted("repo", "cleanup:anything", "sha256:other"));
    }

    #[test]
    fn project_trust_seeds_hashes_once_then_edits_reask() {
        // (4) No project trust and no hash approval: unchanged
        // untrusted outcome, and nothing is seeded.
        let mut store = TrustedConfigs::default();
        let (setup_ok, cleanup_ok, seeded) =
            store.trust_or_seed("repo", "setup:1", "cleanup:1", "whole:1", false);
        assert!(!setup_ok && !cleanup_ok && !seeded);
        assert!(!store.repos.contains_key("repo"));

        // (1) Project-trusted with no hash entry yet: first encounter
        // seeds both split halves for the current content, so the
        // card/auto-init can run it. Seeding is idempotent.
        let (setup_ok, cleanup_ok, seeded) =
            store.trust_or_seed("repo", "setup:1", "cleanup:1", "whole:1", true);
        assert!(setup_ok && cleanup_ok && seeded);
        let (setup_ok, cleanup_ok, seeded) =
            store.trust_or_seed("repo", "setup:1", "cleanup:1", "whole:1", true);
        assert!(setup_ok && cleanup_ok && !seeded, "seeding is one-shot");

        // (2) Editing init afterwards: setup re-asks (no re-seed from
        // the still-trusted project) while cleanup stays trusted.
        let (setup_ok, cleanup_ok, seeded) =
            store.trust_or_seed("repo", "setup:2", "cleanup:1", "whole:2", true);
        assert!(!setup_ok && cleanup_ok && !seeded);

        // (3) Editing cleanup only: setup stays trusted, cleanup
        // re-asks — the split halves stay independent after seeding.
        let (setup_ok, cleanup_ok, seeded) =
            store.trust_or_seed("repo", "setup:1", "cleanup:2", "whole:3", true);
        assert!(setup_ok && !cleanup_ok && !seeded);

        // Approving the new cleanup in review trusts only that half.
        store.trust_cleanup("repo", "cleanup:2");
        let (setup_ok, cleanup_ok, _) =
            store.trust_or_seed("repo", "setup:1", "cleanup:2", "whole:3", true);
        assert!(setup_ok && cleanup_ok);
    }

    #[test]
    fn existing_hash_approval_blocks_project_trust_seeding() {
        // A project that already has a (review-approved) hash entry
        // gates on exact hashes only: whole-project trust must not
        // silently bless edited content by re-seeding.
        let mut store = TrustedConfigs::default();
        store.trust("repo", "setup:approved");
        store.trust_cleanup("repo", "cleanup:approved");
        let (setup_ok, cleanup_ok, seeded) =
            store.trust_or_seed("repo", "setup:edited", "cleanup:edited", "whole:x", true);
        assert!(!setup_ok && !cleanup_ok && !seeded);
        // The approved content itself still passes.
        let (setup_ok, cleanup_ok, seeded) = store.trust_or_seed(
            "repo",
            "setup:approved",
            "cleanup:approved",
            "whole:y",
            true,
        );
        assert!(setup_ok && cleanup_ok && !seeded);
    }

    #[test]
    fn failed_seed_persist_fails_closed() {
        // Seeding that cannot be recorded must not present as
        // trusted for this run; a recording seed trusts both halves.
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"echo hi"}],"cleanup":[{"shell":"echo bye"}]}"#,
        )
        .unwrap();
        let mut store = TrustedConfigs::default();
        let (setup_ok, cleanup_ok) =
            resolve_setup_trust(&mut store, "repo", &config, true, &|_| false);
        assert!(!setup_ok && !cleanup_ok);

        let mut store = TrustedConfigs::default();
        let (setup_ok, cleanup_ok) =
            resolve_setup_trust(&mut store, "repo", &config, true, &|_| true);
        assert!(setup_ok && cleanup_ok);
        // And afterwards the exact hashes gate without project trust.
        let (setup_ok, cleanup_ok) =
            resolve_setup_trust(&mut store, "repo", &config, false, &|_| true);
        assert!(setup_ok && cleanup_ok);
    }

    #[test]
    fn default_tab_commands_run_only_when_trusted() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"default_tabs":[{"title":"Dev","color":"green","command":"npm run dev"},{"command":"make logs"}]}"#,
        )
        .unwrap();
        let untrusted = planned_default_tabs(&config, false);
        assert_eq!(untrusted.len(), 2);
        assert!(untrusted.iter().all(|tab| tab.command.is_none()));
        assert_eq!(untrusted[0].title.as_deref(), Some("Dev"));
        assert_eq!(untrusted[0].color_role.as_deref(), Some("green"));
        let trusted = planned_default_tabs(&config, true);
        assert_eq!(trusted[0].command.as_deref(), Some("npm run dev"));
        assert_eq!(trusted[1].command.as_deref(), Some("make logs"));
    }

    #[test]
    fn settle_claim_dedupes_one_finished_turn() {
        let mut handled = std::collections::HashMap::new();
        assert!(claim_settle(&mut handled, Path::new("/repo"), 1_000));
        // The same stop reported again (another completion path for
        // the same pane) must not re-run the settle hooks.
        assert!(!claim_settle(&mut handled, Path::new("/repo"), 1_000));
        assert!(!claim_settle(&mut handled, Path::new("/repo"), 500));
        // The next finished turn runs them again; other workspaces
        // are independent.
        assert!(claim_settle(&mut handled, Path::new("/repo"), 2_000));
        assert!(claim_settle(&mut handled, Path::new("/other"), 1_000));
    }

    fn action_run(tab_id: usize, command: &str, running: bool) -> ProjectActionRun {
        ProjectActionRun {
            tab_id,
            command: command.to_string(),
            running,
            exit_code: None,
        }
    }

    #[test]
    fn stale_action_run_entry_never_blocks_a_manual_run() {
        // The create action's terminal closed without pruning: its
        // entry lingers, but the run must not count as live.
        let mut runs: std::collections::HashMap<(PathBuf, String), ProjectActionRun> =
            std::collections::HashMap::new();
        runs.insert(
            (PathBuf::from("/repo"), "qa-manual".into()),
            action_run(7, "make qa", true),
        );
        runs.insert(
            (PathBuf::from("/repo"), "qa-long".into()),
            action_run(8, "sleep 120", true),
        );
        let live = [8usize];
        assert!(!action_run_is_live(
            &runs,
            Path::new("/repo"),
            "qa-manual",
            &live
        ));
        assert!(action_run_is_live(
            &runs,
            Path::new("/repo"),
            "qa-long",
            &live
        ));
        assert!(prune_stale_action_runs(&mut runs, &live));
        assert!(!runs.contains_key(&(PathBuf::from("/repo"), "qa-manual".into())));
        assert!(runs.contains_key(&(PathBuf::from("/repo"), "qa-long".into())));
        // Pruning again is a no-op.
        assert!(!prune_stale_action_runs(&mut runs, &live));
    }

    #[test]
    fn settle_plan_stops_long_running_action_then_runs_settle_once() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[
                {"id":"qa-long","name":"Long","command":"sleep 120","stop_on_settle":true},
                {"id":"qa-settle","name":"Settle","command":"echo done","run_on_settle":true},
                {"id":"qa-both","name":"Both","command":"echo both","run_on_settle":false,"stop_on_settle":true}
            ]}"#,
        )
        .unwrap();
        let (stops, settle) = settle_hook_plan(&config);
        assert_eq!(stops, vec!["qa-long".to_string(), "qa-both".to_string()]);
        assert_eq!(settle.as_deref(), Some("qa-settle"));
        // One finished turn claims exactly once (repeated stop
        // records for the same turn dedupe), the next turn claims
        // again — the plan above then fires once per claim.
        let mut handled = std::collections::HashMap::new();
        assert!(claim_settle(&mut handled, Path::new("/repo"), 42));
        assert!(!claim_settle(&mut handled, Path::new("/repo"), 42));
    }

    #[test]
    fn settle_plan_never_stops_the_settle_action_itself() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[
                {"id":"qa-settle","name":"Settle","command":"echo done","run_on_settle":true,"stop_on_settle":true}
            ]}"#,
        )
        .unwrap();
        let (stops, settle) = settle_hook_plan(&config);
        assert!(stops.is_empty());
        assert_eq!(settle.as_deref(), Some("qa-settle"));
    }

    #[test]
    fn stopping_an_action_takes_its_run_entry() {
        // Taking the entry hands the caller the run being stopped;
        // a second take (or another root's) finds nothing.
        let mut runs: std::collections::HashMap<(PathBuf, String), ProjectActionRun> =
            std::collections::HashMap::new();
        runs.insert(
            (PathBuf::from("/repo"), "qa-long".into()),
            action_run(3, "sleep 120", true),
        );
        assert_eq!(
            take_action_run(&mut runs, Path::new("/repo"), "qa-long"),
            Some(action_run(3, "sleep 120", true))
        );
        assert_eq!(
            take_action_run(&mut runs, Path::new("/repo"), "qa-long"),
            None
        );
        assert_eq!(
            take_action_run(&mut runs, Path::new("/other"), "qa-long"),
            None
        );
    }

    #[test]
    fn completed_agent_block_is_recognised_by_its_command() {
        // A shell tab that ran an agent CLI: live detection is gone by
        // completion time, but the block's command still names it, so
        // the turn registers a stop and settle hooks can fire.
        assert!(completed_block_is_agent("claude"));
        assert!(completed_block_is_agent("/opt/homebrew/bin/codex --resume"));
        assert!(completed_block_is_agent("opencode ."));
        assert!(!completed_block_is_agent("cargo test"));
        assert!(!completed_block_is_agent("sleep 120"));
        assert!(!completed_block_is_agent(""));
    }

    #[test]
    fn action_env_carries_dragent_vars_for_the_session_environment() {
        // The DRAGENT_* variables travel as the PTY session's
        // environment, never as typed shell lines — so every shell
        // (bash/zsh/fish/PowerShell/cmd) sees them identically.
        let env = dragent_env("/work/main", "/work/tree");
        assert_eq!(
            env.get("DRAGENT_ROOT_PATH").map(String::as_str),
            Some("/work/main")
        );
        assert_eq!(
            env.get("DRAGENT_WORKSPACE_PATH").map(String::as_str),
            Some("/work/tree")
        );
        assert_eq!(
            env.get("DRAGENT_WORKSPACE_NAME").map(String::as_str),
            Some("tree")
        );
        // Windows-style separators split the same way.
        let env = dragent_env("C:\\work\\main", "C:\\work\\tree");
        assert_eq!(
            env.get("DRAGENT_WORKSPACE_NAME").map(String::as_str),
            Some("tree")
        );
        // Remote path strings (translated by the caller) pass through.
        let env = dragent_env("/home/dev/main", "/home/dev/tree");
        assert_eq!(
            env.get("DRAGENT_ROOT_PATH").map(String::as_str),
            Some("/home/dev/main")
        );
    }

    #[test]
    fn action_command_text_is_only_the_users_command() {
        // Multi-line commands are preserved verbatim; nothing internal
        // (no exports, no leading-space tricks) is prepended.
        assert_eq!(
            action_command_text("make test\nmake lint\n"),
            "make test\nmake lint"
        );
        assert_eq!(action_command_text("npm run dev"), "npm run dev");
        assert!(!action_command_text("echo $DRAGENT_ROOT_PATH").contains("export"));
    }

    #[test]
    fn finished_run_is_not_running_and_survives_prune_while_tab_open() {
        let key = (PathBuf::from("/repo"), "qa".to_string());
        let mut runs = std::collections::HashMap::new();
        runs.insert(key.clone(), action_run(9, "make qa", true));
        let live = [9usize];
        assert_eq!(
            action_state_of(&runs, Path::new("/repo"), "qa", &live),
            ProjectActionState::Running
        );
        assert!(action_run_is_live(&runs, Path::new("/repo"), "qa", &live));

        // The command's block completed: finished with its exit code,
        // no longer "running" (the sidebar shows Run again), and the
        // entry stays while its tab is open.
        assert!(finish_action_run(&mut runs, 9, "make qa", Some(0)));
        assert_eq!(
            action_state_of(&runs, Path::new("/repo"), "qa", &live),
            ProjectActionState::Finished { exit_code: Some(0) }
        );
        assert!(!action_run_is_live(&runs, Path::new("/repo"), "qa", &live));
        assert!(!prune_stale_action_runs(&mut runs, &live));
        assert!(runs.contains_key(&key));

        // Once the tab closes the entry is stale and reads Idle.
        assert!(prune_stale_action_runs(&mut runs, &[]));
        assert_eq!(
            action_state_of(&runs, Path::new("/repo"), "qa", &[]),
            ProjectActionState::Idle
        );
    }

    #[test]
    fn finish_matches_only_the_submitted_command_in_its_tab() {
        let mut runs = std::collections::HashMap::new();
        runs.insert(
            (PathBuf::from("/repo"), "qa".to_string()),
            action_run(9, "make qa", true),
        );
        // A different tab, or a different command in the same tab
        // (the person running something else by hand), must not
        // finish the action's run.
        assert!(!finish_action_run(&mut runs, 10, "make qa", Some(0)));
        assert!(!finish_action_run(&mut runs, 9, "ls -la", Some(0)));
        assert!(action_run_is_live(&runs, Path::new("/repo"), "qa", &[9]));
        // The submitted command completing (here: interrupted, 130)
        // finishes it exactly once.
        assert!(finish_action_run(&mut runs, 9, "make qa", Some(130)));
        assert!(!finish_action_run(&mut runs, 9, "make qa", Some(130)));
        assert_eq!(
            action_state_of(&runs, Path::new("/repo"), "qa", &[9]),
            ProjectActionState::Finished {
                exit_code: Some(130)
            }
        );
    }

    #[test]
    fn setup_script_posix_honours_step_env_without_exports() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"make build","env":{"FOO":"bar"},"cwd":"sub"}]}"#,
        )
        .unwrap();
        let script = visible_setup_script(Path::new("/work/tree"), &config, "/bin/zsh");
        assert!(!script.contains("export DRAGENT"), "{script}");
        assert!(!script.contains("export "), "{script}");
        assert!(script.contains("FOO='bar' make build"), "{script}");
        assert!(script.contains("(cd -- '/work/tree/sub' && "), "{script}");
        assert!(script.contains("printf '\\n$ %s\\n'"), "{script}");
    }

    #[test]
    fn setup_script_powershell_uses_native_syntax() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"make build","env":{"FOO":"bar"},"cwd":"sub"}]}"#,
        )
        .unwrap();
        let script = visible_setup_script(Path::new("C:\\work\\tree"), &config, "powershell.exe");
        assert!(!script.contains("export"), "{script}");
        assert!(!script.contains("printf"), "{script}");
        assert!(script.contains("Write-Host"), "{script}");
        assert!(script.contains("$env:FOO = 'bar'"), "{script}");
        assert!(script.contains("Push-Location 'C:\\work\\tree"), "{script}");
        assert!(script.contains("Pop-Location"), "{script}");
    }

    #[test]
    fn setup_script_cmd_uses_native_syntax() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"make build","env":{"FOO":"bar"},"cwd":"sub"}]}"#,
        )
        .unwrap();
        let script = visible_setup_script(Path::new("C:\\work\\tree"), &config, "cmd.exe");
        assert!(!script.contains("export"), "{script}");
        assert!(!script.contains("printf"), "{script}");
        assert!(script.contains("echo $ make build"), "{script}");
        assert!(script.contains("setlocal"), "{script}");
        assert!(script.contains("set \"FOO=bar\""), "{script}");
        assert!(script.contains("pushd \"C:\\work\\tree"), "{script}");
        assert!(script.contains("sub\""), "{script}");
        assert!(script.contains("&& popd && endlocal"), "{script}");
        assert!(script.contains("|| (echo Setup step failed:"), "{script}");
        assert!(script.contains("& endlocal)"), "{script}");
    }

    #[test]
    fn cmd_escaping_doubles_percent_and_carets_specials_outside_quotes() {
        // Inside the quoted `set` value, `& | < > ^` are literal and
        // must stay bare, while `%` is doubled; a quote char closes,
        // caret-escapes, and reopens.
        assert_eq!(cmd_quote("a&b|c<d>e^f%g"), "\"a&b|c<d>e^f%%g\"");
        assert_eq!(cmd_quote("say \"hi\""), "\"say \"^\"hi\"^\"\"");
        assert_eq!(cmd_quoted_content("100%\nnext"), "100%% next");
        // The unquoted echo header escapes every cmd special.
        assert_eq!(cmd_escape_echo("a%b^c&d|e<f>g"), "a%%b^^c^&d^|e^<f^>g");
        // A step env value with specials lands escaped in the script,
        // and a `run` argv is double-quoted for cmd.
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"run":["tool","a&b","%PATH%"],"env":{"K":"x|y%z"}}]}"#,
        )
        .unwrap();
        let script = visible_setup_script(Path::new("C:\\work\\tree"), &config, "cmd.exe");
        assert!(script.contains("set \"K=x|y%%z\""), "{script}");
        assert!(script.contains("\"tool\" \"a&b\" \"%%PATH%%\""), "{script}");
        assert!(script.contains("&& endlocal ||"), "{script}");
        assert!(!script.contains("popd"), "{script}");
    }

    #[test]
    fn refresh_script_uses_refresh_steps_not_init() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"make init"}],"refresh":[{"shell":"make refresh","cwd":"sub"}]}"#,
        )
        .unwrap();
        let script = visible_refresh_script(Path::new("/work/tree"), &config, "/bin/zsh");
        assert!(script.contains("make refresh"), "{script}");
        assert!(!script.contains("make init"), "{script}");
        let cmd = visible_refresh_script(Path::new("C:\\work\\tree"), &config, "cmd.exe");
        assert!(cmd.contains("pushd \"C:\\work\\tree"), "{cmd}");
        assert!(cmd.contains("sub\""), "{cmd}");
        assert!(cmd.contains("make refresh && popd && endlocal"), "{cmd}");
    }

    #[test]
    fn remote_recipe_notice_only_for_remote_create_recipes() {
        let config: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"environment_recipes":[{"id":"dev","name":"Dev env","create":"make env"}]}"#,
        )
        .unwrap();
        let remote = crate::remote_fs::alias("m-test-machine", "/home/dev/app");
        // A stand-in path with this synthetic content is not
        // dismissed in any real trust store, so the notice shows.
        match remote_recipe_notice(&remote, &config) {
            Some(SetupCardState::RemoteRecipeNotice { recipe, .. }) => {
                assert_eq!(recipe, "Dev env");
            }
            other => panic!("expected remote recipe notice, got {other:?}"),
        }
        // Local worktrees run the recipe headlessly: no notice.
        assert!(remote_recipe_notice(Path::new("/work/tree"), &config).is_none());
        // No create command: nothing to run visibly.
        let bare: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert!(remote_recipe_notice(&remote, &bare).is_none());
    }

    #[test]
    fn setup_step_env_prefix_matches_the_shell() {
        use dragent_shell_hooks::ShellKind;
        let env = BTreeMap::from([("FOO".to_string(), "bar".to_string())]);
        assert_eq!(
            setup_step_env_prefix(Some(&env), ShellKind::Bash),
            "FOO='bar' "
        );
        assert_eq!(
            setup_step_env_prefix(Some(&env), ShellKind::Zsh),
            "FOO='bar' "
        );
        assert_eq!(
            setup_step_env_prefix(Some(&env), ShellKind::Fish),
            "env FOO='bar' "
        );
        assert_eq!(setup_step_env_prefix(None, ShellKind::Bash), "");
        assert_eq!(setup_step_env_prefix(Some(&env), ShellKind::Cmd), "");
    }

    #[test]
    fn refresh_claim_dedupes_the_same_commit() {
        let mut lifecycle = ScriptLifecycle::default();
        assert!(lifecycle.claim_refresh("/repo", "abc123"));
        // Same commit again: no re-run.
        assert!(!lifecycle.claim_refresh("/repo", "abc123"));
        // A new commit runs; other workspaces are independent.
        assert!(lifecycle.claim_refresh("/repo", "def456"));
        assert!(lifecycle.claim_refresh("/other", "abc123"));
        assert!(!lifecycle.claim_refresh("/other", "abc123"));
    }

    #[test]
    fn creation_ask_only_for_ask_policy() {
        let config = |policy: Option<&str>| WorkspaceConfig {
            setup_policy: policy.map(str::to_string),
            ..serde_json::from_str(r#"{"version":1}"#).unwrap()
        };
        assert!(policy_asks(&config(None)));
        assert!(policy_asks(&config(Some("ask"))));
        assert!(!policy_asks(&config(Some("run-by-default"))));
        assert!(!policy_asks(&config(Some("skip-by-default"))));
    }

    #[test]
    fn folder_trust_is_keyed_by_anchor_and_exact_content() {
        let mut store = TrustedConfigs::default();
        let key_a = folder_trust_key(Path::new("/work/anchor-a"));
        let key_b = folder_trust_key(Path::new("/work/anchor-b"));
        assert!(key_a.starts_with("local:"));
        assert_ne!(key_a, key_b);
        assert!(!store.is_folder_trusted(&key_a, "sha256:x", "sha256:x"));
        store.trust_folder(&key_a, "sha256:x");
        assert!(store.is_folder_trusted(&key_a, "sha256:x", "sha256:x"));
        // Changed content and a different anchor both stay untrusted:
        // mismatched anchor setup must never run on another approval.
        assert!(!store.is_folder_trusted(&key_a, "sha256:y", "sha256:y"));
        assert!(!store.is_folder_trusted(&key_b, "sha256:x", "sha256:x"));
        store.trust_folder(&key_a, "sha256:y");
        assert!(
            store.is_folder_trusted(&key_a, "sha256:x", "sha256:x"),
            "earlier content stays approved"
        );
        // Folder approvals never leak into repo approvals or vice versa.
        assert!(!store.is_trusted("/work/anchor-a", "sha256:y", "sha256:y"));
    }

    #[test]
    fn task_folder_init_decision_fails_closed_without_a_manifest() {
        // Regression: a task folder whose manifest is missing/corrupt
        // must NOT fall back to init from the config at the task root
        // (whole-project trust there would run changed anchor setup).
        let dir = tempfile::tempdir().unwrap();
        let anchor = dir.path().join("anchor");
        let task_root = dir.path().join("task");
        for root in [&anchor, &task_root] {
            std::fs::create_dir_all(root.join(".dragent")).unwrap();
            std::fs::write(
                root.join(".dragent/workspace.json"),
                r#"{"version":1,"setup_policy":"run-by-default","init":[{"shell":"echo hi"}]}"#,
            )
            .unwrap();
        }
        let store = dir.path().join("task-folders.json");

        // No manifest recorded: no automatic init, whatever the
        // task-root config says.
        assert!(task_folder_auto_init_at(&store, &task_root).is_none());

        // A corrupt store is likewise fail-closed.
        std::fs::write(&store, "not json").unwrap();
        assert!(task_folder_auto_init_at(&store, &task_root).is_none());

        // With a manifest, the anchor's run-by-default content decides.
        let manifest = serde_json::json!({
            "folders": {
                task_root.display().to_string(): {
                    "anchor_root": anchor.display().to_string(),
                    "task_root": task_root.display().to_string(),
                    "branch": "feature",
                    "members": [],
                    "loose_links": []
                }
            }
        });
        std::fs::write(&store, manifest.to_string()).unwrap();
        let (decided_anchor, config) =
            task_folder_auto_init_at(&store, &task_root).expect("run-by-default anchor runs");
        assert_eq!(decided_anchor, anchor);
        assert_eq!(config.init.len(), 1);

        // Same manifest, unapproved ask-policy content: still no run.
        std::fs::write(
            anchor.join(".dragent/workspace.json"),
            r#"{"version":1,"init":[{"shell":"echo hi"}]}"#,
        )
        .unwrap();
        assert!(task_folder_auto_init_at(&store, &task_root).is_none());
    }

    #[test]
    fn dismissal_is_scoped_to_the_exact_content() {
        let mut store = TrustedConfigs::default();
        store.dismiss("repo", "sha256:a");
        assert!(store.is_dismissed("repo", "sha256:a"));
        assert!(!store.is_dismissed("repo", "sha256:b"));
        // Dismissing another card for the same repository keeps the first.
        store.dismiss("repo", "sha256:b");
        assert!(store.is_dismissed("repo", "sha256:a"));
        assert!(store.is_dismissed("repo", "sha256:b"));
        store.trust("repo", "sha256:a");
        assert!(!store.is_dismissed("repo", "sha256:a"));
    }

    #[test]
    fn detects_package_manager_from_lockfile() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        let candidate = detect_setup_candidate(dir.path()).unwrap();
        assert_eq!(candidate.setup, "pnpm install");
        assert_eq!(candidate.source_label, "pnpm-lock.yaml");
        assert!(candidate.editable);
    }

    #[test]
    fn package_manager_field_wins_and_conflicting_lockfiles_skip() {
        let named = tempfile::tempdir().unwrap();
        std::fs::write(
            named.path().join("package.json"),
            r#"{"packageManager":"npm@10.0.0"}"#,
        )
        .unwrap();
        std::fs::write(named.path().join("pnpm-lock.yaml"), "").unwrap();
        let candidate = detect_setup_candidate(named.path()).unwrap();
        assert_eq!(candidate.setup, "npm install");
        assert_eq!(candidate.source_label, "package.json");

        let conflicted = tempfile::tempdir().unwrap();
        std::fs::write(conflicted.path().join("package.json"), "{}").unwrap();
        std::fs::write(conflicted.path().join("package-lock.json"), "").unwrap();
        std::fs::write(conflicted.path().join("yarn.lock"), "").unwrap();
        assert!(detect_setup_candidate(conflicted.path()).is_none());
    }

    #[test]
    fn detects_workspace_config_setup_and_teardown() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join(".superset");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(
            config_dir.join("config.json"),
            r#"{"setup":["npm ci","npm run build"],"teardown":"rm -rf node_modules"}"#,
        )
        .unwrap();
        let candidate = detect_setup_candidate(dir.path()).unwrap();
        assert_eq!(candidate.setup, "npm ci\nnpm run build");
        assert_eq!(candidate.archive.as_deref(), Some("rm -rf node_modules"));
        assert_eq!(candidate.source_label, ".superset/config.json");
        assert!(!candidate.editable);
    }

    #[test]
    fn saving_detected_setup_writes_local_override_and_preserves_launch() {
        let dir = tempfile::tempdir().unwrap();
        let dot = dir.path().join(".dragent");
        std::fs::create_dir_all(&dot).unwrap();
        std::fs::write(
            dot.join("workspace.local.json"),
            r#"{"version":1,"launch":{"dev":{"steps":[{"shell":"npm run dev"}]}}}"#,
        )
        .unwrap();
        write_detected_setup(dir.path(), "npm ci", Some("rm -rf node_modules"), None).unwrap();
        let saved: WorkspaceConfig = serde_json::from_str(
            &std::fs::read_to_string(dot.join("workspace.local.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved.init[0].shell.as_deref(), Some("npm ci"));
        assert_eq!(
            saved.cleanup[0].shell.as_deref(),
            Some("rm -rf node_modules")
        );
        assert!(saved.launch.contains_key("dev"));

        // An existing local file that does not parse is never clobbered.
        std::fs::write(dot.join("workspace.local.json"), "not json").unwrap();
        assert!(write_detected_setup(dir.path(), "npm ci", None, None).is_err());
        assert_eq!(
            std::fs::read_to_string(dot.join("workspace.local.json")).unwrap(),
            "not json"
        );
    }

    #[test]
    fn detects_devcontainer_post_create_command() {
        let dir = tempfile::tempdir().unwrap();
        let dot = dir.path().join(".devcontainer");
        std::fs::create_dir_all(&dot).unwrap();
        std::fs::write(
            dot.join("devcontainer.json"),
            r#"{"postCreateCommand":{"setup":["npm ci"]}}"#,
        )
        .unwrap();
        let candidate = detect_setup_candidate(dir.path()).unwrap();
        assert_eq!(candidate.setup, "npm ci");
        assert_eq!(candidate.source_label, ".devcontainer/devcontainer.json");
        assert!(!candidate.editable);
    }

    /// Regression (stuck "Running setup…" card): closing the Setup tab
    /// by the plain tab-close path, by surface disposal, or having the
    /// tab vanish some other way must end the running state, and the
    /// card then re-derives from config/registry instead of Running.
    #[test]
    fn setup_running_clears_when_its_tab_closes_by_any_path() {
        let root = PathBuf::from("/work/repo");
        let mut running_root = Some(root.clone());
        let mut running_tab = Some(7usize);

        // Live tab (active or parked): still running.
        assert!(setup_running_alive(running_tab, &[7, 8]));
        assert!(!prune_setup_running(
            &mut running_root,
            &mut running_tab,
            &[7, 8]
        ));
        assert_eq!(running_tab, Some(7));

        // Closing an unrelated tab does not end the run.
        assert!(!clear_setup_running_for_tab(
            &mut running_root,
            &mut running_tab,
            8
        ));
        assert_eq!(running_root.as_deref(), Some(root.as_path()));

        // Closing the Setup tab itself (plain CloseTabConfirmed and
        // surface disposal both route here) clears both fields.
        assert!(clear_setup_running_for_tab(
            &mut running_root,
            &mut running_tab,
            7
        ));
        assert!(running_root.is_none() && running_tab.is_none());

        // Tab gone without a close dispatch (never registered, removed
        // from a parked surface): pruning clears the stale state.
        running_root = Some(root.clone());
        running_tab = Some(7);
        assert!(prune_setup_running(
            &mut running_root,
            &mut running_tab,
            &[8]
        ));
        assert!(running_root.is_none() && running_tab.is_none());

        // Root-only tracking (tab never registered) is stale too.
        running_root = Some(root);
        running_tab = None;
        assert!(prune_setup_running(
            &mut running_root,
            &mut running_tab,
            &[7]
        ));
        assert!(running_root.is_none());
    }

    #[test]
    fn card_rederives_when_setup_tab_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let dot = dir.path().join(".dragent");
        std::fs::create_dir_all(&dot).unwrap();
        std::fs::write(
            dot.join("workspace.json"),
            r#"{"version":1,"setup_policy":"run-by-default","init":[{"shell":"echo hi"}]}"#,
        )
        .unwrap();
        // While the tab lives, the card is Running.
        assert!(matches!(
            setup_card_for(dir.path(), Some(dir.path())),
            Some(SetupCardState::Running { .. })
        ));
        // Tab gone: the effective running root is None and the card
        // re-derives from config/registry (trusted, never ran here).
        let effective = setup_running_alive(Some(7), &[8]).then_some(dir.path());
        assert!(matches!(
            setup_card_for(dir.path(), effective),
            Some(SetupCardState::ReadyToRun { .. })
        ));

        // The full self-heal: stale tracking (root + dead tab) pruned
        // against the live tabs, then the card re-derives — never
        // stuck on Running — and a live tab still shows Running.
        let mut running_root = Some(dir.path().to_path_buf());
        let mut running_tab = Some(7usize);
        assert!(prune_setup_running(
            &mut running_root,
            &mut running_tab,
            &[8]
        ));
        assert!(!matches!(
            setup_card_for(dir.path(), running_root.as_deref()),
            Some(SetupCardState::Running { .. })
        ));
        running_root = Some(dir.path().to_path_buf());
        running_tab = Some(7);
        assert!(!prune_setup_running(
            &mut running_root,
            &mut running_tab,
            &[7]
        ));
        assert!(matches!(
            setup_card_for(dir.path(), running_root.as_deref()),
            Some(SetupCardState::Running { .. })
        ));
    }

    #[test]
    fn card_is_not_set_without_scripts_or_detection() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            setup_card_for(dir.path(), None),
            Some(SetupCardState::NotSet { .. })
        ));
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        assert!(matches!(
            setup_card_for(dir.path(), None),
            Some(SetupCardState::Detected { .. })
        ));
    }
}
