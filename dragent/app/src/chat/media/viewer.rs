//! The full-window image viewer: step through, zoom, pan, and act on the
//! picture. The caller owns [`ViewerState`] and applies [`ViewerAction`]s.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use warpui_core::elements::MouseStateHandle;
use warpui_core::event::ModifiersState;

use super::markup::{picture_point, EscapeMark, MarkColor, MarkTool, Markup};
use super::source::ImageSource;
use super::tile::WebPermissionChoice;

/// Space kept clear at the bottom of the window for the name and the buttons.
pub const BAR_HEIGHT: f32 = 92.0;
/// Space above and below a fitted picture, inside its area.
const AIR: f32 = 24.0;
/// Space beside a fitted picture, where the arrows and the close button are.
const SIDE: f32 = 76.0;
/// How far past the edge of the area a larger picture's own edge may come, so
/// its corners are seen clear of the buttons.
const PAST_EDGE: f32 = 64.0;
/// What one notch of a wheel scrolls, and one press of an arrow key.
const LINE: f32 = 40.0;
const ARROW: f32 = 80.0;
/// Smallest and largest zoom, as a multiple of the fitted size.
pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 8.0;

/// A short message shown in the viewer's bar (saved, copied, or why not).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerNotice {
    pub text: String,
    pub is_error: bool,
}

impl ViewerNotice {
    pub fn info(text: impl Into<String>) -> Self {
        ViewerNotice {
            text: text.into(),
            is_error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        ViewerNotice {
            text: text.into(),
            is_error: true,
        }
    }
}

/// Zoom and pan for one viewing session; `zoom` 1.0 means fitted to the window.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerState {
    pub zoom: f32,
    /// Picture centre offset from the viewing area's centre, in pixels.
    pub offset: (f32, f32),
    /// Last drag pointer position, while dragging.
    pub drag_last: Option<(f32, f32)>,
    pub notice: Option<ViewerNotice>,
    /// Marks drawn on the picture, while markup is on.
    pub markup: Markup,
    /// Only for looking: nothing to add a marked picture to.
    pub look_only: bool,
    pub mice: ViewerMice,
}

/// Which of the viewer's buttons the pointer is on, kept between frames.
#[derive(Clone, Default)]
pub struct ViewerMice(Arc<Mutex<HashMap<String, MouseStateHandle>>>);

impl ViewerMice {
    pub(super) fn of(&self, key: &str) -> MouseStateHandle {
        let mut mice = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        mice.entry(key.to_string()).or_default().clone()
    }
}

/// Where the pointer is says nothing about the picture.
impl PartialEq for ViewerMice {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for ViewerMice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ViewerMice")
    }
}

impl Default for ViewerState {
    fn default() -> Self {
        ViewerState {
            zoom: 1.0,
            offset: (0.0, 0.0),
            drag_last: None,
            notice: None,
            markup: Markup::default(),
            look_only: false,
            mice: ViewerMice::default(),
        }
    }
}

/// What the viewer asks of the caller; zoom and pan are applied by the caller.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewerAction {
    Close,
    Next,
    Previous,
    /// Zoom in by `factor` (larger than 1), at a point in viewing-area pixels.
    ZoomBy {
        factor: f32,
        at: (f32, f32),
    },
    /// Back to the fitted size, centred.
    ZoomFit,
    /// Double-click: zoom in at the point, or back to fit when already in.
    ZoomToggleAt((f32, f32)),
    /// Move the picture by this many pixels.
    PanBy((f32, f32)),
    DragStart((f32, f32)),
    DragMove((f32, f32)),
    DragEnd,
    /// Mark up button: the tools come and go.
    ToggleMarkup,
    /// Pick a markup tool.
    MarkTool(MarkTool),
    /// Pick a markup colour.
    MarkColor(MarkColor),
    /// Pointer down on the picture while marking, in viewing-area pixels.
    MarkDown((f32, f32)),
    /// Pointer moved while marking.
    MarkMove((f32, f32)),
    /// Pointer let go while marking.
    MarkUp,
    UndoMark,
    ClearMarks,
    /// Finish writing a pin's note (the Done button).
    FinishPinNote,
    /// Escape while markup is on: finish the note, or leave markup.
    EscapeMarkup,
    /// Send the marked picture back to the message box (never sends it).
    AddToMessage,
    /// Go to a moment of the video being noted, in milliseconds.
    SeekFrame(u64),
    /// Step from the moment being noted by this many milliseconds.
    StepFrame(i64),
    /// Ask the caller to save a copy (it owns the save dialog).
    Save,
    /// Ask the caller to copy the picture itself.
    CopyImage,
    /// Ask the caller to copy the file's path (local pictures only).
    CopyPath,
    /// Ask the caller to open the file (local pictures only).
    OpenFile,
    /// Retry a failed picture.
    Retry,
    /// The web permission question was answered.
    WebChoice(WebPermissionChoice),
}

