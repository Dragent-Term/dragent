//! Agents working in terminals, read from their session records.
//!
//! What the person said about a row (`listed.json`) and the title found for
//! it (`title.json`) are kept beside the record. Panes that resumed the same
//! conversation make one row, and share what the person said about it.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{done_by_age, Conversation, ConversationKey, Mark};
use crate::agent_accounts::Selection;
use crate::agent_sessions::{step, write_atomic, AgentActivity, AgentSession};
use crate::now::Now;

const LISTED: &str = "listed.json";
const TITLE: &str = "title.json";
/// Longest time one reading spends looking for titles; the rest comes with
/// the next ones.
const LOOK_FOR: Duration = Duration::from_secs(2);
/// A title that wasn't there is looked for again after this long.
const LOOK_AGAIN_MS: i64 = 60 * 60 * 1000;
/// The same, when the agent did something since.
const LOOK_AGAIN_USED_MS: i64 = 30 * 1000;
/// A folder changed this shortly before it was read may change again within
/// the same tick of the disk's clock: it is read again.
const SETTLED: Duration = Duration::from_secs(3);

/// What the person said about a conversation. Of another one than the pane
/// has now, it means nothing.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Listed {
    conversation: String,
    name: Option<String>,
    named_at_ms: i64,
    done_at_ms: Option<i64>,
    /// Taken out of Done then.
    kept_at_ms: Option<i64>,
    removed_at_ms: Option<i64>,
}

/// What was found about a conversation.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Found {
    conversation: String,
    /// `None`: there was none.
    title: Option<String>,
    looked_at_ms: i64,
    /// The agent's file of it: its time says when it was used last.
    file: Option<PathBuf>,
    /// When it was first met. The record's own time moves with each restart.
    met_at_ms: i64,
}

/// One pane's folder, as read.
struct Pane {
    id: Uuid,
    dir: PathBuf,
    record: AgentSession,
    conversation: String,
    /// The time of its record.
    written_at_ms: i64,
    activity: Option<AgentActivity>,
    now: Now,
    /// `activity` is what the running agent is doing now.
    current: bool,
    seen_at_ms: Option<i64>,
    listed: Listed,
    found: Option<Found>,
}

type Looked = Option<(String, Option<PathBuf>)>;

/// How a reading reaches beyond the records; tests give their own.
struct World<'a> {
    now_ms: i64,
    title_of: &'a dyn Fn(&AgentSession) -> Looked,
    /// The terminals of these records that are known to have ended.
    ended: &'a dyn Fn(&[&AgentSession]) -> Vec<Uuid>,
}

/// Folders read before, with their time then. `None`: nothing to list there.
type Folders = HashMap<PathBuf, (SystemTime, Option<Arc<Pane>>)>;

/// By the organisation's folder of records.
fn cache() -> MutexGuard<'static, HashMap<PathBuf, Folders>> {
    static READ: std::sync::OnceLock<Mutex<HashMap<PathBuf, Folders>>> = std::sync::OnceLock::new();
    READ.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn root() -> PathBuf {
    dragent_paths::organisation_dir().join("agent-sessions")
}

