//! The theme library behind Settings → Appearance: themes grouped into
//! light/dark families, and the person's own themes as files in
//! `<home>/themes/` (made in the editor, imported, removed, exported).
//!
//! A family is the themes that share a name apart from a "Light" / "Dark"
//! word ("Gruvbox Light" + "Gruvbox Dark"): one card offers both. A theme
//! the person makes with both palettes is saved as such a pair.

use std::path::PathBuf;

use crate::theme::{Theme, ThemeInfo};
use warpui::color::ColorU;

/// Which half of the appearance a theme serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    pub fn of(theme: &Theme) -> Self {
        if theme.is_dark {
            Self::Dark
        } else {
            Self::Light
        }
    }

    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => crate::i18n::intern_label(crate::i18n::translate("settings.theme_library.light", "Light")),
            Self::Dark => crate::i18n::intern_label(crate::i18n::translate("settings.theme_library.dark", "Dark")),
        }
    }
}

/// How the app picks between the light and the dark theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    /// Follow the OS appearance.
    System,
    Light,
    Dark,
}

/// One card in the library: a theme, or a light + dark pair.
#[derive(Clone, Debug)]
pub struct ThemeFamily {
    /// Stable across renders (hover state, actions).
    pub key: String,
    pub label: String,
    pub light: Option<&'static ThemeInfo>,
    pub dark: Option<&'static ThemeInfo>,
    /// Made by the person: editable, exportable, removable.
    pub custom: bool,
}

impl ThemeFamily {
    pub fn get(&self, appearance: Appearance) -> Option<&'static ThemeInfo> {
        match appearance {
            Appearance::Light => self.light,
            Appearance::Dark => self.dark,
        }
    }

    /// Light first, then dark: the order the card shows them.
    pub fn members(&self) -> impl Iterator<Item = &'static ThemeInfo> + '_ {
        self.light.into_iter().chain(self.dark)
    }

    pub fn ids(&self) -> Vec<&'static str> {
        self.members().map(|info| info.id).collect()
    }
}

/// The built-in Dark and Light themes are one family under this name.
pub const DEFAULT_FAMILY_LABEL: &str = "Dragent";

