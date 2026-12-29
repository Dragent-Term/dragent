//! Settings → Appearance behaviour: the colour scheme (System / Light /
//! Dark), which theme serves each half, the theme editor (create, edit,
//! duplicate, with a live preview across the app), importing, exporting
//! and removing the person's own themes.

use warpui::color::ColorU;
use warpui::{UpdateView, ViewContext, ViewHandle};

use super::action::SettingsAction;
use super::settings_view::SettingsView;
use super::theme_library::{self as library, Appearance, ColorScheme, ImportedTheme, SavedPalette};
use crate::settings::SettingsEvent;
use crate::setup::UiSettings;
use crate::theme::{Theme, PREVIEW_THEME_ID};
use crate::workspace::{InputEditor, InputMode};

/// The editor's input keys (`InputMode::Settings`).
pub(crate) const NAME_KEY: &str = "theme_editor_name";
pub(crate) const BACKGROUND_KEY: &str = "theme_editor_background";
pub(crate) const FOREGROUND_KEY: &str = "theme_editor_foreground";
pub(crate) const ACCENT_KEY: &str = "theme_editor_accent";
pub(crate) const ANSI_KEY_PREFIX: &str = "theme_editor_ansi_";

/// The terminal colour names, in slot order.
pub(crate) const ANSI_NAMES: [&str; 8] = [
    "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
];

/// Draw-time words for a terminal colour slot.
pub(crate) fn ansi_name_label(name: &str) -> String {
    let slug = match name {
        "Black" => "black",
        "Red" => "red",
        "Green" => "green",
        "Yellow" => "yellow",
        "Blue" => "blue",
        "Magenta" => "magenta",
        "Cyan" => "cyan",
        "White" => "white",
        _ => return name.to_string(),
    };
    crate::i18n::translate(&format!("settings.theme_editor.color-{slug}"), name)
}

/// One half of a theme being edited.
#[derive(Clone, Debug)]
pub(crate) struct Palette {
    pub background: ColorU,
    pub foreground: ColorU,
    pub accent: ColorU,
    pub contrast: f32,
    pub ansi_normal: [ColorU; 8],
    pub ansi_bright: [ColorU; 8],
    /// The ink was chosen (or came with the theme); otherwise it follows
    /// the background.
    pub foreground_set: bool,
    /// Terminal colours were chosen (or came with the theme); otherwise
    /// they follow the seeds.
    pub ansi_set: bool,
    /// Saved with the theme. The half on show always is; the other half
    /// joins once it's edited or came with the theme.
    pub included: bool,
    /// The file this half saves over (editing).
    pub replaces: Option<String>,
}

impl Palette {
    fn from_theme(theme: &Theme, included: bool, replaces: Option<String>) -> Self {
        Self {
            background: ColorU::new(
                theme.background.r,
                theme.background.g,
                theme.background.b,
                255,
            ),
            foreground: theme.foreground,
            accent: theme.accent,
            contrast: theme.contrast_value,
            ansi_normal: theme.ansi_normal,
            ansi_bright: theme.ansi_bright,
            foreground_set: true,
            ansi_set: true,
            included,
            replaces,
        }
    }

    fn fresh(appearance: Appearance) -> Self {
        let base = if appearance.is_dark() {
            Theme::dark()
        } else {
            Theme::light()
        };
        Self {
            contrast: Theme::baseline_contrast(appearance.is_dark()),
            ansi_set: false,
            ..Self::from_theme(&base, false, None)
        }
    }

    /// The theme this half draws.
    pub fn theme(&self, appearance: Appearance) -> Theme {
        let dark = appearance.is_dark();
        let foreground = if self.foreground_set {
            self.foreground
        } else {
            library::derived_foreground(self.background, dark)
        };
        let mut theme = Theme::from_seed(
            PREVIEW_THEME_ID,
            self.background,
            foreground,
            self.accent,
            dark,
            self.contrast,
        );
        if self.ansi_set {
            theme.ansi_normal = self.ansi_normal;
            theme.ansi_bright = self.ansi_bright;
        }
        theme
    }

