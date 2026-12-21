//! Monospace cell grid painter for virtualized terminal output blocks.
//!
//! All painting lives in the shared [`crate::terminal::render::cell_painter`]
//! (also used by the alt screen); this module only adapts a block's
//! `ColoredLine` — whose spans carry theme-resolved colors, SGR flags and
//! the SGR 58 underline color — to that painter, preserving the historical
//! block look: user-pref cursor recolors the cursor glyph for every
//! cursor kind, selected cells redraw in the main text color, and
//! hovered/selected links take the link color with an underline.

use dragent_terminal::CursorShape;
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui_core::presenter::PaintContext;

use crate::console::escape_parse::ColoredLine;
use crate::terminal::render::cell_painter::{
    paint_line, resolve_cursor_kind, LinePaintOpts, SpanView,
};
use crate::theme::mono_font_size;

/// Paints a single terminal output line by drawing glyphs and background rectangles directly onto the scene graph.
#[allow(clippy::too_many_arguments)]
pub fn paint_grid_line(
    paint_ctx: &mut PaintContext,
    app: &warpui::AppContext,
    line: &ColoredLine,
    origin: Vector2F,
    mono: FamilyId,
    theme: crate::theme::Theme,
    cell_width: f32,
    cell_height: f32,
    selection_range: Option<(usize, usize)>, // terminal column range [start, end)
    cursor_col: Option<usize>,
    hovered_url_range: Option<(usize, usize)>,
    selected_url_range: Option<(usize, usize)>,
    // Terminal column ranges [start, end) to highlight as filter matches.
    match_ranges: &[(usize, usize)],
    glyph_cache: &mut crate::terminal::render::CellGlyphCache,
) {
    paint_grid_line_with_cursor_shape(
        paint_ctx,
        app,
        line,
        origin,
        mono,
        theme,
        cell_width,
        cell_height,
        selection_range,
        cursor_col,
        hovered_url_range,
        selected_url_range,
        match_ranges,
        glyph_cache,
        None,
    );
}

/// [`paint_grid_line`] with the primary screen's app-requested cursor shape
/// (DECSCUSR): while a foreground app on the primary screen has set one, it
/// wins over the user preference; `None`/`Default` keeps the preference.
#[allow(clippy::too_many_arguments)]
pub fn paint_grid_line_with_cursor_shape(
    paint_ctx: &mut PaintContext,
    app: &warpui::AppContext,
    line: &ColoredLine,
    origin: Vector2F,
    mono: FamilyId,
    theme: crate::theme::Theme,
    cell_width: f32,
    cell_height: f32,
    selection_range: Option<(usize, usize)>,
    cursor_col: Option<usize>,
    hovered_url_range: Option<(usize, usize)>,
    selected_url_range: Option<(usize, usize)>,
    match_ranges: &[(usize, usize)],
    glyph_cache: &mut crate::terminal::render::CellGlyphCache,
    app_cursor_shape: Option<CursorShape>,
) {
    let fallback = theme.main_text();
    let spans: Vec<SpanView<'_>> = line
        .spans
        .iter()
        .map(|span| SpanView {
            text: &span.text,
            fg: span.foreground(fallback),
            bg: span.bg,
            flags: span.flags,
            // SGR 58 colour from the snapshot; None falls back to span fg
            // in the painter.
            underline_color: span.underline_color,
        })
        .collect();

    let cursor_kind = resolve_cursor_kind(
        app_cursor_shape,
        crate::console::editor_settings::EditorSettings::global()
            .terminal
            .terminal_cursor(),
    );
    let hovered_ranges: &[(usize, usize)] = match &hovered_url_range {
        Some(range) => std::slice::from_ref(range),
        None => &[],
    };

    paint_line(
        paint_ctx,
        app,
        &spans,
        origin,
        mono,
        theme,
        &LinePaintOpts {
            font_size: mono_font_size(),
            cell_width,
            cell_height,
            cursor_col,
            cursor_kind,
            cursor_fg: theme.background,
            cursor_recolor_glyph: true,
            selection_cols: selection_range,
            selection_fg: Some(theme.main_text()),
            match_ranges,
            hovered_link_ranges: hovered_ranges,
            selected_link_range: selected_url_range,
            link_fg: Some(theme.link()),
        },
        glyph_cache,
    );
}
