//! Dictation into the app's text boxes.
//!
//! A speech model on this computer does the hearing (`local`): nothing that
//! is said leaves it, and it costs nothing. The system's own speech
//! recognition can be chosen instead on macOS and Windows.
//!
//! A text box calls `start` and gets events with all the text so far; the
//! pill above it (`pill`) shows the level, the time and the way out.

pub mod fold;
pub mod keys;
pub mod live;
#[cfg(not(target_family = "wasm"))]
pub mod local;
#[cfg(target_os = "macos")]
mod mac;
mod notices;
pub mod pill;
#[cfg(windows)]
mod windows;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use warpui::elements::{Element, SavePosition};
use warpui::EntityId;

use crate::settings::voice_settings::VoiceBackend;
use live::{Controls, Phase};
pub use notices::*;

/// Events streamed from an active voice session.
#[derive(Debug, Clone)]
pub enum VoiceEvent {
    /// The microphone is on. Until this arrives the UI must show
    /// "connecting", NOT "recording": the system may still be asking the
    /// person for permission.
    Live,
    /// Everything heard so far — replaces the previous partial.
    Partial(String),
    /// The microphone is off; the last words are being read.
    Finishing,
    /// The whole text, or nothing when it was thrown away; the session is
    /// over after this.
    Final(String),
    /// Recognition failed or was denied; the session is over.
    Error(String),
}

/// UI-facing lifecycle of the mic button. Derived from `VoiceEvent`s:
/// `Connecting` from the moment the user clicks until `Live` arrives, then
/// `Recording` until `Finishing`/`Final`/`Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceUiState {
    #[default]
    Idle,
    Connecting,
    Recording,
    Finishing,
}

impl VoiceUiState {
    /// Something is waited for: a turning circle stands in for the mic.
    pub fn waits(self) -> bool {
        matches!(self, Self::Connecting | Self::Finishing)
    }
}

/// Longest wait for the microphone: the system may be asking the person.
pub const CONNECT_WAIT: Duration = Duration::from_secs(65);

/// Longest wait for the last words. The recognizer watches its own time and
/// the pill can always throw it away; this is only for one that is stuck.
pub fn finish_wait() -> Duration {
    match crate::settings::AppSettings::global().voice.engine() {
        Some(VoiceBackend::System) => Duration::from_secs(6),
        _ => Duration::from_secs(12 * 60),
    }
}

/// A running dictation. Dropped without `stop`, it is thrown away: the
/// microphone is never left open for a text box that is gone.
pub struct VoiceSession {
    controls: Controls,
    stopped: bool,
}

impl VoiceSession {
    /// Stop recording; the last words are still read and arrive as `Final`.
    pub fn stop(mut self) {
        self.stopped = true;
        self.controls.finish.store(true, Ordering::Relaxed);
    }
}

impl Drop for VoiceSession {
    fn drop(&mut self) {
        if !self.stopped {
            self.controls.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// What a finished dictation does with its transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalDisposition {
    /// Insert into the composer right away.
    Insert(String),
    /// Hold for explicit user confirmation first.
    AwaitingConfirm(String),
}

/// Apply the `confirm_before_insert` gate: when confirmation is on, a finished
/// dictation waits for the user instead of being inserted automatically.
pub fn final_disposition(confirm_before_insert: bool, text: String) -> FinalDisposition {
    if confirm_before_insert && !text.trim().is_empty() {
        FinalDisposition::AwaitingConfirm(text)
    } else {
        FinalDisposition::Insert(text)
    }
}

/// Expand the short language tags offered by Settings into recognizer locales.
/// Covers the full supported set (`en es fr de pt-BR ja ko zh-CN zh-TW ru tr`);
/// `it`/`nl` stay as recognizer-only fallbacks (no v1 catalogs, contract §3).
/// Explicit regional tags in existing settings are preserved (`en-GB` → `en-GB`).
pub(crate) fn recognizer_locale(language: &str) -> &str {
    // Match case- and separator-insensitively (`zh_Hant` == `zh-Hant`);
    // passthrough returns the caller's original tag untouched.
    let normalized = language.trim().replace('_', "-");
    let lower = normalized.to_lowercase();
    match lower.as_str() {
        "en" => "en-US",
        "de" => "de-DE",
        "fr" => "fr-FR",
        "es" => "es-ES",
        // Recognizer-only legacy codes (no v1 catalogs): keep working.
        "it" => "it-IT",
        "nl" => "nl-NL",
        "pt" | "pt-br" => "pt-BR",
        "ja" => "ja-JP",
        "ko" => "ko-KR",
        "zh" | "zh-cn" | "zh-hans" | "zh-sg" => "zh-CN",
        "zh-tw" | "zh-hant" | "zh-hk" | "zh-mo" => "zh-TW",
        "ru" => "ru-RU",
        "tr" => "tr-TR",
        _ => language,
    }
}

/// Start dictating into the text box of the view `place`. With no model on
/// this computer yet, its download starts instead and the session ends at
/// once with nothing said; the pill shows the rest.
pub fn start(
    tx: async_channel::Sender<VoiceEvent>,
    place: EntityId,
) -> Result<VoiceSession, String> {
    let settings = crate::settings::AppSettings::global().voice.clone();
    let engine = settings.usable_engine()?;
    let controls = Controls::default();
    #[cfg(not(target_family = "wasm"))]
    if engine == VoiceBackend::Local && !local::have_model(place, local::model(&settings)) {
        let _ = tx.try_send(VoiceEvent::Final(String::new()));
        return Ok(VoiceSession { controls, stopped: true });
    }
    let id = live::begin(place, controls.clone()).ok_or_else(busy_notice)?;
    let relay = Relay {
        tx,
        place,
        id,
        controls: controls.clone(),
        review: settings.confirm_before_insert,
        noted: AtomicBool::new(false),
    };
    log::info!("[voice] dictation start: {engine:?} lang={}", settings.language);
    let run_controls = controls.clone();
    let spawned = std::thread::Builder::new()
        .name("dictation".into())
        .spawn(move || run(engine, &settings, &run_controls, &relay));
    if let Err(error) = spawned {
        live::end(id);
        return Err(spawn_failed_notice(&error.to_string()));
    }
    Ok(VoiceSession { controls, stopped: false })
}

fn run(
    engine: VoiceBackend,
    settings: &crate::settings::VoiceSettings,
    controls: &Controls,
    relay: &Relay,
) {
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match engine {
        #[cfg(not(target_family = "wasm"))]
        VoiceBackend::Local => local::run(settings, controls, relay),
        _ => run_system(settings, controls, relay),
    }));
    if let Err(panic) = ran {
        let detail = panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| {
                crate::i18n::translate("voice.session.unknown-panic", "unknown panic")
            });
        log::error!("[voice] dictation panicked: {detail}");
        relay.pass(VoiceEvent::Error(dictation_crashed_notice(&detail)));
    }
    if !relay.noted.load(Ordering::Relaxed) {
        live::end(relay.id);
    }
}

