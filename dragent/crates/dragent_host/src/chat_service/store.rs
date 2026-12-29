//! A chat on disk: its own folder with `chat.json` (the record, written by
//! replace) and `events.jsonl` (what happened, one entry a line, only ever
//! added to).

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::chat::{Chat, ChatEvent, Entry};

/// The folder holding every chat's folder, in the organisation's data folder.
pub const CHATS_DIR: &str = "chats";
const RECORD_FILE: &str = "chat.json";
const LOG_FILE: &str = "events.jsonl";
/// Entries bigger than this lose their bulk (a tool's input or output), so a
/// page of them always fits in one message to the app.
const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;
/// A page of entries stops growing here, whatever was asked for.
const MAX_PAGE_BYTES: u64 = 8 * 1024 * 1024;

/// `chat.json`: the chat as everyone sees it, and what only the service needs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Saved {
    #[serde(flatten)]
    pub chat: Chat,
    /// The message of the last turn, when it certainly never reached the
    /// agent: continuing sends it.
    #[serde(default)]
    pub undelivered: Option<Uuid>,
    /// The agent was cut off in its last turn and hasn't been asked anything
    /// since: there is something to continue.
    #[serde(default)]
    pub cut_off: bool,
    /// Where the agent's conversation stood after each turn still in the
    /// chat, oldest first.
    #[serde(default)]
    pub stands: Vec<Stand>,
    /// The next agent starts in a copy of the conversation as it stood then,
    /// instead of in the chat's own session.
    #[serde(default)]
    pub start_from: Option<Point>,
    /// What the next agent is told before its first message: the conversation
    /// so far, in words. For the agent only; cleared once it has heard it.
    #[serde(default)]
    pub opening: Option<String>,
    /// Sessions of agents that handed the chat over, to go on in when they
    /// come back to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Left>,
    /// Turns up to this one happened in a terminal: where the agent stood
    /// after each of them isn't known.
    #[serde(default)]
    pub from_terminal: u64,
}

/// Where an agent stood when it handed the chat over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Left {
    pub agent: String,
    pub account: String,
    pub session: String,
    /// The last turn and entry its session knows of.
    pub turn: u64,
    pub seq: u64,
}

/// The agent's conversation at the end of a turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stand {
    pub turn: u64,
    /// `None`: the agent had said nothing yet.
    pub point: Option<Point>,
    /// The agent whose session `point` is in, by CLI name. Empty in records
    /// from before this was kept.
    #[serde(default)]
    pub agent: String,
}

/// A place in one of the agent's own sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub session: String,
    pub at: String,
}

/// Create `dir` (and what leads to it) so only the person can open it.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn private_file(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Replace `path` with `value` as JSON, readable only by the person: a reader
/// sees the old file or the new one, never half of either.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    let written = private_file(OpenOptions::new().write(true).create(true).truncate(true))
        .open(&tmp)
        .and_then(|mut file| file.write_all(&bytes))
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// A new file only the person can read.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    private_file(OpenOptions::new().write(true).create_new(true))
        .open(path)?
        .write_all(bytes)
}

pub fn read_saved(folder: &Path) -> io::Result<Saved> {
    let raw = std::fs::read(folder.join(RECORD_FILE))?;
    serde_json::from_slice(&raw).map_err(io::Error::other)
}

pub fn write_saved(folder: &Path, saved: &Saved) -> io::Result<()> {
    write_json(&folder.join(RECORD_FILE), saved)
}

/// Where one entry is in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub seq: u64,
    at: u64,
    len: u64,
}

/// How the newest turn in a log stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastTurn {
    None,
    /// Started, with no end written.
    Open(u64),
    /// Ended; `true` when it was cut off.
    Ended {
        interrupted: bool,
    },
}

/// The parts of an entry the index needs; the rest is skipped unread.
#[derive(Deserialize)]
struct Glance {
    seq: u64,
    turn: u64,
    event: GlanceEvent,
}

#[derive(Deserialize)]
struct GlanceEvent {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    question: Option<String>,
    #[serde(default)]
    steered: bool,
    #[serde(default)]
    end: Option<GlanceEnd>,
}

#[derive(Deserialize)]
struct GlanceEnd {
    how: String,
}

/// An open `events.jsonl` and where everything in it is, so a page of old
/// entries is read without the rest.
pub struct EventLog {
    path: PathBuf,
    file: File,
    places: Vec<Place>,
    end: u64,
    messages: HashMap<Uuid, u64>,
    answered: HashSet<String>,
    newest_turn: u64,
    /// The newest turn in which the agent used a tool.
    tool_turn: Option<u64>,
    last_turn: LastTurn,
}