    fn color(&self, key: &str, appearance: Appearance) -> Option<ColorU> {
        let theme = self.theme(appearance);
        match key {
            BACKGROUND_KEY => Some(theme.background),
            FOREGROUND_KEY => Some(theme.foreground),
            ACCENT_KEY => Some(theme.accent),
            _ => ansi_slot(key).map(|slot| {
                if slot < 8 {
                    theme.ansi_normal[slot]
                } else {
                    theme.ansi_bright[slot - 8]
                }
            }),
        }
    }
}

fn ansi_slot(key: &str) -> Option<usize> {
    key.strip_prefix(ANSI_KEY_PREFIX)?
        .parse::<usize>()
        .ok()
        .filter(|slot| *slot < 16)
}

/// The theme editor: a side panel in Settings whose draft is drawn across
/// the whole app while it's open.
pub(crate) struct ThemeEditor {
    /// Editing the person's theme (or pair) rather than making a new one.
    pub editing: bool,
    pub name: String,
    pub appearance: Appearance,
    pub advanced: bool,
    /// [light, dark].
    pub palettes: [Palette; 2],
    pub error: Option<String>,
    /// Colour fields holding text that isn't a colour yet.
    pub invalid: Vec<String>,
    pub name_editor: ViewHandle<InputEditor>,
    /// Background, foreground, accent, then the 16 terminal colours.
    pub color_editors: Vec<(String, ViewHandle<InputEditor>)>,
}

impl ThemeEditor {
    pub fn palette(&self) -> &Palette {
        &self.palettes[self.appearance.is_dark() as usize]
    }

    fn palette_mut(&mut self) -> &mut Palette {
        &mut self.palettes[self.appearance.is_dark() as usize]
    }

    pub fn draft(&self) -> Theme {
        self.palette().theme(self.appearance)
    }

    pub fn editor(&self, key: &str) -> Option<&ViewHandle<InputEditor>> {
        self.color_editors
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, editor)| editor)
    }

    /// Both halves are being saved.
    pub fn is_pair(&self) -> bool {
        self.palettes
            .iter()
            .filter(|palette| palette.included)
            .count()
            > 1
    }
}

/// "Add a theme": a theme read from a file or the clipboard, waiting to
/// be added.
#[derive(Default)]
pub(crate) struct ThemeImport {
    pub source: Option<String>,
    pub parsed: Option<ImportedTheme>,
    pub error: Option<String>,
    /// One of the person's themes has this name already.
    pub conflict: Option<String>,
}

/// Remove-theme confirmation: the card's family key.
pub(crate) struct ThemeRemoval {
    pub key: String,
    pub label: String,
    pub ids: Vec<&'static str>,
}

impl SettingsView {
    /// The colour scheme as the app has it now.
    pub(crate) fn color_scheme(&self) -> ColorScheme {
        if self.theme_sync_os {
            ColorScheme::System
        } else if Theme::from_id(&self.theme_id).is_dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    }

    /// The light and dark themes the person has picked.
    pub(crate) fn theme_slots(&self) -> (String, String) {
        let ui = UiSettings::load();
        // Older settings pointed the light half at Gruvbox; it's the plain
        // light theme now (as OS sync reads it).
        let mut light = if ui.sync_light_id == "gruvbox_light" {
            "light".to_string()
        } else {
            ui.sync_light_id
        };
        let mut dark = ui.sync_dark_id;
        // Not following the system, the theme on show is its half's pick
        // (settings from before the light/dark picks may not say so).
        if !ui.sync_os {
            let current = self.theme_id.clone();
            if Theme::from_id(&current).is_dark {
                dark = current;
            } else {
                light = current;
            }
        }
        (light, dark)
    }

