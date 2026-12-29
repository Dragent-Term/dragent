//! Live plan limits for every Claude Code and Codex account Dragent knows,
//! read straight from each provider instead of waiting for a reply.
//!
//! - Claude: the account's own OAuth sign-in is sent only to Anthropic's
//!   usage endpoint. Every place Claude Code keeps one is tried: its
//!   `.credentials.json` files, then its own Keychain item
//!   (`Claude Code-credentials[-<hash>]`) through `/usr/bin/security`, the
//!   program Claude Code keeps that item with, so it is already trusted
//!   there. The item is read once per process and again only when its token
//!   is refused or expired. When none can be used, Claude Code itself is
//!   asked ([`crate::claude_session_usage`]); Dragent never redeems or
//!   rotates a refresh token.
//! - Codex: `codex app-server` runs with the account's `CODEX_HOME` and is
//!   asked for the account and its rate limits; the CLI handles its own
//!   tokens.
//!
//! Credentials are read into memory for one request and dropped: never
//! logged, saved or written anywhere. Readings (percentages and reset times)
//! are kept in memory and under Dragent's home. A check that fails for any
//! reason that may pass never takes the last good reading away.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::agent_usage::{now, window_label, Usage, UsageLine, Window};

/// A reading this fresh is served from memory.
const FRESH: i64 = 5 * 60;
/// After a failed try, try again this soon.
const RETRY_AFTER_FAILURE: i64 = 60;
/// How long one provider request (HTTP or app-server) may take.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// A token this close to expiry is treated as expired.
const EXPIRY_MARGIN_MS: i64 = 30 * 1000;
/// Back-off after a 429 without Retry-After.
const RATE_LIMIT_BACKOFF: i64 = 5 * 60;
/// The longest a provider can make Dragent wait before the next check.
const MAX_BACKOFF: i64 = 15 * 60;
/// Back-off while a sign-in is refused or can't be read.
const SIGN_IN_BACKOFF: i64 = 5 * 60;
/// A check still running after this long is given up on, so another can start.
const STUCK: i64 = 3 * 60;
/// Back-off after an edge-blocked 403 without Retry-After.
const EDGE_BLOCK_BACKOFF: i64 = 60;

const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const CLAUDE_KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

pub const NOTE_CANT_REPORT: &str = "This login can't report usage";
pub const NOTE_API_KEY: &str = "API-key logins have no usage limits";
pub const NOTE_CLAUDE_SIGN_IN: &str = "Sign in to Claude Code";
pub const NOTE_CLAUDE_RENEW: &str = "Claude Code couldn't report usage. Open it to renew its login";
pub const NOTE_CODEX_MISSING: &str = "Install Codex to see its limits";
pub const NOTE_CODEX_SIGN_IN: &str = "Sign in to Codex";
pub(crate) const NOTE_RATE_LIMITED: &str =
    "Usage checks are rate-limited; showing the last reading";
pub(crate) const NOTE_EDGE_BLOCKED: &str =
    "Usage check was briefly blocked; showing the last reading";
pub(crate) const NOTE_UNREACHABLE: &str = "Couldn't check usage just now";

/// What Dragent knows live about one account.
#[derive(Clone, Debug, Default)]
pub(crate) struct Live {
    pub last_good: Option<Usage>,
    /// Shown next to (or instead of) the reading.
    pub note: Option<String>,
    pub note_at: i64,
    /// Plan read from the credentials, even when no reading could be had.
    pub plan: Option<String>,
    pub(crate) tried_at: i64,
    pub(crate) failed: bool,
    pub(crate) not_before: i64,
    /// When the check now running began.
    pub(crate) checking_since: Option<i64>,
    /// The last check found no sign-in where there had been limits.
    pub(crate) doubted: bool,
}

impl Live {
    fn due(&self, now: i64) -> bool {
        let checking = self.checking_since.is_some_and(|at| now - at < STUCK);
        if checking || now < self.not_before {
            return false;
        }
        if self.tried_at == 0 {
            return true;
        }
        let wait = if self.failed {
            RETRY_AFTER_FAILURE
        } else {
            FRESH
        };
        now - self.tried_at >= wait
    }

