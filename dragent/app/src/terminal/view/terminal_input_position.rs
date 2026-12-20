//! Terminal input position: where the input sits relative to the blocks.
//!
//! Three modes (see `TerminalInputPosition` in the persisted terminal
//! prefs): pin-to-bottom (the historical layout), start-at-top (the input
//! starts directly under the last block and is pushed down as blocks fill
//! the pane, then stays pinned at the bottom), and pin-to-top (input fixed
//! at the top, blocks newest-first below it).
//!
//! The pure functions here are the layout math shared by the render path,
//! the scroll actions, and the block-menu anchoring; the `TerminalView`
//! helpers resolve the effective mode (agent mode always pins to the bottom;
//! see `terminal_input_position_agent`) and the measured pane/input heights
//! the start-at-top sizing depends on. Unit tests at the bottom cover the
//! pure math for each mode.

use warpui::ViewContext;

use super::terminal_view::TerminalView;
use crate::console::editor_settings::TerminalInputPosition;
use crate::terminal::viewport::{waterfall_window_start_px, ScrollMode};

/// Height the output area takes in start-at-top mode: exactly the visible
/// content height, capped at what the pane can spare above the input
/// group. When the content fills the pane this is the full available
/// height and the input reaches the bottom; below that the input sits
/// directly under the content with empty pane underneath.
pub fn waterfall_output_height_px(content_height_px: f32, available_px: f32) -> f32 {
    content_height_px.clamp(0.0, available_px.max(0.0))
}

/// Offset of the input group's top edge from the pane top, given the
/// output area's available height (pane minus the input group) and the
/// visible content height inside that area.
pub fn input_top_offset_px(
    position: TerminalInputPosition,
    content_height_px: f32,
    available_output_px: f32,
) -> f32 {
    match position {
        TerminalInputPosition::PinToBottom => available_output_px,
        TerminalInputPosition::StartAtTop => {
            waterfall_output_height_px(content_height_px, available_output_px)
        }
        TerminalInputPosition::PinToTop => 0.0,
    }
}

/// Output height available above the input group.
pub fn available_output_height_px(pane_height_px: f32, input_group_height_px: f32) -> f32 {
    (pane_height_px - input_group_height_px).max(0.0)
}

/// In the inverted (pin-to-top) document, a block's visual top: the
/// heights of every block newer than it. Blocks keep their internal line
/// order, so only whole blocks mirror.
pub fn visual_top_of_block_px(total_px: f32, block_top_px: f32, block_height_px: f32) -> f32 {
    (total_px - block_top_px - block_height_px).max(0.0)
}

/// Chronological scroll offset that puts a block's header at the visual
/// viewport top in pin-to-top. Mirroring the document turns this into the
/// chronological "align block bottom with viewport bottom" offset.
pub fn chron_scroll_for_visual_block_top_px(
    block_top_px: f32,
    block_height_px: f32,
    viewport_height_px: f32,
) -> f32 {
    (block_top_px + block_height_px - viewport_height_px).max(0.0)
}

/// Chronological scroll offset that puts a block's bottom at the visual
/// viewport bottom in pin-to-top (the mirror of aligning its top
/// chronologically).
pub fn chron_scroll_for_visual_block_bottom_px(block_top_px: f32) -> f32 {
    block_top_px.max(0.0)
}

/// Viewport-relative Y of a block's top edge for menu anchoring.
/// `chron_scroll_top_px` is the effective chronological window top
/// (callers pass the waterfall-adjusted value in start-at-top).
pub fn block_anchored_y_px(
    position: TerminalInputPosition,
    block_top_px: f32,
    block_height_px: f32,
    total_px: f32,
    chron_scroll_top_px: f32,
    viewport_height_px: f32,
) -> f32 {
    match position {
        TerminalInputPosition::PinToTop => {
            let visual_top = visual_top_of_block_px(total_px, block_top_px, block_height_px);
            let visual_window_top =
                (total_px - viewport_height_px - chron_scroll_top_px).max(0.0);
            visual_top - visual_window_top
        }
        TerminalInputPosition::PinToBottom | TerminalInputPosition::StartAtTop => {
            block_top_px - chron_scroll_top_px
        }
    }
}