    /// Apply `id` as the theme now (even when it's the same id, since its
    /// colours may have changed).
    fn apply_theme_id(&mut self, id: String, ctx: &mut ViewContext<Self>) {
        self.theme_id = id.clone();
        let mut ui = UiSettings::load();
        ui.theme_id = id.clone();
        ui.save();
        ctx.emit(SettingsEvent::ThemeChanged(id));
        self.retheme_settings_editors(ctx);
    }

    /// Show whichever half the scheme calls for now.
    fn apply_scheme(&mut self, ctx: &mut ViewContext<Self>) {
        let ui = UiSettings::load();
        let id = if ui.sync_os {
            ui.os_matched_id(matches!(
                ctx.system_theme(),
                warpui_core::platform::SystemTheme::Dark
            ))
        } else if Theme::from_id(&self.theme_id).is_dark {
            Some(ui.sync_dark_id.clone())
        } else {
            Some(ui.sync_light_id.clone())
        };
        if let Some(id) = id {
            self.apply_theme_id(id, ctx);
        }
    }

    /// Handle Appearance's theme actions. Returns whether it was one.
    pub(crate) fn handle_theme_library(
        &mut self,
        action: &SettingsAction,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        match action {
            SettingsAction::SetColorScheme(scheme) => self.set_color_scheme(*scheme, ctx),
            SettingsAction::UseThemeFor { id, dark } => self.use_theme_for(id, *dark, ctx),
            SettingsAction::UseThemeFamily(key) => self.use_theme_family(key, ctx),
            SettingsAction::OpenThemeEditor { family, duplicate } => {
                self.open_theme_editor(family.clone(), *duplicate, ctx)
            }
            SettingsAction::ThemeEditorAppearance(dark) => {
                if let Some(editor) = self.theme_editor.as_mut() {
                    editor.appearance = if *dark {
                        Appearance::Dark
                    } else {
                        Appearance::Light
                    };
                    editor.palette_mut().included = true;
                    editor.invalid.clear();
                }
                self.fill_color_fields(ctx);
                self.refresh_theme_preview(ctx);
            }
            SettingsAction::ThemeEditorToggleAdvanced => {
                if let Some(editor) = self.theme_editor.as_mut() {
                    editor.advanced = !editor.advanced;
                }
                self.fill_color_fields(ctx);
            }
            SettingsAction::ThemeEditorSwatch { key, color } => {
                let hex = crate::theme::hex_string(*color);
                self.set_editor_color(key, *color, ctx);
                if let Some(field) = self
                    .theme_editor
                    .as_ref()
                    .and_then(|e| e.editor(key))
                    .cloned()
                {
                    ctx.update_view(&field, |e, ectx| e.set_text(&hex, ectx));
                }
            }
            SettingsAction::ThemeEditorContrast(value) => {
                if let Some(editor) = self.theme_editor.as_mut() {
                    editor.palette_mut().contrast = value.round().clamp(0.0, 100.0);
                    editor.palette_mut().included = true;
                }
                self.refresh_theme_preview(ctx);
            }
            SettingsAction::ThemeEditorResetTerminal => {
                if let Some(editor) = self.theme_editor.as_mut() {
                    editor.palette_mut().ansi_set = false;
                }
                self.fill_color_fields(ctx);
                self.refresh_theme_preview(ctx);
            }
            SettingsAction::SaveThemeEditor => self.save_theme_editor(ctx),
            SettingsAction::CancelThemeEditor => self.close_theme_editor(ctx),
            SettingsAction::ExportTheme(id) => self.export_theme(id.clone(), ctx),
            SettingsAction::AskRemoveTheme(key) => {
                if let Some(family) = library::families(Theme::all_infos(), "")
                    .into_iter()
                    .find(|family| &family.key == key && family.custom)
                {
                    self.theme_removal = Some(ThemeRemoval {
                        key: family.key.clone(),
                        label: family.label.clone(),
                        ids: family.ids(),
                    });
                }
            }
            SettingsAction::CancelRemoveTheme => self.theme_removal = None,
            SettingsAction::ConfirmRemoveTheme => self.confirm_remove_theme(ctx),
            SettingsAction::ImportTheme => {
                self.theme_import = Some(ThemeImport::default());
            }
            SettingsAction::CloseThemeImport => self.theme_import = None,
            SettingsAction::ThemeImportChooseFile => self.choose_theme_file(ctx),
            SettingsAction::ThemeFilePicked { path } => {
                let name = std::path::Path::new(path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_else(|| crate::i18n::intern_label(crate::i18n::translate("settings.theme_editor.imported-theme", "Imported theme")))
                    .replace(['_', '-'], " ");
                let file = std::path::Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(path)
                    .to_string();
                let text = match std::fs::metadata(path) {
                    Ok(meta) if meta.len() > 512 * 1024 => {
                        Err(crate::i18n::translate("settings.theme_editor.file-too-large", "That theme file is too large (512 KB max)."))
                    }
                    _ => std::fs::read_to_string(path)
                        .map_err(|_| crate::i18n::translate("settings.theme_editor.couldnt-read-file", "Couldn’t read that file.")),
                };
                let result = text.and_then(|text| library::parse_import(&text, &name));
                self.set_theme_import(Some(file), result);
            }
            SettingsAction::ThemeImportPaste => {
                let text = ctx.clipboard().read().plain_text;
                let result = library::parse_import(&text, &crate::i18n::translate("settings.theme_editor.pasted-theme", "Pasted theme"));
                self.set_theme_import(Some(crate::i18n::translate("settings.theme_editor.from-the-clipboard", "From the clipboard")), result);
            }
            SettingsAction::ThemeImportSubmit { update } => self.submit_theme_import(*update, ctx),
            _ => return false,
        }
        ctx.notify();
        true
    }

    fn set_color_scheme(&mut self, scheme: ColorScheme, ctx: &mut ViewContext<Self>) {
        let mut ui = UiSettings::load();
        match scheme {
            ColorScheme::System => {
                ui.sync_os = true;
                ui.save();
                self.theme_sync_os = true;
                Self::apply_os_theme(self, ctx);
                self.arm_os_theme_poll(ctx);
            }
            ColorScheme::Light | ColorScheme::Dark => {
                ui.sync_os = false;
                let id = if scheme == ColorScheme::Dark {
                    ui.sync_dark_id.clone()
                } else {
                    let (light, _) = self.theme_slots();
                    light
                };
                ui.save();
                self.theme_sync_os = false;
                self.apply_theme_id(id, ctx);
            }
        }
    }

    /// `id` serves the light (or dark) half. Following the system, it shows
    /// when the system is in that mode; otherwise the app switches to it.
    fn use_theme_for(&mut self, id: &str, dark: bool, ctx: &mut ViewContext<Self>) {
        let mut ui = UiSettings::load();
        if dark {
            ui.sync_dark_id = id.to_string();
        } else {
            ui.sync_light_id = id.to_string();
        }
        ui.save();
        if ui.sync_os {
            let os_dark = matches!(ctx.system_theme(), warpui_core::platform::SystemTheme::Dark);
            if os_dark == dark {
                self.apply_theme_id(id.to_string(), ctx);
            } else {
                self.theme_status_message = Some(crate::i18n::translate(
                    if dark {
                        "settings.theme_editor.used-when-dark"
                    } else {
                        "settings.theme_editor.used-when-light"
                    },
                    if dark {
                        "Used when your system is in dark mode."
                    } else {
                        "Used when your system is in light mode."
                    },
                ));
            }
        } else {
            self.apply_theme_id(id.to_string(), ctx);
        }
    }

    /// A card's both halves at once (or its only one).
    fn use_theme_family(&mut self, key: &str, ctx: &mut ViewContext<Self>) {
        let Some(family) = library::families(Theme::all_infos(), "")
            .into_iter()
            .find(|family| family.key == key)
        else {
            return;
        };
        let mut ui = UiSettings::load();
        if let Some(light) = family.light {
            ui.sync_light_id = light.id.to_string();
        }
        if let Some(dark) = family.dark {
            ui.sync_dark_id = dark.id.to_string();
        }
        ui.save();
        match (family.light, family.dark) {
            (Some(_), Some(_)) => self.apply_scheme(ctx),
            (Some(only), None) | (None, Some(only)) => {
                self.use_theme_for(only.id, only.theme.is_dark, ctx)
            }
            (None, None) => {}
        }
    }

    // ── Editor ──────────────────────────────────────────────────────────────

    fn open_theme_editor(
        &mut self,
        family: Option<String>,
        duplicate: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.theme_editor.is_some() {
            self.close_theme_editor(ctx);
        }
        let family = family.and_then(|key| {
            library::families(Theme::all_infos(), "")
                .into_iter()
                .find(|family| family.key == key)
        });
        let current = Theme::from_id(&self.theme_id);
        let appearance = Appearance::of(&current);
        let (name, editing, palettes) = match &family {
            Some(family) => {
                let editing = family.custom && !duplicate;
                let palette = |half: Appearance| match family.get(half) {
                    Some(info) => {
                        Palette::from_theme(&info.theme, true, editing.then(|| info.id.to_string()))
                    }
                    None => Palette::fresh(half),
                };
                let name = if duplicate {
                    format!("{} copy", family.label)
                } else {
                    family.label.clone()
                };
                (
                    name,
                    editing,
                    [palette(Appearance::Light), palette(Appearance::Dark)],
                )
            }
            None => {
                // A new theme starts from the one on show.
                let mut palettes = [
                    Palette::fresh(Appearance::Light),
                    Palette::fresh(Appearance::Dark),
                ];
                palettes[appearance.is_dark() as usize] = Palette::from_theme(&current, true, None);
                (String::new(), false, palettes)
            }
        };
        // Open on the half on show when the theme has it.
        let appearance = if palettes[appearance.is_dark() as usize].included {
            appearance
        } else if palettes[0].included {
            Appearance::Light
        } else {
            Appearance::Dark
        };

        let ui = self.ui_font;
        let theme = self.theme();
        let field =
            |key: String, placeholder: &'static str, text: String, ctx: &mut ViewContext<Self>| {
                ctx.add_typed_action_view(move |inner| {
                    InputEditor::new_secure(
                        placeholder,
                        ui,
                        crate::theme::type_scale::body(),
                        theme.main_text(),
                        theme.disabled_text(),
                        theme.accent,
                        theme,
                        InputMode::Settings(key),
                        inner.focus_handle(),
                        false,
                        &text,
                    )
                })
            };
        let name_editor = field(NAME_KEY.to_string(), "e.g. Rosewood", name.clone(), ctx);
        let mut color_editors = Vec::new();
        let keys = [BACKGROUND_KEY, FOREGROUND_KEY, ACCENT_KEY]
            .into_iter()
            .map(str::to_string)
            .chain((0..16).map(|slot| format!("{ANSI_KEY_PREFIX}{slot}")));
        for key in keys {
            let editor = field(key.clone(), "#000000", String::new(), ctx);
            color_editors.push((key, editor));
        }
        self.theme_editor = Some(ThemeEditor {
            editing,
            name,
            appearance,
            advanced: false,
            palettes,
            error: None,
            invalid: Vec::new(),
            name_editor: name_editor.clone(),
            color_editors,
        });
        self.fill_color_fields(ctx);
        self.refresh_theme_preview(ctx);
        ctx.focus(&name_editor);
    }

