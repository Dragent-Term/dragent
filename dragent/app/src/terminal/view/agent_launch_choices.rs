//! What a terminal agent is allowed to do without asking, and which model it
//! runs, as its own launch flags.
//!
//! The chat's access and model pickers change a running agent by starting it
//! again in the same tab on the same conversation, with these flags edited
//! into the options it was launched with. Every flag here is one the agent's
//! own `--help` lists; an agent without such a flag offers no such choice.

/// How much an agent may do without asking first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    /// The agent's own default: it asks before edits and commands.
    Ask,
    /// File edits go ahead; commands still ask.
    AcceptEdits,
    /// The agent's own reviewer approves safe actions and asks on risky ones.
    Auto,
    /// Everything goes ahead without asking.
    Full,
}

impl Access {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Access::Ask => "ask",
            Access::AcceptEdits => "accept-edits",
            Access::Auto => "auto",
            Access::Full => "full",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        [Access::Ask, Access::AcceptEdits, Access::Auto, Access::Full]
            .into_iter()
            .find(|access| access.id() == id)
    }

    pub(crate) fn label(self) -> String {
        let (id, fallback) = match self {
            Access::Ask => (crate::terminal::ids::ACCESS_ASK, "Ask for approval"),
            Access::AcceptEdits => (crate::terminal::ids::ACCESS_ACCEPT_EDITS, "Accept edits"),
            Access::Auto => (crate::terminal::ids::ACCESS_AUTO, "Approve for me"),
            Access::Full => (crate::terminal::ids::ACCESS_FULL, "Full access"),
        };
        crate::i18n::translate(id, fallback)
    }

    /// The chip's label: short, so the input's row has room.
    pub(crate) fn short_label(self) -> String {
        let (id, fallback) = match self {
            Access::Ask => (crate::terminal::ids::ACCESS_ASK_SHORT, "Ask"),
            Access::AcceptEdits => (
                crate::terminal::ids::ACCESS_ACCEPT_EDITS_SHORT,
                "Accept edits",
            ),
            Access::Auto => (crate::terminal::ids::ACCESS_AUTO_SHORT, "Auto"),
            Access::Full => (crate::terminal::ids::ACCESS_FULL_SHORT, "Full access"),
        };
        crate::i18n::translate(id, fallback)
    }

    pub(crate) fn subtitle(self) -> String {
        let (id, fallback) = match self {
            Access::Ask => (
                crate::terminal::ids::ACCESS_ASK_SUB,
                "Asks before edits and commands",
            ),
            Access::AcceptEdits => (
                crate::terminal::ids::ACCESS_ACCEPT_EDITS_SUB,
                "Edits files without asking; asks before commands",
            ),
            Access::Auto => (
                crate::terminal::ids::ACCESS_AUTO_SUB,
                "Its own reviewer approves safe actions, asks on risky ones",
            ),
            Access::Full => (
                crate::terminal::ids::ACCESS_FULL_SUB,
                "Runs everything without asking",
            ),
        };
        crate::i18n::translate(id, fallback)
    }
}

#[path = "agent_launch_grammar.rs"]
mod grammar_tables;

use grammar_tables::{grammar, FULL_ALIASES};

/// The access levels `provider` can be started with, in menu order; empty
/// when it has no access flags.
pub(crate) fn access_levels(provider: &str) -> Vec<Access> {
    grammar(provider)
        .map(|g| g.levels.iter().map(|(access, _)| *access).collect())
        .unwrap_or_default()
}

/// Whether `provider` takes a model at launch.
pub(crate) fn takes_model(provider: &str) -> bool {
    grammar(provider).is_some_and(|g| !g.model.is_empty())
}