/// Viewing area inside the window: everything above the bar.
pub fn viewer_area(viewport: (f32, f32)) -> (f32, f32) {
    (viewport.0.max(1.0), (viewport.1 - BAR_HEIGHT).max(1.0))
}

/// Picture size when fitted into the viewing area, clear of the buttons.
pub fn fitted_size(intrinsic: (u32, u32), viewport: (f32, f32)) -> (f32, f32) {
    let (area_w, area_h) = viewer_area(viewport);
    let box_w = (area_w - SIDE * 2.0).max(area_w * 0.5).max(1.0);
    let box_h = (area_h - AIR * 2.0).max(1.0);
    super::tile::fit_size(intrinsic, box_w, box_h)
}

/// On-screen picture size at the state's zoom.
pub fn display_size(
    state: &ViewerState,
    intrinsic: (u32, u32),
    viewport: (f32, f32),
) -> (f32, f32) {
    let (fw, fh) = fitted_size(intrinsic, viewport);
    (fw * state.zoom, fh * state.zoom)
}

/// The shown picture's left/top/width/height in the viewing area.
pub fn picture_rect(
    state: &ViewerState,
    intrinsic: (u32, u32),
    viewport: (f32, f32),
) -> (f32, f32, f32, f32) {
    let area = viewer_area(viewport);
    let display = display_size(state, intrinsic, viewport);
    (
        (area.0 - display.0) / 2.0 + state.offset.0,
        (area.1 - display.1) / 2.0 + state.offset.1,
        display.0,
        display.1,
    )
}

/// Keep the picture reachable: every edge of a larger one can be brought into
/// view, and it may not be dragged out of sight.
pub fn clamp_offset(offset: (f32, f32), display: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let clamp_axis = |value: f32, shown: f32, room: f32| {
        let limit = if shown > room { (shown - room) / 2.0 + PAST_EDGE } else { 0.0 };
        value.clamp(-limit, limit)
    };
    (
        clamp_axis(offset.0, display.0, area.0),
        clamp_axis(offset.1, display.1, area.1),
    )
}

fn zoom_at_point(
    state: &mut ViewerState,
    intrinsic: (u32, u32),
    viewport: (f32, f32),
    at: (f32, f32),
    factor: f32,
) {
    let area = viewer_area(viewport);
    let old_zoom = state.zoom;
    let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    if (new_zoom - old_zoom).abs() < f32::EPSILON {
        return;
    }
    // The picture point under the pointer, in fitted-size pixels, stays put:
    // centre_new = at - point * new_zoom; offset is centre from area centre.
    let centre_old = (area.0 / 2.0 + state.offset.0, area.1 / 2.0 + state.offset.1);
    let point = (
        (at.0 - centre_old.0) / old_zoom,
        (at.1 - centre_old.1) / old_zoom,
    );
    let centre_new = (at.0 - point.0 * new_zoom, at.1 - point.1 * new_zoom);
    state.offset = (centre_new.0 - area.0 / 2.0, centre_new.1 - area.1 / 2.0);
    state.zoom = new_zoom;
    let display = display_size(state, intrinsic, viewport);
    // Zooming out past the area recentres (the clamp limit becomes zero).
    state.offset = clamp_offset(state.offset, display, area);
}

