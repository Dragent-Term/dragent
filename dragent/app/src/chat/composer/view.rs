//! The message box itself: what it holds, what the tab may ask of it, and
//! what each control does. Drawing is in `render`, keys in `input`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;
use warpui::elements::{ClippedScrollStateHandle, DraggableState, Element, MouseStateHandle};
use warpui::r#async::Timer;
use warpui::UpdateView as _;
use warpui::{
    AppContext, Entity, EntityId, FocusHandle, TypedActionView, View, ViewAsRef, ViewContext,
    ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::keymap::Keystroke;

use super::dictation::Dictation;
use super::pictures::{self, Fitted};
use super::draft::{self, Added, Attachments, Draft, Pasted, LARGE_PASTE, MAX_FILES};
use super::slash::Parsed;
use super::keys::History;
use super::menu::{self, Menu, Pick};
use super::waiting::{self, Editing, Follow};
use super::{ComposerEvent, ComposerFonts, ComposerState};
use crate::theme::Theme;
use crate::workspace::input_editor::chips::KeptChip;
use crate::workspace::project_links::{prompt_with_links, LinkKind, PromptLink};
use crate::workspace::project_prompt::AgentMenuAct;
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};

/// Files `@` remembers.
const MAX_RECENT: usize = 8;
/// The message field grows to this many lines, then scrolls.
const FIELD_LINES: f32 = 10.0;

#[derive(Clone, Debug, PartialEq)]
pub enum ComposerAction {
    /// A key the text fields passed up.
    Key(Keystroke),
    Paste,
    /// Paste the words as they are, however long.
    PasteWords,
    TakeSuggestion,
    /// Put the message aside, or bring one back.
    PutAside,
    BringBack(usize),
    DropAside(usize),
    /// This model gets the message too, or no longer.
    ToggleOther(super::Other),
    RemoveOther(usize),
    /// Send the message that has waited longest now.
    SendOldest,
    FocusEditor,
    Send,
    StopTurn,
    /// The `+`: what can go with the message.
    OpenAdd,
    PickFiles,
    /// Files dropped on the box or chosen in the file picker.
    AttachPaths(Vec<String>),
    /// A chat dragged here from the sidebar.
    MentionChat {
        link: String,
        title: String,
    },
    RemoveFile(PathBuf),
    RemoveLink(usize),
    RemoveQuote(usize),
    /// Write about it, or change what was written.
    CommentQuote(usize),
    /// Show where it is from.
    GoToQuote(usize),
    OpenFile(PathBuf),
    ToggleMenu(Menu),
    CloseMenu,
    Pick(Pick),
    AgentMenu(AgentMenuAct),
    ClearSearch,
    /// The wheel over an open list.
    Scroll {
        down: bool,
    },
    Resume,
    SendNow(Uuid),
    Edit(Uuid),
    SaveEdit,
    CancelEdit,
    RemoveWaiting(Uuid),
    Move {
        id: Uuid,
        to: usize,
    },
    MentionPick(usize),
    MentionHover(usize),
    SlashPick(usize),
    SlashHover(usize),
    /// The wheel over the `/` list.
    SlashScroll {
        down: bool,
    },
    Mic,
    /// The dictation shortcut.
    Dictate,
}

/// A control the keyboard is on, reached with Tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Resume,
    SendNow(Uuid),
    Edit(Uuid),
    Remove(Uuid),
    File(PathBuf),
    RemoveFile(PathBuf),
    RemoveLink(usize),
    CommentQuote(usize),
    RemoveQuote(usize),
    RemoveOther(usize),
    Attach,
    Menu(Menu),
    Context,
    Mic,
    StopTurn,
    Send,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenMenu {
    pub menu: Menu,
    pub highlight: usize,
}

pub struct ChatComposer {
    pub(super) theme: Theme,
    pub(super) fonts: ComposerFonts,
    pub(super) state: ComposerState,
    pub(super) editor: ViewHandle<InputEditor>,
    pub(super) edit_editor: ViewHandle<InputEditor>,
    pub(crate) filter_editor: ViewHandle<InputEditor>,
    pub(super) focus_handle: FocusHandle,
    view_id: EntityId,
    pub(super) attachments: Attachments,
    /// Linked work that goes with the message.
    pub(super) links: Vec<PromptLink>,
    /// Words quoted from a conversation.
    pub(super) quotes: Vec<String>,
    /// The quote whose comment is being written, in `edit_editor`.
    pub(super) commenting: Option<usize>,
    /// The kind of linked work the `@` menu is searching.
    pub(super) link_kind: Option<LinkKind>,
    /// Files attached lately, the last first: `@` offers them again.
    pub(super) recent: Vec<PathBuf>,
    pub(super) history: History,
    pub(super) menu: Option<OpenMenu>,
    /// Messages put aside, while their list is open.
    pub(super) aside: Vec<super::stash::Kept>,
    /// Models that get the next message too.
    pub(super) others: Vec<super::Other>,
    pub(super) editing: Option<Editing>,
    pub(super) notice: Option<String>,
    pub(super) stop: Option<Stop>,
    /// The suggestion the person put away with Escape.
    dropped_suggestion: Option<String>,
    pub(super) dictation: Dictation,
    pub(super) mention_generation: u64,
    pub(super) slash_selected: usize,
    pub(super) slash_query: String,
    pub(super) slash_dismissed: Option<String>,
    pub(super) hovers: RefCell<HashMap<String, MouseStateHandle>>,
    pub(super) drags: RefCell<HashMap<Uuid, DraggableState>>,
    /// A guest in a shared chat: only words and Send, no owner's controls.
    pub(super) guest: bool,
    pub(super) waiting_scroll: ClippedScrollStateHandle,
    pub(super) menu_scroll: ClippedScrollStateHandle,
    pub(super) files_scroll: ClippedScrollStateHandle,
    pub(super) strip_scroll: ClippedScrollStateHandle,
    /// The message field's text as last seen, to spot a huge paste.
    pub(super) seen_text: String,
    /// Send was asked for while pasted data was still being written.
    send_when_written: Option<bool>,
    /// Sending waits for a picture of the page; then as `send` was asked.
    pub(super) page: super::page_words::Page,
    /// Pasted files taken off the message before they were written.
    unwanted: HashSet<PathBuf>,
    height: Option<f32>,
    measuring: bool,
}