    /// Put the shown half's colours into the colour fields.
    fn fill_color_fields(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(editor) = self.theme_editor.as_ref() else {
            return;
        };
        let palette = editor.palette().clone();
        let appearance = editor.appearance;
        let fields: Vec<(String, ViewHandle<InputEditor>)> = editor.color_editors.clone();
        for (key, field) in fields {
            if let Some(color) = palette.color(&key, appearance) {
                let hex = crate::theme::hex_string(color);
                ctx.update_view(&field, |e, ectx| {
                    if e.get_text() != hex {
                        e.set_text(&hex, ectx);
                    }
                });
            }
        }
    }

    /// Text typed into one of the editor's fields.
    pub(crate) fn theme_editor_text(
        &mut self,
        key: &str,
        value: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(editor) = self.theme_editor.as_mut() else {
            return;
        };
        if key == NAME_KEY {
            editor.name = value.to_string();
            editor.error = None;
            ctx.notify();
            return;
        }
        match crate::theme::parse_hex_color(value) {
            Some(color) => {
                editor.invalid.retain(|k| k != key);
                let unchanged = editor.palette().color(key, editor.appearance) == Some(color);
                if !unchanged {
                    self.set_editor_color(key, color, ctx);
                }
            }
            None => {
                if !editor.invalid.iter().any(|k| k == key) {
                    editor.invalid.push(key.to_string());
                }
            }
        }
        ctx.notify();
    }

