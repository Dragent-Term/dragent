//! Where a chat image comes from, and loading it safely in the background.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use warpui_core::assets::asset_cache::{AssetSource, AsyncAssetId, AsyncAssetType};

/// Most bytes an image may take.
pub const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
/// Most pixels (width × height) an image may have.
pub const MAX_IMAGE_PIXELS: u64 = 40_000_000;
/// Most width or height, in pixels, an image may have.
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
/// Bytes read from the front of a file to learn its size without loading it all.
const HEADER_BYTES: usize = 512 * 1024;

struct ChatMedia;
impl AsyncAssetType for ChatMedia {}

/// A real image type we accept, decided from the bytes themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    WebP,
    Svg,
    Bmp,
}

impl ImageKind {
    /// File extension for saving this kind of image.
    pub fn extension(self) -> &'static str {
        match self {
            ImageKind::Png => "png",
            ImageKind::Jpeg => "jpg",
            ImageKind::Gif => "gif",
            ImageKind::WebP => "webp",
            ImageKind::Svg => "svg",
            ImageKind::Bmp => "bmp",
        }
    }

    /// MIME type for giving this image to the clipboard.
    pub fn mime_type(self) -> &'static str {
        match self {
            ImageKind::Png => "image/png",
            ImageKind::Jpeg => "image/jpeg",
            ImageKind::Gif => "image/gif",
            ImageKind::WebP => "image/webp",
            ImageKind::Svg => "image/svg+xml",
            ImageKind::Bmp => "image/bmp",
        }
    }
}

/// Why an image could not be shown, in words a person can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaError {
    /// The file is not there.
    Missing(PathBuf),
    /// The file or address is not a usable image.
    NotImage(String),
    /// It is bigger than we will load.
    TooBig(String),
    /// A web address we refuse to fetch (local network, bad scheme…).
    Blocked(String),
    /// Anything else, already worded for people.
    Failed(String),
}

/// A known error sentence as drawn; unknown text (a system error) passes
/// through. Errors are made off the interface thread and stored, so the
/// words are picked here, where they are shown.
fn error_text(why: &str) -> String {
    let (key, english): (&str, &str) = match why {
        "could not read this BMP image" => {
            ("chat.media.error-bmp", "could not read this BMP image")
        }
        "This image is too large to show" => {
            ("chat.media.error-too-large", "This image is too large to show")
        }
        "the file content is not a known image type" => (
            "chat.media.error-unknown-type-file",
            "the file content is not a known image type",
        ),
        "the content is not a known image type" => (
            "chat.media.error-unknown-type",
            "the content is not a known image type",
        ),
        "could not read the image size" => {
            ("chat.media.error-size", "could not read the image size")
        }
        "the image has no size" => ("chat.media.error-no-size", "the image has no size"),
        "the image is empty" => ("chat.media.error-empty", "the image is empty"),
        "That address is not valid" => {
            ("chat.media.error-bad-address", "That address is not valid")
        }
        "Only web addresses can be shown" => {
            ("chat.media.error-only-web", "Only web addresses can be shown")
        }
        "That address carries sign-in details" => (
            "chat.media.error-sign-in-details",
            "That address carries sign-in details",
        ),
        "That address has no site name" => {
            ("chat.media.error-no-host", "That address has no site name")
        }
        "That address is on your own network, so it isn't shown" => (
            "chat.media.error-local-network",
            "That address is on your own network, so it isn't shown",
        ),
        "That site could not be found" => {
            ("chat.media.error-site-not-found", "That site could not be found")
        }
        "Web images can't load here" => {
            ("chat.media.error-web-off", "Web images can't load here")
        }
        "The image could not be downloaded" => (
            "chat.media.error-download",
            "The image could not be downloaded",
        ),
        "That address redirects too many times" => (
            "chat.media.error-redirects",
            "That address redirects too many times",
        ),
        _ => {
            if let Some(detail) = why.strip_prefix("Could not read the image: ") {
                return crate::i18n::translate_fmt(
                    "chat.media.error-read",
                    "Could not read the image: {detail}",
                    &[("detail", detail)],
                );
            }
            if let Some(code) = why
                .strip_prefix("The image could not be loaded (")
                .and_then(|s| s.strip_suffix(')'))
            {
                return crate::i18n::translate_fmt(
                    "chat.media.error-loaded-code",
                    "The image could not be loaded ({code})",
                    &[("code", code)],
                );
            }
            return why.to_string();
        }
    };
    crate::i18n::translate(key, english)
}

