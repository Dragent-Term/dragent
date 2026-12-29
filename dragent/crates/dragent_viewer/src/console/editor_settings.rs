//! Persisted editor + terminal preferences (vim mode, shell, typography, cursor).

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use warpui::fonts::Weight;

// ── Terminal preferences ──────────────────────────────────────────────────────

/// How the terminal cursor is drawn in the grid (and its command line).
/// Editors and text boxes always draw a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
}

impl CursorStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Block => dragent_i18n::translate_static("viewer.editor.label.block", "Block"),
            Self::Bar => dragent_i18n::translate_static("viewer.editor.label.bar", "Bar"),
            Self::Underline => dragent_i18n::translate_static("viewer.editor.label.underline", "Underline"),
        }
    }
}

pub const FONT_SIZE_MIN: f32 = 10.0;
pub const FONT_SIZE_MAX: f32 = 20.0;
pub const LINE_HEIGHT_PCT_MIN: u32 = 100;
pub const LINE_HEIGHT_PCT_MAX: u32 = 200;
pub const TAB_SIZE_MIN: u32 = 1;
pub const TAB_SIZE_MAX: u32 = 8;
pub const CURSOR_BLINK_RATE_MIN_MS: u32 = 200;
pub const CURSOR_BLINK_RATE_MAX_MS: u32 = 2000;
pub const AUTO_SAVE_DELAY_MIN_MS: u32 = 100;
pub const AUTO_SAVE_DELAY_MAX_MS: u32 = 10000;

/// Bounds of the terminal scroll-speed multiplier.
pub const SCROLL_MULTIPLIER_MIN: f32 = 0.5;
pub const SCROLL_MULTIPLIER_MAX: f32 = 3.0;

/// Bottom padding INSIDE each block, in pixels, for the two spacing modes.
/// The padding is part of the block's own height and background: blocks sit
/// edge to edge with no outside gap between them.
pub const BLOCK_BOTTOM_PADDING_PX: f32 = 16.0;
pub const BLOCK_BOTTOM_PADDING_COMPACT_PX: f32 = 8.0;

// Scrollback bounds live in `dragent_terminal` (single source of truth — the
// grid enforces the same limits); re-exported here for settings UI + tests.
pub use dragent_terminal::{
    SCROLLBACK_DEFAULT_LINES as SCROLLBACK_LINES_DEFAULT,
    SCROLLBACK_MAX_LINES as SCROLLBACK_LINES_MAX, SCROLLBACK_MIN_LINES as SCROLLBACK_LINES_MIN,
};

/// How macOS Option keys act in the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MacOptionAsAlt {
    #[default]
    Auto,
    True,
    False,
    Left,
    Right,
}

/// How applications running in the terminal may use the clipboard via
/// OSC 52. `WriteOnly` (the default) keeps copy-from-tmux/vim-over-SSH
/// working while reads — which would let anything printed in the terminal
/// exfiltrate the clipboard — stay off until explicitly enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Osc52ClipboardAccess {
    Off,
    #[default]
    WriteOnly,
    ReadWrite,
}

impl Osc52ClipboardAccess {
    /// Every mode, in the order settings menus present them.
    pub const ALL: [Self; 3] = [Self::Off, Self::WriteOnly, Self::ReadWrite];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => dragent_i18n::translate_static("viewer.editor.label.off", "Off"),
            Self::WriteOnly => dragent_i18n::translate_static("viewer.editor.label.write-only", "Write only"),
            Self::ReadWrite => dragent_i18n::translate_static("viewer.editor.label.read-and-write", "Read and write"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::WriteOnly => "write_only",
            Self::ReadWrite => "read_write",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "off" | "deny" | "none" => Some(Self::Off),
            "write_only" | "write" | "writeonly" => Some(Self::WriteOnly),
            "read_write" | "readwrite" | "read_and_write" => Some(Self::ReadWrite),
            _ => None,
        }
    }

    /// Whether an OSC 52 write may replace the clipboard.
    pub fn allows_write(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Whether an OSC 52 read query is answered from the clipboard.
    pub fn allows_read(self) -> bool {
        matches!(self, Self::ReadWrite)
    }
}

/// Vertical density of the block list.
///
/// `Normal` keeps the standard bottom padding inside each block; `Compact`
/// halves it so more commands fit in the same pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlockSpacing {
    #[default]
    Normal,
    Compact,
}

impl BlockSpacing {
    /// Every mode, in the order settings menus present them.
    pub const ALL: [Self; 2] = [Self::Normal, Self::Compact];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => dragent_i18n::translate_static("viewer.editor.label.normal", "Normal"),
            Self::Compact => dragent_i18n::translate_static("viewer.editor.label.compact", "Compact"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "normal" | "default" => Some(Self::Normal),
            "compact" | "tight" => Some(Self::Compact),
            _ => None,
        }
    }

    /// Bottom padding inside every block, in pixels.
    pub fn bottom_padding_px(self) -> f32 {
        match self {
            Self::Normal => BLOCK_BOTTOM_PADDING_PX,
            Self::Compact => BLOCK_BOTTOM_PADDING_COMPACT_PX,
        }
    }
}

/// What a bare right-click does in the terminal output.
///
/// Shift+right-click always opens the context menu, whatever this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RightClickBehavior {
    /// Open the block options / context menu (the historical behaviour).
    #[default]
    ContextMenu,
    /// Paste the clipboard.
    Paste,
    /// Copy the selection when there is one, otherwise paste.
    CopyOrPaste,
}

impl RightClickBehavior {
    /// Every behaviour, in the order settings menus present them.
    pub const ALL: [Self; 3] = [Self::ContextMenu, Self::Paste, Self::CopyOrPaste];

