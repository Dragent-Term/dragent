//! Behind the set-up screens: Dragent's mark drawn large as a band of
//! threads, in front of a field of prompt marks. The light rolls slowly
//! over the marks and sparks run along the threads; with reduced motion
//! both stand still.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use dragent_aurora::fold::{self, Look};
use dragent_aurora::marks::Field;
use warpui::color::ColorU;
use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::image_cache::StaticImage;
use warpui_core::scene::CornerRadius;
use warpui_core::ClipBounds;

use crate::theme::Theme;
use crate::workspace::ambient_background::{clock, motion_enabled};
use crate::workspace::prompt_marks;

/// Room beside and under the first screen's words, and how wide they get.
pub const INTRO_LEFT: f32 = 128.0;
pub const INTRO_MARGIN: f32 = 80.0;
pub const INTRO_WORDS_WIDTH: f32 = 380.0;

/// Smooth enough for the sparks, half the work of every frame.
const FRAME: Duration = Duration::from_millis(33);
/// With the app in the background: only enough to keep the loop alive.
const BACKGROUND_FRAME: Duration = Duration::from_secs(1);
/// Pixels a point: sharp on a high-density display.
const SHARP: f32 = 2.0;
/// The band is drawn anew when its size has changed by this much; between
/// two steps the last one is stretched a little.
const SIZE_STEP: f32 = 0.05;
/// No larger than this, in pixels a unit, however large the window.
const LARGEST: f32 = 6.0;

struct Drawn {
    look: Look,
    scale: f32,
    band: Arc<StaticImage>,
    glow: Arc<StaticImage>,
    spark: Arc<StaticImage>,
}

thread_local! {
    static DRAWN: RefCell<Option<Arc<Drawn>>> = const { RefCell::new(None) };
}

/// Let go of the pictures once the set-up is over.
pub fn forget() {
    DRAWN.with(|drawn| drawn.borrow_mut().take());
}

fn look(theme: &Theme) -> Look {
    let rgb = |c: ColorU| [c.r, c.g, c.b];
    let [coming, going, leaving] = theme.mark_threads().map(|pair| pair.map(rgb));
    Look {
        coming,
        going,
        leaving,
        page: rgb(theme.solid_bg()),
    }
}

fn drawn(theme: &Theme, unit: f32) -> Option<Arc<Drawn>> {
    let look = look(theme);
    let scale = ((unit * SHARP / SIZE_STEP).round() * SIZE_STEP).clamp(SIZE_STEP, LARGEST);
    let last = DRAWN.with(|drawn| drawn.borrow().clone());
    if let Some(last) = last.filter(|last| last.look == look && last.scale == scale) {
        return Some(last);
    }
    let new = Arc::new(Drawn {
        band: prompt_marks::image(fold::render(scale, &look))?,
        glow: prompt_marks::image(fold::glow(256))?,
        spark: prompt_marks::image(fold::spark(scale))?,
        look,
        scale,
    });
    DRAWN.with(|drawn| *drawn.borrow_mut() = Some(new.clone()));
    Some(new)
}

/// Where the mark goes: how many points a unit of its drawing is, and where
/// the drawing's corner lies.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    unit: f32,
    corner: Vector2F,
    /// The part of the screen kept clear of prompt marks, for the words.
    clearing: [(f32, f32); 2],
}

/// Over the whole window: the mark on the right, the words at the bottom
/// left.
fn whole(size: Vector2F) -> Place {
    let (w, h) = (size.x(), size.y());
    // Never so large that the band runs far behind the words: only its
    // faded end may.
    let words = 72.0 + INTRO_WORDS_WIDTH;
    let unit = (w / 712.0).max(h / 445.0).min((w - words) / 412.0).max(0.5);
    let corner = vec2f(w - 712.0 * unit, (h - 445.0 * unit) / 2.0);
    let clearing = [
        (w * 0.18, h - 230.0),
        ((330.0 * unit).max(words), (230.0 * unit).max(400.0)),
    ];
    Place {
        unit,
        corner,
        clearing,
    }
}

/// In the narrow panel beside a step: the mark above, the words below.
fn beside(size: Vector2F) -> Place {
    let (w, h) = (size.x(), size.y());
    let unit = (w * 0.86 / 400.0).min(h * 0.44 / 250.0).max(0.4);
    // Its point a little inside the right edge, its foot above the words.
    let corner = vec2f(w * 0.93 - 687.0 * unit, h * 0.6 - 414.0 * unit);
    let clearing = [(w * 0.4, h - 130.0), (w * 0.95, 330.0)];
    Place {
        unit,
        corner,
        clearing,
    }
}

