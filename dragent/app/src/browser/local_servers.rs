//! Development servers running on this computer, for a blank browser tab's
//! start page: what's listening (from the app's port scan, without agents'
//! or desktop apps' own ports), the tool that serves it, the page's own
//! title and the folder it runs in.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dragent_workspace_model::BrowserUrl;

/// One server on the start page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalServer {
    pub url: BrowserUrl,
    /// Every port it listens on, lowest first; the first is the one opened.
    pub ports: Vec<u16>,
    /// The tool that serves it ("Vite", "Next.js"), else the program.
    pub name: String,
    /// The page's `<title>`, when it has one.
    pub title: Option<String>,
    /// The last part of the folder it runs in.
    pub folder: Option<String>,
}

impl LocalServer {
    /// The name shown big: the page's title, else the tool's name.
    pub(crate) fn label(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }

    /// "localhost:3000", or every port when it listens on several.
    pub(crate) fn address_label(&self) -> String {
        self.ports
            .iter()
            .map(|port| format!("localhost:{port}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The servers running now. Blocking (it may read page titles), so call it
/// off the UI thread.
pub(crate) fn scan() -> Vec<LocalServer> {
    #[cfg(target_family = "wasm")]
    {
        Vec::new()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use crate::workspace::listening_ports;
        listening_ports::wait_for_first_scan();
        listening_ports::dev_servers()
            .into_iter()
            .filter_map(|server| {
                let url =
                    BrowserUrl::parse(&format!("http://localhost:{}", server.ports[0])).ok()?;
                Some(LocalServer {
                    url,
                    title: page_title(&server),
                    ports: server.ports,
                    name: server.kind,
                    folder: server.folder,
                })
            })
            .collect()
    }
}

/// Bundlers whose port serves no page of its own.
fn is_bundler_only(name: &str) -> bool {
    matches!(name, "Metro" | "Expo")
}

/// How long a read title stays good before it is read again: each read is a
/// request in the server's own log. A page without one yet (still building)
/// is asked again sooner.
const TITLE_FRESH: Duration = Duration::from_secs(300);
const NO_TITLE_FRESH: Duration = Duration::from_secs(15);

type Titles = Mutex<HashMap<(u32, u16), (Instant, Option<String>)>>;

fn titles() -> &'static Titles {
    static CACHE: std::sync::OnceLock<Titles> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The title already read for a server. Never waits.
pub(crate) fn known_title(pid: u32, port: u16) -> Option<String> {
    titles().lock().ok()?.get(&(pid, port))?.1.clone()
}

/// The title of the page `server` serves, from the page itself (read once
/// in a while, never more than a short wait).
#[cfg(not(target_family = "wasm"))]
pub(crate) fn page_title(server: &crate::workspace::listening_ports::DevServer) -> Option<String> {
    if is_bundler_only(&server.kind) {
        return None;
    }
    let key = (server.pid, server.ports[0]);
    if let Some((at, title)) = titles().lock().ok()?.get(&key) {
        let fresh = if title.is_some() {
            TITLE_FRESH
        } else {
            NO_TITLE_FRESH
        };
        if at.elapsed() < fresh {
            return title.clone();
        }
    }
    let title = fetch_title(key.1);
    if let Ok(mut cache) = titles().lock() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(key, (Instant::now(), title.clone()));
    }
    title
}

#[cfg(not(target_family = "wasm"))]
fn fetch_title(port: u16) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{Ipv6Addr, SocketAddr, TcpStream};
    // Some tools listen on one of the two loopback addresses only.
    let mut stream = [
        SocketAddr::from(([127, 0, 0, 1], port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ]
    .iter()
    .find_map(|address| TcpStream::connect_timeout(address, Duration::from_millis(300)).ok())?;
    stream
        .set_read_timeout(Some(Duration::from_millis(800)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(300)))
        .ok()?;
    let request = format!(
        "GET / HTTP/1.0\r\nHost: localhost:{port}\r\nAccept: text/html\r\nUser-Agent: Dragent\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut body = Vec::new();
    let mut chunk = [0u8; 8192];
    while body.len() < 64 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => body.extend_from_slice(&chunk[..read]),
        }
        if contains_title_end(&body) {
            break;
        }
    }
    extract_title(&String::from_utf8_lossy(&body))
}

fn contains_title_end(body: &[u8]) -> bool {
    body.windows(8)
        .any(|window| window.eq_ignore_ascii_case(b"</title>"))
}

/// The text of an HTML page's `<title>`, tidied; `None` for none or empty.
pub(crate) fn extract_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title>")?;
    let raw = &html[start..end];
    let decoded = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ");
    let title = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_page_title() {
        assert_eq!(
            extract_title("<html><head><TITLE>\n  My  App &amp; Co </TITLE></head>"),
            Some("My App & Co".to_string())
        );
        assert_eq!(extract_title("<title></title>"), None);
        assert_eq!(extract_title("<p>no title</p>"), None);
    }
}