    pub fn label(self) -> &'static str {
        match self {
            Self::ContextMenu => dragent_i18n::translate_static("viewer.editor.label.context-menu", "Context menu"),
            Self::Paste => dragent_i18n::translate_static("viewer.editor.label.paste", "Paste"),
            Self::CopyOrPaste => dragent_i18n::translate_static("viewer.editor.label.copy-or-paste", "Copy or paste"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ContextMenu => "context_menu",
            Self::Paste => "paste",
            Self::CopyOrPaste => "copy_or_paste",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "context_menu" | "menu" | "context" => Some(Self::ContextMenu),
            "paste" => Some(Self::Paste),
            "copy_or_paste" | "copy_paste" | "copy_or_paste_selection" => Some(Self::CopyOrPaste),
            _ => None,
        }
    }
}

/// Where a terminal pane's input sits relative to its blocks.
///
/// `PinToBottom` is the classic block-list layout: blocks scroll above an
/// input that stays glued to the pane's bottom edge. `StartAtTop` starts the
/// input directly under the last block in an empty pane and lets growing
/// blocks push it down until it reaches the bottom, where it then stays
/// pinned. `PinToTop` pins the input to the top with blocks listed below it,
/// newest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TerminalInputPosition {
    #[default]
    PinToBottom,
    StartAtTop,
    PinToTop,
}

impl TerminalInputPosition {
    /// Every position, in the order settings menus present them.
    pub const ALL: [Self; 3] = [Self::PinToBottom, Self::StartAtTop, Self::PinToTop];

    pub fn label(self) -> &'static str {
        match self {
            Self::PinToBottom => dragent_i18n::translate_static("viewer.editor.label.pin-to-bottom", "Pin to bottom"),
            Self::StartAtTop => dragent_i18n::translate_static("viewer.editor.label.start-at-top", "Start at top"),
            Self::PinToTop => dragent_i18n::translate_static("viewer.editor.label.pin-to-top", "Pin to top"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PinToBottom => "pin_to_bottom",
            Self::StartAtTop => "start_at_top",
            Self::PinToTop => "pin_to_top",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "pin_to_bottom" | "bottom" => Some(Self::PinToBottom),
            "start_at_top" | "waterfall" | "classic" => Some(Self::StartAtTop),
            "pin_to_top" | "top" | "reverse" => Some(Self::PinToTop),
            _ => None,
        }
    }

    /// Blocks render newest-first (the inverted list used by `PinToTop`).
    pub fn is_pinned_to_top(self) -> bool {
        matches!(self, Self::PinToTop)
    }

    pub fn is_start_at_top(self) -> bool {
        matches!(self, Self::StartAtTop)
    }
}