    fn apply(&mut self, outcome: Outcome, now: i64) {
        self.tried_at = now;
        self.checking_since = None;
        match outcome {
            Outcome::Reading(usage) => {
                self.plan = usage.plan.clone();
                self.last_good = Some(usage);
                self.doubted = false;
                self.note = None;
                self.failed = false;
                self.not_before = 0;
            }
            Outcome::NoLimits { note, plan } => {
                // Signed out or a login that can't report: an old reading
                // no longer describes this account.
                self.last_good = None;
                self.plan = plan;
                self.note = note;
                self.note_at = now;
                self.failed = false;
                self.not_before = 0;
            }
            Outcome::Stale { note, backoff } => {
                self.note = Some(note.into());
                self.note_at = now;
                self.failed = true;
                self.not_before = now + backoff.clamp(0, MAX_BACKOFF);
            }
        }
    }
}

/// How one fetch ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    Reading(Usage),
    /// No limits can be read for this login; `note` says why (None when the
    /// account simply isn't used, e.g. a system login never signed in).
    NoLimits {
        note: Option<String>,
        plan: Option<String>,
    },
    /// Keep the last good reading, mark it stale, wait `backoff` seconds.
    Stale {
        note: &'static str,
        backoff: i64,
    },
}

type Key = (String, String);

fn state() -> &'static Mutex<HashMap<Key, Live>> {
    static STATE: OnceLock<Mutex<HashMap<Key, Live>>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

/// The live state for one account, when any.
pub(crate) fn live(provider: &str, account: &str) -> Option<Live> {
    state()
        .lock()
        .ok()?
        .get(&(provider.to_string(), account.to_string()))
        .cloned()
}

/// One account whose limits should be asked for now.
pub struct Due {
    provider: String,
    account: String,
}

/// The accounts whose reading is older than five minutes (one minute after
/// a failure), each claimed so no one else checks it meanwhile. Reads files;
/// call it off the UI thread, then run each [`Due::check`] on its own so a
/// slow provider never holds up the others.
pub fn claim_due() -> Vec<Due> {
    let now = now();
    let accounts = crate::agent_usage::account_list();
    let Ok(mut state) = state().lock() else {
        return Vec::new();
    };
    accounts
        .into_iter()
        .filter_map(|(provider, account, _)| {
            let entry = state
                .entry((provider.clone(), account.clone()))
                .or_default();
            entry.due(now).then(|| {
                entry.checking_since = Some(now);
                Due { provider, account }
            })
        })
        .collect()
}

/// A sign-in can look gone for a moment while its agent rewrites it, so an
/// account with limits loses them only when two checks in a row say so.
fn confirmed(provider: &str, account: &str, known: bool, outcome: Outcome) -> Outcome {
    if !known || !matches!(outcome, Outcome::NoLimits { .. }) {
        return outcome;
    }
    let Ok(mut state) = state().lock() else {
        return outcome;
    };
    let live = state
        .entry((provider.to_string(), account.to_string()))
        .or_default();
    if std::mem::replace(&mut live.doubted, true) {
        live.doubted = false;
        return outcome;
    }
    Outcome::Stale {
        note: NOTE_UNREACHABLE,
        backoff: 0,
    }
}

impl Due {
    /// Ask the provider and keep the answer. Blocking: network and child
    /// processes.
    pub fn check(self) {
        let Due { provider, account } = self;
        let outcome = match provider.as_str() {
            "claude" => claude_fetch(&account),
            "codex" => codex_fetch(&account),
            other => crate::agent_usage_providers::fetch(other, &account),
        };
        let known = crate::agent_usage::has_saved(&provider, &account);
        let outcome = confirmed(&provider, &account, known, outcome);
        match &outcome {
            Outcome::Reading(usage) => {
                if let Err(error) = crate::agent_usage::save(usage) {
                    log::warn!("[usage] couldn't save {provider}'s limits: {error}");
                }
            }
            Outcome::NoLimits { .. } => crate::agent_usage::forget(&provider, &account),
            Outcome::Stale { .. } => {}
        }
        let Ok(mut state) = state().lock() else {
            return;
        };
        let live = state
            .entry((provider.clone(), account.clone()))
            .or_default();
        let (first, before) = (live.tried_at == 0, live.note.clone());
        live.apply(outcome, now());
        if first || live.note != before {
            let result = match (&live.note, &live.last_good) {
                (Some(note), _) => note.as_str(),
                (None, Some(_)) => "limits read",
                (None, None) => "not in use",
            };
            log::info!("[usage] {provider} / {account}: {result}");
        }
    }
}

// ── Shared ───────────────────────────────────────────────────────────────────