/// Scrollbar thumb start in the inverted document: storage is
/// chronological, so the visual offset mirrors around the scroll range.
pub fn adapter_visual_scroll_start_px(
    total_px: f32,
    viewport_height_px: f32,
    chron_scroll_top_px: f32,
) -> f32 {
    let max_scroll = (total_px - viewport_height_px).max(0.0);
    (max_scroll - chron_scroll_top_px).clamp(0.0, max_scroll)
}

/// Map a paint-space Y (clear gap collapsed out) back to chronological
/// model coordinates for the waterfall layout. Paint positions at or after
/// the gap's collapsed point belong `gap_height` further along in the
/// model, where the post-gap blocks live.
pub fn waterfall_model_y_for_paint_y(paint_y: f32, clear_gap: Option<(f32, f32)>) -> f32 {
    match clear_gap {
        Some((gap_top, gap_h)) if paint_y >= gap_top => paint_y + gap_h,
        _ => paint_y,
    }
}

/// Edge auto-scroll delta for drag selection, in chronological terms:
/// dragging below the viewport scrolls the visual document down, which in
/// pin-to-top means toward older blocks (chronological offset decreases).
pub fn drag_select_chron_delta_px(inverted: bool, visual_delta_px: f32) -> f32 {
    if inverted {
        -visual_delta_px
    } else {
        visual_delta_px
    }
}

impl TerminalView {
    /// The mode this pane actually lays out with: agent mode (the agent's
    /// input, its conversation, or a CLI agent shown as our chat) always pins
    /// to the bottom; otherwise the selected position. Alt-screen never
    /// reaches this layout at all.
    pub(crate) fn effective_input_position(&self) -> TerminalInputPosition {
        super::terminal_input_position_agent::effective_input_position(
            self.editor_settings.terminal.input_position,
            self.agent_input_mode_active(),
        )
    }

    pub(crate) fn input_position_is_pinned_to_top(&self) -> bool {
        self.effective_input_position()
            .is_pinned_to_top()
    }

    pub(crate) fn input_position_is_start_at_top(&self) -> bool {
        self.effective_input_position().is_start_at_top()
    }

    pub(crate) fn pane_save_position_id(&self) -> String {
        format!("terminal_pane_{}", self.pane_uuid)
    }

    pub(crate) fn input_group_save_position_id(&self) -> String {
        format!("terminal_input_group_{}", self.pane_uuid)
    }

    /// Start-at-top available output height (pane minus the input group),
    /// from saved-position rects when present, else from the last measured
    /// fields, else the standing output viewport height.
    pub(crate) fn waterfall_available_height(&self, ctx: &ViewContext<Self>) -> f32 {
        if let Some(available) = self.measured_available_from_rects(ctx) {
            return available;
        }
        if self.pane_height_px > 1.0 {
            return available_output_height_px(
                self.pane_height_px,
                self.input_group_height_px,
            );
        }
        self.output_viewport_height_px.max(1.0)
    }

    /// Cached-fields version for render paths (no `ViewContext` there to
    /// read saved positions from). Falls back to the standing output
    /// viewport height until the first geometry sync measures the pane.
    pub(crate) fn waterfall_available_height_cached(&self) -> f32 {
        if self.pane_height_px > 1.0 {
            available_output_height_px(self.pane_height_px, self.input_group_height_px)
        } else {
            self.output_viewport_height_px.max(1.0)
        }
    }

    fn measured_available_from_rects(&self, ctx: &ViewContext<Self>) -> Option<f32> {
        let pane = ctx.element_position_by_id(&self.pane_save_position_id())?;
        let group = ctx.element_position_by_id(&self.input_group_save_position_id())?;
        if pane.height() <= 1.0 {
            return None;
        }
        Some(available_output_height_px(
            pane.height(),
            group.height(),
        ))
    }