    fn set_editor_color(&mut self, key: &str, color: ColorU, ctx: &mut ViewContext<Self>) {
        let Some(editor) = self.theme_editor.as_mut() else {
            return;
        };
        let advanced = editor.advanced;
        let appearance = editor.appearance;
        editor.invalid.retain(|k| k != key);
        let palette = editor.palette_mut();
        palette.included = true;
        match key {
            BACKGROUND_KEY => {
                palette.background = color;
                // Kept simple, the ink follows the surface so text stays
                // readable on whatever background is picked.
                if !advanced {
                    palette.foreground_set = false;
                }
            }
            FOREGROUND_KEY => {
                palette.foreground = color;
                palette.foreground_set = true;
            }
            ACCENT_KEY => palette.accent = color,
            _ => {
                if let Some(slot) = ansi_slot(key) {
                    if !palette.ansi_set {
                        let derived = palette.theme(appearance);
                        palette.ansi_normal = derived.ansi_normal;
                        palette.ansi_bright = derived.ansi_bright;
                        palette.ansi_set = true;
                    }
                    if slot < 8 {
                        palette.ansi_normal[slot] = color;
                    } else {
                        palette.ansi_bright[slot - 8] = color;
                    }
                }
            }
        }
        // Derived colours (ink, terminal) follow; show them.
        if matches!(key, BACKGROUND_KEY | ACCENT_KEY) {
            let derived: Vec<String> = [FOREGROUND_KEY]
                .into_iter()
                .map(str::to_string)
                .chain((0..16).map(|slot| format!("{ANSI_KEY_PREFIX}{slot}")))
                .collect();
            let palette = editor.palette().clone();
            let fields: Vec<(String, ViewHandle<InputEditor>)> = editor
                .color_editors
                .iter()
                .filter(|(k, _)| derived.contains(k))
                .cloned()
                .collect();
            let follows = |k: &str| {
                (k == FOREGROUND_KEY && !palette.foreground_set)
                    || (k != FOREGROUND_KEY && !palette.ansi_set)
            };
            for (k, field) in fields {
                if follows(&k) {
                    if let Some(c) = palette.color(&k, appearance) {
                        let hex = crate::theme::hex_string(c);
                        ctx.update_view(&field, |e, ectx| e.set_text(&hex, ectx));
                    }
                }
            }
        }
        self.refresh_theme_preview(ctx);
    }

