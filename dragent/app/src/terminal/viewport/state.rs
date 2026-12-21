//! Viewport layer: resolves which block-list entries are visible given a
//! `ScrollPosition` and a `BlockHeightIndex`.
//!
//! Intentionally pure (no warpui/UI dependencies) so it can be unit-tested
//! without a window.

use crate::terminal::model::block_height_tree::{
    BlockHeightIndex, BlockListEntry, ChronologicalEntryData, BLOCK_BOTTOM_PADDING_PX,
    BLOCK_HEADER_HEIGHT_PX,
};

pub const SCROLL_BOTTOM_EPSILON_PX: f32 = 2.0;

/// Whether the content actually overflows the viewport, so scrolling (and the
/// mouse wheel) has somewhere to go. Below this the wheel is a no-op that
/// would still flip the scroll position out of follow-bottom, which stops new
/// output from being followed.
pub fn has_scroll_range(total_height_px: f32, viewport_height_px: f32) -> bool {
    total_height_px - viewport_height_px > SCROLL_BOTTOM_EPSILON_PX
}

pub fn is_block_list_virtualization_enabled() -> bool {
    std::env::var("DRAGENT_BLOCK_LIST_VIRTUALIZED")
        .ok()
        .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
        .unwrap_or(true)
}

// ─────────────────────────────────────────────────────────────────────────────
// Scroll position
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Copy, PartialEq)]
pub struct ContentOffsetPx(pub f32);

#[derive(Clone, Debug, Copy, PartialEq)]
pub enum ScrollMode {
    /// Viewport follows the bottom of the content as it grows.
    FollowBottom,
    /// User has scrolled up; stay at this fixed offset from content top.
    Fixed { offset_from_top: ContentOffsetPx },
}

#[derive(Clone, Debug, Copy, PartialEq)]
pub struct ScrollPosition {
    pub mode: ScrollMode,
}

impl ScrollPosition {
    pub fn follow_bottom() -> Self {
        Self {
            mode: ScrollMode::FollowBottom,
        }
    }

    pub fn fixed(offset_px: f32) -> Self {
        Self {
            mode: ScrollMode::Fixed {
                offset_from_top: ContentOffsetPx(offset_px),
            },
        }
    }

    pub fn scroll_top_px(&self, total_height_px: f32, viewport_height_px: f32) -> f32 {
        let max = (total_height_px - viewport_height_px).max(0.0);
        match self.mode {
            ScrollMode::FollowBottom => max,
            ScrollMode::Fixed {
                offset_from_top: ContentOffsetPx(off),
            } => off.min(max),
        }
    }

    pub fn pin_to_bottom(self) -> Self {
        Self {
            mode: ScrollMode::FollowBottom,
        }
    }

    /// Scroll by `delta_px` (positive = scroll down, negative = scroll up).
    pub fn scroll_by(self, delta_px: f32, total_height_px: f32, viewport_height_px: f32) -> Self {
        let max = (total_height_px - viewport_height_px).max(0.0);
        let current = self.scroll_top_px(total_height_px, viewport_height_px);
        let new_off = (current + delta_px).clamp(0.0, max);
        if new_off >= max - SCROLL_BOTTOM_EPSILON_PX {
            Self::follow_bottom()
        } else {
            Self::fixed(new_off)
        }
    }
}

