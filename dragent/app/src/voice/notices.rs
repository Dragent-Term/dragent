//! Everything dictation says to the person.

use super::VoiceUiState;

/// Stable catalog IDs for the migrated high-visibility voice strings.
/// English fallbacks are the current UI copy (the bundled `en` catalog).
pub mod ids {
    pub const MIC_IDLE: &str = "voice.mic.idle";
    pub const MIC_CONNECTING: &str = "voice.mic.connecting";
    pub const MIC_RECORDING: &str = "voice.mic.recording";
    pub const MIC_STOPPED: &str = "voice.mic.stopped";
    pub const MIC_DICTATING: &str = "voice.mic.dictating";
    pub const DICTATION_READY: &str = "voice.dictation.ready";
    pub const DICTATION_FAILED_TITLE: &str = "voice.dictation.failed-title";
    pub const DICTATION_CRASHED: &str = "voice.dictation.crashed";
    pub const DICTATION_SPAWN_FAILED: &str = "voice.dictation.spawn-failed";
    pub const DICTATION_UNSUPPORTED_PLATFORM: &str = "voice.dictation.unsupported-platform";
    pub const DICTATION_NEVER_CONNECTED: &str = "voice.dictation.never-connected";
    pub const PERMISSION_MIC_DENIED: &str = "voice.permission.mic-off";
    pub const PERMISSION_NO_MIC: &str = "voice.permission.no-mic";
    pub const PERMISSION_MIC_TIMEOUT: &str = "voice.permission.mic-timeout";
    pub const PERMISSION_SPEECH_DENIED: &str = "voice.permission.speech-denied";
    pub const PERMISSION_SPEECH_TIMEOUT: &str = "voice.permission.speech-timeout";
    pub const ENGINE_UNSUPPORTED_LANGUAGE: &str = "voice.engine.unsupported-language";
    pub const ENGINE_TEMP_UNAVAILABLE: &str = "voice.engine.temporarily-unavailable";
    pub const ENGINE_MIC_START_FAILED: &str = "voice.engine.mic-start-failed";
    pub const WINDOWS_PRIVACY_POLICY: &str = "voice.windows.privacy-policy";
    pub const WINDOWS_RECOGNITION_FAILED: &str = "voice.windows.recognition-failed";
    pub const WINDOWS_MIC_DENIED: &str = "voice.windows.mic-denied";
    pub const WINDOWS_UNSUPPORTED_LANGUAGE: &str = "voice.windows.unsupported-language";
}

pub(crate) fn review_notice(text: &str) -> String {
    crate::i18n::translate_fmt(
        ids::DICTATION_READY,
        "Dictation ready: “{text}” — click the microphone to insert it.",
        &[("text", text)],
    )
}

/// Localized mic-button state label (`Connecting…` / `Recording…`).
/// Used for tooltips/a11y and any textual mic state (icons stay visual).
pub fn mic_state_label(state: VoiceUiState) -> String {
    match state {
        VoiceUiState::Idle => crate::i18n::translate(ids::MIC_IDLE, "Dictate"),
        VoiceUiState::Connecting => crate::i18n::translate(ids::MIC_CONNECTING, "Connecting…"),
        VoiceUiState::Recording => crate::i18n::translate(ids::MIC_RECORDING, "Recording…"),
        VoiceUiState::Finishing => crate::i18n::translate("voice.pill.finishing", "Finishing…"),
    }
}

/// Localized notice when the engine thread panics mid-dictation.
pub(crate) fn dictation_crashed_notice(detail: &str) -> String {
    crate::i18n::translate_fmt(
        ids::DICTATION_CRASHED,
        "Dictation crashed: {detail}",
        &[("detail", detail)],
    )
}

/// Localized spawn failure (`could not spawn voice thread: {error}`).
pub(crate) fn spawn_failed_notice(error: &str) -> String {
    crate::i18n::translate_fmt(
        ids::DICTATION_SPAWN_FAILED,
        "could not spawn voice thread: {error}",
        &[("error", error)],
    )
}

/// Localized unsupported-platform error.
pub(crate) fn unsupported_platform_notice() -> String {
    crate::i18n::translate(
        ids::DICTATION_UNSUPPORTED_PLATFORM,
        "Voice input is not yet supported on this platform.",
    )
}

/// Localized no-microphone error.
pub(crate) fn no_microphone_notice() -> String {
    crate::i18n::translate(
        ids::PERMISSION_NO_MIC,
        "No microphone available on this system.",
    )
}

/// Localized microphone-permission timeout.
pub(crate) fn mic_permission_timeout_notice() -> String {
    crate::i18n::translate(
        ids::PERMISSION_MIC_TIMEOUT,
        "Timed out waiting for microphone permission.",
    )
}

/// Localized speech-permission denial.
pub(crate) fn speech_permission_denied_notice() -> String {
    crate::i18n::translate(
        ids::PERMISSION_SPEECH_DENIED,
        "Speech recognition permission denied. Open System Settings → Privacy & Security → Microphone and Speech Recognition, then enable Dragent for both.",
    )
}

