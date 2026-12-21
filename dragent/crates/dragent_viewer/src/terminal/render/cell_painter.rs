//! Shared scene-glyph cell painter for terminal grid lines.
//!
//! One painter serves both the alt screen (full-screen TUIs) and finished
//! command blocks: it takes a line's spans (already color-resolved by the
//! caller), batches background runs per row, and draws glyphs, native
//! box/block rects and SGR decorations (bold/italic fonts, underline
//! styles + color, strikethrough, overline, hidden, dim) straight into
//! the scene — no per-frame element tree.
//!
//! Color resolution stays with the normalizers:
//! - alt screen: [`owned_spans_from_styled`] resolves `StyledLine`s
//!   (inverse already swapped, dim folded into fg, underline color kept).
//! - blocks: `block_grid_painter` maps `ColoredLine` spans (inverse
//!   already resolved upstream, underline color carried on the span).
//! The `INVERSE` flag bit is therefore never seen here.

use unicode_width::UnicodeWidthChar;

use dragent_terminal::{CursorShape, Flags, StyledLine};
use warpui::color::ColorU;
use warpui::fonts::{FamilyId, Properties, Style as FontStyle, Weight};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui_core::presenter::PaintContext;

use crate::console::editor_settings::CursorStyle;
use crate::console::escape_parse::term_color_to_ui;
use crate::terminal::render::glyph_cache::CellGlyphCache;
use crate::terminal::render::native_glyphs::native_cell_rects;
use crate::theme::{ensure_text_contrast, Theme, MIN_TEXT_CONTRAST};

/// Selection band painted over selected cells (same value the block and
/// alt painters used historically).
pub const SELECTION_BG: ColorU = ColorU {
    r: 25,
    g: 90,
    b: 120,
    a: 180,
};
/// Translucent highlight behind filter-matched cells in blocks.
pub const MATCH_HIGHLIGHT_BG: ColorU = ColorU {
    r: 230,
    g: 176,
    b: 32,
    a: 110,
};
/// How strongly dim text (SGR 2) is drawn relative to its normal colour.
/// Mirrors `TextSpan::foreground` in `escape_parse`.
const DIM_TEXT_OPACITY: f32 = 0.6;

// ── span views ──────────────────────────────────────────────────────────────

/// A borrowed, fully color-resolved span. `fg` is always concrete (the
/// normalizer applied the theme default and dim fade).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanView<'a> {
    pub text: &'a str,
    pub fg: ColorU,
    pub bg: Option<ColorU>,
    /// SGR bits (`dragent_terminal::Flags` layout, `INVERSE` excluded).
    pub flags: u16,
    pub underline_color: Option<ColorU>,
}

/// Owned span stored by the alt-screen element (built once per frame from
/// the emulator's `StyledLine`s, then borrowed as [`SpanView`]s at paint).
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedSpan {
    pub text: String,
    pub fg: ColorU,
    pub bg: Option<ColorU>,
    pub flags: u16,
    pub underline_color: Option<ColorU>,
}

impl OwnedSpan {
    pub fn view(&self) -> SpanView<'_> {
        SpanView {
            text: &self.text,
            fg: self.fg,
            bg: self.bg,
            flags: self.flags,
            underline_color: self.underline_color,
        }
    }
}

/// Convert one emulator `StyledLine` to owned paint spans: theme colors
/// resolved, inverse swapped into fg/bg, foreground contrast enforced
/// against the cell's effective background, dim folded into the fg alpha,
/// underline color retained (unlike the `ColoredLine` conversion).
pub fn owned_spans_from_styled(line: &StyledLine, theme: &Theme) -> Vec<OwnedSpan> {
    let mut spans: Vec<OwnedSpan> = line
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
            let flags = (span.style.flags & Flags::SGR_MASK).bits() & !Flags::INVERSE.bits();
            let mut fg = fg.unwrap_or_else(|| theme.main_text());
            // An alt-screen app paints its own theme: its explicit colours
            // were chosen for the background IT painted, which need not be
            // the canvas background here (a light Dragent theme under
            // Claude Code's dark-theme text, or the reverse). The default
            // foreground is contrast-safe by construction, but an explicit
            // near-white on this light canvas vanishes. Shift every
            // foreground to readable contrast on its effective background,
            // as Warp's per-cell minimum-contrast pass does; colours that
            // already pass are returned untouched.
            let effective_bg = bg.unwrap_or_else(|| theme.solid_background());
            fg = ensure_text_contrast(fg, effective_bg, MIN_TEXT_CONTRAST);
            if flags & Flags::DIM.bits() != 0 {
                fg.a = (f32::from(fg.a) * DIM_TEXT_OPACITY) as u8;
            }
            OwnedSpan {
                text: span.text.clone(),
                fg,
                bg,
                flags,
                underline_color: span
                    .style
                    .underline_color
                    .and_then(|c| term_color_to_ui(c, theme)),
            }
        })
        .collect();
    if spans.is_empty() {
        spans.push(OwnedSpan {
            text: String::new(),
            fg: theme.main_text(),
            bg: None,
            flags: 0,
            underline_color: None,
        });
    }
    spans
}

