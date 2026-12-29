//! An agent chat as a member of a team. A chat's id is its member's pane, and
//! what a terminal agent does through its terminal (being typed to, being
//! read, answering a prompt) a chat does through the chat service.

use uuid::Uuid;

use crate::chat::{
    Chat, ChatAnswer, ChatEvent, ChatRequest, ChatState, Choice, Entry, Question, TEAM, ToolStatus,
};
use crate::client::HostClient;
use crate::team_courier::SessionView;

/// Stands where a terminal agent's session names its workspace.
const SEAT: &str = "agent-chat";
/// The entries looked at for what a chat's agent last did.
const LOOK_BACK: usize = 200;

/// The chat that is member `pane`, from its record on disk.
pub fn find(pane: &str) -> Option<Chat> {
    let id = Uuid::parse_str(pane).ok()?;
    crate::chat_service::saved_chat(id)
}

/// Its seat in a team.
pub fn member(chat: Chat) -> crate::team::Member {
    crate::team::Member {
        pane: Some(chat.id.to_string()),
        terminal: None,
        agent: Some(chat.agent),
        conversation: chat.session,
        ..Default::default()
    }
}

/// What it is doing, in the words terminal agents' hooks use, and since when.
pub fn activity(chat: &Chat) -> (String, i64) {
    let event = match chat.state {
        ChatState::Starting | ChatState::Working => "Start",
        ChatState::NeedsYou => "PermissionRequest",
        ChatState::Interrupted | ChatState::NeedsSignIn | ChatState::NotInstalled => "Failed",
        ChatState::Idle if chat.paused.is_some() => "Failed",
        // It goes on with what waits by itself.
        ChatState::Idle if !chat.waiting.is_empty() => "Start",
        ChatState::Idle => "Stop",
    };
    (event.into(), chat.updated_at_ms)
}

/// Whether its agent can still take a message.
pub fn alive(chat: &Chat) -> bool {
    !matches!(chat.state, ChatState::NeedsSignIn | ChatState::NotInstalled)
}

pub fn view(chat: &Chat) -> SessionView {
    let (event, at) = activity(chat);
    SessionView {
        workspace_id: SEAT.into(),
        terminal_id: chat.id.to_string(),
        active: alive(chat),
        // An idle chat has no process, and starts one for its next message.
        reachable: true,
        lost: false,
        activity: Some((event, at.max(0) as u64)),
        last_input_ms: None,
        input_sent: false,
        asleep: false,
        held: false,
        paused_holding: None,
        output_quiet_ms: None,
    }
}

/// The chat `session` stands for, when it isn't a terminal.
pub fn of_view(session: &SessionView) -> Option<Uuid> {
    (session.workspace_id == SEAT)
        .then(|| Uuid::parse_str(&session.terminal_id).ok())
        .flatten()
}

/// A message to the chat from its team: into the running turn, like text
/// typed into a terminal.
pub fn message(chat: Uuid, text: &str) -> ChatRequest {
    ChatRequest::Send {
        chat,
        id: Uuid::new_v4(),
        text: text.into(),
        files: Vec::new(),
        steer: true,
        from: Some(TEAM.into()),
    }
}

fn recent(client: &HostClient, chat: Uuid) -> Result<Vec<Entry>, String> {
    let request = ChatRequest::Read {
        chat,
        before: None,
        limit: LOOK_BACK,
    };
    match client.chat(request)? {
        ChatAnswer::Entries { entries, .. } => Ok(entries),
        _ => Err("The chat couldn't be read.".into()),
    }
}

/// The last `lines` lines of the conversation, as text.
pub fn screen(client: &HostClient, chat: Uuid, lines: usize) -> Result<String, String> {
    let text = as_text(&recent(client, chat)?);
    let rows: Vec<_> = text.lines().collect();
    Ok(rows[rows.len().saturating_sub(lines)..].join("\n"))
}

/// What pressing `keys` would do at a terminal agent's prompt.
pub fn keys(client: &HostClient, chat: Uuid, keys: &[Vec<u8>]) -> Result<(), String> {
    let request = match open_question(&recent(client, chat)?) {
        Some((question, choices)) => {
            let choice = chosen(&choices, keys).ok_or_else(|| {
                format!(
                    "Answer with the number of a choice, 1 to {}, or esc to refuse.",
                    choices.len()
                )
            })?;
            ChatRequest::Answer {
                chat,
                question,
                choice,
            }
        }
        None if keys.iter().any(|key| key == b"\x1b" || key == b"\x03") => {
            ChatRequest::Stop { chat }
        }
        None => return Err("It isn't asking anything now.".into()),
    };
    client.chat(request).map(|_| ())
}

