//! The scrolling conversation: chat lines in a list that draws only what is
//! near the view, paces a streaming reply, and follows it without ever moving
//! what you are reading.
//!
//! The chat tab keeps one [`Transcript`] per chat. It hands over lines when
//! news arrives ([`Transcript::update`]) and puts [`Transcript::element`] in
//! its render; the element then moves itself frame by frame and stops when
//! nothing is moving.

mod rows;
mod scroll;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use warpui::color::ColorU;
use warpui::elements::{
    Element, Empty, Fill, List, ListState, ScrollStateHandle, Scrollable, ScrollableElement,
    ScrollbarWidth,
};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::AppContext;
use warpui_core::elements::{
    ListAnchor, Point, SelectableElement, Selection, SelectionFragment, SmartSelectFn,
};
use warpui_core::event::DispatchedEvent;
use warpui_core::geometry::rect::RectF;
use warpui_core::text::word_boundaries::WordBoundariesPolicy;
use warpui_core::text::{IsRect, SelectionDirection, SelectionType};
use warpui_core::units::{IntoPixels, Pixels};
use warpui_core::{
    AfterLayoutContext, ClipBounds, EventContext, LayoutContext, PaintContext, SizeConstraint,
};

pub use rows::{Part, Row};
pub use scroll::{Place, PIN_GAP};

use self::rows::RowSet;
use self::scroll::Scroll;
use super::layout::Line;

/// Between frames while something moves.
const FRAME: Duration = Duration::from_millis(16);
/// A message this far down the view is the one being read.
const NEAR_TOP: f32 = 140.0;
/// The button's distance from the bottom.
const BUTTON_GAP: f32 = 12.0;

/// Draws one row. Called during layout, only for rows near the view; it must
/// not call back into the [`Transcript`] except for its `following` and
/// `new_below`.
pub trait RowDrawer<C> {
    fn draw(&self, row: &Row<'_, C>, app: &AppContext) -> Box<dyn Element>;

    /// None: draw the row anew at every layout. Some: keep what was drawn
    /// until this changes, or the row's text does. It has to cover everything
    /// else the drawing depends on: theme, what is open, hover, copied.
    fn stamp(&self, _row: &Row<'_, C>, _app: &AppContext) -> Option<u64> {
        None
    }
}

/// The scrollbar's colours.
#[derive(Clone, Copy)]
pub struct ScrollbarColors {
    pub thumb: ColorU,
    pub active_thumb: ColorU,
    pub track: ColorU,
}

#[derive(Clone, Copy)]
struct Status {
    following: bool,
    new_below: bool,
    more_below: bool,
}

const FOLLOWING: Status = Status {
    following: true,
    new_below: false,
    more_below: false,
};

type SharedElement = Rc<RefCell<Box<dyn Element>>>;
type Stamp = (u64, Option<(usize, usize, bool, bool)>);

struct Kept {
    element: SharedElement,
    stamp: Option<Stamp>,
    /// The last layout that used it.
    pass: u64,
}

struct Inner<C> {
    rows: RefCell<RowSet<C>>,
    scroll: RefCell<Scroll>,
    drawer: Rc<dyn RowDrawer<C>>,
    clock: Rc<dyn Fn() -> Duration>,
    /// Rows drawn lately, by key.
    drawn: RefCell<HashMap<Rc<str>, Kept>>,
    pass: Cell<u64>,
    /// As of the last layout.
    status: Cell<Status>,
}

impl<C> Inner<C> {
    fn now(&self) -> Duration {
        (self.clock)()
    }

    fn draw(&self, index: usize, app: &AppContext) -> SharedElement {
        let rows = self.rows.borrow();
        let row = rows.row(index, self.now());
        let changing = row
            .part
            .as_ref()
            .is_some_and(|p| !p.settled || !p.fades.is_empty() || p.arriving.is_some());
        let stamp = || {
            let stamp = if changing { None } else { self.drawer.stamp(&row, app) };
            stamp.map(|stamp| (stamp, row.text_stamp()))
        };
        let pass = self.pass.get();
        let now = stamp();
        if let Some(kept) = self.drawn.borrow_mut().get_mut(&row.key) {
            if now.is_some() && kept.stamp == now {
                kept.pass = pass;
                return kept.element.clone();
            }
        }
        let element = Rc::new(RefCell::new(self.drawer.draw(&row, app)));
        let kept = Kept {
            element: element.clone(),
            // Drawing may have told the drawer what it depends on.
            stamp: stamp(),
            pass,
        };
        self.drawn.borrow_mut().insert(row.key.clone(), kept);
        element
    }
}

/// The conversation of one chat. Cloning shares it.
pub struct Transcript<C: 'static> {
    inner: Rc<Inner<C>>,
    list: ListState<()>,
    scrollbar: ScrollStateHandle,
}

