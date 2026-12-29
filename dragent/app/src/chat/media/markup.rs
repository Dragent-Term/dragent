//! Drawing on a picture in the viewer: pen, arrow, box and numbered pins
//! with notes. Marks are kept in picture pixels, so they land in the same
//! place at every zoom and in the PNG that is sent back.

use std::path::{Path, PathBuf};

use warpui::color::ColorU;
use warpui::elements::Fill;
use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::geometry::rect::RectF;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::source::ImageSource;

/// A point in picture pixels (the picture's own size).
pub type Pt = (f32, f32);

/// A colour chosen for a mark. Fixed on purpose: a mark must read the same
/// on a light or a dark picture, in either theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MarkColor {
    #[default]
    Red,
    Amber,
    Green,
    Blue,
}

impl MarkColor {
    pub const ALL: [MarkColor; 4] = [
        MarkColor::Red,
        MarkColor::Amber,
        MarkColor::Green,
        MarkColor::Blue,
    ];

    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            MarkColor::Red => (232, 49, 43),
            MarkColor::Amber => (245, 158, 11),
            MarkColor::Green => (24, 164, 76),
            MarkColor::Blue => (37, 99, 235),
        }
    }

    pub fn color(self) -> ColorU {
        let (r, g, b) = self.rgb();
        ColorU { r, g, b, a: 255 }
    }
}

/// The tool a new mark is made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MarkTool {
    #[default]
    Pen,
    Arrow,
    Box,
    Pin,
}

/// One mark on a picture, in picture pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Stroke {
        points: Vec<Pt>,
        color: MarkColor,
    },
    Arrow {
        from: Pt,
        to: Pt,
        color: MarkColor,
    },
    Rect {
        from: Pt,
        to: Pt,
        color: MarkColor,
    },
    Pin {
        at: Pt,
        color: MarkColor,
        note: String,
    },
}

impl Mark {
    pub fn color(&self) -> MarkColor {
        match self {
            Mark::Stroke { color, .. }
            | Mark::Arrow { color, .. }
            | Mark::Rect { color, .. }
            | Mark::Pin { color, .. } => *color,
        }
    }
}

/// What an Escape press did: it always deals with markup first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeMark {
    /// A pin note was being written; it is finished, markup stays.
    FinishedNote,
    /// Markup is left: the tool is put away and a half mark thrown away.
    LeftMarkup,
    /// Markup was not on: the caller may close the viewer.
    Inactive,
}

/// All marks on the picture being viewed, and the mark being made.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Markup {
    pub active: bool,
    pub tool: MarkTool,
    pub color: MarkColor,
    pub marks: Vec<Mark>,
    /// The half-made mark under the pointer, with finished marks once let go.
    current: Option<Mark>,
    /// Index into `marks` of the pin whose note is being written.
    pub editing_pin: Option<usize>,
}

/// Picture point under a screen point: `rect` is the shown picture's
/// left/top/width/height in the viewing area. Clamped to the picture, so a
/// stroke dragged past the edge keeps going along it.
pub fn picture_point(screen: Pt, rect: (f32, f32, f32, f32), intrinsic: (u32, u32)) -> Pt {
    let (left, top, width, height) = rect;
    let (iw, ih) = (intrinsic.0.max(1) as f32, intrinsic.1.max(1) as f32);
    if width <= 0.0 || height <= 0.0 {
        return (0.0, 0.0);
    }
    (
        ((screen.0 - left) / width * iw).clamp(0.0, iw),
        ((screen.1 - top) / height * ih).clamp(0.0, ih),
    )
}

/// Screen point of a picture point (the way back; used to place pin notes).
pub fn screen_point(picture: Pt, rect: (f32, f32, f32, f32), intrinsic: (u32, u32)) -> Pt {
    let (left, top, width, height) = rect;
    let (iw, ih) = (intrinsic.0.max(1) as f32, intrinsic.1.max(1) as f32);
    (left + picture.0 / iw * width, top + picture.1 / ih * height)
}

/// Stroke width in picture pixels for a picture of this size.
pub fn picture_width(intrinsic: (u32, u32)) -> f32 {
    let small = (intrinsic.0.min(intrinsic.1).max(1)) as f32;
    (small / 180.0).clamp(2.0, 14.0)
}

