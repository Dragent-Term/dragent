//! Draws the field of terminal prompt marks behind the start and set-up
//! screens. Every mark is one of a few small white masks, made once and
//! tinted by the graphics card, so a frame costs no drawing here.

use std::cell::RefCell;
use std::sync::Arc;

use dragent_aurora::marks::{mask, mask_size, Mark, STEPS};
use dragent_aurora::Raster;
use warpui::color::ColorU;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::PaintContext;
use warpui_core::image_cache::StaticImage;

use crate::theme::Theme;

/// Pixels a point in the masks: sharp on a high-density display.
const MASK_SCALE: f32 = 2.0;

thread_local! {
    static MASKS: RefCell<Vec<Arc<StaticImage>>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn image(raster: Raster) -> Option<Arc<StaticImage>> {
    StaticImage::from_rgba(raster.width, raster.height, raster.pixels).map(Arc::new)
}

fn tint(from: ColorU, to: ColorU, heat: f32, alpha: f32) -> ColorU {
    let part = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * heat).round() as u8;
    ColorU::new(
        part(from.r, to.r),
        part(from.g, to.g),
        part(from.b, to.b),
        (alpha * 255.0).round() as u8,
    )
}

/// Paint `marks`, placed from `origin`.
pub(crate) fn paint(origin: Vector2F, marks: &[Mark], theme: &Theme, ctx: &mut PaintContext) {
    let masks = MASKS.with(|masks| {
        let mut masks = masks.borrow_mut();
        if masks.is_empty() {
            *masks = (0..STEPS)
                .filter_map(|step| image(mask(step, MASK_SCALE)))
                .collect();
        }
        masks.clone()
    });
    let [dim, lit] = theme.prompt_marks();
    for mark in marks {
        let step = mark.step();
        let Some(mask) = masks.get(step) else {
            continue;
        };
        let (width, height) = mask_size(step);
        let at = origin + vec2f(mark.x.round(), (mark.y - height / 2.0).round());
        ctx.scene.draw_icon_without_hit_recording(
            RectF::new(at, vec2f(width, height)),
            mask.clone(),
            1.0,
            tint(dim, lit, mark.heat(), mark.alpha()),
        );
    }
}
