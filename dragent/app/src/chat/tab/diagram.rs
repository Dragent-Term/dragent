//! A diagram of a reply by itself, in the picture viewer: to be looked at
//! large, moved around in, saved.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use dragent_viewer::terminal::render::markdown_picture::diagram_png;
use warpui::ViewContext;

use super::picture_host::PictureHost as _;
use super::view::{in_background, ChatTabView};

/// Draw it into a file, once for each diagram.
fn drawn(code: &str, dark: bool) -> Result<PathBuf, String> {
    let mut hasher = DefaultHasher::new();
    (code, dark).hash(&mut hasher);
    let folder = std::env::temp_dir().join("dragent-diagrams");
    let path = folder.join(format!("diagram-{:016x}.png", hasher.finish()));
    if !path.is_file() {
        let png = diagram_png(code, dark)?;
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        std::fs::write(&path, png).map_err(|error| error.to_string())?;
    }
    Ok(path)
}

impl ChatTabView {
    pub(super) fn open_diagram(&mut self, code: String, ctx: &mut ViewContext<Self>) {
        let dark = self.theme.is_dark;
        in_background(
            ctx,
            move || drawn(&code, dark),
            |view, path, ctx| match path {
                Ok(path) => {
                    view.pictures.view(vec![path], 0, &view.tell);
                    // The viewer's keys come here, not to the message box.
                    ctx.focus_self();
                    view.picture_changed(ctx);
                }
                Err(why) => {
                    log::warn!("[chat] a diagram couldn't be drawn by itself: {why}");
                    let words = crate::i18n::translate(
                        "chat.diagram.failed",
                        "This diagram couldn’t be opened.",
                    );
                    view.say(words, ctx);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_diagram_becomes_a_picture_file() {
        let path = super::drawn("flowchart TD\n  Ask[Ask] --> Answer[Answer]", true).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"\x89PNG"));
        std::fs::remove_file(path).unwrap();
        assert!(super::drawn("not a diagram at all {", true).is_err());
    }
}
