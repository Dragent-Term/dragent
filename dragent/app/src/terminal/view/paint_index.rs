//! The document heights one frame is painted against.
//!
//! The height index is refreshed once per output tick, but output keeps
//! arriving between that tick and the frame. The two can be far apart: a full
//! scrollback drops its oldest lines a batch at a time, and a finished block
//! keeps far fewer lines than a running one. A window placed by the old
//! height can then lie wholly below the text there is now, and the pane
//! flashes blank. So a frame prices the block that is changing from the same
//! locked core it reads the text from.

use super::height_sync::view_block_estimate;
use super::TerminalView;
use crate::terminal::model::block::Block;
use crate::terminal::model::block_height_tree::{
    BlockHeightIndex, BLOCK_HEADER_HEIGHT_PX, COMPLETED_BLOCK_MAX_LINES,
};
use crate::terminal::model::TerminalSessionCore;
use crate::terminal::render::block_list_geom::{body_wrap_cols, count_wrapped_rows};
use crate::terminal::viewport::{ScrollMode, ScrollPosition, ViewportState};
use std::sync::Arc;

/// Where one frame puts the block list.
pub(crate) struct BlockListPlacement {
    pub(crate) viewport: ViewportState,
    /// Scroll offset into the first visible entry.
    pub(crate) first_entry_offset_px: f32,
    /// Height the list paints against.
    pub(crate) element_height_px: f32,
    /// Height of the whole document.
    pub(crate) total_height_px: f32,
}

/// A running block as one frame drew it.
#[derive(Clone, Copy)]
pub(crate) struct DrawnBlock {
    id: usize,
    /// Rows gone from the front of its history.
    dropped_rows: usize,
}

impl TerminalView {
    /// While the person is scrolled up, keep the text they read in place when
    /// lines above it go: a full history drops its oldest, and a finished
    /// block keeps only its tail.
    pub(crate) fn hold_scrolled_text(&self, core: &TerminalSessionCore, index: &BlockHeightIndex) {
        // Rows gone from the front of a block, and whether it still runs.
        let gone = |id: usize| {
            let block = core.blocks().get(id)?;
            Some(match &block.emulator {
                Some(emulator) => (emulator.grid().dropped_rows(), true),
                None => (block.cut_rows, false),
            })
        };
        let last = self.height_sync.last_drawn.take();
        if let Some(id) = self.height_sync.running_block_id() {
            if let Some((dropped_rows, true)) = gone(id) {
                self.height_sync
                    .last_drawn
                    .set(Some(DrawnBlock { id, dropped_rows }));
            }
        }
        let Some(last) = last else { return };
        let Some((dropped_rows, running)) = gone(last.id) else {
            return;
        };
        let rows = dropped_rows.saturating_sub(last.dropped_rows);
        let gone_px = rows as f32 * self.cell_metrics.height;
        // More than a screenful a frame: nobody reads that, and following it
        // would throw them to the top of the history.
        if rows == 0 || (running && gone_px >= self.output_viewport_height_px) {
            return;
        }
        let mut position = self.block_scroll_pos.lock().unwrap();
        let ScrollMode::Fixed { offset_from_top } = position.mode else {
            return;
        };
        // Reading something older than this block: nothing above it went.
        let Some(top) = index
            .block_top_px(last.id)
            .filter(|top| offset_from_top.0 > *top)
        else {
            return;
        };
        *position = ScrollPosition::fixed((offset_from_top.0 - gone_px).max(top));
    }

    /// The height index brought up to date with `core` as it is now.
    pub(crate) fn paint_height_index(&self, core: &TerminalSessionCore) -> BlockHeightIndex {
        let mut index = self.block_height_index.clone();
        // The block that was running at the last refresh: still growing, or
        // finished since.
        let Some(block) = self
            .height_sync
            .running_block_id()
            .and_then(|id| core.blocks().get(id))
        else {
            return index;
        };
        let height = if block.emulator.is_some() {
            view_block_estimate(
                block,
                self.cell_metrics.height,
                &self.theme,
                self.dir_view,
                self.output_viewport_width_px,
            )
        } else {
            self.settled_block_height(block)
        };
        index.set_block_height(block.id, height);
        index
    }

    /// Painted height of a block that has just finished, before a frame has
    /// measured it: its last measured height is from while it was running.
    pub(crate) fn settled_block_height(&self, block: &Block) -> f32 {
        let is_listing =
            block.status.exit_code().unwrap_or(0) == 0 && block.listing(&self.theme).is_some();
        if !block.expanded || is_listing {
            return view_block_estimate(
                block,
                self.cell_metrics.height,
                &self.theme,
                self.dir_view,
                self.output_viewport_width_px,
            );
        }
        let lines = {
            let mut cache = self.block_text_cache.lock().unwrap();
            cache.finished_lines(block.id, &block.finished, self.theme)
        };
        if lines.is_empty() {
            return BLOCK_HEADER_HEIGHT_PX;
        }
        let shown = &Arc::as_ref(&lines)[lines.len().saturating_sub(COMPLETED_BLOCK_MAX_LINES)..];
        let cols = body_wrap_cols(self.output_viewport_width_px, self.cell_metrics.width);
        BLOCK_HEADER_HEIGHT_PX
            + 20.0
            + count_wrapped_rows(shown, cols) as f32 * self.cell_metrics.height
    }
}