/// The environment that makes `provider` ask in its terminal, for agents
/// whose asking posture is set by variable rather than by flag.
pub(crate) fn asking_env(provider: &str) -> &'static [(&'static str, &'static str)] {
    // Every tool asks (the same value the ACP launch settings use).
    const ASK_PERMISSION: &str =
        r#"{"edit":"ask","bash":"ask","webfetch":"ask","external_directory":"ask"}"#;
    match provider {
        "goose" => &[("GOOSE_MODE", "approve")],
        "opencode" => &[("OPENCODE_PERMISSION", ASK_PERMISSION)],
        "kilo" => &[("KILO_PERMISSION", ASK_PERMISSION)],
        "mimo" => &[("MIMOCODE_PERMISSION", ASK_PERMISSION)],
        _ => &[],
    }
}

/// The access level these launch options give: the level whose flags they
/// carry (the last one wins, as in the agents' own parsing), else `Ask`.
pub(crate) fn current_access(provider: &str, options: &[String]) -> Access {
    let Some(g) = grammar(provider) else {
        return Access::Ask;
    };
    let mut found = Access::Ask;
    let mut i = 0;
    while i < options.len() {
        let (name, inline) = split(&options[i]);
        let value = if g.valued.contains(&name) {
            match inline {
                Some(v) => Some(v.to_string()),
                None => {
                    i += 1;
                    options.get(i).cloned()
                }
            }
        } else {
            None
        };
        let mut matched = false;
        for (access, flags) in g.levels {
            let matches = match (flags, &value) {
                ([flag], None) => *flag == name,
                ([flag, v], Some(value)) => *flag == name && v == value,
                _ => false,
            };
            if matches {
                found = *access;
                matched = true;
            }
        }
        // Other spellings of Full access, when no level names this flag.
        if !matched && value.is_none() && g.switches.contains(&name) && FULL_ALIASES.contains(&name)
        {
            found = Access::Full;
        }
        i += 1;
    }
    found
}

/// The model these launch options name, if any.
pub(crate) fn current_model(provider: &str, options: &[String]) -> Option<String> {
    let g = grammar(provider)?;
    let mut found = None;
    let mut i = 0;
    while i < options.len() {
        let (name, inline) = split(&options[i]);
        if g.model.contains(&name) {
            match inline {
                Some(v) => found = Some(v.to_string()),
                None => {
                    i += 1;
                    found = options.get(i).cloned().or(found);
                }
            }
        }
        i += 1;
    }
    found
}

/// `options` with every access flag replaced by `access`'s.
pub(crate) fn with_access(
    provider: &str,
    options: &[String],
    access: Access,
) -> Option<Vec<String>> {
    let g = grammar(provider)?;
    let (_, add) = g.levels.iter().find(|(level, _)| *level == access)?;
    let mut out = strip(options, g.switches, g.valued);
    out.extend(add.iter().map(|s| s.to_string()));
    Some(out)
}

