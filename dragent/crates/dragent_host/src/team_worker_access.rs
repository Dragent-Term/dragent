//! How a coordination's worker is started on this machine so it does its
//! task without stopping to ask, as the desktop starts its own workers.

/// The options that give `agent` full access, each listed in the agent's own
/// help. Empty: it has none, and starts as it is.
pub fn full_access(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" | "agy" | "codebuddy" | "mimo" => &["--dangerously-skip-permissions"],
        "codex" => &["--dangerously-bypass-approvals-and-sandbox"],
        "gemini" | "qwen" => &["--approval-mode", "yolo"],
        "opencode" | "kilo" | "kimi" => &["--auto"],
        "cursor-agent" => &["--force"],
        "copilot" => &["--allow-all-tools"],
        "grok" => &["--always-approve"],
        "kiro-cli" => &["--trust-all-tools"],
        "cline" | "qodercli" | "hermes" => &["--yolo"],
        "droid" => &["--skip-permissions-unsafe"],
        "devin" => &["--permission-mode", "dangerous"],
        "vibe" | "omp" => &["--auto-approve"],
        "junie" => &["--brave"],
        "autohand" => &["--unrestricted"],
        _ => &[],
    }
}

/// `words`, what follows the program, with full access for `agent` where it
/// would start with it. Options the person gave it already stay.
pub(crate) fn add(agent: &str, words: &mut Vec<String>) {
    let flags = full_access(agent);
    if flags.is_empty() || words.iter().any(|word| word == flags[0]) {
        return;
    }
    if agent == "claude" && !claude_accepted() {
        return;
    }
    // Two agents take their options after a subcommand of their own.
    let at = usize::from(
        matches!(agent, "kiro-cli" | "hermes") && words.first().is_some_and(|word| word == "chat"),
    );
    words.splice(at..at, flags.iter().map(|flag| flag.to_string()));
}

/// Claude Code refuses full access to root, and stops at a warning until the
/// person accepted it once on this machine. A worker nobody watches would
/// wait there forever: without it, its lead answers what it asks.
fn claude_accepted() -> bool {
    #[cfg(unix)]
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return false;
    }
    let Some(home) = dirs::home_dir() else {
        return false;
    };
    let says = |file: std::path::PathBuf, key: &str| {
        std::fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|value| value[key] == true)
    };
    says(home.join(".claude/settings.json"), "skipDangerousModePermissionPrompt")
        || says(home.join(".claude.json"), "bypassPermissionsModeAccepted")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(agent: &str, words: &[&str]) -> Vec<String> {
        let mut words = words.iter().map(|word| word.to_string()).collect();
        add(agent, &mut words);
        words
    }

    #[test]
    fn a_worker_starts_with_full_access_where_its_agent_has_it() {
        assert_eq!(
            with("codex", &["--model", "gpt"]),
            ["--dangerously-bypass-approvals-and-sandbox", "--model", "gpt"]
        );
        assert_eq!(with("hermes", &["chat"]), ["chat", "--yolo"]);
        assert_eq!(with("opencode", &["--auto"]), ["--auto"]);
        assert_eq!(with("goose", &["run"]), ["run"]);
    }
}
