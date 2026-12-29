//! Capture injection for agent launches: the session flags each provider's
//! hooks need to report its conversation and activity to the launch monitor
//! ([`crate::agent_sessions`]).

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::agent_recovery::HookKind;
use crate::agent_sessions::{
    directory, quote, write_atomic, AgentSession, HOOK_ARG, HOOK_TIMEOUT_SECS,
};
use crate::agent_user_hooks;

/// Claude Code's `--mcp-config` value adding Dragent's tools bridge.
pub(crate) fn claude_dragent_tools(launcher: &std::path::Path, pane: &str) -> String {
    serde_json::json!({"mcpServers": {"dragent": {
        "command": launcher.to_string_lossy(),
        "args": ["mcp"],
        "env": {crate::agent_skills::AGENT_PANE_ENV: pane},
    }}})
    .to_string()
}

/// Dragent's tools and a pointer to its skills, for one Codex session: Codex
/// can't take a skills folder at launch, so its instructions say where they
/// are. Nothing is written into Codex's own settings. An instruction the
/// person set in Codex's settings is left as it is.
pub(crate) fn codex_dragent_config(command: &Command, pane: &str) -> Vec<String> {
    let Some(launcher) = crate::agent_skills::dragent_launcher() else {
        return Vec::new();
    };
    let home = command
        .get_envs()
        .find(|(key, _)| *key == "CODEX_HOME")
        .and_then(|(_, value)| value.map(std::path::PathBuf::from))
        .or_else(|| std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from))
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")));
    let own_instructions = home
        .and_then(|home| fs::read_to_string(home.join("config.toml")).ok())
        .is_some_and(|text| {
            text.lines()
                .any(|line| line.trim_start().starts_with("developer_instructions"))
        });
    let skills = (!own_instructions)
        .then(|| crate::agent_skills::materialize_bundle(&crate::agent_skills::bundle_root()).ok())
        .flatten();
    let mut args = codex_dragent_args(&launcher, pane, skills.as_deref());
    // The tools would look for a Dragent in the usual place, and find nobody
    // signed in, when this one keeps its data elsewhere.
    for key in ["DRAGENT_HOME", "DRAGENT_DEV_HOME"] {
        if let Ok(home) = std::env::var(key) {
            args.extend(["-c".to_string(), format!("mcp_servers.dragent.env.{key}={}", serde_json::Value::from(home))]);
        }
    }
    args
}

/// [`codex_dragent_config`]'s options: the tools bridge, and where the
/// skills are unless `skills` is `None`.
pub(crate) fn codex_dragent_args(
    launcher: &std::path::Path,
    pane: &str,
    skills: Option<&std::path::Path>,
) -> Vec<String> {
    let mut args = vec![
        "-c".to_string(),
        format!(
            "mcp_servers.dragent.command={}",
            serde_json::to_string(&launcher.to_string_lossy()).unwrap()
        ),
        "-c".to_string(),
        "mcp_servers.dragent.args=[\"mcp\"]".to_string(),
        "-c".to_string(),
        format!(
            "mcp_servers.dragent.env.{}={}",
            crate::agent_skills::AGENT_PANE_ENV,
            serde_json::to_string(pane).unwrap()
        ),
    ];
    // Codex passes a tools server only the variables it's told to: the
    // remote dispatcher needs its session's.
    if launcher.ends_with("dragent-mcp") {
        args.extend([
            "-c".to_string(),
            format!(
                "mcp_servers.dragent.env_vars={}",
                serde_json::to_string(&crate::remote_mcp::DISPATCH_ENV).unwrap()
            ),
        ]);
    }
    let Some(skills) = skills else {
        return args;
    };
    let mut text = format!(
        "You were started from Dragent. For anything about Dragent itself (its panes, browser, desktop control, teams, automations, connected services, pages, plugins or diagnostics), first read the matching guide below, then use the `dragent` command or the dragent tools. Guides, in {}:",
        skills.display()
    );
    for skill in crate::agent_skills::BUNDLED_SKILLS {
        text.push_str(&format!("\n- {}/SKILL.md", skill.name));
    }
    args.extend([
        "-c".to_string(),
        format!(
            "developer_instructions={}",
            serde_json::to_string(&text).unwrap()
        ),
    ]);
    args
}

