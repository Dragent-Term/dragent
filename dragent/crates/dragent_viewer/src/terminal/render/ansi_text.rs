//! A command's raw output as lines of coloured text.
//!
//! The parser keeps the named colours by name (0–15) so they follow the active
//! theme; 256-colour and full-colour values are kept as written. It handles the
//! line-editing a program does while it runs (`\r`, backspace, tabs, erase to
//! end of line), drops cursor movement, window titles and link wrapping (the
//! link's text stays), and can be fed the output in pieces: earlier lines are
//! never parsed again, and a split escape code is joined across the pieces.

use unicode_width::UnicodeWidthChar;
use warpui::color::ColorU;
use warpui::elements::{Element, Text};
use warpui::fonts::{FamilyId, Properties, Style, Weight};
use warpui_core::elements::{Highlight, HighlightedRange};
use warpui_core::text_layout::TextStyle;

use crate::theme::Theme;

/// Columns between tab stops, as a terminal has them.
const TAB_STOP: usize = 8;
/// How much of its colour dim text keeps.
const DIM_ALPHA: f32 = 0.55;

// ── Colours and styles ────────────────────────────────────────────────────────

/// A colour as the output asked for it. Named colours are resolved against the
/// theme only when drawing, so a theme change recolours text already parsed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnsiColor {
    /// No colour: the theme's normal text colour.
    #[default]
    Default,
    /// One of the 16 palette colours, from [`Theme::ansi`].
    Named(u8),
    /// One of the 256-colour palette's extended entries (16–255).
    Indexed(u8),
    /// A full 24-bit colour.
    Rgb(u8, u8, u8),
}

impl AnsiColor {
    /// The colour to draw with, or `None` for the theme's default text colour.
    pub fn resolve(self, theme: &Theme) -> Option<ColorU> {
        match self {
            AnsiColor::Default => None,
            AnsiColor::Named(index) => Some(theme.ansi(usize::from(index))),
            AnsiColor::Indexed(index) if index < 16 => Some(theme.ansi(usize::from(index))),
            AnsiColor::Indexed(index) => Some(indexed_color(index)),
            AnsiColor::Rgb(r, g, b) => Some(ColorU::new(r, g, b, 255)),
        }
    }
}

/// The xterm 256-colour entries above the first 16.
fn indexed_color(index: u8) -> ColorU {
    match index {
        16..=231 => {
            let n = index - 16;
            let level = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
            ColorU::new(level(n / 36), level((n / 6) % 6), level(n % 6), 255)
        }
        _ => {
            let v = 8 + (index - 232) * 10;
            ColorU::new(v, v, v, 255)
        }
    }
}

/// A run's look: colours plus the text attributes the output set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnsiStyle {
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

impl AnsiStyle {
    /// Whether the run looks like plain text (no colour, no attribute).
    pub fn is_default(self) -> bool {
        self == AnsiStyle::default()
    }
}

/// A stretch of text that shares one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: AnsiStyle,
}

/// One finished line, as styled runs in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub spans: Vec<Span>,
}

impl Line {
    /// The line's text with all styling dropped.
    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }

    /// Whether the line has no visible text.
    pub fn is_empty(&self) -> bool {
        self.spans.iter().all(|span| span.text.is_empty())
    }
}

// ── The parser ───────────────────────────────────────────────────────────────

/// One character of the line being built.
#[derive(Clone, Copy, Debug)]
struct Cell {
    ch: char,
    style: AnsiStyle,
}

/// Where the parser stopped in an escape sequence, so the next piece can go on.
#[derive(Clone, Debug, Default)]
enum Pending {
    #[default]
    None,
    /// Saw `ESC`.
    Esc,
    /// Inside `ESC [ …`, with the parameters read so far.
    Csi(String),
    /// Inside `ESC ] …` (title, hyperlink): dropped until BEL or ST.
    Osc,
    /// Saw `ESC` inside an OSC, maybe the start of ST.
    OscEsc,
    /// Inside a DCS/PM/APC string: dropped until BEL or ST.
    Str,
    /// Saw `ESC` inside such a string.
    StrEsc,
    /// After `ESC (` and friends: one designator character to skip.
    Charset,
}