impl<C> Clone for Transcript<C> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            list: self.list.clone(),
            scrollbar: self.scrollbar.clone(),
        }
    }
}

impl<C: 'static> Transcript<C> {
    pub fn new(drawer: Rc<dyn RowDrawer<C>>) -> Self {
        let start = web_time::Instant::now();
        Self::with_clock(drawer, Rc::new(move || start.elapsed()))
    }

    /// With time read from `clock`, for tests and previews.
    pub fn with_clock(drawer: Rc<dyn RowDrawer<C>>, clock: Rc<dyn Fn() -> Duration>) -> Self {
        let inner = Rc::new(Inner {
            rows: RefCell::new(RowSet::default()),
            scroll: RefCell::new(Scroll::default()),
            drawer,
            clock,
            drawn: RefCell::new(HashMap::new()),
            pass: Cell::new(0),
            status: Cell::new(FOLLOWING),
        });
        let weak = Rc::downgrade(&inner);
        let list = ListState::anchored(
            move |index, _, app| match weak.upgrade() {
                Some(inner) => Box::new(Held(inner.draw(index, app))),
                None => Empty::new().finish(),
            },
            Rc::new(Anchor(Rc::downgrade(&inner))),
        );
        Self {
            inner,
            list,
            scrollbar: ScrollStateHandle::default(),
        }
    }

    /// The conversation as it was found: everything shows at once.
    pub fn load(&self, lines: Vec<Line<C>>) {
        self.inner
            .rows
            .borrow_mut()
            .set(lines, self.inner.now(), true);
    }

    /// The conversation after news arrived.
    pub fn update(&self, lines: Vec<Line<C>>) {
        self.inner
            .rows
            .borrow_mut()
            .set(lines, self.inner.now(), false);
    }

    /// You sent the message in line `key` ("you:{id}"). It may arrive later.
    pub fn sent(&self, key: impl Into<String>) {
        self.inner.scroll.borrow_mut().sent(key.into());
        self.inner.status.set(FOLLOWING);
    }

    /// A group or step is about to open or fold (`key` as in
    /// `ToggleChatLine`): keep the clicked line where it is.
    pub fn keep_in_place(&self, key: &str) {
        let row = self.inner.rows.borrow().row_for_toggle(key);
        if let Some(row) = row {
            self.inner.scroll.borrow_mut().keep_in_place(&row);
        }
    }

    /// The person scrolled by `delta`, positive towards the newest.
    pub fn scroll_by(&self, delta: f32) {
        self.inner.scroll.borrow_mut().scrolled(delta);
    }

    pub fn jump_to_end(&self) {
        self.inner.scroll.borrow_mut().follow();
        self.inner.status.set(FOLLOWING);
    }

    /// Whether the view is keeping up with the newest text.
    pub fn following(&self) -> bool {
        self.inner.status.get().following
    }

    /// Something arrived below what you are reading.
    pub fn new_below(&self) -> bool {
        self.inner.status.get().new_below
    }

    /// The place being read, to come back to. None while following.
    pub fn save_place(&self) -> Option<Place> {
        self.inner.scroll.borrow().save()
    }

    pub fn restore_place(&self, place: Option<Place>) {
        let following = place.is_none();
        self.inner.scroll.borrow_mut().restore(place);
        self.inner.status.set(Status {
            following,
            ..FOLLOWING
        });
    }

    /// The chat is on screen again: show what arrived meanwhile without
    /// pacing or fading it.
    pub fn shown_again(&self) {
        self.inner.rows.borrow_mut().catch_up(self.inner.now());
    }

    pub fn set_reduce_motion(&self, reduce: bool) {
        self.inner.rows.borrow_mut().set_reduce_motion(reduce);
    }

    /// Forget every kept drawing, as after a theme change.
    pub fn redraw_all(&self) {
        self.inner.drawn.borrow_mut().clear();
    }

    /// Whether row `key` is there to go to.
    pub fn has_row(&self, key: &str) -> bool {
        self.inner.rows.borrow().index_of(key).is_some()
    }

    /// The rows of the reply in line `key` with the Markdown each shows.
    pub fn rows_of(&self, key: &str) -> Vec<(Rc<str>, String)> {
        self.inner.rows.borrow().of_line(key)
    }

    /// The row at `y` down the view as last laid out, and where its top is.
    pub fn row_at(&self, y: f32) -> Option<(Rc<str>, f32)> {
        let scroll = self.inner.scroll.borrow();
        let key = scroll.row_at(y)?.clone();
        let top = scroll.top_of(&key)?;
        Some((key, top))
    }

    /// Where the top of row `key` is in the view, when it is drawn.
    pub fn top_of(&self, key: &str) -> Option<f32> {
        self.inner.scroll.borrow().top_of(key)
    }

    /// The message of yours being read about, by its line's key, as of the
    /// last layout.
    pub fn reading_about(&self) -> Option<String> {
        let scroll = self.inner.scroll.borrow();
        let row = scroll.row_at(NEAR_TOP)?;
        let rows = self.inner.rows.borrow();
        rows.yours_before(row).map(str::to_string)
    }

    /// The conversation, filling the space given. `jump` is shown over its foot
    /// while there is more below what you are reading; its click should call
    /// [`Self::jump_to_end`] and redraw.
    pub fn element(
        &self,
        colors: ScrollbarColors,
        jump: Option<Box<dyn Element>>,
    ) -> Box<dyn Element> {
        let body = Scrollable::vertical(
            self.scrollbar.clone(),
            List::new(self.list.clone()).finish_scrollable(),
            ScrollbarWidth::Auto,
            Fill::Solid(colors.thumb),
            Fill::Solid(colors.active_thumb),
            Fill::Solid(colors.track),
        )
        .with_overlayed_scrollbar()
        .finish();
        Box::new(Frame {
            body,
            jump,
            inner: self.inner.clone(),
            size: Vector2F::zero(),
            origin: None,
        })
    }
}

