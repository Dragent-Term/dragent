//! Gives a web page saved in a project an address of its own, so it shows
//! with its styles, scripts and pictures.
//!
//! The page is code somebody (often an agent) wrote, so it is kept apart:
//!
//! - It answers this computer only, and only under a folder's own secret
//!   address, so no other page can guess its way in.
//! - It hands out what pages are made of. Hidden files, files named after a
//!   secret, any other kind of file and links out of the folder are refused.
//! - A page has no origin (`Content-Security-Policy: sandbox`): it can use the
//!   project's styles, scripts and pictures, and can't read its files.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use dragent_workspace_model::BrowserUrl;

use crate::remote_fs;

/// The most a request's own lines may take.
const LONGEST_REQUEST: u64 = 16 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);
const SEALED: &str =
    "sandbox allow-scripts allow-forms allow-modals allow-popups allow-popups-to-escape-sandbox allow-downloads";

#[derive(Default)]
struct Given {
    /// Each folder's secret address.
    folders: HashMap<PathBuf, String>,
    /// Pages with edits that aren't saved yet, as they read in the editor.
    drafts: HashMap<PathBuf, String>,
}

struct Server {
    port: u16,
    given: Arc<Mutex<Given>>,
}

fn server() -> Option<&'static Server> {
    static SERVER: OnceLock<Option<Server>> = OnceLock::new();
    SERVER
        .get_or_init(|| {
            start()
                .map_err(|error| log::warn!("[page] no server: {error}"))
                .ok()
        })
        .as_ref()
}

fn locked(given: &Mutex<Given>) -> MutexGuard<'_, Given> {
    given.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Whether `path` is a web page.
pub fn is_page(path: &Path) -> bool {
    matches!(ending(path).as_str(), "html" | "htm" | "xhtml")
}

/// The address `file` of `folder` is at while the app runs.
pub fn address(folder: &Path, file: &Path) -> Option<BrowserUrl> {
    let server = server()?;
    let secret = locked(&server.given)
        .folders
        .entry(folder.to_path_buf())
        .or_insert_with(|| uuid::Uuid::new_v4().simple().to_string())
        .clone();
    let mut url = url::Url::parse(&format!("http://127.0.0.1:{}", server.port)).ok()?;
    {
        let mut parts = url.path_segments_mut().ok()?;
        parts.clear().push(&secret);
        for part in file.components() {
            let Component::Normal(name) = part else {
                return None;
            };
            parts.push(name.to_str()?);
        }
    }
    BrowserUrl::parse(url.as_str()).ok()
}

/// Whether `url` is one of ours. It is gone once the app quits.
pub fn is_ours(url: &str) -> bool {
    server_port().is_some_and(|port| url.starts_with(&format!("http://127.0.0.1:{port}/")))
}

fn server_port() -> Option<u16> {
    server().map(|server| server.port)
}

/// `file` reads `text` until it is saved; `None` reads the disk again.
pub fn set_draft(file: &Path, text: Option<String>) {
    let Some(server) = server() else { return };
    let mut given = locked(&server.given);
    match text {
        Some(text) => given.drafts.insert(file.to_path_buf(), text),
        None => given.drafts.remove(file),
    };
}

fn start() -> std::io::Result<Server> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let given = Arc::<Mutex<Given>>::default();
    let shared = given.clone();
    std::thread::Builder::new()
        .name("page-server".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let given = shared.clone();
                crate::bg::detach(move || {
                    if let Err(error) = answer(stream, port, &given) {
                        log::debug!("[page] {error}");
                    }
                });
            }
        })?;
    Ok(Server { port, given })
}

#[derive(Default, Debug, PartialEq)]
struct Asked {
    head: bool,
    path: String,
    host: String,
    range: Option<String>,
    /// Read by a script rather than used by the page.
    by_script: bool,
}

fn read_request(input: impl Read) -> Option<Asked> {
    let mut lines = BufReader::new(input.take(LONGEST_REQUEST)).lines();
    let first = lines.next()?.ok()?;
    let mut words = first.split(' ');
    let head = match words.next()? {
        "GET" => false,
        "HEAD" => true,
        _ => return None,
    };
    let path = words.next()?.split(['?', '#']).next()?.to_string();
    let mut asked = Asked {
        head,
        path,
        ..Default::default()
    };
    for line in lines {
        let line = line.ok()?;
        if line.is_empty() {
            return Some(asked);
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => asked.host = value.to_string(),
            "range" => asked.range = Some(value.to_string()),
            "sec-fetch-dest" => asked.by_script = value == "empty",
            _ => {}
        }
    }
    None
}