impl Default for ScrollPosition {
    fn default() -> Self {
        Self::follow_bottom()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Visible entries
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct VisibleEntry {
    pub tree_index: usize,
    pub kind: VisibleEntryKind,
    /// Y of this entry's top relative to the viewport origin (may be negative
    /// if the entry is partially scrolled off the top).
    pub y_offset_in_viewport: f32,
    pub height_px: f32,
    /// Pixels of this entry's top scrolled above the viewport.
    pub partial_offset_px: f32,
}

impl VisibleEntry {
    /// The block header has scrolled past the viewport top → show sticky header.
    pub fn header_scrolled_off(&self) -> bool {
        matches!(self.kind, VisibleEntryKind::Block { .. })
            && self.partial_offset_px > BLOCK_HEADER_HEIGHT_PX
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VisibleEntryKind {
    Block { block_id: usize },
    AgentBlock { agent_block_id: usize },
    Bootstrap,
    ViewportClearGap,
    LivePrompt,
}

// ─────────────────────────────────────────────────────────────────────────────
// ViewportState
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
pub struct ViewportState {
    pub visible_entries: Vec<VisibleEntry>,
    pub scroll_offset_px: f32,
    pub max_scroll_offset_px: f32,
    pub is_at_bottom: bool,
    /// Paint height of the visible window's content (`sum(visible heights)
    /// - first_partial`), clamped to the viewport height. The start-at-top
    /// layout sizes its output area from this: it is the content bottom
    /// relative to the window top, with any collapsed clear gap excluded.
    pub visible_content_height_px: f32,
}

fn visible_kind(ie: &crate::terminal::model::block_height_tree::IndexedEntry) -> VisibleEntryKind {
    match &ie.entry {
        BlockListEntry::Block { block_id, .. } => VisibleEntryKind::Block {
            block_id: *block_id,
        },
        BlockListEntry::AgentBlock { agent_block_id, .. } => VisibleEntryKind::AgentBlock {
            agent_block_id: *agent_block_id,
        },
        BlockListEntry::Bootstrap { .. } => VisibleEntryKind::Bootstrap,
        BlockListEntry::ViewportClearGap { .. } => VisibleEntryKind::ViewportClearGap,
        BlockListEntry::LivePrompt { .. } => VisibleEntryKind::LivePrompt,
    }
}

/// Chronological scroll-top for the start-at-top (waterfall) window.
///
/// Without a clear gap this is the stored position unchanged. With a gap,
/// following the newest output anchors at the gap's top (the newest
/// post-clear content then paints at the window top and the input sits
/// directly under it), and a fixed position may not scroll past the gap
/// top — mirroring the reference layout where the gap sits below the input
/// in the view while remaining between the pre- and post-clear blocks in
/// the document.
pub fn waterfall_window_start_px(
    scroll: ScrollPosition,
    total_px: f32,
    viewport_height_px: f32,
    clear_gap: Option<(f32, f32)>,
) -> f32 {
    let chron_top = scroll.scroll_top_px(total_px, viewport_height_px);
    match (clear_gap, scroll.mode) {
        (Some((gap_top, _)), ScrollMode::FollowBottom) => gap_top,
        (Some((gap_top, _)), ScrollMode::Fixed { .. }) => chron_top.min(gap_top),
        (None, _) => chron_top,
    }
}

impl ViewportState {
    pub fn compute(
        index: &BlockHeightIndex,
        scroll: ScrollPosition,
        viewport_height_px: f32,
    ) -> Self {
        let total = index.total_height_px();
        let max_scroll = (total - viewport_height_px).max(0.0);
        let scroll_top = scroll.scroll_top_px(total, viewport_height_px);
        let is_at_bottom = scroll_top >= max_scroll - SCROLL_BOTTOM_EPSILON_PX;

        let (query_top, query_height) = if is_block_list_virtualization_enabled() {
            (scroll_top, viewport_height_px)
        } else {
            (0.0, total)
        };
        let indexed = index.visible_entries(query_top, query_height);

        let visible_entries = indexed
            .into_iter()
            .map(|ie| {
                let kind = match &ie.entry {
                    BlockListEntry::Block { block_id, .. } => VisibleEntryKind::Block {
                        block_id: *block_id,
                    },
                    BlockListEntry::AgentBlock { agent_block_id, .. } => {
                        VisibleEntryKind::AgentBlock {
                            agent_block_id: *agent_block_id,
                        }
                    }
                    BlockListEntry::Bootstrap { .. } => VisibleEntryKind::Bootstrap,
                    BlockListEntry::ViewportClearGap { .. } => VisibleEntryKind::ViewportClearGap,
                    BlockListEntry::LivePrompt { .. } => VisibleEntryKind::LivePrompt,
                };
                VisibleEntry {
                    tree_index: ie.tree_index,
                    kind,
                    y_offset_in_viewport: ie.content_top_px - scroll_top,
                    height_px: ie.entry.height_px(),
                    partial_offset_px: ie.partial_offset_px,
                }
            })
            .collect();

        let visible_content_height_px =
            (total - scroll_top).clamp(0.0, viewport_height_px.max(0.0));
        Self {
            visible_entries,
            scroll_offset_px: scroll_top,
            max_scroll_offset_px: max_scroll,
            is_at_bottom,
            visible_content_height_px,
        }
    }

    /// Start-at-top (waterfall) window.
    ///
    /// Same chronological scroll storage as [`Self::compute`], but the clear
    /// gap (when present) is collapsed out of the painted document: the
    /// window starts at the gap top when following, post-gap blocks paint
    /// from the window top, and `visible_content_height_px` measures the
    /// painted content below the window top — the height the output area
    /// takes before the input, which then sits directly under it until the
    /// content fills the pane.
    pub fn compute_waterfall(
        index: &BlockHeightIndex,
        scroll: ScrollPosition,
        viewport_height_px: f32,
    ) -> Self {
        let total = index.total_height_px();
        let max_scroll = (total - viewport_height_px).max(0.0);
        let gap = index.viewport_clear_gap();
        let window_start = waterfall_window_start_px(scroll, total, viewport_height_px, gap);
        let is_at_bottom = matches!(scroll.mode, ScrollMode::FollowBottom)
            || window_start >= max_scroll - SCROLL_BOTTOM_EPSILON_PX;
        let max_scroll_offset_px = match gap {
            Some((gap_top, _)) => gap_top,
            None => max_scroll,
        };

        // Paint coordinates exclude the gap: a point at model offset `x`
        // sits at `x - (gap overlap before x)` in paint space.
        let paint_top = |model_y: f32| -> f32 {
            match gap {
                Some((gap_top, gap_h)) if model_y > gap_top => {
                    model_y - (model_y - gap_top).min(gap_h)
                }
                _ => model_y,
            }
        };
        let paint_window_top = paint_top(window_start);

        let virtualized = is_block_list_virtualization_enabled();
        let indexed = if virtualized {
            index.visible_entries(window_start, viewport_height_px)
        } else {
            index.visible_entries(0.0, f32::INFINITY)
        };
        let paint_entries: Vec<_> = indexed
            .into_iter()
            .filter(|ie| !matches!(ie.entry, BlockListEntry::ViewportClearGap { .. }))
            .collect();

        // Offset of the window top inside the first painted entry, in paint
        // space. When the window starts inside (or at the top of) the gap,
        // the first post-gap entry paints at the window top: partial 0.
        let first_partial_px = paint_entries.first().map_or(0.0, |ie| {
            paint_top(window_start) - paint_top(ie.content_top_px)
        });

        let mut cumulative = 0.0f32;
        let mut visible_entries: Vec<VisibleEntry> = Vec::with_capacity(paint_entries.len());
        for (i, ie) in paint_entries.iter().enumerate() {
            let partial = if i == 0 {
                if virtualized {
                    first_partial_px
                } else {
                    paint_window_top
                }
            } else {
                0.0
            };
            visible_entries.push(VisibleEntry {
                tree_index: ie.tree_index,
                kind: visible_kind(ie),
                y_offset_in_viewport: cumulative - first_partial_px,
                height_px: ie.entry.height_px(),
                partial_offset_px: partial,
            });
            cumulative += ie.entry.height_px();
        }

        let visible_content_height_px =
            (cumulative - first_partial_px).clamp(0.0, viewport_height_px.max(0.0));

        Self {
            visible_entries,
            scroll_offset_px: paint_window_top,
            max_scroll_offset_px,
            is_at_bottom,
            visible_content_height_px,
        }
    }

    /// Pin-to-top (inverted) window: blocks listed newest-first.
    ///
    /// The painted document is the chronological entry list reversed
    /// (each block keeping its internal line order), and the window is
    /// taken in that visual document: storage stays chronological —
    /// `FollowBottom` maps to visual offset 0, the newest output at the
    /// visual top — while a fixed chronological offset mirrors to
    /// `total - viewport - offset` visually. Visual entry intervals are
    /// the mirror of chronological ones, so the entries intersecting the
    /// visual window are exactly the chronological entries intersecting
    /// the mirrored interval, which is what gets queried.
    pub fn compute_inverted(
        index: &BlockHeightIndex,
        scroll: ScrollPosition,
        viewport_height_px: f32,
    ) -> Self {
        let total = index.total_height_px();
        let max_scroll = (total - viewport_height_px).max(0.0);
        let chron_top = scroll.scroll_top_px(total, viewport_height_px);
        let is_at_bottom = chron_top >= max_scroll - SCROLL_BOTTOM_EPSILON_PX;
        let visual_top = (max_scroll - chron_top).clamp(0.0, max_scroll);

        let virtualized = is_block_list_virtualization_enabled();
        let indexed = if virtualized {
            // Chronological interval mirroring [visual_top, +viewport).
            let chron_start = (total - visual_top - viewport_height_px).max(0.0);
            index.visible_entries(chron_start, viewport_height_px)
        } else {
            index.visible_entries(0.0, f32::INFINITY)
        };

        // First visual entry's chronological mirror top, and how far the
        // visual window cuts into it.
        let first_visual_partial_px = indexed.last().map_or(0.0, |ie| {
            let visual_entry_top = total - ie.content_top_px - ie.entry.height_px();
            (visual_top - visual_entry_top).clamp(0.0, ie.entry.height_px())
        });
        let window_top_in_list = if virtualized {
            first_visual_partial_px
        } else {
            visual_top
        };

        let mut cumulative = 0.0f32;
        let mut visible_entries: Vec<VisibleEntry> = Vec::with_capacity(indexed.len());
        for (i, ie) in indexed.iter().rev().enumerate() {
            let partial = if i == 0 {
                if virtualized {
                    first_visual_partial_px
                } else {
                    visual_top
                }
            } else {
                0.0
            };
            visible_entries.push(VisibleEntry {
                tree_index: ie.tree_index,
                kind: visible_kind(ie),
                y_offset_in_viewport: cumulative - window_top_in_list,
                height_px: ie.entry.height_px(),
                partial_offset_px: partial,
            });
            cumulative += ie.entry.height_px();
        }

        let visible_content_height_px =
            (total - visual_top).clamp(0.0, viewport_height_px.max(0.0));

        Self {
            visible_entries,
            scroll_offset_px: visual_top,
            max_scroll_offset_px: max_scroll,
            is_at_bottom,
            visible_content_height_px,
        }
    }

    /// Compute a `ScrollPosition` that keeps `anchor_block_id` at the same
    /// pixel distance from the viewport top after surrounding blocks change height.
    pub fn preserved_scroll(
        index: &BlockHeightIndex,
        anchor_block_id: usize,
        anchor_offset_in_block: f32,
        viewport_height_px: f32,
    ) -> ScrollPosition {
        let block_top = index.block_top_px(anchor_block_id).unwrap_or(0.0);
        let new_scroll = (block_top + anchor_offset_in_block).max(0.0);
        let total = index.total_height_px();
        let max = (total - viewport_height_px).max(0.0);
        if new_scroll >= max - SCROLL_BOTTOM_EPSILON_PX {
            ScrollPosition::follow_bottom()
        } else {
            ScrollPosition::fixed(new_scroll)
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::model::block::{Block, BlockStatus};
    use crate::terminal::model::block_height_tree::BlockHeightIndex;

    fn make_index(heights: &[(usize, f32)]) -> BlockHeightIndex {
        let blocks: Vec<Block> = heights
            .iter()
            .map(|&(id, _)| {
                let mut b = Block::new(id, format!("cmd_{id}"), std::path::PathBuf::new(), 24, 80);
                b.status = BlockStatus::Completed { exit_code: Some(0) };
                b.expanded = true;
                b
            })
            .collect();
        let mut idx = BlockHeightIndex::new();
        idx.rebuild_from(
            &blocks,
            0.0,
            0.0,
            None,
            false,
            0.0,
            14.0,
            BLOCK_BOTTOM_PADDING_PX,
        );
        for &(id, h) in heights {
            idx.set_block_height(id, h);
        }
        idx
    }

    // ── scroll_top_px ─────────────────────────────────────────────────────────

    #[test]
    fn follow_bottom_at_max() {
        let s = ScrollPosition::follow_bottom();
        assert!((s.scroll_top_px(500.0, 200.0) - 300.0).abs() < 0.1);
    }

    #[test]
    fn follow_bottom_zero_when_content_fits() {
        let s = ScrollPosition::follow_bottom();
        assert!(s.scroll_top_px(100.0, 200.0).abs() < 0.1);
    }

    #[test]
    fn fixed_respects_offset() {
        let s = ScrollPosition::fixed(120.0);
        assert!((s.scroll_top_px(500.0, 200.0) - 120.0).abs() < 0.1);
    }

    #[test]
    fn fixed_clamps_to_max() {
        let s = ScrollPosition::fixed(9999.0);
        assert!((s.scroll_top_px(500.0, 200.0) - 300.0).abs() < 0.1);
    }

    // ── scroll_by ────────────────────────────────────────────────────────────

    #[test]
    fn scroll_by_down() {
        let s = ScrollPosition::fixed(100.0).scroll_by(50.0, 500.0, 200.0);
        assert!((s.scroll_top_px(500.0, 200.0) - 150.0).abs() < 0.1);
    }

    #[test]
    fn scroll_by_up() {
        let s = ScrollPosition::fixed(100.0).scroll_by(-40.0, 500.0, 200.0);
        assert!((s.scroll_top_px(500.0, 200.0) - 60.0).abs() < 0.1);
    }

    #[test]
    fn scroll_by_to_bottom_arms_follow() {
        let s = ScrollPosition::fixed(290.0).scroll_by(20.0, 500.0, 200.0);
        assert_eq!(s.mode, ScrollMode::FollowBottom);
    }

    #[test]
    fn scroll_by_clamps_at_top() {
        let s = ScrollPosition::fixed(10.0).scroll_by(-100.0, 500.0, 200.0);
        assert!(s.scroll_top_px(500.0, 200.0).abs() < 0.1);
    }

    // ── is_at_bottom ─────────────────────────────────────────────────────────

    #[test]
    fn follow_bottom_is_at_bottom() {
        let idx = make_index(&[(1, 500.0)]);
        let state = ViewportState::compute(&idx, ScrollPosition::follow_bottom(), 200.0);
        assert!(state.is_at_bottom);
    }

    #[test]
    fn fixed_at_top_not_at_bottom() {
        let idx = make_index(&[(1, 500.0)]);
        let state = ViewportState::compute(&idx, ScrollPosition::fixed(0.0), 200.0);
        assert!(!state.is_at_bottom);
    }

    // ── visible_entries ───────────────────────────────────────────────────────

    #[test]
    fn all_visible_when_content_fits() {
        // Each block entry carries its bottom padding inside it:
        // B1[0,116) B2[116,212) = 2 entries, total 212, fits in 400px.
        let idx = make_index(&[(1, 100.0), (2, 80.0)]);
        let state = ViewportState::compute(&idx, ScrollPosition::follow_bottom(), 400.0);
        assert_eq!(state.visible_entries.len(), 2);
        // Consecutive blocks touch: block 2's top is block 1's bottom.
        assert_eq!(
            state.visible_entries[1].y_offset_in_viewport,
            state.visible_entries[0].height_px
        );
    }

    #[test]
    fn only_intersecting_blocks_included() {
        // Layout: B1[0,216) B2[216,432) B3[432,648) (content + inner padding).
        // Window [200,400) intersects block 1's bottom padding, then block 2.
        let idx = make_index(&[(1, 200.0), (2, 200.0), (3, 200.0)]);
        let state = ViewportState::compute(&idx, ScrollPosition::fixed(200.0), 200.0);
        assert_eq!(state.visible_entries.len(), 2);
        assert_eq!(
            state.visible_entries[0].kind,
            VisibleEntryKind::Block { block_id: 1 }
        );
        assert_eq!(
            state.visible_entries[1].kind,
            VisibleEntryKind::Block { block_id: 2 }
        );
    }

    #[test]
    fn partial_block_at_top_has_correct_offsets() {
        // Layout: B1[0,216) B2[216,432). Window [50,250):
        // partial B1, partial B2 at y=166.
        let idx = make_index(&[(1, 200.0), (2, 200.0)]);
        let state = ViewportState::compute(&idx, ScrollPosition::fixed(50.0), 200.0);
        assert_eq!(state.visible_entries.len(), 2);
        let top = &state.visible_entries[0];
        assert!((top.partial_offset_px - 50.0).abs() < 0.1);
        assert!((top.y_offset_in_viewport - (-50.0)).abs() < 0.1);
        let second = &state.visible_entries[1];
        assert_eq!(second.kind, VisibleEntryKind::Block { block_id: 2 });
        assert!((second.y_offset_in_viewport - 166.0).abs() < 0.1);
    }

    #[test]
    fn header_scrolled_off_past_header_height() {
        let idx = make_index(&[(1, 400.0), (2, 200.0)]);
        // scroll_top = BLOCK_HEADER_HEIGHT_PX + 10 → header is off
        let scroll_top = BLOCK_HEADER_HEIGHT_PX + 10.0;
        let state = ViewportState::compute(&idx, ScrollPosition::fixed(scroll_top), 200.0);
        assert!(state.visible_entries[0].header_scrolled_off());
    }

    #[test]
    fn header_not_scrolled_off_within_header_height() {
        let idx = make_index(&[(1, 400.0), (2, 200.0)]);
        // Only 10px scrolled past block top — header still visible
        let state = ViewportState::compute(&idx, ScrollPosition::fixed(10.0), 200.0);
        assert!(!state.visible_entries[0].header_scrolled_off());
    }

    // ── preserved_scroll ─────────────────────────────────────────────────────

    #[test]
    fn preserved_scroll_after_block_above_grows() {
        let mut idx = make_index(&[(1, 100.0), (2, 200.0), (3, 50.0)]);
        // Viewport anchored at block 2 top (scroll_top = 100 content + 16 inner padding)

        // Block 1 grows by 150px
        idx.set_block_height(1, 250.0);

        // Block 2 is now at px 250 + 16 inner padding; scroll should follow
        let new_scroll = ViewportState::preserved_scroll(&idx, 2, 0.0, 200.0);
        let new_top = new_scroll.scroll_top_px(idx.total_height_px(), 200.0);
        assert!((new_top - 266.0).abs() < 0.1, "got {new_top}");
    }

    // ── compute_inverted (pin-to-top) ─────────────────────────────────────────

    #[test]
    fn inverted_follow_shows_newest_first_at_visual_top() {
        // Layout: B1[0,216) B2[216,432) B3[432,648).
        let idx = make_index(&[(1, 200.0), (2, 200.0), (3, 200.0)]);
        let state = ViewportState::compute_inverted(&idx, ScrollPosition::follow_bottom(), 200.0);
        assert_eq!(state.scroll_offset_px, 0.0);
        assert_eq!(state.visible_entries.len(), 1);
        assert_eq!(
            state.visible_entries[0].kind,
            VisibleEntryKind::Block { block_id: 3 }
        );
        assert!((state.visible_entries[0].y_offset_in_viewport).abs() < 0.1);
    }

    #[test]
    fn inverted_fixed_chron_top_shows_oldest_at_visual_bottom() {
        // Chronological offset 0 mirrors to visual offset 448 (the end of
        // the reversed document): the visual window [448,648] cuts 16px
        // into the oldest block (which spans visual [432,648)).
        let idx = make_index(&[(1, 200.0), (2, 200.0), (3, 200.0)]);
        let state = ViewportState::compute_inverted(&idx, ScrollPosition::fixed(0.0), 200.0);
        assert!((state.scroll_offset_px - 448.0).abs() < 0.1);
        assert_eq!(state.visible_entries.len(), 1);
        assert_eq!(
            state.visible_entries[0].kind,
            VisibleEntryKind::Block { block_id: 1 }
        );
        assert!((state.visible_entries[0].y_offset_in_viewport - (-16.0)).abs() < 0.1);
    }

    #[test]
    fn inverted_content_fits_top_aligns() {
        let idx = make_index(&[(1, 100.0)]);
        let state = ViewportState::compute_inverted(&idx, ScrollPosition::follow_bottom(), 400.0);
        assert_eq!(state.scroll_offset_px, 0.0);
        assert_eq!(state.visible_entries.len(), 1);
        assert_eq!(
            state.visible_entries[0].kind,
            VisibleEntryKind::Block { block_id: 1 }
        );
        assert!((state.visible_entries[0].y_offset_in_viewport).abs() < 0.1);
    }

    // ── compute_waterfall (start-at-top) ──────────────────────────────────────

    fn make_gap_index(heights: &[(usize, f32)], gap_h: f32, gap_after: usize) -> BlockHeightIndex {
        let blocks: Vec<Block> = heights
            .iter()
            .map(|&(id, _)| {
                let mut b = Block::new(id, format!("cmd_{id}"), std::path::PathBuf::new(), 24, 80);
                b.status = BlockStatus::Completed { exit_code: Some(0) };
                b.expanded = true;
                b
            })
            .collect();
        let mut idx = BlockHeightIndex::new();
        idx.rebuild_from(
            &blocks,
            0.0,
            gap_h,
            Some(gap_after),
            false,
            0.0,
            14.0,
            BLOCK_BOTTOM_PADDING_PX,
        );
        for &(id, h) in heights {
            idx.set_block_height(id, h);
        }
        idx
    }

    #[test]
    fn waterfall_content_fits_measures_content_height() {
        // B1[0,116) B2[116,212) — total 212 in a 400px pane.
        let idx = make_index(&[(1, 100.0), (2, 80.0)]);
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 400.0);
        assert_eq!(state.visible_entries.len(), 2);
        assert!((state.visible_content_height_px - 212.0).abs() < 0.1);
        assert_eq!(state.scroll_offset_px, 0.0);
        assert!((state.visible_entries[0].y_offset_in_viewport).abs() < 0.1);
    }

    #[test]
    fn waterfall_overflow_fills_viewport() {
        let idx = make_index(&[(1, 200.0), (2, 200.0), (3, 200.0)]);
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 200.0);
        assert_eq!(
            state.visible_entries[0].kind,
            VisibleEntryKind::Block { block_id: 3 }
        );
        assert!((state.visible_entries[0].partial_offset_px - 16.0).abs() < 0.1);
        assert!((state.visible_content_height_px - 200.0).abs() < 0.1);
    }

    #[test]
    fn waterfall_after_clear_empty_paints_nothing() {
        // B1[0,216) Gap[216,416) — just cleared, viewport 200.
        let idx = make_gap_index(&[(1, 200.0)], 200.0, 1);
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 200.0);
        assert!(state.visible_entries.is_empty());
        assert_eq!(state.visible_content_height_px, 0.0);
    }

    #[test]
    fn waterfall_after_clear_new_block_paints_at_top() {
        // B1[0,216) Gap[216,336) B2[336,432): gap shrank to
        // 120 as B2 (80px content) executed after the clear.
        let idx = make_gap_index(&[(1, 200.0), (2, 80.0)], 120.0, 1);
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 200.0);
        assert_eq!(
            state.visible_entries[0].kind,
            VisibleEntryKind::Block { block_id: 2 }
        );
        assert!((state.visible_entries[0].y_offset_in_viewport).abs() < 0.1);
        // The block sits under the window top including its 16px inner
        // bottom padding (80 + 16).
        assert!((state.visible_content_height_px - 96.0).abs() < 0.1);
    }

    #[test]
    fn scroll_range_only_exists_when_content_overflows() {
        // An empty or short document has nowhere to scroll; engaging the
        // wheel there would only lock the position away from follow-bottom.
        assert!(!has_scroll_range(0.0, 400.0));
        assert!(!has_scroll_range(400.0, 400.0));
        assert!(!has_scroll_range(401.0, 400.0));
        assert!(has_scroll_range(500.0, 400.0));
        // A clear gap counts as content: after `clear` there is still
        // pre-clear output to scroll back to.
        assert!(has_scroll_range(600.0, 400.0));
    }

    #[test]
    fn waterfall_brand_new_tab_measures_no_content() {
        let idx = BlockHeightIndex::new();
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 400.0);
        assert!(state.visible_entries.is_empty());
        assert_eq!(state.visible_content_height_px, 0.0);
    }

    #[test]
    fn waterfall_restored_session_fills_viewport() {
        // Restored history taller than the pane: the newest output is in
        // view and the measured content height is the full viewport, so the
        // input sits at the bottom exactly like pin-to-bottom.
        let idx = make_index(&[(1, 500.0), (2, 500.0)]);
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 400.0);
        assert!((state.visible_content_height_px - 400.0).abs() < 0.1);
        assert!(state
            .visible_entries
            .iter()
            .any(|e| matches!(e.kind, VisibleEntryKind::Block { block_id } if block_id == 2)));
    }

