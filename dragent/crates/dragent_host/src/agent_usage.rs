//! How much of each agent account's plan limits is used, and when they reset.
//!
//! This file never signs in or calls a provider: each agent already reports its
//! limits locally, and Dragent only reads what it reports.
//!
//! - Claude Code hands its status-line command a JSON document whose
//!   `rate_limits` holds the 5-hour, 7-day and spend windows (subscribers
//!   only, after the first reply of a session). Sessions Dragent starts get a
//!   status-line command pointing at this helper, which saves those windows
//!   for the session's account and then runs the person's own status line,
//!   if they configured one, so it keeps showing exactly as before.
//! - Codex writes `rate_limits` into the session files under its home's
//!   `sessions` folder; the newest one is read.
//!
//! Readings are kept per account under Dragent's home and are never
//! uploaded.
//!
//! On top of those, [`crate::agent_usage_live`] asks each provider for the
//! account's limits directly, so they show before any reply; the newest
//! reading wins.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The helper mode Claude Code runs as its status-line command.
pub const STATUS_LINE_ARG: &str = "--dragent-claude-status-line";

/// The person's own status line gets this long before it is left out.
const OWN_STATUS_LINE_TIMEOUT: Duration = Duration::from_secs(4);
/// Status-line input larger than this is not Claude Code's.
const MAX_INPUT: u64 = 4 * 1024 * 1024;

/// One limit window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// "5-hour", "Weekly", "Monthly spend"…
    pub label: String,
    /// 0–100.
    pub used_percent: f64,
    /// Unix seconds when the window starts over, when known.
    pub resets_at: Option<i64>,
}

/// One account's latest reading.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// The agent's CLI name: "claude", "codex", "opencode", "cursor-agent"…
    pub provider: String,
    /// "system", or the account profile's id.
    pub account: String,
    pub windows: Vec<Window>,
    /// The plan the provider reported, when it did ("plus", "pro"…).
    #[serde(default)]
    pub plan: Option<String>,
    /// Unix seconds of the reading.
    pub updated_at: i64,
    /// A short word on the reading: stale, needs sign-in, can't report.
    #[serde(default)]
    pub note: Option<String>,
    /// Extra lines the provider reported ("Extra usage", "Credits").
    #[serde(default)]
    pub lines: Vec<UsageLine>,
}

/// One extra line under the windows, e.g. "Credits: 120 remaining".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageLine {
    pub label: String,
    pub value: String,
}

impl Usage {
    /// The most used window that has not reset yet.
    pub fn highest(&self, now: i64) -> Option<&Window> {
        self.windows
            .iter()
            .filter(|window| window.resets_at.is_none_or(|at| at > now))
            .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
    }
}

/// The account key a session's binding is recorded under.
pub fn account_key(binding: Option<&crate::agent_accounts::Binding>) -> String {
    use crate::agent_accounts::Selection;
    match binding.map(|binding| &binding.selection) {
        Some(Selection::Profile(id)) => id.to_string(),
        _ => "system".into(),
    }
}