    /// Draw the editor's draft across the app.
    fn refresh_theme_preview(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(editor) = self.theme_editor.as_ref() else {
            return;
        };
        Theme::set_preview(Some(editor.draft()));
        ctx.emit(SettingsEvent::ThemeChanged(PREVIEW_THEME_ID.to_string()));
        self.retheme_settings_editors(ctx);
        ctx.notify();
    }

    fn close_theme_editor(&mut self, ctx: &mut ViewContext<Self>) {
        self.theme_editor = None;
        Theme::set_preview(None);
        ctx.emit(SettingsEvent::ThemeChanged(self.theme_id.clone()));
        self.retheme_settings_editors(ctx);
    }

    fn save_theme_editor(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(editor) = self.theme_editor.as_mut() else {
            return;
        };
        let name = editor.name.trim().to_string();
        if name.is_empty() {
            editor.error = Some(crate::i18n::translate("settings.theme_editor.name-your-theme-first", "Name your theme first."));
            return;
        }
        if !editor.invalid.is_empty() {
            editor.error =
                Some(crate::i18n::translate("settings.theme_editor.hex-colour-error", "One of the colours isn’t a hex colour yet, like #1e1e2e."));
            return;
        }
        let pair = editor.is_pair();
        let shown = editor.appearance;
        let halves: Vec<(Appearance, SavedPalette)> = [Appearance::Light, Appearance::Dark]
            .into_iter()
            .filter(|half| editor.palettes[half.is_dark() as usize].included)
            .map(|half| {
                let palette = &editor.palettes[half.is_dark() as usize];
                (
                    half,
                    SavedPalette {
                        name: if pair {
                            format!("{name} {}", half.label())
                        } else {
                            name.clone()
                        },
                        theme: palette.theme(half),
                        replaces: palette.replaces.clone(),
                    },
                )
            })
            .collect();
        let palettes: Vec<SavedPalette> = halves
            .iter()
            .map(|(_, p)| SavedPalette {
                name: p.name.clone(),
                theme: p.theme,
                replaces: p.replaces.clone(),
            })
            .collect();
        let written = match library::save_palettes(&palettes) {
            Ok(written) => written,
            Err(error) => {
                editor.error = Some(error);
                return;
            }
        };
        let editing = editor.editing;
        // The saved halves become the theme for their half.
        let mut ui = UiSettings::load();
        let mut shown_id = None;
        for ((half, _), id) in halves.iter().zip(&written) {
            if half.is_dark() {
                ui.sync_dark_id = id.clone();
            } else {
                ui.sync_light_id = id.clone();
            }
            if *half == shown {
                shown_id = Some(id.clone());
            }
        }
        ui.save();
        self.theme_editor = None;
        Theme::set_preview(None);
        self.theme_status_message = Some(format!(
            "“{name}” {}.",
            if editing { "saved" } else { "added" }
        ));
        if ui.sync_os {
            self.apply_scheme(ctx);
        } else if let Some(id) = shown_id.or_else(|| written.first().cloned()) {
            self.apply_theme_id(id, ctx);
        }
    }