/// A theme's name without its "Light" / "Dark" word: what its family is
/// called. Empty for the built-in "Light" and "Dark".
pub fn family_label(name: &str) -> String {
    name.split_whitespace()
        .filter(|word| !word.eq_ignore_ascii_case("light") && !word.eq_ignore_ascii_case("dark"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The library, grouped into cards: Dragent's own pair first, then the
/// bundled themes by name, then the person's own themes.
pub fn families(themes: &'static [ThemeInfo], query: &str) -> Vec<ThemeFamily> {
    let query = query.trim().to_lowercase();
    let mut cards: Vec<ThemeFamily> = Vec::new();
    for info in themes {
        let appearance = Appearance::of(&info.theme);
        let mut label = family_label(&info.name);
        if label.is_empty() {
            label = DEFAULT_FAMILY_LABEL.to_string();
        }
        let key = format!(
            "{}:{}",
            if info.custom { "custom" } else { "bundled" },
            label.to_lowercase()
        );
        // Each card holds one theme per half; a second one of the same half
        // gets its own card under its full name.
        let slot = cards
            .iter_mut()
            .find(|card| card.key == key && card.get(appearance).is_none());
        match slot {
            Some(card) => match appearance {
                Appearance::Light => card.light = Some(info),
                Appearance::Dark => card.dark = Some(info),
            },
            None => {
                let taken = cards.iter().any(|card| card.key == key);
                let (key, label) = if taken {
                    (format!("{key}:{}", info.id), info.name.clone())
                } else {
                    (key, label)
                };
                cards.push(ThemeFamily {
                    key,
                    label,
                    light: (appearance == Appearance::Light).then_some(info),
                    dark: (appearance == Appearance::Dark).then_some(info),
                    custom: info.custom,
                });
            }
        }
    }
    // A pair's own name reads better than its stripped label when only one
    // half is there ("GitHub Dark", not "GitHub").
    for card in &mut cards {
        let single = match (card.light, card.dark) {
            (Some(one), None) | (None, Some(one)) => Some(one),
            _ => None,
        };
        if let Some(one) = single {
            if card.label != DEFAULT_FAMILY_LABEL {
                card.label = one.name.clone();
            }
        }
    }
    cards.retain(|card| {
        query.is_empty()
            || card.label.to_lowercase().contains(&query)
            || card.members().any(|info| {
                info.name.to_lowercase().contains(&query) || info.id.to_lowercase().contains(&query)
            })
    });
    cards.sort_by(|a, b| {
        let rank = |card: &ThemeFamily| {
            if card.label == DEFAULT_FAMILY_LABEL && !card.custom {
                0
            } else if card.custom {
                2
            } else {
                1
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    cards
}

/// The family a theme belongs to (for editing or removing a pair).
pub fn family_of(themes: &'static [ThemeInfo], id: &str) -> Option<ThemeFamily> {
    families(themes, "")
        .into_iter()
        .find(|family| family.members().any(|info| info.id == id))
}

// ── The person's theme files ────────────────────────────────────────────────

fn themes_dir() -> PathBuf {
    dragent_paths::home().join("themes")
}

fn theme_path(id: &str) -> PathBuf {
    themes_dir().join(format!("{id}.yaml"))
}

/// A file-safe id from a theme name ("Rose Wood!" → "rose_wood").
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() {
        "custom_theme".to_string()
    } else {
        out
    }
}

/// `base`, or `base_2`, `base_3`… — the first id no theme has yet. `keep`
/// is an id being saved over (editing a theme keeps its file).
pub fn unique_id(themes: &[ThemeInfo], base: &str, keep: Option<&str>) -> String {
    let taken = |id: &str| {
        Some(id) != keep
            && (id == "dark"
                || id == "light"
                || id == crate::theme::PREVIEW_THEME_ID
                || themes.iter().any(|info| info.id == id))
    };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|id| !taken(id))
        .unwrap_or_else(|| base.to_string())
}

/// One palette to save: the theme as drawn, under its display name.
pub struct SavedPalette {
    pub name: String,
    pub theme: Theme,
    /// The file it replaces, when editing.
    pub replaces: Option<String>,
}

/// Write the person's theme files and read the library again. Returns
/// the ids written, in the order given.
pub fn save_palettes(palettes: &[SavedPalette]) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(themes_dir()).map_err(|_| crate::i18n::translate("settings.theme_library.couldnt-create-themes-folder", "Couldn’t create the themes folder."))?;
    let themes = Theme::all_infos();
    let mut written: Vec<String> = Vec::new();
    for palette in palettes {
        let id = match &palette.replaces {
            Some(id) => id.clone(),
            None => {
                let mut id = unique_id(themes, &slug(&palette.name), None);
                // Two new palettes in one save mustn't claim the same id.
                while written.contains(&id) {
                    id = unique_id(themes, &format!("{id}_2"), None);
                }
                id
            }
        };
        std::fs::write(
            theme_path(&id),
            Theme::theme_file(&palette.name, &palette.theme),
        )
        .map_err(|_| crate::i18n::translate("settings.theme_library.couldnt-save-the-theme-file", "Couldn’t save the theme file."))?;
        written.push(id);
    }
    Theme::reload_themes();
    Ok(written)
}

/// Remove the person's theme files and read the library again.
pub fn remove_themes(ids: &[&str]) -> Result<(), String> {
    for id in ids {
        match std::fs::remove_file(theme_path(id)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(crate::i18n::translate("settings.theme_library.couldnt-remove-the-theme-file", "Couldn’t remove the theme file.")),
        }
    }
    Theme::reload_themes();
    Ok(())
}

/// The text to export for a theme: its own file for the person's themes,
/// a fresh file for built-in ones.
pub fn export_text(info: &ThemeInfo) -> String {
    if info.custom {
        if let Ok(raw) = std::fs::read_to_string(theme_path(info.id)) {
            return raw;
        }
    }
    let mut theme = info.theme;
    theme.background = ColorU::new(
        theme.background.r,
        theme.background.g,
        theme.background.b,
        255,
    );
    Theme::theme_file(&info.name, &theme)
}

// ── Importing ───────────────────────────────────────────────────────────────

/// A theme read from a file or the clipboard, not saved yet.
#[derive(Clone, Debug)]
pub struct ImportedTheme {
    pub name: String,
    pub theme: Theme,
}

/// The person's own theme this import would replace (same file id).
pub fn import_conflict(imported: &ImportedTheme) -> Option<&'static str> {
    let id = slug(&imported.name);
    Theme::all_infos()
        .iter()
        .find(|info| info.custom && info.id == id)
        .map(|info| info.id)
}

/// Read a theme from text: a Dragent or Warp theme (YAML), or a VS Code
/// colour theme (JSON, comments and trailing commas allowed). `fallback`
/// names it when the text doesn't (usually the file name).
pub fn parse_import(text: &str, fallback: &str) -> Result<ImportedTheme, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(crate::i18n::translate("settings.theme_library.empty-import", "That’s empty. Choose a theme file or copy one first."));
    }
    if text.len() > 512 * 1024 {
        return Err(crate::i18n::translate("settings.theme_library.theme-too-large", "That theme is too large (512 KB max)."));
    }
    if let Some((name, theme)) = Theme::parse_theme_file(text) {
        let name = if name.trim().is_empty() {
            fallback.to_string()
        } else {
            name
        };
        return Ok(ImportedTheme {
            name: tidy_name(&name),
            theme: opaque(theme),
        });
    }
    if let Some(imported) = parse_vscode(text, fallback) {
        return Ok(imported);
    }
    Err(crate::i18n::translate("settings.theme_library.not-a-readable-theme", "That isn’t a theme Dragent can read. Use a Dragent or Warp .yaml theme, or a VS Code colour theme .json."))
}

fn tidy_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        crate::i18n::translate("settings.theme_library.imported-theme", "Imported theme")
    } else {
        name.chars().take(60).collect()
    }
}

