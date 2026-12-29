//! Video in a reply: a tile with a still picture when the system can make
//! one, its length, and Open (the system player). Probing and stills run
//! off the interface thread; the caller caches [`VideoInfo`].

use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, MainAxisAlignment,
    ParentElement, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui_core::elements::{DispatchEventResult, EventHandler};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::source::ImageSource;
use super::tile::media_button;
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

/// What probing a video found, cached by the caller.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoInfo {
    /// Length in seconds, when the file says.
    pub duration: Option<f32>,
    /// The still's size in pixels, when there is a still.
    pub size: Option<(u32, u32)>,
    /// A still picture (PNG bytes), when the system could make one.
    pub still: Option<Arc<Vec<u8>>>,
}

/// The still box before any still arrives: nothing below jumps.
pub const VIDEO_PLACEHOLDER_WIDTH: f32 = 440.0;
pub const VIDEO_PLACEHOLDER_HEIGHT: f32 = 248.0;

/// True when `path` names a video type a reply may carry.
pub fn is_video_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("mp4" | "mov" | "webm" | "m4v")
    )
}

/// "1:05", "12:34", "1:02:03" for a length in seconds.
pub fn format_duration(seconds: f32) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return String::new();
    }
    let total = seconds.round() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Probe one local video file (blocking; run in the background).
pub fn probe_video(path: &Path) -> VideoInfo {
    if !path.is_file() {
        return VideoInfo::default();
    }
    let duration = probe_duration(path);
    let still = still_png(path, duration);
    let size = still
        .as_ref()
        .and_then(|bytes| super::source::dimensions_of(bytes).ok());
    VideoInfo {
        duration,
        size,
        still: still.map(Arc::new),
    }
}

/// Length from the container header alone, without loading the file.
pub fn probe_duration(path: &Path) -> Option<f32> {
    let mut file = std::fs::File::open(path).ok()?;
    let lower = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if lower == "webm" {
        webm_duration(&mut file)
    } else {
        mp4_duration(&mut file)
    }
}

fn read_be<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Option<usize> {
    let mut read = 0;
    while read < buffer.len() {
        match reader.read(&mut buffer[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return None,
        }
    }
    Some(read)
}

/// MP4/MOV length from the `mvhd` box inside `moov`, walking box headers
/// and seeking over payloads.
pub fn mp4_duration<R: Read + Seek>(reader: &mut R) -> Option<f32> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    mp4_in(reader, 0, len, 0)
}

fn mp4_in<R: Read + Seek>(reader: &mut R, start: u64, end: u64, depth: usize) -> Option<f32> {
    if depth > 6 {
        return None;
    }
    let mut at = start;
    let mut guard = 0usize;
    while at + 8 <= end {
        guard += 1;
        if guard > 4096 {
            return None;
        }
        reader.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 8];
        if read_be(reader, &mut head)? < 8 {
            return None;
        }
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let kind = [head[4], head[5], head[6], head[7]];
        let (header, body_start) = if size32 == 1 {
            let mut wide = [0u8; 8];
            read_be(reader, &mut wide)?;
            (u64::from_be_bytes(wide), at + 16)
        } else if size32 == 0 {
            (end - at, at + 8)
        } else {
            (size32, at + 8)
        };
        if header < (body_start - at) {
            return None;
        }
        let box_end = at + header;
        if box_end > end + 8 {
            return None;
        }
        if &kind == b"mvhd" {
            return mvhd_seconds(reader);
        }
        if &kind == b"moov" {
            if let Some(found) = mp4_in(reader, body_start, box_end.min(end), depth + 1) {
                return Some(found);
            }
        }
        at = box_end;
    }
    None
}

