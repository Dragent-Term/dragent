//! The chat's tab as a screen with pictures, videos and audio.

use std::path::PathBuf;

use warpui::{ViewContext, ViewHandle};

use super::acts::Tell;
use super::picture_host::PictureHost;
use super::pictures::PictureBook;
use super::view::{ChatTabEvent, ChatTabView};
use crate::workspace::InputEditor;

impl PictureHost for ChatTabView {
    fn book(&mut self) -> &mut PictureBook {
        &mut self.pictures
    }

    fn queue(&self) -> Tell {
        self.tell.clone()
    }

    fn pin_note(&self) -> Option<ViewHandle<InputEditor>> {
        Some(self.note_field.clone())
    }

    fn picture_changed(&mut self, ctx: &mut ViewContext<Self>) {
        if self.active {
            ctx.notify();
        }
        ctx.emit(ChatTabEvent::ViewerChanged);
    }

    fn tiles_changed(&mut self, _: &mut ViewContext<Self>) {
        self.rows.redraw();
    }

    fn back_to_writing(&mut self, ctx: &mut ViewContext<Self>) {
        self.focus_box(ctx);
    }

    fn add_to_message(&mut self, file: PathBuf, words: String, ctx: &mut ViewContext<Self>) {
        self.message_box.update(ctx, |message_box, ctx| {
            message_box.attach(vec![file], ctx);
            if !words.is_empty() {
                let empty = message_box.draft(ctx).text.trim().is_empty();
                let gap = if empty { "" } else { "\n\n" };
                message_box.insert_text(&format!("{gap}{words}"), ctx);
            }
            message_box.focus(ctx);
        });
    }

    fn open_web_page(&mut self, url: String, ctx: &mut ViewContext<Self>) {
        ctx.emit(ChatTabEvent::OpenLink(url));
    }
}
