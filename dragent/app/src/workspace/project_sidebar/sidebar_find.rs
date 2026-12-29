//! Find and replace in the open file.

use std::sync::atomic::Ordering;
use std::time::Duration;

use dragent_document::TextStore;
use dragent_editor::{find_buffer_matches, BufferMatch};
use warpui::r#async::Timer;
use warpui::{ReadView, UpdateView, ViewContext};

use super::view::ProjectSidebarView;

/// A file up to this size is searched on the spot.
const SEARCHED_AT_ONCE_BYTES: usize = 64 * 1024;
const TYPING_PAUSE: Duration = Duration::from_millis(60);

/// Which match becomes the current one.
#[derive(Clone, Copy)]
enum Pick {
    /// The first at or after this character.
    From(usize),
    /// The same one as before.
    Keep,
}

impl ProjectSidebarView {
    pub fn open_buffer_search(&mut self, seed_selection: bool, ctx: &mut ViewContext<Self>) {
        self.buffer_search_open = true;
        if seed_selection {
            let selected = self
                .document_editor
                .read(ctx, |editor, _| editor.selected_text());
            if let Some(selected) = selected {
                ctx.update_view(&self.buffer_search_editor, |editor, editor_ctx| {
                    editor.set_text(&selected, editor_ctx);
                });
            }
        }
        // Show and focus the bar FIRST so the very next frames paint it; the
        // document-wide scan is deferred below so opening the filter never
        // blocks the frame that reveals it. A zero timer can resolve before
        // the redraw runs, so wait long enough that the bar is definitely on
        // screen before scanning (50ms is imperceptible).
        ctx.update_view(&self.buffer_search_editor, |_, editor_ctx| {
            editor_ctx.focus_self();
        });
        ctx.notify();
        ctx.spawn_abortable(
            Timer::after(std::time::Duration::from_millis(50)),
            |view, _, ctx| view.refresh_buffer_search_at_caret(ctx),
            |_, _| {},
        );
    }

    /// Refresh matches and activate the first match at/after the caret
    /// WITHOUT scrolling — opening Find must not yank the editor away from
    /// the line the user is on (Enter then advances from that match).
    pub(crate) fn refresh_buffer_search_at_caret(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.buffer_search_open {
            return;
        }
        let (cursor, text) = self.document_editor.read(ctx, |editor, _| {
            (editor.cursor_char_index(), editor.text().clone())
        });
        self.find_in_file(text, Pick::From(cursor), ctx);
    }

    /// The document was edited: the matches follow, the caret stays.
    pub(crate) fn refresh_buffer_search_for_text(
        &mut self,
        text: &TextStore,
        ctx: &mut ViewContext<Self>,
    ) {
        self.find_in_file(text.clone(), Pick::Keep, ctx);
    }

    /// Small files answer at once. A larger one is searched in the background,
    /// once typing pauses, so the window never waits for it.
    fn find_in_file(&mut self, text: TextStore, pick: Pick, ctx: &mut ViewContext<Self>) {
        let query = self
            .buffer_search_editor
            .read(ctx, |editor, _| editor.get_text().to_string());
        let options = self.buffer_search_options;
        let epoch = self.buffer_search_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        if text.len() <= SEARCHED_AT_ONCE_BYTES {
            let found = find_buffer_matches(&text, &query, options);
            self.found_in_file(found, pick, ctx);
            return;
        }
        self.buffer_search_pending = true;
        let latest = self.buffer_search_epoch.clone();
        let search = async move {
            Timer::after(TYPING_PAUSE).await;
            if latest.load(Ordering::Acquire) != epoch {
                return None;
            }
            Some(crate::bg::run_result(move || find_buffer_matches(&text, &query, options)).await)
        };
        ctx.spawn(search, move |view, found, ctx| {
            if let Some(found) = found.filter(|_| view.buffer_search_epoch.load(Ordering::Acquire) == epoch) {
                view.found_in_file(found, pick, ctx);
            }
        });
    }