/// What the chat in `pane` asks to do, in one line.
pub fn asks(client: &HostClient, pane: &str) -> Option<String> {
    let chat = find(pane)?;
    let entries = recent(client, chat.id).ok()?;
    let question = unanswered(&entries)?;
    let title = question.tool.as_ref()?.title.lines().next()?.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// The newest question nobody answered, with its choices.
fn open_question(entries: &[Entry]) -> Option<(String, Vec<Choice>)> {
    unanswered(entries).map(|question| (question.id.clone(), question.choices.clone()))
}

fn unanswered(entries: &[Entry]) -> Option<&Question> {
    let mut answered = Vec::new();
    for entry in entries.iter().rev() {
        match &entry.event {
            ChatEvent::Answered { question, .. } | ChatEvent::Replied { question, .. } => {
                answered.push(question)
            }
            ChatEvent::TurnEnded { .. } => return None,
            ChatEvent::Asked(question) if !answered.contains(&&question.id) => {
                return Some(question);
            }
            _ => {}
        }
    }
    None
}

/// The choice `keys` name: its number, `y` or Enter for the first that
/// allows, `n` or Esc for the first that refuses.
fn chosen(choices: &[Choice], keys: &[Vec<u8>]) -> Option<String> {
    let of_kind = |kind: &str| choices.iter().find(|c| c.kind.starts_with(kind));
    keys.iter()
        .find_map(|key| match key.as_slice() {
            [digit @ b'1'..=b'9'] => choices.get(usize::from(digit - b'1')),
            b"y" | b"\r" => of_kind("allow"),
            b"n" | b"\x1b" | b"\x03" => of_kind("reject"),
            _ => None,
        })
        .map(|choice| choice.id.clone())
}

/// The conversation as a terminal would show it.
fn as_text(entries: &[Entry]) -> String {
    let mut out = String::new();
    let mut reply = None;
    let open = open_question(entries).map(|(id, _)| id);
    for entry in entries {
        if let ChatEvent::Text { reply: id, text } = &entry.event {
            if reply != Some(id) {
                out.push('\n');
            }
            reply = Some(id);
            out.push_str(text);
            continue;
        }
        if reply.take().is_some() {
            out.push('\n');
        }
        match &entry.event {
            ChatEvent::You { text, .. } => out.push_str(&format!("\n> {text}\n")),
            ChatEvent::Tool(tool) => out.push_str(&format!("• {}\n", tool.title)),
            ChatEvent::ToolUpdate {
                status: Some(ToolStatus::Failed),
                ..
            } => out.push_str("  failed\n"),
            ChatEvent::Asked(question) if Some(&question.id) == open.as_ref() => {
                let what = question.tool.as_ref().map_or("a question", |t| &t.title);
                out.push_str(&format!("\nIt asks before going on: {what}\n"));
                for (index, choice) in question.choices.iter().enumerate() {
                    out.push_str(&format!("  {}. {}\n", index + 1, choice.name));
                }
                if question.form.is_some() {
                    out.push_str("  (a form only the person can fill in)\n");
                }
            }
            ChatEvent::Page { title, .. } => out.push_str(&format!("[page shown: {title}]\n")),
            ChatEvent::Notice { text } => out.push_str(&format!("{text}\n")),
            _ => {}
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::TurnEnd;

    fn entry(seq: u64, event: ChatEvent) -> Entry {
        Entry { seq, at_ms: 0, turn: 1, event }
    }

    fn choice(id: &str, name: &str, kind: &str) -> Choice {
        Choice { id: id.into(), name: name.into(), kind: kind.into() }
    }

    fn asked(id: &str) -> ChatEvent {
        ChatEvent::Asked(Question {
            id: id.into(),
            tool: None,
            choices: vec![
                choice("allow", "Allow", "allow_once"),
                choice("chat", "Allow for this chat", "allow_always"),
                choice("deny", "Reject", "reject_once"),
            ],
            form: None,
        })
    }

    fn text(reply: &str, text: &str) -> ChatEvent {
        ChatEvent::Text { reply: reply.into(), text: text.into() }
    }

    #[test]
    fn a_lead_reads_the_conversation_and_the_open_question() {
        let entries = [
            entry(1, text("a", "I'll look ")),
            entry(2, text("a", "first.")),
            entry(3, text("b", "Now the tests.")),
            entry(4, asked("q1")),
        ];
        assert_eq!(
            as_text(&entries),
            "I'll look first.\nNow the tests.\n\nIt asks before going on: a question\n  \
             1. Allow\n  2. Allow for this chat\n  3. Reject"
        );
    }

    #[test]
    fn keys_answer_the_newest_open_question_only() {
        let answered = ChatEvent::Answered {
            question: "q1".into(),
            choice: "allow".into(),
            name: "Allow".into(),
        };
        let mut entries = vec![entry(1, asked("q1")), entry(2, answered)];
        assert!(open_question(&entries).is_none());
        entries.push(entry(3, asked("q2")));
        let (question, choices) = open_question(&entries).unwrap();
        assert_eq!(question, "q2");
        let pick = |key: &[u8]| chosen(&choices, &[key.to_vec()]);
        assert_eq!(pick(b"2").as_deref(), Some("chat"));
        assert_eq!(pick(b"\r").as_deref(), Some("allow"));
        assert_eq!(pick(b"\x1b").as_deref(), Some("deny"));
        assert_eq!(pick(b"9"), None);
        entries.push(entry(4, ChatEvent::TurnEnded { end: TurnEnd::Stopped }));
        assert!(open_question(&entries).is_none());
    }
}
