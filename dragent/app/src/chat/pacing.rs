//! How much of a streaming reply to show: the first words at once, then whole
//! words at a steady pace a third of a second behind the agent. Time is always
//! passed in, as time since any fixed moment.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

/// How long after arriving text is all on screen.
pub const LAG: Duration = Duration::from_millis(330);
/// How long new words take to appear fully.
pub const FADE: Duration = Duration::from_millis(300);
/// Longer than this between frames with text waiting: nobody was looking.
const AWAY: Duration = Duration::from_secs(1);
/// Shown at once when a reply starts.
const FIRST_BYTES: usize = 48;
/// A longer run without a space is shown in parts.
const LONGEST_WORD: usize = 40;

/// Words still fading in.
#[derive(Clone, Debug, PartialEq)]
pub struct Fade {
    /// Bytes of the reply's source.
    pub range: Range<usize>,
    /// From 0 (just shown) towards 1.
    pub opacity: f32,
}

#[derive(Debug, Default)]
pub struct Pacer {
    shown: usize,
    /// Where the steady pace has got to; `shown` rounds it up to a word.
    progress: f64,
    received: usize,
    /// When each arrival is due on screen, and the length it brought.
    due: VecDeque<(Duration, usize)>,
    advanced_at: Duration,
    arrived_at: Duration,
    fading: VecDeque<(Range<usize>, Duration)>,
    started: bool,
    reduce_motion: bool,
}

impl Pacer {
    /// For a reply that is arriving now.
    pub fn new() -> Self {
        Self::default()
    }

    /// For a reply that was already there: all shown, nothing fades.
    pub fn settled(text: &str) -> Self {
        let mut pacer = Self::new();
        pacer.catch_up(text);
        pacer
    }

    /// With Reduce Motion on, words appear without fading.
    pub fn set_reduce_motion(&mut self, reduce: bool) {
        self.reduce_motion = reduce;
        if reduce {
            self.fading.clear();
        }
    }

    /// Bytes of the reply to show.
    pub fn shown(&self) -> usize {
        self.shown
    }

    /// The reply is `text` at `now`: how many bytes of it to show.
    pub fn advance(&mut self, now: Duration, text: &str) -> usize {
        if text.len() < self.shown || !text.is_char_boundary(self.shown) {
            return self.catch_up(text);
        }
        self.expire(now);
        let mut elapsed = now.saturating_sub(self.advanced_at);
        let waiting = self.shown < self.received;
        if waiting && elapsed > AWAY {
            return self.catch_up(text);
        }
        if !waiting {
            // Time spent with nothing to show earns no head start.
            elapsed = Duration::ZERO;
            self.advanced_at = now;
        }
        if text.len() > self.received {
            self.received = text.len();
            self.arrived_at = now;
            self.due.push_back((now + LAG, text.len()));
        }
        if !self.started {
            if self.received == 0 {
                return 0;
            }
            self.started = true;
            self.progress = self.received.min(FIRST_BYTES) as f64;
        } else {
            // Fast enough that every arrival is complete when it is due.
            let step = self
                .due
                .iter()
                .map(|&(due, length)| {
                    let left = due.saturating_sub(self.advanced_at).as_secs_f64();
                    let part = if due <= now {
                        1.0
                    } else {
                        (elapsed.as_secs_f64() / left).min(1.0)
                    };
                    (length as f64 - self.progress) * part
                })
                .fold(0.0, f64::max);
            self.progress += step;
        }
        self.advanced_at = now;
        while self
            .due
            .front()
            .is_some_and(|&(_, length)| length as f64 <= self.progress + 0.5)
        {
            self.due.pop_front();
        }
        // A word the agent is still writing waits to be whole, but not for ever.
        let quiet = now.saturating_sub(self.arrived_at) >= LAG;
        let first = self.shown == 0;
        let mut end = word_end(text, self.progress.ceil() as usize, quiet);
        if first && end == 0 {
            end = text.len();
        }
        self.reveal(now, end);
        self.shown
    }

    /// The turn ended: everything appears now.
    pub fn finish(&mut self, now: Duration, text: &str) -> usize {
        if text.len() < self.shown || !text.is_char_boundary(self.shown) {
            return self.catch_up(text);
        }
        self.expire(now);
        self.received = text.len();
        self.progress = text.len() as f64;
        self.due.clear();
        self.started = true;
        self.advanced_at = now;
        self.reveal(now, text.len());
        self.shown
    }

    /// Show everything without fading, as when a chat is opened or returned to.
    pub fn catch_up(&mut self, text: &str) -> usize {
        self.shown = text.len();
        self.received = text.len();
        self.progress = text.len() as f64;
        self.due.clear();
        self.fading.clear();
        self.started |= !text.is_empty();
        self.shown
    }

