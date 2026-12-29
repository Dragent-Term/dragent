//! What goes with a message: attached files and pictures, how a paste becomes
//! one, and where pasted data is kept.

use std::path::{Path, PathBuf};

use uuid::Uuid;
use warpui_core::clipboard::{ClipboardContent, ImageData};

use crate::chat::media;
use crate::workspace::input_editor::chips::KeptChip;
use crate::workspace::project_links::PromptLink;

/// Pasted text longer than this goes with the message as a file.
pub const LARGE_PASTE: usize = 30 * 1024;
/// The longest message the box takes by "paste as it is", in bytes.
pub const LONGEST_MESSAGE: usize = 120_000;
pub const MAX_FILES: usize = 30;

/// What is in the box and not yet sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Draft {
    pub text: String,
    pub files: Vec<PathBuf>,
    /// Issues, pull requests and the like that go with it.
    pub links: Vec<PromptLink>,
    /// Words quoted from a conversation, before the text.
    pub quotes: Vec<String>,
    /// The text as the box shows it, when it has chips; `text` spells them
    /// out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<KeptChip>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.files.is_empty() && self.links.is_empty()
            && self.quotes.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub path: PathBuf,
    /// A picture's size in pixels, once read. `None` shows a file chip.
    pub picture: Option<(u32, u32)>,
    pub folder: bool,
    /// Pasted data still on its way to disk.
    pub writing: bool,
    /// We wrote this file, so removing it here deletes it.
    pub pasted: bool,
}

impl Attachment {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    New,
    Already,
    Full,
}

#[derive(Debug, Default)]
pub struct Attachments {
    items: Vec<Attachment>,
}

impl Attachments {
    pub fn items(&self) -> &[Attachment] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn writing(&self) -> bool {
        self.items.iter().any(|item| item.writing)
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.items.iter().map(|item| item.path.clone()).collect()
    }

    pub fn add(&mut self, path: PathBuf, pasted: bool) -> Added {
        if self.items.iter().any(|item| item.path == path) {
            return Added::Already;
        }
        if self.items.len() >= MAX_FILES {
            return Added::Full;
        }
        self.items.push(Attachment {
            path,
            picture: None,
            folder: false,
            writing: pasted,
            pasted,
        });
        Added::New
    }

    pub fn get_mut(&mut self, path: &Path) -> Option<&mut Attachment> {
        self.items.iter_mut().find(|item| item.path == path)
    }

    pub fn remove(&mut self, path: &Path) -> Option<Attachment> {
        let at = self.items.iter().position(|item| item.path == path)?;
        Some(self.items.remove(at))
    }

    /// Files in `folder` are ones we wrote.
    pub fn own_those_in(&mut self, folder: &Path) {
        for item in &mut self.items {
            item.pasted |= item.path.starts_with(folder);
        }
    }

    pub fn take(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.items)
            .into_iter()
            .map(|item| item.path)
            .collect()
    }
}

/// What a paste into the message box should do.
#[derive(Clone, Debug)]
pub enum Pasted {
    Files(Vec<PathBuf>),
    Pictures(Vec<ImageData>),
    Large(String),
    /// Ordinary text: the text field handles it.
    Text,
}

/// `paths_are_files`: false where the clipboard's paths are only parsed from
/// text the person copied.
pub fn classify(content: &ClipboardContent, paths_are_files: bool) -> Pasted {
    let text = content.plain_text.trim();
    if paths_are_files {
        let files: Vec<PathBuf> = content
            .paths
            .iter()
            .flatten()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect();
        if !files.is_empty() {
            return Pasted::Files(files);
        }
    }
    // A copied picture may bring its web address as text; real text wins.
    let only_address = text.starts_with("http") && !text.contains(char::is_whitespace);
    if let Some(images) = content.images.as_ref().filter(|images| !images.is_empty()) {
        if text.is_empty() || only_address {
            return Pasted::Pictures(images.clone());
        }
    }
    if content.plain_text.len() > LARGE_PASTE {
        return Pasted::Large(content.plain_text.clone());
    }
    Pasted::Text
}

/// The byte range of `after` that one edit put there.
pub fn inserted(before: &str, after: &str) -> std::ops::Range<usize> {
    let start: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let tail: usize = before[start..]
        .chars()
        .rev()
        .zip(after[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    start..after.len() - tail
}

fn picture_extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/heic" | "image/heif" => "heic",
        _ => "png",
    }
}

