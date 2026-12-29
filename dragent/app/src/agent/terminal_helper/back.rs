//! What a block of the terminal's agent asks its chat for later on: going
//! back to before it, what its steps did, and the pages it made. All of it
//! waits for the host: background threads only.

use std::path::Path;

use dragent_host::chat::{ChatAnswer, ChatEvent, ChatRequest, Entry, UndoFile, UndoFrom};
use uuid::Uuid;

use crate::chat::from_events::Conversation;
use crate::chat::tab::link::{host_of, Host};

/// The files that would be put back when going back to before message `from`,
/// with those that were changed again since.
pub(crate) fn undoable(folder: &Path, chat: Uuid, from: Uuid) -> Result<Vec<UndoFile>, String> {
    match host_of(folder).chat(ChatRequest::Undoable {
        chat,
        from: UndoFrom::Message { id: from },
    })? {
        ChatAnswer::Undoable { files } => Ok(files),
        _ => Ok(Vec::new()),
    }
}

/// Take message `to` and all after it out of the conversation. `undo`: put
/// the agent's files back first; when that fails nothing is taken out.
pub(crate) fn go_back(folder: &Path, chat: Uuid, to: Uuid, undo: bool) -> Result<(), String> {
    go_back_on(host_of(folder).as_ref(), chat, to, undo)
}

pub(super) fn go_back_on(host: &dyn Host, chat: Uuid, to: Uuid, undo: bool) -> Result<(), String> {
    if undo {
        host.chat(ChatRequest::Undo {
            chat,
            from: UndoFrom::Message { id: to },
        })?;
    }
    host.chat(ChatRequest::GoBack { chat, to }).map(drop)
}

/// The conversation from message `from` up to message `until`, or to its end.
pub(crate) fn read(
    folder: &Path,
    agent: &str,
    chat: Uuid,
    from: Uuid,
    until: Option<Uuid>,
) -> Result<Conversation, String> {
    const AT_ONCE: usize = 500;
    let host = host_of(folder);
    let (mut all, mut before) = (Vec::<Entry>::new(), None);
    let is = |entry: &Entry, message: Uuid| matches!(&entry.event, ChatEvent::You { id, .. } if *id == message);
    loop {
        let ChatAnswer::Entries { mut entries, more } = host.chat(ChatRequest::Read {
            chat,
            before,
            limit: AT_ONCE,
        })?
        else {
            break;
        };
        let found = entries.iter().any(|entry| is(entry, from));
        before = entries.first().map(|entry| entry.seq);
        entries.append(&mut all);
        all = entries;
        if found || !more || before.is_none() {
            break;
        }
    }
    let start = all.iter().position(|entry| is(entry, from));
    let start = start.ok_or_else(|| {
        crate::i18n::translate(
            "terminal.block.no-details",
            "What it did here is no longer kept.",
        )
    })?;
    let end = until.and_then(|until| all.iter().position(|entry| is(entry, until)));
    Ok(Conversation::from_entries(
        agent,
        &all[start..end.unwrap_or(all.len()).max(start)],
    ))
}

/// The HTML of page `id` the agent answered with.
pub(crate) fn page(folder: &Path, chat: Uuid, id: Uuid) -> Result<String, String> {
    match host_of(folder).chat(ChatRequest::Page { chat, id })? {
        ChatAnswer::Page { html } => Ok(html),
        _ => Err(crate::i18n::translate(
            "chat.page.gone",
            "This page is no longer there.",
        )),
    }
}