// ── grapheme clusters ───────────────────────────────────────────────────────

/// Split text into grapheme clusters for shaping: a base char plus its
/// extenders (zero-width combining marks, variation selectors, emoji skin
/// tone modifiers, subdivision-flag tag characters), with ZWJ sequences
/// kept whole and regional indicators paired into flags.
///
/// Returns `(cluster, width_in_terminal_columns)`. Emoji sequences (ZWJ,
/// skin tone, keycap, flag pair, tag sequence, VS16 presentation) take
/// 2 columns — the width the emulator assigns such a cluster; other
/// clusters take their base char's width, clamped to at least 1.
pub fn grapheme_clusters(text: &str) -> Vec<(&str, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let start_byte = chars[i].0;
        if is_regional_indicator(chars[i].1) {
            // Flags are regional-indicator pairs.
            i += 1;
            if i < chars.len() && is_regional_indicator(chars[i].1) {
                i += 1;
            }
            while i < chars.len() && is_cluster_extender(chars[i].1) && chars[i].1 != '\u{200D}' {
                i += 1;
            }
        } else {
            // Base char, then extenders; a ZWJ also glues the next base
            // char (and its extenders) into the same cluster.
            loop {
                i += 1;
                let mut joined = false;
                while i < chars.len() && is_cluster_extender(chars[i].1) {
                    joined = chars[i].1 == '\u{200D}';
                    i += 1;
                    if joined {
                        break;
                    }
                }
                if !(joined && i < chars.len()) {
                    break;
                }
            }
        }
        let end_byte = chars.get(i).map(|c| c.0).unwrap_or(text.len());
        let cluster = &text[start_byte..end_byte];
        out.push((cluster, cluster_width(cluster)));
    }
    out
}

fn is_regional_indicator(ch: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&ch)
}

fn is_skin_tone_modifier(ch: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&ch)
}

fn is_tag_character(ch: char) -> bool {
    ('\u{E0020}'..='\u{E007F}').contains(&ch)
}

/// Chars that extend the preceding base within one shaped cluster:
/// zero-width marks (combining, VS15/VS16, ZWJ itself, keycap U+20E3) plus
/// the wide emoji modifiers/tags that `unicode-width` counts separately.
fn is_cluster_extender(ch: char) -> bool {
    UnicodeWidthChar::width(ch) == Some(0) || is_skin_tone_modifier(ch) || is_tag_character(ch)
}

fn cluster_width(cluster: &str) -> usize {
    let emoji_sequence = cluster.chars().any(|c| {
        c == '\u{200D}' // ZWJ sequence
            || c == '\u{20E3}' // keycap
            || is_skin_tone_modifier(c)
            || is_tag_character(c)
    }) || cluster
        .chars()
        .filter(|&c| is_regional_indicator(c))
        .count()
        >= 2;
    if emoji_sequence {
        return 2;
    }
    let base = cluster
        .chars()
        .next()
        .and_then(UnicodeWidthChar::width)
        .unwrap_or(0);
    // VS16 asks for emoji presentation of a narrow base (e.g. ❤️).
    if cluster.contains('\u{FE0F}') {
        return base.max(2);
    }
    base.max(1)
}

/// Terminal columns occupied by `text` (sum of cluster widths).
pub fn span_cols(text: &str) -> usize {
    grapheme_clusters(text).iter().map(|(_, w)| *w).sum()
}

// ── style selection ─────────────────────────────────────────────────────────

