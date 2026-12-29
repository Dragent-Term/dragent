//! Mouse/keyboard editing gestures: clicks, drag, undo, tab.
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
    Breakpoint, BreakpointRegistry, DiagnosticSeverity, FoldIndex, FoldRegion, FoldState, Language, LineChangeKind, ResolvedDiagnostic,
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

/// Steps back an editor remembers; the oldest go first past this.
const UNDO_STEPS_KEPT: usize = 10_000;

impl InputEditor {
    pub(crate) fn handle_cursor_up(&mut self, ctx: &mut ViewContext<Self>) {
        self.move_cursor_a_row(false, ctx);
    }

    pub(crate) fn handle_cursor_down(&mut self, ctx: &mut ViewContext<Self>) {
        self.move_cursor_a_row(true, ctx);
    }

    /// Move the caret to the row above or below, keeping its place across.
    fn move_cursor_a_row(&mut self, down: bool, ctx: &mut ViewContext<Self>) {
        let rows = self.shown_rows(ctx.font_cache());
        let at = rows.row_at(self.cursor);
        let target = if down { Some(at + 1) } else { at.checked_sub(1) };
        let (Some(from), Some(to)) = (rows.get(at), target.and_then(|row| rows.get(row))) else {
            return;
        };
        let col_in_row = self
            .cursor
            .saturating_sub(from.start)
            .min(from.text.chars().count());
        let target_col = if self.formats() {
            let fonts = ctx.font_cache();
            let x = caret_x_in_layout(
                &from.text,
                &self.formatted_layout(&from.text, from.start, fonts),
                col_in_row,
            );
            char_col_at_x_in_layout(
                &to.text,
                &self.formatted_layout(&to.text, to.start, fonts),
                x,
            )
        } else {
            let cursor_x = caret_x_for_char_index(
                &from.text,
                col_in_row,
                self.ui_font,
                self.font_size(),
                &self.theme,
                ctx,
            );
            char_col_at_x(
                &to.text,
                cursor_x,
                self.ui_font,
                self.font_size(),
                ctx.font_cache(),
            )
        };
        self.cursor = self.clamp_off_chip_nearest(to.start + target_col);
        self.clear_selection();
        self.cursor_visible.set(true);
        self.scroll_cursor_row_into_view(ctx);
        ctx.notify();
    }

    pub(crate) fn word_range_at(&self, char_idx: usize) -> (usize, usize) {
        let settings = crate::console::editor_settings::EditorSettings::global();
        let separators = settings.terminal.extra_word_separators().unwrap_or("");
        super::words::word_range(&self.buffer, char_idx, separators)
    }

    /// Snapshot the current buffer+cursor before a mutation.
    /// Every call pushes an independent entry — undo is character-by-character.
    pub(crate) fn snapshot_undo(&mut self) {
        // A snapshot shares every piece of the text the edit leaves alone, so
        // one per keystroke costs a few kilobytes however long the file is.
        if self.undo_stack.len() >= UNDO_STEPS_KEPT {
            self.undo_stack.drain(..UNDO_STEPS_KEPT / 10);
        }
        self.undo_stack
            .push((self.buffer.snapshot(), self.cursor, self.chip_spans.clone()));
        self.redo_stack.clear();
    }

    pub(crate) fn handle_undo(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some((buf, cur, chips)) = self.undo_stack.pop() {
            self.redo_stack
                .push((self.buffer.snapshot(), self.cursor, self.chip_spans.clone()));
            self.buffer = buf;
            self.invalidate_buffer_content();
            self.cursor = cur;
            self.chip_spans = chips;
            self.clear_selection();
            self.notify_changed(ctx);
        }
    }

    pub(crate) fn handle_redo(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some((buf, cur, chips)) = self.redo_stack.pop() {
            self.undo_stack
                .push((self.buffer.snapshot(), self.cursor, self.chip_spans.clone()));
            self.buffer = buf;
            self.invalidate_buffer_content();
            self.cursor = cur;
            self.chip_spans = chips;
            self.clear_selection();
            self.notify_changed(ctx);
        }
    }

    pub(crate) fn notify_changed(&mut self, ctx: &mut ViewContext<Self>) {
        self.cursor_visible.set(true);
        self.schedule_cursor_blink(ctx);
        self.publish_buffer_change(true, ctx);
        self.schedule_fold_refresh(ctx);
        ctx.notify();
    }

    pub(crate) fn handle_double_click_at(
        &mut self,
        click_pos: Vector2F,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.focus_self();
        self.follow_bottom.set(false);
        if let Some(char_idx) = self.char_index_at_position(click_pos, ctx) {
            let (start, end) = self.word_range_at(char_idx);
            self.selection_anchor = Some(start);
            self.drag_anchor = None;
            self.cursor = end;
            self.cursor_visible.set(true);
            self.schedule_cursor_blink(ctx);
            ctx.notify();
        }
    }

    pub(crate) fn handle_triple_click_at(
        &mut self,
        click_pos: Vector2F,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.focus_self();
        self.follow_bottom.set(false);
        // Resolve the character under the click, then expand to the enclosing logical line.
        let click_char = self
            .char_index_at_position(click_pos, ctx)
            .unwrap_or(self.cursor);
        let line = self.buffer.line_range_at(click_char);
        self.selection_anchor = Some(line.start);
        self.cursor = line.end;
        self.drag_anchor = None;
        self.cursor_visible.set(true);
        self.schedule_cursor_blink(ctx);
        ctx.notify();
    }

