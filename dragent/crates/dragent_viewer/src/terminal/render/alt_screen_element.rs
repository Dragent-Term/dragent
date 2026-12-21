//! Full-screen TUI canvas.
//!
//! `AltScreenElement` is a proper [`Element`] implementation that paints
//! the grid straight into the scene (shared `cell_painter`, same as
//! finished blocks) — no per-frame `Flex`/`Text` tree. It claims
//! `constraint.max` as its size in `layout()` so it always fills the
//! pane, and clips any horizontal overflow with a background strip so
//! the rendered grid never visually overflows when the window narrows
//! (the failure mode of the old Flex-column canvas, whose intrinsic
//! content width could not shrink: see git history).
//!
//! - `layout()` — captures `constraint.max` (the pane's allocated area);
//!   when the constraint is unbounded (scrollable mirror) it falls back
//!   to the grid's natural size. Never reports a child's content size.
//! - `paint()` — pane background, grid-block background, then one
//!   `cell_painter::paint_line` per row at the bottom-anchored grid top
//!   (or the fixed top padding for mirrors), then the overflow strip.
//! - `size()` — the pane size captured in `layout()`, never content.
//! - The element records its own scene origin in `paint()` so
//!   `dispatch_event` can convert absolute pointer positions to a grid
//!   cell for link hover without a `ViewContext` round-trip (this is a
//!   raw `Element`, not a view — same pattern `BlockListElement` uses).
//!   The pane position mouse mapping needs still comes from the app's
//!   outer `SavePosition` (`terminal_alt_viewport_<pane>`), unchanged.
//!
//! Keyboard handling lives on [`TerminalView`]'s outer `EventHandler` — do not
//! wrap this element in another key handler or Ctrl+C and other chords never
//! reach the PTY.

use std::cell::RefCell;

use dragent_terminal::{CursorShape, MouseButton, MouseEventKind, StyledLine};
use warpui::elements::Point;
use warpui::event::{DispatchedEvent, Event};
use warpui::fonts::FamilyId;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::Cursor;
use warpui::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};
use warpui_core::event::ModifiersState;

use super::block_output::{grid_link_at, GridLink};
use super::cell_painter::{
    cursor_shape_is_steady, owned_spans_from_styled, paint_line, resolve_cursor_kind, CursorKind,
    LinePaintOpts, OwnedSpan, SpanView,
};
use super::glyph_cache::CellGlyphCache;
use super::grid_metrics::CellMetrics;
use super::grid_renderer::{alt_grid_top, ALT_GRID_PADDING_BOTTOM, ALT_GRID_PADDING_TOP};
use crate::console::editor_settings::EditorSettings;
use crate::terminal::model::selection::CellSelection;
use crate::terminal::view::actions::TerminalAction;
use crate::theme::{terminal_line_height_ratio, Theme, ALT_SCREEN_PADDING_X};

thread_local! {
    /// Glyph cache for alt-screen painting. The element is rebuilt per
    /// frame by the view, so the cache lives here instead of on the
    /// element (blocks keep theirs in the view's `Arc<Mutex<…>>`).
    static ALT_GLYPH_CACHE: RefCell<CellGlyphCache> = RefCell::new(CellGlyphCache::new());
}

/// A pane-filling alt-screen grid, painted directly into the scene.
pub struct AltScreenElement {
    /// Color-resolved spans per row (converted once at build time).
    rows: Vec<Vec<OwnedSpan>>,
    /// Plain text of each row, for link hit-testing on hover/click.
    lines: Vec<String>,
    /// The terminal's soft-wrap flag per row, and the grid width — so a
    /// link the app (or the terminal) wrapped onto the next row is found
    /// whole.
    wrapped: Vec<bool>,
    cols: usize,
    /// Resolves relative paths when confirming a wrapped path exists.
    cwd: Option<std::path::PathBuf>,
    theme: Theme,
    mono_family: FamilyId,
    font_size: f32,
    cursor_row: usize,
    cursor_col: usize,
    /// Emulator cursor-mode visibility (DEC private mode 25), before the
    /// user blink phase is applied.
    cursor_mode_visible: bool,
    /// Current blink phase (`true` = in the "on" half, or blink disabled).
    /// The legacy builder passes `true` with an already-gated visibility.
    blink_on: bool,
    /// DECSCUSR shape the app requested, if any (see `AltScreenState`).
    app_cursor_shape: Option<CursorShape>,
    selection: Option<CellSelection>,
    /// The pane size captured from `constraint.max` in `layout()`.
    pane_size: Option<Vector2F>,
    /// Natural grid size, used when the layout constraint is unbounded.
    fallback_size: Option<Vector2F>,
    /// This element's own scene-space origin, captured each `paint()`.
    last_origin: Option<Vector2F>,
    last_point: Option<Point>,
    /// Lazily measured from the real font the first time we need cell
    /// geometry; cheap to keep since metrics are font-derived constants.
    cell_metrics: Option<CellMetrics>,
    /// `(row, start_col, end_col)` segments of the link under the pointer,
    /// terminal columns — underlined by the painter in `paint()` and used
    /// by `dispatch_event` to avoid redundant cursor churn.
    hovered_link: Option<Vec<(usize, usize, usize)>>,
    /// The grid sits on the canvas's bottom edge (a pane's own terminal);
    /// false keeps it at the top (a mirror letterboxing the host's grid).
    bottom_anchor: bool,
}

