//! `dragent doctor`: layer-by-layer diagnostics that find the failing layer.
//!
//! Each check is independent: one failing check never stops the others, and
//! the report's overall `status` is `ok` (every check passed or was skipped)
//! or `partial` (at least one check failed, listed in `failing`).
//!
//! Read-only (except the explicit `--stop-strays` and `--clear-build-cache`,
//! below): no restarts, no reinstalling, no deleting data, no
//! clearing credentials, no resetting permissions, no starting the app, and
//! no writing files or databases. Checks that need the app first confirm it
//! is already running through files that already exist; with a fresh home
//! (no app, no data) every app-dependent check fails closed without
//! creating anything.
//!
//! Evidence is bounded and redacted: versions, paths under the user's home
//! shortened to `~`, operation/request ids, timestamps, the specific failing
//! layer. Never tokens, keys, cookies, environment variable values or file
//! contents.
//!
//! `--stop-strays` is the one action: it stops Dragent services no client can
//! reach any more (their data folder or record is gone, or their record names
//! another service). Never a service its data folder's record names; never
//! one with processes inside unless `--force` (and confirmed); `--dry-run`
//! only says what it would do.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use dragent_host::outcome::{Failure, Status};

/// Help text template: `{launcher_dir}` is this edition's launcher folder
/// (`~/.dragent/bin` for Release, `~/.dragent-dev/bin` for Dev); see
/// [`help_text`].
const HELP_TEMPLATE: &str = "\
Diagnose Dragent layer by layer, for agents and people.

Usage: dragent doctor [options]

  --check ID[,ID]      Only these checks (see below); unknown ids fail with usage
  --project PATH       Scope workspace-related checks to this project
  --json               Machine-readable JSON (default for agents)
  --text               Human-readable text
  --quiet              Only failing check ids, one per line
  --stop-strays        Stop stray Dragent services (see `services` below)
    --dry-run          Only say what --stop-strays would stop
    --force            Also stop strays with shells/agents inside (asks first)
    --yes              With --force: don't ask (for scripts)
  --clear-build-cache  Remove every repository's Cargo build cache
                       (regenerable `target` folders under the organisation's
                       `build-cache`; repos built in the last hour are kept
                       unless --force --yes). Accepts --dry-run.

Checks (each independent; one failing never stops the others):

  launcher      The `dragent` on PATH / in {launcher_dir} exists, points at
                this build, and isn't stale
  app           The app is open and answering requests; CLI/app version match
  signin        Signed in, which organisation is active, whether this terminal
                belongs to a Dragent workspace (never prints tokens)
  host          The host process is reachable
  agents        Installed agent CLIs and provider accounts
  mcp           `dragent mcp` can list its tools
  skills        Bundled skills materialized; installed copies current
  desktop       Desktop control permissions (skipped where unsupported)
  browser       The browser pane control is reachable
  automations   Scheduler state and last run errors
  hangs         Recent freeze reports (path and timestamp only)
  builds        Per-repository Cargo build caches: size per repo, cleared
                with --clear-build-cache
  services      Dragent host/terminal services on this computer: data folder,
                edition, started, reachable, what runs inside; strays are
                services no client can reach (data folder or record gone, or
                the record names another service)

The report's `status` is `ok`, or `partial` with the failing checks listed.
Read-only: changes nothing, starts nothing, writes no files or databases.
The exceptions are `--stop-strays`, which only stops stray services: never
the one a data folder's record names, never one with processes inside unless
`--force`; and `--clear-build-cache`, which only removes regenerable Cargo
`target` folders under the organisation's `build-cache`, keeping repos built
in the last hour unless `--force --yes`.
";

/// Help text with this edition's launcher folder filled in, so a Dev build
/// never points at the installed app's `~/.dragent/bin`.
fn help_text() -> String {
    let launcher_dir = shorten(&super::user_bin_dir().display().to_string());
    super::help_output_fmt(
        "cli.doctor.help",
        HELP_TEMPLATE,
        &[("launcher_dir", launcher_dir.as_str())],
    )
    .trim_end()
    .to_string()
}

/// This platform's launcher file name.
fn launcher_file_name() -> &'static str {
    if cfg!(windows) {
        "dragent.cmd"
    } else {
        "dragent"
    }
}

/// This edition's launcher in its own bin folder, shortened for hints, so a
/// Dev build points at `~/.dragent-dev/bin/dragent` and never the installed
/// app's launcher.
fn edition_launcher_hint() -> String {
    shorten(
        &super::user_bin_dir()
            .join(launcher_file_name())
            .display()
            .to_string(),
    )
}

/// Every check doctor knows, as (id, what it covers). `--check` validates
/// against this list.
const CHECKS: &[(&str, &str)] = &[
    (
        "launcher",
        "The dragent launcher exists and points at this build",
    ),
    ("app", "The app is open and answering requests"),
    ("signin", "Sign-in, organisation and workspace terminal"),
    ("host", "The host process is reachable"),
    ("agents", "Installed agent CLIs and provider accounts"),
    ("mcp", "dragent mcp can list its tools"),
    ("skills", "Bundled and installed skills"),
    ("desktop", "Desktop control permissions"),
    ("browser", "The browser pane control is reachable"),
    ("automations", "Scheduler state and last run errors"),
    ("hangs", "Recent freeze reports"),
    (
        "machines",
        "This computer, and remote machines as the app sees them",
    ),
    (
        "builds",
        "Per-repository Cargo build caches: size per repo and how to clear them",
    ),
    (
        "services",
        "Dragent services on this computer, strays included",
    ),
];

/// One check's result. Statuses: `ok`, `warn`, `fail`, `skipped`.
#[derive(Clone, Debug)]
struct Check {
    id: &'static str,
    layer: &'static str,
    status: &'static str,
    code: &'static str,
    summary: String,
    evidence: Value,
    next: String,
}

impl Check {
    fn entry(&self) -> Value {
        json!({
            "id": self.id,
            "layer": self.layer,
            "status": self.status,
            "code": self.code,
            "summary": self.summary,
            "evidence": self.evidence,
            "next": self.next,
        })
    }
}

fn ok(id: &'static str, code: &'static str, summary: String, evidence: Value, next: &str) -> Check {
    Check {
        id,
        layer: id,
        status: "ok",
        code,
        summary,
        evidence: clean(evidence),
        next: next.to_string(),
    }
}

fn warn(
    id: &'static str,
    code: &'static str,
    summary: String,
    evidence: Value,
    next: &str,
) -> Check {
    Check {
        id,
        layer: id,
        status: "warn",
        code,
        summary,
        evidence: clean(evidence),
        next: next.to_string(),
    }
}

fn fail(
    id: &'static str,
    code: &'static str,
    summary: String,
    evidence: Value,
    next: &str,
) -> Check {
    Check {
        id,
        layer: id,
        status: "fail",
        code,
        summary,
        evidence: clean(evidence),
        next: next.to_string(),
    }
}

fn skipped(id: &'static str, code: &'static str, summary: String, next: &str) -> Check {
    Check {
        id,
        layer: id,
        status: "skipped",
        code,
        summary,
        evidence: json!({}),
        next: next.to_string(),
    }
}

#[derive(Clone, Debug, Default)]
struct Opts {
    checks: Option<Vec<String>>,
    project: Option<PathBuf>,
    json: bool,
    text: bool,
    quiet: bool,
    help: bool,
    stop_strays: bool,
    clear_build_cache: bool,
    dry_run: bool,
    force: bool,
    yes: bool,
}

fn agent_environment() -> bool {
    let set = |name: &str| {
        std::env::var_os(name)
            .is_some_and(|value| !value.is_empty() && value != "0" && value != "false")
    };
    [
        "CI",
        "CLAUDECODE",
        "CODEX_THREAD_ID",
        "CODEX_SANDBOX",
        "GEMINI_CLI",
        "QWEN_CODE",
        "DRAGENT_JSON",
    ]
    .iter()
    .any(|name| set(name))
}

fn absolute(path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    path.canonicalize().unwrap_or(path)
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut opts = Opts::default();
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--json" {
            opts.json = true;
        } else if arg == "--text" {
            opts.text = true;
        } else if arg == "--quiet" {
            opts.quiet = true;
        } else if arg == "--help" || arg == "-h" || arg == "help" {
            opts.help = true;
        } else if arg == "--stop-strays" {
            opts.stop_strays = true;
        } else if arg == "--clear-build-cache" {
            opts.clear_build_cache = true;
        } else if arg == "--dry-run" {
            opts.dry_run = true;
        } else if arg == "--force" {
            opts.force = true;
        } else if arg == "--yes" || arg == "-y" {
            opts.yes = true;
        } else if arg == "--check" || arg == "--project" {
            let name = arg.trim_start_matches("--");
            let name_owned = name.to_string();
            let value = iter.next().ok_or_else(|| {
                Failure::new(
                    Status::InvalidInput,
                    "usage",
                    crate::i18n::translate_fmt(
                        "cli.doctor.name-needs-a-value",
                        "--{name} needs a value",
                        &[("name", name_owned.as_str())],
                    ),
                )
                .next(crate::i18n::translate(
                    "cli.doctor.see-dragent-doctor-help",
                    "See `dragent doctor --help`.",
                ))
                .encode()
            })?;
            if name == "check" {
                opts.checks = Some(
                    value
                        .split(',')
                        .map(|part| part.trim().to_string())
                        .filter(|part| !part.is_empty())
                        .collect(),
                );
            } else {
                opts.project = Some(absolute(value));
            }
        } else if let Some(name) = arg.strip_prefix("--") {
            if let Some((name, value)) = name.split_once('=') {
                match name {
                    "check" => {
                        opts.checks = Some(
                            value
                                .split(',')
                                .map(|part| part.trim().to_string())
                                .filter(|part| !part.is_empty())
                                .collect(),
                        );
                    }
                    "project" => opts.project = Some(absolute(value)),
                    _ => {
                        let name_str = name.to_string();
                        return Err(Failure::new(
                            Status::InvalidInput,
                            "usage",
                            crate::i18n::translate_fmt(
                                "cli.doctor.unknown-option-name",
                                "unknown option `--{name}` (see `dragent doctor --help`)",
                                &[("name", name_str.as_str())],
                            ),
                        )
                        .next(crate::i18n::translate(
                            "cli.doctor.see-dragent-doctor-help-2",
                            "See `dragent doctor --help`.",
                        ))
                        .encode());
                    }
                }
            } else {
                let name_str = name.to_string();
                return Err(Failure::new(
                    Status::InvalidInput,
                    "usage",
                    crate::i18n::translate_fmt(
                        "cli.doctor.unknown-option-name-2",
                        "unknown option `--{name}` (see `dragent doctor --help`)",
                        &[("name", name_str.as_str())],
                    ),
                )
                .next(crate::i18n::translate(
                    "cli.doctor.see-dragent-doctor-help-3",
                    "See `dragent doctor --help`.",
                ))
                .encode());
            }
        } else {
            let arg_str = arg.to_string();
            return Err(Failure::new(
                Status::InvalidInput,
                "usage",
                crate::i18n::translate_fmt(
                    "cli.doctor.unknown-argument-arg",
                    "unknown argument `{arg}` (see `dragent doctor --help`)",
                    &[("arg", arg_str.as_str())],
                ),
            )
            .next(crate::i18n::translate(
                "cli.doctor.see-dragent-doctor-help-4",
                "See `dragent doctor --help`.",
            ))
            .encode());
        }
    }
    if (opts.dry_run || opts.force || opts.yes) && !opts.stop_strays && !opts.clear_build_cache {
        return Err(Failure::new(
            Status::InvalidInput,
            "usage",
            crate::i18n::translate(
                "cli.doctor.dry-run-force-and-yes-go-with-stop-strays",
                "--dry-run, --force and --yes go with --stop-strays or --clear-build-cache",
            ),
        )
        .next(crate::i18n::translate(
            "cli.doctor.see-dragent-doctor-help-5",
            "See `dragent doctor --help`.",
        ))
        .encode());
    }
    if opts.clear_build_cache && opts.stop_strays {
        return Err(Failure::new(
            Status::InvalidInput,
            "usage",
            crate::i18n::translate(
                "cli.doctor.use-clear-build-cache-or-stop-strays-not-both",
                "use --clear-build-cache or --stop-strays, not both",
            ),
        )
        .next(crate::i18n::translate(
            "cli.doctor.see-dragent-doctor-help-6",
            "See `dragent doctor --help`.",
        ))
        .encode());
    }
    if opts.json && opts.text {
        return Err(Failure::new(
            Status::InvalidInput,
            "usage",
            crate::i18n::translate(
                "cli.doctor.use-json-or-text-not-both",
                "use --json or --text, not both",
            ),
        )
        .encode());
    }
    if let Some(wanted) = &opts.checks {
        if wanted.is_empty() {
            let checks_list = CHECKS
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Failure::new(
                Status::InvalidInput,
                "usage",
                crate::i18n::translate(
                    "cli.doctor.check-needs-at-least-one-check-id",
                    "--check needs at least one check id",
                ),
            )
            .next(crate::i18n::translate_fmt(
                "cli.doctor.checks-checks",
                "Checks: {checks}",
                &[("checks", checks_list.as_str())],
            ))
            .encode());
        }
        for id in wanted {
            if !CHECKS.iter().any(|(known, _)| known == id) {
                let id_str = id.to_string();
                let checks_list = CHECKS
                    .iter()
                    .map(|(id, _)| *id)
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(Failure::new(
                    Status::InvalidInput,
                    "usage",
                    crate::i18n::translate_fmt(
                        "cli.doctor.unknown-check-id",
                        "unknown check `{id}`",
                        &[("id", id_str.as_str())],
                    ),
                )
                .next(crate::i18n::translate_fmt(
                    "cli.doctor.checks-checks-2",
                    "Checks: {checks}",
                    &[("checks", checks_list.as_str())],
                ))
                .encode());
            }
        }
    }
    Ok(opts)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ── Redaction ────────────────────────────────────────────────────────────────

