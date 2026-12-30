//! When a row's drawing can be shown again instead of made anew.
//!
//! A frame is laid out for every letter typed, every blink of the caret and
//! every step of an animation; reading and colouring the replies on screen
//! again each time is most of its cost. A finished block of a reply is kept
//! until something it shows changes. Any other row is kept between two
//! renders of the tab: whatever changes one asks for a render.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use dragent_viewer::terminal::render::drawn_with::{noting, DrawnWith};
use dragent_viewer::terminal::render::mermaid_render;
use warpui::elements::Element;

use super::rows::Props;
use crate::chat::from_events::ChatCard;
use crate::chat::layout::Line;
use crate::chat::transcript::Row;

#[derive(Default)]
pub struct Kept {
    /// Counts the tab's renders.
    renders: Cell<u64>,
    /// What the rows on screen were drawn with.
    with: RefCell<HashMap<Rc<str>, DrawnWith>>,
    /// Every row drawn, in order.
    #[cfg(test)]
    pub(super) drawn: RefCell<Vec<String>>,
}

/// More rows than this were drawn: those out of view are forgotten.
const MANY: usize = 400;

impl Kept {
    /// The tab renders: what isn't known to be as it was is drawn anew.
    pub fn rendered(&self) {
        self.renders.set(self.renders.get() + 1);
        let mut with = self.with.borrow_mut();
        if with.len() > MANY {
            // At worst the rows on screen are drawn once more.
            with.clear();
        }
    }

    pub fn note(&self, key: &Rc<str>, draw: impl FnOnce() -> Box<dyn Element>) -> Box<dyn Element> {
        let (element, with) = noting(draw);
        #[cfg(test)]
        self.drawn.borrow_mut().push(key.to_string());
        self.with.borrow_mut().insert(key.clone(), with);
        element
    }

    /// What the drawing of `row` depends on; see [`crate::chat::transcript::RowDrawer::stamp`].
    pub fn stamp(&self, row: &Row<'_, ChatCard>, props: &Props<'_>, width: f32) -> Option<u64> {
        let with = self.with.borrow();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        with.get(&row.key)?.state().hash(&mut hasher);
        (width.to_bits(), row.index == 0, row.index + 1 == row.count).hash(&mut hasher);
        if !reply_words(row, props, &mut hasher) {
            self.renders.get().hash(&mut hasher);
        }
        Some(hasher.finish())
    }
}

/// Add all that a finished block of a reply is drawn from, besides its text,
/// to `hasher`. `false` for any other row.
fn reply_words(row: &Row<'_, ChatCard>, props: &Props<'_>, hasher: &mut impl Hasher) -> bool {
    let (
        Some(part),
        Line::Reply {
            id,
            text,
            streaming,
            last_reply,
            at,
            after_work,
            ..
        },
    ) = (&row.part, row.line)
    else {
        return false;
    };
    let words = part.piece.text;
    // Pictures and diagrams arrive while the text stays the same, and
    // questions are answered.
    let changes = ["![", "<img", "mermaid", "choices"];
    if !part.settled || changes.iter().any(|sign| words.contains(sign)) {
        return false;
    }
    (id, text.len(), streaming, last_reply, at, after_work).hash(hasher);
    part.notes.len().hash(hasher);
    (props.copied, props.search, props.at).hash(hasher);
    if let Some(place) = props.reading.filter(|place| place.line == row.line.key()) {
        let word = place
            .word
            .as_ref()
            .map(|word| (&word.row, &word.text, word.nth));
        (&place.line, word).hash(hasher);
    }
    let shown = props.chat.shown();
    (props.chat.agent(), shown.is_beside()).hash(hasher);
    // The time under it says "yesterday" from midnight on.
    (props.now_ms / 60_000).hash(hasher);
    (props.ui, props.mono, props.theme.id).hash(hasher);
    let sizes = [
        crate::theme::chat_font_size(),
        crate::theme::code_font_size(),
        crate::theme::font_scale(),
        crate::theme::chat_lane(),
    ];
    sizes.map(f32::to_bits).hash(hasher);
    crate::i18n::generation().hash(hasher);
    mermaid_render::GENERATION
        .load(Ordering::Relaxed)
        .hash(hasher);
    true
}