fn field(
    ctx: &mut ViewContext<ChatComposer>,
    theme: Theme,
    fonts: ComposerFonts,
    placeholder: &'static str,
    mode: InputMode,
) -> ViewHandle<InputEditor> {
    ctx.add_typed_action_view(move |inner| {
        InputEditor::new(
            placeholder,
            // As the quick chat: the prompt face, this one until fonts load.
            fonts.mono,
            crate::theme::text_size(crate::theme::INPUT_FONT_SIZE),
            theme.main_text(),
            theme.sub_text(),
            theme.accent,
            theme,
            mode,
            inner.focus_handle(),
        )
        .into_prompt()
    })
}

fn growing(lines: f32) -> InputMode {
    let line = crate::console::input_layout::line_height_with_spacing(crate::theme::text_size(
        crate::theme::INPUT_FONT_SIZE,
    ));
    InputMode::MultiLine {
        key: "chat_composer".into(),
        max_height: (line * lines).ceil() as u32,
    }
}

impl ChatComposer {
    pub fn new(theme: Theme, fonts: ComposerFonts, ctx: &mut ViewContext<Self>) -> Self {
        let editor = field(ctx, theme, fonts, crate::i18n::translate_static("chat.composer.ask-anything", "Ask anything…"), growing(FIELD_LINES));
        let edit_editor = field(ctx, theme, fonts, crate::i18n::translate_static("chat.composer.message", "Message"), growing(5.0));
        let filter_editor = field(
            ctx,
            theme,
            fonts,
            crate::i18n::translate_static("chat.composer.search-models", "Search models or agents"),
            InputMode::Plain {
                key: "list:chat-composer-models".into(),
            },
        );
        // `@` opens our own menu, and its keys come to us.
        ctx.update_view(&editor, |editor, _| {
            editor.set_mention_sources(true);
            editor.set_more_triggers(true);
            editor.set_chat_shown_flag(Arc::new(AtomicBool::new(true)));
        });
        ctx.subscribe_to_view(&editor, |view, _, event, ctx| view.on_editor(event, ctx));
        ctx.subscribe_to_view(&edit_editor, |view, handle, event, ctx| {
            view.on_side_editor(handle, event, ctx)
        });
        ctx.subscribe_to_view(&filter_editor, |view, handle, event, ctx| {
            if matches!(event, InputEditorEvent::Changed { .. }) {
                if let Some(open) = &mut view.menu {
                    open.highlight = 0;
                }
            }
            view.on_side_editor(handle, event, ctx)
        });
        Self {
            theme,
            fonts,
            state: ComposerState::default(),
            editor,
            edit_editor,
            filter_editor,
            focus_handle: ctx.focus_handle(),
            view_id: ctx.view_id(),
            attachments: Attachments::default(),
            links: Vec::new(),
            quotes: Vec::new(),
            commenting: None,
            link_kind: None,
            recent: Vec::new(),
            history: History::default(),
            menu: None,
            aside: Vec::new(),
            others: Vec::new(),
            editing: None,
            notice: None,
            stop: None,
            dropped_suggestion: None,
            dictation: Dictation::default(),
            mention_generation: 0,
            slash_selected: 0,
            slash_query: String::new(),
            slash_dismissed: None,
            hovers: RefCell::default(),
            drags: RefCell::default(),
            guest: false,
            waiting_scroll: ClippedScrollStateHandle::default(),
            menu_scroll: ClippedScrollStateHandle::default(),
            files_scroll: ClippedScrollStateHandle::default(),
            strip_scroll: ClippedScrollStateHandle::default(),
            seen_text: String::new(),
            send_when_written: None,
            page: Default::default(),
            unwanted: HashSet::new(),
            height: None,
            measuring: false,
        }
    }

    // What the tab calls.

    /// A guest's box offers no access, model, files or commands.
    pub fn set_guest(&mut self, guest: bool, ctx: &mut ViewContext<Self>) {
        if self.guest == guest {
            return;
        }
        self.guest = guest;
        if guest {
            self.close_menu(ctx);
            ctx.update_view(&self.editor, |editor, ectx| {
                editor.close_mention(ectx);
                editor.set_mention_sources(false);
            });
            self.put_text("", ctx);
        }
        ctx.notify();
    }

    pub fn set_state(&mut self, state: ComposerState, ctx: &mut ViewContext<Self>) {
        if self.state == state {
            return;
        }
        let chat_of = |s: &ComposerState| s.chat.as_ref().map(|chat| chat.id);
        let (before, after) = (chat_of(&self.state), chat_of(&state));
        self.state = state;
        // Another chat's waiting message is not this one's to edit.
        if before.is_some() && before != after {
            self.editing = None;
            self.history = History::default();
        }
        self.history.follow(&self.state.sent);
        let formatted = self.state.live_formatting;
        for field in [&self.editor, &self.edit_editor] {
            ctx.update_view(field, |editor, ectx| editor.set_formatting(formatted, ectx));
        }
        self.show_placeholder(ctx);
        if let Some(open) = self.menu {
            if !menu::available(&self.state, open.menu) {
                self.close_menu(ctx);
            }
        }
        self.follow_editing(ctx);
        if let Some(stop) = &self.stop {
            if !self.stops(ctx).contains(stop) {
                self.stop = None;
                self.focus_field(ctx);
            }
        }
        self.changed(ctx);
    }