/// Seconds to wait before the next try after an HTTP refusal: the server's
/// Retry-After (seconds or an HTTP date), else a default per status.
pub(crate) fn backoff_secs(status: u16, retry_after: Option<&str>, now: i64) -> i64 {
    if let Some(value) = retry_after.map(str::trim).filter(|v| !v.is_empty()) {
        if let Ok(seconds) = value.parse::<i64>() {
            if seconds > 0 {
                return seconds;
            }
        } else if let Ok(date) = chrono::DateTime::parse_from_rfc2822(value) {
            let wait = date.timestamp() - now;
            if wait > 0 {
                return wait;
            }
        }
    }
    if status == 429 {
        RATE_LIMIT_BACKOFF
    } else {
        EDGE_BLOCK_BACKOFF
    }
}

/// Run `command`, ending it after `timeout`. Whether it succeeded and its
/// output, when it finished.
pub(crate) fn run_with_timeout(command: Command, timeout: Duration) -> Option<(bool, Vec<u8>)> {
    run_for_code(command, timeout).map(|(code, output)| (code == Some(0), output))
}

/// [`run_with_timeout`] with the exit code itself.
pub(crate) fn run_for_code(
    mut command: Command,
    timeout: Duration,
) -> Option<(Option<i32>, Vec<u8>)> {
    command.stderr(Stdio::null());
    run_keeping_errors(command, timeout)
}

