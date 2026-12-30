//! Property + scaling tests for the incremental block-height index.
//!
//! The property test drives a `BlockHeightIndex` with random point
//! updates (the splice setters) and random structural rebuilds. The
//! oracle is a plain `Vec<BlockListEntry>` captured from a fresh
//! structural rebuild and then mutated entry-by-entry — the simplest
//! possible model of the documented semantics — and offsets/totals
//! are recomputed from that vec with independent loops. The timing
//! test asserts the per-tick splice cost does not scale with block
//! count (50 vs 500 blocks) and beats a full rebuild by a wide margin.

use std::collections::HashMap;
use crate::test_clock::Worked;

use super::block_height_tree::{
    BlockHeightIndex, BlockListEntry, ChronologicalEntryData, BLOCK_BOTTOM_PADDING_PX,
};

fn assert_close(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < 0.01,
        "{what}: incremental {actual} vs oracle {expected}"
    );
}

fn entry_key(entry: &BlockListEntry) -> String {
    format!("{entry:?}")
}

/// Independent reimplementation of the visible-window scan over a
/// plain entry vec, including the historical `tree_index` rule
/// (count of entries whose top lies above `scroll_top`).
fn expected_visible(
    expected: &[BlockListEntry],
    scroll_top: f32,
    viewport_height: f32,
) -> Vec<(usize, String, f32, f32)> {
    let scroll_bottom = scroll_top + viewport_height;
    let mut tops: Vec<f32> = Vec::with_capacity(expected.len());
    let mut y = 0.0f32;
    for entry in expected {
        tops.push(y);
        y += entry.height_px();
    }
    let count_before = tops.iter().filter(|&&top| top < scroll_top).count();
    let mut out = Vec::new();
    let mut tree_index = count_before;
    for (i, entry) in expected.iter().enumerate() {
        let top = tops[i];
        if top + entry.height_px() <= scroll_top {
            continue;
        }
        if top >= scroll_bottom {
            break;
        }
        out.push((
            tree_index,
            entry_key(entry),
            top,
            (scroll_top - top).max(0.0),
        ));
        tree_index += 1;
    }
    out
}

fn expected_first_visible(expected: &[BlockListEntry], scroll_top: f32) -> Option<(usize, f32)> {
    let mut y = 0.0f32;
    for entry in expected {
        if let BlockListEntry::Block { block_id, .. } = entry {
            if y + entry.height_px() > scroll_top {
                return Some((*block_id, (scroll_top - y).max(0.0)));
            }
        }
        y += entry.height_px();
    }
    None
}

