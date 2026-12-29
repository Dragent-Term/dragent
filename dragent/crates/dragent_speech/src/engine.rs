//! The recognizer, in a process of its own: a crash or a hang in it costs a
//! dictation's second try, not the app.

use std::io::{self, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use transcribe_cpp::{
    Backend, CancelToken, Feature, Model, ModelOptions, RunOptions, Session, SessionOptions,
    StreamOptions, TimestampKind, VadSession,
};

use crate::pauses::{quiet_cut, Gate, Piece, LONGEST};
use crate::text::join;
use crate::wire::{self, Ask, Frame, Say};
use crate::RATE;

/// Phrases are read again together once they are this long, for better
/// sentences than each gives alone.
const REREAD_AFTER: usize = 20 * RATE;
/// Models hear very short sounds badly.
const SHORTEST: usize = RATE;

pub fn serve() {
    transcribe_cpp::disable_logging();
    let (send, asked) = std::sync::mpsc::channel();
    let cancel = CancelToken::new();
    let listener = cancel.clone();
    std::thread::spawn(move || hear_app(send, listener));
    let mut out = io::stdout().lock();
    if let Err(error) = run(&asked, &cancel, &mut out) {
        let _ = wire::send(&mut out, &Say::Failed { error });
        // The app closes the pipe when it has read why.
        std::thread::sleep(Duration::from_secs(5));
    }
    leave();
}

/// Without the graphics driver's own farewell, which may crash.
fn leave() -> ! {
    #[cfg(unix)]
    // SAFETY: ends the process; nothing here needs to be put away.
    unsafe {
        libc::_exit(0)
    }
    #[cfg(not(unix))]
    std::process::exit(0)
}

/// Reads all the time, so the app never waits on a busy recognizer and a
/// cancel reaches it in the middle of its work.
fn hear_app(send: Sender<Frame<Ask>>, cancel: CancelToken) {
    let mut from = io::stdin().lock();
    while let Ok(Some(frame)) = wire::read::<Ask>(&mut from) {
        if matches!(frame, Frame::Message(Ask::Cancel)) {
            cancel.cancel();
        }
        if send.send(frame).is_err() {
            break;
        }
    }
    // The app is gone.
    leave();
}

fn tell(out: &mut impl Write, say: Say) -> Result<(), String> {
    wire::send(out, &say).map_err(|error| error.to_string())
}

fn run(asked: &Receiver<Frame<Ask>>, cancel: &CancelToken, out: &mut impl Write) -> Result<(), String> {
    let Ok(Frame::Message(Ask::Load { model, silence, cpu })) = asked.recv() else {
        return Err("no model was named".into());
    };
    let backend = if cpu { Backend::Cpu } else { Backend::Auto };
    let model = Model::load_with(model, &ModelOptions { backend, ..Default::default() })
        .map_err(|error| error.to_string())?;
    tell(out, Say::Loading)?;
    let able = model.capabilities().map_err(|error| error.to_string())?;
    let mut session = model
        .session_with(&SessionOptions { n_threads: threads(), ..Default::default() })
        .map_err(|error| error.to_string())?;
    // The first reading sets up the graphics chip; do it before it is waited for.
    match session.run(&[0.0; RATE], &options(None, &[])) {
        Err(error) if error.partial().is_none() => log::warn!("[speech] warm-up: {error}"),
        _ => {}
    }
    session.set_cancel_token(cancel);
    let mut silence = silence.and_then(|path| {
        let model = Model::load_with(path, &ModelOptions { backend: Backend::Cpu, ..Default::default() });
        match model.and_then(|model| model.vad_session()) {
            Ok(session) => Some(session),
            Err(error) => {
                log::warn!("[speech] silence can't be told: {error}");
                None
            }
        }
    });
    let takes_words = model.supports(Feature::Vocabulary);
    tell(out, Say::Loaded { backend: model.backend(), takes_words })?;

    while let Ok(frame) = asked.recv() {
        let (language, words) = match frame {
            Frame::Message(Ask::Begin { language, words }) => (language, words),
            Frame::Message(Ask::Cancel) => {
                cancel.reset();
                tell(out, Say::Cancelled)?;
                continue;
            }
            // What a cancelled dictation still sent.
            _ => continue,
        };
        let language = language.and_then(|tag| known_language(&tag, &able.languages));
        let options = options(language, if takes_words { &words } else { &[] });
        let mut ear = Ear { asked, silence: silence.as_mut(), gate: Gate::default() };
        ear.reset();
        let heard = if able.supports_streaming {
            read_live(&mut session, &options, &mut ear, out)
        } else {
            read_phrases(&mut session, &options, &mut ear, out)
        };
        match heard {
            Ok(text) => tell(out, Say::Final { text })?,
            Err(Stop::Cancelled) => {
                cancel.reset();
                tell(out, Say::Cancelled)?;
            }
            // Aborted by a cancel whose message comes next.
            Err(Stop::Aborted) => {}
            Err(Stop::Broken(error)) => return Err(error),
        }
    }
    Ok(())
}

fn threads() -> i32 {
    let cores = std::thread::available_parallelism().map_or(4, |count| count.get());
    (cores / 2).max(4).min(cores).min(8) as i32
}

fn options(language: Option<String>, words: &[String]) -> RunOptions {
    RunOptions {
        language,
        vocabulary: words.to_vec(),
        timestamps: TimestampKind::None,
        ..Default::default()
    }
}

/// The model's own name for the language, if it speaks it.
fn known_language(tag: &str, known: &[String]) -> Option<String> {
    let base = match crate::catalog::base(tag) {
        "nb" | "nn" | "no" => ["nb", "no"].as_slice(),
        _ => &[],
    };
    known
        .iter()
        .find(|name| name.eq_ignore_ascii_case(tag))
        .or_else(|| {
            known.iter().find(|name| {
                let name = crate::catalog::base(name);
                name == crate::catalog::base(tag) || base.contains(&name)
            })
        })
        .cloned()
}

enum Stop {
    /// The cancel was read; the next dictation may begin.
    Cancelled,
    Aborted,
    Broken(String),
}

impl From<String> for Stop {
    fn from(error: String) -> Self {
        Self::Broken(error)
    }
}

impl From<transcribe_cpp::Error> for Stop {
    fn from(error: transcribe_cpp::Error) -> Self {
        match error {
            transcribe_cpp::Error::Aborted { .. } => Self::Aborted,
            error => Self::Broken(error.to_string()),
        }
    }
}

/// The dictation's sound as it comes, without its silence.
struct Ear<'a> {
    asked: &'a Receiver<Frame<Ask>>,
    silence: Option<&'a mut VadSession>,
    gate: Gate,
}