fn mvhd_seconds<R: Read>(reader: &mut R) -> Option<f32> {
    let mut body = [0u8; 32];
    let read = read_be(reader, &mut body)?;
    if read < 20 {
        return None;
    }
    let version = body[0];
    let (timescale, duration, scale) = if version == 1 {
        if read < 32 {
            return None;
        }
        (
            u32::from_be_bytes([body[20], body[21], body[22], body[23]]) as f64,
            u64::from_be_bytes([
                body[24], body[25], body[26], body[27], body[28], body[29], body[30], body[31],
            ]) as f64,
            1.0f64,
        )
    } else {
        (
            u32::from_be_bytes([body[12], body[13], body[14], body[15]]) as f64,
            u32::from_be_bytes([body[16], body[17], body[18], body[19]]) as f64,
            1.0f64,
        )
    };
    let _ = scale;
    (timescale > 0.0).then(|| (duration / timescale) as f32)
}

// ── WebM (EBML) duration ─────────────────────────────────────────────────────

fn ebml_varint(bytes: &[u8], at: &mut usize, id: bool) -> Option<(u64, usize)> {
    let first = *bytes.get(*at)?;
    let zeros = first.leading_zeros() as usize;
    if zeros >= 8 {
        return None;
    }
    let len = zeros + 1;
    if len > 8 || *at + len > bytes.len() {
        return None;
    }
    // Sizes drop the marker bit; element IDs keep it (0x18538067 and the
    // like are compared whole).
    let mut value = if id {
        u64::from(first)
    } else {
        u64::from(first & (0xffu8 >> len))
    };
    for i in 1..len {
        value = (value << 8) | u64::from(bytes[*at + i]);
    }
    if !id {
        let unknown = (1u64 << (7 * len)) - 1;
        if value == unknown {
            *at += len;
            return Some((u64::MAX, len));
        }
    }
    *at += len;
    Some((value, len))
}

/// WebM length: scan the file's front for Segment > Info, then
/// Duration x TimecodeScale. Purely a length probe, so a miss is fine.
pub fn webm_duration<R: Read>(reader: &mut R) -> Option<f32> {
    let mut bytes = vec![0u8; 4 * 1024 * 1024];
    let read = read_be(reader, &mut bytes)?;
    bytes.truncate(read);
    let mut state = WebmScan {
        scale: 1_000_000f64,
        duration: None,
    };
    state.walk(&bytes, 0, bytes.len(), 0);
    let duration = state.duration?;
    let seconds = duration * state.scale / 1_000_000_000.0;
    (seconds.is_finite() && seconds >= 0.0).then_some(seconds as f32)
}

struct WebmScan {
    scale: f64,
    duration: Option<f64>,
}

impl WebmScan {
    fn walk(&mut self, bytes: &[u8], start: usize, end: usize, depth: usize) {
        const SEGMENT: u64 = 0x18538067;
        const INFO: u64 = 0x1549A966;
        const SCALE: u64 = 0x2AD7B1;
        const DURATION: u64 = 0x4489;
        let mut at = start;
        let mut guard = 0usize;
        while at + 2 < end && guard < 4096 {
            guard += 1;
            let Some((id, _)) = ebml_varint(bytes, &mut at, true) else {
                return;
            };
            let Some((size, _)) = ebml_varint(bytes, &mut at, false) else {
                return;
            };
            let payload_end = if size == u64::MAX {
                end
            } else {
                (at as u64 + size).min(end as u64) as usize
            };
            match id {
                SEGMENT | INFO if depth < 4 => {
                    self.walk(bytes, at, payload_end, depth + 1);
                }
                SCALE if payload_end > at && payload_end - at <= 8 => {
                    let mut value = 0f64;
                    for &byte in &bytes[at..payload_end] {
                        value = value * 256.0 + f64::from(byte);
                    }
                    if value > 0.0 {
                        self.scale = value;
                    }
                }
                DURATION if payload_end - at == 8 => {
                    self.duration = Some(f64::from_be_bytes(
                        bytes[at..payload_end].try_into().unwrap(),
                    ));
                }
                DURATION if payload_end - at == 4 => {
                    self.duration = Some(f64::from(f32::from_be_bytes(
                        bytes[at..payload_end].try_into().unwrap(),
                    )));
                }
                _ => {}
            }
            at = payload_end;
            if size == u64::MAX {
                return;
            }
        }
    }
}

