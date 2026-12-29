//! Behind the start screens ("Start with a project" and the New Workspace
//! prompt): a night of twinkling stars with Dragent's name among them (see
//! `dragent_aurora`), and along the foot terminal prompt marks over which
//! the light rolls like hills (see [`super::prompt_marks`]). The screen's
//! own content paints on top, unchanged, and gets every event; the sky dims
//! behind its heading and cards (marked with [`QuietZone`]).
//!
//! Cost: the sky is one image. It is redrawn on the CPU (a few
//! milliseconds, on a background thread after the first picture) only when
//! the motion has moved on: at 15 fps for a few
//! seconds after input, then 6 fps; once a second while the app is in the
//! background; never while the screens are gone (the loop is re-armed by
//! `paint` only); and once, as a still picture, when the system asks for
//! reduced motion.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use dragent_aurora::{Palette, Zone};
use warpui::elements::{Element, Fill, Point, SizeConstraint};
use warpui::geometry::{
    rect::RectF,
    vector::{vec2f, Vector2F},
};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::image_cache::StaticImage;
use warpui_core::scene::CornerRadius;
use warpui_core::ClipBounds;
use web_time::Instant;

use crate::theme::Theme;

/// While someone is using the screen.
const ACTIVE_FRAME: Duration = Duration::from_millis(66);
/// After [`IDLE_AFTER`] without input: the light is slow enough that 6 fps
/// still looks continuous.
const IDLE_FRAME: Duration = Duration::from_millis(166);
/// With the app in the background: only enough to keep the loop alive.
const BACKGROUND_FRAME: Duration = Duration::from_secs(1);
const IDLE_AFTER: Duration = Duration::from_secs(5);

/// How far down the screen the wash reaches (fraction of the height).
const WASH_DEPTH: f32 = 0.62;

thread_local! {
    /// When the sky started moving: one clock for every screen, so
    /// switching between the two screens doesn't restart the drift.
    static START: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The last event the screen saw, for the idle frame rate.
    static LAST_INPUT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The system's reduce-motion answer and when it was read.
    static REDUCE_MOTION: Cell<Option<(Instant, bool)>> = const { Cell::new(None) };
    /// The last drawn sky, reused until the motion moves on.
    static SKY: RefCell<Option<(SkyKey, Arc<StaticImage>)>> = const { RefCell::new(None) };
    /// Where the content's quiet zones painted, relative to the screen:
    /// filled while the content paints, used by the next frame's sky.
    static ZONES: RefCell<Vec<Zone>> = const { RefCell::new(Vec::new()) };
    /// What [`ZONES`] held after the last whole frame.
    static LAST_ZONES: RefCell<Vec<Zone>> = const { RefCell::new(Vec::new()) };
    /// The screen being painted (for [`QuietZone`]): its origin.
    static SCREEN_ORIGIN: Cell<Option<Vector2F>> = const { Cell::new(None) };
}

/// Whether the sky may move. False when the system asks for reduced
/// motion (read at most every two seconds; it's one property lookup).
pub(crate) fn motion_enabled() -> bool {
    REDUCE_MOTION.with(|cell| {
        if let Some((at, reduce)) = cell.get() {
            if at.elapsed() < Duration::from_secs(2) {
                return !reduce;
            }
        }
        let reduce = system_reduce_motion();
        cell.set(Some((Instant::now(), reduce)));
        !reduce
    })
}

#[cfg(target_os = "macos")]
fn system_reduce_motion() -> bool {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    // SAFETY: plain AppKit getters on the shared workspace, on the UI
    // thread; nothing is retained past the call.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduce.as_bool()
    }
}

#[cfg(not(target_os = "macos"))]
fn system_reduce_motion() -> bool {
    false
}

/// Seconds the sky has been moving (0 when motion is off: a still frame).
pub(crate) fn clock(moving: bool) -> f32 {
    if !moving {
        return 0.0;
    }
    START.with(|start| {
        let at = start.get().unwrap_or_else(|| {
            let now = Instant::now();
            start.set(Some(now));
            now
        });
        at.elapsed().as_secs_f32()
    })
}

