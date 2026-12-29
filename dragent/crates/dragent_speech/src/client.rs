//! The app's side of the recognizer: starting it, keeping it warm, ending it.

use std::io::BufWriter;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::wire::{self, Ask, Frame, Say};

/// Without a word from the recognizer for this long, loading has hung.
const LOAD: Duration = Duration::from_secs(120);

/// Files and choices that make one recognizer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kind {
    pub model: PathBuf,
    pub silence: Option<PathBuf>,
    pub cpu: bool,
}

pub(crate) struct Engine {
    pub kind: Kind,
    pub takes_words: bool,
    child: Child,
    ask: BufWriter<ChildStdin>,
    said: Receiver<Say>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Engine {
    fn start(kind: Kind) -> Result<Self, String> {
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut command = Command::new(program);
        command
            .arg(crate::SERVICE_ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        let ask = BufWriter::new(child.stdin.take().expect("stdin is piped"));
        let mut from = child.stdout.take().expect("stdout is piped");
        let (send, said) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(Some(Frame::Message(say))) = wire::read::<Say>(&mut from) {
                if send.send(say).is_err() {
                    break;
                }
            }
        });
        let mut engine = Self { kind, takes_words: false, child, ask, said };
        engine.load()?;
        Ok(engine)
    }

    fn load(&mut self) -> Result<(), String> {
        let began = Instant::now();
        let text = |path: &PathBuf| path.to_string_lossy().into_owned();
        let load = Ask::Load {
            model: text(&self.kind.model),
            silence: self.kind.silence.as_ref().map(text),
            cpu: self.kind.cpu,
        };
        self.ask(&load)?;
        loop {
            match self.said.recv_timeout(LOAD) {
                Ok(Say::Loaded { backend, takes_words }) => {
                    log::info!("[speech] recognizer ready on {backend} in {:?}", began.elapsed());
                    self.takes_words = takes_words;
                    return Ok(());
                }
                Ok(Say::Failed { error }) => return Err(error),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Err("the recognizer did not start".into()),
                Err(RecvTimeoutError::Disconnected) => return Err("the recognizer stopped".into()),
            }
        }
    }

    pub fn ask(&mut self, ask: &Ask) -> Result<(), String> {
        wire::send(&mut self.ask, ask).map_err(|error| format!("the recognizer stopped: {error}"))
    }

    pub fn hear(&mut self, sound: &[f32]) -> Result<(), String> {
        wire::send_audio(&mut self.ask, sound)
            .map_err(|error| format!("the recognizer stopped: {error}"))
    }

    /// What it says within `wait`, if anything.
    pub fn say(&mut self, wait: Duration) -> Result<Option<Say>, String> {
        match self.said.recv_timeout(wait) {
            Ok(Say::Failed { error }) => Err(error),
            Ok(say) => Ok(Some(say)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("the recognizer stopped".into()),
        }
    }
}

struct Warm {
    engine: Engine,
    since: Instant,
}

static WARM: Mutex<Option<Warm>> = Mutex::new(None);
/// One recognizer loads at a time: a second waits for the first's.
static LOADING: Mutex<()> = Mutex::new(());
static IDLE_SECONDS: AtomicU64 = AtomicU64::new(5 * 60);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How long an unused recognizer stays in memory; `None`: until the app ends.
pub fn set_idle_unload(after: Option<Duration>) {
    IDLE_SECONDS.store(after.map_or(u64::MAX, |after| after.as_secs()), Ordering::Relaxed);
}

/// Frees the memory of an unused recognizer.
pub fn unload() {
    let warm = lock(&WARM).take();
    drop(warm);
}

/// A recognizer for `kind`: the warm one, or a new one. Takes seconds.
pub(crate) fn engine(kind: Kind) -> Result<Engine, String> {
    let _loading = lock(&LOADING);
    // Another kind's memory goes before the new one's is taken.
    let warm = lock(&WARM).take();
    if let Some(mut warm) = warm {
        let alive = matches!(warm.engine.child.try_wait(), Ok(None));
        if alive && warm.engine.kind == kind {
            return Ok(warm.engine);
        }
    }
    Engine::start(kind)
}

/// Back to being warm, for the next dictation.
pub(crate) fn keep(engine: Engine) {
    let old = lock(&WARM).replace(Warm { engine, since: Instant::now() });
    drop(old);
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(5));
            let idle = Duration::from_secs(IDLE_SECONDS.load(Ordering::Relaxed));
            let mut warm = lock(&WARM);
            if warm.as_ref().is_some_and(|warm| warm.since.elapsed() >= idle) {
                let old = warm.take();
                drop(warm);
                drop(old);
                log::info!("[speech] recognizer unloaded, unused");
            }
        });
    });
}

/// Loads the recognizer ahead of a dictation that is likely to come.
pub fn prepare(setup: &crate::Setup) {
    static PREPARING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let setup = setup.clone();
    if !crate::available() || PREPARING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        if !crate::dictate::busy() {
            if let Some(kind) = setup.kind() {
                match engine(kind) {
                    Ok(engine) => keep(engine),
                    // The dictation itself will say so.
                    Err(error) => log::warn!("[speech] recognizer not prepared: {error}"),
                }
            }
        }
        PREPARING.store(false, Ordering::Release);
    });
}