// ── A still picture ──────────────────────────────────────────────────────────

/// A still frame as PNG bytes, wherever the system can make one. Off the
/// interface thread only. The attempt runs with a deadline: a broken file
/// can make the system extractor wait for ever, and the tile would rather
/// show its plain film face than keep the probe waiting.
pub fn still_png(path: &Path, duration: Option<f32>) -> Option<Vec<u8>> {
    let at = duration.map_or(0.5, |d| (d / 2.0).min(1.0));
    still_with_deadline(path, at, true)
}

/// A still frame at a chosen moment, as PNG bytes (blocking; background only).
/// No fallback picture: one from another moment would lie about the time.
/// The attempt runs with a deadline, as [`still_png`].
pub fn still_png_at(path: &Path, at_secs: f32) -> Option<Vec<u8>> {
    still_with_deadline(path, at_secs, false)
}

fn still_with_deadline(path: &Path, at_secs: f32, quicklook: bool) -> Option<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let owned = path.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(still_attempt(&owned, at_secs, quicklook));
    });
    rx.recv_timeout(std::time::Duration::from_secs(15))
        .ok()
        .flatten()
}

fn still_attempt(path: &Path, at_secs: f32, quicklook: bool) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        let at = if at_secs.is_finite() && at_secs > 0.0 {
            at_secs
        } else {
            0.0
        };
        let mac = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            mac_still::still_png(path, at)
        }))
        .ok()
        .flatten();
        if let Some(png) = mac {
            return Some(png);
        }
        if quicklook {
            return quicklook_still(path);
        }
        return None;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, at_secs, quicklook);
        None
    }
}