/// Font variant for an SGR flag set: bold selects the bold font, italic
/// the italic font (both when both bits are set).
pub fn font_properties_for_flags(flags: u16) -> Properties {
    Properties {
        weight: if flags & Flags::BOLD.bits() != 0 {
            Weight::Bold
        } else {
            Weight::Normal
        },
        style: if flags & Flags::ITALIC.bits() != 0 {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}

/// Underline flavour carried by the SGR bits, decoded from the emulator's
/// flag pattern (`dragent_terminal::Flags::underline_style`): dotted and
/// dashed (SGR 4:4 / 4:5) ride the `UNDERLINE_DOTTED` discriminator bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderlineStyle {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

pub fn underline_style_for_flags(flags: u16) -> UnderlineStyle {
    use dragent_terminal::UnderlineStyle as TermUnderlineStyle;
    match Flags::from_bits_truncate(flags).underline_style() {
        TermUnderlineStyle::None => UnderlineStyle::None,
        TermUnderlineStyle::Single => UnderlineStyle::Single,
        TermUnderlineStyle::Double => UnderlineStyle::Double,
        TermUnderlineStyle::Curly => UnderlineStyle::Curly,
        TermUnderlineStyle::Dotted => UnderlineStyle::Dotted,
        TermUnderlineStyle::Dashed => UnderlineStyle::Dashed,
    }
}

/// Rects painting an underline of `style` across the span box
/// `(x, y, w, h)` with stroke `thickness`.
pub fn underline_rects(
    style: UnderlineStyle,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thickness: f32,
) -> Vec<RectF> {
    let t = thickness.max(0.5);
    let bottom = y + h - t * 1.5;
    let mk = |rx: f32, ry: f32, rw: f32| RectF::new(vec2f(rx, ry), vec2f(rw.max(0.0), t));
    match style {
        UnderlineStyle::None => Vec::new(),
        UnderlineStyle::Single => vec![mk(x, bottom - t, w)],
        UnderlineStyle::Double => vec![mk(x, bottom - t, w), mk(x, bottom - 3.0 * t, w)],
        UnderlineStyle::Curly => {
            let step = (t * 2.0).max(2.0);
            let n = ((w / step).ceil() as usize).max(1);
            let cycles = ((w / 12.0).round() as usize).max(1) as f32;
            let amp = t * 0.9;
            (0..n)
                .map(|i| {
                    let cx = x + step * (i as f32 + 0.5);
                    let phase = (i as f32 / n as f32) * cycles * std::f32::consts::TAU;
                    let dy = phase.sin() * amp;
                    let rx = (cx - step / 2.0).max(x);
                    mk(rx, bottom - t + dy, (step + 1.0).min(x + w - rx))
                })
                .collect()
        }
        UnderlineStyle::Dotted => {
            let dot = t * 1.2;
            let period = t * 2.4;
            let mut rects = Vec::new();
            let mut px = x;
            while px < x + w {
                rects.push(mk(px, bottom - t, dot.min(x + w - px)));
                px += period;
            }
            rects
        }
        UnderlineStyle::Dashed => {
            let dash = (t * 4.0).max(3.0);
            let period = t * 6.0;
            let mut rects = Vec::new();
            let mut px = x;
            while px < x + w {
                rects.push(mk(px, bottom - t, dash.min(x + w - px)));
                px += period;
            }
            rects
        }
    }
}

// ── background run batching ─────────────────────────────────────────────────

/// Merge adjacent spans sharing a background into runs
/// `(start_col, cols, bg)` for the whole line. One rect per run replaces
/// one rect per span.
pub fn bg_runs(spans: &[SpanView<'_>]) -> Vec<(usize, usize, Option<ColorU>)> {
    let mut runs: Vec<(usize, usize, Option<ColorU>)> = Vec::new();
    let mut col = 0usize;
    for span in spans {
        let w = span_cols(span.text);
        if w == 0 {
            continue;
        }
        match runs.last_mut() {
            Some((_, cols, bg)) if *bg == span.bg => *cols += w,
            _ => runs.push((col, w, span.bg)),
        }
        col += w;
    }
    runs
}

// ── cursor ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    Block,
    Bar,
    Underline,
}

/// The shape the app asked for via DECSCUSR wins over the user preference;
/// `CursorShape::Default` (app never set one) falls back to the pref.
pub fn resolve_cursor_kind(app_shape: Option<CursorShape>, pref: CursorStyle) -> CursorKind {
    match app_shape {
        Some(CursorShape::BlinkingBlock | CursorShape::SteadyBlock) => CursorKind::Block,
        Some(CursorShape::BlinkingUnderline | CursorShape::SteadyUnderline) => {
            CursorKind::Underline
        }
        Some(CursorShape::BlinkingBar | CursorShape::SteadyBar) => CursorKind::Bar,
        _ => match pref {
            CursorStyle::Block => CursorKind::Block,
            CursorStyle::Bar => CursorKind::Bar,
            CursorStyle::Underline => CursorKind::Underline,
        },
    }
}

/// Whether an app-requested shape holds still (user blink phase must not
/// hide it).
pub fn cursor_shape_is_steady(shape: Option<CursorShape>) -> bool {
    matches!(
        shape,
        Some(CursorShape::SteadyBlock | CursorShape::SteadyUnderline | CursorShape::SteadyBar)
    )
}

// ── the painter ─────────────────────────────────────────────────────────────

/// Per-line paint options. Column ranges are terminal columns `[start, end)`.
pub struct LinePaintOpts<'a> {
    pub font_size: f32,
    pub cell_width: f32,
    pub cell_height: f32,
    /// Cursor column on this line, if the cursor is on it.
    pub cursor_col: Option<usize>,
    pub cursor_kind: CursorKind,
    /// Glyph colour over the cursor cell when `cursor_recolor_glyph`.
    pub cursor_fg: ColorU,
    /// Recolor the cursor cell's glyph (block cursor always; the block
    /// painter historically recolored for every cursor kind).
    pub cursor_recolor_glyph: bool,
    pub selection_cols: Option<(usize, usize)>,
    /// Glyph colour for selected cells; `None` keeps the span fg (alt).
    pub selection_fg: Option<ColorU>,
    pub match_ranges: &'a [(usize, usize)],
    pub hovered_link_ranges: &'a [(usize, usize)],
    pub selected_link_range: Option<(usize, usize)>,
    /// Glyph colour for hovered/selected link cells; `None` keeps span fg.
    pub link_fg: Option<ColorU>,
}

fn draw_rect(paint_ctx: &mut PaintContext, x: f32, y: f32, w: f32, h: f32, color: ColorU) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    paint_ctx
        .scene
        .draw_rect_without_hit_recording(RectF::new(vec2f(x, y), vec2f(w, h)))
        .with_background(color);
}

