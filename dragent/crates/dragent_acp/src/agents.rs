//! Every agent a chat can be with, in one table: its terminal name, the
//! program and arguments that speak to it, and how the person signs in.
//! Names match the app's agent registry; the app checks that in its tests.

use crate::DriverKind;

/// What an agent asks about before it does it, once it is told to ask.
/// Checked against each agent's own source or documentation, December 2026.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// Edits and commands. Some run plainly harmless commands unasked.
    Everything,
    /// Commands only: it edits files in the project without asking.
    Commands,
    /// It has no way to ask, or not for every command.
    Nothing,
}

/// One agent that can be a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatAgent {
    /// The CLI name the app uses in terminals ("claude", "kiro-cli").
    pub id: &'static str,
    pub name: &'static str,
    /// The program to start. An adapter's own binary for `adapter` agents.
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub env: &'static [(&'static str, &'static str)],
    pub kind: DriverKind,
    /// Run this in a terminal to sign in, in plain words.
    pub sign_in: Option<&'static str>,
    /// Its program is an adapter of its own; how the person installs that.
    pub adapter: Option<&'static str>,
    pub asks: Asks,
    /// Its mode that asks, when that isn't the one it starts in. Without it
    /// the agent can't be trusted to ask.
    pub asking_mode: Option<&'static str>,
}

/// For the agents that do everything unasked unless this says otherwise.
const ASK_PERMISSION: &str =
    r#"{"edit":"ask","bash":"ask","webfetch":"ask","external_directory":"ask"}"#;