/// Pin disc radius in picture pixels.
pub fn pin_radius(intrinsic: (u32, u32)) -> f32 {
    let small = (intrinsic.0.min(intrinsic.1).max(1)) as f32;
    (small * 0.035).clamp(10.0, 40.0)
}

impl Markup {
    /// Markup already on, with a tool and colour chosen (stepping on).
    pub fn armed(active: bool, tool: MarkTool, color: MarkColor) -> Self {
        Markup {
            active,
            tool,
            color,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.current.is_none()
    }

    /// The mark under the pointer, if any.
    pub fn current(&self) -> Option<&Mark> {
        self.current.as_ref()
    }

    pub fn toggle(&mut self) {
        self.active = !self.active;
        if !self.active {
            self.current = None;
            self.editing_pin = None;
        }
    }

    pub fn set_tool(&mut self, tool: MarkTool) {
        self.tool = tool;
        self.current = None;
        self.editing_pin = None;
    }

    /// True when the press changed something (a mark began, a pin was put).
    pub fn down(&mut self, at: Pt) -> bool {
        if !self.active {
            return false;
        }
        self.editing_pin = None;
        match self.tool {
            MarkTool::Pen => {
                self.current = Some(Mark::Stroke {
                    points: vec![at],
                    color: self.color,
                });
            }
            MarkTool::Arrow => {
                self.current = Some(Mark::Arrow {
                    from: at,
                    to: at,
                    color: self.color,
                });
            }
            MarkTool::Box => {
                self.current = Some(Mark::Rect {
                    from: at,
                    to: at,
                    color: self.color,
                });
            }
            MarkTool::Pin => {
                self.marks.push(Mark::Pin {
                    at,
                    color: self.color,
                    note: String::new(),
                });
                self.editing_pin = Some(self.marks.len() - 1);
            }
        }
        true
    }

    /// True when the half-made mark moved.
    pub fn moved(&mut self, at: Pt) -> bool {
        let Some(mark) = &mut self.current else {
            return false;
        };
        match mark {
            Mark::Stroke { points, .. } => {
                let step = points
                    .last()
                    .is_some_and(|last| (last.0 - at.0).powi(2) + (last.1 - at.1).powi(2) > 4.0);
                if step {
                    points.push(at);
                }
                step
            }
            Mark::Arrow { to, .. } | Mark::Rect { to, .. } => {
                *to = at;
                true
            }
            Mark::Pin { .. } => false,
        }
    }

    /// Finish the half-made mark. A tap with the pen leaves a dot; an
    /// arrow or box dragged less than a few pixels is thrown away.
    pub fn up(&mut self) -> bool {
        let Some(mark) = self.current.take() else {
            return false;
        };
        let keep = match &mark {
            Mark::Stroke { points, .. } => !points.is_empty(),
            Mark::Arrow { from, to, .. } | Mark::Rect { from, to, .. } => {
                (from.0 - to.0).abs() > 2.0 || (from.1 - to.1).abs() > 2.0
            }
            Mark::Pin { .. } => false,
        };
        if keep {
            self.marks.push(mark);
            true
        } else {
            false
        }
    }

    /// Take back the last mark, or the half-made one first.
    pub fn undo(&mut self) -> bool {
        if self.current.take().is_some() {
            return true;
        }
        let took = self.marks.pop().is_some();
        if took {
            if self.editing_pin.is_some_and(|at| at >= self.marks.len()) {
                self.editing_pin = None;
            }
        }
        took
    }

    pub fn clear(&mut self) {
        self.marks.clear();
        self.current = None;
        self.editing_pin = None;
    }

    pub fn escape(&mut self) -> EscapeMark {
        if self.editing_pin.is_some() {
            self.editing_pin = None;
            EscapeMark::FinishedNote
        } else if self.active {
            self.active = false;
            self.current = None;
            EscapeMark::LeftMarkup
        } else {
            EscapeMark::Inactive
        }
    }

    /// The note being written, as it stands now.
    pub fn set_pin_note(&mut self, note: &str) {
        if let Some(at) = self.editing_pin {
            if let Some(Mark::Pin { note: held, .. }) = self.marks.get_mut(at) {
                *held = note.to_string();
            }
        }
    }

    pub fn finish_editing(&mut self) {
        self.editing_pin = None;
    }

    /// Throw the half-made mark away, finishing any note (stepping away).
    pub fn discard_current(&mut self) {
        self.current = None;
        self.editing_pin = None;
    }

    /// Pins in order, each with its number (1-based, pins only).
    pub fn pins(&self) -> Vec<(usize, Pt, MarkColor, &str)> {
        let mut out = Vec::new();
        for mark in &self.marks {
            if let Mark::Pin { at, color, note } = mark {
                out.push((out.len() + 1, *at, *color, note.as_str()));
            }
        }
        out
    }

    /// The pins' notes as they go with the message: "1. note" per line,
    /// keeping the numbers the pins show. Empty when no pin has a note.
    pub fn notes_text(&self) -> String {
        self.pins()
            .into_iter()
            .filter_map(|(number, _, _, note)| {
                let note = note.trim();
                (!note.is_empty()).then(|| format!("{number}. {note}"))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Points sampled along a segment, `step` apart (both ends included).
pub fn sampled(from: Pt, to: Pt, step: f32) -> Vec<Pt> {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= f32::EPSILON {
        return vec![from];
    }
    let step = step.max(0.5);
    let count = (len / step).ceil() as usize;
    (0..=count)
        .map(|i| {
            let t = i as f32 / count as f32;
            (from.0 + dx * t, from.1 + dy * t)
        })
        .collect()
}

/// Arrowhead wings from the tip: two segments back at an angle.
fn arrowhead(from: Pt, to: Pt, width: f32) -> Vec<(Pt, Pt)> {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= f32::EPSILON {
        return Vec::new();
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (len * 0.28).clamp(width * 3.0, width * 9.0).min(len);
    let spread = 0.45f32; // about 26 degrees to each side of the shaft
    let wing = |sign: f32| {
        (
            to,
            (
                to.0 - head * (ux + sign * spread * uy) / (1.0 + spread * spread).sqrt(),
                to.1 - head * (uy - sign * spread * ux) / (1.0 + spread * spread).sqrt(),
            ),
        )
    };
    vec![wing(1.0), wing(-1.0)]
}

fn stamp(img: &mut image::RgbaImage, at: Pt, radius: f32, color: MarkColor) {
    let (r, g, b) = color.rgb();
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let x0 = (at.0 - radius).floor().clamp(0.0, iw) as i32;
    let x1 = (at.0 + radius).ceil().clamp(0.0, iw) as i32;
    let y0 = (at.1 - radius).floor().clamp(0.0, ih) as i32;
    let y1 = (at.1 + radius).ceil().clamp(0.0, ih) as i32;
    for y in y0..y1.max(y0) {
        for x in x0..x1.max(x0) {
            let dx = x as f32 + 0.5 - at.0;
            let dy = y as f32 + 0.5 - at.1;
            if dx * dx + dy * dy <= radius * radius {
                img.put_pixel(x as u32, y as u32, image::Rgba([r, g, b, 255]));
            }
        }
    }
}

fn draw_line(img: &mut image::RgbaImage, from: Pt, to: Pt, width: f32, color: MarkColor) {
    let radius = width / 2.0;
    for point in sampled(from, to, (radius * 0.7).max(0.5)) {
        stamp(img, point, radius, color);
    }
}

/// 5x7 digits, one byte per row, bit 4 the leftmost column.
const DIGITS: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ],
];

fn draw_number(img: &mut image::RgbaImage, number: usize, centre: Pt, radius: f32) {
    let text = number.to_string();
    let cell = (radius * 1.15 / 7.0).max(1.0);
    let wide = text.len() as f32 * 6.0 * cell - cell;
    let left = centre.0 - wide / 2.0;
    let top = centre.1 - radius * 1.15 / 2.0;
    for (i, ch) in text.chars().enumerate() {
        let Some(digit) = ch.to_digit(10).and_then(|d| DIGITS.get(d as usize)) else {
            continue;
        };
        for (row, bits) in digit.iter().enumerate() {
            for col in 0..5 {
                if bits & (0b10000 >> col) == 0 {
                    continue;
                }
                let x = left + (i as f32 * 6.0 + col as f32) * cell;
                let y = top + row as f32 * cell;
                let size = cell * 0.92;
                let x0 = x.floor().max(0.0) as u32;
                let y0 = y.floor().max(0.0) as u32;
                let x1 = ((x + size).ceil() as u32).min(img.width());
                let y1 = ((y + size).ceil() as u32).min(img.height());
                for yy in y0..y1.max(y0) {
                    for xx in x0..x1.max(x0) {
                        img.put_pixel(xx, yy, image::Rgba([255, 255, 255, 255]));
                    }
                }
            }
        }
    }
}

/// Draw every mark onto a copy of the picture at its own size.
pub fn draw_marks(img: &mut image::RgbaImage, marks: &[Mark]) {
    let intrinsic = (img.width(), img.height());
    let width = picture_width(intrinsic);
    let radius = pin_radius(intrinsic);
    let mut pins = 0usize;
    for mark in marks {
        match mark {
            Mark::Stroke { points, color } => {
                if points.len() == 1 {
                    stamp(img, points[0], width / 2.0, *color);
                }
                for pair in points.windows(2) {
                    draw_line(img, pair[0], pair[1], width, *color);
                }
            }
            Mark::Arrow { from, to, color } => {
                draw_line(img, *from, *to, width, *color);
                for (tip, wing) in arrowhead(*from, *to, width) {
                    draw_line(img, tip, wing, width, *color);
                }
            }
            Mark::Rect { from, to, color } => {
                let (x0, x1) = (from.0.min(to.0), from.0.max(to.0));
                let (y0, y1) = (from.1.min(to.1), from.1.max(to.1));
                draw_line(img, (x0, y0), (x1, y0), width, *color);
                draw_line(img, (x1, y0), (x1, y1), width, *color);
                draw_line(img, (x1, y1), (x0, y1), width, *color);
                draw_line(img, (x0, y1), (x0, y0), width, *color);
            }
            Mark::Pin { at, color, .. } => {
                pins += 1;
                stamp(img, *at, radius, *color);
                draw_number(img, pins, *at, radius);
            }
        }
    }
}

/// The marked picture as PNG bytes at its own size (blocking; background).
pub fn render_marked_png(bytes: &[u8], marks: &[Mark]) -> Result<Vec<u8>, String> {
    let mut img = image::load_from_memory(bytes)
        .map_err(|_| "Could not read the image".to_string())?
        .to_rgba8();
    draw_marks(&mut img, marks);
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|_| "Could not write the image".to_string())?;
    Ok(out)
}

/// Where a marked picture is kept: the folder pasted pictures use, in a
/// folder of its own so names never collide. Call off the interface thread
/// paths only; this just builds the path.
pub fn marked_png_path(name: &str) -> PathBuf {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("marked");
    let stem = if stem.is_empty() { "marked" } else { stem };
    dragent_paths::home()
        .join("chat-pastes")
        .join(uuid::Uuid::new_v4().to_string())
        .join(format!("{stem}-marked.png"))
}

/// Load the source picture, draw the marks, and write the PNG (blocking;
/// run in the background). Returns the written path.
pub fn compose_marked_png(source: &ImageSource, marks: &[Mark]) -> Result<PathBuf, String> {
    let bytes = source.load_bytes_blocking().map_err(|e| e.message())?;
    let png = render_marked_png(&bytes, marks)?;
    let path = marked_png_path(&source.display_name());
    crate::chat::composer::write_private(&path, &png)?;
    Ok(path)
}

/// The on-screen marks: a leaf element painting stamps where the marks are,
/// sized exactly like the shown picture.
pub struct MarkupCanvas {
    size: (f32, f32),
    intrinsic: (u32, u32),
    marks: Vec<Mark>,
    current: Option<Mark>,
}

impl MarkupCanvas {
    pub fn new(
        size: (f32, f32),
        intrinsic: (u32, u32),
        marks: Vec<Mark>,
        current: Option<Mark>,
    ) -> Self {
        MarkupCanvas {
            size,
            intrinsic,
            marks,
            current,
        }
    }

    fn to_local(&self, point: Pt) -> Pt {
        let (iw, ih) = (
            self.intrinsic.0.max(1) as f32,
            self.intrinsic.1.max(1) as f32,
        );
        (point.0 / iw * self.size.0, point.1 / ih * self.size.1)
    }

    fn stamp(
        &self,
        origin: Vector2F,
        scene: &mut warpui_core::scene::Scene,
        at: Pt,
        radius: f32,
        color: ColorU,
    ) {
        let rect = RectF::new(
            vec2f(origin.x() + at.0 - radius, origin.y() + at.1 - radius),
            vec2f(radius * 2.0, radius * 2.0),
        );
        scene
            .draw_rect_without_hit_recording(rect)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
            .with_background(Fill::Solid(color));
    }

    fn line(
        &self,
        origin: Vector2F,
        scene: &mut warpui_core::scene::Scene,
        from: Pt,
        to: Pt,
        width: f32,
        color: ColorU,
    ) {
        let radius = width / 2.0;
        for point in sampled(from, to, (radius * 0.7).max(0.5)) {
            self.stamp(origin, scene, point, radius, color);
        }
    }

    fn paint_mark(&self, origin: Vector2F, scene: &mut warpui_core::scene::Scene, mark: &Mark) {
        let scale = self.size.0 / self.intrinsic.0.max(1) as f32;
        let width = picture_width(self.intrinsic) * scale;
        let color = mark.color().color();
        match mark {
            Mark::Stroke { points, .. } => {
                let local: Vec<Pt> = points.iter().map(|p| self.to_local(*p)).collect();
                if local.len() == 1 {
                    self.stamp(origin, scene, local[0], width / 2.0, color);
                }
                for pair in local.windows(2) {
                    self.line(origin, scene, pair[0], pair[1], width, color);
                }
            }
            Mark::Arrow { from, to, .. } => {
                let (f, t) = (self.to_local(*from), self.to_local(*to));
                self.line(origin, scene, f, t, width, color);
                for (tip, wing) in arrowhead(*from, *to, picture_width(self.intrinsic)) {
                    self.line(origin, scene, self.to_local(tip), self.to_local(wing), width, color);
                }
            }
            Mark::Rect { from, to, .. } => {
                let l = self.to_local(*from);
                let r = self.to_local(*to);
                let bounds = RectF::new(
                    vec2f(origin.x() + l.0.min(r.0), origin.y() + l.1.min(r.1)),
                    vec2f((r.0 - l.0).abs(), (r.1 - l.1).abs()),
                );
                scene
                    .draw_rect_without_hit_recording(bounds)
                    .with_background(Fill::Solid(ColorU {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 0,
                    }))
                    .with_border(Border::all(width.max(1.0)).with_border_color(color));
            }
            Mark::Pin { at, .. } => {
                let centre = self.to_local(*at);
                let radius = pin_radius(self.intrinsic) * scale;
                self.stamp(origin, scene, centre, radius, color);
            }
        }
    }
}

impl Element for MarkupCanvas {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        _ctx: &mut LayoutContext,
        _app: &AppContext,
    ) -> Vector2F {
        Vector2F::new(
            self.size.0.min(constraint.max.x()),
            self.size.1.min(constraint.max.y()),
        )
    }

    fn after_layout(&mut self, _ctx: &mut AfterLayoutContext, _app: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, _app: &AppContext) {
        for mark in &self.marks {
            self.paint_mark(origin, ctx.scene, mark);
        }
        if let Some(mark) = &self.current {
            self.paint_mark(origin, ctx.scene, mark);
        }
    }

    fn size(&self) -> Option<Vector2F> {
        Some(vec2f(self.size.0, self.size.1))
    }

    fn origin(&self) -> Option<Point> {
        None
    }

    fn dispatch_event(
        &mut self,
        _event: &DispatchedEvent,
        _ctx: &mut EventContext,
        _app: &AppContext,
    ) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: (f32, f32, f32, f32) = (100.0, 50.0, 800.0, 600.0);
    const SIZE: (u32, u32) = (1600, 1200);

    #[test]
    fn a_screen_point_is_the_same_picture_point_at_every_zoom() {
        // Fitted: the whole 1600x1200 picture spans the 800x600 rect.
        let at_fit = picture_point((300.0, 200.0), RECT, SIZE);
        assert_eq!(at_fit, (400.0, 300.0));
        // Zoomed x3 about the centre and panned: the same picture point now
        // sits elsewhere on screen; converting it back gives the same point.
        let zoomed = (700.0, 500.0, 2400.0, 1800.0);
        let screen = screen_point(at_fit, zoomed, SIZE);
        assert_eq!(screen, (1300.0, 950.0));
        assert_eq!(picture_point(screen, zoomed, SIZE), at_fit);
        // Zoomed out: picture smaller than the area.
        let small = (300.0, 200.0, 400.0, 300.0);
        let screen = screen_point(at_fit, small, SIZE);
        assert_eq!(picture_point(screen, small, SIZE), at_fit);
        // Round trip the other way too (within float round-off), from a
        // point actually on the shown picture at each zoom.
        for zoom_rect in [RECT, zoomed, small] {
            let (left, top, width, height) = zoom_rect;
            let screen = (left + width * 0.31, top + height * 0.29);
            let back = screen_point(picture_point(screen, zoom_rect, SIZE), zoom_rect, SIZE);
            assert!(
                (back.0 - screen.0).abs() < 0.01,
                "{back:?} via {zoom_rect:?}"
            );
            assert!(
                (back.1 - screen.1).abs() < 0.01,
                "{back:?} via {zoom_rect:?}"
            );
        }
    }

    #[test]
    fn points_outside_the_picture_clamp_to_its_edge() {
        assert_eq!(picture_point((50.0, 50.0), RECT, SIZE), (0.0, 0.0));
        assert_eq!(
            picture_point((5000.0, 5000.0), RECT, SIZE),
            (1600.0, 1200.0)
        );
        assert_eq!(
            picture_point((0.0, 0.0), (0.0, 0.0, 0.0, 0.0), SIZE),
            (0.0, 0.0)
        );
    }

    fn stroke(markup: &mut Markup, points: &[(f32, f32)]) {
        markup.down(points[0]);
        for point in &points[1..] {
            markup.moved(*point);
        }
        markup.up();
    }

    #[test]
    fn undo_takes_back_the_last_mark_then_the_half_made_one() {
        let mut markup = Markup {
            active: true,
            ..Default::default()
        };
        stroke(&mut markup, &[(10.0, 10.0), (60.0, 10.0)]);
        markup.down((20.0, 20.0));
        markup.moved((90.0, 20.0));
        // The half-made stroke goes first.
        assert!(markup.undo());
        assert_eq!(markup.marks.len(), 1);
        assert!(markup.current().is_none());
        // Then the finished stroke.
        assert!(markup.undo());
        assert!(markup.marks.is_empty());
        assert!(!markup.undo());
    }

    #[test]
    fn a_tiny_arrow_or_box_is_thrown_away_but_a_pen_dot_stays() {
        let mut markup = Markup {
            active: true,
            ..Default::default()
        };
        markup.set_tool(MarkTool::Arrow);
        markup.down((100.0, 100.0));
        markup.moved((101.0, 100.0));
        assert!(!markup.up());
        assert!(markup.marks.is_empty());
        markup.set_tool(MarkTool::Box);
        markup.down((100.0, 100.0));
        markup.moved((100.0, 101.0));
        assert!(!markup.up());
        markup.set_tool(MarkTool::Pen);
        markup.down((50.0, 50.0));
        assert!(markup.up());
        assert_eq!(markup.marks.len(), 1);
    }

    #[test]
    fn escape_finishes_a_note_then_leaves_markup() {
        let mut markup = Markup {
            active: true,
            ..Default::default()
        };
        markup.set_tool(MarkTool::Pin);
        markup.down((30.0, 30.0));
        markup.set_pin_note("here");
        assert_eq!(markup.escape(), EscapeMark::FinishedNote);
        assert!(markup.active);
        assert_eq!(markup.escape(), EscapeMark::LeftMarkup);
        assert!(!markup.active);
        assert_eq!(markup.escape(), EscapeMark::Inactive);
        // Marks stay after leaving markup.
        assert_eq!(markup.marks.len(), 1);
    }

    #[test]
    fn clear_throws_marks_and_the_half_made_one_away() {
        let mut markup = Markup {
            active: true,
            ..Default::default()
        };
        stroke(&mut markup, &[(10.0, 10.0), (80.0, 10.0)]);
        markup.down((5.0, 5.0));
        markup.clear();
        assert!(markup.is_empty());
        assert!(markup.current().is_none());
    }

    #[test]
    fn pin_notes_are_numbered_by_pin_order() {
        let mut markup = Markup {
            active: true,
            tool: MarkTool::Pin,
            ..Default::default()
        };
        markup.down((10.0, 10.0));
        markup.set_pin_note("first");
        markup.down((20.0, 20.0));
        markup.set_pin_note("");
        markup.down((30.0, 30.0));
        markup.set_pin_note("third");
        assert_eq!(markup.notes_text(), "1. first\n3. third");
        let numbers: Vec<usize> = markup.pins().into_iter().map(|(n, ..)| n).collect();
        assert_eq!(numbers, [1, 2, 3]);
        // Undoing the pin being edited stops the edit.
        assert!(markup.editing_pin.is_some());
        markup.undo();
        assert!(markup.editing_pin.is_none());
    }

    fn white_png(width: u32, height: u32) -> Vec<u8> {
        // Dark, so white pin numbers stand out from the picture itself.
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba([40, 40, 40, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn pixel(png: &[u8], x: u32, y: u32) -> [u8; 4] {
        image::load_from_memory(png)
            .unwrap()
            .to_rgba8()
            .get_pixel(x, y)
            .0
    }

    #[test]
    fn the_written_png_holds_the_marks_at_the_pictures_size() {
        let source = white_png(200, 120);
        let mut markup = Markup {
            active: true,
            ..Default::default()
        };
        stroke(&mut markup, &[(20.0, 20.0), (120.0, 20.0)]); // red pen line
        markup.set_tool(MarkTool::Box);
        markup.color = MarkColor::Blue;
        markup.down((140.0, 60.0));
        markup.moved((190.0, 110.0));
        markup.up();
        markup.set_tool(MarkTool::Pin);
        markup.color = MarkColor::Green;
        markup.down((50.0, 80.0));
        markup.set_pin_note("look here");

        let png = render_marked_png(&source, &markup.marks).unwrap();
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (200, 120));
        let red = MarkColor::Red.rgb();
        let blue = MarkColor::Blue.rgb();
        let green = MarkColor::Green.rgb();
        // On the pen line, the box border, and inside the pin disc (off
        // the digit at its centre).
        for (x, y, want) in [(70u32, 20u32, red), (165, 60, blue), (44, 74, green)] {
            let got = pixel(&png, x, y);
            assert_eq!((got[0], got[1], got[2]), want, "pixel {x},{y}");
        }
        // The pin's white number is drawn inside the disc.
        let mut whites = 0;
        for y in 66..94 {
            for x in 36..64 {
                if pixel(&png, x, y) == [255, 255, 255, 255] {
                    whites += 1;
                }
            }
        }
        assert!(whites > 0, "pin number missing");
        // Untouched corners stay as the picture was.
        assert_eq!(pixel(&png, 5, 115), [40, 40, 40, 255]);
    }

    #[test]
    fn an_arrow_head_is_drawn_at_the_tip() {
        let source = white_png(200, 120);
        let marks = vec![Mark::Arrow {
            from: (20.0, 60.0),
            to: (170.0, 60.0),
            color: MarkColor::Red,
        }];
        let png = render_marked_png(&source, &marks).unwrap();
        let red = MarkColor::Red.rgb();
        let on = |x: u32, y: u32| {
            let p = pixel(&png, x, y);
            (p[0], p[1], p[2]) == red
        };
        assert!(on(100, 60), "shaft missing");
        assert!(on(170, 60), "tip missing");
        // A wing pixel off the shaft line, near the tip.
        let wing = (150..170u32).any(|x| (52..68u32).any(|y| y.abs_diff(60) >= 3 && on(x, y)));
        assert!(wing, "arrowhead wing missing");
    }
}
