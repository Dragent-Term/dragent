//! Per-block height-estimate cache for completed (snapshotted) blocks.
//!
//! The structural height rebuild runs on events (completion, expansion,
//! resize, restore, …), never on the per-output-tick path, but even there
//! it used to re-derive every block's estimate — including a full
//! `Block::listing()` parse (filesystem read + output scrape) for every
//! completed `ls` block, on every rebuild. A completed block's estimate
//! is a pure function of immutable snapshot state plus the epoch below
//! (cell height, viewport width, dir view, theme), so it is computed
//! once and reused until either side changes.
//!
//! Running blocks (live emulator) are never cached: their height changes
//! with every output tick and belongs to the incremental sync path.
//! Measured heights (paint feedback) are not cached here either — the
//! caller overlays them on the estimate exactly as before.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::console::dir_listing::DirView;
use crate::terminal::model::block::Block;
use crate::theme::Theme;
use dragent_viewer::terminal::model::finished_rows::FinishedRows;

/// Global inputs that can change any completed block's estimate.
/// Changing any of them invalidates the whole cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeightCacheEpoch {
    cell_height_bits: u32,
    viewport_width_bits: u32,
    dir_view: DirView,
    theme_fingerprint: u64,
}

impl HeightCacheEpoch {
    pub(crate) fn new(
        cell_height: f32,
        viewport_width_px: f32,
        dir_view: DirView,
        theme: &Theme,
    ) -> Self {
        Self {
            cell_height_bits: cell_height.to_bits(),
            viewport_width_bits: viewport_width_px.to_bits(),
            dir_view,
            theme_fingerprint: theme_fingerprint(theme),
        }
    }
}

/// Cheap, stable fingerprint of the theme fields that listing parsing
/// reads. Colors cannot change a listing's *height*, but the cache is
/// deliberately conservative: any theme change re-derives estimates.
fn theme_fingerprint(theme: &Theme) -> u64 {
    // FNV-1a over the packed fields.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    let pack = |c: warpui::color::ColorU| {
        ((c.r as u32) << 24) | ((c.g as u32) << 16) | ((c.b as u32) << 8) | c.a as u32
    };
    for byte in theme.id.as_bytes() {
        mix(*byte as u64);
    }
    mix(theme.is_dark as u64);
    mix(pack(theme.background) as u64);
    mix(pack(theme.foreground) as u64);
    mix(pack(theme.accent) as u64);
    for color in theme.ansi_normal.iter().chain(theme.ansi_bright.iter()) {
        mix(pack(*color) as u64);
    }
    mix(theme.contrast_value.to_bits() as u64);
    hash
}

/// Everything about a snapshotted block that its estimate depends on.
/// `lines` is held (not just addressed) so the allocation cannot be
/// freed and reused at the same address while the entry lives, which
/// makes the `Arc::ptr_eq` identity check sound.
#[derive(Debug)]
struct CachedEstimate {
    expanded: bool,
    exit_code: Option<i32>,
    lines: Arc<FinishedRows>,
    command: String,
    cwd: PathBuf,
    remote_filesystem: bool,
    /// `(len, name_len_sum, first_name, last_name)` of host-supplied
    /// dir entries; `None` when the block carries none.
    dir_entries: Option<(usize, usize, String, String)>,
    height_px: f32,
}

impl CachedEstimate {
    fn matches(&self, block: &Block) -> bool {
        self.expanded == block.expanded
            && self.exit_code == block.status.exit_code()
            && Arc::ptr_eq(&self.lines, &block.finished)
            && self.command == block.command
            && self.cwd == block.cwd
            && self.remote_filesystem == block.remote_filesystem
            && self.dir_entries == dir_entries_fingerprint(block)
    }
}

fn dir_entries_fingerprint(block: &Block) -> Option<(usize, usize, String, String)> {
    let entries = block.dir_entries.as_ref()?;
    let name_len_sum = entries.iter().map(|e| e.name.len()).sum();
    let first = entries.first().map(|e| e.name.clone()).unwrap_or_default();
    let last = entries.last().map(|e| e.name.clone()).unwrap_or_default();
    Some((entries.len(), name_len_sum, first, last))
}

#[derive(Default)]
pub(crate) struct CompletedHeightCache {
    epoch: Option<HeightCacheEpoch>,
    entries: HashMap<usize, CachedEstimate>,
}

