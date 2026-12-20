//! Local MCP gateway: Dragent signs in to each MCP server once and keeps the
//! token; other coding agents get a loopback address and a per-session bearer
//! instead of the server's own credentials.
//!
//! The gateway runs in the Dragent Host daemon ([`start_background`]), the
//! process that keeps running while terminal agents work. It writes
//! `mcp-gateway.json` (0600) beside the host endpoint so the app and the CLI
//! can find it, reusing the previous port and token from
//! `mcp-gateway-state.json` across restarts: agents' configs keep working
//! until the person rotates the key. Agent configs are written by
//! [`crate::mcp_sync`] from that file.
//!
//! Everything stays on this machine: the gateway binds 127.0.0.1, refuses
//! non-loopback peers, validates `Host`/`Origin`, and requires its bearer.

// The HTTP-serving half is native-only; the shared types above it aren't.
#![cfg_attr(target_family = "wasm", allow(dead_code))]

#[cfg(not(target_family = "wasm"))]
mod http;
#[cfg(not(target_family = "wasm"))]
mod token;
#[cfg(not(target_family = "wasm"))]
mod upstream;

#[cfg(all(test, not(target_family = "wasm")))]
mod tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mcp_config::McpServerEntry;

pub const ENDPOINT_FILENAME: &str = "mcp-gateway.json";
pub const STATE_FILENAME: &str = "mcp-gateway-state.json";
pub const PREFS_FILENAME: &str = "mcp-gateway-prefs.json";

// ── Endpoint ─────────────────────────────────────────────────────────────────

/// What the daemon publishes so agents' configs can point at the gateway.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayEndpoint {
    #[serde(default = "first_version")]
    pub version: u32,
    /// `http://127.0.0.1:<port>`
    pub url: String,
    /// The bearer every agent entry of this gateway session carries.
    pub token: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub started_at_unix_ms: u64,
}

fn first_version() -> u32 {
    1
}

/// Beside `host-v1.json`, in the organisation folder.
pub fn endpoint_path() -> PathBuf {
    dragent_paths::organisation_dir().join(ENDPOINT_FILENAME)
}

pub fn read_endpoint() -> Option<GatewayEndpoint> {
    read_endpoint_at(&endpoint_path())
}

pub fn read_endpoint_at(path: &Path) -> Option<GatewayEndpoint> {
    let text = std::fs::read_to_string(path).ok()?;
    let endpoint: GatewayEndpoint = serde_json::from_str(&text).ok()?;
    (!endpoint.url.is_empty() && !endpoint.token.is_empty()).then_some(endpoint)
}

/// The gateway this machine's agents can use right now: the setting is on,
/// an endpoint file exists and something answers there. A stale file from a
/// stopped daemon counts as none, so a sync falls back to direct entries.
#[cfg(not(target_family = "wasm"))]
pub fn live_endpoint() -> Option<GatewayEndpoint> {
    if !sign_in_once() {
        return None;
    }
    let endpoint = read_endpoint()?;
    let address = endpoint.url.strip_prefix("http://")?.parse().ok()?;
    std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_millis(250)).ok()?;
    Some(endpoint)
}

pub fn write_endpoint_at(path: &Path, endpoint: &GatewayEndpoint) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    serde_json::to_writer(&mut file, endpoint).map_err(std::io::Error::other)?;
    file.write_all(b"\n")?;
    drop(file);
    std::fs::rename(&temporary, path)
}

/// Remove the endpoint file only when it still describes `token`: never a
/// successor's.
pub fn remove_owned_endpoint_at(path: &Path, token: &str) {
    if read_endpoint_at(path)
        .is_some_and(|endpoint| constant_time_eq(endpoint.token.as_bytes(), token.as_bytes()))
    {
        let _ = std::fs::remove_file(path);
    }
}

// ── Stable state ────────────────────────────────────────────────────────────