fn assert_matches_oracle(incremental: &BlockHeightIndex, expected: &[BlockListEntry], step: usize) {
    assert_eq!(
        incremental
            .entries_snapshot()
            .iter()
            .map(entry_key)
            .collect::<Vec<_>>(),
        expected.iter().map(entry_key).collect::<Vec<_>>(),
        "entries diverged at step {step}"
    );
    assert_eq!(
        incremental.entry_count(),
        expected.len(),
        "entry_count diverged at step {step}"
    );
    let expected_total: f32 = expected.iter().map(|e| e.height_px()).sum();
    assert_close(
        incremental.total_height_px(),
        expected_total,
        "total_height_px",
    );

    for scroll_top in [
        0.0,
        1.0,
        expected_total * 0.37,
        expected_total * 0.99,
        expected_total,
        expected_total + 50.0,
    ] {
        let got = incremental.visible_entries(scroll_top, 500.0);
        let want = expected_visible(expected, scroll_top, 500.0);
        assert_eq!(
            got.len(),
            want.len(),
            "visible len at scroll {scroll_top}, step {step}"
        );
        for (g, (w_idx, w_entry, w_top, w_part)) in got.iter().zip(want.iter()) {
            assert_eq!(
                g.tree_index, *w_idx,
                "tree_index at scroll {scroll_top}, step {step}"
            );
            assert_eq!(
                entry_key(&g.entry),
                *w_entry,
                "visible entry at scroll {scroll_top}, step {step}"
            );
            assert_close(g.content_top_px, *w_top, "content_top_px");
            assert_close(g.partial_offset_px, *w_part, "partial_offset_px");
        }
    }

    let mut y = 0.0f32;
    for entry in expected {
        match entry {
            BlockListEntry::Block {
                block_id,
                height_px,
            } => {
                // Entry heights are TOTAL (content + inner bottom padding);
                // the content getter subtracts the padding back off.
                assert_eq!(
                    incremental.block_height_px(*block_id),
                    Some(*height_px),
                    "block height {block_id}, step {step}"
                );
                assert_eq!(
                    incremental.block_content_height_px(*block_id),
                    Some(height_px - BLOCK_BOTTOM_PADDING_PX),
                    "block content height {block_id}, step {step}"
                );
                assert_close(
                    incremental.block_top_px(*block_id).unwrap(),
                    y,
                    "block_top_px",
                );
            }
            BlockListEntry::AgentBlock {
                agent_block_id,
                height_px,
            } => {
                assert_eq!(
                    incremental.agent_block_height_px(*agent_block_id),
                    Some(*height_px),
                    "agent height {agent_block_id}, step {step}"
                );
                assert_eq!(
                    incremental.agent_block_content_height_px(*agent_block_id),
                    Some(height_px - BLOCK_BOTTOM_PADDING_PX),
                    "agent content height {agent_block_id}, step {step}"
                );
            }
            BlockListEntry::Bootstrap { .. } => {
                assert_close(
                    incremental.block_top_px(usize::MAX).unwrap(),
                    y,
                    "bootstrap top",
                );
            }
            BlockListEntry::LivePrompt { .. } => {
                assert_close(
                    incremental.block_top_px(usize::MAX - 1).unwrap(),
                    y,
                    "live prompt top",
                );
            }
            _ => {}
        }
        y += entry.height_px();
    }

    let expected_gap = {
        let mut gy = 0.0f32;
        let mut found = None;
        for entry in expected {
            if let BlockListEntry::ViewportClearGap { height_px } = entry {
                found = Some((gy, *height_px));
                break;
            }
            gy += entry.height_px();
        }
        found
    };
    match (incremental.viewport_clear_gap(), expected_gap) {
        (Some((gt, gh)), Some((wt, wh))) => {
            assert_close(gt, wt, "clear gap top");
            assert_close(gh, wh, "clear gap height");
        }
        (g, w) => assert_eq!(g, w, "clear gap presence, step {step}"),
    }

    for scroll_top in [0.0, expected_total * 0.5, expected_total * 0.123] {
        match (
            incremental.first_visible_block_at(scroll_top),
            expected_first_visible(expected, scroll_top),
        ) {
            (Some((g_id, g_partial)), Some((w_id, w_partial))) => {
                assert_eq!(
                    g_id, w_id,
                    "first visible block id at {scroll_top}, step {step}"
                );
                assert_close(g_partial, w_partial, "first visible partial");
            }
            (g, w) => assert_eq!(g, w, "first_visible_block_at {scroll_top}, step {step}"),
        }
    }
}

/// Heights + scalars that feed a structural rebuild, plus the oracle
/// entry vec derived from the last rebuild and mutated by point
/// updates (find-by-id height replacement, absent = no-op).
struct Mirror {
    entries: Vec<ChronologicalEntryData>,
    shell_heights: HashMap<usize, f32>,
    agent_heights: HashMap<usize, f32>,
    bootstrap: f32,
    gap: f32,
    gap_before_id: Option<usize>,
    gap_after_all: bool,
    gap_before_order_ms: Option<i64>,
    live_prompt: f32,
    expected: Vec<BlockListEntry>,
}

