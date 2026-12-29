//! Incremental height-index sync for the per-output-tick path.
//!
//! `TerminalView::rebuild_height_index` (in `terminal_viewport.rs`) is
//! the structural rebuild: it re-derives every entry and reinstalls the
//! guard below. Between structural rebuilds, output ticks and measured
//! paint feedback only change a handful of heights — the running block,
//! the live prompt, the bootstrap stub, the clear gap, and blocks whose
//! measured height just moved — so this module splices exactly those
//! entries into the existing `BlockHeightIndex` (each splice O(log n))
//! instead of rebuilding it.
//!
//! Correctness rests on the guard: a cheap structural fingerprint
//! (block/agent counts and end ids, hidden clear-trigger block, clear
//! gap identity, bootstrap length, and the estimate epoch — cell
//! height, viewport width, dir view, theme). Every structural change
//! (insert / remove / reorder, completion, expansion, clear, restore,
//! width/font/theme/dir-view change) either differs in the guard or
//! arrives through an event that already runs the structural rebuild,
//! which reinstalls the guard. A guard mismatch falls back to the
//! structural rebuild, so the fast path can never silently drift.

use std::collections::HashMap;

use warpui::ViewContext;

use super::terminal_helpers::prompt_line_count;
use super::TerminalView;
use crate::console::dir_listing::DirView;
use crate::terminal::model::block::Block;
use crate::terminal::model::block_height_cache::{CompletedHeightCache, HeightCacheEpoch};
use crate::terminal::model::block_height_tree::{
    estimate_block_height, estimate_dir_listing_height, BLOCK_HEADER_HEIGHT_PX,
};
use crate::terminal::model::terminal_session_core::ActiveClearGap;
use crate::terminal::render::block_list_element::MeasuredHeightChanges;
use crate::terminal::render::dir_grid_content_width;
use crate::theme::Theme;

