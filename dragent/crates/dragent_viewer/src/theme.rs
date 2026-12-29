//! Dragent UI + terminal theme tokens.

use warpui::color::ColorU;

pub const WORKSPACE_PADDING: f32 = 1.0;
pub const HEADER_BAR_HEIGHT: f32 = 42.0;
pub const CONTENT_HEADER_HEIGHT: f32 = 36.0;
pub const HEADER_SEARCH_MAX_WIDTH: f32 = 420.0;
pub const HEADER_ICON_PADDING: f32 = 5.0;
pub const TAB_BAR_BORDER_HEIGHT: f32 = 1.0;
pub const PANEL_HEADER_HEIGHT: f32 = 34.0;
pub const DEFAULT_LEFT_PANEL_WIDTH: f32 = 276.0;
/// The default before 2026-11: a sidebar never resized still has it saved,
/// and moves to the new default.
pub const PREVIOUS_LEFT_PANEL_WIDTH: f32 = 230.0;
pub const DEFAULT_RIGHT_PANEL_WIDTH: f32 = 230.0;
pub const MIN_PANEL_WIDTH: f32 = 220.0;
pub const TERMINAL_PADDING_LEFT: f32 = 16.0;
/// Side padding around a full-screen program (alternate screen): none, so
/// vim, htop and agent TUIs use the pane's whole width.
pub const ALT_SCREEN_PADDING_X: f32 = 0.0;
pub const INPUT_BOX_RADIUS: f32 = 8.0;
pub const INPUT_BOX_MARGIN: f32 = 8.0;
pub const INPUT_MIN_HEIGHT: f32 = 44.0;
pub const INPUT_FONT_SIZE: f32 = 14.0;
pub const COMPLETION_MODAL_MAX_HEIGHT: f32 = 280.0;

pub const UI_FONT_SIZE: f32 = 14.0;
/// Default terminal mono size — the effective size is user-configurable, read
/// it via [`mono_font_size`].
pub const MONO_FONT_SIZE: f32 = 14.0;
/// Default terminal line-height ratio (matches warpui's
/// DEFAULT_UI_LINE_HEIGHT_RATIO); effective value via
/// [`terminal_line_height_ratio`].
pub const TERMINAL_LINE_HEIGHT_RATIO: f32 = 1.15;
/// First-run application theme and fallback when a persisted/custom theme can
/// no longer be resolved. Existing user selections are never replaced, but a
/// settings file still on an earlier default moves to this one on upgrade:
/// when changing it, add the old id to `RETIRED_DEFAULT_THEMES` in the app's
/// `setup/settings.rs`. Dragent's own dark theme ([`Theme::dark`]).
pub const DEFAULT_THEME_ID: &str = "dark";

// ── Typography ────────────────────────────────────────────────────────────────
//
// Four kinds of text, each sized on its own (Settings → Appearance →
// Typography): the interface, the prompt box, code (editors, diffs, code
// blocks) and the terminal. Stored as f32 bit patterns in atomics so render
// paths can read them every frame without locking; 0 = "not set yet", which
// falls back to the defaults.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

mod contrast;
mod house;
use contrast::{QUIET_TEXT_CONTRAST, SECONDARY_TEXT_CONTRAST};

/// The interface size every interface step is measured from.
pub const INTERFACE_BASE: f32 = 13.0;

/// Corners of a card on a page.
pub const CARD_RADIUS: f32 = 16.0;
/// Corners of a button: fully round, whatever its height.
pub const PILL: warpui_core::scene::Radius = warpui_core::scene::Radius::Percentage(50.0);

static MONO_FONT_SIZE_BITS: AtomicU32 = AtomicU32::new(0);
static LINE_HEIGHT_RATIO_BITS: AtomicU32 = AtomicU32::new(0);
static INTERFACE_SIZE_BITS: AtomicU32 = AtomicU32::new(0);
static PROMPT_SIZE_BITS: AtomicU32 = AtomicU32::new(0);
static CODE_SIZE_BITS: AtomicU32 = AtomicU32::new(0);
static CHAT_SIZE_BITS: AtomicU32 = AtomicU32::new(0);
static CHAT_LANE_BITS: AtomicU32 = AtomicU32::new(0);

/// The widest an agent chat's conversation gets, unless the person chose
/// another width.
pub const CHAT_LANE: f32 = 736.0;

fn read_size(bits: &AtomicU32, default: f32) -> f32 {
    match bits.load(Ordering::Relaxed) {
        0 => default,
        bits => f32::from_bits(bits),
    }
}

/// Effective terminal font size (user setting, or the default).
pub fn mono_font_size() -> f32 {
    read_size(&MONO_FONT_SIZE_BITS, MONO_FONT_SIZE)
}

/// Effective terminal line-height ratio (user setting, or the default).
pub fn terminal_line_height_ratio() -> f32 {
    read_size(&LINE_HEIGHT_RATIO_BITS, TERMINAL_LINE_HEIGHT_RATIO)
}

/// The interface base size (13 px unless the person changed it).
pub fn interface_font_size() -> f32 {
    read_size(&INTERFACE_SIZE_BITS, INTERFACE_BASE)
}

/// The prompt box's text size.
pub fn prompt_font_size() -> f32 {
    read_size(&PROMPT_SIZE_BITS, INTERFACE_BASE)
}

/// Code's text size: editors, diffs, code blocks.
pub fn code_font_size() -> f32 {
    read_size(&CODE_SIZE_BITS, MONO_FONT_SIZE)
}

/// Scale a size designed at the 14 px terminal default by the terminal
/// font size: terminal output and the surfaces drawn in its grid.
pub fn scaled_mono(px_at_default: f32) -> f32 {
    px_at_default * (mono_font_size() / MONO_FONT_SIZE)
}

/// The size of the messages in an agent chat: the person's choice, or one
/// step up from the interface size.
pub fn chat_font_size() -> f32 {
    read_size(&CHAT_SIZE_BITS, type_scale::large())
}

/// The widest an agent chat's conversation gets.
pub fn chat_lane() -> f32 {
    read_size(&CHAT_LANE_BITS, CHAT_LANE)
}

/// Scale an interface measurement designed at the 13 px base by the
/// interface size. The terminal size has no say here.
pub fn scaled(px_at_default: f32) -> f32 {
    px_at_default * font_scale()
}

/// How much the interface size enlarges interface text over its 13 px base.
pub fn font_scale() -> f32 {
    interface_font_size() / INTERFACE_BASE
}

/// How much the prompt size enlarges prompt text over the 13 px base.
pub fn prompt_scale() -> f32 {
    prompt_font_size() / INTERFACE_BASE
}

/// How much the code size enlarges code over the 14 px default.
pub fn code_scale() -> f32 {
    code_font_size() / MONO_FONT_SIZE
}

/// The size to draw interface text written at `px`. Sizes snap to the type
/// scale (see [`type_scale`]): anything under 13 moves up to the next whole
/// step, 13.x rounds up, and display sizes (14 and up) stay as written; the
/// result follows the interface size. Prefer the named steps in
/// [`type_scale`] in new code.
pub fn text_size(px: f32) -> f32 {
    scaled(type_scale_step(px))
}

fn type_scale_step(px: f32) -> f32 {
    if px < 13.0 {
        (px + 1.0).floor()
    } else if px < 14.0 {
        px.ceil()
    } else {
        px
    }
}

/// The interface type scale: one base size and fixed steps from it, all
/// following the interface size setting. Every interface text should use
/// one of these; a size between steps is a size nobody chose.
pub mod type_scale {
    use super::interface_font_size;

    fn step(ratio: f32, min: f32) -> f32 {
        (interface_font_size() * ratio).round().max(min)
    }

    /// Body text, list rows, buttons, inputs (13 px at the default).
    pub fn body() -> f32 {
        interface_font_size()
    }
    /// Emphasised rows and small headings (14 px).
    pub fn large() -> f32 {
        step(1.08, interface_font_size())
    }
    /// Secondary lines under a row, descriptions (12 px).
    pub fn small() -> f32 {
        step(0.92, 10.0)
    }
    /// Captions, metadata, badges, section labels (11 px).
    pub fn caption() -> f32 {
        step(0.84, 10.0)
    }
    /// The smallest readable text: counters, keycaps (10 px).
    pub fn tiny() -> f32 {
        step(0.76, 9.0)
    }
    /// Card and section headings, question text (15 px).
    pub fn heading() -> f32 {
        step(1.15, 12.0)
    }
    /// A page or dialog title (17 px).
    pub fn title() -> f32 {
        step(1.3, 14.0)
    }
    /// A prominent page title or empty-state heading (20 px).
    pub fn headline() -> f32 {
        step(1.5, 16.0)
    }
    /// A large display heading (22 px).
    pub fn display() -> f32 {
        step(1.7, 18.0)
    }
    /// The biggest text: welcome and sign-in screens (29 px).
    pub fn hero() -> f32 {
        step(2.2, 22.0)
    }
}

static TYPOGRAPHY_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Changes whenever the size, line height, family or weight of text
/// changes. Anything that keeps shaped text or a size it computed earlier
/// compares this with the value it saw then.
pub fn typography_generation() -> u64 {
    TYPOGRAPHY_GENERATION.load(Ordering::Relaxed) + warpui_core::fonts::roles::generation()
}

/// The text sizes and the terminal's line height, as the settings hold them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSizes {
    pub interface: f32,
    pub prompt: f32,
    pub code: f32,
    pub terminal: f32,
    pub terminal_line_height: f32,
    /// An agent chat's messages; `None` follows the interface size.
    pub chat: Option<f32>,
    /// The widest an agent chat's conversation gets.
    pub chat_lane: f32,
}

/// Publish the person's text sizes for every render path. The line height
/// is the terminal's alone: interface text keeps the framework's own
/// spacing whatever the terminal uses.
pub fn set_typography(sizes: TextSizes) {
    let mut changed = false;
    for (bits, value) in [
        (&MONO_FONT_SIZE_BITS, sizes.terminal.max(1.0)),
        (&LINE_HEIGHT_RATIO_BITS, sizes.terminal_line_height.max(0.5)),
        (&INTERFACE_SIZE_BITS, sizes.interface.max(1.0)),
        (&PROMPT_SIZE_BITS, sizes.prompt.max(1.0)),
        (&CODE_SIZE_BITS, sizes.code.max(1.0)),
        (&CHAT_LANE_BITS, sizes.chat_lane.max(1.0)),
        // 0 reads as "not chosen".
        (&CHAT_SIZE_BITS, sizes.chat.map_or(0.0, |size| size.max(1.0))),
    ] {
        let value = value.to_bits();
        changed |= bits.swap(value, Ordering::Relaxed) != value;
    }
    if changed {
        TYPOGRAPHY_GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name: &'static str,
}

pub const THEME_PRESETS: &[ThemePreset] = &[
    ThemePreset {
        id: "dark",
        name: "Dragent Dark",
    },
    ThemePreset {
        id: "ayu_dark",
        name: "Ayu Dark",
    },
    ThemePreset {
        id: "light",
        name: "Light",
    },
    ThemePreset {
        id: "dracula",
        name: "Dracula",
    },
    ThemePreset {
        id: "gruvbox_light",
        name: "Gruvbox Light",
    },
    ThemePreset {
        id: "dracula",
        name: "Dracula",
    },
    ThemePreset {
        id: "neon_tide",
        name: "Neon Tide",
    },
];

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub id: &'static str,
    pub background: ColorU,
    pub foreground: ColorU,
    pub accent: ColorU,
    /// True for dark themes (drives light/dark-sensitive UI + preview grouping).
    pub is_dark: bool,
    /// ANSI 0–7: black, red, green, yellow, blue, magenta, cyan, white.
    pub ansi_normal: [ColorU; 8],
    /// ANSI 8–15 (bright variants, same order).
    pub ansi_bright: [ColorU; 8],
    /// Contrast this theme is drawn at (0–100); the tone recipes scale
    /// by its curved strength. The built-in dark/light themes carry 0,
    /// matching the reference seeds they are drawn from.
    pub contrast_value: f32,
    /// Translucent material limited to the sidebar/rail glass: window and
    /// content surfaces stay opaque while sidebars still reveal the
    /// background. Set by `with_window_material`.
    pub sidebar_only_glass: bool,
    /// The window material is Translucent (at any opacity, 100% included).
    /// Glass is decided by this, not by the background's alpha, so a
    /// translucent window at full opacity still takes the glass recipes.
    pub translucent: bool,
}