/// The sky's palette, from the theme.
fn palette(theme: &Theme) -> Palette {
    let rgb = |c: warpui::color::ColorU| [c.r, c.g, c.b];
    let (star_alpha, haze_alpha) = theme.ambient_sky_strength();
    Palette {
        word: theme.ambient_word().map(rgb),
        stars: rgb(theme.ambient_stars()),
        star_alpha,
        haze_alpha,
        light: !theme.is_dark,
    }
}

/// How often the picture is worth redrawing: the hills take 37-46 s, the
/// shimmer and twinkle a few; 15 steps a second is smooth for all of them.
const SKY_STEPS_PER_SECOND: f32 = 15.0;

/// What a drawn sky depends on.
#[derive(Clone, PartialEq)]
struct SkyKey {
    size: (u32, u32),
    step: u64,
    palette: Palette,
    zones: Vec<Zone>,
}

impl SkyKey {
    /// The same picture apart from the motion's step.
    fn same_scene(&self, other: &SkyKey) -> bool {
        self.size == other.size && self.palette == other.palette && self.zones == other.zones
    }
}

fn draw_sky(key: &SkyKey) -> dragent_aurora::Raster {
    dragent_aurora::render(
        &dragent_aurora::Frame {
            width: key.size.0 as f32,
            height: key.size.1 as f32,
            time: key.step as f32 / SKY_STEPS_PER_SECOND,
            zones: &key.zones,
            banner: Some("Dragent"),
        },
        &key.palette,
    )
}

/// Draws the sky's next steps on a background thread, so the UI thread
/// never spends the few milliseconds a whole-screen raster takes while
/// someone types on a start screen. Only the newest request is kept.
struct SkyPainter {
    request: std::sync::Mutex<Option<SkyKey>>,
    wake: std::sync::Condvar,
    done: std::sync::Mutex<Option<(SkyKey, dragent_aurora::Raster)>>,
}

fn sky_painter() -> Option<&'static SkyPainter> {
    static PAINTER: std::sync::OnceLock<Option<&'static SkyPainter>> = std::sync::OnceLock::new();
    *PAINTER.get_or_init(|| {
        let painter: &'static SkyPainter = Box::leak(Box::new(SkyPainter {
            request: std::sync::Mutex::new(None),
            wake: std::sync::Condvar::new(),
            done: std::sync::Mutex::new(None),
        }));
        std::thread::Builder::new()
            .name("aurora-sky".into())
            .spawn(move || loop {
                let key = {
                    let Ok(mut request) = painter.request.lock() else {
                        return;
                    };
                    loop {
                        if let Some(key) = request.take() {
                            break key;
                        }
                        let Ok(next) = painter.wake.wait(request) else {
                            return;
                        };
                        request = next;
                    }
                };
                let raster = draw_sky(&key);
                if let Ok(mut done) = painter.done.lock() {
                    *done = Some((key, raster));
                }
            })
            .ok()
            .map(|_| painter)
    })
}

