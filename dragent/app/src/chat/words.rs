//! A conversation, or one turn of it, as Markdown: to be copied or saved.

use super::layout::Entry;

/// Both sides' words under a heading each. Work, cards and times are left out:
/// this is what is passed on to somebody else.
pub fn of<C>(rows: &[Entry<C>], agent: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut whose: Option<bool> = None;
    for row in rows {
        let (yours, text) = match row {
            Entry::You { text, .. } => (true, text),
            Entry::Reply { text, .. } => (false, text),
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        // What an agent says between its steps is one answer.
        if whose != Some(yours) || yours {
            let name = match yours {
                true => crate::i18n::translate("chat.words.you", "You"),
                false => agent.to_string(),
            };
            parts.push(format!("## {name}"));
            whose = Some(yours);
        }
        parts.push(text.trim().to_string());
    }
    parts.join("\n\n") + "\n"
}

/// The same with the chat's title over it.
pub fn whole<C>(title: &str, rows: &[Entry<C>], agent: &str) -> String {
    format!("# {title}\n\n{}", of(rows, agent))
}

/// The rows of the turn that reply `id` is part of: from the message that
/// started it to the last word before the next one.
pub fn turn_of<'a, C>(rows: &'a [Entry<C>], id: &str) -> &'a [Entry<C>] {
    let starts = |row: &Entry<C>| match row {
        Entry::You { note, .. } => note.as_ref().is_none_or(|note| !note.joined()),
        Entry::Woke { .. } => true,
        _ => false,
    };
    let Some(at) = rows
        .iter()
        .position(|row| matches!(row, Entry::Reply { id: held, .. } if held == id))
    else {
        return &[];
    };
    let from = rows[..at].iter().rposition(starts).unwrap_or(0);
    let to = rows[at..]
        .iter()
        .position(starts)
        .map_or(rows.len(), |after| at + after);
    &rows[from..to]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::layout::YouNote;

    fn you(text: &str, note: Option<YouNote>) -> Entry<()> {
        Entry::You {
            id: text.into(),
            text: text.into(),
            at: None,
            note,
        }
    }

    fn reply(id: &str) -> Entry<()> {
        Entry::Reply {
            id: id.into(),
            text: format!("Said {id}."),
            at: None,
            streaming: false,
        }
    }

    #[test]
    fn a_turn_is_the_question_and_all_that_was_said_to_it() {
        let rows = [
            you("One", None),
            reply("a"),
            you("Two", None),
            reply("b"),
            you("And this", Some(YouNote::Steered)),
            reply("c"),
            reply("d"),
            you("Three", None),
        ];
        assert_eq!(
            of(turn_of(&rows, "c"), "Claude"),
            "## You\n\nTwo\n\n## Claude\n\nSaid b.\n\n## You\n\nAnd this\n\n## Claude\n\nSaid c.\n\nSaid d.\n"
        );
        assert_eq!(turn_of(&rows, "a").len(), 2);
        assert!(turn_of(&rows, "gone").is_empty());
        assert!(whole("Fix it", &rows, "Claude").starts_with("# Fix it\n\n## You\n\nOne\n"));
    }
}