impl MacOptionAsAlt {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => dragent_i18n::translate_static("viewer.editor.label.auto", "Auto"),
            Self::True => dragent_i18n::translate_static("viewer.editor.label.both-as-alt", "Both as Alt"),
            Self::False => dragent_i18n::translate_static("viewer.editor.label.never", "Never"),
            Self::Left => dragent_i18n::translate_static("viewer.editor.label.left-as-alt", "Left as Alt"),
            Self::Right => dragent_i18n::translate_static("viewer.editor.label.right-as-alt", "Right as Alt"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::True => "true",
            Self::False => "false",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "true" => Some(Self::True),
            "false" => Some(Self::False),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    /// Whether Option should be treated as Alt. WarpUI keystrokes do not
    /// distinguish left/right Option, so Left/Right behave like True
    /// (documented limitation); Auto follows the platform (macOS only).
    pub fn treats_option_as_alt(self) -> bool {
        match self {
            Self::True | Self::Left | Self::Right => true,
            Self::False => false,
            Self::Auto => cfg!(target_os = "macos"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalPrefs {
    /// Absolute path of the shell launched in new sessions. `None` = resolve
    /// the system default ($SHELL / login shell), exactly as before.
    #[serde(default)]
    pub default_shell: Option<String>,
    /// Code font: terminals, editors, diffs and code everywhere. `None`
    /// uses the platform default.
    #[serde(default)]
    pub font_family: Option<String>,
    /// Interface font: every other piece of text. `None` uses the system
    /// font (San Francisco on macOS, bundled Inter elsewhere).
    #[serde(default)]
    pub ui_font_family: Option<String>,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    /// Line height as a percentage of font size (120 = 1.2×).
    #[serde(default = "default_line_height_pct")]
    pub line_height_pct: u32,
    #[serde(default)]
    pub cursor_style: CursorStyle,
    /// The person picked `cursor_style` in Settings. Until then the
    /// terminal draws a block (files from before the block default record
    /// "bar" for everyone, chosen or not).
    #[serde(default)]
    pub cursor_style_chosen: bool,
    #[serde(default = "default_true")]
    pub cursor_blink: bool,
    /// Caret blink interval in milliseconds. Applies to both the editor
    /// caret and the terminal grid cursor.
    #[serde(default = "default_cursor_blink_rate_ms")]
    pub cursor_blink_rate_ms: u32,
    /// How macOS Option keys act in the PTY.
    #[serde(default)]
    pub mac_option_as_alt: MacOptionAsAlt,
    /// Map JIS ¥ key to backslash for PTY.
    #[serde(default)]
    pub jis_yen_to_backslash: bool,
    /// Auto-copy terminal selection.
    #[serde(default)]
    pub clipboard_on_select: bool,
    /// Strip gutter whitespace on copy.
    #[serde(default = "default_true")]
    pub copy_trims_gutter: bool,
    /// Extra chars that break words.
    /// `None` = default word boundaries.
    #[serde(default)]
    pub word_separator: Option<String>,
    /// Middle-click pastes.
    /// `None` = platform default (Linux pastes, elsewhere not).
    #[serde(default)]
    pub middle_click_paste: Option<bool>,
    /// Kept terminal history, in lines. There is no unlimited mode: values
    /// clamp to `[SCROLLBACK_LINES_MIN, SCROLLBACK_LINES_MAX]`, and a stored
    /// `0` (the legacy unlimited marker) loads as the default.
    #[serde(default = "default_scrollback_lines")]
    pub scrollback_lines: usize,
    /// Where the terminal input sits relative to its blocks.
    #[serde(default)]
    pub input_position: TerminalInputPosition,
    /// Whether applications in the terminal may access the clipboard
    /// via OSC 52 (writes and/or reads). Defaults to write-only.
    #[serde(default)]
    pub osc52_clipboard_access: Osc52ClipboardAccess,
    /// Ring the system bell on BEL. Off by default: a stray BEL from a
    /// script should not beep unasked.
    #[serde(default)]
    pub audible_bell: bool,
    /// Vertical density of the block list (normal or compact inner padding).
    #[serde(default)]
    pub block_spacing: BlockSpacing,
    /// Hairline at the bottom edge, inside each block (see BlockSpacing).
    /// On by default: with no outside gap, neighbouring blocks painted with
    /// the pane background need the line to stay distinguishable.
    #[serde(default = "default_true")]
    pub block_divider: bool,
    /// Forward pointer events to full-screen apps that request them.
    #[serde(default = "default_true")]
    pub mouse_reporting_enabled: bool,
    /// Forward wheel events to full-screen apps that request them.
    #[serde(default = "default_true")]
    pub scroll_reporting_enabled: bool,
    /// Forward focus in/out events to full-screen apps that request them.
    #[serde(default = "default_true")]
    pub focus_reporting_enabled: bool,
    /// Scroll distance multiplier for the mouse wheel, clamped 0.5–3.
    #[serde(default = "default_scroll_multiplier")]
    pub scroll_multiplier: f32,
    /// What a bare right-click does in the terminal output.
    #[serde(default)]
    pub right_click_behavior: RightClickBehavior,
    /// Show the click-hint tooltip when hovering a link.
    #[serde(default = "default_true")]
    pub link_tooltip: bool,
}

fn default_font_size() -> f32 {
    14.0
}

fn default_line_height_pct() -> u32 {
    // Compact default spacing keeps dense terminal output readable without
    // making command history consume the whole viewport.
    115
}

fn default_cursor_blink_rate_ms() -> u32 {
    800
}

fn default_tab_size() -> u32 {
    4
}

fn default_auto_save_delay_ms() -> u32 {
    1000
}

fn default_scrollback_lines() -> usize {
    SCROLLBACK_LINES_DEFAULT
}

fn default_scroll_multiplier() -> f32 {
    1.0
}

impl TerminalPrefs {
    /// The terminal's cursor: the one picked in Settings, else a block.
    pub fn terminal_cursor(&self) -> CursorStyle {
        if self.cursor_style_chosen {
            self.cursor_style
        } else {
            CursorStyle::Block
        }
    }
}

impl Default for TerminalPrefs {
    fn default() -> Self {
        Self {
            default_shell: None,
            font_family: None,
            ui_font_family: None,
            font_size: default_font_size(),
            line_height_pct: default_line_height_pct(),
            cursor_style: CursorStyle::Block,
            cursor_style_chosen: false,
            cursor_blink: true,
            cursor_blink_rate_ms: default_cursor_blink_rate_ms(),
            mac_option_as_alt: MacOptionAsAlt::Auto,
            jis_yen_to_backslash: false,
            clipboard_on_select: false,
            copy_trims_gutter: true,
            word_separator: None,
            middle_click_paste: None,
            scrollback_lines: default_scrollback_lines(),
            input_position: TerminalInputPosition::PinToBottom,
            osc52_clipboard_access: Osc52ClipboardAccess::WriteOnly,
            audible_bell: false,
            block_spacing: BlockSpacing::Normal,
            block_divider: true,
            mouse_reporting_enabled: true,
            scroll_reporting_enabled: true,
            focus_reporting_enabled: true,
            scroll_multiplier: default_scroll_multiplier(),
            right_click_behavior: RightClickBehavior::ContextMenu,
            link_tooltip: true,
        }
    }
}

impl TerminalPrefs {
    pub fn clamped_font_size(&self) -> f32 {
        self.font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)
    }

    pub fn line_height_ratio(&self) -> f32 {
        (self
            .line_height_pct
            .clamp(LINE_HEIGHT_PCT_MIN, LINE_HEIGHT_PCT_MAX) as f32)
            / 100.0
    }

    pub fn clamped_cursor_blink_rate_ms(&self) -> u32 {
        self.cursor_blink_rate_ms
            .clamp(CURSOR_BLINK_RATE_MIN_MS, CURSOR_BLINK_RATE_MAX_MS)
    }

    /// Resolve middle-click paste: explicit pref wins, otherwise Linux-only.
    pub fn middle_click_paste_enabled(&self) -> bool {
        match self.middle_click_paste {
            Some(v) => v,
            None => cfg!(target_os = "linux"),
        }
    }

    /// Effective scrollback cap, in lines. A stored `0` (legacy unlimited)
    /// loads as the default; anything else clamps to the mandatory bounds.
    pub fn clamped_scrollback_lines(&self) -> usize {
        if self.scrollback_lines == 0 {
            SCROLLBACK_LINES_DEFAULT
        } else {
            self.scrollback_lines
                .clamp(SCROLLBACK_LINES_MIN, SCROLLBACK_LINES_MAX)
        }
    }

    /// Extra word-break chars from the word-separator setting, if set.
    pub fn extra_word_separators(&self) -> Option<&str> {
        self.word_separator.as_deref().filter(|s| !s.is_empty())
    }

    /// Bottom padding inside every block for the current spacing mode.
    pub fn block_bottom_padding_px(&self) -> f32 {
        self.block_spacing.bottom_padding_px()
    }

    /// Effective scroll multiplier; a stored value outside the bounds
    /// (hand-edited file) clamps into them.
    pub fn clamped_scroll_multiplier(&self) -> f32 {
        if self.scroll_multiplier.is_finite() {
            self.scroll_multiplier
                .clamp(SCROLL_MULTIPLIER_MIN, SCROLL_MULTIPLIER_MAX)
        } else {
            1.0
        }
    }
}

// ── Source-editor preferences ───────────────────────────────────────────────
// NOTE: word wrap is deliberately not a setting yet. The visual-line stack
// (click mapping, scrolling, fold projection, gutter sync) assumes one
// visual row per physical line; wrapping needs a dedicated layout pass.

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorPrefs {
    /// Weight of all text in the app (Light … Bold); heavier text such as
    /// headings moves by the same number of steps.
    #[serde(default)]
    pub font_weight: Weight,
    /// Tab stop width in spaces (1–8).
    #[serde(default = "default_tab_size")]
    pub tab_size: u32,
    /// Tab key inserts spaces; when false it inserts a tab character.
    #[serde(default = "default_true")]
    pub insert_spaces: bool,
    /// Gutter with line numbers on source editors.
    /// Gutter with line numbers on source editors.
    #[serde(default = "default_true")]
    pub line_numbers: bool,
    /// Render spaces as visible dots.
    #[serde(default)]
    pub show_whitespace: bool,
    /// Indent-guide rails on source editors.
    #[serde(default = "default_true")]
    pub indent_guides: bool,
    /// Debounced save after edits.
    #[serde(default)]
    pub auto_save: bool,
    /// Delay before an autosave in milliseconds, clamped 100–10000.
    #[serde(default = "default_auto_save_delay_ms")]
    pub auto_save_delay_ms: u32,
    /// Miniature overview rail.
    #[serde(default)]
    pub minimap_enabled: bool,
    /// Empty/`None` follows the terminal code font.
    #[serde(default)]
    pub font_family: Option<String>,
    /// Soft-wrap long lines in source editors and
    /// markdown surfaces. Source grid layout is single-row-per-line, so
    /// `true` applies to markdown/wrapped surfaces and is persisted for
    /// the source editor until its layout pass lands.
    #[serde(default = "default_true")]
    pub word_wrap: bool,
    /// Squiggles in markdown preview.
    #[serde(default = "default_true")]
    pub spellcheck_enabled: bool,
    /// Review affordances on markdown.
    #[serde(default = "default_true")]
    pub markdown_review_tools: bool,
    /// Single-click opens a reusable preview.
    #[serde(default = "default_true")]
    pub preview_tabs: bool,
}

impl Default for EditorPrefs {
    fn default() -> Self {
        Self {
            font_weight: Weight::Normal,
            tab_size: default_tab_size(),
            insert_spaces: true,
            line_numbers: true,
            show_whitespace: false,
            indent_guides: true,
            auto_save: false,
            auto_save_delay_ms: default_auto_save_delay_ms(),
            minimap_enabled: false,
            font_family: None,
            word_wrap: true,
            spellcheck_enabled: true,
            markdown_review_tools: true,
            preview_tabs: true,
        }
    }
}

impl EditorPrefs {
    pub fn clamped_tab_size(&self) -> usize {
        (self.tab_size.clamp(TAB_SIZE_MIN, TAB_SIZE_MAX)) as usize
    }

    pub fn clamped_auto_save_delay_ms(&self) -> u32 {
        self.auto_save_delay_ms
            .clamp(AUTO_SAVE_DELAY_MIN_MS, AUTO_SAVE_DELAY_MAX_MS)
    }
}

// ── EditorSettings ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorSettings {
    #[serde(default)]
    pub vim_mode_enabled: bool,
    #[serde(default = "default_true")]
    pub input_autodetection_enabled: bool,
    #[serde(default)]
    pub terminal: TerminalPrefs,
    #[serde(default)]
    pub editor: EditorPrefs,
    #[serde(default)]
    pub typography: TypographyPrefs,
}

// ── Typography ───────────────────────────────────────────────────────────────

/// Interface text size bounds and default (the base every interface size
/// steps from).
pub const INTERFACE_FONT_SIZE_MIN: f32 = 11.0;
pub const INTERFACE_FONT_SIZE_MAX: f32 = 18.0;
pub const INTERFACE_FONT_SIZE_DEFAULT: f32 = 13.0;
/// The largest an agent chat's messages get.
pub const CHAT_FONT_SIZE_MAX: f32 = 24.0;

/// Four kinds of text, each with its own family and size: the interface,
/// the prompt box, code (editors, diffs, code blocks) and the terminal.
/// Families live where they always have: the interface family in
/// `terminal.ui_font_family`, the terminal family and size in `terminal`,
/// and the code family in `editor.font_family`. Until `separate` is on, the
/// prompt follows the interface and code follows the terminal (one
/// monospace font).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypographyPrefs {
    #[serde(default = "default_interface_size")]
    pub interface_size: f32,
    #[serde(default)]
    pub separate: bool,
    #[serde(default)]
    pub prompt_family: Option<String>,
    #[serde(default = "default_interface_size")]
    pub prompt_size: f32,
    #[serde(default = "default_font_size")]
    pub code_size: f32,
    /// The conversation in an agent chat: `None` follows the interface font.
    #[serde(default)]
    pub chat_family: Option<String>,
    /// `None` follows the interface size, one step up.
    #[serde(default)]
    pub chat_size: Option<f32>,
    #[serde(default)]
    pub chat_width: ChatWidth,
}

/// How wide an agent chat's conversation and message box get.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatWidth {
    Narrow,
    #[default]
    Standard,
    Wide,
    /// As wide as the pane.
    Full,
}

impl ChatWidth {
    pub const ALL: [ChatWidth; 4] =
        [ChatWidth::Narrow, ChatWidth::Standard, ChatWidth::Wide, ChatWidth::Full];

