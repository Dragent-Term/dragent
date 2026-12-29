//! The pages of a PDF as pictures, drawn by macOS itself. Elsewhere a PDF
//! opens in the program the computer has for it.

use std::path::Path;

use super::read::Preview;

#[cfg(not(target_os = "macos"))]
pub fn pages(_path: &Path) -> Option<Preview> {
    None
}

#[cfg(target_os = "macos")]
pub fn pages(path: &Path) -> Option<Preview> {
    use super::read::{first_part, Contents};
    use objc2_core_foundation::CFURL;
    use objc2_core_graphics::CGPDFDocument;

    /// More pages than this take long, and a lot of memory.
    const MOST_PAGES: usize = 10;

    let url = CFURL::from_file_path(path)?;
    let document = CGPDFDocument::with_url(Some(&url))?;
    // One with a password opens where the password can be typed.
    if !CGPDFDocument::is_unlocked(Some(&document)) {
        return None;
    }
    let count = CGPDFDocument::number_of_pages(Some(&document));
    let pages: Vec<_> = (1..=count.min(MOST_PAGES))
        .filter_map(|number| {
            let page = CGPDFDocument::page(Some(&document), number)?;
            draw(&page)
        })
        .collect();
    (!pages.is_empty()).then(|| Preview {
        contents: Contents::Pages(pages),
        note: (count > MOST_PAGES).then(first_part),
    })
}

#[cfg(target_os = "macos")]
fn draw(page: &objc2_core_graphics::CGPDFPage) -> Option<super::read::Page> {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGPDFBox, CGPDFPage,
    };

    /// Sharp on a dense screen at the width a page is shown.
    const WIDTH: f64 = 1200.0;
    const TALLEST: f64 = 4000.0;

    let page = Some(page);
    let area = CGPDFPage::box_rect(page, CGPDFBox::CropBox).size;
    let sideways = CGPDFPage::rotation_angle(page).rem_euclid(180) == 90;
    let (wide, high) = if sideways {
        (area.height, area.width)
    } else {
        (area.width, area.height)
    };
    if !(wide >= 1.0 && high >= 1.0) {
        return None;
    }
    let scale = (WIDTH / wide).min(TALLEST / high);
    let width = ((wide * scale) as u32).max(1);
    let height = ((high * scale) as u32).max(1);
    let mut pixels = vec![255u8; width as usize * height as usize * 4];
    let space = CGColorSpace::new_device_rgb()?;
    // SAFETY: `pixels` is `height` rows of `width * 4` bytes, and outlives the
    // context, which is dropped before they are read.
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width as usize,
            height as usize,
            8,
            width as usize * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let on = Some(&*context);
    // The system's own fit never makes a page larger, so that part is ours.
    CGContext::scale_ctm(on, scale, scale);
    let paper = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(wide, high));
    let fit = CGPDFPage::drawing_transform(page, CGPDFBox::CropBox, paper, 0, true);
    CGContext::concat_ctm(on, fit);
    CGContext::draw_pdf_page(on, page);
    drop(context);

    let picture = image::RgbaImage::from_raw(width, height, pixels)?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(picture)
        .into_rgb8()
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(super::read::Page {
        png: std::sync::Arc::new(png.into_inner()),
        size: (width, height),
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::super::read::Contents;

    /// The smallest PDF of one page with a black square in its lower left.
    fn one_page() -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let drawn = "0 0 0 rg 0 0 100 100 re f";
        let objects = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 400]/Contents 4 0 R>>".to_string(),
            format!("<</Length {}>>stream\n{drawn}\nendstream", drawn.len()),
        ];
        let mut places = Vec::new();
        for (at, object) in objects.iter().enumerate() {
            places.push(out.len());
            out.extend(format!("{} 0 obj{object}endobj\n", at + 1).bytes());
        }
        let list = out.len();
        out.extend(b"xref\n0 5\n0000000000 65535 f \n");
        for place in places {
            out.extend(format!("{place:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer<</Size 5/Root 1 0 R>>\nstartxref\n{list}\n%%EOF").bytes());
        out
    }

    #[test]
    fn a_page_is_drawn_whole_on_white_paper() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.pdf");
        std::fs::write(&path, one_page()).unwrap();
        let Contents::Pages(pages) = super::pages(&path).unwrap().contents else {
            panic!()
        };
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].size, (1200, 2400));
        let picture = image::load_from_memory(&pages[0].png).unwrap().into_rgb8();
        assert_eq!(picture.get_pixel(100, 2300).0, [0, 0, 0]);
        assert_eq!(picture.get_pixel(1100, 2300).0, [255; 3]);
        assert_eq!(picture.get_pixel(100, 100).0, [255; 3]);

        std::fs::write(&path, b"not a pdf").unwrap();
        assert_eq!(super::pages(&path), None);
    }
}