/// The system's thumbnail tool as a fallback still (macOS). Blocking.
#[cfg(target_os = "macos")]
fn quicklook_still(path: &Path) -> Option<Vec<u8>> {
    use std::process::{Command, Stdio};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    if let Ok(meta) = std::fs::metadata(path) {
        meta.len().hash(&mut hasher);
    }
    let dir = std::env::temp_dir().join(format!("dragent-video-{:x}", hasher.finish()));
    std::fs::create_dir_all(&dir).ok()?;
    let mut child = Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", "640", "-o"])
        .arg(&dir)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A broken file can leave the thumbnailer waiting; give up on it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            _ => {
                let _ = child.kill();
                let _ = std::fs::remove_dir_all(&dir);
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let png = dir.join(format!("{stem}.png"));
    let bytes = std::fs::read(&png).ok();
    let _ = std::fs::remove_dir_all(&dir);
    bytes
}

#[cfg(target_os = "macos")]
mod mac_still {
    //! AVFoundation still through the runtime directly: the typed crates
    //! in the tree do not enable the asset classes, and no new dependency
    //! may be added. Every step can simply fail to a plain film tile.

    use std::ffi::c_void;
    use std::path::Path;

    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgRect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CmTime {
        value: i64,
        timescale: i32,
        flags: u32,
        epoch: i64,
    }

    // CMTime = {value:q, timescale:i, flags:I, epoch:q}; flags valid = 1.
    unsafe impl objc2::Encode for CmTime {
        const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
            "CMTime",
            &[
                objc2::Encoding::LongLong,
                objc2::Encoding::Int,
                objc2::Encoding::UInt,
                objc2::Encoding::LongLong,
            ],
        );
    }

    unsafe impl objc2::RefEncode for CmTime {
        const ENCODING_REF: objc2::Encoding = objc2::Encoding::Struct(
            "CMTime",
            &[
                objc2::Encoding::LongLong,
                objc2::Encoding::Int,
                objc2::Encoding::UInt,
                objc2::Encoding::LongLong,
            ],
        );
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            color_space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextDrawImage(context: *mut c_void, rect: CgRect, image: *const c_void);
        fn CGBitmapContextGetData(context: *mut c_void) -> *mut c_void;
        fn CGContextRelease(context: *mut c_void);
        fn CGImageGetWidth(image: *const c_void) -> usize;
        fn CGImageGetHeight(image: *const c_void) -> usize;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(value: *const c_void);
    }

    pub fn still_png(path: &Path, at_secs: f32) -> Option<Vec<u8>> {
        let text = path.to_string_lossy().into_owned();
        let ns_text = objc2_foundation::NSString::from_str(&text);
        let url: *mut AnyObject = unsafe { msg_send![class!(NSURL), fileURLWithPath: &*ns_text] };
        if url.is_null() {
            return None;
        }
        let asset: *mut AnyObject = unsafe { msg_send![class!(AVAsset), assetWithURL: url] };
        if asset.is_null() {
            return None;
        }
        let generator: *mut AnyObject = unsafe {
            let made: *mut AnyObject = msg_send![class!(AVAssetImageGenerator), alloc];
            if made.is_null() {
                return None;
            }
            msg_send![made, initWithAsset: asset]
        };
        if generator.is_null() {
            return None;
        }
        unsafe {
            let _: () = msg_send![generator, setAppliesPreferredTrackTransform: true];
        }
        let seconds = at_secs.max(0.0);
        let time = CmTime {
            value: (seconds * 600.0).round() as i64,
            timescale: 600,
            flags: 1,
            epoch: 0,
        };
        let mut actual: *mut AnyObject = std::ptr::null_mut();
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let image: *const c_void = unsafe {
            msg_send![
                generator,
                copyCGImageAtTime: time,
                actualTime: &mut actual,
                error: &mut error
            ]
        };
        if image.is_null() {
            return None;
        }
        let png = draw_to_png(image);
        unsafe { CFRelease(image) };
        png
    }

    fn draw_to_png(image: *const c_void) -> Option<Vec<u8>> {
        unsafe {
            let width = CGImageGetWidth(image);
            let height = CGImageGetHeight(image);
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return None;
            }
            let space = CGColorSpaceCreateDeviceRGB();
            if space.is_null() {
                return None;
            }
            // kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast:
            // bytes come out R, G, B, A.
            let context = CGBitmapContextCreate(
                std::ptr::null_mut(),
                width,
                height,
                8,
                0,
                space,
                0x4000_0000 | 1,
            );
            CGColorSpaceRelease(space);
            if context.is_null() {
                return None;
            }
            CGContextDrawImage(
                context,
                CgRect {
                    x: 0.0,
                    y: 0.0,
                    width: width as f64,
                    height: height as f64,
                },
                image,
            );
            let data = CGBitmapContextGetData(context) as *const u8;
            let row = width * 4;
            let mut img = image::RgbaImage::new(width as u32, height as u32);
            if !data.is_null() {
                for y in 0..height {
                    // The context's first row is the bottom of the image.
                    let src = y * row;
                    let dst = height - 1 - y;
                    for x in 0..width {
                        let s = src + x * 4;
                        let unpremul = |v: u8, a: u8| -> u8 {
                            if a == 0 || a == 255 {
                                v
                            } else {
                                ((v as u32 * 255) / a as u32).min(255) as u8
                            }
                        };
                        let a = *data.add(s + 3);
                        img.put_pixel(
                            x as u32,
                            dst as u32,
                            image::Rgba([
                                unpremul(*data.add(s), a),
                                unpremul(*data.add(s + 1), a),
                                unpremul(*data.add(s + 2), a),
                                a,
                            ]),
                        );
                    }
                }
            }
            CGContextRelease(context);
            let mut out = Vec::new();
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .ok()?;
            Some(out)
        }
    }
}

// ── The tile ─────────────────────────────────────────────────────────────────

fn words(content: impl Into<String>, ui: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(content.into(), ui, text_size(size))
        .with_color(color)
        .finish()
}

/// Box the tile takes: the still's own shape when known, 16:9 before.
pub fn video_box_size(size: Option<(u32, u32)>, max_width: f32) -> (f32, f32) {
    let max_width = max_width.max(80.0);
    let width = VIDEO_PLACEHOLDER_WIDTH.min(max_width);
    match size {
        Some((iw, ih)) if iw > 0 && ih > 0 => (width, width * ih as f32 / iw as f32),
        _ => (width, width * 9.0 / 16.0),
    }
}