/// Output parsed so far. Feed it with [`append`](Self::append); finished lines
/// are kept as they are and never parsed again.
#[derive(Clone, Debug, Default)]
pub struct AnsiText {
    lines: Vec<Line>,
    cells: Vec<Cell>,
    cursor: usize,
    style: AnsiStyle,
    pending: Pending,
    /// Saw `\r`: the next character decides between a new line (`\n`) and
    /// rewriting this one.
    pending_cr: bool,
    /// Something has happened on the current line, so an empty one still counts.
    line_started: bool,
}

impl AnsiText {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse more output. The result is the same as parsing everything in one
    /// piece, whatever the split points.
    pub fn append(&mut self, chunk: &str) {
        for ch in chunk.chars() {
            self.step(ch);
        }
    }

    /// Every line so far, including the line still being written.
    pub fn lines(&self) -> Vec<Line> {
        let mut out = self.lines.clone();
        if self.line_started || !self.cells.is_empty() {
            out.push(line_from_cells(&self.cells));
        }
        out
    }

    /// Only the lines that are already finished.
    pub fn finished_lines(&self) -> &[Line] {
        &self.lines
    }

    fn step(&mut self, ch: char) {
        if self.pending_cr {
            self.pending_cr = false;
            if ch == '\n' {
                // A Windows line ending: the carriage return changed nothing.
                self.end_line();
                return;
            }
            // A progress bar rewriting its line: keep only the new state.
            self.cells.clear();
            self.cursor = 0;
        }
        let pending = std::mem::take(&mut self.pending);
        match pending {
            Pending::None => match ch {
                '\x1b' => self.pending = Pending::Esc,
                '\n' => self.end_line(),
                '\r' => self.pending_cr = true,
                '\x08' => self.backspace(),
                '\t' => self.tab(),
                ch if ch.is_control() => {}
                ch => self.put(ch),
            },
            Pending::Esc => match ch {
                '[' => self.pending = Pending::Csi(String::new()),
                ']' => self.pending = Pending::Osc,
                'P' | '^' | '_' => self.pending = Pending::Str,
                '(' | ')' | '*' | '+' | '-' | '.' | '/' => self.pending = Pending::Charset,
                _ => {}
            },
            Pending::Csi(mut params) => {
                if ('@'..='~').contains(&ch) {
                    match ch {
                        'm' => self.apply_sgr(&params),
                        'K' => self.erase_line(&params),
                        _ => {}
                    }
                } else if ch == '\x1b' {
                    self.pending = Pending::Esc;
                } else if ch.is_control() {
                    // A broken sequence: treat the character normally again.
                    self.step(ch);
                } else {
                    params.push(ch);
                    self.pending = Pending::Csi(params);
                }
            }
            // One cut off before its end must not swallow the lines after it.
            Pending::Osc | Pending::OscEsc | Pending::Str | Pending::StrEsc if ch == '\n' => {
                self.end_line();
            }
            Pending::Osc => match ch {
                '\x07' => {}
                '\x1b' => self.pending = Pending::OscEsc,
                _ => self.pending = Pending::Osc,
            },
            Pending::OscEsc => match ch {
                '\\' => {}
                '\x1b' => self.pending = Pending::OscEsc,
                _ => self.pending = Pending::Osc,
            },
            Pending::Str => match ch {
                '\x07' => {}
                '\x1b' => self.pending = Pending::StrEsc,
                _ => self.pending = Pending::Str,
            },
            Pending::StrEsc => match ch {
                '\\' => {}
                '\x1b' => self.pending = Pending::StrEsc,
                _ => self.pending = Pending::Str,
            },
            Pending::Charset => {}
        }
    }