    /// The words fading in at `now`, oldest first.
    pub fn fades(&self, now: Duration) -> impl Iterator<Item = Fade> + '_ {
        self.fading.iter().filter_map(move |(range, since)| {
            let opacity = now.saturating_sub(*since).as_secs_f32() / FADE.as_secs_f32();
            (opacity < 1.0).then(|| Fade {
                range: range.clone(),
                opacity,
            })
        })
    }

    /// Whether another frame would look different.
    pub fn moving(&self, now: Duration) -> bool {
        self.shown < self.received
            || self
                .fading
                .back()
                .is_some_and(|(_, since)| now.saturating_sub(*since) < FADE)
    }

    fn expire(&mut self, now: Duration) {
        while self
            .fading
            .front()
            .is_some_and(|(_, since)| now.saturating_sub(*since) >= FADE)
        {
            self.fading.pop_front();
        }
    }

    fn reveal(&mut self, now: Duration, end: usize) {
        if end <= self.shown {
            return;
        }
        if !self.reduce_motion {
            self.fading.push_back((self.shown..end, now));
        }
        self.shown = end;
    }
}

/// The end of the word that byte `at` reaches into. An unfinished last word is
/// left out unless `quiet`.
fn word_end(text: &str, at: usize, quiet: bool) -> usize {
    if at == 0 {
        return 0;
    }
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    let mut end = at;
    let mut before = text[..end].chars().next_back();
    for (scanned, next) in text[at..].chars().enumerate() {
        if breaks_between(before, next) || scanned >= LONGEST_WORD {
            return end;
        }
        end += next.len_utf8();
        before = Some(next);
    }
    if quiet || before.is_some_and(|c| c.is_whitespace() || stands_alone(c)) {
        return text.len();
    }
    // Back to where the unfinished word began.
    let mut start = text.len();
    let mut after = None;
    for (scanned, previous) in text.chars().rev().enumerate() {
        if after.is_some_and(|after| breaks_between(Some(previous), after)) {
            return start;
        }
        if scanned >= LONGEST_WORD {
            return text.len();
        }
        start -= previous.len_utf8();
        after = Some(previous);
    }
    0
}

/// Whether a word ends between the two, a word taking the space after it.
fn breaks_between(before: Option<char>, after: char) -> bool {
    stands_alone(after)
        || before.is_some_and(|c| stands_alone(c) || (c.is_whitespace() && !after.is_whitespace()))
}