pub const AGENTS: &[ChatAgent] = &[
    ChatAgent {
        id: "claude",
        name: "Claude Code",
        program: "claude",
        args: &[],
        env: &[],
        kind: DriverKind::Claude,
        sign_in: Some("claude auth login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "codex",
        name: "Codex",
        program: "codex",
        args: &["app-server"],
        env: &[],
        kind: DriverKind::Codex,
        sign_in: Some("codex login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "opencode",
        name: "OpenCode",
        program: "opencode",
        args: &["acp"],
        env: &[("OPENCODE_PERMISSION", ASK_PERMISSION)],
        kind: DriverKind::Acp,
        sign_in: Some("opencode auth login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "gemini",
        name: "Gemini CLI",
        program: "gemini",
        args: &["--acp", "--approval-mode", "default"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("gemini"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "agy",
        name: "Antigravity",
        program: "agy",
        args: &["acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("agy login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: Some("default"),
    },
    ChatAgent {
        id: "qwen",
        name: "Qwen Code",
        program: "qwen",
        args: &["--acp", "--approval-mode", "default"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("qwen"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "cursor-agent",
        name: "Cursor",
        program: "cursor-agent",
        // It refuses a folder it wasn't told to trust, and can't ask here. The
        // person was asked by us, before the chat could open in it.
        args: &["--trust", "acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("cursor-agent login"),
        adapter: None,
        asks: Asks::Commands,
        asking_mode: None,
    },
    ChatAgent {
        id: "copilot",
        name: "GitHub Copilot",
        program: "copilot",
        args: &["--acp"],
        env: &[("COPILOT_ALLOW_ALL", "")],
        kind: DriverKind::Acp,
        sign_in: Some("copilot login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "grok",
        name: "Grok",
        program: "grok",
        args: &["agent", "--permission-mode", "default", "stdio"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("grok login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "kimi",
        name: "Kimi",
        program: "kimi",
        args: &["acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("kimi login"),
        adapter: None,
        asks: Asks::Commands,
        asking_mode: None,
    },
    ChatAgent {
        id: "kiro-cli",
        name: "Kiro (AWS)",
        program: "kiro-cli",
        args: &["acp", "--agent-engine", "v2"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("kiro-cli login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "goose",
        name: "Goose",
        program: "goose",
        args: &["acp"],
        env: &[("GOOSE_MODE", "approve")],
        kind: DriverKind::Acp,
        sign_in: Some("goose configure"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: Some("approve"),
    },
    ChatAgent {
        id: "auggie",
        name: "Auggie",
        program: "auggie",
        args: &[
            "--acp",
            "--permission",
            "save-file:ask-user",
            "--permission",
            "str-replace-editor:ask-user",
            "--permission",
            "apply_patch:ask-user",
            "--permission",
            "remove-files:ask-user",
            "--permission",
            "launch-process:ask-user",
            "--permission",
            "write-process:ask-user",
        ],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("auggie login --headless"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "cline",
        name: "Cline",
        program: "cline",
        args: &["--acp", "--auto-approve", "false"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("cline auth"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "droid",
        name: "Droid",
        program: "droid",
        args: &["exec", "--output-format", "acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("droid"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: Some("normal"),
    },
    ChatAgent {
        id: "devin",
        name: "Devin",
        program: "devin",
        args: &["acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("devin auth login"),
        adapter: None,
        asks: Asks::Commands,
        asking_mode: Some("accept-edits"),
    },
    ChatAgent {
        id: "kilo",
        name: "Kilocode",
        program: "kilo",
        args: &["acp"],
        env: &[("KILO_PERMISSION", ASK_PERMISSION)],
        kind: DriverKind::Acp,
        sign_in: Some("kilo auth login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "codebuddy",
        name: "CodeBuddy Code",
        program: "codebuddy",
        args: &["--acp", "--permission-mode", "default"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("codebuddy"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "qodercli",
        name: "Qoder CLI",
        program: "qodercli",
        args: &["--acp", "--permission-mode", "default"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("qodercli login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "muse",
        name: "Muse Code",
        program: "muse",
        args: &["acp"],
        env: &[("MUSE_EXPERIMENTAL_ACP", "on")],
        kind: DriverKind::Acp,
        sign_in: Some("muse login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: Some("promptUnmatched"),
    },
    ChatAgent {
        id: "vibe",
        name: "Mistral Vibe",
        program: "vibe-acp",
        args: &[],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("vibe --setup"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: Some("ask"),
    },
    ChatAgent {
        id: "junie",
        name: "Junie",
        program: "junie",
        args: &["--acp=true"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("junie"),
        adapter: None,
        asks: Asks::Nothing,
        asking_mode: None,
    },
    ChatAgent {
        id: "autohand",
        name: "Autohand Code",
        program: "autohand",
        args: &["--acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("autohand --login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: Some("default"),
    },
    ChatAgent {
        id: "omp",
        name: "Oh My Pi",
        program: "omp",
        args: &["acp", "--approval-mode", "always-ask"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("omp"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "hermes",
        name: "Hermes Agent",
        program: "hermes",
        args: &["acp"],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("hermes setup --portal"),
        adapter: None,
        asks: Asks::Nothing,
        asking_mode: None,
    },
    ChatAgent {
        id: "mimo",
        name: "MiMo Code",
        program: "mimo",
        args: &["acp"],
        env: &[("MIMOCODE_PERMISSION", ASK_PERMISSION)],
        kind: DriverKind::Acp,
        sign_in: Some("mimo auth login"),
        adapter: None,
        asks: Asks::Everything,
        asking_mode: None,
    },
    ChatAgent {
        id: "amp",
        name: "Amp",
        program: "amp-acp",
        args: &[],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("amp login"),
        adapter: Some("npm install -g amp-acp"),
        asks: Asks::Nothing,
        asking_mode: None,
    },
    ChatAgent {
        id: "pi",
        name: "Pi",
        program: "pi-acp",
        args: &[],
        env: &[],
        kind: DriverKind::Acp,
        sign_in: Some("pi"),
        adapter: Some("npm install -g pi-acp"),
        asks: Asks::Nothing,
        asking_mode: None,
    },
];

pub fn chat_agent(id: &str) -> Option<&'static ChatAgent> {
    AGENTS.iter().find(|agent| agent.id == id)
}

/// Whether agent `id` can go on from an earlier point of a conversation. The
/// others start fresh there and are told what was said.
pub fn rewinds(id: &str) -> bool {
    chat_agent(id).is_some_and(|agent| matches!(agent.kind, DriverKind::Claude | DriverKind::Codex))
}

pub fn is_chat_agent(id: &str) -> bool {
    chat_agent(id).is_some()
}

/// The program that runs `id`, adapters included.
pub fn program_for(id: &str) -> Option<&'static str> {
    chat_agent(id).map(|agent| agent.program)
}

/// Plain words for a sign-in that is missing, naming the terminal command.
pub fn sign_in_words(id: &str) -> String {
    match chat_agent(id) {
        Some(agent) => format!(
            "Sign in to {} first. Run `{}` in a terminal, then try again.",
            agent.name,
            agent.sign_in.unwrap_or(agent.program)
        ),
        None => format!("Sign in to {id} first. Run `{id}` in a terminal, then try again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_programs_are_bare_names() {
        let mut seen = HashSet::new();
        for agent in AGENTS {
            assert!(seen.insert(agent.id), "duplicate {}", agent.id);
            assert!(!agent.name.is_empty(), "{}", agent.id);
            assert!(
                !agent.program.contains([' ', '/', '\\']),
                "{}: {}",
                agent.id,
                agent.program
            );
            assert!(agent.sign_in.is_some(), "{} has no sign-in words", agent.id);
        }
        assert_eq!(AGENTS[0].id, "claude");
        let adapters: Vec<&str> = AGENTS
            .iter()
            .filter(|agent| agent.adapter.is_some())
            .map(|agent| agent.id)
            .collect();
        assert_eq!(adapters, ["amp", "pi"]);
        assert_eq!(chat_agent("vibe").unwrap().program, "vibe-acp");
    }

    #[test]
    fn sign_in_words_name_the_command_not_an_error() {
        let words = sign_in_words("auggie");
        assert!(words.contains("auggie login"), "{words}");
        assert!(words.contains("Auggie"), "{words}");
        assert!(!words.contains("-32000"), "{words}");
        assert!(sign_in_words("nope").contains("nope"));
    }
}