/// Shorten a path for evidence: under the user's home becomes `~/…`.
fn shorten(path: &str) -> String {
    for home in [dragent_paths::home(), dirs::home_dir().unwrap_or_default()] {
        let home = home.display().to_string();
        if !home.is_empty()
            && home != "."
            && (path == home || path.starts_with(&format!("{home}/")))
        {
            return format!("~{}", &path[home.len()..]);
        }
    }
    path.to_string()
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Mask a token-like value inside free text. UUIDs and other operation ids
/// pass through; secrets (known prefixes, `name=value` secrets) do not.
fn redact_text(text: &str) -> String {
    let mut out = text.to_string();
    // Known secret prefixes and bearer/JWT shapes.
    for prefix in [
        "sk-", "sk-ant-", "ghp_", "gho_", "xoxb-", "xoxp-", "xoxa-", "xoxs-", "AKIA",
    ] {
        out = mask_after(&out, prefix);
    }
    out = mask_bearer(&out);
    out = mask_jwt(&out);
    out = mask_named_secrets(&out);
    // Home paths shorten to `~`.
    for home in [dragent_paths::home(), dirs::home_dir().unwrap_or_default()] {
        let home = home.display().to_string();
        if !home.is_empty() && home != "." {
            out = out.replace(home.as_str(), "~");
        }
    }
    out
}

/// Replace the secret-looking token starting at each `prefix` with `[redacted]`.
fn mask_after(text: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find(prefix) {
        out.push_str(&rest[..pos]);
        let token: String = rest[pos..]
            .chars()
            .take_while(|ch| {
                !ch.is_whitespace() && !matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']')
            })
            .collect();
        if token.len() > prefix.len() + 4 {
            out.push_str("[redacted]");
        } else {
            out.push_str(&token);
        }
        rest = &rest[pos + token.len()..];
    }
    out.push_str(rest);
    out
}

fn mask_bearer(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let lower = rest.to_lowercase();
        let Some(pos) = lower.find("bearer ") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos + 7]);
        let after = &rest[pos + 7..];
        let token: String = after
            .chars()
            .take_while(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\'' | ',' | ';'))
            .collect();
        if token.len() >= 8 {
            out.push_str("[redacted]");
        } else {
            out.push_str(&token);
        }
        rest = &after[token.len()..];
    }
    out
}

fn mask_jwt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("eyJ") {
        // A JWT is three base64url parts; only mask plausible ones.
        let token: String = rest[pos..]
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            .collect();
        let dots = token.chars().filter(|ch| *ch == '.').count();
        out.push_str(&rest[..pos]);
        if dots == 2 && token.len() > 24 {
            out.push_str("[redacted]");
        } else {
            out.push_str(&token);
        }
        rest = &rest[pos + token.len()..];
    }
    out.push_str(rest);
    out
}

/// `token=VALUE`, `api_key: "VALUE"` and friends: keep the name, drop the value.
fn mask_named_secrets(text: &str) -> String {
    const NAMES: &[&str] = &[
        "token",
        "secret",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "auth",
        "cookie",
        "session",
        "credential",
        "private_key",
    ];
    let mut out = text.to_string();
    for name in NAMES {
        for sep in ["=", ":"] {
            let needle = format!("{name}{sep}");
            let mut rebuilt = String::with_capacity(out.len());
            let mut rest = out.as_str();
            loop {
                let lower = rest.to_lowercase();
                let Some(pos) = lower.find(needle.as_str()) else {
                    rebuilt.push_str(rest);
                    break;
                };
                rebuilt.push_str(&rest[..pos + needle.len()]);
                let after = rest[pos + needle.len()..].trim_start_matches([' ', '"', '\'']);
                let skipped = rest[pos + needle.len()..].len() - after.len();
                // Preserve the opening quote/space already skipped minimally.
                let _ = skipped;
                let value: String = after
                    .chars()
                    .take_while(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\'' | ',' | ';'))
                    .collect();
                if value.len() >= 4 {
                    rebuilt.push_str("[redacted]");
                } else {
                    rebuilt.push_str(&value);
                }
                rest = &after[value.len()..];
            }
            out = rebuilt;
        }
    }
    out
}

/// Redact every string inside evidence (objects, arrays, strings).
fn clean(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_text(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(clean).collect()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (k, clean(v))).collect()),
        other => other,
    }
}

// ── Read-only app probe ──────────────────────────────────────────────────────

/// Whether the app is running, without creating anything: `app.lock` is only
/// opened when it already exists (opening it with creation would plant a
/// file in a fresh home).
fn app_running_readonly() -> bool {
    if !dragent_paths::home().join("app.lock").exists() {
        return false;
    }
    super::instance::app_running()
}

// ── Checks ───────────────────────────────────────────────────────────────────

/// The launcher script's target executable, without running anything.
fn launcher_target(script: &str) -> Option<String> {
    let pos = script.find("--dragent-cli")?;
    quoted(&script[..pos]).into_iter().next()
}

/// Single- and double-quoted chunks, in order.
fn quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' || ch == '"' {
            let quote = ch;
            let mut chunk = String::new();
            let mut closed = false;
            while let Some(next) = chars.next() {
                if next == '\\' && quote == '\'' {
                    // POSIX: '\'' ends, escapes, and reopens. Keep it simple:
                    // a backslash before a quote closes handling below.
                    if chars.peek() == Some(&'\'') {
                        chunk.push('\'');
                        chars.next();
                        continue;
                    }
                    chunk.push(next);
                    continue;
                }
                if next == quote {
                    closed = true;
                    break;
                }
                chunk.push(next);
            }
            if closed && !chunk.is_empty() {
                out.push(chunk);
            }
        }
    }
    out
}

fn launcher_paths() -> Vec<PathBuf> {
    let name = launcher_file_name();
    let mut paths = vec![
        super::user_bin_dir().join(name),
        dragent_paths::organisation_dir().join("bin").join(name),
    ];
    if cfg!(windows) {
        paths.push(
            dragent_paths::organisation_dir()
                .join("bin")
                .join(super::POSIX_SUBDIR)
                .join("dragent"),
        );
    }
    paths
}

/// `dragent` as the shell would find it on PATH.
fn on_path() -> Vec<PathBuf> {
    let name = if cfg!(windows) {
        "dragent.cmd"
    } else {
        "dragent"
    };
    let Some(path_var) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() && !found.contains(&candidate) {
            found.push(candidate);
        }
        if found.len() >= 5 {
            break;
        }
    }
    found
}

/// This binary's version, read from the launcher target without side effects.
fn version_of(exe: &Path) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let exe = exe.to_path_buf();
    std::thread::spawn(move || {
        let output = std::process::Command::new(&exe)
            .arg("--dragent-cli")
            .arg("version")
            .output();
        let _ = tx.send(output);
    });
    let output = rx.recv_timeout(Duration::from_secs(10)).ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.trim().strip_prefix("dragent ");
    version.map(str::to_string)
}

fn check_launcher() -> Check {
    let cli_version = env!("CARGO_PKG_VERSION").to_string();
    let running = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok());
    let mut seen: Vec<Value> = Vec::new();
    let mut current = false;
    let mut stale: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for path in launcher_paths().into_iter().chain(on_path()) {
        if seen
            .iter()
            .any(|entry| entry["path"].as_str() == Some(&shorten(&path.display().to_string())))
        {
            continue;
        }
        if !path.is_file() {
            if launcher_paths().contains(&path) {
                missing.push(shorten(&path.display().to_string()));
                seen.push(
                    json!({ "path": shorten(&path.display().to_string()), "state": "missing" }),
                );
            }
            continue;
        }
        let script = std::fs::read_to_string(&path).unwrap_or_default();
        let target = launcher_target(&script).map(PathBuf::from);
        let target_current = target
            .as_ref()
            .and_then(|target| target.canonicalize().ok())
            == running;
        let target_version = target.as_ref().and_then(|target| version_of(target));
        if target_current {
            current = true;
        } else if let (Some(target), Some(version)) = (&target, &target_version) {
            if version != &cli_version {
                stale.push(format!(
                    "{} (version {version}, this build {cli_version})",
                    shorten(&target.display().to_string())
                ));
            } else {
                stale.push(format!(
                    "{} (a different copy of {version})",
                    shorten(&target.display().to_string())
                ));
            }
        }
        seen.push(json!({
            "path": shorten(&path.display().to_string()),
            "target": target.as_ref().map(|target| shorten(&target.display().to_string())),
            "target_version": target_version,
            "current": target_current,
        }));
    }
    let evidence = json!({
        "cli_version": cli_version,
        "launchers": seen,
    });
    if current && stale.is_empty() {
        ok(
            "launcher",
            "launcher_current",
            crate::i18n::translate(
                "cli.doctor.the-launcher-points-at-this-build",
                "The launcher points at this build.",
            ),
            evidence,
            &crate::i18n::translate("cli.doctor.nothing-to-do", "Nothing to do."),
        )
    } else if current {
        let hint = edition_launcher_hint();
        warn(
            "launcher",
            "launcher_shadowed",
            crate::i18n::translate(
                "cli.doctor.a-launcher-points-at-this-build",
                "A launcher points at this build, but another copy shadows it somewhere.",
            ),
            evidence,
            &crate::i18n::translate_fmt(
                "cli.doctor.run-dragent-with-its-full-path-hint",
                "Run `dragent` with its full path (`{hint}`) or remove the shadowing copy; rerun `dragent doctor --check launcher`.",
                &[("hint", hint.as_str())],
            ),
        )
    } else if seen
        .iter()
        .any(|entry| entry["state"].as_str() != Some("missing"))
    {
        let detail = stale.first().cloned().unwrap_or_else(|| {
            crate::i18n::translate("cli.doctor.targets-differ", "targets differ")
        });
        fail(
            "launcher",
            "launcher_stale",
            crate::i18n::translate_fmt(
                "cli.doctor.no-launcher-points-at-this-build-detail",
                "No launcher points at this build ({detail}).",
                &[("detail", detail.as_str())],
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.open-the-dragent-app-once-so-it-writes",
                "Open the Dragent app once so it writes its launchers, then rerun `dragent doctor --check launcher`.",
            ),
        )
    } else {
        let _ = missing;
        let hint = edition_launcher_hint();
        fail(
            "launcher",
            "launcher_missing",
            crate::i18n::translate(
                "cli.doctor.no-dragent-launcher-is-installed",
                "No dragent launcher is installed.",
            ),
            evidence,
            &crate::i18n::translate_fmt(
                "cli.doctor.open-the-dragent-app-once-so-it-writes-hint",
                "Open the Dragent app once so it writes its launchers (`{hint}`), then rerun `dragent doctor --check launcher`.",
                &[("hint", hint.as_str())],
            ),
        )
    }
}