fn answer(mut stream: TcpStream, port: u16, given: &Mutex<Given>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let Some(asked) = read_request(&stream) else {
        return refuse(&mut stream);
    };
    // Another site's name can be made to lead here; its page still says it.
    if asked.host != format!("127.0.0.1:{port}") {
        return refuse(&mut stream);
    }
    let Some((kind, body)) = find(&asked.path, given) else {
        return refuse(&mut stream);
    };
    let (status, part, whole) = match asked
        .range
        .as_deref()
        .and_then(|range| span(range, body.len()))
    {
        Some(part) => ("206 Partial Content", part, false),
        None => ("200 OK", 0..body.len(), true),
    };
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: {SEALED}\r\nConnection: close\r\n",
        part.len()
    );
    if !whole {
        head += &format!(
            "Content-Range: bytes {}-{}/{}\r\n",
            part.start,
            part.end - 1,
            body.len()
        );
    }
    // A page without an origin needs this for its own modules and fonts.
    if may_share(kind, asked.by_script) {
        head += "Access-Control-Allow-Origin: *\r\n";
    }
    stream.write_all(format!("{head}\r\n").as_bytes())?;
    if !asked.head {
        stream.write_all(&body[part])?;
    }
    stream.flush()
}

fn refuse(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

/// A script may load modules, never read the project's files.
fn may_share(kind: &str, by_script: bool) -> bool {
    kind == "application/wasm"
        || !by_script
            && ["text/javascript", "text/css", "font/", "image/"]
                .iter()
                .any(|of| kind.starts_with(of))
}

/// `bytes=a-b` in a file of `length`, as media players ask.
fn span(range: &str, length: usize) -> Option<std::ops::Range<usize>> {
    let (from, to) = range.strip_prefix("bytes=")?.split_once('-')?;
    let (from, to) = if from.is_empty() {
        (length.saturating_sub(to.parse().ok()?), length)
    } else {
        let to = if to.is_empty() {
            length
        } else {
            to.parse::<usize>().ok()?.saturating_add(1)
        };
        (from.parse().ok()?, to.min(length))
    };
    (from < to).then_some(from..to)
}

fn find(path: &str, given: &Mutex<Given>) -> Option<(&'static str, Vec<u8>)> {
    let (secret, inside) = path.strip_prefix('/')?.split_once('/')?;
    let folder = locked(given)
        .folders
        .iter()
        .find(|(_, own)| own.as_str() == secret)
        .map(|(folder, _)| folder.clone())?;
    let inside = PathBuf::from(plain(inside)?);
    let mut file = folder.join(&inside);
    if !allowed(&inside) {
        return None;
    }
    let remote = remote_fs::is_remote(&file);
    if remote && remote_fs::is_dir(&file) || !remote && file.is_dir() {
        file.push("index.html");
    }
    let kind = kind_of(&file)?;
    if let Some(draft) = locked(given).drafts.get(&file) {
        return Some((kind, draft.clone().into_bytes()));
    }
    if remote {
        return remote_fs::read(&file).ok().map(|body| (kind, body));
    }
    let real = file.canonicalize().ok()?;
    let top = folder.canonicalize().ok()?;
    let real_inside = real.strip_prefix(&top).ok()?;
    if !allowed(real_inside) || kind_of(&real).is_none() || !real.is_file() {
        return None;
    }
    std::fs::read(&real).ok().map(|body| (kind, body))
}

/// Inside the folder, not hidden, and not named after a secret.
fn allowed(inside: &Path) -> bool {
    inside.components().all(|part| match part {
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            let stem = name.split('.').next().unwrap_or_default();
            // A sign-in page's own style or picture is fine; its data isn't.
            let data = matches!(
                ending(Path::new(name.as_ref())).as_str(),
                "json" | "txt" | "csv" | "xml"
            );
            !name.starts_with('.')
                && !(data && crate::agent::terminal_helper::secrets::names_a_secret(stem))
        }
        _ => false,
    })
}

/// `%20` and the like, back to what they stand for.
fn plain(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%' {
            let code = std::str::from_utf8(after.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(code, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains(['\0', '\\']))
}

fn ending(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

/// What pages are made of, and nothing else.
fn kind_of(path: &Path) -> Option<&'static str> {
    Some(match ending(path).as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "xhtml" => "application/xhtml+xml; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "json" | "map" | "webmanifest" => "application/json; charset=utf-8",
        "txt" | "csv" => "text/plain; charset=utf-8",
        "xml" => "text/xml; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

/// Whether a change to `path` can change how a page looks.
pub fn is_part_of_a_page(path: &Path) -> bool {
    kind_of(path).is_some()
        && !path.components().any(|part| {
            let name = part.as_os_str().to_string_lossy();
            name.starts_with('.') || name == "node_modules"
        })
}

#[cfg(test)]
#[path = "file_server_tests.rs"]
mod tests;