impl MediaError {
    /// Short plain message for a tile or viewer bar.
    pub fn message(&self) -> String {
        match self {
            MediaError::Missing(path) => crate::i18n::translate_fmt(
                "chat.media.error-not-found",
                "Image not found: {path}",
                &[("path", &path.display().to_string())],
            ),
            MediaError::NotImage(why) => crate::i18n::translate_fmt(
                "chat.media.error-not-image",
                "Not an image: {why}",
                &[("why", &error_text(why))],
            ),
            MediaError::TooBig(why) | MediaError::Blocked(why) | MediaError::Failed(why) => {
                error_text(why)
            }
        }
    }

    /// True when retrying could plausibly work (not for a missing file).
    pub fn is_retryable(&self) -> bool {
        !matches!(self, MediaError::Missing(_))
    }
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for MediaError {}

/// One chat image's origin: a file, a web address, or raw bytes.
#[derive(Clone, Debug)]
pub enum ImageSource {
    /// A file on disk; a relative path is resolved against `base` when given.
    Local {
        path: PathBuf,
        base: Option<PathBuf>,
    },
    /// A picture on the web. Never fetched until the caller says so, and not
    /// again once its bytes are here.
    Web {
        url: String,
        data: Option<Arc<Vec<u8>>>,
    },
    /// Bytes the caller already has (a paste, an attachment, agent output).
    Bytes {
        data: Arc<Vec<u8>>,
        name: Option<String>,
    },
}

impl ImageSource {
    /// A local file, absolute or relative to the current folder.
    pub fn local(path: impl Into<PathBuf>) -> Self {
        ImageSource::Local {
            path: path.into(),
            base: None,
        }
    }

    /// A local file, with relative paths resolved against `base`.
    pub fn local_in(base: impl Into<PathBuf>, path: impl Into<PathBuf>) -> Self {
        ImageSource::Local {
            path: path.into(),
            base: Some(base.into()),
        }
    }

    /// A picture at a web address.
    pub fn web(url: impl Into<String>) -> Self {
        ImageSource::Web { url: url.into(), data: None }
    }

    /// The same picture with its bytes, as [`Self::load_bytes_blocking`] gave
    /// them.
    pub fn fetched(self, bytes: Arc<Vec<u8>>) -> Self {
        match self {
            ImageSource::Web { url, .. } => ImageSource::Web { url, data: Some(bytes) },
            other => other,
        }
    }

    /// Bytes already in hand.
    pub fn bytes(data: Vec<u8>) -> Self {
        ImageSource::Bytes {
            data: Arc::new(data),
            name: None,
        }
    }

    /// Bytes already in hand, with the name they were given (for titles).
    pub fn bytes_named(data: Vec<u8>, name: impl Into<String>) -> Self {
        ImageSource::Bytes {
            data: Arc::new(data),
            name: Some(name.into()),
        }
    }

    /// True for a web address (needs permission first, see [`Self::web_site`]).
    pub fn is_web(&self) -> bool {
        matches!(self, ImageSource::Web { .. })
    }

    /// The file this points at, resolved, for local sources.
    pub fn resolved_path(&self) -> Option<PathBuf> {
        match self {
            ImageSource::Local { path, base } => Some(match (path.is_absolute(), base) {
                (true, _) | (_, None) => path.clone(),
                (false, Some(base)) => base.join(path),
            }),
            _ => None,
        }
    }

    /// Name to show for this image: file name, last URL part, or given name.
    pub fn display_name(&self) -> String {
        match self {
            ImageSource::Local { path, .. } => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            ImageSource::Web { url, .. } => url
                .rsplit('/')
                .find(|part| !part.is_empty())
                .map(|part| part.split(['?', '#']).next().unwrap_or(part).to_string())
                .unwrap_or_else(|| url.clone()),
            ImageSource::Bytes { name, .. } => name.clone().unwrap_or_else(|| "image".into()),
        }
    }