fn check_app() -> Check {
    let cli_version = env!("CARGO_PKG_VERSION").to_string();
    if !app_running_readonly() {
        return fail(
            "app",
            "app_not_open",
            crate::i18n::translate(
                "cli.doctor.dragent-isnt-open-so-no-request",
                "Dragent isn't open, so no request could be answered.",
            ),
            json!({ "running": false, "cli_version": cli_version }),
            &crate::i18n::translate(
                "cli.doctor.dragent-open-path-starts-it",
                "`dragent open PATH` starts it, if the failing path needs the app; rerun `dragent doctor --check app`.",
            ),
        );
    }
    match super::ask_app_within(super::requests::Request::Whoami, Some(Duration::from_secs(5))) {
        Ok(Some(_)) => {
            let cli_version_str = cli_version.to_string();
            ok(
                "app",
                "app_answering",
                crate::i18n::translate_fmt(
                    "cli.doctor.the-app-is-open-and-answered-a-request-cli-version",
                    "The app is open and answered a request (CLI {cli_version}).",
                    &[("cli_version", cli_version_str.as_str())],
                ),
                json!({ "running": true, "answering": true, "cli_version": cli_version }),
                &crate::i18n::translate(
                    "cli.doctor.nothing-to-do-2",
                    "Nothing to do.",
                ),
            )
        }
        Ok(None) => fail(
            "app",
            "no_answer",
            crate::i18n::translate(
                "cli.doctor.the-app-is-open-but-didnt-answer-in-time",
                "The app is open but didn't answer in time.",
            ),
            json!({ "running": true, "answering": false, "cli_version": cli_version }),
            &crate::i18n::translate(
                "cli.doctor.it-may-still-answer-dragent-requests-show",
                "It may still answer: `dragent requests show` lists recent request ids once a caller reports one. Rerun `dragent doctor --check app`; if it persists, the app's window may be stuck (see the `hangs` check).",
            ),
        ),
        Err(error) => {
            let failure = Failure::from_error(&error);
            if matches!(failure.code.as_str(), "app_too_old" | "request_unreadable") {
                fail(
                    "app",
                    "version_mismatch",
                    crate::i18n::translate(
                        "cli.doctor.the-app-didnt-understand-this-command-line",
                        "The app didn't understand this command line: CLI and app builds differ.",
                    ),
                    json!({ "running": true, "answering": false, "cli_version": cli_version, "code": failure.code }),
                    &crate::i18n::translate(
                        "cli.doctor.update-the-dragent-app-so-it-matches",
                        "Update the Dragent app so it matches this command line, then rerun `dragent doctor --check app`.",
                    ),
                )
            } else {
                let code_str = failure.code.to_string();
                fail(
                    "app",
                    "app_not_answering",
                    crate::i18n::translate_fmt(
                        "cli.doctor.the-app-is-open-but-the-request-failed-code",
                        "The app is open but the request failed ({code}).",
                        &[("code", code_str.as_str())],
                    ),
                    json!({ "running": true, "answering": false, "cli_version": cli_version, "code": failure.code }),
                    &crate::i18n::translate(
                        "cli.doctor.rerun-dragent-doctor-check-app-if-it-persists",
                        "Rerun `dragent doctor --check app`; if it persists, compare the organisation in `dragent status --json` with the one you expect.",
                    ),
                )
            }
        }
    }
}

fn check_signin(project: Option<&Path>) -> Check {
    let terminal = std::env::var("DRAGENT_HOST_TERMINAL_ID")
        .ok()
        .filter(|id| !id.is_empty());
    let workspace = std::env::var("DRAGENT_HOST_WORKSPACE_ID")
        .ok()
        .filter(|id| !id.is_empty());
    if app_running_readonly() {
        let signed_in = super::signed_in();
        let organisation = super::live_organisation()
            .map(|active| active.name)
            .filter(|name| !name.is_empty());
        let evidence = json!({
            "signed_in": signed_in,
            "organisation": organisation,
            "terminal_set": terminal.is_some(),
            "workspace_set": workspace.is_some(),
            "project": project.map(|path| shorten(&path.display().to_string())),
        });
        if !signed_in {
            return fail(
                "signin",
                "signed_out",
                crate::i18n::translate(
                    "cli.doctor.this-terminal-is-not-signed-in-to-dragent",
                    "This terminal is not signed in to Dragent.",
                ),
                evidence,
                &crate::i18n::translate(
                    "cli.doctor.ask-the-person-to-open-dragent-and-sign-in",
                    "Ask the person to open Dragent and sign in, then rerun `dragent doctor --check signin`.",
                ),
            );
        }
        return ok(
            "signin",
            "signed_in",
            crate::i18n::translate(
                "cli.doctor.signed-in-organisation-and-terminal-context-read",
                "Signed in; organisation and terminal context read.",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.if-commands-act-in-the-wrong-organisation",
                "If commands act in the wrong organisation, compare `dragent status --json` with the visible app; never switch organisations silently.",
            ),
        );
    }
    // The app is closed: only what it saved while signed in (never tokens).
    let saved = crate::auth::has_saved_session();
    let cached = crate::organisation_context::cached_active();
    let signed_in = saved
        && cached
            .as_ref()
            .is_some_and(|active| active.context == dragent_paths::organisation_id());
    let evidence = json!({
        "signed_in": signed_in,
        "organisation": cached.map(|active| active.name).filter(|name| !name.is_empty()),
        "terminal_set": terminal.is_some(),
        "workspace_set": workspace.is_some(),
        "app_open": false,
        "project": project.map(|path| shorten(&path.display().to_string())),
        "note": "The app is closed: what it last saved, not a live check.",
    });
    if !signed_in {
        return fail(
            "signin",
            "signed_out",
            crate::i18n::translate(
                "cli.doctor.not-signed-in-and-the-app-is-closed",
                "Not signed in (and the app is closed, so this is what it last saved).",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.open-dragent-and-sign-in-then-rerun",
                "Open Dragent and sign in, then rerun `dragent doctor --check signin`.",
            ),
        );
    }
    ok(
        "signin",
        "signed_in_cached",
        crate::i18n::translate(
            "cli.doctor.a-sign-in-is-saved-and-the-app-is-closed",
            "A sign-in is saved and the app is closed; live identity unchecked.",
        ),
        evidence,
        &crate::i18n::translate(
            "cli.doctor.open-dragent-to-verify-the-live-identity",
            "Open Dragent to verify the live identity with `dragent doctor --check signin`.",
        ),
    )
}

fn check_host() -> Check {
    match dragent_host::HostClient::connect_existing() {
        Ok(client) => {
            let alive = client.ping();
            if alive {
                ok(
                    "host",
                    "host_reachable",
                    crate::i18n::translate(
                        "cli.doctor.the-host-process-answered",
                        "The host process answered.",
                    ),
                    json!({ "reachable": true }),
                    &crate::i18n::translate("cli.doctor.nothing-to-do-3", "Nothing to do."),
                )
            } else {
                fail(
                    "host",
                    "host_unreachable",
                    crate::i18n::translate(
                        "cli.doctor.the-host-endpoint-exists-but-didnt-answer",
                        "The host endpoint exists but didn't answer.",
                    ),
                    json!({ "reachable": false }),
                    &crate::i18n::translate(
                        "cli.doctor.open-dragent-it-owns-the-host-and-rerun",
                        "Open Dragent (it owns the host) and rerun `dragent doctor --check host`.",
                    ),
                )
            }
        }
        Err(error) => fail(
            "host",
            "host_unreachable",
            crate::i18n::translate(
                "cli.doctor.dragents-host-isnt-reachable",
                "Dragent's host isn't reachable.",
            ),
            json!({ "reachable": false, "reason": redact_text(&error) }),
            &crate::i18n::translate(
                "cli.doctor.open-dragent-it-owns-the-host-and-rerun-2",
                "Open Dragent (it owns the host) and rerun `dragent doctor --check host`.",
            ),
        ),
    }
}

// ── Services ─────────────────────────────────────────────────────────────────

fn started_text(unix_secs: u64) -> String {
    chrono::DateTime::from_timestamp(unix_secs as i64, 0)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "unknown".into())
}

fn service_entry(report: &dragent_host::strays::ServiceReport) -> Value {
    use dragent_host::strays::Standing;
    let process = &report.process;
    json!({
        "pid": process.pid,
        "kind": process.kind,
        "data_dir": report.data_dir.as_ref().map(|d| shorten(&d.display().to_string())),
        "data_dir_exists": report.data_dir_exists,
        "edition": report.edition,
        "organisation": process.organisation,
        "started_at": started_text(process.started_at_unix),
        "reachable": report.reachable,
        "stray": report.is_stray(),
        "reason": match &report.standing {
            Standing::Current => Value::Null,
            Standing::Unknown { reason } | Standing::Stray { reason } => Value::String(reason.clone()),
        },
        "inside": process.inside.iter().map(|inner| json!({ "pid": inner.pid, "what": inner.what })).collect::<Vec<_>>(),
    })
}

