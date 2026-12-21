//! Layout-only elements for the settings pane: the responsive padding
//! container and the viewport width/height captures feeding it. Moved
//! verbatim from `settings_view.rs`; behaviour unchanged.
use std::any::Any;

use super::super::widgets::CONTENT_MAX_WIDTH;
use warpui::color::ColorU;
use warpui::elements::{Element, Point};
use warpui::event::DispatchedEvent;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::Vector2F;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, SizeConstraint,
};

pub(super) struct ResponsivePaddingContainer {
    child: Box<dyn Element>,
    theme_bg: ColorU,
    /// Actual content-pane pixel width captured by ViewportWidthCapture.
    /// 0 = not yet known (first frame); falls back to constraint.max.x() in that case.
    pane_width: f32,
    /// Padding computed in layout() and reused in paint()/size() for consistency.
    padding: Vector2F,
    /// Final size computed by layout(), including the viewport minimum height.
    /// Keeping this separately is important because the child scrollable may be
    /// shorter than the visible pane while the themed surface must still fill it.
    laid_out_size: Option<Vector2F>,
}

impl ResponsivePaddingContainer {
    pub(super) fn new(child: Box<dyn Element>, theme_bg: ColorU, pane_width: f32) -> Self {
        Self {
            child,
            theme_bg,
            pane_width,
            padding: Vector2F::zero(),
            laid_out_size: None,
        }
    }

    pub(super) fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }

    pub(super) fn content_width(pane_width: f32) -> f32 {
        let pane = if pane_width > 0.0 {
            pane_width
        } else {
            CONTENT_MAX_WIDTH + 80.0
        };
        (pane - 2.0 * Self::compute_padding(pane).x()).clamp(0.0, CONTENT_MAX_WIDTH)
    }

    fn compute_padding(effective_w: f32) -> Vector2F {
        // When wide enough, center the content by using symmetric padding.
        // The centering point is CONTENT_MAX_WIDTH (680) + 2 × min_padding (40 each side).
        const CONTENT_MAX: f32 = CONTENT_MAX_WIDTH;
        const MIN_PAD: f32 = 40.0;

        let padding_x = if effective_w > CONTENT_MAX + 2.0 * MIN_PAD {
            // Center: add equal side margins so the content area = CONTENT_MAX
            (effective_w - CONTENT_MAX) / 2.0
        } else if effective_w < 500.0 {
            12.0
        } else if effective_w < 700.0 {
            24.0
        } else {
            MIN_PAD
        };

        Vector2F::new(padding_x, 40.0)
    }
}

impl Element for ResponsivePaddingContainer {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        // Use the captured pane width when available (finite & non-zero).
        // Fall back to the constraint's max if pane_width is not yet known.
        let effective_w = if self.pane_width > 0.0 {
            self.pane_width
        } else if constraint.max.x().is_finite() {
            constraint.max.x()
        } else {
            CONTENT_MAX_WIDTH + 80.0 // safe first-frame guess: assume wide
        };

        let padding = Self::compute_padding(effective_w);
        self.padding = padding;

        // Content width = pane width minus both side paddings, clamped ≥ 0.
        let content_max_w = (effective_w - padding.x() * 2.0).max(0.0);

        let child_constraint = SizeConstraint::new(
            Vector2F::zero(),
            Vector2F::new(
                content_max_w,
                // Vertical max: pass through (scrollable gives ∞ in scroll direction).
                if constraint.max.y().is_finite() {
                    (constraint.max.y() - padding.y() * 2.0).max(0.0)
                } else {
                    f32::INFINITY
                },
            ),
        );

        let child_size = self.child.layout(child_constraint, ctx, app);
        let content_size = child_size + padding * 2.0;

        // Keep the themed surface at least as tall as the visible settings
        // viewport. Short pages otherwise shrink to their content height and
        // expose the workspace background below them, which makes the image
        // look darker/lighter in bands on tabs with little content.
        let min_viewport_height = if constraint.max.y().is_finite() {
            constraint.max.y()
        } else {
            0.0
        };
        let laid_out_size =
            Vector2F::new(content_size.x(), content_size.y().max(min_viewport_height));
        self.laid_out_size = Some(laid_out_size);
        laid_out_size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let size = self.size().unwrap_or(Vector2F::zero());
        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(origin, size))
            .with_background(self.theme_bg);
        self.child.paint(origin + self.padding, ctx, app);
    }

    fn size(&self) -> Option<Vector2F> {
        self.laid_out_size
            .or_else(|| self.child.size().map(|s| s + self.padding * 2.0))
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn bounds(&self) -> Option<RectF> {
        if let (Some(origin), Some(size)) = (self.child.origin(), self.size()) {
            let org = Vector2F::new(origin.x(), origin.y());
            Some(RectF::new(org, size))
        } else {
            self.child.bounds()
        }
    }

    fn parent_data(&self) -> Option<&dyn Any> {
        self.child.parent_data()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }
}

/// Transparent wrapper that captures the incoming layout constraint height
/// and sends it to the settings view. Internal scrollables (nav tree, icon
/// rail, theme gallery, content pane) cap against it — see `pane_height`.
pub(super) struct ViewportHeightCapture {
    pub(super) child: Box<dyn Element>,
    pub(super) tx: async_channel::Sender<f32>,
}

impl Element for ViewportHeightCapture {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let h = constraint.max.y();
        if h.is_finite() && h > 0.0 {
            let _ = self.tx.try_send(h);
        }
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn bounds(&self) -> Option<RectF> {
        self.child.bounds()
    }

    fn parent_data(&self) -> Option<&dyn Any> {
        self.child.parent_data()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }
}

/// Transparent wrapper that captures the incoming layout constraint width (the real
/// pane width from the workspace layout) and sends it to the settings view so that
/// `ResponsivePaddingContainer` can compute responsive padding correctly even when
/// `ClippedScrollable` passes an unbounded horizontal constraint to its content.
pub(super) struct ViewportWidthCapture {
    pub(super) child: Box<dyn Element>,
    pub(super) tx: async_channel::Sender<f32>,
}

impl Element for ViewportWidthCapture {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let w = constraint.max.x();
        if w.is_finite() && w > 0.0 {
            let _ = self.tx.try_send(w);
        }
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn bounds(&self) -> Option<RectF> {
        self.child.bounds()
    }

    fn parent_data(&self) -> Option<&dyn Any> {
        self.child.parent_data()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }
}