impl Ear<'_> {
    fn reset(&mut self) {
        if let Some(silence) = &mut self.silence {
            silence.stream_reset();
        }
    }

    /// Everything that waits, or the next that comes; true at the end.
    fn listen(&mut self) -> Result<(Vec<Piece>, bool), Stop> {
        let mut sound = Vec::new();
        let mut finished = false;
        let mut wait = Duration::from_secs(3600);
        loop {
            match self.asked.recv_timeout(wait) {
                Ok(Frame::Audio(more)) => sound.extend(more),
                Ok(Frame::Message(Ask::Finish)) => {
                    finished = true;
                    break;
                }
                Ok(Frame::Message(Ask::Cancel)) => return Err(Stop::Cancelled),
                Ok(Frame::Message(_)) => return Err(Stop::Broken("unexpected message".into())),
                Err(RecvTimeoutError::Timeout) if sound.is_empty() => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Stop::Broken("the app is gone".into()))
                }
            }
            wait = Duration::ZERO;
        }
        Ok((self.pieces(sound, finished), finished))
    }

    fn pieces(&mut self, sound: Vec<f32>, finished: bool) -> Vec<Piece> {
        let Some(silence) = &mut self.silence else {
            return vec![Piece::Speech(sound)];
        };
        self.gate.hear(&sound);
        let scored = silence.stream_feed(&sound).and_then(|result| {
            let mut chances = result.probs;
            if finished {
                chances.extend(silence.stream_flush()?.probs);
            }
            Ok(chances)
        });
        match scored {
            Ok(chances) => self.gate.score(&chances),
            Err(error) => {
                log::warn!("[speech] silence can't be told any more: {error}");
                self.silence = None;
                vec![Piece::Speech(self.gate.give_up())]
            }
        }
    }
}

