//! Voice settings.
//!
//! Pure serde models shared by persistence (`AppSettings`), the settings UI
//! and the voice pipeline's gate. No UI or OS dependencies — unit-testable.

use serde::{Deserialize, Serialize};

/// What the dictation shortcut does while it is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PressMode {
    /// A tap starts and stops; holding dictates until it is let go.
    #[default]
    Auto,
    /// Dictate only while held.
    Hold,
    /// Press to start, press to stop.
    Toggle,
}

impl PressMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Hold, Self::Toggle];

    pub fn label(self) -> String {
        use crate::i18n::translate;
        match self {
            Self::Auto => translate("settings.voice.press-auto", "Tap or hold"),
            Self::Hold => translate("settings.voice.press-hold", "Hold to talk"),
            Self::Toggle => translate("settings.voice.press-toggle", "Tap to start and stop"),
        }
    }
}

fn default_unload() -> u32 {
    5
}

fn default_true() -> bool {
    true
}

fn default_language() -> String {
    "en".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSettings {
    /// Master switch for voice input. On by default: dictation was always
    /// available before this switch existed.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Empty = the best speech model for the language, a model's id = that
    /// one, "os-default" = the system's speech recognition. Anything else is
    /// left from older versions and counts as empty.
    #[serde(default)]
    pub stt_model: String,
    /// BCP-47 language that is spoken; "system" follows the computer's,
    /// "auto" lets the model find out.
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub press: PressMode,
    /// When true, a finished dictation waits for explicit user confirmation
    /// instead of being inserted into the composer automatically.
    #[serde(default)]
    pub confirm_before_insert: bool,
    /// The chosen microphone; the system's own while it is not plugged in.
    #[serde(default)]
    pub microphone_device_id: Option<String>,
    #[serde(default)]
    pub microphone_label: Option<String>,
    /// Keep silence from the model, which may hear words in it.
    #[serde(default = "default_true")]
    pub skip_silence: bool,
    /// Leave out "um" and the like.
    #[serde(default = "default_true")]
    pub drop_fillers: bool,
    /// The person's own words and names.
    #[serde(default)]
    pub words: Vec<Word>,
    /// Keep speech recognition off the graphics chip.
    #[serde(default)]
    pub cpu_only: bool,
    /// Minutes an unused model stays in memory; 0 = until the app closes.
    #[serde(default = "default_unload")]
    pub unload_after_minutes: u32,
}

/// A word the person taught, and how it is heard instead.
#[cfg(not(target_family = "wasm"))]
pub use dragent_speech::text::Word;
#[cfg(target_family = "wasm")]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word: String,
    #[serde(default)]
    pub heard_as: Vec<String>,
}

pub const MAX_WORDS: usize = 100;

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            stt_model: String::new(),
            language: default_language(),
            press: PressMode::Auto,
            confirm_before_insert: false,
            microphone_device_id: None,
            microphone_label: None,
            skip_silence: true,
            drop_fillers: true,
            words: Vec::new(),
            cpu_only: false,
            unload_after_minutes: default_unload(),
        }
    }
}

/// What does the hearing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceBackend {
    /// A speech model on this computer.
    Local,
    /// The system's own speech recognition.
    System,
}

impl VoiceSettings {
    /// The engine a dictation would use here, if there is one.
    pub fn engine(&self) -> Option<VoiceBackend> {
        self.engine_of(crate::voice::local_available(), cfg!(any(target_os = "macos", windows)))
    }

    fn engine_of(&self, local: bool, system: bool) -> Option<VoiceBackend> {
        let wants_system = self.stt_model.trim() == "os-default";
        match (local, system) {
            (_, true) if wants_system || !local => Some(VoiceBackend::System),
            (true, _) => Some(VoiceBackend::Local),
            _ => None,
        }
    }

    /// The engine for a dictation that starts now, or why there is none.
    pub fn usable_engine(&self) -> Result<VoiceBackend, String> {
        if !self.enabled {
            return Err(crate::i18n::translate(
                "settings.voice-state.voice-input-is-disabled-enable-it-in-settings-vo",
                "Voice input is disabled. Enable it in Settings → Voice.",
            ));
        }
        self.engine().ok_or_else(|| {
            crate::i18n::translate(
                "settings.voice-state.voice-input-is-not-yet-supported-on-this-platfor",
                "Voice input is not yet supported on this platform.",
            )
        })
    }

