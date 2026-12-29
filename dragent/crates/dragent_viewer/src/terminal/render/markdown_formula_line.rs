//! A paragraph with formulas in it: word boxes and formula boxes laid out in
//! lines, each centred on its line, from the right for right-to-left text.
//! Selecting across it copies the words in reading order.

use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, LayoutContext, PaintContext};
use warpui_core::elements::{SelectableElement, Selection, SelectionFragment, SmartSelectFn};
use warpui_core::event::DispatchedEvent;
use warpui_core::text::word_boundaries::WordBoundariesPolicy;
use warpui_core::text::{IsRect, SelectionDirection, SelectionType};
use warpui_core::EventContext;

/// Which way a box reads. `Either` (a formula, a space) goes with the boxes
/// around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reads {
    LeftToRight,
    RightToLeft,
    Either,
}

pub(crate) enum Piece {
    Box(Box<dyn Element>, Reads),
    /// What follows starts a new line.
    Break,
}

pub(crate) struct FormulaLines {
    boxes: Vec<Box<dyn Element>>,
    /// Whether each box starts a new line, whatever room is left.
    breaks: Vec<bool>,
    reads: Vec<Reads>,
    places: Vec<Vector2F>,
    rtl: bool,
    line_gap: f32,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

/// The boxes of one line in the order they are placed: words that read against
/// the line keep their own order, as in "one two" inside a Hebrew sentence.
fn order(reads: &[Reads], rtl: bool) -> Vec<usize> {
    let against = if rtl {
        Reads::LeftToRight
    } else {
        Reads::RightToLeft
    };
    let mut order: Vec<usize> = (0..reads.len()).collect();
    let mut at = 0;
    while at < reads.len() {
        if reads[at] != against {
            at += 1;
            continue;
        }
        let run = reads[at..]
            .iter()
            .take_while(|box_| matches!(box_, Reads::Either) || **box_ == against);
        let length = run.count();
        // Spaces and formulas at its end belong to the line again.
        let last = reads[at..at + length]
            .iter()
            .rposition(|box_| *box_ == against)
            .unwrap_or(0);
        order[at..=at + last].reverse();
        at += length;
    }
    order
}

/// Where boxes of `sizes` go in lines `width` wide, and the height they take.
fn arrange(
    sizes: &[Vector2F],
    breaks: &[bool],
    reads: &[Reads],
    width: f32,
    rtl: bool,
    line_gap: f32,
) -> (Vec<Vector2F>, f32) {
    let mut places = vec![Vector2F::zero(); sizes.len()];
    let (mut start, mut top) = (0, 0.0f32);
    while start < sizes.len() {
        let mut end = start + 1;
        let mut used = sizes[start].x();
        while end < sizes.len() && !breaks[end] && used + sizes[end].x() <= width + 0.5 {
            used += sizes[end].x();
            end += 1;
        }
        let height = sizes[start..end]
            .iter()
            .fold(0.0f32, |tallest, size| tallest.max(size.y()));
        let mut x = 0.0f32;
        for index in order(&reads[start..end], rtl) {
            let size = sizes[start + index];
            let left = if rtl { width - x - size.x() } else { x };
            places[start + index] = vec2f(left, top + (height - size.y()) / 2.0);
            x += size.x();
        }
        top += height;
        start = end;
        if start < sizes.len() {
            top += line_gap;
        }
    }
    (places, top)
}

impl FormulaLines {
    pub(crate) fn new(pieces: Vec<Piece>, rtl: bool, line_gap: f32) -> Self {
        let (mut boxes, mut breaks, mut reads) = (Vec::new(), Vec::new(), Vec::new());
        let mut broken = false;
        for piece in pieces {
            match piece {
                Piece::Break => broken = true,
                Piece::Box(element, way) => {
                    boxes.push(element);
                    reads.push(way);
                    breaks.push(std::mem::take(&mut broken));
                }
            }
        }
        Self {
            boxes,
            breaks,
            reads,
            places: Vec::new(),
            rtl,
            line_gap,
            size: None,
            origin: None,
        }
    }