/// The system's own speech recognition.
fn run_system(settings: &crate::settings::VoiceSettings, controls: &Controls, relay: &Relay) {
    let language = settings.effective_language().to_string();
    let (tx, rx) = async_channel::unbounded();
    // It knows one way to end; what was thrown away is dropped here.
    let stop = Arc::new(AtomicBool::new(false));
    let stop_engine = stop.clone();
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        mac::run_session(tx, stop_engine, &language);
        #[cfg(windows)]
        if let Err(message) = windows::run_session(&tx, stop_engine, &language) {
            let _ = tx.send_blocking(VoiceEvent::Error(message));
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = (stop_engine, language);
            let _ = tx.try_send(VoiceEvent::Error(unsupported_platform_notice()));
        }
    });
    loop {
        if controls.cancel.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            return relay.pass(VoiceEvent::Final(String::new()));
        }
        if controls.finish.load(Ordering::Relaxed) && !stop.swap(true, Ordering::Relaxed) {
            relay.pass(VoiceEvent::Finishing);
        }
        match rx.try_recv() {
            Ok(event) => {
                let over = matches!(event, VoiceEvent::Final(_) | VoiceEvent::Error(_));
                relay.pass(event);
                if over {
                    return;
                }
            }
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(async_channel::TryRecvError::Closed) => {
                return relay.pass(VoiceEvent::Final(String::new()))
            }
        }
    }
}

/// Tells the text box and the pill what happens.
pub(crate) struct Relay {
    tx: async_channel::Sender<VoiceEvent>,
    place: EntityId,
    id: u64,
    controls: Controls,
    /// The words wait for the person's yes, so the pill shows them.
    review: bool,
    /// The pill says something that stays after the dictation.
    noted: AtomicBool,
}

