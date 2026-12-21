//! Live plan limits for the agents beyond Claude Code and Codex, read before
//! any chat so they show at launch.
//!
//! - OpenCode: the OpenCode Go key in OpenCode's own `auth.json` (or
//!   `OPENCODE_API_KEY`) is sent only to opencode.ai's Go usage endpoint.
//! - GitHub Copilot: `gh api /copilot_internal/user` with the host pinned;
//!   `gh` uses and refreshes its own login, Dragent only sees the answer.
//!   Falls back to the Copilot CLI's own cached answer. Another account's
//!   quota is never shown.
//! - Cursor: the account's token from its state database (unsealed on
//!   macOS for the system login, like the reference app) or the generic
//!   Keychain entry, sent only to Cursor's dashboard service. Isolated
//!   profiles never read the machine Keychain.
//! - Antigravity: the `agy` CLI's own `/usage` command; no credentials read.
//! - Kimi Code and Grok: the CLI's token file, sent only to that provider's
//!   usage endpoint.
//!
//! Every credential is read into memory for one request and dropped: never
//! logged, saved or written to the Keychain. Expired tokens are reported,
//! never refreshed; refresh tokens are never touched. Endpoints are fixed
//! here, never taken from the environment, so a token can't be sent
//! anywhere else. Failures follow the same back-off as Claude and Codex
//! (see [`crate::agent_usage_live`]).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::agent_usage::{now, window_label, Usage, UsageLine, Window};
use crate::agent_usage_live::{
    backoff_secs, iso_seconds, percent, run_with_timeout, title_case, Outcome, NOTE_EDGE_BLOCKED,
    NOTE_RATE_LIMITED, NOTE_UNREACHABLE, REQUEST_TIMEOUT,
};

/// Answers larger than this are not a usage reading.
const MAX_BODY: u64 = 2 * 1024 * 1024;
/// Credential files larger than this are not the CLI's.
const MAX_CREDENTIAL_FILE: u64 = 1024 * 1024;
/// A token this close to expiry is treated as expired.
const EXPIRY_SKEW: i64 = 60;

const OPENCODE_GO_USAGE_URL: &str = "https://opencode.ai/zen/go/v1/usage";
const CURSOR_USAGE_URL: &str =
    "https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage";
const CURSOR_PLAN_URL: &str = "https://api2.cursor.sh/aiserver.v1.DashboardService/GetPlanInfo";
const KIMI_USAGE_URL: &str = "https://api.kimi.com/coding/v1/usages";
const GROK_BILLING_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
const GROK_PREFERRED_ISSUER: &str = "https://auth.x.ai";
const GROK_CURSOR_SESSION: &str = "cursor::session";

/// The Copilot CLI's cached answer is used while it is this fresh.
const COPILOT_CACHE_MAX_AGE: i64 = 7 * 24 * 3600;
/// `gh api` gets this long.
const GH_TIMEOUT: Duration = Duration::from_secs(8);
/// `agy -p /usage` gets this long.
const AGY_TIMEOUT: Duration = Duration::from_secs(30);
/// After `agy` couldn't report (signed out, old version), wait this long.
const AGY_FAILURE_BACKOFF: i64 = 3600;

pub const NOTE_OPENCODE_NO_GO: &str = "Signed in to OpenCode. Plan bars need an OpenCode Go login.";
pub const NOTE_OPENCODE_NOT_SUBSCRIBED: &str = "No OpenCode Go subscription on this login";
pub const NOTE_OPENCODE_SIGN_IN: &str = "Sign in to OpenCode Go again";
pub const NOTE_COPILOT_SIGN_IN: &str =
    "Sign in to the GitHub CLI (gh auth login) to see Copilot limits";
pub const NOTE_COPILOT_OTHER_ACCOUNT: &str =
    "The GitHub CLI is signed in to a different account than Copilot";
pub const NOTE_CURSOR_SIGN_IN: &str = "Sign in to Cursor again";
pub const NOTE_CURSOR_KEYCHAIN: &str =
    "Usage isn't available: Cursor keeps this sign-in in the Keychain";
pub const NOTE_CURSOR_SIGNED_OUT: &str =
    "Sign in to Cursor (cursor-agent login) to see plan limits";
pub const NOTE_OPENCODE_SIGNED_OUT: &str = "Sign in to OpenCode Go to see plan limits";
pub const NOTE_ANTIGRAVITY: &str = "Antigravity couldn't report usage. Sign in or update agy.";
pub const NOTE_KIMI_SIGN_IN: &str = "Run kimi to refresh its sign-in";
pub const NOTE_GROK_SIGN_IN: &str = "Run grok to refresh its sign-in";
pub const NOTE_GROK_CANT_REPORT: &str = "This Grok sign-in can't report usage";

/// The provider keys (agent CLI names) this file reads limits for.
pub const PROVIDERS: [&str; 6] = ["opencode", "copilot", "cursor-agent", "agy", "kimi", "grok"];

/// The providers this machine shows signs of using: a cheap file check,
/// no process or network.
pub(crate) fn present() -> Vec<&'static str> {
    PROVIDERS
        .into_iter()
        .filter(|provider| is_present(provider))
        .collect()
}

fn is_present(provider: &str) -> bool {
    let home = dirs::home_dir();
    let under_home = |rel: &str| home.as_ref().is_some_and(|home| home.join(rel).exists());
    match provider {
        "opencode" => {
            opencode_data_dir().is_some_and(|dir| dir.join("auth.json").is_file())
                || env_set("OPENCODE_API_KEY")
                || env_set("OPENCODE_AUTH_CONTENT")
        }
        "copilot" => {
            copilot_home().is_some_and(|dir| dir.is_dir())
                || copilot_cache_file().is_some_and(|f| f.is_file())
        }
        "cursor-agent" => under_home(".cursor/cli-config.json") || under_home(".cursor/auth.json"),
        "agy" => under_home(".gemini/antigravity-cli"),
        "kimi" => kimi_credentials_file().is_some(),
        "grok" => grok_auth_file().is_some_and(|file| file.is_file()),
        _ => false,
    }
}

fn env_set(key: &str) -> bool {
    std::env::var(key).is_ok_and(|value| !value.trim().is_empty())
}

/// Fetch one provider's limits for its system login. Blocking.
pub(crate) fn fetch(provider: &str, account: &str) -> Outcome {
    match provider {
        "opencode" => opencode_fetch(),
        "copilot" => copilot_fetch(),
        "cursor-agent" => cursor_fetch(account),
        "agy" => agy_fetch(),
        "kimi" => kimi_fetch(),
        "grok" => grok_fetch(),
        _ => Outcome::NoLimits {
            note: None,
            plan: None,
        },
    }
}

fn reading(
    provider: &str,
    windows: Vec<Window>,
    plan: Option<String>,
    lines: Vec<UsageLine>,
    at: i64,
) -> Usage {
    Usage {
        provider: provider.into(),
        account: "system".into(),
        windows,
        plan,
        updated_at: at,
        note: None,
        lines,
    }
}

