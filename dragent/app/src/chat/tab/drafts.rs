//! What was typed in a chat's message box and not sent, kept for the next
//! time it is open. One file a chat. Background threads only.

use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::chat::composer::{write_private, Draft};

/// Which chat a draft belongs to. A chat not started yet goes by its pane.
pub type Key = Uuid;

/// How far the tab has got with keeping the box's draft.
#[derive(Default)]
pub struct Keeper {
    /// What is on disk, and under which name.
    pub kept: Option<(Key, Draft)>,
    /// The saved draft has been looked for: before that an empty box says
    /// nothing.
    pub ready: bool,
    /// A look at the box is due, or a write is on its way.
    pub busy: bool,
}

#[cfg(not(test))]
fn folder() -> PathBuf {
    dragent_paths::home().join("agent-chats").join("drafts")
}

/// Never the person's own.
#[cfg(test)]
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("dragent-draft-tests-{}", std::process::id()))
}

fn file(folder: &Path, key: Key) -> PathBuf {
    folder.join(format!("{key}.json"))
}

/// The draft of the first of `keys` that has one, with its key.
pub fn load(keys: &[Key]) -> Option<(Key, Draft)> {
    let folder = folder();
    keys.iter().find_map(|key| Some((*key, load_from(&folder, *key)?)))
}

/// `draft` is what chat `key` has now; `before` the name it was kept under.
pub fn keep(key: Key, before: Option<Key>, draft: &Draft) {
    // Most tests use this one chat at the same time, and would find each
    // other's words in the box.
    #[cfg(test)]
    if key == Uuid::from_u128(1) {
        return;
    }
    if let Err(error) = keep_in(&folder(), key, before, draft) {
        log::warn!("[chat] couldn't keep an unsent message: {error}");
    }
}

pub fn forget(key: Key) {
    let _ = std::fs::remove_file(file(&folder(), key));
}

fn load_from(folder: &Path, key: Key) -> Option<Draft> {
    let bytes = std::fs::read(file(folder, key)).ok()?;
    let mut draft: Draft = serde_json::from_slice(&bytes).ok()?;
    draft.files.retain(|path| path.exists());
    (!draft.is_empty()).then_some(draft)
}

fn keep_in(folder: &Path, key: Key, before: Option<Key>, draft: &Draft) -> Result<(), String> {
    let name = file(folder, key);
    if draft.is_empty() {
        let _ = std::fs::remove_file(&name);
    } else {
        let fresh = folder.join(format!("{}.new", Uuid::new_v4()));
        let bytes = serde_json::to_vec(draft).map_err(|e| e.to_string())?;
        write_private(&fresh, &bytes)?;
        std::fs::rename(fresh, name).map_err(|e| e.to_string())?;
    }
    if let Some(before) = before.filter(|before| *before != key) {
        let _ = std::fs::remove_file(file(folder, before));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(text: &str) -> Draft {
        Draft {
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_draft_comes_back_until_the_box_is_empty() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("drafts");
        let key = Uuid::new_v4();
        assert_eq!(load_from(&folder, key), None);
        keep_in(&folder, key, None, &draft("half a tho")).unwrap();
        keep_in(&folder, key, Some(key), &draft("half a thought")).unwrap();
        assert_eq!(load_from(&folder, key), Some(draft("half a thought")));
        assert_eq!(load_from(&folder, Uuid::new_v4()), None);
        keep_in(&folder, key, Some(key), &draft(" ")).unwrap();
        assert_eq!(load_from(&folder, key), None);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[test]
    fn a_started_chat_takes_its_draft_along() {
        let home = tempfile::tempdir().unwrap();
        let (pane, chat) = (Uuid::new_v4(), Uuid::new_v4());
        keep_in(home.path(), pane, None, &draft("next")).unwrap();
        keep_in(home.path(), chat, Some(pane), &draft("next one")).unwrap();
        assert_eq!(load_from(home.path(), pane), None);
        assert_eq!(load_from(home.path(), chat), Some(draft("next one")));
    }

    #[test]
    fn files_that_are_gone_are_left_out() {
        let home = tempfile::tempdir().unwrap();
        let there = home.path().join("there.txt");
        std::fs::write(&there, "x").unwrap();
        let key = Uuid::new_v4();
        let kept = Draft {
            text: String::new(),
            files: vec![there.clone(), home.path().join("gone.txt")],
            ..Default::default()
        };
        keep_in(home.path(), key, None, &kept).unwrap();
        assert_eq!(load_from(home.path(), key).unwrap().files, [there]);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_person_can_read_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = tempfile::tempdir().unwrap();
        let key = Uuid::new_v4();
        keep_in(home.path(), key, None, &draft("secret")).unwrap();
        let mode = std::fs::metadata(file(home.path(), key)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