/// Zoom factor for a wheel/pinch step, or `None` when it should pan instead.
pub fn wheel_zoom_factor(delta_y: f32, precise: bool, modifiers: &ModifiersState) -> Option<f32> {
    if modifiers.cmd || modifiers.ctrl {
        // Cmd/Ctrl wheel, and trackpad pinch (which arrives with Ctrl):
        // continuous for precise deltas, one notch step otherwise.
        let factor = if precise {
            (-delta_y * 0.002f32).exp()
        } else if delta_y < 0.0 {
            1.2
        } else {
            1.0 / 1.2
        };
        if factor.is_finite() && (factor - 1.0).abs() > f32::EPSILON {
            Some(factor)
        } else {
            None
        }
    } else {
        None
    }
}

/// How far a plain wheel or trackpad scroll moves the picture.
pub fn wheel_pan(delta: (f32, f32), precise: bool, modifiers: &ModifiersState) -> (f32, f32) {
    let by = if precise { 1.0 } else { LINE };
    let (x, y) = (delta.0 * by, delta.1 * by);
    // Shift turns an ordinary wheel sideways.
    if modifiers.shift && x == 0.0 {
        (y, 0.0)
    } else {
        (x, y)
    }
}

/// The key that scrolls the picture, when `key` is one; `page` is the height
/// of the viewing area.
pub fn key_pan(key: &str, page: f32) -> Option<ViewerAction> {
    let down = match key {
        "up" => -ARROW,
        "down" => ARROW,
        "pageup" => -page * 0.9,
        "pagedown" => page * 0.9,
        // As far as it goes.
        "home" => -1.0e6,
        "end" => 1.0e6,
        _ => return None,
    };
    Some(ViewerAction::PanBy((0.0, -down)))
}

/// The viewer key for a key name, when the key belongs to the viewer.
pub fn key_action(key: &str) -> Option<ViewerAction> {
    match key {
        "escape" => Some(ViewerAction::Close),
        "left" => Some(ViewerAction::Previous),
        "right" => Some(ViewerAction::Next),
        "+" | "equal" => Some(ViewerAction::ZoomBy {
            factor: 1.25,
            at: (0.0, 0.0),
        }),
        "-" | "minus" => Some(ViewerAction::ZoomBy {
            factor: 1.0 / 1.25,
            at: (0.0, 0.0),
        }),
        "0" => Some(ViewerAction::ZoomFit),
        _ => None,
    }
}

