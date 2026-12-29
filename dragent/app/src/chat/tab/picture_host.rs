//! What a screen with pictures does about its viewer, its videos and its
//! audio. The chat's tab and a terminal with an agent's blocks do the same.

use std::path::{Path, PathBuf};

use warpui::fonts::FamilyId;
use warpui::{View, ViewContext, ViewHandle};
use warpui_core::clipboard::ClipboardContent;

use super::acts::{MediaAct, Tell};
use super::pictures::{web_address, PictureBook, ViewerAsk};
use crate::chat::media::{self, ViewerAction, ViewerNotice};
use crate::theme::{type_scale, Theme};
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};

pub trait PictureHost: View + Sized {
    fn book(&mut self) -> &mut PictureBook;
    /// Where the pictures' own news goes.
    fn queue(&self) -> Tell;
    /// Where a pin's note is written while a picture is marked up.
    fn pin_note(&self) -> Option<ViewHandle<InputEditor>>;
    /// Draw the viewer again: it covers the window, not this view.
    fn picture_changed(&mut self, ctx: &mut ViewContext<Self>);
    /// A tile has another size or another button.
    fn tiles_changed(&mut self, ctx: &mut ViewContext<Self>);
    /// The keyboard goes back to what is written.
    fn back_to_writing(&mut self, ctx: &mut ViewContext<Self>);
    /// Put a marked picture in the message, with what was noted on it.
    fn add_to_message(&mut self, file: PathBuf, words: String, ctx: &mut ViewContext<Self>);
    fn open_web_page(&mut self, url: String, ctx: &mut ViewContext<Self>);

    fn viewer_act(&mut self, action: ViewerAction, ctx: &mut ViewContext<Self>) {
        let (viewport, tell) = (viewport(ctx), self.queue());
        let was = self.book().editing_pin();
        if let Some(ask) = self.book().act(&action, viewport, &tell) {
            self.viewer_ask(ask, ctx);
        }
        let now = self.book().editing_pin();
        if now.is_some() && now != was {
            // Each pin has a note of its own.
            if let Some(field) = self.pin_note() {
                field.update(ctx, |field, ctx| field.set_text("", ctx));
                ctx.focus(&field);
            }
        } else if was.is_some() && now.is_none() && self.book().viewing() {
            ctx.focus_self();
        }
        self.picture_changed(ctx);
    }

