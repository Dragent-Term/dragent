use std::collections::HashMap;

use dragent_terminal::{Color as TermColor, Emulator, Flags};
use warpui::color::ColorU;

use crate::theme::Theme;

/// An OSC 8 hyperlink as printed: the `id=` parameter value plus the URI.
/// Kept semantic (strings, not a registry slot) so finished blocks and
/// mirrors carry working links without the originating emulator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SemanticHyperlink {
    pub id: String,
    pub uri: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextSpan {
    pub text: String,
    pub color: Option<ColorU>,
    pub bg: Option<ColorU>,
    /// SGR attribute bits (bold/italic/underline/…). Same bit layout as
    /// `dragent_terminal::Flags` masked to `SGR_MASK`, with `INVERSE` excluded —
    /// reverse video is already resolved into `color`/`bg` by
    /// [`styled_to_colored`]. Zero for synthetic/decoration spans. The
    /// underline flavour (single/double/curly/dotted/dashed) rides in these
    /// bits via the `Flags` pattern; see `Flags::underline_style`.
    pub flags: u16,
    /// Underline colour (SGR 58; `None` = use the foreground, as SGR 59).
    /// Defaults to `None` for synthetic spans via `..Default::default()`.
    pub underline_color: Option<ColorU>,
    /// OSC 8 hyperlink for this span, when the app printed one.
    pub hyperlink: Option<SemanticHyperlink>,
}

impl TextSpan {
    /// A span with no underline colour (the common synthetic case).
    pub fn new(
        text: String,
        color: Option<ColorU>,
        bg: Option<ColorU>,
        flags: u16,
    ) -> Self {
        Self {
            text,
            color,
            bg,
            flags,
            underline_color: None,
            hyperlink: None,
        }
    }
}

/// How strongly dim text (SGR 2) is drawn relative to its normal colour.
const DIM_TEXT_OPACITY: f32 = 0.6;