fn opaque(mut theme: Theme) -> Theme {
    theme.background = ColorU::new(
        theme.background.r,
        theme.background.g,
        theme.background.b,
        255,
    );
    theme
}

/// Strip `//` and `/* */` comments and trailing commas (VS Code theme
/// files are JSONC), leaving strings alone.
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for next in chars.by_ref() {
                    if last == '*' && next == '/' {
                        break;
                    }
                    last = next;
                }
            }
            _ => out.push(c),
        }
    }
    // Trailing commas before a closing bracket.
    let mut cleaned = String::with_capacity(out.len());
    let bytes: Vec<char> = out.chars().collect();
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string {
            cleaned.push(c);
            if c == '\\' && i + 1 < bytes.len() {
                cleaned.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            cleaned.push(c);
        } else if c == ',' {
            let next = bytes[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                cleaned.push(c);
            }
        } else {
            cleaned.push(c);
        }
        i += 1;
    }
    cleaned
}

fn parse_vscode(text: &str, fallback: &str) -> Option<ImportedTheme> {
    let json: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).ok()?;
    let colors = json.get("colors")?.as_object()?;
    let color = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| colors.get(*key).and_then(|v| v.as_str()))
            .and_then(crate::theme::parse_hex_color)
    };
    let background = color(&[
        "editor.background",
        "terminal.background",
        "sideBar.background",
    ])?;
    let is_dark = match json.get("type").and_then(|v| v.as_str()) {
        Some(kind) if kind.contains("light") => false,
        Some(kind) if kind.contains("dark") => true,
        _ => luminance(background) < 0.5,
    };
    let foreground = color(&["editor.foreground", "foreground", "terminal.foreground"])
        .unwrap_or_else(|| derived_foreground(background, is_dark));
    let accent = color(&[
        "focusBorder",
        "button.background",
        "activityBarBadge.background",
        "textLink.foreground",
        "progressBar.background",
    ])
    .unwrap_or(if is_dark {
        Theme::dark().accent
    } else {
        Theme::light().accent
    });
    let mut theme = Theme::from_seed(
        crate::theme::PREVIEW_THEME_ID,
        background,
        foreground,
        accent,
        is_dark,
        Theme::baseline_contrast(is_dark),
    );
    let names = [
        "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
    ];
    for (i, name) in names.iter().enumerate() {
        if let Some(c) = color(&[&format!("terminal.ansi{name}")]) {
            theme.ansi_normal[i] = c;
        }
        if let Some(c) = color(&[&format!("terminal.ansiBright{name}")]) {
            theme.ansi_bright[i] = c;
        }
    }
    let name = json
        .get("name")
        .or_else(|| json.get("displayName"))
        .and_then(|v| v.as_str())
        .unwrap_or(fallback);
    Some(ImportedTheme {
        name: tidy_name(name),
        theme,
    })
}