impl EventLog {
    /// Open `folder`'s log, or start one. A last line that was cut off while
    /// being written is dropped: nobody was shown it.
    pub fn open(folder: &Path) -> io::Result<EventLog> {
        let path = folder.join(LOG_FILE);
        let file = private_file(OpenOptions::new().append(true).create(true)).open(&path)?;
        let mut log = EventLog {
            file,
            places: Vec::new(),
            end: 0,
            messages: HashMap::new(),
            answered: HashSet::new(),
            newest_turn: 0,
            tool_turn: None,
            last_turn: LastTurn::None,
            path,
        };
        let mut reader = BufReader::with_capacity(256 * 1024, File::open(&log.path)?);
        let mut line = Vec::new();
        let mut at = 0u64;
        // Where unreadable lines began, until a good one follows them.
        let mut bad_from: Option<u64> = None;
        loop {
            line.clear();
            let len = reader.read_until(b'\n', &mut line)? as u64;
            if len == 0 {
                break;
            }
            let glance = line
                .ends_with(b"\n")
                .then(|| serde_json::from_slice::<Glance>(&line).ok())
                .flatten()
                .filter(|glance| glance.seq > log.last_seq());
            match glance {
                Some(glance) => {
                    if bad_from.take().is_some() {
                        log::warn!("[chat] skipped unreadable lines in {}", log.path.display());
                    }
                    log.places.push(Place {
                        seq: glance.seq,
                        at,
                        len,
                    });
                    log.note(glance);
                }
                None => bad_from = bad_from.or(Some(at)),
            }
            at += len;
        }
        log.end = at;
        if let Some(from) = bad_from {
            log::warn!(
                "[chat] dropped a cut-off entry at the end of {}",
                log.path.display()
            );
            log.cut_at(from)?;
        }
        Ok(log)
    }

    fn cut_at(&mut self, len: u64) -> io::Result<()> {
        // Its own handle: Windows can't shorten a file opened only to append.
        OpenOptions::new()
            .write(true)
            .open(&self.path)?
            .set_len(len)?;
        self.end = len;
        Ok(())
    }

    fn note(&mut self, glance: Glance) {
        self.newest_turn = self.newest_turn.max(glance.turn);
        let event = glance.event;
        match event.kind.as_str() {
            "you" => {
                if let Some(id) = event.id.and_then(|id| id.parse().ok()) {
                    self.messages.insert(id, glance.seq);
                    if !event.steered {
                        self.last_turn = LastTurn::Open(glance.turn);
                    }
                }
            }
            "turn_started" => self.last_turn = LastTurn::Open(glance.turn),
            "turn_ended" => {
                self.last_turn = LastTurn::Ended {
                    interrupted: event.end.is_some_and(|end| end.how == "interrupted"),
                }
            }
            "tool" => self.tool_turn = Some(glance.turn),
            "answered" | "replied" => self.answered.extend(event.question),
            _ => {}
        }
    }