impl CompletedHeightCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Estimate `block`'s height, reusing the cached value for a
    /// snapshotted block whose fingerprint and the epoch are unchanged.
    /// `compute` runs only on a miss (or for a running block).
    pub(crate) fn estimate(
        &mut self,
        block: &Block,
        epoch: HeightCacheEpoch,
        compute: impl FnOnce(&Block) -> f32,
    ) -> f32 {
        if self.epoch != Some(epoch) {
            self.entries.clear();
            self.epoch = Some(epoch);
        }
        // Running blocks keep a live emulator and change height every
        // tick; never cache them.
        if block.emulator.is_some() {
            return compute(block);
        }
        if let Some(cached) = self.entries.get(&block.id) {
            if cached.matches(block) {
                return cached.height_px;
            }
        }
        let height_px = compute(block);
        self.entries.insert(
            block.id,
            CachedEstimate {
                expanded: block.expanded,
                exit_code: block.status.exit_code(),
                lines: Arc::clone(&block.finished),
                command: block.command.clone(),
                cwd: block.cwd.clone(),
                remote_filesystem: block.remote_filesystem,
                dir_entries: dir_entries_fingerprint(block),
                height_px,
            },
        );
        height_px
    }

    /// Drop entries for blocks no longer in the list (also releases the
    /// `Arc` line snapshots they hold).
    pub(crate) fn retain_blocks(&mut self, ids: &HashSet<usize>) {
        self.entries.retain(|id, _| ids.contains(id));
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.epoch = None;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::escape_parse::{ColoredLine, TextSpan};
    use crate::terminal::model::block::BlockStatus;
    use std::cell::Cell;

    fn line(text: &str) -> ColoredLine {
        ColoredLine {
            wrapped: false,
            spans: vec![TextSpan {
                hyperlink: None,
                text: text.to_string(),
                color: None,
                bg: None,
                flags: 0,
                underline_color: None,
            }],
        }
    }

    fn completed_block(id: usize, lines: Vec<ColoredLine>) -> Block {
        let mut block = Block::new(id, "ls".to_string(), PathBuf::from("/tmp"), 24, 80);
        block.emulator = None;
        block.status = BlockStatus::Completed { exit_code: Some(0) };
        block.finished = Arc::new(FinishedRows::from_colored_lines(&lines));
        block
    }

    fn epoch() -> HeightCacheEpoch {
        HeightCacheEpoch::new(14.0, 800.0, DirView::Grid, &Theme::dark())
    }

    #[test]
    fn completed_estimate_is_computed_once_per_fingerprint() {
        let mut cache = CompletedHeightCache::new();
        let block = completed_block(1, vec![line("a"), line("b")]);
        let computes = Cell::new(0);
        for _ in 0..3 {
            let h = cache.estimate(&block, epoch(), |_| {
                computes.set(computes.get() + 1);
                123.0
            });
            assert_eq!(h, 123.0);
        }
        assert_eq!(computes.get(), 1, "later calls must hit the cache");
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn expansion_toggle_and_new_lines_invalidate() {
        let mut cache = CompletedHeightCache::new();
        let mut block = completed_block(1, vec![line("a")]);
        let computes = Cell::new(0);
        let mut estimate = |cache: &mut CompletedHeightCache, b: &Block| {
            cache.estimate(b, epoch(), |_| {
                computes.set(computes.get() + 1);
                100.0
            })
        };

        estimate(&mut cache, &block);
        estimate(&mut cache, &block);
        assert_eq!(computes.get(), 1);

        block.expanded = false;
        estimate(&mut cache, &block);
        assert_eq!(computes.get(), 2, "collapse must re-derive");

        block.expanded = true;
        block.finished = Arc::new(FinishedRows::from_colored_lines(&[
            line("a"),
            line("b"),
            line("c"),
        ]));
        estimate(&mut cache, &block);
        assert_eq!(computes.get(), 3, "replaced snapshot must re-derive");
    }

    #[test]
    fn epoch_changes_clear_the_cache() {
        let mut cache = CompletedHeightCache::new();
        let block = completed_block(1, vec![line("a")]);
        let computes = Cell::new(0);
        let mut run = |cache: &mut CompletedHeightCache, ep: HeightCacheEpoch| {
            cache.estimate(&block, ep, |_| {
                computes.set(computes.get() + 1);
                100.0
            })
        };

        run(&mut cache, epoch());
        run(&mut cache, epoch());
        assert_eq!(computes.get(), 1);

        // Width change (dir-listing height depends on it).
        run(
            &mut cache,
            HeightCacheEpoch::new(14.0, 400.0, DirView::Grid, &Theme::dark()),
        );
        assert_eq!(computes.get(), 2, "width change must invalidate");

        // Font metrics change.
        run(
            &mut cache,
            HeightCacheEpoch::new(16.0, 400.0, DirView::Grid, &Theme::dark()),
        );
        assert_eq!(computes.get(), 3, "cell-height change must invalidate");

        // Theme change.
        run(
            &mut cache,
            HeightCacheEpoch::new(16.0, 400.0, DirView::Grid, &Theme::light()),
        );
        assert_eq!(computes.get(), 4, "theme change must invalidate");

        // Dir view toggle.
        run(
            &mut cache,
            HeightCacheEpoch::new(16.0, 400.0, DirView::List, &Theme::light()),
        );
        assert_eq!(computes.get(), 5, "dir-view change must invalidate");
    }

    #[test]
    fn running_blocks_are_never_cached() {
        let mut cache = CompletedHeightCache::new();
        let mut block = Block::new(1, "yes".to_string(), PathBuf::new(), 24, 80);
        assert!(block.emulator.is_some());
        let computes = Cell::new(0);
        for _ in 0..3 {
            cache.estimate(&block, epoch(), |_| {
                computes.set(computes.get() + 1);
                100.0
            });
        }
        assert_eq!(computes.get(), 3);
        assert_eq!(cache.len(), 0);

        // Once snapshotted it becomes cacheable.
        block.emulator = None;
        block.status = BlockStatus::Completed { exit_code: Some(0) };
        cache.estimate(&block, epoch(), |_| {
            computes.set(computes.get() + 1);
            100.0
        });
        cache.estimate(&block, epoch(), |_| {
            computes.set(computes.get() + 1);
            100.0
        });
        assert_eq!(computes.get(), 4);
    }

    #[test]
    fn retain_blocks_prunes_removed_blocks() {
        let mut cache = CompletedHeightCache::new();
        for id in [1usize, 2, 3] {
            let block = completed_block(id, vec![line("x")]);
            cache.estimate(&block, epoch(), |_| 50.0);
        }
        assert_eq!(cache.len(), 3);
        cache.retain_blocks(&HashSet::from([2usize]));
        assert_eq!(cache.len(), 1);
    }
}
