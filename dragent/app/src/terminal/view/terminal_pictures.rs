//! The pictures attached to a terminal's message, seen over the whole window
//! with the viewer its agent's pictures open in.

use std::path::Path;

use warpui::elements::Element;
use warpui::ViewContext;

use super::TerminalView;
use crate::chat::tab::picture_host::PictureHost;

impl TerminalView {
    /// Open the attached picture `index`, counting pictures only.
    pub(crate) fn open_pictures(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let attached = self.pending_attachments.iter().filter_map(|attached| attached.image_path());
        let all: Vec<_> = attached.map(Path::to_path_buf).collect();
        if !all.is_empty() {
            self.view_pictures(all, index, ctx);
        }
    }

    /// The open picture, over a window of `viewport` size.
    pub(crate) fn render_pictures(&self, viewport: (f32, f32)) -> Option<Box<dyn Element>> {
        let ui = crate::fonts::ui_role(self.mono_family);
        let (show, note) = (&self.agent_show, self.pin_note());
        show.book.render_viewer(viewport, &self.theme, ui, &show.tell, note.as_ref())
    }

    pub(crate) fn shows_pictures(&self) -> bool {
        self.agent_show.book.viewing()
    }

    pub(crate) fn close_pictures(&mut self, ctx: &mut ViewContext<Self>) {
        self.agent_show.book.close();
        self.picture_changed(ctx);
    }
}