/// What a restart reuses: the bearer agents' configs already hold and the
/// port they already point at, so a daemon restart doesn't strand them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default = "first_version")]
    version: u32,
    #[serde(default)]
    token: String,
    #[serde(default)]
    port: u16,
}

/// Beside the endpoint file: `mcp-gateway-state.json`.
pub fn state_path() -> PathBuf {
    dragent_paths::organisation_dir().join(STATE_FILENAME)
}

fn state_path_beside(endpoint_path: &Path) -> PathBuf {
    endpoint_path.with_file_name(STATE_FILENAME)
}

fn token_ok(token: &str) -> bool {
    token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit())
}

fn read_state_at(path: &Path) -> Option<PersistedState> {
    let text = std::fs::read_to_string(path).ok()?;
    let state: PersistedState = serde_json::from_str(&text).ok()?;
    token_ok(&state.token).then_some(state)
}

fn write_state_at(path: &Path, state: &PersistedState) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    serde_json::to_writer(&mut file, state).map_err(std::io::Error::other)?;
    file.write_all(b"\n")?;
    drop(file);
    std::fs::rename(&temporary, path)
}

/// Give the gateway a new bearer. The running daemon notices within a moment,
/// republishes the endpoint and rewrites the agents' configs; a stopped
/// daemon uses the new token when it next starts.
#[cfg(not(target_family = "wasm"))]
pub fn rotate_token() -> Result<(), String> {
    rotate_token_at(&state_path())
}

#[cfg(not(target_family = "wasm"))]
pub fn rotate_token_at(path: &Path) -> Result<(), String> {
    let previous = read_state_at(path).unwrap_or_default();
    let state = PersistedState {
        version: 1,
        token: random_token(),
        port: previous.port,
    };
    write_state_at(path, &state).map_err(|error| error.to_string())?;
    log::info!("[mcp-gateway] key rotated");
    Ok(())
}

// ── Setting ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Prefs {
    #[serde(default = "default_true")]
    sign_in_once: bool,
}

fn default_true() -> bool {
    true
}

pub fn prefs_path() -> PathBuf {
    dragent_paths::home().join(PREFS_FILENAME)
}

/// "Sign in once for all agents", on unless turned off.
pub fn sign_in_once() -> bool {
    sign_in_once_at(&prefs_path())
}

pub fn sign_in_once_at(path: &Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Prefs>(&bytes).ok())
        .map(|prefs| prefs.sign_in_once)
        .unwrap_or(true)
}

pub fn set_sign_in_once(on: bool) -> Result<(), String> {
    set_sign_in_once_at(&prefs_path(), on)
}

pub fn set_sign_in_once_at(path: &Path, on: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_vec_pretty(&Prefs { sign_in_once: on })
        .map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

// ── Servers ─────────────────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
struct ServersFile {
    #[serde(default, rename = "mcpServers")]
    servers: std::collections::BTreeMap<String, serde_json::Value>,
}

/// The servers in `mcp.json`, read the same way the app reads them. Only the
/// fields a gateway needs are understood; anything else keeps its default so
/// a newer settings file still loads.
pub fn entries_at(path: &Path) -> Vec<McpServerEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let file: ServersFile = serde_json::from_str(&text).unwrap_or_default();
    file.servers
        .into_iter()
        .filter_map(|(name, definition)| entry_from(name, definition))
        .collect()
}