fn store() -> PathBuf {
    dragent_paths::home().join("agent-usage")
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

fn safe_key(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn save(usage: &Usage) -> Result<(), String> {
    let folder = store();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!(
        "{}-{}.json",
        usage.provider,
        safe_key(&usage.account)
    ));
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(usage).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn saved(provider: &str, account: &str) -> Option<Usage> {
    let path = store().join(format!("{provider}-{}.json", safe_key(account)));
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

// ── Claude Code ──────────────────────────────────────────────────────────────

/// The windows in Claude Code's status-line input, or `None` when it
/// reported none (API-key sign-ins, or before the session's first reply).
pub fn claude_windows(input: &Value) -> Option<Vec<Window>> {
    let limits = input.get("rate_limits")?.as_object()?;
    let mut windows = Vec::new();
    for (key, label) in [
        ("five_hour", "5-hour"),
        ("seven_day", "Weekly"),
        ("spend_limit", "Spend"),
    ] {
        let Some(window) = limits.get(key) else {
            continue;
        };
        let Some(used) = window.get("used_percentage").and_then(Value::as_f64) else {
            continue;
        };
        let label = match (key, window.get("period").and_then(Value::as_str)) {
            ("spend_limit", Some(period)) => format!("{} spend", capitalised(period)),
            _ => label.to_string(),
        };
        windows.push(Window {
            label,
            used_percent: used.clamp(0.0, 100.0),
            resets_at: window.get("resets_at").and_then(Value::as_i64),
        });
    }
    (!windows.is_empty()).then_some(windows)
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The status line the person configured for Claude Code, most specific
/// settings first, leaving out Dragent's own.
fn own_status_line(input: &Value) -> Option<String> {
    let project = input
        .pointer("/workspace/project_dir")
        .or_else(|| input.pointer("/workspace/current_dir"))
        .or_else(|| input.get("cwd"))
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let user = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".claude")));
    let mut files = Vec::new();
    if let Some(project) = &project {
        files.push(project.join(".claude/settings.local.json"));
        files.push(project.join(".claude/settings.json"));
    }
    if let Some(user) = user {
        files.push(user.join("settings.json"));
    }
    files.iter().find_map(|file| {
        let settings: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        let line = settings.get("statusLine")?;
        if line.get("type").and_then(Value::as_str) != Some("command") {
            return None;
        }
        let command = line.get("command")?.as_str()?.trim();
        (!command.is_empty() && !command.contains(STATUS_LINE_ARG)).then(|| command.to_string())
    })
}

/// Run the person's status line with Claude Code's input; its output, or
/// nothing if it fails or takes too long.
fn run_own_status_line(command: &str, input: &[u8]) -> Vec<u8> {
    #[cfg(windows)]
    let mut child = Command::new("cmd");
    #[cfg(windows)]
    child.args(["/C", command]);
    #[cfg(not(windows))]
    let mut child = Command::new("sh");
    #[cfg(not(windows))]
    child.args(["-c", command]);
    let Ok(mut child) = child
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < OWN_STATUS_LINE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Vec::new();
            }
        }
    }
    let mut output = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut output);
    }
    output
}

/// The status-line helper: save the account's limits, then show the
/// person's own status line. Never fails: Claude Code shows what it prints.
pub fn run_status_line(account: &str) -> i32 {
    let mut input = Vec::new();
    let _ = std::io::stdin().take(MAX_INPUT).read_to_end(&mut input);
    let Ok(document) = serde_json::from_slice::<Value>(&input) else {
        return 0;
    };
    if let Some(windows) = claude_windows(&document) {
        let _ = save(&Usage {
            provider: "claude".into(),
            account: account.to_string(),
            windows,
            plan: None,
            updated_at: now(),
            note: None,
            lines: Vec::new(),
        });
    }
    if let Some(command) = own_status_line(&document) {
        let output = run_own_status_line(&command, &input);
        let _ = std::io::stdout().write_all(&output);
    }
    0
}

/// The `--settings` value that makes a Claude Code session report to the
/// helper at `helper` (a shell command line, already quoted).
pub fn claude_settings(helper: &str) -> String {
    serde_json::json!({
        "statusLine": { "type": "command", "command": helper, "padding": 0 }
    })
    .to_string()
}

// ── Codex ────────────────────────────────────────────────────────────────────

/// The windows in one Codex `rate_limits` object.
pub fn codex_windows(limits: &Value) -> Vec<Window> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let window = limits.get(*key)?;
            let used = window.get("used_percent").and_then(Value::as_f64)?;
            let minutes = window.get("window_minutes").and_then(Value::as_i64);
            Some(Window {
                label: minutes.map_or_else(|| "Limit".to_string(), window_label),
                used_percent: used.clamp(0.0, 100.0),
                resets_at: window.get("resets_at").and_then(Value::as_i64),
            })
        })
        .collect()
}

/// "5-hour", "Weekly", "Monthly", or "N-day"/"N-hour" for other lengths.
pub(crate) fn window_label(minutes: i64) -> String {
    match minutes {
        300 => "5-hour".into(),
        1440 => "Daily".into(),
        10080 => "Weekly".into(),
        43200 | 44640 => "Monthly".into(),
        m if m % 1440 == 0 => format!("{}-day", m / 1440),
        m if m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-minute"),
    }
}

/// The `rate_limits` object anywhere in one session-file line.
fn find_limits(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => map
            .get("rate_limits")
            .filter(|limits| limits.is_object())
            .or_else(|| map.values().find_map(find_limits)),
        Value::Array(items) => items.iter().find_map(find_limits),
        _ => None,
    }
}