    /// The site a web image comes from, for the permission box and allow-list.
    pub fn web_site(&self) -> Option<String> {
        match self {
            ImageSource::Web { url, .. } => check_web_url(url).ok().and_then(|url| {
                url.host_str().map(|host| match url.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_string(),
                })
            }),
            _ => None,
        }
    }

    /// Cache key for the shared image cache: same origin, same picture.
    pub fn cache_key(&self) -> String {
        match self {
            ImageSource::Local { .. } => format!(
                "local:{}",
                self.resolved_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
            ImageSource::Web { url, .. } => format!("web:{url}"),
            ImageSource::Bytes { data, .. } => {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                data.hash(&mut hasher);
                format!("bytes:{}:{:x}", data.len(), hasher.finish())
            }
        }
    }

    /// Loadable source for warpui's `Image`, fetching in the background.
    ///
    /// Local files and bytes skip the network entirely; web addresses are
    /// fetched (with the local-network refusal) only when drawn, so callers
    /// gate this behind permission and cache the decision themselves.
    pub fn asset_source(&self) -> AssetSource {
        AssetSource::Async {
            id: AsyncAssetId::new::<ChatMedia>(self.cache_key()),
            fetch: {
                let source = self.clone();
                Arc::new(move || {
                    let source = source.clone();
                    Box::pin(async move {
                        let (tx, rx) = futures::channel::oneshot::channel();
                        crate::bg::detach(move || {
                            let _ = tx.send(
                                source
                                    .load_bytes_blocking()
                                    .map(bytes::Bytes::from)
                                    .map_err(|e| anyhow::anyhow!(e.message())),
                            );
                        });
                        rx.await
                            .map_err(|_| anyhow::anyhow!("Image loader stopped"))?
                    })
                })
            },
        }
    }

    /// Read the whole image now (blocking; run it in the background).
    ///
    /// Enforces the size limit and checks the bytes really are an image.
    pub fn load_bytes_blocking(&self) -> Result<Vec<u8>, MediaError> {
        let data = match self {
            ImageSource::Local { .. } => {
                let path = self.resolved_path().expect("local source has a path");
                let mut file = open_local(&path)?;
                let mut data = Vec::new();
                file.by_ref()
                    .take(MAX_IMAGE_BYTES + 1)
                    .read_to_end(&mut data)
                    .map_err(|e| MediaError::Failed(format!("Could not read the image: {e}")))?;
                data
            }
            ImageSource::Web { data: Some(data), .. } => return Ok((**data).clone()),
            ImageSource::Web { url, .. } => fetch_web_image(url)?,
            ImageSource::Bytes { data, .. } => (**data).clone(),
        };
        let (kind, _) = validate_image_bytes(&data)?;
        // The shared image cache has no BMP decoder; hand it PNG instead.
        if kind == ImageKind::Bmp {
            return bmp_to_png(&data)
                .ok_or_else(|| MediaError::NotImage("could not read this BMP image".into()));
        }
        Ok(data)
    }

    /// Picture size from the header alone, when that is possible (blocking).
    ///
    /// For a web address this fetches the picture, so only call it after
    /// permission. Returns `(width, height)` in pixels.
    pub fn probe_dimensions_blocking(&self) -> Result<(u32, u32), MediaError> {
        match self {
            ImageSource::Local { .. } => {
                let path = self.resolved_path().expect("local source has a path");
                let mut file = open_local(&path)?;
                let mut head = Vec::new();
                file.by_ref()
                    .take(HEADER_BYTES as u64)
                    .read_to_end(&mut head)
                    .map_err(|e| MediaError::Failed(format!("Could not read the image: {e}")))?;
                dimensions_of(&head)
            }
            ImageSource::Web { .. } => {
                let data = self.load_bytes_blocking()?;
                dimensions_of(&data)
            }
            ImageSource::Bytes { data, .. } => {
                if data.len() as u64 > MAX_IMAGE_BYTES {
                    return Err(too_big());
                }
                dimensions_of(data)
            }
        }
    }
}

/// Only a real file: opening a pipe would wait for ever, and looking at a
/// network share would sign this computer in to a server an agent named.
fn open_local(path: &Path) -> Result<Box<dyn Read>, MediaError> {
    // Its folder here is only a stand-in for one on another machine.
    if crate::remote_fs::is_remote(path) {
        return crate::remote_fs::read(path)
            .map(|data| Box::new(std::io::Cursor::new(data)) as Box<dyn Read>)
            .map_err(|_| MediaError::Missing(path.to_path_buf()));
    }
    use dragent_viewer::terminal::render::path_links::is_network_share;
    if is_network_share(path) {
        return Err(blocked_local());
    }
    if !path.is_file() {
        return Err(MediaError::Missing(path.to_path_buf()));
    }
    std::fs::File::open(path)
        .map(|file| Box::new(file) as Box<dyn Read>)
        .map_err(|_| MediaError::Missing(path.to_path_buf()))
}

fn too_big() -> MediaError {
    MediaError::TooBig("This image is too large to show".to_string())
}

/// Decide the image type from the leading bytes.
pub fn sniff_kind(data: &[u8]) -> Option<ImageKind> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageKind::Png)
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some(ImageKind::Jpeg)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some(ImageKind::Gif)
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some(ImageKind::WebP)
    } else if data.starts_with(b"BM") {
        Some(ImageKind::Bmp)
    } else if looks_like_svg(data) {
        Some(ImageKind::Svg)
    } else {
        None
    }
}

