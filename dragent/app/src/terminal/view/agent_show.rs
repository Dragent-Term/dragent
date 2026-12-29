//! What the blocks of a terminal's agent show beside words: pictures, videos
//! and files, live pages, and what each step did. The viewer over the window
//! is the chat's own, as is all that can be done in it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use warpui::elements::Element;
use warpui::geometry::vector::Vector2F;
use warpui::{UpdateView, ViewContext, ViewHandle};

use super::actions::{BlockAct, TerminalAction};
use super::agent_back::{host, Back};
use super::agent_pages::BlockPages;
use super::TerminalView;
use crate::chat::actions::ChatAction;
use crate::chat::from_events::Conversation;
use crate::chat::tab::acts::{Act, Tell};
use crate::chat::tab::image_sites;
use crate::chat::tab::picture_host::{in_background, note_field, PictureHost};
use crate::chat::tab::pictures::PictureBook;
use crate::terminal::suggestion::shown::pictures_of;
use crate::terminal::suggestion::Suggestion;
use crate::workspace::InputEditor;

/// What the steps of one block did.
pub(crate) enum Log {
    Reading,
    Here(Box<Conversation>),
    /// Why it can't be shown.
    Gone(String),
}

/// Words selected in a block, and from where to where, seen from its corner.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chosen {
    pub turn: u64,
    pub words: String,
    pub from: Vector2F,
    pub to: Vector2F,
}

/// Where the pointer was pressed last: in which block, where that stands in
/// the window, and where it went from there.
#[derive(Clone, Copy)]
pub(crate) struct Press {
    pub turn: u64,
    pub block: Vector2F,
    pub from: Vector2F,
    pub to: Vector2F,
}

pub(crate) type Pressed = Rc<Cell<Option<Press>>>;

/// Words are being selected, up to `at` in the window. The block itself
/// doesn't hear the pointer then.
pub(super) fn dragged_to(pressed: &Pressed, at: Vector2F) {
    pressed.set(pressed.get().map(|press| Press { to: at, ..press }));
}

pub(crate) struct AgentShow {
    pub book: PictureBook,
    pub tell: Tell,
    heard: Option<async_channel::Receiver<Act>>,
    note: Option<ViewHandle<InputEditor>>,
    /// The window draws a picture over itself.
    over_window: bool,
    pub pages: BlockPages,
    pub logs: HashMap<u64, Log>,
    /// The steps that show what they did, and what is open in them.
    pub open: RefCell<HashSet<String>>,
    pub back: Option<Back>,
    pub chosen: Option<Chosen>,
    pub pressed: Pressed,
}

impl Default for AgentShow {
    fn default() -> Self {
        let (tell, heard) = Tell::new();
        Self {
            // Every path is made whole before it comes here.
            book: PictureBook::new(PathBuf::new()),
            tell,
            heard: Some(heard),
            note: None,
            over_window: false,
            pages: BlockPages::default(),
            logs: HashMap::new(),
            open: RefCell::default(),
            back: None,
            chosen: None,
            pressed: Pressed::default(),
        }
    }
}

/// In [`AgentShow::open`] while step `id` of block `turn` shows what it did.
pub(crate) fn step_key(turn: u64, id: &str) -> String {
    format!("step:{turn}:{id}")
}

impl PictureHost for TerminalView {
    fn book(&mut self) -> &mut PictureBook {
        &mut self.agent_show.book
    }

    fn queue(&self) -> Tell {
        self.agent_show.tell.clone()
    }

    fn pin_note(&self) -> Option<ViewHandle<InputEditor>> {
        self.agent_show.note.clone()
    }

    fn picture_changed(&mut self, ctx: &mut ViewContext<Self>) {
        let over = self.agent_show.book.viewing();
        if std::mem::replace(&mut self.agent_show.over_window, over) || over {
            // The window draws it, so the window has to hear.
            ctx.emit(());
        }
        ctx.notify();
    }

    fn tiles_changed(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.notify();
    }

    fn back_to_writing(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.focus_self();
    }

    fn add_to_message(&mut self, file: PathBuf, words: String, ctx: &mut ViewContext<Self>) {
        self.put_in_box(&words, vec![file], ctx);
    }

    fn open_web_page(&mut self, url: String, ctx: &mut ViewContext<Self>) {
        self.open_web_link(url, ctx);
    }
}

impl TerminalView {
    /// Hear what is clicked in the blocks' pictures and pages.
    pub(crate) fn listen_to_blocks(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(heard) = self.agent_show.heard.take() {
            ctx.spawn_stream_on_main_thread(
                heard,
                |view, act, ctx| view.show_act(act, ctx),
                |_, _| {},
            );
        }
    }

