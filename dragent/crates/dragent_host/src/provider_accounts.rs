//! Provider accounts: the rules every surface shares.
//!
//! An account is one sign-in for one agent CLI. Each provider has a default
//! account (the machine's own login, whose ID is the provider's name) and
//! any number of extra accounts, each with its own ID (`claude_work`), its
//! own private folder, its own terminal command (`claude-work`) and its own
//! sign-in. This module holds the pure parts: ID and command rules, each
//! provider's sign-in command, and how a running sign-in is judged finished.
//! Nothing here touches the disk or a credential.

/// Longest account ID and terminal command.
pub const ID_MAX: usize = 64;

/// The providers that can hold extra accounts, by Dragent's CLI key.
pub const PROVIDERS: [&str; 10] = [
    "claude",
    "codex",
    "cursor-agent",
    "devin",
    "agy",
    "grok",
    "droid",
    "opencode",
    "pi",
    "omp",
];

/// Whether `provider` (a CLI key) can hold extra accounts.
pub fn supported(provider: &str) -> bool {
    PROVIDERS.contains(&provider)
}

/// The provider's name as accounts show it.
pub fn provider_name(provider: &str) -> String {
    match provider {
        "claude" => "Claude".into(),
        "codex" => "Codex".into(),
        "cursor-agent" | "agent" => "Cursor".into(),
        "devin" => "Devin".into(),
        "agy" => "Antigravity".into(),
        "grok" => "Grok".into(),
        "droid" => "Droid".into(),
        "opencode" => "OpenCode".into(),
        "pi" => "Pi".into(),
        "omp" => "Oh My Pi".into(),
        other => match dragent_acp::chat_agent(other) {
            Some(agent) => agent.name.into(),
            None => capitalise_words(other),
        },
    }
}

/// The first part of every account ID of a provider, and the default
/// account's whole ID.
pub fn id_prefix(provider: &str) -> &str {
    match provider {
        "cursor-agent" | "agent" => "cursor",
        "agy" => "antigravity",
        other => other,
    }
}

/// The CLI a provider's accounts run.
pub fn cli(provider: &str) -> &str {
    match provider {
        "agent" => "cursor-agent",
        other => other,
    }
}

/// Lowercase letters and digits, everything else one `_`, no `_` at the ends.
pub fn slugify(label: &str) -> String {
    let mut out = String::new();
    for c in label.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// The ID an extra account gets from its name: `claude_work`.
pub fn derive_account_id(provider: &str, label: &str) -> String {
    let slug = slugify(label);
    let id = if slug.is_empty() {
        id_prefix(provider).to_string()
    } else {
        format!("{}_{slug}", id_prefix(provider))
    };
    truncate(&id, ID_MAX)
}

/// The first free `<prefix>_N` (N from 2) for an imported folder.
pub fn import_account_id(provider: &str, taken: &dyn Fn(&str) -> bool) -> String {
    (2..)
        .map(|n| format!("{}_{n}", id_prefix(provider)))
        .find(|id| !taken(id))
        .expect("a free number")
}

pub const ID_REQUIRED: &str = "Account ID is required.";
pub const ID_INVALID: &str =
    "Account ID has to begin with a letter and may only contain letters, digits, '-' and '_'.";
pub const ID_TOO_LONG: &str = "Account ID can be at most 64 characters long.";

/// Check an account ID. `taken` says whether another account (or a
/// provider's default account) already has it.
pub fn validate_account_id(id: &str, taken: &dyn Fn(&str) -> bool) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err(ID_REQUIRED.into());
    }
    if !is_slug(id) {
        return Err(ID_INVALID.into());
    }
    if id.chars().count() > ID_MAX {
        return Err(ID_TOO_LONG.into());
    }
    if taken(id) {
        return Err(format!("The ID '{id}' is already used by another account."));
    }
    Ok(())
}

