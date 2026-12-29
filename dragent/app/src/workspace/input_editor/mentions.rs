//! The menu `@` and `/` open in an input, and the `+` button beside it:
//! what is asked for, what is picked, and the chips picks leave in the text.
//! Blocks here are impl InputEditor: same type, same behavior.

use warpui::ViewContext;

use super::model::*;
use super::InputEditor;
use crate::console::mention_popup::MentionEntry;

impl InputEditor {
    /// The input's + button: the `@` menu at the caret, with nothing typed
    /// into the text. What is typed next searches it. A second press closes
    /// what the first opened.
    pub fn toggle_mention_menu(&mut self, ctx: &mut ViewContext<Self>) {
        if self.mention_active() {
            self.close_mention(ctx);
        } else {
            let len = self.buffer.len_chars();
            self.cursor = self.cursor.min(len);
            self.clear_selection();
            self.mention_candidates.clear();
            self.mention_selected = 0;
            self.active_mention = Some(self.cursor);
            self.mention_trigger = '@';
            self.mention_untyped = Some(len - self.cursor);
            self.refresh_mention_state(ctx);
        }
        ctx.focus_self();
        ctx.notify();
    }

    /// Where the open menu's query begins: after its trigger, if one was
    /// typed.
    fn mention_query_start(&self, at: usize) -> usize {
        at + usize::from(self.mention_untyped.is_none())
    }

    /// Put a space before what the button's menu adds at `at` when it would
    /// touch a word. Where it goes then.
    fn space_before_mention(&mut self, at: usize) -> usize {
        let mut chars = self.char_vec();
        let touches = at > 0 && chars.get(at - 1).is_some_and(|c| !c.is_whitespace());
        if self.mention_untyped.is_none() || !touches {
            return at;
        }
        chars.insert(at, ' ');
        self.buffer = chars.into_iter().collect();
        self.invalidate_buffer_content();
        self.rebase_chips(at, 1);
        self.cursor += 1;
        at + 1
    }

    /// Whether an `@`-mention popup is currently open — parent views must
    /// not steal Up/Down/Enter/Escape (e.g. for command history recall)
    /// while this is true; the editor's own handler owns them for popup nav.
    pub fn mention_active(&self) -> bool {
        self.active_mention.is_some()
    }

    /// Push freshly-scored candidates into an open mention popup. A no-op if
    /// the popup has since closed (e.g. the cursor moved before the results
    /// came back) or `anchor` no longer matches the live trigger.
    pub fn set_mention_candidates(
        &mut self,
        anchor: usize,
        entries: Vec<MentionEntry>,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.active_mention != Some(anchor) {
            return;
        }
        self.mention_candidates = entries;
        self.mention_selected = 0;
        if self.mention_sources {
            ctx.emit(InputEditorEvent::MentionMenuChanged);
        }
        ctx.notify();
    }

    /// Re-evaluate the live `@`-mention query against the current cursor
    /// position, closing the popup if the cursor left the query span, the
    /// `@` was deleted, or whitespace was typed into the query. Called from
    /// every path that can move the cursor or edit the buffer.
    pub(crate) fn refresh_mention_state(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(at) = self.active_mention else {
            return;
        };
        let chars = self.char_vec();
        let from = self.mention_query_start(at);
        let left = match self.mention_untyped {
            // Opened by the button: the query is what was typed since, so
            // what follows the caret is still what followed it then.
            Some(after) => self.cursor + after != chars.len(),
            None => chars.get(at) != Some(&self.mention_trigger),
        };
        if left || self.cursor < from || self.cursor > chars.len() {
            self.close_mention(ctx);
            return;
        }
        let query_chars = &chars[from..self.cursor];
        if query_chars.iter().any(|c| c.is_whitespace()) {
            self.close_mention(ctx);
            return;
        }
        let query: String = query_chars.iter().collect();
        ctx.emit(InputEditorEvent::MentionQueryChanged {
            anchor: at,
            query,
            trigger: self.mention_trigger,
        });
    }