    fn show_act(&mut self, act: Act, ctx: &mut ViewContext<Self>) {
        let tell = self.agent_show.tell.clone();
        match act {
            Act::LoadPicture(path) => {
                self.agent_show.book.load(path, &tell);
                self.picture_changed(ctx);
            }
            Act::PictureLoaded(path, state, bytes) => {
                self.agent_show.book.loaded(path, state, bytes);
                self.picture_changed(ctx);
            }
            Act::AllowPictures { all, site, always } => {
                if always {
                    image_sites::allow(site);
                }
                for path in all {
                    self.agent_show.book.load(path, &tell);
                }
                self.picture_changed(ctx);
            }
            Act::OpenPicture { all, at } => {
                let (all, at) = self.every_picture(all, at);
                self.view_pictures(all, at, ctx);
            }
            Act::Viewer(action) => self.viewer_act(action, ctx),
            Act::Media(act) => self.media_act(act, ctx),
            Act::Page(id, act) => self.block_page_act(id, act, ctx),
            Act::Row(action) => self.step_act(action, ctx),
            Act::ReadOut(trouble) => {
                if trouble.is_some() {
                    self.input_notice = trouble;
                }
                ctx.notify();
            }
            // The rest belongs to a chat's tab.
            _ => {}
        }
    }

    pub(crate) fn view_pictures(
        &mut self,
        all: Vec<PathBuf>,
        at: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        let ui = crate::fonts::ui_role(self.mono_family);
        // Made anew each time: the colours may be others now.
        self.agent_show.note = Some(note_field(self.theme, ui, ctx));
        let tell = self.agent_show.tell.clone();
        self.agent_show.book.view(all, at, &tell);
        self.picture_changed(ctx);
    }

    /// The one clicked in `row`, among all that the blocks show.
    fn every_picture(&self, row: Vec<PathBuf>, at: usize) -> (Vec<PathBuf>, usize) {
        let mut all: Vec<PathBuf> = Vec::new();
        for path in self
            .agent_did
            .seen()
            .chain(self.suggestion.as_ref())
            .flat_map(pictures_of)
        {
            if !all.contains(&path) {
                all.push(path);
            }
        }
        match row
            .get(at)
            .and_then(|clicked| all.iter().position(|path| path == clicked))
        {
            Some(at) => (all, at),
            None => (row, at),
        }
    }

    /// What was clicked in what a step did.
    fn step_act(&mut self, action: ChatAction, ctx: &mut ViewContext<Self>) {
        match action {
            ChatAction::Toggle(key) => {
                let open = self.agent_show.open.get_mut();
                if !open.remove(&key) {
                    open.insert(key);
                }
                ctx.notify();
            }
            ChatAction::Copy { key, text } => self.copy_with_confirmation(key, text, ctx),
            ChatAction::OpenLink(url) => self.open_web_link(url, ctx),
            ChatAction::OpenFile(path) => self.open_shown_file(&path, None, ctx),
            ChatAction::OpenFileAt { path, line } => self.open_shown_file(&path, line, ctx),
            ChatAction::OpenDiff { path } => self.open_shown_file(Path::new(&path), None, ctx),
            _ => {}
        }
    }

    fn open_shown_file(&mut self, path: &Path, line: Option<u32>, ctx: &mut ViewContext<Self>) {
        let folder = self.cwd(ctx);
        let line = line.map(|line| format!(":{line}")).unwrap_or_default();
        self.open_target(&format!("{}{line}", path.display()), &folder, ctx);
    }

    pub(crate) fn act_on_agent_block(
        &mut self,
        turn: u64,
        act: BlockAct,
        ctx: &mut ViewContext<Self>,
    ) {
        match act {
            BlockAct::AskBack | BlockAct::Stay | BlockAct::Back { .. } | BlockAct::Afresh => {
                self.back_act(turn, act, ctx)
            }
            BlockAct::Open(path) => self.open_shown_file(&path, None, ctx),
            BlockAct::Step(id) => self.show_step(turn, id, ctx),
            BlockAct::ReadAloud => {
                let words = self
                    .agent_card(turn)
                    .map(Suggestion::words_of_answer)
                    .unwrap_or_default();
                self.read_aloud(turn, "block", &words);
            }
            BlockAct::ForgetWords => self.agent_show.chosen = None,
            BlockAct::CopyWords | BlockAct::QuoteWords | BlockAct::ReadWords => {
                let Some(chosen) = self.agent_show.chosen.take() else {
                    return;
                };
                match act {
                    BlockAct::CopyWords => {
                        if self.write_output_clipboard(chosen.words, ctx) {
                            self.show_copied_toast(ctx);
                        }
                    }
                    BlockAct::QuoteWords if !self.suggests() => {
                        self.input_notice = Some(crate::i18n::translate(
                            "terminal.block.agent-off",
                            "The terminal's agent is off. Turn it on in Settings to write to it.",
                        ));
                    }
                    BlockAct::QuoteWords => {
                        ctx.dispatch_typed_action_deferred(TerminalAction::QuoteToAgent {
                            text: chosen.words,
                        });
                    }
                    _ => self.read_aloud(turn, "words", &chosen.words),
                }
            }
        }
        ctx.notify();
    }

