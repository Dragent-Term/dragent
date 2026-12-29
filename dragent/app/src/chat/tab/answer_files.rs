//! Attaching files to the answer being written in an agent's question form.

use std::path::PathBuf;

use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::acts::Act;
use super::view::{in_background, ChatTabView};
use crate::chat::actions::ChatAction;
use crate::chat::composer::draft::{self, Pasted};
use crate::chat::composer::pictures::{self, Fitted};
use crate::chat::form::{GivenFile, MAX_FILES};
use crate::chat::form_files::Place;

impl ChatTabView {
    pub(super) fn form_files(&mut self, action: ChatAction, ctx: &mut ViewContext<Self>) {
        match action {
            ChatAction::FormPickFiles(to) => self.pick_answer_files(to, ctx),
            ChatAction::FormAttach { to, paths } => {
                for path in paths {
                    self.attach_to_answer(&to, path, None, ctx);
                }
            }
            ChatAction::FormPaste { to, only_words } => {
                let mut content = ctx.clipboard().read();
                if only_words {
                    content = ClipboardContent::plain_text(content.plain_text);
                }
                self.paste_in_answer(&to, content, ctx);
            }
            ChatAction::FormRemoveFile { from, path } => {
                let gone = self.on_place(&from, |files| {
                    let at = files.iter().position(|file| file.path == path)?;
                    Some(files.remove(at))
                });
                // One still being written is deleted when that is done.
                if let Some(file) = gone.flatten().filter(|file| file.pasted && !file.writing) {
                    crate::bg::detach(move || draft::delete_paste(&file.path));
                }
            }
            _ => {}
        }
    }

    /// The files of one question, while its form is still open.
    fn on_place<T>(
        &mut self,
        place: &Place,
        change: impl FnOnce(&mut Vec<GivenFile>) -> T,
    ) -> Option<T> {
        let open = self
            .chat
            .form()
            .is_some_and(|(question, ..)| question.id == place.question);
        if !open {
            return None;
        }
        self.chat
            .fill(|form, filling| filling.files_of(form, place.at).map(change))
            .flatten()
    }

    fn pick_answer_files(&mut self, to: Place, ctx: &mut ViewContext<Self>) {
        let tell = self.tell.clone();
        ctx.open_file_picker(
            move |picked, _| match picked {
                Ok(paths) => {
                    let paths = paths.into_iter().map(PathBuf::from).collect();
                    tell.act(Act::Row(ChatAction::FormAttach { to, paths }));
                }
                Err(error) => log::warn!("could not pick files: {error}"),
            },
            warpui_core::platform::file_picker::FilePickerConfiguration::new().allow_multi_select(),
        );
    }

    pub(super) fn paste_in_answer(
        &mut self,
        to: &Place,
        content: ClipboardContent,
        ctx: &mut ViewContext<Self>,
    ) {
        // Linux guesses paths from copied text, so they are not files there.
        match draft::classify(&content, !cfg!(target_os = "linux")) {
            Pasted::Files(paths) => {
                for path in paths {
                    self.attach_to_answer(to, path, None, ctx);
                }
            }
            Pasted::Pictures(images) => {
                for image in images {
                    let path = draft::new_paste_path(&draft::picture_name(&image));
                    self.attach_to_answer(to, path, Some(image.data), ctx);
                }
            }
            Pasted::Large(_) | Pasted::Text => {
                let field = self.answer_field().clone();
                field.update(ctx, |field, ctx| field.paste_clipboard(ctx));
            }
        }
    }

    /// `data`: what was pasted, still to be written to `path`.
    fn attach_to_answer(
        &mut self,
        to: &Place,
        path: PathBuf,
        data: Option<Vec<u8>>,
        ctx: &mut ViewContext<Self>,
    ) {
        let file = GivenFile {
            path: path.clone(),
            folder: false,
            writing: true,
            pasted: data.is_some(),
        };
        let added = self.on_place(to, |files| {
            if files.iter().any(|had| had.path == file.path) {
                return Some(false);
            }
            (files.len() < MAX_FILES).then(|| {
                files.push(file);
                true
            })
        });
        match added {
            Some(Some(true)) => {}
            Some(None) => {
                self.notice = Some(crate::i18n::translate_fmt(
                    "chat.form.max-files",
                    "At most {max} files with one answer.",
                    &[("max", &MAX_FILES.to_string())],
                ));
                return;
            }
            _ => return,
        }
        let (to, asked) = (to.clone(), path.clone());
        in_background(
            ctx,
            move || {
                if let Some(data) = data {
                    draft::write_private(&asked, &data)?;
                }
                Ok::<_, String>(pictures::look(&asked))
            },
            move |view: &mut Self, looked, ctx| view.answer_file_ready(&to, path, looked, ctx),
        );
    }