/// [`run_for_code`], with its errors going where `command` says.
pub(crate) fn run_keeping_errors(
    mut command: Command,
    timeout: Duration,
) -> Option<(Option<i32>, Vec<u8>)> {
    /// How long output may still arrive once the command itself is gone.
    const DRAIN: Duration = Duration::from_secs(2);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Chunks, not one read to the end: a helper the command left running can
    // hold its output open for good, and must not hang the caller.
    let (sender, chunks) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buffer = [0; 16 * 1024];
        while let Ok(read @ 1..) = std::io::Read::read(&mut stdout, &mut buffer) {
            if sender.send(buffer[..read].to_vec()).is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(25))
            }
            _ => {
                end(&mut child);
                return None;
            }
        }
    };
    let mut output = Vec::new();
    let until = Instant::now() + DRAIN;
    while let Ok(chunk) = chunks.recv_timeout(until.saturating_duration_since(Instant::now())) {
        output.extend(chunk);
    }
    Some((status.code(), output))
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// "pro" → "Pro", "max_20x" → "Max 20x".
pub(crate) fn title_case(word: &str) -> String {
    word.split(['_', '-', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A Keychain value: raw JSON, or the same JSON hex-encoded.
pub(crate) fn decode_secret_json(value: &str) -> Option<Value> {
    let trimmed = value.trim();
    if let Ok(json) = serde_json::from_str(trimmed) {
        return Some(json);
    }
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    serde_json::from_slice(&bytes?).ok()
}

/// The environment one account's CLI runs with.
#[derive(Clone, Debug, Default)]
struct AccountEnv {
    set: Vec<(String, String)>,
    unset: Vec<String>,
}

impl AccountEnv {
    fn apply(&self, command: &mut Command) {
        for (key, value) in &self.set {
            command.env(key, value);
        }
        for key in &self.unset {
            command.env_remove(key);
        }
    }
}

/// A profile's launch environment (validated like a session launch).
fn profile_env(provider: &str, account: &str) -> Option<AccountEnv> {
    use crate::agent_accounts::{Binding, Selection};
    let id = account.parse().ok()?;
    let binding = Binding {
        selection: Selection::Profile(id),
        provider: provider.into(),
        machine_id: None,
        label: String::new(),
    };
    let env = crate::agent_accounts::launch_env(&binding).ok()?;
    Some(AccountEnv {
        set: env.set,
        unset: env.unset,
    })
}

// ── Claude ───────────────────────────────────────────────────────────────────

/// The Keychain item Claude Code keeps a config folder's sign-in under: the
/// plain name for the default folder, else suffixed with the first 8 hex of
/// the folder path's SHA-256.
pub(crate) fn claude_keychain_service(config_dir: Option<&str>) -> String {
    match config_dir {
        None => CLAUDE_KEYCHAIN_SERVICE.to_string(),
        Some(dir) => {
            let digest = Sha256::digest(dir.as_bytes());
            let hex: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
            format!("{CLAUDE_KEYCHAIN_SERVICE}-{hex}")
        }
    }
}

/// One Claude sign-in, in memory only for one fetch.
struct ClaudeCreds {
    access_token: String,
    expires_at_ms: Option<i64>,
    scopes: Vec<String>,
    plan: Option<String>,
}

impl std::fmt::Debug for ClaudeCreds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeCreds")
            .field("plan", &self.plan)
            .finish_non_exhaustive()
    }
}

impl ClaudeCreds {
    fn can_report(&self) -> bool {
        self.scopes.is_empty() || self.scopes.iter().any(|scope| scope == "user:profile")
    }

    fn near_expiry(&self, now_ms: i64) -> bool {
        self.expires_at_ms
            .is_some_and(|at| at <= now_ms + EXPIRY_MARGIN_MS)
    }
}

pub(crate) fn claude_plan(subscription: Option<&str>, tier: Option<&str>) -> Option<String> {
    let mut name = title_case(subscription?.trim());
    if name.is_empty() {
        return None;
    }
    // "default_claude_max_20x" → "20x".
    if let Some(multiple) = tier.and_then(|tier| {
        tier.split(['_', '-']).find(|part| {
            part.len() > 1
                && part.ends_with(['x', 'X'])
                && part[..part.len() - 1].bytes().all(|b| b.is_ascii_digit())
        })
    }) {
        name.push(' ');
        name.push_str(&multiple.to_lowercase());
    }
    Some(name)
}

fn claude_creds(document: &Value) -> Option<ClaudeCreds> {
    let oauth = document.get("claudeAiOauth")?;
    let access_token = oauth.get("accessToken")?.as_str()?.to_string();
    if access_token.is_empty() {
        return None;
    }
    let scopes = match oauth.get("scopes") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => oauth
            .get("scope")
            .and_then(Value::as_str)
            .map(|text| text.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default(),
    };
    Some(ClaudeCreds {
        access_token,
        expires_at_ms: oauth
            .get("expiresAt")
            .and_then(Value::as_f64)
            .map(|ms| ms as i64),
        scopes,
        plan: claude_plan(
            oauth.get("subscriptionType").and_then(Value::as_str),
            oauth.get("rateLimitTier").and_then(Value::as_str),
        ),
    })
}

/// Where one Claude account keeps its sign-in.
struct ClaudeAccount {
    config_dir: PathBuf,
    /// The folder that names its Keychain item (`CLAUDE_SECURESTORAGE_CONFIG_DIR`,
    /// else `CLAUDE_CONFIG_DIR`), when not the default.
    secure_dir: Option<String>,
    env: AccountEnv,
}

fn env_value(env: &AccountEnv, key: &str) -> Option<String> {
    env.set
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .filter(|v| !v.trim().is_empty())
}

fn claude_account(account: &str) -> Option<ClaudeAccount> {
    if account == "system" {
        let var = |key: &str| std::env::var(key).ok().filter(|dir| !dir.trim().is_empty());
        let custom = var("CLAUDE_CONFIG_DIR");
        let config_dir = match &custom {
            Some(dir) => PathBuf::from(dir),
            None => dirs::home_dir()?.join(".claude"),
        };
        let secure_dir = var("CLAUDE_SECURESTORAGE_CONFIG_DIR").or(custom);
        return Some(ClaudeAccount {
            config_dir,
            secure_dir,
            env: AccountEnv::default(),
        });
    }
    let env = profile_env("claude", account)?;
    let dir = env_value(&env, "CLAUDE_CONFIG_DIR")?;
    let secure_dir =
        env_value(&env, "CLAUDE_SECURESTORAGE_CONFIG_DIR").or_else(|| Some(dir.clone()));
    Some(ClaudeAccount {
        config_dir: PathBuf::from(&dir),
        secure_dir,
        env,
    })
}

impl ClaudeAccount {
    fn keychain_service(&self) -> String {
        claude_keychain_service(self.secure_dir.as_deref())
    }
}

fn read_creds_file(path: &Path) -> Option<ClaudeCreds> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|document| claude_creds(&document))
}

/// The sign-ins in the files Claude Code keeps (the secure-storage folder,
/// then the config folder). Never the Keychain.
fn claude_file_creds(account: &ClaudeAccount) -> Vec<ClaudeCreds> {
    let mut files = Vec::new();
    if let Some(dir) = &account.secure_dir {
        files.push(PathBuf::from(dir).join(".credentials.json"));
    }
    files.push(account.config_dir.join(".credentials.json"));
    files.dedup();
    files
        .iter()
        .filter_map(|file| read_creds_file(file))
        .collect()
}

// ── Claude's Keychain items, read once ──────────────────────────────────────

/// Claude Code's Keychain items read this process, by service. Memory only,
/// never written or logged. Only a found item is kept: one that is missing
/// or couldn't be read is looked for again at the next check.
fn items() -> &'static Mutex<HashMap<String, String>> {
    static ITEMS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    ITEMS.get_or_init(Default::default)
}