    // ── Export, remove, import ──────────────────────────────────────────────

    fn export_theme(&mut self, id: String, ctx: &mut ViewContext<Self>) {
        let Some(info) = Theme::all_infos().iter().find(|info| info.id == id) else {
            return;
        };
        let text = library::export_text(info);
        let filename = format!("{}.yaml", info.id);
        let directory = dirs::download_dir().or_else(dirs::home_dir);
        let mut config = warpui_core::platform::SaveFilePickerConfiguration::new()
            .with_default_filename(filename);
        if let Some(directory) = directory {
            config = config.with_default_directory(directory);
        }
        let name = info.name.clone();
        ctx.open_save_file_picker(
            move |path, view, ctx| {
                if let Some(path) = path {
                    view.theme_status_message = Some(match std::fs::write(&path, &text) {
                        Ok(()) => crate::i18n::translate_fmt("settings.theme_editor.exported", "Exported “{name}”.", &[("name", name.as_str())]),
                        Err(_) => crate::i18n::translate("settings.theme_editor.couldnt-write-theme-file", "Couldn’t write the theme file there."),
                    });
                    ctx.notify();
                }
            },
            config,
        );
    }

    fn confirm_remove_theme(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(removal) = self.theme_removal.take() else {
            return;
        };
        if let Err(error) = library::remove_themes(&removal.ids) {
            self.theme_status_message = Some(error);
            return;
        }
        // A removed theme stops serving its half; the built-in one takes over.
        let mut ui = UiSettings::load();
        if removal.ids.iter().any(|id| *id == ui.sync_light_id) {
            ui.sync_light_id = "light".to_string();
        }
        if removal.ids.iter().any(|id| *id == ui.sync_dark_id) {
            ui.sync_dark_id = "dark".to_string();
        }
        ui.save();
        self.theme_status_message = Some(crate::i18n::translate_fmt("settings.theme_editor.removed", "Removed “{label}”.", &[("label", removal.label.as_str())]));
        let showing_removed = removal.ids.iter().any(|id| *id == self.theme_id);
        if showing_removed {
            let id = if Theme::from_id(&self.theme_id).is_dark {
                ui.sync_dark_id
            } else {
                ui.sync_light_id
            };
            self.apply_theme_id(id, ctx);
        } else {
            ctx.emit(SettingsEvent::ThemeChanged(self.theme_id.clone()));
        }
    }

