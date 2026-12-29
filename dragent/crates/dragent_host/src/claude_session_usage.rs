//! Claude plan limits asked of Claude Code itself, for when its saved
//! sign-in can't be used directly (expired or refused): Claude Code owns that
//! sign-in and renews it safely.
//!
//! A headless session is opened, asked for its limits over the control
//! channel and closed again. No prompt is ever sent, so it costs nothing; no
//! hooks or MCP servers run and no conversation is saved.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Opening the session and its answer, together.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The session stays open this long after answering. Claude Code may be
/// saving a renewed sign-in, whose old one is already spent: ending it then
/// would sign the person out.
const SETTLE: Duration = Duration::from_secs(10);
/// How long it gets to leave on its own once its input closes.
const EXIT: Duration = Duration::from_secs(5);

pub(crate) struct SessionUsage {
    /// The same document as the usage endpoint's.
    pub limits: Value,
    /// "pro", "max"…
    pub subscription: Option<String>,
}

/// The limits Claude Code reports for the account `prepare` sets up on the
/// command. Blocking.
pub(crate) fn read(prepare: impl FnOnce(&mut Command)) -> Option<SessionUsage> {
    let mut command = crate::host_tools::command("claude");
    command.args([
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--settings",
        r#"{"disableAllHooks":true}"#,
    ]);
    // An organisation's managed MCP list already shuts others out, and
    // Claude Code refuses this flag beside it.
    if !managed_mcp() {
        command.arg("--strict-mcp-config");
    }
    command
        .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
        .current_dir(std::env::temp_dir());
    prepare(&mut command);
    ask(command, SETTLE)
}

fn managed_mcp() -> bool {
    let path = if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode/managed-mcp.json"
    } else if cfg!(windows) {
        r"C:\Program Files\ClaudeCode\managed-mcp.json"
    } else {
        "/etc/claude-code/managed-mcp.json"
    };
    std::path::Path::new(path).exists()
}

fn ask(mut command: Command, settle: Duration) -> Option<SessionUsage> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let (sender, lines) = std::sync::mpsc::channel();
    // Reads to the end even after the answer, so the session never blocks on
    // a full pipe while it settles.
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    let deadline = Instant::now() + TIMEOUT;
    let mut request = |id: &str, request: Value| -> Option<Value> {
        let message = json!({ "type": "control_request", "request_id": id, "request": request });
        writeln!(stdin, "{message}").ok()?;
        stdin.flush().ok()?;
        answer(&lines, id, deadline)
    };
    let usage = request("init", json!({ "subtype": "initialize" })).and_then(|_| {
        request(
            "usage",
            json!({ "subtype": "get_usage", "skip_behaviors": true }),
        )
    });
    std::thread::spawn(move || close(child, stdin, settle));
    let mut usage = usage?;
    let limits = usage.get_mut("rate_limits")?.take();
    limits.is_object().then(|| SessionUsage {
        limits,
        subscription: usage
            .get("subscription_type")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// The answer to request `id`, or nothing if it failed or never came.
fn answer(lines: &Receiver<String>, id: &str, deadline: Instant) -> Option<Value> {
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let line = match lines.recv_timeout(left) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
        };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let response = &message["response"];
        if message["type"] != "control_response" || response["request_id"] != id {
            continue;
        }
        return (response["subtype"] == "success").then(|| response["response"].clone());
    }
}

fn close(mut child: Child, stdin: ChildStdin, settle: Duration) {
    std::thread::sleep(settle);
    drop(stdin);
    let asked = Instant::now();
    while asked.elapsed() < EXIT {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn session(script: &str) -> Option<SessionUsage> {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        ask(command, Duration::ZERO)
    }

    #[test]
    fn the_session_is_opened_then_asked_for_its_limits() {
        let usage = session(
            r#"read init; echo '{"type":"system"}'
               echo '{"type":"control_response","response":{"subtype":"success","request_id":"init","response":{}}}'
               read ask; case "$ask" in *get_usage*) ;; *) exit 1;; esac
               echo '{"type":"control_response","response":{"subtype":"success","request_id":"usage","response":{"subscription_type":"pro","rate_limits":{"five_hour":{"utilization":28}}}}}'"#,
        )
        .unwrap();
        assert_eq!(usage.subscription.as_deref(), Some("pro"));
        assert_eq!(usage.limits["five_hour"]["utilization"], 28);
    }

    /// Real check on this machine, sends no prompt: `cargo test -p
    /// dragent_host claude_code_says -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn claude_code_says_its_limits() {
        let usage = read(|_| {}).expect("a signed-in Claude Code");
        println!("{:?} {}", usage.subscription, usage.limits["five_hour"]);
        std::thread::sleep(SETTLE + Duration::from_secs(2));
    }

    #[test]
    fn a_session_that_cannot_say_gives_nothing() {
        // An older Claude Code, one signed out, and one that just exits.
        let opened = r#"read init; echo '{"type":"control_response","response":{"subtype":"success","request_id":"init","response":{}}}'; read ask;"#;
        let refused = r#"echo '{"type":"control_response","response":{"subtype":"error","request_id":"usage","error":"unknown"}}'"#;
        let signed_out = r#"echo '{"type":"control_response","response":{"subtype":"success","request_id":"usage","response":{"rate_limits":null}}}'"#;
        assert!(session(&format!("{opened} {refused}")).is_none());
        assert!(session(&format!("{opened} {signed_out}")).is_none());
        assert!(session("exit 0").is_none());
    }
}