fn no_limits(note: &str) -> Outcome {
    Outcome::NoLimits {
        note: Some(note.to_string()),
        plan: None,
    }
}

/// A small JSON file the CLI owns, read without following it if it is huge.
fn read_json_file(path: &Path) -> Option<Value> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_CREDENTIAL_FILE {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_CREDENTIAL_FILE)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text).ok()
}

/// JSON with whole-line `//` comments (the Copilot CLI's files).
fn parse_jsonc(text: &str) -> Option<Value> {
    let stripped: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&stripped).ok()
}

// ── HTTP ─────────────────────────────────────────────────────────────────────

/// One HTTP answer.
struct Answer {
    status: u16,
    body: Option<Value>,
    retry_after: Option<String>,
    edge_blocked: bool,
}

/// One request to a fixed provider endpoint: no redirects (a credential is
/// never carried elsewhere), capped body, errors without the request in them.
fn http(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Answer, ()> {
    let agent = ureq::AgentBuilder::new()
        .timeout(REQUEST_TIMEOUT)
        .redirects(0)
        .build();
    let mut request = agent.request(method, url).set("Accept", "application/json");
    for (key, value) in headers {
        request = request.set(key, value);
    }
    let response = match body {
        Some(body) => request.send_json(body.clone()),
        None => request.call(),
    };
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(_)) => return Err(()),
    };
    let status = response.status();
    let retry_after = response.header("retry-after").map(str::to_string);
    let html = response
        .header("content-type")
        .is_some_and(|kind| kind.contains("text/html"));
    let mitigated = response.header("cf-mitigated").is_some();
    let mut text = String::new();
    let _ = response
        .into_reader()
        .take(MAX_BODY)
        .read_to_string(&mut text);
    let body = serde_json::from_str(&text).ok();
    let edge_blocked = status == 403 && (mitigated || html);
    Ok(Answer {
        status,
        body,
        retry_after,
        edge_blocked,
    })
}

/// The outcome every provider shares for refusals and failures; `None` for
/// a 2xx (or a status the provider reads itself).
fn refusal(answer: &Answer, provider: &str) -> Option<Outcome> {
    let now = now();
    if answer.edge_blocked {
        return Some(Outcome::Stale {
            note: NOTE_EDGE_BLOCKED,
            backoff: backoff_secs(403, answer.retry_after.as_deref(), now),
        });
    }
    match answer.status {
        200..=299 => None,
        429 => Some(Outcome::Stale {
            note: NOTE_RATE_LIMITED,
            backoff: backoff_secs(429, answer.retry_after.as_deref(), now),
        }),
        401 | 403 => None,
        status => {
            log::warn!("{provider} usage check failed with HTTP {status}");
            Some(Outcome::Stale {
                note: NOTE_UNREACHABLE,
                backoff: 0,
            })
        }
    }
}

// ── OpenCode ─────────────────────────────────────────────────────────────────

/// OpenCode's data folder: `$XDG_DATA_HOME/opencode`, else
/// `~/.local/share/opencode`.
fn opencode_data_dir() -> Option<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
    {
        Some(dir) => Some(dir.join("opencode")),
        None => dirs::home_dir().map(|home| home.join(".local/share/opencode")),
    }
}

/// Which OpenCode Go key a machine has.
#[derive(Debug, PartialEq)]
pub(crate) enum GoKey {
    Key(String),
    /// Signed in to OpenCode (other providers), but not to OpenCode Go.
    SignedInWithoutGo,
    None,
}

/// The Go key in OpenCode's `auth.json` document, else the environment's.
pub(crate) fn opencode_go_key(auth: Option<&Value>, env_key: Option<String>) -> GoKey {
    let from_auth = auth
        .and_then(|auth| auth.get("opencode-go"))
        .filter(|entry| entry.get("type").and_then(Value::as_str) == Some("api"))
        .and_then(|entry| entry.get("key"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty());
    if let Some(key) = from_auth {
        return GoKey::Key(key.to_string());
    }
    if let Some(key) = env_key
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
    {
        return GoKey::Key(key);
    }
    if auth
        .and_then(Value::as_object)
        .is_some_and(|entries| !entries.is_empty())
    {
        return GoKey::SignedInWithoutGo;
    }
    GoKey::None
}

/// The windows in OpenCode Go's usage answer.
pub(crate) fn parse_opencode_go(root: &Value) -> Vec<Window> {
    let Some(usage) = root.get("usage").filter(|u| u.is_object()) else {
        return Vec::new();
    };
    [
        ("rolling", "5-hour"),
        ("weekly", "Weekly"),
        ("monthly", "Monthly"),
    ]
    .iter()
    .filter_map(|(key, label)| {
        let window = usage.get(*key).filter(|w| w.is_object())?;
        Some(Window {
            label: label.to_string(),
            used_percent: percent(window.get("percent"))?,
            resets_at: iso_seconds(window.get("resetsAt")),
        })
    })
    .collect()
}

fn opencode_fetch() -> Outcome {
    let auth = std::env::var("OPENCODE_AUTH_CONTENT")
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .or_else(|| opencode_data_dir().and_then(|dir| read_json_file(&dir.join("auth.json"))));
    let key = opencode_go_key(auth.as_ref(), std::env::var("OPENCODE_API_KEY").ok());
    drop(auth);
    let key = match key {
        GoKey::Key(key) => key,
        GoKey::SignedInWithoutGo => return no_limits(NOTE_OPENCODE_NO_GO),
        GoKey::None => return no_limits(NOTE_OPENCODE_SIGNED_OUT),
    };
    let Ok(answer) = http(
        "GET",
        OPENCODE_GO_USAGE_URL,
        &[("Authorization", &format!("Bearer {key}"))],
        None,
    ) else {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    };
    drop(key);
    if let Some(outcome) = refusal(&answer, "opencode") {
        return outcome;
    }
    let error_type = answer
        .body
        .as_ref()
        .and_then(|b| b.pointer("/error/type"))
        .and_then(Value::as_str);
    if answer.status == 403 || error_type == Some("EntitlementError") {
        return no_limits(NOTE_OPENCODE_NOT_SUBSCRIBED);
    }
    if answer.status == 401 || error_type == Some("AuthError") {
        return no_limits(NOTE_OPENCODE_SIGN_IN);
    }
    let windows = answer
        .body
        .as_ref()
        .map(parse_opencode_go)
        .unwrap_or_default();
    if windows.is_empty() {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    }
    Outcome::Reading(reading(
        "opencode",
        windows,
        Some("Go".into()),
        Vec::new(),
        now(),
    ))
}

// ── GitHub Copilot ───────────────────────────────────────────────────────────

fn copilot_home() -> Option<PathBuf> {
    std::env::var_os("COPILOT_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".copilot")))
}

fn copilot_cache_file() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = dirs::home_dir().map(|home| home.join("Library/Caches"));
    #[cfg(not(target_os = "macos"))]
    let base = dirs::cache_dir();
    base.map(|dir| dir.join("copilot/copilot-user-cache.json"))
}

/// The account the Copilot CLI last signed in as: (login, host).
pub(crate) fn copilot_identity(config: &Value) -> Option<(String, String)> {
    let user = config.get("lastLoggedInUser")?;
    let login = user.get("login")?.as_str()?.trim();
    if login.is_empty() {
        return None;
    }
    let host = user
        .get("host")
        .and_then(Value::as_str)
        .map(|host| {
            host.trim()
                .trim_start_matches("https://")
                .trim_end_matches('/')
        })
        .filter(|host| !host.is_empty())
        .unwrap_or("github.com");
    Some((login.to_string(), host.to_string()))
}

/// A host name safe to hand `gh` as an argument.
fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// "individual" → plan names people know.
fn copilot_plan(root: &Value) -> Option<String> {
    let sku = root
        .get("access_type_sku")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if sku.contains("free") {
        return Some("Free".into());
    }
    let plan = root.get("copilot_plan").and_then(Value::as_str)?.trim();
    Some(match plan {
        "" => return None,
        "individual" => "Pro".into(),
        "individual_pro" => "Pro+".into(),
        other => title_case(other),
    })
}

/// The windows and plan in a `/copilot_internal/user` answer.
pub(crate) fn parse_copilot(root: &Value) -> (Vec<Window>, Option<String>) {
    let resets = iso_seconds(root.get("quota_reset_date_utc")).or_else(|| {
        let date = root.get("quota_reset_date")?.as_str()?;
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)
            .map(|at| at.and_utc().timestamp())
    });
    let mut windows = Vec::new();
    for (key, label) in [
        ("premium_interactions", "Premium requests"),
        ("chat", "Chat"),
        ("completions", "Completions"),
    ] {
        let Some(snapshot) = root
            .pointer(&format!("/quota_snapshots/{key}"))
            .filter(|s| s.is_object())
        else {
            continue;
        };
        if snapshot.get("unlimited").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let entitlement = snapshot
            .get("entitlement")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let remaining = snapshot.get("remaining").and_then(Value::as_f64);
        // No allowance at all on this plan: not a limit to watch.
        if entitlement <= 0.0 {
            continue;
        }
        let used = match (remaining, percent(snapshot.get("percent_remaining"))) {
            (Some(remaining), _) => {
                ((entitlement - remaining) / entitlement * 100.0).clamp(0.0, 100.0)
            }
            (None, Some(left)) => 100.0 - left,
            (None, None) => continue,
        };
        windows.push(Window {
            label: label.into(),
            used_percent: used,
            resets_at: resets,
        });
    }
    (windows, copilot_plan(root))
}