/// The newest session files under a Codex home, newest first.
fn codex_session_files(home: &Path, limit: usize) -> Vec<PathBuf> {
    // sessions/YYYY/MM/DD/*.jsonl: walk the dated folders newest first.
    fn newest_dirs(path: &Path) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        dirs.reverse();
        dirs
    }
    let mut files = Vec::new();
    for year in newest_dirs(&home.join("sessions")) {
        for month in newest_dirs(&year) {
            for day in newest_dirs(&month) {
                let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&day)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                    .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
                    .collect();
                found.sort_by(|a, b| b.0.cmp(&a.0));
                files.extend(found.into_iter().map(|(_, path)| path));
                if files.len() >= limit {
                    files.truncate(limit);
                    return files;
                }
            }
        }
    }
    files
}

/// The latest limits Codex recorded under `home`.
pub fn codex_usage(home: &Path, account: &str) -> Option<Usage> {
    for file in codex_session_files(home, 5) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let latest = text
            .lines()
            .rev()
            .filter(|line| line.contains("\"rate_limits\""))
            .find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                let limits = find_limits(&value)?.clone();
                let windows = codex_windows(&limits);
                (!windows.is_empty()).then_some((limits, windows))
            });
        if let Some((limits, windows)) = latest {
            let updated_at = file
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or_else(now, |elapsed| elapsed.as_secs() as i64);
            return Some(Usage {
                provider: "codex".into(),
                account: account.to_string(),
                windows,
                plan: limits
                    .get("plan_type")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                updated_at,
                note: None,
                lines: Vec::new(),
            });
        }
    }
    None
}

/// Where Codex keeps an account's data: the profile's own folder, or the
/// system login's home.
pub(crate) fn codex_home(account: &str) -> Option<PathBuf> {
    if account == "system" {
        std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
    } else {
        Some(match account.parse() {
            Ok(id) => crate::agent_accounts::account_dir_of(id),
            Err(_) => crate::agent_accounts::root().join(account),
        })
    }
}

/// What to say for an account with no limits to show yet (and no note
/// from the live check): when they will appear for this agent.
pub fn pending_text(provider: &str) -> &'static str {
    // Live limits are asked for directly (see agent_usage_live), so a
    // signed-in account's limits show without waiting for a reply; this
    // is only the brief state while that check is in flight.
    match provider {
        "cursor-agent" => "Limits appear after signing in to Cursor.",
        _ => "Checking this agent's limits…",
    }
}

/// One account the usage view lists.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountUsage {
    pub provider: String,
    /// "system" or a profile id.
    pub account: String,
    /// "System login", or the profile's label.
    pub label: String,
    /// New sessions use this account by default.
    pub default: bool,
    pub usage: Option<Usage>,
}

/// Every agent account Dragent reads limits for: Claude Code and Codex
/// accounts, plus the system login of each other agent this machine uses.
/// Provider (the agent's CLI name), account ("system" or a profile id), label.
pub(crate) fn account_list() -> Vec<(String, String, String)> {
    let registry = crate::agent_accounts::Registry::load().unwrap_or_default();
    account_list_in(&registry)
}

fn account_list_in(registry: &crate::agent_accounts::Registry) -> Vec<(String, String, String)> {
    let mut rows = Vec::new();
    for provider in ["claude", "codex", "cursor-agent"] {
        rows.push((
            provider.to_string(),
            "system".to_string(),
            "System login".to_string(),
        ));
        rows.extend(
            registry
                .profiles
                .iter()
                .filter(|profile| profile.provider == provider)
                .map(|profile| {
                    (
                        provider.to_string(),
                        profile.id.to_string(),
                        profile.label.clone(),
                    )
                }),
        );
    }
    // The other agents with a limit source, when this machine uses them:
    // their own CLI's login only.
    for provider in crate::agent_usage_providers::present() {
        if !rows
            .iter()
            .any(|(known, account, _)| known == provider && account == "system")
        {
            rows.push((
                provider.to_string(),
                "system".to_string(),
                "System login".to_string(),
            ));
        }
    }
    rows
}

