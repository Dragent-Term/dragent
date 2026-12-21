//! The left panel's slide on collapse / expand: 300 ms, cubic-bezier(0.32, 0.72, 0, 1).
//!
//! The panel keeps its full width while it slides; only the space it takes in
//! the row (and so the main area beside it) follows the eased fraction.

use std::time::Duration;

use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::ClipBounds;
use web_time::Instant;

pub(crate) const SLIDE_DURATION: Duration = Duration::from_millis(300);

/// A slide in flight: eases the shown fraction from `from` to `to`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slide {
    start: Instant,
    from: f32,
    to: f32,
}

impl Slide {
    pub(crate) fn new(from: f32, to: f32) -> Self {
        Self {
            start: Instant::now(),
            from,
            to,
        }
    }

    pub(crate) fn opening(&self) -> bool {
        self.to > self.from
    }

    pub(crate) fn finished(&self) -> bool {
        self.start.elapsed() >= SLIDE_DURATION
    }

    /// Fraction of the panel that is on screen right now (0 = gone, 1 = full).
    pub(crate) fn shown(&self) -> f32 {
        let t = (self.start.elapsed().as_secs_f32() / SLIDE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * ease(t)
    }
}

/// cubic-bezier(0.32, 0.72, 0, 1) solved for y at time x.
fn ease(x: f32) -> f32 {
    const X1: f32 = 0.32;
    const Y1: f32 = 0.72;
    const X2: f32 = 0.0;
    const Y2: f32 = 1.0;
    let bez = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if bez(X1, X2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(Y1, Y2, (lo + hi) / 2.0)
}

pub(crate) struct SlidePanel {
    child: Box<dyn Element>,
    slide: Slide,
    shown: f32,
    origin: Option<Point>,
    size: Option<Vector2F>,
    child_width: f32,
}

impl SlidePanel {
    pub(crate) fn new(child: Box<dyn Element>, slide: Slide) -> Self {
        Self {
            child,
            slide,
            shown: 1.0,
            origin: None,
            size: None,
            child_width: 0.0,
        }
    }
}

impl Element for SlidePanel {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        self.child_width = size.x();
        self.shown = self.slide.shown();
        let own = vec2f(size.x() * self.shown, size.y());
        self.size = Some(own);
        own
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let point = Point::from_vec2f(origin, ctx.scene.z_index());
        self.origin = Some(point);
        let size = self.size.unwrap_or_default();
        if let Some(bounds) = ctx.scene.visible_rect(point, size) {
            ctx.scene.start_layer(ClipBounds::BoundedBy(bounds));
            let offset = vec2f(-self.child_width * (1.0 - self.shown), 0.0);
            self.child.paint(origin + offset, ctx, app);
            ctx.scene.stop_layer();
        }
        if !self.slide.finished() {
            ctx.repaint_after(Duration::from_millis(16));
        }
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.origin().is_some() && self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}
