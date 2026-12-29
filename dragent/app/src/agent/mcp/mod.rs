mod credential_store;
mod legacy_sse;
mod manager;
mod oauth;
mod oauth_pending;
mod oauth_static;
mod types;

pub use manager::McpRuntimeManager;
pub use manager::McpServerState;
pub use types::{CliConfig, McpServerConfig, SseConfig, TransportType};

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::sync::RwLock;

pub static MCP_MANAGER: Lazy<RwLock<Option<McpRuntimeManager>>> = Lazy::new(|| RwLock::new(None));

/// Sentinel error message returned by `connect_server` when the OAuth deep-link
/// flow has been started but not yet completed (browser is open, waiting for callback).
pub(crate) const MCP_OAUTH_PENDING_ERR: &str = "__mcp_oauth_pending__";

/// Global channel for notifying the settings UI when an MCP server reconnects.
/// SettingsView registers its sender here; `handle_mcp_oauth_callback` sends
/// the server name so the UI can display the updated connection status.
static MCP_RECONNECT_NOTIFIER: Lazy<Mutex<Option<async_channel::Sender<String>>>> =
    Lazy::new(|| Mutex::new(None));

/// Called by SettingsView at construction time to register itself for MCP reconnect
/// notifications that originate outside the view (e.g. deep-link OAuth callbacks).
pub fn register_reconnect_notifier(tx: async_channel::Sender<String>) {
    *MCP_RECONNECT_NOTIFIER.lock() = Some(tx);
}