fn forget_item(service: &str) {
    if let Ok(mut items) = items().lock() {
        items.remove(service);
    }
}

type Creds = Result<Option<ClaudeCreds>, crate::secrets::SecretError>;

/// Claude Code's own Keychain item for this account, through
/// `/usr/bin/security` (the program Claude Code itself keeps it with), read
/// at most once until [`forget_item`]. macOS only.
fn claude_item_creds(account: &ClaudeAccount) -> Creds {
    if !cfg!(target_os = "macos") {
        return Ok(None);
    }
    let parse = |secret: &str| decode_secret_json(secret).and_then(|doc| claude_creds(&doc));
    let service = account.keychain_service();
    let cached = items()
        .lock()
        .ok()
        .and_then(|items| items.get(&service).cloned());
    if let Some(secret) = cached {
        return Ok(parse(&secret));
    }
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok();
    let mut secret = None;
    if let Some(user) = user.as_deref() {
        secret = crate::secrets::read_cli_owned_item(&service, Some(user))?;
    }
    if secret.is_none() {
        secret = crate::secrets::read_cli_owned_item(&service, None)?;
    }
    let Some(secret) = secret else {
        return Ok(None);
    };
    let creds = parse(&secret);
    if let (Some(_), Ok(mut items)) = (&creds, items().lock()) {
        items.insert(service, secret);
    }
    Ok(creds)
}

/// The item again when Claude Code has renewed its login since it was read.
fn renewed_item_creds(account: &ClaudeAccount, old: &ClaudeCreds) -> Option<ClaudeCreds> {
    forget_item(&account.keychain_service());
    let fresh = claude_item_creds(account).ok().flatten();
    fresh.filter(|fresh| fresh.access_token != old.access_token)
}

fn claude_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let mut command = crate::host_tools::command("claude");
        command.arg("--version");
        run_with_timeout(command, Duration::from_secs(5))
            .and_then(|(ok, output)| ok.then_some(output))
            .and_then(|output| String::from_utf8(output).ok())
            .and_then(|text| text.split_whitespace().next().map(str::to_string))
            .filter(|version| version.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| "2.1.0".into())
    })
}

/// One HTTP answer, the headers back-off needs.
struct Answer {
    status: u16,
    body: Option<Value>,
    retry_after: Option<String>,
    edge_blocked: bool,
}

fn claude_request(token: &str) -> Result<Answer, ()> {
    let agent = ureq::AgentBuilder::new()
        .timeout(REQUEST_TIMEOUT)
        .redirects(0)
        .build();
    let response = agent
        .get(CLAUDE_USAGE_URL)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("anthropic-beta", "oauth-2025-04-20")
        .set("User-Agent", &format!("claude-code/{}", claude_version()))
        .call();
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
    let cloudflare = response
        .header("server")
        .is_some_and(|server| server.to_lowercase().contains("cloudflare"));
    let mitigated = response.header("cf-mitigated").is_some();
    let body = response
        .into_string()
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let edge_blocked = status == 403 && (mitigated || html || (body.is_none() && cloudflare));
    Ok(Answer {
        status,
        body,
        retry_after,
        edge_blocked,
    })
}

/// What one sign-in gave.
enum Tried {
    Answered(Outcome),
    /// Its token is expired or was refused.
    Unusable,
}

fn claude_fetch(account: &str) -> Outcome {
    let Some(place) = claude_account(account) else {
        return Outcome::NoLimits {
            note: None,
            plan: None,
        };
    };
    let mut cant_report = None;
    let mut unusable = false;
    for creds in claude_file_creds(&place) {
        if !creds.can_report() {
            cant_report = Some(creds.plan);
            continue;
        }
        match claude_try(account, &creds) {
            Tried::Answered(outcome) => return outcome,
            Tried::Unusable => unusable = true,
        }
    }
    match claude_item_creds(&place) {
        Ok(Some(creds)) if !creds.can_report() => cant_report = Some(creds.plan),
        Ok(Some(creds)) => {
            let tried = match claude_try(account, &creds) {
                Tried::Unusable => renewed_item_creds(&place, &creds)
                    .map_or(Tried::Unusable, |fresh| claude_try(account, &fresh)),
                answered => answered,
            };
            match tried {
                Tried::Answered(outcome) => return outcome,
                Tried::Unusable => unusable = true,
            }
        }
        Ok(None) => {}
        Err(error) => {
            log::warn!("[usage] couldn't read Claude Code's sign-in: {error}");
            unusable = true;
        }
    }
    if unusable {
        // Claude Code can still use its login, and renews it as it does.
        let reading = crate::claude_session_usage::read(|command| place.env.apply(command))
            .and_then(|session| {
                let plan = claude_plan(session.subscription.as_deref(), None);
                claude_reading(account, &session.limits, plan)
            });
        return reading.map_or(
            Outcome::Stale {
                note: NOTE_CLAUDE_RENEW,
                backoff: SIGN_IN_BACKOFF,
            },
            Outcome::Reading,
        );
    }
    if let Some(plan) = cant_report {
        return Outcome::NoLimits {
            note: Some(NOTE_CANT_REPORT.into()),
            plan,
        };
    }
    let note = if place.config_dir.join("api-key").is_file() {
        Some(NOTE_API_KEY.to_string())
    } else if account == "system" {
        // A system login that was never used: nothing to say.
        None
    } else {
        Some(NOTE_CLAUDE_SIGN_IN.to_string())
    };
    Outcome::NoLimits { note, plan: None }
}

