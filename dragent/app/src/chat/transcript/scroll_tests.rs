use std::collections::HashSet;

use super::*;

const VIEW: f32 = 500.0;

struct Fake {
    /// Key, height, and whether it can hold the place.
    rows: Vec<(String, f32, bool)>,
    newest: u64,
    measured: HashSet<usize>,
}

impl Fake {
    /// `count` rows of 100 pixels named r0, r1…
    fn new(count: usize) -> Self {
        let rows = (0..count).map(|i| (format!("r{i}"), 100.0, true)).collect();
        Self {
            rows,
            newest: 0,
            measured: HashSet::new(),
        }
    }

    fn push(&mut self, key: &str, height: f32) {
        self.rows.push((key.into(), height, true));
        self.newest += 1;
    }

    fn set(&mut self, key: &str, height: f32) {
        let at = self.index_of(key).unwrap();
        self.rows[at].1 = height;
        if at + 1 == self.rows.len() {
            self.newest += 1;
        }
    }

    fn remove(&mut self, key: &str) {
        let at = self.index_of(key).unwrap();
        self.rows.remove(at);
    }
}

impl Rows for Fake {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, index: usize) -> Rc<str> {
        self.rows[index].0.as_str().into()
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        self.rows.iter().position(|row| row.0 == key)
    }

    fn holds_place(&self, index: usize) -> bool {
        self.rows[index].2
    }

    fn height(&mut self, index: usize) -> f32 {
        self.measured.insert(index);
        self.rows[index].1
    }

    fn newest(&self) -> u64 {
        self.newest
    }
}

/// Where row `key`'s top is in the view.
fn top(scroll: &Scroll, key: &str) -> f32 {
    scroll
        .shown
        .iter()
        .find(|(shown, _)| &**shown == key)
        .unwrap_or_else(|| panic!("{key} is not on screen: {:?}", scroll.shown))
        .1
}

fn bottom_of(scroll: &Scroll, rows: &Fake, key: &str) -> f32 {
    top(scroll, key) + rows.rows[rows.index_of(key).unwrap()].1
}

/// A view scrolled up by `up` pixels from the end of twenty rows.
fn reading(up: f32) -> (Scroll, Fake) {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(20));
    scroll.place(VIEW, &mut rows);
    scroll.scrolled(-up);
    scroll.place(VIEW, &mut rows);
    (scroll, rows)
}

#[test]
fn it_opens_at_the_newest_and_follows_it() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(20));
    scroll.place(VIEW, &mut rows);
    assert_eq!(bottom_of(&scroll, &rows, "r19"), VIEW);
    rows.set("r19", 700.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(bottom_of(&scroll, &rows, "r19"), VIEW);
    rows.push("new", 40.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(bottom_of(&scroll, &rows, "new"), VIEW);
    assert!(scroll.following() && !scroll.new_below());
}

#[test]
fn a_short_chat_starts_at_the_top() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(2));
    assert_eq!(scroll.place(VIEW, &mut rows), (0, 0.0));
    scroll.sent("r0".into());
    assert_eq!(scroll.place(VIEW, &mut rows), (0, 0.0));
}

#[test]
fn a_sent_message_comes_near_the_top_and_the_reply_fills_in_below() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(20));
    scroll.place(VIEW, &mut rows);
    rows.push("you", 50.0);
    scroll.sent("you".into());
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "you"), PIN_GAP);
    rows.push("reply", 20.0);
    for height in [20.0, 200.0, VIEW - 50.0 - PIN_GAP] {
        rows.set("reply", height);
        scroll.place(VIEW, &mut rows);
        assert_eq!(top(&scroll, "you"), PIN_GAP, "reply {height} tall");
    }
    // Once the reply fills the view, follow it.
    rows.set("reply", 900.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(bottom_of(&scroll, &rows, "reply"), VIEW);
    // Folding its work again leaves the message where it was put.
    rows.set("reply", 100.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "you"), PIN_GAP);
    assert!(scroll.following());
}