    /// The widest the conversation gets, in pixels.
    pub fn lane(self) -> f32 {
        match self {
            ChatWidth::Narrow => 600.0,
            ChatWidth::Standard => crate::theme::CHAT_LANE,
            ChatWidth::Wide => 980.0,
            ChatWidth::Full => 100_000.0,
        }
    }
}

fn default_interface_size() -> f32 {
    INTERFACE_FONT_SIZE_DEFAULT
}

impl Default for TypographyPrefs {
    fn default() -> Self {
        Self {
            interface_size: default_interface_size(),
            separate: false,
            prompt_family: None,
            prompt_size: default_interface_size(),
            code_size: default_font_size(),
            chat_family: None,
            chat_size: None,
            chat_width: ChatWidth::default(),
        }
    }
}

impl EditorSettings {
    /// The font of an agent chat's conversation; `None` is the platform's
    /// interface font.
    pub fn chat_family(&self) -> Option<&str> {
        self.typography.chat_family.as_deref().or(self.interface_family())
    }

    /// The size of an agent chat's messages, when the person chose one.
    pub fn chat_size(&self) -> Option<f32> {
        self.typography
            .chat_size
            .map(|size| size.clamp(INTERFACE_FONT_SIZE_MIN, CHAT_FONT_SIZE_MAX))
    }