fn claude_reading(account: &str, answer: &Value, plan: Option<String>) -> Option<Usage> {
    let (windows, lines) = parse_claude_usage(answer);
    (!windows.is_empty()).then(|| Usage {
        provider: "claude".into(),
        account: account.to_string(),
        windows,
        plan,
        updated_at: now(),
        note: None,
        lines,
    })
}

/// Ask Anthropic with one sign-in.
fn claude_try(account: &str, creds: &ClaudeCreds) -> Tried {
    let now = now();
    if creds.near_expiry(now * 1000) {
        return Tried::Unusable;
    }
    let unreachable = Outcome::Stale {
        note: NOTE_UNREACHABLE,
        backoff: 0,
    };
    let Ok(answer) = claude_request(&creds.access_token) else {
        return Tried::Answered(unreachable);
    };
    if answer.edge_blocked {
        return Tried::Answered(Outcome::Stale {
            note: NOTE_EDGE_BLOCKED,
            backoff: backoff_secs(403, answer.retry_after.as_deref(), now),
        });
    }
    Tried::Answered(match answer.status {
        401 | 403 => return Tried::Unusable,
        429 => Outcome::Stale {
            note: NOTE_RATE_LIMITED,
            backoff: backoff_secs(429, answer.retry_after.as_deref(), now),
        },
        200..=299 => answer
            .body
            .and_then(|body| claude_reading(account, &body, creds.plan.clone()))
            .map_or(unreachable, Outcome::Reading),
        status => {
            log::warn!("claude usage check failed with HTTP {status}");
            unreachable
        }
    })
}

pub(crate) fn percent(value: Option<&Value>) -> Option<f64> {
    let number = value.and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))?;
    number.is_finite().then(|| number.clamp(0.0, 100.0))
}

pub(crate) fn iso_seconds(value: Option<&Value>) -> Option<i64> {
    let text = value?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|at| at.timestamp())
}

fn usd(cents: f64) -> String {
    format!("${:.2}", cents / 100.0)
}

/// Windows and extra lines in Anthropic's OAuth usage answer.
pub(crate) fn parse_claude_usage(root: &Value) -> (Vec<Window>, Vec<UsageLine>) {
    let mut windows = Vec::new();
    let mut push = |label: String, used: Option<f64>, resets: Option<i64>| {
        if let Some(used) = used {
            windows.push(Window {
                label,
                used_percent: used,
                resets_at: resets,
            });
        }
    };
    for (key, label) in [("five_hour", "5-hour"), ("seven_day", "Weekly")] {
        if let Some(window) = root.get(key).filter(|w| w.is_object()) {
            push(
                label.into(),
                percent(window.get("utilization")),
                iso_seconds(window.get("resets_at")),
            );
        }
    }
    let mut models = Vec::new();
    for entry in root
        .get("limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if entry.get("kind").and_then(Value::as_str) != Some("weekly_scoped") {
            continue;
        }
        let Some(model) = entry
            .pointer("/scope/model/display_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        if models.iter().any(|seen: &String| seen == model) {
            continue;
        }
        models.push(model.to_string());
        push(
            format!("Weekly · {model}"),
            percent(entry.get("percent")),
            iso_seconds(entry.get("resets_at")),
        );
    }
    for (model, key) in [
        ("Fable", "seven_day_fable"),
        ("Sonnet", "seven_day_sonnet"),
        ("Opus", "seven_day_opus"),
    ] {
        if models.iter().any(|seen| seen == model) {
            continue;
        }
        if let Some(window) = root.get(key).filter(|w| w.is_object()) {
            push(
                format!("Weekly · {model}"),
                percent(window.get("utilization")),
                iso_seconds(window.get("resets_at")),
            );
        }
    }
    let mut lines = Vec::new();
    if let Some(extra) = root.get("extra_usage").filter(|e| e.is_object()) {
        if extra.get("is_enabled").and_then(Value::as_bool) != Some(false) {
            if let Some(used) = extra.get("used_credits").and_then(Value::as_f64) {
                let value = match extra.get("monthly_limit").and_then(Value::as_f64) {
                    Some(limit) if limit > 0.0 => format!("{} of {}", usd(used), usd(limit)),
                    _ => format!("{} spent", usd(used)),
                };
                lines.push(UsageLine {
                    label: "Extra usage".into(),
                    value,
                });
            }
        }
    }
    (windows, lines)
}

