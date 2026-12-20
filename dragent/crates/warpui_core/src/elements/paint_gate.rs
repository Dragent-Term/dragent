use std::cell::Cell;
use std::rc::Rc;

use pathfinder_geometry::vector::Vector2F;

use super::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext, Point,
    SizeConstraint,
};
use crate::event::DispatchedEvent;

/// Lays its child out as usual but paints it only while a shared flag is on.
///
/// For visuals that toggle on a timer, like a blinking caret: the owner flips
/// the flag and asks for a redraw (`ViewContext::request_redraw`) instead of
/// re-rendering its view, so a blink costs a paint, not a render and layout.
pub struct PaintGate {
    child: Box<dyn Element>,
    shown: Rc<Cell<bool>>,
    origin: Option<Point>,
}

impl PaintGate {
    pub fn new(child: Box<dyn Element>, shown: Rc<Cell<bool>>) -> Self {
        Self {
            child,
            shown,
            origin: None,
        }
    }
}

impl Element for PaintGate {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        if self.shown.get() {
            self.child.paint(origin, ctx, app);
        }
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.shown.get() && self.child.dispatch_event(event, ctx, app)
    }
}