fn ms(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn modified_ms(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(ms)
}

fn json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Agents started in terminals that were given a message. Reads files: never
/// on the interface thread.
pub fn terminal_conversations() -> Vec<Conversation> {
    read(
        &root(),
        &World {
            now_ms: ms(SystemTime::now()),
            title_of: &crate::agent_history::title_of,
            ended: &ended,
        },
    )
}

/// An agent whose terminal was closed in the middle of its work reported
/// nothing more, so its record still says it works. Without an answer from
/// the host the record is believed.
fn ended(records: &[&AgentSession]) -> Vec<Uuid> {
    let Ok(client) = crate::HostClient::connect_existing() else {
        return Vec::new();
    };
    let gone = |record: &&&AgentSession| match client
        .terminal(&record.workspace_id, &record.terminal_id)
    {
        Ok(terminal) => terminal.state != crate::TerminalState::Running,
        // This host doesn't know the terminals of another computer.
        Err(error) => error.contains("unknown terminal") && record.cwd.is_dir(),
    };
    records
        .iter()
        .filter(gone)
        .map(|record| record.pane_uuid)
        .collect()
}

impl Pane {
    fn read(id: Uuid, dir: &Path) -> Option<Self> {
        let path = dir.join("session.json");
        let written_at_ms = modified_ms(&path)?;
        let record: AgentSession = json(&path)?;
        let conversation = record.conversation_id.clone().filter(|id| !id.is_empty())?;
        if record.pane_uuid != id || !record.used {
            return None;
        }
        let activity: Option<AgentActivity> = json::<AgentActivity>(&dir.join("activity.json"))
            .filter(|activity| activity.conversation_id == conversation);
        // The same rules as `agent_sessions::load_activity`.
        let current = record.active
            && activity
                .as_ref()
                .is_some_and(|activity| activity.generation == record.generation)
            && fs::read_to_string(dir.join("activity-version"))
                .is_ok_and(|version| version.trim() == record.generation.to_string());
        let seen = fs::read_to_string(dir.join("activity-seen")).ok();
        let listed: Listed = json(&dir.join(LISTED)).unwrap_or_default();
        let found: Option<Found> = json(&dir.join(TITLE));
        let now = match &activity {
            Some(activity) if current => step::now_in(dir, activity),
            _ => Now::default(),
        };
        Some(Self {
            id,
            now,
            dir: dir.to_path_buf(),
            written_at_ms,
            activity,
            current,
            seen_at_ms: seen.and_then(|text| text.trim().parse().ok()),
            listed: if listed.conversation == conversation {
                listed
            } else {
                Listed::default()
            },
            found: found.filter(|found| found.conversation == conversation),
            record,
            conversation,
        })
    }

    fn acted_at_ms(&self) -> Option<i64> {
        self.activity.as_ref().map(|activity| activity.at_ms as i64)
    }

    /// When it was used last, as far as its own reports go.
    fn latest_ms(&self) -> i64 {
        self.acted_at_ms().unwrap_or(0).max(self.written_at_ms)
    }

    fn mark(&self) -> Mark {
        let Some(activity) = self.activity.as_ref().filter(|_| self.current) else {
            return Mark::Quiet;
        };
        // An agent nobody ever looked for is no news: see `activity_seen_or`.
        let news = self
            .seen_at_ms
            .is_some_and(|seen| activity.at_ms as i64 > seen);
        match activity.event.as_str() {
            "Start" => Mark::Working,
            "PermissionRequest" => Mark::NeedsYou,
            "Stop" if news => Mark::Unread,
            "Failed" if news => Mark::Failed,
            _ => Mark::Quiet,
        }
    }

    fn wants_title(&self, now_ms: i64) -> bool {
        let Some(found) = &self.found else {
            return true;
        };
        let used = self.acted_at_ms().is_some_and(|at| at > found.looked_at_ms);
        let wait = if used {
            LOOK_AGAIN_USED_MS
        } else {
            LOOK_AGAIN_MS
        };
        found.title.is_none() && now_ms - found.looked_at_ms >= wait
    }

    /// Look for the title, and remember what came of it.
    fn look(&self, world: &World<'_>) -> Found {
        let (title, file) = (world.title_of)(&self.record).unzip();
        let found = Found {
            conversation: self.conversation.clone(),
            title,
            looked_at_ms: world.now_ms,
            file: file.flatten(),
            met_at_ms: self
                .found
                .as_ref()
                .map_or(self.written_at_ms, |found| found.met_at_ms),
        };
        if let Err(error) = remember(&self.dir, &found) {
            log::debug!(
                "[agent-sessions] {}: couldn't keep the title: {error}",
                self.id
            );
        }
        found
    }
}

/// Written beside and swapped in, but not forced to the disk: it can be found
/// again, and there may be hundreds at once.
fn remember(dir: &Path, found: &Found) -> std::io::Result<()> {
    let partial = dir.join(format!("{}.tmp", Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&partial)
        .and_then(|mut file| file.write_all(&serde_json::to_vec(found)?))
        .and_then(|()| fs::rename(&partial, dir.join(TITLE)));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written
}

/// Every pane that was given a message. Every file in a pane's folder is
/// swapped in, never changed in place, so the folder's own time tells whether
/// anything in it changed.
fn panes(root: &Path) -> Vec<Arc<Pane>> {
    let mut cache = cache();
    let before = cache.entry(root.to_path_buf()).or_default();
    let mut now = Folders::new();
    let organisation = dragent_paths::organisation_id();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let id = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<Uuid>().ok());
        let (Some(id), dir) = (id, entry.path()) else {
            continue;
        };
        let Ok(changed) = fs::metadata(&dir).and_then(|meta| meta.modified()) else {
            continue;
        };
        let pane = match before.remove(&dir) {
            Some((then, pane)) if then == changed => pane,
            _ => Pane::read(id, &dir).map(Arc::new),
        };
        let settled = SystemTime::now()
            .duration_since(changed)
            .is_ok_and(|since| since >= SETTLED);
        // A time that never matches: read again next time.
        now.insert(dir, (if settled { changed } else { UNIX_EPOCH }, pane));
    }
    *before = now;
    before
        .values()
        .filter_map(|(_, pane)| pane.clone())
        .filter(|pane| pane.record.organisation_id == organisation)
        .collect()
}

