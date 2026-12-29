//! The running turn and what ends it.
//!
//! Every message carries an id of ours, and Claude Code says which ids a
//! `result` answers and how far each message got (`command_lifecycle`). So a
//! result of another turn (a late one, or one Claude Code started itself
//! after background work) can't end this one.

use std::collections::HashSet;
use std::sync::mpsc;

use serde_json::Value;

use crate::rpc::RpcError;
use crate::StopReason;

pub(super) type End = Result<StopReason, RpcError>;

/// Who is told how the turn ended.
pub(super) enum Waiter {
    /// A blocked `prompt`.
    Call(mpsc::Sender<End>),
    /// A `send`, by its turn number.
    Event(u64),
}

pub(super) struct Turn {
    pub waiter: Waiter,
    /// The messages this turn was given: the first, then steered ones.
    ids: Vec<String>,
    /// Those not answered yet.
    open: HashSet<String>,
    started: bool,
    pub stopped: bool,
    /// The result, kept while a steered message is still to be answered.
    held: Option<End>,
}

impl Turn {
    pub fn new(waiter: Waiter, id: String) -> Turn {
        Turn {
            waiter,
            open: HashSet::from([id.clone()]),
            ids: vec![id],
            started: false,
            stopped: false,
            held: None,
        }
    }

    pub fn add(&mut self, id: String) {
        self.open.insert(id.clone());
        self.ids.push(id);
    }

    /// A steered message that couldn't be written: the turn's end, when only
    /// that was holding it.
    pub fn forget(&mut self, id: &str) -> Option<End> {
        self.ids.retain(|i| i != id);
        self.open.remove(id);
        match self.open.is_empty() {
            true => self.held.take(),
            false => None,
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.ids.iter().any(|i| i == id)
    }

    /// A `result` line: how the turn ended, when it is this turn's last.
    /// `reports_ids`: this Claude Code tells how far each message got.
    pub fn result(&mut self, message: &Value, reports_ids: bool) -> Option<End> {
        let answered: Vec<&str> = message
            .get("user_message_uuids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .chain(message.get("user_message_uuid"))
            .filter_map(Value::as_str)
            .collect();
        if answered.is_empty() {
            let own = message
                .pointer("/origin/kind")
                .and_then(Value::as_str)
                .is_none_or(|kind| kind == "human");
            if !own || (reports_ids && !self.started) {
                return None;
            }
            self.open.clear();
        } else {
            if !answered.iter().any(|id| self.has(id)) {
                return None;
            }
            for id in answered {
                self.open.remove(id);
            }
        }
        let end = self.end_of(message);
        if !self.stopped && !self.open.is_empty() {
            self.held = Some(end);
            return None;
        }
        Some(end)
    }

    /// How a `result` says it went.
    pub fn end_of(&self, message: &Value) -> End {
        if self.stopped {
            Ok(StopReason::Cancelled)
        } else if message.get("subtype").and_then(Value::as_str) == Some("success")
            && !message
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            Ok(StopReason::EndTurn)
        } else {
            let why = message
                .get("result")
                .and_then(Value::as_str)
                .or_else(|| message.pointer("/errors/0").and_then(Value::as_str))
                .unwrap_or("Claude Code stopped with an error.");
            Err(RpcError::other(why))
        }
    }

    /// A message moved on: the turn's end, when that settles it.
    pub fn message_state(&mut self, id: &str, state: &str) -> Option<End> {
        if !self.has(id) {
            return None;
        }
        let dropped = matches!(state, "cancelled" | "discarded");
        if state == "started" {
            self.started = true;
        } else if dropped || state == "completed" {
            self.open.remove(id);
        }
        // Dropped before it began: no result will come for it.
        if dropped && !self.started && self.ids.first().is_some_and(|first| first == id) {
            return Some(match self.stopped {
                true => Ok(StopReason::Cancelled),
                false => Err(RpcError::other("Claude Code didn't take the message.")),
            });
        }
        match self.open.is_empty() {
            true => self.held.take().map(|end| {
                if self.stopped {
                    Ok(StopReason::Cancelled)
                } else {
                    end
                }
            }),
            false => None,
        }
    }
}