    fn put(&mut self, ch: char) {
        let cell = Cell {
            ch,
            style: self.style,
        };
        if self.cursor < self.cells.len() {
            self.cells[self.cursor] = cell;
        } else {
            self.cells.push(cell);
        }
        self.cursor += 1;
        self.line_started = true;
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cells.remove(self.cursor - 1);
            self.cursor -= 1;
        }
    }

    fn tab(&mut self) {
        let column: usize = self.cells[..self.cursor]
            .iter()
            .map(|cell| cell.ch.width().unwrap_or(0))
            .sum();
        let spaces = TAB_STOP - column % TAB_STOP;
        for _ in 0..spaces {
            self.put(' ');
        }
    }

    fn end_line(&mut self) {
        let line = line_from_cells(&self.cells);
        self.lines.push(line);
        self.cells.clear();
        self.cursor = 0;
        self.line_started = false;
    }

    /// `CSI 0K`, `CSI 1K`, `CSI 2K`: erase to the end, the start, or all.
    fn erase_line(&mut self, params: &str) {
        self.line_started = true;
        let code: u32 = params
            .split(';')
            .next()
            .and_then(|part| part.parse().ok())
            .unwrap_or(0);
        match code {
            1 => {
                let end = self.cursor.min(self.cells.len());
                self.cells.drain(0..end);
                self.cursor = 0;
            }
            2 => {
                self.cells.clear();
                self.cursor = 0;
            }
            _ => self.cells.truncate(self.cursor),
        }
    }

    fn apply_sgr(&mut self, params: &str) {
        let parts: Vec<&str> = params.split(';').collect();
        let mut i = 0;
        while i < parts.len() {
            let part = parts[i];
            if part.contains(':') {
                let sub: Vec<&str> = part.split(':').collect();
                match sub.first().copied() {
                    Some("38") => {
                        if let Some(color) = colon_color(&sub[1..]) {
                            self.style.fg = color;
                        }
                    }
                    Some("48") => {
                        if let Some(color) = colon_color(&sub[1..]) {
                            self.style.bg = color;
                        }
                    }
                    Some("4") => {
                        self.style.underline = sub.get(1).map_or(true, |value| *value != "0");
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
            let code: u32 = if part.is_empty() {
                0
            } else {
                match part.parse() {
                    Ok(code) => code,
                    Err(_) => {
                        i += 1;
                        continue;
                    }
                }
            };
            match code {
                0 => self.style = AnsiStyle::default(),
                1 => self.style.bold = true,
                2 => self.style.dim = true,
                3 => self.style.italic = true,
                4 => self.style.underline = true,
                9 => self.style.strike = true,
                21 => self.style.bold = false,
                22 => {
                    self.style.bold = false;
                    self.style.dim = false;
                }
                23 => self.style.italic = false,
                24 => self.style.underline = false,
                29 => self.style.strike = false,
                30..=37 => self.style.fg = AnsiColor::Named((code - 30) as u8),
                38 => {
                    let (color, used) = semicolon_color(&parts[i + 1..]);
                    if let Some(color) = color {
                        self.style.fg = color;
                    }
                    i += used;
                }
                39 => self.style.fg = AnsiColor::Default,
                40..=47 => self.style.bg = AnsiColor::Named((code - 40) as u8),
                48 => {
                    let (color, used) = semicolon_color(&parts[i + 1..]);
                    if let Some(color) = color {
                        self.style.bg = color;
                    }
                    i += used;
                }
                49 => self.style.bg = AnsiColor::Default,
                90..=97 => self.style.fg = AnsiColor::Named((code - 90 + 8) as u8),
                100..=107 => self.style.bg = AnsiColor::Named((code - 100 + 8) as u8),
                _ => {}
            }
            i += 1;
        }
    }
}

fn line_from_cells(cells: &[Cell]) -> Line {
    let mut spans: Vec<Span> = Vec::new();
    for cell in cells {
        if let Some(last) = spans.last_mut() {
            if last.style == cell.style {
                last.text.push(cell.ch);
                continue;
            }
        }
        spans.push(Span {
            text: cell.ch.to_string(),
            style: cell.style,
        });
    }
    Line { spans }
}

/// Parse a whole piece of output in one go.
pub fn parse(input: &str) -> Vec<Line> {
    let mut text = AnsiText::new();
    text.append(input);
    text.lines()
}

/// The 16-colour palette index for a 256-colour value, or the value itself.
fn color_256(index: u8) -> AnsiColor {
    if index < 16 {
        AnsiColor::Named(index)
    } else {
        AnsiColor::Indexed(index)
    }
}

/// `38;5;n` / `38;2;r;g;b` after the `38` or `48`: the colour and how many
/// parameters it used.
fn semicolon_color(rest: &[&str]) -> (Option<AnsiColor>, usize) {
    match rest.first().copied() {
        Some("5") => {
            let color = rest
                .get(1)
                .and_then(|value| value.parse::<u8>().ok())
                .map(color_256);
            (color, if rest.len() >= 2 { 2 } else { 0 })
        }
        Some("2") => {
            let channel = |at: usize| rest.get(at).and_then(|value| value.parse::<u8>().ok());
            let color = match (channel(1), channel(2), channel(3)) {
                (Some(r), Some(g), Some(b)) => Some(AnsiColor::Rgb(r, g, b)),
                _ => None,
            };
            (color, if rest.len() >= 4 { 4 } else { 0 })
        }
        _ => (None, 0),
    }
}

/// The colon form `38:5:n`, `38:2:r:g:b` or `38:2::r:g:b` after the `38`/`48`.
fn colon_color(rest: &[&str]) -> Option<AnsiColor> {
    match rest.first().copied() {
        Some("5") => rest
            .get(1)
            .and_then(|value| value.parse::<u8>().ok())
            .map(color_256),
        Some("2") => {
            // The colour space is optional and may be empty: use the last three.
            let numbers: Vec<u8> = rest[1..]
                .iter()
                .filter_map(|value| value.parse::<u8>().ok())
                .collect();
            if numbers.len() < 3 {
                return None;
            }
            let at = numbers.len() - 3;
            Some(AnsiColor::Rgb(
                numbers[at],
                numbers[at + 1],
                numbers[at + 2],
            ))
        }
        _ => None,
    }
}

// ── Drawing ──────────────────────────────────────────────────────────────────

/// Draw parsed lines as one selectable monospace text element.
pub fn ansi_lines_element(
    lines: &[Line],
    theme: Theme,
    font: FamilyId,
    size: f32,
) -> Box<dyn Element> {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut chars = 0usize;
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            text.push('\n');
            chars += 1;
        }
        for span in &line.spans {
            let start = chars;
            text.push_str(&span.text);
            chars += span.text.chars().count();
            if span.style.is_default() {
                continue;
            }
            if let Some(highlight) = span_highlight(span.style, &theme) {
                highlights.push(HighlightedRange {
                    highlight,
                    highlight_indices: (start..chars).collect(),
                });
            }
        }
    }
    Text::new(text, font, size)
        .with_color(theme.main_text())
        .with_line_height_ratio(1.2)
        .with_highlights(highlights)
        .finish()
}