/// The per-block estimate shared by the structural rebuild and the
/// incremental sync, so both paths price a block identically:
/// collapsed blocks are header-only, successful `ls` blocks price as
/// dir listings, everything else uses the line-count estimate.
pub(crate) fn view_block_estimate(
    block: &Block,
    cell_height: f32,
    theme: &Theme,
    dir_view: DirView,
    viewport_width_px: f32,
) -> f32 {
    if !block.expanded {
        BLOCK_HEADER_HEIGHT_PX
    } else if let Some(listing) = block
        .listing(theme)
        .filter(|_| block.status.exit_code().unwrap_or(0) == 0)
    {
        let content_width = dir_grid_content_width(viewport_width_px);
        estimate_dir_listing_height(&listing, dir_view, content_width)
    } else {
        estimate_block_height(block, cell_height)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct GapIdentity {
    pub(crate) before_block_id: Option<usize>,
    pub(crate) after_all: bool,
    pub(crate) trigger_block_id: Option<usize>,
    pub(crate) original_height_bits: u32,
}

impl GapIdentity {
    pub(crate) fn from_gap(gap: &ActiveClearGap) -> Self {
        Self {
            before_block_id: gap.before_block_id,
            after_all: gap.after_all,
            trigger_block_id: gap.trigger_block_id,
            original_height_bits: gap.original_height_px.to_bits(),
        }
    }
}

/// Structural fingerprint of the document at the last structural
/// rebuild. The incremental sync is only valid while the document
/// still matches it.
struct HeightSyncGuard {
    epoch: HeightCacheEpoch,
    shell_count: usize,
    shell_first_id: Option<usize>,
    shell_last_id: Option<usize>,
    agent_count: usize,
    agent_last_id: Option<usize>,
    hidden_block_id: Option<usize>,
    gap_identity: Option<GapIdentity>,
    bootstrap_len: usize,
    /// The block that still held its emulator (was producing output).
    running_block_id: Option<usize>,
}

/// Everything the structural rebuild hands to the sync state when it
/// reinstalls the guard.
pub(crate) struct HeightSyncInstall {
    pub(crate) epoch: HeightCacheEpoch,
    pub(crate) shell_count: usize,
    pub(crate) shell_first_id: Option<usize>,
    pub(crate) shell_last_id: Option<usize>,
    pub(crate) agent_count: usize,
    pub(crate) agent_last_id: Option<usize>,
    pub(crate) hidden_block_id: Option<usize>,
    pub(crate) gap_identity: Option<GapIdentity>,
    pub(crate) bootstrap_len: usize,
    pub(crate) running_block_id: Option<usize>,
    pub(crate) shell_created: HashMap<usize, i64>,
    pub(crate) agent_created: HashMap<usize, i64>,
    pub(crate) gap_after_sum: f32,
    pub(crate) gap_after_count: usize,
    pub(crate) gap_anchor_time: Option<i64>,
    pub(crate) gap_before_block_id: Option<usize>,
    pub(crate) gap_active: bool,
}

/// Sync state carried across rebuilds: the completed-estimate cache
/// (survives structural rebuilds; the epoch inside it decides reuse)
/// plus the guard and clear-gap running totals.
pub(crate) struct HeightSyncState {
    pub(crate) cache: CompletedHeightCache,
    /// The running block as the last frame drew it.
    pub(crate) last_drawn: std::cell::Cell<Option<super::paint_index::DrawnBlock>>,
    guard: Option<HeightSyncGuard>,
    shell_created: HashMap<usize, i64>,
    agent_created: HashMap<usize, i64>,
    gap_after_sum: f32,
    #[allow(dead_code)]
    gap_after_count: usize,
    gap_anchor_time: Option<i64>,
    gap_before_block_id: Option<usize>,
    gap_active: bool,
}

impl HeightSyncState {
    pub(crate) fn new() -> Self {
        Self {
            cache: CompletedHeightCache::new(),
            last_drawn: Default::default(),
            guard: None,
            shell_created: HashMap::new(),
            agent_created: HashMap::new(),
            gap_after_sum: 0.0,
            gap_after_count: 0,
            gap_anchor_time: None,
            gap_before_block_id: None,
            gap_active: false,
        }
    }

    /// The block that was producing output at the last structural rebuild.
    pub(crate) fn running_block_id(&self) -> Option<usize> {
        self.guard.as_ref()?.running_block_id
    }
}

/// Fresh per-tick inputs read from the model for one sync pass.
struct HeightSyncSnapshot {
    running: Option<(usize, f32)>,
    prompt_height_px: f32,
    bootstrap_height_px: f32,
    has_gap: bool,
}

impl TerminalView {
    /// Install the guard + running totals after a structural rebuild.
    /// Called by `rebuild_height_index` with the inputs it already
    /// collected, so the index and the guard always describe the same
    /// document.
    pub(crate) fn install_height_sync(&mut self, install: HeightSyncInstall) {
        let gap_identity = install.gap_identity;
        self.height_sync.guard = Some(HeightSyncGuard {
            epoch: install.epoch,
            shell_count: install.shell_count,
            shell_first_id: install.shell_first_id,
            shell_last_id: install.shell_last_id,
            agent_count: install.agent_count,
            agent_last_id: install.agent_last_id,
            hidden_block_id: install.hidden_block_id,
            gap_identity,
            bootstrap_len: install.bootstrap_len,
            running_block_id: install.running_block_id,
        });
        self.height_sync.shell_created = install.shell_created;
        self.height_sync.agent_created = install.agent_created;
        self.height_sync.gap_after_sum = install.gap_after_sum;
        self.height_sync.gap_after_count = install.gap_after_count;
        self.height_sync.gap_anchor_time = install.gap_anchor_time;
        self.height_sync.gap_before_block_id = install.gap_before_block_id;
        self.height_sync.gap_active = install.gap_active;
    }

    /// Per-output-tick path: splice only the heights output can change
    /// (running block, live prompt, bootstrap stub, clear gap).
    pub(crate) fn sync_height_index(&mut self, ctx: &mut ViewContext<Self>) {
        match self.height_sync_snapshot(ctx) {
            Some(snapshot) => self.apply_height_sync(snapshot, None, ctx),
            None => self.rebuild_height_index(ctx),
        }
    }

    /// Measured-feedback path: splice the entries whose painted height
    /// just changed, plus the usual per-tick updates.
    pub(crate) fn sync_height_index_measured(
        &mut self,
        changes: MeasuredHeightChanges,
        ctx: &mut ViewContext<Self>,
    ) {
        match self.height_sync_snapshot(ctx) {
            Some(snapshot) => self.apply_height_sync(snapshot, Some(changes), ctx),
            None => self.rebuild_height_index(ctx),
        }
    }

    /// Read the live inputs and check them against the guard installed
    /// by the last structural rebuild. `None` means the document
    /// changed structurally (or no structural rebuild has run yet) and
    /// the caller must fall back to `rebuild_height_index`.
    fn height_sync_snapshot(&self, ctx: &ViewContext<Self>) -> Option<HeightSyncSnapshot> {
        let guard = self.height_sync.guard.as_ref()?;
        let cell_h = self.cell_metrics.height;
        let theme = self.theme;
        let dir_view = self.dir_view;
        let viewport_width = self.output_viewport_width_px;
        let epoch = HeightCacheEpoch::new(cell_h, viewport_width, dir_view, &theme);
        if epoch != guard.epoch {
            return None;
        }

        let (
            shell_count,
            shell_first_id,
            shell_last_id,
            running,
            prompt_height_px,
            bootstrap_len,
            gap,
            finished_since,
        ) = self.model.read(ctx, |m, _| {
            m.with_core(|core| {
                let blocks = core.blocks().blocks();
                // The last block still holding an emulator, matching
                // `rebuild_height_index`'s running-block rule.
                let running = blocks.iter().rev().find(|b| b.emulator.is_some()).map(|b| {
                    (
                        b.id,
                        view_block_estimate(b, cell_h, &theme, dir_view, viewport_width),
                    )
                });
                (
                    blocks.len(),
                    blocks.first().map(|b| b.id),
                    blocks.last().map(|b| b.id),
                    running,
                    prompt_line_count(core) as f32 * cell_h,
                    core.blocks().bootstrap_lines.len(),
                    core.active_clear_gap().cloned(),
                    guard
                        .running_block_id
                        .and_then(|id| core.blocks().get(id))
                        .is_some_and(|b| b.emulator.is_none()),
                )
            })
        });
        let (agent_count, agent_last_id) = self.agent_controller.read(ctx, |c, _| {
            let blocks = c.agent_blocks();
            let did = self.agent_did_rows();
            let count = blocks.len() + did.size_hint().0;
            (count, did.last().map(|(row, ..)| row).or(blocks.last().map(|b| b.id)))
        });

        // A finished block has another height than the running one had.
        if finished_since
            || shell_count != guard.shell_count
            || shell_first_id != guard.shell_first_id
            || shell_last_id != guard.shell_last_id
            || agent_count != guard.agent_count
            || agent_last_id != guard.agent_last_id
        {
            return None;
        }
        let hidden_block_id = gap.as_ref().and_then(|g| g.trigger_block_id);
        if hidden_block_id != guard.hidden_block_id {
            return None;
        }
        let gap_identity = gap.as_ref().map(GapIdentity::from_gap);
        if gap_identity != guard.gap_identity {
            return None;
        }
        if bootstrap_len != guard.bootstrap_len {
            return None;
        }
        if prompt_height_px > 0.0 && !self.block_height_index.has_live_prompt_entry() {
            return None;
        }

        Some(HeightSyncSnapshot {
            running,
            prompt_height_px,
            bootstrap_height_px: bootstrap_len as f32 * cell_h,
            has_gap: gap.is_some(),
        })
    }

    fn apply_height_sync(
        &mut self,
        snapshot: HeightSyncSnapshot,
        measured: Option<MeasuredHeightChanges>,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(changes) = measured {
            let running_id = snapshot.running.map(|(id, _)| id);
            for (id, height_px) in changes.blocks {
                // The running block's index height always comes from
                // its fresh estimate, never the (one-frame-stale)
                // measured value — the same rule the structural
                // rebuild applies.
                if Some(id) != running_id {
                    self.apply_synced_shell_height(id, height_px);
                }
            }
            for (id, height_px) in changes.agents {
                self.apply_synced_agent_height(id, height_px);
            }
        }

        if let Some((id, height_px)) = snapshot.running {
            self.apply_synced_shell_height(id, height_px);
        }
        if let Some(current) = self.block_height_index.bootstrap_height_px() {
            if current != snapshot.bootstrap_height_px {
                self.block_height_index
                    .set_bootstrap_height(snapshot.bootstrap_height_px);
            }
        }
        self.live_prompt_height_px = snapshot.prompt_height_px;
        if let Some(current) = self.block_height_index.live_prompt_height_px() {
            if current != snapshot.prompt_height_px {
                self.block_height_index
                    .set_live_prompt_height(snapshot.prompt_height_px);
            }
        }

        if snapshot.has_gap {
            let (after_sum, after_count) = (
                self.height_sync.gap_after_sum,
                self.height_sync.gap_after_count,
            );
            let prompt_height_px = snapshot.prompt_height_px;
            self.model.update(ctx, |m, mctx| {
                m.shrink_active_clear_gap_totals(after_sum, after_count, prompt_height_px, mctx);
            });
            let gap_after = self.model.read(ctx, |m, _| {
                m.with_core(|core| core.active_clear_gap().cloned())
            });
            match gap_after {
                // The gap expired under the shrink (or vanished): the
                // hidden trigger block re-enters the index, which only
                // a structural rebuild can express.
                None => self.rebuild_height_index(ctx),
                Some(gap) => match self.block_height_index.viewport_clear_gap() {
                    Some((_, current)) if current != gap.current_height_px => {
                        self.block_height_index
                            .set_clear_gap_height(gap.current_height_px);
                    }
                    Some(_) => {}
                    None => self.rebuild_height_index(ctx),
                },
            }
        }
    }

    fn apply_synced_shell_height(&mut self, block_id: usize, height_px: f32) {
        // Content heights on both sides: the clear-gap totals track content,
        // and the setter re-adds the inner bottom padding.
        let Some(old_height) = self.block_height_index.block_content_height_px(block_id) else {
            return;
        };
        if old_height == height_px {
            return;
        }
        self.block_height_index
            .set_block_height(block_id, height_px);
        if self.height_sync.gap_active && self.shell_height_is_after_gap(block_id) {
            self.height_sync.gap_after_sum += height_px - old_height;
        }
    }

    fn apply_synced_agent_height(&mut self, agent_block_id: usize, height_px: f32) {
        let Some(old_height) = self
            .block_height_index
            .agent_block_content_height_px(agent_block_id)
        else {
            return;
        };
        if old_height == height_px {
            return;
        }
        self.block_height_index
            .set_agent_block_height(agent_block_id, height_px);
        if self.height_sync.gap_active && self.agent_height_is_after_gap(agent_block_id) {
            self.height_sync.gap_after_sum += height_px - old_height;
        }
    }

    /// Mirrors the anchor rule in
    /// `TerminalSessionCore::active_clear_gap_after_totals`.
    fn shell_height_is_after_gap(&self, block_id: usize) -> bool {
        match self.height_sync.gap_anchor_time {
            None => true,
            Some(anchor_time) => match self.height_sync.shell_created.get(&block_id) {
                Some(&created) => created > anchor_time,
                None => block_id > self.height_sync.gap_before_block_id.unwrap_or(usize::MAX),
            },
        }
    }

    fn agent_height_is_after_gap(&self, agent_block_id: usize) -> bool {
        match self.height_sync.gap_anchor_time {
            None => true,
            Some(anchor_time) => match self.height_sync.agent_created.get(&agent_block_id) {
                Some(&created) => created > anchor_time,
                None => true,
            },
        }
    }
}