/// The reading to show: the newest of the live one and the local one, with
/// the live check's note when it is newer than the reading (or there is
/// nothing else to show).
fn merged(local: Option<Usage>, live: Option<crate::agent_usage_live::Live>) -> Option<Usage> {
    let Some(live) = live else { return local };
    let mut picked = match (local, live.last_good.clone()) {
        (Some(local), Some(fetched)) => Some(if local.updated_at > fetched.updated_at {
            local
        } else {
            fetched
        }),
        (one, other) => one.or(other),
    };
    if let Some(usage) = picked.as_mut() {
        if usage.plan.is_none() {
            usage.plan = live.plan.clone();
        }
        if live.note.is_some() && live.note_at >= usage.updated_at {
            usage.note = live.note.clone();
        }
        return picked;
    }
    let note = live.note?;
    Some(Usage {
        provider: String::new(),
        account: String::new(),
        windows: Vec::new(),
        plan: live.plan,
        updated_at: live.note_at,
        note: Some(note),
        lines: Vec::new(),
    })
}

/// Every agent account on this machine (see [`account_list`]) with its
/// latest reading. Reads files and memory only; call it off the UI thread. The
/// live readings come from [`crate::agent_usage_live::refresh_due`].
pub fn accounts() -> Vec<AccountUsage> {
    use crate::agent_accounts::{Registry, Selection};
    let registry = Registry::load().unwrap_or_default();
    account_list_in(&registry)
        .into_iter()
        .map(|(provider, account, label)| {
            let default = registry
                .defaults
                .get(&provider)
                .cloned()
                .unwrap_or_default();
            let is_default = match &default {
                Selection::Profile(id) => id.to_string() == account,
                Selection::System | Selection::Inherit => account == "system",
            };
            let local = match provider.as_str() {
                "codex" => codex_home(&account).and_then(|home| codex_usage(&home, &account)),
                _ => saved(&provider, &account),
            };
            let mut usage = merged(local, crate::agent_usage_live::live(&provider, &account));
            if let Some(usage) = usage.as_mut() {
                usage.provider = provider.clone();
                usage.account = account.clone();
            }
            AccountUsage {
                provider,
                account,
                label,
                default: is_default,
                usage,
            }
        })
        .collect()
}