fn overlaps(cols_start: usize, cols_end: usize, range: (usize, usize)) -> bool {
    cols_start < range.1 && cols_end > range.0
}

/// Paint one grid line at `origin` (top-left of column 0) directly into
/// the scene. See the module docs for layering order.
#[allow(clippy::too_many_arguments)]
pub fn paint_line(
    paint_ctx: &mut PaintContext,
    app: &warpui::AppContext,
    spans: &[SpanView<'_>],
    origin: Vector2F,
    mono: FamilyId,
    theme: Theme,
    opts: &LinePaintOpts<'_>,
    glyph_cache: &mut CellGlyphCache,
) {
    let font_cache = app.font_cache();
    let cw = opts.cell_width;
    let ch = opts.cell_height;
    let line_cols: usize = spans.iter().map(|s| span_cols(s.text)).sum();

    // 1. Background runs, batched across adjacent same-bg spans.
    for (start, cols, bg) in bg_runs(spans) {
        if let Some(bg) = bg {
            draw_rect(
                paint_ctx,
                origin.x() + start as f32 * cw,
                origin.y(),
                cols as f32 * cw,
                ch,
                bg,
            );
        }
    }

    // 2. Range overlays, bottom layer first: filter matches, selection,
    //    selected link, then hovered-link underlines.
    let overlay = |paint_ctx: &mut PaintContext, start: usize, end: usize, color: ColorU| {
        let s = start.min(line_cols);
        let e = end.min(line_cols);
        if s < e {
            draw_rect(
                paint_ctx,
                origin.x() + s as f32 * cw,
                origin.y(),
                (e - s) as f32 * cw,
                ch,
                color,
            );
        }
    };
    for &(s, e) in opts.match_ranges {
        overlay(paint_ctx, s, e, MATCH_HIGHLIGHT_BG);
    }
    if let Some((s, e)) = opts.selection_cols {
        overlay(paint_ctx, s, e, SELECTION_BG);
    }
    if let Some((s, e)) = opts.selected_link_range {
        overlay(paint_ctx, s, e, theme.link_surface());
        let a = s.min(line_cols);
        let b = e.min(line_cols);
        if a < b {
            draw_rect(
                paint_ctx,
                origin.x() + a as f32 * cw,
                origin.y() + ch - 2.0,
                (b - a) as f32 * cw,
                1.0,
                theme.link(),
            );
        }
    }
    for &(s, e) in opts.hovered_link_ranges {
        let a = s.min(line_cols);
        let b = e.min(line_cols);
        if a < b {
            draw_rect(
                paint_ctx,
                origin.x() + a as f32 * cw,
                origin.y() + ch - 2.0,
                (b - a) as f32 * cw,
                1.0,
                theme.link(),
            );
        }
    }

    // 3. Cursor shape rect (glyphs paint over it in step 5).
    let cursor_width_cols = opts.cursor_col.and_then(|cc| {
        let mut col = 0usize;
        for span in spans {
            for (_, w) in grapheme_clusters(span.text) {
                if cc >= col && cc < col + w {
                    return Some(w);
                }
                col += w;
            }
        }
        None
    });
    let draw_cursor_rect = |paint_ctx: &mut PaintContext, col: usize, cols_wide: f32| {
        let x = origin.x() + col as f32 * cw;
        match opts.cursor_kind {
            CursorKind::Block => draw_rect(paint_ctx, x, origin.y(), cols_wide, ch, theme.accent),
            CursorKind::Bar => draw_rect(paint_ctx, x, origin.y(), 2.0, ch, theme.accent),
            CursorKind::Underline => draw_rect(
                paint_ctx,
                x,
                origin.y() + ch - 2.0,
                cols_wide,
                2.0,
                theme.accent,
            ),
        }
    };
    if let (Some(cc), Some(w)) = (opts.cursor_col, cursor_width_cols) {
        if cc < line_cols {
            draw_cursor_rect(paint_ctx, cc, w as f32 * cw);
        }
    }

    // 4+5. Decorations and glyphs per span.
    let thickness = (opts.font_size * 0.08).clamp(1.0, 2.0);
    let mut term_col = 0usize;
    for span in spans {
        let scols = span_cols(span.text);
        let span_x = origin.x() + term_col as f32 * cw;
        let span_w = scols as f32 * cw;
        let hidden = span.flags & Flags::HIDDEN.bits() != 0;
        // Blink (SGR 5) is painted statically: the app blinked-state is
        // not tracked per cell, and a steady render matches the pre-WP-2
        // Flex path which ignored the bit entirely.

        if !hidden {
            let font_id = font_cache.select_font(mono, font_properties_for_flags(span.flags));
            let ascent = font_cache.ascent(font_id, opts.font_size);

            // Underline (style + color), strikethrough, overline — batched
            // over the whole span.
            let ustyle = underline_style_for_flags(span.flags);
            if ustyle != UnderlineStyle::None && scols > 0 {
                let color = span.underline_color.unwrap_or(span.fg);
                for r in underline_rects(ustyle, span_x, origin.y(), span_w, ch, thickness) {
                    draw_rect(
                        paint_ctx,
                        r.origin().x(),
                        r.origin().y(),
                        r.size().x(),
                        r.size().y(),
                        color,
                    );
                }
            }
            if span.flags & Flags::STRIKEOUT.bits() != 0 && scols > 0 {
                draw_rect(
                    paint_ctx,
                    span_x,
                    origin.y() + ch / 2.0 - thickness / 2.0,
                    span_w,
                    thickness,
                    span.fg,
                );
            }
            if span.flags & Flags::OVERLINE.bits() != 0 && scols > 0 {
                draw_rect(
                    paint_ctx,
                    span_x,
                    origin.y() + 1.0,
                    span_w,
                    thickness,
                    span.fg,
                );
            }

            let mut col_in_span = 0usize;
            for (cluster, w) in grapheme_clusters(span.text) {
                let gx = span_x + col_in_span as f32 * cw;
                let cell_w = w as f32 * cw;
                let cstart = term_col + col_in_span;
                let cend = cstart + w;
                let in_cursor = opts
                    .cursor_col
                    .map(|c| c >= cstart && c < cend)
                    .unwrap_or(false);
                let in_selection = opts
                    .selection_cols
                    .map(|r| overlaps(cstart, cend, r))
                    .unwrap_or(false);
                let in_hover = opts
                    .hovered_link_ranges
                    .iter()
                    .any(|&r| overlaps(cstart, cend, r));
                let in_sel_link = opts
                    .selected_link_range
                    .map(|r| overlaps(cstart, cend, r))
                    .unwrap_or(false);
                let fg = if in_cursor && opts.cursor_recolor_glyph {
                    opts.cursor_fg
                } else if in_cursor {
                    span.fg
                } else if in_selection {
                    opts.selection_fg.unwrap_or(span.fg)
                } else if in_hover || in_sel_link {
                    opts.link_fg.unwrap_or(span.fg)
                } else {
                    span.fg
                };

                let mut chars = cluster.chars();
                let first = chars.next().unwrap_or(' ');
                if chars.next().is_none() {
                    // Single char.
                    if first != ' ' && !first.is_control() {
                        if let Some(native) = native_cell_rects(first, gx, origin.y(), cell_w, ch) {
                            let color = if native.alpha < 1.0 {
                                ColorU {
                                    a: (f32::from(fg.a) * native.alpha) as u8,
                                    ..fg
                                }
                            } else {
                                fg
                            };
                            for r in &native.rects {
                                draw_rect(
                                    paint_ctx,
                                    r.origin().x(),
                                    r.origin().y(),
                                    r.size().x(),
                                    r.size().y(),
                                    color,
                                );
                            }
                        } else if let Some((gid, fid)) = glyph_cache.get(font_cache, font_id, first)
                        {
                            paint_ctx.scene.draw_glyph(
                                vec2f(gx, origin.y() + ascent),
                                gid,
                                fid,
                                opts.font_size,
                                fg,
                            );
                        }
                    }
                } else {
                    // Grapheme cluster (combining marks / ZWJ emoji / skin
                    // tones / flags / keycaps): draw the shaped glyph run
                    // (one glyph for a joined emoji sequence on shaping
                    // backends), each glyph at its baseline offset. The
                    // cluster's cell width above stays the terminal width.
                    let properties = font_properties_for_flags(span.flags);
                    let glyphs = glyph_cache.get_cluster(
                        font_cache,
                        mono,
                        properties,
                        font_id,
                        opts.font_size,
                        cluster,
                    );
                    for glyph in glyphs.iter() {
                        paint_ctx.scene.draw_glyph(
                            vec2f(
                                gx + glyph.offset.x(),
                                origin.y() + ascent + glyph.offset.y(),
                            ),
                            glyph.glyph,
                            glyph.font,
                            opts.font_size,
                            fg,
                        );
                    }
                }
                col_in_span += w;
            }
        }
        term_col += scols;
    }

    // 6. Cursor past end-of-line (common in vim normal mode).
    if let Some(cc) = opts.cursor_col {
        if cc >= line_cols {
            draw_cursor_rect(paint_ctx, cc, cw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span<'a>(text: &'a str, fg: ColorU, bg: Option<ColorU>, flags: u16) -> SpanView<'a> {
        SpanView {
            text,
            fg,
            bg,
            flags,
            underline_color: None,
        }
    }

    #[test]
    fn font_properties_follow_sgr_flags() {
        let p = font_properties_for_flags(0);
        assert_eq!(p.weight, Weight::Normal);
        assert_eq!(p.style, FontStyle::Normal);

        let p = font_properties_for_flags(Flags::BOLD.bits());
        assert_eq!(p.weight, Weight::Bold);
        assert_eq!(p.style, FontStyle::Normal);

        let p = font_properties_for_flags(Flags::ITALIC.bits());
        assert_eq!(p.weight, Weight::Normal);
        assert_eq!(p.style, FontStyle::Italic);

        let p = font_properties_for_flags(Flags::BOLD.bits() | Flags::ITALIC.bits());
        assert_eq!(p.weight, Weight::Bold);
        assert_eq!(p.style, FontStyle::Italic);
    }

    #[test]
    fn underline_style_priority_and_rects() {
        assert_eq!(underline_style_for_flags(0), UnderlineStyle::None);
        assert_eq!(
            underline_style_for_flags(Flags::UNDERLINE.bits()),
            UnderlineStyle::Single
        );
        assert_eq!(
            underline_style_for_flags(Flags::DOUBLE_UNDERLINE.bits()),
            UnderlineStyle::Double
        );
        assert_eq!(
            underline_style_for_flags(Flags::UNDERCURL.bits()),
            UnderlineStyle::Curly
        );
        // Curly outranks a leftover single/double bit (the parser inserts
        // DOUBLE without clearing UNDERLINE).
        assert_eq!(
            underline_style_for_flags(Flags::UNDERLINE.bits() | Flags::UNDERCURL.bits()),
            UnderlineStyle::Curly
        );

        let (x, y, w, h, t) = (0.0, 0.0, 120.0, 16.0, 1.0);
        let single = underline_rects(UnderlineStyle::Single, x, y, w, h, t);
        assert_eq!(single.len(), 1);
        assert!((single[0].size().x() - w).abs() < 0.01);

        let double = underline_rects(UnderlineStyle::Double, x, y, w, h, t);
        assert_eq!(double.len(), 2);
        assert!((double[0].origin().y() - double[1].origin().y()).abs() > 0.5);

        let curly = underline_rects(UnderlineStyle::Curly, x, y, w, h, t);
        assert!(curly.len() > 4, "curly is segmented, got {}", curly.len());

        let dotted = underline_rects(UnderlineStyle::Dotted, x, y, w, h, t);
        let dashed = underline_rects(UnderlineStyle::Dashed, x, y, w, h, t);
        assert!(
            dotted.len() > dashed.len(),
            "dotted {} > dashed {}",
            dotted.len(),
            dashed.len()
        );

        for r in curly.iter().chain(&dotted).chain(&dashed) {
            assert!(r.origin().x() >= x && r.origin().x() + r.size().x() <= x + w + 0.01);
            assert!(r.origin().y() >= y && r.origin().y() + r.size().y() <= y + h + 0.01);
        }
    }

    #[test]
    fn bg_runs_batch_adjacent_same_background() {
        let red = ColorU::new(200, 0, 0, 255);
        let blue = ColorU::new(0, 0, 200, 255);
        let spans = vec![
            span("ab", red, Some(red), 0),
            span("cd", red, Some(red), 0),
            span("e", blue, Some(blue), 0),
            span("f", red, None, 0),
            span("", red, Some(blue), 0),
        ];
        assert_eq!(
            bg_runs(&spans),
            vec![(0, 4, Some(red)), (4, 1, Some(blue)), (5, 1, None)]
        );
    }

    #[test]
    fn grapheme_clusters_group_combining_and_zwj() {
        // e + combining acute: one cluster, one column.
        let clusters = grapheme_clusters("e\u{301}x");
        assert_eq!(clusters, vec![("e\u{301}", 1), ("x", 1)]);

        // ZWJ family emoji: one cluster spanning two columns.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let clusters = grapheme_clusters(family);
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].1, 2);

        // Wide base char keeps width 2; following ASCII is separate.
        let clusters = grapheme_clusters("你a");
        assert_eq!(clusters, vec![("你", 2), ("a", 1)]);

        assert_eq!(span_cols("hello"), 5);
        assert_eq!(span_cols(""), 0);
    }

    #[test]
    fn grapheme_clusters_group_emoji_sequences() {
        // ZWJ family, rainbow flag, skin tone, keycap, regional flag:
        // each is ONE cluster of width 2 (the emulator-assigned width).
        let cases: &[&str] = &[
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", // 👨‍👩‍👧
            "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",          // 🏳️‍🌈
            "\u{1F44D}\u{1F3FD}",                          // 👍🏽
            "1\u{FE0F}\u{20E3}",                           // 1️⃣
            "\u{1F1F3}\u{1F1EC}",                          // 🇳🇬
            "\u{2764}\u{FE0F}",                            // ❤️ (VS16 presentation)
        ];
        for case in cases {
            let clusters = grapheme_clusters(case);
            assert_eq!(clusters, vec![(*case, 2)], "{case:?}");
            assert_eq!(span_cols(case), 2, "{case:?}");
        }
        // Sequences embed in surrounding text without swallowing neighbours.
        let clusters = grapheme_clusters("a👍🏽b");
        assert_eq!(clusters, vec![("a", 1), ("👍🏽", 2), ("b", 1)]);
        // An odd regional indicator is left single; pairs restart after.
        let clusters = grapheme_clusters("\u{1F1F3}\u{1F1EC}\u{1F1FA}");
        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].1, 2);
        // Subdivision flag (black flag + tags + cancel tag) stays whole.
        let pirate = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
        assert_eq!(grapheme_clusters(pirate), vec![(pirate, 2)]);
        // A lone skin-tone modifier is its own width-2 cluster.
        assert_eq!(grapheme_clusters("\u{1F3FD}"), vec![("\u{1F3FD}", 2)]);
    }

    #[test]
    fn underline_style_decodes_dotted_and_dashed_patterns() {
        assert_eq!(
            underline_style_for_flags(
                Flags::underline_bits(dragent_terminal::UnderlineStyle::Dotted).bits() as u16
            ),
            UnderlineStyle::Dotted
        );
        assert_eq!(
            underline_style_for_flags(
                Flags::underline_bits(dragent_terminal::UnderlineStyle::Dashed).bits() as u16
            ),
            UnderlineStyle::Dashed
        );
        assert_eq!(
            underline_style_for_flags(Flags::UNDERLINE.bits() | Flags::UNDERLINE_DOTTED.bits()),
            UnderlineStyle::Dotted
        );
    }

    #[test]
    fn alt_spans_enforce_contrast_on_the_canvas_background() {
        use dragent_terminal::{Color as TermColor, Style, StyledSpan};

        let line = |fg: TermColor, bg: TermColor| StyledLine {
            spans: vec![StyledSpan {
                text: "hi".to_string(),
                style: Style {
                    fg,
                    bg,
                    flags: Flags::empty(),
                    underline_color: None,
                },
                hyperlink_id: 0,
            }],
            wrapped: false,
        };

        // The reported failure: a dark-theme TUI's near-white text on a
        // light Dragent canvas.
        let light = Theme::light();
        let spans = owned_spans_from_styled(
            &line(TermColor::Rgb(245, 245, 245), TermColor::Default),
            &light,
        );
        assert!(
            crate::theme::contrast_ratio(spans[0].fg, light.solid_background())
                >= crate::theme::MIN_TEXT_CONTRAST,
            "near-white text on the light canvas must become readable, got {:?}",
            spans[0].fg
        );

        // The same text on the dark background it was chosen for: untouched.
        let spans = owned_spans_from_styled(
            &line(TermColor::Rgb(245, 245, 245), TermColor::Rgb(20, 20, 20)),
            &light,
        );
        assert_eq!(spans[0].fg, ColorU::new(245, 245, 245, 255));

        // And the mirror image: dark text explicitly on a dark cell.
        let spans = owned_spans_from_styled(
            &line(TermColor::Rgb(30, 30, 30), TermColor::Rgb(20, 20, 20)),
            &light,
        );
        assert!(
            crate::theme::contrast_ratio(spans[0].fg, ColorU::new(20, 20, 20, 255))
                >= crate::theme::MIN_TEXT_CONTRAST,
            "dark-on-dark explicit text must be lifted, got {:?}",
            spans[0].fg
        );
    }

    #[test]
    fn cursor_kind_prefers_the_app_shape() {
        use CursorShape::*;
        assert_eq!(
            resolve_cursor_kind(Some(SteadyBar), CursorStyle::Block),
            CursorKind::Bar
        );
        assert_eq!(
            resolve_cursor_kind(Some(BlinkingUnderline), CursorStyle::Block),
            CursorKind::Underline
        );
        assert_eq!(
            resolve_cursor_kind(Some(SteadyBlock), CursorStyle::Bar),
            CursorKind::Block
        );
        // No app shape (or the terminal's Default) -> user preference.
        assert_eq!(resolve_cursor_kind(None, CursorStyle::Bar), CursorKind::Bar);
        assert_eq!(
            resolve_cursor_kind(Some(Default), CursorStyle::Underline),
            CursorKind::Underline
        );
        assert_eq!(
            resolve_cursor_kind(None, CursorStyle::Block),
            CursorKind::Block
        );

        assert!(cursor_shape_is_steady(Some(SteadyBar)));
        assert!(!cursor_shape_is_steady(Some(BlinkingBar)));
        assert!(!cursor_shape_is_steady(None));
    }
}