/// One GitHub syntax palette (0xRRGGBB): code is coloured with GitHub Dark
/// or GitHub Light by the theme's variant, as the reference does for parity
/// with git tooling, whatever the theme.
struct SyntaxColors {
    comment: u32,
    keyword: u32,
    function: u32,
    type_name: u32,
    string: u32,
    constant: u32,
}

const GITHUB_DARK: SyntaxColors = SyntaxColors {
    comment: 0x8b949e,
    keyword: 0xff7b72,
    function: 0xd2a8ff,
    type_name: 0xffa657,
    string: 0xa5d6ff,
    constant: 0x79c0ff,
};

const GITHUB_LIGHT: SyntaxColors = SyntaxColors {
    comment: 0x6e7781,
    keyword: 0xcf222e,
    function: 0x8250df,
    type_name: 0x953800,
    string: 0x0a3069,
    constant: 0x0550ae,
};

impl Theme {
    /// Terminal colours by the reference recipe, so every theme's terminal
    /// matches its chrome: black and bright black are the theme's tertiary
    /// and secondary ink on its surface, blue and cyan its accent, yellow the
    /// warning colour for its variant. Red, green and magenta stay the
    /// theme's own (its diff and highlight hues). White (7/15) stays LIGHT in
    /// both schemes: TUIs also use it as a background, so mapping it to a
    /// light theme's dark ink would paint their whole screen black.
    pub fn with_reference_ansi(mut self) -> Self {
        let mix = |from: ColorU, to: ColorU, amount: f32| {
            let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
            ColorU::new(
                channel(from.r, to.r),
                channel(from.g, to.g),
                channel(from.b, to.b),
                255,
            )
        };
        let surface = ColorU::new(self.background.r, self.background.g, self.background.b, 255);
        let (tertiary, secondary) = if self.is_dark {
            (0.33, 0.58)
        } else {
            (0.50, 0.60)
        };
        let warning = if self.is_dark {
            c(0xf5, 0xb4, 0x4a)
        } else {
            c(0xd9, 0x77, 0x06)
        };
        for (slots, black) in [
            (
                &mut self.ansi_normal,
                mix(surface, self.foreground, tertiary),
            ),
            (
                &mut self.ansi_bright,
                mix(surface, self.foreground, secondary),
            ),
        ] {
            slots[0] = black;
            slots[3] = warning;
            slots[4] = self.accent;
            slots[6] = self.accent;
            // ANSI "white" is a light colour, not the ink: an app may paint
            // it as a background (a light-theme TUI does exactly that).
            slots[7] = if self.is_dark { self.foreground } else { WHITE };
        }
        self
    }

    /// The colour for a code token (before any contrast adjustment).
    pub fn code_token_color(&self, kind: dragent_editor::TokenKind) -> ColorU {
        use dragent_editor::TokenKind;
        let palette = if self.is_dark {
            &GITHUB_DARK
        } else {
            &GITHUB_LIGHT
        };
        let hex = |rgb: u32| ColorU::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
        match kind {
            TokenKind::Comment => hex(palette.comment),
            TokenKind::Keyword | TokenKind::Operator => hex(palette.keyword),
            TokenKind::Function | TokenKind::Macro => hex(palette.function),
            TokenKind::Type => hex(palette.type_name),
            TokenKind::String => hex(palette.string),
            TokenKind::Number | TokenKind::Constant | TokenKind::Property => hex(palette.constant),
            TokenKind::Delimiter => self.foreground,
        }
    }
}

fn c(r: u8, g: u8, b: u8) -> ColorU {
    ColorU::new(r, g, b, 255)
}

