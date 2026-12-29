//! A remote agent's conversation, readable here.
//!
//! An agent writes its conversation on the machine it runs on. For a tab on
//! an SSH machine this keeps a private copy of that one conversation on this
//! computer while it is being looked at, so [`crate::agent_transcript`]
//! reads it exactly like a local one. The machine sends the conversation
//! once and then only what is added (`remote_transcript/follow.sh`, and
//! `follow.py` for agents that keep a database), over an SSH connection of
//! its own: sharing the machine's main one, a long conversation on a slow
//! network held up everything else until the machine counted as lost.
//! Nothing is installed there and nothing is changed.
//!
//! [`view`] is asked again and again while the chat is shown; when it stops
//! being asked, the copy and the stream end.
use crate::agent_transcript::{self, Source};
use crate::remote::{quote, RemoteConnection};
use diesel::prelude::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

const SCRIPT: &str = include_str!("remote_transcript/follow.sh");
const DATABASE_READER: &str = include_str!("remote_transcript/follow.py");
/// Of a long conversation its end is sent first, to be shown at once…
const FIRST: u64 = 256 * 1024;
/// …and then all of it, up to this much.
const MOST: u64 = 16 * 1024 * 1024;
/// No frame is larger; a header saying so means the stream is broken.
const FRAME_LIMIT: u64 = 512 * 1024 * 1024;
/// A conversation nobody asked about for this long is let go.
const UNUSED: Duration = Duration::from_secs(60);
/// Between two attempts after the stream ended.
const RETRY: Duration = Duration::from_secs(3);

/// Which conversation to follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub provider: String,
    /// `None`: the newest one in `cwd`.
    pub conversation: Option<String>,
    /// The agent's folder on its machine.
    pub cwd: String,
    /// The account profile it runs under, if not the machine's own sign-in.
    pub profile: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    /// Nothing has arrived yet.
    Loading,
    /// The machine has no such conversation (yet).
    Missing,
    /// This agent's conversation can't be read on that machine.
    Unreadable,
    Ready(Source),
}

struct State {
    view: View,
    ended: Option<Instant>,
    used: Instant,
    /// Dropping it ends the stream, here and on the machine.
    stream: Option<crate::remote::Followed>,
    closed: bool,
}

/// How far into which file the copy goes, so a new stream carries on there.
type Reached = Option<(String, u64)>;

struct Follower {
    target: Target,
    connection: Mutex<Arc<RemoteConnection>>,
    reached: Mutex<Reached>,
    copy: PathBuf,
    state: Mutex<State>,
}

impl Follower {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn connection(&self) -> MutexGuard<'_, Arc<RemoteConnection>> {
        self.connection.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn close(&self) {
        let stream = {
            let mut state = self.state();
            state.closed = true;
            state.stream.take()
        };
        drop(stream);
        remove_copy(&self.copy);
    }
}

fn followers() -> MutexGuard<'static, HashMap<Uuid, Arc<Follower>>> {
    static ALL: OnceLock<Mutex<HashMap<Uuid, Arc<Follower>>>> = OnceLock::new();
    ALL.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// Pane `pane`'s conversation as last received, following it from now on.
/// Never waits for the machine. May start a process: not for the UI thread.
pub fn view(pane: Uuid, connection: &Arc<RemoteConnection>, target: Target) -> View {
    if target.conversation.is_none() && !agent_transcript::reads_latest(&target.provider) {
        // It may still report which conversation it is in.
        return match crate::agent_recovery::builtin(&target.provider) {
            Some(_) => View::Missing,
            None => View::Unreadable,
        };
    }
    let mut all = followers();
    let mut previous = None;
    if let Some(follower) = all.get(&pane) {
        // A machine that reconnected is the same machine.
        let same = follower.target == target && follower.connection().host == connection.host;
        let mut state = follower.state();
        state.used = Instant::now();
        if same {
            if connection.is_suspended() {
                let stream = state.stream.take();
                let view = state.view.clone();
                drop(state);
                drop(all);
                drop(stream);
                return view;
            }
            *follower.connection() = connection.clone();
            let retry = state.ended.is_some_and(|at| at.elapsed() >= RETRY);
            if retry {
                state.ended = None;
            }
            let view = state.view.clone();
            drop(state);
            if retry {
                start(follower.clone());
            }
            return view;
        }
        drop(state);
        previous = all.remove(&pane);
    }
    if connection.is_suspended() {
        drop(all);
        if let Some(previous) = previous {
            previous.close();
        }
        return View::Loading;
    }
    let database = matches!(target.provider.as_str(), "opencode" | "mimo");
    let follower = Arc::new(Follower {
        // Its own name each time: an ending stream never touches a new copy.
        copy: copies().join(format!(
            "{}.{}",
            Uuid::new_v4().simple(),
            if database { "db" } else { "jsonl" }
        )),
        target,
        connection: Mutex::new(connection.clone()),
        reached: Mutex::new(None),
        state: Mutex::new(State {
            view: View::Loading,
            ended: None,
            used: Instant::now(),
            stream: None,
            closed: false,
        }),
    });
    all.insert(pane, follower.clone());
    drop(all);
    if let Some(previous) = previous {
        previous.close();
    }
    start(follower);
    let_go_of_unused();
    View::Loading
}

