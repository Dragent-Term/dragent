//! Which pages are live at once.
//!
//! A live page is a whole system web view, so only a few are kept: at most
//! [`LIMIT`]. When another wants to live, the least recently used page that
//! nobody clicked in gives way. A page the person clicked in is kept, so it
//! never loses its place; if every live page was clicked in, the new one
//! stays a picture until one is no longer wanted.

/// The most pages live at once.
pub const LIMIT: usize = 3;

/// What admitting a page did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// It was already live; it is now the most recently used.
    Already,
    /// It became live, with room to spare.
    Added,
    /// It became live, and this page gave way (the caller drops its view).
    Replaced(u64),
    /// Every live page was clicked in; this one waits as a picture.
    Full,
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    id: u64,
    used: u64,
    kept: bool,
}

/// The live pages, by how recently they were used.
#[derive(Debug)]
pub struct Pool {
    limit: usize,
    entries: Vec<Entry>,
}

impl Default for Pool {
    fn default() -> Self {
        Self::new(LIMIT)
    }
}

impl Pool {
    pub fn new(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            entries: Vec::new(),
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, id: u64) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }

    /// The live pages, most recently used first.
    pub fn live(&self) -> Vec<u64> {
        let mut entries = self.entries.clone();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.used));
        entries.into_iter().map(|entry| entry.id).collect()
    }

    /// Ask for `id` to be live now. `kept` is true when the person clicked in
    /// it: such a page is never the one that gives way.
    pub fn admit(&mut self, id: u64, now: u64, kept: bool) -> Admit {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.used = now;
            entry.kept |= kept;
            return Admit::Already;
        }
        if self.entries.len() < self.limit {
            self.entries.push(Entry {
                id,
                used: now,
                kept,
            });
            return Admit::Added;
        }
        let give_way = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.kept)
            .min_by_key(|(_, entry)| entry.used)
            .map(|(index, entry)| (index, entry.id));
        match give_way {
            Some((index, old)) => {
                self.entries[index] = Entry {
                    id,
                    used: now,
                    kept,
                };
                Admit::Replaced(old)
            }
            None => Admit::Full,
        }
    }

    /// Note that `id` was used (or clicked in) without admitting a new one.
    pub fn touch(&mut self, id: u64, now: u64, kept: bool) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.used = now;
            entry.kept |= kept;
        }
    }

    /// `id` is no longer needed (hidden, scrolled away, or closed).
    pub fn leave(&mut self, id: u64) {
        self.entries.retain(|entry| entry.id != id);
    }

    /// Forget every page, as when the tab closes.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_three_are_live() {
        let mut pool = Pool::default();
        assert_eq!(pool.admit(1, 10, false), Admit::Added);
        assert_eq!(pool.admit(2, 20, false), Admit::Added);
        assert_eq!(pool.admit(3, 30, false), Admit::Added);
        assert_eq!(pool.len(), 3);
        assert_eq!(pool.admit(4, 40, false), Admit::Replaced(1));
        assert_eq!(pool.len(), 3);
        assert!(!pool.contains(1));
        assert!(pool.contains(4));
    }

    #[test]
    fn the_least_recently_used_gives_way() {
        let mut pool = Pool::default();
        for (id, at) in [(1, 10), (2, 20), (3, 30)] {
            pool.admit(id, at, false);
        }
        // Touching 1 makes 2 the oldest.
        pool.touch(1, 40, false);
        assert_eq!(pool.admit(4, 50, false), Admit::Replaced(2));
    }

    #[test]
    fn a_page_someone_clicked_in_is_kept() {
        let mut pool = Pool::default();
        for (id, at) in [(1, 10), (2, 20), (3, 30)] {
            pool.admit(id, at, false);
        }
        pool.touch(1, 40, true);
        // 2 is the oldest not kept, even though 1 is now the newest.
        assert_eq!(pool.admit(4, 50, false), Admit::Replaced(2));
        // 1 is kept even when it is the oldest by use: 3 gives way.
        pool.touch(4, 60, false);
        assert_eq!(pool.admit(5, 70, false), Admit::Replaced(3));
        assert!(pool.contains(1));
    }

    #[test]
    fn when_every_page_is_kept_the_new_one_waits() {
        let mut pool = Pool::default();
        for (id, at) in [(1, 10), (2, 20), (3, 30)] {
            pool.admit(id, at, true);
        }
        assert_eq!(pool.admit(4, 40, false), Admit::Full);
        assert_eq!(pool.len(), 3);
        assert!(!pool.contains(4));
        // Once one is no longer wanted, room appears.
        pool.leave(1);
        assert_eq!(pool.admit(4, 50, false), Admit::Added);
    }

    #[test]
    fn asking_again_only_moves_it_up() {
        let mut pool = Pool::default();
        pool.admit(1, 10, false);
        assert_eq!(pool.admit(1, 20, false), Admit::Already);
        assert_eq!(pool.len(), 1);
        assert_eq!(pool.live(), vec![1]);
    }

    #[test]
    fn a_click_marks_it_kept_for_good() {
        let mut pool = Pool::default();
        pool.admit(1, 10, false);
        pool.admit(2, 20, false);
        pool.admit(3, 30, false);
        pool.touch(1, 40, true);
        pool.touch(1, 50, false);
        assert_eq!(pool.admit(4, 60, false), Admit::Replaced(2));
        assert!(pool.contains(1));
    }

    #[test]
    fn live_is_newest_first() {
        let mut pool = Pool::default();
        pool.admit(1, 10, false);
        pool.admit(2, 20, false);
        pool.admit(3, 30, false);
        assert_eq!(pool.live(), vec![3, 2, 1]);
    }
}