fn looks_like_svg(data: &[u8]) -> bool {
    // Skip a BOM and leading whitespace/comments very cheaply.
    let text = match std::str::from_utf8(&data[..data.len().min(1024)]) {
        Ok(text) => text.trim_start_matches('\u{feff}').trim_start(),
        Err(_) => return false,
    };
    text.starts_with('<') && text.contains("<svg")
}

/// `(width, height)` from an image's header bytes.
pub fn dimensions_of(data: &[u8]) -> Result<(u32, u32), MediaError> {
    let kind = sniff_kind(data)
        .ok_or_else(|| MediaError::NotImage("the file content is not a known image type".into()))?;
    let dims = match kind {
        ImageKind::Svg => svg_dimensions(data),
        ImageKind::Bmp => bmp_dimensions(data),
        ImageKind::Gif => {
            if data.len() < 10 {
                None
            } else {
                Some((
                    u16::from_le_bytes([data[6], data[7]]) as u32,
                    u16::from_le_bytes([data[8], data[9]]) as u32,
                ))
            }
        }
        ImageKind::Png if data.len() >= 24 => Some((
            u32::from_be_bytes([data[16], data[17], data[18], data[19]]),
            u32::from_be_bytes([data[20], data[21], data[22], data[23]]),
        )),
        _ => image::ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok()),
    };
    let (width, height) =
        dims.ok_or_else(|| MediaError::NotImage("could not read the image size".into()))?;
    check_dimensions(width, height)?;
    Ok((width, height))
}

fn check_dimensions(width: u32, height: u32) -> Result<(), MediaError> {
    if width == 0 || height == 0 {
        return Err(MediaError::NotImage("the image has no size".into()));
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(too_big());
    }
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return Err(too_big());
    }
    Ok(())
}