/// Starts with a letter; letters, digits, `-` and `_` after.
fn is_slug(id: &str) -> bool {
    let mut chars = id.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn truncate(value: &str, max: usize) -> String {
    value
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end_matches(['_', '-'])
        .to_string()
}

fn capitalise_words(value: &str) -> String {
    value
        .split(|c: char| c == '_' || c == '-' || c == ' ')
        .filter(|w| !w.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name an account shows when it has none of its own: the provider's
/// name for the default account, the ID in words for an extra one
/// (`codex_work` → "Codex Work").
pub fn fallback_label(provider: &str, instance_id: &str, is_default: bool) -> String {
    if is_default {
        provider_name(provider)
    } else {
        capitalise_words(instance_id)
    }
}

/// The account's terminal command: the CLI itself for the default account,
/// `<cli>-<rest of the ID>` for an extra one (`claude_work` → `claude-work`),
/// unless the person chose their own.
pub fn command_name(
    provider: &str,
    instance_id: &str,
    is_default: bool,
    alias: Option<&str>,
) -> String {
    if let Some(alias) = alias.map(str::trim).filter(|a| !a.is_empty()) {
        return alias.to_string();
    }
    let cli = cli(provider);
    if is_default {
        return cli.to_string();
    }
    let prefix = format!("{}_", id_prefix(provider));
    let rest = instance_id.strip_prefix(&prefix).unwrap_or(instance_id);
    let rest = rest.replace('_', "-").to_ascii_lowercase();
    if rest.is_empty() || rest == cli {
        return format!("{cli}-account");
    }
    truncate(&format!("{cli}-{rest}"), ID_MAX)
}

pub const COMMAND_INVALID: &str = "1–64 characters: letters, numbers, dashes or underscores. Give just a command name, with no spaces or path.";
pub const COMMAND_TAKEN: &str =
    "Another account already uses this command. Enter one that isn't taken.";
pub const COMMAND_OK: &str = "Available in Dragent terminals for zsh, bash, fish and PowerShell.";

/// Check a command override against the shape rule and every other
/// account's command. Empty means "use the derived one" and is fine.
pub fn validate_command(command: &str, others: &[String]) -> Result<(), &'static str> {
    let command = command.trim();
    if command.is_empty() {
        return Ok(());
    }
    if command.chars().count() > ID_MAX
        || !command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(COMMAND_INVALID);
    }
    if others
        .iter()
        .any(|other| other.eq_ignore_ascii_case(command))
    {
        return Err(COMMAND_TAKEN);
    }
    Ok(())
}

/// How a provider's login behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flow {
    /// The CLI opens a browser page; the person approves there.
    Browser,
    /// The whole login happens in the terminal.
    Interactive,
}

/// One agent's sign-in: what runs, and where it goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignIn {
    pub args: &'static [&'static str],
    pub flow: Flow,
    /// The login is this command inside the running agent.
    pub slash: Option<&'static str>,
}

/// The agent's own login, run in the account's environment. Every agent a
/// chat can be with has one, also those that can't hold extra accounts.
pub fn sign_in(provider: &str) -> Option<SignIn> {
    use Flow::{Browser, Interactive};
    let (args, flow, slash): (&'static [&'static str], _, _) = match provider {
        "codex" | "cursor-agent" | "agent" | "grok" | "copilot" | "kimi" | "amp" | "muse" | "agy" => {
            (&["login"], Browser, None)
        }
        "claude" => (&["auth", "login"], Browser, None),
        "auggie" => (&["login", "--headless"], Browser, None),
        "autohand" => (&["--login"], Browser, None),
        "devin" | "opencode" | "kilo" | "mimo" => (&["auth", "login"], Interactive, None),
        "kiro-cli" | "qodercli" => (&["login"], Interactive, None),
        "cline" => (&["auth"], Interactive, None),
        "goose" => (&["configure"], Interactive, None),
        "vibe" => (&["--setup"], Interactive, None),
        "hermes" => (&["setup", "--portal"], Interactive, None),
        "junie" => (&[], Interactive, None),
        "droid" | "pi" | "omp" | "codebuddy" => (&[], Interactive, Some("/login")),
        "gemini" | "qwen" => (&[], Interactive, Some("/auth")),
        _ => return None,
    };
    Some(SignIn { args, flow, slash })
}

