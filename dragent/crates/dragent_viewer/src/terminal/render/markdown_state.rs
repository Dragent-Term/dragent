//! UI state that must survive redraws for interactive Markdown pieces
//! (code wrap toggles, fold-outs, copy menus, sideways scrolls).
//!
//! The shared renderer is called by several views from plain functions, so
//! the state cannot live on a view. A caller that knows which text it is
//! drawing opens a [`scope`], and pieces are then remembered by their
//! position in it: text still being written keeps what the person opened.
//! Without a scope a piece is remembered by what it says.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use warpui::elements::ClippedScrollStateHandle;
use warpui_core::elements::MouseStateHandle;
use web_time::Instant;

use crate::terminal::render::drawn_with;
use crate::terminal::render::markdown_stream::note_name;

const MAX_HANDLES: usize = 4096;

/// Handles by key. When full, the quarter drawn longest ago is dropped.
struct Store<T> {
    held: HashMap<String, (u64, T)>,
    drawn: u64,
    limit: usize,
}

impl<T: Clone> Store<T> {
    fn new(limit: usize) -> Self {
        Self {
            held: HashMap::new(),
            drawn: 0,
            limit,
        }
    }

    fn get(&mut self, key: &str, make: impl FnOnce() -> T) -> T {
        self.drawn += 1;
        if let Some((drawn, value)) = self.held.get_mut(key) {
            *drawn = self.drawn;
            return value.clone();
        }
        if self.held.len() >= self.limit {
            let mut ages: Vec<u64> = self.held.values().map(|(drawn, _)| *drawn).collect();
            ages.sort_unstable();
            let cut = ages[ages.len() / 4];
            self.held.retain(|_, (drawn, _)| *drawn > cut);
        }
        let value = make();
        self.held
            .insert(key.to_string(), (self.drawn, value.clone()));
        value
    }
}

thread_local! {
    static TOGGLES: RefCell<Store<Rc<Cell<bool>>>> = RefCell::new(Store::new(MAX_HANDLES));
    static COPIED: RefCell<Store<Rc<Cell<Option<Instant>>>>> = RefCell::new(Store::new(MAX_HANDLES));
    static SCROLLS: RefCell<Store<ClippedScrollStateHandle>> = RefCell::new(Store::new(MAX_HANDLES));
    static MOUSES: RefCell<Store<MouseStateHandle>> = RefCell::new(Store::new(MAX_HANDLES));
    /// The texts being drawn, innermost last. Drawing is synchronous on the
    /// UI thread, so a stack is safe.
    static SCOPES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static REPLY_NOTES: RefCell<Option<ReplyNotes>> = const { RefCell::new(None) };
    /// Footnote number maps for the render in progress, innermost last.
    static FOOTNOTE_NUMBERS: RefCell<Vec<HashMap<String, usize>>> = const { RefCell::new(Vec::new()) };
}

/// A shared boolean starting at `default` on first use, kept across renders.
pub(crate) fn toggle_cell(key: &str, default: bool) -> Rc<Cell<bool>> {
    let cell = TOGGLES.with(|held| held.borrow_mut().get(key, || Rc::new(Cell::new(default))));
    drawn_with::toggle(&cell);
    cell
}

/// When a button that has no host to confirm for it last copied.
pub(crate) fn copied_cell(key: &str) -> Rc<Cell<Option<Instant>>> {
    let cell = COPIED.with(|held| held.borrow_mut().get(key, Default::default));
    drawn_with::copied(&cell);
    cell
}

pub(crate) fn scroll_handle(key: &str) -> ClippedScrollStateHandle {
    SCROLLS.with(|held| held.borrow_mut().get(key, Default::default))
}

pub(crate) fn mouse_handle(key: &str) -> MouseStateHandle {
    let handle = MOUSES.with(|held| held.borrow_mut().get(key, Default::default));
    drawn_with::pointer(&handle);
    handle
}

/// Leaves its scope when dropped.
pub(crate) struct Scope;

impl Drop for Scope {
    fn drop(&mut self) {
        SCOPES.with(|scopes| scopes.borrow_mut().pop());
    }
}

