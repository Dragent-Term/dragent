//! Pictures made to fit what agents take: a large one becomes a smaller
//! copy, and a HEIC photo a JPEG. The person's own file is never touched.
//! Everything here reads and writes the disk: call off the interface thread.

use std::path::{Path, PathBuf};

use super::draft::{self, Looked};

/// Agents make anything longer smaller themselves, or refuse it.
#[cfg(not(target_family = "wasm"))]
const LONGEST_SIDE: u32 = 2_000;
/// The largest picture that is sent as one, not as a path.
#[cfg(not(target_family = "wasm"))]
const MOST_BYTES: u64 = 3_500_000;
/// Larger than this isn't opened here at all.
#[cfg(not(target_family = "wasm"))]
const MOST_READ: u64 = 120 * 1024 * 1024;
#[cfg(not(target_family = "wasm"))]
const MOST_PIXELS: u64 = 120_000_000;

/// What became of an attached picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fitted {
    AsItIs,
    /// This copy goes instead.
    Made(PathBuf),
    /// It goes as a file the agent opens itself; this is why.
    Said(String),
}

fn ends_in(path: &Path, kinds: &[&str]) -> bool {
    let end = path.extension().and_then(|end| end.to_str());
    end.is_some_and(|end| kinds.iter().any(|kind| end.eq_ignore_ascii_case(kind)))
}

fn is_heic(path: &Path) -> bool {
    ends_in(path, &["heic", "heif"])
}

/// Whether [`fit`] may change it, by its name alone.
pub fn may_change(path: &Path) -> bool {
    !cfg!(target_family = "wasm")
        && (is_heic(path) || ends_in(path, &["png", "jpg", "jpeg", "webp"]))
}

/// Look at what is attached, and make a picture fit.
pub fn look(path: &Path) -> (Looked, Fitted) {
    let fitted = if may_change(path) {
        fit(path)
    } else {
        Fitted::AsItIs
    };
    let shown = match &fitted {
        Fitted::Made(made) => draft::look(made),
        _ => draft::look(path),
    };
    (shown, fitted)
}

#[cfg(target_family = "wasm")]
fn fit(_path: &Path) -> Fitted {
    Fitted::AsItIs
}

