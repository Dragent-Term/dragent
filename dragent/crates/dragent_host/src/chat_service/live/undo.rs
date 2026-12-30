//! Putting files back as they were before the agent changed them.

use std::collections::{HashMap, HashSet};

use super::branch::turns_left;
use super::undo_files::{self, Planned, Repo, UndoStore};
use super::*;
use crate::chat::{ChatEvent, UndoFile, UndoFrom};

/// The turns undoing `from` means, still in the chat.
fn turns_of(log: &[Entry], from: UndoFrom) -> Result<Vec<u64>, String> {
    let left = turns_left(log);
    match from {
        UndoFrom::Turn { turn } if left.contains(&turn) => Ok(vec![turn]),
        UndoFrom::Turn { .. } => Err("That part is no longer in this chat.".into()),
        UndoFrom::Message { id } => {
            let turn = log
                .iter()
                .find_map(|entry| match &entry.event {
                    ChatEvent::You { id: held, .. } if *held == id => Some(entry.turn),
                    _ => None,
                })
                .ok_or("That message is no longer in this chat.")?;
            Ok(left.into_iter().filter(|left| *left >= turn).collect())
        }
    }
}

/// The files each turn's edits named.
fn named_files(log: &[Entry]) -> HashMap<u64, HashSet<String>> {
    let mut named: HashMap<u64, HashSet<String>> = HashMap::new();
    for entry in log {
        // An edit names its files, also when it doesn't show what it changed.
        if let ChatEvent::Tool(tool) = &entry.event {
            if matches!(tool.kind.as_str(), "edit" | "delete" | "move") {
                named
                    .entry(entry.turn)
                    .or_default()
                    .extend(tool.files.iter().cloned());
            }
        }
        let changes = match &entry.event {
            ChatEvent::Tool(tool) => &tool.changes,
            ChatEvent::ToolUpdate { changes, .. } => changes,
            _ => continue,
        };
        for change in changes {
            named
                .entry(entry.turn)
                .or_default()
                .insert(change.path.clone());
        }
    }
    named
}

impl LiveChat {
    /// What the chat's folder and id are, and its whole log.
    fn undo_facts(&self) -> Result<(PathBuf, Uuid, UndoStore, Vec<Entry>), String> {
        let (folder, chat, undo) = {
            let inner = self.lock();
            (
                inner.chat().folder.clone(),
                inner.chat().id,
                inner.undo.clone(),
            )
        };
        let log = self.whole_log()?;
        Ok((folder, chat, undo, log))
    }

    /// Work out what undoing `from` would do, with every picture taken.
    fn undo_plan(&self, from: UndoFrom) -> Result<Vec<Planned>, String> {
        let (folder, chat, undo, log) = self.undo_facts()?;
        let turns = turns_of(&log, from)?;
        let Some(repo) = Repo::find(&folder) else {
            return Ok(Vec::new());
        };
        // A turn that just ended may still have its picture taken.
        undo.settle();
        undo_files::plan(&repo, &folder, chat, &turns, &named_files(&log))
    }

    /// The files undoing `from` would put back.
    pub fn undoable(&self, from: UndoFrom) -> Result<Vec<UndoFile>, String> {
        Ok(self
            .undo_plan(from)?
            .into_iter()
            .map(|one| UndoFile {
                path: one.shown,
                changed_since: one.changed_since,
            })
            .collect())
    }

    /// Put them back, and tell which were left alone.
    pub fn undo(&self, from: UndoFrom) -> Result<(), String> {
        const BUSY: &str = "Stop the agent first, then undo.";
        self.settle();
        if !self.is_quiet() {
            return Err(BUSY.into());
        }
        let planned = self.undo_plan(from)?;
        if planned.is_empty() {
            return Ok(());
        }
        let folder = self.lock().chat().folder.clone();
        let repo = Repo::find(&folder).ok_or("There is nothing to undo here.")?;
        // Held to the end, so no turn begins while files are put back.
        let mut inner = self.lock();
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        if inner.turn.is_some() || inner.worker || inner.has_next() {
            return Err(BUSY.into());
        }
        let mut files = Vec::new();
        let mut kept = Vec::new();
        for one in &planned {
            if one.changed_since {
                kept.push(one.shown.clone());
                continue;
            }
            // Checked again just before writing: someone may have changed it.
            match repo.restore(one) {
                Ok(true) => files.push(one.shown.clone()),
                Ok(false) => kept.push(one.shown.clone()),
                Err(error) => {
                    log::info!("[chat] couldn't put {} back: {error}", one.shown);
                    kept.push(one.shown.clone());
                }
            }
        }
        let turn = match from {
            UndoFrom::Turn { turn } => Some(turn),
            UndoFrom::Message { .. } => None,
        };
        let newest = inner.turn_to_log();
        inner.record(newest, vec![ChatEvent::Undone { files, kept, turn }]);
        Ok(())
    }
}