/// One line per service for people.
fn service_line(report: &dragent_host::strays::ServiceReport) -> String {
    use dragent_host::strays::Standing;
    let process = &report.process;
    let folder = report
        .data_dir
        .as_ref()
        .map(|d| shorten(&d.display().to_string()))
        .unwrap_or_else(|| crate::i18n::translate("cli.doctor.unknown-folder", "unknown folder"));
    let standing = match &report.standing {
        Standing::Current => crate::i18n::translate("cli.doctor.current", "current"),
        Standing::Unknown { reason } => {
            let reason_str = reason.to_string();
            crate::i18n::translate_fmt(
                "cli.doctor.not-judged-reason",
                "not judged ({reason})",
                &[("reason", reason_str.as_str())],
            )
        }
        Standing::Stray { reason } => {
            let reason_str = reason.to_string();
            crate::i18n::translate_fmt(
                "cli.doctor.stray-reason",
                "STRAY ({reason})",
                &[("reason", reason_str.as_str())],
            )
        }
    };
    let inside = if process.inside.is_empty() {
        if report.is_stray() {
            report.inside_text()
        } else {
            crate::i18n::translate("cli.doctor.no-child-processes", "no child processes")
        }
    } else {
        let count_str = process.inside.len().to_string();
        let list = process
            .inside
            .iter()
            .map(|inner| inner.what.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        crate::i18n::translate_fmt(
            "cli.doctor.count-inside-list",
            "{count} inside: {list}",
            &[("count", count_str.as_str()), ("list", list.as_str())],
        )
    };
    let gone_suffix = if report.data_dir_exists {
        String::new()
    } else {
        crate::i18n::translate("cli.doctor.gone-suffix", " (gone)")
    };
    let pid_str = process.pid.to_string();
    let kind_str = process.kind.label().to_string();
    let edition_str = report.edition.to_string();
    let started_str = started_text(process.started_at_unix);
    crate::i18n::translate_fmt(
        "cli.doctor.pid-pid-kind-edition-folder-gone-started-standing-inside",
        "pid {pid} {kind} · {edition} edition · {folder}{gone} · started {started} · {standing} · {inside}",
        &[
            ("pid", pid_str.as_str()),
            ("kind", kind_str.as_str()),
            ("edition", edition_str.as_str()),
            ("folder", folder.as_str()),
            ("gone", gone_suffix.as_str()),
            ("started", started_str.as_str()),
            ("standing", standing.as_str()),
            ("inside", inside.as_str()),
        ],
    )
}

fn check_builds() -> Check {
    // Read-only inventory of the organisation's per-repository Cargo build
    // caches (regenerable `target` folders worktree terminals build into).
    // Never fails the report: an absent or unreadable cache is just empty.
    let root =
        dragent_paths::organisation_dir().join(dragent_host::build_cache::BUILD_CACHE_DIRNAME);
    let repos = survey_build_cache(&root);
    let total: u64 = repos.iter().map(|repo| repo.bytes).sum();
    let mut summary = if repos.is_empty() {
        crate::i18n::translate("cli.doctor.no-cargo-build-caches", "No Cargo build caches.")
    } else {
        let count_str = repos.len().to_string();
        let total_str = mb(total);
        if repos.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.repo-count-total-one",
                "{count} repo, {total} total.",
                &[("count", count_str.as_str()), ("total", total_str.as_str())],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.repo-count-total-other",
                "{count} repos, {total} total.",
                &[("count", count_str.as_str()), ("total", total_str.as_str())],
            )
        }
    };
    for repo in &repos {
        summary.push_str(&format!("\n    {}: {}", repo.name, mb(repo.bytes)));
    }
    ok(
        "builds",
        "builds-ok",
        summary,
        json!({
            "root": shorten(&root.display().to_string()),
            "repos": repos.iter().map(|repo| json!({"repo": repo.name, "bytes": repo.bytes})).collect::<Vec<_>>(),
            "total_bytes": total,
        }),
        &crate::i18n::translate(
            "cli.doctor.clear-them-with-dragent-doctor-clear-build-cache",
            "Clear them with `dragent doctor --clear-build-cache` (--dry-run first).",
        ),
    )
}

/// Repos built this recently are kept by `--clear-build-cache` unless
/// `--force` is passed (a build may still be writing into them).
const RECENTLY_BUILT: Duration = Duration::from_secs(60 * 60);

/// One repository's build cache: size and newest write anywhere inside.
struct BuildCacheRepo {
    name: String,
    bytes: u64,
    newest_write: Option<std::time::SystemTime>,
}

/// Inventory `root` (`build-cache/`): one entry per repository folder.
fn survey_build_cache(root: &Path) -> Vec<BuildCacheRepo> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut repos = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let (bytes, newest_write) = walk_cache(&path);
        repos.push(BuildCacheRepo {
            name,
            bytes,
            newest_write,
        });
    }
    repos.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    repos
}

/// Bytes and newest mtime under `dir`, not following symlinks.
fn walk_cache(dir: &Path) -> (u64, Option<std::time::SystemTime>) {
    let mut total = 0u64;
    let mut newest: Option<std::time::SystemTime> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&next) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if let Ok(modified) = meta.modified() {
            newest = Some(newest.map_or(modified, |current| current.max(modified)));
        }
        if meta.is_dir() {
            let Ok(entries) = std::fs::read_dir(&next) else {
                continue;
            };
            for entry in entries.flatten() {
                stack.push(entry.path());
            }
        } else {
            total += meta.len();
        }
    }
    (total, newest)
}

fn mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{} MB", bytes / (1024 * 1024))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

fn clear_build_cache(opts: &Opts, json: bool) -> Result<String, String> {
    let root =
        dragent_paths::organisation_dir().join(dragent_host::build_cache::BUILD_CACHE_DIRNAME);
    let now = std::time::SystemTime::now();
    let repos = survey_build_cache(&root);
    let recent: Vec<&BuildCacheRepo> = repos
        .iter()
        .filter(|repo| {
            repo.newest_write
                .is_some_and(|when| now.duration_since(when).unwrap_or_default() < RECENTLY_BUILT)
        })
        .collect();
    // With --force, recently-built caches go too (after confirmation,
    // unless scripted); otherwise they are kept.
    let mut results = Vec::new();
    let mut lines = Vec::new();
    if opts.force
        && !recent.is_empty()
        && !opts.dry_run
        && !opts.yes
        && !confirm(&{
            let count_str = recent.len().to_string();
            let mb_total =
                (recent.iter().map(|repo| repo.bytes).sum::<u64>() / (1024 * 1024)).to_string();
            if recent.len() == 1 {
                crate::i18n::translate_fmt(
                    "cli.doctor.remove-recently-built-build-cache-one",
                    "Remove {count} recently-built build cache ({mb} regenerable)? A build may still be writing into them.",
                    &[("count", count_str.as_str()), ("mb", mb_total.as_str())],
                )
            } else {
                crate::i18n::translate_fmt(
                    "cli.doctor.remove-recently-built-build-cache-other",
                    "Remove {count} recently-built build caches ({mb} regenerable)? A build may still be writing into them.",
                    &[("count", count_str.as_str()), ("mb", mb_total.as_str())],
                )
            }
        })
    {
        return Err(Failure::new(
            Status::InvalidInput,
            "not_confirmed",
            crate::i18n::translate(
                "cli.doctor.recently-built-caches-kept-pass-yes-with-force",
                "recently-built caches kept (pass --yes with --force)",
            ),
        )
        .encode());
    }
    for repo in &repos {
        let is_recent = recent.iter().any(|kept| kept.name == repo.name);
        if is_recent && !opts.force {
            let name_str = repo.name.to_string();
            let size_str = mb(repo.bytes);
            lines.push(crate::i18n::translate_fmt(
                "cli.doctor.kept-recently-built-name-size",
                "kept (recently built): {name} ({size})",
                &[("name", name_str.as_str()), ("size", size_str.as_str())],
            ));
            results.push(json!({"repo": repo.name, "outcome": "kept", "detail": "recently built"}));
            continue;
        }
        if opts.dry_run {
            let name_str = repo.name.to_string();
            let size_str = mb(repo.bytes);
            lines.push(crate::i18n::translate_fmt(
                "cli.doctor.would-remove-name-size",
                "would_remove: {name} ({size})",
                &[("name", name_str.as_str()), ("size", size_str.as_str())],
            ));
            results.push(json!({"repo": repo.name, "outcome": "would_remove", "detail": ""}));
            continue;
        }
        match std::fs::remove_dir_all(root.join(&repo.name)) {
            Ok(()) => {
                let name_str = repo.name.to_string();
                let size_str = mb(repo.bytes);
                lines.push(crate::i18n::translate_fmt(
                    "cli.doctor.removed-name-size",
                    "removed: {name} ({size})",
                    &[("name", name_str.as_str()), ("size", size_str.as_str())],
                ));
                results.push(json!({"repo": repo.name, "outcome": "removed", "bytes": repo.bytes}));
            }
            Err(error) => {
                let name_str = repo.name.to_string();
                let error_str = error.to_string();
                lines.push(crate::i18n::translate_fmt(
                    "cli.doctor.failed-name-error",
                    "failed: {name} ({error})",
                    &[("name", name_str.as_str()), ("error", error_str.as_str())],
                ));
                results.push(
                    json!({"repo": repo.name, "outcome": "failed", "detail": error.to_string()}),
                );
            }
        }
    }
    if json {
        return Ok(serde_json::to_string_pretty(&json!({
            "dry_run": opts.dry_run,
            "repos": results,
        }))
        .unwrap_or_default());
    }
    let mut out = {
        let count_str = repos.len().to_string();
        let dry_note = if opts.dry_run {
            crate::i18n::translate(
                "cli.doctor.dry-run-nothing-removed",
                " (dry run: nothing removed)",
            )
        } else {
            String::new()
        };
        if repos.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.build-cache-count-one",
                "{count} build cache{dry}.\n",
                &[("count", count_str.as_str()), ("dry", dry_note.as_str())],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.build-cache-count-other",
                "{count} build caches{dry}.\n",
                &[("count", count_str.as_str()), ("dry", dry_note.as_str())],
            )
        }
    };
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out.trim_end().to_string())
}

fn check_services() -> Check {
    let reports = dragent_host::strays::survey();
    let strays = reports.iter().filter(|r| r.is_stray()).count();
    let mut summary = {
        let count_str = reports.len().to_string();
        let strays_str = strays.to_string();
        if reports.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.dragent-service-count-one",
                "{count} Dragent service running, {strays} stray.",
                &[
                    ("count", count_str.as_str()),
                    ("strays", strays_str.as_str()),
                ],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.dragent-service-count-other",
                "{count} Dragent services running, {strays} stray.",
                &[
                    ("count", count_str.as_str()),
                    ("strays", strays_str.as_str()),
                ],
            )
        }
    };
    for report in &reports {
        summary.push_str("\n    ");
        summary.push_str(&service_line(report));
    }
    let evidence = json!({
        "services": reports.iter().map(service_entry).collect::<Vec<_>>(),
        "strays": strays,
    });
    if strays == 0 {
        ok(
            "services",
            "no_strays",
            summary,
            evidence,
            &crate::i18n::translate("cli.doctor.nothing-to-do-4", "Nothing to do."),
        )
    } else {
        warn(
            "services",
            "strays_running",
            summary,
            evidence,
            &crate::i18n::translate(
                "cli.doctor.stop-strays-dry-run-shows-what-would-stop",
                "`dragent doctor --stop-strays --dry-run` shows what would stop; then `dragent doctor --stop-strays`. Strays with shells or agents inside need `--force`.",
            ),
        )
    }
}

/// What `--stop-strays` does with each service, before doing it.
fn stray_actions(
    reports: &[dragent_host::strays::ServiceReport],
    force: bool,
) -> Vec<(
    &dragent_host::strays::ServiceReport,
    dragent_host::strays::Verdict,
)> {
    reports
        .iter()
        .filter(|r| r.is_stray())
        .map(|r| (r, dragent_host::strays::verdict(r, force)))
        .collect()
}

fn confirm(question: &str) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    matches!(answer.trim(), "y" | "Y" | "yes" | "Yes")
}