pub struct Backdrop {
    theme: Theme,
    place: fn(Vector2F) -> Place,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Backdrop {
    pub fn whole(theme: &Theme) -> Self {
        Self {
            theme: *theme,
            place: whole,
            size: None,
            origin: None,
        }
    }

    pub fn beside(theme: &Theme) -> Self {
        Self {
            theme: *theme,
            place: beside,
            size: None,
            origin: None,
        }
    }

    fn paint_all(
        &self,
        origin: Vector2F,
        size: Vector2F,
        bounds: RectF,
        time: f32,
        ctx: &mut PaintContext,
    ) {
        let place = (self.place)(size);
        let corner = origin + place.corner;
        let unit = place.unit;
        ctx.scene.start_layer(ClipBounds::BoundedBy(bounds));
        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(origin, size))
            .with_background(warpui::elements::Fill::Solid(self.theme.solid_bg()));
        let field = Field::around((size.x(), size.y()), time, unit, place.clearing);
        prompt_marks::paint(origin, &field.marks(), &self.theme, ctx);
        ctx.scene.stop_layer();
        let Some(drawn) = drawn(&self.theme, unit) else {
            return;
        };

        // Within a layer images are drawn before icons: the glow goes under
        // the band in a layer of its own, the sparks over it.
        let ((x, y), reach) = fold::GLOW;
        ctx.scene.start_layer(ClipBounds::BoundedBy(bounds));
        ctx.scene.draw_icon_without_hit_recording(
            RectF::new(
                corner + vec2f(x - reach, y - reach) * unit,
                vec2f(reach, reach) * 2.0 * unit,
            ),
            drawn.glow.clone(),
            1.0,
            self.theme.mark_glow(),
        );
        ctx.scene.stop_layer();
        ctx.scene.start_layer(ClipBounds::BoundedBy(bounds));
        let [left, top, right, bottom] = fold::BOUNDS;
        ctx.scene.draw_image(
            RectF::new(
                corner + vec2f(left, top) * unit,
                vec2f(right - left, bottom - top) * unit,
            ),
            drawn.band.clone(),
            1.0,
            CornerRadius::default(),
        );
        for ((x, y), bright) in fold::sparks(time) {
            let half = vec2f(fold::SPARK.0, fold::SPARK.1) / 2.0;
            let accent = self.theme.accent;
            ctx.scene.draw_icon_without_hit_recording(
                RectF::new(corner + (vec2f(x, y) - half) * unit, half * 2.0 * unit),
                drawn.spark.clone(),
                1.0,
                ColorU::new(accent.r, accent.g, accent.b, (bright * 255.0) as u8),
            );
        }
        ctx.scene.stop_layer();
    }
}

impl Element for Backdrop {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        _: &mut LayoutContext,
        _: &AppContext,
    ) -> Vector2F {
        let size = constraint.max;
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, _: &mut AfterLayoutContext, _: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let point = Point::from_vec2f(origin, ctx.scene.z_index());
        self.origin = Some(point);
        let size = self.size.unwrap_or_default();
        let Some(bounds) = ctx.scene.visible_rect(point, size) else {
            return;
        };
        if !(size.x() > 1.0 && size.y() > 1.0 && size.x().is_finite() && size.y().is_finite()) {
            return;
        }
        let moving = motion_enabled();
        self.paint_all(origin, size, bounds, clock(moving), ctx);
        if moving {
            let active = app.windows().app_is_active();
            ctx.repaint_after(if active { FRAME } else { BACKGROUND_FRAME });
        }
    }

    fn dispatch_event(
        &mut self,
        _: &DispatchedEvent,
        _: &mut EventContext,
        _: &AppContext,
    ) -> bool {
        false
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_keeps_clear_of_the_words() {
        for (w, h) in [
            (1000.0, 700.0),
            (1280.0, 800.0),
            (1440.0, 900.0),
            (2000.0, 1150.0),
            (1100.0, 1300.0),
        ] {
            let place = whole(vec2f(w, h));
            // Where the short stroke has faded out.
            let end = place.corner.x() + 300.0 * place.unit;
            assert!(
                end > INTRO_LEFT + INTRO_WORDS_WIDTH * 0.75,
                "{w}x{h}: {end}"
            );
            let point = place.corner.x() + 687.0 * place.unit;
            assert!(point < w, "its point is in the window");
        }
    }

    #[test]
    fn beside_a_step_the_mark_is_above_the_words() {
        for (w, h) in [(420.0, 700.0), (570.0, 900.0), (820.0, 1150.0)] {
            let place = beside(vec2f(w, h));
            assert!(
                place.corner.y() + 414.0 * place.unit <= h - 200.0,
                "{w}x{h}"
            );
            assert!(place.corner.x() + 687.0 * place.unit < w);
        }
    }

    #[test]
    fn the_band_is_drawn_once_for_a_size() {
        let theme = Theme::dark();
        let first = drawn(&theme, 1.0).unwrap();
        assert!(Arc::ptr_eq(&first, &drawn(&theme, 1.01).unwrap()));
        assert!(!Arc::ptr_eq(&first, &drawn(&theme, 1.2).unwrap()));
        assert!(!Arc::ptr_eq(&first, &drawn(&Theme::light(), 1.0).unwrap()));
        forget();
    }
}
