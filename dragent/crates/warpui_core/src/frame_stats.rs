//! Where frame time goes, per stage, for the development perf probe.
//!
//! Recording is a handful of relaxed atomic adds per frame: no allocation,
//! no locking. [`snapshot`] reads the running totals; callers diff two
//! snapshots to get numbers for a time window.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

static RENDER_US: AtomicU64 = AtomicU64::new(0);
static LAYOUT_US: AtomicU64 = AtomicU64::new(0);
static PAINT_US: AtomicU64 = AtomicU64::new(0);
static ENCODE_US: AtomicU64 = AtomicU64::new(0);
static SCENES: AtomicU64 = AtomicU64::new(0);
static VIEWS_RENDERED: AtomicU64 = AtomicU64::new(0);

/// A frame stage that is timed.
#[derive(Debug, Clone, Copy)]
pub enum Stage {
    /// `View::render` of the notified views.
    Render,
    /// Element layout (and after-layout).
    Layout,
    /// Element paint into the scene.
    Paint,
    /// Turning the scene into GPU commands and submitting them.
    Encode,
}

pub fn record(stage: Stage, micros: u64) {
    let counter = match stage {
        Stage::Render => &RENDER_US,
        Stage::Layout => &LAYOUT_US,
        Stage::Paint => &PAINT_US,
        Stage::Encode => &ENCODE_US,
    };
    counter.fetch_add(micros, Ordering::Relaxed);
}

pub(crate) fn record_scene() {
    SCENES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_rendered_views(count: u64) {
    VIEWS_RENDERED.fetch_add(count, Ordering::Relaxed);
}

/// Running totals since launch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStageSnapshot {
    pub render_us: u64,
    pub layout_us: u64,
    pub paint_us: u64,
    pub encode_us: u64,
    /// Scenes built (a frame can build more than one when hover changes).
    pub scenes: u64,
    /// Views whose `render` ran.
    pub views_rendered: u64,
}

pub fn snapshot() -> FrameStageSnapshot {
    FrameStageSnapshot {
        render_us: RENDER_US.load(Ordering::Relaxed),
        layout_us: LAYOUT_US.load(Ordering::Relaxed),
        paint_us: PAINT_US.load(Ordering::Relaxed),
        encode_us: ENCODE_US.load(Ordering::Relaxed),
        scenes: SCENES.load(Ordering::Relaxed),
        views_rendered: VIEWS_RENDERED.load(Ordering::Relaxed),
    }
}

/// `DRAGENT_FULL_REPAINT=1` turns off the partial-frame shortcuts (a caret
/// blink re-renders its editor instead of only drawing a new frame), for
/// debugging a stale-looking view. Read once per process.
pub fn full_repaint_forced() -> bool {
    static FORCED: OnceLock<bool> = OnceLock::new();
    *FORCED.get_or_init(|| {
        std::env::var("DRAGENT_FULL_REPAINT")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}
