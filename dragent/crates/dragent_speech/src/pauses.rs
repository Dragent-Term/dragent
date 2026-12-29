//! Speech apart from silence: what a dictation's audio is cut into, from the
//! chance of speech in each short frame.

use crate::RATE;

/// Samples in one frame the silence model scores.
pub const FRAME: usize = 512;
/// Speech begins at or above the first and goes on until below the second.
const SPEECH: f32 = 0.5;
const SILENCE: f32 = 0.35;
/// This much silence ends a phrase.
const PAUSE: usize = frames(600);
/// A phrase holds at least this much speech, or a click would be one.
const LEAST_SPEECH: usize = frames(250);
/// Kept from before the speech, for a soft first syllable.
const LEAD_IN: usize = frames(400);

/// The longest audio read in one go.
pub const LONGEST: usize = 30 * RATE;
/// A long phrase is cut where it is quietest near its end.
const CUT_WITHIN: usize = 5 * RATE;
const CUT_WINDOW: usize = RATE / 10;

const fn frames(ms: usize) -> usize {
    (ms * RATE / 1000).div_ceil(FRAME)
}

#[derive(Debug, PartialEq)]
pub enum Piece {
    Speech(Vec<f32>),
    /// The phrase before this is over.
    Pause,
}

/// Lets speech through and holds silence back.
#[derive(Default)]
pub struct Gate {
    /// Not scored yet.
    waiting: Vec<f32>,
    lead_in: Vec<f32>,
    speaking: bool,
    spoken: usize,
    silent: usize,
}

impl Gate {
    pub fn hear(&mut self, samples: &[f32]) {
        self.waiting.extend_from_slice(samples);
    }

    /// `chances`: speech in the next frames of what was heard. The last frame
    /// of a dictation may be shorter than the rest.
    pub fn score(&mut self, chances: &[f32]) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut speech = Vec::new();
        let mut at = 0;
        for &chance in chances {
            let end = (at + FRAME).min(self.waiting.len());
            let frame = &self.waiting[at..end];
            at = end;
            if !self.speaking {
                if chance < SPEECH {
                    self.lead_in.extend_from_slice(frame);
                    let extra = self.lead_in.len().saturating_sub(LEAD_IN * FRAME);
                    self.lead_in.drain(..extra);
                    continue;
                }
                self.speaking = true;
                self.spoken = 0;
                self.silent = 0;
                speech.append(&mut self.lead_in);
            }
            speech.extend_from_slice(frame);
            self.spoken += usize::from(chance >= SPEECH);
            self.silent = if chance < SILENCE { self.silent + 1 } else { 0 };
            if self.silent >= PAUSE && self.spoken >= LEAST_SPEECH {
                self.speaking = false;
                pieces.push(Piece::Speech(std::mem::take(&mut speech)));
                pieces.push(Piece::Pause);
            }
        }
        self.waiting.drain(..at);
        if !speech.is_empty() {
            pieces.push(Piece::Speech(speech));
        }
        pieces
    }

    /// Everything held back, for when silence can't be told any more.
    pub fn give_up(&mut self) -> Vec<f32> {
        let mut held = std::mem::take(&mut self.lead_in);
        held.append(&mut self.waiting);
        self.speaking = true;
        held
    }
}

/// Where to cut audio longer than one reading: its quietest moment near the
/// end, so no word is cut in two.
pub fn quiet_cut(audio: &[f32]) -> usize {
    let limit = audio.len().min(LONGEST);
    if limit <= CUT_WINDOW {
        return limit;
    }
    let first = limit.saturating_sub(CUT_WITHIN);
    (first..=limit - CUT_WINDOW)
        .step_by(CUT_WINDOW / 2)
        .map(|at| {
            let loud: f32 = audio[at..at + CUT_WINDOW].iter().map(|s| s * s).sum();
            (loud, at + CUT_WINDOW / 2)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(limit, |(_, at)| at)
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(gate: &mut Gate, chance: f32, count: usize) -> Vec<Piece> {
        gate.hear(&vec![chance; count * FRAME]);
        gate.score(&vec![chance; count])
    }

    fn length(pieces: &[Piece]) -> usize {
        pieces
            .iter()
            .map(|piece| match piece {
                Piece::Speech(audio) => audio.len(),
                Piece::Pause => 0,
            })
            .sum()
    }

    #[test]
    fn silence_is_dropped_but_for_a_moment_before_the_speech() {
        let mut gate = Gate::default();
        assert!(feed(&mut gate, 0.0, 200).is_empty());
        let pieces = feed(&mut gate, 0.9, 20);
        assert_eq!(length(&pieces), (LEAD_IN + 20) * FRAME);
    }

    #[test]
    fn a_pause_ends_the_phrase_and_a_breath_does_not() {
        let mut gate = Gate::default();
        feed(&mut gate, 0.9, 20);
        assert!(!feed(&mut gate, 0.1, PAUSE - 1).contains(&Piece::Pause));
        feed(&mut gate, 0.9, 1);
        assert_eq!(feed(&mut gate, 0.1, PAUSE).last(), Some(&Piece::Pause));
        assert!(feed(&mut gate, 0.1, 50).is_empty());
    }

    #[test]
    fn a_click_is_not_a_phrase() {
        let mut gate = Gate::default();
        feed(&mut gate, 0.9, 2);
        assert!(!feed(&mut gate, 0.0, 3 * PAUSE).contains(&Piece::Pause));
    }

    #[test]
    fn nothing_held_back_is_lost_when_scoring_stops() {
        let mut gate = Gate::default();
        feed(&mut gate, 0.0, 3);
        gate.hear(&[0.5; 100]);
        assert_eq!(gate.give_up().len(), 3 * FRAME + 100);
    }

    #[test]
    fn a_short_last_frame_is_taken_whole() {
        let mut gate = Gate::default();
        feed(&mut gate, 0.9, 10);
        gate.hear(&[0.5; 100]);
        assert_eq!(length(&gate.score(&[0.9])), 100);
    }

    #[test]
    fn long_audio_is_cut_where_it_is_quiet() {
        let mut audio = vec![0.5; LONGEST + RATE];
        let quiet = LONGEST - 2 * RATE;
        audio[quiet..quiet + CUT_WINDOW * 2].fill(0.0);
        let cut = quiet_cut(&audio);
        assert!((quiet..quiet + CUT_WINDOW * 2).contains(&cut), "{cut}");
        assert_eq!(quiet_cut(&[0.1; 10]), 10);
    }
}
