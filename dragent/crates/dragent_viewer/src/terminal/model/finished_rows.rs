//! Compressed store for finished-block rows.
//!
//! A finished block's output used to be retained as a `Vec<ColoredLine>`
//! whose every span owned a heap `String`. [`FinishedRows`] is the flat
//! replacement: one text buffer holding every line's characters back to
//! back, a byte-offset table per line, and run-length style intervals over
//! that buffer with styles interned. Semantic colours (the terminal's own
//! named/indexed/RGB values), SGR flags, underline colour/style and OSC 8
//! hyperlinks survive completion; paint lines materialise on demand via
//! [`FinishedRows::colored_line`], so off-screen history costs roughly one
//! byte per ASCII cell plus a few intervals per style run.

use std::collections::HashMap;

use dragent_terminal::Color as TermColor;

use crate::console::escape_parse::{
    semantic_to_colored, ColoredLine, PaletteCache, SemanticHyperlink, SemanticLine, SemanticSpan,
};
use crate::terminal::render::grid_metrics::line_terminal_column_count;
use crate::theme::Theme;

/// One interned style: everything a run of text can carry semantically.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
struct FinishedStyle {
    fg: TermColor,
    bg: TermColor,
    /// SGR bits incl. `INVERSE` (resolved at paint time).
    flags: u16,
    underline_color: Option<TermColor>,
    /// 0 = unlinked, else index + 1 into `FinishedRows::hyperlinks`.
    hyperlink: u32,
}

/// A maximal byte range of `FinishedRows::text` sharing one style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Run {
    start: u32,
    end: u32,
    style: u32,
}

/// Flat, immutable finished output. See module docs.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FinishedRows {
    /// Every line's text concatenated, no separators.
    text: String,
    /// Byte offset of each line's first byte; trailing sentinel = `text.len()`.
    /// Invariant: `line_starts.len() == line_count() + 1`.
    line_starts: Vec<u32>,
    /// Per line: ended by soft wrap (continues on the next line).
    wrapped: Vec<bool>,
    /// Style runs over `text`, in order; every byte belongs to exactly one
    /// run and adjacent runs never share a style.
    runs: Vec<Run>,
    styles: Vec<FinishedStyle>,
    hyperlinks: Vec<SemanticHyperlink>,
    /// Materialise with the word-based tint
    /// (`ColoredLine::apply_semantic_fallback`) for non-exact blocks, as the
    /// old snapshot did at completion time.
    semantic_fallback: bool,
}

/// A span queued for the flat builder: text plus its (hyperlink-less) style.
type PendingSpan<'a> = (&'a str, SemanticSpan);

