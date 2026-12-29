//! The buttons, folds and switches a piece of the interface was drawn with.
//!
//! A drawing can be kept and shown again for as long as these are as they
//! were: the pointer on none of them that it wasn't on, nothing folded out,
//! nothing just copied.

use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Duration;

use warpui_core::elements::MouseStateHandle;
use web_time::Instant;

/// How long a button without a host says that it copied.
pub(crate) const COPIED_FOR: Duration = Duration::from_millis(1600);

/// What was used while drawing.
#[derive(Clone, Default)]
pub struct DrawnWith {
    pointers: Vec<MouseStateHandle>,
    toggles: Vec<Rc<Cell<bool>>>,
    copied: Vec<Rc<Cell<Option<Instant>>>>,
}

thread_local! {
    /// The drawings being noted, innermost last. Drawing is synchronous on
    /// the interface thread, so a stack is safe.
    static NOTING: RefCell<Vec<DrawnWith>> = const { RefCell::new(Vec::new()) };
}

impl DrawnWith {
    /// Changes whenever one of them does.
    pub fn state(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for pointer in &self.pointers {
            let pointer = pointer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                pointer.is_hovered(),
                pointer.is_mouse_over_element(),
                pointer.is_clicked(),
            )
                .hash(&mut hasher);
        }
        for toggle in &self.toggles {
            toggle.get().hash(&mut hasher);
        }
        for copied in &self.copied {
            copied
                .get()
                .is_some_and(|at| at.elapsed() < COPIED_FOR)
                .hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// Draw with `draw`, noting what it uses.
pub fn noting<T>(draw: impl FnOnce() -> T) -> (T, DrawnWith) {
    /// Takes its notes off the stack, also when `draw` panics.
    struct Noting;
    impl Drop for Noting {
        fn drop(&mut self) {
            NOTING.with(|noting| noting.borrow_mut().pop());
        }
    }
    NOTING.with(|noting| noting.borrow_mut().push(DrawnWith::default()));
    let on = Noting;
    let drawn = draw();
    let with = NOTING.with(|noting| noting.borrow_mut().last_mut().map(std::mem::take));
    drop(on);
    (drawn, with.unwrap_or_default())
}

fn note(add: impl FnOnce(&mut DrawnWith)) {
    NOTING.with(|noting| {
        if let Some(with) = noting.borrow_mut().last_mut() {
            add(with);
        }
    });
}

pub(crate) fn pointer(handle: &MouseStateHandle) {
    note(|with| with.pointers.push(handle.clone()));
}

pub(crate) fn toggle(cell: &Rc<Cell<bool>>) {
    note(|with| with.toggles.push(cell.clone()));
}

pub(crate) fn copied(cell: &Rc<Cell<Option<Instant>>>) {
    note(|with| with.copied.push(cell.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::render::markdown_state::{copied_cell, toggle_cell};

    #[test]
    fn a_drawing_is_stale_once_a_control_it_was_drawn_with_changes() {
        let ((), with) = noting(|| {
            toggle_cell("drawn-with:wrap", true);
            copied_cell("drawn-with:copy");
        });
        let was = with.state();
        toggle_cell("drawn-with:other", true).set(false);
        assert_eq!(with.state(), was, "not one of its own");
        toggle_cell("drawn-with:wrap", true).set(false);
        let folded = with.state();
        assert_ne!(folded, was);
        copied_cell("drawn-with:copy").set(Some(Instant::now()));
        assert_ne!(with.state(), folded);
        // "Copied" goes away by itself, without a click.
        copied_cell("drawn-with:copy").set(Instant::now().checked_sub(COPIED_FOR));
        assert_eq!(with.state(), folded);
    }
}