impl AltScreenElement {
    #[allow(clippy::too_many_arguments)]
    fn new(
        rows: Vec<Vec<OwnedSpan>>,
        lines: Vec<String>,
        wrapped: Vec<bool>,
        cols: usize,
        cwd: Option<std::path::PathBuf>,
        theme: Theme,
        mono_family: FamilyId,
        font_size: f32,
        cursor_row: usize,
        cursor_col: usize,
        cursor_mode_visible: bool,
        blink_on: bool,
        app_cursor_shape: Option<CursorShape>,
        selection: Option<CellSelection>,
        hovered_link: Option<Vec<(usize, usize, usize)>>,
        bottom_anchor: bool,
    ) -> Self {
        Self {
            rows,
            lines,
            wrapped,
            cols,
            cwd,
            theme,
            mono_family,
            font_size,
            cursor_row,
            cursor_col,
            cursor_mode_visible,
            blink_on,
            app_cursor_shape,
            selection,
            pane_size: None,
            fallback_size: None,
            last_origin: None,
            last_point: None,
            cell_metrics: None,
            hovered_link,
            bottom_anchor,
        }
    }

    /// Distance from this element's top to the first grid row's top.
    fn grid_top(&self, cell_h: f32) -> f32 {
        match (self.bottom_anchor, self.pane_size) {
            (true, Some(pane)) => alt_grid_top(pane.y(), self.lines.len(), cell_h),
            _ => ALT_GRID_PADDING_TOP,
        }
    }

    /// Selection column range for one row, if the row intersects it.
    fn selection_cols_for_row(&self, row_idx: usize) -> Option<(usize, usize)> {
        let sel = self.selection.as_ref()?;
        let ((sr, sc), (er, ec)) = sel.normalized();
        if row_idx < sr || row_idx > er {
            return None;
        }
        if sr == er {
            Some((sc, ec + 1))
        } else if row_idx == sr {
            Some((sc, usize::MAX))
        } else if row_idx == er {
            Some((0, ec + 1))
        } else {
            Some((0, usize::MAX))
        }
    }

    /// Consume `self` and return it boxed.
    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }

    /// Hit-test a pointer position (absolute/window coordinates) against
    /// the currently rendered rows. Returns the link with every row
    /// segment it covers, or `None` outside the grid / not over a link.
    fn link_at(&mut self, app: &AppContext, position: Vector2F) -> Option<GridLink> {
        let origin = self.last_origin?;
        let metrics = *self.cell_metrics.get_or_insert_with(|| {
            CellMetrics::from_font(
                app.font_cache(),
                self.mono_family,
                self.font_size,
                terminal_line_height_ratio(),
            )
        });
        let rel_x = position.x() - origin.x() - ALT_SCREEN_PADDING_X;
        let rel_y = position.y() - origin.y() - self.grid_top(metrics.height);
        if rel_x < 0.0 || rel_y < 0.0 {
            return None;
        }
        let col = (rel_x / metrics.width).floor() as usize;
        let row = (rel_y / metrics.height).floor() as usize;
        grid_link_at(
            &self.lines,
            &self.wrapped,
            self.cols,
            self.cwd.as_deref(),
            row,
            col,
        )
    }
}

impl Element for AltScreenElement {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        _ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        // Always report the pane size, not the content size: reporting the
        // grid's intrinsic width would make the pane think its content is
        // wider than the window, preventing correct shrink behaviour.
        let max = constraint.max;
        self.pane_size =
            (max.x().is_finite() && max.y().is_finite() && max.x() >= 1.0 && max.y() >= 1.0)
                .then_some(max);

        // Fallback for unbounded constraints (a mirror inside a scrollable):
        // the grid's natural size at this font size.
        let metrics = CellMetrics::from_font(
            app.font_cache(),
            self.mono_family,
            self.font_size,
            terminal_line_height_ratio(),
        );
        self.fallback_size = Some(vec2f(
            2.0 * ALT_SCREEN_PADDING_X + self.cols as f32 * metrics.width,
            ALT_GRID_PADDING_TOP
                + self.lines.len() as f32 * metrics.height
                + ALT_GRID_PADDING_BOTTOM,
        ));