    fn answer_file_ready(
        &mut self,
        to: &Place,
        path: PathBuf,
        looked: Result<(draft::Looked, Fitted), String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let mut unused = None;
        let (looked, fitted) = match looked {
            Ok(done) => done,
            Err(error) => {
                log::warn!("could not keep a paste: {error}");
                self.on_place(to, |files| files.retain(|file| file.path != path));
                self.notice = Some(crate::i18n::translate(
                    "chat.composer.paste-failed",
                    "Couldn't keep what you pasted. Please try again.",
                ));
                return self.answer_files_changed(ctx);
            }
        };
        let made = match fitted {
            Fitted::Made(made) => Some(made),
            Fitted::Said(why) => {
                self.notice = Some(why);
                None
            }
            Fitted::AsItIs => None,
        };
        let smaller = made.clone();
        let there = self.on_place(to, |files| {
            let file = files.iter_mut().find(|file| file.path == path)?;
            file.writing = false;
            file.folder = looked.folder;
            if let Some(made) = made {
                let ours = std::mem::replace(&mut file.pasted, true);
                file.path = made;
                return Some(ours);
            }
            Some(false)
        });
        match there.flatten() {
            Some(true) => unused = Some(path),
            Some(false) => {}
            // Taken off, or the question went away meanwhile.
            None => {
                let pasted = path.starts_with(draft::paste_dir());
                unused = smaller.or(pasted.then_some(path));
            }
        }
        if let Some(unused) = unused {
            crate::bg::detach(move || draft::delete_paste(&unused));
        }
        self.answer_files_changed(ctx);
    }

    fn answer_files_changed(&mut self, ctx: &mut ViewContext<Self>) {
        self.rows.sync(&self.chat, &self.tell);
        self.settle(ctx);
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use dragent_host::chat::{ChatEvent, Field, Form, Question};
    use warpui::App;

    use super::super::tests::{entry, you};
    use super::super::view_tests::Screen;
    use super::*;

    #[test]
    fn a_file_goes_with_the_question_it_was_given_to() {
        App::test((), |app| async move {
            let field = |id: &str| Field {
                id: id.into(),
                title: id.into(),
                other: true,
                required: true,
                ..Field::default()
            };
            let question = Question {
                id: "q".into(),
                tool: None,
                choices: Vec::new(),
                form: Some(Form {
                    fields: vec![field("first"), field("second")],
                    ..Form::default()
                }),
            };
            let log = vec![
                entry(1, 1, you(100, "Go")),
                entry(2, 1, ChatEvent::TurnStarted),
                entry(3, 1, ChatEvent::Asked(question)),
            ];
            let mut screen = Screen::open(app, log, None);
            screen
                .until("the form", |view, _| view.chat.form().is_some())
                .await;
            let folder = tempfile::tempdir().unwrap();
            let notes = folder.path().join("notes.md");
            std::fs::write(&notes, "x").unwrap();
            let to = |at| Place {
                question: "q".into(),
                at,
            };
            let attach = |to| {
                Act::Row(ChatAction::FormAttach {
                    to,
                    paths: vec![notes.clone(), notes.clone()],
                })
            };
            screen.with(|view, ctx| view.act(attach(to(0)), ctx));
            let ready = |view: &ChatTabView| {
                let files = view.chat.form().unwrap().2.files().to_vec();
                files.len() == 1 && !files[0].writing
            };
            screen.until("it is looked at", |view, _| ready(view)).await;
            screen.with(|view, ctx| view.act(Act::Row(ChatAction::FormNext), ctx));
            screen
                .until("the second question", |view, _| {
                    view.chat.form().unwrap().2.at == 1
                })
                .await;
            assert!(screen.tab.read(&screen.app, |view, _| {
                view.chat.form().unwrap().2.files().is_empty()
            }));

            let gone = ChatAction::FormRemoveFile {
                from: to(0),
                path: notes.clone(),
            };
            screen.with(|view, ctx| view.act(Act::Row(gone), ctx));
            let left = screen.with(|view, _| {
                view.chat
                    .fill(|form, filling| filling.files_of(form, 0).unwrap().len())
            });
            assert_eq!(left, Some(0));
            assert!(notes.exists(), "the person's own file is never deleted");
        });
    }
}