impl Default for Theme {
    fn default() -> Self {
        Self::from_id(DEFAULT_THEME_ID)
    }
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            id: "dark",
            // The reference dark seed: near-black surface, near-white ink,
            // orange accent, at zero contrast — every derived tone then
            // comes from the shared recipes in this file.
            background: c(0x11, 0x11, 0x11),
            foreground: c(0xfc, 0xfc, 0xfc),
            accent: c(0xf2, 0x61, 0x2d),
            is_dark: true,
            contrast_value: 0.0,
            // ANSI slots follow the reference mapping: black/bright-black
            // are the tertiary/secondary ink tones composited on the
            // surface, blue/cyan are the accent, green is the calmed
            // diff-added green, yellow the warning colour.
            ansi_normal: [
                c(94, 94, 94),
                c(0xe0, 0x2e, 0x2a),
                c(0x00, 0x85, 0x34),
                c(0xf5, 0xb4, 0x4a),
                c(0xf2, 0x61, 0x2d),
                c(0xb0, 0x6d, 0xff),
                c(0xf2, 0x61, 0x2d),
                c(0xfc, 0xfc, 0xfc),
            ],
            ansi_bright: [
                c(153, 153, 153),
                c(0xe0, 0x2e, 0x2a),
                c(0x00, 0x85, 0x34),
                c(0xf5, 0xb4, 0x4a),
                c(0xf2, 0x61, 0x2d),
                c(0xb0, 0x6d, 0xff),
                c(0xf2, 0x61, 0x2d),
                c(0xfc, 0xfc, 0xfc),
            ],
            sidebar_only_glass: false,
            translucent: false,
        }
    }

    pub fn light() -> Self {
        Self {
            id: "light",
            // The reference light seed: pure white surface, warm near-black
            // ink, burnt-orange accent, at zero contrast.
            background: c(0xff, 0xff, 0xff),
            foreground: house::LIGHT_INK,
            accent: c(0xb4, 0x53, 0x1c),
            is_dark: false,
            contrast_value: 0.0,
            ansi_normal: [
                house::LIGHT_INK,
                c(0xb3, 0x35, 0x2c),
                c(0x26, 0x79, 0x4a),
                c(0x94, 0x69, 0x0a),
                c(0xb4, 0x53, 0x1c),
                c(0x75, 0x1e, 0xd9),
                c(0xb4, 0x53, 0x1c),
                c(0xd0, 0xd0, 0xd0),
            ],
            ansi_bright: [
                c(110, 110, 110),
                c(0xb3, 0x35, 0x2c),
                c(0x26, 0x79, 0x4a),
                c(0x94, 0x69, 0x0a),
                c(0xb4, 0x53, 0x1c),
                c(0x75, 0x1e, 0xd9),
                c(0xb4, 0x53, 0x1c),
                c(0xff, 0xff, 0xff),
            ],
            sidebar_only_glass: false,
            translucent: false,
        }
    }

    /// All available themes (built-in `dark`/`light` + the bundled Warp catalog +
    /// any user themes in `~/.dragent/themes/`), for the settings picker.
    pub fn all_infos() -> &'static [ThemeInfo] {
        registry::registry()
    }

    /// A small curated preset set (used by onboarding). The full catalog is
    /// [`all_infos`].
    pub fn presets() -> &'static [ThemePreset] {
        THEME_PRESETS
    }

    /// The background image (if any) for the theme with this id.
    pub fn bg_image_for(id: &str) -> Option<&'static BgImage> {
        registry::registry()
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.bg_image.as_ref())
    }

    /// Draw `theme` under [`PREVIEW_THEME_ID`] (the theme editor's live
    /// draft), or stop with `None`.
    pub fn set_preview(theme: Option<Theme>) {
        *PREVIEW_THEME
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = theme.map(|theme| Theme {
            id: PREVIEW_THEME_ID,
            ..theme
        });
    }

    /// Read the themes folder again, after a theme file was saved, imported
    /// or removed.
    pub fn reload_themes() {
        registry::reload();
    }

    /// The text of a theme file holding `theme` under `name`.
    pub fn theme_file(name: &str, theme: &Theme) -> String {
        registry::theme_file(name, theme)
    }

    /// Read a theme file (Dragent or Warp YAML) into its name and theme.
    pub fn parse_theme_file(raw: &str) -> Option<(String, Theme)> {
        registry::parse_theme_file(PREVIEW_THEME_ID, raw)
    }

    /// A theme from its three seed colours: surface, ink and accent, at
    /// `contrast`. Terminal colours follow the built-in theme of the same
    /// kind, then the reference recipe that ties them to the seeds.
    pub fn from_seed(
        id: &'static str,
        background: ColorU,
        foreground: ColorU,
        accent: ColorU,
        is_dark: bool,
        contrast: f32,
    ) -> Self {
        let base = if is_dark { Self::dark() } else { Self::light() };
        Self {
            id,
            background,
            foreground,
            accent,
            is_dark,
            contrast_value: contrast.clamp(0.0, 100.0),
            ..base
        }
        .with_reference_ansi()
    }

    /// The contrast a theme of this kind is drawn at when it sets none.
    pub fn baseline_contrast(is_dark: bool) -> f32 {
        if is_dark {
            CONTRAST_BASELINE_DARK
        } else {
            CONTRAST_BASELINE_LIGHT
        }
    }

    /// Resolve a theme by its id (filename stem, or `dark`/`light`).
    pub fn from_id(id: &str) -> Self {
        if id == PREVIEW_THEME_ID {
            if let Some(theme) = *PREVIEW_THEME.read().unwrap_or_else(|p| p.into_inner()) {
                return theme;
            }
        }
        if id == "light" {
            return Self::light();
        }
        if id == "dark" {
            return Self::dark();
        }
        registry::registry()
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.theme)
            .or_else(|| {
                registry::registry()
                    .iter()
                    .find(|t| t.id == DEFAULT_THEME_ID)
                    .map(|t| t.theme)
            })
            // Keep startup recoverable if the bundled catalog itself cannot
            // be loaded; this built-in palette has no asset dependency.
            .unwrap_or_else(Self::dark)
    }

    // ── Surface, text and border tones ──────────────────────────────────────
    //
    // Every tone below comes from three theme colours: the background
    // ("surface"), the foreground ("ink") and the accent, plus a contrast
    // value. Dark and light themes use different recipes: dark themes push
    // the window body and the sidebar TOWARD BLACK and lift raised surfaces
    // only a little toward the ink; light themes darken the body and
    // the raised surfaces toward the ink: on a white background nothing can
    // be lifted toward white. Only what floats (menus, popovers) stays white,
    // set off by its border and shadow. Pure black and
    // white are the only fixed colours, and only as mix anchors.
    //
    // `s` is the contrast strength ([`Theme::contrast_strength`]): 0.60 for
    // dark and 0.45 for light at the baseline contrast (60 dark / 45 light),
    // which every theme uses until it carries a contrast of its own.
    //
    // | Role                      | Token it plays               | Dark                               | Light                                  |
    // |---------------------------|------------------------------|------------------------------------|----------------------------------------|
    // | window_background         | surface-under (window body)  | surface → black 16 % (+0.15 %/pt)  | surface → ink 4 % (+0.12 %/pt)         |
    // | sidebar_background        | sidebar glass                | surface 80 % + black 20 %          | surface                                |
    // | app_rail_background       | rail shell (window band)     | = window body                      | = window body                          |
    // | app_rail_edge             | rail inset border            | rail → white 9 %                   | rail → black 10 %                      |
    // | app_rail_icon             | icon tertiary                | ink α 0.45 + 0.10 s                | ink α 0.45 + 0.10 s                    |
    // | app_rail_button_fill      | button tertiary hover        | rail → ink 0.05 + 0.03 s           | rail → ink 0.08 + 0.04 s               |
    // | panel_background, block_background | panel / card        | surface → ink 0.03 + 0.03 s        | surface → ink 2.5 %                    |
    // | surface_1, fg_overlay_1   | elevated secondary           | surface → ink 0.04 + 0.05 s        | surface → ink 4 %                      |
    // | surface_2                 | dark: elevated primary; light: tertiary hover | surface → ink 0.08 + 0.08 s | surface → ink 6 %           |
    // | surface_3                 | tertiary active on surface_2 / surface | surface_2 → ink 0.07 + 0.05 s | surface → ink 9.5 %            |
    // | sidebar_menu_background   | popover (elevated primary)   | surface → ink 0.08 + 0.08 s        | surface → white 0.16 + 0.12 s          |
    // | sidebar_menu_hover        | button tertiary hover on it  | menu → ink 0.05 + 0.03 s           | menu → ink 0.08 + 0.04 s               |
    // | sidebar_row_hover         | sidebar accent (secondary hover) | sidebar → ink 0.06 + 0.03 s    | sidebar → ink 5 %                      |
    // | sidebar_row_active        | sidebar selected (secondary) | sidebar → ink 0.04 + 0.02 s        | sidebar → ink 7 %                      |
    // | outline                   | border, composited           | surface → ink 0.10 + 0.04 s        | surface → ink 0.14 + 0.04 s            |
    // | border                    | border heavy, composited     | surface → ink 0.16 + 0.06 s        | surface → ink 0.17 + 0.06 s            |
    // | usage_bar_track           | border over the menu         | menu → ink 0.10 + 0.04 s           | menu → ink 0.09 + 0.04 s               |
    // | surface_overlay           | button tertiary hover (α)    | ink α 0.05 + 0.03 s                | ink α 0.08 + 0.04 s                    |
    // | main_text                 | text foreground              | ink                                | ink                                    |
    // | sub_text                  | text secondary               | ink α 0.65 + 0.10 s                | ink α 0.65 + 0.10 s                    |
    // | disabled_text             | text tertiary                | ink α 0.42 + 0.13 s                | ink α 0.45 + 0.10 max(s, 0.45)         |
    // | accent_bg                 | accent background            | black → accent 0.20 + 0.08 s       | surface → accent 0.11 + 0.04 s         |
    //
    // | content_background        | content surface (panes, pages) | = window body                    | surface                                |
    //
    // Every pane and full-window page (terminal and its grid, editor, file
    // and diff views, browser chrome, right sidebar, Settings, Tasks, …)
    // sits on the content surface ([`Theme::content_background`],
    // [`Theme::pane_surface`], [`Theme::solid_background`]), so in dark
    // themes they share the window body's tone instead of reading lighter.
    // Raised tones (cards, inputs, menus, hovers) still start from the plain
    // surface, so they read as raised on it. Surfaces that reveal a theme
    // background image (window body, sidebar, rail, panel, block, content)
    // still go through [`Theme::glass`].

    /// The contrast this theme is drawn at, on the 0–100 scale.
    pub fn contrast(&self) -> f32 {
        self.contrast_value
    }

    /// The contrast as the strength the tone recipes scale by: a curve
    /// that equals contrast / 100 at the baseline, eases off below it and
    /// steepens above it.
    pub fn contrast_strength(&self) -> f32 {
        let baseline = self.contrast_baseline();
        let value = self.contrast();
        let curved = value / 100.0 + (value - baseline) / 60.0 * CONTRAST_CURVE_BELOW;
        if value <= baseline {
            curved
        } else {
            baseline / 100.0 + (curved - baseline / 100.0) * CONTRAST_CURVE_ABOVE
        }
    }

    fn contrast_baseline(&self) -> f32 {
        if self.is_dark {
            CONTRAST_BASELINE_DARK
        } else {
            CONTRAST_BASELINE_LIGHT
        }
    }

    /// The theme's background, opaque: the "surface" every tone starts from.
    fn surface(&self) -> ColorU {
        ColorU::new(self.background.r, self.background.g, self.background.b, 255)
    }

    /// The theme's foreground, opaque: the "ink" tones lift toward.
    fn ink(&self) -> ColorU {
        ColorU::new(self.foreground.r, self.foreground.g, self.foreground.b, 255)
    }

    /// Picks the dark or the light recipe's amount at this contrast.
    fn by_kind(&self, dark: (f32, f32), light: (f32, f32)) -> f32 {
        let (base, step) = if self.is_dark { dark } else { light };
        base + step * self.contrast_strength()
    }

    /// The window body (dark: toward black, light: a touch toward the ink).
    fn surface_under(&self) -> ColorU {
        let offset = self.contrast() - self.contrast_baseline();
        if self.is_dark {
            blend(self.surface(), BLACK, 0.16 + offset * 0.0015)
        } else {
            blend(self.surface(), self.shade(), 0.04 + offset * 0.0012)
        }
    }

    /// The content surface's opaque tone: the primary surface itself in
    /// both modes (the darker under-surface is only the window body
    /// behind the panes). Sidebar and content share it, as in the
    /// reference chrome: one primary surface, separated by borders.
    fn content_tone(&self) -> ColorU {
        self.surface()
    }

    /// Popover / menu surface: the most raised opaque tone.
    fn elevated_primary(&self) -> ColorU {
        if self.is_dark {
            blend(
                self.surface(),
                self.ink(),
                self.by_kind((0.08, 0.08), (0.0, 0.0)),
            )
        } else {
            blend(
                self.surface(),
                WHITE,
                self.by_kind((0.0, 0.0), (0.16, 0.12)),
            )
        }
    }

    /// Hover fill of a borderless (tertiary) button, as an ink amount.
    fn tertiary_hover(&self) -> f32 {
        self.by_kind((0.05, 0.03), (0.08, 0.04))
    }

    /// The sidebar/panel opaque tone before glass is applied: the
    /// primary surface in light themes, lifted 1.7% toward white in
    /// dark ones — the panel block reads one step above the content
    /// while staying essentially the same colour.
    fn sidebar_tone(&self) -> ColorU {
        if self.is_dark {
            blend(self.surface(), WHITE, 0.017)
        } else {
            self.surface()
        }
    }

    /// The rail shell tone: the surface mixed a few percent toward
    /// white (dark) or black (light), so the rail + header band reads
    /// one step apart from panels and content.
    fn app_rail_tone(&self) -> ColorU {
        if self.is_dark {
            blend(self.surface(), WHITE, 0.05)
        } else {
            blend(self.surface(), BLACK, 0.03)
        }
    }

    /// Window body behind the panes and around the inset blocks.
    pub fn window_background(&self) -> ColorU {
        if self.sidebar_only_glass {
            // Sidebar-only glass: the same single coat on the body, under
            // the clear rail, header, sidebar and tray; the content panes
            // stay opaque on top of it.
            self.glass_sidebar(self.glass_coat())
        } else if self.whole_window_glass() {
            // Whole-window glass: ONE coat (the deepened glass colour at
            // the material alpha) over the desktop/image behind the window.
            self.glass(self.glass_coat())
        } else {
            self.glass(self.surface_under())
        }
    }

    /// Fill of every pane and full-window page (terminal, editor, browser,
    /// right sidebar, Settings, Tasks, …) and the terminal's default cell
    /// background. Glass, so a background image shows through it.
    pub fn content_background(&self) -> ColorU {
        // A translucent window paints its one coat on the body; content
        // stays clear over it (no second coat), as the reference does.
        if self.translucent && !self.sidebar_only_glass {
            ColorU::new(0, 0, 0, 0)
        } else {
            self.glass(self.content_tone())
        }
    }

    /// Subtle raised fill (inputs, chips, code wells).
    pub fn surface_1(&self) -> ColorU {
        blend(self.surface(), self.shade(), self.by_kind((0.06, 0.05), (if self.house_light() { 0.05 } else { 0.04 }, 0.0)))
    }

    /// Fill of a settings card: a breath above the page, so a card reads as
    /// one piece without looking raised.
    pub fn settings_card(&self) -> ColorU {
        with_alpha(self.shade(), self.by_kind((0.03, 0.02), (if self.house_light() { 0.05 } else { 0.04 }, 0.0)))
    }

    /// Fill of what floats over the page with a border and a shadow (pickers,
    /// small panels): the raised tone in dark themes, the page's own colour
    /// in light ones, where a shadow does the lifting.
    pub fn float_surface(&self) -> ColorU {
        if self.is_dark {
            self.surface_1()
        } else {
            self.solid_bg()
        }
    }

    /// Raised fill one step up (hovered and selected rows, controls).
    pub fn surface_2(&self) -> ColorU {
        if self.is_dark {
            self.elevated_primary()
        } else {
            blend(self.surface(), self.shade(), if self.house_light() { 0.072 } else { 0.06 })
        }
    }

    /// Pressed / strongest raised fill.
    pub fn surface_3(&self) -> ColorU {
        if self.is_dark {
            blend(self.surface_2(), self.shade(), 0.07 + 0.05 * self.contrast_strength())
        } else {
            blend(self.surface(), self.shade(), 0.095)
        }
    }

    /// Track of a switch that is off: the ink at 20 % over the surface,
    /// so it reads in light themes as well as dark ones.
    pub fn switch_track_off(&self) -> ColorU {
        blend(self.surface(), self.shade(), 0.20)
    }

    /// The round knob of switches and slider thumbs: white in every theme,
    /// on the off track, the accent track and the slider track alike.
    pub fn control_knob(&self) -> ColorU {
        WHITE
    }

    /// A pane inside a menu card (the agent picker's model list and its
    /// options): a faint ink wash over the card, visible in light and dark.
    pub fn menu_pane(&self) -> ColorU {
        blend(self.surface_1(), self.shade(), if self.is_dark { 0.05 } else { 0.0 })
    }

    /// Unfilled slider track: the ink at 14 % over the surface.
    pub fn slider_track(&self) -> ColorU {
        blend(self.surface(), self.shade(), 0.14)
    }

    /// Hairline border. OPAQUE (the border composited onto the surface, not
    /// a translucent overlay) so it stays visible over a background image
    /// and keeps one tone where lines meet.
    pub fn outline(&self) -> ColorU {
        blend(
            self.surface(),
            self.shade(),
            self.by_kind((0.10, 0.04), (0.14, 0.04)),
        )
    }

    /// Panel and region dividers (sidebar edges, header rules) — stronger than
    /// [`outline`], so panel separators read clearly even over a background image.
    pub fn border(&self) -> ColorU {
        blend(
            self.surface(),
            self.shade(),
            self.by_kind((0.16, 0.06), (0.17, 0.06)),
        )
    }

    /// The theme's background forced OPAQUE. Use for surfaces that must stay solid
    /// and readable even under a background-image theme (popovers, menus, modals,
    /// dropdowns) — `background` itself is translucent then.
    /// The prompt box's fill, always fully opaque so nothing drawn behind the
    /// box (a backdrop, a background image) shows through it. Dark themes use
    /// the raised surface; light themes use the theme's own background colour
    /// (Gruvbox Light's cream, for example), solid, so the box stays in the
    /// theme while the sky stops at its edge.
    pub fn composer_background(&self) -> ColorU {
        if self.whole_window_glass() {
            self.popover_background()
        } else if self.is_dark {
            let c = self.surface_1();
            ColorU::new(c.r, c.g, c.b, 255)
        } else {
            self.solid_bg()
        }
    }

    pub fn solid_bg(&self) -> ColorU {
        ColorU::new(self.background.r, self.background.g, self.background.b, 255)
    }

    /// Apply the window material's alpha to `c`, so a surface that should
    /// REVEAL what's behind the window (a theme background image, or the
    /// desktop on a translucent window) inherits its translucency. Fully
    /// opaque on a solid window, and — when the glass is sidebar-only —
    /// opaque here too: only `glass_sidebar` lets the background through.
    fn glass(&self, c: ColorU) -> ColorU {
        if self.sidebar_only_glass {
            ColorU::new(c.r, c.g, c.b, 255)
        } else {
            ColorU::new(c.r, c.g, c.b, self.background.a)
        }
    }

    /// Like `glass`, for the sidebar and rail: always carries the window
    /// material's alpha, even when the glass is sidebar-only (that scope
    /// is exactly "sidebars translucent, content opaque").
    fn glass_sidebar(&self, c: ColorU) -> ColorU {
        ColorU::new(c.r, c.g, c.b, self.background.a)
    }

    /// Whole-window glass: one coat on the window body, every surface
    /// above it clear, so the rail, header, sidebar, content and tray read
    /// as one colour. A translucent window (at any opacity) or a
    /// background-image theme; never sidebar-only glass.
    pub fn whole_window_glass(&self) -> bool {
        !self.sidebar_only_glass && (self.translucent || self.background.a < 255)
    }

    /// Apply the user's window material (Settings → Appearance): solid
    /// windows are fully opaque; translucent ones carry `opacity` percent
    /// of glass fill (15–100). A background-image theme keeps its image
    /// show-through when solid — that translucency is the theme's own.
    pub fn with_window_material(
        mut self,
        opaque: bool,
        opacity_percent: u8,
        sidebar_only: bool,
    ) -> Self {
        self.sidebar_only_glass = sidebar_only && !opaque;
        self.translucent = !opaque;
        if opaque {
            if self.background.a == 255 {
                // Already solid; nothing to undo.
            }
            // Image themes keep their alpha (the image is the theme's
            // content, not desktop glass); plain themes go fully opaque.
            if !matches!(self.background.a, 96) {
                self.background.a = 255;
            }
        } else {
            self.background.a = ((opacity_percent.clamp(15, 100) as u32 * 255) / 100) as u8;
        }
        self
    }

    /// Terminal pane surface fill. Under a background-image theme this is fully
    /// TRANSPARENT: the image and its single tint are painted ONCE at the
    /// workspace level behind every pane, so the terminal output, input bar, and
    /// alt-screen canvas must not stack any tint of their own — otherwise regions
    /// with more nested containers read darker than others (the uneven-overlay
    /// bug). Transparent surfaces reveal that one uniform workspace tint
    /// everywhere. On a solid theme (`background.a == 255`) this is the
    /// opaque content tone ([`content_background`]).
    pub fn pane_surface(&self) -> ColorU {
        if self.sidebar_only_glass {
            self.content_tone()
        } else if self.whole_window_glass() {
            ColorU::new(0, 0, 0, 0)
        } else {
            self.content_tone()
        }
    }

    /// The pane background, forced OPAQUE. Same hue as the input bar
    /// ([`pane_surface`]), so surfaces using it read as part of the input rather
    /// than as a separate raised card — but it never lets anything through.
    ///
    /// Use for chrome that sits ON TOP of scrolling content (the history
    /// popover): [`pane_surface`] is fully transparent under a background-image
    /// theme, which would let output slide visibly beneath the panel.
    pub fn solid_background(&self) -> ColorU {
        self.content_tone()
    }

    /// The glass coat colour: the surface deepened toward black in dark
    /// themes (80% surface), the plain surface in light ones. Whole-window
    /// glass paints this at the material alpha once, on the window body.
    fn glass_coat(&self) -> ColorU {
        if self.is_dark {
            blend(self.surface(), BLACK, 0.20)
        } else {
            self.surface()
        }
    }

    /// Left session sidebar and right project panel background. Solid:
    /// the panel tone. Translucent: in whole-window glass the sidebar is
    /// clear and the body coat shows through it; in sidebar-only glass
    /// it paints the coat colour at the material alpha.
    pub fn sidebar_background(&self) -> ColorU {
        // Any glass: clear over the body's single coat.
        if self.sidebar_only_glass || self.whole_window_glass() {
            ColorU::new(0, 0, 0, 0)
        } else {
            self.glass_sidebar(self.sidebar_tone())
        }
    }

    /// Narrow icon rail at the window's far left, and the header band
    /// above the panels: the shell tone. In whole-window glass the
    /// shell itself is clear (0%) and the body coat behind it shows
    /// through; in sidebar-only glass the shell tint scales with the
    /// translucency opacity (dark ×64/72, light ×82/38, capped).
    pub fn app_rail_background(&self) -> ColorU {
        // Any glass: clear over the body's single coat, so the rail,
        // header, sidebar and tray read as one glass piece.
        if self.sidebar_only_glass || self.whole_window_glass() {
            ColorU::new(0, 0, 0, 0)
        } else {
            self.app_rail_tone()
        }
    }

    /// The bottom tray sits outside the window body, so in whole-window
    /// glass it paints the body's coat itself; otherwise it is the shell.
    /// Either way it reads as the same colour as the rail beside it.
    pub fn tray_background(&self) -> ColorU {
        if self.sidebar_only_glass || self.whole_window_glass() {
            self.window_background()
        } else {
            self.app_rail_background()
        }
    }

    /// Hairline between the rail and the left panel: white at 9 % over the
    /// rail in dark themes, black at 10 % in light ones.
    pub fn app_rail_edge(&self) -> ColorU {
        if self.is_dark {
            blend(self.app_rail_tone(), WHITE, 0.09)
        } else {
            blend(self.app_rail_tone(), BLACK, 0.10)
        }
    }

    fn rail_icon_alpha(&self) -> f32 {
        self.by_kind((0.45, 0.10), (0.45, 0.10))
    }

    /// Idle rail glyph: the tertiary icon tone, quieter than secondary text.
    pub fn app_rail_icon(&self) -> ColorU {
        with_alpha(self.foreground, self.rail_icon_alpha())
    }

    /// Tile behind a rail button: the selected wash when active, the
    /// hover wash when merely hovered — both ink mixes over the shell
    /// tone, matching the sidebar row recipes.
    pub fn app_rail_button_fill(&self, active: bool) -> ColorU {
        if active {
            blend(
                self.app_rail_tone(),
                self.ink(),
                self.by_kind((0.04, 0.02), (0.07, 0.0)),
            )
        } else {
            blend(
                self.app_rail_tone(),
                self.ink(),
                self.by_kind((0.06, 0.03), (0.05, 0.0)),
            )
        }
    }

    /// Secondary button fill: ink at a few percent (hover one step
    /// stronger), composited over whatever sits beneath.
    pub fn button_secondary_background(&self, hovered: bool) -> ColorU {
        let amount = if hovered {
            self.by_kind((0.06, 0.03), (0.08, 0.0))
        } else {
            self.by_kind((0.04, 0.02), (0.05, 0.0))
        };
        with_alpha(self.shade(), amount)
    }

    /// Focus ring colour: the accent, brightened toward white in dark
    /// themes so it keeps 3:1 against the surface.
    pub fn focus_ring(&self) -> ColorU {
        if self.is_dark {
            blend(self.accent, WHITE, self.by_kind((0.30, 0.15), (0.0, 0.0)))
        } else {
            self.accent
        }
    }

    /// Track of a usage bar on a raised menu surface: the border tone over
    /// that surface.
    pub fn usage_bar_track(&self) -> ColorU {
        let amount = self.by_kind((0.02, 0.02), (0.04, 0.0));
        blend(self.sidebar_menu_background(), self.shade(), amount)
    }

    /// Soft drop shadow under raised popovers and hover cards: the theme's
    /// darkest end (its background in dark themes, its ink in light ones).
    pub fn popover_shadow(&self) -> ColorU {
        if self.is_dark {
            with_alpha(self.background, 0.45)
        } else {
            with_alpha(self.foreground, 0.07)
        }
    }

    /// Between the palette's yellow and red: the "running low" step of a
    /// usage meter.
    pub fn ui_orange(&self) -> ColorU {
        blend(self.ui_yellow(), self.ui_red(), 0.5)
    }

    /// Text on a `ui_red` count badge: whichever of the theme's background
    /// and foreground stands out more against that red.
    pub fn on_ui_red(&self) -> ColorU {
        let red = relative_luminance(self.ui_red());
        let contrast = |c: ColorU| {
            let l = relative_luminance(c);
            (l.max(red) + 0.05) / (l.min(red) + 0.05)
        };
        let bg = ColorU::new(self.background.r, self.background.g, self.background.b, 255);
        let fg = ColorU::new(self.foreground.r, self.foreground.g, self.foreground.b, 255);
        if contrast(fg) >= contrast(bg) {
            fg
        } else {
            bg
        }
    }

    /// Panel / card tone: dark themes lift it a little toward the ink,
    /// light ones less.
    fn panel(&self) -> ColorU {
        blend(self.surface(), self.shade(), self.by_kind((0.03, 0.03), (0.025, 0.0)))
    }

    pub fn panel_background(&self) -> ColorU {
        self.glass(self.panel())
    }

    pub fn sidebar_row_active(&self) -> ColorU {
        blend(
            self.sidebar_tone(),
            self.ink(),
            self.by_kind((0.04, 0.02), (0.07, 0.0)),
        )
    }

    pub fn sidebar_row_hover(&self) -> ColorU {
        blend(
            self.sidebar_tone(),
            self.ink(),
            self.by_kind((0.06, 0.03), (0.05, 0.0)),
        )
    }

    /// Floating surface (menus, popovers): the elevated primary tone,
    /// ALWAYS opaque — under whole-window glass too. A thinned menu lets
    /// the sidebar and terminal text beneath it show through and the
    /// menu loses its contrast, so glass themes keep the same solid
    /// elevated tone that solid windows use.
    pub fn popover_background(&self) -> ColorU {
        self.elevated_primary()
    }

    pub fn sidebar_menu_background(&self) -> ColorU {
        self.popover_background()
    }

    /// Editor/code surface: the primary surface lifted slightly toward
    /// white (light) or ink (dark), fixed amounts.
    pub fn editor_background(&self) -> ColorU {
        if self.is_dark {
            blend(self.surface(), self.ink(), 0.07)
        } else {
            blend(self.surface(), WHITE, 0.12)
        }
    }

    /// Muted fill (skeleton bases, quiet wells): ink at a few percent
    /// over the surface.
    pub fn muted_background(&self) -> ColorU {
        if self.is_dark {
            blend(
                self.surface(),
                self.shade(),
                self.by_kind((0.02, 0.02), (0.0, 0.0)),
            )
        } else {
            blend(self.surface(), self.shade(), 0.04)
        }
    }

    /// (Base, highlight) for skeleton shimmer: muted fill with a white
    /// sweep — strong on light surfaces, faint on dark.
    pub fn skeleton_colors(&self) -> (ColorU, ColorU) {
        let base = self.muted_background();
        let highlight = blend(base, WHITE, if self.is_dark { 0.04 } else { 0.64 });
        (base, highlight)
    }

    pub fn sidebar_menu_hover(&self) -> ColorU {
        blend(
            self.sidebar_menu_background(),
            self.shade(),
            self.by_kind((0.06, 0.03), (0.05, 0.0)),
        )
    }

    pub fn block_background(&self) -> ColorU {
        // Glass so the background image shows through terminal blocks too (a
        // subtle tint, not an opaque card that hides it).
        self.glass(self.panel())
    }

    pub fn fg_overlay_1(&self) -> ColorU {
        self.muted_background()
    }

    pub fn main_text(&self) -> ColorU {
        self.ink()
    }

    /// The foreground and background a program is told when it asks the
    /// terminal for its colours (OSC 10/11). A translucent or
    /// background-image theme has no opaque colour of its own
    /// ([`content_background`](Self::content_background) is transparent),
    /// so answering with its raw value would tell an app the background is
    /// black and drive it into dark mode over a light window. When the
    /// background is fully transparent, approximate what the person sees
    /// from the theme's light/dark kind, and pick a readable foreground.
    pub fn reported_colors(&self) -> (ColorU, ColorU) {
        let bg = self.content_background();
        let background = if bg.a == 0 {
            if self.is_dark {
                ColorU::new(0x11, 0x11, 0x11, 255)
            } else {
                WHITE
            }
        } else {
            ColorU::new(bg.r, bg.g, bg.b, 255)
        };
        (self.text_on(background), background)
    }

    /// Solid call-to-action fill: the text colour itself, so the button reads
    /// as the strongest thing in a card on any theme.
    pub fn solid_button_background(&self) -> ColorU {
        self.ink()
    }

    pub fn solid_button_hover(&self) -> ColorU {
        blend(self.ink(), self.surface(), 0.10)
    }

    /// Label on `solid_button_background`.
    pub fn solid_button_text(&self) -> ColorU {
        self.surface()
    }

    pub fn sub_text(&self) -> ColorU {
        self.readable_ink(self.by_kind((0.65, 0.10), (0.65, 0.10)), SECONDARY_TEXT_CONTRAST)
    }

    pub fn disabled_text(&self) -> ColorU {
        let alpha = if self.is_dark {
            0.42 + 0.13 * self.contrast_strength()
        } else {
            0.45 + 0.10
                * self
                    .contrast_strength()
                    .max(CONTRAST_BASELINE_LIGHT / 100.0)
        };
        self.readable_ink(alpha, QUIET_TEXT_CONTRAST)
    }

    /// ANSI palette color by 0–15 index (0–7 normal, 8–15 bright). Used by the
    /// terminal renderer so output colors match the active theme exactly.
    pub fn ansi(&self, idx: usize) -> ColorU {
        if idx < 8 {
            self.ansi_normal[idx]
        } else {
            self.ansi_bright[(idx - 8) & 7]
        }
    }

    // UI-semantic colors map to the theme's own palette (error=red, ok=green,
    // warn=yellow), so every theme drives them consistently; they colour
    // words too, so one that fades into the theme's own cards is moved until
    // it shows. The terminal keeps the plain palette (`ansi_*`).
    pub fn ui_green(&self) -> ColorU {
        self.readable_hue(self.ansi_normal[2])
    }

    pub fn ui_red(&self) -> ColorU {
        self.readable_hue(self.ansi_normal[1])
    }

    pub fn ui_yellow(&self) -> ColorU {
        self.readable_hue(self.ansi_normal[3])
    }

    pub fn ansi_green(&self) -> ColorU {
        self.ansi_normal[2]
    }

    pub fn ansi_red(&self) -> ColorU {
        self.ansi_normal[1]
    }

    pub fn ansi_blue(&self) -> ColorU {
        self.ansi_normal[4]
    }

    /// Web links in text: blue in every theme, so they are known as links.
    pub fn link(&self) -> ColorU {
        self.readable_hue(if self.is_dark {
            ColorU::new(0x51, 0xa2, 0xff, 255)
        } else {
            ColorU::new(0x14, 0x47, 0xe6, 255)
        })
    }

    /// Names of files in text.
    pub fn file_link(&self) -> ColorU {
        self.readable_hue(ColorU::new(0x00, 0x96, 0xaf, 255))
    }

    pub fn link_surface(&self) -> ColorU {
        with_alpha(self.link(), 0.18)
    }

    pub fn accent_overlay(&self) -> ColorU {
        with_alpha(self.accent, self.by_kind((0.21, 0.10), (0.12, 0.045)))
    }

    pub fn accent_bg(&self) -> ColorU {
        if self.is_dark {
            blend(BLACK, self.accent, self.by_kind((0.20, 0.08), (0.0, 0.0)))
        } else {
            blend(
                self.surface(),
                self.accent,
                self.by_kind((0.0, 0.0), (0.11, 0.04)),
            )
        }
    }

    /// Opaque foreground with the stronger WCAG contrast against the accent.
    /// Primary controls must not reuse `main_text`: a light accent in a dark
    /// theme would otherwise produce the gray-on-cyan combination seen in the
    /// workspace trust prompt.
    pub fn accent_text(&self) -> ColorU {
        let luminance = relative_luminance(self.accent);
        let black_contrast = (luminance + 0.05) / 0.05;
        let white_contrast = 1.05 / (luminance + 0.05);
        if black_contrast >= white_contrast {
            ColorU::new(15, 18, 22, 255)
        } else {
            ColorU::new(255, 255, 255, 255)
        }
    }

    /// Dims the app behind a centred window (the search window): the
    /// theme's darkest end, mostly opaque.
    pub fn modal_scrim(&self) -> ColorU {
        with_alpha(BLACK, 0.6)
    }

    /// Backdrop behind a dialog, at `alpha` (0–255) on a dark theme. Light
    /// themes dim less: the same black reads much heavier over white.
    pub fn scrim(&self, alpha: u8) -> ColorU {
        let amount = alpha as f32 / 255.0;
        with_alpha(BLACK, if self.is_dark { amount } else { amount * 0.55 })
    }

    /// Drop shadow under a raised card or menu, at `alpha` (0–255) on a dark
    /// theme; lighter on light themes, where a black shadow looks dirty.
    pub fn shadow(&self, alpha: u8) -> ColorU {
        let amount = alpha as f32 / 255.0;
        if self.is_dark {
            with_alpha(BLACK, amount)
        } else {
            with_alpha(self.foreground, amount * 0.5)
        }
    }

    /// Selected text in terminal output: the accent, see-through.
    pub fn selection_fill(&self) -> ColorU {
        with_alpha(self.accent, if self.is_dark { 0.42 } else { 0.28 })
    }

    /// Track behind a scrollbar thumb: a faint ink wash.
    pub fn scrollbar_track(&self) -> ColorU {
        with_alpha(self.foreground, 0.07)
    }

    /// A scrollbar thumb at rest: thin ink, lighter on light themes.
    pub fn scrollbar_thumb(&self) -> ColorU {
        with_alpha(self.foreground, if self.is_dark { 0.36 } else { 0.15 })
    }

    /// A scrollbar thumb under the pointer: one step stronger.
    pub fn scrollbar_thumb_hover(&self) -> ColorU {
        with_alpha(self.foreground, if self.is_dark { 0.45 } else { 0.25 })
    }

    /// Make every scrollbar in the app use this theme's thumb colours on a
    /// clear track.
    pub fn use_for_scrollbars(&self) {
        warpui_core::elements::scrollbar_style::set(
            self.scrollbar_thumb(),
            self.scrollbar_thumb_hover(),
        );
    }

    /// A filled accent button under the pointer: one step lighter on dark
    /// themes, one step deeper on light ones.
    pub fn accent_hover(&self) -> ColorU {
        if self.is_dark {
            blend(self.accent, WHITE, 0.10)
        } else {
            blend(self.accent, BLACK, 0.08)
        }
    }

    /// Text or an icon on a solid `fill` (a badge, a coloured button, or the
    /// sampled background of an alt-screen app that painted its own theme):
    /// whichever of the theme's ink and surface stands out more against it,
    /// falling back to black or white when neither clears the WCAG text
    /// threshold (a mid-tone fill can leave both theme tones too close).
    pub fn text_on(&self, fill: ColorU) -> ColorU {
        let fill = ColorU::new(fill.r, fill.g, fill.b, 255);
        let surface = self.surface();
        let ink = self.ink();
        let chosen = if contrast_ratio(fill, ink) >= contrast_ratio(fill, surface) {
            ink
        } else {
            surface
        };
        if contrast_ratio(fill, chosen) >= MIN_TEXT_CONTRAST {
            chosen
        } else if contrast_ratio(fill, WHITE) >= contrast_ratio(fill, BLACK) {
            WHITE
        } else {
            BLACK
        }
    }

    /// Behind the letters of a search hit: the palette's yellow, soft.
    pub fn search_match_fill(&self) -> ColorU {
        with_alpha(self.ui_yellow(), if self.is_dark { 0.28 } else { 0.4 })
    }

    pub fn surface_overlay(&self) -> ColorU {
        with_alpha(self.foreground, self.tertiary_hover())
    }

    /// Tint an arbitrary semantic color (e.g. `ui_red`/`ui_green`) into a
    /// low-opacity surface fill, for status notices whose accent color
    /// isn't known until the call site picks it.
    pub fn tinted_surface(&self, color: ColorU) -> ColorU {
        with_alpha(color, if self.is_dark { 0.16 } else { 0.08 })
    }

    /// The word written over the start screens: it sweeps from the accent to
    /// the link colour. Light themes pull both toward black, or every small
    /// dot vanishes on a pale page.
    pub fn ambient_word(&self) -> [ColorU; 2] {
        let second = self.readable_hue(self.focus_ring());
        let word = [self.accent, second];
        if self.is_dark {
            word
        } else {
            word.map(|color| blend(color, BLACK, 0.4))
        }
    }

    /// The prompt marks behind the start and set-up screens: in the dark,
    /// and where they are lit.
    pub fn prompt_marks(&self) -> [ColorU; 2] {
        [blend(self.surface(), self.ink(), if self.is_dark { 0.42 } else { 0.36 }), self.accent]
    }

    /// The threads of the large mark on the set-up screens, in pairs from
    /// where each stretch begins to where it ends: coming in, turning back,
    /// and leaving in the accent.
    pub fn mark_threads(&self) -> [[ColorU; 2]; 3] {
        let tone = |amount: f32| blend(self.surface(), self.ink(), amount);
        let warm = blend(self.accent, WHITE, 0.3);
        if self.is_dark {
            [[tone(0.55), tone(1.0)], [tone(0.66), tone(0.16)], [self.accent, warm]]
        } else {
            [[tone(0.4), tone(0.86)], [tone(0.52), tone(0.2)], [self.accent, warm]]
        }
    }

    /// The glow around the large mark's turn.
    pub fn mark_glow(&self) -> ColorU {
        with_alpha(self.accent, if self.is_dark { 0.34 } else { 0.16 })
    }

    /// The stars over the start screens: the ink, a touch toward the link
    /// colour so they're not a flat grey.
    pub fn ambient_stars(&self) -> ColorU {
        blend(self.foreground, self.readable_hue(self.focus_ring()), 0.15)
    }

    /// How strongly the sky shows: the brightest star's alpha, and the soft
    /// glow under the written word.
    pub fn ambient_sky_strength(&self) -> (f32, f32) {
        (if self.is_dark { 0.95 } else { 0.85 }, 0.12)
    }

    /// Top of the start screens' wash: the accent, faint, fading to
    /// [`Self::ambient_wash_end`] further down.
    pub fn ambient_wash(&self) -> ColorU {
        with_alpha(self.accent, if self.is_dark { 0.045 } else { 0.035 })
    }

    /// Bottom of the start screens' wash: the same accent, fully clear (so
    /// the fade doesn't pass through grey).
    pub fn ambient_wash_end(&self) -> ColorU {
        with_alpha(self.accent, 0.0)
    }
}

