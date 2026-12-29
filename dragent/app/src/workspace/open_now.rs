//! Keeps note of what this window has open in the editor and below it, where
//! agents are told of it from (see [`dragent_host::open_now`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dragent_host::open_now::{keep, DockTerminal, OpenFile, Place, Window, DOCK_IDS};
use warpui::r#async::Timer;
use warpui::{ReadModel, ReadView, ViewContext};

use super::chat_list::in_background;
use super::view::WorkspaceView;
use crate::remote_fs;

/// Quicker than anyone goes from a file to a message about it.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// What was noted last, and for which organisation. The note goes with the
/// window.
#[derive(Default)]
pub(crate) struct Noted {
    name: String,
    organisation: String,
    window: Window,
}

impl Drop for Noted {
    fn drop(&mut self) {
        if !self.window.places.is_empty() {
            let name = std::mem::take(&mut self.name);
            crate::bg::detach(move || drop(keep(&name, &Window::default())));
        }
    }
}

impl WorkspaceView {
    /// Look every moment, and write only what changed.
    pub(crate) fn note_open_now(&mut self, ctx: &mut ViewContext<Self>) {
        let window = Window { pid: std::process::id(), places: self.open_places(ctx) };
        let organisation = dragent_paths::organisation_id();
        let noted = &mut self.open_noted;
        if noted.name.is_empty() {
            noted.name = uuid::Uuid::new_v4().to_string();
        }
        let same = noted.window.places == window.places && noted.organisation == organisation;
        if same {
            ctx.spawn(Timer::after(LOOK_EVERY), |view, _, ctx| view.note_open_now(ctx));
            return;
        }
        (noted.window, noted.organisation) = (window.clone(), organisation);
        let name = noted.name.clone();
        // The next look waits for the writing, so that the newest is last.
        let write = in_background(move || {
            if let Err(error) = keep(&name, &window) {
                log::warn!("[open-now] couldn't note what is open: {error}");
            }
        });
        ctx.spawn(write, |_, _, ctx| {
            ctx.spawn(Timer::after(LOOK_EVERY), |view, _, ctx| view.note_open_now(ctx));
        });
    }

    /// What each workspace of the window has open.
    pub(crate) fn open_places(&self, ctx: &ViewContext<Self>) -> Vec<Place> {
        let mut places: BTreeMap<PathBuf, Place> = BTreeMap::new();
        for tab in &self.parked_workspace_tabs {
            if let Some(root) = tab.ui.root.as_ref().filter(|_| tab.ui.editor_open) {
                let files = self.open_files(root, &tab.ui.open_files, tab.ui.active_file.as_deref(), ctx);
                places.entry(root.clone()).or_default().files = files;
            }
        }
        if let Some(root) = self.document_owner_root.as_ref().filter(|_| self.document_center_open) {
            let front = self.document_requested_path.as_deref().filter(|_| !self.work_item_tab_active);
            let mut files = self.open_files(root, &self.document_open_paths, front, ctx);
            if let Some(file) = files.iter_mut().find(|file| file.in_front) {
                self.note_cursor(root, file, ctx);
            }
            let place = places.entry(root.clone()).or_default();
            (place.files, place.shown) = (files, true);
        }
        for tab in &self.document_terminals {
            places.entry(tab.owner_root.clone()).or_default().dock.push(DockTerminal {
                id: DOCK_IDS + tab.id,
                title: self.dock_title(tab, ctx),
                folder: tab.pane.cwd(ctx),
                shown: self.dock_terminal_shown(tab.id),
                running: tab.pane.is_running(ctx),
            });
        }
        let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id).and_then(|tab| tab.project_root.clone());
        places.retain(|_, place| !place.files.is_empty() || !place.dock.is_empty());
        places
            .into_iter()
            .map(|(root, mut place)| {
                place.shown |= front.as_ref() == Some(&root);
                (place.root, place.machine) = match remote_fs::resolve(&root) {
                    Some(there) => (there.path.into(), Some(there.machine_id)),
                    None => (root, None),
                };
                place
            })
            .collect()
    }

    fn open_files(&self, root: &Path, open: &[PathBuf], front: Option<&Path>, ctx: &ViewContext<Self>) -> Vec<OpenFile> {
        // Comparisons and reviews are tabs too, but no files.
        let files = open.iter().filter(|path| Self::git_file_diff_tab_label(path).is_none());
        ctx.read_model(&self.project_sidebar_model, |model, _| {
            files
                .map(|path| OpenFile {
                    path: path.clone(),
                    in_front: front == Some(path.as_path()),
                    unsaved: model.document_is_dirty(root, path),
                    ..Default::default()
                })
                .collect()
        })
    }

    fn note_cursor(&self, root: &Path, file: &mut OpenFile, ctx: &ViewContext<Self>) {
        ctx.read_view(&self.project_sidebar_view, |sidebar, ctx| {
            // Another file may still be on its way out of the editor.
            if sidebar.editor_document_key.as_deref() != Some(root.join(&file.path).as_path()) {
                return;
            }
            sidebar.document_editor.read(ctx, |editor, _| {
                file.line = Some(editor.source_line_of(editor.cursor_char_index()));
                file.selected = editor
                    .active_selection_range()
                    // The start of a line after the last one isn't part of it.
                    .map(|(from, to)| (editor.source_line_of(from), editor.source_line_of(to.saturating_sub(1).max(from))));
            });
        });
    }
}