fn entry_from(name: String, definition: serde_json::Value) -> Option<McpServerEntry> {
    let url = definition
        .get("url")
        .and_then(|value| value.as_str())
        .filter(|url| !url.is_empty());
    let command = match url {
        Some(url) => url,
        None => definition
            .get("command")
            .and_then(|value| value.as_str())
            .filter(|command| !command.is_empty())?,
    };
    let mut entry = serde_json::Map::new();
    entry.insert("name".into(), serde_json::Value::String(name));
    entry.insert("command".into(), serde_json::Value::String(command.into()));
    entry.insert(
        "transport".into(),
        serde_json::Value::String(if url.is_some() { "sse" } else { "stdio" }.into()),
    );
    for key in ["args", "env"] {
        if let Some(value) = definition.get(key) {
            entry.insert(key.into(), value.clone());
        }
    }
    if let Some(token) = definition.get("bearerToken") {
        entry.insert("bearer_token".into(), token.clone());
    }
    if let Some(disabled) = definition.get("disabled").and_then(|value| value.as_bool()) {
        entry.insert("enabled".into(), serde_json::Value::Bool(!disabled));
    }
    if let Some(agents) = definition.get("agents") {
        entry.insert("sync_agents".into(), agents.clone());
    }
    serde_json::from_value(serde_json::Value::Object(entry)).ok()
}

// ── Shared checks ───────────────────────────────────────────────────────────

/// Compare without an early exit, so a wrong token leaks nothing about where
/// it first differs.
pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

/// A `Host` (or `Origin` authority) that names this machine's loopback
/// interface and, when it gives one, this gateway's port. Anything else could
/// be a DNS-rebinding page.
pub(crate) fn host_allowed(host: &str, port: u16) -> bool {
    let host = host.trim();
    let (name, given_port) = match host.rsplit_once(':') {
        Some((name, text)) if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) => {
            (name, text.parse::<u16>().ok())
        }
        _ => (host, None),
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    matches!(name, "127.0.0.1" | "localhost" | "::1")
        && given_port.is_none_or(|given| given == port)
}

pub(crate) fn origin_allowed(origin: &str, port: u16) -> bool {
    let Some(rest) = origin.trim().strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    !authority.is_empty() && host_allowed(authority, port)
}

pub(crate) fn request_id(body: &[u8]) -> serde_json::Value {
    use serde_json::Value;
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return Value::Null;
    };
    match value {
        Value::Array(items) => items
            .iter()
            .find_map(|item| item.get("id").cloned())
            .unwrap_or(Value::Null),
        other => other.get("id").cloned().unwrap_or(Value::Null),
    }
}

/// A JSON-RPC error the agent can show, keeping its request id when the body
/// had one.
pub(crate) fn error_body(body: &[u8], message: &str) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": request_id(body),
        "error": {"code": -32001, "message": message},
    })
    .to_string()
}

pub(crate) fn json_headers() -> Vec<(String, String)> {
    vec![("Content-Type".into(), "application/json".into())]
}

