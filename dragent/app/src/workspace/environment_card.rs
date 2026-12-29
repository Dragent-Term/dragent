//! The Environment card: a fixed, rounded card as tall as what it holds, up
//! to the room there is. Its border and corners never move; what it holds
//! scrolls inside them, fading out where there is more. The installed agents
//! stay at its foot, unless they would take more than half of a short card:
//! then they scroll with the rest, so every row can always be reached.
//! The running workspace and the creation screen draw the same card.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment,
    Element, Empty, Fill, Flex, ParentElement, Point, ScrollbarWidth, Shrinkable, SizeConstraint,
};
use warpui::geometry::{
    rect::RectF,
    vector::{vec2f, Vector2F},
};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::ClipBounds;

use crate::theme::Theme;

/// Around the card in the workspace's column.
const MARGIN: f32 = 10.0;
/// The scrolling part keeps this far inside the border: near enough that the
/// rows run under the card's edge, far enough to stay inside its corners.
const INSET_Y: f32 = 2.0;
const INSET_X: f32 = 4.0;
/// The rest of the padding, which scrolls with the rows. The scrollbar lies
/// in the side part, beside them.
const PADDING_Y: f32 = 8.0;
const PADDING_X: f32 = 6.0;
/// Each side of the line over the foot.
const LINE_GAP: f32 = 6.0;
/// How far the rows fade at an edge with more behind it.
const FADE: f32 = 24.0;

/// The card in the workspace's column, `foot` closing it.
pub(super) fn environment_card(
    theme: &Theme,
    content: Box<dyn Element>,
    foot: Option<Box<dyn Element>>,
    scroll: &ClippedScrollStateHandle,
) -> Box<dyn Element> {
    let card = Container::new(card(theme, content, foot, scroll))
        .with_uniform_padding(MARGIN)
        .finish();
    // A column, so a short card isn't stretched to the column's height.
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(Shrinkable::new(1.0, card).finish())
        .finish()
}

/// The card itself, without room around it. It takes the width it is given.
pub(super) fn card(
    theme: &Theme,
    content: Box<dyn Element>,
    foot: Option<Box<dyn Element>>,
    scroll: &ClippedScrollStateHandle,
) -> Box<dyn Element> {
    // Under a translucent window the card is glass: the raised tone at a
    // clearly see-through alpha, floored and capped so text stays readable.
    let background = if theme.whole_window_glass() {
        let fill = theme.popover_background();
        let alpha = (theme.background.a as f32 * 0.6).clamp(96.0, 168.0) as u8;
        ColorU::new(fill.r, fill.g, fill.b, alpha)
    } else {
        theme.surface_1()
    };
    let shared = Rc::new(Shared::default());
    let foot = foot.map(|foot| {
        let line = Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_height(1.0)
                .finish(),
        )
        .with_background_color(theme.outline())
        .with_margin_bottom(LINE_GAP)
        .finish();
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(line)
                .with_child(foot)
                .finish(),
        )
        .with_padding_left(PADDING_X)
        .with_padding_right(PADDING_X)
        .with_padding_bottom(PADDING_Y)
        .finish()
    });
    let rows = Container::new(content)
        .with_padding_left(PADDING_X)
        .with_padding_right(PADDING_X)
        .with_padding_top(PADDING_Y)
        .with_padding_bottom(if foot.is_some() { LINE_GAP } else { PADDING_Y })
        .finish();
    let rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(rows)
        .with_child(
            JoinedFoot {
                shared: shared.clone(),
            }
            .finish(),
        )
        .finish();
    let rows = Faded {
        child: rows,
        scroll: scroll.clone(),
        shared: shared.clone(),
        // Paint can only cover rows, so glass, which shows the window
        // through, has a plain edge.
        color: (background.a == 255).then_some(background),
    };
    let scroller = ClippedScrollable::vertical(
        scroll.clone(),
        rows.finish(),
        ScrollbarWidth::Auto,
        theme.disabled_text().into(),
        theme.sub_text().into(),
        background.into(),
    )
    .with_overlayed_scrollbar()
    .with_padding_end(0.0)
    .finish();
    Container::new(
        CardBody {
            scroller,
            foot,
            shared,
            size: None,
            origin: None,
        }
        .finish(),
    )
    .with_background_color(background)
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(16.0)))
    .with_padding_left(INSET_X)
    .with_padding_right(INSET_X)
    .with_padding_top(INSET_Y)
    .with_padding_bottom(INSET_Y)
    .finish()
}

/// What the parts of one card tell each other while it is laid out.
#[derive(Default)]
struct Shared {
    /// The foot, while it scrolls with the rows.
    joined: RefCell<Option<Box<dyn Element>>>,
    /// The height the rows show in.
    room: Cell<f32>,
}