    /// The language for the speech model; `None` when it is to find out.
    pub fn spoken_language(&self) -> Option<&str> {
        (!self.language.trim().eq_ignore_ascii_case("auto")).then(|| self.effective_language())
    }

    /// Effective language tag sent to the backend (falls back to "en").
    /// `"system"`/`"auto"`/empty follows the OS locale (contract §6); legacy short
    /// tags migrate to canonical BCP-47 (`pt`→`pt-BR`, `zh`→`zh-CN`);
    /// explicit regional tags (`en-GB`) and recognizer-only codes (`it`,
    /// `nl`) pass through untouched for `recognizer_locale`.
    pub fn effective_language(&self) -> &str {
        let trimmed = self.language.trim();
        if trimmed.is_empty() || ["system", "auto"].iter().any(|tag| trimmed.eq_ignore_ascii_case(tag)) {
            let tags = crate::i18n::os_locale_tags();
            let refs: Vec<&str> = tags.iter().map(String::as_str).collect();
            return crate::i18n::resolve_locale(&refs);
        }
        // Canonicalize known aliases/short tags; preserve explicit regions.
        if let Some(canonical) = crate::i18n::alias_for(trimmed) {
            return canonical;
        }
        if crate::i18n::is_supported(trimmed) {
            return crate::i18n::resolve_locale(&[trimmed]);
        }
        // `es-MX` → `es` for UI-style region tags, but keep explicit
        // recognizer tags (`en-GB`) as-is: they already carry a region.
        let lower = trimmed.to_lowercase().replace('_', "-");
        if lower.contains('-') {
            return trimmed;
        }
        if crate::i18n::normalize_locale(trimmed).is_some() {
            // Known short tag without a region: return the canonical key.
            return crate::i18n::resolve_locale(&[trimmed]);
        }
        if trimmed.is_empty() {
            crate::i18n::DEFAULT_LOCALE
        } else {
            trimmed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_older_versions_saved_still_reads() {
        assert_eq!(
            serde_json::from_str::<VoiceSettings>("{}").unwrap(),
            VoiceSettings::default()
        );
        let old: VoiceSettings = serde_json::from_str(
            r#"{"enabled":true,"stt_model":"nova-2","models_dir":"/m","language":"de",
                "dictation_mode":"push_to_talk","user_models":["x"]}"#,
        )
        .unwrap();
        assert_eq!((old.language.as_str(), old.press), ("de", PressMode::Auto));
        assert_eq!(old.engine_of(true, true), Some(VoiceBackend::Local));
    }

    #[test]
    fn round_trip_json() {
        let v = VoiceSettings {
            stt_model: "whisper-small".into(),
            language: "de".into(),
            press: PressMode::Hold,
            microphone_device_id: Some("mic-1".into()),
            microphone_label: Some("Built-in".into()),
            words: vec![Word { word: "Dragent".into(), heard_as: vec!["dragon".into()] }],
            unload_after_minutes: 0,
            ..Default::default()
        };
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(v, serde_json::from_str(&json).unwrap());
    }

    #[test]
    fn the_engine_is_one_that_is_there() {
        let mut v = VoiceSettings::default();
        assert_eq!(v.engine_of(true, false), Some(VoiceBackend::Local));
        assert_eq!(v.engine_of(false, true), Some(VoiceBackend::System));
        assert_eq!(v.engine_of(false, false), None);
        v.stt_model = "os-default".into();
        assert_eq!(v.engine_of(true, true), Some(VoiceBackend::System));
        assert_eq!(v.engine_of(true, false), Some(VoiceBackend::Local));
        v.enabled = false;
        assert!(v.usable_engine().is_err());
    }

    #[test]
    fn the_spoken_language_may_be_left_to_the_model() {
        let mut v = VoiceSettings::default();
        assert_eq!(v.spoken_language(), Some("en"));
        v.language = "  ".into();
        assert_eq!(v.effective_language(), "en");
        v.language = "auto".into();
        assert_eq!(v.spoken_language(), None);
        v.language = "fr".into();
        assert_eq!(v.spoken_language(), Some("fr"));
    }
}
