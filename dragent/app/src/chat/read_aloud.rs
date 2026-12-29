//! Reading a reply aloud with the computer's own voice. One is read at a
//! time, in the whole app.
//!
//! A voice can't be asked to hold on or to go faster on every system, so both
//! stop it and start it again from the word it was at.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use dragent_viewer::terminal::render::markdown_spoken::Spoken;
use uuid::Uuid;

mod voice;

/// Called from another thread when the word being read changed, when it ended
/// (`None`), and with what went wrong.
type Changed = Arc<dyn Fn(Option<String>) + Send + Sync>;

const SPEEDS: [f32; 5] = [1.0, 1.25, 1.5, 2.0, 0.75];
/// Which of [`SPEEDS`] is used, until the app quits.
static SPEED: AtomicU8 = AtomicU8::new(0);
static RUNS: AtomicU64 = AtomicU64::new(0);

struct Reading {
    chat: Uuid,
    key: String,
    text: Arc<Spoken>,
    /// The word being read, in UTF-16 units of what is said.
    word: Range<usize>,
    /// The voice reading it; `None` while it holds on.
    run: Option<u64>,
    changed: Changed,
}

/// What a chat shows of the reply being read in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// The reply's line.
    pub key: String,
    /// The word, and which one of its kind it is in the reply.
    pub word: Option<(String, usize)>,
    pub paused: bool,
}

static NOW: Mutex<Option<Reading>> = Mutex::new(None);

fn now() -> MutexGuard<'static, Option<Reading>> {
    NOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What is being read in `chat`.
pub fn shown(chat: Uuid) -> Option<Shown> {
    let now = now();
    let reading = now.as_ref().filter(|reading| reading.chat == chat)?;
    Some(Shown {
        key: reading.key.clone(),
        word: reading.text.word(reading.word.clone()),
        paused: reading.run.is_none(),
    })
}

/// Whether reply `key` of `chat` is being read.
pub fn is_reading(chat: Uuid, key: &str) -> bool {
    now()
        .as_ref()
        .is_some_and(|reading| reading.chat == chat && reading.key == key)
}

/// Stop whatever is being read. Its voice hears of it by itself.
pub fn stop() {
    now().take();
}

/// How fast it is read: "1×", "1.5×".
pub fn speed_name() -> String {
    format!("{}×", speed())
}

fn speed() -> f32 {
    SPEEDS[usize::from(SPEED.load(Ordering::Relaxed)) % SPEEDS.len()]
}

/// Read `text`, line `key` of `chat`, from character `from` of it as drawn.
/// False when there is nothing in it to say.
pub fn start(
    chat: Uuid,
    key: &str,
    text: Spoken,
    from: usize,
    changed: impl Fn(Option<String>) + Send + Sync + 'static,
) -> bool {
    stop();
    if text.is_empty() {
        return false;
    }
    let unit = text.unit_at(from);
    let mut now = now();
    let reading = now.insert(Reading {
        chat,
        key: key.to_string(),
        text: Arc::new(text),
        word: unit..unit,
        run: None,
        changed: Arc::new(changed),
    });
    go_on(reading);
    true
}

/// Hold on, or go on from the same word.
pub fn pause() {
    if let Some(reading) = now().as_mut() {
        match reading.run {
            Some(_) => reading.run = None,
            None => go_on(reading),
        }
    }
}

/// The next speed, from the word it is at.
pub fn next_speed() {
    let next = (SPEED.load(Ordering::Relaxed) + 1) % SPEEDS.len() as u8;
    SPEED.store(next, Ordering::Relaxed);
    if let Some(reading) = now().as_mut().filter(|reading| reading.run.is_some()) {
        go_on(reading);
    }
}

fn go_on(reading: &mut Reading) {
    let run = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
    reading.run = Some(run);
    let (text, from) = (reading.text.clone(), reading.word.start);
    let (changed, speed) = (reading.changed.clone(), speed());
    crate::bg::detach(move || {
        let current = move || {
            now()
                .as_ref()
                .is_some_and(|reading| reading.run == Some(run))
        };
        let told = changed.clone();
        let word = move |at: usize, len: usize| {
            if let Some(reading) = now().as_mut().filter(|reading| reading.run == Some(run)) {
                reading.word = from + at..from + at + len;
            } else {
                return;
            }
            told(None);
        };
        // Changed again before it began: another voice has it.
        if !current() {
            return;
        }
        let said = voice::speak(&text.from(from), speed, &current, Arc::new(word));
        if !current() {
            return;
        }
        now().take();
        changed(said.err().map(|()| {
            crate::i18n::translate(
                "chat.reply.no-voice",
                "This computer has no voice to read with.",
            )
        }));
    });
}

/// For the interface previews: reply `key` at a word, without a voice.
pub(crate) fn preview(chat: Uuid, key: &str, reply: &str, word: &str) {
    let text = Spoken::new(reply);
    let start = text.unit_at(text.find(word, 0).unwrap_or(0));
    *now() = Some(Reading {
        chat,
        key: key.to_string(),
        text: Arc::new(text),
        word: start..start + word.encode_utf16().count(),
        run: Some(0),
        changed: Arc::new(|_| {}),
    });
}
