//! The speech models a person can choose from.

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub maker: &'static str,
    pub license: &'static str,
    /// Two-letter codes, best first; empty when there are about a hundred.
    pub languages: &'static [&'static str],
    /// Words are written while the person speaks, not only at pauses.
    pub live: bool,
    pub size: u64,
    repo: &'static str,
    revision: &'static str,
    file: &'static str,
    pub(crate) sha256: &'static str,
}

impl Model {
    pub(crate) fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.file
        )
    }

    /// Where the model is described, for credit and its licence.
    pub fn page(&self) -> String {
        format!("https://huggingface.co/{}", self.repo)
    }

    /// Named after the exact contents, so an updated model is a new file.
    pub(crate) fn file_name(&self) -> String {
        format!("{}-{}.gguf", self.id, &self.sha256[..12])
    }

    pub fn speaks(&self, language: &str) -> bool {
        self.languages.is_empty() || self.languages.contains(&base(language))
    }
}

/// `pt` of `pt-BR`.
pub fn base(language: &str) -> &str {
    language.split(['-', '_']).next().unwrap_or(language)
}

const EUROPEAN: &[&str] = &[
    "en", "de", "es", "fr", "it", "pt", "nl", "pl", "ru", "uk", "bg", "hr", "cs", "da", "et", "fi",
    "el", "hu", "lv", "lt", "mt", "ro", "sk", "sl", "sv",
];

pub static MODELS: &[Model] = &[
    Model {
        id: "parakeet-unified-en",
        name: "Parakeet Unified",
        maker: "NVIDIA",
        license: "CC-BY-4.0",
        languages: &["en"],
        live: true,
        size: 731_357_568,
        repo: "handy-computer/parakeet-unified-en-0.6b-gguf",
        revision: "7e948f21b7bdbac698d3318db9d350f1096f3b6c",
        file: "parakeet-unified-en-0.6b-Q8_0.gguf",
        sha256: "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
    },
    Model {
        id: "parakeet-v3",
        name: "Parakeet v3",
        maker: "NVIDIA",
        license: "CC-BY-4.0",
        languages: EUROPEAN,
        live: false,
        size: 739_508_576,
        repo: "handy-computer/parakeet-tdt-0.6b-v3-gguf",
        revision: "85ac09ea12fc4b1112fa76810059364bc6adc9de",
        file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
        sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
    },
    Model {
        id: "nemotron-streaming",
        name: "Nemotron Streaming 3.5",
        maker: "NVIDIA",
        license: "OpenMDW-1.1",
        languages: &[
            "en", "es", "fr", "it", "pt", "nl", "de", "tr", "ru", "ar", "hi", "ja", "ko", "vi",
            "uk", "pl", "sv", "cs", "nb", "da", "bg", "fi", "hr", "sk", "zh", "hu", "ro", "et",
        ],
        live: true,
        size: 751_094_240,
        repo: "handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf",
        revision: "6d44e540bc31b0de1dbe174a3cea87f53a7f22fb",
        file: "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        sha256: "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c",
    },
    Model {
        id: "sensevoice-small",
        name: "SenseVoice Small",
        maker: "FunAudioLLM",
        license: "FunASR Model License",
        languages: &["zh", "yue", "ja", "ko", "en"],
        live: false,
        size: 252_684_608,
        repo: "handy-computer/SenseVoiceSmall-gguf",
        revision: "4a08b8e900b38a977e32eb08d5d0697d6e72ba04",
        file: "SenseVoiceSmall-Q8_0.gguf",
        sha256: "6c759ee4c9748c9b3f7a5a60ca74f0f7e685fb9d45d1378fce7cfd62f59adf29",
    },
    Model {
        id: "whisper-turbo",
        name: "Whisper Large v3 Turbo",
        maker: "OpenAI",
        license: "Apache-2.0",
        languages: &[],
        live: false,
        size: 886_381_760,
        repo: "handy-computer/whisper-large-v3-turbo-gguf",
        revision: "5eaf945c7978e564bae5b28a5b1639dd93c2bfb1",
        file: "whisper-large-v3-turbo-Q8_0.gguf",
        sha256: "b2e30cc286bc9f3aba4db9099fc7403543497c05ce7100d0d83091ddfd25a183",
    },
    Model {
        id: "whisper-small",
        name: "Whisper Small",
        maker: "OpenAI",
        license: "Apache-2.0",
        languages: &[],
        live: false,
        size: 269_751_136,
        repo: "handy-computer/whisper-small-gguf",
        revision: "c0214bd34be9296695486f838e0142f900803159",
        file: "whisper-small-Q8_0.gguf",
        sha256: "9b9c8811bbcc82a7766f0fb0925614bdacb0923b2cc630daeac17108b655b860",
    },
    Model {
        id: "parakeet-110m",
        name: "Parakeet 110M",
        maker: "NVIDIA",
        license: "CC-BY-4.0",
        languages: &["en"],
        live: false,
        size: 135_373_280,
        repo: "handy-computer/parakeet-tdt_ctc-110m-gguf",
        revision: "9d66d34f9e1594075c5dd72c90c0f4c321b29f21",
        file: "parakeet-tdt_ctc-110m-Q8_0.gguf",
        sha256: "7dd44c74a331d788a4e5f8b16913b3feb29ced22cf5613aad0e0f6cd30516296",
    },
    Model {
        id: "whisper-tiny",
        name: "Whisper Tiny",
        maker: "OpenAI",
        license: "Apache-2.0",
        languages: &[],
        live: false,
        size: 45_981_088,
        repo: "handy-computer/whisper-tiny-gguf",
        revision: "6687f30c99641ee265df421e582354adbc8848fc",
        file: "whisper-tiny-Q8_0.gguf",
        sha256: "325b9c7997cd1eff81ef709d55766565e71be696130cc3a3d444713798706834",
    },
];

/// Tells speech from silence. Comes along with the first model.
pub(crate) static SILENCE: Model = Model {
    id: "silero-vad",
    name: "Silero VAD",
    maker: "Silero",
    license: "MIT",
    languages: &[],
    live: true,
    size: 1_241_056,
    repo: "handy-computer/silero-vad-v6.2-gguf",
    revision: "97bbd75179f535e4708bccdf61e9278b8b60dfc7",
    file: "silero-vad-v6.2-F32.gguf",
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
};

pub fn find(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.id == id)
}

/// The model for someone who chose none. `None`: any language.
pub fn recommended(language: Option<&str>) -> &'static Model {
    let id = match language.map(base) {
        Some("en") => "parakeet-unified-en",
        Some("zh" | "yue" | "ja" | "ko") => "sensevoice-small",
        Some(code) if EUROPEAN.contains(&code) => "parakeet-v3",
        Some(code) if find("nemotron-streaming").is_some_and(|m| m.speaks(code)) => {
            "nemotron-streaming"
        }
        Some(_) => "whisper-turbo",
        None => "parakeet-v3",
    };
    find(id).unwrap_or(&MODELS[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_gets_a_model_that_speaks_it() {
        for language in ["en", "en-GB", "es", "fr", "de", "pt-BR", "ja", "ko", "zh-CN", "zh_TW", "ru", "tr", "sw"] {
            assert!(recommended(Some(language)).speaks(language), "{language}");
        }
        assert_eq!(recommended(Some("tr")).id, "nemotron-streaming");
    }

    #[test]
    fn models_are_told_apart_and_checked() {
        for (at, model) in MODELS.iter().enumerate() {
            assert_eq!(model.sha256.len(), 64);
            assert!(model.url().starts_with("https://"));
            assert!(MODELS[at + 1..].iter().all(|other| other.id != model.id));
        }
    }
}