    /// Refresh the measured pane/input-group heights from saved-position
    /// rects. Returns the resulting available output height when both
    /// rects were present.
    pub(crate) fn measure_pane_and_input_group(
        &mut self,
        ctx: &ViewContext<Self>,
    ) -> Option<f32> {
        let pane = ctx.element_position_by_id(&self.pane_save_position_id())?;
        let group = ctx.element_position_by_id(&self.input_group_save_position_id())?;
        if pane.height() > 1.0 {
            self.pane_height_px = pane.height();
        }
        // Record even a zero height: mid-command the input collapses to
        // nothing and the available height really does grow by that much.
        self.input_group_height_px = group.height();
        Some(available_output_height_px(
            self.pane_height_px,
            self.input_group_height_px,
        ))
    }

    /// Chronological window top for the block list as the current mode
    /// paints it: the stored scroll position normally, but in
    /// start-at-top with an active clear gap, anchored at the gap top
    /// when following (see `waterfall_window_start_px`).
    pub(crate) fn effective_chron_scroll_top(
        &self,
        total_px: f32,
        viewport_height_px: f32,
    ) -> f32 {
        let scroll = *self.block_scroll_pos.lock().unwrap();
        if self.input_position_is_start_at_top() {
            waterfall_window_start_px(
                scroll,
                total_px,
                viewport_height_px,
                self.block_height_index.viewport_clear_gap(),
            )
        } else {
            scroll.scroll_top_px(total_px, viewport_height_px)
        }
    }

    /// Whether the block list is following the newest output in the
    /// current mode. Chronological follow-bottom is the newest in every
    /// mode (pin-to-top's visual top), so this is mode-independent.
    pub(crate) fn is_following_newest_output(&self) -> bool {
        matches!(
            self.block_scroll_pos.lock().unwrap().mode,
            ScrollMode::FollowBottom
        )
    }
}