    /// The interface family; `None` is the platform's interface font.
    pub fn interface_family(&self) -> Option<&str> {
        self.terminal.ui_font_family.as_deref()
    }

    pub fn interface_size(&self) -> f32 {
        self.typography
            .interface_size
            .clamp(INTERFACE_FONT_SIZE_MIN, INTERFACE_FONT_SIZE_MAX)
    }

    /// The prompt box's family; `None` follows the interface font.
    pub fn prompt_family(&self) -> Option<&str> {
        if self.typography.separate {
            self.typography
                .prompt_family
                .as_deref()
                .or(self.interface_family())
        } else {
            self.interface_family()
        }
    }

    pub fn prompt_size(&self) -> f32 {
        if self.typography.separate {
            self.typography
                .prompt_size
                .clamp(INTERFACE_FONT_SIZE_MIN, INTERFACE_FONT_SIZE_MAX + 2.0)
        } else {
            self.interface_size()
        }
    }

    /// Code's family (editors, diffs, code blocks); `None` is the platform's
    /// monospace font.
    pub fn code_family(&self) -> Option<&str> {
        if self.typography.separate {
            self.editor
                .font_family
                .as_deref()
                .or(self.terminal_family())
        } else {
            self.terminal_family()
        }
    }

    pub fn code_size(&self) -> f32 {
        if self.typography.separate {
            self.typography
                .code_size
                .clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)
        } else {
            self.terminal.clamped_font_size()
        }
    }

    pub fn terminal_family(&self) -> Option<&str> {
        self.terminal.font_family.as_deref()
    }

    pub fn terminal_size(&self) -> f32 {
        self.terminal.clamped_font_size()
    }

    /// Every text size, ready for [`crate::theme::set_typography`].
    pub fn text_sizes(&self) -> crate::theme::TextSizes {
        crate::theme::TextSizes {
            interface: self.interface_size(),
            prompt: self.prompt_size(),
            code: self.code_size(),
            terminal: self.terminal_size(),
            terminal_line_height: self.terminal.line_height_ratio(),
            chat: self.chat_size(),
            chat_lane: self.typography.chat_width.lane(),
        }
    }
}

fn default_true() -> bool {
    true
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            vim_mode_enabled: false,
            input_autodetection_enabled: true,
            terminal: TerminalPrefs::default(),
            editor: EditorPrefs::default(),
            typography: TypographyPrefs::default(),
        }
    }
}

impl EditorSettings {
    pub fn config_path() -> PathBuf {
        // No config dir in the browser; the wasm viewer just falls back to
        // defaults (the read below errors → `unwrap_or_default`).
        #[cfg(not(target_family = "wasm"))]
        let base = dragent_paths::home();
        #[cfg(target_family = "wasm")]
        let base = PathBuf::from(".");
        base.join("settings.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let settings: Self = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        settings.publish_terminal_gates();
        settings
    }

    /// Push prefs the terminal emulator reads without a settings handle
    /// (it lives below this crate) into their process-wide gates. Called
    /// whenever settings are loaded or saved.
    fn publish_terminal_gates(&self) {
        dragent_terminal::bell::set_audible_bell_enabled(self.terminal.audible_bell);
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
        Self::refresh_global(self);
    }

    pub fn toggle_vim_mode(&mut self) -> bool {
        self.vim_mode_enabled = !self.vim_mode_enabled;
        self.save();
        self.vim_mode_enabled
    }

    // ── Global snapshot ───────────────────────────────────────────────────────
    //
    // Render paths (grid metrics, cursor painting) and session spawns read the
    // terminal prefs through this cached snapshot; `save()` refreshes it.

    fn global_cell() -> &'static RwLock<Arc<EditorSettings>> {
        static GLOBAL: OnceLock<RwLock<Arc<EditorSettings>>> = OnceLock::new();
        GLOBAL.get_or_init(|| RwLock::new(Arc::new(EditorSettings::load())))
    }

