use std::collections::HashSet;
use std::path::PathBuf;

use warpui::{Entity, ModelContext};

use crate::console::cmd_suggest::build_cmd_suggest;
use crate::console::fs_suggest::{
    apply_fs_insert, build_fs_suggest, scan_listing, store_listing, take_wanted, FsEntry,
    FsSuggestRequest,
};

#[derive(Debug, Clone)]
pub enum PathPickerEvent {
    Opened,
    Closed,
    SelectionChanged,
}

#[derive(Clone)]
pub struct PathPicker {
    pub open: bool,
    pub selected: usize,
    request: Option<FsSuggestRequest>,
    /// What the open request was built from, to rebuild it when a listing lands.
    last: Option<(String, PathBuf, bool)>,
    /// Directories whose listing is being read in the background.
    filling: HashSet<PathBuf>,
}

impl Entity for PathPicker {
    type Event = PathPickerEvent;
}

impl PathPicker {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self {
            open: false,
            selected: 0,
            request: None,
            last: None,
            filling: HashSet::new(),
        }
    }

    pub fn entries(&self) -> &[FsEntry] {
        self.request
            .as_ref()
            .map(|r| r.entries.as_slice())
            .unwrap_or(&[])
    }

    pub fn try_open_for_buffer(
        &mut self,
        buffer: &str,
        cwd: &std::path::Path,
        with_command_help: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.last = Some((buffer.to_string(), cwd.to_path_buf(), with_command_help));
        // Command/flag descriptions (the cmd_suggest dropdown) are suppressed in
        // shell mode — `with_command_help = false` leaves pure path completion.
        let suggestion = if with_command_help {
            build_cmd_suggest(buffer).or_else(|| build_fs_suggest(buffer, cwd))
        } else {
            build_fs_suggest(buffer, cwd)
        };
        // Directory listings come from the in-memory cache; anything missing
        // is read on a worker and the request is rebuilt when it lands.
        self.fill_missing(ctx);
        match suggestion {
            Some(request) => {
                self.request = Some(request);
                self.selected = 0;
                self.open = true;
                ctx.emit(PathPickerEvent::Opened);
                ctx.notify();
            }
            None => self.close(ctx),
        }
    }

    /// Start one background read per directory the suggestion needed but the
    /// cache did not have (or had let expire).
    fn fill_missing(&mut self, ctx: &mut ModelContext<Self>) {
        for directory in take_wanted() {
            if !self.filling.insert(directory.clone()) {
                continue;
            }
            let asked = directory.clone();
            let landed = directory;
            ctx.spawn(
                async move {
                    tokio::task::spawn_blocking(move || scan_listing(&asked))
                        .await
                        .ok()
                },
                move |picker, entries, ctx| {
                    picker.filling.remove(&landed);
                    if let Some(entries) = entries {
                        store_listing(&landed, entries);
                    }
                    // Rebuild the open request with the entries that landed;
                    // a picker the person closed stays closed.
                    if picker.open {
                        if let Some((buffer, cwd, help)) = picker.last.clone() {
                            picker.try_open_for_buffer(&buffer, &cwd, help, ctx);
                        }
                    }
                },
            );
        }
    }

    pub fn close(&mut self, ctx: &mut ModelContext<Self>) {
        if self.open {
            self.open = false;
            self.request = None;
            self.selected = 0;
            ctx.emit(PathPickerEvent::Closed);
            ctx.notify();
        }
    }

    pub fn select_next(&mut self, ctx: &mut ModelContext<Self>) {
        if !self.open {
            return;
        }
        let len = self.entries().len();
        if len == 0 {
            return;
        }
        self.selected = (self.selected + 1) % len;
        ctx.emit(PathPickerEvent::SelectionChanged);
        ctx.notify();
    }

    pub fn select_prev(&mut self, ctx: &mut ModelContext<Self>) {
        if !self.open {
            return;
        }
        let len = self.entries().len();
        if len == 0 {
            return;
        }
        self.selected = if self.selected == 0 {
            len - 1
        } else {
            self.selected - 1
        };
        ctx.emit(PathPickerEvent::SelectionChanged);
        ctx.notify();
    }

    pub fn accept_selection(&self, buffer: &str) -> Option<String> {
        let request = self.request.as_ref()?;
        let entry = request.entries.get(self.selected)?;
        Some(apply_fs_insert(buffer, request, entry))
    }

    pub fn accept_index(&self, buffer: &str, index: usize) -> Option<String> {
        let request = self.request.as_ref()?;
        let entry = request.entries.get(index)?;
        Some(apply_fs_insert(buffer, request, entry))
    }
}
