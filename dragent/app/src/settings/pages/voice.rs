//! Settings → Voice: dictation, the microphone, the speech model that hears
//! and the person's own words.

use warpui::elements::{ClippedScrollStateHandle, CrossAxisAlignment, Element, Flex, MainAxisSize, ParentElement};
use warpui::{ReadView, UpdateView, ViewContext, ViewHandle};

use super::super::action::{SettingsAction, SettingsSection};
use super::super::settings_view::SettingsView;
use super::super::voice_settings::{PressMode, VoiceBackend, Word, MAX_WORDS};
use super::super::widgets::{
    card_rows, first_group_label, group_label, page_header, row_field, secondary_button, select_control,
    select_control_with_scroll, setting_row, status_badge, toggle_row, SelectItem,
};
use super::super::SettingsEvent;
use crate::i18n::{translate, translate_fmt};
use crate::theme::Theme;
use crate::workspace::{InputEditor, InputMode};

/// What can be spoken, in native names; the stored value is the BCP-47 tag.
const LANGUAGES: &[(&str, &str)] = &[
    ("System", "system"),
    ("Detect", "auto"),
    ("English", "en"),
    ("Español", "es"),
    ("Français", "fr"),
    ("Deutsch", "de"),
    ("Italiano", "it"),
    ("Nederlands", "nl"),
    ("Português (Brasil)", "pt-BR"),
    ("日本語", "ja"),
    ("한국어", "ko"),
    ("中文（简体）", "zh-CN"),
    ("繁體中文（台灣）", "zh-TW"),
    ("Русский", "ru"),
    ("Українська", "uk"),
    ("Türkçe", "tr"),
    ("Polski", "pl"),
    ("Čeština", "cs"),
    ("Slovenčina", "sk"),
    ("Magyar", "hu"),
    ("Română", "ro"),
    ("Български", "bg"),
    ("Hrvatski", "hr"),
    ("Ελληνικά", "el"),
    ("Svenska", "sv"),
    ("Dansk", "da"),
    ("Norsk", "nb"),
    ("Suomi", "fi"),
    ("العربية", "ar"),
    ("हिन्दी", "hi"),
    ("Tiếng Việt", "vi"),
];

/// Minutes; 0 = until the app closes.
#[cfg(not(target_family = "wasm"))]
const UNLOAD_AFTER: [u32; 4] = [5, 15, 60, 0];

const LANGUAGE_MENU: &str = "voice_lang";
const PRESS_MENU: &str = "voice_press";
const MICROPHONE_MENU: &str = "voice_mic";
#[cfg(not(target_family = "wasm"))]
const UNLOAD_MENU: &str = "voice_unload";