    /// Current settings snapshot (cheap: one RwLock read + Arc clone).
    pub fn global() -> Arc<EditorSettings> {
        Self::global_cell()
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    fn refresh_global(settings: &EditorSettings) {
        settings.publish_terminal_gates();
        let snapshot = Arc::new(settings.clone());
        match Self::global_cell().write() {
            Ok(mut g) => *g = snapshot,
            Err(mut p) => **p.get_mut() = snapshot,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_prefs_scrollback_cap() {
        // Fresh default is 10,000 — and legacy files without the key agree.
        assert_eq!(TerminalPrefs::default().scrollback_lines, 10_000);
        let legacy: EditorSettings = serde_json::from_str(r#"{"vim_mode_enabled":true}"#).unwrap();
        assert_eq!(legacy.terminal.clamped_scrollback_lines(), 10_000);
        // A stored 0 (legacy unlimited marker) loads as the default.
        let zero: EditorSettings =
            serde_json::from_str(r#"{"terminal":{"scrollback_lines":0}}"#).unwrap();
        assert_eq!(zero.terminal.scrollback_lines, 0);
        assert_eq!(zero.terminal.clamped_scrollback_lines(), 10_000);
        // Anything else clamps to the mandatory [1_000, 200_000].
        let mut p = TerminalPrefs::default();
        p.scrollback_lines = 500;
        assert_eq!(p.clamped_scrollback_lines(), 1_000);
        p.scrollback_lines = 1_000;
        assert_eq!(p.clamped_scrollback_lines(), 1_000);
        p.scrollback_lines = 50_000;
        assert_eq!(p.clamped_scrollback_lines(), 50_000);
        p.scrollback_lines = 200_000;
        assert_eq!(p.clamped_scrollback_lines(), 200_000);
        p.scrollback_lines = 999_999;
        assert_eq!(p.clamped_scrollback_lines(), 200_000);
        // Round-trips through JSON.
        p.scrollback_lines = 25_000;
        let json = serde_json::to_string(&p).unwrap();
        let back: TerminalPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.scrollback_lines, 25_000);
        assert_eq!(back.clamped_scrollback_lines(), 25_000);
    }

    #[test]
    fn terminal_prefs_default_from_legacy_json() {
        // Old settings.json without the `terminal` section loads with defaults.
        let s: EditorSettings = serde_json::from_str(r#"{"vim_mode_enabled":true}"#).unwrap();
        assert!(s.vim_mode_enabled);
        assert_eq!(s.terminal.font_size, 14.0);
        assert_eq!(s.terminal.line_height_pct, 115);
        assert_eq!(s.terminal.cursor_style, CursorStyle::Block);
        assert_eq!(s.terminal.terminal_cursor(), CursorStyle::Block);
        assert!(s.terminal.cursor_blink);
        assert!(s.terminal.default_shell.is_none());
        assert!(s.terminal.font_family.is_none());
        assert!(s.terminal.ui_font_family.is_none());
        // Input defaults.
        assert_eq!(s.terminal.mac_option_as_alt, MacOptionAsAlt::Auto);
        assert!(!s.terminal.jis_yen_to_backslash);
        assert!(!s.terminal.clipboard_on_select);
        assert!(s.terminal.copy_trims_gutter);
        assert!(s.terminal.word_separator.is_none());
        assert!(s.terminal.middle_click_paste.is_none());
    }

    #[test]
    fn the_terminal_cursor_is_a_block_until_one_is_picked() {
        // A file from before the block default says "bar", unchosen.
        let s: EditorSettings =
            serde_json::from_str(r#"{"terminal":{"cursor_style":"bar"}}"#).unwrap();
        assert_eq!(s.terminal.terminal_cursor(), CursorStyle::Block);
        let s: EditorSettings = serde_json::from_str(
            r#"{"terminal":{"cursor_style":"underline","cursor_style_chosen":true}}"#,
        )
        .unwrap();
        assert_eq!(s.terminal.terminal_cursor(), CursorStyle::Underline);
    }

    #[test]
    fn terminal_input_position_default_and_round_trip() {
        // Legacy files without the key default to pin-to-bottom, as does a
        // fresh `TerminalPrefs`.
        let legacy: EditorSettings = serde_json::from_str(r#"{"vim_mode_enabled":true}"#).unwrap();
        assert_eq!(
            legacy.terminal.input_position,
            TerminalInputPosition::PinToBottom
        );
        assert_eq!(
            TerminalPrefs::default().input_position,
            TerminalInputPosition::PinToBottom
        );
        // Stored spellings round-trip, in both snake_case JSON and the
        // hyphenated spellings accepted from text input.
        for (json, expected) in [
            ("pin_to_bottom", TerminalInputPosition::PinToBottom),
            ("start_at_top", TerminalInputPosition::StartAtTop),
            ("pin_to_top", TerminalInputPosition::PinToTop),
        ] {
            let p: TerminalPrefs =
                serde_json::from_str(&format!(r#"{{"input_position":"{json}"}}"#)).unwrap();
            assert_eq!(p.input_position, expected);
            assert_eq!(p.input_position.as_str(), json);
            assert_eq!(expected.label().is_empty(), false);
        }
        assert_eq!(
            TerminalInputPosition::parse("pin-to-bottom"),
            Some(TerminalInputPosition::PinToBottom)
        );
        assert_eq!(
            TerminalInputPosition::parse(" Start-At-Top "),
            Some(TerminalInputPosition::StartAtTop)
        );
        assert_eq!(
            TerminalInputPosition::parse("top"),
            Some(TerminalInputPosition::PinToTop)
        );
        assert_eq!(TerminalInputPosition::parse("middle"), None);
        assert!(TerminalInputPosition::StartAtTop.is_start_at_top());
        assert!(TerminalInputPosition::PinToTop.is_pinned_to_top());
        assert!(!TerminalInputPosition::PinToBottom.is_pinned_to_top());
    }

    #[test]
    fn osc52_clipboard_access_default_and_round_trip() {
        // Default is write-only, including for legacy files without the key.
        assert_eq!(
            TerminalPrefs::default().osc52_clipboard_access,
            Osc52ClipboardAccess::WriteOnly
        );
        let legacy: EditorSettings = serde_json::from_str(r#"{"vim_mode_enabled":true}"#).unwrap();
        assert_eq!(
            legacy.terminal.osc52_clipboard_access,
            Osc52ClipboardAccess::WriteOnly
        );
        // Each mode round-trips and gates reads/writes as labelled.
        let matrix = [
            (Osc52ClipboardAccess::Off, false, false),
            (Osc52ClipboardAccess::WriteOnly, true, false),
            (Osc52ClipboardAccess::ReadWrite, true, true),
        ];
        for (mode, writes, reads) in matrix {
            assert_eq!(mode.allows_write(), writes, "{mode:?}");
            assert_eq!(mode.allows_read(), reads, "{mode:?}");
            let p: TerminalPrefs = serde_json::from_str(&format!(
                r#"{{"osc52_clipboard_access":"{}"}}"#,
                mode.as_str()
            ))
            .unwrap();
            assert_eq!(p.osc52_clipboard_access, mode);
            assert_eq!(Osc52ClipboardAccess::parse(mode.as_str()), Some(mode));
            assert!(!mode.label().is_empty());
        }
        assert_eq!(
            Osc52ClipboardAccess::parse("deny"),
            Some(Osc52ClipboardAccess::Off)
        );
        assert_eq!(Osc52ClipboardAccess::parse("bogus"), None);
    }

    #[test]
    fn terminal_reporting_and_behavior_prefs_default_and_round_trip() {
        // Defaults, including for legacy files without the keys.
        let legacy: EditorSettings = serde_json::from_str(r#"{"vim_mode_enabled":true}"#).unwrap();
        let defaults = TerminalPrefs::default();
        assert!(!defaults.audible_bell);
        assert!(!legacy.terminal.audible_bell);
        assert_eq!(defaults.block_spacing, BlockSpacing::Normal);
        assert_eq!(legacy.terminal.block_spacing, BlockSpacing::Normal);
        // Divider is on by default, including for legacy files.
        assert!(defaults.block_divider);
        assert!(legacy.terminal.block_divider);
        for enabled in [
            defaults.mouse_reporting_enabled,
            defaults.scroll_reporting_enabled,
            defaults.focus_reporting_enabled,
            legacy.terminal.mouse_reporting_enabled,
            legacy.terminal.scroll_reporting_enabled,
            legacy.terminal.focus_reporting_enabled,
        ] {
            assert!(enabled);
        }
        assert_eq!(defaults.scroll_multiplier, 1.0);
        assert_eq!(defaults.clamped_scroll_multiplier(), 1.0);
        assert_eq!(
            defaults.right_click_behavior,
            RightClickBehavior::ContextMenu
        );
        assert!(defaults.link_tooltip);
        assert!(legacy.terminal.link_tooltip);

        // Everything round-trips through JSON.
        let mut p = TerminalPrefs::default();
        p.audible_bell = true;
        p.block_spacing = BlockSpacing::Compact;
        p.mouse_reporting_enabled = false;
        p.scroll_reporting_enabled = false;
        p.focus_reporting_enabled = false;
        p.scroll_multiplier = 2.5;
        p.right_click_behavior = RightClickBehavior::CopyOrPaste;
        p.block_divider = false;
        p.link_tooltip = false;
        let json = serde_json::to_string(&p).unwrap();
        let back: TerminalPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);

        // Spacing drives the padding inside each block.
        assert_eq!(
            BlockSpacing::Normal.bottom_padding_px(),
            BLOCK_BOTTOM_PADDING_PX
        );
        assert_eq!(
            BlockSpacing::Compact.bottom_padding_px(),
            BLOCK_BOTTOM_PADDING_COMPACT_PX
        );
        assert_eq!(p.block_bottom_padding_px(), BLOCK_BOTTOM_PADDING_COMPACT_PX);
        assert_eq!(
            TerminalPrefs::default().block_bottom_padding_px(),
            BLOCK_BOTTOM_PADDING_PX
        );

        // The multiplier clamps into 0.5–3 and rejects non-finite values.
        p.scroll_multiplier = 0.0;
        assert_eq!(p.clamped_scroll_multiplier(), SCROLL_MULTIPLIER_MIN);
        p.scroll_multiplier = 99.0;
        assert_eq!(p.clamped_scroll_multiplier(), SCROLL_MULTIPLIER_MAX);
        p.scroll_multiplier = f32::NAN;
        assert_eq!(p.clamped_scroll_multiplier(), 1.0);

        // Select and right-click spellings round-trip, in both the stored
        // snake_case form and the hyphenated CLI form.
        for spacing in BlockSpacing::ALL {
            assert!(!spacing.label().is_empty());
            assert_eq!(BlockSpacing::parse(spacing.as_str()), Some(spacing));
            assert_eq!(
                BlockSpacing::parse(&spacing.as_str().replace('_', "-")),
                Some(spacing)
            );
        }
        assert_eq!(BlockSpacing::parse("bogus"), None);
        for behavior in RightClickBehavior::ALL {
            assert!(!behavior.label().is_empty());
            assert_eq!(RightClickBehavior::parse(behavior.as_str()), Some(behavior));
            assert_eq!(
                RightClickBehavior::parse(&behavior.as_str().replace('_', "-")),
                Some(behavior)
            );
        }
        assert_eq!(RightClickBehavior::parse("bogus"), None);
    }

    #[test]
    fn block_divider_defaults_on_and_round_trips() {
        // Missing key (legacy file) loads as on, as does a fresh default.
        let legacy: EditorSettings = serde_json::from_str(r#"{"terminal":{}}"#).unwrap();
        assert!(legacy.terminal.block_divider);
        assert!(TerminalPrefs::default().block_divider);
        // Off round-trips through JSON.
        let off: TerminalPrefs = serde_json::from_str(r#"{"block_divider":false}"#).unwrap();
        assert!(!off.block_divider);
        let mut p = TerminalPrefs::default();
        p.block_divider = false;
        let back: TerminalPrefs =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn terminal_prefs_round_trip() {
        let mut s = EditorSettings::default();
        s.terminal.default_shell = Some("/bin/zsh".into());
        s.terminal.font_family = Some("Menlo".into());
        s.terminal.ui_font_family = Some("Inter".into());
        s.terminal.font_size = 16.0;
        s.terminal.line_height_pct = 150;
        s.terminal.cursor_style = CursorStyle::Bar;
        s.terminal.cursor_blink = false;
        s.terminal.mac_option_as_alt = MacOptionAsAlt::Left;
        s.terminal.jis_yen_to_backslash = true;
        s.terminal.clipboard_on_select = true;
        s.terminal.copy_trims_gutter = false;
        s.terminal.word_separator = Some(":".into());
        s.terminal.middle_click_paste = Some(true);
        s.terminal.input_position = TerminalInputPosition::StartAtTop;
        let json = serde_json::to_string(&s).unwrap();
        let r: EditorSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(r.terminal, s.terminal);
        assert_eq!(r.terminal.line_height_ratio(), 1.5);
    }

    #[test]
    fn terminal_input_legacy_json_and_helpers() {
        // Partial terminal JSON from older files still loads with new defaults.
        let s: EditorSettings = serde_json::from_str(r#"{"terminal":{"font_size":14.0}}"#).unwrap();
        assert_eq!(s.terminal.mac_option_as_alt, MacOptionAsAlt::Auto);
        assert!(s.terminal.copy_trims_gutter);
        assert!(s.terminal.word_separator.is_none());
        // Helpers.
        assert_eq!(MacOptionAsAlt::parse("left"), Some(MacOptionAsAlt::Left));
        assert_eq!(MacOptionAsAlt::Auto.as_str(), "auto");
        assert!(!MacOptionAsAlt::False.treats_option_as_alt());
        assert!(MacOptionAsAlt::True.treats_option_as_alt());
        let mut p = TerminalPrefs::default();
        p.word_separator = Some(String::new());
        assert!(p.extra_word_separators().is_none());
        p.word_separator = Some(":".into());
        assert_eq!(p.extra_word_separators(), Some(":"));
    }

    #[test]
    fn terminal_prefs_clamping() {
        let mut p = TerminalPrefs::default();
        p.font_size = 99.0;
        p.line_height_pct = 900;
        assert_eq!(p.clamped_font_size(), FONT_SIZE_MAX);
        assert_eq!(p.line_height_ratio(), 2.0);
    }

    #[test]
    fn editor_prefs_default_from_legacy_json() {
        // Old settings.json without `editor` or blink-rate loads defaults.
        let s: EditorSettings = serde_json::from_str(r#"{"vim_mode_enabled":true}"#).unwrap();
        assert_eq!(s.editor.font_weight, Weight::Normal);
        assert_eq!(s.editor.tab_size, 4);
        assert!(s.editor.insert_spaces);
        assert!(s.editor.line_numbers);
        assert!(!s.editor.show_whitespace);
        assert!(s.editor.indent_guides);
        assert_eq!(s.terminal.cursor_blink_rate_ms, 800);
        // Editor defaults.
        assert!(!s.editor.auto_save);
        assert_eq!(s.editor.auto_save_delay_ms, 1000);
        assert!(!s.editor.minimap_enabled);
        assert!(s.editor.font_family.is_none());
        assert!(s.editor.word_wrap);
        assert!(s.editor.spellcheck_enabled);
        assert!(s.editor.markdown_review_tools);
        assert!(s.editor.preview_tabs);
    }

    #[test]
    fn editor_prefs_round_trip_and_clamping() {
        use warpui::fonts::Weight as W;
        let mut s = EditorSettings::default();
        s.editor.font_weight = W::Bold;
        s.editor.tab_size = 2;
        s.editor.insert_spaces = false;
        s.editor.line_numbers = false;
        s.editor.show_whitespace = true;
        s.editor.indent_guides = false;
        s.editor.auto_save = true;
        s.editor.auto_save_delay_ms = 2500;
        s.editor.minimap_enabled = true;
        s.editor.font_family = Some("Menlo".into());
        s.editor.word_wrap = false;
        s.editor.spellcheck_enabled = false;
        s.editor.markdown_review_tools = false;
        s.editor.preview_tabs = false;
        s.terminal.cursor_blink_rate_ms = 1200;
        let json = serde_json::to_string(&s).unwrap();
        let r: EditorSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(r.editor.font_weight, W::Bold);
        assert_eq!(r.editor.clamped_tab_size(), 2);
        assert!(!r.editor.insert_spaces);
        assert!(!r.editor.line_numbers);
        assert!(r.editor.show_whitespace);
        assert!(!r.editor.indent_guides);
        assert!(r.editor.auto_save);
        assert_eq!(r.editor.clamped_auto_save_delay_ms(), 2500);
        assert!(r.editor.minimap_enabled);
        assert_eq!(r.editor.font_family.as_deref(), Some("Menlo"));
        assert!(!r.editor.word_wrap);
        assert!(!r.editor.spellcheck_enabled);
        assert!(!r.editor.markdown_review_tools);
        assert!(!r.editor.preview_tabs);
        assert_eq!(r.terminal.clamped_cursor_blink_rate_ms(), 1200);
        s.editor.tab_size = 99;
        s.terminal.cursor_blink_rate_ms = 99;
        s.editor.auto_save_delay_ms = 99;
        assert_eq!(s.editor.clamped_tab_size(), TAB_SIZE_MAX as usize);
        assert_eq!(
            s.terminal.clamped_cursor_blink_rate_ms(),
            CURSOR_BLINK_RATE_MIN_MS
        );
        assert_eq!(
            s.editor.clamped_auto_save_delay_ms(),
            AUTO_SAVE_DELAY_MIN_MS
        );
        s.editor.auto_save_delay_ms = 99_999;
        assert_eq!(
            s.editor.clamped_auto_save_delay_ms(),
            AUTO_SAVE_DELAY_MAX_MS
        );
    }
}
