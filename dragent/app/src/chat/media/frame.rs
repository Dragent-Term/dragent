//! Noting a moment of a video: pick a frame, draw or write on it, and put
//! it in the message box with its time. Frames are read in the background
//! through [`super::video`], one at a time: dragging along the bar shows the
//! frames it can keep up with and ends on the one asked for last. Marks are kept per moment
//! (a map by time in milliseconds), like pictures keep theirs when stepping.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, ParentElement, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui_core::elements::{DispatchEventResult, EventHandler};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::markup::Markup;
use super::tile::media_button;
use super::viewer::ViewerAction;
use crate::theme::{text_size, Theme};

/// One arrow-button step: a second, changed by Shift to one frame (1/30 s).
pub const SECOND_STEP_MS: u64 = 1_000;
/// One frame at 30 fps, in milliseconds. The fine step.
pub const FRAME_STEP_MS: u64 = 33;

/// Marking up a frame is offered only where a frame can be read (macOS).
pub fn frame_note_available() -> bool {
    cfg!(target_os = "macos")
}

/// A length in seconds as milliseconds, when the file says one.
pub fn duration_ms_of(seconds: Option<f32>) -> Option<u64> {
    seconds
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| (s * 1000.0).round() as u64)
}

/// Where a frame viewer opens: halfway in, at most a second in (the same
/// moment the tile's still comes from), or half a second when the length
/// is not known yet.
pub fn initial_ms(duration_ms: Option<u64>) -> u64 {
    match duration_ms {
        Some(d) => (d / 2).min(1_000),
        None => 500,
    }
}

/// A moment inside the video: never before the start, never past the end
/// when the end is known.
pub fn clamp_ms(at_ms: u64, duration_ms: Option<u64>) -> u64 {
    match duration_ms {
        Some(d) => at_ms.min(d),
        None => at_ms,
    }
}

/// The step an arrow button or arrow key asks for: one second, or one
/// frame (1/30 s) with Shift.
pub fn step_delta_ms(shift: bool, forward: bool) -> i64 {
    let step = if shift {
        FRAME_STEP_MS as i64
    } else {
        SECOND_STEP_MS as i64
    };
    if forward {
        step
    } else {
        -step
    }
}

/// `at_ms` moved by `delta_ms`, held inside the video.
pub fn stepped_ms(at_ms: u64, delta_ms: i64, duration_ms: Option<u64>) -> u64 {
    let moved = at_ms as i128 + delta_ms as i128;
    let moved = moved.clamp(0, i128::MAX) as u64;
    clamp_ms(moved, duration_ms)
}