fn stop_strays(opts: &Opts, json: bool) -> Result<String, String> {
    use dragent_host::strays::Verdict;
    let reports = dragent_host::strays::survey();
    let actions = stray_actions(&reports, opts.force);
    let busy: Vec<_> = actions
        .iter()
        .filter(|(report, verdict)| *verdict == Verdict::Stop && report.busy())
        .collect();
    let forced_ok = busy.is_empty()
        || opts.dry_run
        || opts.yes
        || confirm(&{
            let count_str = busy.len().to_string();
            crate::i18n::translate_fmt(
                "cli.doctor.stop-stray-services-with-shells",
                "Stop {count} stray service(s) with shells or agents inside? Their processes end.",
                &[("count", count_str.as_str())],
            )
        });
    let mut results = Vec::new();
    let mut lines = Vec::new();
    for (report, verdict) in &actions {
        let pid = report.process.pid;
        let (outcome, detail) = match verdict {
            Verdict::Keep => ("kept", "current".to_string()),
            Verdict::NeedsForce => {
                let inside = report.inside_text();
                (
                    "skipped",
                    crate::i18n::translate_fmt(
                        "cli.doctor.inside-force-to-stop",
                        "{inside}; --force to stop",
                        &[("inside", inside.as_str())],
                    ),
                )
            }
            Verdict::Stop if report.busy() && !forced_ok => (
                "skipped",
                crate::i18n::translate(
                    "cli.doctor.not-confirmed-pass-yes-with-force",
                    "not confirmed (pass --yes with --force)",
                ),
            ),
            Verdict::Stop if opts.dry_run => ("would_stop", String::new()),
            Verdict::Stop => match dragent_host::strays::stop(pid, opts.force) {
                Ok(()) => ("stopped", String::new()),
                Err(error) => ("failed", error),
            },
        };
        lines.push(format!(
            "{outcome}: {}{}",
            service_line(report),
            if detail.is_empty() {
                String::new()
            } else {
                format!(" — {detail}")
            }
        ));
        results.push(json!({
            "service": service_entry(report),
            "outcome": outcome,
            "detail": detail,
        }));
    }
    let kept = reports.len() - actions.len();
    if json {
        return Ok(serde_json::to_string_pretty(&json!({
            "dry_run": opts.dry_run,
            "services": reports.len(),
            "current_kept": kept,
            "strays": results,
        }))
        .unwrap_or_default());
    }
    let mut out = {
        let reports_str = reports.len().to_string();
        let kept_str = kept.to_string();
        let actions_str = actions.len().to_string();
        let dry_note = if opts.dry_run {
            crate::i18n::translate(
                "cli.doctor.dry-run-nothing-stopped",
                " (dry run: nothing stopped)",
            )
        } else {
            String::new()
        };
        match (reports.len() == 1, actions.len() == 1) {
            (true, true) => crate::i18n::translate_fmt(
                "cli.doctor.stray-summary-one-one",
                "{reports} Dragent service; {kept} current (never stopped), {actions} stray{dry}.\n",
                &[
                    ("reports", reports_str.as_str()),
                    ("kept", kept_str.as_str()),
                    ("actions", actions_str.as_str()),
                    ("dry", dry_note.as_str()),
                ],
            ),
            (true, false) => crate::i18n::translate_fmt(
                "cli.doctor.stray-summary-one-other",
                "{reports} Dragent service; {kept} current (never stopped), {actions} strays{dry}.\n",
                &[
                    ("reports", reports_str.as_str()),
                    ("kept", kept_str.as_str()),
                    ("actions", actions_str.as_str()),
                    ("dry", dry_note.as_str()),
                ],
            ),
            (false, true) => crate::i18n::translate_fmt(
                "cli.doctor.stray-summary-other-one",
                "{reports} Dragent services; {kept} current (never stopped), {actions} stray{dry}.\n",
                &[
                    ("reports", reports_str.as_str()),
                    ("kept", kept_str.as_str()),
                    ("actions", actions_str.as_str()),
                    ("dry", dry_note.as_str()),
                ],
            ),
            (false, false) => crate::i18n::translate_fmt(
                "cli.doctor.stray-summary-other-other",
                "{reports} Dragent services; {kept} current (never stopped), {actions} strays{dry}.\n",
                &[
                    ("reports", reports_str.as_str()),
                    ("kept", kept_str.as_str()),
                    ("actions", actions_str.as_str()),
                    ("dry", dry_note.as_str()),
                ],
            ),
        }
    };
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out.trim_end().to_string())
}

fn check_agents() -> Check {
    let installed = crate::workspace::detect_prompt_agents();
    let mut agents: Vec<Value> = crate::workspace::PromptAgent::ALL
        .into_iter()
        .filter(|agent| *agent != crate::workspace::PromptAgent::Dragent || crate::agent_offer::is_own(*agent))
        .map(|agent| {
            json!({
                "key": agent.command_key(),
                "name": agent.label(),
                "installed": crate::agent_offer::is_own(agent)
                    || installed.contains(&agent),
            })
        })
        .collect();
    agents.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    let launchable = agents
        .iter()
        .filter(|agent| agent["installed"].as_bool() == Some(true))
        .count();
    // Provider accounts: metadata only (no live sign-in probes; those can
    // take seconds each and may be interactive).
    let mut accounts: Vec<Value> = Vec::new();
    let mut broken: Vec<String> = Vec::new();
    match dragent_host::agent_accounts::Registry::load() {
        Ok(registry) => {
            for profile in &registry.profiles {
                let binding = registry.resolve(
                    &profile.provider,
                    None,
                    &dragent_host::agent_accounts::Selection::Profile(profile.id),
                );
                if let Err(error) = &binding {
                    broken.push(format!("{}: {error}", profile.label));
                }
                accounts.push(json!({
                    "id": profile.id,
                    "agent": profile.provider,
                    "name": profile.label,
                    "binding": binding.is_ok(),
                }));
            }
        }
        Err(error) => {
            let error_str = redact_text(&error);
            return fail(
                "agents",
                "accounts_unreadable",
                crate::i18n::translate(
                    "cli.doctor.provider-account-metadata-couldnt-be-read",
                    "Provider account metadata couldn't be read.",
                ),
                json!({ "installed": launchable, "reason": error_str }),
                &crate::i18n::translate(
                    "cli.doctor.check-the-account-store-is-readable",
                    "Check the account store is readable, then rerun `dragent doctor --check agents`.",
                ),
            );
        }
    }
    let evidence = json!({ "installed": launchable, "agents": agents, "accounts": accounts });
    if launchable == 0 {
        fail(
            "agents",
            "no_agents",
            crate::i18n::translate(
                "cli.doctor.no-agent-cli-is-installed",
                "No agent CLI is installed.",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.install-one-of-the-agents",
                "Install one of the agents (`dragent agents list` shows what this build starts), then rerun `dragent doctor --check agents`.",
            ),
        )
    } else if !broken.is_empty() {
        let count_str = broken.len().to_string();
        let summary = if broken.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.provider-account-binding-one",
                "{count} provider account binding fails closed.",
                &[("count", count_str.as_str())],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.provider-account-binding-other",
                "{count} provider account bindings fail closed.",
                &[("count", count_str.as_str())],
            )
        };
        warn(
            "agents",
            "account_binding_broken",
            summary,
            json!({ "installed": launchable, "agents": agents, "accounts": accounts, "broken": broken }),
            &crate::i18n::translate(
                "cli.doctor.rebind-with-dragent-agents-accounts-default",
                "Rebind with `dragent agents accounts default --agent KEY --account ID|system|inherit`, or remove the stale entry with `dragent agents accounts remove ID`; rerun `dragent doctor --check agents`.",
            ),
        )
    } else {
        let launchable_str = launchable.to_string();
        ok(
            "agents",
            "agents_ready",
            crate::i18n::translate_fmt(
                "cli.doctor.launchable-agent-clis-installed",
                "{launchable} agent CLIs installed; provider accounts resolve.",
                &[("launchable", launchable_str.as_str())],
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.nothing-to-do-a-missing-executable",
                "Nothing to do. A missing executable for one agent only matters when that agent should run: install it, then rerun this check.",
            ),
        )
    }
}

fn check_mcp() -> Check {
    let catalog = crate::integrations::bridge::catalog();
    let names: Vec<&str> = catalog
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    let evidence = json!({
        "tool_count": names.len(),
        "sample": names.iter().take(10).collect::<Vec<_>>(),
    });
    if names.is_empty() {
        fail(
            "mcp",
            "mcp_no_tools",
            crate::i18n::translate(
                "cli.doctor.dragent-mcp-lists-no-tools",
                "`dragent mcp` lists no tools.",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.check-dragent-integrations-list",
                "Check `dragent integrations list`; rerun `dragent doctor --check mcp`.",
            ),
        )
    } else {
        let count_str = names.len().to_string();
        ok(
            "mcp",
            "mcp_lists_tools",
            crate::i18n::translate_fmt(
                "cli.doctor.dragent-mcp-lists-count-tools",
                "`dragent mcp` lists {count} tools.",
                &[("count", count_str.as_str())],
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.nothing-to-do-a-failing-tool-call",
                "Nothing to do. A failing tool call is about that call's service or permission, not the transport: rerun the exact call, then check `integrations`.",
            ),
        )
    }
}

/// Read-only states of the installed copies of one bundled skill.
fn skill_state(
    skill: &'static dragent_host::agent_skills::BundledSkill,
    roots: &[PathBuf],
    record: &BTreeMap<String, String>,
) -> (&'static str, Option<String>) {
    let wanted = skill
        .files
        .iter()
        .find(|file| file.path == "SKILL.md")
        .map(|file| file.bytes);
    for root in roots {
        let path = root.join(skill.name).join("SKILL.md");
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if Some(bytes.as_slice()) == wanted {
            return ("current", Some(shorten(&path.display().to_string())));
        }
        let key = path.display().to_string();
        if record
            .get(&key)
            .is_some_and(|digest| *digest == hash(&bytes))
        {
            return ("stale", Some(shorten(&path.display().to_string())));
        }
        return ("customized", Some(shorten(&path.display().to_string())));
    }
    ("missing", None)
}

fn check_skills() -> Check {
    let enabled = super::agent_skill::enabled();
    let computer = super::agent_skill::computer_enabled();
    let root = dragent_host::agent_skills::bundle_root();
    let version_dir = root.join(dragent_host::agent_skills::BUNDLE_VERSION);
    let mut materialized = 0usize;
    for skill in dragent_host::agent_skills::BUNDLED_SKILLS {
        if version_dir.join(skill.name).join("SKILL.md").is_file() {
            materialized += 1;
        }
    }
    let total = dragent_host::agent_skills::BUNDLED_SKILLS.len();
    // Installed copies in external agents (read-only; never installs here).
    let home = dirs::home_dir().unwrap_or_default();
    let mut roots: Vec<_> = crate::agent::mcp_agent_sync::SyncAgent::ALL
        .into_iter()
        .map(|agent| super::agent_skill::agent_root(agent, &home))
        .collect();
    roots.sort();
    roots.dedup();
    let record: BTreeMap<String, String> =
        std::fs::read(dragent_paths::home().join("agent-skill.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| value.get("written").cloned())
            .and_then(|written| serde_json::from_value(written).ok())
            .unwrap_or_default();
    let mut skills: Vec<Value> = Vec::new();
    let mut stale = 0usize;
    for skill in dragent_host::agent_skills::BUNDLED_SKILLS {
        if skill.name == dragent_host::agent_skills::COMPUTER_SKILL_NAME && !computer {
            continue;
        }
        let (state, path) = skill_state(skill, &roots, &record);
        if state == "stale" {
            stale += 1;
        }
        skills.push(json!({ "name": skill.name, "state": state, "path": path }));
    }
    skills.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let evidence = json!({
        "skills_version": dragent_host::agent_skills::BUNDLE_VERSION,
        "shared_folders": enabled,
        "desktop_guidance": computer,
        "materialized": format!("{materialized}/{total}"),
        "skills": skills,
    });
    if !enabled {
        ok(
            "skills",
            "skills_off",
            crate::i18n::translate(
                "cli.doctor.no-dragent-skill-is-installed-for-other-agents",
                "No Dragent skill is installed for other agents; agents started from Dragent get them per launch.",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.nothing-to-do-to-use-one-outside-dragent",
                "Nothing to do. To use one outside Dragent, install it in Settings → Skills.",
            ),
        )
    } else if materialized < total {
        let materialized_str = materialized.to_string();
        let total_str = total.to_string();
        warn(
            "skills",
            "bundle_not_materialized",
            crate::i18n::translate_fmt(
                "cli.doctor.this-builds-skills-arent-fully-materialized",
                "This build's skills aren't fully materialized yet ({materialized}/{total}).",
                &[
                    ("materialized", materialized_str.as_str()),
                    ("total", total_str.as_str()),
                ],
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.open-dragent-once-it-materializes-the-bundle",
                "Open Dragent once (it materializes the bundle), then rerun `dragent doctor --check skills`.",
            ),
        )
    } else if stale > 0 {
        let stale_str = stale.to_string();
        let summary = if stale == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.installed-skill-lags-one",
                "{stale} installed skill lags this build; untouched files update on sync.",
                &[("stale", stale_str.as_str())],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.installed-skill-lags-other",
                "{stale} installed skills lag this build; untouched files update on sync.",
                &[("stale", stale_str.as_str())],
            )
        };
        warn(
            "skills",
            "skills_stale",
            summary,
            evidence,
            &crate::i18n::translate(
                "cli.doctor.customized-copies-stay-as-they-are",
                "Customized copies stay as they are (yours win). Untouched files update with a newer Dragent; compare with the bundled copy, then rerun `dragent doctor --check skills`.",
            ),
        )
    } else {
        ok(
            "skills",
            "skills_current",
            crate::i18n::translate(
                "cli.doctor.bundled-skills-materialized",
                "Bundled skills materialized; installed copies current or customized.",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.nothing-to-do-a-customized-copy-is-yours",
                "Nothing to do. A customized copy is yours as a whole: compare it with the bundled one before blaming the build.",
            ),
        )
    }
}

