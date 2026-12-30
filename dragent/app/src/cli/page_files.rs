//! A page has to hold everything it shows. The files of this computer that it
//! names (pictures, fonts, sounds, stylesheets, scripts) are put into it.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine as _;
use regex::{Captures, Regex};

/// A picture larger than this is made smaller: the whole page has 2 MB.
const LARGE_PICTURE: usize = 200 * 1024;
const WIDEST: u32 = 1_400;
const LARGEST_FILE: u64 = 40 * 1024 * 1024;

static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<script\b([^>]*?)\ssrc\s*=\s*(?:"([^"]*)"|'([^']*)')([^>]*)>\s*</script\s*>"#).expect("valid")
});
static SHEET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<link\b[^>]*>").expect("valid"));
static HREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)\shref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("valid"));
static MEDIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(<(?:img|video|audio|source)\b[^>]*?\s)(src|poster)(\s*=\s*)(?:"([^"]*)"|'([^']*)')"#).expect("valid")
});
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)url\(\s*(?:"([^"]*)"|'([^']*)'|([^)"'\s]+))\s*\)"#).expect("valid"));

fn first<'a>(found: &Captures<'a>, groups: &[usize]) -> &'a str {
    groups.iter().find_map(|at| found.get(*at)).map_or("", |found| found.as_str())
}

/// The file `name` means, seen from `folder`. None for an address, data, or a
/// place in the page itself.
fn local(name: &str, folder: &Path) -> Option<PathBuf> {
    let name = name.trim();
    let name = match name.strip_prefix("file://") {
        Some(path) => path,
        None if name.starts_with("//") || name.starts_with('#') || name.is_empty() => return None,
        // `C:\…` is a file, `https:` and `data:` are not.
        None if name.split_once(':').is_some_and(|(scheme, _)| scheme.len() > 1 && !scheme.contains(['/', '\\'])) => return None,
        None => name,
    };
    // Written by a script while it runs.
    if name.contains(['{', '$', '<']) {
        return None;
    }
    let whole = folder.join(name);
    if whole.is_file() {
        return Some(whole);
    }
    let name = name.split(['?', '#']).next().unwrap_or(name).replace("%20", " ");
    Some(folder.join(name))
}

fn kind(path: &Path) -> Option<&'static str> {
    let ending = path.extension()?.to_string_lossy().to_lowercase();
    Some(match ending.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => return None,
    })
}

/// A large picture as large as a page needs it. None: leave it as it is.
fn smaller(bytes: &[u8], kind: &str) -> Option<(Vec<u8>, &'static str)> {
    if bytes.len() <= LARGE_PICTURE || !matches!(kind, "image/png" | "image/jpeg" | "image/webp") {
        return None;
    }
    let mut picture = image::load_from_memory(bytes).ok()?;
    if picture.width() > WIDEST || picture.height() > WIDEST * 2 {
        picture = picture.resize(WIDEST, WIDEST * 2, image::imageops::FilterType::Triangle);
    }
    let see_through = picture.color().has_alpha() && picture.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255);
    let mut out = Vec::new();
    let kind = if see_through {
        picture.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        "image/png"
    } else {
        let jpeg = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
        picture.to_rgb8().write_with_encoder(jpeg).ok()?;
        "image/jpeg"
    };
    (out.len() < bytes.len()).then_some((out, kind))
}

#[derive(Default)]
struct Packer {
    missing: Vec<String>,
}

impl Packer {
    fn bytes(&mut self, name: &str, path: &Path) -> Option<Vec<u8>> {
        let small = std::fs::metadata(path).is_ok_and(|about| about.is_file() && about.len() <= LARGEST_FILE);
        let read = small.then(|| std::fs::read(path).ok()).flatten();
        if read.is_none() && !self.missing.iter().any(|held| held == name) {
            self.missing.push(name.to_string());
        }
        read
    }