    fn found_in_file(&mut self, found: Result<Vec<BufferMatch>, String>, pick: Pick, ctx: &mut ViewContext<Self>) {
        self.buffer_search_pending = false;
        let (matches, error) = match found {
            Ok(matches) => (matches, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        self.buffer_search_error = error;
        self.buffer_search_matches = matches.into_iter().map(|found| found.range).collect();
        let last = self.buffer_search_matches.len().checked_sub(1);
        self.buffer_search_active = last.map(|last| match pick {
            // Wraps to the first when the caret is after the last one.
            Pick::From(caret) => {
                let next = self.buffer_search_matches.partition_point(|range| range.start < caret);
                if next > last { 0 } else { next }
            }
            Pick::Keep => self.buffer_search_active.map_or(0, |active| active.min(last)),
        });
        // Only the marks: selecting the match here would move the caret and
        // scroll on every keystroke, even when typing elsewhere.
        self.apply_active_buffer_match(false, ctx);
        ctx.notify();
    }

    pub fn close_buffer_search(&mut self, ctx: &mut ViewContext<Self>) {
        // A search still running has nothing to show any more.
        self.buffer_search_epoch.fetch_add(1, Ordering::AcqRel);
        self.buffer_search_pending = false;
        self.buffer_search_open = false;
        self.buffer_replace_open = false;
        self.buffer_search_matches.clear();
        self.buffer_search_active = None;
        self.buffer_search_error = None;
        ctx.update_view(&self.document_editor, |editor, editor_ctx| {
            editor.set_search_matches(Vec::new(), None, editor_ctx);
            editor_ctx.focus_self();
        });
        ctx.notify();
    }

    pub fn navigate_buffer_search(&mut self, previous: bool, ctx: &mut ViewContext<Self>) {
        let count = self.buffer_search_matches.len();
        // Matches being looked for again may no longer be where they were.
        if count == 0 || self.buffer_search_pending {
            return;
        }
        self.buffer_search_active = Some(match self.buffer_search_active {
            Some(0) if previous => count - 1,
            Some(index) if previous => index - 1,
            Some(index) => (index + 1) % count,
            None if previous => count - 1,
            None => 0,
        });
        self.apply_active_buffer_match(true, ctx);
    }

    pub fn toggle_buffer_search_case(&mut self, ctx: &mut ViewContext<Self>) {
        self.buffer_search_options.case_sensitive = !self.buffer_search_options.case_sensitive;
        self.refresh_buffer_search_at_caret(ctx);
    }

    pub fn toggle_buffer_search_whole_word(&mut self, ctx: &mut ViewContext<Self>) {
        self.buffer_search_options.whole_word = !self.buffer_search_options.whole_word;
        self.refresh_buffer_search_at_caret(ctx);
    }

    pub fn toggle_buffer_search_regex(&mut self, ctx: &mut ViewContext<Self>) {
        self.buffer_search_options.regex = !self.buffer_search_options.regex;
        self.refresh_buffer_search_at_caret(ctx);
    }

    pub fn toggle_buffer_search_replace(&mut self, ctx: &mut ViewContext<Self>) {
        self.buffer_replace_open = !self.buffer_replace_open;
        if self.buffer_replace_open {
            ctx.update_view(&self.buffer_replace_editor, |_, editor_ctx| {
                editor_ctx.focus_self();
            });
        } else {
            ctx.update_view(&self.buffer_search_editor, |_, editor_ctx| {
                editor_ctx.focus_self();
            });
        }
        ctx.notify();
    }

    pub fn replace_buffer_search_match(&mut self, replace_all: bool, ctx: &mut ViewContext<Self>) {
        // Out-of-date places would overwrite the wrong text.
        if self.buffer_search_pending {
            return;
        }
        let ranges = if replace_all {
            self.buffer_search_matches.clone()
        } else {
            self.buffer_search_active
                .and_then(|index| self.buffer_search_matches.get(index).cloned())
                .into_iter()
                .collect()
        };
        if ranges.is_empty() {
            return;
        }
        let replacement = self
            .buffer_replace_editor
            .read(ctx, |editor, _| editor.get_text().to_string());
        ctx.update_view(&self.document_editor, |editor, editor_ctx| {
            editor.replace_char_ranges(&ranges, &replacement, editor_ctx);
        });
    }

    pub(crate) fn apply_active_buffer_match(
        &self,
        reveal_active_match: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let matches = self.buffer_search_matches.clone();
        let active = self.buffer_search_active;
        let active_range = active.and_then(|index| matches.get(index).cloned());
        ctx.update_view(&self.document_editor, |editor, editor_ctx| {
            editor.set_search_matches(matches, active, editor_ctx);
            if reveal_active_match {
                if let Some(range) = active_range {
                    editor.select_char_range(range, editor_ctx);
                }
            }
        });
        ctx.notify();
    }
}

#[cfg(test)]
#[path = "sidebar_find_tests.rs"]
mod tests;