/// The newest cached answer for `login` (any when unknown) that is still
/// current: (answer, retrieved at).
pub(crate) fn copilot_cached(cache: &Value, login: Option<&str>, now: i64) -> Option<(Value, i64)> {
    cache
        .get("copilotUserCache")?
        .as_object()?
        .values()
        .filter_map(|entry| {
            let response = entry.get("response")?;
            let at = iso_seconds(entry.get("retrievedAt"))?;
            let who = response.get("login").and_then(Value::as_str)?;
            let matches = login.is_none_or(|login| login.eq_ignore_ascii_case(who));
            let resets = iso_seconds(response.get("quota_reset_date_utc"));
            let current =
                now - at <= COPILOT_CACHE_MAX_AGE && resets.is_none_or(|reset| reset > now);
            (matches && current).then(|| (response.clone(), at))
        })
        .max_by_key(|(_, at)| *at)
}

fn gh_copilot_user(host: &str) -> Option<Value> {
    let mut command = crate::host_tools::command("gh");
    command
        .args(["api", "--hostname", host, "/copilot_internal/user"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env_remove("GH_HOST");
    let (ok, output) = run_with_timeout(command, GH_TIMEOUT)?;
    if !ok {
        return None;
    }
    serde_json::from_slice(&output).ok()
}

fn copilot_fetch() -> Outcome {
    let identity = copilot_home()
        .and_then(|home| std::fs::read_to_string(home.join("config.json")).ok())
        .and_then(|text| parse_jsonc(&text))
        .and_then(|config| copilot_identity(&config));
    let host = identity
        .as_ref()
        .map_or("github.com", |(_, host)| host.as_str())
        .to_string();
    let login = identity.map(|(login, _)| login);
    let now = now();
    let mut mismatch = false;
    if valid_host(&host) {
        if let Some(answer) = gh_copilot_user(&host) {
            let who = answer.get("login").and_then(Value::as_str);
            match (login.as_deref(), who) {
                (Some(expected), Some(who)) if !expected.eq_ignore_ascii_case(who) => {
                    mismatch = true
                }
                _ => {
                    let (windows, plan) = parse_copilot(&answer);
                    if !windows.is_empty() || plan.is_some() {
                        return Outcome::Reading(reading(
                            "copilot",
                            windows,
                            plan,
                            Vec::new(),
                            now,
                        ));
                    }
                }
            }
        }
    }
    let cached = copilot_cache_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| parse_jsonc(&text))
        .and_then(|cache| copilot_cached(&cache, login.as_deref(), now));
    if let Some((answer, at)) = cached {
        let (windows, plan) = parse_copilot(&answer);
        if !windows.is_empty() || plan.is_some() {
            return Outcome::Reading(reading("copilot", windows, plan, Vec::new(), at));
        }
    }
    no_limits(if mismatch {
        NOTE_COPILOT_OTHER_ACCOUNT
    } else {
        NOTE_COPILOT_SIGN_IN
    })
}

// ── Cursor ───────────────────────────────────────────────────────────────────

/// A JWT's `exp` (Unix seconds), read without verifying it.
pub(crate) fn jwt_expiry(token: &str) -> Option<i64> {
    use base64::Engine as _;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    claims
        .get("exp")
        .and_then(Value::as_f64)
        .map(|exp| exp as i64)
}

fn usable_cursor_token(token: String) -> Option<String> {
    Some(token.trim().to_string()).filter(|token| token.split('.').count() == 3)
}

/// Where the Cursor CLI's sign-in was found.
enum CursorToken {
    File(String),
    /// Signed in, but the token is only in the OS credential store in a
    /// form this account may not read (an isolated profile, or a sealed
    /// cell on a platform without an unseal path).
    KeychainOnly,
    Nothing,
}

/// The account's home: the machine's own for the system login, its
/// private folder for a profile.
fn cursor_home(account: &str) -> Option<PathBuf> {
    if account == "system" {
        dirs::home_dir()
    } else {
        Some(match account.parse() {
            Ok(id) => crate::agent_accounts::account_dir_of(id),
            Err(_) => crate::agent_accounts::root().join(account),
        })
    }
}

/// Cursor's VS Code-style state database under `home`, per platform —
/// the same layout the reference app reads.
fn cursor_state_db(home: &Path) -> PathBuf {
    let rel = ["Cursor", "User", "globalStorage", "state.vscdb"];
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
            .join(Path::new("").join(rel.iter().collect::<PathBuf>()))
    } else if cfg!(target_os = "windows") {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"));
        roaming.join(rel.iter().collect::<PathBuf>())
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        config.join(rel.iter().collect::<PathBuf>())
    }
}