/// Whether the up-arrow history popover hangs below the input rather than
/// over the output above it. Pin-to-top always opens downward (the output
/// is below the input there); pin-to-bottom always opens upward. Start-at-
/// top measures: while the output above is too short to hold the popover,
/// it opens into the larger free space under the input, so it never covers
/// the input itself.
pub fn history_popover_opens_below(
    position: TerminalInputPosition,
    space_above_px: f32,
    space_below_px: f32,
    popover_height_px: f32,
) -> bool {
    match position {
        TerminalInputPosition::PinToBottom => false,
        TerminalInputPosition::PinToTop => true,
        TerminalInputPosition::StartAtTop => {
            space_above_px < popover_height_px && space_below_px > space_above_px
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTTOM: TerminalInputPosition = TerminalInputPosition::PinToBottom;
    const TOP_START: TerminalInputPosition = TerminalInputPosition::StartAtTop;
    const PIN_TOP: TerminalInputPosition = TerminalInputPosition::PinToTop;

    #[test]
    fn waterfall_output_height_caps_at_available() {
        assert_eq!(waterfall_output_height_px(120.0, 400.0), 120.0);
        assert_eq!(waterfall_output_height_px(400.0, 400.0), 400.0);
        assert_eq!(waterfall_output_height_px(900.0, 400.0), 400.0);
        assert_eq!(waterfall_output_height_px(0.0, 400.0), 0.0);
    }

    #[test]
    fn input_top_per_mode() {
        // Pin to bottom: always at the available bottom, whatever fits.
        assert_eq!(input_top_offset_px(BOTTOM, 0.0, 400.0), 400.0);
        assert_eq!(input_top_offset_px(BOTTOM, 120.0, 400.0), 400.0);
        assert_eq!(input_top_offset_px(BOTTOM, 900.0, 400.0), 400.0);
        // Start at top: under the content, moving down as it grows, then
        // pinned at the bottom once the pane is full.
        assert_eq!(input_top_offset_px(TOP_START, 0.0, 400.0), 0.0);
        assert_eq!(input_top_offset_px(TOP_START, 120.0, 400.0), 120.0);
        assert_eq!(input_top_offset_px(TOP_START, 400.0, 400.0), 400.0);
        assert_eq!(input_top_offset_px(TOP_START, 900.0, 400.0), 400.0);
        // Pin to top: always at the pane top.
        assert_eq!(input_top_offset_px(PIN_TOP, 0.0, 400.0), 0.0);
        assert_eq!(input_top_offset_px(PIN_TOP, 900.0, 400.0), 0.0);
    }

    #[test]
    fn available_output_height_subtracts_input_group() {
        assert_eq!(available_output_height_px(600.0, 80.0), 520.0);
        assert_eq!(available_output_height_px(80.0, 80.0), 0.0);
        assert_eq!(available_output_height_px(50.0, 80.0), 0.0);
    }

    /// The full start-at-top contract: the input starts at the pane top and
    /// moves down one-for-one with the output until it reaches the bottom,
    /// where it stays.
    #[test]
    fn start_at_top_input_walks_from_top_to_bottom() {
        let available = available_output_height_px(600.0, 80.0);
        assert_eq!(available, 520.0);

        // Brand-new tab: no output yet → input at the very top.
        assert_eq!(input_top_offset_px(TOP_START, 0.0, available), 0.0);

        // Output grows: the input is pushed down by exactly that much.
        assert_eq!(input_top_offset_px(TOP_START, 14.0, available), 14.0);
        assert_eq!(input_top_offset_px(TOP_START, 260.0, available), 260.0);
        assert_eq!(
            input_top_offset_px(TOP_START, available - 1.0, available),
            available - 1.0
        );

        // Content fills (and then overflows) the pane: pinned at the
        // normal bottom position from then on.
        assert_eq!(input_top_offset_px(TOP_START, available, available), available);
        assert_eq!(input_top_offset_px(TOP_START, 5_000.0, available), available);

        // `clear` empties the document again → back to the top.
        assert_eq!(input_top_offset_px(TOP_START, 0.0, available), 0.0);
    }

    #[test]
    fn start_at_top_restored_content_and_resize() {
        let available = available_output_height_px(600.0, 80.0);

        // A restored session with more history than fits is bottom-pinned
        // (newest output visible); a short one sits under its content.
        assert_eq!(input_top_offset_px(TOP_START, 2_000.0, available), available);
        assert_eq!(input_top_offset_px(TOP_START, 300.0, available), 300.0);

        // Resizing taller: content that now fits moves the input back up
        // under it instead of leaving it at the new bottom.
        let taller = available_output_height_px(900.0, 80.0);
        assert_eq!(input_top_offset_px(TOP_START, 500.0, taller), 500.0);
        // Resizing shorter than the content pins it to the new bottom.
        let shorter = available_output_height_px(300.0, 80.0);
        assert_eq!(input_top_offset_px(TOP_START, 500.0, shorter), shorter);
    }

    #[test]
    fn inverted_block_visual_tops_mirror_chronology() {
        // Chronology: B1[0,100) B2[100,300) B3[300,450), total 450.
        assert_eq!(visual_top_of_block_px(450.0, 0.0, 100.0), 350.0);
        assert_eq!(visual_top_of_block_px(450.0, 100.0, 200.0), 150.0);
        assert_eq!(visual_top_of_block_px(450.0, 300.0, 150.0), 0.0);
    }

    #[test]
    fn inverted_scroll_to_block_swaps_top_and_bottom() {
        // Chronological offsets for B2 (top 100, height 200) in a 250px
        // viewport: visual-top alignment aligns the chron bottom.
        assert_eq!(
            chron_scroll_for_visual_block_top_px(100.0, 200.0, 250.0),
            50.0
        );
        assert_eq!(chron_scroll_for_visual_block_bottom_px(100.0), 100.0);
        // The nearest block is already at the visual top when following:
        // B3 visual-top offset clamps at 0 rather than going negative.
        assert_eq!(
            chron_scroll_for_visual_block_top_px(300.0, 150.0, 250.0),
            200.0
        );
        assert_eq!(chron_scroll_for_visual_block_top_px(0.0, 100.0, 250.0), 0.0);
    }

    #[test]
    fn block_anchor_y_per_mode() {
        // Chronological modes: header relative to the window top.
        assert_eq!(
            block_anchored_y_px(BOTTOM, 300.0, 150.0, 450.0, 200.0, 250.0),
            100.0
        );
        assert_eq!(
            block_anchored_y_px(TOP_START, 300.0, 150.0, 450.0, 200.0, 250.0),
            100.0
        );
        // Pin-to-top following newest (chron_top = max = 200): the newest
        // block's header is at the visual top.
        assert_eq!(
            block_anchored_y_px(PIN_TOP, 300.0, 150.0, 450.0, 200.0, 250.0),
            0.0
        );
        // Scrolled to the oldest blocks (chron_top = 0, visual window
        // [200,450]): B2's visual interval is [150,350], so its header
        // sits 50px above the window top.
        assert_eq!(
            block_anchored_y_px(PIN_TOP, 100.0, 200.0, 450.0, 0.0, 250.0),
            -50.0
        );
        // Content shorter than the pane: top-aligned, window top is 0.
        assert_eq!(
            block_anchored_y_px(PIN_TOP, 0.0, 100.0, 180.0, 0.0, 250.0),
            80.0
        );
    }

    #[test]
    fn adapter_visual_start_mirrors_chronology() {
        // Total 500, viewport 200: chron max 300.
        assert_eq!(adapter_visual_scroll_start_px(500.0, 200.0, 300.0), 0.0);
        assert_eq!(adapter_visual_scroll_start_px(500.0, 200.0, 0.0), 300.0);
        assert_eq!(adapter_visual_scroll_start_px(500.0, 200.0, 120.0), 180.0);
        // Content fits: no scroll range either way.
        assert_eq!(adapter_visual_scroll_start_px(150.0, 200.0, 0.0), 0.0);
    }

    #[test]
    fn waterfall_paint_y_skips_the_collapsed_gap() {
        // Gap at model [500, 800); paint collapses it to the point 500.
        let gap = Some((500.0, 300.0));
        assert_eq!(waterfall_model_y_for_paint_y(120.0, gap), 120.0);
        assert_eq!(waterfall_model_y_for_paint_y(499.0, gap), 499.0);
        assert_eq!(waterfall_model_y_for_paint_y(500.0, gap), 800.0);
        assert_eq!(waterfall_model_y_for_paint_y(560.0, gap), 860.0);
        assert_eq!(waterfall_model_y_for_paint_y(560.0, None), 560.0);
    }

    #[test]
    fn drag_select_delta_flips_when_inverted() {
        assert_eq!(drag_select_chron_delta_px(false, 24.0), 24.0);
        assert_eq!(drag_select_chron_delta_px(false, -24.0), -24.0);
        assert_eq!(drag_select_chron_delta_px(true, 24.0), -24.0);
        assert_eq!(drag_select_chron_delta_px(true, -24.0), 24.0);
    }

    #[test]
    fn history_popover_never_covers_the_input() {
        use super::history_popover_opens_below as below;
        let (top, bottom) = (TerminalInputPosition::PinToTop, TerminalInputPosition::PinToBottom);
        let start = TerminalInputPosition::StartAtTop;
        assert!(!below(bottom, 0.0, 500.0, 200.0));
        assert!(below(top, 500.0, 0.0, 200.0));
        // Fresh tab: no output above, the whole pane below.
        assert!(below(start, 0.0, 600.0, 200.0));
        // One short command above: still not enough room.
        assert!(below(start, 60.0, 540.0, 200.0));
        // Enough output above: opens upward as usual.
        assert!(!below(start, 240.0, 360.0, 200.0));
        // Output filled the pane: nothing below, stays upward.
        assert!(!below(start, 120.0, 0.0, 200.0));
    }
}
