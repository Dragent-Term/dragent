//! What the picture viewer over the chat asks for.

use std::path::Path;

use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::pictures::{web_address, ViewerAsk};
use super::view::{in_background, ChatTabEvent, ChatTabView};
use crate::chat::media::{self, ViewerNotice};

fn problem(why: String) -> ViewerNotice {
    ViewerNotice {
        text: why,
        is_error: true,
    }
}

impl ChatTabView {
    pub(super) fn picture_changed(&mut self, ctx: &mut ViewContext<Self>) {
        if self.active {
            ctx.notify();
        }
        ctx.emit(ChatTabEvent::ViewerChanged);
    }

    pub(super) fn viewport(&self, ctx: &ViewContext<Self>) -> (f32, f32) {
        ctx.window_bounds(&ctx.window_id())
            .map_or((1200.0, 800.0), |bounds| (bounds.width(), bounds.height()))
    }

    pub(super) fn viewer_ask(&mut self, ask: ViewerAsk, ctx: &mut ViewContext<Self>) {
        match ask {
            ViewerAsk::Closed => self.focus_box(ctx),
            ViewerAsk::AddMarked(path) => self.add_marked(&path, ctx),
            ViewerAsk::Open(path) => {
                if let Some(url) = web_address(&path) {
                    return ctx.emit(ChatTabEvent::OpenLink(url.to_string()));
                }
                if let Some(path) = self.pictures.source(&path).resolved_path() {
                    ctx.open_file_path(&path);
                }
            }
            ViewerAsk::CopyPath(path) => {
                if let Some(text) = media::copy_path_text(&self.pictures.source(&path)) {
                    ctx.clipboard().write(ClipboardContent::plain_text(text));
                    self.pictures.say(ViewerNotice::info(crate::i18n::translate_static("chat.tab.path-copied", "Path copied")));
                }
            }
            ViewerAsk::Copy(path) => {
                let source = self.pictures.source(&path);
                in_background(
                    ctx,
                    move || media::prepare_clipboard_image(&source),
                    |view, content, ctx| {
                        let notice = match content {
                            Ok(content) => {
                                ctx.clipboard().write(content);
                                ViewerNotice::info(crate::i18n::translate_static("chat.tab.image-copied", "Image copied"))
                            }
                            Err(why) => problem(why),
                        };
                        view.pictures.say(notice);
                        view.picture_changed(ctx);
                    },
                );
            }
            ViewerAsk::Save(path) => {
                let source = self.pictures.source(&path);
                let config = warpui_core::platform::SaveFilePickerConfiguration::new()
                    .with_default_filename(source.display_name());
                ctx.open_save_file_picker(
                    move |chosen, _, ctx| {
                        let Some(chosen) = chosen else { return };
                        in_background(
                            ctx,
                            move || media::save_image_copy(&source, Path::new(&chosen)),
                            |view: &mut Self, saved, ctx| {
                                view.pictures.say(match saved {
                                    Ok(()) => ViewerNotice::info(crate::i18n::translate_static("chat.tab.image-saved", "Image saved")),
                                    Err(why) => problem(why),
                                });
                                view.picture_changed(ctx);
                            },
                        );
                    },
                    config,
                );
            }
        }
    }
}