pub fn picture_name(image: &ImageData) -> String {
    image
        .filename
        .as_deref()
        .and_then(|name| Path::new(name).file_name())
        .and_then(|name| name.to_str())
        .filter(|name| media::accepted_extension(Path::new(name)))
        .map(str::to_string)
        .unwrap_or_else(|| format!("picture.{}", picture_extension(&image.mime_type)))
}

/// The app's own folder for pasted data.
pub fn paste_dir() -> PathBuf {
    dragent_paths::home().join("chat-pastes")
}

/// Where a paste called `name` will be written. Each gets its own folder, so
/// names never collide and stay readable.
pub fn new_paste_path(name: &str) -> PathBuf {
    paste_dir().join(Uuid::new_v4().to_string()).join(name)
}

/// Write pasted data only the person can read. Call off the interface thread.
pub fn write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let folder = path.parent().ok_or("no folder for the pasted file")?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder).map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    file.write_all(data).map_err(|e| e.to_string())
}

/// Delete a pasted file and its own folder. Call off the interface thread.
pub fn delete_paste(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(folder) = path.parent() {
        let _ = std::fs::remove_dir(folder);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Looked {
    /// Set when it can be shown as a picture; not for one too big or broken.
    pub picture: Option<(u32, u32)>,
    pub folder: bool,
}

/// What an attached path is. Call off the interface thread.
pub fn look(path: &Path) -> Looked {
    let Ok(meta) = std::fs::metadata(path) else {
        return Looked::default();
    };
    Looked {
        folder: meta.is_dir(),
        picture: (meta.is_file() && meta.len() <= media::MAX_IMAGE_BYTES)
            .then(|| picture_size(path))
            .flatten(),
    }
}

fn picture_size(path: &Path) -> Option<(u32, u32)> {
    if !media::accepted_extension(path) {
        return None;
    }
    let (width, height) = media::dimensions_of(&std::fs::read(path).ok()?).ok()?;
    (u64::from(width) * u64::from(height) <= media::source::MAX_IMAGE_PIXELS)
        .then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clipboard(text: &str) -> ClipboardContent {
        ClipboardContent::plain_text(text.to_string())
    }

    #[test]
    fn only_a_very_large_paste_becomes_a_file() {
        let small = "a".repeat(LARGE_PASTE);
        assert!(matches!(classify(&clipboard(&small), true), Pasted::Text));
        let large = "a".repeat(LARGE_PASTE + 1);
        assert!(matches!(classify(&clipboard(&large), true), Pasted::Large(t) if t == large));
    }

    #[test]
    fn files_and_pictures_win_over_their_text() {
        let mut content = clipboard("shot.png");
        content.paths = Some(vec!["/tmp/shot.png".into()]);
        assert!(matches!(classify(&content, true), Pasted::Files(f) if f.len() == 1));
        assert!(matches!(classify(&content, false), Pasted::Text));

        let mut content = clipboard("https://example.com/a.png");
        content.images = Some(vec![ImageData {
            data: vec![1],
            mime_type: "image/png".into(),
            filename: None,
        }]);
        assert!(matches!(classify(&content, true), Pasted::Pictures(p) if p.len() == 1));
        content.plain_text = "some copied words".into();
        assert!(matches!(classify(&content, true), Pasted::Text));
    }

    #[test]
    fn finds_what_one_edit_inserted() {
        assert_eq!(inserted("ab", "aXXb"), 1..3);
        assert_eq!(inserted("", "abc"), 0..3);
        assert_eq!(inserted("aa", "aaaa"), 2..4);
        assert_eq!(inserted("é!", "éñ!"), 2..4);
    }

    #[test]
    fn pasted_data_is_private() {
        let path = new_paste_path("pasted-text.txt");
        write_private(&path, b"hello").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }
        delete_paste(&path);
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn a_file_is_attached_once_and_not_without_end() {
        let mut files = Attachments::default();
        assert_eq!(files.add("/a".into(), false), Added::New);
        assert_eq!(files.add("/a".into(), false), Added::Already);
        for n in 1..MAX_FILES {
            assert_eq!(files.add(format!("/{n}").into(), false), Added::New);
        }
        assert_eq!(files.add("/more".into(), false), Added::Full);
        assert_eq!(files.paths().len(), MAX_FILES);
    }
}