impl Relay {
    pub(crate) fn pass(&self, event: VoiceEvent) {
        match &event {
            VoiceEvent::Live => {
                live::update(self.id, |live| {
                    live.phase = Phase::Listening;
                    live.listening_since = Some(std::time::Instant::now());
                });
            }
            VoiceEvent::Finishing => {
                live::update(self.id, |live| live.phase = Phase::Finishing);
            }
            VoiceEvent::Partial(text) if self.review => {
                let text = text.clone();
                live::update(self.id, |live| live.words = text);
            }
            _ => {}
        }
        // Nobody is left to hear it.
        if self.tx.try_send(event).is_err() {
            self.controls.cancel.store(true, Ordering::Relaxed);
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn level(&self, level: f32) {
        live::update(self.id, |live| {
            live.levels.rotate_left(1);
            live.levels[live::BARS - 1] = level;
        });
    }

    #[cfg(not(target_family = "wasm"))]
    fn note(&self, text: String, failed: bool) {
        self.noted.store(true, Ordering::Relaxed);
        live::note(self.place, text, failed);
    }
}

/// True when this build can dictate (controls mic button visibility).
pub fn supported() -> bool {
    cfg!(any(target_os = "macos", windows)) || local_available()
}

pub fn local_available() -> bool {
    #[cfg(not(target_family = "wasm"))]
    {
        dragent_speech::available()
    }
    #[cfg(target_family = "wasm")]
    {
        false
    }
}

/// The words of a new dictation go after what the text box holds.
pub fn new_fold(existing: String) -> fold::VoiceFold {
    let settings = &crate::settings::AppSettings::global().voice;
    let whole = settings.engine() == Some(VoiceBackend::Local);
    fold::VoiceFold::start_with_confirmation(existing, settings.confirm_before_insert)
        .with_whole_snapshots(whole)
}

fn place_id(place: EntityId) -> String {
    format!("dictation-place-{place}")
}

/// Marks the text box the pill stands above.
pub fn place(place: EntityId, text_box: Box<dyn Element>) -> Box<dyn Element> {
    SavePosition::new(text_box, &place_id(place)).for_single_frame().finish()
}

/// The text box of `place` is drawn in this window.
pub fn on_screen<V: warpui::View>(place: EntityId, ctx: &warpui::ViewContext<V>) -> bool {
    ctx.element_position_by_id(place_id(place)).is_some()
}

/// Loads the model when the pointer comes to the microphone.
pub fn mic(button: Box<dyn Element>) -> Box<dyn Element> {
    warpui::elements::EventHandler::new(button)
        .on_mouse_in(
            |_, _, _| {
                #[cfg(not(target_family = "wasm"))]
                local::prepare();
                warpui::elements::DispatchEventResult::PropagateToParent
            },
            None,
        )
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_gate_holds_non_empty_finals() {
        assert_eq!(
            final_disposition(true, "hello world".into()),
            FinalDisposition::AwaitingConfirm("hello world".into())
        );
        // Empty finals insert (nothing to confirm).
        assert_eq!(
            final_disposition(true, "   ".into()),
            FinalDisposition::Insert("   ".into())
        );
        assert_eq!(
            final_disposition(false, "hello".into()),
            FinalDisposition::Insert("hello".into())
        );
    }

    #[test]
    fn recognizer_locales_expand_short_tags_and_preserve_regions() {
        assert_eq!(recognizer_locale("en"), "en-US");
        assert_eq!(recognizer_locale("zh"), "zh-CN");
        assert_eq!(recognizer_locale("pt"), "pt-BR");
        assert_eq!(recognizer_locale("en-GB"), "en-GB");
    }

    #[test]
    fn recognizer_map_covers_full_supported_set() {
        // supported set (contract §3): every UI locale has STT coverage.
        assert_eq!(recognizer_locale("en"), "en-US");
        assert_eq!(recognizer_locale("es"), "es-ES");
        assert_eq!(recognizer_locale("fr"), "fr-FR");
        assert_eq!(recognizer_locale("de"), "de-DE");
        assert_eq!(recognizer_locale("pt-BR"), "pt-BR");
        assert_eq!(recognizer_locale("ja"), "ja-JP");
        assert_eq!(recognizer_locale("ko"), "ko-KR");
        assert_eq!(recognizer_locale("zh-CN"), "zh-CN");
        assert_eq!(recognizer_locale("zh-TW"), "zh-TW");
        assert_eq!(recognizer_locale("ru"), "ru-RU");
        assert_eq!(recognizer_locale("tr"), "tr-TR");
        // Aliases + separator/case variants resolve to canonical recognizers.
        assert_eq!(recognizer_locale("pt"), "pt-BR");
        assert_eq!(recognizer_locale("zh"), "zh-CN");
        assert_eq!(recognizer_locale("zh-Hant"), "zh-TW");
        assert_eq!(recognizer_locale("zh_HK"), "zh-TW");
        assert_eq!(recognizer_locale("zh-Hans"), "zh-CN");
        // Recognizer-only legacy codes keep working (no v1 catalogs).
        assert_eq!(recognizer_locale("it"), "it-IT");
        assert_eq!(recognizer_locale("nl"), "nl-NL");
        // Explicit regional tags are preserved, never coerced.
        assert_eq!(recognizer_locale("en-GB"), "en-GB");
        assert_eq!(recognizer_locale("en-AU"), "en-AU");
    }

    #[test]
    fn mic_labels_fall_back_to_english_without_catalog() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_active_locale_for_test("en");
        assert_eq!(mic_state_label(VoiceUiState::Connecting), "Connecting…");
        assert_eq!(mic_state_label(VoiceUiState::Recording), "Recording…");
        assert_eq!(dictation_failed_title(), "Dictation failed");
        assert_eq!(mic_state_label(VoiceUiState::Finishing), "Finishing…");
        assert_eq!(voice_stopped_notice(), "Voice input stopped.");
        assert_eq!(dictating_notice("hello"), "Dictating: hello");
        assert!(review_notice("hello").contains("hello"));
        crate::i18n::set_active_locale_for_test("en");
    }
}