/// Make `account` ("system" or a profile id) the one new `provider`
/// sessions use on this machine.
pub fn set_default(provider: &str, account: &str) -> Result<(), String> {
    use crate::agent_accounts::{Registry, Selection};
    let selection = if account == "system" {
        Selection::System
    } else {
        Selection::Profile(account.parse().map_err(|_| "Unknown account".to_string())?)
    };
    Registry::update(|registry| registry.set_default(provider, None, selection))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("dragent-usage-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_claude_code_status_line_limits() {
        let input = serde_json::json!({
            "rate_limits": {
                "five_hour": { "used_percentage": 23.5, "resets_at": 1738425600 },
                "seven_day": { "used_percentage": 41.2, "resets_at": 1738857600 },
                "spend_limit": { "used_percentage": 62.8, "resets_at": 1740787200, "period": "monthly" }
            }
        });
        let windows = claude_windows(&input).unwrap();
        let labels: Vec<_> = windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["5-hour", "Weekly", "Monthly spend"]);
        assert_eq!(windows[1].used_percent, 41.2);
        assert_eq!(windows[0].resets_at, Some(1738425600));
        // API-key sign-ins report no limits; nor does a session before its first reply.
        assert_eq!(claude_windows(&serde_json::json!({"model": {}})), None);
        assert_eq!(
            claude_windows(&serde_json::json!({"rate_limits": {}})),
            None
        );
    }

    #[test]
    fn reads_the_newest_codex_limits() {
        let home = scratch("codex");
        let day = home.join("sessions/2026/11/15");
        std::fs::create_dir_all(&day).unwrap();
        let older = r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":10.0,"window_minutes":300,"resets_at":100},"secondary":null,"plan_type":"plus"}}}"#;
        let newer = r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":12.5,"window_minutes":300,"resets_at":200},"secondary":{"used_percent":40.0,"window_minutes":10080,"resets_at":900},"plan_type":"plus"}}}"#;
        std::fs::write(
            day.join("rollout-a.jsonl"),
            format!("{{\"type\":\"session_meta\"}}\n{older}\n{newer}\n"),
        )
        .unwrap();
        let usage = codex_usage(&home, "system").unwrap();
        assert_eq!(usage.plan.as_deref(), Some("plus"));
        assert_eq!(
            usage.windows,
            [
                Window {
                    label: "5-hour".into(),
                    used_percent: 12.5,
                    resets_at: Some(200)
                },
                Window {
                    label: "Weekly".into(),
                    used_percent: 40.0,
                    resets_at: Some(900)
                },
            ]
        );
        assert_eq!(usage.highest(0).unwrap().label, "Weekly");
        // A window past its reset no longer counts.
        assert_eq!(usage.highest(1000), None);
    }

    #[test]
    fn the_newest_reading_wins_and_live_notes_show() {
        use crate::agent_usage_live::Live;
        let reading = |at: i64, used: f64| Usage {
            provider: "claude".into(),
            account: "system".into(),
            windows: vec![Window {
                label: "5-hour".into(),
                used_percent: used,
                resets_at: None,
            }],
            plan: None,
            updated_at: at,
            note: None,
            lines: Vec::new(),
        };
        let live = Live {
            last_good: Some(reading(100, 10.0)),
            plan: Some("Pro".into()),
            ..Default::default()
        };
        // A newer status-line reading beats an older live one, keeping the plan.
        let shown = merged(Some(reading(200, 30.0)), Some(live.clone())).unwrap();
        assert_eq!(
            (shown.windows[0].used_percent, shown.plan.as_deref()),
            (30.0, Some("Pro"))
        );
        assert_eq!(
            merged(Some(reading(50, 30.0)), Some(live.clone()))
                .unwrap()
                .windows[0]
                .used_percent,
            10.0
        );
        // A later failed check marks the reading stale.
        let stale = Live {
            note: Some("stale".into()),
            note_at: 300,
            ..live.clone()
        };
        assert_eq!(
            merged(None, Some(stale)).unwrap().note.as_deref(),
            Some("stale")
        );
        // Nothing but a note: shown on its own.
        let only_note = Live {
            note: Some("Sign in".into()),
            note_at: 5,
            ..Default::default()
        };
        let shown = merged(None, Some(only_note)).unwrap();
        assert!(shown.windows.is_empty() && shown.note.as_deref() == Some("Sign in"));
        assert_eq!(merged(None, Some(Live::default())), None);
    }

    #[test]
    fn no_provider_waits_for_a_reply() {
        // Limits are checked live for every signed-in account; no
        // provider's pending text may promise a reply will help.
        for provider in ["claude", "codex", "cursor-agent"] {
            assert!(
                !pending_text(provider).contains("reply"),
                "{provider}: {}",
                pending_text(provider)
            );
        }
        for provider in crate::agent_usage_providers::PROVIDERS {
            assert!(!pending_text(provider).contains("reply"));
        }
    }

    #[test]
    fn window_lengths_read_as_people_say_them() {
        assert_eq!(window_label(300), "5-hour");
        assert_eq!(window_label(10080), "Weekly");
        assert_eq!(window_label(43200), "Monthly");
        assert_eq!(window_label(2880), "2-day");
    }

    #[test]
    fn the_status_line_setting_points_at_the_helper() {
        let settings: Value = serde_json::from_str(&claude_settings("'/bin/dragent' --x")).unwrap();
        assert_eq!(settings["statusLine"]["type"], "command");
        assert_eq!(settings["statusLine"]["command"], "'/bin/dragent' --x");
    }

    #[cfg(unix)]
    #[test]
    fn the_persons_own_status_line_still_shows() {
        let output = run_own_status_line("read input; echo \"mine:$input\"", b"{}\n");
        assert_eq!(String::from_utf8(output).unwrap(), "mine:{}\n");
        // One that hangs is left out rather than freezing Claude Code's footer.
        let started = std::time::Instant::now();
        assert!(run_own_status_line("sleep 30", b"").is_empty());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn dragent_never_runs_itself_as_the_persons_status_line() {
        let project = scratch("claude-project");
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        std::fs::write(
            project.join(".claude/settings.json"),
            format!(
                r#"{{"statusLine":{{"type":"command","command":"x {STATUS_LINE_ARG} system"}}}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            project.join(".claude/settings.local.json"),
            r#"{"statusLine":{"type":"command","command":"my-line"}}"#,
        )
        .unwrap();
        let input = serde_json::json!({ "workspace": { "project_dir": project } });
        assert_eq!(own_status_line(&input).as_deref(), Some("my-line"));
        std::fs::remove_file(project.join(".claude/settings.local.json")).unwrap();
        // Only Dragent's own entry in the project: fall through, never loop.
        assert_ne!(
            own_status_line(&input)
                .as_deref()
                .map(|c| c.contains(STATUS_LINE_ARG)),
            Some(true)
        );
    }
}