impl Mirror {
    fn reference_index(&self) -> BlockHeightIndex {
        let entries: Vec<ChronologicalEntryData> = self
            .entries
            .iter()
            .map(|entry| match *entry {
                ChronologicalEntryData::Block {
                    block_id, order_ms, ..
                } => ChronologicalEntryData::Block {
                    block_id,
                    height_px: self.shell_heights[&block_id],
                    order_ms,
                },
                ChronologicalEntryData::AgentBlock {
                    agent_block_id,
                    order_ms,
                    ..
                } => ChronologicalEntryData::AgentBlock {
                    agent_block_id,
                    height_px: self.agent_heights[&agent_block_id],
                    order_ms,
                },
            })
            .collect();
        let mut index = BlockHeightIndex::new();
        index.rebuild_from_entries(
            self.bootstrap,
            self.gap,
            self.gap_before_id,
            self.gap_after_all,
            self.live_prompt,
            self.gap_before_order_ms,
            &entries,
            BLOCK_BOTTOM_PADDING_PX,
        );
        index
    }

    /// Structural rebuild: both the index under test and the oracle
    /// restart from the same freshly assembled entry list.
    fn structural_rebuild(&mut self, index: &mut BlockHeightIndex) {
        *index = self.reference_index();
        self.expected = index.entries_snapshot();
    }

    fn apply_shell(&mut self, block_id: usize, height_px: f32) {
        self.shell_heights.insert(block_id, height_px);
        for entry in &mut self.expected {
            if let BlockListEntry::Block {
                block_id: id,
                height_px: h,
            } = entry
            {
                if *id == block_id {
                    // Oracle stores TOTAL heights, like the index entry.
                    *h = height_px + BLOCK_BOTTOM_PADDING_PX;
                }
            }
        }
    }

    fn apply_agent(&mut self, agent_block_id: usize, height_px: f32) {
        self.agent_heights.insert(agent_block_id, height_px);
        for entry in &mut self.expected {
            if let BlockListEntry::AgentBlock {
                agent_block_id: id,
                height_px: h,
            } = entry
            {
                if *id == agent_block_id {
                    *h = height_px + BLOCK_BOTTOM_PADDING_PX;
                }
            }
        }
    }

    fn apply_bootstrap(&mut self, height_px: f32) {
        self.bootstrap = height_px;
        for entry in &mut self.expected {
            if let BlockListEntry::Bootstrap { height_px: h } = entry {
                *h = height_px;
            }
        }
    }

    fn apply_gap(&mut self, height_px: f32) {
        self.gap = height_px;
        for entry in &mut self.expected {
            if let BlockListEntry::ViewportClearGap { height_px: h } = entry {
                *h = height_px;
            }
        }
    }

