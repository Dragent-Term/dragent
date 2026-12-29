//! One dictation, from the open microphone to its text.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::capture::{self, loudness, Recording};
use crate::catalog::Model;
use crate::client::{self, Engine, Kind};
use crate::store;
use crate::text::{tidy, Word};
use crate::wire::{Ask, Say};
use crate::RATE;

pub const LONGEST_DICTATION: Duration = Duration::from_secs(5 * 60);
/// A microphone left open in a quiet room closes by itself.
const FORGOTTEN: Duration = Duration::from_secs(60);
const QUIET: f32 = 0.2;
const TICK: Duration = Duration::from_millis(40);
/// How long a cancelled recognizer may take to be ready for the next.
const CANCEL_GRACE: Duration = Duration::from_secs(2);
/// For the last words, past the length of the recording itself.
const FINISH: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Setup {
    pub model: &'static Model,
    /// `None`: whichever is spoken.
    pub language: Option<String>,
    pub microphone: Option<String>,
    pub skip_silence: bool,
    pub drop_fillers: bool,
    pub words: Vec<Word>,
    /// Keep off the graphics chip.
    pub cpu: bool,
}

impl Setup {
    pub(crate) fn kind(&self) -> Option<Kind> {
        Some(Kind {
            model: store::installed(self.model)?,
            silence: if self.skip_silence { store::silence() } else { None },
            cpu: self.cpu || NO_GRAPHICS.load(Ordering::Relaxed),
        })
    }

    fn begin(&self) -> Ask {
        let words = self.words.iter().map(|word| word.word.clone()).collect();
        Ask::Begin { language: self.language.clone(), words }
    }

    fn tidy(&self, text: &str) -> String {
        tidy(text, self.language.as_deref(), self.drop_fillers, &self.words)
    }
}

/// Ends a dictation from outside.
#[derive(Default)]
pub struct Control {
    /// No more sound; the text is wanted.
    pub finish: Arc<AtomicBool>,
    /// Neither sound nor text are wanted.
    pub cancel: Arc<AtomicBool>,
    /// Held down by the person, who is not gone however quiet it is.
    pub held: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum Event {
    /// The microphone is on.
    Listening,
    /// Loudness now, 0 to 1.
    Level(f32),
    /// Everything heard so far.
    Partial(String),
    /// The microphone is off; the last words are read.
    Finishing,
    /// The last event, with nothing in it when nobody spoke.
    Final(String),
    Cancelled,
    Failed(Failure),
}

#[derive(Debug)]
pub enum Failure {
    /// Another dictation is running.
    Busy,
    NoModel,
    Microphone(capture::Problem),
    /// The recording is kept; `listen_to_kept` tries it again.
    Recognizer(String),
}

/// A recording that could not be read.
#[derive(Clone)]
pub struct Kept(Arc<Vec<f32>>);

impl Kept {
    pub fn new(sound: Vec<f32>) -> Self {
        Self(Arc::new(sound))
    }

