//! Where the conversation is scrolled. It either follows the newest text or
//! holds the rows you are reading where they are, and only you move it from
//! the first to the second. Places are kept as rows and pixels within them, so
//! only rows near the view are ever measured.

use std::rc::Rc;

/// Space left above a message you just sent.
pub const PIN_GAP: f32 = 16.0;
/// A scroll this many views long, as from dragging the scrollbar, goes by an
/// estimate so the rows passed over are never measured.
const LEAP: f32 = 4.0;
/// How many rows on screen are remembered, in case the first one goes away.
const ANCHORS: usize = 4;

/// The conversation's rows, as the scrolling rules see them.
pub trait Rows {
    fn len(&self) -> usize;
    fn key(&self, index: usize) -> Rc<str>;
    fn index_of(&self, key: &str) -> Option<usize>;
    /// False for a row that moves about by itself, like the turn timer.
    fn holds_place(&self, index: usize) -> bool;
    fn height(&mut self, index: usize) -> f32;
    /// Changes when something is added at the end.
    fn newest(&self) -> u64;
}

/// The top of the view: a row, and how far down it.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
struct Position {
    row: usize,
    offset: f32,
}

impl Position {
    fn is_near(self, other: Position) -> bool {
        self.row == other.row && (self.offset - other.offset).abs() < 0.5
    }
}

/// A place being read, which survives rows changing around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    /// Rows on screen and where their tops were in the view.
    anchors: Vec<(Rc<str>, f32)>,
    row: usize,
}

impl Place {
    /// The row at the top of the view and where its top was, for saving.
    pub fn anchor(&self) -> Option<(&str, f32)> {
        self.anchors.first().map(|(key, top)| (&**key, *top))
    }

    /// Row `key` with its top `top` pixels down the view.
    pub fn at(key: &str, top: f32) -> Self {
        Self {
            anchors: vec![(key.into(), top)],
            row: 0,
        }
    }
}

#[derive(Debug, Default)]
pub struct Scroll {
    /// None: following the newest text.
    reading: Option<Place>,
    /// The message you sent last, kept near the top while its reply is short.
    pin: Option<String>,
    /// Scrolling not applied yet, positive towards the newest.
    pending: f32,
    /// Set after opening or folding a row while following: follow again once
    /// the newest text reaches where the view stayed. True once the view has
    /// rested with blank space below.
    resume: Option<bool>,
    /// Rows drawn at the last layout and where their tops were.
    shown: Vec<(Rc<str>, f32)>,
    seen: u64,
    new_below: bool,
    more_below: bool,
    /// The average height of the rows last drawn.
    typical: f32,
}

impl Scroll {
    /// Whether the view is keeping up with the newest text.
    pub fn following(&self) -> bool {
        self.reading.is_none()
    }

    /// Something arrived below what you are reading.
    pub fn new_below(&self) -> bool {
        self.new_below
    }

    /// There is more under the view.
    pub fn more_below(&self) -> bool {
        self.more_below
    }

    /// You sent the message in row `key`: show it near the top and follow.
    pub fn sent(&mut self, key: String) {
        self.pin = Some(key);
        self.follow();
    }

    /// Go to the newest text and follow it.
    pub fn follow(&mut self) {
        self.reading = None;
        self.resume = None;
        self.pending = 0.0;
        self.new_below = false;
    }

    /// The person scrolled `delta` pixels, positive towards the newest.
    pub fn scrolled(&mut self, delta: f32) {
        self.pending += delta;
    }

    /// Row `key` is about to open or fold: keep it where it is.
    pub fn keep_in_place(&mut self, key: &str) {
        let Some(at) = self.shown.iter().position(|(shown, _)| &**shown == key) else {
            return;
        };
        if self.reading.is_none() {
            self.resume = Some(false);
        }
        let row = self.reading.as_ref().map_or(0, |place| place.row);
        let mut anchors = vec![self.shown[at].clone()];
        anchors.extend(self.shown[..at].iter().rev().take(ANCHORS).cloned());
        self.reading = Some(Place { anchors, row });
    }

    /// The place being read, to come back to. None while following.
    pub fn save(&self) -> Option<Place> {
        self.reading.clone()
    }

    pub fn restore(&mut self, place: Option<Place>) {
        self.follow();
        self.reading = place;
    }

    /// The rows drawn at the last layout, top first.
    pub fn shown_keys(&self) -> impl Iterator<Item = &Rc<str>> {
        self.shown.iter().map(|(key, _)| key)
    }

    /// The last row drawn whose top is no further down the view than `within`.
    pub fn row_at(&self, within: f32) -> Option<&Rc<str>> {
        let reached = self.shown.iter().rev().find(|(_, top)| *top <= within);
        reached.or(self.shown.first()).map(|(key, _)| key)
    }

    /// Where the top of row `key` was at the last layout.
    pub fn top_of(&self, key: &str) -> Option<f32> {
        self.shown.iter().find(|(shown, _)| &**shown == key).map(|(_, top)| *top)
    }