/// For models that write while they listen: one long reading.
fn read_live(
    session: &mut Session,
    options: &RunOptions,
    ear: &mut Ear,
    out: &mut impl Write,
) -> Result<String, Stop> {
    let mut stream = session.stream(options, &StreamOptions::default())?;
    let mut heard = false;
    loop {
        let (pieces, finished) = ear.listen()?;
        let mut changed = false;
        for piece in pieces {
            if let Piece::Speech(sound) = piece {
                if !sound.is_empty() {
                    heard = true;
                    changed |= stream.feed(&sound)?.result_changed;
                }
            }
        }
        if finished {
            break;
        }
        if changed {
            tell(out, Say::Partial { text: stream.text().full.trim().to_string() })?;
        }
    }
    if !heard {
        return Ok(String::new());
    }
    stream.finalize()?;
    Ok(stream.text().full.trim().to_string())
}

/// For models that read whole recordings: a reading at each pause.
fn read_phrases(
    session: &mut Session,
    options: &RunOptions,
    ear: &mut Ear,
    out: &mut impl Write,
) -> Result<String, Stop> {
    let mut read = Phrases::default();
    let mut reader = |sound: &[f32]| -> Result<String, Stop> {
        let mut padded;
        let sound = if sound.len() < SHORTEST {
            padded = sound.to_vec();
            padded.resize(SHORTEST, 0.0);
            &padded
        } else {
            sound
        };
        match session.run(sound, options) {
            Ok(heard) => Ok(heard.text),
            Err(error @ transcribe_cpp::Error::Aborted { .. }) => Err(error.into()),
            // It went on too long or in circles; what came before is good.
            Err(error) => match error.partial() {
                Some(heard) => Ok(heard.text.clone()),
                None => Err(error.into()),
            },
        }
    };
    loop {
        let (pieces, finished) = ear.listen()?;
        let mut changed = false;
        for piece in pieces {
            changed |= match piece {
                Piece::Speech(sound) => read.speech(&sound, &mut reader)?,
                Piece::Pause => read.pause(&mut reader)?,
            };
        }
        if finished {
            return read.finish(&mut reader);
        }
        if changed {
            tell(out, Say::Partial { text: read.so_far() })?;
        }
    }
}

/// What was read of a dictation, and what is still to be read.
#[derive(Default)]
struct Phrases {
    /// Read for good.
    done: String,
    /// Phrases read each alone, to be read once more together.
    span: Vec<f32>,
    span_texts: Vec<String>,
    phrase: Vec<f32>,
    /// Readings in a row that took longer than the speech.
    slow: u32,
}

impl Phrases {
    fn speech(
        &mut self,
        sound: &[f32],
        read: &mut impl FnMut(&[f32]) -> Result<String, Stop>,
    ) -> Result<bool, Stop> {
        self.phrase.extend_from_slice(sound);
        let mut changed = false;
        while self.phrase.len() > LONGEST {
            self.close_span(read)?;
            let rest = self.phrase.split_off(quiet_cut(&self.phrase));
            let part = std::mem::replace(&mut self.phrase, rest);
            join(&mut self.done, &read(&part)?);
            changed = true;
        }
        Ok(changed)
    }

    fn pause(&mut self, read: &mut impl FnMut(&[f32]) -> Result<String, Stop>) -> Result<bool, Stop> {
        // Too slow to read everything twice: only read what is full.
        if self.slow >= 2 || self.phrase.is_empty() {
            return Ok(false);
        }
        if self.span.len() + self.phrase.len() > LONGEST {
            self.close_span(read)?;
        }
        let phrase = std::mem::take(&mut self.phrase);
        let began = Instant::now();
        self.span_texts.push(read(&phrase)?);
        let spoken = Duration::from_secs_f64(phrase.len() as f64 / RATE as f64);
        self.slow = if began.elapsed() > spoken { self.slow + 1 } else { 0 };
        self.span.extend(phrase);
        if self.span.len() >= REREAD_AFTER {
            self.close_span(read)?;
        }
        Ok(true)
    }