    fn selectable(&self) -> impl Iterator<Item = &dyn SelectableElement> {
        self.boxes
            .iter()
            .filter_map(|element| element.as_selectable_element())
    }
}

impl Element for FormulaLines {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let most = constraint.max.x();
        let sizes: Vec<Vector2F> = self
            .boxes
            .iter_mut()
            .map(|element| {
                let room = SizeConstraint::new(Vector2F::zero(), vec2f(most, f32::INFINITY));
                element.layout(room, ctx, app)
            })
            .collect();
        let width = if most.is_finite() {
            most
        } else {
            sizes.iter().map(|size| size.x()).sum()
        };
        let (places, height) = arrange(
            &sizes,
            &self.breaks,
            &self.reads,
            width,
            self.rtl,
            self.line_gap,
        );
        self.places = places;
        let size = vec2f(width, height);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        for element in &mut self.boxes {
            element.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        for (element, place) in self.boxes.iter_mut().zip(&self.places) {
            element.paint(origin + *place, ctx, app);
        }
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        Some(self)
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        let mut handled = false;
        for element in &mut self.boxes {
            handled |= element.dispatch_event(event, ctx, app);
        }
        handled
    }
}

impl SelectableElement for FormulaLines {
    fn get_selection(
        &self,
        start: Vector2F,
        end: Vector2F,
        is_rect: IsRect,
    ) -> Option<Vec<SelectionFragment>> {
        // One fragment: boxes on a line start at different heights, which
        // would otherwise put them out of order.
        let text: String = self
            .selectable()
            .filter_map(|element| element.get_selection(start, end, is_rect))
            .flatten()
            .map(|fragment| fragment.text)
            .collect();
        (!text.is_empty()).then_some(vec![SelectionFragment {
            text,
            origin: self.origin?,
        }])
    }

    fn expand_selection(
        &self,
        point: Vector2F,
        direction: SelectionDirection,
        unit: SelectionType,
        policy: &WordBoundariesPolicy,
    ) -> Option<Vector2F> {
        let mut found = self
            .selectable()
            .filter_map(|e| e.expand_selection(point, direction, unit, policy));
        match direction {
            SelectionDirection::Backward => found.next(),
            SelectionDirection::Forward => found.last(),
        }
    }

    fn is_point_semantically_before(&self, point: Vector2F, other: Vector2F) -> Option<bool> {
        self.selectable()
            .find_map(|element| element.is_point_semantically_before(point, other))
    }

    fn smart_select(
        &self,
        point: Vector2F,
        smart_select_fn: SmartSelectFn,
    ) -> Option<(Vector2F, Vector2F)> {
        // Every box on the line answers for a point beside it, so ask the one
        // under the point.
        let inside = self
            .boxes
            .iter()
            .filter(|element| {
                element
                    .origin()
                    .zip(element.size())
                    .is_some_and(|(origin, size)| {
                        RectF::new(origin.xy(), size).contains_point(point)
                    })
            })
            .find_map(|element| element.as_selectable_element());
        inside?.smart_select(point, smart_select_fn)
    }

    fn calculate_clickable_bounds(&self, selection: Option<Selection>) -> Vec<RectF> {
        self.selectable()
            .flat_map(|e| e.calculate_clickable_bounds(selection))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(widths: &[f32]) -> Vec<Vector2F> {
        widths.iter().map(|width| vec2f(*width, 10.0)).collect()
    }

    #[test]
    fn boxes_wrap_and_sit_in_the_middle_of_their_line() {
        let mut boxes = sizes(&[40.0, 40.0, 40.0]);
        boxes[1] = vec2f(40.0, 30.0);
        let (places, height) = arrange(&boxes, &[false; 3], &[Reads::Either; 3], 100.0, false, 2.0);
        assert_eq!(
            places,
            vec![vec2f(0.0, 10.0), vec2f(40.0, 0.0), vec2f(0.0, 32.0)]
        );
        assert_eq!(height, 42.0);
    }

    #[test]
    fn right_to_left_lines_start_at_the_right() {
        let (places, _) = arrange(
            &sizes(&[40.0, 30.0]),
            &[false; 2],
            &[Reads::Either; 2],
            100.0,
            true,
            0.0,
        );
        assert_eq!(places, vec![vec2f(60.0, 0.0), vec2f(30.0, 0.0)]);
    }

    #[test]
    fn words_that_read_against_the_line_keep_their_order() {
        use Reads::{Either, LeftToRight, RightToLeft};
        let reads = [
            RightToLeft,
            Either,
            LeftToRight,
            Either,
            LeftToRight,
            Either,
            RightToLeft,
        ];
        assert_eq!(order(&reads, true), vec![0, 1, 4, 3, 2, 5, 6]);
        assert_eq!(order(&reads, false), vec![0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(
            order(&[RightToLeft, Either, RightToLeft], false),
            vec![2, 1, 0]
        );
    }

    #[test]
    fn a_break_starts_a_line_with_room_to_spare() {
        let (places, height) = arrange(
            &sizes(&[10.0, 10.0]),
            &[false, true],
            &[Reads::Either; 2],
            100.0,
            false,
            0.0,
        );
        assert_eq!(places, vec![vec2f(0.0, 0.0), vec2f(0.0, 10.0)]);
        assert_eq!(height, 20.0);
    }
}