/// Load config and initialize the MCP manager. Called once at startup.
///
/// SSE servers without a stored OAuth token are skipped — they require interactive
/// browser auth and must be connected explicitly via the "Connect" button.
/// Stdio servers and SSE servers with a saved token are connected immediately.
///
/// The plugin-system overlay applies on top of each server's own `enabled`
/// flag: when the plugin system is off, or a server is in `disabled_plugins`,
/// the server is not started at all.
pub fn init() {
    let settings = crate::settings::AppSettings::global();
    let configs: Vec<McpServerConfig> = crate::settings::mcp_config::load_entries()
        .into_iter()
        .filter(|e| e.enabled && settings.plugin.is_plugin_enabled(&e.name))
        // SSE servers without saved tokens are probed at connect time.
        // connect_server(allow_oauth=false) skips servers that need OAuth silently.
        .map(entry_to_config)
        .collect();

    if configs.is_empty() {
        return;
    }
    log::info!("[mcp] connecting to {} server(s) at startup", configs.len());
    // Legacy developer manifest entries remain diagnostic metadata only.
    let dev = settings.plugin.dev_manifests();
    if !dev.is_empty() {
        log::info!(
            "[plugins] {} dev manifest(s): {}",
            dev.len(),
            dev.iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let mgr = McpRuntimeManager::connect(configs);
    if let Ok(mut guard) = MCP_MANAGER.write() {
        *guard = Some(mgr);
    }
}

/// Plugin gate shared by every MCP entry point. Returns an error message when
/// the plugin system blocks this server id: system switch off, id disabled,
/// or first-run consent not yet recorded. `None` = allowed.
fn plugin_block_reason(sanitized_server_id: &str) -> Option<String> {
    let settings = crate::settings::AppSettings::global();
    if !settings.plugin.system_enabled {
        return Some(
            "Plugin system is disabled — enable it in Settings → MCP Servers → Tool access in Dragent to use plugin tools."
                .to_string(),
        );
    }
    if !settings
        .plugin
        .is_plugin_enabled_sanitized(sanitized_server_id)
    {
        return Some(format!(
            "Plugin '{sanitized_server_id}' is disabled in Settings → MCP Servers → Tool access in Dragent."
        ));
    }
    if !settings
        .plugin
        .consents
        .keys()
        .any(|id| id == sanitized_server_id || id.replace('-', "_") == sanitized_server_id)
    {
        return Some(format!(
            "Plugin '{sanitized_server_id}' needs approval before its first run — approve it in Settings → MCP Servers → Tool access in Dragent."
        ));
    }
    None
}

/// Extract the (sanitized) server id from a prefixed tool/prompt/resource name.
fn prefixed_server_id<'a>(prefixed_name: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = prefixed_name.strip_prefix(prefix)?;
    let sep = rest.find("__")?;
    Some(&rest[..sep])
}

/// True when a plugin id may contribute tool/prompt/resource definitions to
/// the model: master switch on and id not disabled. Consent is enforced at
/// call time, not here, so the model can attempt a tool and receive the
/// "needs approval" error that tells the user where to approve it.
fn plugin_defs_visible(sanitized_server_id: &str) -> bool {
    crate::settings::AppSettings::global()
        .plugin
        .is_plugin_enabled_sanitized(sanitized_server_id)
}

/// Drop defs that belong to plugins the system currently disables.
fn retain_visible_defs(
    defs: Vec<(String, String, String)>,
    prefix: &str,
) -> Vec<(String, String, String)> {
    defs.into_iter()
        .filter(|(name, _, _)| match prefixed_server_id(name, prefix) {
            Some(id) => plugin_defs_visible(id),
            None => true,
        })
        .collect()
}

/// Call an MCP tool synchronously. Returns (output, is_error).
pub fn call_tool(prefixed_name: &str, args_json: &str) -> (String, bool) {
    if let Some(id) = prefixed_server_id(prefixed_name, "mcp__") {
        if let Some(reason) = plugin_block_reason(id) {
            return (reason, true);
        }
    }
    if !tool_enabled(prefixed_name, &crate::settings::mcp_config::load_entries()) {
        return (
            format!("MCP tool '{prefixed_name}' is disabled in Settings → MCP Servers."),
            true,
        );
    }
    let guard = match MCP_MANAGER.read() {
        Ok(g) => g,
        Err(_) => return ("MCP manager lock poisoned".to_string(), true),
    };
    match &*guard {
        Some(mgr) => mgr.call_tool(prefixed_name, args_json),
        None => ("MCP not initialized".to_string(), true),
    }
}

/// Reconnect a single server after its OAuth token has been stored.
///
/// Returns immediately — the actual connection runs on a background OS thread
/// so the UI is never blocked waiting for network I/O or lock contention.
/// The `MCP_MANAGER` write lock is held only briefly (to remove the stale entry
/// and clone the runtime handle), never across any network operation.
///
/// `on_done` is called on the background thread once the connection attempt
/// completes (whether it succeeds or fails), so callers can post UI notifications
/// that reflect the real outcome rather than firing prematurely.
pub fn reinit_server(name: &str, on_done: Option<Box<dyn FnOnce() + Send + 'static>>) {
    let Some(cfg) = find_server_config(name) else {
        log::warn!("[mcp] reinit_server: no config found for '{name}'");
        if let Some(cb) = on_done {
            cb();
        }
        return;
    };
    // The plugin overlay may have changed since the config was written.
    if !crate::settings::AppSettings::global()
        .plugin
        .is_plugin_enabled(&cfg.name)
    {
        log::info!("[mcp] reinit_server: plugin '{name}' is disabled — skipping");
        if let Some(cb) = on_done {
            cb();
        }
        return;
    }

    crate::bg::detach(move || {
        // Step 1 — briefly acquire the write lock:
        //   • remove the stale server entry
        //   • clone the Arc<Runtime> so we can drive async work without the lock
        let rt = {
            let Ok(mut guard) = MCP_MANAGER.write() else {
                if let Some(cb) = on_done {
                    cb();
                }
                return;
            };
            match &mut *guard {
                Some(mgr) => {
                    mgr.remove_server(&cfg.name);
                    mgr.set_server_state(&cfg.name, McpServerState::Connecting);
                    mgr.rt_handle()
                }
                None => {
                    // No manager yet — stand up an empty one to own the runtime.
                    let mut new_mgr = McpRuntimeManager::new_empty();
                    new_mgr.set_server_state(&cfg.name, McpServerState::Connecting);
                    let rt = new_mgr.rt_handle();
                    *guard = Some(new_mgr);
                    rt
                }
            }
        }; // ← write lock released here, before any network I/O

        // Step 2 — connect OUTSIDE the lock (can take 10-30 s).
        // allow_oauth=true: reinit is triggered by the user clicking "Connect" in Settings,
        // so opening the OAuth browser flow here is expected.
        let is_url = matches!(cfg.transport, TransportType::ServerSentEvents(_));
        match rt.block_on(manager::connect_server(&cfg, true)) {
            Ok(server) => {
                log::info!(
                    "[mcp] reconnected '{}' ({} tools)",
                    cfg.name,
                    server.tools.len()
                );
                let Ok(mut guard) = MCP_MANAGER.write() else {
                    if let Some(cb) = on_done {
                        cb();
                    }
                    return;
                };
                if let Some(mgr) = &mut *guard {
                    mgr.set_server_state(&cfg.name, McpServerState::Connected);
                    mgr.push_server(server);
                }
            }
            Err(e) if e.to_string().contains(MCP_OAUTH_PENDING_ERR) => {
                log::info!(
                    "[mcp] '{}' OAuth flow started — waiting for browser callback",
                    cfg.name
                );
                if let Ok(mut guard) = MCP_MANAGER.write() {
                    if let Some(mgr) = &mut *guard {
                        mgr.set_server_failure(
                            &cfg.name,
                            McpServerState::NeedsSignIn,
                            e.to_string(),
                        );
                    }
                }
                // on_done still fires so the UI can stop its spinner.
            }
            Err(e) => {
                log::warn!("[mcp] reconnect '{}' failed: {e}", cfg.name);
                let message = e.to_string();
                let state = manager::classify_connect_error(is_url, &message);
                if let Ok(mut guard) = MCP_MANAGER.write() {
                    if let Some(mgr) = &mut *guard {
                        mgr.set_server_failure(&cfg.name, state, message);
                    }
                }
            }
        }

        if let Some(cb) = on_done {
            cb();
        }
    });
}

/// Returns true if `url` is this edition's MCP OAuth deep-link callback.
pub fn is_mcp_oauth_callback(url: &str) -> bool {
    use oauth_pending::{MCP_OAUTH_CALLBACK_HOST, MCP_OAUTH_CALLBACK_PATH};
    if let Ok(parsed) = url::Url::parse(url) {
        return parsed.scheme() == dragent_paths::url_scheme()
            && parsed.host_str() == Some(MCP_OAUTH_CALLBACK_HOST)
            && parsed.path() == MCP_OAUTH_CALLBACK_PATH;
    }
    false
}

/// Handle an MCP OAuth deep-link callback from the OS.
///
/// Parses `code` + `state`, looks up the pending PKCE session, exchanges the
/// code for a token on a background thread, stores the token, then reconnects
/// the server and notifies the settings UI.
pub fn handle_mcp_oauth_callback(url: &str) {
    let parsed = match url::Url::parse(url) {
        Ok(u) => u,
        Err(e) => {
            log::warn!("[mcp oauth] invalid callback URL: {e}");
            return;
        }
    };

    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut error_desc = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => error_desc = Some(v.into_owned()),
            _ => {}
        }
    }

    if let Some(e) = error {
        log::warn!(
            "[mcp oauth] server returned error: {} — {}",
            e,
            error_desc.unwrap_or_default()
        );
        return;
    }

    let (code, state) = match (code, state) {
        (Some(c), Some(s)) => (c, s),
        _ => {
            log::warn!("[mcp oauth] callback missing code or state");
            return;
        }
    };

    let session = match oauth_pending::take(&state) {
        Some(s) => s,
        None => {
            log::warn!("[mcp oauth] no pending session for state — callback ignored");
            return;
        }
    };

    let server_name = session.server_name.clone();
    log::info!(
        "[mcp oauth] '{}' callback received — exchanging token",
        server_name
    );

    crate::bg::detach(move || {
        match exchange_mcp_token(&session, &code) {
            Ok(mut token_json) => {
                // Augment with refresh metadata (same as run_pkce_flow does).
                token_json["_mcp_token_endpoint"] =
                    serde_json::Value::String(session.token_endpoint.clone());
                if let Some(exp) = token_json["expires_in"].as_u64() {
                    let at = web_time::SystemTime::now()
                        .duration_since(web_time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                        .saturating_add(exp);
                    token_json["_mcp_expires_at"] = serde_json::Value::Number(at.into());
                }

                if let Err(e) =
                    crate::agent::local_tools::store_mcp_token(&session.server_name, &token_json)
                {
                    log::warn!("[mcp oauth] token storage failed: {e}");
                    return;
                }

                log::info!(
                    "[mcp oauth] '{}' token stored — reconnecting",
                    session.server_name
                );

                let notifier = MCP_RECONNECT_NOTIFIER.lock().clone();
                let name_cb = session.server_name.clone();
                reinit_server(
                    &session.server_name,
                    Some(Box::new(move || {
                        if let Some(tx) = notifier {
                            let _ = tx.send_blocking(name_cb);
                        }
                    })),
                );
            }
            Err(e) => {
                log::warn!(
                    "[mcp oauth] '{}' token exchange failed: {e}",
                    session.server_name
                );
            }
        }
    });

    let _ = server_name; // consumed above
}