fn start(follower: Arc<Follower>) {
    let spawned = std::thread::Builder::new()
        .name("remote-transcript".into())
        .spawn({
            let follower = follower.clone();
            move || {
                if let Err(error) = run(&follower) {
                    log::debug!("[remote-transcript] {}: {error}", follower.target.provider);
                }
                let stream = {
                    let mut state = follower.state();
                    state.ended = Some(Instant::now());
                    state.stream.take()
                };
                drop(stream);
                if follower.state().closed {
                    remove_copy(&follower.copy);
                }
            }
        });
    if spawned.is_err() {
        follower.state().ended = Some(Instant::now());
    }
}

fn run(follower: &Follower) -> Result<(), String> {
    let connection = follower.connection().clone();
    let reached = follower
        .reached
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let mut stream = connection.follow(&script(&follower.target, &reached))?;
    let output = stream.stdout().ok_or("no output")?;
    {
        let mut state = follower.state();
        if state.closed {
            return Ok(());
        }
        state.stream = Some(stream);
    }
    receive(
        BufReader::new(output),
        &follower.target,
        &follower.copy,
        |view, reached| {
            if reached.is_some() {
                *follower.reached.lock().unwrap_or_else(|p| p.into_inner()) = reached;
            }
            let mut state = follower.state();
            state.view = view;
            !state.closed
        },
    )
}

/// One thread for every stream: ends those nobody looks at.
fn let_go_of_unused() {
    static RUNNING: Mutex<bool> = Mutex::new(false);
    let mut running = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
    if *running {
        return;
    }
    *running = std::thread::Builder::new()
        .name("remote-transcript-idle".into())
        .spawn(|| loop {
            std::thread::sleep(Duration::from_secs(10));
            let unused: Vec<_> = {
                let mut all = followers();
                let panes: Vec<Uuid> = all
                    .iter()
                    .filter(|(_, f)| f.state().used.elapsed() > UNUSED)
                    .map(|(pane, _)| *pane)
                    .collect();
                panes
                    .into_iter()
                    .filter_map(|pane| all.remove(&pane))
                    .collect()
            };
            for follower in unused {
                follower.close();
            }
        })
        .is_ok();
}

/// Where the copies are kept, readable only by this person. Copies left by
/// a run that never ended properly are removed once a day old.
fn copies() -> PathBuf {
    let dir = dragent_paths::organisation_dir().join("remote-transcripts");
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| {
            SystemTime::now()
                .duration_since(at)
                .is_ok_and(|age| age > Duration::from_secs(86_400))
        });
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    dir
}

fn remove_copy(copy: &Path) {
    let _ = std::fs::remove_file(copy);
    let _ = std::fs::remove_file(copy.with_extension("part"));
    let _ = std::fs::remove_file(copy.with_extension("db-journal"));
}

fn script(target: &Target, reached: &Reached) -> String {
    let cwd = Path::new(&target.cwd);
    let folder = match target.provider.as_str() {
        "cursor-agent" => agent_transcript::cursor_project_folder(cwd),
        _ => agent_transcript::claude_project_folder(cwd),
    };
    let id = target.conversation.as_deref().unwrap_or_default();
    let base = target.profile.map_or_else(
        || "''".to_string(),
        // `agent_accounts::root()` of the runtime there.
        |id| {
            format!(
                "\"$HOME\"/.dragent/remote/runtime-v{}{}/agent-accounts/{id}",
                crate::protocol::PROTOCOL_VERSION,
                crate::remote::runtime_scope(),
            )
        },
    );
    let reader = if matches!(target.provider.as_str(), "opencode" | "mimo") {
        DATABASE_READER
    } else {
        ""
    };
    let (last, sent) = reached
        .as_ref()
        .map_or(("", 0), |(file, size)| (file.as_str(), *size));
    format!(
        "last={}\nsent={sent}\nfirst={FIRST}\nprovider={}\nid={}\ncwd={}\nfolder={}\nbase={base}\nmost={MOST}\nreader={}\n{SCRIPT}",
        quote(last),
        quote(&target.provider),
        quote(id),
        quote(&target.cwd),
        quote(&folder),
        quote(reader),
    )
}