/// One video in a reply; `on_open` is Open (and a tap on the still).
/// `on_note` ("Note on a frame"), when there is one, sits beside Open:
/// the caller offers it only where a frame can be read (macOS, local file).
#[allow(clippy::too_many_arguments)]
pub fn render_video_tile(
    _source: &ImageSource,
    info: &VideoInfo,
    name: &str,
    max_width: f32,
    theme: &Theme,
    ui: FamilyId,
    on_open: super::tile::Callback,
    on_note: Option<super::tile::Callback>,
) -> Box<dyn Element> {
    let (width, height) = video_box_size(info.size, max_width);
    let still: Box<dyn Element> = match &info.still {
        Some(bytes) => {
            use warpui_core::image_cache::CacheOption;
            let src = ImageSource::Bytes {
                data: bytes.clone(),
                name: None,
            };
            warpui::elements::Image::new(src.asset_source(), CacheOption::Original)
                .contain()
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .finish()
        }
        None => Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::File, theme.disabled_text(), 26.0))
            .with_child(words(name.to_string(), ui, 12.5, theme.sub_text()))
            .finish(),
    };
    let framed = Container::new(
        ConstrainedBox::new(still)
            .with_width(width)
            .with_height(height)
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
    .finish();

    let mut stacked = Stack::new().with_child(framed);
    if let Some(duration) = info.duration {
        let label = format_duration(duration);
        if !label.is_empty() {
            let chip = Container::new(words(label, ui, 11.5, theme.main_text()))
                .with_padding_left(7.0)
                .with_padding_right(7.0)
                .with_padding_top(2.0)
                .with_padding_bottom(2.0)
                .with_background_color(theme.surface_2())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish();
            use warpui::elements::{
                ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds,
            };
            stacked = stacked.with_positioned_child(
                chip,
                OffsetPositioning::offset_from_parent(
                    vec2f(8.0, -8.0),
                    ParentOffsetBounds::ParentBySize,
                    ParentAnchor::BottomLeft,
                    ChildAnchor::BottomLeft,
                ),
            );
        }
    }
    let tap = on_open.clone();
    let tile = EventHandler::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(6.0)
            .with_child(stacked.finish())
            .with_child({
                let mut buttons = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0);
                if let Some(on_note) = on_note {
                    buttons = buttons.with_child(media_button(
                        &crate::i18n::translate(
                            "chat.media.note-on-frame",
                            "Note on a frame",
                        ),
                        false,
                        theme,
                        ui,
                        on_note,
                    ));
                }
                buttons = buttons.with_child(media_button(
                    &crate::i18n::translate_static("chat.media.open-video", "Open"),
                    false,
                    theme,
                    ui,
                    on_open,
                ));
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_spacing(8.0)
                    .with_child(words(name.to_string(), ui, 12.5, theme.main_text()))
                    .with_child(buttons.finish())
                    .finish()
            })
            .finish(),
    )
    .on_left_mouse_down(move |_ctx, _app, _pos| {
        tap();
        DispatchEventResult::StopPropagation
    })
    .finish();
    tile
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn mvhd_v0(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 4]; // version + flags
        body.extend_from_slice(&[0u8; 8]); // creation + modification
        body.extend_from_slice(&timescale.to_be_bytes());
        body.extend_from_slice(&duration.to_be_bytes());
        atom(b"mvhd", &body)
    }

    fn mvhd_v1(timescale: u32, duration: u64) -> Vec<u8> {
        let mut body = vec![1u8, 0, 0, 0];
        body.extend_from_slice(&[0u8; 16]);
        body.extend_from_slice(&timescale.to_be_bytes());
        body.extend_from_slice(&duration.to_be_bytes());
        atom(b"mvhd", &body)
    }

    #[test]
    fn mp4_length_comes_from_the_mvhd_box() {
        // Junk box before moov, in both versions.
        let mut file = atom(b"free", &[0u8; 40]);
        file.extend(atom(b"moov", &mvhd_v0(600, 12345)));
        assert_eq!(
            mp4_duration(&mut Cursor::new(file)).unwrap(),
            12345.0 / 600.0
        );

        let mut file = atom(b"free", &[0u8; 40]);
        file.extend(atom(b"moov", &mvhd_v1(1000, 90_000)));
        assert_eq!(mp4_duration(&mut Cursor::new(file)).unwrap(), 90.0);

        // No moov, no length; nonsense is fine too.
        assert_eq!(
            mp4_duration(&mut Cursor::new(b"not a movie".to_vec())),
            None
        );
        assert_eq!(mp4_duration(&mut Cursor::new(Vec::new())), None);
    }

    fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        assert!(body.len() < 127);
        out.push(0x80 | body.len() as u8); // one-byte size varint
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn webm_length_comes_from_info_duration_and_scale() {
        let mut info = Vec::new();
        info.extend(element(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()));
        // 12,500 ticks, a millisecond (this scale) each: 12.5 s.
        info.extend(element(&[0x44, 0x89], &12_500.0f64.to_be_bytes()));
        let mut segment = Vec::new();
        segment.extend(element(&[0x15, 0x49, 0xA9, 0x66], &info));
        let mut file = element(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        file.extend(&[0x18, 0x53, 0x80, 0x67, 0xFF]);
        file.extend(&segment);
        assert_eq!(webm_duration(&mut Cursor::new(file)).unwrap(), 12.5);

        // The default scale is one microsecond per tick.
        let mut info = Vec::new();
        info.extend(element(&[0x44, 0x89], &2_000.0f64.to_be_bytes()));
        let mut file = element(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        file.extend(&[0x18, 0x53, 0x80, 0x67, 0xFF]);
        file.extend(element(&[0x15, 0x49, 0xA9, 0x66], &info));
        assert_eq!(webm_duration(&mut Cursor::new(file)).unwrap(), 2.0);
    }

    #[test]
    fn durations_read_as_people_read_them() {
        assert_eq!(format_duration(0.0), "0:00");
        assert_eq!(format_duration(5.4), "0:05");
        assert_eq!(format_duration(65.0), "1:05");
        assert_eq!(format_duration(754.0), "12:34");
        assert_eq!(format_duration(3723.0), "1:02:03");
        assert_eq!(format_duration(f32::NAN), "");
    }

    #[test]
    fn a_missing_file_probes_to_nothing_not_a_crash() {
        let info = probe_video(Path::new("/definitely/not/here.mp4"));
        assert_eq!(info, VideoInfo::default());
    }

    #[test]
    fn probing_a_broken_video_file_neither_hangs_nor_crashes() {
        // A header saying 90 s over no actual frames: the length is read,
        // the still attempt (system extractor, if any) comes back empty
        // instead of hanging the probe.
        let mut bytes = atom(b"free", &[0u8; 8]);
        bytes.extend(atom(b"moov", &mvhd_v1(1000, 90_000)));
        let path =
            std::env::temp_dir().join(format!("dragent-probe-{}-broken.mp4", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let path2 = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(probe_video(&path2));
        });
        let info = rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("probing a broken video hung");
        let _ = std::fs::remove_file(&path);
        assert_eq!(info.duration, Some(90.0));
    }

    #[test]
    fn the_box_holds_16_by_9_before_a_still_arrives() {
        let (w, h) = video_box_size(None, 700.0);
        assert!((w / h - 16.0 / 9.0).abs() < 0.05, "{w}x{h}");
        let (w, h) = video_box_size(Some((1600, 1200)), 700.0);
        assert!(w <= 700.0 && (w / h - 4.0 / 3.0).abs() < 0.01, "{w}x{h}");
        let (w, _) = video_box_size(None, 200.0);
        assert_eq!(w, 200.0);
    }
}