    /// Reads `words` of block `turn`, or stops when they are being read.
    #[cfg(not(target_family = "wasm"))]
    fn read_aloud(&self, turn: u64, what: &str, words: &str) {
        use crate::chat::read_aloud;
        use dragent_viewer::terminal::render::markdown_spoken::Spoken;
        let Some(chat) = self.agent_card(turn).map(Suggestion::chat_id) else {
            return;
        };
        let key = format!("{what}:{turn}");
        if read_aloud::is_reading(chat, &key) {
            return read_aloud::stop();
        }
        let tell = self.agent_show.tell.clone();
        read_aloud::start(chat, &key, Spoken::new(words), 0, move |trouble| {
            tell.act(Act::ReadOut(trouble))
        });
    }

    #[cfg(target_family = "wasm")]
    fn read_aloud(&self, _: u64, _: &str, _: &str) {}

    pub(crate) fn agent_card(&self, turn: u64) -> Option<&Suggestion> {
        let above = self.suggestion.as_ref().filter(|card| card.turn == turn);
        above.or_else(|| self.agent_did.get(turn).map(|one| &one.card))
    }

    /// Open what step `id` did, or close it. Its chat is read for it.
    fn show_step(&mut self, turn: u64, id: String, ctx: &mut ViewContext<Self>) {
        let key = step_key(turn, &id);
        if self.agent_show.open.get_mut().remove(&key) {
            return;
        }
        self.agent_show.open.get_mut().insert(key);
        let Some(card) = self.agent_card(turn) else {
            return;
        };
        // One at work has done more since it was read.
        let known = matches!(
            self.agent_show.logs.get(&turn),
            Some(Log::Here(_) | Log::Reading)
        );
        if known && !card.work.busy {
            return;
        }
        let Some((chat, from)) = card.work.at else {
            self.agent_show.logs.insert(
                turn,
                Log::Gone(crate::i18n::translate(
                    "terminal.block.no-details",
                    "What it did here is no longer kept.",
                )),
            );
            return;
        };
        let next = self
            .agent_did
            .seen()
            .chain(self.suggestion.as_ref())
            .skip_while(|card| card.turn != turn)
            .skip(1);
        let until = next
            .filter_map(|card| card.work.at)
            .find(|(other, _)| *other == chat)
            .map(|(_, message)| message);
        let agent = card
            .agent
            .map_or("", |agent| agent.command_key())
            .to_string();
        let folder = self.folder_of(turn, ctx);
        self.agent_show.logs.entry(turn).or_insert(Log::Reading);
        in_background(
            ctx,
            move || host::read(&folder, &agent, chat, from, until),
            move |view, read, ctx| {
                let log = match read {
                    Ok(conversation) => Log::Here(Box::new(conversation)),
                    Err(why) => Log::Gone(why),
                };
                view.agent_show.logs.insert(turn, log);
                ctx.notify();
            },
        );
    }

    /// Where the agent of block `turn` worked: its chat is there.
    pub(crate) fn folder_of(&self, turn: u64, ctx: &ViewContext<Self>) -> PathBuf {
        let known = self
            .agent_card(turn)
            .and_then(|card| card.work.folder.clone());
        known.unwrap_or_else(|| self.cwd(ctx))
    }

    /// Words were selected and let go: those of a block get their bar.
    /// Whether they were of a block.
    pub(crate) fn words_were_chosen(&mut self, words: &str) -> bool {
        let pressed = self.agent_show.pressed.take();
        self.agent_show.chosen = pressed.filter(|_| !words.trim().is_empty()).map(
            |Press {
                 turn,
                 block,
                 from,
                 to,
             }| Chosen {
                turn,
                words: words.to_string(),
                from: from - block,
                to: to - block,
            },
        );
        self.agent_show.chosen.is_some()
    }

    /// Puts words and files into the message to the agent, before what is
    /// written there already, and goes there.
    pub(crate) fn put_in_box(
        &mut self,
        words: &str,
        files: Vec<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.open_ask(ctx);
        self.put_in_agent_box(words, files, ctx);
    }

    /// The open page over the terminal, when there is one.
    pub(crate) fn with_open_page(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        let ui = crate::fonts::ui_role(self.mono_family);
        self.agent_show.pages.over(root, &self.theme, ui)
    }
}