/// Take in frames until the stream ends, keeping `copy` up to date. `show`
/// hears what there is to read after each one and says whether to go on.
///
/// `N` no such conversation · `E` not readable there · `F <new> <bytes>
/// <size> <file>` the file (`new` = 1) or what was added to it, and how long
/// it is now · `D <bytes>` changed
/// database rows · `J <bytes>` all of a conversation's rows.
fn receive(
    mut input: impl BufRead,
    target: &Target,
    copy: &Path,
    mut show: impl FnMut(View, Reached) -> bool,
) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    loop {
        let mut header = String::new();
        if input.read_line(&mut header).map_err(text)? == 0 {
            return Ok(());
        }
        let words: Vec<&str> = header.trim_end_matches('\n').splitn(5, ' ').collect();
        let mut reached = None;
        let mut body = |bytes: &str| -> Result<Vec<u8>, String> {
            let count: u64 = bytes.parse().map_err(|_| "broken frame".to_string())?;
            if count > FRAME_LIMIT {
                return Err("broken frame".into());
            }
            let mut data = Vec::new();
            if input
                .by_ref()
                .take(count)
                .read_to_end(&mut data)
                .map_err(text)? as u64
                != count
            {
                return Err("the stream was cut".into());
            }
            Ok(data)
        };
        let source = |session| {
            View::Ready(Source {
                path: copy.to_path_buf(),
                provider: target.provider.clone(),
                session,
            })
        };
        let view = match words.as_slice() {
            ["N"] => View::Missing,
            ["E"] => View::Unreadable,
            ["F", new, bytes, size, file] => {
                let data = body(bytes)?;
                write_file(copy, &data, *new == "1").map_err(text)?;
                reached = Some((file.to_string(), size.parse().map_err(|_| "broken frame")?));
                source(target.conversation.clone())
            }
            ["D", bytes] => {
                let rows: Rows =
                    serde_json::from_slice(&body(bytes)?).map_err(|e| e.to_string())?;
                store(copy, &rows).map_err(|e| e.to_string())?;
                source(Some(rows.session))
            }
            ["J", bytes] => {
                let data = body(bytes)?;
                let rows: Vec<Joined> = if data.is_empty() {
                    Vec::new()
                } else {
                    serde_json::from_slice(&data).map_err(|e| e.to_string())?
                };
                match Rows::from_joined(rows) {
                    Some(rows) => {
                        store(copy, &rows).map_err(|e| e.to_string())?;
                        source(Some(rows.session))
                    }
                    None => View::Missing,
                }
            }
            _ => return Err("broken frame".into()),
        };
        if !show(view, reached) {
            return Ok(());
        }
    }
}

fn private(options: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// A new file appears whole, in place of the old one; additions go at the end.
fn write_file(copy: &Path, data: &[u8], new: bool) -> std::io::Result<()> {
    if !new {
        return private(std::fs::OpenOptions::new().append(true).create(true))
            .open(copy)?
            .write_all(data);
    }
    let part = copy.with_extension("part");
    private(
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true),
    )
    .open(&part)?
    .write_all(data)?;
    std::fs::rename(&part, copy)
}

/// Changed rows of a conversation kept in a database.
#[derive(Debug, Default, Deserialize)]
struct Rows {
    reset: bool,
    session: String,
    /// id, time created, data.
    messages: Vec<(String, i64, String)>,
    /// id, message id, data.
    parts: Vec<(String, String, String)>,
}

/// One message with one of its parts, as `opencode db` prints them.
#[derive(Debug, Deserialize)]
struct Joined {
    session: String,
    message: String,
    at: i64,
    data: String,
    part: Option<String>,
    body: Option<String>,
}

impl Rows {
    fn from_joined(joined: Vec<Joined>) -> Option<Self> {
        let mut rows = Rows {
            reset: true,
            session: joined.first()?.session.clone(),
            ..Default::default()
        };
        for row in joined {
            if let (Some(part), Some(body)) = (row.part, row.body) {
                rows.parts.push((part, row.message.clone(), body));
            }
            rows.messages.push((row.message, row.at, row.data));
        }
        Some(rows)
    }
}

/// Put `rows` into the copy, with the columns the conversation is read by.
fn store(copy: &Path, rows: &Rows) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use diesel::connection::SimpleConnection;
    use diesel::sql_types::{BigInt, Text};
    private(std::fs::OpenOptions::new().append(true).create(true)).open(copy)?;
    let mut db = diesel::SqliteConnection::establish(&copy.to_string_lossy())?;
    db.batch_execute("PRAGMA busy_timeout = 3000; PRAGMA synchronous = OFF;")?;
    db.immediate_transaction(|db| {
        db.batch_execute(
            "CREATE TABLE IF NOT EXISTS message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL, time_created INTEGER NOT NULL, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS part (id TEXT PRIMARY KEY, message_id TEXT NOT NULL, data TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS part_message ON part (message_id, id);",
        )?;
        if rows.reset {
            db.batch_execute("DELETE FROM part; DELETE FROM message;")?;
        }
        for (id, at, data) in &rows.messages {
            diesel::sql_query("INSERT OR REPLACE INTO message (id, session_id, time_created, data) VALUES (?, ?, ?, ?)")
                .bind::<Text, _>(id)
                .bind::<Text, _>(&rows.session)
                .bind::<BigInt, _>(at)
                .bind::<Text, _>(data)
                .execute(db)?;
        }
        for (id, message, data) in &rows.parts {
            diesel::sql_query("INSERT OR REPLACE INTO part (id, message_id, data) VALUES (?, ?, ?)")
                .bind::<Text, _>(id)
                .bind::<Text, _>(message)
                .bind::<Text, _>(data)
                .execute(db)?;
        }
        Ok::<_, diesel::result::Error>(())
    })?;
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "remote_transcript/tests.rs"]
mod tests;