/// The list's view of the transcript.
struct Anchor<C>(Weak<Inner<C>>);

impl<C> ListAnchor for Anchor<C> {
    fn splices(&self) -> Vec<(std::ops::Range<usize>, usize)> {
        let Some(inner) = self.0.upgrade() else {
            return Vec::new();
        };
        // A new layout: drop what the last one didn't use, then reveal more.
        let last = inner.pass.get();
        inner.drawn.borrow_mut().retain(|_, kept| kept.pass == last);
        inner.pass.set(last + 1);
        let mut rows = inner.rows.borrow_mut();
        rows.advance(inner.now());
        rows.take_splices()
    }

    fn place(
        &self,
        viewport: Pixels,
        count: usize,
        height: &mut dyn FnMut(usize) -> Pixels,
    ) -> (usize, Pixels) {
        let Some(inner) = self.0.upgrade() else {
            return (0, Pixels::zero());
        };
        let rows = inner.rows.borrow();
        debug_assert_eq!(count, rows.len(), "the list and its rows disagree");
        let mut scroll = inner.scroll.borrow_mut();
        let (index, offset) = scroll.place(
            viewport.as_f32(),
            &mut Measuring {
                rows: &*rows,
                height,
            },
        );
        inner.status.set(Status {
            following: scroll.following(),
            new_below: scroll.new_below(),
            more_below: scroll.more_below(),
        });
        (index, offset.into_pixels())
    }

    fn scrolled(&self, delta: Pixels) {
        if let Some(inner) = self.0.upgrade() {
            inner.scroll.borrow_mut().scrolled(-delta.as_f32());
        }
    }
}

struct Measuring<'a, C> {
    rows: &'a RowSet<C>,
    height: &'a mut dyn FnMut(usize) -> Pixels,
}

impl<C> scroll::Rows for Measuring<'_, C> {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn key(&self, index: usize) -> Rc<str> {
        self.rows.key(index)
    }
    fn index_of(&self, key: &str) -> Option<usize> {
        self.rows.index_of(key)
    }
    fn holds_place(&self, index: usize) -> bool {
        self.rows.holds_place(index)
    }
    fn height(&mut self, index: usize) -> f32 {
        (self.height)(index).as_f32()
    }
    fn newest(&self) -> u64 {
        self.rows.newest()
    }
}

/// A row's drawing, which may be kept for later layouts.
struct Held(SharedElement);

impl Element for Held {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.0.borrow_mut().layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.0.borrow_mut().after_layout(ctx, app)
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.0.borrow_mut().paint(origin, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.0.borrow().size()
    }

    fn origin(&self) -> Option<Point> {
        self.0.borrow().origin()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.0.borrow_mut().dispatch_event(event, ctx, app)
    }
}