// ── Codex ────────────────────────────────────────────────────────────────────

/// How a Codex home is signed in.
#[derive(Debug, PartialEq)]
pub(crate) enum CodexLogin {
    ChatGpt { account_id: Option<String> },
    ApiKey,
    None,
}

pub(crate) fn codex_login(auth: Option<&Value>) -> CodexLogin {
    let Some(auth) = auth else {
        return CodexLogin::None;
    };
    let tokens = auth.get("tokens");
    if tokens
        .and_then(|t| t.get("access_token"))
        .and_then(Value::as_str)
        .is_some_and(|t| !t.is_empty())
    {
        return CodexLogin::ChatGpt {
            account_id: tokens
                .and_then(|t| t.get("account_id"))
                .and_then(Value::as_str)
                .map(str::to_string),
        };
    }
    if auth
        .get("OPENAI_API_KEY")
        .and_then(Value::as_str)
        .is_some_and(|k| !k.is_empty())
    {
        return CodexLogin::ApiKey;
    }
    CodexLogin::None
}

/// The windows, plan and lines in an `account/rateLimits/read` answer.
pub(crate) fn parse_codex_limits(root: &Value) -> (Vec<Window>, Option<String>, Vec<UsageLine>) {
    let limits = root
        .pointer("/rateLimitsByLimitId/codex")
        .filter(|v| v.is_object())
        .or_else(|| root.get("rateLimits").filter(|v| v.is_object()));
    let Some(limits) = limits else {
        return (Vec::new(), None, Vec::new());
    };
    let windows = [("primary", 300), ("secondary", 10_080)]
        .iter()
        .filter_map(|(key, default_minutes)| {
            let window = limits.get(*key).filter(|w| w.is_object())?;
            let used = percent(window.get("usedPercent"))?;
            let minutes = window
                .get("windowDurationMins")
                .and_then(Value::as_i64)
                .unwrap_or(*default_minutes);
            Some(Window {
                label: window_label(minutes),
                used_percent: used,
                resets_at: window
                    .get("resetsAt")
                    .and_then(Value::as_i64)
                    .filter(|at| *at > 0),
            })
        })
        .collect();
    let plan = limits
        .get("planType")
        .and_then(Value::as_str)
        .filter(|plan| !plan.is_empty() && *plan != "unknown")
        .map(title_case);
    let mut lines = Vec::new();
    if let Some(credits) = limits.get("credits").filter(|c| c.is_object()) {
        let balance = credits
            .get("balance")
            .and_then(|b| b.as_f64().or_else(|| b.as_str()?.parse().ok()));
        let unlimited = credits.get("unlimited").and_then(Value::as_bool) == Some(true);
        let has = credits.get("hasCredits").and_then(Value::as_bool) != Some(false);
        if let Some(balance) = balance.filter(|b| !unlimited && (has || *b > 0.0)) {
            let count = if balance.fract() == 0.0 {
                format!("{balance:.0}")
            } else {
                format!("{balance:.2}")
            };
            lines.push(UsageLine {
                label: "Credits".into(),
                value: format!("{count} remaining"),
            });
        }
    }
    (windows, plan, lines)
}

/// A short JSON-RPC session with `codex app-server`.
struct AppServer {
    child: Child,
    lines: std::sync::mpsc::Receiver<String>,
    next_id: i64,
    deadline: Instant,
}