/// Drop terminal escape sequences (colours, cursor moves, OSC titles).
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if c != '\r' {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The first sign-in page the login printed. A link the terminal wrapped
/// over several lines is joined back up.
pub fn find_sign_in_url(output: &str) -> Option<String> {
    let text = strip_ansi(output);
    let start = text.find("https://")?;
    let mut lines = text[start..].lines();
    let first = lines.next()?;
    let mut url: String = first.chars().take_while(|c| is_url_char(*c)).collect();
    // A long link the terminal wrapped continues on the next lines, each
    // one a single unbroken piece.
    let mut whole_line = url.len() == first.trim_end().len();
    while whole_line && url.len() >= 60 {
        let Some(next) = lines.next() else { break };
        let next = next.trim_end();
        if next.is_empty() || !next.chars().all(is_url_char) {
            break;
        }
        url.push_str(next);
        whole_line = true;
    }
    let url = url.trim_end_matches(['.', ',', ')', '\'', '"']).to_string();
    (url.len() > "https://".len()).then_some(url)
}

/// What `cursor-agent status` said: (signed in, email, unknown). Cursor
/// keeps its tokens in the OS credential store, not a file Dragent can
/// stat, so its own status answer is the only honest probe — the same
/// one the reference app's provider health check parses.
pub fn parse_cursor_status(output: &str, success: bool) -> (bool, Option<String>, bool) {
    let plain = strip_ansi(output);
    let lower = plain.to_lowercase();
    if lower.contains("unknown command")
        || lower.contains("unrecognized command")
        || lower.contains("unexpected argument")
    {
        return (false, None, true);
    }
    if lower.contains("not logged in")
        || lower.contains("not authenticated")
        || lower.contains("unauthenticated")
        || lower.contains("login required")
        || lower.contains("authentication required")
        || lower.contains("run `cursor-agent login`")
        || lower.contains("run 'agent login'")
    {
        return (false, None, false);
    }
    if lower.contains("logged in")
        || lower.contains("login successful")
        || lower.contains("authenticated")
    {
        let email = plain.lines().find_map(|line| {
            let lower = line.to_lowercase();
            let start = lower.find("logged in as")? + "logged in as".len();
            let email = line[start..].trim().trim_end_matches('.');
            email.contains('@').then(|| email.to_string())
        });
        return (true, email, false);
    }
    let _ = success;
    (false, None, true)
}

fn is_url_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)
}

/// The login is asking for a code pasted from the browser.
pub fn asks_for_code(output: &str) -> bool {
    let text = strip_ansi(output).to_ascii_lowercase();
    // Logins draw menus with multi-byte characters (box lines, arrows,
    // bullets), so step forward to a character boundary before slicing.
    let mut start = text.len().saturating_sub(800);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let tail = &text[start..];
    [
        "paste code",
        "paste the code",
        "paste your code",
        "enter the code",
        "enter code",
        "authorization code",
        "code here",
        "paste it here",
    ]
    .iter()
    .any(|needle| tail.contains(needle))
}

/// Bytes kept from a sign-in's output.
pub const OUTPUT_LIMIT: usize = 64 * 1024;

/// Append to a rolling buffer that keeps only the last [`OUTPUT_LIMIT`]
/// bytes, cut at a character boundary.
pub fn push_output(buffer: &mut String, chunk: &str) {
    buffer.push_str(chunk);
    if buffer.len() > OUTPUT_LIMIT {
        let mut cut = buffer.len() - OUTPUT_LIMIT;
        while !buffer.is_char_boundary(cut) {
            cut += 1;
        }
        buffer.drain(..cut);
    }
}

/// Seconds between account checks while a sign-in runs.
pub const STATUS_POLL_SECS: u64 = 6;
/// A browser sign-in with no answer by now has stalled.
pub const STALLED_AFTER_SECS: u64 = 120;
/// A guided sign-in closes itself this long after connecting.
pub const AUTO_CLOSE_MS: u64 = 2500;

/// Where a sign-in is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Connected,
    Stalled,
    /// The login exited without connecting the account.
    Ended,
    /// The login exited and the provider can't say whether it worked.
    Unverified,
    /// The login could not start.
    Failed,
}