/// Names the text drawn until the returned guard goes, inside any scope
/// already open.
#[must_use]
pub(crate) fn scope(name: &str) -> Scope {
    SCOPES.with(|scopes| {
        let mut scopes = scopes.borrow_mut();
        let full = match scopes.last() {
            Some(outer) => format!("{outer}/{name}"),
            None => name.to_string(),
        };
        scopes.push(full);
    });
    Scope
}

/// The key of the piece at event `at`: its place in the open scope, or
/// failing one, its content.
pub(crate) fn state_key(kind: &str, at: usize, content: &str) -> String {
    SCOPES.with(|scopes| match scopes.borrow().last() {
        Some(scope) => format!("{scope}/{kind}:{at}"),
        None => {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            content.hash(&mut hasher);
            format!("{kind}:{:x}", hasher.finish())
        }
    })
}

struct ReplyNotes {
    numbers: HashMap<String, usize>,
    /// Definitions handed along with a block but written elsewhere.
    elsewhere: HashSet<String>,
}

/// Ends the reply's numbering when dropped.
pub(crate) struct ReplyNotesGuard(Option<ReplyNotes>);

impl Drop for ReplyNotesGuard {
    fn drop(&mut self) {
        REPLY_NOTES.with(|held| *held.borrow_mut() = self.0.take());
    }
}

/// Until the guard goes, footnotes are numbered by `numbers` and those in
/// `elsewhere` are not listed.
#[must_use]
pub(crate) fn reply_notes(numbers: &HashMap<String, usize>, elsewhere: &str) -> ReplyNotesGuard {
    let notes = ReplyNotes {
        numbers: numbers.clone(),
        elsewhere: elsewhere
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("[^")?.split_once("]:"))
            .map(|(label, _)| note_name(label))
            .collect(),
    };
    ReplyNotesGuard(REPLY_NOTES.with(|held| held.borrow_mut().replace(notes)))
}

/// The number a footnote has in the whole reply, when one is being drawn.
pub(crate) fn reply_note_number(label: &str) -> Option<usize> {
    REPLY_NOTES.with(|held| held.borrow().as_ref()?.numbers.get(&note_name(label)).copied())
}

/// Whether a footnote is listed by another block of the reply.
pub(crate) fn listed_elsewhere(label: &str) -> bool {
    REPLY_NOTES.with(|held| {
        held.borrow().as_ref().is_some_and(|notes| notes.elsewhere.contains(&note_name(label)))
    })
}

/// Makes `numbers` the active footnote numbering until the matching pop.
pub(crate) fn push_footnote_numbers(numbers: HashMap<String, usize>) {
    FOOTNOTE_NUMBERS.with(|stack| stack.borrow_mut().push(numbers));
}

pub(crate) fn pop_footnote_numbers() {
    FOOTNOTE_NUMBERS.with(|stack| {
        stack.borrow_mut().pop();
    });
}

/// The number to show for a footnote label in the render in progress, or
/// the label as written.
pub(crate) fn footnote_number(label: &str) -> String {
    FOOTNOTE_NUMBERS
        .with(|stack| {
            stack
                .borrow()
                .last()
                .and_then(|numbers| numbers.get(label).copied())
        })
        .map_or_else(|| label.to_string(), |number| number.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_still_being_written_keeps_its_state() {
        let _reply = scope("reply:7");
        toggle_cell(&state_key("code", 4, "let a"), true).set(false);
        assert!(!toggle_cell(&state_key("code", 4, "let a = 1;"), true).get());
        assert!(toggle_cell(&state_key("code", 9, "let a"), true).get());
        let inner = scope("fold");
        assert!(toggle_cell(&state_key("code", 4, "let a"), true).get());
        drop(inner);
        assert!(!toggle_cell(&state_key("code", 4, "x"), true).get());
    }

    #[test]
    fn without_a_scope_the_content_tells_blocks_apart() {
        assert_ne!(state_key("code", 1, "a"), state_key("code", 1, "b"));
        assert_eq!(state_key("code", 1, "a"), state_key("code", 5, "a"));
    }

    #[test]
    fn a_full_store_drops_what_was_drawn_longest_ago() {
        let mut store: Store<Rc<Cell<bool>>> = Store::new(8);
        store.get("open", Default::default).set(true);
        for index in 0..100 {
            store.get(&format!("other:{index}"), Default::default);
            assert!(store.get("open", Default::default).get());
        }
        assert!(store.held.len() <= 8);
    }
}
