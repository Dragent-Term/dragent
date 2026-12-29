//! A settings row: text on the left, its control at the right end. The
//! control is measured first and the text wraps in what is left, so the two
//! stay on one line; the control goes under the text only when the row is too
//! narrow for both.
use warpui::elements::{Element, Point};
use warpui::event::DispatchedEvent;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, SizeConstraint,
};

use super::widgets::ROW_CONTROL_GAP;

/// Least width the text keeps beside a control.
const TEXT_MIN: f32 = 200.0;
/// Between the text and a control under it.
const UNDER_GAP: f32 = 10.0;

pub(crate) struct RowSplit {
    text: Box<dyn Element>,
    control: Box<dyn Element>,
    text_at: Vector2F,
    control_at: Vector2F,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl RowSplit {
    pub(crate) fn new(text: Box<dyn Element>, control: Box<dyn Element>) -> Self {
        Self {
            text,
            control,
            text_at: Vector2F::zero(),
            control_at: Vector2F::zero(),
            origin: None,
            size: None,
        }
    }

    pub(crate) fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }
}

/// Width for the text, when the control fits beside it.
fn beside(width: f32, control: f32) -> Option<f32> {
    let left = width - control - if control > 0.0 { ROW_CONTROL_GAP } else { 0.0 };
    (left >= TEXT_MIN.min(width * 0.5)).then_some(left)
}

impl Element for RowSplit {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let width = constraint.max.x();
        let height = constraint.max.y();
        let most = |x: f32| SizeConstraint::new(Vector2F::zero(), vec2f(x, height));
        // Unbounded: a control that wants more than the row is found out here,
        // and then laid out again within it.
        let mut control = self.control.layout(most(f32::INFINITY), ctx, app);
        let size = match beside(width, control.x()) {
            Some(left) => {
                let text = self.text.layout(most(left), ctx, app);
                let tall = text.y().max(control.y());
                let wide = if width.is_finite() {
                    width
                } else {
                    text.x() + ROW_CONTROL_GAP + control.x()
                };
                self.text_at = vec2f(0.0, (tall - text.y()) / 2.0);
                self.control_at = vec2f(wide - control.x(), (tall - control.y()) / 2.0);
                vec2f(wide, tall)
            }
            None => {
                if control.x() > width {
                    control = self.control.layout(most(width), ctx, app);
                }
                let text = self.text.layout(most(width), ctx, app);
                self.text_at = Vector2F::zero();
                self.control_at = vec2f(0.0, text.y() + UNDER_GAP);
                vec2f(width, text.y() + UNDER_GAP + control.y())
            }
        };
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.text.after_layout(ctx, app);
        self.control.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.text.paint(origin + self.text_at, ctx, app);
        self.control.paint(origin + self.control_at, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        let text = self.text.dispatch_event(event, ctx, app);
        self.control.dispatch_event(event, ctx, app) || text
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
    fn the_control_stays_beside_the_text_while_both_fit() {
        assert_eq!(beside(648.0, 320.0), Some(648.0 - 320.0 - ROW_CONTROL_GAP));
        assert_eq!(beside(648.0, 0.0), Some(648.0));
        assert_eq!(beside(648.0, 500.0), None);
        // A narrow row keeps a small control beside its text.
        assert!(beside(300.0, 40.0).is_some());
    }
}