    fn apply_live_prompt(&mut self, height_px: f32) {
        self.live_prompt = height_px;
        for entry in &mut self.expected {
            if let BlockListEntry::LivePrompt { height_px: h } = entry {
                *h = height_px;
            }
        }
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn height(&mut self) -> f32 {
        // Include zero heights: they exercise the seek-bias edges.
        // Multiples of 0.5 keep every prefix sum exact in f32.
        (self.below(401) as f32) * 1.5
    }
}

fn run_scenario(seed: u64, gap_after_all: bool, gap_before_index: Option<usize>) {
    let mut rng = Rng(seed);
    let mut mirror = Mirror {
        entries: Vec::new(),
        shell_heights: HashMap::new(),
        agent_heights: HashMap::new(),
        bootstrap: 64.0,
        gap: 120.0,
        gap_before_id: None,
        gap_after_all,
        gap_before_order_ms: None,
        live_prompt: 28.0,
        expected: Vec::new(),
    };
    // Interleaved shell/agent entries with distinct creation orders.
    let mut order_ms: i64 = 10;
    for i in 0..6 {
        let block_id = i + 1;
        let height_px = 40.0 + (i as f32) * 17.0;
        mirror.shell_heights.insert(block_id, height_px);
        mirror.entries.push(ChronologicalEntryData::Block {
            block_id,
            height_px,
            order_ms,
        });
        order_ms += 10;
        if i % 2 == 0 {
            let agent_block_id = 100 + i;
            let agent_height = 90.0 + (i as f32) * 11.0;
            mirror.agent_heights.insert(agent_block_id, agent_height);
            mirror.entries.push(ChronologicalEntryData::AgentBlock {
                agent_block_id,
                height_px: agent_height,
                order_ms,
            });
            order_ms += 10;
        }
    }
    if !gap_after_all {
        if let Some(idx) = gap_before_index {
            // A `before` id suppresses the front-of-list gap insertion
            // so the order-anchor mid-list placement is exercised.
            mirror.gap_before_id = Some(1);
            let anchor = mirror.entries[idx.min(mirror.entries.len() - 1)];
            mirror.gap_before_order_ms = Some(match anchor {
                ChronologicalEntryData::Block { order_ms, .. } => order_ms,
                ChronologicalEntryData::AgentBlock { order_ms, .. } => order_ms,
            });
        }
    }

    let mut incremental = BlockHeightIndex::new();
    mirror.structural_rebuild(&mut incremental);
    assert_matches_oracle(&incremental, &mirror.expected, 0);

    let shell_ids: Vec<usize> = mirror.shell_heights.keys().copied().collect();
    let agent_ids: Vec<usize> = mirror.agent_heights.keys().copied().collect();

    for step in 1..=400 {
        match rng.below(10) {
            0 | 1 | 2 => {
                let id = shell_ids[rng.below(shell_ids.len())];
                let h = rng.height();
                incremental.set_block_height(id, h);
                mirror.apply_shell(id, h);
            }
            3 => {
                let id = agent_ids[rng.below(agent_ids.len())];
                let h = rng.height();
                incremental.set_agent_block_height(id, h);
                mirror.apply_agent(id, h);
            }
            4 => {
                let h = rng.height();
                incremental.set_live_prompt_height(h);
                mirror.apply_live_prompt(h);
            }
            5 => {
                let h = rng.height();
                incremental.set_clear_gap_height(h);
                mirror.apply_gap(h);
            }
            6 => {
                let h = rng.height();
                incremental.set_bootstrap_height(h);
                mirror.apply_bootstrap(h);
            }
            7 => {
                // Absent ids are no-ops on both sides.
                incremental.set_block_height(999_999, 10.0);
                incremental.set_agent_block_height(999_999, 10.0);
            }
            8 => {
                // Structural rebuild after mutating scalars/heights.
                mirror.bootstrap = rng.height();
                mirror.gap = rng.height();
                mirror.live_prompt = rng.height();
                for id in &shell_ids {
                    let h = rng.height();
                    mirror.shell_heights.insert(*id, h);
                }
                mirror.structural_rebuild(&mut incremental);
            }
            _ => {
                // Structural rebuild with an entry removed then
                // restored, exercising position-map rebuilds.
                if mirror.entries.len() > 3 {
                    let removed = mirror.entries.remove(1);
                    mirror.structural_rebuild(&mut incremental);
                    assert_matches_oracle(&incremental, &mirror.expected, step);
                    mirror.entries.insert(1, removed);
                }
                mirror.structural_rebuild(&mut incremental);
            }
        }
        assert_matches_oracle(&incremental, &mirror.expected, step);
    }
}

#[test]
fn incremental_splices_match_full_rebuild_on_random_sequences() {
    run_scenario(0x853c_49e6_748f_ea9b, false, Some(2));
    run_scenario(0xda94_076f_a7a0_07e9, false, None);
    run_scenario(0x1234_5678_9abc_def0, true, None);
    run_scenario(0x0bad_5eed_0ddc_0ffe, false, Some(0));
}

fn build_index(
    block_count: usize,
    height_px: f32,
) -> (BlockHeightIndex, Vec<ChronologicalEntryData>) {
    let entries: Vec<ChronologicalEntryData> = (1..=block_count)
        .map(|i| ChronologicalEntryData::Block {
            block_id: i,
            height_px,
            order_ms: i as i64,
        })
        .collect();
    let mut index = BlockHeightIndex::new();
    index.rebuild_from_entries(
        0.0,
        0.0,
        None,
        false,
        0.0,
        None,
        &entries,
        BLOCK_BOTTOM_PADDING_PX,
    );
    (index, entries)
}

fn best_splice_seconds(block_count: usize) -> (f64, f64) {
    let (mut index, entries) = build_index(block_count, 100.0);
    let last_id = block_count;
    // Warm up (cursor/append paths, allocator).
    for i in 0..2_000 {
        index.set_block_height(last_id, 100.0 + (i % 7) as f32);
    }
    let mut best_splice = f64::INFINITY;
    for _ in 0..5 {
        let started = Worked::now();
        for i in 0..20_000 {
            index.set_block_height(last_id, 100.0 + (i % 7) as f32);
        }
        best_splice = best_splice.min(started.elapsed().as_secs_f64());
    }
    let per_splice_us = best_splice / 20_000.0 * 1e6;

    // Full rebuild over the same entries, for contrast.
    let mut best_rebuild = f64::INFINITY;
    for _ in 0..3 {
        let started = Worked::now();
        for _ in 0..200 {
            let mut fresh = BlockHeightIndex::new();
            fresh.rebuild_from_entries(
                0.0,
                0.0,
                None,
                false,
                0.0,
                None,
                &entries,
                BLOCK_BOTTOM_PADDING_PX,
            );
            std::hint::black_box(fresh.total_height_px());
        }
        best_rebuild = best_rebuild.min(started.elapsed().as_secs_f64());
    }
    let per_rebuild_us = best_rebuild / 200.0 * 1e6;
    (per_splice_us, per_rebuild_us)
}

#[test]
fn splice_cost_does_not_scale_with_block_count() {
    // What else runs only ever makes it slower: the least of several rounds
    // is what it costs.
    let (mut splice_50, mut rebuild_50) = best_splice_seconds(50);
    let (mut splice_500, mut rebuild_500) = best_splice_seconds(500);
    for _ in 0..10 {
        if splice_500 < splice_50 * 4.0 && splice_500 * 5.0 < rebuild_500 && splice_50 * 3.0 < rebuild_50 {
            break;
        }
        let (splice, rebuild) = best_splice_seconds(50);
        (splice_50, rebuild_50) = (splice_50.min(splice), rebuild_50.min(rebuild));
        let (splice, rebuild) = best_splice_seconds(500);
        (splice_500, rebuild_500) = (splice_500.min(splice), rebuild_500.min(rebuild));
    }
    eprintln!(
        "[height-index timing] 50 blocks: splice {splice_50:.3}us rebuild {rebuild_50:.3}us | \
         500 blocks: splice {splice_500:.3}us rebuild {rebuild_500:.3}us"
    );
    assert!(
        splice_500 < splice_50 * 4.0,
        "splice cost scaled with block count: 50={splice_50:.3}us 500={splice_500:.3}us"
    );
    assert!(
        splice_500 * 5.0 < rebuild_500,
        "splice must be far cheaper than a full rebuild at 500 blocks: splice {splice_500:.3}us rebuild {rebuild_500:.3}us"
    );
    // At 50 blocks a rebuild is already cheap in absolute terms, so
    // the margin there is thinner (constant splice overhead); the
    // 500-block comparison above is the load-bearing one.
    assert!(
        splice_50 * 3.0 < rebuild_50,
        "splice must be cheaper than a full rebuild at 50 blocks: splice {splice_50:.3}us rebuild {rebuild_50:.3}us"
    );
}