// ── Colour helpers for the editor ───────────────────────────────────────────

/// Relative brightness, 0 (black) to 1 (white).
pub fn luminance(color: ColorU) -> f32 {
    (0.2126 * color.r as f32 + 0.7152 * color.g as f32 + 0.0722 * color.b as f32) / 255.0
}

/// `from` moved toward `to` by `amount` (0..1).
pub fn mix(from: ColorU, to: ColorU, amount: f32) -> ColorU {
    let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    ColorU::new(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
        255,
    )
}

/// The ink a background gets when only background and accent are chosen:
/// near-white on dark, near-black on light, tinted a little by the surface.
pub fn derived_foreground(background: ColorU, is_dark: bool) -> ColorU {
    if is_dark {
        mix(ColorU::new(0xfc, 0xfc, 0xfc, 255), background, 0.06)
    } else {
        mix(ColorU::new(0x0d, 0x0d, 0x0d, 255), background, 0.08)
    }
}

/// Quick picks under the editor's colour fields.
pub fn background_presets(appearance: Appearance) -> [ColorU; 8] {
    let c = |rgb: u32| ColorU::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
    match appearance {
        Appearance::Dark => [
            c(0x111111),
            c(0x0d1117),
            c(0x1e1e2e),
            c(0x181a1f),
            c(0x1a1b26),
            c(0x14201b),
            c(0x231a1a),
            c(0x202020),
        ],
        Appearance::Light => [
            c(0xffffff),
            c(0xfafaf7),
            c(0xf6f8fa),
            c(0xfdf6e3),
            c(0xf4f1ec),
            c(0xeff1f5),
            c(0xf2f7f2),
            c(0xfbf1f1),
        ],
    }
}