/// The panes of one conversation, the one its row leads to first: where its
/// agent runs, else where it ran last.
type Group = Vec<Arc<Pane>>;

fn groups(root: &Path) -> Vec<Group> {
    let mut groups: HashMap<(String, String), Group> = HashMap::new();
    for pane in panes(root) {
        let key = (pane.record.provider.clone(), pane.conversation.clone());
        groups.entry(key).or_default().push(pane);
    }
    let mut groups: Vec<Group> = groups.into_values().collect();
    for group in &mut groups {
        group
            .sort_by_key(|pane| std::cmp::Reverse((pane.record.active, pane.latest_ms(), pane.id)));
    }
    groups
}

/// When the conversation was used last. Only its agent's own reports, or its
/// file's time, count: opening it again in a pane is no use of it.
fn used_at_ms(group: &[Arc<Pane>], found: Option<&Found>) -> i64 {
    let file = || found.and_then(|found| modified_ms(found.file.as_ref()?));
    group
        .iter()
        .filter_map(|pane| pane.acted_at_ms())
        .max()
        .or_else(file)
        .or_else(|| {
            group
                .iter()
                .filter_map(|pane| pane.found.as_ref())
                .map(|found| found.met_at_ms)
                .min()
        })
        .unwrap_or(group[0].written_at_ms)
}

fn listed_max(group: &[Arc<Pane>], of: impl Fn(&Listed) -> Option<i64>) -> Option<i64> {
    group.iter().filter_map(|pane| of(&pane.listed)).max()
}

fn removed(group: &[Arc<Pane>], used_at_ms: i64) -> bool {
    listed_max(group, |listed| listed.removed_at_ms).is_some_and(|at| used_at_ms <= at)
}

