//! A question asked beside the conversation: a small chat of its own, which
//! knows what was said so far and changes nothing in the main one.

use std::sync::Arc;

use dragent_host::chat::{Access, Chat, ChatAnswer, ChatRequest, ChatState, More};
use uuid::Uuid;
use warpui::elements::{
    ChildView, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement, Point,
};
use warpui::geometry::vector::Vector2F;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, ReadView,
    SizeConstraint, UpdateView, ViewAsRef, ViewContext, ViewHandle,
};
use warpui_core::event::{DispatchedEvent, Event};

use super::acts::{Act, Tell};
use super::link::CloseHandle;
use super::state::SEEN_ALL;
use super::welcome::Look;
use super::view::{in_background, ChatTabEvent, ChatTabView, Opening};
use super::Address;
use crate::chat::composer::{ChatComposer, ComposerEvent};
use crate::chat::pages::beside::{Beside, Split};
use crate::chat::pages::element::{Ask, PageAct};
use crate::icons::AppIcon;

/// What the side chat's head and keys ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum SideAct {
    /// Make it a chat of its own, in its own tab.
    Keep,
    /// Put it away; it can be opened again.
    Close,
    /// Open the one put away last.
    Reopen,
    /// The keys: open one, or put it away.
    Toggle,
    /// Another one, which knows the conversation as it is now.
    New,
    /// Fold the list of side chats out or in.
    List,
    /// Show this one.
    Show(Uuid),
    /// Quote it in the main chat's message.
    AddToChat,
    /// Ask whether to delete it, do it, or don't.
    AskDelete,
    Delete,
    KeepIt,
    /// Back to the main message box.
    FocusMain,
    /// The pane has another size.
    Fits,
}

/// The side chats of one tab.
#[derive(Default)]
pub(super) struct Side {
    pub view: Option<ViewHandle<ChatTabView>>,
    /// The record of the one shown, or shown last.
    pub chat: Option<Chat>,
    /// Every one there is, the newest first.
    pub all: Vec<Chat>,
    /// It is shown beside the conversation.
    pub open: bool,
    /// The host was asked for it and hasn't answered yet.
    pub asking: bool,
    /// The chats on record were looked at already.
    pub looked: bool,
    /// The list of them is folded out.
    pub listing: bool,
    /// The person is asked whether to delete it.
    pub deleting: bool,
    pub split: Split,
    /// Words to put in its message box once it opens.
    quote: Option<String>,
    /// A question to ask in it as soon as it opens.
    question: Option<String>,
    /// Stops its agent when this tab goes.
    close: Option<CloseHandle>,
    /// The same for those left while they worked.
    left: Vec<CloseHandle>,
}

impl Drop for Side {
    fn drop(&mut self) {
        for close in self.close.take().into_iter().chain(self.left.drain(..)) {
            close.close();
        }
    }
}

impl ChatTabView {
    /// `/side`: ask `question` beside the conversation right away.
    pub(super) fn ask_side_question(&mut self, question: String, ctx: &mut ViewContext<Self>) {
        if self.no_side_chat(ctx) {
            return;
        }
        self.side.question = Some(question);
        self.ask_aside(None, ctx);
    }

    fn put_question_to_side(&mut self, ctx: &mut ViewContext<Self>) {
        let (Some(view), Some(text)) = (self.side.view.clone(), self.side.question.take()) else {
            return;
        };
        let ask = ComposerEvent::Send { id: Uuid::new_v4(), text, files: Vec::new(), steer: false };
        view.update(ctx, |side, ctx| side.from_box(ask, ctx));
    }

    /// Why there can be no side chat, told to the person. False when there can.
    fn no_side_chat(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let why = if self.is_side() {
            crate::i18n::translate("chat.side.no-nesting", "A side chat can't have side chats of its own.")
        } else if self.chat.id().is_none() || self.chat.is_blank() {
            crate::i18n::translate("chat.side.not-yet", "Side chats start after the first message.")
        } else {
            return false;
        };
        self.notice = Some(why);
        ctx.notify();
        true
    }

    /// Ask a question beside the conversation, with `quote` in its message
    /// box: in the side chat that is open, or a new one, which knows the
    /// conversation as it is now. With nothing to ask, the last one opens.
    pub fn ask_aside(&mut self, quote: Option<String>, ctx: &mut ViewContext<Self>) {
        if self.no_side_chat(ctx) {
            return;
        }
        if quote.is_some() {
            self.side.quote = quote;
        }
        if self.side.asking {
            return;
        }
        let asks = self.side.quote.is_some() || self.side.question.is_some();
        let last = self.side.chat.clone().or_else(|| self.side.all.first().cloned());
        match last {
            Some(chat) if self.side.open || !asks => self.show_side(chat, ctx),
            _ => self.new_side(ctx),
        }
    }

