//! Dictation with a speech model on this computer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dragent_speech::catalog::{self, Model};
use dragent_speech::{store, Control, Event, Failure, Setup};
use warpui::EntityId;

use super::live::{self, Controls, Phase};
use super::{Relay, VoiceEvent};
use crate::settings::VoiceSettings;

/// The model that is used with these settings.
pub fn model(settings: &VoiceSettings) -> &'static Model {
    catalog::find(settings.stt_model.trim())
        .unwrap_or_else(|| catalog::recommended(settings.spoken_language()))
}

fn setup(settings: &VoiceSettings) -> Setup {
    dragent_speech::set_idle_unload(
        (settings.unload_after_minutes > 0)
            .then(|| Duration::from_secs(u64::from(settings.unload_after_minutes) * 60)),
    );
    Setup {
        model: model(settings),
        language: settings.spoken_language().map(str::to_string),
        microphone: settings.microphone_device_id.clone(),
        skip_silence: settings.skip_silence,
        drop_fillers: settings.drop_fillers,
        words: settings.words.clone(),
        cpu: settings.cpu_only,
    }
}

/// Loads the model ahead of a dictation that is likely to come.
pub fn prepare() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        // The pointer may cross the microphone many times a second.
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.is_some_and(|last| last.elapsed() < Duration::from_secs(2)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let settings = &crate::settings::AppSettings::global().voice;
    if settings.enabled && settings.engine() == Some(super::VoiceBackend::Local) {
        dragent_speech::prepare(&setup(settings));
    }
}

/// Downloads the model unless it is here; true when it is.
pub(super) fn have_model(place: EntityId, model: &'static Model) -> bool {
    match store::state(model) {
        store::State::Ready => return true,
        store::State::Downloading { .. } => {}
        store::State::Missing | store::State::Failed(_) => store::download(model),
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let id = live::downloading(place, model.name, cancel.clone());
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(200));
        if cancel.load(Ordering::Relaxed) {
            return store::cancel(model);
        }
        match store::state(model) {
            store::State::Downloading { done, total } => {
                let percent = (done * 100 / total.max(1)) as u8;
                let shows = live::update(id, |live| {
                    live.phase = Phase::Downloading { model: model.name.to_string(), percent };
                });
                // Another box's dictation shows; the download goes on.
                if !shows {
                    return;
                }
            }
            store::State::Ready => return live::note(place, super::ready_notice(), false),
            store::State::Failed(problem) => {
                return live::note(place, download_notice(&problem), true)
            }
            store::State::Missing => return live::end(id),
        }
    });
    false
}

pub fn download_notice(problem: &store::Problem) -> String {
    use crate::i18n::{translate, translate_fmt};
    match problem {
        store::Problem::Network(_) => translate(
            "voice.model.no-network",
            "The speech model could not be downloaded. Check your internet connection and try again; it goes on where it stopped.",
        ),
        store::Problem::Damaged => translate(
            "voice.model.damaged",
            "The speech model arrived damaged. Try again.",
        ),
        store::Problem::NoSpace => translate(
            "voice.model.no-space",
            "There is not enough free space on this computer for the speech model.",
        ),
        store::Problem::Disk(error) => translate_fmt(
            "voice.model.disk",
            "The speech model could not be saved: {error}",
            &[("error", error)],
        ),
    }
}

pub(super) fn run(settings: &VoiceSettings, controls: &Controls, relay: &Relay) {
    #[cfg(target_os = "macos")]
    if let Err(message) = super::mac::microphone_access() {
        return relay.pass(VoiceEvent::Error(message));
    }
    let control = Control {
        finish: controls.finish.clone(),
        cancel: controls.cancel.clone(),
        held: super::keys::held(),
    };
    let mut tell = |event| match event {
        Event::Listening => relay.pass(VoiceEvent::Live),
        Event::Level(level) => relay.level(level),
        Event::Partial(text) => relay.pass(VoiceEvent::Partial(text)),
        Event::Finishing => relay.pass(VoiceEvent::Finishing),
        Event::Final(text) => {
            if text.is_empty() {
                relay.note(super::heard_nothing_notice(), false);
            }
            relay.pass(VoiceEvent::Final(text));
        }
        Event::Cancelled => relay.pass(VoiceEvent::Final(String::new())),
        Event::Failed(failure) => match failure {
            // The recording is safe: the next press reads it again.
            Failure::Recognizer(error) => {
                log::warn!("[voice] recognizer: {error}");
                relay.note(super::try_again_notice(), true);
                relay.pass(VoiceEvent::Final(String::new()));
            }
            Failure::Busy => relay.pass(VoiceEvent::Error(super::busy_notice())),
            Failure::NoModel => relay.pass(VoiceEvent::Error(super::no_model_notice())),
            Failure::Microphone(problem) => {
                use dragent_speech::capture::Problem;
                relay.pass(VoiceEvent::Error(match problem {
                    Problem::NoMicrophone => super::no_microphone_notice(),
                    Problem::NotAllowed => super::mic_not_allowed_notice(),
                    Problem::Other(error) => super::mic_start_failed_notice(&error),
                }));
            }
        },
    };
    let setup = setup(settings);
    match dragent_speech::kept() {
        Some(kept) => dragent_speech::listen_to_kept(&setup, kept, &control, &mut tell),
        None => dragent_speech::dictate(&setup, &control, &mut tell),
    }
}