fn span_highlight(style: AnsiStyle, theme: &Theme) -> Option<Highlight> {
    let foreground = style.fg.resolve(theme).unwrap_or_else(|| theme.main_text());
    let foreground = if style.dim {
        with_alpha(foreground, DIM_ALPHA)
    } else {
        foreground
    };
    let mut text_style = TextStyle::new().with_foreground_color(foreground);
    if let Some(background) = style.bg.resolve(theme) {
        text_style = text_style.with_background_color(background);
    }
    if style.underline {
        text_style = text_style.with_underline_color(foreground);
    }
    if style.strike {
        text_style = text_style.with_show_strikethrough(true);
    }
    let properties = Properties {
        weight: if style.bold {
            Weight::Bold
        } else {
            Weight::Normal
        },
        style: if style.italic {
            Style::Italic
        } else {
            Style::Normal
        },
        ..Default::default()
    };
    Some(
        Highlight::new()
            .with_properties(properties)
            .with_text_style(text_style),
    )
}

fn with_alpha(color: ColorU, alpha: f32) -> ColorU {
    ColorU::new(
        color.r,
        color.g,
        color.b,
        (f32::from(color.a) * alpha.clamp(0.0, 1.0)) as u8,
    )
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    fn text_of(lines: &[Line]) -> Vec<String> {
        lines.iter().map(Line::text).collect()
    }

    fn parsed(input: &str) -> Vec<Line> {
        parse(input)
    }

    #[test]
    fn cargo_output_keeps_its_colours() {
        let input = concat!(
            "\x1b[0m\x1b[1m\x1b[32m   Compiling\x1b[0m foo v0.1.0\n",
            "\x1b[1m\x1b[31merror\x1b[0m[E0308]: mismatched types\n",
            "\x1b[1m\x1b[33mwarning\x1b[0m: unused variable\n",
        );
        let lines = parsed(input);
        assert_eq!(
            text_of(&lines),
            vec![
                "   Compiling foo v0.1.0",
                "error[E0308]: mismatched types",
                "warning: unused variable",
            ]
        );
        let compiling = &lines[0].spans[0];
        assert_eq!(compiling.style.fg, AnsiColor::Named(2));
        assert!(compiling.style.bold);
        assert_eq!(lines[1].spans[0].style.fg, AnsiColor::Named(1));
        assert_eq!(lines[2].spans[0].style.fg, AnsiColor::Named(3));
    }

    #[test]
    fn npm_progress_shows_only_the_last_state() {
        let input = "npm WARN deprecated a@1.0.0\rnpm WARN deprecated b@2.0.0\n\
                     \u{28e8}\u{2591}\u{2591}\u{28e9} reify:foo: timing\r\
                     \u{28e8}\u{2588}\u{2588}\u{28e9} reify:foo: done\r";
        let lines = parsed(input);
        assert_eq!(
            text_of(&lines),
            vec![
                "npm WARN deprecated b@2.0.0",
                "\u{28e8}\u{2588}\u{2588}\u{28e9} reify:foo: done"
            ]
        );
    }

    #[test]
    fn a_progress_bar_rewrites_its_line() {
        let lines = parsed("10%\r50%\r100%");
        assert_eq!(text_of(&lines), vec!["100%"]);
        // A carriage return at the very end leaves what is on the line.
        let lines = parsed("10%\r50%\r");
        assert_eq!(text_of(&lines), vec!["50%"]);
    }

    #[test]
    fn windows_line_endings_keep_the_line() {
        let lines = parsed("first\r\nsecond\r\n");
        assert_eq!(text_of(&lines), vec!["first", "second"]);
    }

    #[test]
    fn git_diff_colours_each_kind_of_line() {
        let input = concat!(
            "\x1b[1mdiff --git a/x b/x\x1b[m\n",
            "\x1b[1mindex 1..2\x1b[m\n",
            "\x1b[31m--- a/x\x1b[m\n",
            "\x1b[32m+++ b/x\x1b[m\n",
            "\x1b[36m@@ -1 +1 @@\x1b[m\n",
            "\x1b[31m-old\x1b[m\n",
            "\x1b[32m+new\x1b[m\n",
        );
        let lines = parsed(input);
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[0].spans[0].style.fg, AnsiColor::Default);
        assert!(lines[0].spans[0].style.bold);
        assert_eq!(lines[2].spans[0].style.fg, AnsiColor::Named(1));
        assert_eq!(lines[3].spans[0].style.fg, AnsiColor::Named(2));
        assert_eq!(lines[4].spans[0].style.fg, AnsiColor::Named(6));
        assert_eq!(lines[5].spans[0].text, "-old");
        assert_eq!(lines[6].spans[0].text, "+new");
    }

    #[test]
    fn pytest_output_keeps_pass_and_failure_colours() {
        let input = concat!(
            "============================= test session starts ==============================\n",
            "collected 3 items\n",
            "\n",
            "tests/test_a.py \x1b[32m.\x1b[0m\x1b[31mF\x1b[0m                                      [ 66%]\n",
            "\n",
            "\x1b[31m=================================== FAILURES ===================================\x1b[0m\n",
            "\x1b[1m\x1b[31mE   AssertionError\x1b[0m\n",
        );
        let lines = parsed(input);
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[3].spans[0].text, "tests/test_a.py ");
        assert_eq!(lines[3].spans[1].text, ".");
        assert_eq!(lines[3].spans[1].style.fg, AnsiColor::Named(2));
        assert_eq!(lines[3].spans[2].text, "F");
        assert_eq!(lines[3].spans[2].style.fg, AnsiColor::Named(1));
        assert_eq!(lines[6].spans[0].style.fg, AnsiColor::Named(1));
        assert!(lines[6].spans[0].style.bold);
    }

    #[test]
    fn tabs_go_to_the_next_tab_stop() {
        assert_eq!(text_of(&parsed("a\tb")), vec!["a       b"]);
        assert_eq!(text_of(&parsed("abcdefgh\ti")), vec!["abcdefgh        i"]);
    }

    #[test]
    fn backspace_removes_the_previous_character() {
        assert_eq!(text_of(&parsed("abc\x08d")), vec!["abd"]);
        assert_eq!(text_of(&parsed("abc\x08\x08")), vec!["a"]);
        assert_eq!(text_of(&parsed("\x08\x08ok")), vec!["ok"]);
    }

    #[test]
    fn erase_to_end_of_line() {
        assert_eq!(text_of(&parsed("keeping\x1b[K")), vec!["keeping"]);
        assert_eq!(text_of(&parsed("loading...\x1b[2Kdone")), vec!["done"]);
        assert_eq!(text_of(&parsed("abcdef\x1b[3D\x1b[K")), vec!["abcdef"]);
        assert_eq!(text_of(&parsed("abcdef\x1b[1K")), vec![""]);
    }

    #[test]
    fn cursor_movement_and_screen_clears_are_dropped() {
        let lines = parsed("\x1b[2J\x1b[H\x1b[1;1Hhello\x1b[3A\x1b[2Bworld\x1b[?25l!");
        assert_eq!(text_of(&lines), vec!["helloworld!"]);
    }

    #[test]
    fn titles_are_dropped_and_link_text_is_kept() {
        let input = "\x1b]0;my title\x07before \
                     \x1b]8;;https://example.com\x1b\\the link\x1b]8;;\x1b\\ after";
        let lines = parsed(input);
        assert_eq!(text_of(&lines), vec!["before the link after"]);
    }

    #[test]
    fn named_colours_stay_named_until_drawn() {
        let lines = parsed("\x1b[31mred\x1b[92mbright\x1b[0m plain");
        assert_eq!(lines[0].spans[0].style.fg, AnsiColor::Named(1));
        assert_eq!(lines[0].spans[1].style.fg, AnsiColor::Named(10));
        assert_eq!(lines[0].spans[2].style.fg, AnsiColor::Default);
        // The same data resolves through whichever theme draws it.
        let dark = Theme::dark();
        let light = Theme::light();
        assert_eq!(AnsiColor::Named(1).resolve(&dark), Some(dark.ansi(1)),);
        assert_eq!(AnsiColor::Named(1).resolve(&light), Some(light.ansi(1)),);
    }

    #[test]
    fn background_and_attributes() {
        let lines = parsed("\x1b[41;1;2;3;4;9mstyled\x1b[22;23;24;29;49m plain");
        let styled = lines[0].spans[0].style;
        assert_eq!(styled.bg, AnsiColor::Named(1));
        assert!(styled.bold && styled.dim && styled.italic && styled.underline && styled.strike);
        let plain = lines[0].spans[1].style;
        assert_eq!(plain.bg, AnsiColor::Default);
        assert!(!plain.bold && !plain.dim && !plain.italic && !plain.underline && !plain.strike);
    }

    #[test]
    fn extended_colours() {
        assert_eq!(
            parsed("\x1b[38;5;196mX")[0].spans[0].style.fg,
            AnsiColor::Indexed(196)
        );
        // The first 16 of the 256 are the named ones, so they follow the theme.
        assert_eq!(
            parsed("\x1b[38;5;9mX")[0].spans[0].style.fg,
            AnsiColor::Named(9)
        );
        assert_eq!(
            parsed("\x1b[38;2;1;2;3mX")[0].spans[0].style.fg,
            AnsiColor::Rgb(1, 2, 3)
        );
        assert_eq!(
            parsed("\x1b[48;5;232mX")[0].spans[0].style.bg,
            AnsiColor::Indexed(232)
        );
        // The colon form, with and without the colour space.
        assert_eq!(
            parsed("\x1b[38:5:196mX")[0].spans[0].style.fg,
            AnsiColor::Indexed(196)
        );
        assert_eq!(
            parsed("\x1b[38:2::4:5:6mX")[0].spans[0].style.fg,
            AnsiColor::Rgb(4, 5, 6)
        );
        assert_eq!(
            parsed("\x1b[38:2:4:5:6mX")[0].spans[0].style.fg,
            AnsiColor::Rgb(4, 5, 6)
        );
    }

    #[test]
    fn a_split_escape_code_is_joined() {
        let mut text = AnsiText::new();
        text.append("red\x1b[3");
        text.append("1mX");
        let lines = text.lines();
        assert_eq!(lines[0].spans[0].text, "red");
        assert_eq!(lines[0].spans[1].text, "X");
        assert_eq!(lines[0].spans[1].style.fg, AnsiColor::Named(1));

        // A split OSC (link) too: its text survives, its codes don't.
        let mut text = AnsiText::new();
        text.append("\x1b]8;;https://example.com\x1b");
        text.append("\\link\x1b]8;;\x1b\\");
        assert_eq!(text_of(&text.lines()), vec!["link"]);
    }

    #[test]
    fn junk_never_panics() {
        let junk = [
            "\x1b",
            "\x1b[",
            "\x1b[999m",
            "\x1b[38;5m",
            "\x1b[38;2;300;400m",
            "\x1b[",
            "\x1b]",
            "\x1b]8;;",
            "\x1bP1$r\x1b\\",
            "\x1b[?1049h",
            "\x00\x01\x02\x1b\x7f",
            "\u{1f600}\x1b[31m\u{1f600}",
            "\x1b[4:3m",
            "\x1b[;;;m",
        ];
        for input in junk {
            let _ = parsed(input);
        }
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut state = 0x1234_5678u64;
        let mut bytes = Vec::new();
        for _ in 0..4096 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            bytes.push((state >> 33) as u8);
        }
        let lossy = String::from_utf8_lossy(&bytes);
        let _ = parsed(&lossy);
        // And in pieces, including inside escape sequences.
        let mut text = AnsiText::new();
        for piece in lossy.as_bytes().chunks(7) {
            text.append(&String::from_utf8_lossy(piece));
        }
        let _ = text.lines();
    }

    #[test]
    fn appending_in_pieces_matches_all_at_once() {
        let whole = concat!(
            "\x1b[1;32m cargo test\x1b[0m\n",
            "running 3 tests\n",
            "10%\r50%\r100%\n",
            "a\tb\x08c\x1b[K\x1b[38;5;208morange\x1b[0m\n",
            "\x1b]0;title\x07\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\\n",
            "diff --git a/x b/x\n\x1b[31m-old\x1b[32m+new\x1b[0m\n",
            "\x1b[2Kafter clear\n",
            "tail with no newline",
        );
        let expected = text_of(&parsed(whole));

        let mut state = 0xdead_beefu64;
        for _ in 0..30 {
            let mut text = AnsiText::new();
            let mut rest = whole;
            while !rest.is_empty() {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let take = ((state >> 33) as usize % rest.len()).max(1);
                let split = rest
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(rest.len()))
                    .find(|&i| i >= take)
                    .unwrap_or(rest.len());
                let (piece, tail) = rest.split_at(split);
                text.append(piece);
                rest = tail;
            }
            assert_eq!(text_of(&text.lines()), expected);
        }
    }

    #[test]
    fn finished_lines_are_not_parsed_again() {
        let mut text = AnsiText::new();
        text.append("\x1b[31mfirst\nsecond");
        let finished = text.finished_lines().to_vec();
        text.append("\x1b[32m more\nthird");
        assert_eq!(text.finished_lines()[..finished.len()], finished[..]);
        assert_eq!(text.finished_lines().len(), 2);
    }

    #[test]
    fn drawing_builds_an_element() {
        let lines = parsed("\x1b[1;31mbold red\x1b[0m plain \x1b[4;38;5;196munderlined");
        let _element = ansi_lines_element(&lines, Theme::dark(), FamilyId(0), 12.0);
        let _element = ansi_lines_element(&lines, Theme::light(), FamilyId(0), 12.0);
        let _empty = ansi_lines_element(&[], Theme::dark(), FamilyId(0), 12.0);
    }

    #[test]
    fn a_cut_off_title_code_does_not_swallow_later_lines() {
        for start in ["\x1b]0;building", "\x1bPjunk"] {
            let lines = parse(&format!("{start}\nerror: failed\n"));
            assert_eq!(lines.last().unwrap().text(), "error: failed");
        }
    }
}