    fn new_side(&mut self, ctx: &mut ViewContext<Self>) {
        if self.side.asking || self.no_side_chat(ctx) {
            return;
        }
        let Some(chat) = self.chat.id() else { return };
        self.side.asking = true;
        self.link.side(chat);
    }

    pub(super) fn sided(&mut self, made: Result<Chat, String>, ctx: &mut ViewContext<Self>) {
        self.side.asking = false;
        match made {
            Ok(chat) => self.show_side(chat, ctx),
            Err(why) => {
                self.side.question = None;
                self.side.quote = None;
                self.notice = Some(why);
                ctx.notify();
            }
        }
    }

    pub(super) fn side_act(&mut self, act: SideAct, ctx: &mut ViewContext<Self>) {
        self.side.deleting = act == SideAct::AskDelete;
        match act {
            SideAct::Keep => self.keep_side_as_chat(ctx),
            SideAct::Close => self.close_side(ctx),
            SideAct::Reopen => self.ask_aside(None, ctx),
            SideAct::Toggle if self.side.open => self.close_side(ctx),
            SideAct::Toggle => self.ask_aside(None, ctx),
            SideAct::New => self.new_side(ctx),
            SideAct::List => self.side.listing = !self.side.listing,
            SideAct::Show(id) => {
                let chat = self.side.all.iter().find(|chat| chat.id == id).cloned();
                if let Some(chat) = chat {
                    self.show_side(chat, ctx);
                }
            }
            SideAct::AddToChat => {
                let told = self.side.view.as_ref().and_then(|view| view.as_ref(ctx).told_in_short());
                if let Some(told) = told {
                    self.quote(&told, ctx);
                }
            }
            SideAct::AskDelete | SideAct::KeepIt | SideAct::Fits => {}
            SideAct::Delete => self.delete_side(ctx),
            SideAct::FocusMain => self.focus_box(ctx),
        }
        ctx.notify();
    }

    /// The open side chat's message box, for the keys.
    pub(super) fn side_box(&self, app: &AppContext) -> Option<ViewHandle<ChatComposer>> {
        let view = self.side.view.as_ref().filter(|_| self.side.open)?;
        Some(view.as_ref(app).message_box.clone())
    }

    /// The way back to side chats put away.
    pub(super) fn side_to_reopen(&self, look: &Look<'_>) -> Option<Box<dyn Element>> {
        if self.side.open || self.side.all.is_empty() || self.is_side() || self.chat.viewing().is_some() {
            return None;
        }
        let label = match self.side.all.len() {
            1 => crate::i18n::translate("chat.side.name", "Side chat"),
            count => crate::i18n::translate_fmt(
                "chat.side.reopen-many",
                "{count} side chats",
                &[("count", &count.to_string())],
            ),
        };
        let act = Act::Side(SideAct::Reopen);
        Some(super::control::floating(look, "side-chats", AppIcon::LayoutRight, label, act))
    }

    /// A page wants the place beside the conversation.
    pub(super) fn side_gives_way(&mut self, ctx: &mut ViewContext<Self>) {
        if self.side.open {
            self.side.open = false;
            ctx.notify();
        }
    }