#[derive(Clone, Debug)]
pub enum VoiceAct {
    ToggleEnabled,
    ToggleConfirm,
    ToggleSkipSilence,
    ToggleDropFillers,
    ToggleGraphics,
    Press(PressMode),
    Language(String),
    /// `None` = the system's own choice. Id and name.
    Microphone(Option<(String, String)>),
    UnloadAfter(u32),
    /// Hear with this model, downloading it first when it is not here.
    Use(&'static str),
    UseSystem,
    CancelDownload(&'static str),
    Delete(&'static str),
    ModelPage(&'static str),
    AddWord,
    RemoveWord(usize),
}

/// What the page keeps besides the settings.
pub struct VoicePage {
    word: Option<ViewHandle<InputEditor>>,
    heard_as: Option<ViewHandle<InputEditor>>,
    /// Id and name of every microphone that is plugged in.
    pub(crate) microphones: Vec<(String, String)>,
    watching: bool,
    language_scroll: ClippedScrollStateHandle,
}

impl Default for VoicePage {
    fn default() -> Self {
        Self {
            word: None,
            heard_as: None,
            microphones: Vec::new(),
            watching: false,
            language_scroll: ClippedScrollStateHandle::new(),
        }
    }
}

fn act(act: VoiceAct) -> SettingsAction {
    SettingsAction::Voice(act)
}

fn language_label(label: &str, tag: &str) -> String {
    match tag {
        "system" => translate("settings.voice.system", "System"),
        "auto" => translate("settings.voice.language-detect", "Detect while I speak"),
        _ => label.to_string(),
    }
}

/// `one, two` as the ways a word is heard.
fn heard_as(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        if !all.iter().any(|one| one.eq_ignore_ascii_case(part)) {
            all.push(part.to_string());
        }
    }
    all
}

/// Adds `word`, or replaces how it is heard when it is there already.
fn add_word(words: &mut Vec<Word>, word: &str, heard: Vec<String>) -> bool {
    let word = word.trim();
    if word.is_empty() {
        return false;
    }
    if let Some(known) = words.iter_mut().find(|known| known.word == word) {
        known.heard_as = heard;
        return true;
    }
    if words.len() >= MAX_WORDS {
        return false;
    }
    words.push(Word { word: word.to_string(), heard_as: heard });
    true
}

pub fn render_voice(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    if !crate::voice::supported() {
        return page_header(
            theme,
            ui,
            &translate("settings.voice.title-unsupported", "Voice"),
            &translate(
                "settings.voice.unsupported-subtitle",
                "Voice input is available on macOS and Windows.",
            ),
        );
    }
    let mut page = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui,
            &translate("settings.voice.title", "Voice"),
            &translate(
                "settings.voice.subtitle",
                "Dictate into the terminal, chats and messages. The microphone is on only while you dictate.",
            ),
        ))
        .with_child(first_group_label(theme, ui, &translate("settings.voice.dictation", "Dictation")))
        .with_child(card_rows(theme, dictation_rows(view, theme)));
    #[cfg(not(target_family = "wasm"))]
    if crate::voice::local_available() {
        page = page
            .with_child(group_label(theme, ui, &translate("settings.voice.models", "Speech model")))
            .with_child(card_rows(theme, model_rows(view, theme)))
            .with_child(group_label(theme, ui, &translate("settings.voice.words", "Your words")))
            .with_child(card_rows(theme, word_rows(view, theme)))
            .with_child(group_label(theme, ui, &translate("settings.voice.performance", "Performance")))
            .with_child(card_rows(theme, performance_rows(view, theme)));
    }
    page.finish()
}

fn select(
    view: &SettingsView,
    theme: &Theme,
    menu: &str,
    now: &str,
    width: f32,
    choices: Vec<(String, bool, VoiceAct)>,
) -> Box<dyn Element> {
    let items = choices
        .into_iter()
        .enumerate()
        .map(|(at, (label, selected, choice))| SelectItem {
            label,
            selected,
            enabled: true,
            hover: view.hover(&format!("{menu}_{at}")),
            action: act(choice),
        })
        .collect();
    let (button, open) = (view.hover(&format!("{menu}_btn")), view.picker_open(menu));
    let toggle = SettingsAction::TogglePicker(menu.into());
    if menu == LANGUAGE_MENU {
        let scroll = view.voice_page.language_scroll.clone();
        return select_control_with_scroll(
            theme, view.ui_font, view.view_id, button, now, width, open, toggle, items, Some(scroll),
        );
    }
    select_control(theme, view.ui_font, view.view_id, button, now, width, open, toggle, items)
}

fn switch(
    view: &SettingsView,
    theme: &Theme,
    key: &str,
    (label, desc): (String, String),
    on: bool,
    action: VoiceAct,
) -> Box<dyn Element> {
    toggle_row(theme, view.ui_font, view.view_id, view.hover(key), &label, Some(&desc), on, act(action))
}

fn dictation_rows(view: &SettingsView, theme: &Theme) -> Vec<Box<dyn Element>> {
    let ui = view.ui_font;
    let voice = &view.app_settings.voice;
    let local = voice.engine() == Some(VoiceBackend::Local);
    let mut rows = vec![switch(
        view,
        theme,
        "voice_enabled",
        (
            translate("settings.voice.voice-input", "Voice input"),
            translate(
                "settings.voice.voice-input-desc",
                "Click the microphone to start dictating. Click again to stop.",
            ),
        ),
        voice.enabled,
        VoiceAct::ToggleEnabled,
    )];
    rows.push(setting_row(
        theme,
        ui,
        &translate("settings.voice.shortcut", "Shortcut"),
        Some(&match crate::workspace::shortcut_label("dictate") {
            keys if !keys.is_empty() => translate_fmt(
                "settings.voice.shortcut-desc",
                "{keys} dictates into the box you are in. Change the keys under Keyboard.",
                &[("keys", &keys)],
            ),
            _ => translate("settings.voice.shortcut-none", "Give Dictate its keys under Keyboard."),
        }),
        select(
            view,
            theme,
            PRESS_MENU,
            &voice.press.label(),
            200.0,
            PressMode::ALL.map(|mode| (mode.label(), voice.press == mode, VoiceAct::Press(mode))).into(),
        ),
    ));

    let stored = voice.language.trim();
    let stored = if stored.is_empty() { "system" } else { stored };
    let tag = crate::i18n::alias_for(stored).unwrap_or(stored);
    let now = LANGUAGES
        .iter()
        .find(|(_, one)| *one == tag)
        .map(|(label, tag)| language_label(label, tag))
        .unwrap_or_else(|| voice.effective_language().to_string());
    rows.push(setting_row(
        theme,
        ui,
        &translate("settings.voice.language", "Language"),
        Some(&translate("settings.voice.language-desc", "The language you speak.")),
        select(
            view,
            theme,
            LANGUAGE_MENU,
            &now,
            200.0,
            LANGUAGES
                .iter()
                .map(|(label, one)| (language_label(label, one), *one == tag, VoiceAct::Language(one.to_string())))
                .collect(),
        ),
    ));

    let system_microphone = translate("settings.voice.mic-system-default", "System default");
    if local {
        let chosen = voice.microphone_device_id.as_deref();
        let there = &view.voice_page.microphones;
        let plugged_in = chosen.is_none_or(|id| there.is_empty() || there.iter().any(|(one, _)| one == id));
        let now = match (&voice.microphone_label, chosen) {
            (Some(name), Some(_)) => name.clone(),
            _ => system_microphone.clone(),
        };
        let mut choices = vec![(system_microphone, chosen.is_none(), VoiceAct::Microphone(None))];
        choices.extend(there.iter().map(|(id, name)| {
            (name.clone(), chosen == Some(id), VoiceAct::Microphone(Some((id.clone(), name.clone()))))
        }));
        let desc = if plugged_in {
            translate("settings.voice.microphone-choose", "The microphone that is listened to.")
        } else {
            translate(
                "settings.voice.microphone-away",
                "It is not plugged in now, so your computer’s own microphone is used.",
            )
        };
        let label = translate("settings.voice.microphone", "Microphone");
        rows.push(setting_row(theme, ui, &label, Some(&desc), select(view, theme, MICROPHONE_MENU, &now, 200.0, choices)));
    } else {
        rows.push(setting_row(
            theme,
            ui,
            &translate("settings.voice.microphone", "Microphone"),
            Some(&translate(
                "settings.voice.microphone-desc",
                "Change your default input in your computer’s sound settings.",
            )),
            crate::machine_ui::text(ui, &system_microphone, 11.5, theme.sub_text()),
        ));
    }

    rows.push(switch(
        view,
        theme,
        "voice_confirm",
        (
            translate("settings.voice.confirm-before-insert", "Confirm before insert"),
            translate(
                "settings.voice.confirm-before-insert-desc",
                "Review your transcript, then click the microphone again to insert it.",
            ),
        ),
        voice.confirm_before_insert,
        VoiceAct::ToggleConfirm,
    ));
    if local {
        rows.push(switch(
            view,
            theme,
            "voice_fillers",
            (
                translate("settings.voice.drop-fillers", "Leave out filler sounds"),
                translate("settings.voice.drop-fillers-desc", "“Um”, “uh” and the like are not written."),
            ),
            voice.drop_fillers,
            VoiceAct::ToggleDropFillers,
        ));
        rows.push(switch(
            view,
            theme,
            "voice_silence",
            (
                translate("settings.voice.skip-silence", "Skip silence"),
                translate(
                    "settings.voice.skip-silence-desc",
                    "Only speech is read, so background noise does not turn into words.",
                ),
            ),
            voice.skip_silence,
            VoiceAct::ToggleSkipSilence,
        ));
    }
    rows
}

#[cfg(not(target_family = "wasm"))]
fn model_rows(view: &SettingsView, theme: &Theme) -> Vec<Box<dyn Element>> {
    use dragent_speech::catalog;
    let (ui, id) = (view.ui_font, view.view_id);
    let voice = &view.app_settings.voice;
    let local = voice.engine() == Some(VoiceBackend::Local);
    let recommended = catalog::recommended(voice.spoken_language());
    let in_use = crate::voice::local::model(voice);
    let mut models: Vec<_> = catalog::MODELS.iter().collect();
    models.sort_by_key(|model| model.id != recommended.id);

    let button = |key: &str, label: String, action: VoiceAct| {
        secondary_button(theme, ui, id, view.hover(&format!("voice_{key}")), &label, act(action))
    };
    let used = || status_badge(theme, ui, &translate("settings.voice.model-in-use", "In use"), true);

    let mut rows = Vec::new();
    for model in models {
        use dragent_speech::store::State;
        let used_now = local && model.id == in_use.id;
        let state = dragent_speech::store::state(model);
        let mut facts = vec![model.maker.to_string(), size(model.size), languages(model)];
        if model.live {
            facts.push(translate("settings.voice.model-live", "writes while you speak"));
        }
        let mut desc = facts.join(" · ");
        if used_now && voice.spoken_language().is_some_and(|language| !model.speaks(language)) {
            desc = translate("settings.voice.model-wrong-language", "Does not know the language you chose above.");
        }
        if let State::Failed(problem) = &state {
            desc = crate::voice::local::download_notice(problem);
        }
        let mut control = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(8.0)
            .with_child(super::super::widgets::link_button(
                theme,
                ui,
                id,
                view.hover(&format!("voice_page_{}", model.id)),
                model.license,
                act(VoiceAct::ModelPage(model.id)),
            ));
        control = match state {
            State::Downloading { done, total } => control
                .with_child(crate::machine_ui::text(
                    ui,
                    &format!("{}%", done * 100 / total.max(1)),
                    12.0,
                    theme.sub_text(),
                ))
                .with_child(button(
                    &format!("cancel_{}", model.id),
                    translate("settings.computer-use.cancel", "Cancel"),
                    VoiceAct::CancelDownload(model.id),
                )),
            State::Missing | State::Failed(_) => control.with_child(button(
                &format!("get_{}", model.id),
                translate("settings.voice.model-download", "Download"),
                VoiceAct::Use(model.id),
            )),
            State::Ready => control
                .with_child(if used_now {
                    used()
                } else {
                    button(
                        &format!("use_{}", model.id),
                        translate("settings.voice.model-use", "Use"),
                        VoiceAct::Use(model.id),
                    )
                })
                .with_child(button(
                    &format!("delete_{}", model.id),
                    translate("settings.voice.model-delete", "Delete"),
                    VoiceAct::Delete(model.id),
                )),
        };
        let name = if model.id == recommended.id {
            translate_fmt("settings.voice.model-recommended", "{model} (recommended)", &[("model", model.name)])
        } else {
            model.name.to_string()
        };
        rows.push(setting_row(theme, ui, &name, Some(&desc), control.finish()));
    }
    if cfg!(any(target_os = "macos", windows)) {
        let (name, desc) = if cfg!(windows) {
            (
                translate("settings.voice.engine-windows", "Windows speech"),
                translate("settings.voice.transcription-windows-desc", "Uses Windows speech recognition."),
            )
        } else {
            (
                translate("settings.voice.engine-apple", "Apple speech"),
                translate(
                    "settings.voice.engine-apple-desc",
                    "No download. Apple may hear some languages on its servers.",
                ),
            )
        };
        let control = if local {
            button("use_system", translate("settings.voice.model-use", "Use"), VoiceAct::UseSystem)
        } else {
            used()
        };
        rows.push(setting_row(theme, ui, &name, Some(&desc), control));
    }
    rows
}

#[cfg(not(target_family = "wasm"))]
fn size(bytes: u64) -> String {
    format!("{} MB", bytes / 1_000_000)
}

#[cfg(not(target_family = "wasm"))]
fn languages(model: &dragent_speech::catalog::Model) -> String {
    match model.languages {
        ["en"] => translate("settings.voice.model-english", "English"),
        [] => translate("settings.voice.model-many", "about 100 languages"),
        some => {
            translate_fmt("settings.voice.model-languages", "{count} languages", &[("count", &some.len().to_string())])
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn word_rows(view: &SettingsView, theme: &Theme) -> Vec<Box<dyn Element>> {
    let (ui, id) = (view.ui_font, view.view_id);
    let words = &view.app_settings.voice.words;
    let mut rows = Vec::new();
    if let (Some(word), Some(heard)) = (&view.voice_page.word, &view.voice_page.heard_as) {
        rows.push(setting_row(
            theme,
            ui,
            &translate("settings.voice.word", "Word or name"),
            Some(&translate("settings.voice.word-desc", "Written exactly like this when you say it.")),
            row_field(theme, word),
        ));
        rows.push(setting_row(
            theme,
            ui,
            &translate("settings.voice.heard-as", "Often heard as"),
            Some(&translate(
                "settings.voice.heard-as-desc",
                "What is written by mistake now, with commas between. You can leave it empty.",
            )),
            row_field(theme, heard),
        ));
        let count = translate_fmt(
            "settings.voice.word-count",
            "{count} of {most} words",
            &[("count", &words.len().to_string()), ("most", &MAX_WORDS.to_string())],
        );
        let add = translate("settings.voice.word-add", "Add word");
        let add = secondary_button(theme, ui, id, view.hover("voice_word_add"), &add, act(VoiceAct::AddWord));
        rows.push(setting_row(theme, ui, &count, None, add));
    }
    rows.extend(words.iter().enumerate().map(|(at, word)| {
        let heard = (!word.heard_as.is_empty()).then(|| {
            translate_fmt("settings.voice.word-heard", "Heard as {words}", &[("words", &word.heard_as.join(", "))])
        });
        let remove = translate("settings.voice.word-remove", "Remove");
        let hover = view.hover(&format!("voice_word_{at}"));
        let remove = secondary_button(theme, ui, id, hover, &remove, act(VoiceAct::RemoveWord(at)));
        setting_row(theme, ui, &word.word, heard.as_deref(), remove)
    }));
    rows
}

#[cfg(not(target_family = "wasm"))]
fn performance_rows(view: &SettingsView, theme: &Theme) -> Vec<Box<dyn Element>> {
    let voice = &view.app_settings.voice;
    let minutes = |minutes: u32| match minutes {
        0 => translate("settings.voice.unload-never", "Until Dragent closes"),
        60 => translate("settings.voice.unload-hour", "1 hour"),
        _ => translate_fmt("settings.voice.unload-minutes", "{count} minutes", &[("count", &minutes.to_string())]),
    };
    let mut rows = Vec::new();
    // Elsewhere the recognizer always runs on the processor.
    if cfg!(target_os = "macos") {
        rows.push(switch(
            view,
            theme,
            "voice_graphics",
            (
                translate("settings.voice.graphics", "Use the graphics chip"),
                translate(
                    "settings.voice.graphics-desc",
                    "Faster. Turn it off if dictation fails or other apps slow down.",
                ),
            ),
            !voice.cpu_only,
            VoiceAct::ToggleGraphics,
        ));
    }
    rows.push(setting_row(
        theme,
        view.ui_font,
        &translate("settings.voice.unload", "Keep the model ready for"),
        Some(&translate(
            "settings.voice.unload-desc",
            "After this long without dictation its memory is given back; the next one starts a moment later.",
        )),
        select(
            view,
            theme,
            UNLOAD_MENU,
            &minutes(voice.unload_after_minutes),
            200.0,
            UNLOAD_AFTER
                .iter()
                .map(|one| (minutes(*one), voice.unload_after_minutes == *one, VoiceAct::UnloadAfter(*one)))
                .collect(),
        ),
    ));
    rows
}

impl SettingsView {
    /// The page is shown: its fields, the microphones and running downloads.
    pub(crate) fn enter_voice_page(&mut self, ctx: &mut ViewContext<Self>) {
        self.ensure_voice_fields(ctx);
        #[cfg(not(target_family = "wasm"))]
        if crate::voice::local_available() {
            ctx.spawn(crate::bg::run_result(|| Ok(dragent_speech::capture::microphones())), |view, found, ctx| {
                view.voice_page.microphones =
                    found.unwrap_or_default().into_iter().map(|one| (one.id, one.name)).collect();
                ctx.notify();
            });
            self.watch_voice_downloads(ctx);
        }
    }

    pub(crate) fn ensure_voice_fields(&mut self, ctx: &mut ViewContext<Self>) {
        if self.voice_page.word.is_some() {
            return;
        }
        let (ui, theme) = (self.ui_font, self.theme());
        let mut field = |key: &str, hint: String| {
            let key = key.to_string();
            ctx.add_typed_action_view(move |inner| {
                InputEditor::new(
                    &hint,
                    ui,
                    crate::theme::type_scale::body(),
                    theme.main_text(),
                    theme.disabled_text(),
                    theme.accent,
                    theme,
                    InputMode::Plain { key },
                    inner.focus_handle(),
                )
            })
        };
        self.voice_page.word = Some(field("voice_word", translate("settings.voice.word-hint", "Kubernetes")));
        self.voice_page.heard_as =
            Some(field("voice_heard_as", translate("settings.voice.heard-as-hint", "cooper netties, cube")));
    }

    /// Draws the percent again until nothing is downloaded any more.
    #[cfg(not(target_family = "wasm"))]
    fn watch_voice_downloads(&mut self, ctx: &mut ViewContext<Self>) {
        use dragent_speech::{catalog::MODELS, store};
        let runs = MODELS.iter().any(|model| matches!(store::state(model), store::State::Downloading { .. }));
        if self.voice_page.watching || self.section != SettingsSection::Voice || !runs {
            return;
        }
        self.voice_page.watching = true;
        ctx.spawn(
            async { warpui::r#async::Timer::after(std::time::Duration::from_millis(400)).await },
            |view, _, ctx| {
                view.voice_page.watching = false;
                view.watch_voice_downloads(ctx);
                ctx.notify();
            },
        );
    }

    pub(crate) fn handle_voice(&mut self, action: &VoiceAct, ctx: &mut ViewContext<Self>) {
        let voice = &mut self.app_settings.voice;
        #[cfg(not(target_family = "wasm"))]
        let before = (crate::voice::local::model(voice).id, voice.cpu_only, voice.engine());
        match action {
            VoiceAct::ToggleEnabled => voice.enabled = !voice.enabled,
            VoiceAct::ToggleConfirm => voice.confirm_before_insert = !voice.confirm_before_insert,
            VoiceAct::ToggleSkipSilence => voice.skip_silence = !voice.skip_silence,
            VoiceAct::ToggleDropFillers => voice.drop_fillers = !voice.drop_fillers,
            VoiceAct::ToggleGraphics => voice.cpu_only = !voice.cpu_only,
            VoiceAct::Press(mode) => voice.press = *mode,
            VoiceAct::Language(tag) => {
                let tag = tag.trim();
                voice.language = crate::i18n::alias_for(tag).unwrap_or(tag).to_string();
            }
            VoiceAct::Microphone(chosen) => {
                (voice.microphone_device_id, voice.microphone_label) = chosen.clone().unzip();
            }
            VoiceAct::UnloadAfter(minutes) => voice.unload_after_minutes = *minutes,
            VoiceAct::UseSystem => voice.stt_model = "os-default".into(),
            #[cfg(not(target_family = "wasm"))]
            VoiceAct::Use(id) => {
                use dragent_speech::{catalog, store};
                let Some(model) = catalog::find(id) else { return };
                // The recommended one stays the recommended one when the
                // language changes.
                let recommended = catalog::recommended(voice.spoken_language()).id == model.id;
                voice.stt_model = if recommended { String::new() } else { model.id.to_string() };
                if store::state(model) != store::State::Ready {
                    store::download(model);
                    self.watch_voice_downloads(ctx);
                }
            }
            #[cfg(not(target_family = "wasm"))]
            VoiceAct::CancelDownload(id) => {
                if let Some(model) = dragent_speech::catalog::find(id) {
                    dragent_speech::store::cancel(model);
                }
                return;
            }
            #[cfg(not(target_family = "wasm"))]
            VoiceAct::Delete(id) => {
                let Some(model) = dragent_speech::catalog::find(id) else { return };
                if model.id == before.0 {
                    dragent_speech::unload();
                }
                let delete = move || dragent_speech::store::delete(model).map_err(|error| error.to_string());
                ctx.spawn(crate::bg::run_result(delete), |_, done, ctx| {
                    if let Err(error) = done {
                        log::warn!("[voice] delete model: {error}");
                    }
                    ctx.notify();
                });
                return;
            }
            #[cfg(not(target_family = "wasm"))]
            VoiceAct::ModelPage(id) => {
                if let Some(model) = dragent_speech::catalog::find(id) {
                    ctx.open_url(&model.page());
                }
                return;
            }
            #[cfg(target_family = "wasm")]
            VoiceAct::Use(_) | VoiceAct::CancelDownload(_) | VoiceAct::Delete(_) | VoiceAct::ModelPage(_) => return,
            VoiceAct::AddWord => {
                let (Some(word), Some(heard)) = (&self.voice_page.word, &self.voice_page.heard_as) else {
                    return;
                };
                let (word, heard) = (word.clone(), heard.clone());
                let text = |field: &ViewHandle<InputEditor>, ctx: &ViewContext<Self>| {
                    ctx.read_view(field, |field, _| field.text().to_string())
                };
                let (said, heard_text) = (text(&word, ctx), text(&heard, ctx));
                if !add_word(&mut voice.words, &said, heard_as(&heard_text)) {
                    return;
                }
                for field in [word, heard] {
                    ctx.update_view(&field, |field, ctx| field.set_text("", ctx));
                }
            }
            VoiceAct::RemoveWord(at) => {
                if *at < voice.words.len() {
                    voice.words.remove(*at);
                }
            }
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let voice = &self.app_settings.voice;
            if before != (crate::voice::local::model(voice).id, voice.cpu_only, voice.engine()) {
                dragent_speech::unload();
            }
        }
        self.open_picker = None;
        self.app_settings.save();
        ctx.emit(SettingsEvent::AppSettingsChanged);
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_kept_once_with_how_it_is_heard() {
        let mut words = Vec::new();
        assert!(!add_word(&mut words, "  ", Vec::new()));
        assert!(add_word(&mut words, " Dragent ", heard_as("dragon, Dragon,, drag end ")));
        assert_eq!(words[0].word, "Dragent");
        assert_eq!(words[0].heard_as, ["dragon", "drag end"]);
        assert!(add_word(&mut words, "Dragent", Vec::new()));
        assert_eq!((words.len(), words[0].heard_as.len()), (1, 0));
        for at in 1..MAX_WORDS {
            assert!(add_word(&mut words, &format!("word{at}"), Vec::new()));
        }
        assert!(!add_word(&mut words, "one more", Vec::new()));
    }
}