fn read(root: &Path, world: &World<'_>) -> Vec<Conversation> {
    let mut groups = groups(root);
    // The ones on top of the list get their titles first.
    groups.sort_by_key(|group| std::cmp::Reverse(group[0].latest_ms()));
    let working: Vec<&AgentSession> = groups
        .iter()
        .flatten()
        .filter(|pane| matches!(pane.mark(), Mark::Working | Mark::NeedsYou))
        .map(|pane| &pane.record)
        .collect();
    let ended = if working.is_empty() {
        Vec::new()
    } else {
        (world.ended)(&working)
    };
    let started = Instant::now();
    groups
        .iter()
        .filter_map(|group| {
            let known = |pane: &Arc<Pane>| pane.found.clone();
            let titled = |found: &Found| found.title.is_some();
            let mut found = group.iter().filter_map(known).find(titled);
            if found.is_none() {
                found = known(&group[0]);
                if group[0].wants_title(world.now_ms) && started.elapsed() < LOOK_FOR {
                    found = Some(group[0].look(world));
                }
            }
            let updated_at_ms = used_at_ms(group, found.as_ref());
            if removed(group, updated_at_ms) {
                return None;
            }
            let running = group
                .iter()
                .filter(|pane| pane.current && !ended.contains(&pane.id))
                .max_by_key(|pane| pane.acted_at_ms());
            let mark = running.map_or(Mark::Quiet, |pane| pane.mark());
            let name = group
                .iter()
                .filter(|pane| pane.listed.name.is_some())
                .max_by_key(|pane| pane.listed.named_at_ms)
                .and_then(|pane| pane.listed.name.clone());
            let put_away =
                listed_max(group, |listed| listed.done_at_ms).is_some_and(|at| updated_at_ms <= at);
            let kept = listed_max(group, |listed| listed.kept_at_ms);
            let record = &group[0].record;
            Some(Conversation {
                key: ConversationKey::Terminal(group[0].id),
                agent: record.provider.clone(),
                account: match record.account.as_ref().map(|binding| &binding.selection) {
                    Some(Selection::Profile(id)) => id.to_string(),
                    _ => "system".into(),
                },
                session: Some(group[0].conversation.clone()),
                title: name
                    .or(found.and_then(|found| found.title))
                    .unwrap_or_default(),
                folder: dunce::simplified(&record.cwd).to_path_buf(),
                updated_at_ms,
                mark,
                done: put_away || done_by_age(mark, updated_at_ms, kept, world.now_ms),
                snoozed_until_ms: None,
                now: running.map(|pane| pane.now.clone()).unwrap_or_default(),
            })
        })
        .collect()
}

/// Change what the person said about the conversation in `pane`, in every
/// pane that has it. `change` is given the time it is said to be: never
/// before the conversation's last use.
fn say(
    root: &Path,
    now_ms: i64,
    pane: Uuid,
    change: impl Fn(&mut Listed, i64),
) -> Result<(), String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let groups = groups(root);
    let group = groups
        .iter()
        .find(|group| group.iter().any(|member| member.id == pane))
        .ok_or("This conversation is no longer listed.")?;
    let at = now_ms.max(
        group
            .iter()
            .filter_map(|pane| pane.acted_at_ms())
            .max()
            .unwrap_or(0),
    );
    for pane in group {
        let mut listed = pane.listed.clone();
        listed.conversation = pane.conversation.clone();
        change(&mut listed, at);
        serde_json::to_vec(&listed)
            .map_err(|error| error.to_string())
            .and_then(|bytes| write_atomic(&pane.dir, LISTED, &bytes))
            .map_err(|error| {
                log::warn!(
                    "[agent-sessions] {}: couldn't keep a change: {error}",
                    pane.id
                );
                "This change couldn't be saved.".to_string()
            })?;
    }
    Ok(())
}

fn say_done(root: &Path, now_ms: i64, pane: Uuid, done: bool) -> Result<(), String> {
    say(root, now_ms, pane, |listed, at| {
        listed.done_at_ms = done.then_some(at);
        listed.kept_at_ms = (!done).then_some(at);
    })
}

fn say_name(root: &Path, now_ms: i64, pane: Uuid, title: &str) -> Result<(), String> {
    let name = Some(title.trim().to_string()).filter(|name| !name.is_empty());
    say(root, now_ms, pane, |listed, at| {
        listed.name.clone_from(&name);
        listed.named_at_ms = at;
    })
}

fn say_removed(root: &Path, now_ms: i64, pane: Uuid) -> Result<(), String> {
    say(root, now_ms, pane, |listed, at| {
        listed.removed_at_ms = Some(at)
    })
}

/// Move a terminal agent to Done, or back.
pub fn set_terminal_done(pane: Uuid, done: bool) -> Result<(), String> {
    say_done(&root(), ms(SystemTime::now()), pane, done)
}

/// An empty title gives it back the one its agent has for it.
pub fn rename_terminal(pane: Uuid, title: &str) -> Result<(), String> {
    say_name(&root(), ms(SystemTime::now()), pane, title)
}

/// Take the row away. The agent's own saved session stays.
pub fn remove_terminal(pane: Uuid) -> Result<(), String> {
    say_removed(&root(), ms(SystemTime::now()), pane)
}

#[cfg(test)]
#[path = "terminals_tests.rs"]
mod tests;