    /// The first row to draw in a view `viewport` tall, and how far its top is
    /// above the view.
    pub fn place(&mut self, viewport: f32, rows: &mut dyn Rows) -> (usize, f32) {
        self.shown.clear();
        let typical = std::mem::take(&mut self.typical);
        if rows.len() == 0 {
            return (0, 0.0);
        }
        let pin = self.pin.as_deref().and_then(|key| rows.index_of(key));
        let mut at = match &self.reading {
            None => newest_position(viewport, pin, rows),
            Some(place) => resolve(place, rows),
        };

        let pending = std::mem::take(&mut self.pending);
        if pending != 0.0 {
            let moved = if pending.abs() > LEAP * viewport && typical > 0.0 {
                let passed = (pending.abs() / typical) as usize;
                let row = if pending < 0.0 {
                    at.row.saturating_sub(passed)
                } else {
                    (at.row + passed).min(rows.len() - 1)
                };
                step(Position { row, offset: 0.0 }, 0.0, rows)
            } else {
                step(at, pending, rows)
            };
            if pending > 0.0 {
                let end = newest_position(viewport, pin, rows);
                if moved >= end || moved.is_near(end) {
                    // Resting in blank space below the end, stay put rather
                    // than jump back up.
                    if at > end && !at.is_near(end) {
                        self.reading.get_or_insert_with(Place::default);
                        // You are at the foot: follow once the text gets here.
                        self.resume = Some(true);
                    } else {
                        at = end;
                        self.reading = None;
                        self.resume = None;
                    }
                } else {
                    at = moved;
                    self.reading.get_or_insert_with(Place::default);
                    self.resume = None;
                }
            } else if moved < at {
                at = moved;
                self.reading.get_or_insert_with(Place::default);
                self.resume = None;
            }
        } else if let Some(was_blank) = self.resume {
            let end = newest_position(viewport, pin, rows);
            if end.is_near(at) || (was_blank && end > at) {
                at = end;
                self.reading = None;
                self.resume = None;
            } else if end > at {
                self.resume = None;
            } else {
                self.resume = Some(true);
            }
        }

        // What is drawn from here.
        let mut top = -at.offset;
        let mut index = at.row;
        while index < rows.len() && top < viewport {
            self.shown.push((rows.key(index), top));
            top += rows.height(index);
            index += 1;
        }
        let more_below = index < rows.len() || top > viewport + 0.5;
        self.more_below = more_below;
        if !self.shown.is_empty() {
            self.typical = (top + at.offset) / self.shown.len() as f32;
        }

        if let Some(place) = &mut self.reading {
            place.row = at.row;
            let holds: Vec<bool> = (0..self.shown.len())
                .map(|i| rows.holds_place(at.row + i))
                .collect();
            let holding = || self.shown.iter().zip(&holds).filter(|(_, h)| **h);
            let mut anchors: Vec<_> = holding()
                .filter(|((_, top), _)| *top >= 0.0)
                .take(ANCHORS)
                .map(|(row, _)| row.clone())
                .collect();
            if anchors.is_empty() {
                let covering = holding().next().map(|(row, _)| row);
                anchors.extend(covering.or(self.shown.first()).cloned());
            } else if self.resume.is_some() {
                // The clicked row stays first until the change has been drawn.
                anchors = std::mem::take(&mut place.anchors);
            }
            place.anchors = anchors;
        }
        if self.reading.is_none() || !more_below {
            self.seen = rows.newest();
            self.new_below = false;
        } else {
            self.new_below = rows.newest() != self.seen;
        }
        (at.row, at.offset)
    }
}

/// `by` pixels from `from`, down when positive.
fn step(from: Position, by: f32, rows: &mut dyn Rows) -> Position {
    let Position {
        mut row,
        mut offset,
    } = from;
    offset += by;
    while offset < 0.0 && row > 0 {
        row -= 1;
        offset += rows.height(row);
    }
    offset = offset.max(0.0);
    while row + 1 < rows.len() && offset >= rows.height(row) {
        offset -= rows.height(row);
        row += 1;
    }
    Position { row, offset }
}

/// Where following puts the view: the end at the bottom, unless the message
/// just sent would still be below the top.
fn newest_position(viewport: f32, pin: Option<usize>, rows: &mut dyn Rows) -> Position {
    let mut row = rows.len();
    let mut filled = 0.0;
    while row > 0 && filled < viewport {
        row -= 1;
        filled += rows.height(row);
    }
    let end = Position {
        row,
        offset: (filled - viewport).max(0.0),
    };
    let end = step(end, 0.0, rows);
    match pin {
        // Only a row near the end can be below the view's top.
        Some(pin) if pin >= row => {
            let pinned = step(
                Position {
                    row: pin,
                    offset: 0.0,
                },
                -PIN_GAP,
                rows,
            );
            if pinned > end {
                pinned
            } else {
                end
            }
        }
        _ => end,
    }
}

fn resolve(place: &Place, rows: &mut dyn Rows) -> Position {
    let found = place
        .anchors
        .iter()
        .find_map(|(key, top)| rows.index_of(key).map(|row| (row, *top)));
    match found {
        Some((row, top)) => step(Position { row, offset: 0.0 }, -top, rows),
        None => Position {
            row: place.row.min(rows.len() - 1),
            offset: 0.0,
        },
    }
}

#[cfg(test)]
#[path = "scroll_tests.rs"]
mod tests;