    /// What the empty field says.
    pub(super) fn show_placeholder(&mut self, ctx: &mut ViewContext<Self>) {
        let placeholder = match self.suggested() {
            _ if self.state.asks.is_some() => self.state.asks.clone().unwrap_or_default(),
            _ if self.state.chat.is_none() => {
                crate::i18n::translate("chat.composer.ask-anything", "Ask anything…")
            }
            None if self.state.is_side() && self.state.sent.is_empty() => {
                crate::i18n::translate("chat.composer.ask-aside", "Ask a side question…")
            }
            Some(words) => format!("{words}  (Tab)"),
            None => crate::i18n::translate("chat.composer.follow-up", "Send a follow-up…"),
        };
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.set_placeholder(&placeholder, ectx)
        });
    }

    /// What the person may want to say next, unless they put it away.
    pub(super) fn suggested(&self) -> Option<&str> {
        let words = self.state.suggestion.as_deref()?;
        (self.dropped_suggestion.as_deref() != Some(words)).then_some(words)
    }

    /// Put the suggestion in the box, to change or send. False when none shows.
    pub(super) fn take_suggestion(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let Some(words) = self.suggested().filter(|_| !self.has_draft(ctx)).map(str::to_string)
        else {
            return false;
        };
        self.put_text(&words, ctx);
        self.changed(ctx);
        true
    }

    /// Escape: the box goes back to its usual words. False when none shows.
    pub(super) fn drop_suggestion(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        if self.suggested().is_none() || self.has_draft(ctx) {
            return false;
        }
        self.dropped_suggestion = self.state.suggestion.clone();
        self.show_placeholder(ctx);
        ctx.notify();
        true
    }

    pub fn state(&self) -> &ComposerState {
        &self.state
    }

    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        for editor in [&self.editor, &self.edit_editor, &self.filter_editor] {
            ctx.update_view(editor, |editor, ectx| editor.set_theme(theme, ectx));
        }
        ctx.notify();
    }

    /// Put the caret in the message field.
    pub fn focus(&mut self, ctx: &mut ViewContext<Self>) {
        self.stop = None;
        self.focus_field(ctx);
        ctx.notify();
    }

    /// Nothing is typed or open here, so a number key can answer a question.
    /// Asked of each view: a query of the whole subtree would borrow the
    /// presenter, which is busy delivering the key.
    pub fn is_idle(&self, app: &AppContext) -> bool {
        let here = self.editor.as_ref(app).is_focused(app) || self.focus_handle.is_focused(app);
        here && self.menu.is_none() && self.editing.is_none() && !self.has_draft(app)
    }

    /// Escape left the field, and the keyboard is on nothing else in the box.
    pub fn was_left(&self, app: &AppContext) -> bool {
        self.focus_handle.is_focused(app) && self.menu.is_none() && self.stop.is_none()
    }

    #[cfg(test)]
    pub(crate) fn field_ids(&self) -> [EntityId; 3] {
        [&self.editor, &self.edit_editor, &self.filter_editor].map(|field| field.id())
    }

    pub fn insert_text(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.insert_text_at_cursor(text, ectx)
        });
        self.focus(ctx);
    }

    pub fn attach(&mut self, paths: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
        if self.guest {
            return;
        }
        for path in paths {
            match self.attachments.add(path.clone(), false) {
                Added::New => {
                    self.recent.retain(|recent| *recent != path);
                    self.recent.insert(0, path.clone());
                    self.recent.truncate(MAX_RECENT);
                    self.look_at(path, ctx)
                }
                Added::Already => {}
                Added::Full => self.say_full(),
            }
        }
        self.changed(ctx);
    }

    pub(super) fn is_guest(&self) -> bool {
        self.guest
    }

    pub(super) fn has_picture(&self) -> bool {
        self.attachments.items().iter().any(|item| item.picture.is_some())
    }

    pub(super) fn add_made(&mut self, path: PathBuf) -> Added {
        let added = self.attachments.add(path, true);
        if added == Added::Full {
            self.say_full();
        }
        added
    }

    /// Hand over what is typed and attached, leaving the box empty.
    pub fn take_draft(&mut self, ctx: &mut ViewContext<Self>) -> Draft {
        self.save_comment(ctx);
        self.stop_dictation();
        let (shown, chips) = self.shown_chips(ctx);
        let draft = Draft {
            text: self.named_text(ctx),
            files: self.attachments.take(),
            links: std::mem::take(&mut self.links),
            quotes: std::mem::take(&mut self.quotes),
            shown,
            chips,
        };
        self.send_when_written = None;
        self.put_text("", ctx);
        self.changed(ctx);
        draft
    }

    /// What is typed and attached now. Pasted data still being written is not
    /// in it.
    pub fn draft(&self, app: &impl ViewAsRef) -> Draft {
        // A file of the person's own is there while it is still looked at.
        let ready = self.attachments.items().iter().filter(|item| !(item.writing && item.pasted));
        let (shown, chips) = self.shown_chips(app);
        Draft {
            text: self.named_text(app),
            files: ready.map(|item| item.path.clone()).collect(),
            links: self.links.clone(),
            quotes: self.quotes.clone(),
            shown,
            chips,
        }
    }

    pub fn restore_draft(&mut self, draft: Draft, ctx: &mut ViewContext<Self>) {
        match draft.shown {
            Some(shown) => self.put_text_with_chips(&shown, draft.chips, ctx),
            None => self.put_text(&draft.text, ctx),
        }
        self.links = draft.links;
        self.quotes = draft.quotes;
        self.attach(draft.files, ctx);
        let pastes = draft::paste_dir();
        self.attachments.own_those_in(&pastes);
    }

    /// Whether typing goes to the message.
    /// Typing here, with nothing open that Escape would close first.
    pub fn escape_leaves(&self, app: &AppContext) -> bool {
        self.has_focus(app)
            && self.menu.is_none()
            && self.stop.is_none()
            && self.editing.is_none()
            && self.commenting.is_none()
            && self.slash_open(app).is_none()
            && (self.suggested().is_none() || self.has_draft(app))
            && !self.editor.as_ref(app).mention_active()
    }

    pub fn has_focus(&self, app: &AppContext) -> bool {
        self.editor.as_ref(app).is_focused(app) || self.focus_handle.is_focused(app)
    }

    /// Put a sent message back to be changed, before anything typed since.
    pub fn take_back(&mut self, text: &str, files: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
        let typed = self.text(ctx);
        let (mut quotes, text) = super::quotes::split(text);
        quotes.append(&mut self.quotes);
        self.quotes = quotes;
        let text = match typed.trim() {
            "" => text.to_string(),
            _ => format!("{text}\n\n{typed}"),
        };
        self.put_text(&text, ctx);
        self.attach(files, ctx);
        self.focus(ctx);
    }

    // What the person does.

    pub fn send(&mut self, steer: bool, ctx: &mut ViewContext<Self>) {
        if self.send_when_heard(steer) {
            self.changed(ctx);
            return;
        }
        self.save_comment(ctx);
        let text = self.named_text(ctx).trim().to_string();
        let steer = steer && self.state.working && self.state.can_steer;
        if text.is_empty() && self.goes_bare() {
            // "Send now" on the first waiting message has the same chord.
            if steer {
                if let Some(id) = self.waiting().first().map(|entry| entry.id) {
                    self.send_now(id, ctx);
                }
            }
            return;
        }
        // A Dragent command sent from the box: read now, when the person
        // presses Enter or the send button, never sooner.
        if !self.guest && self.goes_bare() {
            if let Some(parsed) = super::slash::parse(&text, &self.state) {
                match parsed {
                    Parsed::Run(command) => {
                        ctx.emit(ComposerEvent::Command(command));
                        self.put_text("", ctx);
                        self.send_when_written = None;
                        self.slash_dismissed = None;
                        self.notice = None;
                        self.stop = None;
                        self.focus_field(ctx);
                        self.changed(ctx);
                    }
                    Parsed::OpenMenu(menu) => {
                        if menu::available(&self.state, menu) {
                            self.put_text("", ctx);
                            self.toggle_menu(menu, ctx);
                        } else {
                            self.notice = Some(crate::i18n::translate(
                                "chat.slash.nothing-to-pick",
                                "There is nothing to pick from.",
                            ));
                            self.changed(ctx);
                        }
                    }
                    Parsed::Words(prefix, why) => {
                        self.put_text(&prefix, ctx);
                        self.notice = Some(why);
                        self.focus_field(ctx);
                        self.changed(ctx);
                    }
                    Parsed::Say(words) => {
                        self.notice = Some(words);
                        self.changed(ctx);
                    }
                }
                return;
            }
        }
        if self.attachments.writing() {
            self.send_when_written = Some(steer);
            return;
        }
        if self.wait_for_page(&text, steer, ctx) {
            return;
        }
        self.stop_dictation();
        let files = self.attachments.take();
        let whole = super::quotes::joined(
            &std::mem::take(&mut self.quotes),
            &prompt_with_links(&text, &std::mem::take(&mut self.links)),
        );
        self.send_to_others(&whole, &files, ctx);
        ctx.emit(ComposerEvent::Send { id: Uuid::new_v4(), text: whole, files, steer });
        self.history.push(&text);
        self.put_text("", ctx);
        self.send_when_written = None;
        self.notice = None;
        self.stop = None;
        self.focus_field(ctx);
        self.changed(ctx);
    }

    pub(super) fn waiting(&self) -> &[dragent_host::chat::Waiting] {
        self.state
            .chat
            .as_ref()
            .map_or(&[], |chat| chat.waiting.as_slice())
    }

    pub(super) fn paused(&self) -> Option<&str> {
        self.state.chat.as_ref()?.paused.as_deref()
    }

    pub(super) fn can_send_now(&self) -> bool {
        self.state.working && self.state.can_steer && self.paused().is_none()
    }

    pub(super) fn send_now(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        if !self.can_send_now() || !self.waiting().iter().any(|entry| entry.id == id) {
            return;
        }
        // Save what is half edited first, so that is what gets sent.
        if self.editing.as_ref().is_some_and(|edit| edit.id == id) {
            self.save_edit(ctx);
        }
        ctx.emit(ComposerEvent::SteerWaiting { id });
        self.drop_waiting(id);
    }

    /// Show a removal at once; the tab's next state has the final word.
    fn drop_waiting(&mut self, id: Uuid) {
        if let Some(chat) = &mut self.state.chat {
            chat.waiting.retain(|entry| entry.id != id);
        }
    }

    fn remove_waiting(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        if !self.waiting().iter().any(|entry| entry.id == id) {
            return;
        }
        if self.editing.as_ref().is_some_and(|edit| edit.id == id) {
            self.editing = None;
            self.focus_field(ctx);
        }
        ctx.emit(ComposerEvent::RemoveWaiting { id });
        self.drop_waiting(id);
    }

    pub(super) fn move_waiting(&mut self, id: Uuid, to: usize, ctx: &mut ViewContext<Self>) {
        let Some(chat) = &mut self.state.chat else {
            return;
        };
        let to = to.min(chat.waiting.len().saturating_sub(1));
        if waiting::moved(&mut chat.waiting, id, to) {
            ctx.emit(ComposerEvent::MoveWaiting { id, to });
        }
    }

    pub(super) fn start_edit(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        let Some(original) = self
            .waiting()
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.text.clone())
        else {
            return;
        };
        self.save_comment(ctx);
        ctx.update_view(&self.edit_editor, |editor, ectx| {
            editor.set_text(&original, ectx)
        });
        self.editing = Some(Editing { id, original });
        self.stop = None;
        let hint = crate::i18n::translate("chat.composer.message", "Message");
        ctx.update_view(&self.edit_editor, |editor, ectx| editor.set_placeholder(&hint, ectx));
        ctx.focus(&self.edit_editor);
    }

    pub(super) fn save_edit(&mut self, ctx: &mut ViewContext<Self>) {
        if self.save_comment(ctx) {
            return;
        }
        let Some(edit) = self.editing.take() else {
            return;
        };
        let text = self
            .edit_editor
            .read(ctx, |editor, _| editor.get_text().trim().to_string());
        let entry = self
            .state
            .chat
            .as_mut()
            .and_then(|chat| chat.waiting.iter_mut().find(|entry| entry.id == edit.id));
        if let Some(entry) = entry {
            // Emptying a message keeps it as it was; Remove is for removing.
            let empty = text.is_empty() && entry.files.is_empty();
            if !empty && text != entry.text {
                entry.text = text.clone();
                ctx.emit(ComposerEvent::EditWaiting { id: edit.id, text });
            }
        }
        self.focus_field(ctx);
    }

    pub(super) fn cancel_edit(&mut self, ctx: &mut ViewContext<Self>) {
        if self.cancel_comment(ctx) {
            return;
        }
        self.editing = None;
        self.focus_field(ctx);
    }

    fn follow_editing(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(mut edit) = self.editing.take() else {
            return;
        };
        let current = self
            .edit_editor
            .read(ctx, |editor, _| editor.get_text().to_string());
        match waiting::follow(&mut edit, &current, self.waiting()) {
            Follow::Keep => self.editing = Some(edit),
            Follow::Refresh(text) => {
                ctx.update_view(&self.edit_editor, |editor, ectx| {
                    editor.set_text(&text, ectx)
                });
                self.editing = Some(edit);
            }
            Follow::Gone { unsaved } => {
                if let Some(unsaved) = unsaved {
                    let text = self.text(ctx);
                    let merged = if text.trim().is_empty() {
                        unsaved
                    } else {
                        format!("{text}\n{unsaved}")
                    };
                    self.put_text(&merged, ctx);
                    self.notice = Some(crate::i18n::translate(
                        "chat.composer.already-sent",
                        "That message was already sent. Your changes are in the box below.",
                    ));
                }
                self.focus_field(ctx);
            }
        }
    }

    fn say_full(&mut self) {
        self.notice = Some(crate::i18n::translate_fmt("chat.composer.max-files", "At most {max} files in one message.", &[("max", &MAX_FILES.to_string())]));
    }

    /// Read what an attached path is, and make a large picture fit, off the
    /// interface thread. Sending waits for the picture.
    fn look_at(&mut self, path: PathBuf, ctx: &mut ViewContext<Self>) {
        if let Some(item) = self.attachments.get_mut(&path) {
            item.writing |= pictures::may_change(&path);
        }
        let asked = path.clone();
        let done = crate::bg::run_result(move || Ok(pictures::look(&asked)));
        ctx.spawn(done, move |view, looked, ctx| {
            view.looked_at(path, looked.ok(), ctx)
        });
    }

    fn looked_at(
        &mut self,
        path: PathBuf,
        looked: Option<(draft::Looked, Fitted)>,
        ctx: &mut ViewContext<Self>,
    ) {
        let (looked, fitted) = looked.unwrap_or((Default::default(), Fitted::AsItIs));
        let unwanted = self.unwanted.remove(&path);
        let Some(item) = self.attachments.get_mut(&path) else {
            crate::bg::detach(move || {
                if let Fitted::Made(made) = fitted {
                    draft::delete_paste(&made);
                }
                if unwanted {
                    draft::delete_paste(&path);
                }
            });
            return;
        };
        item.picture = looked.picture;
        item.folder = looked.folder;
        item.writing = false;
        match fitted {
            Fitted::AsItIs => {}
            Fitted::Said(why) => self.notice = Some(why),
            Fitted::Made(made) => {
                let ours = std::mem::replace(&mut item.pasted, true);
                item.path = made;
                if ours {
                    crate::bg::detach(move || draft::delete_paste(&path));
                }
            }
        }
        self.send_if_waiting(ctx);
        self.changed(ctx);
    }

    /// Keep pasted data as a file of its own and attach it.
    fn attach_data(&mut self, name: &str, data: Vec<u8>, ctx: &mut ViewContext<Self>) {
        if self.guest {
            return;
        }
        let path = draft::new_paste_path(name);
        if self.attachments.add(path.clone(), true) == Added::Full {
            self.say_full();
            return;
        }
        let target = path.clone();
        let done = crate::bg::run_result(move || draft::write_private(&target, &data));
        ctx.spawn(done, move |view, written, ctx| {
            view.written(path, written, ctx)
        });
    }

    pub(super) fn written(
        &mut self,
        path: PathBuf,
        written: Result<(), String>,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.unwanted.remove(&path) {
            crate::bg::detach(move || draft::delete_paste(&path));
        } else if self.attachments.get_mut(&path).is_none() {
            // It left with a draft, which still needs it.
        } else if let Err(error) = written {
            log::warn!("could not keep a paste: {error}");
            self.attachments.remove(&path);
            self.send_when_written = None;
            self.notice = Some(crate::i18n::translate("chat.composer.paste-failed", "Couldn't keep what you pasted. Please try again."));
        } else {
            if let Some(item) = self.attachments.get_mut(&path) {
                item.writing = false;
            }
            self.look_at(path, ctx);
        }
        self.send_if_waiting(ctx);
        self.changed(ctx);
    }

    fn send_if_waiting(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.attachments.writing() {
            if let Some(steer) = self.send_when_written.take() {
                self.send(steer, ctx);
            }
        }
    }

    fn remove_file(&mut self, path: PathBuf, ctx: &mut ViewContext<Self>) {
        let Some(item) = self.attachments.remove(&path) else {
            return;
        };
        if item.pasted && item.writing {
            // Deleted when the write lands.
            self.unwanted.insert(item.path);
        } else if item.pasted {
            crate::bg::detach(move || draft::delete_paste(&item.path));
        }
        self.send_if_waiting(ctx);
    }

    fn paste(&mut self, ctx: &mut ViewContext<Self>) {
        let content = ctx.clipboard().read();
        self.paste_content(content, ctx);
    }

    pub(super) fn paste_content(&mut self, content: ClipboardContent, ctx: &mut ViewContext<Self>) {
        // Linux guesses paths from copied text, so they are not files there.
        match draft::classify(&content, !cfg!(target_os = "linux") && !self.guest) {
            Pasted::Files(paths) => self.attach(paths, ctx),
            Pasted::Pictures(images) => {
                for image in images {
                    let name = draft::picture_name(&image);
                    self.attach_data(&name, image.data, ctx);
                }
            }
            Pasted::Large(text) => self.attach_data("pasted-text.txt", text.into_bytes(), ctx),
            Pasted::Text if self.paste_chats(&content.plain_text, ctx) => {}
            Pasted::Text => {
                ctx.update_view(&self.editor, |editor, ectx| editor.paste_clipboard(ectx))
            }
        }
        self.changed(ctx);
    }

    pub(super) fn pick_files(&mut self, folders: bool, ctx: &mut ViewContext<Self>) {
        let mut config =
            warpui_core::platform::file_picker::FilePickerConfiguration::new().allow_multi_select();
        if folders {
            config = config.folders_only();
        }
        ctx.open_file_picker(
            |picked, ctx| match picked {
                Ok(paths) => ctx.dispatch_typed_action_deferred(ComposerAction::AttachPaths(paths)),
                Err(error) => log::warn!("could not pick files: {error}"),
            },
            config,
        );
    }

    /// For the preview window: the `@` list, as typing `@` opens it.
    /// The rows are given: a capture can't wait for a real folder to be read.
    pub(crate) fn preview_mention(
        &mut self,
        rows: Vec<crate::console::mention_popup::MentionEntry>,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.insert_char('@', ectx);
            editor.set_mention_candidates(0, rows, ectx);
        });
        self.changed(ctx);
    }

    /// For the preview window, which only draws a scene as it captures it.
    pub(crate) fn preview_wrap(&mut self, width: f32, ctx: &mut ViewContext<Self>) {
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.schedule_width_reflow(width, ectx)
        });
    }

    /// For the preview window: the `/` menu open, as typing `/` opens it.
    pub(crate) fn preview_slash(&mut self, ctx: &mut ViewContext<Self>) {
        self.put_text("/", ctx);
        self.changed(ctx);
    }

    /// For the preview window: the memory ring with its words showing.
    pub(crate) fn preview_context(&mut self, ctx: &mut ViewContext<Self>) {
        self.stop = Some(Stop::Context);
        ctx.focus_self();
        self.redraw_fields(ctx);
    }

    // Menus.

    pub(crate) fn toggle_menu(&mut self, menu: Menu, ctx: &mut ViewContext<Self>) {
        if self.menu.is_some_and(|open| open.menu == menu) {
            self.close_menu(ctx);
            return;
        }
        if !menu::available(&self.state, menu) {
            return;
        }
        ctx.update_view(&self.editor, |editor, ectx| editor.close_mention(ectx));
        let highlight = match menu {
            Menu::Agent => {
                ctx.update_view(&self.filter_editor, |editor, ectx| {
                    editor.set_text("", ectx)
                });
                ctx.focus(&self.filter_editor);
                let rows = self.model_rows(ctx);
                rows.iter().position(|(id, _)| *id == self.state.model)
            }
            Menu::Access => {
                ctx.focus_self();
                let mut levels = menu::levels(&self.state.agent).into_iter();
                levels.position(|level| level.access == self.state.access)
            }
            Menu::Others => {
                ctx.update_view(&self.filter_editor, |editor, ectx| {
                    editor.set_text("", ectx)
                });
                ctx.focus(&self.filter_editor);
                self.show_other(0);
                None
            }
            Menu::Snooze | Menu::Aside => {
                ctx.focus_self();
                None
            }
            Menu::Project => {
                ctx.focus_self();
                ctx.emit(ComposerEvent::ProjectsWanted);
                self.show_project(0);
                None
            }
        }
        .unwrap_or(0);
        self.menu = Some(OpenMenu { menu, highlight });
        if menu == Menu::Agent {
            self.show_highlight(highlight);
        }
        self.redraw_fields(ctx);
    }

    /// Open the agent menu, for handing this chat over from elsewhere.
    pub fn open_agent_menu(&mut self, ctx: &mut ViewContext<Self>) {
        if self.menu.is_none_or(|open| open.menu != Menu::Agent) {
            self.toggle_menu(Menu::Agent, ctx);
        }
    }

    pub(super) fn close_menu(&mut self, ctx: &mut ViewContext<Self>) {
        if self.menu.take().is_none() {
            return;
        }
        if self.stop.is_some() {
            ctx.focus_self();
        } else {
            self.focus_field(ctx);
        }
        self.redraw_fields(ctx);
    }

    fn scroll_list(&mut self, down: bool, ctx: &mut ViewContext<Self>) {
        let step = |at: usize, len: usize| {
            if down {
                (at + 1).min(len.saturating_sub(1))
            } else {
                at.saturating_sub(1)
            }
        };
        ctx.update_view(&self.editor, |editor, ectx| {
            if let Some((_, _, rows, selected, _)) = editor.chat_mention_menu() {
                let at = step(selected, rows.len());
                editor.set_mention_selected(at, ectx);
            }
        });
    }

    // Plumbing.

    pub(super) fn text(&self, app: &impl ViewAsRef) -> String {
        self.editor.as_ref(app).get_text().to_string()
    }

    /// The text with what `@` picked spelled out, for the agent.
    pub(super) fn named_text(&self, app: &impl ViewAsRef) -> String {
        self.editor.as_ref(app).text_with_named_chips()
    }

    /// The text as shown and its chips, when it has any.
    fn shown_chips(&self, app: &impl ViewAsRef) -> (Option<String>, Vec<KeptChip>) {
        let chips = self.editor.as_ref(app).kept_chips();
        ((!chips.is_empty()).then(|| self.text(app)), chips)
    }

    pub(super) fn put_text_with_chips(
        &mut self,
        text: &str,
        chips: Vec<KeptChip>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.seen_text = text.to_string();
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.set_text_with_chips(text, chips, ectx)
        });
    }

    /// Replace the message field's text (not an edit the person made).
    pub(super) fn put_text(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        self.seen_text = text.to_string();
        ctx.update_view(&self.editor, |editor, ectx| editor.set_text(text, ectx));
    }

    pub(super) fn focus_field(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.focus(&self.editor);
        self.redraw_fields(ctx);
    }

    /// The fields read focus while drawing, so a focus change redraws them.
    pub(super) fn redraw_fields(&mut self, ctx: &mut ViewContext<Self>) {
        for editor in [&self.editor, &self.edit_editor, &self.filter_editor] {
            ctx.update_view(editor, |_, ectx| ectx.notify());
        }
        ctx.notify();
    }

    fn on_editor(&mut self, event: &InputEditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            InputEditorEvent::Changed { text, .. } => {
                if text.len() > self.seen_text.len() + LARGE_PASTE {
                    self.take_large_insert(text.to_string(), ctx);
                } else {
                    self.seen_text = text.to_string();
                }
                self.slash_text_changed(text);
                self.notice = None;
                self.stop = None;
                self.changed(ctx);
            }
            InputEditorEvent::Clicked(_) => {
                self.stop = None;
                self.menu = None;
                self.focus_field(ctx);
            }
            InputEditorEvent::MentionQueryChanged { anchor, query, trigger } => match trigger {
                '$' | '#' => self.search_named(*trigger, *anchor, query.clone(), ctx),
                _ => self.search_mentions(*anchor, query.clone(), ctx),
            },
            InputEditorEvent::MentionAttach { path } => self.attach(vec![path.clone()], ctx),
            InputEditorEvent::MentionPick { kind, payload } => {
                self.on_mention_pick(*kind, payload, ctx)
            }
            InputEditorEvent::MentionMenuChanged => self.changed(ctx),
            InputEditorEvent::MentionClosed => {
                self.link_kind = None;
                self.changed(ctx)
            }
            _ => {}
        }
    }

    /// A paste that did not come through our paste key (the field's menu).
    fn take_large_insert(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        let range = draft::inserted(&self.seen_text, &text);
        if range.len() <= LARGE_PASTE {
            self.seen_text = text;
            return;
        }
        let pasted = text[range.clone()].to_string();
        let rest = format!("{}{}", &text[..range.start], &text[range.end..]);
        self.put_text(&rest, ctx);
        self.attach_data("pasted-text.txt", pasted.into_bytes(), ctx);
    }

    fn on_side_editor(
        &mut self,
        handle: ViewHandle<InputEditor>,
        event: &InputEditorEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        match event {
            InputEditorEvent::Clicked(_) => {
                self.stop = None;
                ctx.focus(&handle);
                self.redraw_fields(ctx);
            }
            InputEditorEvent::Changed { .. } => self.changed(ctx),
            _ => {}
        }
    }

    pub(super) fn view_id(&self) -> EntityId {
        self.view_id
    }

    pub(super) fn position_id(&self) -> String {
        format!("chat-composer-{:?}", self.view_id)
    }

    /// Redraw, and tell the tab if the box's height changed.
    pub(super) fn changed(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.notify();
        ctx.emit(ComposerEvent::Drafted);
        if std::mem::replace(&mut self.measuring, true) {
            return;
        }
        self.measure_after(30, true, ctx);
    }

    /// `again`: if the box isn't on screen yet, look once more later.
    fn measure_after(&mut self, millis: u64, again: bool, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            Timer::after(Duration::from_millis(millis)),
            move |view, _, ctx| {
                view.measuring = false;
                let Some(bounds) = ctx.element_position_by_id(view.position_id()) else {
                    if again {
                        view.measure_after(250, false, ctx);
                    }
                    return;
                };
                if view.wrap_fields(ctx) {
                    // The height is only known once the new lines are drawn.
                    view.changed(ctx);
                    return;
                }
                let height = bounds.height();
                if view
                    .height
                    .is_none_or(|before| (before - height).abs() > 0.5)
                {
                    view.height = Some(height);
                    ctx.emit(ComposerEvent::Resized);
                }
            },
        );
    }

    /// A field learns its width from input events, so text put in by code (a
    /// restored draft) would not wrap until the next key press. True if it moved.
    fn wrap_fields(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let mut moved = false;
        for field in [self.editor.clone(), self.edit_editor.clone()] {
            moved |= ctx.update_view(&field, |editor, ectx| {
                let Some(bounds) = ectx.element_position_by_id(editor.position_id()) else {
                    return false;
                };
                let width = editor.text_layout_width(bounds.width());
                if (editor.layout_width.get() - width).abs() < 1.0 {
                    return false;
                }
                editor.invalidate_visual_lines();
                editor.schedule_width_reflow(width, ectx);
                ectx.notify();
                true
            });
        }
        moved
    }

    pub(super) fn hover(&self, key: impl Into<String>) -> MouseStateHandle {
        self.hovers
            .borrow_mut()
            .entry(key.into())
            .or_default()
            .clone()
    }
}