    /// Add what happened, numbered, in one write. Returns the entries and
    /// their size once they are in the file; on failure the log is as before.
    pub fn append(
        &mut self,
        turn: u64,
        events: Vec<ChatEvent>,
        at_ms: i64,
    ) -> io::Result<(Vec<Entry>, usize)> {
        let mut bytes = Vec::new();
        let mut entries = Vec::with_capacity(events.len());
        let mut places = Vec::with_capacity(events.len());
        let mut lasting = false;
        for event in events {
            lasting |= matches!(
                event,
                ChatEvent::You { .. }
                    | ChatEvent::Asked(_)
                    | ChatEvent::Answered { .. }
                    | ChatEvent::Replied { .. }
                    | ChatEvent::TurnEnded { .. }
            );
            let mut entry = Entry {
                seq: self.last_seq() + entries.len() as u64 + 1,
                at_ms,
                turn,
                event,
            };
            let mut line = serde_json::to_vec(&entry).map_err(io::Error::other)?;
            if line.len() > MAX_ENTRY_BYTES {
                slim(&mut entry.event);
                line = serde_json::to_vec(&entry).map_err(io::Error::other)?;
            }
            line.push(b'\n');
            places.push(Place {
                seq: entry.seq,
                at: self.end + bytes.len() as u64,
                len: line.len() as u64,
            });
            bytes.extend_from_slice(&line);
            entries.push(entry);
        }
        if let Err(error) = self.file.write_all(&bytes) {
            let _ = self.cut_at(self.end);
            return Err(error);
        }
        // Words survive this process dying either way; what can't be asked
        // for again also survives the power going.
        if lasting {
            if let Err(error) = self.file.sync_data() {
                log::debug!("[chat] sync {}: {error}", self.path.display());
            }
        }
        self.end += bytes.len() as u64;
        self.places.extend(places);
        for entry in &entries {
            self.newest_turn = self.newest_turn.max(entry.turn);
            match &entry.event {
                ChatEvent::You { id, .. } => {
                    self.messages.insert(*id, entry.seq);
                }
                ChatEvent::Tool(_) => self.tool_turn = Some(entry.turn),
                ChatEvent::Answered { question, .. } | ChatEvent::Replied { question, .. } => {
                    self.answered.insert(question.clone());
                }
                _ => {}
            }
        }
        Ok((entries, bytes.len()))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn all(&self) -> Vec<Place> {
        self.places.clone()
    }

    /// Fill a new log with another chat's entries, as they were numbered there.
    pub fn copy(&mut self, entries: &[Entry]) -> io::Result<()> {
        let mut bytes = Vec::new();
        for entry in entries {
            serde_json::to_writer(&mut bytes, entry).map_err(io::Error::other)?;
            bytes.push(b'\n');
        }
        self.file.write_all(&bytes)?;
        self.file.sync_data()?;
        // Read back, so what it knows of the entries is what it would after a restart.
        *self = Self::open(self.path.parent().unwrap_or(Path::new("")))?;
        Ok(())
    }

    pub fn last_seq(&self) -> u64 {
        self.places.last().map_or(0, |place| place.seq)
    }

    /// The highest turn number used so far.
    pub fn newest_turn(&self) -> u64 {
        self.newest_turn
    }

    /// Whether the agent used a tool in `turn`, when that is the newest one.
    pub fn used_tools(&self, turn: u64) -> bool {
        self.tool_turn == Some(turn)
    }

    /// How the newest turn stood when the log was opened.
    pub fn last_turn(&self) -> &LastTurn {
        &self.last_turn
    }

    pub fn has_message(&self, id: Uuid) -> bool {
        self.messages.contains_key(&id)
    }

    pub fn was_answered(&self, question: &str) -> bool {
        self.answered.contains(question)
    }

    /// The turn message `id` started, unless it joined one.
    pub fn turn_of(&self, id: Uuid) -> Option<u64> {
        let seq = *self.messages.get(&id)?;
        let at = self.places.binary_search_by_key(&seq, |place| place.seq).ok()?;
        let entry = read_places(&self.path, &self.places[at..=at]).ok()?.pop()?;
        let starts = matches!(entry.event, ChatEvent::You { steered: false, .. });
        starts.then_some(entry.turn)
    }

    /// The person's message `id`, as it was sent.
    pub fn message(&self, id: Uuid) -> Option<(String, Vec<PathBuf>)> {
        let seq = *self.messages.get(&id)?;
        let at = self
            .places
            .binary_search_by_key(&seq, |place| place.seq)
            .ok()?;
        match read_places(&self.path, &self.places[at..=at])
            .ok()?
            .pop()?
            .event
        {
            ChatEvent::You { text, files, .. } => Some((text, files)),
            _ => None,
        }
    }

    /// Up to `limit` entries just before `before` (the newest when `None`),
    /// and whether there are earlier ones still.
    pub fn before(&self, before: Option<u64>, limit: usize) -> (Vec<Place>, bool) {
        let end = before.map_or(self.places.len(), |seq| {
            self.places.partition_point(|place| place.seq < seq)
        });
        let mut start = end;
        let mut bytes = 0;
        while start > 0 && end - start < limit {
            bytes += self.places[start - 1].len;
            if bytes > MAX_PAGE_BYTES && start < end {
                break;
            }
            start -= 1;
        }
        (self.places[start..end].to_vec(), start > 0)
    }

    /// Up to `limit` entries just after `after`.
    pub fn after(&self, after: u64, limit: usize) -> Vec<Place> {
        let start = self.places.partition_point(|place| place.seq <= after);
        let mut end = start;
        let mut bytes = 0;
        while end < self.places.len() && end - start < limit {
            bytes += self.places[end].len;
            if bytes > MAX_PAGE_BYTES && end > start {
                break;
            }
            end += 1;
        }
        self.places[start..end].to_vec()
    }
}

/// Read the entries at `places` (in order), and nothing else of the log.
/// Needs no lock: what is in the log never changes.
pub fn read_places(path: &Path, places: &[Place]) -> io::Result<Vec<Entry>> {
    let (Some(first), Some(last)) = (places.first(), places.last()) else {
        return Ok(Vec::new());
    };
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(first.at))?;
    let mut bytes = vec![0u8; (last.at + last.len - first.at) as usize];
    file.read_exact(&mut bytes)?;
    places
        .iter()
        .map(|place| {
            let from = (place.at - first.at) as usize;
            serde_json::from_slice(&bytes[from..from + place.len as usize])
                .map_err(io::Error::other)
        })
        .collect()
}