fn check_desktop() -> Check {
    let os = std::env::consts::OS;
    if !matches!(os, "macos" | "windows" | "linux") {
        let os_str = os.to_string();
        return skipped(
            "desktop",
            "desktop_unsupported",
            crate::i18n::translate_fmt(
                "cli.doctor.desktop-control-isnt-supported-on-os",
                "Desktop control isn't supported on {os}.",
                &[("os", os_str.as_str())],
            ),
            &crate::i18n::translate(
                "cli.doctor.nothing-to-check-on-this-platform",
                "Nothing to check on this platform.",
            ),
        );
    }
    // Preflight: the exact request shape the backend validates, without
    // contacting the app. A rejection here is a build problem, not a permission one.
    if let Err(error) = dragent_computer::Request::from_tool("permissions", &json!({})) {
        let error_str = redact_text(&error);
        return fail(
            "desktop",
            "desktop_preflight_failed",
            crate::i18n::translate(
                "cli.doctor.the-permissions-check-itself-doesnt-validate",
                "The permissions check itself doesn't validate.",
            ),
            json!({ "os": os, "reason": error_str }),
            &crate::i18n::translate(
                "cli.doctor.update-dragent-then-rerun-desktop",
                "Update Dragent, then rerun `dragent doctor --check desktop`.",
            ),
        );
    }
    if !app_running_readonly() {
        return fail(
            "desktop",
            "app_not_open",
            crate::i18n::translate(
                "cli.doctor.desktop-permissions-need-the-app-which-isnt-open",
                "Desktop permissions need the app, which isn't open.",
            ),
            json!({ "os": os, "preflight": "valid" }),
            &crate::i18n::translate(
                "cli.doctor.dragent-open-path-starts-it-desktop",
                "`dragent open PATH` starts it (desktop control must also be enabled in Settings, by the person), then rerun `dragent doctor --check desktop`.",
            ),
        );
    }
    let request = super::requests::Request::ComputerTool {
        pane: crate::integrations::policy::helper_pane(),
        terminal: std::env::var("DRAGENT_HOST_TERMINAL_ID")
            .ok()
            .filter(|id| !id.is_empty()),
        tool: "permissions".into(),
        arguments: json!({}),
    };
    match super::ask_app_within(request, Some(Duration::from_secs(8))) {
        Ok(Some(response)) => ok(
            "desktop",
            "desktop_permissions",
            crate::i18n::translate(
                "cli.doctor.desktop-permissions-answered",
                "Desktop permissions answered.",
            ),
            json!({ "os": os, "answer": response.data }),
            &crate::i18n::translate(
                "cli.doctor.when-an-action-is-refused-read-the-refusals-code",
                "When an action is refused, read the refusal's code (`dragent capabilities --json` lists computer codes); only the person grants OS permissions.",
            ),
        ),
        Ok(None) => fail(
            "desktop",
            "no_answer",
            crate::i18n::translate(
                "cli.doctor.desktop-permissions-didnt-answer-in-time",
                "Desktop permissions didn't answer in time.",
            ),
            json!({ "os": os }),
            &crate::i18n::translate(
                "cli.doctor.rerun-dragent-doctor-check-desktop-if-it-persists",
                "Rerun `dragent doctor --check desktop`; if it persists, the app's window may be stuck (see the `hangs` check).",
            ),
        ),
        Err(error) => {
            let failure = Failure::from_error(&error);
            let code_str = failure.code.to_string();
            fail(
                "desktop",
                "desktop_unavailable",
                crate::i18n::translate_fmt(
                    "cli.doctor.desktop-permissions-couldnt-be-read-code",
                    "Desktop permissions couldn't be read ({code}).",
                    &[("code", code_str.as_str())],
                ),
                json!({ "os": os, "code": failure.code }),
                &crate::i18n::translate(
                    "cli.doctor.open-dragent-with-desktop-control-enabled",
                    "Open Dragent with desktop control enabled in Settings, then rerun `dragent doctor --check desktop`.",
                ),
            )
        }
    }
}

fn check_browser() -> Check {
    if !app_running_readonly() {
        return fail(
            "browser",
            "app_not_open",
            crate::i18n::translate(
                "cli.doctor.the-browser-pane-needs-the-app-which-isnt-open",
                "The browser pane needs the app, which isn't open.",
            ),
            json!({ "reachable": false }),
            &crate::i18n::translate(
                "cli.doctor.dragent-open-path-starts-it-then-rerun-browser",
                "`dragent open PATH` starts it, then rerun `dragent doctor --check browser` from a Dragent terminal.",
            ),
        );
    }
    if std::env::var("DRAGENT_HOST_TERMINAL_ID")
        .ok()
        .filter(|id| !id.is_empty())
        .is_none()
    {
        return fail(
            "browser",
            "no_calling_pane",
            crate::i18n::translate(
                "cli.doctor.this-terminal-doesnt-belong-to-a-dragent-workspace",
                "This terminal doesn't belong to a Dragent workspace, so there is no browser pane of yours.",
            ),
            json!({ "reachable": false }),
            &crate::i18n::translate(
                "cli.doctor.run-this-from-a-dragent-terminal",
                "Run this from a Dragent terminal (one whose environment names its pane), then rerun `dragent doctor --check browser`.",
            ),
        );
    }
    let request = super::requests::Request::BrowserTool {
        pane: crate::integrations::policy::helper_pane(),
        terminal: std::env::var("DRAGENT_HOST_TERMINAL_ID")
            .ok()
            .filter(|id| !id.is_empty()),
        tool: "status".into(),
        arguments: json!({}),
    };
    match super::ask_app_within(request, Some(Duration::from_secs(8))) {
        Ok(Some(response)) => {
            let output = response
                .data
                .as_ref()
                .and_then(|data| data["output"].as_str())
                .unwrap_or_default();
            let (short, _) = bound_text(output, 500);
            ok(
                "browser",
                "browser_reachable",
                crate::i18n::translate(
                    "cli.doctor.the-browser-pane-control-answered",
                    "The browser pane control answered.",
                ),
                json!({ "reachable": true, "status": short }),
                &crate::i18n::translate(
                    "cli.doctor.nothing-to-do-a-failing-page",
                    "Nothing to do. A failing page is about its server or address, not the pane: rerun the exact `dragent browser` command.",
                ),
            )
        }
        Ok(None) => fail(
            "browser",
            "no_answer",
            crate::i18n::translate(
                "cli.doctor.the-browser-pane-didnt-answer-in-time",
                "The browser pane didn't answer in time.",
            ),
            json!({ "reachable": false }),
            &crate::i18n::translate(
                "cli.doctor.rerun-dragent-doctor-check-browser-if-it-persists",
                "Rerun `dragent doctor --check browser`; if it persists, the app's window may be stuck (see the `hangs` check).",
            ),
        ),
        Err(error) => {
            let failure = Failure::from_error(&error);
            let code_str = failure.code.to_string();
            fail(
                "browser",
                "browser_unavailable",
                crate::i18n::translate_fmt(
                    "cli.doctor.the-browser-pane-couldnt-be-reached-code",
                    "The browser pane couldn't be reached ({code}).",
                    &[("code", code_str.as_str())],
                ),
                json!({ "reachable": false, "code": failure.code }),
                &crate::i18n::translate(
                    "cli.doctor.rerun-from-a-dragent-terminal-while-the-app-is-open",
                    "Rerun from a Dragent terminal while the app is open: `dragent doctor --check browser`.",
                ),
            )
        }
    }
}

fn check_automations(project: Option<&Path>) -> Check {
    let path = dragent_paths::organisation_dir().join("automations.sqlite");
    if !path.exists() {
        return ok(
            "automations",
            "no_automations",
            crate::i18n::translate(
                "cli.doctor.no-automations-are-defined",
                "No automations are defined.",
            ),
            json!({ "count": 0, "project": project.map(|path| shorten(&path.display().to_string())) }),
            &crate::i18n::translate("cli.doctor.nothing-to-do-5", "Nothing to do."),
        );
    }
    let store = match dragent_automations::Store::open(&path) {
        Ok(store) => store,
        Err(error) => {
            let error_str = redact_text(&format!("{error:#}"));
            return fail(
                "automations",
                "store_unreadable",
                crate::i18n::translate(
                    "cli.doctor.the-automation-store-couldnt-be-read",
                    "The automation store couldn't be read.",
                ),
                json!({ "reason": error_str }),
                &crate::i18n::translate(
                    "cli.doctor.check-the-store-file-is-readable-automations",
                    "Check the store file is readable, then rerun `dragent doctor --check automations`.",
                ),
            );
        }
    };
    let mut automations = match store.list_automations() {
        Ok(automations) => automations,
        Err(error) => {
            let error_str = redact_text(&format!("{error:#}"));
            return fail(
                "automations",
                "store_unreadable",
                crate::i18n::translate(
                    "cli.doctor.automations-couldnt-be-listed",
                    "Automations couldn't be listed.",
                ),
                json!({ "reason": error_str }),
                &crate::i18n::translate(
                    "cli.doctor.check-the-store-file-is-readable-automations-2",
                    "Check the store file is readable, then rerun `dragent doctor --check automations`.",
                ),
            );
        }
    };
    automations.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(wanted) = project {
        automations.retain(|automation| {
            !automation.is_session() && automation.project_root.as_path() == wanted
        });
    }
    let latest = store.latest_runs().unwrap_or_default();
    let mut failed: Vec<Value> = Vec::new();
    for automation in &automations {
        if let Some(run) = latest.get(&automation.id) {
            if run.status.as_str() == "failed" {
                failed.push(json!({
                    "automation": automation.name,
                    "run": run.id,
                    "at_ms": run.display_time_ms().or(run.result_at_ms()),
                    "error": run.error.as_ref().map(|error| json!({
                        "step": match error.step {
                            dragent_automations::RunStep::Queue => "queue",
                            dragent_automations::RunStep::Workspace => "workspace",
                            dragent_automations::RunStep::Agent => "agent",
                            dragent_automations::RunStep::Run => "run",
                        },
                        "code": error.code,
                        "message": error.message,
                    })),
                }));
            }
        }
    }
    let enabled = automations
        .iter()
        .filter(|automation| automation.enabled)
        .count();
    let scheduler = if app_running_readonly() {
        "running"
    } else {
        "idle (app closed)"
    };
    let evidence = json!({
        "count": automations.len(),
        "enabled": enabled,
        "scheduler": scheduler,
        "failed_runs": failed,
        "project": project.map(|path| shorten(&path.display().to_string())),
    });
    if !failed.is_empty() {
        let count_str = failed.len().to_string();
        let summary = if failed.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.automation-run-failed-last-one",
                "{count} automation run failed last.",
                &[("count", count_str.as_str())],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.automation-run-failed-last-other",
                "{count} automation runs failed last.",
                &[("count", count_str.as_str())],
            )
        };
        warn(
            "automations",
            "run_failed",
            summary,
            evidence,
            &crate::i18n::translate(
                "cli.doctor.read-the-run-with-dragent-automations-runs-id",
                "Read the run with `dragent automations runs ID --limit 1`, fix what its error names, and let the schedule (or `dragent automations run ID`) try again; rerun `dragent doctor --check automations`.",
            ),
        )
    } else {
        let count_str = automations.len().to_string();
        let enabled_str = enabled.to_string();
        let scheduler_str = scheduler.to_string();
        let summary = if automations.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.automation-count-enabled-scheduler-one",
                "{count} automation ({enabled} enabled); scheduler {scheduler}; no failing last runs.",
                &[
                    ("count", count_str.as_str()),
                    ("enabled", enabled_str.as_str()),
                    ("scheduler", scheduler_str.as_str()),
                ],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.automation-count-enabled-scheduler-other",
                "{count} automations ({enabled} enabled); scheduler {scheduler}; no failing last runs.",
                &[
                    ("count", count_str.as_str()),
                    ("enabled", enabled_str.as_str()),
                    ("scheduler", scheduler_str.as_str()),
                ],
            )
        };
        ok(
            "automations",
            "automations_ok",
            summary,
            evidence,
            &crate::i18n::translate(
                "cli.doctor.nothing-to-do-an-automation-that-never-runs",
                "Nothing to do. An automation that never runs while the app is closed is expected: the scheduler lives in the app.",
            ),
        )
    }
}