    fn text(&mut self, name: &str, path: &Path) -> Option<String> {
        self.bytes(name, path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The file `name` as an address that holds it.
    fn data(&mut self, name: &str, folder: &Path) -> Option<String> {
        let path = local(name, folder)?;
        let kind = kind(&path)?;
        let bytes = self.bytes(name, &path)?;
        let (bytes, kind) = smaller(&bytes, kind).unwrap_or((bytes, kind));
        Some(format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
    }

    fn style(&mut self, css: &str, folder: &Path) -> String {
        let swap = |found: &Captures<'_>| match self.data(first(found, &[1, 2, 3]), folder) {
            Some(data) => format!("url(\"{data}\")"),
            None => found[0].to_string(),
        };
        URL.replace_all(css, swap).into_owned()
    }
}

/// `html` with the files it names in it; names are seen from `folder`. An
/// error lists those that aren't there.
pub fn pack(html: &str, folder: &Path) -> Result<String, Vec<String>> {
    let mut packer = Packer::default();
    // What the page has itself first: nothing is looked for in what is put in.
    let html = MEDIA.replace_all(html, |found: &Captures<'_>| {
        match packer.data(first(found, &[4, 5]), folder) {
            Some(data) => format!("{}{}{}\"{data}\"", &found[1], &found[2], &found[3]),
            None => found[0].to_string(),
        }
    });
    let html = URL.replace_all(&html, |found: &Captures<'_>| {
        match packer.data(first(found, &[1, 2, 3]), folder) {
            // Without quotes: it may be in a style attribute.
            Some(data) => format!("url({data})"),
            None => found[0].to_string(),
        }
    });
    let html = SHEET.replace_all(&html, |found: &Captures<'_>| {
        let tag = &found[0];
        let name = HREF.captures(tag).map(|found| first(&found, &[1, 2]).to_string()).unwrap_or_default();
        let path = local(&name, folder).filter(|_| tag.to_ascii_lowercase().contains("stylesheet"));
        match path.and_then(|path| Some((packer.text(&name, &path)?, path))) {
            Some((css, path)) => {
                let css = packer.style(&css, path.parent().unwrap_or(folder));
                format!("<style>{}</style>", css.replace("</style", "<\\/style"))
            }
            None => tag.to_string(),
        }
    });
    let html = SCRIPT.replace_all(&html, |found: &Captures<'_>| {
        let name = first(found, &[2, 3]);
        match local(name, folder).and_then(|path| packer.text(name, &path)) {
            Some(code) => {
                let code = code.replace("</script", "<\\/script");
                format!("<script{}{}>{code}</script>", &found[1], &found[4])
            }
            None => found[0].to_string(),
        }
    });
    if packer.missing.is_empty() {
        Ok(html.into_owned())
    } else {
        Err(packer.missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_a_page_names_are_put_into_it() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::create_dir(at("css")).unwrap();
        std::fs::write(at("logo.svg"), "<svg/>").unwrap();
        std::fs::write(at("css/font.woff2"), "f").unwrap();
        std::fs::write(at("css/site.css"), "@font-face{src:url('font.woff2')} a{color:red}").unwrap();
        std::fs::write(at("app.js"), "say('</script>')").unwrap();
        let html = format!(
            "<link rel='stylesheet' href='css/site.css'><img alt=x src=\"logo.svg\"><img src='{}'>\
<div style='background:url(logo.svg)'></div><script type=\"module\" src=\"app.js\"></script>",
            at("logo.svg").display()
        );
        let page = pack(&html, folder.path()).unwrap();
        let logo = "data:image/svg+xml;base64,PHN2Zy8+";
        assert_eq!(
            page,
            format!(
                "<style>@font-face{{src:url(\"data:font/woff2;base64,Zg==\")}} a{{color:red}}</style>\
<img alt=x src=\"{logo}\"><img src=\"{logo}\"><div style='background:url({logo})'></div>\
<script type=\"module\">say('<\\/script>')</script>"
            )
        );
    }

    #[test]
    fn addresses_stay_and_what_is_missing_is_named() {
        let html = "<img src=\"https://a.test/x.png\"><img src=\"data:image/png;base64,AA\"><img src=\"${picture}.png\">\
<script src=\"https://a.test/x.js\"></script><a href=\"b.html\">b</a><style>a{fill:url(#shade)}</style>";
        assert_eq!(pack(html, Path::new("/nowhere")).unwrap(), html);
        let gone = pack("<img src=\"no.png\"><img src=\"no.png\"><script src='no.js'></script>", Path::new("/nowhere"));
        assert_eq!(gone.unwrap_err(), ["no.png", "no.js"]);
    }

    #[test]
    fn a_large_picture_is_made_smaller() {
        let mut seed = 7u32;
        let noise = image::RgbImage::from_fn(1_600, 400, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
        });
        let mut png = Vec::new();
        noise.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let (out, kind) = smaller(&png, "image/png").unwrap();
        assert_eq!(kind, "image/jpeg");
        assert_eq!(image::load_from_memory(&out).unwrap().width(), WIDEST);
        assert!(smaller(&png[..100], "image/png").is_none());
    }
}