    pub fn length(&self) -> Duration {
        length(&self.0)
    }
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
/// The graphics chip failed and the processor did not: it won't be tried again
/// until the app starts anew.
static NO_GRAPHICS: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) fn busy() -> bool {
    RUNNING.load(Ordering::Acquire)
}

/// Takes out the recording of the last dictation that failed.
pub fn kept() -> Option<Kept> {
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take()
}

struct Running;

impl Running {
    fn claim() -> Option<Self> {
        (!RUNNING.swap(true, Ordering::AcqRel)).then_some(Self)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

/// Records and reads until it is finished; runs on a thread of its own.
pub fn dictate(setup: &Setup, control: &Control, tell: &mut dyn FnMut(Event)) {
    run(setup, control, From::Microphone, tell);
}

/// Reads a kept recording once more.
pub fn listen_to_kept(setup: &Setup, kept: Kept, control: &Control, tell: &mut dyn FnMut(Event)) {
    run(setup, control, From::Kept(kept), tell);
}

/// Dictates a recording as if it was spoken now, to try things out.
#[doc(hidden)]
pub fn play(setup: &Setup, sound: Vec<f32>, control: &Control, tell: &mut dyn FnMut(Event)) {
    run(setup, control, From::Played(sound), tell);
}

enum From {
    Microphone,
    Kept(Kept),
    Played(Vec<f32>),
}

/// Where a dictation's sound comes from while it runs.
trait Source {
    fn take(&mut self) -> Vec<f32>;
    /// No more will come.
    fn lost(&self) -> bool;
}

impl Source for Recording {
    fn take(&mut self) -> Vec<f32> {
        Recording::take(self)
    }

    fn lost(&self) -> bool {
        Recording::lost(self)
    }
}

struct Player {
    sound: Vec<f32>,
    began: Instant,
    at: usize,
}

impl Source for Player {
    fn take(&mut self) -> Vec<f32> {
        let now = (self.began.elapsed().as_secs_f64() * RATE as f64) as usize;
        let end = now.min(self.sound.len());
        let taken = self.sound[self.at..end].to_vec();
        self.at = end;
        taken
    }

    fn lost(&self) -> bool {
        self.at == self.sound.len()
    }
}

fn run(setup: &Setup, control: &Control, from: From, tell: &mut dyn FnMut(Event)) {
    let Some(_running) = Running::claim() else {
        return tell(Event::Failed(Failure::Busy));
    };
    let Some(kind) = setup.kind() else {
        return tell(Event::Failed(Failure::NoModel));
    };
    // The microphone first: nothing said while the model loads is lost.
    let mut kept = Vec::new();
    let source: Option<Box<dyn Source>> = match from {
        From::Microphone => match Recording::start(setup.microphone.as_deref()) {
            Ok(recording) => Some(Box::new(recording)),
            Err(problem) => return tell(Event::Failed(Failure::Microphone(problem))),
        },
        From::Played(sound) => Some(Box::new(Player { sound, began: Instant::now(), at: 0 })),
        From::Kept(sound) => {
            kept = sound.0.to_vec();
            None
        }
    };
    if source.is_some() {
        tell(Event::Listening);
    }
    let mut dictation = Dictation {
        setup,
        sound: kept,
        sent: 0,
        reader: Reader::load(kind.clone()),
        kind,
        asked: false,
    };
    let end = match dictation.record(source, control, tell) {
        Ok(true) => {
            tell(Event::Finishing);
            dictation.last_words(control)
        }
        Ok(false) => Ok(None),
        Err(error) => Err(error),
    };
    match end {
        Ok(Some(text)) => {
            NO_GRAPHICS.fetch_or(dictation.kind.cpu && !setup.cpu, Ordering::Relaxed);
            if let Reader::Ready(engine) = dictation.reader {
                client::keep(engine);
            }
            tell(Event::Final(setup.tidy(&text)));
        }
        Ok(None) => {
            dictation.reader.quiet();
            tell(Event::Cancelled);
        }
        Err(error) => {
            log::warn!("[speech] dictation failed: {error}");
            let sound = Kept::new(dictation.sound);
            *KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(sound);
            tell(Event::Failed(Failure::Recognizer(error)));
        }
    }
}

enum Reader {
    Loading(Receiver<Result<Engine, String>>),
    Ready(Engine),
    Gone,
}

impl Reader {
    fn load(kind: Kind) -> Self {
        let (send, engine) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Loaded for a dictation that was cancelled meanwhile: keep it.
            if let Err(std::sync::mpsc::SendError(Ok(engine))) = send.send(client::engine(kind)) {
                client::keep(engine);
            }
        });
        Self::Loading(engine)
    }

