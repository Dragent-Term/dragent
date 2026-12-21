//! End-to-end checks of the gateway: a real loopback listener, a tiny fake
//! upstream, and raw HTTP requests like an agent would send.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::http;
use super::{
    rotate_token_at, start, GatewayConfig, GatewayEndpoint, GatewayHandle, ResyncConfig,
    STATE_FILENAME,
};

// ── A tiny upstream MCP server ───────────────────────────────────────────────

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Clone)]
struct Reply {
    status: u16,
    content_type: String,
    body: String,
}

struct Upstream {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    reply: Arc<Mutex<Reply>>,
}

impl Upstream {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let reply = Arc::new(Mutex::new(Reply {
            status: 200,
            content_type: "application/json".into(),
            body: json!({"jsonrpc":"2.0","id":1,"result":{"ok":true}}).to_string(),
        }));
        let (seen_for_thread, reply_for_thread) = (seen.clone(), reply.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let (seen, reply) = (seen_for_thread.clone(), reply_for_thread.clone());
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let Ok(Some(request)) = http::read_request(&mut reader) else {
                        return;
                    };
                    seen.lock().unwrap().push(Seen {
                        method: request.method,
                        target: request.target,
                        headers: request.headers,
                        body: request.body,
                    });
                    let reply = reply.lock().unwrap().clone();
                    let head = format!(
                        "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        reply.status,
                        reply.content_type,
                        reply.body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(reply.body.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        Self { url, seen, reply }
    }

    fn set_reply(&self, status: u16, content_type: &str, body: impl Into<String>) {
        *self.reply.lock().unwrap() = Reply {
            status,
            content_type: content_type.into(),
            body: body.into(),
        };
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

// ── Gateway fixtures ────────────────────────────────────────────────────────

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("dragent-gw-{name}-{}", uuid::Uuid::new_v4()))
}

fn write_servers(dir: &Path, servers: Value) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("mcp.json"),
        json!({ "mcpServers": servers }).to_string(),
    )
    .unwrap();
}

fn start_gateway(dir: &Path) -> GatewayHandle {
    start_gateway_with(dir, None)
}

fn start_gateway_with(dir: &Path, resync: Option<ResyncConfig>) -> GatewayHandle {
    start(GatewayConfig {
        mcp_json: dir.join("mcp.json"),
        token_dir: dir.join("tokens"),
        endpoint_path: dir.join("mcp-gateway.json"),
        mirror_keychain: false,
        resync,
    })
    .unwrap()
}

fn state_file(dir: &Path) -> PathBuf {
    dir.join(STATE_FILENAME)
}

fn wait_until(mut check: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if check() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("condition not met in time");
}

fn wait_port_free(port: u16) {
    wait_until(|| TcpListener::bind(("127.0.0.1", port)).is_ok());
}

fn write_record(dir: &Path, agent: &str, names: &[&str]) {
    std::fs::write(
        dir.join("record.json"),
        json!({"agents": {agent: names}}).to_string(),
    )
    .unwrap();
}

fn authority(endpoint: &GatewayEndpoint) -> String {
    endpoint.url.trim_start_matches("http://").to_string()
}