/// Baseline contrast (0–100) for dark and light themes.
const CONTRAST_BASELINE_DARK: f32 = 60.0;
const CONTRAST_BASELINE_LIGHT: f32 = 45.0;
/// How the contrast curve bends below and above the baseline.
const CONTRAST_CURVE_BELOW: f32 = 0.7;
const CONTRAST_CURVE_ABOVE: f32 = 2.0;
/// Mix anchors, never painted on their own.
const BLACK: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};
const WHITE: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};

/// WCAG AA contrast for normal-sized text.
pub(crate) const MIN_TEXT_CONTRAST: f32 = 4.5;

fn blend(bg: ColorU, fg: ColorU, ratio: f32) -> ColorU {
    let t = ratio.clamp(0.0, 1.0);
    // Always OPAQUE. Popovers, menus, cards, and borders derive from `blend`, so
    // they must stay solid and readable even under a background-image theme.
    // Surfaces that should REVEAL the image use `glass()` (sidebar/panel/block
    // backgrounds) instead.
    ColorU::new(
        lerp(bg.r, fg.r, t),
        lerp(bg.g, fg.g, t),
        lerp(bg.b, fg.b, t),
        255,
    )
}

fn with_alpha(color: ColorU, alpha: f32) -> ColorU {
    ColorU::new(
        color.r,
        color.g,
        color.b,
        (255.0 * alpha.clamp(0.0, 1.0)) as u8,
    )
}