/// Synchronous token exchange (runs on background thread).
fn exchange_mcp_token(
    session: &oauth_pending::McpPkceSession,
    code: &str,
) -> anyhow::Result<serde_json::Value> {
    use anyhow::Context as _;

    let body = format!(
        "grant_type=authorization_code&code={}&code_verifier={}&redirect_uri={}&client_id={}",
        pct_encode(code),
        pct_encode(&session.verifier),
        pct_encode(&session.redirect_uri),
        pct_encode(&session.client_id),
    );

    let resp = ureq::post(&session.token_endpoint)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Accept", "application/json")
        .send_string(&body);

    let resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::Status(status, r)) => {
            let text = r.into_string().unwrap_or_default();
            anyhow::bail!("token exchange failed ({status}): {text}");
        }
        Err(e) => anyhow::bail!("token exchange request failed: {e}"),
    };

    let json: serde_json::Value = resp.into_json().context("invalid token response JSON")?;
    Ok(json)
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn find_server_config(name: &str) -> Option<McpServerConfig> {
    crate::settings::mcp_config::load_entries()
        .into_iter()
        .find(|e| e.name == name && e.enabled)
        .map(entry_to_config)
}

fn entry_to_config(entry: crate::settings::McpServerEntry) -> McpServerConfig {
    let transport = match entry.transport {
        crate::settings::McpTransport::Stdio => TransportType::CliServer(CliConfig {
            command: entry.command.clone(),
            args: entry.args.clone(),
            cwd_parameter: None,
            env: entry
                .env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }),
        crate::settings::McpTransport::Sse => TransportType::ServerSentEvents(SseConfig {
            url: entry.command.clone(),
            headers: std::collections::HashMap::new(),
            bearer_token: entry.bearer_token.clone(),
        }),
    };
    McpServerConfig {
        name: entry.name,
        description: None,
        transport,
    }
}

