//! Back / forward history for the window: which screen, workspace and tab
//! the person was on, in the order they got there.
//!
//! [`NavHistory`] is the plain list-with-a-cursor; it knows nothing about
//! the app. [`NavEntry`] is what one entry means in Dragent terms. The glue
//! that records entries after each action and restores them lives in
//! `nav.rs`.

use crate::settings::SettingsSection;

/// How many entries are kept. Older ones fall off the back.
pub(crate) const NAV_HISTORY_CAP: usize = 1000;

/// The screen of an entry: Home is the workspace itself; the rest take the
/// whole window right of the rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavScreen {
    Home,
    Settings,
    Automations,
    Teams,
    Tasks,
    Kanban,
    PullRequests,
}

/// One place the person has been.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NavEntry {
    pub screen: NavScreen,
    /// The top-level workspace tab behind (or showing) the screen.
    pub workspace_tab: usize,
    /// The selected tab inside that workspace, when it has any.
    pub pane_tab: Option<usize>,
    /// The Settings page, on the Settings screen only.
    pub settings_section: Option<SettingsSection>,
}

/// A list of entries and the one the person is on. Going somewhere new drops
/// everything ahead of the cursor (a branch after going back).
#[derive(Clone, Debug)]
pub(crate) struct NavHistory<E> {
    entries: Vec<E>,
    index: usize,
}

impl<E: Clone + PartialEq> NavHistory<E> {
    pub fn new(first: E) -> Self {
        Self {
            entries: vec![first],
            index: 0,
        }
    }

    pub fn current(&self) -> &E {
        &self.entries[self.index]
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Record a new place. Skipped (returns false) when it is the place the
    /// person is already on.
    pub fn push(&mut self, entry: E) -> bool {
        if *self.current() == entry {
            return false;
        }
        self.entries.truncate(self.index + 1);
        self.entries.push(entry);
        if self.entries.len() > NAV_HISTORY_CAP {
            let extra = self.entries.len() - NAV_HISTORY_CAP;
            self.entries.drain(..extra);
        }
        self.index = self.entries.len() - 1;
        true
    }

    pub fn can_back(&self, valid: impl Fn(&E) -> bool) -> bool {
        self.entries[..self.index].iter().any(valid)
    }

    pub fn can_forward(&self, valid: impl Fn(&E) -> bool) -> bool {
        self.entries[self.index + 1..].iter().any(valid)
    }

    /// Move to the nearest earlier entry that is still valid (a closed tab's
    /// entries are passed over). `None` and no move when there is none.
    pub fn back(&mut self, valid: impl Fn(&E) -> bool) -> Option<E> {
        let target = (0..self.index).rev().find(|&i| valid(&self.entries[i]))?;
        self.index = target;
        Some(self.entries[target].clone())
    }

    pub fn forward(&mut self, valid: impl Fn(&E) -> bool) -> Option<E> {
        let target = (self.index + 1..self.entries.len()).find(|&i| valid(&self.entries[i]))?;
        self.index = target;
        Some(self.entries[target].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(_: &u32) -> bool {
        true
    }

    #[test]
    fn push_adds_and_moves_the_cursor() {
        let mut h = NavHistory::new(1u32);
        assert!(h.push(2));
        assert!(h.push(3));
        assert_eq!(*h.current(), 3);
        assert_eq!(h.len(), 3);
        assert!(h.can_back(all));
        assert!(!h.can_forward(all));
    }

    #[test]
    fn pushing_the_current_place_is_skipped() {
        let mut h = NavHistory::new(1u32);
        assert!(!h.push(1));
        assert!(h.push(2));
        assert!(!h.push(2));
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn back_and_forward_walk_without_pushing() {
        let mut h = NavHistory::new(1u32);
        h.push(2);
        h.push(3);
        assert_eq!(h.back(all), Some(2));
        assert_eq!(h.back(all), Some(1));
        assert_eq!(h.back(all), None);
        assert_eq!(h.len(), 3);
        assert_eq!(h.forward(all), Some(2));
        assert_eq!(h.forward(all), Some(3));
        assert_eq!(h.forward(all), None);
        assert!(!h.can_forward(all));
    }

    #[test]
    fn a_new_place_after_back_drops_the_forward_branch() {
        let mut h = NavHistory::new(1u32);
        h.push(2);
        h.push(3);
        h.back(all);
        h.back(all);
        assert!(h.can_forward(all));
        h.push(9);
        assert!(!h.can_forward(all));
        assert_eq!(h.len(), 2);
        assert_eq!(h.back(all), Some(1));
        assert_eq!(h.forward(all), Some(9));
    }

    #[test]
    fn the_oldest_entries_fall_off_at_the_cap() {
        let mut h = NavHistory::new(0u32);
        for n in 1..=(NAV_HISTORY_CAP as u32 + 10) {
            h.push(n);
        }
        assert_eq!(h.len(), NAV_HISTORY_CAP);
        assert_eq!(*h.current(), NAV_HISTORY_CAP as u32 + 10);
        let mut steps = 0;
        while h.back(all).is_some() {
            steps += 1;
        }
        assert_eq!(steps, NAV_HISTORY_CAP - 1);
        assert_eq!(*h.current(), 11);
    }

    #[test]
    fn invalid_entries_are_passed_over() {
        let mut h = NavHistory::new(1u32);
        h.push(2);
        h.push(3);
        h.push(4);
        let not_two = |e: &u32| *e != 2;
        assert_eq!(h.back(not_two), Some(3));
        assert_eq!(h.back(not_two), Some(1));
        assert_eq!(h.forward(not_two), Some(3));
        // Nothing valid behind: disabled, no move.
        let only_current = |e: &u32| *e == 4;
        assert!(!h.can_back(only_current));
        assert_eq!(h.back(only_current), None);
        assert_eq!(*h.current(), 3);
    }
}
