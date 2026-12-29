//! What each line of a source file begins with, worked out from the line
//! above it and kept through edits.

use dragent_document::LineChange;

pub(crate) struct LineStates<S> {
    /// Right up to `known`; past it, from an earlier version or never worked
    /// out.
    states: Vec<S>,
    known: usize,
    /// How far states were ever worked out.
    reached: usize,
    /// From this line to `reached`, each state still follows from the one
    /// before it, so meeting one of them again settles all the rest.
    settled: usize,
}

impl<S: Clone + Default + PartialEq> LineStates<S> {
    pub(crate) fn new(lines: usize) -> Self {
        Self {
            states: vec![S::default(); lines],
            known: 0,
            reached: 0,
            settled: lines,
        }
    }

    pub(crate) fn follow(&mut self, change: LineChange) {
        let old_end = change.first + change.old_lines;
        let new_end = change.first + change.new_lines;
        // A line's state comes from the lines above it, so the first changed
        // line keeps its own.
        self.states.splice(
            change.first + 1..old_end,
            std::iter::repeat_n(S::default(), change.new_lines - 1),
        );
        let moved = |line: usize| line + new_end - old_end;
        self.reached = if self.reached >= old_end {
            moved(self.reached)
        } else {
            self.reached.min(change.first)
        };
        self.settled = moved(self.settled.max(old_end));
        self.known = self.known.min(change.first);
    }

    /// How a line, from 0, begins. `read` turns a line's state into the next
    /// one's; it is called from the last line known, and no further down than
    /// `line`.
    pub(crate) fn at(&mut self, line: usize, mut read: impl FnMut(usize, &mut S)) -> &S {
        let line = line.min(self.states.len() - 1);
        while self.known < line {
            let mut state = self.states[self.known].clone();
            read(self.known, &mut state);
            self.known += 1;
            let met = self.known >= self.settled
                && self.known <= self.reached
                && self.states[self.known] == state;
            if met {
                self.known = self.reached;
            } else {
                self.states[self.known] = state;
                self.reached = self.reached.max(self.known);
                // The next line's state was worked out from the old one.
                self.settled = self.settled.max(self.known + 1);
            }
            if self.known == self.reached {
                self.settled = 0;
            }
        }
        &self.states[line]
    }

    #[cfg(test)]
    pub(crate) fn known(&self) -> usize {
        self.known
    }
}