/// Take the bulk out of an entry too big to pass around.
fn slim(event: &mut ChatEvent) {
    const KEEP: usize = 512 * 1024;
    let cut = |text: &mut String| {
        if text.len() > KEEP {
            let mut end = KEEP;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push_str("\n… (the rest is too long to keep)");
        }
    };
    let cut_changes = |changes: &mut Vec<crate::chat::FileChange>| {
        changes.truncate(200);
        let keep = KEEP * 4 / changes.len().max(1);
        for change in changes {
            if change.diff.len() > keep {
                change.diff = String::new();
            }
        }
    };
    match event {
        ChatEvent::Text { text, .. }
        | ChatEvent::Thought { text }
        | ChatEvent::Notice { text }
        | ChatEvent::Plan { text }
        | ChatEvent::SubagentText { text, .. } => cut(text),
        ChatEvent::Job(job) => {
            job.summary = None;
            cut(&mut job.title);
            job.doing.iter_mut().for_each(cut);
            let agents = job.phases.iter_mut().flat_map(|phase| &mut phase.agents);
            agents.for_each(|agent| agent.said = None);
        }
        ChatEvent::Tool(tool) => {
            tool.input = None;
            cut(&mut tool.title);
            cut_changes(&mut tool.changes);
        }
        ChatEvent::Asked(question) => {
            if let Some(tool) = &mut question.tool {
                tool.input = None;
                cut(&mut tool.title);
                cut_changes(&mut tool.changes);
            }
        }
        ChatEvent::ToolUpdate {
            title,
            output,
            changes,
            ..
        } => {
            title.iter_mut().for_each(cut);
            output.iter_mut().for_each(cut);
            cut_changes(changes);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("dragent-chat-store-{}", Uuid::new_v4()));
            private_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn notice(text: &str) -> Vec<ChatEvent> {
        vec![ChatEvent::Notice { text: text.into() }]
    }

    fn all(log: &EventLog) -> Vec<(u64, String)> {
        let entries = read_places(log.path(), &log.after(0, usize::MAX)).unwrap();
        let texts = entries.into_iter().map(|entry| match entry.event {
            ChatEvent::Notice { text } => (entry.seq, text),
            other => panic!("{other:?}"),
        });
        texts.collect()
    }

    #[test]
    fn chat_log_drops_a_torn_end_and_steps_over_a_bad_line() {
        let folder = Folder::new();
        let mut log = EventLog::open(&folder.0).unwrap();
        log.append(1, notice("a"), 1).unwrap();
        log.file.write_all(b"\0\0 not an entry\n").unwrap();
        drop(log);
        // Bad at the end: gone, and the number is used again.
        let mut log = EventLog::open(&folder.0).unwrap();
        log.append(1, notice("b"), 2).unwrap();
        drop(log);
        let text = std::fs::read_to_string(folder.0.join(LOG_FILE)).unwrap();
        assert_eq!(text.lines().count(), 2);
        // Bad in the middle: stays, and what follows is still read.
        std::fs::write(
            folder.0.join(LOG_FILE),
            text.replacen('\n', "\nbroken\n", 1) + "{\"seq\":3,",
        )
        .unwrap();
        let mut log = EventLog::open(&folder.0).unwrap();
        log.append(2, notice("c"), 3).unwrap();
        assert_eq!(
            all(&log),
            [(1, "a".into()), (2, "b".into()), (3, "c".into())]
        );
        assert_eq!(all(&EventLog::open(&folder.0).unwrap()).len(), 3);
    }

    #[test]
    fn chat_log_pages_stay_small_enough_to_send() {
        let folder = Folder::new();
        let mut log = EventLog::open(&folder.0).unwrap();
        let big = "x".repeat(3 * 1024 * 1024);
        for n in 0..5 {
            log.append(1, notice(&big), n).unwrap();
        }
        let (places, more) = log.before(None, 100);
        assert_eq!((places.len(), more), (2, true));
        assert_eq!(log.after(0, 100).len(), 2);
        let (entries, bytes) = log.append(1, notice(&big.repeat(3)), 9).unwrap();
        assert!(bytes < MAX_ENTRY_BYTES, "{bytes}");
        assert_eq!(read_places(log.path(), &log.after(5, 1)).unwrap(), entries);
    }
}