impl AppServer {
    fn start(env: &AccountEnv, cwd: &Path) -> Option<Self> {
        let mut command = crate::host_tools::command("codex");
        command.arg("app-server").current_dir(cwd);
        env.apply(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let (sender, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Some(Self {
            child,
            lines,
            next_id: 0,
            deadline: Instant::now() + REQUEST_TIMEOUT,
        })
    }

    fn send(&mut self, message: &Value) -> Option<()> {
        let stdin = self.child.stdin.as_mut()?;
        let mut line = serde_json::to_vec(message).ok()?;
        line.push(b'\n');
        stdin.write_all(&line).ok()?;
        stdin.flush().ok()
    }

    fn request(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "id": id, "method": method, "params": params }))?;
        loop {
            let left = self.deadline.checked_duration_since(Instant::now())?;
            let line = self.lines.recv_timeout(left).ok()?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.get("method").is_some() {
                // The server asking us something (approvals, sign-in): a
                // usage probe answers none of them.
                if let Some(request_id) = message.get("id").cloned() {
                    self.send(&json!({
                        "id": request_id,
                        "error": { "code": -32601, "message": "Not supported by a usage check" }
                    }))?;
                }
                continue;
            }
            if message.get("id").and_then(Value::as_i64) != Some(id) {
                continue;
            }
            if message.get("error").is_some() {
                return None;
            }
            return Some(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

impl Drop for AppServer {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        end(&mut self.child);
    }
}

/// The account and its rate limits (None when not a ChatGPT login), read
/// through the installed Codex CLI.
fn codex_read(env: &AccountEnv, cwd: &Path) -> Option<(Value, Option<Value>)> {
    let mut server = AppServer::start(env, cwd)?;
    server.request(
        "initialize",
        json!({
            "clientInfo": { "name": "dragent", "title": "Dragent", "version": env!("CARGO_PKG_VERSION") },
            "capabilities": { "experimentalApi": true }
        }),
    )?;
    server.send(&json!({ "method": "initialized" }))?;
    let account = server.request("account/read", json!({}))?;
    if account.pointer("/account/type").and_then(Value::as_str) != Some("chatgpt") {
        return Some((account, None));
    }
    let limits = server.request("account/rateLimits/read", json!({}))?;
    Some((account, Some(limits)))
}

fn codex_fetch(account: &str) -> Outcome {
    let env = if account == "system" {
        Some(AccountEnv::default())
    } else {
        profile_env("codex", account)
    };
    let (Some(env), Some(home)) = (env, crate::agent_usage::codex_home(account)) else {
        return Outcome::NoLimits {
            note: None,
            plan: None,
        };
    };
    let auth = std::fs::read(home.join("auth.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let expected = match codex_login(auth.as_ref()) {
        CodexLogin::ApiKey => {
            return Outcome::NoLimits {
                note: Some(NOTE_API_KEY.into()),
                plan: None,
            }
        }
        CodexLogin::None => {
            let note = (account != "system").then(|| NOTE_CODEX_SIGN_IN.to_string());
            return Outcome::NoLimits { note, plan: None };
        }
        CodexLogin::ChatGpt { account_id } => account_id,
    };
    drop(auth);
    let installed = crate::host_tools::launch_words("codex").is_some()
        || crate::host_tools::lookup(&["codex".to_string()])
            .iter()
            .any(|(_, found)| *found);
    if !installed {
        return Outcome::Stale {
            note: NOTE_CODEX_MISSING,
            backoff: SIGN_IN_BACKOFF,
        };
    }
    let cwd = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    let Some((reply, limits)) = codex_read(&env, &cwd) else {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    };
    let Some(limits) = limits else {
        let note = match reply.pointer("/account/type").and_then(Value::as_str) {
            Some(_) => NOTE_API_KEY,
            None => NOTE_CODEX_SIGN_IN,
        };
        return Outcome::NoLimits {
            note: Some(note.into()),
            plan: None,
        };
    };
    let reported = limits.get("accountId").and_then(Value::as_str);
    if let (Some(expected), Some(reported)) = (expected.as_deref(), reported) {
        if expected != reported {
            // The login changed mid-check: never file another account's
            // limits under this one.
            return Outcome::Stale {
                note: NOTE_UNREACHABLE,
                backoff: 0,
            };
        }
    }
    let (windows, plan, lines) = parse_codex_limits(&limits);
    if windows.is_empty() {
        return Outcome::Stale {
            note: NOTE_UNREACHABLE,
            backoff: 0,
        };
    }
    Outcome::Reading(Usage {
        provider: "codex".into(),
        account: account.to_string(),
        windows,
        plan,
        updated_at: now(),
        note: None,
        lines,
    })
}

#[cfg(test)]
mod tests;
