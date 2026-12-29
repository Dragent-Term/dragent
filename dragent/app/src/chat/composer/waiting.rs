//! Messages waiting above the box, while the list changes underneath: the
//! agent takes one, another device edits one, the person is half way through.

use dragent_host::chat::Waiting;
use uuid::Uuid;

/// The waiting message being edited in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editing {
    pub id: Uuid,
    /// Its text as last seen from the tab.
    pub original: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Follow {
    /// Leave the edit field as it is.
    Keep,
    /// The message changed elsewhere and the person had not touched it.
    Refresh(String),
    /// It left the list; `unsaved` is what the person had typed into it.
    Gone { unsaved: Option<String> },
}

/// What a new list means for an open edit holding `current`.
pub fn follow(editing: &mut Editing, current: &str, list: &[Waiting]) -> Follow {
    let untouched = current == editing.original;
    let Some(entry) = list.iter().find(|entry| entry.id == editing.id) else {
        let unsaved = (!untouched && !current.trim().is_empty()).then(|| current.to_string());
        return Follow::Gone { unsaved };
    };
    if entry.text == editing.original {
        return Follow::Keep;
    }
    if untouched {
        editing.original = entry.text.clone();
        Follow::Refresh(entry.text.clone())
    } else {
        Follow::Keep
    }
}

/// Move `id` to place `to` in the list. False when nothing moved.
pub fn moved(list: &mut Vec<Waiting>, id: Uuid, to: usize) -> bool {
    let Some(from) = list.iter().position(|entry| entry.id == id) else {
        return false;
    };
    let to = to.min(list.len() - 1);
    if from == to {
        return false;
    }
    let entry = list.remove(from);
    list.insert(to, entry);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: u128, text: &str) -> Waiting {
        Waiting {
            id: Uuid::from_u128(n),
            text: text.into(),
            files: Vec::new(),
            from: None,
        }
    }

    fn editing(text: &str) -> Editing {
        Editing {
            id: Uuid::from_u128(1),
            original: text.into(),
        }
    }

    #[test]
    fn an_edit_survives_the_list_changing_around_it() {
        let list = [entry(2, "other"), entry(1, "mine")];
        assert_eq!(
            follow(&mut editing("mine"), "mine, more", &list),
            Follow::Keep
        );
    }

    #[test]
    fn a_change_elsewhere_shows_only_if_the_person_had_not_typed() {
        let list = [entry(1, "newer")];
        assert_eq!(
            follow(&mut editing("mine"), "mine", &list),
            Follow::Refresh("newer".into())
        );
        assert_eq!(follow(&mut editing("mine"), "my edit", &list), Follow::Keep);
    }

    #[test]
    fn typing_is_kept_when_the_message_leaves_the_list() {
        assert_eq!(
            follow(&mut editing("mine"), "my edit", &[]),
            Follow::Gone {
                unsaved: Some("my edit".into())
            }
        );
        assert_eq!(
            follow(&mut editing("mine"), "mine", &[]),
            Follow::Gone { unsaved: None }
        );
    }

    #[test]
    fn moving_lands_on_the_asked_place() {
        let mut list = vec![entry(1, "a"), entry(2, "b"), entry(3, "c")];
        assert!(moved(&mut list, Uuid::from_u128(1), 2));
        assert_eq!(
            list.iter().map(|e| e.text.as_str()).collect::<String>(),
            "bca"
        );
        assert!(!moved(&mut list, Uuid::from_u128(1), 9));
        assert!(!moved(&mut list, Uuid::from_u128(9), 0));
    }
}
