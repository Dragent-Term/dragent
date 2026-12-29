//! Undoing the files an agent changed: what the host said about it, and the
//! small controls that ask.

use std::collections::HashMap;

use dragent_host::chat::{UndoFile, UndoFrom};

/// What is known about undoing one range of turns.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// Asked, and the answer isn't here yet.
    Asking,
    /// The host has files to put back.
    Files(Vec<UndoFile>),
    /// Nothing can be undone there.
    Nothing,
    /// It couldn't be worked out.
    Failed(String),
}

impl Look {
    pub fn files(&self) -> &[UndoFile] {
        match self {
            Look::Files(files) => files,
            _ => &[],
        }
    }
}

fn key(from: &UndoFrom) -> String {
    match from {
        UndoFrom::Message { id } => format!("m:{id}"),
        UndoFrom::Turn { turn } => format!("t:{turn}"),
    }
}

/// What the host said about undoing, for each range asked about.
#[derive(Default)]
pub struct UndoState {
    looks: HashMap<String, Look>,
}

impl UndoState {
    pub fn look(&self, from: &UndoFrom) -> Option<&Look> {
        self.looks.get(&key(from))
    }

    pub fn files(&self, from: &UndoFrom) -> &[UndoFile] {
        self.look(from).map_or(&[], Look::files)
    }

    /// Mark `from` as being asked about. True when it is new: ask the host.
    pub fn ask(&mut self, from: &UndoFrom) -> bool {
        match self.looks.get(&key(from)) {
            Some(_) => false,
            None => {
                self.looks.insert(key(from), Look::Asking);
                true
            }
        }
    }

    pub fn heard(&mut self, from: UndoFrom, answer: Result<Vec<UndoFile>, String>) {
        let look = match answer {
            Ok(files) if files.is_empty() => Look::Nothing,
            Ok(files) => Look::Files(files),
            Err(why) => Look::Failed(why),
        };
        self.looks.insert(key(&from), look);
    }

    /// Forget the answer about `from`, to ask again.
    pub fn forget(&mut self, from: &UndoFrom) {
        self.looks.retain(|held, look| *look == Look::Asking || *held != key(from));
    }

    /// Forget every answer but those on their way: the files may be others now.
    pub fn stale(&mut self) {
        self.looks.retain(|_, look| *look == Look::Asking);
    }

    /// How many files would be put back.
    pub fn undoable(files: &[UndoFile]) -> usize {
        files.iter().filter(|file| !file.changed_since).count()
    }

    /// A file the host said it will leave alone.
    pub fn kept(files: &[UndoFile]) -> impl Iterator<Item = &str> {
        files
            .iter()
            .filter(|file| file.changed_since)
            .map(|file| file.path.as_str())
    }
}

/// Whether `agent` can go on from an earlier point of a conversation. The
/// others start fresh there and are told what was said.
#[cfg(not(target_family = "wasm"))]
pub fn rewinds(agent: &str) -> bool {
    dragent_acp::agents::rewinds(agent)
}

#[cfg(target_family = "wasm")]
pub fn rewinds(_: &str) -> bool {
    true
}

/// The first few names, and how many more there are.
pub fn some_names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    const SHOWN: usize = 3;
    let names: Vec<&str> = names.collect();
    let first = names.iter().take(SHOWN).copied().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(SHOWN) {
        0 => first,
        more => crate::i18n::translate_fmt(
            "chat.undo.and-more",
            "{files} and {n} more",
            &[("files", &first), ("n", &more.to_string())],
        ),
    }
}

/// What the chat says after files were put back.
pub fn told(files: &[String], kept: &[String]) -> String {
    let words = match files.len() {
        0 => crate::i18n::translate("chat.undone.none", "No files were undone"),
        1 => crate::i18n::translate("chat.undone.one", "Undid changes to 1 file"),
        many => crate::i18n::translate_fmt(
            "chat.undone.many",
            "Undid changes to {n} files",
            &[("n", &many.to_string())],
        ),
    };
    if kept.is_empty() {
        return words;
    }
    crate::i18n::translate_fmt(
        "chat.undone.kept",
        "{words} · left alone: {files}",
        &[("words", &words), ("files", &some_names(kept.iter().map(String::as_str)))],
    )
}

/// Whether two names are one file: a tool may name it whole and the host from
/// the chat's folder.
pub fn same_file(one: &str, other: &str) -> bool {
    let ends = |long: &str, short: &str| {
        long.strip_suffix(short).is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
    };
    let (one, other) = (one.replace('\\', "/"), other.replace('\\', "/"));
    ends(&one, &other) || ends(&other, &one)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cut_short_and_files_are_matched_whole() {
        assert_eq!(some_names(["a", "b", "c", "d", "e"].into_iter()), "a, b, c and 2 more");
        assert!(same_file("/work/src/a.rs", "src/a.rs"));
        assert!(!same_file("/work/src/aa.rs", "a.rs"));
        assert_eq!(told(&[], &["a.rs".into()]), "No files were undone · left alone: a.rs");
    }
}
