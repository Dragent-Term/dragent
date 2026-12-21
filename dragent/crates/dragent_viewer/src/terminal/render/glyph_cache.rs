//! Per-pane glyph caches for the scene cell painter.
//!
//! Two maps:
//! - per-char, keyed by `(char, FontId)`. The `FontId` is selected from the
//!   span's SGR flags (see `cell_painter::font_properties_for_flags`), so it
//!   already encodes the bold/italic variant — a bold `a` and a regular `a`
//!   resolve through different fonts and never collide here.
//! - per-cluster, keyed by `(cluster, FontId, font_size)` for grapheme
//!   clusters (combining marks, ZWJ emoji sequences, skin tones, flags,
//!   keycaps). A cluster is shaped as one string through the platform text
//!   layout system (Core Text on macOS, cosmic-text advanced shaping on
//!   Windows/Linux via winit), so font fallback and ligature/emoji joining
//!   produce the single glyph the platform would draw for that text. Where
//!   a backend cannot shape (its layout returns no glyphs, e.g. the test
//!   delegate), the cache falls back to replaying per-char glyphs.

use std::collections::HashMap;
use std::rc::Rc;

use warpui::fonts::{Cache as FontCache, FamilyId, FontId, GlyphId, Properties};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui_core::platform::LineStyle;
use warpui_core::text_layout::{ClipConfig, Line, StyleAndFont, TextStyle};

/// Above this many cached chars the map is dropped wholesale — glyphs are
/// cheap to re-resolve and a long-lived pane should not grow without bound.
const CHAR_CACHE_CAP: usize = 16_384;
/// Above this many cached clusters the string map is dropped wholesale.
const CLUSTER_CACHE_CAP: usize = 4_096;

/// One glyph of a shaped cluster: ids to draw, plus its offset from the
/// cluster origin along the baseline (zero for the per-char fallback).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub glyph: GlyphId,
    pub font: FontId,
    pub offset: Vector2F,
}

/// Cache key for a shaped cluster: the cluster text, the selected font
/// (which encodes family + bold/italic style) and the font size (shaped
/// offsets scale with size, so different sizes never share an entry).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClusterKey {
    pub cluster: String,
    pub font: FontId,
    pub font_size_bits: u32,
}

impl ClusterKey {
    pub fn new(cluster: &str, font: FontId, font_size: f32) -> Self {
        Self {
            cluster: cluster.to_string(),
            font,
            font_size_bits: font_size.to_bits(),
        }
    }
}

/// Extract shaped glyphs (with baseline offsets) from a laid-out line.
/// Returns `None` when the backend reported missing glyphs or produced no
/// glyphs at all — the caller then falls back to per-char resolution.
pub fn shaped_glyphs_from_line(line: &Line) -> Option<Vec<ShapedGlyph>> {
    if !line.chars_with_missing_glyphs.is_empty() {
        return None;
    }
    let mut glyphs = Vec::new();
    for run in &line.runs {
        for glyph in &run.glyphs {
            glyphs.push(ShapedGlyph {
                glyph: glyph.id,
                font: run.font_id,
                offset: glyph.position_along_baseline,
            });
        }
    }
    if glyphs.is_empty() {
        None
    } else {
        Some(glyphs)
    }
}

#[derive(Default)]
pub struct CellGlyphCache {
    cache: HashMap<(char, FontId), Option<(GlyphId, FontId)>>,
    clusters: HashMap<ClusterKey, Rc<Vec<ShapedGlyph>>>,
}