/// Re-encode an uncompressed 24/32-bit BMP as PNG (background work).
fn bmp_to_png(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 54 {
        return None;
    }
    let offset = u32::from_le_bytes([data[10], data[11], data[12], data[13]]) as usize;
    let dib = u32::from_le_bytes([data[14], data[15], data[16], data[17]]);
    if dib < 40 {
        return None;
    }
    let (width, signed_height) = bmp_dimensions(data)?;
    let height = signed_height;
    let bpp = u16::from_le_bytes([data[28], data[29]]) as usize;
    if bpp != 24 && bpp != 32 {
        return None;
    }
    let top_down = i32::from_le_bytes([data[22], data[23], data[24], data[25]]) < 0;
    let bytes_per_pixel = bpp / 8;
    let row_stride = ((width as usize * bytes_per_pixel + 3) / 4) * 4;
    let mut img = image::RgbaImage::new(width, height);
    for row in 0..height as usize {
        let src_row = if top_down {
            row
        } else {
            height as usize - 1 - row
        };
        let row_start = offset.checked_add(src_row.checked_mul(row_stride)?)?;
        for x in 0..width as usize {
            let at = row_start.checked_add(x.checked_mul(bytes_per_pixel)?)?;
            let (b, g, r) = (*data.get(at)?, *data.get(at + 1)?, *data.get(at + 2)?);
            let a = if bpp == 32 { *data.get(at + 3)? } else { 255 };
            img.put_pixel(x as u32, row as u32, image::Rgba([r, g, b, a]));
        }
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

fn bmp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    // BITMAPINFOHEADER: width at 18, height at 22 (height may be negative).
    if data.len() < 26 {
        return None;
    }
    let width = i32::from_le_bytes([data[18], data[19], data[20], data[21]]);
    let height = i32::from_le_bytes([data[22], data[23], data[24], data[25]]);
    if width <= 0 || height == 0 {
        return None;
    }
    Some((width as u32, height.unsigned_abs()))
}

fn svg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(data).ok()?;
    let start = text.find("<svg")?;
    let tag = &text[start..];
    let tag = &tag[..tag.find('>').map_or(tag.len(), |end| end + 1)];
    let attr = |name: &str| -> Option<String> {
        // The name itself, not the end of another (`stroke-width`).
        let at = tag
            .match_indices(name)
            .map(|(at, _)| at)
            .find(|at| tag[..*at].ends_with(char::is_whitespace))?;
        let rest = tag[at + name.len()..].trim_start_matches(['=', ' ', '\t', '\n']);
        let rest = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\''))?;
        let end = rest.find(['"', '\''])?;
        Some(rest[..end].to_string())
    };
    let number = |s: &str| -> Option<f64> {
        s.trim()
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
            .parse()
            .ok()
    };
    let width = attr("width").and_then(|v| number(&v));
    let height = attr("height").and_then(|v| number(&v));
    if let (Some(w), Some(h)) = (width, height) {
        if w > 0.0 && h > 0.0 {
            return Some((w.round() as u32, h.round() as u32));
        }
    }
    let view_box = attr("viewBox")?;
    let parts: Vec<f64> = view_box
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|p| p.parse().ok())
        .collect();
    if parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0 {
        Some((parts[2].round() as u32, parts[3].round() as u32))
    } else {
        None
    }
}

/// Check size, real type, and pixel limits for bytes already in hand.
pub fn validate_image_bytes(data: &[u8]) -> Result<(ImageKind, (u32, u32)), MediaError> {
    if data.len() as u64 > MAX_IMAGE_BYTES {
        return Err(too_big());
    }
    if data.is_empty() {
        return Err(MediaError::NotImage("the image is empty".into()));
    }
    let kind = sniff_kind(data)
        .ok_or_else(|| MediaError::NotImage("the content is not a known image type".into()))?;
    let dims = dimensions_of(data)?;
    Ok((kind, dims))
}

/// Extension of a path, lower-cased, when it names a type we accept.
pub fn accepted_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp")
    )
}

// ── Web addresses ────────────────────────────────────────────────────────────

/// Check a web address is one we may fetch: http(s), real host, no local
/// network tricks. Refusals name the reason.
pub fn check_web_url(raw: &str) -> Result<url::Url, MediaError> {
    let url = url::Url::parse(raw)
        .map_err(|_| MediaError::Blocked("That address is not valid".to_string()))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(MediaError::Blocked(
            "Only web addresses can be shown".to_string(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(MediaError::Blocked(
            "That address carries sign-in details".to_string(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| MediaError::Blocked("That address has no site name".to_string()))?;
    refuse_host(host)?;
    Ok(url)
}

fn refuse_host(host: &str) -> Result<(), MediaError> {
    let lower = host
        .trim_start_matches('[')
        .trim_end_matches(['.', ']'])
        .to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return Err(blocked_local());
    }
    for suffix in [".local", ".internal", ".intranet", ".home", ".lan"] {
        if lower.ends_with(suffix) {
            return Err(blocked_local());
        }
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        if is_local_ip(ip) {
            return Err(blocked_local());
        }
    }
    Ok(())
}

fn blocked_local() -> MediaError {
    MediaError::Blocked("That address is on your own network, so it isn't shown".to_string())
}

/// True for loopback, private, link-local, unspecified, multicast and
/// broadcast addresses — anywhere a chat image must never reach.
pub fn is_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.octets()[0] == 0
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1])
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Unique-local fc00::/7 and link-local fe80::/10.
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                // 64:ff9b::/96 carries an IPv4 address through NAT64.
                || (v6.segments()[..6] == [0x64, 0xff9b, 0, 0, 0, 0]
                    && is_local_ip(IpAddr::V4(std::net::Ipv4Addr::from(
                        (v6.to_bits() & 0xffff_ffff) as u32,
                    ))))
                // IPv4-mapped addresses defer to the IPv4 rules.
                || v6.to_ipv4_mapped().is_some_and(|v4| is_local_ip(IpAddr::V4(v4)))
        }
    }
}

