//! Which translation a text came from.
//!
//! Most words are looked up each time they are drawn, so they follow a
//! language change. Some are handed over once and kept, like an input's hint.
//! Whoever keeps one asks [`origin_of`] on receiving it, and draws
//! [`Origin::text`] from then on.
//!
//! The last few lookups on each thread are remembered for this, in buffers
//! that are reused: a lookup copies a few short strings and allocates nothing
//! once the buffers have grown.

use std::cell::RefCell;

/// A hint is handed over right after its lookup, at most a few lookups later.
const KEPT: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    key: String,
    fallback: String,
    vars: Vec<(String, String)>,
}

impl Origin {
    /// The text in the language on screen now.
    pub fn text(&self) -> String {
        let vars: Vec<(&str, &str)> = self
            .vars
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        super::filled(super::lookup(&self.key, &self.fallback), &vars)
    }
}

#[derive(Default)]
struct Lookup {
    origin: Origin,
    text: String,
}

#[derive(Default)]
struct Recent {
    lookups: Vec<Lookup>,
    /// Where the next one goes.
    next: usize,
}

impl Recent {
    /// Newest first.
    fn newest(&self) -> impl Iterator<Item = &Lookup> {
        let (after, before) = self.lookups.split_at(self.next.min(self.lookups.len()));
        after.iter().rev().chain(before.iter().rev())
    }
}

thread_local! {
    static RECENT: RefCell<Recent> = RefCell::default();
}

fn set(buffer: &mut String, text: &str) {
    buffer.clear();
    buffer.push_str(text);
}

pub(super) fn remember(key: &str, fallback: &str, vars: &[(&str, &str)], text: &str) {
    RECENT.with(|recent| {
        let mut recent = recent.borrow_mut();
        let at = recent.next;
        if at == recent.lookups.len() {
            recent.lookups.push(Lookup::default());
        }
        let lookup = &mut recent.lookups[at];
        set(&mut lookup.origin.key, key);
        set(&mut lookup.origin.fallback, fallback);
        set(&mut lookup.text, text);
        lookup.origin.vars.clear();
        lookup.origin.vars.extend(
            vars.iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        recent.next = (at + 1) % KEPT;
    });
}

/// The translation that just produced `text` on this thread, or `None` for
/// words that aren't the app's own (a path, a name the person gave).
pub fn origin_of(text: &str) -> Option<Origin> {
    if text.is_empty() {
        return None;
    }
    RECENT.with(|recent| {
        let recent = recent.borrow();
        let mut origin = recent.newest().find(|l| l.text == text)?.origin.clone();
        // A lookup can take another lookup as its English text. Keep the
        // English one, not that day's translation of it.
        if let Some(inner) = recent.newest().find(|lookup| {
            lookup.text == origin.fallback
                && lookup.origin.fallback != origin.fallback
                && lookup.origin.vars.is_empty()
        }) {
            origin.fallback = inner.origin.fallback.clone();
        }
        Some(origin)
    })
}