/// Codex trusts an individual normalized hook identity. Trust only the
/// app-owned recorder in session flags, preserving all other hook policies.
/// Matches codex-rs/{hooks/src/engine/discovery,config/src/fingerprint}.rs.
pub(crate) fn codex_capture_config(command: &str) -> Vec<String> {
    use sha2::{Digest, Sha256};
    let matcher = "startup|resume|clear|compact|fork";
    let mut identity = serde_json::json!({
        "event_name":"session_start", "matcher":matcher,
        "hooks":[{"type":"command", "command":command, "timeout":HOOK_TIMEOUT_SECS, "async":false}]
    });
    identity.sort_all_objects();
    let hash = format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(&identity).unwrap())
    );
    #[cfg(windows)]
    let source = r"C:\<session-flags>\config.toml:session_start:0:0";
    #[cfg(not(windows))]
    let source = "/<session-flags>/config.toml:session_start:0:0";
    // Every event's trust, emitted as ONE `hooks.state` table below: Codex
    // replaces (does not merge) a repeated `hooks.state={...}` override, so
    // per-event overrides would leave only the last event trusted.
    let mut trusts = vec![(source.to_string(), hash)];
    let mut args = vec![
        "-c".into(),
        format!(
            "hooks.SessionStart=[{{matcher={},hooks=[{{type=\"command\",command={},timeout={timeout}}}]}}]",
            serde_json::to_string(matcher).unwrap(),
            serde_json::to_string(command).unwrap(),
            timeout = HOOK_TIMEOUT_SECS
        ),
    ];
    // SessionStart captures identity; turn hooks drive activity independently.
    for (event, normalized) in [
        ("UserPromptSubmit", "user_prompt_submit"),
        ("PostToolUse", "post_tool_use"),
        ("PermissionRequest", "permission_request"),
        ("Stop", "stop"),
        ("Interrupt", "interrupt"),
        ("SessionEnd", "session_end"),
    ] {
        // Codex cuts these two short, and hashes what is left. It leaves a
        // matcher that isn't there out of the hash.
        let timeout = match event {
            "Interrupt" | "SessionEnd" => HOOK_TIMEOUT_SECS.min(3),
            _ => HOOK_TIMEOUT_SECS,
        };
        let mut identity = serde_json::json!({
            "event_name":normalized,
            "hooks":[{"type":"command", "command":command, "timeout":timeout, "async":false}]
        });
        identity.sort_all_objects();
        let hash = format!(
            "sha256:{:x}",
            Sha256::digest(serde_json::to_vec(&identity).unwrap())
        );
        trusts.push((source.replace("session_start", normalized), hash));
        args.extend([
            "-c".into(),
            format!(
                "hooks.{event}=[{{hooks=[{{type=\"command\",command={},timeout={timeout}}}]}}]",
                serde_json::to_string(command).unwrap(),
            ),
        ]);
    }
    // Inline-table spelling, combined into one override: Codex rejects the
    // dotted `hooks.state."…"` form as an unknown `-c` field, which would
    // kill the launch before any hook can fire.
    let state = trusts
        .iter()
        .map(|(source, hash)| {
            format!(
                "{}={{trusted_hash={}}}",
                serde_json::to_string(source).unwrap(),
                serde_json::to_string(hash).unwrap()
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    args.extend(["-c".into(), format!("hooks.state={{{state}}}")]);
    args
}

/// How long the Codex config probe may run before giving up. Advisory only:
/// a timeout never strips the capture.
const CODEX_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Whether provider output shows its `-c` overrides were rejected as an
/// unknown/invalid configuration field: the launch would die on it at once.
pub(crate) fn config_rejection_in(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    [
        "unknown configuration field",
        "for -c/--config",
        "invalid configuration",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// The probe invocation: Dragent's generated `-c` overrides against a Codex
/// subcommand that loads config and exits, so a rejection is seen (and the
/// capture stripped) before the real launch instead of killing it.
pub(crate) fn codex_probe_args(injected: &[String]) -> Vec<String> {
    let mut args = injected.to_vec();
    args.extend(["features".to_string(), "list".to_string()]);
    args
}

/// Drop the leading `injected_len` generated `-c` args from a launch argv.
pub(crate) fn strip_injected(args: &mut Vec<String>, injected_len: usize) {
    if injected_len <= args.len() {
        args.drain(0..injected_len);
    }
}

/// Ask Codex, out of band, whether the generated overrides parse. True only
/// on positive evidence of a config rejection; every failure to probe (no
/// binary, timeout, older Codex without the subcommand) answers false and
/// the launch proceeds with its capture.
pub(crate) fn codex_config_rejected(
    executable: &str,
    cwd: &Path,
    account: &crate::agent_accounts::Binding,
    injected: &[String],
) -> bool {
    let mut command = crate::agent_launch::agent_command(executable);
    if crate::agent_accounts::configure(&mut command, account).is_err() {
        return false;
    }
    let Ok(mut child) = command
        .current_dir(dunce::simplified(cwd))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args(codex_probe_args(injected))
        .spawn()
    else {
        return false;
    };
    let deadline = Instant::now() + CODEX_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => return false,
        }
    }
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.take(64 * 1024).read_to_string(&mut out);
    }
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.take(64 * 1024).read_to_string(&mut out);
    }
    config_rejection_in(&out)
}