/// WCAG contrast ratio between two colours (alpha is ignored).
pub(crate) fn contrast_ratio(a: ColorU, b: ColorU) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// `foreground` nudged toward black or white — whichever contrasts more
/// with `background` — just enough to reach `minimum` contrast against it,
/// the way Warp shifts every terminal cell's foreground
/// (`foreground_color_with_minimum_contrast`). The hue is preserved by
/// blending rather than substituting, and the alpha is kept (callers fold
/// dim/SGR opacity in afterwards). Returned unchanged when it already
/// passes, so well-matched colours are never touched.
pub(crate) fn ensure_text_contrast(foreground: ColorU, background: ColorU, minimum: f32) -> ColorU {
    let bg = ColorU::new(background.r, background.g, background.b, 255);
    if contrast_ratio(foreground, bg) >= minimum {
        return foreground;
    }
    let target = if contrast_ratio(bg, WHITE) >= contrast_ratio(bg, BLACK) {
        WHITE
    } else {
        BLACK
    };
    let blend_at = |t: f32| {
        ColorU::new(
            lerp(foreground.r, target.r, t),
            lerp(foreground.g, target.g, t),
            lerp(foreground.b, target.b, t),
            foreground.a,
        )
    };
    // Smallest blend toward the target that clears the threshold; when even
    // the target cannot (a minimum above ~4.58 at mid-luminance) this lands
    // on the target itself, the best achievable.
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if contrast_ratio(blend_at(mid), bg) >= minimum {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend_at(hi)
}

fn relative_luminance(color: ColorU) -> f32 {
    fn linear(channel: u8) -> f32 {
        let value = channel as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

fn lerp(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round() as u8
}

// ── Theme registry: built-ins + bundled Warp catalog + user themes ─────────────

/// A background image for a theme (Apache-2.0 bundled asset or a user path).
#[derive(Clone, Debug)]
pub struct BgImage {
    /// Path relative to `assets/themes/` for a bundled image, or an absolute
    /// path for a user theme.
    pub asset_path: String,
    /// 0–100: how strongly the image shows behind the terminal.
    pub opacity: u8,
    /// True when `asset_path` is a bundled (embedded) asset vs an absolute file.
    pub bundled: bool,
}

impl BgImage {
    /// Build an [`AssetSource`] for this image — a bundled embedded asset
    /// (addressed by its themes-relative path) or a user file on disk.
    pub fn asset_source(&self) -> warpui_core::assets::asset_cache::AssetSource {
        use warpui_core::assets::asset_cache::AssetSource;
        if !self.bundled {
            return AssetSource::LocalFile {
                path: self.asset_path.clone(),
            };
        }
        // wasm: not embedded (would bloat the bundle) — fetch by URL.
        #[cfg(target_family = "wasm")]
        {
            theme_url_source(&self.asset_path)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            AssetSource::Bundled {
                path: intern_path(&self.asset_path),
            }
        }
    }

    /// A small pre-generated thumbnail (`<name>.thumb.jpg`, ~420px) for preview
    /// cards — avoids decoding/resizing the multi-MB full-res source in the
    /// theme picker, which would jank. Falls back to the full image if no thumb.
    pub fn thumb_asset_source(&self) -> warpui_core::assets::asset_cache::AssetSource {
        use warpui_core::assets::asset_cache::AssetSource;
        let thumb = thumb_path(&self.asset_path);
        if !self.bundled {
            return AssetSource::LocalFile { path: thumb };
        }
        #[cfg(target_family = "wasm")]
        {
            theme_url_source(&thumb)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            AssetSource::Bundled {
                path: intern_path(&thumb),
            }
        }
    }
}

// ── Wasm: theme images are fetched by URL, not embedded ─────────────────────────

/// Namespace marker for theme background images fetched by URL on wasm.
#[cfg(target_family = "wasm")]
struct ThemeBgAsset;
#[cfg(target_family = "wasm")]
impl warpui_core::assets::asset_cache::AsyncAssetType for ThemeBgAsset {}

/// An [`AssetSource`] that fetches a theme image from `/wasm-themes/<path>`
/// (served by the host page alongside the wasm bundle).
#[cfg(target_family = "wasm")]
fn theme_url_source(asset_path: &str) -> warpui_core::assets::asset_cache::AssetSource {
    use warpui_core::assets::asset_cache::{AssetSource, AsyncAssetId};
    let url = format!("/wasm-themes/{asset_path}");
    AssetSource::Async {
        id: AsyncAssetId::new::<ThemeBgAsset>(asset_path),
        fetch: std::sync::Arc::new(move || {
            let url = url.clone();
            Box::pin(fetch_theme_bytes(url))
        }),
    }
}

/// Browser `fetch` of a theme image's bytes.
#[cfg(target_family = "wasm")]
async fn fetch_theme_bytes(url: String) -> anyhow::Result<bytes::Bytes> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let win = web_sys::window().ok_or_else(|| anyhow::anyhow!("no window"))?;
    let resp_val = JsFuture::from(win.fetch_with_str(&url))
        .await
        .map_err(|e| anyhow::anyhow!("theme fetch failed: {e:?}"))?;
    let resp: web_sys::Response = resp_val
        .dyn_into()
        .map_err(|_| anyhow::anyhow!("theme fetch: not a Response"))?;
    if !resp.ok() {
        anyhow::bail!("theme fetch HTTP {} for {url}", resp.status());
    }
    let buf = JsFuture::from(
        resp.array_buffer()
            .map_err(|e| anyhow::anyhow!("array_buffer: {e:?}"))?,
    )
    .await
    .map_err(|e| anyhow::anyhow!("array_buffer await: {e:?}"))?;
    let array = js_sys::Uint8Array::new(&buf);
    Ok(bytes::Bytes::from(array.to_vec()))
}

/// `warp_bundled/koi_bg.jpg` → `warp_bundled/koi_bg.thumb.jpg`.
fn thumb_path(path: &str) -> String {
    match path.rfind('.') {
        Some(dot) => format!("{}.thumb.jpg", &path[..dot]),
        None => format!("{path}.thumb.jpg"),
    }
}

/// Intern a bundled asset path into a `&'static str` (AssetSource::Bundled needs
/// one). Bounded — there are only ~17 background images — so leaking is fine.
fn intern_path(path: &str) -> &'static str {
    use once_cell::sync::Lazy;
    use std::collections::HashMap;
    use std::sync::Mutex;
    static POOL: Lazy<Mutex<HashMap<String, &'static str>>> =
        Lazy::new(|| Mutex::new(HashMap::new()));
    let mut pool = POOL.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(s) = pool.get(path) {
        return s;
    }
    let leaked: &'static str = Box::leak(path.to_string().into_boxed_str());
    pool.insert(path.to_string(), leaked);
    leaked
}

/// A selectable theme: its id/name, resolved palette, and optional background.
#[derive(Clone, Debug)]
pub struct ThemeInfo {
    pub id: &'static str,
    pub name: String,
    pub theme: Theme,
    pub bg_image: Option<BgImage>,
    /// Made by the person (a file in `<home>/themes/`): it can be edited,
    /// exported and removed. Built-in and bundled themes can't.
    pub custom: bool,
}

mod registry {
    use super::*;
    use once_cell::sync::Lazy;

    /// Bundled Warp theme specs (Apache-2.0). See `app/assets/themes/LICENSE`.
    #[derive(rust_embed::RustEmbed)]
    #[folder = "assets/themes"]
    #[include = "**/*.yaml"]
    struct BundledThemes;

    #[derive(serde::Deserialize)]
    struct RawTheme {
        accent: String,
        background: RawBackground,
        foreground: String,
        // A plain string ("darker"/"lighter") for most themes, but Warp allows
        // a nested `custom: {..opacity overrides}` map instead (see Pink City) —
        // we don't consume those per-surface overrides, but the field must still
        // parse as *something* or the whole theme is dropped by the `?` below.
        #[serde(default)]
        details: Option<serde_yaml::Value>,
        terminal_colors: RawTermColors,
        #[serde(default)]
        background_image: Option<RawBgImage>,
        #[serde(default)]
        contrast: Option<f32>,
        /// The theme's own display name (themes made in Settings carry one);
        /// without it the name comes from the file name.
        #[serde(default)]
        name: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct RawTermColors {
        normal: RawAnsi,
        bright: RawAnsi,
    }
    #[derive(serde::Deserialize)]
    struct RawAnsi {
        black: String,
        red: String,
        green: String,
        yellow: String,
        blue: String,
        magenta: String,
        cyan: String,
        white: String,
    }
    #[derive(serde::Deserialize)]
    struct RawBgImage {
        path: String,
        #[serde(default)]
        opacity: Option<u32>,
    }

    /// A Warp theme's `background` is EITHER a single hex string OR a vertical
    /// gradient map (`{top, bottom}`). We render a solid base, so a gradient is
    /// collapsed to the average of its stops. Without this, gradient-background
    /// themes (e.g. `snowy`) failed to deserialize and were silently DROPPED from
    /// the catalog — so selecting them fell back to the default dark theme (light
    /// text) while their image still showed, leaving unreadable text on the image.
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum RawBackground {
        Solid(String),
        Gradient {
            top: String,
            #[serde(default)]
            bottom: Option<String>,
        },
    }

    fn bg_color(b: &RawBackground) -> Option<ColorU> {
        match b {
            RawBackground::Solid(s) => hex(s),
            RawBackground::Gradient { top, bottom } => {
                let t = hex(top)?;
                match bottom.as_deref().and_then(hex) {
                    Some(btm) => Some(ColorU::new(
                        ((t.r as u16 + btm.r as u16) / 2) as u8,
                        ((t.g as u16 + btm.g as u16) / 2) as u8,
                        ((t.b as u16 + btm.b as u16) / 2) as u8,
                        255,
                    )),
                    None => Some(t),
                }
            }
        }
    }

    fn hex(s: &str) -> Option<ColorU> {
        let s = s.trim().trim_start_matches('#');
        if s.len() < 6 {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(ColorU::new(r, g, b, 255))
    }

    fn ansi_arr(a: &RawAnsi) -> Option<[ColorU; 8]> {
        Some([
            hex(&a.black)?,
            hex(&a.red)?,
            hex(&a.green)?,
            hex(&a.yellow)?,
            hex(&a.blue)?,
            hex(&a.magenta)?,
            hex(&a.cyan)?,
            hex(&a.white)?,
        ])
    }

    /// Relative luminance heuristic for the light/dark flag when `details` is absent.
    fn is_dark(bg: ColorU) -> bool {
        let l = 0.2126 * bg.r as f32 + 0.7152 * bg.g as f32 + 0.0722 * bg.b as f32;
        l < 128.0
    }

    /// "some_theme-v2" → "Some Theme V2".
    fn display_name(stem: &str) -> String {
        if stem == "github_dark" {
            return "GitHub Dark".to_string();
        }
        if stem == "dark" {
            return "Dragent Dark".to_string();
        }
        stem.split(['_', '-'])
            .filter(|s| !s.is_empty())
            .map(|w| {
                let mut c = w.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().chain(c).collect::<String>(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Resolve a `background_image.path` (relative to the themes root when it
    /// contains a slash, else relative to the theme file's own directory).
    fn resolve_bundled_image(theme_rel_path: &str, img_path: &str) -> String {
        if img_path.contains('/') {
            img_path.to_string()
        } else {
            match theme_rel_path.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/{img_path}"),
                None => img_path.to_string(),
            }
        }
    }

    fn parse(id: &'static str, name: String, rel_path: &str, raw: &str) -> Option<ThemeInfo> {
        let t: RawTheme = serde_yaml::from_str(raw).ok()?;
        let name = t
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or(name);
        let bg = bg_color(&t.background)?;
        let is_dark = match t.details.as_ref().and_then(|v| v.as_str()) {
            Some("darker") => true,
            Some("lighter") => false,
            _ => is_dark(bg),
        };
        let mut theme = Theme {
            id,
            background: bg,
            foreground: hex(&t.foreground)?,
            accent: hex(&t.accent)?,
            is_dark,
            contrast_value: t.contrast.unwrap_or(if is_dark {
                CONTRAST_BASELINE_DARK
            } else {
                CONTRAST_BASELINE_LIGHT
            }),
            ansi_normal: ansi_arr(&t.terminal_colors.normal)?,
            ansi_bright: ansi_arr(&t.terminal_colors.bright)?,
            sidebar_only_glass: false,
            translucent: false,
        }
        .with_reference_ansi();
        let bg_image = t.background_image.map(|b| BgImage {
            asset_path: resolve_bundled_image(rel_path, &b.path),
            opacity: b.opacity.unwrap_or(100).min(100) as u8,
            bundled: true,
        });
        // With a background image, the BASE background is translucent so the
        // image (painted behind the workspace) shows through the terminal. The
        // derived surface colors (surface_1/panel_background/sidebar_background/…)
        // go through `blend`, which forces alpha 255 — so sidebars, popovers,
        // menus and modals that use those stay fully OPAQUE and readable; only a
        // DIRECT `theme.background` fill (the terminal base) reveals the image.
        if bg_image.is_some() {
            // Make the terminal clearly translucent so the image is visible when
            // selected — even themes with a LOW `opacity` value (which otherwise
            // left the terminal near-opaque, so you saw only the color). A fixed,
            // moderately-translucent alpha keeps text readable while the image
            // shows through.
            theme.background = ColorU::new(
                theme.background.r,
                theme.background.g,
                theme.background.b,
                96,
            );
        }
        Some(ThemeInfo {
            id,
            name,
            theme,
            bg_image,
            custom: false,
        })
    }

    fn load() -> Vec<ThemeInfo> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        // Built-ins first so their ids are stable and can't be shadowed.
        for t in [Theme::dark(), Theme::light()] {
            seen.insert(t.id.to_string());
            out.push(ThemeInfo {
                id: t.id,
                name: display_name(t.id),
                theme: t,
                bg_image: None,
                custom: false,
            });
        }
        // Bundled Warp catalog.
        for rel in BundledThemes::iter() {
            let stem = rel
                .rsplit('/')
                .next()
                .unwrap_or(&rel)
                .trim_end_matches(".yaml");
            if stem.is_empty() || seen.contains(stem) {
                continue;
            }
            let Some(file) = BundledThemes::get(&rel) else {
                continue;
            };
            let Ok(raw) = std::str::from_utf8(&file.data) else {
                continue;
            };
            let id: &'static str = Box::leak(stem.to_string().into_boxed_str());
            if let Some(info) = parse(id, display_name(stem), &rel, raw) {
                seen.insert(stem.to_string());
                out.push(info);
            }
        }
        // User themes: ~/.dragent/themes/*.yaml (override by id).
        // No filesystem in the browser, so the wasm viewer ships bundled themes only.
        #[cfg(not(target_family = "wasm"))]
        {
            let dir = dragent_paths::home().join("themes");
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let p = e.path();
                    if p.extension().and_then(|x| x.to_str()) != Some("yaml") {
                        continue;
                    }
                    let stem = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    if stem.is_empty() {
                        continue;
                    }
                    let Ok(raw) = std::fs::read_to_string(&p) else {
                        continue;
                    };
                    let id: &'static str = Box::leak(stem.clone().into_boxed_str());
                    if let Some(mut info) = parse(id, display_name(&stem), "", &raw) {
                        info.custom = true;
                        // User image paths are absolute-ish; mark not-bundled.
                        if let Some(img) = info.bg_image.as_mut() {
                            img.bundled = false;
                            if !img.asset_path.starts_with('/') {
                                img.asset_path =
                                    dir.join(&img.asset_path).to_string_lossy().into_owned();
                            }
                        }
                        // Replace a same-id bundled theme if present.
                        out.retain(|t| t.id != info.id || !seen.contains(&stem));
                        out.push(info);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }

    // Reloaded when the person saves, imports or removes a theme. Each load
    // is leaked so callers keep a `&'static` slice; a load is a few dozen
    // small entries and only happens on those edits.
    static REGISTRY: Lazy<std::sync::RwLock<&'static [ThemeInfo]>> =
        Lazy::new(|| std::sync::RwLock::new(Box::leak(load().into_boxed_slice())));

    pub fn registry() -> &'static [ThemeInfo] {
        *REGISTRY
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Read the themes folder again (after a theme file changed).
    pub fn reload() {
        let fresh: &'static [ThemeInfo] = Box::leak(load().into_boxed_slice());
        *REGISTRY
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = fresh;
    }

    /// A theme file as the registry reads it back: the theme's name, its
    /// three seed colours, contrast and terminal colours.
    pub fn theme_file(name: &str, theme: &Theme) -> String {
        #[derive(serde::Serialize)]
        struct Ansi {
            black: String,
            red: String,
            green: String,
            yellow: String,
            blue: String,
            magenta: String,
            cyan: String,
            white: String,
        }
        #[derive(serde::Serialize)]
        struct TermColors {
            normal: Ansi,
            bright: Ansi,
        }
        #[derive(serde::Serialize)]
        struct File {
            name: String,
            accent: String,
            background: String,
            foreground: String,
            details: &'static str,
            contrast: f32,
            terminal_colors: TermColors,
        }
        let ansi = |slots: &[ColorU; 8]| Ansi {
            black: hex_string(slots[0]),
            red: hex_string(slots[1]),
            green: hex_string(slots[2]),
            yellow: hex_string(slots[3]),
            blue: hex_string(slots[4]),
            magenta: hex_string(slots[5]),
            cyan: hex_string(slots[6]),
            white: hex_string(slots[7]),
        };
        let file = File {
            name: name.to_string(),
            accent: hex_string(theme.accent),
            background: hex_string(theme.background),
            foreground: hex_string(theme.foreground),
            details: if theme.is_dark { "darker" } else { "lighter" },
            contrast: theme.contrast_value.round(),
            terminal_colors: TermColors {
                normal: ansi(&theme.ansi_normal),
                bright: ansi(&theme.ansi_bright),
            },
        };
        serde_yaml::to_string(&file).unwrap_or_default()
    }

    /// Read a theme file's text into a theme (for imports), with its name.
    pub fn parse_theme_file(id: &'static str, raw: &str) -> Option<(String, Theme)> {
        parse(id, String::new(), "", raw).map(|info| (info.name, info.theme))
    }
}

/// `#rrggbb` for a colour (alpha dropped).
pub fn hex_string(color: ColorU) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// A colour from `#rgb`, `#rrggbb` or `#rrggbbaa` (the `#` is optional).
pub fn parse_hex_color(text: &str) -> Option<ColorU> {
    let text = text.trim().trim_start_matches('#');
    if !text.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |range: std::ops::Range<usize>| u8::from_str_radix(&text[range], 16).ok();
    match text.len() {
        3 => {
            let one = |i: usize| u8::from_str_radix(&text[i..i + 1], 16).ok().map(|v| v * 17);
            Some(ColorU::new(one(0)?, one(1)?, one(2)?, 255))
        }
        6 | 8 => Some(ColorU::new(
            channel(0..2)?,
            channel(2..4)?,
            channel(4..6)?,
            255,
        )),
        _ => None,
    }
}

/// The id themes being edited in Settings are drawn under: the editor
/// shows its draft across the app without saving it.
pub const PREVIEW_THEME_ID: &str = "__theme_preview";

static PREVIEW_THEME: std::sync::RwLock<Option<Theme>> = std::sync::RwLock::new(None);

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn accent_text_selects_the_higher_contrast_foreground() {
        let light_accent = Theme::dark();
        assert_eq!(light_accent.accent_text(), ColorU::new(15, 18, 22, 255));

        let mut dark_accent = Theme::dark();
        dark_accent.accent = ColorU::new(18, 24, 31, 255);
        assert_eq!(dark_accent.accent_text(), ColorU::new(255, 255, 255, 255));
    }

    #[test]
    fn a_transparent_theme_reports_an_opaque_background_of_its_kind() {
        // A translucent light theme has a fully transparent content
        // background; reporting it raw would tell an app the background is
        // black and flip it to dark mode.
        let light = Theme::light().with_window_material(false, 100, false);
        assert_eq!(light.content_background().a, 0);
        let (fg, bg) = light.reported_colors();
        assert_eq!(bg.a, 255);
        assert!(
            relative_luminance(bg) > 0.7,
            "light theme reports light bg, got {bg:?}"
        );
        assert!(contrast_ratio(fg, bg) >= MIN_TEXT_CONTRAST);

        let dark = Theme::dark().with_window_material(false, 100, false);
        let (fg, bg) = dark.reported_colors();
        assert_eq!(bg.a, 255);
        assert!(
            relative_luminance(bg) < 0.2,
            "dark theme reports dark bg, got {bg:?}"
        );
        assert!(contrast_ratio(fg, bg) >= MIN_TEXT_CONTRAST);
    }

    #[test]
    fn ansi_white_stays_light_in_a_light_theme() {
        let light = Theme::light();
        assert!(
            relative_luminance(light.ansi(7)) > 0.6,
            "ansi 7 (white) must be light, got {:?}",
            light.ansi(7)
        );
        assert!(
            relative_luminance(light.ansi(15)) > 0.6,
            "ansi 15 (bright white) must be light, got {:?}",
            light.ansi(15)
        );
        assert!(relative_luminance(light.ansi(0)) < 0.5, "ansi 0 stays dark");
        // A seed-derived light theme follows the same recipe.
        let seed = Theme::from_seed("probe", WHITE, BLACK, c(0xc7, 0x46, 0x14), false, 0.0);
        assert!(relative_luminance(seed.ansi(15)) > 0.6);
    }

    #[test]
    fn text_on_dark_sampled_background_uses_light_text() {
        let light = Theme::light();
        let bg = ColorU::new(18, 18, 18, 255);
        let text = light.text_on(bg);
        assert!(contrast_ratio(text, bg) >= MIN_TEXT_CONTRAST);
        assert!(relative_luminance(text) > relative_luminance(bg));
    }

    #[test]
    fn ensure_text_contrast_lifts_white_on_white_and_keeps_passing_colours() {
        let white = ColorU::new(255, 255, 255, 255);
        let lifted = ensure_text_contrast(white, white, MIN_TEXT_CONTRAST);
        assert!(contrast_ratio(lifted, white) >= MIN_TEXT_CONTRAST);
        assert!(relative_luminance(lifted) < relative_luminance(white));

        let dark_bg = ColorU::new(18, 18, 18, 255);
        let sunk = ensure_text_contrast(dark_bg, dark_bg, MIN_TEXT_CONTRAST);
        assert!(contrast_ratio(sunk, dark_bg) >= MIN_TEXT_CONTRAST);
        assert!(relative_luminance(sunk) > relative_luminance(dark_bg));

        // Already readable: untouched, alpha included.
        let fg = ColorU::new(200, 30, 30, 128);
        assert_eq!(
            ensure_text_contrast(fg, white, 3.0),
            fg,
            "a passing colour keeps its exact value and alpha"
        );
        let faded = ensure_text_contrast(ColorU::new(255, 255, 255, 128), white, MIN_TEXT_CONTRAST);
        assert_eq!(faded.a, 128, "the alpha survives a contrast shift");
        assert!(contrast_ratio(faded, white) >= MIN_TEXT_CONTRAST);
    }

    #[test]
    fn text_on_own_background_keeps_default_text() {
        let light = Theme::light();
        assert_eq!(light.text_on(light.background), light.main_text());
    }

    #[test]
    fn registry_loads_full_catalog() {
        let all = Theme::all_infos();
        // The catalog is deliberately CURATED, not exhaustive: near-identical
        // variants of the same theme (the base16 `black_metal`/`atelier`
        // families, the monokai_pro/vitesse/snazzy sets, …) were dropped in
        // favour of one representative each. Assert a sane floor — enough that a
        // failure to embed the folder is still caught — rather than a big number
        // that just re-encodes however many files happen to be present.
        assert!(
            all.len() >= 18,
            "expected the curated catalog (18+ incl. built-ins), got {}",
            all.len()
        );
        // Built-ins present.
        assert!(all.iter().any(|t| t.id == "dark"));
        assert!(all.iter().any(|t| t.id == "light"));
        assert!(all.iter().any(|t| t.id == DEFAULT_THEME_ID));
        // A known Warp theme resolves with a real palette.
        let dracula = Theme::from_id("dracula");
        assert_eq!(dracula.id, "dracula");
        assert_ne!(
            dracula.ansi_normal[1], dracula.ansi_normal[2],
            "red==green means palette not parsed"
        );
        // At least one theme ships a background image.
        assert!(
            all.iter().any(|t| t.bg_image.is_some()),
            "no background-image themes loaded"
        );
        // Gradient-background themes (`background: {top, bottom}`) must parse and
        // load, not be silently dropped — otherwise selecting them falls back to
        // the default dark theme and their light text is unreadable on the image.
        let dark_city = all
            .iter()
            .find(|t| t.id == "dark_city")
            .expect("dark_city (gradient background) should be in the catalog");
        assert!(
            dark_city.bg_image.is_some(),
            "dark_city should carry its background image"
        );
        // dark_city is a dark theme; its gradient stops average dark.
        assert!(dark_city.theme.is_dark, "dark_city is a dark theme");
        assert!(
            dark_city.theme.background.r < 60,
            "dark_city gradient bg should be dark"
        );

        // Dragent's own background-image themes load with their image + opacity.
        for id in ["stellar", "onyx", "cosmos"] {
            let t = all
                .iter()
                .find(|t| t.id == id)
                .unwrap_or_else(|| panic!("theme `{id}` should be in the catalog"));
            let bg = t
                .bg_image
                .as_ref()
                .unwrap_or_else(|| panic!("theme `{id}` should carry a background image"));
            assert!(
                bg.opacity > 0 && bg.opacity <= 100,
                "`{id}` opacity in range"
            );
            assert!(
                t.theme.is_dark,
                "`{id}` is a dark theme (light text over the image)"
            );
        }
    }

    #[test]
    fn dark_is_the_application_default_and_fallback() {
        let default = Theme::default();
        assert_eq!(default.id, DEFAULT_THEME_ID);
        assert_eq!(default.id, "dark");
        assert!(default.is_dark);
        // The built-in dark theme carries the reference seed colours.
        assert_eq!(default.background, c(0x11, 0x11, 0x11));
        assert_eq!(default.foreground, c(0xfc, 0xfc, 0xfc));
        assert_eq!(default.accent, ColorU::new(0xf2, 0x61, 0x2d, 255));
        assert_eq!(default.contrast(), 0.0);
        assert_eq!(Theme::from_id("missing-theme").id, DEFAULT_THEME_ID);
        assert_eq!(Theme::from_id("light").id, "light");
        assert_eq!(Theme::light().background, c(0xff, 0xff, 0xff));
        assert_eq!(Theme::light().foreground, house::LIGHT_INK);
        assert_eq!(Theme::light().accent, c(0xb4, 0x53, 0x1c));
    }

    #[test]
    fn built_in_dark_theme_is_named_dragent_dark() {
        let info = Theme::all_infos()
            .iter()
            .find(|theme| theme.id == "dark")
            .expect("the built-in dark theme is in the catalog");
        assert_eq!(info.name, "Dragent Dark");
        assert!(info.theme.is_dark);
        // The onboarding preset names the same theme the same way.
        let first = Theme::presets().first().expect("onboarding presets");
        assert_eq!(first.id, "dark");
        assert_eq!(first.name, "Dragent Dark");
    }

    #[test]
    fn github_dark_keeps_its_ayu_blue_accent() {
        let github = Theme::from_id("github_dark");
        assert_eq!(github.id, "github_dark");
        assert_eq!(github.background, c(0x0d, 0x11, 0x17));
        assert_eq!(github.foreground, c(0xc9, 0xd1, 0xd9));
        assert_eq!(github.accent, Theme::from_id("ayu_dark").accent);
        assert_eq!(github.accent, c(0x53, 0xbd, 0xfa));
        assert_eq!(github.accent_text(), c(15, 18, 22));
    }

    #[test]
    fn github_dark_secondary_terminal_text_remains_readable() {
        // CLI labels, paths and hints use SGR 90 (ANSI palette index 8).
        let theme = Theme::from_id("github_dark");
        // Bright black is the theme's secondary ink on its surface.
        let secondary = theme.ansi(8);
        let luminance = |color: ColorU| {
            let channel = |value: u8| {
                let value = f64::from(value) / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
        };
        let contrast = (luminance(secondary) + 0.05) / (luminance(theme.background) + 0.05);
        assert!(contrast >= 4.5, "secondary text contrast was {contrast}");
    }

    #[test]
    fn window_material_solid_and_translucent() {
        let solid = Theme::light().with_window_material(true, 90, false);
        assert_eq!(solid.background.a, 255);
        assert_eq!(solid.content_background().a, 255);
        assert_eq!(solid.sidebar_background().a, 255);
        assert_eq!(solid.app_rail_background().a, 255);
        // Rail shell tone: surface 3 % toward black in light themes.
        assert_eq!(solid.app_rail_background(), c(247, 247, 247));

        let glass = Theme::light().with_window_material(false, 50, false);
        assert_eq!(glass.background.a, 127);
        // One coat on the body; content is clear over it (no second coat).
        assert_eq!(glass.content_background().a, 0);
        // Whole-window: sidebar goes clear over the body coat.
        assert_eq!(glass.sidebar_background().a, 0);
        // Whole-window glass: the rail shell itself is clear; the body
        // coat behind it (window_background) is what shows.
        assert_eq!(glass.app_rail_background().a, 0);
        assert_eq!(glass.window_background().a, 127);
        assert_eq!(glass.pane_surface().a, 0);
        // The tray sits outside the body, so it paints the coat itself.
        assert_eq!(glass.tray_background(), glass.window_background());

        // Translucent at 100 % is still glass: one opaque coat everywhere,
        // not the solid layering.
        let full = Theme::from_id("dark").with_window_material(false, 100, false);
        assert!(full.whole_window_glass());
        assert_eq!(full.window_background().a, 255);
        assert_eq!(full.app_rail_background().a, 0);
        assert_eq!(full.sidebar_background().a, 0);
        assert_eq!(full.content_background().a, 0);
        assert_eq!(full.tray_background(), full.window_background());

        let sidebar_only = Theme::light().with_window_material(false, 50, true);
        assert_eq!(sidebar_only.content_background().a, 255);
        // One coat on the body; the sidebar is clear over it.
        assert_eq!(sidebar_only.window_background().a, 127);
        assert_eq!(sidebar_only.sidebar_background().a, 0);
        // Sidebar-only: the shell wears the sidebar's coat, so rail,
        // header, tray and sidebar read as one glass piece.
        assert_eq!(
            sidebar_only.app_rail_background(),
            sidebar_only.sidebar_background()
        );
        assert_eq!(
            sidebar_only.tray_background(),
            sidebar_only.window_background()
        );
        assert_eq!(sidebar_only.pane_surface().a, 255);
    }

    #[test]
    fn gruvbox_dark_tones_follow_the_reference_recipe() {
        let theme = Theme::from_id("gruvbox_dark");
        // Window body: surface 16 % toward black; sidebar is the panel
        // tone (surface 1.7 % toward white); content is the surface.
        assert_eq!(theme.window_background(), c(0x22, 0x22, 0x22));
        assert_eq!(theme.sidebar_background(), c(0x2c, 0x2c, 0x2c));
        assert_eq!(theme.content_background(), c(0x28, 0x28, 0x28));
        // Panel and card lift only a little toward the ink.
        assert_eq!(theme.panel_background(), theme.block_background());
        assert!(theme.panel_background().r > theme.background.r);
        assert!(theme.sidebar_menu_background().r > theme.panel_background().r);
    }

    #[test]
    fn raised_surfaces_show_on_the_page_in_every_theme() {
        for info in Theme::all_infos() {
            let theme = info.theme;
            let page = theme.solid_bg();
            for (name, tone) in [
                ("outline", theme.outline()),
                ("border", theme.border()),
            ] {
                assert!(contrast_ratio(page, tone) > 1.15, "{}: {name}", info.id);
            }
            if !theme.is_dark {
                let steps = [page, theme.surface_1(), theme.surface_2(), theme.surface_3()];
                for (at, pair) in steps.windows(2).enumerate() {
                    assert!(contrast_ratio(pair[0], pair[1]) > 1.02, "{}: surface_{}", info.id, at + 1);
                }
                assert!(contrast_ratio(page, theme.surface_1()) > 1.05, "{}: cards", info.id);
                assert!(theme.surface_1() != theme.panel_background(), "{}", info.id);
            }
        }
    }

    #[test]
    fn light_menus_stay_white_and_their_rows_darken() {
        let theme = Theme::light();
        // At zero contrast on a white surface the under-tone lands on the
        // surface itself (the mix amount clamps at 0), never lighter.
        assert!(theme.window_background().r <= theme.background.r);
        assert_eq!(theme.sidebar_menu_background(), theme.solid_bg());
        assert!(theme.sidebar_menu_hover().r < theme.sidebar_menu_background().r);
    }

    #[test]
    fn ayu_dark_is_in_the_catalog() {
        let info = Theme::all_infos()
            .iter()
            .find(|theme| theme.id == "ayu_dark")
            .expect("saved Ayu Dark selections should remain available");
        assert_eq!(info.name, "Ayu Dark");
        assert!(info.theme.is_dark);
        assert_eq!(info.theme.background, c(0x0a, 0x0e, 0x14));
    }

    #[test]
    fn text_sizes_snap_to_the_type_scale() {
        let steps = [
            9.0, 9.5, 10.0, 10.5, 11.0, 11.5, 12.0, 12.5, 13.0, 13.5, 14.0, 17.0,
        ];
        let snapped = steps.map(type_scale_step);
        assert_eq!(
            snapped,
            [10.0, 10.0, 11.0, 11.0, 12.0, 12.0, 13.0, 13.0, 13.0, 14.0, 14.0, 17.0]
        );
    }

    #[test]
    fn panes_sit_on_the_primary_surface_in_dark_themes() {
        for id in ["gruvbox_dark", "github_dark"] {
            let theme = Theme::from_id(id);
            // Content and panes sit on the primary surface; the darker
            // under-surface is only the window body behind them.
            assert_eq!(theme.content_background(), theme.solid_bg(), "{id}");
            assert_eq!(theme.pane_surface(), theme.content_background(), "{id}");
            assert_eq!(theme.solid_background(), theme.content_background(), "{id}");
            assert!(
                relative_luminance(theme.sidebar_background())
                    > relative_luminance(theme.content_background()),
                "{id}"
            );
            assert!(
                relative_luminance(theme.window_background())
                    < relative_luminance(theme.content_background()),
                "{id}"
            );
            // Raised tones still read as raised on it.
            assert!(
                relative_luminance(theme.surface_1())
                    > relative_luminance(theme.content_background()),
                "{id}"
            );
        }
        let gruvbox = Theme::from_id("gruvbox_dark");
        assert_eq!(gruvbox.content_background(), c(0x28, 0x28, 0x28));
        let light = Theme::from_id("gruvbox_light");
        assert_eq!(light.content_background(), light.solid_bg());
    }
}
