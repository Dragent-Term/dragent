//! The picture that goes with a tool's words, for the agent to see.

use base64::Engine;

/// Models read nothing finer than this many pixels a side.
const LONGEST: u32 = 1568;

/// The browser's screenshot that `output` says was saved, as base64 PNG.
pub(crate) fn page_picture(output: &str) -> Option<String> {
    let path = output.lines().find_map(|line| line.strip_prefix(dragent_host::chat::SCREENSHOT_SAVED))?;
    let picture = image::open(path.trim()).ok()?;
    let picture = match picture.width().max(picture.height()) > LONGEST {
        true => picture.thumbnail(LONGEST, LONGEST),
        false => picture,
    };
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(png.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_screenshot_is_read_back_at_a_size_a_model_reads() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a page.png");
        image::RgbaImage::new(3136, 1000).save(&file).unwrap();
        let data = page_picture(&format!("{}{}", dragent_host::chat::SCREENSHOT_SAVED, file.display())).unwrap();
        let png = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
        let shown = image::load_from_memory(&png).unwrap();
        assert_eq!((shown.width(), shown.height()), (1568, 500));
        assert!(page_picture("Went to a page").is_none());
    }
}
