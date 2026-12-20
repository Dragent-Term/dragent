//! One agent request, forwarded to the MCP server it names with Dragent's
//! own credential attached. The agent only ever holds the gateway's bearer.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use url::Url;

use crate::mcp_config::McpServerEntry;

use super::http::{self, Request};
use super::token;
use super::{GatewayState, encode_path_segment, error_body, json_headers};

/// Connecting to a slow server shouldn't hang an agent for minutes; a
/// connected request is left without a read timeout so long tool calls and
/// SSE streams can run.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Agent headers the upstream server understands. Everything else - above
/// all `Authorization` and `Host` - is Dragent's to decide.
const FORWARDED: [&str; 5] = [
    "content-type",
    "accept",
    "mcp-session-id",
    "mcp-protocol-version",
    "last-event-id",
];

/// Upstream headers passed back to the agent.
const RETURNED: [&str; 6] = [
    "content-type",
    "mcp-session-id",
    "www-authenticate",
    "cache-control",
    "last-event-id",
    "retry-after",
];

pub fn serve(
    stream: &mut TcpStream,
    state: &GatewayState,
    entry: &McpServerEntry,
    suffix: &str,
    request: &Request,
) -> std::io::Result<()> {
    let Ok(base) = Url::parse(entry.command.trim()) else {
        let message = format!("“{}” has no valid address.", entry.name);
        return http::write_response(
            stream,
            502,
            &json_headers(),
            error_body(&request.body, &message).as_bytes(),
        );
    };
    let legacy = base.path().trim_end_matches('/').ends_with("/sse");
    let Some(upstream) = upstream_url(&base, legacy, suffix, request.query()) else {
        let message = format!("Couldn't build an address for “{}”.", entry.name);
        return http::write_response(
            stream,
            502,
            &json_headers(),
            error_body(&request.body, &message).as_bytes(),
        );
    };

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .build();
    let static_token = entry
        .bearer_token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string);
    let mut credential = static_token.clone().or_else(|| {
        token::valid_access_token(&state.token_dir, &entry.name, state.mirror_keychain)
    });
    let mut result = send(&agent, &upstream, request, credential.as_deref());
    if unauthorized(&result) && static_token.is_none() {
        if let Some(refreshed) =
            token::refresh_now(&state.token_dir, &entry.name, state.mirror_keychain)
        {
            credential = token::access_token(&refreshed);
            result = send(&agent, &upstream, request, credential.as_deref());
        }
    }

    match result {
        Ok(response) if response.status() == 401 => sign_in(stream, entry, request),
        Ok(response) => write_upstream(stream, state, entry, response, legacy, &base, request),
        Err(ureq::Error::Status(401, _)) => sign_in(stream, entry, request),
        Err(ureq::Error::Status(_, response)) => {
            write_upstream(stream, state, entry, response, false, &base, request)
        }
        Err(ureq::Error::Transport(error)) => {
            let message = format!("Couldn't reach “{}”: {error}", entry.name);
            http::write_response(
                stream,
                502,
                &json_headers(),
                error_body(&request.body, &message).as_bytes(),
            )
        }
    }
}

fn send(
    agent: &ureq::Agent,
    url: &Url,
    request: &Request,
    credential: Option<&str>,
) -> Result<ureq::Response, ureq::Error> {
    let mut outgoing = agent.request(&request.method, url.as_str());
    for (name, value) in &request.headers {
        if FORWARDED.contains(&name.as_str()) {
            outgoing = outgoing.set(name, value);
        }
    }
    if let Some(token) = credential {
        outgoing = outgoing.set("Authorization", &format!("Bearer {token}"));
    }
    if request.body.is_empty() {
        outgoing.call()
    } else {
        outgoing.send_bytes(&request.body)
    }
}

fn unauthorized(result: &Result<ureq::Response, ureq::Error>) -> bool {
    match result {
        Ok(response) => response.status() == 401,
        Err(ureq::Error::Status(401, _)) => true,
        _ => false,
    }
}

/// Where a downstream request goes upstream. Legacy SSE servers serve the
/// stream at `/sse` and take messages at a separate path the stream names, so
/// anything after `/mcp/<server>` is mapped onto the upstream origin.
fn upstream_url(base: &Url, legacy: bool, suffix: &str, query: Option<&str>) -> Option<Url> {
    let mut url = base.clone();
    if legacy && !suffix.is_empty() && suffix != "/" {
        let (path, suffix_query) = match suffix.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (suffix, None),
        };
        url.set_path(path);
        url.set_query(suffix_query.or(query));
        return Some(url);
    }
    if !suffix.is_empty() && suffix != "/" {
        return base.join(suffix).ok();
    }
    if let Some(query) = query {
        url.set_query(Some(query));
    }
    Some(url)
}

fn write_upstream(
    stream: &mut TcpStream,
    state: &GatewayState,
    entry: &McpServerEntry,
    response: ureq::Response,
    rewrite_endpoint: bool,
    base: &Url,
    request: &Request,
) -> std::io::Result<()> {
    let status = response.status();
    let mut headers = Vec::new();
    for name in RETURNED {
        for value in response.all(name) {
            headers.push((name.to_string(), value.to_string()));
        }
    }
    if status == 401 {
        // A rejected upstream credential is not something the agent can fix.
        return sign_in(stream, entry, request);
    }
    http::write_stream_head(stream, status, &headers)?;
    let reader = response.into_reader();
    if rewrite_endpoint {
        let gateway = format!(
            "{}/mcp/{}",
            state.endpoint.url.trim_end_matches('/'),
            encode_path_segment(&entry.name)
        );
        copy_rewriting_endpoint(reader, stream, &gateway, base)
    } else {
        copy(reader, stream)
    }
}

fn copy(mut reader: impl Read, writer: &mut impl Write) -> std::io::Result<()> {
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        writer.write_all(&buffer[..read])?;
        writer.flush()?;
    }
}

/// Legacy SSE: the stream announces where to POST messages, and that address
/// must point back at the gateway, not the upstream server.
fn copy_rewriting_endpoint(
    reader: impl Read,
    writer: &mut impl Write,
    gateway_base: &str,
    upstream_base: &Url,
) -> std::io::Result<()> {
    use std::io::{BufRead, BufReader};
    let mut event = String::new();
    for line in BufReader::new(reader).lines() {
        let line = line?;
        let mut output = line.clone();
        if let Some(data) = line.strip_prefix("data:") {
            if event.trim() == "endpoint" {
                let data = data.trim();
                let target = Url::parse(data).or_else(|_| upstream_base.join(data));
                if let Ok(target) = target {
                    let mut rest = target.path().to_string();
                    if let Some(query) = target.query() {
                        rest.push('?');
                        rest.push_str(query);
                    }
                    output = format!("data: {gateway_base}{rest}");
                }
            }
        } else if let Some(kind) = line.strip_prefix("event:") {
            event = kind.trim().to_string();
        } else if line.is_empty() {
            event.clear();
        }
        writeln!(writer, "{output}")?;
        writer.flush()?;
    }
    Ok(())
}

fn sign_in(
    stream: &mut TcpStream,
    entry: &McpServerEntry,
    request: &Request,
) -> std::io::Result<()> {
    let message = format!(
        "Sign in to {} in Dragent → Settings → MCP Servers",
        entry.name
    );
    let mut headers = json_headers();
    headers.push(("WWW-Authenticate".into(), "Bearer".into()));
    http::write_response(
        stream,
        401,
        &headers,
        error_body(&request.body, &message).as_bytes(),
    )
}