    #[test]
    fn waterfall_resize_recomputes_content_height() {
        // B1[0,136): one document, two pane heights.
        let idx = make_index(&[(1, 120.0)]);
        let short = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 100.0);
        let tall = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 800.0);
        assert!((short.visible_content_height_px - 100.0).abs() < 0.1);
        assert!((tall.visible_content_height_px - 136.0).abs() < 0.1);
    }

    #[test]
    fn waterfall_after_clear_prompt_only_starts_at_top() {
        // B1[0,116) Gap[116,302) LivePrompt[302,316): the gap has already
        // shrunk by the prompt height, so right after `clear` the only
        // painted content is the new prompt and the input sits at the top.
        let mut idx = BlockHeightIndex::new();
        idx.rebuild_from_entries(
            0.0,
            186.0,
            Some(1),
            false,
            14.0,
            Some(0),
            &[ChronologicalEntryData::Block {
                block_id: 1,
                height_px: 100.0,
                order_ms: 0,
            }],
            BLOCK_BOTTOM_PADDING_PX,
        );
        let state = ViewportState::compute_waterfall(&idx, ScrollPosition::follow_bottom(), 400.0);
        assert!((state.visible_content_height_px - 14.0).abs() < 0.1);
    }

    #[test]
    fn waterfall_window_start_clamps_fixed_to_gap_top() {
        let gap = Some((216.0, 200.0));
        assert_eq!(
            waterfall_window_start_px(ScrollPosition::follow_bottom(), 416.0, 200.0, gap),
            216.0
        );
        assert_eq!(
            waterfall_window_start_px(ScrollPosition::fixed(400.0), 416.0, 200.0, gap),
            216.0
        );
        assert_eq!(
            waterfall_window_start_px(ScrollPosition::fixed(40.0), 416.0, 200.0, gap),
            40.0
        );
        assert_eq!(
            waterfall_window_start_px(ScrollPosition::follow_bottom(), 416.0, 200.0, None),
            216.0
        );
    }

    #[test]
    fn preserved_scroll_unaffected_by_growth_below() {
        let mut idx = make_index(&[(1, 100.0), (2, 200.0), (3, 50.0)]);
        // Watching block 1 at scroll_top=0

        // Block 3 (below) grows
        idx.set_block_height(3, 300.0);

        let new_scroll = ViewportState::preserved_scroll(&idx, 1, 0.0, 100.0);
        let new_top = new_scroll.scroll_top_px(idx.total_height_px(), 100.0);
        assert!(new_top.abs() < 0.1, "got {new_top}");
    }
}