/// The sky for this frame: the last one if nothing moved, else a new one.
///
/// When only the motion moved on, the newest picture the background
/// painter finished is shown (one step behind, invisible at these speeds)
/// and the current step is handed to it. The first picture, and any after a
/// resize, theme or layout change, is drawn here directly so it is never
/// wrong for even a frame.
fn sky(size: Vector2F, theme: &Theme, t: f32, zones: Vec<Zone>) -> Option<Arc<StaticImage>> {
    let key = SkyKey {
        size: (size.x().round() as u32, size.y().round() as u32),
        step: (t * SKY_STEPS_PER_SECOND) as u64,
        palette: palette(theme),
        zones,
    };
    let cached = SKY.with(|sky| sky.borrow().clone());
    if let Some((cached_key, image)) = &cached {
        if *cached_key == key {
            return Some(image.clone());
        }
        if cached_key.same_scene(&key) {
            if let Some(painter) = sky_painter() {
                let mut shown = (cached_key.clone(), image.clone());
                let finished = painter.done.lock().ok().and_then(|mut done| done.take());
                if let Some((done_key, raster)) = finished {
                    if done_key.same_scene(&key) && done_key.step > cached_key.step {
                        if let Some(image) =
                            StaticImage::from_rgba(raster.width, raster.height, raster.pixels)
                        {
                            shown = (done_key, Arc::new(image));
                            SKY.with(|sky| *sky.borrow_mut() = Some(shown.clone()));
                        }
                    }
                }
                if shown.0 != key {
                    if let Ok(mut request) = painter.request.lock() {
                        *request = Some(key);
                        painter.wake.notify_one();
                    }
                }
                return Some(shown.1);
            }
        }
    }
    let raster = draw_sky(&key);
    let image = Arc::new(StaticImage::from_rgba(
        raster.width,
        raster.height,
        raster.pixels,
    )?);
    SKY.with(|sky| *sky.borrow_mut() = Some((key, image.clone())));
    Some(image)
}

/// Paints the wash and the sky for `size` at `origin`, `t` seconds in.
fn paint_sky(origin: Vector2F, size: Vector2F, theme: &Theme, t: f32, ctx: &mut PaintContext) {
    let (w, h) = (size.x(), size.y());
    if w < 1.0 || h < 1.0 {
        return;
    }
    ctx.scene
        .draw_rect_without_hit_recording(RectF::new(origin, vec2f(w, h * WASH_DEPTH)))
        .with_background(Fill::Gradient {
            start: vec2f(0.0, 0.0),
            end: vec2f(0.0, 1.0),
            start_color: theme.ambient_wash(),
            end_color: theme.ambient_wash_end(),
        });
    let zones = LAST_ZONES.with(|zones| zones.borrow().clone());
    let frame = dragent_aurora::Frame { width: w, height: h, time: t, zones: &zones, banner: None };
    let marks = dragent_aurora::marks::Field::foot(&frame).marks();
    if let Some(image) = sky(size, theme, t, zones) {
        // One pixel per point: drawn at its own size in points.
        let bounds = RectF::new(origin, vec2f(image.width() as f32, image.height() as f32));
        ctx.scene
            .draw_image(bounds, image, 1.0, CornerRadius::default());
    }
    super::prompt_marks::paint(origin, &marks, theme, ctx);
}

