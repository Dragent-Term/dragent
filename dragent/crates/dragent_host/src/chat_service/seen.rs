//! Pictures an agent's tools left as files. An agent that runs the `dragent`
//! command, or that passes on only a tool's words, tells where the picture
//! is; the chat shows it all the same.

use std::path::{Path, PathBuf};

/// How a tool's words name a picture it saved: the page in the browser, a
/// page drawn out of sight, a window.
const NAMES: [&str; 3] = [crate::chat::SCREENSHOT_SAVED, "Picture: ", "Screenshot: "];
const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// A step shows no more than this many.
const MOST: usize = 4;

/// The picture files `output` names, in order.
pub(super) fn named_in(output: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for line in output.lines().map(str::trim) {
        let Some(named) = NAMES.iter().find_map(|name| line.strip_prefix(name)) else {
            continue;
        };
        // "… (2× pixels: …)" follows a window's picture.
        let end = named.to_ascii_lowercase().find(".png").map(|at| at + 4);
        let Some(path) = end.map(|end| PathBuf::from(&named[..end])) else {
            continue;
        };
        if path.is_absolute() && !found.contains(&path) && found.len() < MOST {
            found.push(path);
        }
    }
    found
}

/// Copy `picture` into the chat's own folder: the file itself is temporary,
/// or the agent's to write over.
pub(super) fn keep(picture: &Path, folder: &Path) -> std::io::Result<PathBuf> {
    use std::io::Read;
    let file = std::fs::File::open(picture)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("it isn't a file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(std::io::Error::other("it isn't a picture, or it is too big"));
    }
    super::store::private_dir(folder)?;
    let path = folder.join(format!("{}.png", uuid::Uuid::new_v4()));
    super::store::write_private(&path, &bytes)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_found_in_a_tools_words() {
        let words = "Saved a screenshot of the page to /tmp/my page.png\n\
                     Screenshot: /tmp/w.png (2× pixels: divide pixel positions by 2 for x/y)\n\
                     Picture: /tmp/p.PNG\nPicture: relative.png\nScreenshot: not taken (no access)\n\
                     see /tmp/other.png\nPicture: /tmp/p.PNG";
        let found = named_in(words);
        assert_eq!(found, ["/tmp/my page.png", "/tmp/w.png", "/tmp/p.PNG"].map(PathBuf::from));
    }

    #[test]
    fn only_a_picture_is_kept() {
        let folder = std::env::temp_dir().join(format!("seen-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (picture, words) = (folder.join("a.png"), folder.join("b.png"));
        std::fs::write(&picture, b"\x89PNG\r\n\x1a\nrest").unwrap();
        std::fs::write(&words, b"secret").unwrap();
        let kept = keep(&picture, &folder.join("images")).unwrap();
        assert_eq!(std::fs::read(kept).unwrap(), std::fs::read(&picture).unwrap());
        assert!(keep(&words, &folder.join("images")).is_err());
        let _ = std::fs::remove_dir_all(folder);
    }
}
