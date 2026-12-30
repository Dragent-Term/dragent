//! Going back to before a message, and starting a new chat from part of one.
//!
//! The agent's own session is never changed: the chat goes on in a copy of it
//! as it stood at the end of the turn before.

use super::*;

const TOO_OLD: &str = "This part of the chat is from an older version of Dragent, which didn't \
                       keep what the agent needs to go on from here.";

const RETOLD: &str = "This agent can't go back in its own memory, so it starts fresh and is told what \
                      was said up to here. If it mixes things up, start a new chat.";

/// Where the agent's conversation stood after turn `turn`, when the agent
/// the chat has now can go on from there.
enum At {
    /// In the current agent's session.
    Point(Option<Point>),
    /// Before a hand-over: no point of the new agent's reaches that far, so
    /// it starts fresh with the conversation told up to there.
    Retell,
}

/// The turn a hand-over was recorded at, when the log has one.
fn handed_over_at(entries: &[Entry]) -> Option<u64> {
    entries.iter().rev().find_map(|entry| match entry.event {
        ChatEvent::HandedOver { .. } => Some(entry.turn),
        _ => None,
    })
}

fn stand_at(saved: &Saved, turn: u64, handed_over: Option<u64>) -> Result<At, String> {
    let Some(stand) = saved.stands.iter().rfind(|stand| stand.turn == turn) else {
        return match turn <= saved.from_terminal {
            true => Ok(At::Retell),
            false => Err(TOO_OLD.to_string()),
        };
    };
    let current = &saved.chat.agent;
    let mine = stand.agent.is_empty() || stand.agent == *current;
    let since = handed_over.is_none_or(|at| stand.turn > at);
    Ok(match (mine, since) {
        (true, true) => At::Point(stand.point.clone()),
        _ => At::Retell,
    })
}

/// The conversation up to and including turn `turn`, told for a fresh agent.
fn retold(entries: &[Entry], turn: u64) -> Option<String> {
    let end = entries.iter().rposition(|entry| entry.turn <= turn)? + 1;
    super::retell::has_conversation(&entries[..end])
        .then(|| super::retell::retell(&entries[..end], super::retell::OPENING_LIMIT))
}

/// Turns taken out of the chat and those still in it, from its whole log.
pub(super) fn turns_left(entries: &[Entry]) -> Vec<u64> {
    let mut turns: Vec<u64> = Vec::new();
    let mut began: HashMap<Uuid, u64> = HashMap::new();
    for entry in entries {
        match &entry.event {
            ChatEvent::WentBack { to } => {
                if let Some(first) = began.get(to) {
                    turns.retain(|turn| turn < first);
                }
            }
            ChatEvent::You {
                id, steered: false, ..
            } => {
                began.insert(*id, entry.turn);
                turns.push(entry.turn);
            }
            ChatEvent::TurnStarted => turns.push(entry.turn),
            _ => {}
        }
    }
    turns.dedup();
    turns
}

impl LiveChat {
    /// Everything in the log, read without holding the chat up.
    pub(super) fn whole_log(&self) -> Result<Vec<Entry>, String> {
        let (path, places) = {
            let mut inner = self.lock();
            let log = inner.log()?;
            (log.path().to_path_buf(), log.all())
        };
        read(&path, &places)
    }