        self.pane_size
            .or(self.fallback_size)
            .unwrap_or(Vector2F::zero())
    }

    fn after_layout(&mut self, _ctx: &mut AfterLayoutContext, _app: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.last_origin = Some(origin);
        self.last_point = Some(Point::from_vec2f(origin, ctx.scene.z_index()));

        let metrics = *self.cell_metrics.get_or_insert_with(|| {
            CellMetrics::from_font(
                app.font_cache(),
                self.mono_family,
                self.font_size,
                terminal_line_height_ratio(),
            )
        });
        let pane = self.pane_size.or(self.fallback_size).unwrap_or_else(|| {
            vec2f(
                2.0 * ALT_SCREEN_PADDING_X + self.cols as f32 * metrics.width,
                ALT_GRID_PADDING_TOP
                    + self.lines.len() as f32 * metrics.height
                    + ALT_GRID_PADDING_BOTTOM,
            )
        });

        // Pane background (transparent under an image theme so the
        // alt-screen canvas stacks no tint of its own — the single
        // workspace-level tint shows through; opaque on solid themes).
        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(origin, pane))
            .with_background(self.theme.pane_surface());

        let grid_top = self.grid_top(metrics.height);

        // Grid-block background: the old canvas container (top/bottom
        // padding around the rows) in the content background color,
        // clipped to the pane height.
        let block_y = origin.y() + grid_top - ALT_GRID_PADDING_TOP;
        let block_h = (ALT_GRID_PADDING_TOP
            + self.lines.len() as f32 * metrics.height
            + ALT_GRID_PADDING_BOTTOM)
            .min((origin.y() + pane.y() - block_y).max(0.0));
        if block_h > 0.0 {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(origin.x(), block_y),
                    vec2f(pane.x(), block_h),
                ))
                .with_background(self.theme.content_background());
        }

        // Cursor: the app's DECSCUSR shape wins over the user preference;
        // a steady app shape ignores the user blink phase.
        let cursor_visible = self.cursor_mode_visible
            && (self.blink_on || cursor_shape_is_steady(self.app_cursor_shape));
        let cursor_kind = resolve_cursor_kind(
            self.app_cursor_shape,
            EditorSettings::global().terminal.terminal_cursor(),
        );

        ALT_GLYPH_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            for (row_idx, row_spans) in self.rows.iter().enumerate() {
                let views: Vec<SpanView<'_>> = row_spans.iter().map(OwnedSpan::view).collect();
                let hovered: Vec<(usize, usize)> = self
                    .hovered_link
                    .as_ref()
                    .map(|segments| {
                        segments
                            .iter()
                            .filter(|&&(row, _, _)| row == row_idx)
                            .map(|&(_, s, e)| (s, e))
                            .collect()
                    })
                    .unwrap_or_default();
                let opts = LinePaintOpts {
                    font_size: self.font_size,
                    cell_width: metrics.width,
                    cell_height: metrics.height,
                    cursor_col: (cursor_visible && row_idx == self.cursor_row)
                        .then_some(self.cursor_col),
                    cursor_kind,
                    cursor_fg: self.theme.content_background(),
                    cursor_recolor_glyph: matches!(cursor_kind, CursorKind::Block),
                    selection_cols: self.selection_cols_for_row(row_idx),
                    selection_fg: None,
                    match_ranges: &[],
                    hovered_link_ranges: &hovered,
                    selected_link_range: None,
                    link_fg: None,
                };
                paint_line(
                    ctx,
                    app,
                    &views,
                    vec2f(
                        origin.x() + ALT_SCREEN_PADDING_X,
                        origin.y() + grid_top + row_idx as f32 * metrics.height,
                    ),
                    self.mono_family,
                    self.theme,
                    &opts,
                    &mut cache,
                );
            }
        });

        // If the grid is wider than the pane (content wider than
        // pane.x()), fill the overflow strip with the background colour
        // so stale characters don't bleed past the right edge.
        let grid_w = 2.0 * ALT_SCREEN_PADDING_X + self.cols as f32 * metrics.width;
        let overflow_w = grid_w - pane.x();
        if overflow_w > 0.5 {
            let strip_origin = Vector2F::new(origin.x() + pane.x(), origin.y());
            let strip_size = Vector2F::new(overflow_w + 1.0, pane.y());
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(strip_origin, strip_size))
                .with_background(self.theme.pane_surface());
        }
    }

    fn size(&self) -> Option<Vector2F> {
        // Report the pane size — never the grid's content width.
        self.pane_size.or(self.fallback_size)
    }

    fn origin(&self) -> Option<Point> {
        self.last_point
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        // Hover-only: this never consumes the event (a TUI's own mouse-tracking
        // mode, drag-selection, and PTY passthrough all still need to see raw
        // motion), it just updates cursor + underline as a side effect.
        if let Event::MouseMoved { position, .. } = event.raw_event() {
            let new_hover = self.link_at(app, *position).map(|link| link.segments);
            if new_hover != self.hovered_link {
                // Keep this element's copy in step with the view's (see the
                // block-list hover): the copy paints and drives change
                // detection whenever this element survives to the next frame.
                self.hovered_link = new_hover.clone();
                ctx.notify();
                match new_hover.clone() {
                    Some(segments) => {
                        ctx.dispatch_typed_action(TerminalAction::HoverAltLink { segments });
                    }
                    None => ctx.dispatch_typed_action(TerminalAction::ClearHoverAltLink),
                }
            }
            if new_hover.is_some() {
                if let Some(z_index) = self.origin().map(|o| o.z_index()) {
                    ctx.set_cursor(Cursor::PointingHand, z_index);
                }
            }
        }
        // The pane's own handlers only hear the mouse inside the pane, so a drag
        // that leaves it is reported from here. Apps often act on the release:
        // Claude Code copies its selection then, and a drag commonly ends on the
        // input panel below. The view ignores this if no gesture is in progress.
        let outside_pane = match event.raw_event() {
            Event::LeftMouseDragged { position, .. } => Some((*position, MouseEventKind::Motion)),
            Event::LeftMouseUp { position, .. } => Some((*position, MouseEventKind::Release)),
            _ => None,
        }
        .filter(|(position, _)| {
            !self
                .origin()
                .zip(self.pane_size)
                .and_then(|(origin, size)| ctx.visible_rect(origin, size))
                .is_some_and(|rect| rect.contains_point(*position))
        });
        if let Some((position, kind)) = outside_pane {
            ctx.dispatch_typed_action(TerminalAction::TerminalMouse {
                position,
                button: MouseButton::Left,
                kind,
                modifiers: ModifiersState::default(),
            });
        }
        false
    }
}