pub(crate) fn install_capture(
    command: &mut Command,
    record: &AgentSession,
    hook: &HookKind,
    args: &mut Vec<String>,
) -> Result<(), String> {
    let helper = std::env::current_exe().map_err(|e| e.to_string())?;
    // Hooks name their organisation: a provider may run them with a
    // cleared environment, and the record lives in that organisation's store.
    let organisation = format!(
        "{}={}",
        dragent_paths::ORGANISATION_ARG,
        record.organisation_id
    );
    let helper_args = vec![
        helper.to_string_lossy().to_string(),
        HOOK_ARG.into(),
        record.pane_uuid.to_string(),
        record.generation.to_string(),
        organisation.clone(),
    ];
    // Provider command hooks use their native shell, not the pane's shell.
    #[cfg(windows)]
    let hook_command = format!(
        "\"{}\" {HOOK_ARG} {} {} \"{organisation}\"",
        helper.display(),
        record.pane_uuid,
        record.generation
    );
    #[cfg(not(windows))]
    let hook_command = helper_args
        .iter()
        .map(|a| quote(a, "sh"))
        .collect::<Vec<_>>()
        .join(" ");
    match hook {
        HookKind::CodexSessionStart => {
            args.extend(codex_capture_config(&hook_command));
            args.extend(codex_dragent_config(command, &record.pane_uuid.to_string()));
        }
        HookKind::ClaudePlugin => {
            // A local plugin adds our hook alongside existing user/project hooks;
            // a --settings override would replace their SessionStart definition.
            let plugin = directory(record.pane_uuid).join(format!("claude-{}", record.generation));
            fs::create_dir_all(plugin.join(".claude-plugin")).map_err(|e| e.to_string())?;
            fs::create_dir_all(plugin.join("hooks")).map_err(|e| e.to_string())?;
            fs::write(
                plugin.join(".claude-plugin/plugin.json"),
                r#"{"name":"dragent","version":"1.0.0"}"#,
            )
            .map_err(|e| e.to_string())?;
            let entry = serde_json::json!([{"hooks":[{"type":"command","command":hook_command,"timeout":HOOK_TIMEOUT_SECS}]}]);
            let hooks = serde_json::json!({"hooks":{"SessionStart":entry,"UserPromptSubmit":entry,"PreToolUse":entry,"PostToolUse":entry,"Stop":entry,"StopFailure":entry,"SessionEnd":entry,"PermissionRequest":entry}});
            fs::write(plugin.join("hooks/hooks.json"), hooks.to_string())
                .map_err(|e| e.to_string())?;
            // Shared Agent Skills ride along in the same plugin. Best effort:
            // the agent must start even if a skill can't be linked.
            if let Some(home) = dirs::home_dir() {
                if let Err(error) =
                    crate::agent_skills::link_into_claude_plugin(&plugin, &record.cwd, &home)
                {
                    log::warn!("[agent-sessions] linking skills for Claude Code: {error}");
                }
                if crate::agent_skills::dragent_command_installed() {
                    if let Err(error) =
                        crate::agent_skills::add_bundled_skills(&plugin, &record.cwd, &home)
                    {
                        log::warn!("[agent-sessions] adding Dragent skills: {error}");
                    }
                }
            }
            args.extend(["--plugin-dir".into(), plugin.to_string_lossy().to_string()]);
            // Dragent's tools, for this session only (added to the person's
            // own servers, never written into Claude's settings).
            if let Some(launcher) = crate::agent_skills::dragent_launcher() {
                args.extend([
                    "--mcp-config".into(),
                    claude_dragent_tools(&launcher, &record.pane_uuid.to_string()),
                ]);
            }
            // The status line reports the account's plan limits (see
            // `agent_usage`) and then shows the person's own status line.
            // A session started with its own --settings keeps it untouched.
            let own_settings = args
                .iter()
                .any(|arg| arg == "--settings" || arg.starts_with("--settings="));
            if !own_settings {
                let account = crate::agent_usage::account_key(record.account.as_ref());
                #[cfg(windows)]
                let status_line = format!(
                    "\"{}\" {} {account}",
                    helper.display(),
                    crate::agent_usage::STATUS_LINE_ARG
                );
                #[cfg(not(windows))]
                let status_line = [
                    helper.to_string_lossy().to_string(),
                    crate::agent_usage::STATUS_LINE_ARG.to_string(),
                    account,
                ]
                .iter()
                .map(|a| quote(a, "sh"))
                .collect::<Vec<_>>()
                .join(" ");
                args.extend([
                    "--settings".into(),
                    crate::agent_usage::claude_settings(&status_line),
                ]);
            }
        }
        HookKind::OpenCodePlugin { config_env } => {
            let file =
                directory(record.pane_uuid).join(format!("capture-{}.mjs", record.generation));
            // The plugin is invocation-local. Ignore child-agent sessions and
            // obtain the actual selected root session on user message/switch.
            let script = include_str!("opencode_activity.mjs").replace(
                "__DRAGENT_HELPER_ARGS__",
                &serde_json::to_string(&helper_args).unwrap(),
            );
            fs::write(&file, script).map_err(|e| e.to_string())?;
            let variable = config_env.as_str();
            let mut config: serde_json::Value = match std::env::var(variable) {
                Ok(existing) => serde_json::from_str(&existing)
                    .map_err(|e| format!("invalid {variable}: {e}"))?,
                Err(_) => serde_json::json!({}),
            };
            let plugins = config
                .as_object_mut()
                .ok_or("provider inline config must be an object")?
                .entry("plugin")
                .or_insert_with(|| serde_json::json!([]))
                .as_array_mut()
                .ok_or("provider plugins must be an array")?;
            #[cfg(windows)]
            let uri = format!("file:///{}", file.to_string_lossy().replace('\\', "/"));
            #[cfg(not(windows))]
            let uri = format!("file://{}", file.display());
            plugins.push(serde_json::Value::String(uri));
            // Dragent's tools and skills, for this session only.
            if let Some(launcher) = crate::agent_skills::dragent_launcher() {
                let object = config
                    .as_object_mut()
                    .ok_or("provider inline config must be an object")?;
                let mcp = object.entry("mcp").or_insert_with(|| serde_json::json!({}));
                if let Some(mcp) = mcp.as_object_mut() {
                    mcp.entry("dragent").or_insert_with(|| {
                        serde_json::json!({
                            "type": "local",
                            "command": [launcher.to_string_lossy(), "mcp"],
                            "environment": {crate::agent_skills::AGENT_PANE_ENV: record.pane_uuid.to_string()},
                        })
                    });
                }
                // An extra folder OpenCode reads skills from, beside its own.
                // A folder the person set already is theirs.
                if std::env::var_os("OPENCODE_CONFIG_DIR").is_none() {
                    match crate::agent_skills::materialize_config_dir(
                        &crate::agent_skills::bundle_root(),
                    ) {
                        Ok(dir) => {
                            command.env("OPENCODE_CONFIG_DIR", dir);
                        }
                        Err(error) => {
                            log::warn!("[agent-sessions] Dragent skills for OpenCode: {error}")
                        }
                    }
                }
            }
            command.env(variable, config.to_string());
        }
        HookKind::UserConfig {
            file,
            xdg,
            section,
            seed,
        } => {
            // Best effort: without it the conversation is simply unnamed and
            // is never resumed; the agent itself must still start. The hook
            // is a POSIX shell script resolved through `ps`: Unix only.
            #[cfg(unix)]
            let _ = agent_user_hooks::ensure_installed(
                file,
                *xdg,
                section.as_deref(),
                seed.as_deref(),
                &helper,
            );
            #[cfg(not(unix))]
            let _ = (file, xdg, section, seed);
        }
    }
    if matches!(
        hook,
        HookKind::ClaudePlugin | HookKind::CodexSessionStart | HookKind::OpenCodePlugin { .. }
    ) {
        write_atomic(
            &directory(record.pane_uuid),
            "activity-version",
            record.generation.to_string().as_bytes(),
        )?;
    }
    Ok(())
}
