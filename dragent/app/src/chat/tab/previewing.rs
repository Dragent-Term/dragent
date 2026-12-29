//! What is open over the whole window: a picture, or a look at another file
//! that was attached or sent.

use std::path::PathBuf;
use std::sync::Arc;

use warpui::elements::Element;
use warpui::{AppContext, ViewContext};

use super::acts::Act;
use super::picture_host::{viewport, PictureHost as _};
use super::state::is_image;
use super::view::{in_background, ChatTabEvent, ChatTabView};
use crate::chat::file_preview::read::{self, ending, Contents};
use crate::chat::file_preview::{columns, FilePreview, PreviewAct};
use crate::chat::media::{is_audio_path, ViewerAction};

impl ChatTabView {
    /// Whether a picture or another file is open over the window.
    pub fn viewing_picture(&self) -> bool {
        self.pictures.viewing() || self.preview.is_some()
    }

    /// The open picture or file, this chat's or its side chat's, over a whole
    /// window of `viewport` size.
    pub fn render_viewer(
        &self,
        viewport: (f32, f32),
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        if let Some(side) = self
            .side
            .view
            .as_ref()
            .filter(|_| self.side.open && !self.viewing_picture())
        {
            return side.read(app, |side, app| side.render_viewer(viewport, app));
        }
        if let Some(preview) = &self.preview {
            let tile = is_audio_path(&preview.path).then(|| {
                self.pictures
                    .audio_tile(&preview.path, 420.0, &self.theme, self.ui, &self.tell)
            });
            let tell = self.tell.clone();
            let on = Arc::new(move |act| tell.act(Act::Preview(act)));
            let ui = crate::fonts::chat_role(self.ui);
            return Some(preview.render(viewport, &self.theme, ui, self.mono, tile, &(on as _)));
        }
        self.pictures.render_viewer(
            viewport,
            &self.theme,
            self.ui,
            &self.tell,
            Some(&self.note_field),
        )
    }

    /// A press on an attached or sent file: a look at it when there is
    /// something to show, else it opens where such files open.
    pub(super) fn open_file(&mut self, path: PathBuf, ctx: &mut ViewContext<Self>) {
        let whole = self.folder.join(&path);
        // A guest's files are not on this computer.
        if is_image(&path) || self.is_share_guest() || crate::remote_fs::is_remote(&whole) {
            return self.open_file_at(path, None, ctx);
        }
        self.preview = None;
        if cfg!(target_os = "macos") && ending(&whole) == "pdf" {
            // Its pages take a moment to draw.
            self.preview = Some(FilePreview::new(whole.clone()));
            ctx.focus_self();
            self.picture_changed(ctx);
        }
        let (wide, _) = viewport(ctx);
        let looked_at = whole.clone();
        in_background(
            ctx,
            move || read::read(&looked_at, columns(wide)),
            move |view, shown, ctx| {
                // Put away, or another one asked for, while it was read.
                let waiting = view.preview.as_ref().map(|open| &open.path);
                if cfg!(target_os = "macos") && ending(&whole) == "pdf" && waiting != Some(&whole) {
                    return;
                }
                match shown {
                    Some(shown) => {
                        let mut preview = FilePreview::new(whole);
                        if matches!(shown.contents, Contents::Audio) {
                            view.pictures.load_audio(preview.path.clone(), &view.tell);
                        }
                        preview.landed(shown);
                        view.preview = Some(preview);
                        // Its keys come here, not to the message box.
                        ctx.focus_self();
                    }
                    None => {
                        view.preview = None;
                        view.open_file_at(whole, None, ctx);
                    }
                }
                view.picture_changed(ctx);
            },
        );
    }

    pub(super) fn open_file_at(
        &mut self,
        path: PathBuf,
        line: Option<u32>,
        ctx: &mut ViewContext<Self>,
    ) {
        if is_image(&path) {
            return self.act(
                Act::OpenPicture {
                    all: vec![path],
                    at: 0,
                },
                ctx,
            );
        }
        ctx.emit(ChatTabEvent::OpenFile {
            path: self.folder.join(path),
            line,
            column: None,
        });
    }

    /// What was asked of what is open over the window.
    pub(super) fn viewer_or_preview(&mut self, action: ViewerAction, ctx: &mut ViewContext<Self>) {
        match self.preview {
            None => self.viewer_act(action, ctx),
            Some(_) if action == ViewerAction::Close => self.preview_act(PreviewAct::Close, ctx),
            Some(_) => {}
        }
    }

    pub(super) fn preview_act(&mut self, act: PreviewAct, ctx: &mut ViewContext<Self>) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        self.pictures.stop_audio(&preview.path);
        match act {
            PreviewAct::Close => self.focus_box(ctx),
            PreviewAct::Open => self.open_file_at(preview.path, None, ctx),
        }
        self.picture_changed(ctx);
    }
}

#[cfg(test)]
mod tests {
    use warpui::App;

    use super::super::tests::turns;
    use super::super::view_tests::Screen;
    use super::*;
    use crate::chat::actions::ChatAction;

    #[test]
    fn a_sent_file_opens_over_the_chat_and_escape_puts_it_away() {
        App::test((), |app| async move {
            let mut screen = Screen::open(app, turns(1), None);
            let folder = tempfile::tempdir().unwrap();
            let notes = folder.path().join("notes.md");
            std::fs::write(&notes, "# Notes").unwrap();
            screen.with(|view, ctx| view.act(Act::Row(ChatAction::OpenFile(notes.clone())), ctx));
            screen
                .until("the notes", |view, _| view.preview.is_some())
                .await;
            let drawn = screen.tab.read(&screen.app, |view, app| {
                view.render_viewer((900.0, 700.0), app).is_some()
            });
            assert!(drawn);
            screen.press("escape");
            screen
                .until("it is gone", |view, _| view.preview.is_none())
                .await;

            // Nothing to show: it goes where such files open.
            let program = folder.path().join("tool.bin");
            std::fs::write(&program, [0u8; 64]).unwrap();
            let (tell, opened) = async_channel::unbounded();
            screen.app.update(|ctx| {
                ctx.subscribe_to_view(&screen.tab, move |_, event, _| {
                    if let ChatTabEvent::OpenFile { path, .. } = event {
                        let _ = tell.try_send(path.clone());
                    }
                });
            });
            screen.with(|view, ctx| view.act(Act::Row(ChatAction::OpenFile(program.clone())), ctx));
            screen
                .until("it was handed on", |_, _| !opened.is_empty())
                .await;
            assert_eq!(opened.try_recv().unwrap(), program);
            assert!(screen
                .tab
                .read(&screen.app, |view, _| view.preview.is_none()));
        });
    }
}