    pub fn go_back(&self, to: Uuid) -> Result<(), String> {
        const BUSY: &str = "Stop the agent first, then go back.";
        self.settle();
        if !self.is_quiet() {
            return Err(BUSY.into());
        }
        let entries = self.whole_log()?;
        let left = turns_left(&entries);
        let handed = handed_over_at(&entries);
        let fresh = new_session::began_before(&entries, to);
        let (agents, undo, turn) = {
            let mut inner = self.lock();
            if inner.turn.is_some() || inner.worker || inner.has_next() {
                return Err(BUSY.into());
            }
            let turn = inner
                .log()?
                .turn_of(to)
                .filter(|turn| left.contains(turn))
                .ok_or("That message is no longer in this chat.")?;
            let before = left.iter().rfind(|earlier| **earlier < turn && !fresh).copied();
            let mut notes = Vec::new();
            let (point, opening) = match before {
                Some(before) => match stand_at(&inner.saved, before, handed)? {
                    At::Point(Some(point)) => (Some(point), inner.saved.opening.clone()),
                    // It can't rewind its own memory: a fresh one is told.
                    At::Point(None) => {
                        let opening = retold(&entries, before);
                        if opening.is_some() {
                            notes.push(RETOLD.to_string());
                        }
                        (None, opening)
                    }
                    At::Retell => (None, retold(&entries, before)),
                },
                None => (None, None),
            };
            let agents = inner.take_agent();
            let undo = inner.undo.clone();
            let newest = inner.turn_to_log();
            let news = std::iter::once(ChatEvent::WentBack { to }).chain(notices(notes));
            if !inner.record(newest, news.collect()) {
                return Err("The chat couldn't be saved.".into());
            }
            inner.saved.stands.retain(|stand| stand.turn < turn);
            // A session that knows what is taken out can't be gone on in.
            inner.saved.left.retain(|left| left.turn < turn);
            inner.point = point.clone();
            inner.saved.start_from = point;
            inner.saved.opening = opening;
            inner.saved.chat.session = None;
            inner.saved.chat.state = ChatState::Idle;
            inner.saved.undelivered = None;
            inner.saved.cut_off = false;
            inner.goal_pause_with("You went back in the conversation.", None);
            inner.changed();
            (agents, undo, turn)
        };
        stop_all(agents);
        // What was taken out of the chat can't be undone any more.
        undo.forget_from(turn);
        Ok(())
    }

    /// A new chat with this one's entries up to the end of turn `turn`.
    pub fn branch(&self, chats: &Path, turn: u64) -> Result<Arc<LiveChat>, String> {
        let mut entries = self.whole_log()?;
        if !turns_left(&entries).contains(&turn) {
            return Err("That part is no longer in this chat.".into());
        }
        let end = entries
            .iter()
            .position(|entry| entry.turn == turn && matches!(entry.event, ChatEvent::TurnEnded { .. }))
            .ok_or("Wait for the agent to finish this turn first.")?;
        entries.truncate(end + 1);
        let (mut saved, from, undo) = {
            let inner = self.lock();
            (inner.saved.clone(), inner.folder.clone(), inner.undo.clone())
        };
        let handed = handed_over_at(&entries);
        let (point, opening) = match stand_at(&saved, turn, handed)? {
            // One that can't copy its own memory is told what was said too.
            At::Point(Some(point)) => (Some(point), None),
            At::Point(None) | At::Retell => (None, retold(&entries, turn)),
        };
        let now = now_ms();
        let title = saved.chat.title.clone();
        saved.stands.retain(|stand| stand.turn <= turn);
        saved.start_from = point;
        saved.opening = opening;
        // Those sessions stay the first chat's.
        saved.left.clear();
        saved.undelivered = None;
        saved.cut_off = false;
        saved.chat = Chat {
            id: Uuid::new_v4(),
            session: None,
            created_at_ms: now,
            updated_at_ms: now,
            state: ChatState::Idle,
            waiting: Vec::new(),
            paused: None,
            more: saved.chat.more.for_a_copy(),
            ..saved.chat
        };
        let folder = chats.join(saved.chat.id.to_string());
        let written = store::private_dir(&folder)
            .and_then(|()| {
                take_images(&mut entries, &from.join("images"), &folder.join("images"))?;
                super::pages::take(&entries, &from, &folder)?;
                let mut log = EventLog::open(&folder)?;
                log.copy(&entries)?;
                log.append(turn, vec![ChatEvent::Branched { title }], now)?;
                // The record goes last: a folder without one is no chat.
                store::write_saved(&folder, &saved)
            })
            .map_err(|e| format!("Couldn't save the new chat: {e}"));
        if let Err(error) = written {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(error);
        }
        // The copy can undo the turns it kept, under its own refs.
        undo.copy_to(saved.chat.id, turn);
        Ok(Arc::new(LiveChat {
            starter: self.starter.clone(),
            inner: Mutex::new(Inner::new(folder, saved)),
            clock: system_clock(),
        }))
    }
}

/// Copy the pictures `entries` show out of `from`, which goes when its chat is
/// deleted, and point the entries at the copies.
fn take_images(entries: &mut [Entry], from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in entries {
        let ChatEvent::ToolUpdate { images, .. } = &mut entry.event else {
            continue;
        };
        for image in images {
            let Ok(name) = image.strip_prefix(from) else {
                continue;
            };
            let copy = to.join(name);
            store::private_dir(to)?;
            // One that is gone already is shown as gone there too.
            if copy.exists() || std::fs::copy(&*image, &copy).is_ok() {
                *image = copy;
            }
        }
    }
    Ok(())
}