impl ViewerState {
    /// Apply one viewer action; returns true when the picture moved.
    ///
    /// Navigation, closing and file actions are returned to the caller by
    /// matching on the action first; this handles zoom, pan and drag.
    pub fn apply(
        &mut self,
        action: &ViewerAction,
        intrinsic: Option<(u32, u32)>,
        viewport: (f32, f32),
    ) -> bool {
        let area = viewer_area(viewport);
        match action {
            ViewerAction::ZoomBy { factor, at } => {
                let Some(size) = intrinsic else { return false };
                // (0,0) means "zoom about the centre" (keyboard/buttons).
                let at = if *at == (0.0, 0.0) {
                    (area.0 / 2.0, area.1 / 2.0)
                } else {
                    *at
                };
                zoom_at_point(self, size, viewport, at, *factor);
                true
            }
            ViewerAction::ZoomToggleAt(at) => {
                let Some(size) = intrinsic else { return false };
                if self.zoom > 1.01 {
                    self.zoom = 1.0;
                    self.offset = (0.0, 0.0);
                } else {
                    zoom_at_point(self, size, viewport, *at, 2.0);
                }
                true
            }
            ViewerAction::ZoomFit => {
                self.zoom = 1.0;
                self.offset = (0.0, 0.0);
                true
            }
            ViewerAction::PanBy(delta) => {
                let Some(size) = intrinsic else { return false };
                let display = display_size(self, size, viewport);
                self.offset = clamp_offset(
                    (self.offset.0 + delta.0, self.offset.1 + delta.1),
                    display,
                    area,
                );
                true
            }
            ViewerAction::DragStart(at) => {
                self.drag_last = Some(*at);
                false
            }
            ViewerAction::DragMove(at) => {
                let Some(last) = self.drag_last.replace(*at) else {
                    return false;
                };
                self.apply(
                    &ViewerAction::PanBy((at.0 - last.0, at.1 - last.1)),
                    intrinsic,
                    viewport,
                )
            }
            ViewerAction::DragEnd => {
                self.drag_last = None;
                false
            }
            ViewerAction::ToggleMarkup => {
                self.markup.toggle();
                true
            }
            ViewerAction::MarkTool(tool) => {
                self.markup.set_tool(*tool);
                true
            }
            ViewerAction::MarkColor(color) => {
                self.markup.color = *color;
                true
            }
            ViewerAction::MarkDown(at) => {
                let Some(size) = intrinsic else { return false };
                let rect = picture_rect(self, size, viewport);
                self.markup.down(picture_point(*at, rect, size))
            }
            ViewerAction::MarkMove(at) => {
                let Some(size) = intrinsic else { return false };
                let rect = picture_rect(self, size, viewport);
                self.markup.moved(picture_point(*at, rect, size))
            }
            ViewerAction::MarkUp => self.markup.up(),
            ViewerAction::UndoMark => self.markup.undo(),
            ViewerAction::ClearMarks => {
                let had = !self.markup.is_empty();
                self.markup.clear();
                had
            }
            ViewerAction::FinishPinNote => {
                let was = self.markup.editing_pin.is_some();
                self.markup.finish_editing();
                was
            }
            ViewerAction::EscapeMarkup => self.markup.escape() != EscapeMark::Inactive,
            _ => false,
        }
    }

    /// Fitted, centred and unmarked, for another picture of the same row.
    pub fn next_picture(&self) -> Self {
        ViewerState {
            look_only: self.look_only,
            mice: self.mice.clone(),
            ..Default::default()
        }
    }

    /// Back to fitted-and-centred, for the next picture.
    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.offset = (0.0, 0.0);
        self.drag_last = None;
    }
}

/// Picture bytes ready for the clipboard (blocking; run in the background).
pub fn prepare_clipboard_image(
    source: &ImageSource,
) -> Result<warpui_core::clipboard::ClipboardContent, String> {
    let data = source.load_bytes_blocking().map_err(|e| e.message())?;
    let (kind, _) = super::source::validate_image_bytes(&data).map_err(|e| e.message())?;
    Ok(warpui_core::clipboard::ClipboardContent {
        plain_text: String::new(),
        paths: None,
        html: None,
        images: Some(vec![warpui_core::clipboard::ImageData {
            data,
            mime_type: kind.mime_type().to_string(),
            filename: Some(source.display_name()),
        }]),
    })
}

/// Write a copy of the picture to `dest` (blocking; run in the background).
pub fn save_image_copy(source: &ImageSource, dest: &Path) -> Result<(), String> {
    let data = source.load_bytes_blocking().map_err(|e| e.message())?;
    std::fs::write(dest, &data)
        .map_err(|_| crate::i18n::translate_fmt("chat.media.error-save", "Could not save the image to {path}", &[("path", &dest.display().to_string())]))
}