/// Writing that puts no spaces between words.
fn stands_alone(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    const FRAME: u64 = 16;

    /// Play `chunks` (when, text) at 60 frames a second, returning what was
    /// shown at every frame.
    fn play(chunks: &[(u64, &str)], until: u64) -> (Pacer, Vec<(u64, usize, String)>) {
        let mut pacer = Pacer::new();
        let mut frames = Vec::new();
        for frame in 0..=until / FRAME {
            let now = frame * FRAME;
            let text: String = chunks
                .iter()
                .filter(|(at, _)| *at <= now)
                .map(|c| c.1)
                .collect();
            let shown = pacer.advance(ms(now), &text);
            frames.push((now, text.len(), text[..shown].to_string()));
        }
        (pacer, frames)
    }

    #[test]
    fn the_first_words_appear_at_once() {
        let (_, frames) = play(&[(0, "Hello there, ")], 0);
        assert_eq!(frames[0].2, "Hello there, ");
        let (_, frames) = play(&[(0, "Hel")], 0);
        assert_eq!(frames[0].2, "Hel");
    }

    #[test]
    fn text_appears_in_whole_words_at_a_steady_pace_behind_the_agent() {
        // A word every 50 ms, as an agent writes.
        let words: Vec<(u64, &str)> = (0..100).map(|i| (i * 50, "steady ")).collect();
        let (_, frames) = play(&words, 5_000);
        for (_, _, shown) in &frames {
            assert!(shown.is_empty() || shown.ends_with(' '), "{shown:?}");
        }
        // Once going: about LAG behind, never more.
        let lag = LAG.as_millis() as u64 + 2 * FRAME;
        for (now, received, shown) in frames.iter().filter(|f| f.0 > 1_000 && f.0 < 4_900) {
            let due = words.iter().filter(|w| w.0 + lag <= *now).count() * 7;
            assert!(
                shown.len() >= due,
                "behind at {now}: {} < {due}",
                shown.len()
            );
            assert!(received - shown.len() >= 2 * 7, "not holding back at {now}");
        }
        // Steady: no frame brings more than two words.
        for pair in frames.windows(2) {
            assert!(pair[1].2.len() - pair[0].2.len() <= 2 * 7 || pair[1].0 < 100);
        }
    }

    #[test]
    fn a_burst_speeds_the_pace_up_and_is_all_shown_within_the_lag() {
        let burst = "word ".repeat(400);
        let (_, frames) = play(&[(0, "Start. "), (100, &burst)], 700);
        let at = |ms: u64| frames.iter().find(|f| f.0 >= ms).unwrap();
        assert!(at(200).2.len() < burst.len() / 2, "it is paced");
        assert!(at(200).2.len() > 200, "but fast");
        assert_eq!(at(450).2.len(), at(450).1, "and never falls further behind");
    }

    #[test]
    fn an_unfinished_word_waits_until_whole_or_the_agent_pauses() {
        let (_, frames) = play(&[(0, "one two "), (100, "thr"), (200, "ee four")], 1_000);
        for (_, _, shown) in &frames {
            assert!(!shown.ends_with("thr"), "{shown:?}");
        }
        assert_eq!(
            frames.last().unwrap().2,
            "one two three four",
            "shown after a pause"
        );
    }

    #[test]
    fn ending_the_turn_shows_the_rest_at_once() {
        let mut pacer = Pacer::new();
        let text = "a ".repeat(500);
        pacer.advance(ms(0), &text);
        assert!(pacer.shown() < text.len());
        assert_eq!(pacer.finish(ms(FRAME), &text), text.len());
        assert!(pacer.moving(ms(FRAME)), "the last words fade in");
        assert!(!pacer.moving(ms(FRAME) + FADE));
    }

    #[test]
    fn an_opened_chat_is_all_there_and_nothing_fades() {
        let mut pacer = Pacer::settled("Already here.");
        assert_eq!(pacer.shown(), 13);
        assert_eq!(pacer.advance(ms(5_000), "Already here."), 13);
        assert_eq!(pacer.fades(ms(5_000)).count(), 0);
        assert!(!pacer.moving(ms(5_000)));
    }

    #[test]
    fn words_fade_in_once() {
        let words: Vec<(u64, &str)> = (0..40).map(|i| (i * 40, "fade ")).collect();
        let mut pacer = Pacer::new();
        let mut first_seen = vec![None; 200];
        for frame in 0..200u64 {
            let now = frame * FRAME;
            let text: String = words.iter().filter(|w| w.0 <= now).map(|w| w.1).collect();
            let shown = pacer.advance(ms(now), &text);
            let mut last = 0;
            for fade in pacer.fades(ms(now)) {
                assert!(
                    fade.range.start >= last && fade.range.end <= shown,
                    "ranges don't overlap"
                );
                last = fade.range.end;
                assert!((0.0..1.0).contains(&fade.opacity));
                for seen in &mut first_seen[fade.range] {
                    let since = *seen.get_or_insert(now);
                    assert!(
                        now - since < FADE.as_millis() as u64,
                        "faded for too long or again"
                    );
                }
            }
        }
        assert!(
            first_seen.iter().all(Option::is_some),
            "every word faded in"
        );
        assert!(!pacer.moving(ms(200 * FRAME)), "and then it stops");
    }

    #[test]
    fn with_reduce_motion_nothing_fades_but_the_pace_is_the_same() {
        let mut pacer = Pacer::new();
        pacer.set_reduce_motion(true);
        let text = "a ".repeat(200);
        pacer.advance(ms(0), &text);
        pacer.advance(ms(100), &text);
        assert!(pacer.shown() > 0 && pacer.shown() < text.len());
        assert_eq!(pacer.fades(ms(100)).count(), 0);
    }

    #[test]
    fn text_that_arrived_while_nobody_looked_is_just_there() {
        let mut pacer = Pacer::new();
        pacer.advance(ms(0), "Before ");
        pacer.advance(ms(16), &"Before and ".repeat(20));
        let later = "Before and ".repeat(40);
        assert_eq!(pacer.advance(ms(60_000), &later), later.len());
        assert_eq!(pacer.fades(ms(60_000)).count(), 0);
    }

    #[test]
    fn a_pause_with_nothing_waiting_is_not_time_away() {
        let mut pacer = Pacer::new();
        pacer.advance(ms(0), "Thinking. ");
        let more = format!("Thinking. {}", "more ".repeat(100));
        let shown = pacer.advance(ms(9_000), &more);
        assert!(shown < more.len() / 2, "paced, not dumped: {shown}");
    }

    #[test]
    fn long_runs_and_unspaced_writing_still_move() {
        let text = "漢".repeat(200);
        let (_, frames) = play(&[(0, &text)], 100);
        let shown = frames.last().unwrap().2.len();
        assert!(shown > 0 && shown < text.len());
        let text = "x".repeat(2_000);
        let (_, frames) = play(&[(0, "go "), (16, &text)], 150);
        assert!(frames.last().unwrap().2.len() > 3);
        assert!(frames.last().unwrap().2.len() < text.len());
    }
}