/// `(access token cell, membership type)` from Cursor's state database,
/// read-only. The token cell may be a plain JWT or a safe-storage seal.
fn read_cursor_state(db: &Path) -> Option<(String, Option<String>)> {
    use diesel::prelude::*;
    use diesel::sql_types::Text;
    #[derive(QueryableByName)]
    struct ItemRow {
        #[diesel(sql_type = Text, column_name = "key")]
        item_key: String,
        #[diesel(sql_type = Nullable<Text>, column_name = "value")]
        item_value: Option<String>,
    }
    use diesel::sql_types::Nullable;
    let url = format!("file:{}?mode=ro", crate::agent_transcript::uri_path(db));
    let mut connection = diesel::SqliteConnection::establish(&url).ok()?;
    let rows: Vec<ItemRow> =
        diesel::sql_query("SELECT key, value FROM ItemTable WHERE key IN (?1, ?2)")
            .bind::<Text, _>("cursorAuth/accessToken")
            .bind::<Text, _>("cursorAuth/stripeMembershipType")
            .load(&mut connection)
            .ok()?;
    let token = rows
        .iter()
        .find(|row| row.item_key == "cursorAuth/accessToken")
        .and_then(|row| row.item_value.clone())
        .filter(|value| !value.trim().is_empty())?;
    let plan = rows
        .iter()
        .find(|row| row.item_key == "cursorAuth/stripeMembershipType")
        .and_then(|row| row.item_value.clone())
        .filter(|value| !value.trim().is_empty());
    Some((token, plan))
}

const SEALED_V1_PREFIX: &str = "cursor-safe-storage:v1:";

/// Whether a stored token cell is a safe-storage seal rather than a
/// usable token (the documented text envelope, or a raw v10/v11 blob).
fn is_cursor_sealed(value: &str) -> bool {
    value.starts_with("cursor-safe-storage:")
        || ((value.starts_with("v10") || value.starts_with("v11"))
            && !value.bytes().all(|b| b.is_ascii_graphic()))
}

/// Unseal a v1 safe-storage token with `password` (macOS v10 scheme:
/// PBKDF2-HMAC-SHA1, AES-128-CBC, space-filled IV) — the same envelope
/// Chromium-family safeStorage seals with.
fn decrypt_cursor_sealed(sealed: &str, password: &str) -> Option<String> {
    use base64::Engine as _;
    let encoded = sealed.strip_prefix(SEALED_V1_PREFIX)?;
    if encoded.len() > ((8192 + 16 + 3) / 3) * 4 + 4 {
        return None;
    }
    let blob = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    if blob.len() < 3 + 16 || &blob[..3] != b"v10" {
        return None;
    }
    let ciphertext = &blob[3..];
    if ciphertext.len() % 16 != 0 {
        return None;
    }
    let key = crate::browser_cookies::pbkdf2_sha1_16(password.as_bytes(), b"saltysalt", 1003);
    let plain = crate::browser_cookies::decrypt_v10(&key, ciphertext, false)?;
    let usable = !plain.is_empty()
        && plain.len() <= 8192
        && plain.bytes().all(|b| (0x21..=0x7e).contains(&b));
    usable.then_some(plain)
}

/// A bounded `security` lookup with a clean environment (no shell), so
/// a keychain answer can never be spoofed by the caller's PATH.
fn security_cli(home: &Path, args: &[&str]) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let mut command = std::process::Command::new("/usr/bin/security");
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin");
    let (success, bytes) = run_with_timeout(command, Duration::from_secs(3))?;
    success
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// The account's Cursor token and membership plan: from its state
/// database first (unsealing on macOS for the system login, as the
/// reference app does), then the legacy auth file, then — for the
/// system login only — the generic Keychain entry. Isolated profiles
/// never read the machine Keychain.
fn cursor_token(home: &Path, isolated: bool) -> (CursorToken, Option<String>) {
    let (stored, plan): (Option<String>, Option<String>) =
        read_cursor_state(&cursor_state_db(home))
            .map(|(token, plan)| (Some(token), plan))
            .unwrap_or_default();
    if let Some(raw) = stored {
        if let Some(token) = usable_cursor_token(raw.clone()) {
            return (CursorToken::File(token), plan);
        }
        if !isolated && is_cursor_sealed(&raw) {
            if let Some(password) = security_cli(
                home,
                &[
                    "find-generic-password",
                    "-s",
                    "Cursor Safe Storage",
                    "-a",
                    "Cursor",
                    "-w",
                ],
            ) {
                if let Some(token) =
                    decrypt_cursor_sealed(&raw, &password).and_then(usable_cursor_token)
                {
                    return (CursorToken::File(token), plan);
                }
            }
        }
    }
    if let Some(token) = read_json_file(&home.join(".cursor/auth.json"))
        .and_then(|auth| {
            auth.get("accessToken")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .and_then(usable_cursor_token)
    {
        return (CursorToken::File(token), plan);
    }
    if !isolated {
        if let Some(token) = security_cli(
            home,
            &["find-generic-password", "-s", "cursor-access-token", "-w"],
        )
        .and_then(usable_cursor_token)
        {
            return (CursorToken::File(token), plan);
        }
    }
    let signed_in = read_json_file(&home.join(".cursor/cli-config.json")).is_some_and(|config| {
        config
            .get("authInfo")
            .is_some_and(|info| info.get("email").is_some())
    });
    if signed_in {
        (CursorToken::KeychainOnly, plan)
    } else {
        (CursorToken::Nothing, plan)
    }
}

/// Which kind of Cursor sign-in this machine has (tests).
#[cfg(test)]
pub(crate) fn fetch_token_kind_for_tests() -> &'static str {
    match cursor_token(&dirs::home_dir().unwrap_or_default(), false).0 {
        CursorToken::File(_) => "file",
        CursorToken::KeychainOnly => "keychain-only",
        CursorToken::Nothing => "nothing",
    }
}

/// Milliseconds as a JSON number or string → Unix seconds.
fn millis(value: Option<&Value>) -> Option<i64> {
    let ms = value.and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))?;
    (ms > 0.0).then(|| (ms / 1000.0) as i64)
}