#[test]
fn a_message_sent_while_reading_takes_you_to_it() {
    let (mut scroll, mut rows) = reading(900.0);
    rows.push("you", 50.0);
    scroll.sent("you".into());
    scroll.place(VIEW, &mut rows);
    assert!(scroll.following());
    assert_eq!(top(&scroll, "you"), PIN_GAP);
}

#[test]
fn no_change_of_layout_stops_it_following() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(30));
    scroll.place(VIEW, &mut rows);
    for round in 0..40 {
        match round % 4 {
            0 => rows.push(&format!("n{round}"), 30.0 + round as f32 * 20.0),
            1 => rows.set("r29", 5.0 + round as f32 * 31.0),
            2 => rows.set("r27", 900.0 - round as f32 * 20.0),
            _ => rows.remove(&format!("r{}", round / 4)),
        }
        scroll.place(VIEW, &mut rows);
        assert!(scroll.following(), "round {round}");
        let last = rows.rows.last().unwrap().0.clone();
        assert_eq!(bottom_of(&scroll, &rows, &last), VIEW, "round {round}");
    }
}

#[test]
fn while_you_read_further_up_nothing_moves() {
    let (mut scroll, mut rows) = reading(820.0);
    assert!(!scroll.following());
    let held = scroll
        .shown
        .iter()
        .find(|(_, y)| *y >= 0.0)
        .unwrap()
        .clone();
    let check = |scroll: &mut Scroll, rows: &mut Fake, what: &str| {
        scroll.place(VIEW, rows);
        assert_eq!(top(scroll, &held.0), held.1, "{what}");
        assert!(!scroll.following(), "{what}");
    };
    check(&mut scroll, &mut rows, "nothing");
    assert!(!scroll.new_below());
    rows.push("new", 300.0);
    check(&mut scroll, &mut rows, "added below");
    assert!(scroll.new_below());
    rows.set("new", 4_000.0);
    check(&mut scroll, &mut rows, "the reply grows");
    rows.set("r2", 800.0);
    check(&mut scroll, &mut rows, "a row far above grows");
    rows.set("r9", 10.0);
    check(&mut scroll, &mut rows, "a row just above folds");
    rows.rows
        .splice(0..0, (0..50).map(|i| (format!("old{i}"), 80.0, true)));
    check(&mut scroll, &mut rows, "older entries above");
    rows.rows.truncate(rows.rows.len() - 3);
    check(&mut scroll, &mut rows, "rows below go");
}

#[test]
fn a_reader_in_the_middle_of_a_tall_row_stays_on_their_line_as_it_grows() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(3));
    rows.push("reply", 2_000.0);
    scroll.place(VIEW, &mut rows);
    scroll.scrolled(-300.0);
    scroll.place(VIEW, &mut rows);
    let before = top(&scroll, "reply");
    rows.set("reply", 3_000.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "reply"), before);
    assert!(scroll.new_below());
}

#[test]
fn a_row_that_goes_away_hands_the_place_to_the_next() {
    let (mut scroll, mut rows) = reading(800.0);
    let held: Vec<_> = scroll
        .shown
        .iter()
        .filter(|(_, y)| *y >= 0.0)
        .cloned()
        .collect();
    rows.remove(&held[0].0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, &held[1].0), held[1].1);
}

#[test]
fn a_row_that_moves_by_itself_never_holds_the_place() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(10));
    rows.push("clock", 30.0);
    rows.rows.last_mut().unwrap().2 = false;
    scroll.place(VIEW, &mut rows);
    scroll.scrolled(-60.0);
    scroll.place(VIEW, &mut rows);
    let before = top(&scroll, "r9");
    // The turn ends: the timer moves up under its message.
    let clock = rows.rows.pop().unwrap();
    rows.rows.insert(2, clock);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r9"), before);
}

#[test]
fn scrolling_back_to_the_end_follows_again() {
    let (mut scroll, mut rows) = reading(700.0);
    rows.push("new", 100.0);
    scroll.place(VIEW, &mut rows);
    scroll.scrolled(300.0);
    scroll.place(VIEW, &mut rows);
    assert!(!scroll.following(), "not there yet");
    scroll.scrolled(10_000.0);
    scroll.place(VIEW, &mut rows);
    assert!(scroll.following() && !scroll.new_below());
    assert_eq!(bottom_of(&scroll, &rows, "new"), VIEW);
}