/// Where a site is, refusing it when any answer is on the local network. The
/// connection is made to these very addresses, so a site can't pass the check
/// and then point somewhere else.
fn public_addresses(netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let found: Vec<_> = netloc.to_socket_addrs()?.collect();
    match found.iter().any(|addr| is_local_ip(addr.ip())) {
        true => Err(std::io::Error::other("on the local network")),
        false => Ok(found),
    }
}

/// Refuse a host that resolves (or is) a local address. Blocking; background only.
pub fn refuse_if_local(host: &str, port: u16) -> Result<(), MediaError> {
    refuse_host(host)?;
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let addrs = target
        .to_socket_addrs()
        .map_err(|_| MediaError::Blocked("That site could not be found".to_string()))?;
    for addr in addrs {
        if is_local_ip(addr.ip()) {
            return Err(blocked_local());
        }
    }
    Ok(())
}

/// Fetch a web image (blocking; background only).
///
/// Sends no cookies, follows at most five redirects, and re-checks every
/// hop — including where the site name points — before touching it.
pub fn fetch_web_image(raw: &str) -> Result<Vec<u8>, MediaError> {
    #[cfg(target_family = "wasm")]
    {
        let _ = raw;
        Err(MediaError::Failed("Web images can't load here".to_string()))
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use std::time::Duration;
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(20))
            .timeout(Duration::from_secs(60))
            .redirects(0) // we check each hop ourselves
            .resolver(public_addresses)
            .build();
        let mut url = check_web_url(raw)?;
        for _ in 0..=5 {
            let host = url.host_str().expect("checked above").to_string();
            let port = url.port_or_known_default().unwrap_or(443);
            refuse_if_local(&host, port)?;
            let request = agent
                .get(url.as_str())
                .set(
                    "Accept",
                    "image/png, image/jpeg, image/gif, image/webp, image/svg+xml, image/bmp",
                )
                .set("User-Agent", "Dragent");
            // With redirects off, the client hands one back as a success.
            let answer = match request.call() {
                Ok(response) if response.status() >= 300 => {
                    Err(ureq::Error::Status(response.status(), response))
                }
                answer => answer,
            };
            match answer {
                Ok(response) => {
                    let mut data = Vec::new();
                    response
                        .into_reader()
                        .take(MAX_IMAGE_BYTES + 1)
                        .read_to_end(&mut data)
                        .map_err(|_| {
                            MediaError::Failed("The image could not be downloaded".into())
                        })?;
                    if data.len() as u64 > MAX_IMAGE_BYTES {
                        return Err(too_big());
                    }
                    return Ok(data);
                }
                Err(ureq::Error::Status(code, response)) if (300..400).contains(&code) => {
                    let location = response
                        .header("Location")
                        .ok_or_else(|| {
                            MediaError::Failed("The image could not be downloaded".into())
                        })?
                        .to_string();
                    url = url
                        .join(&location)
                        .map_err(|_| MediaError::Blocked("That address is not valid".into()))?;
                    // Re-checked at the top of the loop before any request.
                    if url.scheme() != "http" && url.scheme() != "https" {
                        return Err(MediaError::Blocked(
                            "Only web addresses can be shown".to_string(),
                        ));
                    }
                    continue;
                }
                Err(ureq::Error::Status(code, _)) => {
                    return Err(MediaError::Failed(format!(
                        "The image could not be loaded ({code})"
                    )));
                }
                Err(_) => {
                    return Err(MediaError::Failed(
                        "The image could not be downloaded".to_string(),
                    ));
                }
            }
        }
        Err(MediaError::Blocked(
            "That address redirects too many times".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut img = image::RgbaImage::new(width.max(1), height.max(1));
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([200, 40, 40, 255]);
        }
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn relative_path_resolves_against_base() {
        let src = ImageSource::local_in("/work/project", "shots/a.png");
        assert_eq!(
            src.resolved_path(),
            Some(PathBuf::from("/work/project/shots/a.png"))
        );
        let abs = ImageSource::local_in("/work/project", "/elsewhere/a.png");
        assert_eq!(abs.resolved_path(), Some(PathBuf::from("/elsewhere/a.png")));
        let bare = ImageSource::local("shots/a.png");
        assert_eq!(bare.resolved_path(), Some(PathBuf::from("shots/a.png")));
    }

    #[test]
    fn missing_and_non_image_files_are_named() {
        let missing = ImageSource::local("/definitely/not/here.png");
        assert!(matches!(
            missing.load_bytes_blocking(),
            Err(MediaError::Missing(_))
        ));
        let dir = std::env::temp_dir();
        let src = ImageSource::local_in(dir, "chat-media-nope.png");
        assert!(matches!(
            src.probe_dimensions_blocking(),
            Err(MediaError::Missing(_))
        ));
    }

    #[test]
    fn rejects_text_and_accepts_real_png() {
        assert!(validate_image_bytes(b"hello, not an image").is_err());
        let png = png_bytes(4, 3);
        let (kind, dims) = validate_image_bytes(&png).unwrap();
        assert_eq!(kind, ImageKind::Png);
        assert_eq!(dims, (4, 3));
        let src = ImageSource::bytes(png);
        assert_eq!(src.probe_dimensions_blocking().unwrap(), (4, 3));
    }

    #[test]
    fn rejects_oversized_bytes_and_huge_dimensions() {
        let mut big = png_bytes(2, 2);
        big.resize(MAX_IMAGE_BYTES as usize + 1, 0);
        assert!(matches!(
            validate_image_bytes(&big),
            Err(MediaError::TooBig(_))
        ));
        // A PNG header claiming enormous size is refused from the header.
        let mut head = png_bytes(2, 2);
        head[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        head[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        assert!(matches!(dimensions_of(&head), Err(MediaError::TooBig(_))));
    }

    #[test]
    fn svg_size_comes_from_tag_or_viewbox() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="480"></svg>"#;
        assert_eq!(dimensions_of(svg).unwrap(), (640, 480));
        let boxed = br#"<svg viewBox="0 0 300 150"></svg>"#;
        assert_eq!(dimensions_of(boxed).unwrap(), (300, 150));
        assert_eq!(sniff_kind(svg), Some(ImageKind::Svg));
    }

    #[test]
    fn local_network_addresses_are_refused() {
        for bad in [
            "http://localhost/x.png",
            "http://127.0.0.1/x.png",
            "http://10.0.0.5/x.png",
            "http://192.168.1.20/x.png",
            "http://172.16.0.9/x.png",
            "http://[::1]/x.png",
            "http://printer.local/x.png",
            "http://0.0.0.0/x.png",
            "file:///etc/passwd",
            "ftp://example.com/x.png",
            "http://user:pass@example.com/x.png",
            "not a url",
        ] {
            assert!(check_web_url(bad).is_err(), "should refuse {bad}");
        }
        for good in [
            "https://example.com/x.png",
            "http://cdn.example.org/a/b.jpg?w=800",
            "https://8.8.8.8/x.png",
        ] {
            assert!(check_web_url(good).is_ok(), "should allow {good}");
        }
    }

    #[test]
    fn local_ips_cover_v4_and_v6_ranges() {
        for s in [
            "127.0.0.1",
            "10.1.2.3",
            "172.31.0.1",
            "192.168.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_local_ip(s.parse().unwrap()), "{s} is local");
        }
        for s in [
            "8.8.8.8",
            "93.184.216.34",
            "100.128.0.1",
            "2606:4700:4700::1111",
        ] {
            assert!(!is_local_ip(s.parse().unwrap()), "{s} is public");
        }
    }

    #[test]
    fn bmp_is_validated_and_reencoded_as_png() {
        // 2x1, 24bpp, bottom-up (one padded row: BGR BGR pad pad).
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&[0u8; 8]); // file size + reserved
        bmp.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
        bmp.extend_from_slice(&40u32.to_le_bytes()); // info header size
        bmp.extend_from_slice(&2i32.to_le_bytes());
        bmp.extend_from_slice(&1i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 24]); // rest of info header + padding to offset
        bmp.resize(54, 0);
        bmp.extend_from_slice(&[10, 20, 30, 40, 50, 60, 0, 0]); // BGR pixels + row padding
        assert_eq!(validate_image_bytes(&bmp).unwrap().0, ImageKind::Bmp);
        let src = ImageSource::bytes(bmp);
        let png = src.load_bytes_blocking().unwrap();
        assert_eq!(sniff_kind(&png), Some(ImageKind::Png));
        assert_eq!(dimensions_of(&png).unwrap(), (2, 1));
    }

    #[test]
    fn extensions_match_accepted_types() {
        assert!(accepted_extension(Path::new("a.PNG")));
        assert!(accepted_extension(Path::new("a.jpeg")));
        assert!(!accepted_extension(Path::new("a.txt")));
        assert!(!accepted_extension(Path::new("noext")));
    }

    #[test]
    fn web_source_names_site_and_file() {
        let src = ImageSource::web("https://cdn.example.com/img/cat.png?w=2");
        assert_eq!(src.web_site().as_deref(), Some("cdn.example.com"));
        assert_eq!(src.display_name(), "cat.png");
        assert!(ImageSource::local("/a/b/shot.jpg").display_name() == "shot.jpg");
    }

    #[test]
    fn an_svg_with_a_declaration_first_has_a_size() {
        let svg = br#"<?xml version="1.0"?><!-- a > b --><svg stroke-width="2" width="30" height="20"></svg>"#;
        assert_eq!(dimensions_of(svg), Ok((30, 20)));
        assert!(dimensions_of(b"<?xml version=\"1.0\"?><svg").is_err());
    }

    #[test]
    fn a_site_is_reached_only_at_the_addresses_that_were_checked() {
        assert!(public_addresses("127.0.0.1:80").is_err());
        assert!(public_addresses("[::ffff:10.0.0.1]:80").is_err());
        assert!(public_addresses("[64:ff9b::a00:1]:80").is_err());
        assert!(public_addresses("0.0.0.0:80").is_err());
        assert_eq!(public_addresses("1.1.1.1:443").unwrap().len(), 1);
    }

    #[test]
    fn network_shares_and_folders_are_not_opened() {
        let share = ImageSource::local("//server/share/a.png");
        assert!(matches!(share.load_bytes_blocking(), Err(MediaError::Blocked(_))));
        let folder = ImageSource::local(std::env::temp_dir());
        assert!(matches!(folder.load_bytes_blocking(), Err(MediaError::Missing(_))));
    }

    #[test]
    fn a_redirect_is_checked_like_the_first_address() {
        let here = url::Url::parse("https://example.com/a.png").unwrap();
        for location in ["http://127.0.0.1/a.png", "http://192.168.1.1/", "http://localhost:3000/x"] {
            let next = here.join(location).unwrap();
            let host = next.host_str().unwrap();
            let port = next.port_or_known_default().unwrap();
            assert!(refuse_if_local(host, port).is_err(), "{location}");
        }
        assert!(here.join("//cdn.example.com/b.png").is_ok());
    }

    /// Real sites: `cargo test -p dragent a_real_picture -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_picture_downloads() {
        let direct = "https://www.rust-lang.org/logos/rust-logo-32x32.png";
        let moved = "http://github.com/github.png";
        for url in [direct, moved] {
            let data = fetch_web_image(url).unwrap_or_else(|e| panic!("{url}: {e}"));
            println!("{url}: {:?}", validate_image_bytes(&data).unwrap());
        }
    }
}