    pub(crate) fn close_mention(&mut self, ctx: &mut ViewContext<Self>) {
        self.mention_untyped = None;
        if self.active_mention.take().is_some() {
            self.mention_candidates.clear();
            self.mention_selected = 0;
            ctx.emit(InputEditorEvent::MentionClosed);
        }
    }

    /// Act on a picked `@` entry. Outside an agent chat every pick is a file
    /// chip in the text. In an agent chat (`mention_sources`) a file leaves
    /// the text and is handed to the view as an attachment (shown with its
    /// icon and name above the text); a skill or MCP server becomes a chip.
    pub(crate) fn pick_mention(
        &mut self,
        mention_anchor: usize,
        entry: MentionEntry,
        ctx: &mut ViewContext<Self>,
    ) {
        use crate::console::mention_popup::MentionKind;
        // A name that goes into the text keeps clear of the word before it.
        let named = entry.insert.is_some()
            || !self.mention_sources
            || !matches!(
                entry.kind,
                MentionKind::Action | MentionKind::LinkKind | MentionKind::Link | MentionKind::File
            );
        let mention_anchor = if named {
            self.space_before_mention(mention_anchor)
        } else {
            mention_anchor
        };
        if !self.mention_sources {
            self.insert_chip(mention_anchor, entry.path, entry.label, entry.is_dir, ctx);
            return;
        }
        if let Some(command) = entry
            .insert
            .clone()
            .filter(|_| entry.run && mention_anchor == 0 && self.char_vec().len() == self.cursor)
        {
            // A command alone in the message: run it, leaving the input empty.
            self.snapshot_undo();
            self.buffer.clear();
            self.chip_spans.clear();
            self.invalidate_buffer_content();
            self.cursor = 0;
            self.close_mention(ctx);
            self.publish_buffer_change(true, ctx);
            ctx.emit(InputEditorEvent::MentionRun { command });
            ctx.notify();
            return;
        }
        if let Some(text) = entry.insert.clone() {
            // A command: its text replaces the trigger and query.
            self.snapshot_undo();
            let mut chars = self.char_vec();
            let start = mention_anchor.min(chars.len());
            let end = self.cursor.min(chars.len()).max(start);
            self.drop_and_rebase_chips(start, end);
            let inserted: Vec<char> = format!("{text} ").chars().collect();
            chars.splice(start..end, inserted.iter().copied());
            self.buffer = chars.into_iter().collect();
            self.invalidate_buffer_content();
            self.rebase_chips(start, inserted.len() as isize);
            self.cursor = start + inserted.len();
            self.close_mention(ctx);
            self.publish_buffer_change(true, ctx);
            ctx.notify();
            return;
        }
        if matches!(
            entry.kind,
            MentionKind::Action | MentionKind::LinkKind | MentionKind::Link
        ) {
            // Clear what was typed after `@`. A kind of linked work keeps the
            // menu open (now searching it); anything else closes it and
            // takes the `@` too.
            let keep_open = entry.kind == MentionKind::LinkKind;
            self.snapshot_undo();
            let mut chars = self.char_vec();
            let start = if keep_open {
                self.mention_query_start(mention_anchor)
            } else {
                mention_anchor
            }
            .min(chars.len());
            let end = self.cursor.min(chars.len()).max(start);
            self.drop_and_rebase_chips(start, end);
            chars.drain(start..end);
            self.buffer = chars.into_iter().collect();
            self.invalidate_buffer_content();
            self.cursor = start;
            ctx.emit(InputEditorEvent::MentionPick {
                kind: entry.kind,
                payload: entry.payload.clone(),
            });
            if keep_open {
                self.mention_candidates.clear();
                self.mention_selected = 0;
                self.publish_buffer_change(true, ctx);
                self.refresh_mention_state(ctx);
            } else {
                self.close_mention(ctx);
                self.publish_buffer_change(true, ctx);
            }
            ctx.notify();
            return;
        }
        match entry.kind {
            MentionKind::File => {
                self.snapshot_undo();
                let mut chars = self.char_vec();
                let start = mention_anchor.min(chars.len());
                let end = self.cursor.min(chars.len()).max(start);
                chars.drain(start..end);
                self.buffer = chars.into_iter().collect();
                self.invalidate_buffer_content();
                self.cursor = start;
                self.drop_and_rebase_chips(start, end);
                self.close_mention(ctx);
                self.publish_buffer_change(true, ctx);
                ctx.emit(InputEditorEvent::MentionAttach { path: entry.path });
                ctx.notify();
            }
            kind => {
                self.insert_chip(mention_anchor, entry.path, entry.label, entry.is_dir, ctx);
                if let Some(chip) = self
                    .chip_spans
                    .iter_mut()
                    .find(|c| c.range.end == self.cursor)
                {
                    chip.kind = kind;
                }
            }
        }
    }