/// Which machine these checks ran on, and each remote machine's state as
/// the open app knows it. Read only: never connects anything.
fn check_machines() -> Check {
    let here = dragent_host::scope::this_machine();
    let registry = match dragent_host::machine_registry::MachineRegistry::load() {
        Ok(registry) => registry,
        Err(error) => {
            let error_str = redact_text(&error);
            return fail(
                "machines",
                "machines_unreadable",
                crate::i18n::translate(
                    "cli.doctor.the-list-of-remote-machines-couldnt-be-read",
                    "The list of remote machines couldn't be read.",
                ),
                json!({ "this_computer": here, "reason": error_str }),
                &crate::i18n::translate(
                    "cli.doctor.check-the-machines-file-is-readable",
                    "Check the machines file is readable (Settings → Machines lists them), then rerun `dragent doctor --check machines`.",
                ),
            );
        }
    };
    if registry.machines.is_empty() {
        return ok(
            "machines",
            "local_only",
            crate::i18n::translate(
                "cli.doctor.every-check-ran-on-this-computer-no-remote-machines",
                "Every check ran on this computer; no remote machines are added.",
            ),
            json!({ "this_computer": here }),
            &crate::i18n::translate("cli.doctor.nothing-to-do-6", "Nothing to do."),
        );
    }
    let live = app_running_readonly()
        .then(|| {
            super::ask_app_within(
                super::requests::Request::Machines,
                Some(Duration::from_secs(5)),
            )
            .ok()
            .flatten()
        })
        .flatten()
        .and_then(|response| response.data)
        .and_then(|data| data["machines"].as_array().cloned());
    let Some(live) = live else {
        let count_str = registry.machines.len().to_string();
        let summary = if registry.machines.len() == 1 {
            crate::i18n::translate_fmt(
                "cli.doctor.remote-machine-added-one",
                "{count} remote machine added; whether they're connected is known only to the open app.",
                &[("count", count_str.as_str())],
            )
        } else {
            crate::i18n::translate_fmt(
                "cli.doctor.remote-machine-added-other",
                "{count} remote machines added; whether they're connected is known only to the open app.",
                &[("count", count_str.as_str())],
            )
        };
        return skipped(
            "machines",
            "app_not_open",
            summary,
            &crate::i18n::translate(
                "cli.doctor.open-dragent-then-rerun-machines",
                "Open Dragent, then rerun `dragent doctor --check machines`.",
            ),
        );
    };
    let rows: Vec<Value> = registry
        .machines
        .iter()
        .map(|machine| {
            let state = live.iter().find(|row| row["id"] == machine.id.as_str());
            json!({
                "name": machine.name(),
                "id": machine.id,
                "status": state.and_then(|row| row["status"].as_str()).unwrap_or("unknown"),
                "error": state.and_then(|row| row["error"].as_str()).map(redact_text),
            })
        })
        .collect();
    let failing: Vec<String> = rows
        .iter()
        .filter(|row| row["status"] == "error")
        .filter_map(|row| row["name"].as_str().map(str::to_string))
        .collect();
    let evidence = json!({ "this_computer": here, "remote": rows });
    if failing.is_empty() {
        ok(
            "machines",
            "machines_known",
            crate::i18n::translate(
                "cli.doctor.checks-ran-on-this-computer-remote-machines",
                "Checks ran on this computer; remote machines are listed with their state.",
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.a-remote-projects-terminals-files-and-git",
                "A remote project's terminals, files and git run on its machine: when one fails, check that machine here first.",
            ),
        )
    } else {
        let failing_list = failing.join(", ");
        warn(
            "machines",
            "machine_connection_issue",
            crate::i18n::translate_fmt(
                "cli.doctor.a-remote-machine-has-a-connection-issue-failing",
                "A remote machine has a connection issue: {failing}.",
                &[("failing", failing_list.as_str())],
            ),
            evidence,
            &crate::i18n::translate(
                "cli.doctor.reconnect-it-in-settings-machines",
                "Reconnect it in Settings → Machines (the person's step; Dragent never reconnects a machine on its own), then repeat what failed.",
            ),
        )
    }
}

fn check_hangs() -> Check {
    let dir = dragent_paths::home().join("logs");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return ok(
            "hangs",
            "no_hang_reports",
            crate::i18n::translate(
                "cli.doctor.no-freeze-reports-exist",
                "No freeze reports exist.",
            ),
            json!({ "count": 0 }),
            &crate::i18n::translate("cli.doctor.nothing-to-do-7", "Nothing to do."),
        );
    };
    let mut newest: Option<(String, i64)> = None;
    let mut count = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("hang-") || !name.ends_with(".txt") {
            continue;
        }
        count += 1;
        let at_ms = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|age| age.as_millis() as i64)
            .unwrap_or(0);
        if newest.as_ref().is_none_or(|(_, at)| at_ms >= *at) {
            newest = Some((dir.join(&name).display().to_string(), at_ms));
        }
    }
    match newest {
        None => ok(
            "hangs",
            "no_hang_reports",
            crate::i18n::translate(
                "cli.doctor.no-freeze-reports-exist-2",
                "No freeze reports exist.",
            ),
            json!({ "count": 0 }),
            &crate::i18n::translate("cli.doctor.nothing-to-do-8", "Nothing to do."),
        ),
        Some((path, at_ms)) => {
            let count_str = count.to_string();
            let summary = if count == 1 {
                crate::i18n::translate_fmt(
                    "cli.doctor.freeze-report-one",
                    "{count} freeze report; newest noted.",
                    &[("count", count_str.as_str())],
                )
            } else {
                crate::i18n::translate_fmt(
                    "cli.doctor.freeze-report-other",
                    "{count} freeze reports; newest noted.",
                    &[("count", count_str.as_str())],
                )
            };
            ok(
                "hangs",
                "hang_reported",
                summary,
                json!({ "count": count, "newest": shorten(&path), "at_ms": at_ms }),
                &crate::i18n::translate(
                    "cli.doctor.only-paths-and-timestamps-are-shown-here",
                    "Only paths and timestamps are shown here. If the freeze repeats, sample the app while it is stuck and attach the newest report to feedback (`dragent feedback --draft` first).",
                ),
            )
        }
    }
}

/// Shorten to `max` characters, reporting whether anything was cut.
fn bound_text(text: &str, max: usize) -> (String, bool) {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return (text.to_string(), false);
    }
    let mut short: String = chars.into_iter().take(max).collect();
    short.push('…');
    (short, true)
}

fn overall(checks: &[Check]) -> &'static str {
    if checks.iter().any(|check| check.status == "fail") {
        "partial"
    } else {
        "ok"
    }
}

pub fn run(args: &[String]) -> Result<String, String> {
    let opts = parse(args)?;
    if opts.help {
        return Ok(help_text());
    }
    // JSON for agents unless the caller asked for text; `--quiet` prints ids.
    let json = opts.json || (!opts.text && !opts.quiet && agent_environment());
    if opts.stop_strays {
        return stop_strays(&opts, json);
    }
    if opts.clear_build_cache {
        return clear_build_cache(&opts, json);
    }
    let wanted = |id: &str| {
        opts.checks
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|wanted| wanted == id))
    };
    let mut checks: Vec<Check> = Vec::new();
    // Each check is independent: one failing (or panicking, which can't
    // happen: every check returns) never stops the others.
    if wanted("launcher") {
        checks.push(check_launcher());
    }
    if wanted("app") {
        checks.push(check_app());
    }
    if wanted("signin") {
        checks.push(check_signin(opts.project.as_deref()));
    }
    if wanted("host") {
        checks.push(check_host());
    }
    if wanted("agents") {
        checks.push(check_agents());
    }
    if wanted("mcp") {
        checks.push(check_mcp());
    }
    if wanted("skills") {
        checks.push(check_skills());
    }
    if wanted("desktop") {
        checks.push(check_desktop());
    }
    if wanted("browser") {
        checks.push(check_browser());
    }
    if wanted("automations") {
        checks.push(check_automations(opts.project.as_deref()));
    }
    if wanted("hangs") {
        checks.push(check_hangs());
    }
    if wanted("builds") {
        checks.push(check_builds());
    }
    if wanted("machines") {
        checks.push(check_machines());
    }
    if wanted("services") {
        checks.push(check_services());
    }
    let report = build_report(&checks, &opts);
    Ok(render(&report, &checks, &opts, json))
}

fn build_report(checks: &[Check], opts: &Opts) -> Value {
    let failing: Vec<&str> = checks
        .iter()
        .filter(|check| check.status == "fail")
        .map(|check| check.id)
        .collect();
    json!({
        "status": overall(checks),
        "generated_at_ms": now_ms(),
        "cli_version": env!("CARGO_PKG_VERSION"),
        "project": opts.project.as_ref().map(|path| shorten(&path.display().to_string())),
        "checks": checks.iter().map(Check::entry).collect::<Vec<_>>(),
        "failing": failing,
    })
}