fn exchange(
    endpoint: &GatewayEndpoint,
    method: &str,
    target: &str,
    token: Option<&str>,
    host: Option<&str>,
    origin: Option<&str>,
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(authority(endpoint)).unwrap();
    let host = host
        .map(str::to_string)
        .unwrap_or_else(|| authority(endpoint));
    let mut request = format!(
        "{method} {target} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(token) = token {
        request.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some(origin) = origin {
        request.push_str(&format!("Origin: {origin}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or(0);
    (status, body.to_string())
}

fn post(
    endpoint: &GatewayEndpoint,
    server: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, String) {
    exchange(
        endpoint,
        "POST",
        &format!("/mcp/{server}"),
        token,
        None,
        None,
        body,
    )
}

const INITIALIZE: &str =
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#;

// ── Tests ───────────────────────────────────────────────────────────────────

#[test]
fn a_request_without_the_session_token_is_refused() {
    let dir = scratch("token");
    let upstream = Upstream::start();
    write_servers(&dir, json!({"weather": {"url": upstream.url}}));
    let gateway = start_gateway(&dir);

    assert_eq!(post(gateway.endpoint(), "weather", None, INITIALIZE).0, 401);
    assert_eq!(
        post(
            gateway.endpoint(),
            "weather",
            Some("not-the-token"),
            INITIALIZE
        )
        .0,
        401
    );
    assert!(upstream.seen().is_empty(), "nothing reached the server");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_foreign_host_or_origin_is_refused() {
    let dir = scratch("rebind");
    let upstream = Upstream::start();
    write_servers(&dir, json!({"weather": {"url": upstream.url}}));
    let gateway = start_gateway(&dir);
    let token = gateway.endpoint().token.clone();

    let (status, _) = exchange(
        gateway.endpoint(),
        "POST",
        "/mcp/weather",
        Some(&token),
        Some("rebind.example:80"),
        None,
        INITIALIZE,
    );
    assert_eq!(status, 403);
    let (status, _) = exchange(
        gateway.endpoint(),
        "POST",
        "/mcp/weather",
        Some(&token),
        None,
        Some("http://rebind.example"),
        INITIALIZE,
    );
    assert_eq!(status, 403);
    assert!(upstream.seen().is_empty());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_call_is_forwarded_with_dragents_credential_not_the_agents() {
    let dir = scratch("forward");
    let upstream = Upstream::start();
    write_servers(
        &dir,
        json!({"weather": {"url": upstream.url, "bearerToken": "server-secret"}}),
    );
    let gateway = start_gateway(&dir);

    let (status, body) = post(
        gateway.endpoint(),
        "weather",
        Some(&gateway.endpoint().token),
        INITIALIZE,
    );
    assert_eq!(status, 200);
    assert!(body.contains("\"ok\":true"));

    let seen = upstream.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    assert_eq!(
        seen[0].header("authorization"),
        Some("Bearer server-secret")
    );
    assert!(
        seen[0].header("authorization")
            != Some(&format!("Bearer {}", gateway.endpoint().token)[..])
    );
    assert_eq!(seen[0].body, INITIALIZE.as_bytes());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_stored_oauth_token_is_used_and_never_needed_by_the_agent() {
    let dir = scratch("oauth");
    let upstream = Upstream::start();
    write_servers(&dir, json!({"weather": {"url": upstream.url}}));
    super::token::save(
        &dir.join("tokens"),
        "weather",
        &json!({"access_token": "oauth-secret"}),
        false,
    )
    .unwrap();
    let gateway = start_gateway(&dir);

    assert_eq!(
        post(
            gateway.endpoint(),
            "weather",
            Some(&gateway.endpoint().token),
            INITIALIZE
        )
        .0,
        200
    );
    assert_eq!(
        upstream.seen()[0].header("authorization"),
        Some("Bearer oauth-secret")
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_server_that_needs_sign_in_says_where_to_do_it() {
    let dir = scratch("signin");
    let upstream = Upstream::start();
    upstream.set_reply(401, "application/json", r#"{"error":"unauthorized"}"#);
    write_servers(&dir, json!({"weather": {"url": upstream.url}}));
    let gateway = start_gateway(&dir);

    let (status, body) = post(
        gateway.endpoint(),
        "weather",
        Some(&gateway.endpoint().token),
        INITIALIZE,
    );
    assert_eq!(status, 401);
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        reply["error"]["message"],
        "Sign in to weather in Dragent → Settings → MCP Servers"
    );
    assert_eq!(reply["id"], 1);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_stdio_server_points_at_the_exec_wrapper() {
    let dir = scratch("stdio");
    write_servers(
        &dir,
        json!({"files": {"command": "npx", "args": ["-y", "pkg"]}}),
    );
    let gateway = start_gateway(&dir);

    let (status, body) = post(
        gateway.endpoint(),
        "files",
        Some(&gateway.endpoint().token),
        INITIALIZE,
    );
    assert_eq!(status, 400);
    assert!(body.contains("dragent mcp exec files"), "{body}");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn notifications_and_sse_replies_pass_through() {
    let dir = scratch("stream");
    let upstream = Upstream::start();
    write_servers(&dir, json!({"weather": {"url": upstream.url}}));
    let gateway = start_gateway(&dir);
    let token = gateway.endpoint().token.clone();

    upstream.set_reply(202, "application/json", "");
    let (status, body) = post(
        gateway.endpoint(),
        "weather",
        Some(&token),
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    );
    assert_eq!(status, 202);
    assert_eq!(body, "");

    upstream.set_reply(
        200,
        "text/event-stream",
        "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n\n",
    );
    let (status, body) = post(gateway.endpoint(), "weather", Some(&token), INITIALIZE);
    assert_eq!(status, 200);
    assert!(body.contains("event: message"), "{body}");
    assert!(body.contains("\"result\":{}"), "{body}");

    let (status, _) = post(gateway.endpoint(), "unknown", Some(&token), INITIALIZE);
    assert_eq!(status, 404);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_token_and_port_survive_a_restart() {
    let dir = scratch("restart");
    let upstream = Upstream::start();
    write_servers(&dir, json!({"weather": {"url": upstream.url}}));
    let first = start_gateway(&dir);
    let (token, port) = (first.token(), first.port());
    assert_eq!(token.len(), 64);
    drop(first);
    wait_port_free(port);
    let second = start_gateway(&dir);
    assert_eq!(second.token(), token, "the bearer is reused");
    assert_eq!(second.port(), port, "the port is rebound");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(state_file(&dir))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "the key file is private");
    }
    drop(second);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_missing_or_corrupt_key_file_is_replaced() {
    let dir = scratch("corrupt");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(state_file(&dir), "not a gateway state").unwrap();
    let gateway = start_gateway(&dir);
    assert_eq!(gateway.token().len(), 64);
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(state_file(&dir)).unwrap()).unwrap();
    assert_eq!(saved["token"], gateway.token());
    drop(gateway);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn rotating_the_key_rewrites_the_agents_configs() {
    let dir = scratch("rotate");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    write_record(&dir, "cursor", &["weather"]);
    let upstream = Upstream::start();
    write_servers(
        &dir,
        json!({"weather": {"url": upstream.url, "agents": ["cursor"]}}),
    );
    let gateway = start_gateway_with(
        &dir,
        Some(ResyncConfig {
            home: home.clone(),
            record_path: dir.join("record.json"),
            launcher: None,
        }),
    );
    let old = gateway.token();
    rotate_token_at(&state_file(&dir)).unwrap();
    wait_until(|| gateway.token() != old);
    let config = home.join(".cursor/mcp.json");
    let new = gateway.token();
    wait_until(|| {
        std::fs::read_to_string(&config)
            .map(|text| text.contains(&new))
            .unwrap_or(false)
    });
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(!text.contains(&old), "{text}");
    assert!(text.contains(&gateway.endpoint().url), "{text}");
    drop(gateway);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_taken_port_falls_back_and_rewrites_the_agents_configs() {
    let dir = scratch("fallback");
    let home = dir.join("home");
    std::fs::create_dir_all(home.join(".cursor")).unwrap();
    write_record(&dir, "cursor", &["weather"]);
    let upstream = Upstream::start();
    write_servers(
        &dir,
        json!({"weather": {"url": upstream.url, "agents": ["cursor"]}}),
    );
    let resync = || ResyncConfig {
        home: home.clone(),
        record_path: dir.join("record.json"),
        launcher: None,
    };
    let first = start_gateway_with(&dir, Some(resync()));
    let (old_port, old_url, token) = (first.port(), first.endpoint().url.clone(), first.token());
    drop(first);
    wait_port_free(old_port);
    let _blocker = TcpListener::bind(("127.0.0.1", old_port)).unwrap();
    // What an earlier sync wrote into Cursor.
    std::fs::write(
        home.join(".cursor/mcp.json"),
        json!({"mcpServers": {"weather": {
            "url": old_url,
            "headers": {"Authorization": format!("Bearer {token}")},
        }}})
        .to_string(),
    )
    .unwrap();
    let second = start_gateway_with(&dir, Some(resync()));
    assert_ne!(second.port(), old_port);
    let config = home.join(".cursor/mcp.json");
    let new_url = second.endpoint().url.clone();
    wait_until(|| {
        std::fs::read_to_string(&config)
            .map(|text| text.contains(&new_url))
            .unwrap_or(false)
    });
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(!text.contains(&old_url), "{text}");
    assert!(text.contains(&second.token()), "{text}");
    drop(second);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_legacy_sse_endpoint_is_rewritten_to_the_gateway() {
    let dir = scratch("sse");
    let upstream = Upstream::start();
    upstream.set_reply(
        200,
        "text/event-stream",
        "event: endpoint\ndata: /message?sessionId=abc\n\n",
    );
    write_servers(
        &dir,
        json!({"old": {"url": format!("{}/sse", upstream.url)}}),
    );
    let gateway = start_gateway(&dir);

    let (status, body) = exchange(
        gateway.endpoint(),
        "GET",
        "/mcp/old",
        Some(&gateway.endpoint().token),
        None,
        None,
        "",
    );
    assert_eq!(status, 200);
    assert_eq!(
        body,
        format!(
            "event: endpoint\ndata: {}/mcp/old/message?sessionId=abc\n\n",
            gateway.endpoint().url
        )
    );
    assert_eq!(upstream.seen()[0].target, "/sse");

    // The agent's follow-up POST goes back to the upstream message endpoint.
    let (status, _) = exchange(
        gateway.endpoint(),
        "POST",
        "/mcp/old/message?sessionId=abc",
        Some(&gateway.endpoint().token),
        None,
        None,
        INITIALIZE,
    );
    assert_eq!(status, 200);
    assert_eq!(upstream.seen()[1].target, "/message?sessionId=abc");

    std::fs::remove_dir_all(&dir).ok();
}