/// The list, the button over it, and the next frame while something moves.
struct Frame<C> {
    body: Box<dyn Element>,
    jump: Option<Box<dyn Element>>,
    inner: Rc<Inner<C>>,
    size: Vector2F,
    origin: Option<Point>,
}

impl<C> Frame<C> {
    fn offers_jump(&self) -> bool {
        let status = self.inner.status.get();
        !status.following && status.more_below
    }

    /// The rows on screen that have text to select, top to bottom.
    fn each_shown(&self, mut with: impl FnMut(&dyn SelectableElement)) {
        let scroll = self.inner.scroll.borrow();
        let drawn = self.inner.drawn.borrow();
        for key in scroll.shown_keys() {
            if let Some(kept) = drawn.get(key) {
                if let Some(selectable) = kept.element.borrow().as_selectable_element() {
                    with(selectable);
                }
            }
        }
    }
}

impl<C> Element for Frame<C> {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.size = self.body.layout(constraint, ctx, app);
        if let Some(jump) = &mut self.jump {
            jump.layout(SizeConstraint::new(Vector2F::zero(), self.size), ctx, app);
        }
        self.size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.body.after_layout(ctx, app);
        if let Some(jump) = &mut self.jump {
            jump.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.body.paint(origin, ctx, app);
        let offered = self.offers_jump();
        if let Some(jump) = self.jump.as_mut().filter(|_| offered) {
            let button = jump.size().unwrap_or_default();
            let at = vec2f(
                (self.size.x() - button.x()) / 2.0,
                self.size.y() - button.y() - BUTTON_GAP,
            );
            ctx.scene.start_layer(ClipBounds::ActiveLayer);
            jump.paint(origin + at, ctx, app);
            ctx.scene.stop_layer();
        }
        let now = self.inner.now();
        if self.inner.rows.borrow().moving(now) {
            ctx.repaint_after(FRAME);
        }
    }

    fn size(&self) -> Option<Vector2F> {
        Some(self.size)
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
        let offered = self.offers_jump();
        if let Some(jump) = self.jump.as_mut().filter(|_| offered) {
            if jump.dispatch_event(event, ctx, app) {
                return true;
            }
        }
        self.body.dispatch_event(event, ctx, app)
    }
}

/// Selection runs across the rows on screen, as it would across a column.
impl<C> SelectableElement for Frame<C> {
    fn get_selection(
        &self,
        start: Vector2F,
        end: Vector2F,
        is_rect: IsRect,
    ) -> Option<Vec<SelectionFragment>> {
        let mut fragments: Vec<SelectionFragment> = Vec::new();
        self.each_shown(|row| {
            let Some(found) = row.get_selection(start, end, is_rect) else {
                return;
            };
            if let Some(last) = fragments.last() {
                let between = SelectionFragment {
                    text: "\n".into(),
                    origin: last.origin,
                };
                fragments.push(between);
            }
            fragments.extend(found);
        });
        (!fragments.is_empty()).then_some(fragments)
    }

    fn expand_selection(
        &self,
        point: Vector2F,
        direction: SelectionDirection,
        unit: SelectionType,
        policy: &WordBoundariesPolicy,
    ) -> Option<Vector2F> {
        let mut expanded = None;
        self.each_shown(|row| {
            // Going back the first row's answer counts, going on the last.
            let keep_first =
                matches!(direction, SelectionDirection::Backward) && expanded.is_some();
            if let Some(found) = row
                .expand_selection(point, direction, unit, policy)
                .filter(|_| !keep_first)
            {
                expanded = Some(found);
            }
        });
        expanded
    }

    fn is_point_semantically_before(&self, point: Vector2F, other: Vector2F) -> Option<bool> {
        let mut answer = None;
        self.each_shown(|row| {
            answer = answer.or_else(|| row.is_point_semantically_before(point, other))
        });
        answer
    }

    fn smart_select(&self, point: Vector2F, select: SmartSelectFn) -> Option<(Vector2F, Vector2F)> {
        let mut found = None;
        self.each_shown(|row| found = found.or_else(|| row.smart_select(point, select)));
        found
    }

    fn calculate_clickable_bounds(&self, selection: Option<Selection>) -> Vec<RectF> {
        let mut bounds = Vec::new();
        self.each_shown(|row| bounds.append(&mut row.calculate_clickable_bounds(selection)));
        bounds
    }
}

#[cfg(test)]
#[path = "transcript/tests.rs"]
mod tests;