    fn close_span(&mut self, read: &mut impl FnMut(&[f32]) -> Result<String, Stop>) -> Result<(), Stop> {
        let span = std::mem::take(&mut self.span);
        let texts = std::mem::take(&mut self.span_texts);
        if texts.len() > 1 {
            join(&mut self.done, &read(&span)?);
        } else {
            texts.iter().for_each(|text| join(&mut self.done, text));
        }
        Ok(())
    }

    fn finish(mut self, read: &mut impl FnMut(&[f32]) -> Result<String, Stop>) -> Result<String, Stop> {
        if self.phrase.is_empty() || self.span.len() + self.phrase.len() > LONGEST {
            self.close_span(read)?;
        }
        if !self.phrase.is_empty() {
            self.span.append(&mut self.phrase);
            join(&mut self.done, &read(&self.span)?);
        }
        Ok(self.done)
    }

    fn so_far(&self) -> String {
        let mut text = self.done.clone();
        self.span_texts.iter().for_each(|phrase| join(&mut text, phrase));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names each reading by its seconds.
    fn seconds(readings: &mut Vec<usize>) -> impl FnMut(&[f32]) -> Result<String, Stop> + '_ {
        |sound| {
            readings.push(sound.len() / RATE);
            Ok(format!("{}s", sound.len() / RATE))
        }
    }

    fn text(result: Result<String, Stop>) -> String {
        result.unwrap_or_else(|_| panic!("reading failed"))
    }

    #[test]
    fn phrases_are_read_at_pauses_and_once_more_together() {
        let (mut readings, mut phrases) = (Vec::new(), Phrases::default());
        let mut read = seconds(&mut readings);
        for _ in 0..2 {
            assert!(phrases.speech(&[0.1; 5 * RATE], &mut read).is_ok());
            assert!(phrases.pause(&mut read).is_ok_and(|changed| changed));
        }
        assert_eq!(phrases.so_far(), "5s 5s");
        assert_eq!(text(phrases.finish(&mut read)), "10s");
        drop(read);
        assert_eq!(readings, [5, 5, 10]);
    }

    #[test]
    fn one_phrase_is_read_once() {
        let (mut readings, mut phrases) = (Vec::new(), Phrases::default());
        let mut read = seconds(&mut readings);
        let _ = phrases.speech(&[0.1; 5 * RATE], &mut read);
        let _ = phrases.pause(&mut read);
        assert_eq!(text(phrases.finish(&mut read)), "5s");
        drop(read);
        assert_eq!(readings, [5]);
    }

    #[test]
    fn no_reading_is_longer_than_the_model_can_hear() {
        let (mut readings, mut phrases) = (Vec::new(), Phrases::default());
        let mut read = seconds(&mut readings);
        for length in [18, 18, 70, 3] {
            let _ = phrases.speech(&vec![0.1; length * RATE], &mut read);
            let _ = phrases.pause(&mut read);
        }
        let _ = phrases.speech(&[0.1; 4 * RATE], &mut read);
        let _ = text(phrases.finish(&mut read));
        drop(read);
        assert!(readings.iter().all(|&s| s <= 30), "{readings:?}");
    }

    #[test]
    fn a_slow_computer_reads_only_once() {
        let (mut readings, mut phrases) = (Vec::new(), Phrases { slow: 2, ..Default::default() });
        let mut read = seconds(&mut readings);
        for _ in 0..3 {
            let _ = phrases.speech(&[0.1; 4 * RATE], &mut read);
            let _ = phrases.pause(&mut read);
        }
        assert_eq!(text(phrases.finish(&mut read)), "12s");
        drop(read);
        assert_eq!(readings, [12]);
    }

    #[test]
    fn languages_are_found_by_the_models_names() {
        let known = ["en".to_string(), "pt".into(), "no".into(), "zh-CN".into()];
        assert_eq!(known_language("pt-BR", &known).as_deref(), Some("pt"));
        assert_eq!(known_language("nb", &known).as_deref(), Some("no"));
        assert_eq!(known_language("zh-TW", &known).as_deref(), Some("zh-CN"));
        assert_eq!(known_language("sw", &known), None);
    }
}
