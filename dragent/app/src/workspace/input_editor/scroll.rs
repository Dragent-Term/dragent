//! Visual lines, scrolling, and viewport math.
//!
//! Blocks here are impl InputEditor: same type, same behavior.

use super::model::*;
use super::text::*;
use crate::console::command_intel::{diagnostic_cols_on_line, diagnostics_for};
use crate::console::input_bar::{
    build_highlighted_command, is_likely_command, style_runs_for_command,
};
use crate::console::input_editing::{
    line_end, line_start, matching_close_bracket, word_end, word_start,
};
use crate::console::input_layout::{
    caret_x_for_char_index, caret_x_in_layout, caret_x_plain, char_col_at_x,
    char_col_at_x_in_layout, char_index_at_click_plain, line_height_with_spacing,
    selection_cols_on_line, unwrapped_line_layout, visual_subline_layouts,
};
use crate::console::mention_popup::MentionEntry;
use crate::console::vim_mode::{VimContext, VimDispatch, VimEffect, VimMode, VimState};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;
use crate::workspace::action::WorkspaceAction;
use crate::workspace::editor_render::{
    self, EDITOR_BREAKPOINT_ZONE_WIDTH, EDITOR_CONTENT_PADDING_LEFT, EDITOR_FOLD_ZONE_WIDTH,
};
use dragent_document::{
    capabilities_for_text, DiffLineKind, DocumentCapabilities, DocumentDiff, GitDiffDisplayRow,
    TextStore,
};
use dragent_editor::{
    Breakpoint, BreakpointRegistry, DiagnosticSeverity, FoldIndex, FoldRegion,
    FoldState, Language, LineChangeKind, ResolvedDiagnostic,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use warpui::color::ColorU;
use warpui::elements::new_scrollable::{
    ClippedAxisConfiguration, DualAxisConfig, ScrollableAppearance, SingleAxisConfig,
};
use warpui::elements::{
    Align, ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, DispatchEventResult, Element, Empty, EventHandler, Expanded,
    Fill, Flex, MainAxisAlignment, MainAxisSize, NewScrollable, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Point, SavePosition, ScrollbarWidth, Stack, Text,
};
use warpui::fonts::{Cache as FontCache, FamilyId, Properties, Weight};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::keymap::Keystroke;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::{
    AfterLayoutContext, AppContext, Entity, EventContext, FocusHandle, LayoutContext, PaintContext,
    SizeConstraint, TypedActionView, View, ViewContext, ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::{Hoverable, MouseStateHandle, SELECTED_HIGHLIGHT_COLOR};
use warpui_core::event::DispatchedEvent;
use warpui_core::event::KeyState;
use warpui_core::event::ModifiersState;
use warpui_core::platform::keyboard::KeyCode;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::units::IntoPixels;

use super::InputEditor;

impl InputEditor {
    /// Scroll the ClippedScrollable so `cursor_row` is visible within the editor's max height.
    pub(crate) fn vertical_max_height(&self) -> f32 {
        match &self.mode {
            InputMode::MultiLine { max_height, .. } => *max_height as f32,
            _ => INPUT_MAX_HEIGHT,
        }
    }

    /// Standalone source editors keep a small tail so the final line can be
    /// moved away from the bottom edge. An editor embedded in the aggregate
    /// Git diff is already inside the diff's scroll surface, so that padding
    /// would become visible blank space between file cards.
    pub(crate) fn source_editor_bottom_padding(&self) -> f32 {
        if self.git_diff_projection.is_some() && self.external_horizontal_scroll_state.is_some() {
            0.0
        } else {
            SOURCE_EDITOR_BOTTOM_PADDING
        }
    }

    pub(crate) fn vertical_viewport_height(&self, laid_out_height: Option<f32>) -> f32 {
        let max_h = self.vertical_max_height();
        let lh = self.line_height();
        // The scroll handle records the actual clipped viewport.  A saved
        // element bound can describe the editor's larger laid-out canvas when
        // it is embedded in the document workspace; using that value makes a
        // search result look "already visible" even though it is below the
        // screen. Prefer the real clip, with bounds/configuration as fallbacks
        // before the first layout pass.
        let clipped_height = self.scroll_state.viewport_height();
        let h = (clipped_height.is_finite() && clipped_height > 0.0)
            .then_some(clipped_height)
            .or(laid_out_height)
            .filter(|h| h.is_finite() && *h > 0.0)
            .unwrap_or(max_h);
        h.min(max_h).max(lh)
    }

    pub(crate) fn visual_content_height(&self, rows: usize) -> f32 {
        rows.max(1) as f32 * self.line_height()
            + if self.is_source_editor() {
                self.source_editor_bottom_padding()
            } else {
                0.0
            }
    }

    /// Move the viewport while a selection is dragged against its edge. The
    /// pointer remains in screen coordinates; after this changes the scroll
    /// state, the normal visual-map hit test resolves the pointer again.
    pub(crate) fn auto_scroll_for_drag(&self, drag_pos: Vector2F, ctx: &ViewContext<Self>) {
        let Some(bounds) = ctx
            .element_position_by_id(&self.viewport_position_id())
            .or_else(|| ctx.element_position_by_id(&self.position_id()))
        else {
            return;
        };

        let rows = self.rows(self.layout_width.get(), ctx.font_cache()).len();
        let viewport_h = self.vertical_viewport_height(Some(bounds.height()));
        let max_scroll = (self.visual_content_height(rows) - viewport_h).max(0.0);
        let current = self
            .scroll_state
            .scroll_start()
            .as_f32()
            .clamp(0.0, max_scroll);
        let top = bounds.origin().y();
        let bottom = top + bounds.height();
        let edge = 28.0;
        let next = if drag_pos.y() < top + edge {
            current - (top + edge - drag_pos.y()).max(6.0)
        } else if drag_pos.y() > bottom - edge {
            current + (drag_pos.y() - (bottom - edge)).max(6.0)
        } else {
            current
        };
        let next = next.clamp(0.0, max_scroll);
        if (next - current).abs() > f32::EPSILON {
            self.scroll_state.scroll_to(next.into_pixels());
        }

        // Source editors deliberately keep long lines unwrapped and use a
        // separate horizontal viewport. During a drag, the pointer can leave
        // that viewport without producing a new character hit, so update the
        // horizontal scroll directly from the pointer position as well.
        if self.is_source_editor() {
            let viewport_width = self.source_horizontal_viewport_width(bounds.width());
            let horizontal_current = self
                .effective_horizontal_scroll_state()
                .scroll_start()
                .as_f32()
                .max(0.0);
            let content_left = bounds.origin().x()
                + if self.external_horizontal_scroll_state.is_some() {
                    horizontal_current
                } else {
                    0.0
                }
                + self.source_gutter_width();
            let content_right = content_left + EDITOR_CONTENT_PADDING_LEFT + viewport_width;
            let horizontal_content_width = self.source_content_width(ctx.font_cache());
            let horizontal_max = (horizontal_content_width - viewport_width).max(0.0);
            let horizontal_next = if drag_pos.x() < content_left + edge {
                horizontal_current - (content_left + edge - drag_pos.x()).max(6.0)
            } else if drag_pos.x() > content_right - edge {
                horizontal_current + (drag_pos.x() - (content_right - edge)).max(6.0)
            } else {
                horizontal_current
            }
            .clamp(0.0, horizontal_max);
            if (horizontal_next - horizontal_current).abs() > f32::EPSILON {
                self.effective_horizontal_scroll_state()
                    .scroll_to(horizontal_next.into_pixels());
            }
        }
    }

    pub(crate) fn clamped_vertical_scroll(&self, visual_line_count: usize, viewport_h: f32) -> f32 {
        let lh = self.line_height();
        let content_h = visual_line_count.max(1) as f32 * lh
            + if self.is_source_editor() {
                self.source_editor_bottom_padding()
            } else {
                0.0
            };
        let max_scroll = (content_h - viewport_h).max(0.0);
        let current = self
            .scroll_state
            .scroll_start()
            .as_f32()
            .clamp(0.0, max_scroll);
        if (current - self.scroll_state.scroll_start().as_f32()).abs() > f32::EPSILON {
            self.scroll_state.scroll_to(current.into_pixels());
        }
        current
    }

    pub(crate) fn scroll_cursor_into_view(
        &self,
        cursor_row: usize,
        visual_line_count: usize,
        viewport_h: f32,
    ) {
        let lh = self.line_height();
        let top = cursor_row as f32 * lh;
        let bottom = top + lh;
        let current = self.clamped_vertical_scroll(visual_line_count, viewport_h);
        let bottom_margin = if self.is_source_editor() {
            SOURCE_EDITOR_CURSOR_BOTTOM_MARGIN.min((viewport_h - lh).max(0.0))
        } else {
            0.0
        };
        let new_scroll = if top < current {
            top
        } else if bottom > current + viewport_h - bottom_margin {
            (bottom + bottom_margin - viewport_h).max(0.0)
        } else {
            return;
        };
        self.scroll_state.scroll_to(new_scroll.into_pixels());
    }

    /// Scroll to the caret's row.
    pub(crate) fn scroll_cursor_row_into_view(&self, ctx: &ViewContext<Self>) {
        let (row, total) = self.cursor_row(ctx);
        self.scroll_cursor_into_view(row, total, self.measured_viewport_height(ctx));
    }

    /// The caret's row among the rows on show, and how many there are.
    fn cursor_row(&self, ctx: &ViewContext<Self>) -> (usize, usize) {
        // A large file always shows its own lines, never a diff's.
        let projection = self
            .git_diff_projection
            .as_ref()
            .filter(|_| !self.document_capabilities.large_file);
        let projected = projection.and_then(|projection| {
            let source_line = self.source_line_of(self.cursor);
            projection.rows.iter().position(|row| {
                matches!(row, GitDiffDisplayRow::Current { line, .. } if *line == source_line)
            })
        });
        let shown = self.shown_rows(ctx.font_cache());
        (
            projected.unwrap_or_else(|| shown.row_at(self.cursor)),
            projection.map_or(shown.len(), |projection| projection.rows.len()),
        )
    }

    fn measured_viewport_height(&self, ctx: &ViewContext<Self>) -> f32 {
        let bounds_h = ctx
            .element_position_by_id(&self.viewport_position_id())
            .or_else(|| ctx.element_position_by_id(&self.position_id()))
            .map(|bounds| bounds.height());
        self.vertical_viewport_height(bounds_h)
    }

    pub(crate) fn source_cursor_is_visible(&self, ctx: &ViewContext<Self>) -> bool {
        let viewport_h = self.measured_viewport_height(ctx);
        let (row, total) = self.cursor_row(ctx);
        let scroll_top = self.clamped_vertical_scroll(total, viewport_h);
        visual_row_is_visible(row, scroll_top, viewport_h, self.line_height())
    }

    pub(crate) fn scroll_source_cursor_horizontally_into_view(&self, ctx: &ViewContext<Self>) {
        if !self.is_source_editor() {
            return;
        }
        let Some(bounds) = ctx
            .element_position_by_id(&self.viewport_position_id())
            .or_else(|| ctx.element_position_by_id(&self.position_id()))
        else {
            return;
        };
        let line = self.buffer.line_of_char(self.cursor);
        let text = self.source_line_text(line);
        let cursor_col = self
            .cursor
            .saturating_sub(self.buffer.line_start(line))
            .min(text.chars().count());
        let layout = self.source_line_layout(&text, ctx.font_cache());
        let cursor_x = caret_x_in_layout(&text, &layout, cursor_col);
        let viewport_width = self.source_horizontal_viewport_width(bounds.width());
        let current = self
            .effective_horizontal_scroll_state()
            .scroll_start()
            .as_f32()
            .max(0.0);
        let margin = 12.0;
        let next = if cursor_x < current + margin {
            (cursor_x - margin).max(0.0)
        } else if cursor_x > current + viewport_width - margin {
            cursor_x - viewport_width + margin
        } else {
            return;
        };
        let content_width = self.source_content_width(ctx.font_cache());
        let max_scroll = (content_width - viewport_width).max(0.0);
        self.effective_horizontal_scroll_state()
            .scroll_to(next.clamp(0.0, max_scroll).into_pixels());
    }

    pub(crate) fn scroll_horizontal_cursor_into_view(&self, app: &AppContext) {
        let display_owned;
        let display: &str = if self.secure {
            display_owned = self.display_text();
            &display_owned
        } else {
            &self.buffer
        };
        let cursor_x = self.caret_x_on_line(display, self.cursor, app, false);
        let mut width = self.scroll_state.viewport_width();
        if width <= 0.0 || width > 1000.0 {
            width = 200.0; // Sensible default sidebar width until bounds are laid out
        }
        let current = self.scroll_state.scroll_start().as_f32();

        let left_margin = 20.0f32.min(width * 0.1);
        // Right margin MUST equal the padding_right added to the content in render_plain_canvas
        // (currently 8px). If it were larger, scroll_to() would overshoot the max scroll that
        // ClippedScrollable::after_layout will clamp to, causing the cursor drawn in render()
        // to appear left of where the content actually ends up in paint().
        let right_margin = PLAIN_CANVAS_RIGHT_PADDING;

        let new_scroll = if cursor_x < current + left_margin {
            (cursor_x - left_margin).max(0.0)
        } else if cursor_x > current + width - right_margin {
            (cursor_x - width + right_margin).max(0.0)
        } else {
            return;
        };
        self.scroll_state.scroll_to(new_scroll.into_pixels());
    }
}