/// "0:12", "12:34", "1:02:03" for a moment in milliseconds (rounded down,
/// so 12.9 s is still the twelfth second).
pub fn format_ms(at_ms: u64) -> String {
    let total = at_ms / 1_000;
    let (h, m, s) = (total / 3_600, (total % 3_600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "0:12 / 1:05" for the time bar; "--:--" for an end not known yet.
pub fn time_label(at_ms: u64, duration_ms: Option<u64>) -> String {
    match duration_ms {
        Some(d) => format!("{} / {}", format_ms(at_ms), format_ms(d)),
        None => format!("{} / --:--", format_ms(at_ms)),
    }
}

/// The moment a point `x` on a track from `left` spanning `width` asks
/// for, held inside the video. `None` when there is no known length (or
/// no track) to ask against.
pub fn ms_at_x(x: f32, track: (f32, f32), duration_ms: Option<u64>) -> Option<u64> {
    let (left, width) = track;
    let duration = duration_ms?;
    if width <= 0.0 || !x.is_finite() {
        return None;
    }
    let fraction = ((x - left) / width).clamp(0.0, 1.0);
    Some((fraction * duration as f32).round() as u64)
}

/// Where a moment sits on a track: `left` at the start, clamped at the end.
pub fn x_at_ms(at_ms: u64, track: (f32, f32), duration_ms: Option<u64>) -> f32 {
    let (left, width) = track;
    let Some(duration) = duration_ms.filter(|d| *d > 0) else {
        return left;
    };
    if width <= 0.0 {
        return left;
    }
    let fraction = (at_ms.min(duration) as f32 / duration as f32).clamp(0.0, 1.0);
    left + fraction * width
}

/// Fraction of the way through, 0 when there is no known length.
pub fn fraction(at_ms: u64, duration_ms: Option<u64>) -> f32 {
    match duration_ms.filter(|d| *d > 0) {
        Some(d) => (at_ms.min(d) as f32 / d as f32).clamp(0.0, 1.0),
        None => 0.0,
    }
}

/// The words that go with a noted frame: "At 0:12 in clip.mp4:", then the
/// pins' notes when there are any. With no notes it is that first line alone.
pub fn message_text(name: &str, at_ms: u64, notes: &str) -> String {
    let first = crate::i18n::translate_fmt(
        "chat.media.at-frame-in",
        "At {time} in {name}:",
        &[("time", &format_ms(at_ms)), ("name", name)],
    );
    let notes = notes.trim();
    if notes.is_empty() {
        first
    } else {
        format!("{first}\n{notes}")
    }
}

/// A frame of `path` at `at_ms`, as PNG bytes (blocking; background only).
pub fn frame_png_at(path: &Path, at_ms: u64) -> Option<Vec<u8>> {
    super::video::still_png_at(path, at_ms as f32 / 1_000.0)
}

/// One frame session: the moment asked for, the frame shown, and the
/// marks of every moment visited. The caller owns the live [`Markup`]
/// for the moment on screen and hands it to [`Self::seek`], which swaps
/// it with the marks kept for the moment it lands on.
#[derive(Clone, Debug)]
pub struct FrameState {
    pub path: PathBuf,
    pub duration_ms: Option<u64>,
    /// The moment asked for.
    pub at_ms: u64,
    /// The moment whose frame is shown, once one has arrived.
    pub present_ms: Option<u64>,
    /// The shown frame's PNG bytes.
    pub frame: Option<Arc<Vec<u8>>>,
    /// The shown frame's size in pixels.
    pub size: Option<(u32, u32)>,
    /// The moment being read. The next one waits until it is done.
    pub reading: Option<u64>,
    /// Marks kept per moment, in milliseconds.
    pub marks: HashMap<u64, Markup>,
    /// Why no frame could be read, in words for the viewer bar.
    pub failed: Option<String>,
}

/// What the time bar needs to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameView {
    pub at_ms: u64,
    pub duration_ms: Option<u64>,
    /// A newer frame is on its way; the old one stays until it lands.
    pub loading: bool,
}

impl FrameState {
    pub fn new(path: PathBuf, duration_ms: Option<u64>) -> Self {
        FrameState {
            path,
            duration_ms,
            at_ms: initial_ms(duration_ms),
            present_ms: None,
            frame: None,
            size: None,
            reading: None,
            marks: HashMap::new(),
            failed: None,
        }
    }

    /// A session that shows the tile's still until its first frame is read:
    /// the still may be of another moment.
    pub fn seeded(
        path: PathBuf,
        duration_ms: Option<u64>,
        at_ms: u64,
        png: Arc<Vec<u8>>,
        size: Option<(u32, u32)>,
    ) -> Self {
        let mut state = FrameState::new(path, duration_ms);
        state.at_ms = clamp_ms(at_ms, duration_ms);
        state.size = size.or_else(|| super::dimensions_of(&png).ok());
        state.frame = Some(png);
        state
    }

    pub fn set_duration(&mut self, duration_ms: Option<u64>) {
        if duration_ms.is_some() {
            self.duration_ms = duration_ms;
            self.at_ms = clamp_ms(self.at_ms, duration_ms);
        }
    }

    /// The moment to read next in the background, if there is one; answer
    /// with [`Self::landed`].
    pub fn next(&mut self) -> Option<u64> {
        if self.reading.is_some() || self.present_ms == Some(self.at_ms) {
            return None;
        }
        self.failed = None;
        self.reading = Some(self.at_ms);
        self.reading
    }

    /// Go to another moment, keeping this moment's marks aside and
    /// bringing back the new moment's. Returns what to read now.
    pub fn seek(&mut self, to_ms: u64, live: &mut Markup) -> Option<u64> {
        self.go(clamp_ms(to_ms, self.duration_ms), live);
        self.next()
    }

    fn go(&mut self, to_ms: u64, live: &mut Markup) {
        if to_ms == self.at_ms {
            return;
        }
        // Step away like stepping pictures: finish the half-made mark,
        // keep the rest under this moment, tool and colour carry over.
        live.discard_current();
        let (active, tool, color) = (live.active, live.tool, live.color);
        let away = std::mem::replace(live, Markup::armed(active, tool, color));
        if !away.marks.is_empty() {
            self.marks.insert(self.at_ms, away);
        }
        self.at_ms = to_ms;
        if let Some(saved) = self.marks.remove(&to_ms) {
            *live = saved;
        }
    }

    /// Step by `delta_ms` (see [`step_delta_ms`]), keeping marks likewise.
    pub fn step(&mut self, delta_ms: i64, live: &mut Markup) -> Option<u64> {
        let to_ms = stepped_ms(self.at_ms, delta_ms, self.duration_ms);
        self.seek(to_ms, live)
    }

    /// The frame at `at_ms` was read, or couldn't be: then it goes back to the
    /// moment on screen. Returns what to read now.
    pub fn landed(
        &mut self,
        at_ms: u64,
        png: Option<Arc<Vec<u8>>>,
        size: Option<(u32, u32)>,
        live: &mut Markup,
    ) -> Option<u64> {
        if self.reading != Some(at_ms) {
            return None;
        }
        self.reading = None;
        match png {
            Some(bytes) => {
                self.size = size.or_else(|| super::dimensions_of(&bytes).ok());
                self.present_ms = Some(at_ms);
                self.frame = Some(bytes);
            }
            None if at_ms == self.at_ms => {
                match self.present_ms {
                    Some(shown) => self.go(shown, live),
                    None => self.frame = None,
                }
                self.failed = Some(crate::i18n::translate(
                    "chat.media.frame-failed",
                    "Could not read a frame from this video",
                ));
                return None;
            }
            None => {}
        }
        self.next()
    }

    pub fn view(&self) -> FrameView {
        FrameView {
            at_ms: self.at_ms,
            duration_ms: self.duration_ms,
            loading: self.present_ms != Some(self.at_ms),
        }
    }

    /// The frame to send, with its moment: none while the one on screen is
    /// still another moment's than the marks are for.
    pub fn ready(&self) -> Option<(u64, Arc<Vec<u8>>)> {
        self.shown().filter(|_| self.present_ms == Some(self.at_ms))
    }

    /// The picture on screen, with the moment it is taken for.
    pub fn shown(&self) -> Option<(u64, Arc<Vec<u8>>)> {
        let png = self.frame.clone()?;
        Some((self.present_ms.unwrap_or(self.at_ms), png))
    }
}

// ── The time bar ─────────────────────────────────────────────────────────────

/// Widths the bar is laid out from, so a click knows where the track is.
const STEP_BUTTON: f32 = 32.0;
const LABEL_WIDTH: f32 = 118.0;
const BAR_GAP: f32 = 8.0;
const BAR_PAD_X: f32 = 10.0;
const TRACK_HEIGHT: f32 = 28.0;

/// The track's left edge and width inside a bar of `width` starting at `left`.
pub fn track_rect(left: f32, width: f32) -> (f32, f32) {
    let track =
        (width - 2.0 * BAR_PAD_X - 2.0 * STEP_BUTTON - LABEL_WIDTH - 3.0 * BAR_GAP).max(40.0);
    (left + BAR_PAD_X + STEP_BUTTON + BAR_GAP, track)
}

fn words(content: impl Into<String>, ui: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(content.into(), ui, text_size(size))
        .with_color(color)
        .finish()
}

fn step_button(
    label: &str,
    theme: &Theme,
    ui: FamilyId,
    on_action: &Arc<dyn Fn(ViewerAction) + Send + Sync>,
    delta_ms: i64,
) -> Box<dyn Element> {
    let on_action = on_action.clone();
    ConstrainedBox::new(media_button(
        label,
        false,
        theme,
        ui,
        Arc::new(move || on_action(ViewerAction::StepFrame(delta_ms))),
    ))
    .with_width(STEP_BUTTON)
    .finish()
}

/// The bar under the picture: step back, the track (drag or click to a
/// moment), step forward, and "0:12 / 1:05". `left`/`width` are the bar's
/// place in the window, which is where clicks land from.
pub fn render_time_bar(
    view: &FrameView,
    left: f32,
    width: f32,
    theme: &Theme,
    ui: FamilyId,
    on_action: &Arc<dyn Fn(ViewerAction) + Send + Sync>,
) -> Box<dyn Element> {
    let (track_left, track_width) = track_rect(left, width);
    let frac = fraction(view.at_ms, view.duration_ms);
    let line_color = theme.outline();
    let fill_color = if view.loading {
        theme.disabled_text()
    } else {
        theme.accent
    };
    let track_line = ConstrainedBox::new(warpui::elements::Empty::new().finish())
        .with_width(track_width)
        .with_height(6.0)
        .finish();
    let mut stacked = Stack::new().with_child(
        Container::new(track_line)
            .with_margin_top((TRACK_HEIGHT - 6.0) / 2.0)
            .with_background_color(line_color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
            .finish(),
    );
    if frac > 0.0 {
        let fill = ConstrainedBox::new(warpui::elements::Empty::new().finish())
            .with_width(track_width * frac)
            .with_height(6.0)
            .finish();
        stacked = stacked.with_positioned_child(
            Container::new(fill)
                .with_background_color(fill_color)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                .finish(),
            warpui::elements::OffsetPositioning::offset_from_parent(
                vec2f(0.0, (TRACK_HEIGHT - 6.0) / 2.0),
                warpui::elements::ParentOffsetBounds::ParentBySize,
                warpui::elements::ParentAnchor::TopLeft,
                warpui::elements::ChildAnchor::TopLeft,
            ),
        );
    }
    let knob = ConstrainedBox::new(warpui::elements::Empty::new().finish())
        .with_width(14.0)
        .with_height(14.0)
        .finish();
    stacked = stacked.with_positioned_child(
        Container::new(knob)
            .with_background_color(fill_color)
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .finish(),
        warpui::elements::OffsetPositioning::offset_from_parent(
            vec2f(
                (track_width * frac - 7.0).max(0.0),
                (TRACK_HEIGHT - 14.0) / 2.0,
            ),
            warpui::elements::ParentOffsetBounds::ParentBySize,
            warpui::elements::ParentAnchor::TopLeft,
            warpui::elements::ChildAnchor::TopLeft,
        ),
    );
    let track = ConstrainedBox::new(stacked.finish())
        .with_width(track_width)
        .with_height(TRACK_HEIGHT)
        .finish();
    let on_seek: Arc<dyn Fn(ViewerAction) + Send + Sync> = on_action.clone();
    let (seek_left, seek_width, seek_duration) = (track_left, track_width, view.duration_ms);
    let seek = move |x: f32| {
        if let Some(ms) = ms_at_x(x, (seek_left, seek_width), seek_duration) {
            on_seek(ViewerAction::SeekFrame(ms));
        }
    };
    let track_events = EventHandler::new(track)
        .on_left_mouse_down({
            let seek = seek.clone();
            move |_ctx, _app, position| {
                seek(position.x());
                DispatchEventResult::StopPropagation
            }
        })
        .on_mouse_dragged({
            let seek = seek.clone();
            move |_ctx, _app, position| {
                seek(position.x());
                DispatchEventResult::StopPropagation
            }
        })
        .finish();

    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(BAR_GAP)
        .with_child(step_button(
            "‹",
            theme,
            ui,
            on_action,
            step_delta_ms(false, false),
        ))
        .with_child(track_events)
        .with_child(step_button(
            "›",
            theme,
            ui,
            on_action,
            step_delta_ms(false, true),
        ))
        .with_child(
            ConstrainedBox::new(words(
                time_label(view.at_ms, view.duration_ms),
                ui,
                12.5,
                theme.sub_text(),
            ))
            .with_width(LABEL_WIDTH)
            .finish(),
        )
        .finish();
    Container::new(row)
        .with_padding_left(BAR_PAD_X)
        .with_padding_right(BAR_PAD_X)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::media::markup::{MarkColor, MarkTool};

    #[test]
    fn track_points_are_the_same_moment_both_ways() {
        let track = (100.0, 400.0);
        let duration = Some(65_000);
        // Start, middle, end.
        assert_eq!(x_at_ms(0, track, duration), 100.0);
        assert_eq!(x_at_ms(32_500, track, duration), 300.0);
        assert_eq!(x_at_ms(65_000, track, duration), 500.0);
        // Past either end clamps to the track's ends (and the video's).
        assert_eq!(x_at_ms(999_000, track, duration), 500.0);
        assert_eq!(ms_at_x(0.0, track, duration), Some(0));
        assert_eq!(ms_at_x(100.0, track, duration), Some(0));
        assert_eq!(ms_at_x(300.0, track, duration), Some(32_500));
        assert_eq!(ms_at_x(500.0, track, duration), Some(65_000));
        assert_eq!(ms_at_x(9_999.0, track, duration), Some(65_000));
        // Round trip at a few moments.
        for at in [0u64, 1, 12_000, 32_499, 64_999, 65_000] {
            let x = x_at_ms(at, track, duration);
            let back = ms_at_x(x, track, duration).unwrap();
            assert!(
                (back as i64 - at as i64).abs() <= 200,
                "{at} -> {x} -> {back}"
            );
        }
        // No known length, or no track: nothing to ask for.
        assert_eq!(ms_at_x(300.0, track, None), None);
        assert_eq!(ms_at_x(300.0, (100.0, 0.0), duration), None);
        assert_eq!(x_at_ms(12_000, track, None), 100.0);
        assert_eq!(x_at_ms(12_000, track, Some(0)), 100.0);
    }

    #[test]
    fn the_bar_track_sits_between_the_buttons_and_the_label() {
        let (left, width) = track_rect(14.0, 800.0);
        assert_eq!(left, 14.0 + BAR_PAD_X + STEP_BUTTON + BAR_GAP);
        // Track, buttons, gaps, label and padding exactly fill the bar.
        let used = 2.0 * BAR_PAD_X
            + STEP_BUTTON
            + BAR_GAP
            + width
            + BAR_GAP
            + STEP_BUTTON
            + BAR_GAP
            + LABEL_WIDTH;
        assert!((used - 800.0).abs() < 0.01, "{used}");
        // A narrow window still gets a usable track.
        assert_eq!(track_rect(0.0, 100.0).1, 40.0);
    }

    #[test]
    fn stepping_is_a_second_or_one_frame_and_stops_at_both_ends() {
        assert_eq!(step_delta_ms(false, true), 1_000);
        assert_eq!(step_delta_ms(false, false), -1_000);
        assert_eq!(step_delta_ms(true, true), FRAME_STEP_MS as i64);
        assert_eq!(step_delta_ms(true, false), -(FRAME_STEP_MS as i64));
        assert_eq!(FRAME_STEP_MS, 33, "one thirtieth of a second, in ms");

        let duration = Some(65_000);
        assert_eq!(stepped_ms(12_000, 1_000, duration), 13_000);
        assert_eq!(stepped_ms(12_000, -1_000, duration), 11_000);
        assert_eq!(stepped_ms(12_000, FRAME_STEP_MS as i64, duration), 12_033);
        assert_eq!(stepped_ms(0, -1_000, duration), 0);
        assert_eq!(stepped_ms(500, -1_000, duration), 0);
        assert_eq!(stepped_ms(64_500, 1_000, duration), 65_000);
        assert_eq!(stepped_ms(65_000, 1_000, duration), 65_000);
        // Unknown length: the start still holds, the end does not.
        assert_eq!(stepped_ms(0, -1_000, None), 0);
        assert_eq!(stepped_ms(12_000, 1_000, None), 13_000);
        assert_eq!(clamp_ms(999_000, duration), 65_000);
        assert_eq!(clamp_ms(999_000, None), 999_000);
    }

    #[test]
    fn times_read_as_people_read_them() {
        assert_eq!(format_ms(0), "0:00");
        assert_eq!(format_ms(12_000), "0:12");
        assert_eq!(format_ms(12_999), "0:12");
        assert_eq!(format_ms(65_000), "1:05");
        assert_eq!(format_ms(3_723_000), "1:02:03");
        assert_eq!(time_label(12_000, Some(65_000)), "0:12 / 1:05");
        assert_eq!(time_label(12_000, None), "0:12 / --:--");
        assert_eq!(initial_ms(Some(65_000)), 1_000);
        assert_eq!(initial_ms(Some(1_600)), 800);
        assert_eq!(initial_ms(None), 500);
        assert_eq!(duration_ms_of(Some(65.0)), Some(65_000));
        assert_eq!(duration_ms_of(Some(f32::NAN)), None);
        assert_eq!(duration_ms_of(None), None);
    }

    fn png_of(r: u8, g: u8, b: u8) -> Arc<Vec<u8>> {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([r, g, b, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        Arc::new(out)
    }

    #[test]
    fn frames_are_read_one_at_a_time_and_end_on_the_last_asked_for() {
        let mut state = FrameState::new(PathBuf::from("clip.mp4"), Some(65_000));
        let mut live = Markup::default();
        let size = Some((4, 4));
        assert_eq!(state.next(), Some(1_000));
        assert_eq!(state.next(), None, "it is being read");
        assert_eq!(state.landed(1_000, Some(png_of(255, 0, 0)), size, &mut live), None);
        assert!(!state.view().loading);

        // Dragged past many moments: only one read runs.
        assert_eq!(state.seek(12_000, &mut live), Some(12_000));
        assert_eq!(state.seek(20_000, &mut live), None);
        assert_eq!(state.seek(30_000, &mut live), None);
        assert_eq!(state.shown().map(|(at, _)| at), Some(1_000));
        assert!(state.ready().is_none(), "the marks are for another moment");
        // The one on the way is shown, then the last one is read.
        assert_eq!(state.landed(12_000, Some(png_of(0, 255, 0)), size, &mut live), Some(30_000));
        assert_eq!(state.shown().map(|(at, _)| at), Some(12_000));
        assert_eq!(state.landed(30_000, Some(png_of(0, 0, 255)), size, &mut live), None);
        assert_eq!(state.ready().map(|(at, _)| at), Some(30_000));
        assert_eq!(state.seek(30_000, &mut live), None);
    }

    #[test]
    fn a_frame_that_cannot_be_read_leaves_the_one_on_screen() {
        let mut state = FrameState::seeded(
            PathBuf::from("clip.mp4"),
            Some(65_000),
            12_000,
            png_of(9, 9, 9),
            Some((4, 4)),
        );
        let mut live = Markup::armed(true, MarkTool::Pin, MarkColor::Red);
        assert_eq!(state.next(), Some(12_000));
        assert_eq!(state.landed(12_000, Some(png_of(9, 9, 9)), None, &mut live), None);
        live.down((10.0, 10.0));
        live.set_pin_note("here");
        assert_eq!(state.seek(20_000, &mut live), Some(20_000));
        assert_eq!(state.landed(20_000, None, None, &mut live), None);
        assert_eq!(state.ready().map(|(at, _)| at), Some(12_000));
        assert_eq!(live.notes_text(), "1. here");
        assert!(state.failed.is_some());
    }

    #[test]
    fn marks_are_kept_with_their_moment() {
        let mut state = FrameState::new(PathBuf::from("clip.mp4"), Some(65_000));
        let mut live = Markup::armed(true, MarkTool::Pin, MarkColor::Red);
        state.at_ms = 12_000;
        live.down((10.0, 10.0));
        live.set_pin_note("here");

        // Away to another moment: live marks are that moment's (none yet),
        // the tool and colour carry over.
        state.seek(13_000, &mut live);
        assert!(live.marks.is_empty());
        assert!(live.active && live.tool == MarkTool::Pin);
        live.down((20.0, 20.0));
        live.set_pin_note("there");

        // On to a third moment, then back: each moment's pins are its own.
        state.seek(40_000, &mut live);
        assert!(live.marks.is_empty());
        state.seek(12_000, &mut live);
        assert_eq!(live.notes_text(), "1. here");
        state.seek(13_000, &mut live);
        assert_eq!(live.notes_text(), "1. there");

        // A half-made mark is thrown away by stepping, not kept.
        live.set_tool(MarkTool::Pen);
        live.down((1.0, 1.0));
        state.seek(12_000, &mut live);
        assert!(live.current().is_none());
        state.seek(13_000, &mut live);
        assert_eq!(live.marks.len(), 1, "only the finished pin survived");
        assert_eq!(live.notes_text(), "1. there");
    }

    #[test]
    fn the_message_text_starts_with_the_moment() {
        assert_eq!(message_text("clip.mp4", 12_000, ""), "At 0:12 in clip.mp4:");
        assert_eq!(
            message_text("clip.mp4", 12_000, "1. here\n2. there"),
            "At 0:12 in clip.mp4:\n1. here\n2. there"
        );
        // Notes with only spaces are no notes.
        assert_eq!(
            message_text("clip.mp4", 65_000, "  \n "),
            "At 1:05 in clip.mp4:"
        );
        assert_eq!(
            message_text("a b.mov", 3_723_000, "1. x"),
            "At 1:02:03 in a b.mov:\n1. x"
        );
    }

    #[test]
    fn a_seeded_frame_is_shown_until_its_own_is_read() {
        let mut state = FrameState::seeded(
            PathBuf::from("clip.mp4"),
            Some(65_000),
            999_999,
            png_of(1, 2, 3),
            None,
        );
        // Clamped into the video; size read from the PNG itself.
        assert_eq!(state.at_ms, 65_000);
        assert!(state.ready().is_none(), "it may be of another moment");
        assert_eq!(state.next(), Some(65_000));
        assert_eq!(state.size, Some((4, 4)));
        assert_eq!(state.shown().map(|(at, _)| at), Some(65_000));
        assert_eq!(
            state.view(),
            FrameView {
                at_ms: 65_000,
                duration_ms: Some(65_000),
                loading: true,
            }
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_video_gives_the_frame_at_each_moment() {
        // Writing the video is half the test: the still reader in
        // `video.rs` has never run on a real file. Two solid halves.
        let path = std::env::temp_dir().join(format!(
            "dragent-frame-test-{}-{}.mov",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_file(&path);
        mov_bytes::write(&path).expect("writing the test video failed");
        let cleanup = path.clone();

        let duration = super::super::video::probe_duration(&path);
        assert!(
            duration.is_some_and(|d| (1.8..2.2).contains(&d)),
            "length from the written file: {duration:?}"
        );

        let centre = |png: &[u8]| -> [u8; 4] {
            let img = image::load_from_memory(png).expect("frame is a picture");
            img.to_rgba8()
                .get_pixel(img.width() / 2, img.height() / 2)
                .0
        };
        let early = frame_png_at(&path, 250).expect("frame at 0:12-ish reads");
        let (r, g, b, a) = (
            centre(&early)[0],
            centre(&early)[1],
            centre(&early)[2],
            centre(&early)[3],
        );
        assert!(a > 0);
        assert!(
            r > 150 && r > g + 60 && r > b + 60,
            "early frame should be the red half, got r={r} g={g} b={b} a={a}"
        );
        let late = frame_png_at(&path, 1_750).expect("frame near the end reads");
        let (r, g, b, a) = (
            centre(&late)[0],
            centre(&late)[1],
            centre(&late)[2],
            centre(&late)[3],
        );
        assert!(a > 0);
        assert!(
            b > 150 && b > r + 60 && b > g + 60,
            "late frame should be the blue half, got r={r} g={g} b={b} a={a}"
        );

        let _ = std::fs::remove_file(cleanup);
    }

    /// A tiny two-second uncompressed movie built by hand: red for the
    /// first second, blue for the second. Test-only. (The system writer
    /// route needs an encoder this machine does not offer.)
    #[cfg(target_os = "macos")]
    mod mov_bytes {
        use std::path::Path;

        const W: u32 = 128;
        const H: u32 = 96;
        const FRAMES: u32 = 60; // 30 fps, two seconds

        fn bx(kind: &str, payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(payload.len() + 8);
            out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
            out.extend_from_slice(kind.as_bytes());
            out.extend_from_slice(payload);
            out
        }

        fn u32s(values: &[u32]) -> Vec<u8> {
            values.iter().flat_map(|v| v.to_be_bytes()).collect()
        }

        fn u16s(values: &[u16]) -> Vec<u8> {
            values.iter().flat_map(|v| v.to_be_bytes()).collect()
        }

        fn vf(flags: u32) -> Vec<u8> {
            flags.to_be_bytes().to_vec()
        }

        const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

        pub fn write(path: &Path) -> Result<(), String> {
            // Frames first: chunk 1 is the whole payload, at offset 8.
            let frame_size = (W * H * 4) as usize;
            let mut frames = Vec::with_capacity(frame_size * FRAMES as usize);
            for index in 0..FRAMES {
                let (b, g, r) = if index < 30 {
                    (40u8, 40u8, 220u8)
                } else {
                    (220u8, 40u8, 40u8)
                };
                for _ in 0..(W * H) {
                    frames.extend_from_slice(&[b, g, r, 255]);
                }
            }
            let mdat = bx("mdat", &frames);

            let mut mvhd = vf(0);
            mvhd.extend(u32s(&[0, 0, 30, FRAMES, 0x0001_0000]));
            mvhd.extend(u16s(&[0x0100, 0])); // volume, reserved
            mvhd.extend([0u8; 8]);
            mvhd.extend(u32s(&MATRIX));
            mvhd.extend([0u8; 24]);
            mvhd.extend(u32s(&[2])); // next track

            let mut tkhd = vf(7);
            tkhd.extend(u32s(&[0, 0, 1, 0, FRAMES]));
            tkhd.extend([0u8; 8]);
            tkhd.extend(u16s(&[0, 0, 0, 0])); // layer, alternate, volume, reserved
            tkhd.extend(u32s(&MATRIX));
            tkhd.extend(u32s(&[W << 16, H << 16]));

            let mut mdhd = vf(0);
            mdhd.extend(u32s(&[0, 0, 30, FRAMES]));
            mdhd.extend(u16s(&[0, 0]));

            let mut hdlr = vf(0);
            hdlr.extend(u32s(&[0]));
            hdlr.extend_from_slice(b"vide");
            hdlr.extend([0u8; 12]);
            hdlr.extend_from_slice(b"VideoHandler\0");

            let mut vmhd = vf(0);
            vmhd.extend(u16s(&[0, 0, 0, 0]));

            let mut dref = vf(0);
            dref.extend(u32s(&[1]));
            dref.extend(bx("url ", &[0, 0, 0, 1])); // self-contained media
            let dinf = bx("dinf", &bx("dref", &dref));

            let mut entry = vec![0u8; 6];
            entry.extend(u16s(&[1])); // data reference
            entry.extend(u16s(&[0, 0])); // pre-defined, reserved
            entry.extend([0u8; 12]);
            entry.extend(u16s(&[W as u16, H as u16]));
            entry.extend(u32s(&[0x0048_0000, 0x0048_0000])); // 72 dpi
            entry.extend(u32s(&[0])); // reserved
            entry.extend(u16s(&[1])); // frame count
            let mut compressor = vec![8u8];
            compressor.extend_from_slice(b"RawVideo");
            compressor.resize(32, 0);
            entry.extend(compressor);
            entry.extend(u16s(&[32, 0xffff])); // depth, pre-defined
            let mut stsd = vf(0);
            stsd.extend(u32s(&[1]));
            stsd.extend(bx("BGRA", &entry));

            let mut stts = vf(0);
            stts.extend(u32s(&[1, FRAMES, 1]));

            let mut stsc = vf(0);
            stsc.extend(u32s(&[1, 1, FRAMES, 1]));

            let mut stsz = vf(0);
            stsz.extend(u32s(&[0, FRAMES]));
            for _ in 0..FRAMES {
                stsz.extend(u32s(&[frame_size as u32]));
            }

            let mut stco = vf(0);
            stco.extend(u32s(&[1, 8])); // first chunk follows the mdat header

            let stbl = bx(
                "stbl",
                &[
                    bx("stsd", &stsd),
                    bx("stts", &stts),
                    bx("stsc", &stsc),
                    bx("stsz", &stsz),
                    bx("stco", &stco),
                ]
                .concat(),
            );
            let minf = bx("minf", &[bx("vmhd", &vmhd), dinf, stbl].concat());
            let mdia = bx(
                "mdia",
                &[bx("mdhd", &mdhd), bx("hdlr", &hdlr), minf].concat(),
            );
            let trak = bx("trak", &[bx("tkhd", &tkhd), mdia].concat());
            let moov = bx("moov", &[bx("mvhd", &mvhd), trak].concat());

            let mut file = mdat;
            file.extend(moov);
            std::fs::write(path, file).map_err(|e| e.to_string())
        }
    }
}