// ── builders ────────────────────────────────────────────────────────────────

/// Build the alt-screen pane-filling element. `cursor_visible` is the
/// already blink-gated visibility (legacy semantics, kept for callers
/// that gate outside).
#[allow(clippy::too_many_arguments)]
pub fn build_alt_screen_ui(
    lines: Vec<StyledLine>,
    cursor_row: usize,
    cursor_col: usize,
    cursor_visible: bool,
    selection: Option<CellSelection>,
    theme: Theme,
    mono_family: FamilyId,
    font_size: f32,
    cols: usize,
    cwd: Option<std::path::PathBuf>,
    hovered_link: Option<Vec<(usize, usize, usize)>>,
    bottom_anchor: bool,
) -> Box<dyn Element> {
    build_alt_screen_ui_with_cursor_shape(
        lines,
        cursor_row,
        cursor_col,
        cursor_visible,
        true,
        None,
        selection,
        theme,
        mono_family,
        font_size,
        cols,
        cwd,
        hovered_link,
        bottom_anchor,
    )
}

/// Build the alt-screen element with separate cursor-mode visibility,
/// blink phase and app-requested (DECSCUSR) cursor shape.
///
/// - `cursor_mode_visible`: emulator SHOW_CURSOR mode (and any
///   rich-input suppression) *before* blink gating.
/// - `blink_on`: current user blink phase.
/// - `app_cursor_shape`: the app's DECSCUSR shape, if it set one; wins
///   over the user cursor preference (a steady shape ignores `blink_on`).
#[allow(clippy::too_many_arguments)]
pub fn build_alt_screen_ui_with_cursor_shape(
    lines: Vec<StyledLine>,
    cursor_row: usize,
    cursor_col: usize,
    cursor_mode_visible: bool,
    blink_on: bool,
    app_cursor_shape: Option<CursorShape>,
    selection: Option<CellSelection>,
    theme: Theme,
    mono_family: FamilyId,
    font_size: f32,
    cols: usize,
    cwd: Option<std::path::PathBuf>,
    hovered_link: Option<Vec<(usize, usize, usize)>>,
    bottom_anchor: bool,
) -> Box<dyn Element> {
    let rows: Vec<Vec<OwnedSpan>> = lines
        .iter()
        .map(|line| owned_spans_from_styled(line, &theme))
        .collect();
    let plain_lines: Vec<String> = lines.iter().map(StyledLine::plain_text).collect();
    let wrapped: Vec<bool> = lines.iter().map(|line| line.wrapped).collect();
    AltScreenElement::new(
        rows,
        plain_lines,
        wrapped,
        cols,
        cwd,
        theme,
        mono_family,
        font_size,
        cursor_row,
        cursor_col,
        cursor_mode_visible,
        blink_on,
        app_cursor_shape,
        selection,
        hovered_link,
        bottom_anchor,
    )
    .finish()
}