/// What a status check said about the account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pub signed_in: bool,
    /// The provider can't report whether it's signed in.
    pub unknown: bool,
    pub email: Option<String>,
    pub error: Option<String>,
    /// Newest sign-in file change (unix seconds).
    pub changed_at: Option<u64>,
}

/// One sign-in attempt and how it's going: the status probe, the login
/// exiting and the stall timer feed it; the dialog draws [`Self::phase`].
#[derive(Clone, Debug)]
pub struct Attempt {
    pub flow: Flow,
    pub phase: Phase,
    /// What the account said before the login started. Only a change from
    /// it counts, so signing in again to a signed-in account doesn't finish
    /// at once.
    pub baseline: Option<Probe>,
    pub exited: bool,
    /// A check after the login exited is on its way.
    pub checking: bool,
    pub email: Option<String>,
    /// Why a connected account isn't usable, or why a check was unsure.
    pub problem: Option<String>,
}

impl Attempt {
    pub fn new(flow: Flow, baseline: Option<Probe>) -> Self {
        Self {
            flow,
            phase: Phase::Waiting,
            baseline,
            exited: false,
            checking: false,
            email: None,
            problem: None,
        }
    }

    fn running(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Stalled)
    }

    /// Whether this answer is a sign-in made during this attempt.
    fn is_new_sign_in(&self, probe: &Probe) -> bool {
        if !probe.signed_in {
            return false;
        }
        let Some(baseline) = &self.baseline else {
            return true;
        };
        if !baseline.signed_in || probe.email != baseline.email || probe.error != baseline.error {
            return true;
        }
        match (baseline.changed_at, probe.changed_at) {
            (None, Some(_)) => true,
            (Some(before), Some(now)) => now > before,
            // No credential file to timestamp (keychain-backed logins
            // like Cursor's): a signed-in answer that arrives after the
            // login exited is this attempt's sign-in.
            (None, None) => self.exited,
            _ => false,
        }
    }

    /// A status check came back.
    pub fn on_probe(&mut self, probe: &Probe) {
        self.checking = false;
        if self.phase == Phase::Connected || self.phase == Phase::Failed {
            return;
        }
        if self.is_new_sign_in(probe) {
            self.phase = Phase::Connected;
            self.email = probe.email.clone();
            self.problem = probe.error.clone();
            return;
        }
        if self.exited {
            self.phase = if probe.unknown {
                Phase::Unverified
            } else {
                Phase::Ended
            };
            self.problem = probe.error.clone().filter(|_| probe.unknown);
        }
    }

    /// The login command finished; a last check follows.
    pub fn on_exit(&mut self) {
        if !self.running() {
            return;
        }
        self.exited = true;
        self.checking = true;
    }

    /// The clock moved: a browser sign-in with nothing back stalls.
    pub fn on_tick(&mut self, elapsed_secs: u64) {
        if self.phase == Phase::Waiting
            && !self.exited
            && self.flow == Flow::Browser
            && elapsed_secs >= STALLED_AFTER_SECS
        {
            self.phase = Phase::Stalled;
        }
    }

    /// The login couldn't start at all.
    pub fn on_failed(&mut self, error: String) {
        self.phase = Phase::Failed;
        self.problem = Some(error);
    }
}

