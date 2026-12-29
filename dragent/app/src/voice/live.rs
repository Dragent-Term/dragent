//! The one dictation that runs, for whatever shows it: the microphone can
//! only be used by one text box at a time.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use warpui::EntityId;

/// Bars of the level meter.
pub const BARS: usize = 20;
/// A note goes away by itself.
const NOTE: Duration = Duration::from_millis(2500);
const LONG_NOTE: Duration = Duration::from_secs(8);

/// How a dictation is ended from outside.
#[derive(Clone, Default)]
pub struct Controls {
    pub finish: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// The model comes from the internet, once.
    Downloading { model: String, percent: u8 },
    Starting,
    Listening,
    Finishing,
    /// Nothing runs; something is said for a moment.
    Note { text: String, failed: bool },
}

#[derive(Clone)]
pub struct Live {
    id: u64,
    /// The view of the text box the words go to.
    pub place: EntityId,
    pub phase: Phase,
    pub levels: [f32; BARS],
    /// Heard so far, when the text box does not show it itself.
    pub words: String,
    pub listening_since: Option<Instant>,
    controls: Controls,
    until: Option<Instant>,
}

impl Live {
    /// A dictation that is only drawn.
    #[cfg(any(test, debug_assertions))]
    pub(crate) fn drawn(place: EntityId, phase: Phase, words: &str) -> Self {
        let levels = std::array::from_fn(|at| 0.15 + 0.8 * ((at as f32 * 0.9).sin().abs()));
        Self {
            id: 0,
            place,
            phase,
            levels,
            words: words.to_string(),
            listening_since: Instant::now().checked_sub(Duration::from_secs(14)),
            controls: Controls::default(),
            until: None,
        }
    }

    pub fn runs(&self) -> bool {
        matches!(self.phase, Phase::Starting | Phase::Listening | Phase::Finishing)
    }

    /// Changes by itself, without news from the dictation.
    pub fn moves(&self) -> bool {
        self.phase != Phase::Listening
    }
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static WATCHERS: Mutex<Vec<async_channel::Sender<()>>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wake() {
    // A full channel already holds the news.
    lock(&WATCHERS).retain(|watcher| {
        !matches!(watcher.try_send(()), Err(async_channel::TrySendError::Closed(())))
    });
}

/// Says when there is something new to draw.
pub fn watch() -> async_channel::Receiver<()> {
    let (tx, rx) = async_channel::bounded(1);
    lock(&WATCHERS).push(tx);
    rx
}

pub fn now() -> Option<Live> {
    let mut live = lock(&LIVE);
    if live.as_ref().is_some_and(|live| live.until.is_some_and(|until| until <= Instant::now())) {
        *live = None;
    }
    live.clone()
}

fn put(place: EntityId, phase: Phase, controls: Controls, until: Option<Instant>) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    *lock(&LIVE) = Some(Live {
        id,
        place,
        phase,
        levels: [0.0; BARS],
        words: String::new(),
        listening_since: None,
        controls,
        until,
    });
    wake();
    id
}

/// Claims the microphone for a text box; `None` while another has it.
pub(super) fn begin(place: EntityId, controls: Controls) -> Option<u64> {
    if now().is_some_and(|live| live.runs()) {
        return None;
    }
    Some(put(place, Phase::Starting, controls, None))
}

pub(super) fn note(place: EntityId, text: String, failed: bool) {
    let shown = if failed || text.len() > 40 { LONG_NOTE } else { NOTE };
    put(place, Phase::Note { text, failed }, Controls::default(), Some(Instant::now() + shown));
}

/// Shows a download until `end` or something else takes its place.
#[cfg(not(target_family = "wasm"))]
pub(super) fn downloading(place: EntityId, model: &str, cancel: Arc<AtomicBool>) -> u64 {
    let phase = Phase::Downloading { model: model.to_string(), percent: 0 };
    put(place, phase, Controls { cancel, ..Default::default() }, None)
}

/// False when that dictation no longer shows.
pub(super) fn update(id: u64, change: impl FnOnce(&mut Live)) -> bool {
    let mut live = lock(&LIVE);
    let Some(live_now) = live.as_mut().filter(|live| live.id == id) else {
        return false;
    };
    change(live_now);
    drop(live);
    wake();
    true
}

pub(super) fn end(id: u64) {
    let mut live = lock(&LIVE);
    if live.as_ref().is_some_and(|live| live.id == id) {
        *live = None;
    }
    drop(live);
    wake();
}

/// The words are wanted now.
pub fn finish() {
    if let Some(live) = lock(&LIVE).as_ref().filter(|live| live.runs()) {
        live.controls.finish.store(true, Ordering::Relaxed);
    }
}

/// Throws the dictation, the download or the note away. True when there was
/// something that Escape should end before anything else.
pub fn cancel() -> bool {
    let mut live = lock(&LIVE);
    let Some(live_now) = live.as_ref() else {
        return false;
    };
    live_now.controls.cancel.store(true, Ordering::Relaxed);
    let ran = live_now.runs();
    if !ran {
        *live = None;
    }
    drop(live);
    wake();
    ran
}

#[cfg(test)]
pub(super) fn test_lock() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    lock(&ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_text_box_has_the_microphone_at_a_time() {
        let _one = test_lock();
        let (a, b) = (EntityId::new(), EntityId::new());
        let controls = Controls::default();
        let id = begin(a, controls.clone()).unwrap();
        assert!(begin(b, Controls::default()).is_none());
        assert!(update(id, |live| live.phase = Phase::Listening));
        assert!(cancel());
        assert!(controls.cancel.load(Ordering::Relaxed));
        end(id);
        assert!(!cancel(), "nothing runs");
        let next = begin(b, Controls::default()).unwrap();
        assert!(!update(id, |_| {}), "the old dictation has no say any more");
        end(next);
    }

    #[test]
    fn a_note_makes_way_and_a_download_can_be_stopped() {
        let _one = test_lock();
        let place = EntityId::new();
        note(place, "Heard nothing".into(), false);
        let id = begin(place, Controls::default()).expect("a note is not a dictation");
        end(id);
        let stop = Arc::new(AtomicBool::new(false));
        downloading(place, "Model", stop.clone());
        assert!(!cancel(), "Escape is not taken from what it was meant for");
        assert!(stop.load(Ordering::Relaxed) && now().is_none());
    }
}