#[cfg(not(target_family = "wasm"))]
fn fit(path: &Path) -> Fitted {
    if !path.is_file() {
        return Fitted::AsItIs;
    }
    if is_heic(path) {
        return match jpeg_of(path) {
            // It may be a large one still.
            Some(made) => match fit(&made) {
                Fitted::Made(smaller) => {
                    draft::delete_paste(&made);
                    Fitted::Made(smaller)
                }
                _ => Fitted::Made(made),
            },
            None => Fitted::Said(crate::i18n::translate_fmt(
                "chat.pictures.heic",
                "{name} goes as a file, and the agent may not be able to open it. Save it as JPEG or PNG to be sure.",
                &[("name", &name(path))],
            )),
        };
    }
    match smaller(path) {
        Ok(None) => Fitted::AsItIs,
        Ok(Some(made)) => Fitted::Made(made),
        Err(error) => {
            log::info!("[chat] a picture stays as it is: {error}");
            let large = std::fs::metadata(path).is_ok_and(|meta| meta.len() > MOST_BYTES);
            if !large {
                return Fitted::AsItIs;
            }
            Fitted::Said(crate::i18n::translate_fmt(
                "chat.pictures.too-large",
                "{name} is too large to send as a picture, so it goes as a file the agent can open.",
                &[("name", &name(path))],
            ))
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// A copy of `path` with another ending will be written here.
#[cfg(not(target_family = "wasm"))]
fn copy_of(path: &Path, end: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("picture");
    draft::new_paste_path(&format!("{stem}.{end}"))
}

/// macOS itself reads HEIC, and turns it the right way up.
#[cfg(target_os = "macos")]
fn jpeg_of(path: &Path) -> Option<PathBuf> {
    let made = copy_of(path, "jpg");
    // Makes the private folder, and holds the place for the picture.
    draft::write_private(&made, &[]).ok()?;
    let done = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", "-s", "formatOptions", "88"])
        .arg(path)
        .arg("--out")
        .arg(&made)
        .output();
    let good = done.is_ok_and(|output| output.status.success())
        && std::fs::metadata(&made).is_ok_and(|meta| meta.len() > 0);
    if !good {
        draft::delete_paste(&made);
        return None;
    }
    Some(made)
}

#[cfg(all(not(target_os = "macos"), not(target_family = "wasm")))]
fn jpeg_of(_path: &Path) -> Option<PathBuf> {
    None
}

/// A smaller copy of a picture that is too large, `None` when it isn't.
#[cfg(not(target_family = "wasm"))]
fn smaller(path: &Path) -> Result<Option<PathBuf>, String> {
    use image::{DynamicImage, ImageDecoder as _, ImageReader};
    let bytes = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let reader = || {
        ImageReader::open(path)
            .and_then(|reader| reader.with_guessed_format())
            .map_err(|e| e.to_string())
    };
    let (width, height) = reader()?.into_dimensions().map_err(|e| e.to_string())?;
    let longest = width.max(height);
    if longest <= LONGEST_SIDE && bytes <= MOST_BYTES {
        return Ok(None);
    }
    if bytes > MOST_READ || u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(format!("{width}x{height}, {bytes} bytes"));
    }
    let mut decoder = reader()?.into_decoder().map_err(|e| e.to_string())?;
    let turned = decoder.orientation().map_err(|e| e.to_string())?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    picture.apply_orientation(turned);
    // Sharp edges and see-through parts stay when they fit; a photo doesn't.
    let photo = ends_in(path, &["jpg", "jpeg"]);
    let mut side = longest.min(LONGEST_SIDE);
    for _ in 0..5 {
        let fitted = if picture.width().max(picture.height()) > side {
            picture.resize(side, side, image::imageops::FilterType::CatmullRom)
        } else {
            picture.clone()
        };
        if !photo {
            let mut png = std::io::Cursor::new(Vec::new());
            fitted
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            if png.get_ref().len() as u64 <= MOST_BYTES {
                let made = copy_of(path, "png");
                draft::write_private(&made, png.get_ref())?;
                return Ok(Some(made));
            }
        }
        if photo || !fitted.color().has_alpha() {
            let mut jpeg = Vec::new();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88);
            encoder
                .encode_image(&fitted.to_rgb8())
                .map_err(|e| e.to_string())?;
            if jpeg.len() as u64 <= MOST_BYTES {
                let made = copy_of(path, "jpg");
                draft::write_private(&made, &jpeg)?;
                return Ok(Some(made));
            }
        }
        side = side * 3 / 4;
    }
    Err("it stays too large".into())
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    fn save(folder: &Path, name: &str, width: u32, height: u32) -> PathBuf {
        let path = folder.join(name);
        image::RgbImage::from_pixel(width, height, image::Rgb([200, 40, 40]))
            .save(&path)
            .unwrap();
        path
    }

    #[test]
    fn only_a_large_picture_gets_a_smaller_copy() {
        let home = tempfile::tempdir().unwrap();
        let small = save(home.path(), "small.png", 300, 200);
        assert_eq!(fit(&small), Fitted::AsItIs);
        let large = save(home.path(), "wide shot.png", 5_000, 500);
        let (looked, fitted) = look(&large);
        let Fitted::Made(made) = fitted else {
            panic!("{fitted:?}")
        };
        assert_eq!(looked.picture, Some((2_000, 200)));
        assert_eq!(made.file_name().unwrap(), "wide shot.png");
        assert!(large.exists(), "the person's own file stays");
        assert_eq!(image::image_dimensions(&large).unwrap(), (5_000, 500));
        draft::delete_paste(&made);
    }

    #[test]
    fn what_only_looks_like_a_picture_is_left_alone() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("notes.png");
        std::fs::write(&path, "not a picture").unwrap();
        assert_eq!(look(&path), (Looked::default(), Fitted::AsItIs));
        assert_eq!(fit(&home.path().join("gone.jpg")), Fitted::AsItIs);
        assert!(!may_change(Path::new("/a/moving.gif")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_heic_photo_becomes_a_jpeg() {
        let home = tempfile::tempdir().unwrap();
        let png = save(home.path(), "a.png", 64, 48);
        let heic = home.path().join("photo.HEIC");
        let made = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(&png)
            .arg("--out")
            .arg(&heic)
            .output()
            .unwrap();
        assert!(made.status.success() && heic.exists(), "{made:?}");
        let (looked, fitted) = look(&heic);
        let Fitted::Made(made) = fitted else {
            panic!("{fitted:?}")
        };
        assert_eq!(made.file_name().unwrap(), "photo.jpg");
        assert_eq!(looked.picture, Some((64, 48)));
        draft::delete_paste(&made);

        let broken = home.path().join("broken.heic");
        std::fs::write(&broken, "x").unwrap();
        assert!(matches!(fit(&broken), Fitted::Said(why) if why.contains("broken.heic")));
    }
}