/// `m:ss`.
pub fn elapsed_label(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_status_output_parses_signed_in_out_and_unknown() {
        assert_eq!(
            parse_cursor_status("\u{2713} Logged in as jesokes@gmail.com\n", true),
            (true, Some("jesokes@gmail.com".into()), false)
        );
        assert_eq!(
            parse_cursor_status("Not logged in. Run `cursor-agent login` first.", false),
            (false, None, false)
        );
        assert_eq!(
            parse_cursor_status("error: unknown command 'status'", false),
            (false, None, true)
        );
        assert_eq!(parse_cursor_status("", true), (false, None, true));
    }

    #[test]
    fn ids_derive_from_names_and_validate() {
        assert_eq!(derive_account_id("codex", "Work"), "codex_work");
        assert_eq!(
            derive_account_id("claude", " My  Personal! "),
            "claude_my_personal"
        );
        assert_eq!(derive_account_id("cursor-agent", "Team A"), "cursor_team_a");
        assert_eq!(derive_account_id("claude", ""), "claude");
        assert!(derive_account_id("claude", &"x".repeat(100)).len() <= ID_MAX);
        let none = |_: &str| false;
        assert_eq!(validate_account_id("", &none).unwrap_err(), ID_REQUIRED);
        assert_eq!(validate_account_id("1work", &none).unwrap_err(), ID_INVALID);
        assert_eq!(
            validate_account_id("work space", &none).unwrap_err(),
            ID_INVALID
        );
        assert_eq!(
            validate_account_id(&format!("a{}", "b".repeat(64)), &none).unwrap_err(),
            ID_TOO_LONG
        );
        let taken = |id: &str| id == "claude_work";
        assert_eq!(
            validate_account_id("claude_work", &taken).unwrap_err(),
            "The ID 'claude_work' is already used by another account."
        );
        validate_account_id("claude-Work_2", &none).unwrap();
    }

    #[test]
    fn imported_folders_take_the_first_free_number() {
        let taken = |id: &str| id == "claude_2" || id == "claude_3";
        assert_eq!(import_account_id("claude", &taken), "claude_4");
        assert_eq!(import_account_id("codex", &|_| false), "codex_2");
    }

    #[test]
    fn terminal_commands_follow_the_id() {
        assert_eq!(command_name("claude", "claude", true, None), "claude");
        assert_eq!(
            command_name("claude", "claude_work", false, None),
            "claude-work"
        );
        assert_eq!(
            command_name("cursor-agent", "cursor_team_a", false, None),
            "cursor-agent-team-a"
        );
        assert_eq!(
            command_name("codex", "codex_work", false, Some(" cw ")),
            "cw"
        );
        assert_eq!(fallback_label("codex", "codex_work", false), "Codex Work");
        assert_eq!(fallback_label("codex", "codex", true), "Codex");
    }

    #[test]
    fn command_overrides_must_be_bare_and_unique() {
        let others = vec!["claude".to_string(), "claude-work".to_string()];
        assert_eq!(validate_command("", &others), Ok(()));
        assert_eq!(validate_command("cw", &others), Ok(()));
        assert_eq!(validate_command("Claude-Work", &others), Err(COMMAND_TAKEN));
        assert_eq!(validate_command("claude", &others), Err(COMMAND_TAKEN));
        assert_eq!(validate_command("my cmd", &others), Err(COMMAND_INVALID));
        assert_eq!(
            validate_command("/usr/bin/x", &others),
            Err(COMMAND_INVALID)
        );
        assert_eq!(
            validate_command(&"a".repeat(65), &others),
            Err(COMMAND_INVALID)
        );
    }

    #[test]
    fn sign_in_output_gives_its_link_and_code_prompt() {
        let out = "\u{1b}[1mOpening browser\u{1b}[0m\r\nIf it didn't open, visit: https://claude.ai/oauth/authorize?code=true&client_id=abc.\r\n";
        assert_eq!(
            find_sign_in_url(out).as_deref(),
            Some("https://claude.ai/oauth/authorize?code=true&client_id=abc")
        );
        assert!(!asks_for_code(out));
        assert!(asks_for_code("Paste code here if prompted > "));
        // Menus drawn with multi-byte characters must not crash the check,
        // whatever byte the last 800 starts on.
        for pad in 0..4 {
            let menu = format!(
                "{}{}",
                "x".repeat(pad),
                "│ ● Anthropic ┃ ◆ OpenAI ─ ".repeat(80)
            );
            assert!(!asks_for_code(&menu));
            assert!(asks_for_code(&format!("{menu}Paste the code ▸ ")));
        }
        assert!(find_sign_in_url("no link yet").is_none());
        // A link the terminal wrapped joins back up.
        let long = format!("https://auth.openai.com/{}", "a".repeat(60));
        let wrapped = format!("Visit {}\n{}\n\nthen", &long, "bcd");
        assert_eq!(find_sign_in_url(&wrapped), Some(format!("{long}bcd")));
        let mut buffer = String::new();
        push_output(&mut buffer, &"é".repeat(OUTPUT_LIMIT));
        assert!(buffer.len() <= OUTPUT_LIMIT + 1);
    }

    fn signed_in(email: &str) -> Probe {
        Probe {
            signed_in: true,
            email: Some(email.into()),
            ..Probe::default()
        }
    }

    #[test]
    fn a_new_account_connects_on_its_first_signed_in_check() {
        let mut attempt = Attempt::new(Flow::Browser, None);
        attempt.on_probe(&Probe::default());
        assert_eq!(attempt.phase, Phase::Waiting);
        attempt.on_probe(&signed_in("me@example.com"));
        assert_eq!(attempt.phase, Phase::Connected);
        assert_eq!(attempt.email.as_deref(), Some("me@example.com"));
        // Later events change nothing.
        attempt.on_exit();
        attempt.on_tick(500);
        assert_eq!(attempt.phase, Phase::Connected);
    }

    #[test]
    fn signing_in_again_waits_for_a_change() {
        let before = Probe {
            changed_at: Some(100),
            ..signed_in("me@example.com")
        };
        let mut attempt = Attempt::new(Flow::Browser, Some(before.clone()));
        attempt.on_probe(&before);
        assert_eq!(attempt.phase, Phase::Waiting);
        attempt.on_probe(&Probe {
            changed_at: Some(200),
            ..before.clone()
        });
        assert_eq!(attempt.phase, Phase::Connected);
        let mut other = Attempt::new(Flow::Browser, Some(before.clone()));
        other.on_probe(&signed_in("other@example.com"));
        assert_eq!(other.phase, Phase::Connected);
    }

    #[test]
    fn exit_without_a_sign_in_ends_or_is_unverified() {
        let mut attempt = Attempt::new(Flow::Browser, None);
        attempt.on_exit();
        assert!(attempt.checking);
        attempt.on_probe(&Probe::default());
        assert_eq!(attempt.phase, Phase::Ended);
        let mut unsure = Attempt::new(Flow::Interactive, None);
        unsure.on_exit();
        unsure.on_probe(&Probe {
            unknown: true,
            ..Probe::default()
        });
        assert_eq!(unsure.phase, Phase::Unverified);
        // Exit then a signed-in answer still connects.
        let mut late = Attempt::new(Flow::Browser, None);
        late.on_exit();
        late.on_probe(&signed_in("me@example.com"));
        assert_eq!(late.phase, Phase::Connected);
    }

    #[test]
    fn browser_sign_ins_stall_after_two_minutes() {
        let mut attempt = Attempt::new(Flow::Browser, None);
        attempt.on_tick(STALLED_AFTER_SECS - 1);
        assert_eq!(attempt.phase, Phase::Waiting);
        attempt.on_tick(STALLED_AFTER_SECS);
        assert_eq!(attempt.phase, Phase::Stalled);
        // A late approval still connects.
        attempt.on_probe(&signed_in("me@example.com"));
        assert_eq!(attempt.phase, Phase::Connected);
        let mut interactive = Attempt::new(Flow::Interactive, None);
        interactive.on_tick(10_000);
        assert_eq!(interactive.phase, Phase::Waiting);
        let mut failed = Attempt::new(Flow::Browser, None);
        failed.on_failed("CLI missing".into());
        assert_eq!(failed.phase, Phase::Failed);
        assert_eq!(elapsed_label(65), "1:05");
    }

    #[test]
    fn every_provider_has_a_sign_in() {
        for provider in PROVIDERS {
            assert!(sign_in(provider).is_some(), "{provider}");
        }
        assert_eq!(sign_in("claude").unwrap().args, ["auth", "login"]);
        assert_eq!(sign_in("pi").unwrap().slash, Some("/login"));
        assert!(sign_in("unknown").is_none());
    }
    #[test]
    fn every_chat_agent_signs_in_with_the_command_the_chat_names() {
        for agent in dragent_acp::agents::AGENTS {
            let known = sign_in(agent.id).unwrap_or_else(|| panic!("{}", agent.id));
            let command: Vec<&str> = std::iter::once(cli(agent.id))
                .chain(known.args.iter().copied())
                .collect();
            assert_eq!(Some(command.join(" ").as_str()), agent.sign_in, "{}", agent.id);
        }
        assert_eq!(provider_name("kiro-cli"), "Kiro (AWS)");
    }
}