/// The windows in Cursor's `GetCurrentPeriodUsage` answer.
pub(crate) fn parse_cursor_usage(root: &Value) -> Vec<Window> {
    let resets = millis(root.get("billingCycleEnd"));
    let Some(plan) = root.get("planUsage").filter(|p| p.is_object()) else {
        return Vec::new();
    };
    [
        ("totalPercentUsed", "Monthly"),
        ("autoPercentUsed", "Monthly · Auto"),
        ("apiPercentUsed", "Monthly · Other models"),
    ]
    .iter()
    .filter_map(|(key, label)| {
        Some(Window {
            label: label.to_string(),
            used_percent: percent(plan.get(*key))?,
            resets_at: resets,
        })
    })
    .collect()
}

fn cursor_fetch(account: &str) -> Outcome {
    let Some(home) = cursor_home(account) else {
        return no_limits(NOTE_CURSOR_SIGNED_OUT);
    };
    let isolated = account != "system";
    let (token, stored_plan) = match cursor_token(&home, isolated) {
        (CursorToken::File(token), plan) => (token, plan),
        (CursorToken::KeychainOnly, _) => return no_limits(NOTE_CURSOR_KEYCHAIN),
        (CursorToken::Nothing, _) => return no_limits(NOTE_CURSOR_SIGNED_OUT),
    };
    if jwt_expiry(&token).is_some_and(|exp| exp <= now() + EXPIRY_SKEW) {
        return no_limits(NOTE_CURSOR_SIGN_IN);
    }
    let bearer = format!("Bearer {token}");
    drop(token);
    let headers = [
        ("Authorization", bearer.as_str()),
        ("Connect-Protocol-Version", "1"),
    ];
    let Ok(answer) = http("POST", CURSOR_USAGE_URL, &headers, Some(&json!({}))) else {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    };
    if let Some(outcome) = refusal(&answer, "cursor") {
        return outcome;
    }
    if matches!(answer.status, 401 | 403) {
        return no_limits(NOTE_CURSOR_SIGN_IN);
    }
    let windows = answer
        .body
        .as_ref()
        .map(parse_cursor_usage)
        .unwrap_or_default();
    if windows.is_empty() {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    }
    let plan = stored_plan.map(|plan| title_case(&plan)).or_else(|| {
        http("POST", CURSOR_PLAN_URL, &headers, Some(&json!({})))
            .ok()
            .filter(|answer| answer.status == 200)
            .and_then(|answer| answer.body)
            .and_then(|body| {
                body.pointer("/planInfo/planName")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .filter(|plan| !plan.trim().is_empty())
    });
    Outcome::Reading(reading("cursor-agent", windows, plan, Vec::new(), now()))
}

// ── Antigravity ──────────────────────────────────────────────────────────────

fn agy_window_label(window: &str, name: &str) -> String {
    let window = window.to_lowercase();
    if window.contains("week") {
        "Weekly".into()
    } else if window.contains("month") {
        "Monthly".into()
    } else if window.contains("day") || window.contains("daily") {
        "Daily".into()
    } else if let Some(hours) = window.strip_suffix('h').and_then(|h| h.parse::<i64>().ok()) {
        window_label(hours * 60)
    } else if window.contains("five") || window.contains("5h") || window.contains("session") {
        "5-hour".into()
    } else {
        name.to_string()
    }
}

/// The windows in `agy -p /usage --output-format json`'s answer, or `None`
/// when it is not a finished usage command (signed out, a model turn).
pub(crate) fn parse_agy_usage(root: &Value) -> Option<Vec<Window>> {
    if root.get("status").and_then(Value::as_str) != Some("SUCCESS")
        || root.get("num_turns").and_then(Value::as_i64).unwrap_or(0) != 0
        || root.pointer("/command/name").and_then(Value::as_str) != Some("usage")
    {
        return None;
    }
    let mut windows = Vec::new();
    let groups = root
        .pointer("/command/data/groups")
        .and_then(Value::as_array)?;
    for (index, group) in groups.iter().enumerate() {
        let group_name = group
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        for bucket in group
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(left) = bucket
                .get("remaining_fraction")
                .and_then(Value::as_f64)
                .filter(|f| f.is_finite())
            else {
                continue;
            };
            let name = bucket
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Limit");
            let base = agy_window_label(
                bucket
                    .get("window")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                name,
            );
            let label = if index == 0 || group_name.is_empty() {
                base
            } else {
                format!("{base} · {group_name}")
            };
            windows.push(Window {
                label,
                used_percent: ((1.0 - left) * 100.0).clamp(0.0, 100.0),
                resets_at: iso_seconds(bucket.get("reset_time")),
            });
        }
    }
    Some(windows)
}

fn agy_fetch() -> Outcome {
    let scratch = std::env::temp_dir().join("dragent-agy-usage");
    let _ = std::fs::create_dir_all(&scratch);
    let mut command = crate::host_tools::command("agy");
    command
        .args([
            "-p",
            "/usage",
            "--output-format",
            "json",
            "--print-timeout",
            "20s",
        ])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .current_dir(&scratch);
    let Some((_, output)) = run_with_timeout(command, AGY_TIMEOUT) else {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    };
    let parsed = serde_json::from_slice::<Value>(&output)
        .ok()
        .map(|root| parse_agy_usage(&root));
    match parsed {
        Some(Some(windows)) if !windows.is_empty() => {
            Outcome::Reading(reading("agy", windows, None, Vec::new(), now()))
        }
        // Signed out, too old for `/usage`, or it answered something else:
        // say so and don't run it again soon.
        _ => Outcome::Stale {
            note: NOTE_ANTIGRAVITY,
            backoff: AGY_FAILURE_BACKOFF,
        },
    }
}

// ── Kimi Code ────────────────────────────────────────────────────────────────

fn kimi_credentials_file() -> Option<PathBuf> {
    let homes = [
        std::env::var_os("KIMI_CODE_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute()),
        dirs::home_dir().map(|home| home.join(".kimi-code")),
        dirs::home_dir().map(|home| home.join(".kimi")),
    ];
    homes
        .into_iter()
        .flatten()
        .map(|home| home.join("credentials/kimi-code.json"))
        .find(|file| file.is_file())
}

fn kimi_number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
        .filter(|n: &f64| n.is_finite())
}

fn kimi_minutes(window: Option<&Value>) -> Option<i64> {
    let window = window?;
    let duration = kimi_number(window.get("duration"))?;
    let unit = window
        .get("timeUnit")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_uppercase();
    let minutes = if unit.contains("MINUTE") {
        duration
    } else if unit.contains("HOUR") {
        duration * 60.0
    } else if unit.contains("DAY") {
        duration * 1440.0
    } else if unit.contains("SECOND") {
        (duration / 60.0).round()
    } else {
        duration
    };
    Some(minutes as i64)
}

fn kimi_detail(detail: Option<&Value>) -> Option<(f64, Option<i64>)> {
    let detail = detail?;
    let limit = kimi_number(detail.get("limit")).filter(|limit| *limit > 0.0)?;
    let used = kimi_number(detail.get("used"))
        .or_else(|| kimi_number(detail.get("remaining")).map(|remaining| limit - remaining))?;
    let resets =
        iso_seconds(detail.get("resetTime")).or_else(|| iso_seconds(detail.get("resetAt")));
    Some(((used / limit * 100.0).clamp(0.0, 100.0), resets))
}

/// The windows in Kimi Code's `/usages` answer: the rolling window nearest
/// five hours, the weekly total, and the monthly pool.
pub(crate) fn parse_kimi_usage(root: &Value) -> Vec<Window> {
    let mut windows = Vec::new();
    let mut session: Option<(i64, f64, Option<i64>)> = None;
    for limit in root
        .get("limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let minutes = kimi_minutes(limit.get("window")).unwrap_or(300);
        let Some((used, resets)) = kimi_detail(limit.get("detail")) else {
            continue;
        };
        if session.is_none_or(|(best, ..)| (minutes - 300).abs() < (best - 300).abs()) {
            session = Some((minutes, used, resets));
        }
    }
    if let Some((minutes, used, resets)) = session {
        windows.push(Window {
            label: window_label(minutes),
            used_percent: used,
            resets_at: resets,
        });
    }
    if let Some((used, resets)) = kimi_detail(root.get("usage")) {
        windows.push(Window {
            label: "Weekly".into(),
            used_percent: used,
            resets_at: resets,
        });
    }
    if let Some(month) = root.pointer("/usages/limit_month_total") {
        if let Some(ratio) = kimi_number(month.get("used_ratio")) {
            windows.push(Window {
                label: "Monthly".into(),
                used_percent: (ratio * 100.0).clamp(0.0, 100.0),
                resets_at: iso_seconds(month.get("reset_time")),
            });
        }
    }
    windows
}

fn kimi_fetch() -> Outcome {
    let Some(creds) = kimi_credentials_file().and_then(|file| read_json_file(&file)) else {
        return no_limits(NOTE_KIMI_SIGN_IN);
    };
    let token = creds
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let expires = creds
        .get("expires_at")
        .and_then(Value::as_f64)
        .map(|at| if at > 1e12 { at / 1000.0 } else { at } as i64);
    drop(creds);
    if token.is_empty() || expires.is_some_and(|at| at <= now() + EXPIRY_SKEW) {
        return no_limits(NOTE_KIMI_SIGN_IN);
    }
    let Ok(answer) = http(
        "GET",
        KIMI_USAGE_URL,
        &[("Authorization", &format!("Bearer {token}"))],
        None,
    ) else {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    };
    drop(token);
    if let Some(outcome) = refusal(&answer, "kimi") {
        return outcome;
    }
    if matches!(answer.status, 401 | 403) {
        return no_limits(NOTE_KIMI_SIGN_IN);
    }
    let windows = answer
        .body
        .as_ref()
        .map(parse_kimi_usage)
        .unwrap_or_default();
    if windows.is_empty() {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    }
    Outcome::Reading(reading("kimi", windows, None, Vec::new(), now()))
}

// ── Grok ─────────────────────────────────────────────────────────────────────

fn grok_auth_file() -> Option<PathBuf> {
    std::env::var_os("GROK_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".grok")))
        .map(|home| home.join("auth.json"))
}

/// The Grok sign-in to use.
#[derive(Debug, PartialEq)]
pub(crate) enum GrokSession {
    Token {
        key: String,
        user_id: Option<String>,
        expires_at: Option<i64>,
    },
    /// Only a Cursor-issued sign-in, which xAI's billing refuses.
    CursorOnly,
    None,
}

impl GrokSession {
    fn from_entry(entry: &Value) -> Option<Self> {
        let key = entry.get("key")?.as_str()?.trim();
        if key.is_empty() {
            return None;
        }
        Some(GrokSession::Token {
            key: key.to_string(),
            user_id: entry
                .get("user_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            expires_at: iso_seconds(entry.get("expires_at")),
        })
    }

    fn fresh(&self, now: i64) -> bool {
        matches!(self, GrokSession::Token { expires_at, .. } if expires_at.is_none_or(|at| at - now > 5 * 60))
    }
}

/// xAI's own sign-in first (a fresh one, else an expired one so the person
/// is told to refresh it), other issuers only when xAI's is absent.
pub(crate) fn grok_session(auth: &Value, now: i64) -> GrokSession {
    let Some(entries) = auth.as_object() else {
        return GrokSession::None;
    };
    let mut preferred_seen = false;
    let mut expired_preferred = None;
    let mut fallback = None;
    let mut cursor = false;
    for (name, entry) in entries {
        let preferred = name == GROK_PREFERRED_ISSUER
            || name.starts_with(&format!("{GROK_PREFERRED_ISSUER}::"));
        preferred_seen |= preferred;
        let Some(session) = GrokSession::from_entry(entry) else {
            continue;
        };
        if name == GROK_CURSOR_SESSION {
            cursor = true;
        } else if preferred {
            if session.fresh(now) {
                return session;
            }
            expired_preferred.get_or_insert(session);
        } else if fallback.is_none() {
            fallback = Some(session);
        }
    }
    expired_preferred
        .or(if preferred_seen { None } else { fallback })
        .unwrap_or(if cursor {
            GrokSession::CursorOnly
        } else {
            GrokSession::None
        })
}

fn grok_money(value: Option<&Value>) -> Option<f64> {
    let raw = value?.get("val")?;
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n: &f64| n.is_finite())
}

/// The windows and plan in Grok's billing answer.
pub(crate) fn parse_grok_billing(root: &Value) -> (Vec<Window>, Option<String>) {
    let config = root.get("config").filter(|c| c.is_object()).unwrap_or(root);
    let period_end = config
        .pointer("/currentPeriod/end")
        .or_else(|| config.get("billingPeriodEnd"));
    let resets = iso_seconds(period_end);
    let mut windows = Vec::new();
    if let Some(used) = percent(config.get("creditUsagePercent")) {
        windows.push(Window {
            label: "Weekly".into(),
            used_percent: used,
            resets_at: resets,
        });
    }
    if let (Some(limit), Some(used)) = (
        grok_money(config.get("monthlyLimit")),
        grok_money(config.get("used")),
    ) {
        if limit > 0.0 {
            windows.push(Window {
                label: "Monthly".into(),
                used_percent: (used / limit * 100.0).clamp(0.0, 100.0),
                resets_at: resets,
            });
        }
    }
    let plan = config
        .get("subscriptionTier")
        .and_then(Value::as_str)
        .map(|tier| tier.trim_start_matches("SUBSCRIPTION_TIER_"))
        .filter(|tier| !tier.is_empty() && !tier.eq_ignore_ascii_case("unspecified"))
        .map(|tier| title_case(&tier.to_lowercase()));
    (windows, plan)
}

fn grok_fetch() -> Outcome {
    let Some(auth) = grok_auth_file().and_then(|file| read_json_file(&file)) else {
        return no_limits(NOTE_GROK_SIGN_IN);
    };
    let session = grok_session(&auth, now());
    drop(auth);
    let fresh = session.fresh(now());
    let (key, user_id) = match session {
        GrokSession::None => return no_limits(NOTE_GROK_SIGN_IN),
        GrokSession::CursorOnly => return no_limits(NOTE_GROK_CANT_REPORT),
        GrokSession::Token { .. } if !fresh => return no_limits(NOTE_GROK_SIGN_IN),
        GrokSession::Token { key, user_id, .. } => (key, user_id),
    };
    let bearer = format!("Bearer {key}");
    drop(key);
    let mut headers = vec![
        ("Authorization", bearer.as_str()),
        ("X-XAI-Token-Auth", "xai-grok-cli"),
    ];
    if let Some(user) = user_id.as_deref() {
        headers.push(("x-userid", user));
    }
    let Ok(answer) = http("GET", GROK_BILLING_URL, &headers, None) else {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    };
    if let Some(outcome) = refusal(&answer, "grok") {
        return outcome;
    }
    if matches!(answer.status, 401 | 403) {
        return no_limits(NOTE_GROK_SIGN_IN);
    }
    let (windows, plan) = answer
        .body
        .as_ref()
        .map(parse_grok_billing)
        .unwrap_or_default();
    if windows.is_empty() {
        return Outcome::NoLimits {
            note: Some(NOTE_GROK_CANT_REPORT.into()),
            plan,
        };
    }
    Outcome::Reading(reading("grok", windows, plan, Vec::new(), now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(windows: &[Window]) -> Vec<&str> {
        windows.iter().map(|w| w.label.as_str()).collect()
    }

    #[test]
    fn opencode_go_keys_come_from_auth_then_the_environment() {
        let auth = json!({
            "opencode-go": { "type": "api", "key": "go-key" },
            "openai": { "type": "oauth", "access": "x", "refresh": "y" }
        });
        assert_eq!(
            opencode_go_key(Some(&auth), Some("env".into())),
            GoKey::Key("go-key".into())
        );
        let without = json!({ "openai": { "type": "oauth", "access": "x" } });
        assert_eq!(
            opencode_go_key(Some(&without), Some(" env ".into())),
            GoKey::Key("env".into())
        );
        assert_eq!(
            opencode_go_key(Some(&without), None),
            GoKey::SignedInWithoutGo
        );
        // An OAuth-shaped Go entry is not an API key.
        let odd = json!({ "opencode-go": { "type": "oauth", "key": "k" } });
        assert_eq!(opencode_go_key(Some(&odd), None), GoKey::SignedInWithoutGo);
        assert_eq!(opencode_go_key(Some(&json!({})), None), GoKey::None);
        assert_eq!(opencode_go_key(None, Some("  ".into())), GoKey::None);
    }

    #[test]
    fn reads_opencode_go_usage() {
        let body = json!({ "usage": {
            "rolling": { "status": "ok", "percent": 0, "resetsAt": "2026-12-11T09:22:50.965Z" },
            "weekly": { "status": "ok", "percent": 25, "resetsAt": "2026-12-14T00:00:00.000Z" },
            "monthly": { "status": "ok", "percent": 21.5, "resetsAt": "2027-01-06T06:43:38.000Z" }
        }});
        let windows = parse_opencode_go(&body);
        assert_eq!(labels(&windows), ["5-hour", "Weekly", "Monthly"]);
        assert_eq!(windows[1].used_percent, 25.0);
        assert_eq!(windows[1].resets_at, Some(1_797_206_400));
        assert_eq!(windows[2].used_percent, 21.5);
        assert!(parse_opencode_go(&json!({ "error": { "type": "EntitlementError" } })).is_empty());
    }

    #[test]
    fn reads_the_copilot_identity_from_its_commented_config() {
        let config = parse_jsonc(
            "// User settings belong in settings.json.\n// This file is managed automatically.\n{\n  \"lastLoggedInUser\": { \"login\": \"octo\", \"host\": \"https://github.com\" }\n}",
        )
        .unwrap();
        assert_eq!(
            copilot_identity(&config),
            Some(("octo".into(), "github.com".into()))
        );
        assert_eq!(copilot_identity(&json!({ "firstLaunchAt": "x" })), None);
        assert!(valid_host("github.com") && valid_host("ghe.example-co.com"));
        assert!(!valid_host("--hostname") && !valid_host("a b") && !valid_host(""));
    }

    fn copilot_answer(login: &str) -> Value {
        json!({
            "login": login,
            "access_type_sku": "free_limited_copilot",
            "copilot_plan": "individual",
            "quota_reset_date_utc": "2027-01-01T00:00:00.000Z",
            "quota_snapshots": {
                "chat": { "entitlement": 200, "remaining": 150, "percent_remaining": 75.0, "unlimited": false },
                "completions": { "entitlement": 2000, "remaining": 2000, "percent_remaining": 100.0, "unlimited": false },
                "premium_interactions": { "entitlement": 0, "remaining": 0, "percent_remaining": 0.0, "unlimited": false }
            }
        })
    }

    #[test]
    fn reads_copilot_quota_snapshots() {
        let (windows, plan) = parse_copilot(&copilot_answer("octo"));
        // No premium allowance on this plan: not shown as a full meter.
        assert_eq!(labels(&windows), ["Chat", "Completions"]);
        assert_eq!(windows[0].used_percent, 25.0);
        assert_eq!(windows[0].resets_at, Some(1_798_761_600));
        assert_eq!(plan.as_deref(), Some("Free"));
        let pro = json!({ "copilot_plan": "individual", "quota_snapshots": {
            "premium_interactions": { "entitlement": 300, "percent_remaining": 40.0, "unlimited": false },
            "chat": { "unlimited": true, "entitlement": 0 } } });
        let (windows, plan) = parse_copilot(&pro);
        assert_eq!(labels(&windows), ["Premium requests"]);
        assert_eq!(windows[0].used_percent, 60.0);
        assert_eq!(plan.as_deref(), Some("Pro"));
    }

    #[test]
    fn the_copilot_cache_only_serves_the_same_current_account() {
        let now = iso_seconds(Some(&json!("2026-12-10T00:00:00Z"))).unwrap();
        let cache = json!({ "copilotUserCache": {
            "v1:a": { "retrievedAt": "2026-12-09T00:00:00Z", "response": copilot_answer("octo") },
            "v1:b": { "retrievedAt": "2026-12-09T12:00:00Z", "response": copilot_answer("someone-else") },
            "v1:c": { "retrievedAt": "2026-11-01T00:00:00Z", "response": copilot_answer("octo") }
        }});
        let (answer, at) = copilot_cached(&cache, Some("OCTO"), now).unwrap();
        assert_eq!(answer["login"], "octo");
        assert_eq!(at, now - 86_400);
        assert!(copilot_cached(&cache, Some("nobody"), now).is_none());
        // Past its reset date, the cached quota no longer holds.
        let later = iso_seconds(Some(&json!("2027-01-02T00:00:00Z"))).unwrap();
        assert!(copilot_cached(&cache, Some("octo"), later).is_none());
        assert_eq!(
            copilot_cached(&cache, None, now).unwrap().0["login"],
            "someone-else"
        );
    }

    #[test]
    fn reads_jwt_expiry_without_verifying() {
        use base64::Engine as _;
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"sub":"u","exp":1800000000}"#);
        assert_eq!(jwt_expiry(&format!("h.{claims}.s")), Some(1_800_000_000));
        assert_eq!(jwt_expiry("not-a-jwt"), None);
    }

    #[test]
    fn cursor_sealed_token_unseals_with_the_safe_storage_password() {
        // Sealed with PBKDF2-HMAC-SHA1("cursor-safe-storage-test-password",
        // "saltysalt", 1003) + AES-128-CBC, space IV, PKCS#7 (openssl-made).
        let sealed = "cursor-safe-storage:v1:djEwNXYNpzRwY0UqSHFasXON7AAhsAx+4jjMWK6PC9URACsaawGt2GBKES3AYUetVjXEZPJ8qiJMJzK/KEdrO2eY3Q==";
        assert_eq!(
            decrypt_cursor_sealed(sealed, "cursor-safe-storage-test-password").as_deref(),
            Some("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.signaturepart")
        );
        assert_eq!(decrypt_cursor_sealed(sealed, "wrong password"), None);
        assert_eq!(decrypt_cursor_sealed("not-sealed", "whatever"), None);
    }

    #[test]
    fn reads_cursor_period_usage() {
        let body = json!({
            "billingCycleStart": "1795513314095",
            "billingCycleEnd": "1798105314095",
            "planUsage": { "totalSpend": 11, "autoPercentUsed": 11, "apiPercentUsed": 0, "totalPercentUsed": 5.5 },
            "displayMessage": "You've used 0% of your included usage"
        });
        let windows = parse_cursor_usage(&body);
        assert_eq!(
            labels(&windows),
            ["Monthly", "Monthly · Auto", "Monthly · Other models"]
        );
        assert_eq!(windows[0].used_percent, 5.5);
        assert_eq!(windows[0].resets_at, Some(1_798_105_314));
        assert!(parse_cursor_usage(&json!({})).is_empty());
    }

    #[test]
    fn reads_antigravity_usage_command_output() {
        let output = json!({
            "status": "SUCCESS", "num_turns": 0,
            "command": { "name": "usage", "data": { "groups": [
                { "name": "Gemini Models", "buckets": [
                    { "id": "gemini-5h", "name": "5 Hour Limit Remaining", "window": "5h", "remaining_fraction": 0.75, "reset_time": "2026-12-11T09:00:00Z" },
                    { "id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 1, "reset_time": "2026-12-18T04:23:08Z" }
                ]},
                { "name": "Partner Models", "buckets": [
                    { "id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.4 }
                ]}
            ]}}
        });
        let windows = parse_agy_usage(&output).unwrap();
        assert_eq!(
            labels(&windows),
            ["5-hour", "Weekly", "Weekly · Partner Models"]
        );
        assert_eq!(windows[0].used_percent, 25.0);
        assert_eq!(windows[1].used_percent, 0.0);
        assert!((windows[2].used_percent - 60.0).abs() < 1e-9);
        // A model turn or a failed sign-in is not a usage reading.
        let turn = json!({ "status": "SUCCESS", "num_turns": 1, "command": { "name": "usage" } });
        assert_eq!(parse_agy_usage(&turn), None);
        assert_eq!(parse_agy_usage(&json!({ "status": "ERROR" })), None);
    }

    #[test]
    fn reads_kimi_usages() {
        let body = json!({
            "usage": { "limit": "100", "used": "40", "resetTime": "2026-12-14T00:00:00Z" },
            "limits": [
                { "window": { "duration": 1, "timeUnit": "TIME_UNIT_DAY" }, "detail": { "limit": 50, "remaining": 50 } },
                { "window": { "duration": 300, "timeUnit": "TIME_UNIT_MINUTE" }, "detail": { "limit": 20, "remaining": 15 } }
            ],
            "usages": { "limit_month_total": { "used_ratio": "0.125", "reset_time": "2027-01-01T00:00:00Z" } }
        });
        let windows = parse_kimi_usage(&body);
        assert_eq!(labels(&windows), ["5-hour", "Weekly", "Monthly"]);
        assert_eq!(windows[0].used_percent, 25.0);
        assert_eq!(windows[1].used_percent, 40.0);
        assert_eq!(windows[2].used_percent, 12.5);
        assert!(parse_kimi_usage(&json!({ "usage": { "limit": 0, "used": 1 } })).is_empty());
    }

    #[test]
    fn picks_xais_own_grok_sign_in() {
        let now = iso_seconds(Some(&json!("2026-12-10T00:00:00Z"))).unwrap();
        let auth = json!({
            "cursor::session": { "key": "c" },
            "https://sso.example.test::client": { "key": "alt", "expires_at": "2026-12-20T00:00:00Z" },
            "https://auth.x.ai::client": { "key": "xai", "user_id": "u1", "expires_at": "2026-12-20T00:00:00Z" }
        });
        assert_eq!(
            grok_session(&auth, now),
            GrokSession::Token {
                key: "xai".into(),
                user_id: Some("u1".into()),
                expires_at: iso_seconds(Some(&json!("2026-12-20T00:00:00Z")))
            }
        );
        // An expired xAI sign-in is kept (to say "refresh it"), not swapped for another issuer.
        let expired = json!({
            "https://auth.x.ai::client": { "key": "xai", "expires_at": "2026-12-09T00:00:00Z" },
            "https://sso.example.test::client": { "key": "alt" }
        });
        let picked = grok_session(&expired, now);
        assert!(
            matches!(&picked, GrokSession::Token { key, .. } if key == "xai") && !picked.fresh(now)
        );
        assert_eq!(
            grok_session(&json!({ "cursor::session": { "key": "c" } }), now),
            GrokSession::CursorOnly
        );
        assert_eq!(
            grok_session(&json!({ "https://auth.x.ai": { "key": "" } }), now),
            GrokSession::None
        );
    }

    #[test]
    fn reads_grok_billing() {
        let body = json!({ "config": {
            "creditUsagePercent": 30,
            "currentPeriod": { "type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2026-12-14T00:00:00Z" },
            "monthlyLimit": { "val": "5000" }, "used": { "val": 1250 },
            "subscriptionTier": "SUBSCRIPTION_TIER_SUPER_GROK"
        }});
        let (windows, plan) = parse_grok_billing(&body);
        assert_eq!(labels(&windows), ["Weekly", "Monthly"]);
        assert_eq!(windows[0].used_percent, 30.0);
        assert_eq!(windows[1].used_percent, 25.0);
        assert_eq!(windows[0].resets_at, Some(1_797_206_400));
        assert_eq!(plan.as_deref(), Some("Super Grok"));
        assert!(parse_grok_billing(&json!({})).0.is_empty());
    }
}