    /// The chats on record, to offer a side chat again after a restart.
    pub(super) fn look_for_side(&mut self, ctx: &mut ViewContext<Self>) {
        if self.side.looked {
            return;
        }
        if self
            .chat
            .chat()
            .is_some_and(|chat| chat.more.side_of.is_some())
        {
            return;
        }
        let Some(main) = self.chat.id() else {
            return;
        };
        self.side.looked = true;
        let host = self.host.clone();
        in_background(
            ctx,
            move || match host.chat(ChatRequest::List) {
                Ok(ChatAnswer::Chats { mut chats }) => {
                    chats.retain(|chat| chat.more.side_of == Some(main));
                    chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at_ms));
                    chats
                }
                _ => Vec::new(),
            },
            |view, found, ctx| {
                for chat in found {
                    if view.side.all.iter().all(|held| held.id != chat.id) {
                        view.side.all.push(chat);
                    }
                }
                ctx.notify();
            },
        );
    }

    fn show_side(&mut self, chat: Chat, ctx: &mut ViewContext<Self>) {
        if self.side.chat.as_ref().is_some_and(|shown| shown.id != chat.id) {
            self.put_side_away(ctx);
        }
        self.side.listing = false;
        if self.side.all.iter().all(|held| held.id != chat.id) {
            self.side.all.insert(0, chat.clone());
        }
        self.side.chat = Some(chat.clone());
        if self.side.view.is_none() {
            let opening = Opening {
                // Not a pane of its own, so the phone never takes it for one.
                pane_uuid: Uuid::new_v4(),
                folder: chat.folder.clone(),
                project_root: self.project_root.clone(),
                address: Address {
                    chat: Some(chat.id),
                    agent: chat.agent.clone(),
                    reading: None,
                    seen: SEEN_ALL,
                },
            };
            let host = self.host.clone();
            let (theme, ui, mono) = (self.theme, self.ui, self.mono);
            let view = ctx.add_typed_action_view(move |ctx| {
                ChatTabView::new(opening, host, theme, ui, mono, ctx)
            });
            ctx.subscribe_to_view(&view, |me, _, event, ctx| me.side_event(event.clone(), ctx));
            self.side.close = Some(view.read(ctx, |side, _| side.link.close_handle()));
            self.side.view = Some(view);
        }
        self.side.open = true;
        if let Some(id) = self.pages.open_id() {
            self.page_act(id, PageAct::Close, ctx);
        }
        self.focus_side(ctx);
        if let Some(words) = self.side.quote.take() {
            self.put_quote_in_side(&words, ctx);
        }
        self.put_question_to_side(ctx);
        ctx.notify();
    }

    fn focus_side(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(view) = self.side.view.clone() {
            view.update(ctx, |side, ctx| side.focus_box(ctx));
        }
    }

    fn put_quote_in_side(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        if let Some(view) = self.side.view.clone() {
            view.update(ctx, |side, ctx| {
                side.message_box
                    .update(ctx, |message_box, ctx| message_box.quote(words, ctx))
            });
        }
    }

    fn side_event(&mut self, event: ChatTabEvent, ctx: &mut ViewContext<Self>) {
        match event {
            passed @ (ChatTabEvent::OpenChat(..)
            | ChatTabEvent::OpenFile { .. }
            | ChatTabEvent::OpenDiff { .. }
            | ChatTabEvent::OpenLink(_)
            | ChatTabEvent::NewChatAbout { .. }
            | ChatTabEvent::NewChatSaying { .. }
            | ChatTabEvent::ProjectsWanted
            | ChatTabEvent::MoveTo(_)
            | ChatTabEvent::RunInTerminal { .. }
            | ChatTabEvent::Install { .. }
            | ChatTabEvent::SignIn { .. }) => ctx.emit(passed),
            ChatTabEvent::Changed => {
                self.note_side(ctx);
                ctx.notify();
            }
            ChatTabEvent::QuoteInMain(words) => self.quote(&words, ctx),
            // The window draws its open picture too.
            ChatTabEvent::ViewerChanged => ctx.emit(ChatTabEvent::ViewerChanged),
            _ => {}
        }
    }

    /// It becomes an ordinary chat, in a tab of its own.
    fn keep_side_as_chat(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.side.chat.clone() else {
            return;
        };
        self.link.ask(ChatRequest::KeepSide { chat: chat.id });
        let address = Address {
            chat: Some(chat.id),
            agent: chat.agent.clone(),
            reading: None,
            seen: SEEN_ALL,
        };
        ctx.emit(ChatTabEvent::OpenChat(address, Some(chat.folder.clone())));
        self.forget_side(chat.id);
        ctx.notify();
    }

    /// It is no side chat of this one any more.
    fn forget_side(&mut self, id: Uuid) {
        self.side.all.retain(|chat| chat.id != id);
        self.side.chat = None;
        self.side.view = None;
        self.side.close = None;
        self.side.open = false;
        self.side.listing = false;
    }

    /// Bring the record of the one shown up to date: its own view knows best.
    fn note_side(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(now) = self
            .side
            .view
            .as_ref()
            .and_then(|view| view.as_ref(ctx).chat.chat().cloned())
        else {
            return;
        };
        for held in &mut self.side.all {
            if held.id == now.id {
                *held = now.clone();
            }
        }
        self.side.chat = Some(now);
    }

    /// Let the one shown go: deleted when nothing was asked or written in it,
    /// else kept, with its agent stopped unless it is at work.
    fn put_side_away(&mut self, ctx: &mut ViewContext<Self>) {
        self.note_side(ctx);
        let (Some(view), Some(now)) = (self.side.view.take(), self.side.chat.clone()) else {
            return;
        };
        let (draft, unused) = {
            let side = view.as_ref(ctx);
            let draft = side.message_box.as_ref(ctx).draft(ctx);
            let silent = side.chat.is_blank() || (!side.chat.loaded() && now.title.is_empty());
            // Before the saved draft is read, an empty box says nothing.
            let ready = side.keeper.ready;
            let unused = ready && silent && draft.text.trim().is_empty() && draft.files.is_empty();
            (ready.then_some(draft), unused)
        };
        let close = self.side.close.take();
        if unused {
            self.forget_side(now.id);
            return self.delete_chat_of_side(now.id);
        }
        if let Some(draft) = draft {
            crate::bg::detach(move || super::drafts::keep(now.id, None, &draft));
        }
        let at_work = matches!(
            now.state,
            ChatState::Starting | ChatState::Working | ChatState::NeedsYou
        );
        match close {
            Some(close) if at_work => self.side.left.push(close),
            Some(close) => close.close(),
            None => {}
        }
    }

    fn delete_chat_of_side(&self, id: Uuid) {
        let host = self.host.clone();
        crate::bg::detach(move || {
            super::drafts::forget(id);
            let _ = host.chat(ChatRequest::Delete { chat: id });
        });
    }

    fn delete_side(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.side.chat.clone() else {
            return;
        };
        self.forget_side(chat.id);
        self.delete_chat_of_side(chat.id);
        self.focus_box(ctx);
    }

    fn close_side(&mut self, ctx: &mut ViewContext<Self>) {
        self.put_side_away(ctx);
        self.side.open = false;
        self.focus_box(ctx);
        ctx.notify();
    }

    /// Whether Escape typed in this side chat is meant for nothing inside it.
    fn escape_leaves(&self, app: &AppContext) -> bool {
        self.message_box.as_ref(app).escape_leaves(app)
            && self.pages.way_back().is_none()
            && self.chat.viewing().is_none()
            && self.control.find_field().is_none()
    }

    /// This is itself a side chat: it has none of its own.
    pub(super) fn is_side(&self) -> bool {
        self.chat.chat().is_some_and(|chat| chat.more.side_of.is_some())
    }

    /// The conversation with the side chat beside it, as a page would be.
    pub(super) fn with_side(
        &self,
        conversation: Box<dyn Element>,
        look: &Look<'_>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let Some(view) = &self.side.view else {
            return conversation;
        };
        if !self.side.open || self.pages.open_id().is_some() {
            return conversation;
        }
        let column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.side_head(look, app))
            .with_child(Expanded::new(1.0, ChildView::new(view).finish()).finish())
            .finish();
        let body = EscapeBack {
            child: column,
            view: view.clone(),
            tell: self.tell.clone(),
        }
        .finish();
        let ask: Ask = Arc::new(|_| {});
        Beside::new(conversation, body, self.side.split.clone(), ask, look.theme).finish()
    }

    /// For the interface previews: the side chat open with a quote in it.
    pub(crate) fn preview_side(&mut self, ctx: &mut ViewContext<Self>) {
        let now = super::view::now_ms();
        let chat = Chat {
            id: Uuid::from_u128(8),
            workspace: None,
            folder: self.folder.clone(),
            agent: "claude".into(),
            account: "system".into(),
            session: None,
            title: "A smaller question".into(),
            model: None,
            effort: None,
            access: Access::Plan,
            created_at_ms: now,
            updated_at_ms: now,
            state: ChatState::Idle,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more: More {
                side_of: self.chat.id(),
                ..Default::default()
            },
        };
        self.side.all.push(Chat { id: Uuid::from_u128(9), title: "What does step 3 point at?".into(), ..chat.clone() });
        self.show_side(chat, ctx);
        self.put_quote_in_side("why is the tour so long?", ctx);
    }
}

/// Escape in the side chat goes back to the main message box, unless
/// something inside the side chat wants it first.
struct EscapeBack {
    child: Box<dyn Element>,
    view: ViewHandle<ChatTabView>,
    tell: Tell,
}

impl Element for EscapeBack {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        if let Event::KeyDown {
            keystroke,
            is_composing: false,
            ..
        } = event.raw_event()
        {
            let plain = !keystroke.cmd && !keystroke.ctrl && !keystroke.alt && !keystroke.meta;
            if plain
                && keystroke.key == "escape"
                && self.view.read(app, |side, app| side.escape_leaves(app))
            {
                self.tell.act(Act::Side(SideAct::FocusMain));
                return true;
            }
        }
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}