pub fn accent_presets() -> [ColorU; 8] {
    let c = |rgb: u32| ColorU::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
    [
        c(0xf2612d),
        c(0x3b82f6),
        c(0x8b5cf6),
        c(0xec4899),
        c(0x10b981),
        c(0x14b8a6),
        c(0xeab308),
        c(0xef4444),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_labels_drop_the_light_and_dark_words() {
        assert_eq!(family_label("Gruvbox Light"), "Gruvbox");
        assert_eq!(family_label("Ayu Dark"), "Ayu");
        assert_eq!(family_label("Dark"), "");
        assert_eq!(family_label("Neon Tide"), "Neon Tide");
    }

    #[test]
    fn bundled_pairs_share_one_card_and_dragent_comes_first() {
        let cards = families(Theme::all_infos(), "");
        let first = &cards[0];
        assert_eq!(first.label, DEFAULT_FAMILY_LABEL);
        assert_eq!(first.light.map(|info| info.id), Some("light"));
        assert_eq!(first.dark.map(|info| info.id), Some("dark"));
        let gruvbox = cards
            .iter()
            .find(|card| card.label == "Gruvbox")
            .expect("gruvbox pair");
        assert!(gruvbox.light.is_some() && gruvbox.dark.is_some());
        // Every theme is on exactly one card.
        let listed: usize = cards.iter().map(|card| card.members().count()).sum();
        assert_eq!(listed, Theme::all_infos().len());
    }

    #[test]
    fn a_lone_half_keeps_its_full_name() {
        let cards = families(Theme::all_infos(), "github");
        assert!(cards.iter().any(|card| card.label == "GitHub Dark"));
    }

    #[test]
    fn slugs_are_file_safe() {
        assert_eq!(slug("Rose Wood!"), "rose_wood");
        assert_eq!(slug("  "), "custom_theme");
        assert_eq!(slug("Ünïcode Theme"), "n_code_theme");
    }

    #[test]
    fn unique_ids_skip_taken_names() {
        let themes = Theme::all_infos();
        assert_eq!(unique_id(themes, "dark", None), "dark_2");
        assert_eq!(unique_id(themes, "dark", Some("dark")), "dark");
        assert_eq!(
            unique_id(themes, "brand_new_theme", None),
            "brand_new_theme"
        );
    }

    #[test]
    fn hex_colours_parse_in_every_short_form() {
        use crate::theme::parse_hex_color;
        assert_eq!(
            parse_hex_color("#fff"),
            Some(ColorU::new(255, 255, 255, 255))
        );
        assert_eq!(
            parse_hex_color("0d1117"),
            Some(ColorU::new(13, 17, 23, 255))
        );
        assert_eq!(
            parse_hex_color("#0d1117ff"),
            Some(ColorU::new(13, 17, 23, 255))
        );
        assert_eq!(parse_hex_color("#12"), None);
        assert_eq!(parse_hex_color("zzzzzz"), None);
    }

    #[test]
    fn theme_files_round_trip() {
        let theme = Theme::from_seed(
            crate::theme::PREVIEW_THEME_ID,
            ColorU::new(20, 20, 30, 255),
            ColorU::new(240, 240, 240, 255),
            ColorU::new(59, 130, 246, 255),
            true,
            55.0,
        );
        let text = Theme::theme_file("Night Ink", &theme);
        let imported = parse_import(&text, "fallback").expect("reads back");
        assert_eq!(imported.name, "Night Ink");
        assert_eq!(imported.theme.background, theme.background);
        assert_eq!(imported.theme.accent, theme.accent);
        assert!(imported.theme.is_dark);
        assert_eq!(imported.theme.contrast_value, 55.0);
    }

    #[test]
    fn vscode_themes_import_with_comments_and_trailing_commas() {
        let text = r##"{
            // A VS Code theme
            "name": "Harbor Light",
            "type": "light",
            "colors": {
                "editor.background": "#fafafa", /* surface */
                "editor.foreground": "#222222",
                "focusBorder": "#0a84ff",
                "terminal.ansiRed": "#d70000",
            },
        }"##;
        let imported = parse_import(text, "file").expect("vscode theme");
        assert_eq!(imported.name, "Harbor Light");
        assert!(!imported.theme.is_dark);
        assert_eq!(imported.theme.accent, ColorU::new(0x0a, 0x84, 0xff, 255));
        assert_eq!(imported.theme.ansi_normal[1], ColorU::new(0xd7, 0, 0, 255));
    }

    #[test]
    fn junk_is_refused_with_a_reason() {
        assert!(parse_import("", "x").is_err());
        assert!(parse_import("hello: world", "x").is_err());
    }
}