/// The scrolling rows, and the foot under them. The rows get what the foot
/// leaves, and the body is no taller than both need.
struct CardBody {
    scroller: Box<dyn Element>,
    foot: Option<Box<dyn Element>>,
    shared: Rc<Shared>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Element for CardBody {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let (width, height) = (constraint.max.x(), constraint.max.y());
        let up_to = |height| SizeConstraint::new(vec2f(width, 0.0), vec2f(width, height));
        // An earlier pass may have let the foot scroll.
        if let Some(foot) = self.shared.joined.borrow_mut().take() {
            self.foot = Some(foot);
        }
        let mut foot_height = match &mut self.foot {
            Some(foot) => foot.layout(up_to(f32::INFINITY), ctx, app).y(),
            None => 0.0,
        };
        if foot_height * 2.0 > height {
            *self.shared.joined.borrow_mut() = self.foot.take();
            foot_height = 0.0;
        }
        let rows = self
            .scroller
            .layout(up_to((height - foot_height).max(0.0)), ctx, app)
            .y();
        self.shared.room.set(rows);
        let size = vec2f(width, rows + foot_height);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.scroller.after_layout(ctx, app);
        if let Some(foot) = &mut self.foot {
            foot.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.scroller.paint(origin, ctx, app);
        if let Some(foot) = &mut self.foot {
            foot.paint(origin + vec2f(0.0, self.shared.room.get()), ctx, app);
        }
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        let in_rows = self.scroller.dispatch_event(event, ctx, app);
        let in_foot = match &mut self.foot {
            Some(foot) => foot.dispatch_event(event, ctx, app),
            None => false,
        };
        in_rows || in_foot
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

/// Where the foot goes under the last row, when it scrolls with them.
struct JoinedFoot {
    shared: Rc<Shared>,
}

impl Element for JoinedFoot {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        match self.shared.joined.borrow_mut().as_mut() {
            Some(foot) => foot.layout(constraint, ctx, app),
            None => Vector2F::zero(),
        }
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        if let Some(foot) = self.shared.joined.borrow_mut().as_mut() {
            foot.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        if let Some(foot) = self.shared.joined.borrow_mut().as_mut() {
            foot.paint(origin, ctx, app);
        }
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        match self.shared.joined.borrow_mut().as_mut() {
            Some(foot) => foot.dispatch_event(event, ctx, app),
            None => false,
        }
    }

    fn size(&self) -> Option<Vector2F> {
        match self.shared.joined.borrow().as_ref() {
            Some(foot) => foot.size(),
            None => Some(Vector2F::zero()),
        }
    }

    fn origin(&self) -> Option<Point> {
        self.shared
            .joined
            .borrow()
            .as_ref()
            .and_then(|foot| foot.origin())
    }
}

/// How far the rows fade at the top and at the bottom: as far as they go on
/// past that edge, up to [`FADE`].
fn fades(scrolled: f32, rows: f32, room: f32) -> (f32, f32) {
    (
        scrolled.clamp(0.0, FADE),
        (rows - scrolled - room).clamp(0.0, FADE),
    )
}

/// The rows, fading into the card where they go on past an edge. Painted
/// among them, so the scrollbar stays on top.
struct Faded {
    child: Box<dyn Element>,
    scroll: ClippedScrollStateHandle,
    shared: Rc<Shared>,
    color: Option<ColorU>,
}

impl Element for Faded {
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
        self.child.paint(origin, ctx, app);
        let (Some(color), Some(size)) = (self.color, self.child.size()) else {
            return;
        };
        let scrolled = self.scroll.scroll_start().as_f32();
        let room = self.shared.room.get();
        let (top, bottom) = fades(scrolled, size.y(), room);
        // Only as wide as the rows: any wider would paint over the corners.
        let width = size.x() - 2.0 * PADDING_X;
        if width <= 0.0 || (top <= 0.0 && bottom <= 0.0) {
            return;
        }
        // The rows are painted shifted up by what is scrolled.
        let edge = origin + vec2f(PADDING_X, scrolled);
        let clear = ColorU { a: 0, ..color };
        ctx.scene.start_layer(ClipBounds::ActiveLayer);
        ctx.scene.set_active_layer_click_through();
        for (y, height, from, to) in [
            (0.0, top, color, clear),
            (room - bottom, bottom, clear, color),
        ] {
            if height > 0.0 {
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        edge + vec2f(0.0, y),
                        vec2f(width, height),
                    ))
                    .with_background(Fill::Gradient {
                        start: vec2f(0.0, 0.0),
                        end: vec2f(0.0, 1.0),
                        start_color: from,
                        end_color: to,
                    });
            }
        }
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
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}

/// A sample foot for the preview tool: the first few agents, then the +.
pub(crate) fn preview_foot(theme: &Theme) -> Box<dyn Element> {
    use super::agent_rail::{agent_icon_cell, agent_strip_layout, definition_icon};
    let mut icons = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0);
    for definition in super::agent_definition::all_definitions(&[], theme.is_dark)
        .iter()
        .take(6)
    {
        icons = icons.with_child(agent_icon_cell(definition_icon(
            definition, theme, 15.4, false,
        )));
    }
    agent_strip_layout(
        &ClippedScrollStateHandle::default(),
        icons.finish(),
        agent_icon_cell(crate::icons::render_icon(
            crate::icons::AppIcon::Plus,
            theme.sub_text(),
            14.0,
        )),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use warpui::elements::SavePosition;
    use warpui::{Entity, View};
    use warpui_core::platform::WindowStyle;
    use warpui_core::units::IntoPixels;
    use warpui_core::{App, Presenter, WindowInvalidation};

    use super::*;

    const WIDTH: f32 = 300.0;
    const FOOT: f32 = 40.0;
    const ROW: f32 = 30.0;

    /// The card over `rows` rows, in a column `height` tall.
    struct Harness {
        rows: usize,
        height: f32,
        scroll: ClippedScrollStateHandle,
    }

    impl Entity for Harness {
        type Event = ();
    }

    impl View for Harness {
        fn ui_name() -> &'static str {
            "EnvironmentCardHarness"
        }

        fn render(&self, _app: &AppContext) -> Box<dyn Element> {
            let block = |height: f32, id: &str| {
                SavePosition::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_height(height)
                        .finish(),
                    id,
                )
                .finish()
            };
            let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
            for index in 0..self.rows {
                rows = rows.with_child(block(ROW, &format!("row_{index}")));
            }
            ConstrainedBox::new(environment_card(
                &Theme::dark(),
                rows.finish(),
                Some(block(FOOT, "foot")),
                &self.scroll,
            ))
            .with_width(WIDTH)
            // The test window redraws at a size of its own.
            .with_max_height(self.height)
            .finish()
        }
    }

    impl warpui_core::TypedActionView for Harness {
        type Action = ();
    }

    /// Where the first row, the last row and the foot are painted, with the
    /// rows scrolled by `scrolled` at most, and how far they can scroll.
    fn painted(rows: usize, height: f32, scrolled: f32) -> ([RectF; 3], f32) {
        App::test((), |mut app| async move {
            let app = &mut app;
            let scroll = ClippedScrollStateHandle::default();
            scroll.scroll_to(scrolled.into_pixels());
            let state = scroll.clone();
            let (window_id, _harness) =
                app.add_window(WindowStyle::NotStealFocus, move |_| Harness {
                    rows,
                    height,
                    scroll: state,
                });
            let mut presenter = Presenter::new(window_id);
            let invalidation = WindowInvalidation {
                updated: HashSet::from([app.root_view_id(window_id).unwrap()]),
                ..Default::default()
            };
            app.update(move |ctx| {
                presenter.invalidate(invalidation, ctx);
                presenter.build_scene(vec2f(WIDTH, height), 1.0, None, ctx);
            });
            let at = |id: String| {
                app.read(|ctx| ctx.element_position_by_id_at_last_frame(window_id, &id))
                    .unwrap_or_else(|| panic!("{id} wasn't painted"))
            };
            let places = [
                at("row_0".into()),
                at(format!("row_{}", rows - 1)),
                at("foot".into()),
            ];
            (places, scroll.max_scroll().as_f32())
        })
    }

    #[test]
    fn a_short_card_is_as_tall_as_its_rows() {
        let ([first, last, foot], max) = painted(2, 600.0, 0.0);
        assert_eq!(max, 0.0);
        assert_eq!(last.min_y(), first.max_y());
        assert_eq!(foot.min_y(), last.max_y() + 2.0 * LINE_GAP + 1.0);
    }

    #[test]
    fn the_foot_stays_while_the_rows_scroll() {
        let ([first, _, foot], max) = painted(40, 600.0, 0.0);
        let ([scrolled_first, _, scrolled_foot], _) = painted(40, 600.0, 100.0);
        assert!(max > 100.0);
        assert_eq!(scrolled_first.min_y(), first.min_y() - 100.0);
        assert_eq!(scrolled_foot, foot);
        // Inside the card's bottom edge, which is inside the window.
        assert!((foot.max_y() - (600.0 - MARGIN - 1.0 - INSET_Y - PADDING_Y)).abs() < 0.01);
    }

    #[test]
    fn the_last_row_scrolls_clear_of_the_foot() {
        let ([_, last, foot], _) = painted(40, 600.0, 100_000.0);
        assert!((foot.min_y() - (last.max_y() + 2.0 * LINE_GAP + 1.0)).abs() < 0.01);
    }

    #[test]
    fn in_a_low_window_the_foot_scrolls_with_the_rows() {
        let ([_, last, foot], max) = painted(10, 110.0, 0.0);
        assert!(max > 0.0);
        assert!(foot.min_y() > last.max_y() && foot.min_y() > 110.0);
        let ([_, _, foot], _) = painted(10, 110.0, 100_000.0);
        assert!(foot.max_y() <= 110.0 - MARGIN);
    }

    #[test]
    fn an_edge_fades_only_with_rows_behind_it() {
        assert_eq!(fades(0.0, 300.0, 300.0), (0.0, 0.0));
        assert_eq!(fades(0.0, 500.0, 300.0), (0.0, FADE));
        assert_eq!(fades(10.0, 500.0, 300.0), (10.0, FADE));
        assert_eq!(fades(200.0, 500.0, 300.0), (FADE, 0.0));
    }
}