#[test]
fn jumping_to_the_end_follows_again() {
    let (mut scroll, mut rows) = reading(700.0);
    scroll.follow();
    scroll.place(VIEW, &mut rows);
    assert_eq!(bottom_of(&scroll, &rows, "r19"), VIEW);
}

#[test]
fn a_small_chat_cannot_be_scrolled_away_from_its_end() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(2));
    scroll.place(VIEW, &mut rows);
    scroll.scrolled(-50.0);
    assert_eq!(scroll.place(VIEW, &mut rows), (0, 0.0));
    assert!(scroll.following());
}

#[test]
fn opening_a_row_keeps_it_where_it_was() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(20));
    scroll.place(VIEW, &mut rows);
    let before = top(&scroll, "r17");
    scroll.keep_in_place("r17");
    rows.set("r17", 900.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r17"), before);
    assert!(!scroll.following(), "you are reading what you opened");
    rows.set("r19", 600.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r17"), before);
}

#[test]
fn folding_a_row_keeps_it_where_it_was_and_following_carries_on() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(20));
    rows.set("r16", 150.0);
    scroll.place(VIEW, &mut rows);
    let before = top(&scroll, "r16");
    scroll.keep_in_place("r16");
    rows.set("r16", 40.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r16"), before, "blank space below, not a jump");
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r16"), before);
    // Scrolling down in the blank space doesn't jump back either.
    scroll.scrolled(30.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r16"), before);
    // New text fills the space, then is followed as before.
    rows.push("new", 100.0);
    scroll.place(VIEW, &mut rows);
    assert_eq!(top(&scroll, "r16"), before);
    rows.set("new", 600.0);
    scroll.place(VIEW, &mut rows);
    assert!(scroll.following());
    assert_eq!(bottom_of(&scroll, &rows, "new"), VIEW);
}

#[test]
fn a_saved_place_is_restored() {
    let (scroll, mut rows) = reading(640.0);
    let shown = scroll.shown.clone();
    let place = scroll.save();
    let mut later = Scroll::default();
    later.restore(place);
    rows.push("new", 100.0);
    later.place(VIEW, &mut rows);
    assert_eq!(later.shown[0], shown[0]);
    let (following, mut rows) = (Scroll::default(), Fake::new(3));
    assert_eq!(following.save(), None);
    later.restore(None);
    later.place(VIEW, &mut rows);
    assert!(later.following());
}

#[test]
fn only_rows_near_the_view_are_measured() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(5_000));
    scroll.place(VIEW, &mut rows);
    assert!(rows.measured.len() <= 8, "{}", rows.measured.len());
    let mut most = 0;
    for _ in 0..400 {
        rows.measured.clear();
        scroll.scrolled(-1_250.0);
        scroll.place(VIEW, &mut rows);
        most = most.max(rows.measured.len());
    }
    assert!(
        scroll.shown.iter().any(|(key, _)| &**key == "r0"),
        "reached the start"
    );
    // What was passed over, a screenful here and one at the end.
    assert!(most <= 30, "{most} rows measured for one scroll");
}

#[test]
fn dragging_the_scrollbar_across_the_chat_measures_only_where_it_lands() {
    let (mut scroll, mut rows) = (Scroll::default(), Fake::new(5_000));
    scroll.place(VIEW, &mut rows);
    for (by, expect) in [
        (-250_000.0, "r2495"),
        (-10_000_000.0, "r0"),
        (10_000_000.0, "r4999"),
    ] {
        rows.measured.clear();
        scroll.scrolled(by);
        scroll.place(VIEW, &mut rows);
        assert!(
            rows.measured.len() <= 30,
            "{} rows for {by}",
            rows.measured.len()
        );
        assert!(
            scroll.shown.iter().any(|(key, _)| &**key == expect),
            "{:?}",
            scroll.shown
        );
    }
    assert!(scroll.following());
}