/// Localized speech-permission timeout.
pub(crate) fn speech_permission_timeout_notice() -> String {
    crate::i18n::translate(
        ids::PERMISSION_SPEECH_TIMEOUT,
        "Timed out waiting for speech permission.",
    )
}

/// Localized unsupported-language error (`System speech does not support …`).
pub(crate) fn unsupported_language_notice(language: &str) -> String {
    crate::i18n::translate_fmt(
        ids::ENGINE_UNSUPPORTED_LANGUAGE,
        "System speech does not support '{language}'. Choose another language in Settings → Voice.",
        &[("language", language)],
    )
}

/// Localized transient engine error.
pub(crate) fn engine_unavailable_notice() -> String {
    crate::i18n::translate(
        ids::ENGINE_TEMP_UNAVAILABLE,
        "Speech recognition is temporarily unavailable.",
    )
}

/// Localized microphone-start failure.
pub(crate) fn mic_start_failed_notice(detail: &str) -> String {
    crate::i18n::translate_fmt(
        ids::ENGINE_MIC_START_FAILED,
        "Could not start microphone: {detail}. Check System Settings → Privacy & Security → Microphone.",
        &[("detail", detail)],
    )
}

/// Localized Windows privacy-policy error.
pub(crate) fn windows_privacy_policy_notice() -> String {
    crate::i18n::translate(
        ids::WINDOWS_PRIVACY_POLICY,
        "Windows needs you to accept the speech privacy policy before dictation can run. We opened Settings → Privacy & security → Speech — turn on \"Online speech recognition\", then click the mic again.",
    )
}

/// Localized Windows recognition failure.
pub(crate) fn windows_recognition_failed_notice(detail: &str) -> String {
    crate::i18n::translate_fmt(
        ids::WINDOWS_RECOGNITION_FAILED,
        "Speech recognition failed: {detail}. Check Settings → Privacy & security → Speech (online speech recognition) and Microphone access (under 'Let desktop apps access your microphone').",
        &[("detail", detail)],
    )
}

/// Localized Windows microphone-denied error.
pub(crate) fn windows_mic_denied_notice() -> String {
    crate::i18n::translate(
        ids::WINDOWS_MIC_DENIED,
        "Microphone access is turned off for desktop apps. We opened Settings → Privacy & security → Microphone — scroll down and turn on \"Let desktop apps access your microphone\", then click the mic again.",
    )
}

/// Localized Windows unsupported-language error.
pub(crate) fn windows_unsupported_language_notice(language: &str) -> String {
    crate::i18n::translate_fmt(
        ids::WINDOWS_UNSUPPORTED_LANGUAGE,
        "Windows speech is unavailable for '{language}'. Install speech support in Settings → Time & language → Speech, or choose another language in Dragent Settings → Voice.",
        &[("language", language)],
    )
}

/// Localized toast title for dictation failures.
pub fn dictation_failed_title() -> String {
    crate::i18n::translate(ids::DICTATION_FAILED_TITLE, "Dictation failed")
}

/// Localized inline notice when a session ends without capture.
pub fn voice_stopped_notice() -> String {
    crate::i18n::translate(ids::MIC_STOPPED, "Voice input stopped.")
}

/// Localized partial-dictation notice (`Dictating: {snapshot}`).
pub fn dictating_notice(snapshot: &str) -> String {
    crate::i18n::translate_fmt(
        ids::MIC_DICTATING,
        "Dictating: {snapshot}",
        &[("snapshot", snapshot)],
    )
}

/// Localized never-connected error (the microphone never came on).
pub(crate) fn never_connected_notice() -> String {
    crate::i18n::translate(
        ids::DICTATION_NEVER_CONNECTED,
        "The microphone did not start. Check that Dragent may use it in your computer's privacy settings, then try again.",
    )
}

pub(crate) fn mic_not_allowed_notice() -> String {
    crate::i18n::translate(
        ids::PERMISSION_MIC_DENIED,
        "Dragent may not use the microphone. Turn it on for Dragent under Microphone in your computer's privacy settings, then try again.",
    )
}

pub(crate) fn busy_notice() -> String {
    crate::i18n::translate(
        "voice.dictation.busy",
        "Dictation is already running in another text box. Finish it first.",
    )
}

pub(crate) fn no_model_notice() -> String {
    crate::i18n::translate(
        "voice.model.missing",
        "The speech model is not on this computer. Press the microphone to download it.",
    )
}

pub(crate) fn ready_notice() -> String {
    crate::i18n::translate(
        "voice.model.ready",
        "Dictation is ready. Press the microphone and speak.",
    )
}

pub(crate) fn heard_nothing_notice() -> String {
    crate::i18n::translate("voice.pill.heard-nothing", "No speech heard")
}

pub(crate) fn try_again_notice() -> String {
    crate::i18n::translate(
        "voice.pill.try-again",
        "Your words could not be read, but the recording is kept. Press the microphone to try again.",
    )
}