    pub(crate) fn handle_click_at(&mut self, click_pos: Vector2F, ctx: &mut ViewContext<Self>) {
        ctx.focus_self();
        self.follow_bottom.set(false);
        if let Some(char_idx) = self.char_index_at_position(click_pos, ctx) {
            let char_idx = self.clamp_off_chip_nearest(char_idx);
            if self.definition_hover_enabled() {
                // Prefer the already-resolved hover target, but do not make
                // navigation depend on an LSP response winning a race with
                // the click. A slow or missed hover event must still follow
                // the same semantic Go-to-Definition command on mouse-up;
                // an unresolvable token simply produces the normal LSP
                // "no definition" result and never navigates by text search.
                let hovered_symbol = self.definition_hover.as_ref().filter(|hover| {
                    char_idx >= hover.symbol_range.start && char_idx < hover.symbol_range.end
                });
                if let Some(symbol_range) = hovered_symbol
                    .map(|hover| hover.symbol_range.clone())
                    .or_else(|| self.string_link_range_at(char_idx))
                    .or_else(|| self.identifier_range_at(char_idx))
                {
                    log::info!(
                        "[definition-link] modifier-click candidate anchor={} range={:?} resolved_hover={}",
                        char_idx,
                        symbol_range,
                        hovered_symbol.is_some(),
                    );
                    self.definition_click_candidate = Some(DefinitionClickCandidate {
                        request_id: hovered_symbol.map_or(0, |hover| hover.request_id),
                        symbol_range,
                        anchor: char_idx,
                    });
                    return;
                }
            }
            self.selection_anchor = None;
            self.drag_anchor = Some(char_idx);
            self.cursor = char_idx;
            self.cursor_visible.set(true);
            self.schedule_cursor_blink(ctx);
            if self.mode == InputMode::TerminalCommand {
                ctx.emit(InputEditorEvent::Clicked(click_pos));
                ctx.emit(InputEditorEvent::Changed {
                    text: self.buffer.clone(),
                    cursor: self.cursor,
                });
            }
            if self.is_agent_mode || self.mention_sources {
                self.refresh_mention_state(ctx);
            }
            ctx.notify();
        } else {
            ctx.notify();
        }
    }

    pub(crate) fn handle_drag_at(&mut self, drag_pos: Vector2F, ctx: &mut ViewContext<Self>) {
        if let Some(from) = self.diff_comment_drag {
            if let Some(to) = self.diff_comment_line_at(drag_pos, ctx) {
                self.show_commented_lines(from.0, to.0);
            }
            ctx.notify();
            return;
        }
        if let Some(candidate) = self.definition_click_candidate.take() {
            // A completed click navigates; movement becomes an ordinary text
            // selection and must never trigger definition navigation.
            self.drag_anchor = Some(candidate.anchor);
            self.selection_anchor = None;
        }
        self.follow_bottom.set(false);
        self.auto_scroll_for_drag(drag_pos, ctx);
        if let Some(char_idx) = self.char_index_at_position(drag_pos, ctx) {
            self.cursor = self.clamp_off_chip_nearest(char_idx);
            self.cursor_visible.set(true);
            if self.is_agent_mode || self.mention_sources {
                self.refresh_mention_state(ctx);
            }
            ctx.notify();
        }
    }

    pub(crate) fn handle_release_at(&mut self, release_pos: Vector2F, ctx: &mut ViewContext<Self>) {
        if let Some((start, start_deleted)) = self.diff_comment_drag.take() {
            let (end, end_deleted) = self
                .diff_comment_line_at(release_pos, ctx)
                .unwrap_or((start, start_deleted));
            ctx.emit(InputEditorEvent::DiffCommentSelection {
                start,
                end,
                start_deleted,
                end_deleted,
            });
            ctx.notify();
            return;
        }
        if let Some(candidate) = self.definition_click_candidate.take() {
            let release_index = self.char_index_at_position(release_pos, ctx);
            if self.definition_modifier_held
                && release_index.is_some_and(|index| {
                    index >= candidate.symbol_range.start && index < candidate.symbol_range.end
                })
            {
                log::info!(
                    "[definition-link] valid link clicked id={} anchor={}",
                    candidate.request_id,
                    candidate.anchor
                );
                ctx.emit(InputEditorEvent::DefinitionHoverClicked {
                    request_id: candidate.request_id,
                    cursor: candidate.anchor,
                });
                self.definition_hover = None;
                ctx.notify();
                return;
            }
            log::info!(
                "[definition-link] click released but not a link navigation (modifier={} within={:?})",
                self.definition_modifier_held,
                release_index,
            );
        }
        if let Some(anchor) = self.drag_anchor.take() {
            // Drag release — resolve final cursor position then commit selection.
            if let Some(char_idx) = self.char_index_at_position(release_pos, ctx) {
                self.cursor = self.clamp_off_chip_nearest(char_idx);
            }
            if anchor != self.cursor {
                self.selection_anchor = Some(anchor);
            } else {
                self.selection_anchor = None;
            }
            if self.is_agent_mode || self.mention_sources {
                self.refresh_mention_state(ctx);
            }
        }
        // Double/triple-click: drag_anchor is None, so we leave cursor and
        // selection_anchor exactly where the multi-click handler placed them.
        ctx.notify();
    }
}