/// The path to copy for a local picture, when it has one.
pub fn copy_path_text(source: &ImageSource) -> Option<String> {
    match source {
        ImageSource::Web { url, .. } => Some(url.clone()),
        _ => source.resolved_path().map(|p| p.display().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::markup::screen_point;
    use super::*;

    const VP: (f32, f32) = (1000.0, 800.0);
    const SIZE: (u32, u32) = (1600, 1200);

    fn point_under(state: &ViewerState, at: (f32, f32)) -> (f32, f32) {
        // Picture point (in fitted pixels) under an area point.
        let area = viewer_area(VP);
        let centre = (area.0 / 2.0 + state.offset.0, area.1 / 2.0 + state.offset.1);
        (
            (at.0 - centre.0) / state.zoom,
            (at.1 - centre.1) / state.zoom,
        )
    }

    #[test]
    fn zoom_keeps_point_under_pointer_still() {
        let mut state = ViewerState::default();
        let at = (650.0, 300.0);
        let before = point_under(&state, at);
        state.apply(&ViewerAction::ZoomBy { factor: 2.0, at }, Some(SIZE), VP);
        assert_eq!(state.zoom, 2.0);
        let after = point_under(&state, at);
        assert!((before.0 - after.0).abs() < 0.01, "{before:?} vs {after:?}");
        assert!((before.1 - after.1).abs() < 0.01, "{before:?} vs {after:?}");
    }

    #[test]
    fn zoom_out_past_fit_recentres() {
        let mut state = ViewerState {
            zoom: 2.0,
            offset: (120.0, 80.0),
            ..Default::default()
        };
        state.apply(&ViewerAction::ZoomFit, Some(SIZE), VP);
        assert_eq!(state.zoom, 1.0);
        assert_eq!(state.offset, (0.0, 0.0));
        // Zooming below fitted size still cannot leave the picture stranded.
        state.apply(&ViewerAction::PanBy((900.0, 900.0)), Some(SIZE), VP);
        assert_eq!(state.offset, (0.0, 0.0));
    }

    #[test]
    fn pan_cannot_drag_picture_out_of_sight() {
        let mut state = ViewerState {
            zoom: 3.0,
            ..Default::default()
        };
        state.apply(
            &ViewerAction::PanBy((100_000.0, -100_000.0)),
            Some(SIZE),
            VP,
        );
        let display = display_size(&state, SIZE, VP);
        let area = viewer_area(VP);
        // Its left and bottom edges came just inside the area, no further.
        assert!((state.offset.0 - (display.0 - area.0) / 2.0 - PAST_EDGE).abs() < 0.01);
        assert!((state.offset.1 + (display.1 - area.1) / 2.0 + PAST_EDGE).abs() < 0.01);
    }

    #[test]
    fn scrolling_reaches_the_top_and_the_bottom_of_a_zoomed_picture() {
        let plain = ModifiersState::default();
        let mut state = ViewerState::default();
        let area = viewer_area(VP);
        let scroll = |state: &mut ViewerState, y: f32| {
            state.apply(&ViewerAction::PanBy(wheel_pan((0.0, y), false, &plain)), Some(SIZE), VP);
            let (_, top, _, height) = picture_rect(state, SIZE, VP);
            (top, top + height)
        };
        // A fitted picture has nowhere to go.
        let fitted = picture_rect(&state, SIZE, VP);
        assert_eq!(scroll(&mut state, 5.0).0, fitted.1);

        state.apply(&ViewerAction::ZoomBy { factor: 3.0, at: (0.0, 0.0) }, Some(SIZE), VP);
        let before = picture_rect(&state, SIZE, VP).1;
        assert!(before < 0.0, "the top is out of view");
        assert_eq!(scroll(&mut state, 1.0).0, before + LINE);
        for _ in 0..100 {
            scroll(&mut state, 1.0);
        }
        assert!(scroll(&mut state, 1.0).0 >= 0.0);
        for _ in 0..100 {
            scroll(&mut state, -1.0);
        }
        assert!(scroll(&mut state, -1.0).1 <= area.1);
        // The keys go there too.
        state.apply(&key_pan("home", area.1).unwrap(), Some(SIZE), VP);
        assert!(picture_rect(&state, SIZE, VP).1 >= 0.0);
        assert_eq!(key_pan("left", area.1), None);

        let shift = ModifiersState { shift: true, ..Default::default() };
        assert_eq!(wheel_pan((0.0, 2.0), false, &shift), (2.0 * LINE, 0.0));
        assert_eq!(wheel_pan((3.0, 7.0), true, &plain), (3.0, 7.0));
    }

    #[test]
    fn drag_moves_by_pointer_distance() {
        let mut state = ViewerState {
            zoom: 2.0,
            ..Default::default()
        };
        state.apply(&ViewerAction::DragStart((100.0, 100.0)), Some(SIZE), VP);
        state.apply(&ViewerAction::DragMove((160.0, 130.0)), Some(SIZE), VP);
        assert_eq!(state.offset, (60.0, 30.0));
        state.apply(&ViewerAction::DragEnd, Some(SIZE), VP);
        // A move with no drag in progress does nothing.
        state.apply(&ViewerAction::DragMove((500.0, 500.0)), Some(SIZE), VP);
        assert_eq!(state.offset, (60.0, 30.0));
    }

    #[test]
    fn double_click_toggles_between_zoom_and_fit() {
        let mut state = ViewerState::default();
        state.apply(&ViewerAction::ZoomToggleAt((500.0, 370.0)), Some(SIZE), VP);
        assert!(state.zoom > 1.01);
        state.apply(&ViewerAction::ZoomToggleAt((500.0, 370.0)), Some(SIZE), VP);
        assert_eq!(state.zoom, 1.0);
        assert_eq!(state.offset, (0.0, 0.0));
    }

    #[test]
    fn fitting_uses_window_with_air_around() {
        let (w, h) = fitted_size(SIZE, VP);
        assert!(w < VP.0 && h < VP.1 - BAR_HEIGHT);
        // Same proportions as the picture.
        assert!((w / h - 1600.0 / 1200.0).abs() < 0.01);
        let small = fitted_size((100, 80), VP);
        assert!(small.0 <= 100.0 && small.1 <= 80.0);
    }

    #[test]
    fn keys_map_to_viewer_actions() {
        assert_eq!(key_action("escape"), Some(ViewerAction::Close));
        assert_eq!(key_action("left"), Some(ViewerAction::Previous));
        assert_eq!(key_action("right"), Some(ViewerAction::Next));
        assert_eq!(key_action("0"), Some(ViewerAction::ZoomFit));
        assert!(matches!(key_action("+"), Some(ViewerAction::ZoomBy { .. })));
        assert_eq!(key_action("a"), None);
    }

    #[test]
    fn wheel_zoom_needs_a_modifier() {
        let plain = ModifiersState::default();
        let cmd = ModifiersState {
            cmd: true,
            ..Default::default()
        };
        assert_eq!(wheel_zoom_factor(-3.0, false, &plain), None);
        assert_eq!(wheel_zoom_factor(-120.0, false, &cmd), Some(1.2));
        assert!((wheel_zoom_factor(-120.0, false, &cmd).unwrap() - 1.2).abs() < f32::EPSILON);
        let pinch = wheel_zoom_factor(-50.0, true, &cmd).unwrap();
        assert!(pinch > 1.0 && pinch < 1.2);
        let ctrl = ModifiersState {
            ctrl: true,
            ..Default::default()
        };
        assert!(wheel_zoom_factor(50.0, true, &ctrl).unwrap() < 1.0);
    }

    #[test]
    fn zoom_is_clamped() {
        let mut state = ViewerState::default();
        state.apply(
            &ViewerAction::ZoomBy {
                factor: 100.0,
                at: (500.0, 370.0),
            },
            Some(SIZE),
            VP,
        );
        assert_eq!(state.zoom, MAX_ZOOM);
        state.apply(
            &ViewerAction::ZoomBy {
                factor: 0.0001,
                at: (500.0, 370.0),
            },
            Some(SIZE),
            VP,
        );
        assert_eq!(state.zoom, MIN_ZOOM);
    }

    #[test]
    fn markup_lands_on_the_same_picture_point_at_any_zoom() {
        // The picture point at the centre of the area, marked at zoom 1
        // and again at zoom 3 (panned): same picture pixels both times.
        let mut fitted = ViewerState::default();
        fitted.apply(&ViewerAction::ToggleMarkup, Some(SIZE), VP);
        let area = viewer_area(VP);
        let centre = (area.0 / 2.0, area.1 / 2.0);
        assert!(fitted.apply(&ViewerAction::MarkDown(centre), Some(SIZE), VP));
        let at_fit = fitted.markup.current().cloned();
        assert!(fitted.apply(&ViewerAction::MarkUp, Some(SIZE), VP));

        let mut zoomed = ViewerState {
            zoom: 3.0,
            offset: (130.0, -60.0),
            markup: Markup::armed(true, MarkTool::Pen, MarkColor::Red),
            ..Default::default()
        };
        let rect = picture_rect(&zoomed, SIZE, VP);
        let screen = screen_point((800.0, 600.0), rect, SIZE);
        assert!(zoomed.apply(&ViewerAction::MarkDown(screen), Some(SIZE), VP));
        assert_eq!(at_fit, zoomed.markup.current().cloned());
        assert!(zoomed.apply(&ViewerAction::MarkMove((
            screen.0 + 90.0,
            screen.1 + 45.0,
        )), Some(SIZE), VP));
        assert!(zoomed.apply(&ViewerAction::MarkUp, Some(SIZE), VP));
        let [crate::chat::media::markup::Mark::Stroke { points, .. }] =
            zoomed.markup.marks.as_slice()
        else {
            panic!("expected a stroke");
        };
        assert_eq!(points[0], (800.0, 600.0));
        // 90 screen px at zoom 3 over a fitted width: 90/3 of fitted px,
        // in picture px (fitted width is 1600 picture px spanned by
        // `fitted_size`), i.e. 90 * (1600 / fitted_w) / 3.
        let (fw, _) = fitted_size(SIZE, VP);
        let expect_dx = 90.0 * 1600.0 / fw / 3.0;
        assert!((points[1].0 - 800.0 - expect_dx).abs() < 1.0, "{points:?}");
    }

    #[test]
    fn escape_leaves_markup_before_it_can_close() {
        let mut state = ViewerState {
            markup: Markup::armed(true, MarkTool::Pin, MarkColor::Red),
            ..Default::default()
        };
        state.apply(&ViewerAction::MarkDown((100.0, 100.0)), Some(SIZE), VP);
        assert!(state.markup.editing_pin.is_some());
        // First Escape: the note is finished, markup stays, viewer stays.
        assert!(state.apply(&ViewerAction::EscapeMarkup, Some(SIZE), VP));
        assert!(state.markup.active);
        assert!(state.markup.editing_pin.is_none());
        // Second Escape: markup goes, marks stay.
        assert!(state.apply(&ViewerAction::EscapeMarkup, Some(SIZE), VP));
        assert!(!state.markup.active);
        assert_eq!(state.markup.marks.len(), 1);
        // Third: nothing left for markup to do (the caller closes).
        assert!(!state.apply(&ViewerAction::EscapeMarkup, Some(SIZE), VP));
        assert_eq!(
            key_action("escape"),
            Some(ViewerAction::Close),
            "plain Escape still closes when markup is off"
        );
    }

    #[test]
    fn undo_and_clear_through_the_viewer_actions() {
        let mut state = ViewerState {
            markup: Markup::armed(true, MarkTool::Pen, MarkColor::Red),
            ..Default::default()
        };
        state.apply(&ViewerAction::MarkDown((500.0, 370.0)), Some(SIZE), VP);
        state.apply(&ViewerAction::MarkMove((560.0, 390.0)), Some(SIZE), VP);
        state.apply(&ViewerAction::MarkUp, Some(SIZE), VP);
        assert_eq!(state.markup.marks.len(), 1);
        assert!(state.apply(&ViewerAction::UndoMark, Some(SIZE), VP));
        assert!(state.markup.marks.is_empty());
        state.apply(&ViewerAction::MarkDown((500.0, 370.0)), Some(SIZE), VP);
        assert!(state.apply(&ViewerAction::ClearMarks, Some(SIZE), VP));
        assert!(state.markup.is_empty());
        assert!(!state.apply(&ViewerAction::ClearMarks, Some(SIZE), VP));
    }
}
