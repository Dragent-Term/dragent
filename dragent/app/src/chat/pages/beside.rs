//! A page beside the conversation: the two share the pane, split where the
//! person drags it. In a pane too narrow for both, the page has it all.

use std::cell::Cell;
use std::rc::Rc;

use warpui::elements::{Element, Point};
use warpui::event::{DispatchedEvent, Event};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::Cursor;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, SizeConstraint,
};

use super::element::{Ask, PageAct};
use crate::theme::Theme;

/// The narrowest each side gets.
const CONVERSATION: f32 = 420.0;
const PAGE: f32 = 360.0;
/// How far from the line it can be grabbed.
const REACH: f32 = 5.0;

/// How the pane is shared, kept between redraws.
#[derive(Clone)]
pub struct Split {
    /// The page's part of the width.
    part: Rc<Cell<f32>>,
    /// The page alone was asked for.
    pub whole: Rc<Cell<bool>>,
    /// The pane has room for both.
    fits: Rc<Cell<bool>>,
    dragging: Rc<Cell<bool>>,
    over: Rc<Cell<bool>>,
}

impl Default for Split {
    fn default() -> Self {
        Self {
            part: Rc::new(Cell::new(0.5)),
            whole: Default::default(),
            fits: Rc::new(Cell::new(true)),
            dragging: Default::default(),
            over: Default::default(),
        }
    }
}

impl Split {
    pub fn fits(&self) -> bool {
        self.fits.get()
    }

    /// The conversation is out of sight behind the page.
    pub fn covers(&self) -> bool {
        self.whole.get() || !self.fits.get()
    }
}

/// How wide the page is in a pane `width` wide. None: there is only room for
/// one of them.
fn page_width(width: f32, part: f32) -> Option<f32> {
    (width >= CONVERSATION + PAGE)
        .then(|| (width * part).clamp(PAGE, width - CONVERSATION).round())
}

pub struct Beside {
    conversation: Box<dyn Element>,
    page: Box<dyn Element>,
    split: Split,
    ask: Ask,
    theme: Theme,
    /// Where the page starts; none when it has the whole pane.
    line: Option<f32>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Beside {
    pub fn new(
        conversation: Box<dyn Element>,
        page: Box<dyn Element>,
        split: Split,
        ask: Ask,
        theme: Theme,
    ) -> Self {
        Self { conversation, page, split, ask, theme, line: None, size: None, origin: None }
    }

    fn on_line(&self, at: Vector2F) -> bool {
        let (Some(line), Some(origin), Some(size)) = (self.line, self.origin, self.size) else {
            return false;
        };
        let origin = origin.xy();
        (at.x() - origin.x() - line).abs() <= REACH
            && at.y() >= origin.y()
            && at.y() <= origin.y() + size.y()
    }

    /// The line itself: moving onto it, and dragging it.
    fn line_event(&self, event: &Event, ctx: &mut EventContext) -> bool {
        let (Some(origin), Some(size)) = (self.origin, self.size) else { return false };
        match event {
            Event::MouseMoved { position, .. } => {
                let over = self.on_line(*position)
                    && !ctx.is_covered(Point::from_vec2f(*position, origin.z_index()));
                if over {
                    ctx.set_cursor(Cursor::ResizeLeftRight, origin.z_index());
                }
                if self.split.over.replace(over) != over {
                    if !over {
                        ctx.reset_cursor();
                    }
                    ctx.notify();
                }
                false
            }
            Event::LeftMouseDown { position, .. } if self.on_line(*position) => {
                if ctx.is_covered(Point::from_vec2f(*position, origin.z_index())) {
                    return false;
                }
                self.split.dragging.set(true);
                true
            }
            Event::LeftMouseDragged { position, .. } if self.split.dragging.get() => {
                let page = origin.xy().x() + size.x() - position.x();
                if let Some(page) = page_width(size.x(), page / size.x()) {
                    self.split.part.set(page / size.x());
                    ctx.notify();
                }
                true
            }
            Event::LeftMouseUp { .. } if self.split.dragging.replace(false) => {
                ctx.notify();
                true
            }
            _ => false,
        }
    }
}

impl Element for Beside {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = constraint.max;
        let page = page_width(size.x(), self.split.part.get());
        if self.split.fits.replace(page.is_some()) != page.is_some() {
            // Its buttons say something else now.
            (self.ask)(PageAct::Fits);
        }
        let page = page.filter(|_| !self.split.whole.get());
        self.line = page.map(|page| size.x() - page);
        let strict = |width: f32| SizeConstraint::strict(vec2f(width, size.y()));
        if let Some(line) = self.line {
            self.conversation.layout(strict(line), ctx, app);
        }
        self.page.layout(strict(page.unwrap_or(size.x())), ctx, app);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        if self.line.is_some() {
            self.conversation.after_layout(ctx, app);
        }
        self.page.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let Some(line) = self.line else { return self.page.paint(origin, ctx, app) };
        self.conversation.paint(origin, ctx, app);
        self.page.paint(origin + vec2f(line, 0.0), ctx, app);
        let held = self.split.over.get() || self.split.dragging.get();
        let (wide, color) = if held { (2.0, self.theme.accent) } else { (1.0, self.theme.outline()) };
        let height = self.size.unwrap_or_default().y();
        // On the conversation's side: a live page is drawn over ours.
        let area = RectF::new(origin + vec2f(line - wide, 0.0), vec2f(wide, height));
        ctx.scene.draw_rect_without_hit_recording(area).with_background(color);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        if self.line.is_some() && self.line_event(event.raw_event(), ctx) {
            return true;
        }
        let in_page = self.page.dispatch_event(event, ctx, app);
        let in_conversation =
            self.line.is_some() && self.conversation.dispatch_event(event, ctx, app);
        in_page || in_conversation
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
    fn both_sides_keep_room_to_be_read() {
        assert_eq!(page_width(1_200.0, 0.5), Some(600.0));
        assert_eq!(page_width(1_200.0, 0.95), Some(1_200.0 - CONVERSATION));
        assert_eq!(page_width(1_200.0, 0.01), Some(PAGE));
        assert_eq!(page_width(CONVERSATION + PAGE, 0.5), Some(PAGE));
    }

    #[test]
    fn a_narrow_pane_shows_one_of_them() {
        assert_eq!(page_width(700.0, 0.5), None);
        let split = Split::default();
        assert!(!split.covers());
        split.fits.set(false);
        assert!(split.covers());
    }
}