impl TextSpan {
    /// The colour this span's text is drawn in: the app's own, faded when it
    /// asked for dim text.
    pub fn foreground(&self, default: ColorU) -> ColorU {
        let color = self.color.unwrap_or(default);
        if self.flags & Flags::DIM.bits() == 0 {
            return color;
        }
        ColorU {
            a: (f32::from(color.a) * DIM_TEXT_OPACITY) as u8,
            ..color
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColoredLine {
    /// Mirrors `StyledLine::wrapped`: this row auto-wrapped into the next, so
    /// the two are one logical line (link detection joins them).
    pub wrapped: bool,
    pub spans: Vec<TextSpan>,
}

impl ColoredLine {
    /// Concatenated plain text of all spans (no styling), for search/filtering.
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    pub fn apply_semantic_fallback(&mut self, theme: &Theme) {
        let combined: String = self.spans.iter().map(|s| s.text.as_str()).collect();
        let lower = combined.to_lowercase();

        let color = if lower.contains("error")
            || lower.contains("err!")
            || lower.contains("failed")
            || lower.contains("eaddrinuse")
            || lower.contains("npm err")
            || lower.contains("eaddrinuse:")
        {
            Some(theme.ansi_red())
        } else if lower.contains("npm warn")
            || lower.contains("deprecated")
            || lower.contains("warn")
            || lower.contains("warning")
        {
            Some(theme.ui_yellow())
        } else if lower.contains("success")
            || lower.contains("found 0 vulnerabilities")
            || lower.contains("✓")
        {
            Some(theme.ansi_green())
        } else if combined.trim_start().starts_with("at ") || combined.contains("    at ") {
            Some(theme.sub_text())
        } else {
            return;
        };

        if self.spans.iter().all(|s| s.color.is_none()) {
            for span in &mut self.spans {
                span.color = color;
            }
        }
    }
}

/// One finished-block span in semantic form: colours stay as the terminal's
/// own [`TermColor`] (named/indexed/RGB) and are resolved against the current
/// theme only when a line is materialised for paint ([`semantic_to_colored`]),
/// so a theme switch recolours history instead of leaving completion-time RGB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticSpan {
    pub text: String,
    pub fg: TermColor,
    pub bg: TermColor,
    /// SGR bits incl. `INVERSE` (resolved into fg/bg at paint time, exactly as
    /// `styled_to_colored_exact` does for live lines).
    pub flags: u16,
    pub underline_color: Option<TermColor>,
    pub hyperlink: Option<SemanticHyperlink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticLine {
    pub wrapped: bool,
    pub spans: Vec<SemanticSpan>,
}

impl SemanticLine {
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// Palette-keyed cache for `TermColor -> ColorU` resolution. Keyed by the
/// theme's background/foreground and 16-colour ANSI palette: rebuilding the
/// map when any of them changes keeps repeat resolution O(1) per colour.
#[derive(Default)]
pub struct PaletteCache {
    key: Option<PaletteKey>,
    map: HashMap<TermColor, Option<ColorU>>,
}

#[derive(Clone, PartialEq, Eq)]
struct PaletteKey {
    background: ColorU,
    foreground: ColorU,
    ansi_normal: [ColorU; 8],
    ansi_bright: [ColorU; 8],
}

impl PaletteCache {
    pub fn resolve(&mut self, theme: &Theme, color: TermColor) -> Option<ColorU> {
        let key = PaletteKey {
            background: theme.background,
            foreground: theme.foreground,
            ansi_normal: theme.ansi_normal,
            ansi_bright: theme.ansi_bright,
        };
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.map.clear();
        }
        *self.map.entry(color).or_insert_with(|| term_color_to_ui(color, theme))
    }
}

/// Joins soft-wrapped rows back into whole lines, so finished output can be
/// re-wrapped at any width: rows wrapped at a narrow width would otherwise
/// stay broken when the pane widens.
pub fn join_soft_wrapped(lines: Vec<SemanticLine>) -> Vec<SemanticLine> {
    let mut joined: Vec<SemanticLine> = Vec::with_capacity(lines.len());
    for line in lines {
        match joined.last_mut() {
            Some(previous) if previous.wrapped => {
                previous.wrapped = line.wrapped;
                for span in line.spans {
                    match previous.spans.last_mut() {
                        Some(last)
                            if last.fg == span.fg
                                && last.bg == span.bg
                                && last.flags == span.flags
                                && last.underline_color == span.underline_color
                                && last.hyperlink == span.hyperlink =>
                        {
                            last.text.push_str(&span.text)
                        }
                        _ => previous.spans.push(span),
                    }
                }
            }
            _ => joined.push(line),
        }
    }
    joined
}

/// Snapshot all non-blank lines from an emulator grid as semantic lines.
/// Hyperlinks resolve through the emulator's registry at snapshot time.
pub fn snapshot_emulator_semantic(emu: &Emulator) -> Vec<SemanticLine> {
    emulator_content_lines(emu)
        .iter()
        .map(|l| styled_to_semantic(l, emu))
        .collect()
}

/// Convert one emulator `StyledLine` to semantic form, resolving its numeric
/// hyperlink ids through `emu` (ids that no longer resolve become unlinked).
pub fn styled_to_semantic(
    line: &dragent_terminal::StyledLine,
    emu: &Emulator,
) -> SemanticLine {
    SemanticLine {
        wrapped: line.wrapped,
        spans: line
            .spans
            .iter()
            .map(|span| SemanticSpan {
                text: span.text.clone(),
                fg: span.style.fg,
                bg: span.style.bg,
                flags: (span.style.flags & Flags::SGR_MASK).bits(),
                underline_color: span.style.underline_color,
                hyperlink: if span.hyperlink_id == 0 {
                    None
                } else {
                    emu.hyperlink(span.hyperlink_id).map(|(id, uri)| SemanticHyperlink {
                        id: id.to_string(),
                        uri: uri.to_string(),
                    })
                },
            })
            .collect(),
    }
}

/// Materialise one semantic line to paint form against `theme`. Mirrors
/// `styled_to_colored_exact` exactly (inverse swap, fg/bg fallbacks), with
/// colours resolved through `cache`.
pub fn semantic_to_colored(
    line: &SemanticLine,
    theme: &Theme,
    cache: &mut PaletteCache,
) -> ColoredLine {
    let spans: Vec<TextSpan> = line
        .spans
        .iter()
        .map(|span| {
            let mut fg = cache.resolve(theme, span.fg);
            let mut bg = cache.resolve(theme, span.bg);
            if span.flags & Flags::INVERSE.bits() != 0 {
                std::mem::swap(&mut fg, &mut bg);
                fg = fg.or_else(|| Some(theme.content_background()));
                bg = bg.or_else(|| Some(theme.main_text()));
            }
            let flags = span.flags & !Flags::INVERSE.bits();
            TextSpan {
                text: span.text.clone(),
                color: fg,
                bg,
                flags,
                underline_color: span
                    .underline_color
                    .and_then(|c| cache.resolve(theme, c)),
                hyperlink: span.hyperlink.clone(),
            }
        })
        .collect();
    ColoredLine {
        wrapped: line.wrapped,
        spans: if spans.is_empty() {
            vec![TextSpan::default()]
        } else {
            spans
        },
    }
}

/// Incremental escape-sequence parser that turns PTY bytes into display lines.
#[cfg(test)]
pub struct EscapeLineParser {
    buffer: String,
    spans: Vec<TextSpan>,
    current_color: Option<ColorU>,
    escape: bool,
    csi: bool,
    csi_params: String,
}

#[cfg(test)]
impl Default for EscapeLineParser {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl EscapeLineParser {
    pub fn new() -> Self {
        Self {
            buffer: String::new(),
            spans: Vec::new(),
            current_color: None,
            escape: false,
            csi: false,
            csi_params: String::new(),
        }
    }

    pub fn push_bytes(&mut self, bytes: &[u8], theme: &Theme) -> Vec<ColoredLine> {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = Vec::new();
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0usize;

        while i < chars.len() {
            let ch = chars[i];
            if self.escape {
                if ch == '[' {
                    self.csi = true;
                    self.csi_params.clear();
                } else {
                    self.escape = false;
                }
                i += 1;
                continue;
            }

            if self.csi {
                if ch.is_ascii_alphabetic() {
                    match ch {
                        'm' => self.apply_sgr(&self.csi_params.clone(), theme),
                        // Cursor moves / line clears redraw in place — reset our line buffer.
                        'G' | 'H' | 'f' | 'K' => {
                            self.buffer.clear();
                            self.spans.clear();
                        }
                        _ => {}
                    }
                    self.csi = false;
                    self.escape = false;
                } else {
                    self.csi_params.push(ch);
                }
                i += 1;
                continue;
            }

            if ch == '\x1b' {
                self.escape = true;
                i += 1;
                continue;
            }

            if ch == '\r' {
                // PTY programs (including macOS `ls`) often terminate rows with `\r\n`.
                // Treat that as a normal newline; only a lone `\r` redraws the row in place.
                if i + 1 < chars.len() && chars[i + 1] == '\n' {
                    lines.push(self.flush_line(theme));
                    i += 2;
                    continue;
                }
                self.buffer.clear();
                self.spans.clear();
                i += 1;
                continue;
            }

            if ch == '\n' {
                lines.push(self.flush_line(theme));
                i += 1;
                continue;
            }

            if ch.is_control() && ch != '\t' {
                i += 1;
                continue;
            }

            self.push_char(ch);
            i += 1;
        }

        lines
    }

    pub fn flush_pending(&mut self, theme: &Theme) -> Option<ColoredLine> {
        if self.buffer.is_empty() && self.spans.is_empty() {
            return None;
        }
        Some(self.flush_line(theme))
    }

    /// Returns the plain-text content of the in-progress (unflushed) line
    /// without modifying any parser state.
    pub fn peek_pending(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn push_char(&mut self, ch: char) {
        if self.buffer.is_empty() || self.span_color() != self.current_color {
            self.spans.push(TextSpan {
                hyperlink: None,
                text: String::new(),
                color: self.current_color,
                bg: None,
                flags: 0,
                underline_color: None,
            });
        }
        self.buffer.push(ch);
        if let Some(last) = self.spans.last_mut() {
            last.text.push(ch);
        }
    }

    fn span_color(&self) -> Option<ColorU> {
        self.spans.last().and_then(|s| s.color)
    }

    fn flush_line(&mut self, theme: &Theme) -> ColoredLine {
        let mut line = ColoredLine {
            wrapped: false,
            spans: std::mem::take(&mut self.spans),
        };
        self.buffer.clear();
        if line.spans.is_empty() {
            line.spans.push(TextSpan {
                hyperlink: None,
                text: String::new(),
                color: self.current_color,
                bg: None,
                flags: 0,
                underline_color: None,
            });
        }
        line.apply_semantic_fallback(theme);
        line
    }

    fn apply_sgr(&mut self, params: &str, theme: &Theme) {
        for param in params.split(';') {
            match param {
                "0" | "" => self.current_color = None,
                "31" => self.current_color = Some(theme.ansi_red()),
                "32" => self.current_color = Some(theme.ansi_green()),
                "33" => self.current_color = Some(theme.ui_yellow()),
                "34" => self.current_color = Some(theme.ansi_blue()),
                "35" => self.current_color = Some(theme.accent),
                "36" => self.current_color = Some(theme.accent),
                "90" => self.current_color = Some(theme.sub_text()),
                "91" => self.current_color = Some(theme.ansi_red()),
                "92" => self.current_color = Some(theme.ansi_green()),
                "93" => self.current_color = Some(theme.ui_yellow()),
                "94" => self.current_color = Some(theme.ansi_blue()),
                _ => {}
            }
        }
    }
}

// ── Emulator → ColoredLine ──────────────────────────────────────────────────

/// Snapshot all non-blank lines from an emulator grid into `ColoredLine`s.
///
/// Used by `Block::on_completed` to capture output before releasing the
/// emulator, and by `TerminalSession::refresh_bootstrap_lines` for prompt text.
pub fn snapshot_emulator_lines(emu: &Emulator, theme: &Theme) -> Vec<ColoredLine> {
    let mut cache = PaletteCache::default();
    emulator_content_lines(emu)
        .iter()
        .map(|l| {
            let mut colored =
                semantic_to_colored(&styled_to_semantic(l, emu), theme, &mut cache);
            colored.apply_semantic_fallback(theme);
            colored
        })
        .collect()
}

/// [`snapshot_emulator_lines`] using only the colours the app asked for.
pub fn snapshot_emulator_lines_exact(emu: &Emulator, theme: &Theme) -> Vec<ColoredLine> {
    let mut cache = PaletteCache::default();
    emulator_content_lines(emu)
        .iter()
        .map(|l| semantic_to_colored(&styled_to_semantic(l, emu), theme, &mut cache))
        .collect()
}

fn emulator_content_lines(emu: &Emulator) -> Vec<dragent_terminal::StyledLine> {
    let grid = emu.grid();
    let total = grid.total_lines();
    let mut lines = grid.styled_lines_in(0, total);
    while lines.last().is_some_and(|l| l.is_blank()) {
        lines.pop();
    }
    lines
}

/// Convert a single emulator `StyledLine` to a `ColoredLine`, tinting plain
/// command output that reads like an error, warning or success.
pub fn styled_to_colored(line: &dragent_terminal::StyledLine, theme: &Theme) -> ColoredLine {
    let mut out = styled_to_colored_exact(line, theme);
    out.apply_semantic_fallback(theme);
    out
}

/// Convert a line using only the colours the app asked for. Full-screen apps
/// choose their own colours, so nothing is inferred from the words on a row.
pub fn styled_to_colored_exact(line: &dragent_terminal::StyledLine, theme: &Theme) -> ColoredLine {
    let spans: Vec<TextSpan> = line
        .spans
        .iter()
        .map(|span| {
            let mut fg = term_color_to_ui(span.style.fg, theme);
            let mut bg = term_color_to_ui(span.style.bg, theme);
            if span.style.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
                fg = fg.or_else(|| Some(theme.content_background()));
                bg = bg.or_else(|| Some(theme.main_text()));
            }
            // Carry the SGR attributes (bold/italic/underline/…). INVERSE is
            // dropped — it's already resolved into fg/bg above.
            let flags = (span.style.flags & Flags::SGR_MASK).bits() & !Flags::INVERSE.bits();
            TextSpan {
                hyperlink: None,
                text: span.text.clone(),
                color: fg,
                bg,
                flags,
                // SGR 58 underline colour, kept for finished blocks (the
                // painter falls back to fg when this is None).
                underline_color: span
                    .style
                    .underline_color
                    .and_then(|c| term_color_to_ui(c, theme)),
            }
        })
        .collect();
    ColoredLine {
        wrapped: line.wrapped,
        spans: if spans.is_empty() {
            vec![TextSpan {
                hyperlink: None,
                text: String::new(),
                color: None,
                bg: None,
                flags: 0,
                underline_color: None,
            }]
        } else {
            spans
        },
    }
}

pub(crate) fn term_color_to_ui(color: TermColor, theme: &Theme) -> Option<ColorU> {
    match color {
        TermColor::Default => None,
        TermColor::Rgb(r, g, b) => Some(ColorU::new(r, g, b, 255)),
        TermColor::Indexed(idx) => Some(indexed_color(idx, theme)),
        TermColor::Named(n) => Some(indexed_color(n.index(), theme)),
    }
}

fn indexed_color(idx: u8, theme: &Theme) -> ColorU {
    match idx {
        // ANSI 0–15 come straight from the active theme's palette, so terminal
        // output colors match the theme exactly.
        0..=15 => theme.ansi(idx as usize),
        16..=231 => {
            let v = idx - 16;
            let scale = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
            ColorU::new(scale(v / 36), scale((v % 36) / 6), scale(v % 6), 255)
        }
        232..=255 => {
            let level = 8 + (idx - 232) * 10;
            ColorU::new(level, level, level, 255)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_text(line: &ColoredLine) -> String {
        line.spans.iter().map(|s| s.text.clone()).collect()
    }

    #[test]
    fn dim_text_fades_the_apps_own_colour() {
        let red = ColorU::new(200, 10, 10, 255);
        let mut span = TextSpan {
                hyperlink: None,
            text: "x".to_string(),
            color: Some(red),
            bg: None,
            flags: 0,
            underline_color: None,
        };
        assert_eq!(span.foreground(ColorU::white()), red);
        span.flags = Flags::DIM.bits();
        assert_eq!(span.foreground(ColorU::white()).r, 200);
        assert!(span.foreground(ColorU::white()).a < 255);
    }

    #[test]
    fn exact_colors_never_tint_a_row_by_its_words() {
        let theme = Theme::dark();
        let line = dragent_terminal::StyledLine {
            spans: vec![dragent_terminal::StyledSpan {
                hyperlink_id: 0,
                text: "error: build failed".to_string(),
                style: dragent_terminal::Style {
                    fg: TermColor::Default,
                    bg: TermColor::Default,
                    flags: Flags::empty(),
                    underline_color: None,
                },
            }],
            wrapped: false,
        };
        assert_eq!(styled_to_colored_exact(&line, &theme).spans[0].color, None);
        assert_eq!(
            styled_to_colored(&line, &theme).spans[0].color,
            Some(theme.ansi_red())
        );
    }

    #[test]
    fn completed_block_keeps_underline_color_and_style() {
        let theme = Theme::dark();
        // Through a real emulator snapshot (the finished-block path):
        // dotted underline (SGR 4:4) with an SGR 58 colour.
        let mut emu = Emulator::new(4, 40);
        emu.feed(b"\x1b[4:4m\x1b[58;2;9;8;7mhi\x1b[59m\x1b[24m plain");
        let lines = snapshot_emulator_lines_exact(&emu, &theme);
        let span = &lines[0].spans[0];
        assert_eq!(span.text, "hi");
        assert_eq!(span.underline_color, Some(ColorU::new(9, 8, 7, 255)));
        assert_eq!(
            Flags::from_bits_truncate(span.flags).underline_style(),
            dragent_terminal::UnderlineStyle::Dotted
        );
        // The following span (59/24 applied) has neither colour nor style.
        let plain = &lines[0].spans[1];
        assert_eq!(plain.underline_color, None);
        assert_eq!(
            Flags::from_bits_truncate(plain.flags).underline_style(),
            dragent_terminal::UnderlineStyle::None
        );
    }

    #[test]
    fn carriage_return_clears_in_progress_line() {
        let mut parser = EscapeLineParser::new();
        let theme = Theme::dark();
        let lines = parser.push_bytes(b"ab\rls\n", &theme);
        assert_eq!(lines.len(), 1);
        assert_eq!(line_text(&lines[0]), "ls");
    }

    #[test]
    fn crlf_preserves_ls_row() {
        let mut parser = EscapeLineParser::new();
        let theme = Theme::dark();
        let lines = parser.push_bytes(b"app\tcrates\r\nCargo.toml\r\n", &theme);
        assert_eq!(lines.len(), 2);
        assert_eq!(line_text(&lines[0]), "app\tcrates");
        assert_eq!(line_text(&lines[1]), "Cargo.toml");
    }

    #[test]
    fn cursor_positioning_clears_line_buffer() {
        let mut parser = EscapeLineParser::new();
        let theme = Theme::dark();
        let lines = parser.push_bytes(b"%\x1b[120Gls\n", &theme);
        assert_eq!(lines.len(), 1);
        assert_eq!(line_text(&lines[0]), "ls");
    }

    #[test]
    fn semantic_snapshot_recolours_with_the_theme() {
        // SGR 31 = named red. Semantic storage keeps that meaning; paint
        // resolution follows whichever theme is current.
        let mut emu = Emulator::new(2, 40);
        emu.feed(b"\x1b[31mred\x1b[0m plain");
        let semantic = snapshot_emulator_semantic(&emu);
        // SGR 31 is the semantic "red" slot (named or indexed 1 depending on
        // the interpreter's mapping); either way it resolves per-theme below.
        assert!(
            matches!(
                semantic[0].spans[0].fg,
                TermColor::Named(dragent_terminal::NamedColor::Red) | TermColor::Indexed(1)
            ),
            "fg: {:?}",
            semantic[0].spans[0].fg
        );
        let mut cache = PaletteCache::default();
        let dark = semantic_to_colored(&semantic[0], &Theme::dark(), &mut cache);
        assert_eq!(dark.spans[0].color, Some(Theme::dark().ansi_red()));
        let light = semantic_to_colored(&semantic[0], &Theme::light(), &mut cache);
        assert_eq!(light.spans[0].color, Some(Theme::light().ansi_red()));
        // (Dark/light reds coincide in these themes; equality with each
        // theme's own palette entry above is the resolution proof. The
        // finished-rows theme test covers a differing palette slot.)
    }

    #[test]
    fn osc8_link_survives_completion_snapshot() {
        let theme = Theme::dark();
        let mut emu = Emulator::new(2, 60);
        emu.feed(b"see \x1b]8;id=docs;https://example.com/docs\x07here\x1b]8;;\x07!");
        let exact = snapshot_emulator_lines_exact(&emu, &theme);
        let link_span = exact[0]
            .spans
            .iter()
            .find(|s| s.text.contains("here"))
            .expect("link text present");
        assert_eq!(
            link_span.hyperlink,
            Some(SemanticHyperlink {
                id: "docs".into(),
                uri: "https://example.com/docs".into(),
            })
        );
        let semantic = snapshot_emulator_semantic(&emu);
        assert_eq!(semantic[0].spans[1].hyperlink, link_span.hyperlink);
        assert_eq!(semantic[0].spans[0].hyperlink, None);
    }
}