impl Entity for ChatComposer {
    type Event = ComposerEvent;
}

impl View for ChatComposer {
    fn ui_name() -> &'static str {
        "ChatComposer"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        crate::voice::place(self.view_id, self.render_box(app))
    }
}

impl TypedActionView for ChatComposer {
    type Action = ComposerAction;

    fn handle_action(&mut self, action: &ComposerAction, ctx: &mut ViewContext<Self>) {
        match action {
            ComposerAction::Key(key) => self.on_key(key, ctx),
            ComposerAction::Paste => self.paste(ctx),
            ComposerAction::PasteWords => self.paste_words(ctx),
            ComposerAction::TakeSuggestion => {
                self.take_suggestion(ctx);
            }
            ComposerAction::PutAside => self.put_aside(ctx),
            ComposerAction::BringBack(at) => self.bring_back(*at, ctx),
            ComposerAction::DropAside(at) => self.drop_aside(*at, ctx),
            ComposerAction::ToggleOther(other) => self.toggle_other(other.clone(), ctx),
            ComposerAction::RemoveOther(at) => {
                if *at < self.others.len() {
                    self.others.remove(*at);
                }
            }
            ComposerAction::SendOldest => self.send_oldest(ctx),
            ComposerAction::FocusEditor => self.focus(ctx),
            ComposerAction::Send => {
                // The button does what plain Enter does.
                let turn = self.turn();
                self.send(turn.steer_on_enter, ctx);
            }
            ComposerAction::StopTurn => ctx.emit(ComposerEvent::Stop),
            ComposerAction::OpenAdd => self.open_add(ctx),
            ComposerAction::PickFiles => self.pick_files(false, ctx),
            ComposerAction::AttachPaths(paths) => {
                self.attach(paths.iter().map(PathBuf::from).collect(), ctx)
            }
            ComposerAction::MentionChat { link, title } => self.mention_chat(link, title, ctx),
            ComposerAction::RemoveFile(path) => self.remove_file(path.clone(), ctx),
            ComposerAction::RemoveLink(at) => {
                if *at < self.links.len() {
                    self.links.remove(*at);
                }
            }
            ComposerAction::CommentQuote(at) => self.comment_on(*at, ctx),
            ComposerAction::GoToQuote(at) => {
                if let Some(words) = self.quotes.get(*at) {
                    ctx.emit(ComposerEvent::GoToQuote(words.clone()));
                }
            }
            ComposerAction::RemoveQuote(at) => {
                self.cancel_comment(ctx);
                if *at < self.quotes.len() {
                    self.quotes.remove(*at);
                }
            }
            ComposerAction::OpenFile(path) => ctx.emit(ComposerEvent::OpenFile(path.clone())),
            ComposerAction::ToggleMenu(menu) => {
                self.stop = None;
                self.toggle_menu(*menu, ctx);
            }
            ComposerAction::CloseMenu => self.close_menu(ctx),
            ComposerAction::Pick(pick) => self.pick(pick.clone(), ctx),
            ComposerAction::AgentMenu(act) => self.on_agent_menu(act, ctx),
            ComposerAction::ClearSearch => {
                ctx.update_view(&self.filter_editor, |editor, ectx| editor.set_text("", ectx));
                ctx.focus(&self.filter_editor);
            }
            ComposerAction::Scroll { down } => self.scroll_list(*down, ctx),
            ComposerAction::Resume => {
                if let Some(chat) = &mut self.state.chat {
                    if chat.paused.take().is_some() {
                        ctx.emit(ComposerEvent::ResumeWaiting);
                    }
                }
            }
            ComposerAction::SendNow(id) => self.send_now(*id, ctx),
            ComposerAction::Edit(id) => self.start_edit(*id, ctx),
            ComposerAction::RemoveWaiting(id) => self.remove_waiting(*id, ctx),
            ComposerAction::SaveEdit => self.save_edit(ctx),
            ComposerAction::CancelEdit => self.cancel_edit(ctx),
            ComposerAction::Move { id, to } => self.move_waiting(*id, *to, ctx),
            ComposerAction::MentionPick(index) => {
                ctx.update_view(&self.editor, |editor, ectx| {
                    editor.pick_mention_index(*index, ectx)
                });
                self.focus_field(ctx);
            }
            ComposerAction::MentionHover(index) => {
                ctx.update_view(&self.editor, |editor, ectx| {
                    editor.set_mention_selected(*index, ectx)
                });
            }
            ComposerAction::SlashPick(index) => self.pick_slash_index(*index, ctx),
            ComposerAction::SlashHover(index) => {
                if self.slash_open(ctx).is_some_and(|(_, rows, _)| *index < rows.len()) {
                    self.slash_selected = *index;
                }
            }
            ComposerAction::SlashScroll { down } => {
                if let Some((_, rows, selected)) = self.slash_open(ctx) {
                    self.slash_selected = menu::step(selected, rows.len(), *down);
                }
            }
            ComposerAction::Mic => self.toggle_dictation(ctx),
            ComposerAction::Dictate => {
                if crate::voice::keys::pressed() {
                    self.toggle_dictation(ctx);
                }
            }
        }
        self.changed(ctx);
    }
}
