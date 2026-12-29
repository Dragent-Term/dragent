//! The parts of a formula whose size follows what is in them: a line over or
//! under something, or between two things, and a grid of cells.

use warpui::color::ColorU;
use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::EventContext;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Side {
    Left,
    Middle,
    Right,
}

impl Side {
    fn shift(self, room: f32) -> f32 {
        match self {
            Side::Left => 0.0,
            Side::Middle => room / 2.0,
            Side::Right => room,
        }
    }
}

/// Cells in rows, each column as wide as its widest cell.
pub(crate) struct Grid {
    rows: Vec<Vec<Box<dyn Element>>>,
    /// The side cells keep to, by column.
    side: fn(usize) -> Side,
    gap: Vector2F,
    /// The line drawn between the first two rows, or before the first when
    /// there is one: its colour, and how far it reaches past the cells.
    line: Option<(ColorU, f32)>,
    line_at: Option<f32>,
    places: Vec<Vector2F>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

/// Where each cell goes, the row tops, and the size of all of them.
fn arrange(
    cells: &[Vec<Vector2F>],
    side: fn(usize) -> Side,
    gap: Vector2F,
) -> (Vec<Vector2F>, Vec<f32>, Vector2F) {
    let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<f32> = (0..columns)
        .map(|at| cells.iter().filter_map(|row| row.get(at)).fold(0.0, |most, cell| cell.x().max(most)))
        .collect();
    let (mut places, mut tops, mut top) = (Vec::new(), Vec::new(), 0.0f32);
    for (index, row) in cells.iter().enumerate() {
        if index > 0 {
            top += gap.y();
        }
        tops.push(top);
        let height = row.iter().fold(0.0f32, |most, cell| cell.y().max(most));
        let mut left = 0.0f32;
        for (at, cell) in row.iter().enumerate() {
            let x = left + side(at).shift(widths[at] - cell.x());
            places.push(vec2f(x, top + (height - cell.y()) / 2.0));
            left += widths[at] + gap.x();
        }
        top += height;
    }
    let width = widths.iter().sum::<f32>() + gap.x() * columns.saturating_sub(1) as f32;
    (places, tops, vec2f(width, top))
}

impl Grid {
    pub(crate) fn new(
        rows: Vec<Vec<Box<dyn Element>>>,
        side: fn(usize) -> Side,
        gap: Vector2F,
    ) -> Self {
        Self {
            rows,
            side,
            gap,
            line: None,
            line_at: None,
            places: Vec::new(),
            size: None,
            origin: None,
        }
    }

    /// `top` over `bottom` with a line between them. One missing: the line is
    /// over or under the other.
    pub(crate) fn ruled(
        top: Option<Box<dyn Element>>,
        bottom: Option<Box<dyn Element>>,
        color: ColorU,
        reach: f32,
        gap: f32,
    ) -> Self {
        let row = |part: Option<Box<dyn Element>>| part.into_iter().collect::<Vec<_>>();
        let mut grid =
            Self::new(vec![row(top), row(bottom)], |_| Side::Middle, vec2f(0.0, gap * 2.0 + 1.0));
        grid.line = Some((color, reach));
        grid
    }
}

impl Element for Grid {
    fn layout(
        &mut self,
        _: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let free = SizeConstraint::new(Vector2F::zero(), Vector2F::splat(f32::INFINITY));
        let cells: Vec<Vec<Vector2F>> = self
            .rows
            .iter_mut()
            .map(|row| row.iter_mut().map(|cell| cell.layout(free, ctx, app)).collect())
            .collect();
        let (mut places, tops, mut size) = arrange(&cells, self.side, self.gap);
        if let Some((_, reach)) = self.line {
            places.iter_mut().for_each(|place| place.set_x(place.x() + reach));
            size.set_x(size.x() + reach * 2.0);
            self.line_at = tops.get(1).map(|top| top - (self.gap.y() + 1.0) / 2.0);
        }
        self.places = places;
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.rows.iter_mut().flatten().for_each(|cell| cell.after_layout(ctx, app));
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        for (cell, place) in self.rows.iter_mut().flatten().zip(&self.places) {
            cell.paint(origin + *place, ctx, app);
        }
        if let (Some((color, _)), Some(y), Some(size)) = (self.line, self.line_at, self.size) {
            let line = RectF::new(origin + vec2f(0.0, y), vec2f(size.x(), 1.0));
            ctx.scene.draw_rect_without_hit_recording(line).with_background(color);
        }
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }

    fn dispatch_event(&mut self, _: &DispatchedEvent, _: &mut EventContext, _: &AppContext) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_as_wide_as_their_widest_cell() {
        let cells = vec![
            vec![vec2f(10.0, 10.0), vec2f(20.0, 10.0)],
            vec![vec2f(30.0, 20.0), vec2f(5.0, 10.0)],
        ];
        let sides = |at: usize| if at == 0 { Side::Right } else { Side::Left };
        let (places, tops, size) = arrange(&cells, sides, vec2f(4.0, 2.0));
        assert_eq!(
            places,
            [vec2f(20.0, 0.0), vec2f(34.0, 0.0), vec2f(0.0, 12.0), vec2f(34.0, 17.0)]
        );
        assert_eq!(tops, [0.0, 12.0]);
        assert_eq!(size, vec2f(54.0, 32.0));
    }

    #[test]
    fn a_missing_half_takes_no_room() {
        let (places, tops, size) =
            arrange(&[vec![], vec![vec2f(8.0, 10.0)]], |_| Side::Middle, vec2f(0.0, 3.0));
        assert_eq!((places, tops), (vec![vec2f(0.0, 3.0)], vec![0.0, 3.0]));
        assert_eq!(size, vec2f(8.0, 13.0));
    }
}