fn render(report: &Value, checks: &[Check], opts: &Opts, json: bool) -> String {
    if opts.quiet {
        return report["failing"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    if json {
        return serde_json::to_string_pretty(report).unwrap_or_default();
    }
    render_text(report, checks)
}

fn render_text(report: &Value, checks: &[Check]) -> String {
    let status_str = report["status"].as_str().unwrap_or("ok").to_string();
    let count_str = checks.len().to_string();
    let mut out = if checks.len() == 1 {
        crate::i18n::translate_fmt(
            "cli.doctor.doctor-status-check-count-one",
            "Doctor · {status} · {count} check\n",
            &[
                ("status", status_str.as_str()),
                ("count", count_str.as_str()),
            ],
        )
    } else {
        crate::i18n::translate_fmt(
            "cli.doctor.doctor-status-check-count-other",
            "Doctor · {status} · {count} checks\n",
            &[
                ("status", status_str.as_str()),
                ("count", count_str.as_str()),
            ],
        )
    };
    for check in checks {
        let status = check.status.to_string();
        let id = check.id.to_string();
        let summary = check.summary.to_string();
        let next = check.next.to_string();
        out.push_str(&crate::i18n::translate_fmt(
            "cli.doctor.check-status-id-summary-next",
            "[{status}] {id}: {summary}\n  {next}\n",
            &[
                ("status", status.as_str()),
                ("id", id.as_str()),
                ("summary", summary.as_str()),
                ("next", next.as_str()),
            ],
        ));
    }
    let failing: Vec<&str> = checks
        .iter()
        .filter(|check| check.status == "fail")
        .map(|check| check.id)
        .collect();
    if !failing.is_empty() {
        let failing_list = failing.join(", ");
        out.push_str(&crate::i18n::translate_fmt(
            "cli.doctor.failing-failing",
            "Failing: {failing}\n",
            &[("failing", failing_list.as_str())],
        ));
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(
        pid: u32,
        kind: dragent_host::strays::ServiceKind,
        folder: &Path,
        record: Option<u32>,
        inside: usize,
    ) -> dragent_host::strays::ServiceReport {
        let record_path = folder.join(match kind {
            dragent_host::strays::ServiceKind::Host => "host-v1.json",
            dragent_host::strays::ServiceKind::Terminal => "pty-daemon.json",
        });
        if let Some(named) = record {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(&record_path, format!("{{\"pid\":{named}}}")).unwrap();
        }
        dragent_host::strays::report(dragent_host::strays::ServiceProcess {
            pid,
            kind,
            exe: None,
            started_at_unix: 0,
            organisation: "local".into(),
            candidates: vec![dragent_host::strays::Candidate {
                data_dir: folder.to_path_buf(),
                record: record_path,
            }],
            token: None,
            inside: (0..inside)
                .map(|i| dragent_host::strays::Inner {
                    pid: 900 + i as u32,
                    what: "zsh → claude".into(),
                })
                .collect(),
            terminals: Some(inside),
            own_dir: None,
            edition: "unknown",
            unjudgeable: None,
        })
    }

    #[test]
    fn stop_strays_never_touches_current_services_and_forces_busy_ones_only_on_request() {
        use dragent_host::strays::{ServiceKind, Verdict};
        let base = std::env::temp_dir().join(format!("doctor-strays-{}", uuid::Uuid::new_v4()));
        let live = base.join("live");
        let reports = vec![
            // The live folder's record names it: current.
            service(10, ServiceKind::Host, &live, Some(10), 0),
            service(11, ServiceKind::Terminal, &live.join("t"), Some(11), 2),
            // Replaced by pid 10, empty: stops without --force.
            service(12, ServiceKind::Host, &live, None, 0),
            // Data folder gone, two shells inside: needs --force.
            service(13, ServiceKind::Terminal, &base.join("deleted"), None, 2),
        ];
        let actions = |force| {
            stray_actions(&reports, force)
                .into_iter()
                .map(|(report, verdict)| (report.process.pid, verdict))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            actions(false),
            [(12, Verdict::Stop), (13, Verdict::NeedsForce)]
        );
        assert_eq!(actions(true), [(12, Verdict::Stop), (13, Verdict::Stop)]);
        let line = service_line(&reports[3]);
        assert!(line.contains("STRAY (its data folder is gone)"), "{line}");
        assert!(line.contains("2 inside: zsh → claude"), "{line}");
        let entry = service_entry(&reports[0]);
        assert_eq!(entry["stray"], json!(false));
        assert_eq!(entry["reachable"], json!(true));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn stop_strays_options_only_go_with_it() {
        assert!(parse(&args(&["--force"])).is_err());
        assert!(parse(&args(&["--dry-run"])).is_err());
        let opts = parse(&args(&["--stop-strays", "--dry-run", "--force", "--yes"])).unwrap();
        assert!(opts.stop_strays && opts.dry_run && opts.force && opts.yes);
    }

    #[test]
    fn clear_build_cache_parses_and_conflicts_with_stop_strays() {
        assert!(
            parse(&args(&["--clear-build-cache"]))
                .unwrap()
                .clear_build_cache
        );
        let opts = parse(&args(&["--clear-build-cache", "--dry-run"])).unwrap();
        assert!(opts.clear_build_cache && opts.dry_run);
        assert!(parse(&args(&["--clear-build-cache", "--stop-strays"])).is_err());
        // The new check is a known id.
        assert!(
            parse(&args(&["--check", "builds"])).unwrap().checks
                == Some(vec!["builds".to_string()])
        );
    }

    #[test]
    fn build_cache_survey_counts_bytes_and_clear_dry_run_removes_nothing() {
        let root = std::env::temp_dir().join(format!("doctor-builds-{}", uuid::Uuid::new_v4()));
        let repo = root
            .join("demo-12345678")
            .join("worktrees")
            .join("wt-1")
            .join("target");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("blob"), vec![7u8; 3000]).unwrap();
        let surveyed = survey_build_cache(&root);
        assert_eq!(surveyed.len(), 1);
        assert_eq!(surveyed[0].name, "demo-12345678");
        assert!(surveyed[0].bytes >= 3000, "{}", surveyed[0].bytes);
        assert!(surveyed[0].newest_write.is_some());
        assert_eq!(walk_cache(&root).0, surveyed[0].bytes);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    fn passing(id: &'static str) -> Check {
        ok(
            id,
            "fine",
            format!("{id} is fine"),
            json!({}),
            "Nothing to do.",
        )
    }

    fn failing(id: &'static str) -> Check {
        fail(
            id,
            "broken",
            format!("{id} is broken"),
            json!({}),
            "Fix it.",
        )
    }

    #[test]
    fn one_failing_check_yields_partial_with_the_others_intact() {
        let checks = vec![passing("app"), failing("host"), passing("mcp")];
        let opts = Opts::default();
        let report = build_report(&checks, &opts);
        assert_eq!(report["status"], "partial");
        assert_eq!(report["failing"], json!(["host"]));
        assert_eq!(report["checks"].as_array().unwrap().len(), 3);
        assert_eq!(report["checks"][0]["status"], "ok");
        assert_eq!(report["checks"][1]["status"], "fail");
        assert_eq!(report["checks"][2]["status"], "ok");

        let all_ok = vec![passing("app"), passing("host")];
        assert_eq!(build_report(&all_ok, &opts)["status"], "ok");
        assert!(build_report(&all_ok, &opts)["failing"]
            .as_array()
            .unwrap()
            .is_empty());

        // Skips and warnings never hide a failure, and alone stay `ok`.
        let mixed = vec![
            passing("app"),
            skipped(
                "desktop",
                "desktop_unsupported",
                "not here".into(),
                "Nothing.",
            ),
            warn(
                "automations",
                "run_failed",
                "a run failed".into(),
                json!({}),
                "Look.",
            ),
        ];
        assert_eq!(build_report(&mixed, &opts)["status"], "ok");
    }

    #[test]
    fn evidence_redacts_secrets_and_shortens_home_paths() {
        let home = dragent_paths::home().display().to_string();
        let evidence = json!({
            "path": format!("{home}/bin/dragent"),
            "detail": "login with api_key=sk-abcdef1234567890 failed",
            "bearer": "Bearer abcdefghijklmnop",
            "id": "6f1c2d3e-0000-4000-8000-000000000001",
        });
        let check = ok(
            "launcher",
            "launcher_current",
            "fine".into(),
            evidence,
            "Nothing.",
        );
        let text = serde_json::to_string(&check.entry()).unwrap();
        assert!(!text.contains("sk-abcdef"), "{text}");
        assert!(!text.contains("abcdefghijklmnop"), "{text}");
        assert!(!text.contains(&home), "{text}");
        assert!(text.contains('~'), "{text}");
        assert!(text.contains("[redacted]"), "{text}");
        // Operation ids survive redaction.
        assert!(
            text.contains("6f1c2d3e-0000-4000-8000-000000000001"),
            "{text}"
        );
    }

    #[test]
    fn check_filtering_runs_only_some_and_rejects_unknown_ids() {
        let opts = parse(&args(&["--check", "app,host"])).unwrap();
        assert_eq!(
            opts.checks,
            Some(vec!["app".to_string(), "host".to_string()])
        );
        let opts = parse(&args(&["--check=launcher"])).unwrap();
        assert_eq!(opts.checks, Some(vec!["launcher".to_string()]));
        let error = parse(&args(&["--check", "frobnicate"])).unwrap_err();
        let failure = Failure::from_error(&error);
        assert_eq!(
            (failure.status, failure.code.as_str()),
            (Status::InvalidInput, "usage")
        );
        let error = parse(&args(&["--check", ""])).unwrap_err();
        assert!(error.contains("--check needs at least one"), "{error}");
        let opts = parse(&args(&["--project", "/tmp", "--json"])).unwrap();
        assert!(opts.project.is_some() && opts.json);
    }

    #[test]
    fn a_skipped_check_carries_its_reason() {
        let check = skipped(
            "desktop",
            "desktop_unsupported",
            "not on this OS".into(),
            "Nothing.",
        );
        assert_eq!(check.status, "skipped");
        assert_eq!(check.entry()["code"], "desktop_unsupported");
        let report = build_report(&[check], &Opts::default());
        assert_eq!(report["status"], "ok");
        assert!(report["failing"].as_array().unwrap().is_empty());
    }

    #[test]
    fn help_and_launcher_hints_point_at_this_editions_bin() {
        let dir = shorten(&crate::cli::user_bin_dir().display().to_string());
        let launcher = edition_launcher_hint();
        assert!(launcher.starts_with(&dir), "{launcher} vs {dir}");
        assert!(help_text().contains(&dir), "{}", help_text());
        // Never point at the other edition's folder.
        for other in ["~/.dragent/bin", "~/.dragent-dev/bin"] {
            if other != dir {
                assert!(!help_text().contains(other), "{}", help_text());
                assert!(!launcher.contains(other), "{launcher}");
            }
        }
    }

    #[test]
    fn launcher_scripts_resolve_to_their_target() {
        assert_eq!(
            launcher_target("#!/bin/sh\nexec '/Applications/Dragent/dragent' '--dragent-organisation=o' --dragent-cli \"$@\"\n"),
            Some("/Applications/Dragent/dragent".to_string())
        );
        assert_eq!(
            launcher_target(
                "@echo off\r\n\"C:\\Program Files\\Dragent\\dragent.exe\" --dragent-cli %*\r\n"
            ),
            Some("C:\\Program Files\\Dragent\\dragent.exe".to_string())
        );
        assert_eq!(launcher_target("nothing to run here"), None);
    }

    #[test]
    fn quiet_lists_only_failing_checks() {
        let checks = vec![passing("app"), failing("host")];
        let mut opts = Opts::default();
        opts.quiet = true;
        let report = build_report(&checks, &opts);
        assert_eq!(render(&report, &checks, &opts, false), "host");
        let ok_checks = vec![passing("app")];
        let ok_report = build_report(&ok_checks, &opts);
        assert_eq!(render(&ok_report, &ok_checks, &opts, false), "");
    }
}
