//! The running turn of a Codex thread and what ends it.

use std::sync::mpsc;

use crate::rpc::RpcError;
use crate::StopReason;

pub(super) type End = Result<StopReason, RpcError>;

/// How `turn/completed` says it went.
pub(super) fn end_of(status: &str, error: Option<&str>) -> End {
    match status {
        "interrupted" => Ok(StopReason::Cancelled),
        "failed" => Err(RpcError::other(error.unwrap_or("The turn failed."))),
        _ => Ok(StopReason::EndTurn),
    }
}

/// Who is told how the turn ended.
pub(super) enum Waiter {
    /// A blocked `prompt`: any completion of its thread ends it.
    Call(mpsc::Sender<End>),
    /// A `send`, by its turn number: only its own turn's completion does.
    Event(u64),
}

pub(super) struct Running {
    /// Which start this is, to tell it from a later one of the same thread.
    pub serial: u64,
    pub waiter: Waiter,
    /// Codex's id for the turn, once `turn/start` answered.
    pub id: Option<String>,
    /// Completions that came before that answer.
    pub early: Vec<(String, End)>,
    /// Stopped before the id was known.
    pub stop: bool,
    /// A `thread/compact/start` run, whose end has no turn id in its answer.
    pub compact: bool,
}