impl FinishedRows {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            line_starts: vec![0],
            wrapped: Vec::new(),
            runs: Vec::new(),
            styles: Vec::new(),
            hyperlinks: Vec::new(),
            semantic_fallback: false,
        }
    }

    /// Build from semantic lines (the completion snapshot path).
    pub fn from_semantic_lines(lines: &[SemanticLine], semantic_fallback: bool) -> Self {
        let pending: Vec<(bool, Vec<PendingSpan<'_>>)> = lines
            .iter()
            .map(|line| {
                (
                    line.wrapped,
                    line.spans
                        .iter()
                        .map(|span| {
                            (
                                span.text.as_str(),
                                SemanticSpan {
                                    text: String::new(),
                                    fg: span.fg,
                                    bg: span.bg,
                                    flags: span.flags,
                                    underline_color: span.underline_color,
                                    hyperlink: span.hyperlink.clone(),
                                },
                            )
                        })
                        .collect(),
                )
            })
            .collect();
        let mut store = Self::new();
        store.semantic_fallback = semantic_fallback;
        store.build(pending);
        store
    }

    /// Build from already-resolved paint lines (legacy persisted sessions,
    /// remote snapshots). Resolved RGB becomes exact `Rgb`, which cannot
    /// recolour on a theme switch — unavoidable for data saved before
    /// semantic storage existed.
    pub fn from_colored_lines(lines: &[ColoredLine]) -> Self {
        let rgb = |c: Option<warpui::color::ColorU>| {
            c.map_or(TermColor::Default, |c| TermColor::Rgb(c.r, c.g, c.b))
        };
        let pending: Vec<(bool, Vec<PendingSpan<'_>>)> = lines
            .iter()
            .map(|line| {
                (
                    line.wrapped,
                    line.spans
                        .iter()
                        .map(|span| {
                            (
                                span.text.as_str(),
                                SemanticSpan {
                                    text: String::new(),
                                    fg: rgb(span.color),
                                    bg: rgb(span.bg),
                                    flags: span.flags,
                                    underline_color: span
                                        .underline_color
                                        .map(|c| TermColor::Rgb(c.r, c.g, c.b)),
                                    hyperlink: span.hyperlink.clone(),
                                },
                            )
                        })
                        .collect(),
                )
            })
            .collect();
        let mut store = Self::new();
        store.build(pending);
        store
    }

    /// Append lines to the flat buffer, coalescing runs across span and
    /// line boundaries when styles match.
    fn build(&mut self, lines: Vec<(bool, Vec<PendingSpan<'_>>)>) {
        let mut style_ids: HashMap<FinishedStyle, u32> = HashMap::new();
        let mut hyperlink_ids: HashMap<(String, String), u32> = HashMap::new();
        for (wrapped, spans) in lines {
            self.wrapped.push(wrapped);
            for (text, span) in spans {
                if text.is_empty() {
                    continue;
                }
                let hyperlink = match &span.hyperlink {
                    Some(link) => {
                        let key = (link.id.clone(), link.uri.clone());
                        *hyperlink_ids.entry(key).or_insert_with(|| {
                            self.hyperlinks.push(link.clone());
                            self.hyperlinks.len() as u32
                        })
                    }
                    None => 0,
                };
                let style = FinishedStyle {
                    fg: span.fg,
                    bg: span.bg,
                    flags: span.flags,
                    underline_color: span.underline_color,
                    hyperlink,
                };
                let style_id = *style_ids.entry(style.clone()).or_insert_with(|| {
                    self.styles.push(style);
                    self.styles.len() as u32 - 1
                });
                let start = self.text.len() as u32;
                self.text.push_str(text);
                let end = self.text.len() as u32;
                match self.runs.last_mut() {
                    Some(run) if run.style == style_id && run.end == start => run.end = end,
                    _ => self.runs.push(Run {
                        start,
                        end,
                        style: style_id,
                    }),
                }
            }
            self.line_starts.push(self.text.len() as u32);
        }
        // `line_starts` began as `[0]`; each line pushed its end offset, so
        // entry `i + 1` is line `i`'s end and the vector already satisfies
        // `len == lines + 1` with `last == text.len()`.
    }

    pub fn line_count(&self) -> usize {
        self.wrapped.len()
    }

    pub fn is_empty(&self) -> bool {
        self.wrapped.is_empty()
    }

    /// Whether paint materialisation applies the word-based tint.
    pub fn semantic_fallback(&self) -> bool {
        self.semantic_fallback
    }

    /// Whether line `i` ended by soft wrap.
    pub fn wrapped(&self, i: usize) -> bool {
        self.wrapped.get(i).copied().unwrap_or(false)
    }

    /// The line's bytes in the flat buffer.
    pub fn line_text(&self, i: usize) -> &str {
        let start = self
            .line_starts
            .get(i)
            .copied()
            .unwrap_or(self.text.len() as u32) as usize;
        let end = self
            .line_starts
            .get(i + 1)
            .copied()
            .unwrap_or(self.text.len() as u32) as usize;
        let start = start.min(self.text.len());
        let end = end.min(self.text.len()).max(start);
        &self.text[start..end]
    }

    /// Terminal columns occupied by line `i` at its stored width.
    pub fn line_terminal_columns(&self, i: usize) -> usize {
        line_terminal_column_count(self.line_text(i))
    }

    /// All lines joined with `\n`, trailing blank lines stripped (the same
    /// shape `colored_lines_to_plain_text` produced for block contexts).
    pub fn plain_text(&self) -> String {
        let mut lines: Vec<&str> = (0..self.line_count()).map(|i| self.line_text(i)).collect();
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// Cumulative wrapped-row offsets at `cols` columns — the same values
    /// the block list derives from materialised lines, computed here from
    /// the flat text alone.
    pub fn wrapped_row_offsets(&self, cols: usize) -> Vec<usize> {
        let cols = cols.max(1);
        let mut offsets = Vec::with_capacity(self.line_count() + 1);
        offsets.push(0);
        for i in 0..self.line_count() {
            let rows = self.line_terminal_columns(i).div_ceil(cols).max(1);
            offsets.push(*offsets.last().unwrap() + rows);
        }
        offsets
    }

    /// Total wrapped rows at `cols` columns.
    pub fn wrapped_rows_count(&self, cols: usize) -> usize {
        let cols = cols.max(1);
        (0..self.line_count())
            .map(|i| self.line_terminal_columns(i).div_ceil(cols).max(1))
            .sum()
    }

    /// Reconstruct semantic line `i` (empty lines get no spans; paint
    /// materialisation supplies the canonical empty span).
    pub fn semantic_line(&self, i: usize) -> SemanticLine {
        let start = self.line_starts[i] as usize;
        let end = self.line_starts[i + 1] as usize;
        let mut spans = Vec::new();
        for run in &self.runs {
            if (run.end as usize) <= start {
                continue;
            }
            if (run.start as usize) >= end {
                break;
            }
            let lo = (run.start as usize).max(start);
            let hi = (run.end as usize).min(end);
            if lo >= hi {
                continue;
            }
            let style = &self.styles[run.style as usize];
            spans.push(SemanticSpan {
                text: self.text[lo..hi].to_string(),
                fg: style.fg,
                bg: style.bg,
                flags: style.flags,
                underline_color: style.underline_color,
                hyperlink: (style.hyperlink != 0)
                    .then(|| self.hyperlinks[(style.hyperlink - 1) as usize].clone()),
            });
        }
        SemanticLine {
            wrapped: self.wrapped(i),
            spans,
        }
    }

    /// Materialise paint line `i` against `theme` (semantic colours resolve
    /// now; the word-based fallback applies when this store requests it).
    pub fn colored_line(&self, i: usize, theme: &Theme, cache: &mut PaletteCache) -> ColoredLine {
        let mut line = semantic_to_colored(&self.semantic_line(i), theme, cache);
        if self.semantic_fallback {
            line.apply_semantic_fallback(theme);
        }
        line
    }

    /// Materialise paint lines `start..end`.
    pub fn colored_range(
        &self,
        start: usize,
        end: usize,
        theme: &Theme,
        cache: &mut PaletteCache,
    ) -> Vec<ColoredLine> {
        let end = end.min(self.line_count());
        let start = start.min(end);
        (start..end)
            .map(|i| self.colored_line(i, theme, cache))
            .collect()
    }

    /// Materialise every line against `theme`.
    pub fn all_colored(&self, theme: &Theme) -> Vec<ColoredLine> {
        let mut cache = PaletteCache::default();
        self.colored_range(0, self.line_count(), theme, &mut cache)
    }

    /// Every line in semantic form.
    pub fn all_semantic(&self) -> Vec<SemanticLine> {
        (0..self.line_count())
            .map(|i| self.semantic_line(i))
            .collect()
    }

    /// Retained heap bytes (capacities, not lengths: this is what the
    /// allocator holds for the store's lifetime).
    pub fn memory_size(&self) -> usize {
        self.text.capacity()
            + self.line_starts.capacity() * std::mem::size_of::<u32>()
            + self.wrapped.capacity() * std::mem::size_of::<bool>()
            + self.runs.capacity() * std::mem::size_of::<Run>()
            + self.styles.capacity() * std::mem::size_of::<FinishedStyle>()
            + self.hyperlinks.capacity() * std::mem::size_of::<SemanticHyperlink>()
            + self
                .hyperlinks
                .iter()
                .map(|l| l.id.capacity() + l.uri.capacity())
                .sum::<usize>()
            + std::mem::size_of::<Self>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::escape_parse::{semantic_to_colored, TextSpan};
    use dragent_terminal::Flags;
    use warpui::color::ColorU;

    fn span(text: &str, fg: TermColor) -> SemanticSpan {
        SemanticSpan {
            text: text.to_string(),
            fg,
            bg: TermColor::Default,
            flags: 0,
            underline_color: None,
            hyperlink: None,
        }
    }

    fn rich_lines() -> Vec<SemanticLine> {
        let dotted = Flags::underline_bits(dragent_terminal::UnderlineStyle::Dotted).bits();
        vec![
            SemanticLine {
                wrapped: true,
                spans: vec![
                    span(
                        "hello ",
                        TermColor::Named(dragent_terminal::NamedColor::Red),
                    ),
                    SemanticSpan {
                        flags: Flags::BOLD.bits() | Flags::INVERSE.bits(),
                        bg: TermColor::Indexed(42),
                        underline_color: Some(TermColor::Rgb(9, 8, 7)),
                        ..span("inverse", TermColor::Rgb(1, 2, 3))
                    },
                ],
            },
            SemanticLine {
                wrapped: false,
                spans: vec![SemanticSpan {
                    flags: dotted,
                    hyperlink: Some(SemanticHyperlink {
                        id: "docs".into(),
                        uri: "https://example.com/docs".into(),
                    }),
                    ..span("link text 界🙂", TermColor::Indexed(200))
                }],
            },
            SemanticLine {
                wrapped: false,
                spans: vec![],
            },
            SemanticLine {
                wrapped: false,
                spans: vec![span("plain tail", TermColor::Default)],
            },
        ]
    }

    #[test]
    fn round_trips_exactly_against_direct_conversion() {
        let theme = Theme::dark();
        let mut cache = PaletteCache::default();
        let lines = rich_lines();
        let store = FinishedRows::from_semantic_lines(&lines, false);
        assert_eq!(store.line_count(), 4);
        for (i, line) in lines.iter().enumerate() {
            if line.spans.is_empty() {
                continue;
            }
            assert_eq!(
                store.semantic_line(i).spans,
                line.spans,
                "semantic spans must round-trip"
            );
        }
        let expected: Vec<ColoredLine> = lines
            .iter()
            .map(|l| semantic_to_colored(l, &theme, &mut cache))
            .collect();
        assert_eq!(store.all_colored(&theme), expected);
        // Hyperlink and dotted underline survive into paint form.
        let link_line = store.all_colored(&theme);
        assert_eq!(
            link_line[1].spans[0].hyperlink,
            Some(SemanticHyperlink {
                id: "docs".into(),
                uri: "https://example.com/docs".into(),
            })
        );
        assert_eq!(
            Flags::from_bits_truncate(link_line[1].spans[0].flags).underline_style(),
            dragent_terminal::UnderlineStyle::Dotted
        );
        // INVERSE resolved away in paint form, as before.
        assert_eq!(link_line[0].spans[1].flags & Flags::INVERSE.bits(), 0);
        assert!(link_line[0].wrapped);
    }

    /// Deterministic pseudo-random semantic lines (xorshift64): the store
    /// must round-trip paint output exactly for every generated case.
    #[test]
    fn random_semantic_lines_round_trip() {
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let colors = [
            TermColor::Default,
            TermColor::Named(dragent_terminal::NamedColor::Red),
            TermColor::Named(dragent_terminal::NamedColor::BrightCyan),
            TermColor::Indexed(0),
            TermColor::Indexed(200),
            TermColor::Indexed(255),
            TermColor::Rgb(1, 2, 3),
            TermColor::Rgb(250, 251, 252),
        ];
        let flagss = [
            0u16,
            Flags::BOLD.bits(),
            Flags::INVERSE.bits(),
            Flags::ITALIC.bits() | Flags::UNDERLINE.bits(),
            Flags::UNDERLINE.bits() | Flags::UNDERLINE_DOTTED.bits(),
            Flags::DIM.bits() | Flags::STRIKEOUT.bits(),
        ];
        let alphabet: Vec<char> = "ab c界🙂/.:-_\t".chars().collect();
        for case in 0..300u64 {
            let line_count = (next() % 6) as usize;
            let mut lines = Vec::with_capacity(line_count);
            for _ in 0..line_count {
                let span_count = (next() % 4) as usize;
                let mut spans = Vec::with_capacity(span_count);
                for _ in 0..span_count {
                    let len = (next() % 12) as usize;
                    let text: String = (0..len)
                        .map(|_| alphabet[(next() as usize) % alphabet.len()])
                        .collect();
                    let hyperlink = if next() % 5 == 0 {
                        Some(SemanticHyperlink {
                            id: format!("id{}", next() % 3),
                            uri: format!("https://example.com/{}", next() % 7),
                        })
                    } else {
                        None
                    };
                    spans.push(SemanticSpan {
                        text,
                        fg: colors[(next() as usize) % colors.len()],
                        bg: colors[(next() as usize) % colors.len()],
                        flags: flagss[(next() as usize) % flagss.len()],
                        underline_color: if next() % 4 == 0 {
                            Some(colors[(next() as usize) % colors.len()])
                        } else {
                            None
                        },
                        hyperlink,
                    });
                }
                lines.push(SemanticLine {
                    wrapped: next() % 3 == 0,
                    spans,
                });
            }
            let fallback = next() % 2 == 0;
            let store = FinishedRows::from_semantic_lines(&lines, fallback);
            assert_eq!(store.line_count(), lines.len(), "case {case}");
            let theme = if case % 2 == 0 {
                Theme::dark()
            } else {
                Theme::light()
            };
            let mut cache = PaletteCache::default();
            // Canonical form drops empty-text spans before conversion (they
            // paint nothing, and emulator snapshots never produce them);
            // the store emits exactly that form.
            let norm_lines: Vec<SemanticLine> = lines
                .iter()
                .map(|l| SemanticLine {
                    wrapped: l.wrapped,
                    spans: l
                        .spans
                        .iter()
                        .filter(|s| !s.text.is_empty())
                        .cloned()
                        .collect(),
                })
                .collect();
            let expected: Vec<ColoredLine> = norm_lines
                .iter()
                .map(|l| {
                    let mut c = semantic_to_colored(l, &theme, &mut cache);
                    if fallback {
                        c.apply_semantic_fallback(&theme);
                    }
                    c
                })
                .collect();
            assert_eq!(store.all_colored(&theme), expected, "case {case}");
            // Visible-slice materialisation equals the same slice of the
            // direct conversion.
            assert_eq!(
                store.colored_range(0, 0, &theme, &mut cache),
                Vec::<ColoredLine>::new()
            );
            if lines.len() >= 2 {
                assert_eq!(
                    store.colored_range(1, lines.len(), &theme, &mut cache),
                    expected[1..].to_vec(),
                    "case {case} slice"
                );
            }
            // Plain text is identical either way.
            assert_eq!(
                store.plain_text(),
                {
                    let mut ls: Vec<String> = lines.iter().map(|l| l.plain_text()).collect();
                    while ls.last().is_some_and(|l| l.trim().is_empty()) {
                        ls.pop();
                    }
                    ls.join("\n")
                },
                "case {case} plain"
            );
        }
    }

    #[test]
    fn theme_switch_recolours_named_and_indexed_history() {
        let lines = vec![SemanticLine {
            wrapped: false,
            spans: vec![
                span("red", TermColor::Named(dragent_terminal::NamedColor::Red)),
                span("idx", TermColor::Indexed(9)),
                span("rgb", TermColor::Rgb(7, 8, 9)),
            ],
        }];
        let store = FinishedRows::from_semantic_lines(&lines, false);
        let dark = store.all_colored(&Theme::dark());
        let light = store.all_colored(&Theme::light());
        assert_eq!(dark[0].spans[0].color, Some(Theme::dark().ansi(1)));
        assert_eq!(light[0].spans[0].color, Some(Theme::light().ansi(1)));
        assert_eq!(dark[0].spans[1].color, Some(Theme::dark().ansi(9)));
        assert_eq!(light[0].spans[1].color, Some(Theme::light().ansi(9)));
        // True colour is theme-independent.
        assert_eq!(dark[0].spans[2].color, Some(ColorU::new(7, 8, 9, 255)));
        assert_eq!(light[0].spans[2].color, dark[0].spans[2].color);
    }

    #[test]
    fn legacy_colored_lines_round_trip_as_exact_rgb() {
        let lines = vec![
            ColoredLine {
                wrapped: true,
                spans: vec![TextSpan {
                    text: "old ".into(),
                    color: Some(ColorU::new(200, 1, 2, 255)),
                    bg: None,
                    flags: Flags::BOLD.bits(),
                    underline_color: Some(ColorU::new(3, 4, 5, 255)),
                    hyperlink: None,
                }],
            },
            ColoredLine {
                wrapped: false,
                spans: vec![TextSpan::default()],
            },
        ];
        let store = FinishedRows::from_colored_lines(&lines);
        assert_eq!(store.all_colored(&Theme::dark()), lines);
        assert_eq!(store.plain_text(), "old ");
        assert_eq!(store.line_count(), 2);
    }

    #[test]
    fn empty_store_and_blank_lines_behave() {
        let store = FinishedRows::new();
        assert!(store.is_empty());
        assert_eq!(store.line_count(), 0);
        assert_eq!(store.plain_text(), "");
        assert_eq!(store.wrapped_row_offsets(80), vec![0]);
        let lines = vec![
            SemanticLine::default(),
            SemanticLine {
                wrapped: false,
                spans: vec![span("", TermColor::Default)],
            },
        ];
        let store = FinishedRows::from_semantic_lines(&lines, false);
        assert_eq!(store.line_count(), 2);
        let colored = store.all_colored(&Theme::dark());
        assert_eq!(colored.len(), 2);
        assert!(colored.iter().all(|l| l.plain_text().is_empty()));
        assert_eq!(store.wrapped_rows_count(80), 2);
    }

    /// Retained-memory accounting for the old `Vec<ColoredLine>` form:
    /// outer vec capacity, per-line span vec capacity, per-span struct and
    /// its owned `String` capacity.
    fn old_form_bytes(lines: &[ColoredLine]) -> usize {
        std::mem::size_of::<Vec<ColoredLine>>()
            + lines.len() * std::mem::size_of::<ColoredLine>()
            + lines
                .iter()
                .map(|l| {
                    l.spans.capacity() * std::mem::size_of::<TextSpan>()
                        + l.spans.iter().map(|s| s.text.capacity()).sum::<usize>()
                })
                .sum::<usize>()
    }

    #[test]
    fn five_hundred_block_session_memory_before_after() {
        // Synthetic stand-in for a long session: 500 completed blocks,
        // 40 lines each, mixed styles and a hyperlink per block.
        let theme = Theme::dark();
        let mut old_total = 0usize;
        let mut new_total = 0usize;
        for block in 0..500usize {
            let mut semantic: Vec<SemanticLine> = Vec::with_capacity(40);
            for row in 0..40usize {
                let mut spans = vec![span(
                    &format!("line {row} output text with several words"),
                    TermColor::Default,
                )];
                if row % 5 == 0 {
                    spans.push(span(
                        &format!(" 2026-{:02}-{:02}", (row % 12) + 1, (row % 28) + 1),
                        TermColor::Named(dragent_terminal::NamedColor::Green),
                    ));
                }
                if row % 7 == 0 {
                    spans.push(SemanticSpan {
                        hyperlink: Some(SemanticHyperlink {
                            id: format!("b{block}"),
                            uri: "https://example.com/a/somewhat/long/path".into(),
                        }),
                        ..span(" docs", TermColor::Indexed(33))
                    });
                }
                semantic.push(SemanticLine {
                    wrapped: row % 11 == 10,
                    spans,
                });
            }
            let mut cache = PaletteCache::default();
            let colored: Vec<ColoredLine> = semantic
                .iter()
                .map(|l| semantic_to_colored(l, &theme, &mut cache))
                .collect();
            old_total += old_form_bytes(&colored);
            let store = FinishedRows::from_semantic_lines(&semantic, false);
            new_total += store.memory_size();
        }
        eprintln!(
            "MEMORY 500-block session: old Vec<ColoredLine> = {old_total} bytes ({:.1} KiB), \
             FinishedRows = {new_total} bytes ({:.1} KiB), ratio {:.2}x smaller",
            old_total as f64 / 1024.0,
            new_total as f64 / 1024.0,
            old_total as f64 / new_total.max(1) as f64,
        );
        assert!(
            new_total < old_total / 2,
            "compressed store must be under half the old retained bytes ({new_total} vs {old_total})"
        );
    }
}