    /// Drops the dictation, and the recognizer too if it won't let go of it.
    fn quiet(self) {
        let Self::Ready(mut engine) = self else {
            return;
        };
        std::thread::spawn(move || {
            let until = Instant::now() + CANCEL_GRACE;
            if engine.ask(&Ask::Cancel).is_err() {
                return;
            }
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                match engine.say(left) {
                    Ok(Some(Say::Cancelled)) => return client::keep(engine),
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });
    }
}

struct Dictation<'a> {
    setup: &'a Setup,
    /// All of it, for a second try.
    sound: Vec<f32>,
    /// How much of it the recognizer has.
    sent: usize,
    reader: Reader,
    kind: Kind,
    /// `Finish` was asked.
    asked: bool,
}

impl Dictation<'_> {
    /// Until the person is done (true) or wants none of it (false).
    fn record(
        &mut self,
        source: Option<Box<dyn Source>>,
        control: &Control,
        tell: &mut dyn FnMut(Event),
    ) -> Result<bool, String> {
        let Some(mut source) = source else {
            return Ok(!control.cancel.load(Ordering::Relaxed));
        };
        let began = Instant::now();
        let mut loud = Instant::now();
        let mut broken = None;
        loop {
            if control.cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let sound = source.take();
            if !sound.is_empty() {
                let level = loudness(&sound);
                if level > QUIET || control.held.load(Ordering::Relaxed) {
                    loud = Instant::now();
                }
                tell(Event::Level(level));
                self.sound.extend(sound);
            }
            let over = control.finish.load(Ordering::Relaxed)
                || source.lost()
                || began.elapsed() >= LONGEST_DICTATION
                || loud.elapsed() >= FORGOTTEN;
            // A broken recognizer does not end the recording: the person is
            // still speaking, and the sound can be read afterwards.
            if broken.is_some() {
                std::thread::sleep(TICK);
            } else {
                match self.exchange(TICK) {
                    Ok(Some(text)) if !text.is_empty() => {
                        tell(Event::Partial(self.setup.tidy(&text)));
                    }
                    Ok(_) => {}
                    Err(error) => broken = Some(error),
                }
            }
            if over {
                return broken.map_or(Ok(true), Err);
            }
        }
    }

    /// Gives the recognizer what it lacks and hears it for up to `wait`.
    /// Changes to the processor when the graphics chip failed.
    fn exchange(&mut self, wait: Duration) -> Result<Option<String>, String> {
        match self.try_exchange(wait) {
            Err(error) if !self.kind.cpu => {
                self.without_graphics(&error);
                Ok(None)
            }
            result => result,
        }
    }

    fn try_exchange(&mut self, wait: Duration) -> Result<Option<String>, String> {
        if let Reader::Loading(loading) = &self.reader {
            match loading.try_recv() {
                Ok(engine) => {
                    let mut engine = engine?;
                    engine.ask(&self.setup.begin())?;
                    self.reader = Reader::Ready(engine);
                }
                Err(TryRecvError::Empty) => {
                    std::thread::sleep(wait);
                    return Ok(None);
                }
                Err(TryRecvError::Disconnected) => return Err("the recognizer did not start".into()),
            }
        }
        let Reader::Ready(engine) = &mut self.reader else {
            return Err("the recognizer stopped".into());
        };
        if self.sent < self.sound.len() {
            engine.hear(&self.sound[self.sent..])?;
            self.sent = self.sound.len();
        }
        match engine.say(wait)? {
            Some(Say::Partial { text }) => Ok(Some(text)),
            _ => Ok(None),
        }
    }

    /// Starts over on the processor, with all the sound so far.
    fn without_graphics(&mut self, error: &str) {
        log::warn!("[speech] recognizer failed, trying without the graphics chip: {error}");
        self.kind.cpu = true;
        self.sent = 0;
        self.asked = false;
        self.reader = Reader::load(self.kind.clone());
    }

    /// The whole text, or `None` when it is no longer wanted.
    fn last_words(&mut self, control: &Control) -> Result<Option<String>, String> {
        let mut until = Instant::now() + FINISH + length(&self.sound);
        loop {
            if control.cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            match self.try_last_words() {
                Ok(Some(text)) => return Ok(Some(text)),
                Ok(None) if matches!(self.reader, Reader::Loading(_)) => {
                    // Loading watches over its own time.
                    until = Instant::now() + FINISH + length(&self.sound);
                }
                Ok(None) if Instant::now() < until => {}
                Ok(None) => {
                    self.reader = Reader::Gone;
                    return Err("the recognizer took too long".into());
                }
                Err(error) if !self.kind.cpu => self.without_graphics(&error),
                Err(error) => return Err(error),
            }
        }
    }

    fn try_last_words(&mut self) -> Result<Option<String>, String> {
        if !self.asked {
            self.try_exchange(TICK)?;
            let Reader::Ready(engine) = &mut self.reader else {
                return Ok(None);
            };
            engine.ask(&Ask::Finish)?;
            self.asked = true;
        }
        let Reader::Ready(engine) = &mut self.reader else {
            return Err("the recognizer stopped".into());
        };
        match engine.say(TICK)? {
            Some(Say::Final { text }) => Ok(Some(text)),
            _ => Ok(None),
        }
    }
}

fn length(sound: &[f32]) -> Duration {
    Duration::from_secs_f64(sound.len() as f64 / RATE as f64)
}
