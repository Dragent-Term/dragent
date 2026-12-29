//! Two pieces of text sharing a line for as long as both fit on it. When they
//! don't (a longer language, a long name), the second goes under the first,
//! so neither is cut off or runs out of the card. A piece wider than the
//! whole row gets the row's width to wrap in.

use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;

/// Least room between the two on one line.
const GAP: f32 = 8.0;
const LINE_GAP: f32 = 2.0;

pub(crate) struct SpreadRow {
    first: Box<dyn Element>,
    second: Box<dyn Element>,
    gap: f32,
    /// The second sits at the row's far end rather than right after the first.
    apart: bool,
    second_at: Vector2F,
    first_at: Vector2F,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl SpreadRow {
    /// One at each end of the row.
    pub(crate) fn apart(first: Box<dyn Element>, second: Box<dyn Element>) -> Self {
        Self {
            first,
            second,
            gap: GAP,
            apart: true,
            second_at: Vector2F::zero(),
            first_at: Vector2F::zero(),
            origin: None,
            size: None,
        }
    }

    /// The second `gap` after the first; the row is as wide as they are.
    pub(crate) fn together(first: Box<dyn Element>, second: Box<dyn Element>, gap: f32) -> Self {
        Self {
            gap,
            apart: false,
            ..Self::apart(first, second)
        }
    }
}

/// The row's size and where each piece goes in it, given the width there is.
fn place(
    first: Vector2F,
    second: Vector2F,
    width: f32,
    gap: f32,
    apart: bool,
) -> (Vector2F, Vector2F, Vector2F) {
    let gap = if first.x() > 0.0 && second.x() > 0.0 {
        gap
    } else {
        0.0
    };
    let beside = first.x() + gap + second.x();
    // Half a point of tolerance: widths are measured, not exact.
    if beside <= width + 0.5 {
        let row = if apart && width.is_finite() {
            width.max(beside)
        } else {
            beside
        };
        let height = first.y().max(second.y());
        return (
            vec2f(row, height),
            vec2f(0.0, (height - first.y()) / 2.0),
            vec2f(row - second.x(), (height - second.y()) / 2.0),
        );
    }
    let row = if apart {
        width
    } else {
        first.x().max(second.x()).min(width)
    };
    (
        vec2f(row, first.y() + LINE_GAP + second.y()),
        Vector2F::zero(),
        vec2f(0.0, first.y() + LINE_GAP),
    )
}

impl Element for SpreadRow {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let own = SizeConstraint::new(Vector2F::zero(), constraint.max);
        let first = self.first.layout(own, ctx, app);
        let second = self.second.layout(own, ctx, app);
        let (size, first_at, second_at) =
            place(first, second, constraint.max.x(), self.gap, self.apart);
        (self.first_at, self.second_at) = (first_at, second_at);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.first.after_layout(ctx, app);
        self.second.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.first.paint(origin + self.first_at, ctx, app);
        self.second.paint(origin + self.second_at, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        let first = self.first.dispatch_event(event, ctx, app);
        self.second.dispatch_event(event, ctx, app) || first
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
    fn both_stay_on_one_line_while_they_fit() {
        let (size, first, second) =
            place(vec2f(80.0, 14.0), vec2f(60.0, 14.0), 236.0, 8.0, true);
        assert_eq!(size, vec2f(236.0, 14.0));
        assert_eq!(first, vec2f(0.0, 0.0));
        assert_eq!(second, vec2f(176.0, 0.0));
    }

    #[test]
    fn neither_ever_leaves_the_row() {
        for first in (0..=236).step_by(4) {
            for second in (0..=236).step_by(4) {
                for apart in [true, false] {
                    let (a, b) = (vec2f(first as f32, 14.0), vec2f(second as f32, 28.0));
                    let (size, a_at, b_at) = place(a, b, 236.0, 8.0, apart);
                    assert!(size.x() <= 236.0);
                    for (piece, at) in [(a, a_at), (b, b_at)] {
                        assert!(at.x() >= 0.0 && at.x() + piece.x() <= size.x() + 0.01);
                        assert!(at.y() >= 0.0 && at.y() + piece.y() <= size.y() + 0.01);
                    }
                    let overlap = a_at.x() + a.x() > b_at.x() + 0.01
                        && a_at.y() + a.y() > b_at.y() + 0.01
                        && first > 0
                        && second > 0;
                    assert!(!overlap, "{a:?} and {b:?} overlap");
                }
            }
        }
    }
}