pub fn encode_path_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn decode_path_segment(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) =
                u8::from_str_radix(std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or(""), 16)
            {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

// ── Runtime ─────────────────────────────────────────────────────────────────

/// Where the gateway finds the servers and the tokens Dragent holds for them.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug)]
pub struct GatewayConfig {
    pub mcp_json: PathBuf,
    /// The app's `mcp-tokens` folder (see `tools_mcp_auth` in the app).
    pub token_dir: PathBuf,
    pub endpoint_path: PathBuf,
    /// Keep the OS credential store's copy of refreshed OAuth tokens in step.
    pub mirror_keychain: bool,
    /// Where to rewrite the agents' configs when the published address or
    /// bearer changes. None leaves that to the app's next sync.
    pub resync: Option<ResyncConfig>,
}

/// The agent settings a daemon-side resync touches.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug)]
pub struct ResyncConfig {
    /// The home folder holding the agents' config files.
    pub home: PathBuf,
    /// `mcp-agent-sync.json`, the record of what Dragent owns there.
    pub record_path: PathBuf,
    /// Dragent's launcher, for stdio servers.
    pub launcher: Option<PathBuf>,
}

#[cfg(not(target_family = "wasm"))]
pub struct GatewayHandle {
    state: std::sync::Arc<GatewayState>,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(not(target_family = "wasm"))]
impl GatewayHandle {
    pub fn endpoint(&self) -> &GatewayEndpoint {
        &self.state.endpoint
    }

    /// The bearer as published now; it changes when the key is rotated.
    pub fn token(&self) -> String {
        self.state.current_token()
    }

    pub fn port(&self) -> u16 {
        self.state.port
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for GatewayHandle {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        self.shutdown.store(true, Ordering::SeqCst);
        remove_owned_endpoint_at(&self.state.endpoint_path, &self.state.current_token());
    }
}

#[cfg(not(target_family = "wasm"))]
struct GatewayState {
    endpoint: GatewayEndpoint,
    /// The live bearer: the person may rotate it while the daemon runs.
    token: std::sync::RwLock<String>,
    port: u16,
    mcp_json: PathBuf,
    token_dir: PathBuf,
    mirror_keychain: bool,
    endpoint_path: PathBuf,
    state_path: PathBuf,
    resync: Option<ResyncConfig>,
}

#[cfg(not(target_family = "wasm"))]
impl GatewayState {
    fn current_token(&self) -> String {
        self.token
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Start a gateway for tests or other callers that want a handle; it stops
/// when the handle is dropped.
#[cfg(not(target_family = "wasm"))]
pub fn start(config: GatewayConfig) -> std::io::Result<GatewayHandle> {
    let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let state = spawn(config, shutdown.clone())?;
    Ok(GatewayHandle { state, shutdown })
}

/// Start the gateway inside the host daemon; it stops with `shutdown`.
#[cfg(not(target_family = "wasm"))]
pub fn start_background(shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let config = GatewayConfig {
        mcp_json: dragent_paths::home().join("mcp.json"),
        token_dir: dragent_paths::platform_support().join("mcp-tokens"),
        endpoint_path: endpoint_path(),
        mirror_keychain: true,
        resync: dirs::home_dir().map(|home| ResyncConfig {
            home,
            record_path: dragent_paths::home().join("mcp-agent-sync.json"),
            launcher: crate::agent_skills::dragent_launcher(),
        }),
    };
    match spawn(config, shutdown) {
        Ok(state) => log::info!("[mcp-gateway] listening on {}", state.endpoint.url),
        Err(error) => log::warn!("[mcp-gateway] not started: {error}"),
    }
}

#[cfg(not(target_family = "wasm"))]
fn spawn(
    config: GatewayConfig,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<std::sync::Arc<GatewayState>> {
    use std::net::TcpListener;
    let state_path = state_path_beside(&config.endpoint_path);
    let persisted = read_state_at(&state_path);
    let token = persisted
        .as_ref()
        .map(|state| state.token.clone())
        .unwrap_or_else(random_token);
    // Rebind the port agents were given before; a new one only if it is taken.
    let previous_port = persisted
        .as_ref()
        .map(|state| state.port)
        .filter(|port| *port != 0);
    let listener = match previous_port {
        Some(port) => {
            TcpListener::bind(("127.0.0.1", port)).or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?
        }
        None => TcpListener::bind(("127.0.0.1", 0))?,
    };
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    write_state_at(
        &state_path,
        &PersistedState {
            version: 1,
            token: token.clone(),
            port,
        },
    )?;
    let endpoint = GatewayEndpoint {
        version: 1,
        url: format!("http://127.0.0.1:{port}"),
        token: token.clone(),
        pid: std::process::id(),
        started_at_unix_ms: now_ms(),
    };
    write_endpoint_at(&config.endpoint_path, &endpoint)?;
    let state = std::sync::Arc::new(GatewayState {
        endpoint,
        token: std::sync::RwLock::new(token),
        port,
        mcp_json: config.mcp_json,
        token_dir: config.token_dir,
        mirror_keychain: config.mirror_keychain,
        endpoint_path: config.endpoint_path,
        state_path,
        resync: config.resync,
    });
    // Agents' files still hold the previous run's address or key: fix them
    // now rather than waiting for the person to open the app.
    let changed = persisted.as_ref().is_some_and(|previous| {
        previous.port != port
            || !constant_time_eq(previous.token.as_bytes(), state.current_token().as_bytes())
    });
    if changed {
        resync_agents(&state, &state.endpoint);
    }
    let for_thread = state.clone();
    std::thread::Builder::new()
        .name("mcp-gateway".into())
        .spawn(move || {
            accept(listener, for_thread.clone(), shutdown);
            remove_owned_endpoint_at(&for_thread.endpoint_path, &for_thread.current_token());
        })?;
    Ok(state)
}

/// Rewrite the entries Dragent owns in the agents' configs for the current
/// endpoint. Leaves the bridge and unknown servers alone.
#[cfg(not(target_family = "wasm"))]
fn resync_agents(state: &GatewayState, endpoint: &GatewayEndpoint) {
    let Some(config) = &state.resync else {
        return;
    };
    let entries = entries_at(&state.mcp_json);
    let report = crate::mcp_sync::refresh_routed(
        &entries,
        &config.home,
        &config.record_path,
        endpoint,
        config.launcher.as_deref(),
    );
    if !report.updated.is_empty() {
        log::info!(
            "[mcp-gateway] rewrote the gateway entries in {} agent config(s)",
            report.updated.len()
        );
    }
    for problem in report.problems {
        log::warn!("[mcp-gateway] {problem}");
    }
}

#[cfg(not(target_family = "wasm"))]
fn random_token() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..32)
        .map(|_| format!("{:02x}", rng.r#gen::<u8>()))
        .collect()
}

#[cfg(not(target_family = "wasm"))]
fn accept(
    listener: std::net::TcpListener,
    state: std::sync::Arc<GatewayState>,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let mut last_rotation_check = Instant::now() - Duration::from_secs(1);
    while !shutdown.load(Ordering::SeqCst) {
        if last_rotation_check.elapsed() >= Duration::from_millis(250) {
            last_rotation_check = Instant::now();
            adopt_rotation(&state);
        }
        match listener.accept() {
            Ok((stream, peer)) => {
                // Loopback only: a request from anywhere else is dropped unread.
                if !peer.ip().is_loopback() {
                    continue;
                }
                let state = state.clone();
                std::thread::spawn(move || {
                    if let Err(error) = handle(stream, &state) {
                        log::debug!("[mcp-gateway] connection: {error}");
                    }
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                log::debug!("[mcp-gateway] accept: {error}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// The person rotated the key from Settings: take the new bearer from the
/// state file, republish the endpoint and rewrite the agents' configs.
#[cfg(not(target_family = "wasm"))]
fn adopt_rotation(state: &GatewayState) {
    let Some(persisted) = read_state_at(&state.state_path) else {
        return;
    };
    let current = state.current_token();
    if constant_time_eq(persisted.token.as_bytes(), current.as_bytes()) {
        return;
    }
    *state
        .token
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = persisted.token.clone();
    let mut endpoint = state.endpoint.clone();
    endpoint.token = persisted.token;
    endpoint.started_at_unix_ms = now_ms();
    if let Err(error) = write_endpoint_at(&state.endpoint_path, &endpoint) {
        log::warn!("[mcp-gateway] couldn't publish the rotated key: {error}");
    }
    log::info!("[mcp-gateway] key rotated; rewriting agents' configs");
    resync_agents(state, &endpoint);
}

#[cfg(not(target_family = "wasm"))]
fn handle(mut stream: std::net::TcpStream, state: &GatewayState) -> std::io::Result<()> {
    use std::time::Duration;
    // The accept loop's listener is non-blocking, and some platforms pass that
    // on to accepted sockets: this one serves exactly one request, blocking.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(120)))?;
    let mut reader = std::io::BufReader::new(stream.try_clone()?);
    let Some(request) = http::read_request(&mut reader)? else {
        return Ok(());
    };
    if let Err((status, message)) = authorize(state, &request) {
        return http::write_response(
            &mut stream,
            status,
            &json_headers(),
            error_body(&request.body, message).as_bytes(),
        );
    }
    let target = request.path().to_string();
    let Some(rest) = target.strip_prefix("/mcp/") else {
        let message = "Not an MCP endpoint: use /mcp/<server>.";
        return http::write_response(
            &mut stream,
            404,
            &json_headers(),
            error_body(&request.body, message).as_bytes(),
        );
    };
    let (name, suffix) = match rest.split_once('/') {
        Some((name, tail)) => (name, format!("/{tail}")),
        None => (rest, String::new()),
    };
    let name = decode_path_segment(name);
    let entry = entries_at(&state.mcp_json)
        .into_iter()
        .find(|entry| entry.name == name);
    let Some(entry) = entry else {
        let message = format!("Unknown MCP server “{name}”.");
        return http::write_response(
            &mut stream,
            404,
            &json_headers(),
            error_body(&request.body, &message).as_bytes(),
        );
    };
    if !entry.enabled {
        let message = format!("“{name}” is turned off in Dragent → Settings → MCP Servers.");
        return http::write_response(
            &mut stream,
            400,
            &json_headers(),
            error_body(&request.body, &message).as_bytes(),
        );
    }
    if entry.transport == crate::mcp_config::McpTransport::Stdio {
        let message = format!(
            "“{name}” is a local (stdio) server: agents start it with `dragent mcp exec {name}`, not through the gateway."
        );
        return http::write_response(
            &mut stream,
            400,
            &json_headers(),
            error_body(&request.body, &message).as_bytes(),
        );
    }
    // Long tool calls and SSE streams outlive a normal request timeout.
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    upstream::serve(&mut stream, state, &entry, &suffix, &request)
}

#[cfg(not(target_family = "wasm"))]
fn authorize(
    state: &GatewayState,
    request: &http::Request,
) -> Result<(), (u16, &'static str)> {
    let Some(host) = request.header("host") else {
        return Err((403, "Missing Host header"));
    };
    if !host_allowed(host, state.port) {
        return Err((403, "Host not allowed"));
    }
    if let Some(origin) = request.header("origin") {
        if !origin_allowed(origin, state.port) {
            return Err((403, "Origin not allowed"));
        }
    }
    let presented = request
        .header("authorization")
        .and_then(|value| {
            value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))
        })
        .unwrap_or("")
        .trim();
    let expected = state.current_token();
    if !constant_time_eq(presented.as_bytes(), expected.as_bytes()) {
        return Err((401, "Missing or invalid session token"));
    }
    Ok(())
}

#[cfg(all(test, not(target_family = "wasm")))]
mod pure_tests {
    use super::*;

    #[test]
    fn only_loopback_hosts_and_origins_pass() {
        assert!(host_allowed("127.0.0.1:4567", 4567));
        assert!(host_allowed("localhost:4567", 4567));
        assert!(host_allowed("[::1]:4567", 4567));
        assert!(host_allowed("127.0.0.1", 4567));
        assert!(!host_allowed("127.0.0.1:9999", 4567));
        assert!(!host_allowed("evil.example:4567", 4567));
        assert!(!host_allowed("127.0.0.1.evil.example:4567", 4567));
        assert!(origin_allowed("http://127.0.0.1:4567", 4567));
        assert!(origin_allowed("http://localhost:4567/page", 4567));
        assert!(!origin_allowed("https://evil.example", 4567));
        assert!(!origin_allowed("null", 4567));
    }

    #[test]
    fn tokens_compare_exactly() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(!constant_time_eq(b"", b"a"));
    }

    #[test]
    fn server_names_round_trip_through_paths() {
        for name in ["github", "my server", "a/b?c", "naïve"] {
            assert_eq!(decode_path_segment(&encode_path_segment(name)), name);
        }
        assert_eq!(encode_path_segment("a/b"), "a%2Fb");
    }
}
