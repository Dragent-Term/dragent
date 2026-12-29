//! The window's chrome edge: one hairline that runs down the app rail's right
//! side, turns through a rounded corner where the header ends, and carries on
//! as the header's bottom edge to the window's right. At the foot it turns the
//! same way into the bottom bar's top edge, so the content sits in a frame
//! rounded at both left corners.
//!
//! Drawn over the content in a click-through layer, so it never catches the
//! pointer or hides hover from what sits beneath it.

use warpui::color::ColorU;
use warpui::elements::{Element, Fill, Point, SizeConstraint};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::ClipBounds;

/// Radius of the turn from the rail's edge into the header's bottom edge.
pub(crate) const CHROME_CORNER_RADIUS: f32 = 10.0;

pub(crate) struct ChromeFrame {
    child: Box<dyn Element>,
    left: f32,
    top: f32,
    color: ColorU,
    /// The shell (rail) tone painted into the square corners outside the
    /// curves, so the content box itself reads rounded, not just its line.
    shell: ColorU,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl ChromeFrame {
    /// `left` is the rail's width, `top` the header's height: the line sits on
    /// the last pixel column of the rail and the last pixel row of the header.
    pub(crate) fn new(
        child: Box<dyn Element>,
        left: f32,
        top: f32,
        color: ColorU,
        shell: ColorU,
    ) -> Self {
        Self {
            child,
            left,
            top,
            color,
            shell,
            origin: None,
            size: None,
        }
    }
}

impl Element for ChromeFrame {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        // The bottom side has its own pixel row under the content: a web page
        // is a view of its own above everything drawn here, so it would hide
        // a line it reaches into.
        let line = vec2f(0.0, 1.0);
        let inside = SizeConstraint::new(
            (constraint.min - line).max(Vector2F::zero()),
            (constraint.max - line).max(Vector2F::zero()),
        );
        let size = self.child.layout(inside, ctx, app) + line;
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.child.paint(origin, ctx, app);

        let size = self.size.unwrap_or_default();
        let x = self.left - 1.0;
        let y = self.top - 1.0;
        if size.x() <= x + 1.0 || size.y() <= y + 1.0 {
            return;
        }
        // The rect reaches 1 px past the window's right so only its left, top
        // and bottom sides (and the two corners on the left) are ever seen;
        // the bottom side is the row left free under the content, above the
        // bar.
        let frame = RectF::new(
            origin + vec2f(x, y),
            vec2f(size.x() - x + 1.0, size.y() - y),
        );
        // The rail runs down to the bar beside the line's row.
        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(
                origin + vec2f(0.0, size.y() - 1.0),
                vec2f(self.left, 1.0),
            ))
            .with_background(Fill::Solid(self.shell));
        // Round the content box itself: fill each left corner's square
        // outside the curve with the shell tone. A ring whose inner edge is
        // exactly the frame's curve, clipped to the corner square, paints
        // only that wedge.
        let r = CHROME_CORNER_RADIUS;
        if self.shell.a == 255 {
            let ring = RectF::new(
                frame.origin() - vec2f(r, r),
                frame.size() + vec2f(2.0 * r, 2.0 * r),
            );
            for corner in [
                RectF::new(frame.origin(), vec2f(r, r)),
                RectF::new(vec2f(frame.min_x(), frame.max_y() - r), vec2f(r, r)),
            ] {
                ctx.scene
                    .start_layer(ClipBounds::BoundedByActiveLayerAnd(corner));
                ctx.scene.set_active_layer_click_through();
                ctx.scene
                    .draw_rect_without_hit_recording(ring)
                    .with_border(Border::all(r).with_border_color(self.shell))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0 * r)));
                ctx.scene.stop_layer();
            }
        }
        ctx.scene.start_layer(ClipBounds::ActiveLayer);
        ctx.scene.set_active_layer_click_through();
        ctx.scene
            .draw_rect_without_hit_recording(frame)
            .with_border(
                Border::all(1.0)
                    .with_sides(true, true, true, false)
                    .with_border_color(self.color),
            )
            .with_corner_radius(CornerRadius::with_left(Radius::Pixels(
                CHROME_CORNER_RADIUS,
            )));
        ctx.scene.stop_layer();
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}