/// The words of a launch command, each as it is written: quotes are kept.
fn words(command: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c.is_whitespace() => {
                words.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(word) = words.last_mut() {
            word.push(c);
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Where the program stands in `words`, after any `NAME=value`.
fn program_at(words: &[String]) -> usize {
    words
        .iter()
        .take_while(|word| word.contains('=') && !word.starts_with('-'))
        .count()
}

/// Launch command `command`, starting `provider` with `access` instead of
/// what it says. The flags go right after the program: some commands end in
/// the flag that takes the prompt.
pub(crate) fn command_with_access(
    command: &str,
    provider: &str,
    access: Access,
) -> Option<String> {
    let g = grammar(provider)?;
    let (_, add) = g.levels.iter().find(|(level, _)| *level == access)?;
    let mut words = words(command);
    if words.is_empty() {
        return None;
    }
    let mut insert = (program_at(&words) + 1).min(words.len());
    let next = words.get(insert).map(String::as_str).unwrap_or_default();
    if g.after.contains(&next) {
        insert += 1;
    }
    let rest = words.split_off(insert);
    words.extend(add.iter().map(|flag| flag.to_string()));
    words.extend(strip(&rest, g.switches, g.valued));
    Some(words.join(" "))
}

/// `command` with `words` right after its program.
pub(crate) fn after_program(command: &str, added: &str) -> String {
    let mut words = words(command);
    let at = (program_at(&words) + 1).min(words.len());
    if !added.is_empty() {
        words.insert(at, added.to_string());
    }
    words.join(" ")
}

/// The access level launch command `command` gives.
pub(crate) fn command_access(command: &str, provider: &str) -> Access {
    current_access(provider, &words(command))
}

/// `options` with the model set to `model`; `None` or `"default"` removes it
/// so the agent picks its own.
pub(crate) fn with_model(
    provider: &str,
    options: &[String],
    model: Option<&str>,
) -> Option<Vec<String>> {
    let g = grammar(provider)?;
    if g.model.is_empty() {
        return None;
    }
    let mut out = strip(options, &[], g.model);
    if let Some(model) = model.filter(|m| !m.is_empty() && *m != "default") {
        out.push(g.model[0].to_string());
        out.push(model.to_string());
    }
    Some(out)
}

/// The reasoning effort levels an agent takes at launch (Codex, Copilot),
/// lowest first; `None` when it has no effort flag.
pub(crate) fn effort_levels(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        "codex" => Some(&["minimal", "low", "medium", "high", "xhigh"]),
        "copilot" => Some(&["none", "minimal", "low", "medium", "high", "xhigh", "max"]),
        _ => None,
    }
}

/// Codex sets effort through its config: `-c model_reasoning_effort=<level>`.
const CODEX_EFFORT_KEY: &str = "model_reasoning_effort=";

/// The effort these launch options give, if any.
pub(crate) fn current_effort(provider: &str, options: &[String]) -> Option<String> {
    let mut found = None;
    let mut i = 0;
    while i < options.len() {
        let (name, inline) = split(&options[i]);
        let value = match inline {
            Some(v) => Some(v.to_string()),
            None => options.get(i + 1).cloned(),
        };
        match provider {
            "codex" if name == "-c" || name == "--config" => {
                if let Some(level) = value
                    .as_deref()
                    .and_then(|v| v.strip_prefix(CODEX_EFFORT_KEY))
                {
                    found = Some(level.trim_matches('"').to_string());
                }
            }
            "copilot" if name == "--reasoning-effort" => found = value,
            "claude" | "agy" if name == "--effort" => found = value,
            _ => {}
        }
        if inline.is_none()
            && matches!(
                (provider, name),
                ("codex", "-c" | "--config") | ("copilot", "--reasoning-effort") | ("claude" | "agy", "--effort")
            )
        {
            i += 1;
        }
        i += 1;
    }
    found
}

/// `options` with the effort set to `level` (`None` / `"default"` removes it
/// so the agent uses its own).
pub(crate) fn with_effort(
    provider: &str,
    options: &[String],
    level: Option<&str>,
) -> Option<Vec<String>> {
    effort_levels(provider)?;
    let mut out = Vec::with_capacity(options.len() + 2);
    let mut i = 0;
    while i < options.len() {
        let (name, inline) = split(&options[i]);
        let value = match inline {
            Some(v) => Some(v),
            None => options.get(i + 1).map(String::as_str),
        };
        let is_effort = match provider {
            "codex" => {
                (name == "-c" || name == "--config")
                    && value.is_some_and(|v| v.starts_with(CODEX_EFFORT_KEY))
            }
            _ => name == "--reasoning-effort",
        };
        if is_effort {
            i += if inline.is_some() { 1 } else { 2 };
            continue;
        }
        out.push(options[i].clone());
        i += 1;
    }
    if let Some(level) = level.filter(|l| !l.is_empty() && *l != "default") {
        match provider {
            "codex" => {
                out.push("-c".to_string());
                out.push(format!("{CODEX_EFFORT_KEY}{level}"));
            }
            _ => {
                out.push("--reasoning-effort".to_string());
                out.push(level.to_string());
            }
        }
    }
    Some(out)
}

/// `--flag=value` → (`--flag`, Some(`value`)).
fn split(arg: &str) -> (&str, Option<&str>) {
    match arg.split_once('=') {
        Some((name, value)) if name.starts_with('-') => (name, Some(value)),
        _ => (arg, None),
    }
}

fn strip(options: &[String], switches: &[&str], valued: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(options.len());
    let mut i = 0;
    while i < options.len() {
        let (name, inline) = split(&options[i]);
        if switches.contains(&name) && inline.is_none() {
            i += 1;
            continue;
        }
        if valued.contains(&name) {
            // Its value goes with it, unless it was written inline.
            i += if inline.is_some() { 1 } else { 2 };
            continue;
        }
        out.push(options[i].clone());
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_level_reads_back_as_itself_for_every_agent() {
        for provider in [
            "claude",
            "codex",
            "gemini",
            "qwen",
            "opencode",
            "cursor-agent",
            "copilot",
        ] {
            let base = args(&["--add-dir", "/tmp/x"]);
            for access in access_levels(provider) {
                let launched = with_access(provider, &base, access).unwrap();
                assert_eq!(
                    current_access(provider, &launched),
                    access,
                    "{provider} {access:?}: {launched:?}"
                );
                // Other options survive.
                assert!(launched.starts_with(&base), "{provider}: {launched:?}");
            }
        }
    }

    #[test]
    fn changing_access_replaces_the_old_flags_not_stacks_them() {
        let full = args(&["--dangerously-skip-permissions", "--model", "opus"]);
        let edits = with_access("claude", &full, Access::AcceptEdits).unwrap();
        assert_eq!(
            edits,
            args(&["--model", "opus", "--permission-mode", "acceptEdits"])
        );
        let ask = with_access("claude", &edits, Access::Ask).unwrap();
        assert_eq!(ask, args(&["--model", "opus"]));

        let codex = args(&["-a", "never", "--sandbox=danger-full-access", "-m", "gpt-5"]);
        assert_eq!(
            with_access("codex", &codex, Access::Full).unwrap(),
            args(&["-m", "gpt-5", "--dangerously-bypass-approvals-and-sandbox"])
        );
    }

    #[test]
    fn aliases_and_inline_values_are_understood() {
        assert_eq!(current_access("gemini", &args(&["--yolo"])), Access::Full);
        assert_eq!(
            current_access("gemini", &args(&["--approval-mode=auto_edit"])),
            Access::AcceptEdits
        );
        assert_eq!(current_access("cursor-agent", &args(&["-f"])), Access::Full);
        assert_eq!(
            current_access("codex", &args(&["-s", "read-only"])),
            Access::Ask
        );
        assert_eq!(current_access("claude", &args(&[])), Access::Ask);
    }

    #[test]
    fn the_model_is_read_set_and_cleared() {
        let options = args(&["-m", "old", "--auto"]);
        assert_eq!(current_model("opencode", &options).as_deref(), Some("old"));
        let set = with_model("opencode", &options, Some("anthropic/claude-sonnet")).unwrap();
        assert_eq!(set, args(&["--auto", "--model", "anthropic/claude-sonnet"]));
        assert_eq!(
            current_model("opencode", &set).as_deref(),
            Some("anthropic/claude-sonnet")
        );
        assert_eq!(
            with_model("opencode", &set, Some("default")).unwrap(),
            args(&["--auto"])
        );
        assert_eq!(
            current_model("gemini", &args(&["--model=gemini-pro"])).as_deref(),
            Some("gemini-pro")
        );
    }

    /// A restart writes the edited options into the agent's resume command;
    /// the launch recorder must read the same options back from it, or the
    /// next restart (or a reboot) would lose or misread the choice.
    #[test]
    fn a_restarted_launch_records_the_same_choices() {
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        for provider in [
            "claude",
            "codex",
            "gemini",
            "qwen",
            "opencode",
            "cursor-agent",
            "copilot",
        ] {
            let recovery = dragent_host::agent_recovery::builtin(provider)
                .unwrap_or_else(|| panic!("{provider} resumes"));
            for access in access_levels(provider) {
                let options = with_access(provider, &args(&["--model", "m1"]), access).unwrap();
                let options = with_model(provider, &options, Some("m2")).unwrap();
                let argv = recovery.resume_argv(provider, &options, id);
                let recorded = recovery
                    .resume_options(&argv[1..])
                    .unwrap_or_else(|| panic!("{provider} {access:?}: {argv:?} not resumable"));
                assert_eq!(
                    current_access(provider, &recorded),
                    access,
                    "{provider}: {argv:?}"
                );
                assert_eq!(
                    current_model(provider, &recorded).as_deref(),
                    Some("m2"),
                    "{provider}: {argv:?}"
                );
            }
        }
    }

    #[test]
    fn effort_is_set_read_and_survives_a_restart() {
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        for provider in ["codex", "copilot"] {
            let recovery = dragent_host::agent_recovery::builtin(provider).unwrap();
            // Codex's other config settings must survive; Copilot has no -c.
            let base = if provider == "codex" {
                args(&["-c", "other=1", "--model", "m"])
            } else {
                args(&["--model", "m"])
            };
            for level in effort_levels(provider).unwrap() {
                let options = with_effort(provider, &base, Some(level)).unwrap();
                // Set twice: replaced, not stacked.
                let options = with_effort(provider, &options, Some(level)).unwrap();
                assert_eq!(
                    current_effort(provider, &options).as_deref(),
                    Some(*level),
                    "{provider}: {options:?}"
                );
                assert!(
                    options.starts_with(&base),
                    "other options kept: {options:?}"
                );
                let argv = recovery.resume_argv(provider, &options, id);
                let recorded = recovery.resume_options(&argv[1..]).unwrap();
                assert_eq!(
                    current_effort(provider, &recorded).as_deref(),
                    Some(*level),
                    "{provider}: {argv:?}"
                );
            }
            let cleared = with_effort(
                provider,
                &with_effort(provider, &base, Some("high")).unwrap(),
                Some("default"),
            )
            .unwrap();
            assert_eq!(cleared, base);
        }
        assert!(with_effort("gemini", &[], Some("high")).is_none());
    }

    #[test]
    fn a_launch_command_takes_the_access_picked_for_it() {
        let with = |command: &str, provider: &str, access| {
            command_with_access(command, provider, access).unwrap()
        };
        assert_eq!(
            with("claude --dangerously-skip-permissions", "claude", Access::Ask),
            "claude"
        );
        assert_eq!(
            with(
                "codex --dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust --",
                "codex",
                Access::Auto
            ),
            "codex --approve-for-me --dangerously-bypass-hook-trust --"
        );
        // The prompt follows `-i`, which stays last.
        assert_eq!(
            with("qwen --approval-mode=yolo -i", "qwen", Access::AcceptEdits),
            "qwen --approval-mode auto-edit -i"
        );
        assert_eq!(with("copilot --allow-tool=write -i", "copilot", Access::Ask), "copilot -i");
        assert_eq!(
            with("HOME='/a b' claude --name 'x  y'", "claude", Access::Full),
            "HOME='/a b' claude --dangerously-skip-permissions --name 'x  y'"
        );
        assert_eq!(
            command_with_access("goose run", "goose", Access::Ask).as_deref(),
            Some("goose run")
        );
        assert_eq!(command_access("qwen --approval-mode=yolo -i", "qwen"), Access::Full);
        assert_eq!(command_access("claude", "claude"), Access::Ask);
    }

    #[test]
    fn an_unknown_agent_offers_nothing() {
        assert!(access_levels("amp").is_empty());
        assert!(!takes_model("amp"));
        assert!(with_access("amp", &[], Access::Full).is_none());
    }

    /// Every added agent: its full-access launch command becomes the
    /// asking one, and the asking one becomes full again (where it has a
    /// full level). `from_ask` is the full command written from `ask`.
    #[test]
    fn added_agents_turn_full_access_into_asking() {
        let rows: &[(&str, &str, &str, Option<&str>)] = &[
            (
                "grok",
                "grok --always-approve",
                "grok --permission-mode default",
                Some("grok --always-approve"),
            ),
            ("kimi", "kimi --auto", "kimi", Some("kimi --auto")),
            (
                "kiro-cli",
                "kiro-cli chat --trust-all-tools",
                "kiro-cli chat",
                Some("kiro-cli chat --trust-all-tools"),
            ),
            ("goose", "goose run -s -t", "goose run -s -t", None),
            (
                "auggie",
                "auggie --permission bash:allow --allow-indexing",
                "auggie --permission save-file:ask-user \
                 --permission str-replace-editor:ask-user \
                 --permission apply_patch:ask-user \
                 --permission remove-files:ask-user \
                 --permission launch-process:ask-user \
                 --permission write-process:ask-user --allow-indexing",
                None,
            ),
            (
                "cline",
                "cline --yolo",
                "cline --auto-approve false",
                Some("cline --yolo"),
            ),
            (
                "droid",
                "droid --skip-permissions-unsafe",
                "droid",
                Some("droid --skip-permissions-unsafe"),
            ),
            (
                "devin",
                "devin --permission-mode dangerous",
                "devin",
                Some("devin --permission-mode dangerous"),
            ),
            (
                "agy",
                "agy --dangerously-skip-permissions",
                "agy",
                Some("agy --dangerously-skip-permissions"),
            ),
            ("kilo", "kilo --auto", "kilo", Some("kilo --auto")),
            (
                "codebuddy",
                "codebuddy --dangerously-skip-permissions",
                "codebuddy",
                Some("codebuddy --dangerously-skip-permissions"),
            ),
            (
                "qodercli",
                "qodercli --yolo",
                "qodercli",
                Some("qodercli --yolo"),
            ),
            (
                "vibe",
                "vibe --trust --auto-approve",
                "vibe --approval-policy ask --trust",
                Some("vibe --auto-approve --trust"),
            ),
            ("junie", "junie --brave", "junie", Some("junie --brave")),
            (
                "autohand",
                "autohand --unrestricted -p",
                "autohand --set defaultInteractionMode=default -p",
                Some("autohand --unrestricted -p"),
            ),
            (
                "omp",
                "omp --auto-approve",
                "omp --approval-mode always-ask",
                Some("omp --auto-approve"),
            ),
            (
                "hermes",
                "hermes chat --yolo --tui",
                "hermes chat --tui",
                Some("hermes chat --yolo --tui"),
            ),
            (
                "mimo",
                "mimo --dangerously-skip-permissions",
                "mimo",
                Some("mimo --dangerously-skip-permissions"),
            ),
        ];
        for &(provider, full, ask, from_ask) in rows {
            assert_eq!(
                command_with_access(full, provider, Access::Ask).as_deref(),
                Some(ask),
                "{provider}: {full} to asking"
            );
            assert_eq!(command_access(ask, provider), Access::Ask, "{provider}: {ask}");
            match from_ask {
                Some(want) => {
                    assert_eq!(
                        command_access(full, provider),
                        Access::Full,
                        "{provider}: {full}"
                    );
                    assert_eq!(
                        command_with_access(ask, provider, Access::Full).as_deref(),
                        Some(want),
                        "{provider}: {ask} to full"
                    );
                }
                None => assert_eq!(
                    command_with_access(ask, provider, Access::Full),
                    None,
                    "{provider}: no full level"
                ),
            }
        }
    }

    #[test]
    fn asking_by_environment_and_model_flags() {
        assert_eq!(asking_env("goose"), &[("GOOSE_MODE", "approve")]);
        assert_eq!(
            asking_env("kilo"),
            &[(
                "KILO_PERMISSION",
                r#"{"edit":"ask","bash":"ask","webfetch":"ask","external_directory":"ask"}"#
            )]
        );
        assert_eq!(
            asking_env("mimo"),
            &[(
                "MIMOCODE_PERMISSION",
                r#"{"edit":"ask","bash":"ask","webfetch":"ask","external_directory":"ask"}"#
            )]
        );
        assert!(asking_env("claude").is_empty());
        // No model flag: no model picker, and setting one is refused.
        assert!(!takes_model("goose"));
        assert!(with_model("goose", &[], Some("m")).is_none());
        assert!(takes_model("kimi"));
        assert!(takes_model("junie"));
    }
}