    fn choose_theme_file(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.open_file_picker(
            move |result, ctx| match result {
                Ok(paths) => {
                    if let Some(path) = paths.into_iter().next() {
                        ctx.dispatch_typed_action_deferred(SettingsAction::ThemeFilePicked {
                            path,
                        });
                    }
                }
                Err(error) => log::warn!("[settings] theme import picker: {error}"),
            },
            warpui_core::platform::file_picker::FilePickerConfiguration::new()
                .set_allowed_file_types(vec![
                    warpui_core::platform::file_picker::FileType::Yaml,
                    warpui_core::platform::file_picker::FileType::Json,
                ]),
        );
    }

    fn set_theme_import(&mut self, source: Option<String>, result: Result<ImportedTheme, String>) {
        let import = self.theme_import.get_or_insert_with(ThemeImport::default);
        import.source = source;
        match result {
            Ok(parsed) => {
                import.conflict = library::import_conflict(&parsed).map(str::to_string);
                import.parsed = Some(parsed);
                import.error = None;
            }
            Err(error) => {
                import.parsed = None;
                import.conflict = None;
                import.error = Some(error);
            }
        }
    }

    /// Add the theme read in. `update` replaces the person's theme of the
    /// same name; otherwise a clash keeps both.
    fn submit_theme_import(&mut self, update: bool, ctx: &mut ViewContext<Self>) {
        let Some(import) = self.theme_import.as_mut() else {
            return;
        };
        let Some(parsed) = import.parsed.clone() else {
            return;
        };
        let replaces = if update {
            import.conflict.clone()
        } else {
            None
        };
        let palette = SavedPalette {
            name: parsed.name.clone(),
            theme: parsed.theme,
            replaces,
        };
        let written = match library::save_palettes(&[palette]) {
            Ok(written) => written,
            Err(error) => {
                import.error = Some(error);
                return;
            }
        };
        self.theme_import = None;
        let Some(id) = written.into_iter().next() else {
            return;
        };
        let dark = parsed.theme.is_dark;
        self.use_theme_for(&id, dark, ctx);
        let verb = crate::i18n::translate(
            if update { "settings.theme_editor.updated" } else { "settings.theme_editor.added" },
            if update { "updated" } else { "added" },
        );
        let mode_word = crate::i18n::translate(
            if dark { "settings.theme_editor.dark" } else { "settings.theme_editor.light" },
            if dark { "dark" } else { "light" },
        );
        self.theme_status_message = Some(crate::i18n::translate_fmt(
            "settings.theme_editor.now-your-theme",
            "“{name}” {verb} — it’s now your {mode} theme.",
            &[("name", parsed.name.as_str()), ("verb", verb.as_str()), ("mode", mode_word.as_str())],
        ));
    }
}
