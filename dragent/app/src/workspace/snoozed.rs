//! Chats put away until later. A snoozed chat's tab is closed, so nothing in
//! the window hears it come back: what was put away is kept here, and when its
//! time comes the chat's own log is asked whether it did.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use dragent_host::chat::{ChatAnswer, ChatEvent, ChatRequest, Entry, SNOOZED_BACK};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use warpui::ViewContext;

use super::view::WorkspaceView;
use crate::chat::tab::link::host_of;
use crate::chat::tab::state::{agent_name, SEEN_ALL};
use crate::chat::tab::Address;
use crate::notifications::Kind;

/// How often it is looked whether a chat's time has come.
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// The chat service looks on its own rounds: how long it may take to say so.
const GRACE_MS: i64 = 3 * 60 * 1000;
/// Clocks of two computers may differ this much.
const CLOCKS_MS: i64 = 60 * 1000;

/// A chat that was put away.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Away {
    pub chat: Uuid,
    pub folder: PathBuf,
    pub agent: String,
    pub title: String,
    pub until_ms: i64,
}

/// One writer at a time: several windows share the file.
fn writing() -> MutexGuard<'static, ()> {
    static WRITING: Mutex<()> = Mutex::new(());
    WRITING.lock().unwrap_or_else(|p| p.into_inner())
}

/// Chats whose alert was shown, for a click on it.
fn rung() -> MutexGuard<'static, Vec<Away>> {
    static RUNG: Mutex<Vec<Away>> = Mutex::new(Vec::new());
    RUNG.lock().unwrap_or_else(|p| p.into_inner())
}

fn file() -> PathBuf {
    dragent_paths::home().join("agent-chats").join("snoozed.json")
}

fn read(file: &Path) -> Vec<Away> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn change(file: &Path, change: impl FnOnce(&mut Vec<Away>)) {
    let _writing = writing();
    let before = read(file);
    let mut all = before.clone();
    change(&mut all);
    if all == before {
        return;
    }
    let written = (|| {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let fresh = file.with_extension("json.new");
        std::fs::write(&fresh, serde_json::to_vec_pretty(&all)?)?;
        std::fs::rename(fresh, file)
    })();
    if let Err(error) = written {
        log::warn!("[chat] couldn't keep the snoozed chats: {error}");
    }
}

/// Put `away` away, or bring it back now with `None`. Waits for the chat's
/// host: background threads only.
pub(super) fn snooze(away: Away, until_ms: Option<i64>) -> Result<(), String> {
    let chat = away.chat;
    host_of(&away.folder).chat(ChatRequest::Snooze { chat, until_ms })?;
    change(&file(), |all| {
        all.retain(|one| one.chat != chat);
        if let Some(until_ms) = until_ms {
            all.push(Away { until_ms, ..away });
        }
    });
    Ok(())
}

/// What became of a chat whose time has come.
#[derive(Debug, PartialEq)]
enum Found {
    Back,
    /// Its host hasn't said so yet, or can't be asked.
    NotYet,
    /// It was brought back earlier, or is gone.
    Over,
}

fn look(away: &Away, entries: Result<Vec<Entry>, String>, now_ms: i64) -> Found {
    let late = now_ms > away.until_ms + GRACE_MS;
    let Ok(entries) = entries else {
        // A computer that is off may be back tomorrow, not next month.
        let given_up = now_ms > away.until_ms + 7 * 24 * 60 * 60 * 1000;
        return if given_up { Found::Over } else { Found::NotYet };
    };
    let back = entries.iter().any(|entry| {
        entry.at_ms >= away.until_ms - CLOCKS_MS
            && matches!(&entry.event, ChatEvent::Notice { text } if text == SNOOZED_BACK)
    });
    match (back, late) {
        (true, _) => Found::Back,
        (false, true) => Found::Over,
        (false, false) => Found::NotYet,
    }
}

/// The chats that came back since the last look. Each is told once, to one
/// window. One open in a tab says so itself.
fn came_back() -> Vec<Away> {
    let now = chrono::Utc::now().timestamp_millis();
    let due: Vec<Away> = read(&file()).into_iter().filter(|away| away.until_ms <= now).collect();
    if due.is_empty() {
        return due;
    }
    let open = super::chat_tabs::open_chats();
    let mut back = Vec::new();
    for away in due {
        let found = if open.contains(&away.chat) {
            Found::Over
        } else {
            let request = ChatRequest::Read { chat: away.chat, before: None, limit: 30 };
            let entries = host_of(&away.folder).chat(request).map(|answer| match answer {
                ChatAnswer::Entries { entries, .. } => entries,
                _ => Vec::new(),
            });
            look(&away, entries, now)
        };
        if found == Found::NotYet {
            continue;
        }
        let mut mine = false;
        change(&file(), |all| {
            let before = all.len();
            all.retain(|one| *one != away);
            mine = all.len() != before;
        });
        if mine && found == Found::Back {
            back.push(away);
        }
    }
    back
}

impl WorkspaceView {
    /// Tell the person when a chat they put away is back.
    pub(crate) fn watch_snoozed_chats(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            async {
                warpui::r#async::Timer::after(LOOK_EVERY).await;
                came_back()
            },
            |view, back, ctx| {
                for away in back {
                    let (title, body) = crate::notifications::agent_alert(
                        &agent_name(&away.agent),
                        &away.title,
                        Kind::SnoozedBack,
                        None,
                    );
                    let data = crate::notifications::chat_alert_data(away.chat);
                    crate::notifications::notify(ctx, Kind::SnoozedBack, &title, &body, Some(data));
                    rung().push(away);
                }
                view.watch_snoozed_chats(ctx);
            },
        );
    }

    /// The alert about `chat` was clicked.
    pub(super) fn open_chat_that_is_back(&mut self, chat: Uuid, ctx: &mut ViewContext<Self>) {
        let away = rung().iter().find(|away| away.chat == chat).cloned();
        let Some(away) = away else { return };
        let address = Address {
            chat: Some(chat),
            agent: away.agent,
            reading: None,
            seen: SEEN_ALL,
        };
        self.open_chat_in_its_place(address, away.folder, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn away(until_ms: i64) -> Away {
        Away {
            chat: Uuid::from_u128(1),
            folder: "/work/app".into(),
            agent: "claude".into(),
            title: "Fix the login".into(),
            until_ms,
        }
    }

    fn notice(at_ms: i64) -> Entry {
        Entry {
            seq: 1,
            turn: 1,
            at_ms,
            event: ChatEvent::Notice { text: SNOOZED_BACK.into() },
        }
    }

    #[test]
    fn a_chat_is_back_when_its_log_says_so_for_this_time() {
        let until = 10_000_000;
        let away = away(until);
        assert_eq!(look(&away, Ok(vec![notice(until + 5)]), until + 10), Found::Back);
        // It came back from an earlier snooze.
        assert_eq!(look(&away, Ok(vec![notice(until - 9_000_000)]), until + 10), Found::NotYet);
        // Nobody says so: it was brought back by hand.
        assert_eq!(look(&away, Ok(Vec::new()), until + GRACE_MS + 1), Found::Over);
        // Its computer can't be reached now.
        assert_eq!(look(&away, Err("off".into()), until + GRACE_MS + 1), Found::NotYet);
    }

    #[test]
    fn what_was_put_away_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("deep").join("snoozed.json");
        change(&file, |all| all.push(away(5)));
        assert_eq!(read(&file), [away(5)]);
        change(&file, |all| all.clear());
        assert!(read(&file).is_empty());
    }
}
