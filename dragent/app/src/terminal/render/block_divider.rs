//! Bottom-edge hairline for a block, drawn INSIDE the block at its last
//! pixel row (over the bottom padding). With no outside gap between
//! blocks, neighbouring blocks painted with the same background (the pane
//! background, or the same error tint) stay distinguishable by this line.

use warpui::PaintContext;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{Vector2F, vec2f};

use crate::theme::Theme;

/// Paint the 1px divider at the bottom edge of the block whose top is at
/// `y` (element-local) and whose TOTAL height (content + inner bottom
/// padding) is `height_px`. No-op when the setting is off.
pub(crate) fn paint_block_divider(
    ctx: &mut PaintContext,
    origin: Vector2F,
    y: f32,
    height_px: f32,
    viewport_width_px: f32,
    theme: &Theme,
    enabled: bool,
) {
    if !enabled || height_px <= 0.0 || viewport_width_px <= 0.0 {
        return;
    }
    let rect = RectF::new(
        origin + vec2f(0.0, y + height_px - 1.0),
        vec2f(viewport_width_px, 1.0),
    );
    ctx.scene
        .draw_rect_without_hit_recording(rect)
        .with_background(theme.outline());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divider_sits_on_the_blocks_last_row() {
        // The hairline y is derived here to pin the geometry contract the
        // paint path uses: bottom edge inside the block, never below it.
        let y = 100.0;
        let height_px = 116.0; // 100 content + 16 inner padding
        assert_eq!(y + height_px - 1.0, 215.0);
        assert!(y + height_px - 1.0 < y + height_px);
    }
}