/// The latest known state of a server (connected, needs sign-in, …).
pub fn server_state(server_name: &str) -> Option<McpServerState> {
    let guard = MCP_MANAGER.read().ok()?;
    guard.as_ref()?.server_state(server_name)
}

/// If `server_name` failed to connect at startup, returns the error string.
/// Returns None if the server is connected (or unknown to the manager).
pub fn connection_error_for(server_name: &str) -> Option<String> {
    let Ok(guard) = MCP_MANAGER.read() else {
        return None;
    };
    guard.as_ref().and_then(|mgr| {
        mgr.failed_servers
            .iter()
            .find(|(n, _)| n == server_name)
            .map(|(_, e)| e.clone())
    })
}

/// Annotations a server published for one tool (`mcp__server__tool`).
pub fn tool_annotations(
    prefixed_name: &str,
) -> Option<dragent_agent::approval_policy::McpToolAnnotations> {
    let guard = MCP_MANAGER.read().ok()?;
    guard.as_ref()?.tool_annotations(prefixed_name)
}

/// How many tools a specific server has connected (0 = failed/not connected).
pub fn tool_count_for(server_name: &str) -> usize {
    let Ok(guard) = MCP_MANAGER.read() else {
        return 0;
    };
    match &*guard {
        Some(mgr) => mgr.tool_count(server_name),
        None => 0,
    }
}