/// Wraps a start screen: paints the sky under it, then the screen as is.
pub(crate) struct AmbientBackground {
    child: Box<dyn Element>,
    theme: Theme,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl AmbientBackground {
    pub(crate) fn new(child: Box<dyn Element>, theme: &Theme) -> Self {
        Self {
            child,
            theme: *theme,
            origin: None,
            size: None,
        }
    }
}

impl Element for AmbientBackground {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let point = Point::from_vec2f(origin, ctx.scene.z_index());
        self.origin = Some(point);
        let size = self.size.unwrap_or_default();
        let moving = motion_enabled();
        let used_zones = LAST_ZONES.with(|zones| zones.borrow().clone());
        ZONES.with(|zones| zones.borrow_mut().clear());
        SCREEN_ORIGIN.with(|at| at.set(Some(origin)));
        let visible = match ctx.scene.visible_rect(point, size) {
            Some(bounds) => {
                // The sky gets a layer of its own: within one layer images
                // are drawn after filled shapes, so sharing a layer would put
                // the sky over the content's cards and boxes.
                ctx.scene.start_layer(ClipBounds::BoundedBy(bounds));
                paint_sky(origin, size, &self.theme, clock(moving), ctx);
                ctx.scene.stop_layer();
                ctx.scene.start_layer(ClipBounds::BoundedBy(bounds));
                self.child.paint(origin, ctx, app);
                ctx.scene.stop_layer();
                true
            }
            None => {
                self.child.paint(origin, ctx, app);
                false
            }
        };
        SCREEN_ORIGIN.with(|at| at.set(None));
        let zones = ZONES.with(|zones| std::mem::take(&mut *zones.borrow_mut()));
        let zones_moved = zones != used_zones;
        LAST_ZONES.with(|last| *last.borrow_mut() = zones);
        // Clipped out of view: no sky drawn, so no next frame either.
        if !visible {
            return;
        }
        if !moving {
            // A still sky: one more frame only if the content moved, so
            // the quiet zones sit behind it.
            if zones_moved {
                ctx.repaint_after(Duration::from_millis(16));
            }
            return;
        }
        let recent_input =
            LAST_INPUT.with(|at| at.get().is_some_and(|at| at.elapsed() < IDLE_AFTER));
        let next = if zones_moved {
            // The content moved: put the quiet zones behind it now.
            Duration::from_millis(16)
        } else if !app.windows().app_is_active() {
            BACKGROUND_FRAME
        } else if recent_input {
            ACTIVE_FRAME
        } else {
            IDLE_FRAME
        };
        ctx.repaint_after(next);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        // The frame loop re-sends the last mouse position after every frame
        // (to refresh hover states); that is not someone using the screen,
        // and counting it kept the sky at the active rate forever.
        let synthetic = matches!(
            event.raw_event(),
            warpui_core::Event::MouseMoved {
                is_synthetic: true,
                ..
            }
        );
        if !synthetic {
            LAST_INPUT.with(|at| at.set(Some(Instant::now())));
        }
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

/// Marks part of a start screen (its heading and cards) to keep the sky
/// quiet behind. Paints its child unchanged.
pub(crate) struct QuietZone {
    child: Box<dyn Element>,
}

impl QuietZone {
    pub(crate) fn new(child: Box<dyn Element>) -> Self {
        Self { child }
    }
}

impl Element for QuietZone {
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
        if let (Some(screen), Some(size)) = (SCREEN_ORIGIN.with(Cell::get), self.child.size()) {
            let at = origin - screen;
            ZONES.with(|zones| {
                zones.borrow_mut().push(Zone {
                    x0: at.x().round(),
                    y0: at.y().round(),
                    x1: (at.x() + size.x()).round(),
                    y1: (at.y() + size.y()).round(),
                })
            });
        }
        self.child.paint(origin, ctx, app);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_frame_when_motion_is_off() {
        assert_eq!(clock(false), 0.0);
    }

    #[test]
    fn sky_colours_come_from_the_theme() {
        let dark = palette(&Theme::dark());
        let theme = Theme::dark();
        assert_eq!(
            dark.word[0],
            [theme.accent.r, theme.accent.g, theme.accent.b]
        );
        let second = theme.ambient_word()[1];
        assert_eq!(dark.word[1], [second.r, second.g, second.b]);
        assert!(!dark.light);
        let light = palette(&Theme::light());
        assert!(light.light);
        assert!(light.star_alpha < dark.star_alpha);
        let gruvbox = palette(&Theme::from_id("gruvbox_dark"));
        assert_ne!(gruvbox.word, dark.word);
    }

    #[test]
    fn the_sky_is_reused_until_it_moves() {
        let theme = Theme::dark();
        let size = vec2f(400.0, 300.0);
        let a = sky(size, &theme, 1.0, Vec::new()).unwrap();
        let b = sky(size, &theme, 1.01, Vec::new()).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        // A later step is drawn in the background: the last picture shows
        // until the new one is ready, then a following frame picks it up.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let c = loop {
            let c = sky(size, &theme, 2.0, Vec::new()).unwrap();
            if !Arc::ptr_eq(&a, &c) || std::time::Instant::now() > deadline {
                break c;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!((c.width(), c.height()), (400, 300));
        // A new size is never shown stale: drawn at once.
        let d = sky(vec2f(500.0, 300.0), &theme, 2.0, Vec::new()).unwrap();
        assert_eq!((d.width(), d.height()), (500, 300));
    }
}