    fn viewer_ask(&mut self, ask: ViewerAsk, ctx: &mut ViewContext<Self>) {
        match ask {
            ViewerAsk::Closed => self.back_to_writing(ctx),
            ViewerAsk::AddMarked(path) => self.add_marked(&path, ctx),
            ViewerAsk::Open(path) => self.open_picture_file(&path, ctx),
            ViewerAsk::CopyPath(path) => {
                if let Some(text) = media::copy_path_text(&self.book().source(&path)) {
                    ctx.clipboard().write(ClipboardContent::plain_text(text));
                    let said = crate::i18n::translate_static("chat.tab.path-copied", "Path copied");
                    self.book().say(ViewerNotice::info(said));
                }
            }
            ViewerAsk::Copy(path) => {
                let source = self.book().source(&path);
                in_background(
                    ctx,
                    move || media::prepare_clipboard_image(&source),
                    |view: &mut Self, content, ctx| {
                        let notice = match content {
                            Ok(content) => {
                                ctx.clipboard().write(content);
                                ViewerNotice::info(crate::i18n::translate_static(
                                    "chat.tab.image-copied",
                                    "Image copied",
                                ))
                            }
                            Err(why) => ViewerNotice::error(why),
                        };
                        view.book().say(notice);
                        view.picture_changed(ctx);
                    },
                );
            }
            ViewerAsk::Save(path) => {
                let source = self.book().source(&path);
                let config = warpui_core::platform::SaveFilePickerConfiguration::new()
                    .with_default_filename(source.display_name());
                ctx.open_save_file_picker(
                    move |chosen, _, ctx| {
                        let Some(chosen) = chosen else { return };
                        in_background(
                            ctx,
                            move || media::save_image_copy(&source, Path::new(&chosen)),
                            |view: &mut Self, saved, ctx| {
                                view.book().say(match saved {
                                    Ok(()) => ViewerNotice::info(crate::i18n::translate_static(
                                        "chat.tab.image-saved",
                                        "Image saved",
                                    )),
                                    Err(why) => ViewerNotice::error(why),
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

    /// The marked picture goes into the message box, with the pins' notes.
    /// A noted frame goes with "At 0:12 in clip.mp4:" first, marks or none.
    fn add_marked(&mut self, path: &Path, ctx: &mut ViewContext<Self>) {
        let framed = self.book().frame_marked(path);
        let Some((source, marks, words)) = framed.or_else(|| self.book().marked(path)) else {
            return;
        };
        in_background(
            ctx,
            move || media::compose_marked_png(&source, &marks),
            move |view: &mut Self, written, ctx| {
                match written {
                    Ok(file) => {
                        view.add_to_message(file, words, ctx);
                        view.book().close();
                    }
                    Err(why) => view.book().say(ViewerNotice::error(why)),
                }
                view.picture_changed(ctx);
            },
        );
    }

    fn media_act(&mut self, act: MediaAct, ctx: &mut ViewContext<Self>) {
        let tell = self.queue();
        match act {
            MediaAct::LoadVideo(path) => self.book().load_video(path, &tell),
            MediaAct::VideoLoaded(path, info) => self.book().video_loaded(path, info),
            MediaAct::NoteOnFrame(path) => {
                self.book().view_frame(path, &tell);
                // The viewer's keys come here, not to the message box.
                ctx.focus_self();
            }
            MediaAct::FrameLoaded {
                path,
                at_ms,
                png,
                size,
            } => self.book().frame_loaded(path, at_ms, png, size, &tell),
            MediaAct::LoadAudio(path) => self.book().load_audio(path, &tell),
            MediaAct::AudioLoaded(path, size) => self.book().audio_loaded(path, size),
            MediaAct::ToggleAudio(path) => self.book().toggle_audio(path, &tell),
            MediaAct::AudioEnded(path, played) => self.book().audio_ended(&path, played),
            MediaAct::LookFor(path) => self.book().look_for(path, &tell),
            MediaAct::LookedFor(path, there) => self.book().looked_for(path, there),
            MediaAct::Open(path) => return self.open_picture_file(&path, ctx),
        }
        self.tiles_changed(ctx);
        self.picture_changed(ctx);
    }

    /// In the program the computer opens it with, or on the web.
    fn open_picture_file(&mut self, path: &Path, ctx: &mut ViewContext<Self>) {
        if let Some(url) = web_address(path) {
            self.open_web_page(url.to_string(), ctx);
        } else if let Some(path) = self.book().source(path).resolved_path() {
            ctx.open_file_path(&path);
        }
    }
}

pub fn viewport<V: View>(ctx: &ViewContext<V>) -> (f32, f32) {
    ctx.window_bounds(&ctx.window_id())
        .map_or((1200.0, 800.0), |bounds| (bounds.width(), bounds.height()))
}

/// Do `job` off the interface thread, `then` go on with what it found.
pub fn in_background<V: View, T: Send + 'static>(
    ctx: &mut ViewContext<V>,
    job: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut V, T, &mut ViewContext<V>) + 'static,
) {
    let (sender, found) = async_channel::bounded(1);
    crate::bg::detach(move || {
        let _ = sender.try_send(job());
    });
    ctx.spawn(
        async move { found.recv().await.ok() },
        move |view, found, ctx| {
            if let Some(found) = found {
                then(view, found, ctx);
            }
        },
    );
}

/// The field a pin's note is written in.
pub fn note_field<V: PictureHost>(
    theme: Theme,
    ui: FamilyId,
    ctx: &mut ViewContext<V>,
) -> ViewHandle<InputEditor> {
    let key = format!("chat-pin-note-{:?}", ctx.view_id());
    let field = ctx.add_typed_action_view(move |ctx| {
        InputEditor::new(
            &crate::i18n::translate("chat.media.pin-note", "Write a note…"),
            ui,
            type_scale::body(),
            theme.main_text(),
            theme.disabled_text(),
            theme.accent,
            theme,
            InputMode::Plain { key },
            ctx.focus_handle(),
        )
    });
    ctx.subscribe_to_view(&field, |view: &mut V, _, event, _| {
        if let InputEditorEvent::Changed { text, .. } = event {
            view.book().set_pin_note(text);
        }
    });
    field
}