/// Names of every tool on a specific connected server. Empty if not connected.
pub fn tools_for(server_name: &str) -> Vec<String> {
    let Ok(guard) = MCP_MANAGER.read() else {
        return Vec::new();
    };
    match &*guard {
        Some(mgr) => mgr
            .servers
            .iter()
            .find(|s| s.name == server_name)
            .map(|s| s.tools.iter().map(|t| t.name.to_string()).collect())
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

/// Return tool definitions (name, description, schema_json) for all connected MCP servers.
pub fn all_tool_defs() -> Vec<(String, String, String)> {
    let guard = match MCP_MANAGER.read() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    let defs = match &*guard {
        Some(mgr) => mgr.all_tool_defs(),
        None => Vec::new(),
    };
    let defs = retain_visible_defs(defs, "mcp__");
    retain_enabled_tools(defs, &crate::settings::mcp_config::load_entries())
}

/// Drop tools the person switched off for their server. The prefixed name is
/// `mcp__<sanitized server>__<tool>`; the entry keeps the server's real name.
fn retain_enabled_tools(
    defs: Vec<(String, String, String)>,
    entries: &[crate::settings::McpServerEntry],
) -> Vec<(String, String, String)> {
    defs.into_iter()
        .filter(|(name, _, _)| tool_enabled(name, entries))
        .collect()
}

/// False when the person switched this tool off for its server. Unknown
/// servers keep their tools (the plugin overlay decides those).
fn tool_enabled(name: &str, entries: &[crate::settings::McpServerEntry]) -> bool {
    let Some(server_id) = prefixed_server_id(name, "mcp__") else {
        return true;
    };
    let Some(entry) = entries
        .iter()
        .find(|e| e.name.replace('-', "_") == server_id)
    else {
        return true;
    };
    let tool = name.splitn(3, "__").nth(2).unwrap_or_default();
    !entry
        .disabled_tools
        .iter()
        .any(|disabled| disabled.replace('-', "_") == tool)
}

// ── On-demand tool exposure ──────────────────────────────────────────────────
// Beyond the threshold, the model gets only a search tool (plus Dragent's own
// tools) and asks for MCP tools by need instead of receiving every server's
// whole inventory each turn.

/// More connected MCP tools than this switch on-demand loading (when the
/// setting is on). Below it, everything is sent exactly as before.
pub const MCP_ON_DEMAND_THRESHOLD: usize = 20;

/// Whether the on-demand setting is on. The threshold is applied separately
/// against the tool count so this stays cheap.
pub fn on_demand_setting_enabled() -> bool {
    crate::settings::AppSettings::global().load_mcp_tools_on_demand
}

/// On-demand exposure applies: setting on and more than the threshold of
/// connected MCP tools.
pub fn on_demand_active(tool_count: usize) -> bool {
    on_demand_active_for(on_demand_setting_enabled(), tool_count)
}

/// The threshold rule, without the settings global (so it is testable).
pub fn on_demand_active_for(setting_enabled: bool, tool_count: usize) -> bool {
    setting_enabled && tool_count > MCP_ON_DEMAND_THRESHOLD
}

/// The search tool advertised in on-demand mode.
pub fn mcp_tool_search_def() -> (String, String, String) {
    (
        "mcp_tool_search".to_string(),
        "Search the MCP tools of the connected servers. Call this before using any MCP tool: \
         it returns the best matching tools (name, description, input schema), and the tools it \
         returns become callable for the rest of the conversation. Pass a server name to search \
         only that server."
            .to_string(),
        r#"{"type":"object","properties":{"query":{"type":"string","description":"What you want to do, in words."},"server":{"type":"string","description":"Optional MCP server name to search only."}},"required":["query"]}"#
            .to_string(),
    )
}

/// The proxy for a tool the provider's frozen tool list cannot offer yet.
pub fn mcp_tool_call_def() -> (String, String, String) {
    (
        "mcp_tool_call".to_string(),
        "Call an enabled MCP tool by its full name (as returned by mcp_tool_search) with its \
         arguments object. It runs with exactly the same approval, read-only and plan rules as \
         calling the tool directly."
            .to_string(),
        r#"{"type":"object","properties":{"name":{"type":"string","description":"Full MCP tool name, e.g. mcp__linear__search_issues."},"arguments":{"type":"object","description":"The tool's arguments."}},"required":["name"]}"#
            .to_string(),
    )
}

/// One connected MCP server, as the on-demand prompt line describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerSummary {
    pub name: String,
    pub tool_count: usize,
    pub sample_tools: Vec<String>,
}

/// Group enabled tool definitions by server (the `<server>` in
/// `mcp__<server>__<tool>`), first-seen order kept for a stable prompt.
pub fn summarise_servers(defs: &[(String, String, String)]) -> Vec<McpServerSummary> {
    let mut servers: Vec<McpServerSummary> = Vec::new();
    for (name, _, _) in defs {
        let Some(server) = prefixed_server_id(name, "mcp__") else {
            continue;
        };
        let tool = name.splitn(3, "__").nth(2).unwrap_or_default();
        match servers.iter_mut().find(|s| s.name == server) {
            Some(summary) => {
                summary.tool_count += 1;
                if summary.sample_tools.len() < 4 {
                    summary.sample_tools.push(tool.to_string());
                }
            }
            None => servers.push(McpServerSummary {
                name: server.to_string(),
                tool_count: 1,
                sample_tools: vec![tool.to_string()],
            }),
        }
    }
    servers
}

/// The system-prompt line that tells the model what is behind the search tool.
/// `None` when no MCP server is connected.
pub fn on_demand_prompt_line(defs: &[(String, String, String)]) -> Option<String> {
    let servers = summarise_servers(defs);
    if servers.is_empty() {
        return None;
    }
    let listed = servers
        .iter()
        .map(|server| {
            let count = match server.tool_count {
                1 => "1 tool".to_string(),
                n => crate::i18n::translate_fmt(
                crate::terminal::ids::BLOCK_COUNT_TOOLS_OTHER,
                "{n} tools",
                &[("n", &n.to_string())],
            ),
            };
            if server.sample_tools.is_empty() {
                format!("{} ({count})", server.name)
            } else {
                format!(
                    "{} ({count}: {}…)",
                    server.name,
                    server.sample_tools.join(", ")
                )
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "MCP servers: {listed}.\n\
         MCP tools are loaded on demand. You must call mcp_tool_search with what you want to do \
         before using any MCP tool; the tools it returns become callable. If this turn's tool \
         list is fixed, run a just-found tool through mcp_tool_call(name, arguments)."
    ))
}

/// One search hit: enough for the model to choose and call the tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolSearchHit {
    pub name: String,
    pub server: String,
    pub description: String,
    pub schema_json: String,
}

/// Keyword search over enabled tools (name outweighs description). Never
/// returns a tool filtered out of `defs` (disabled or hidden).
pub fn search_tool_defs(
    defs: &[(String, String, String)],
    query: &str,
    server: Option<&str>,
    max: usize,
) -> Vec<McpToolSearchHit> {
    let tokens = query_tokens(query);
    if tokens.is_empty() || max == 0 {
        return Vec::new();
    }
    let mut scored: Vec<(i32, McpToolSearchHit)> = defs
        .iter()
        .filter_map(|(name, description, schema_json)| {
            let server_name = prefixed_server_id(name, "mcp__")?;
            if let Some(wanted) = server {
                let wanted = wanted.replace('-', "_");
                if !server_name.eq_ignore_ascii_case(&wanted) {
                    return None;
                }
            }
            let score = tool_match_score(name, description, &tokens);
            (score > 0).then(|| {
                (
                    score,
                    McpToolSearchHit {
                        name: name.clone(),
                        server: server_name.to_string(),
                        description: description.clone(),
                        schema_json: schema_json.clone(),
                    },
                )
            })
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().take(max).map(|(_, hit)| hit).collect()
}

/// Search the live, enabled tool inventory.
pub fn search_tools(query: &str, server: Option<&str>, max: usize) -> Vec<McpToolSearchHit> {
    search_tool_defs(&all_tool_defs(), query, server, max)
}

/// One live, enabled tool by its full prefixed name.
pub fn tool_info(name: &str) -> Option<McpToolSearchHit> {
    all_tool_defs()
        .into_iter()
        .find(|(tool_name, _, _)| tool_name == name)
        .map(|(name, description, schema_json)| McpToolSearchHit {
            server: prefixed_server_id(&name, "mcp__")
                .unwrap_or_default()
                .to_string(),
            name,
            description,
            schema_json,
        })
}

fn query_tokens(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn tool_match_score(name: &str, description: &str, tokens: &[String]) -> i32 {
    let name = name.to_lowercase();
    let description = description.to_lowercase();
    let mut score = 0;
    for token in tokens {
        let in_name = name.contains(token.as_str());
        let in_description = description.contains(token.as_str());
        if in_name {
            score += 5;
        }
        if in_description {
            score += 2;
        }
        if !in_name && !in_description {
            score -= 1;
        }
    }
    score
}

/// Return prompt definitions (prefixed_name, description, schema_json) for all connected servers.
pub fn all_prompt_defs() -> Vec<(String, String, String)> {
    let guard = match MCP_MANAGER.read() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    let defs = match &*guard {
        Some(mgr) => mgr.all_prompt_defs(),
        None => Vec::new(),
    };
    retain_visible_defs(defs, "prompt__")
}

/// Execute a prompt synchronously. prefixed_name is "prompt__server__name".
pub fn call_prompt(prefixed_name: &str, args_json: &str) -> (String, bool) {
    if let Some(id) = prefixed_server_id(prefixed_name, "prompt__") {
        if let Some(reason) = plugin_block_reason(id) {
            return (reason, true);
        }
    }
    let guard = match MCP_MANAGER.read() {
        Ok(g) => g,
        Err(_) => return ("MCP manager lock poisoned".to_string(), true),
    };
    match &*guard {
        Some(mgr) => mgr.call_prompt(prefixed_name, args_json),
        None => ("MCP not initialized".to_string(), true),
    }
}

/// How many prompts a specific server has (0 = failed/not connected).
pub fn prompt_count_for(server_name: &str) -> usize {
    let Ok(guard) = MCP_MANAGER.read() else {
        return 0;
    };
    match &*guard {
        Some(mgr) => mgr.prompt_count(server_name),
        None => 0,
    }
}

/// Names of every prompt on a specific connected server.
pub fn prompts_for(server_name: &str) -> Vec<String> {
    let Ok(guard) = MCP_MANAGER.read() else {
        return Vec::new();
    };
    match &*guard {
        Some(mgr) => mgr.prompts_for(server_name),
        None => Vec::new(),
    }
}

/// Return resource definitions (prefixed_name, description, schema_json) for all connected servers.
pub fn all_resource_defs() -> Vec<(String, String, String)> {
    let guard = match MCP_MANAGER.read() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    let defs = match &*guard {
        Some(mgr) => mgr.all_resource_defs(),
        None => Vec::new(),
    };
    retain_visible_defs(defs, "resource__")
}

/// Read an MCP resource synchronously. prefixed_name is "resource__server__name".
pub fn call_resource(prefixed_name: &str) -> (String, bool) {
    if let Some(id) = prefixed_server_id(prefixed_name, "resource__") {
        if let Some(reason) = plugin_block_reason(id) {
            return (reason, true);
        }
    }
    let guard = match MCP_MANAGER.read() {
        Ok(g) => g,
        Err(_) => return ("MCP manager lock poisoned".to_string(), true),
    };
    match &*guard {
        Some(mgr) => mgr.call_resource(prefixed_name),
        None => ("MCP not initialized".to_string(), true),
    }
}

/// How many resources a specific server exposes (0 = failed/not connected).
pub fn resource_count_for(server_name: &str) -> usize {
    let Ok(guard) = MCP_MANAGER.read() else {
        return 0;
    };
    match &*guard {
        Some(mgr) => mgr.resource_count(server_name),
        None => 0,
    }
}

/// URIs of every resource on a specific connected server.
pub fn resources_for(server_name: &str) -> Vec<String> {
    let Ok(guard) = MCP_MANAGER.read() else {
        return Vec::new();
    };
    match &*guard {
        Some(mgr) => mgr.resources_for(server_name),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switched_off_tools_are_left_out_of_the_models_tool_list() {
        let entry = |name: &str, disabled: &[&str]| crate::settings::McpServerEntry {
            name: name.to_string(),
            command: "npx".to_string(),
            transport: crate::settings::McpTransport::Stdio,
            args: Vec::new(),
            env: Default::default(),
            enabled: true,
            bearer_token: None,
            auth_url: None,
            token_url: None,
            oauth_scope: None,
            sync_agents: Vec::new(),
            disabled_tools: disabled.iter().map(|t| t.to_string()).collect(),
        };
        let defs = vec![
            (
                "mcp__linear__search_issues".to_string(),
                String::new(),
                "{}".to_string(),
            ),
            (
                "mcp__linear__get_or_create_issue".to_string(),
                String::new(),
                "{}".to_string(),
            ),
            (
                "mcp__notes__list_pages".to_string(),
                String::new(),
                "{}".to_string(),
            ),
        ];
        let kept = retain_enabled_tools(
            defs,
            &[
                entry("linear", &["get_or_create_issue"]),
                entry("notes", &[]),
            ],
        );
        let names: Vec<_> = kept.into_iter().map(|(n, _, _)| n).collect();
        assert_eq!(
            names,
            vec![
                "mcp__linear__search_issues".to_string(),
                "mcp__notes__list_pages".to_string()
            ]
        );
    }

    #[test]
    fn mcp_oauth_callback_matches_only_this_editions_scheme() {
        let scheme = dragent_paths::url_scheme();
        let own = format!("{scheme}://anysphere.dragent-mcp/oauth/callback?code=c&state=s");
        assert!(is_mcp_oauth_callback(&own), "{own}");
        let other = if scheme == "dragent" {
            "dragent-dev://anysphere.dragent-mcp/oauth/callback?code=c&state=s"
        } else {
            "dragent://anysphere.dragent-mcp/oauth/callback?code=c&state=s"
        };
        assert!(!is_mcp_oauth_callback(other), "must reject {other}");
        assert!(!is_mcp_oauth_callback(
            "https://example.com/oauth/callback?code=c&state=s"
        ));
    }

    fn defs() -> Vec<(String, String, String)> {
        vec![
            (
                "mcp__linear__create_issue".to_string(),
                "Create an issue in a project".to_string(),
                "{}".to_string(),
            ),
            (
                "mcp__linear__search_issues".to_string(),
                "Search issues by text".to_string(),
                "{}".to_string(),
            ),
            (
                "mcp__sentry__list_errors".to_string(),
                "List recent errors for a project".to_string(),
                "{}".to_string(),
            ),
            (
                "mcp__sentry__resolve_issue".to_string(),
                "Resolve an error issue".to_string(),
                "{}".to_string(),
            ),
        ]
    }

    #[test]
    fn on_demand_kicks_in_only_above_the_threshold_and_when_enabled() {
        assert!(!on_demand_active_for(true, 0));
        assert!(!on_demand_active_for(true, MCP_ON_DEMAND_THRESHOLD));
        assert!(on_demand_active_for(true, MCP_ON_DEMAND_THRESHOLD + 1));
        assert!(!on_demand_active_for(false, 500));
    }

    #[test]
    fn search_ranks_the_tool_whose_name_matches_first() {
        let hits = search_tool_defs(&defs(), "create issue", None, 8);
        assert_eq!(hits[0].name, "mcp__linear__create_issue");
        assert_eq!(hits[0].server, "linear");
        assert!(hits
            .iter()
            .any(|hit| hit.name == "mcp__linear__search_issues"));
        assert!(hits.len() <= 8);
    }

    #[test]
    fn search_can_be_limited_to_one_server() {
        let hits = search_tool_defs(&defs(), "issue", Some("sentry"), 8);
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|hit| hit.server == "sentry"));
    }

    #[test]
    fn search_never_returns_a_disabled_tool() {
        let entry = crate::settings::McpServerEntry {
            name: "linear".to_string(),
            command: "npx".to_string(),
            transport: crate::settings::McpTransport::Stdio,
            args: Vec::new(),
            env: Default::default(),
            enabled: true,
            bearer_token: None,
            auth_url: None,
            token_url: None,
            oauth_scope: None,
            sync_agents: Vec::new(),
            disabled_tools: vec!["create_issue".to_string()],
        };
        let enabled = retain_enabled_tools(defs(), &[entry]);
        let hits = search_tool_defs(&enabled, "create issue", None, 8);
        assert!(hits
            .iter()
            .all(|hit| hit.name != "mcp__linear__create_issue"));
    }

    #[test]
    fn server_summaries_group_tools_and_feed_the_prompt_line() {
        let summaries = summarise_servers(&defs());
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].name, "linear");
        assert_eq!(summaries[0].tool_count, 2);
        let line = on_demand_prompt_line(&defs()).unwrap();
        assert!(line.contains("linear (2 tools:"));
        assert!(line.contains("sentry (2 tools:"));
        assert!(line.contains("mcp_tool_search"));
    }

    #[test]
    fn mcp_redirect_uri_uses_this_editions_scheme() {
        let uri = oauth_pending::mcp_redirect_uri();
        let scheme = dragent_paths::url_scheme();
        assert!(
            uri.starts_with(&format!("{scheme}://")),
            "unexpected redirect URI: {uri}"
        );
        assert!(uri.ends_with("/oauth/callback"), "{uri}");
        assert!(is_mcp_oauth_callback(&format!("{uri}?code=c&state=s")));
    }
}