    /// The open menu in an agent chat: its trigger, the typed query, the
    /// rows and the highlighted row.
    /// Last: whether the trigger begins the message.
    pub fn chat_mention_menu(&self) -> Option<(char, String, &[MentionEntry], usize, bool)> {
        let at = self.active_mention?;
        let chars = self.char_vec();
        let query: String = chars
            .get(self.mention_query_start(at)..self.cursor.min(chars.len()))
            .map(|q| q.iter().collect())
            .unwrap_or_default();
        Some((
            self.mention_trigger,
            query,
            &self.mention_candidates,
            self.mention_selected,
            at == 0,
        ))
    }

    /// Highlight row `index` of the open menu (the pointer moved onto it).
    pub fn set_mention_selected(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if self.active_mention.is_some()
            && index < self.mention_candidates.len()
            && index != self.mention_selected
        {
            self.mention_selected = index;
            ctx.emit(InputEditorEvent::MentionMenuChanged);
            ctx.notify();
        }
    }

    /// Pick row `index` of the open menu (a click on the chat's menu).
    pub fn pick_mention_index(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if let (Some(at), Some(entry)) = (
            self.active_mention,
            self.mention_candidates.get(index).cloned(),
        ) {
            self.pick_mention(at, entry, ctx);
        }
    }

    /// The text to send: each skill / MCP chip spelled out so any agent
    /// knows what it names; everything else as typed.
    pub fn text_with_named_chips(&self) -> String {
        super::chips::named(self.get_text(), &self.chip_spans)
    }

    /// Replace the typed `@query` at `[mention_anchor, cursor)` with `label`
    /// as a single atomic chip, in one undo step.
    pub(crate) fn insert_chip(
        &mut self,
        mention_anchor: usize,
        path: std::path::PathBuf,
        label: String,
        is_dir: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.snapshot_undo();
        let mut chars = self.char_vec();
        let mention_anchor = mention_anchor.min(chars.len());
        let query_end = self.cursor.min(chars.len());
        let query_end = query_end.max(mention_anchor);
        if mention_anchor < query_end {
            chars.drain(mention_anchor..query_end.min(chars.len()));
        }
        let label_chars: Vec<char> = label.chars().collect();
        for (i, c) in label_chars.iter().enumerate() {
            chars.insert(mention_anchor + i, *c);
        }
        self.buffer = chars.into_iter().collect();
        self.invalidate_buffer_content();
        self.cursor = mention_anchor + label_chars.len();
        self.chip_spans.push(ChipSpan {
            range: mention_anchor..self.cursor,
            path,
            label,
            is_dir,
            kind: crate::console::mention_popup::MentionKind::File,
        });
        self.chip_spans.sort_by_key(|c| c.range.start);
        self.close_mention(ctx);
        self.apply_edit(ctx);
    }
}