impl CellGlyphCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(
        &mut self,
        font_cache: &FontCache,
        font_id: FontId,
        ch: char,
    ) -> Option<(GlyphId, FontId)> {
        if let Some(hit) = self.cache.get(&(ch, font_id)) {
            return *hit;
        }
        if self.cache.len() >= CHAR_CACHE_CAP {
            self.cache.clear();
        }
        let resolved = font_cache.glyph_for_char(font_id, ch, true);
        self.cache.insert((ch, font_id), resolved);
        resolved
    }

    /// Shaped glyphs for a whole grapheme cluster string.
    ///
    /// Shaping goes through `font_cache`'s text layout system with the
    /// cluster's family/style, so platform fallback fonts (Apple Color
    /// Emoji and friends) join ZWJ/skin-tone/flag sequences into the single
    /// glyph they represent. The returned run is drawn by the painter at
    /// the cluster's origin, each glyph offset along the baseline by its
    /// shaped position (the cluster's terminal-column width comes from the
    /// painter, not from shaped advances).
    ///
    /// Falls back to per-char glyphs (zero offsets, missing chars skipped)
    /// when the backend cannot shape this cluster.
    pub fn get_cluster(
        &mut self,
        font_cache: &FontCache,
        family: FamilyId,
        properties: Properties,
        font_id: FontId,
        font_size: f32,
        cluster: &str,
    ) -> Rc<Vec<ShapedGlyph>> {
        let key = ClusterKey::new(cluster, font_id, font_size);
        if let Some(hit) = self.clusters.get(&key) {
            return Rc::clone(hit);
        }
        let glyphs =
            self.shape_cluster(font_cache, family, properties, font_id, font_size, cluster);
        if self.clusters.len() >= CLUSTER_CACHE_CAP {
            self.clusters.clear();
        }
        let cached = Rc::new(glyphs);
        self.clusters.insert(key, Rc::clone(&cached));
        cached
    }

    fn shape_cluster(
        &mut self,
        font_cache: &FontCache,
        family: FamilyId,
        properties: Properties,
        font_id: FontId,
        font_size: f32,
        cluster: &str,
    ) -> Vec<ShapedGlyph> {
        let line_style = LineStyle {
            font_size,
            line_height_ratio: 1.0,
            baseline_ratio: 0.8,
            fixed_width_tab_size: None,
        };
        let style_runs = [(
            0..cluster.len(),
            StyleAndFont::new(family, properties, TextStyle::default()),
        )];
        let line = font_cache.text_layout_system().layout_line(
            cluster,
            line_style,
            &style_runs,
            1_000_000.0,
            ClipConfig::default(),
        );
        if let Some(shaped) = shaped_glyphs_from_line(&line) {
            return shaped;
        }
        // Backend cannot shape (or reported missing glyphs): replay the
        // per-char glyphs at the cluster origin, as before.
        let mut glyphs = Vec::with_capacity(cluster.chars().count());
        for ch in cluster.chars() {
            if let Some((glyph, font)) = self.get(font_cache, font_id, ch) {
                glyphs.push(ShapedGlyph {
                    glyph,
                    font,
                    offset: vec2f(0.0, 0.0),
                });
            }
        }
        glyphs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use warpui_core::text_layout::{Glyph, Run};

    fn run(font: FontId, glyphs: Vec<(u32, f32)>) -> Run {
        Run {
            font_id: font,
            glyphs: glyphs
                .into_iter()
                .map(|(id, x)| Glyph {
                    id,
                    position_along_baseline: vec2f(x, 0.0),
                    index: 0,
                    width: 10.0,
                })
                .collect(),
            styles: TextStyle::default(),
            width: 10.0,
        }
    }

    #[test]
    fn cluster_key_distinguishes_cluster_font_and_size() {
        let a = ClusterKey::new("👨‍👩‍👧", FontId(1), 13.0);
        assert_eq!(a, ClusterKey::new("👨‍👩‍👧", FontId(1), 13.0));
        assert_ne!(a, ClusterKey::new("👨‍👩‍👧", FontId(2), 13.0), "style/font");
        assert_ne!(a, ClusterKey::new("👨‍👩‍👧", FontId(1), 14.0), "size");
        assert_ne!(a, ClusterKey::new("👍🏽", FontId(1), 13.0), "cluster text");
        // HashMap behaviour: equal keys hit, different keys miss.
        let mut map: HashMap<ClusterKey, u32> = HashMap::new();
        map.insert(a.clone(), 7);
        assert_eq!(map.get(&ClusterKey::new("👨‍👩‍👧", FontId(1), 13.0)), Some(&7));
        assert_eq!(map.get(&ClusterKey::new("👨‍👩‍👧", FontId(1), 12.0)), None);
    }

    #[test]
    fn shaped_glyphs_extract_runs_with_offsets() {
        // A ZWJ family shaped to one emoji glyph in a fallback font.
        let mut line = Line::default();
        line.runs = vec![run(FontId(9), vec![(42, 0.0)])];
        let glyphs = shaped_glyphs_from_line(&line).expect("shaped");
        assert_eq!(glyphs.len(), 1);
        assert_eq!(glyphs[0].glyph, 42);
        assert_eq!(glyphs[0].font, FontId(9));
        assert_eq!(glyphs[0].offset, vec2f(0.0, 0.0));

        // Multi-glyph runs keep their baseline offsets and order.
        let mut line = Line::default();
        line.runs = vec![
            run(FontId(1), vec![(1, 0.0), (2, 8.0)]),
            run(FontId(2), vec![(3, 16.0)]),
        ];
        let glyphs = shaped_glyphs_from_line(&line).expect("shaped");
        assert_eq!(
            glyphs.iter().map(|g| (g.glyph, g.font)).collect::<Vec<_>>(),
            vec![(1, FontId(1)), (2, FontId(1)), (3, FontId(2))]
        );
        assert_eq!(glyphs[2].offset, vec2f(16.0, 0.0));
    }

    #[test]
    fn shaped_glyphs_reject_missing_or_empty_layouts() {
        // Backends that cannot shape (test delegate, wasm fallbacks) return
        // an empty line; missing-glyph reports likewise fall back per-char.
        assert!(shaped_glyphs_from_line(&Line::default()).is_none());
        let mut line = Line::default();
        line.runs = vec![run(FontId(1), vec![(1, 0.0)])];
        line.chars_with_missing_glyphs = vec!['👨'];
        assert!(shaped_glyphs_from_line(&line).is_none());
    }
}
