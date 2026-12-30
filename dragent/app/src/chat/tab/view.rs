//! The Agent chat tab. It draws, and passes on: [`ChatTab`] decides what the
//! news means, [`Link`] talks to the host, the workspace does the rest.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dragent_host::chat::{to_subagent, Access, ChatRequest, ChatState, Job};
use dragent_host::now::Now;
use dragent_host::provider_accounts::Probe;
use uuid::Uuid;
use warpui::elements::{
    ChildAnchor, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex,
    MainAxisAlignment, MainAxisSize,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Point, SizeConstraint,
    Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::r#async::Timer;
use warpui::{
    AfterLayoutContext, AppContext, Entity, EventContext, LayoutContext, PaintContext,
    TypedActionView, View, ViewAsRef, ViewContext, ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::event::{DispatchedEvent, Event};
use warpui_core::scene::Border;

use super::acts::{Act, Tell};
use super::address::Address;
use super::answering::Answering;
use super::control::Control;
use super::keys::Keys;
use super::{pinned, sign_ins};
use super::link::{CloseHandle, Heard, Host, Link, Start};
use super::image_sites;
pub(super) use super::picture_host::in_background;
use super::picture_host::PictureHost as _;
use super::pictures::PictureBook;
use super::remember::{self, Choices, Setup};
use super::rows::{Props, Rows};
use super::side::Side;
use super::state::{agent_name, ChatTab, Happened, News, Order};
use super::welcome::{self, Look};
use crate::chat::actions::ChatAction;
use crate::chat::composer::answers::Answer;
use crate::chat::composer::{
    Account, ChatComposer, ComposerEvent, ComposerFonts, ComposerState, MenuChoice, Place,
    ProjectChoice,
};
use crate::chat::from_events::ChatCard;
use crate::chat::link_cards::LinkCards;
use crate::chat::transcript::Row;
use crate::terminal::view::actions::TerminalAction;
use crate::terminal::view::copied_toast::{CopiedToast, COPIED_TOAST_FOR};
use crate::terminal::view::copy_confirmation::{CopyConfirmation, COPY_CONFIRMATION};
use crate::chat::look;
use crate::theme::Theme;
use crate::workspace::InputEditor;

/// The shortest time between two redraws while text streams in.
const FRAME: Duration = Duration::from_millis(16);

/// What the workspace has to do.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatTabEvent {
    /// Its title, icon, state or chat changed.
    Changed,
    /// Its agent went on to another step.
    Stepped,
    /// It was scrolled: worth saving soon.
    Moved,
    Focused,
    Happened(Happened),
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    OpenDiff {
        path: String,
    },
    OpenLink(String),
    RunInTerminal {
        title: String,
        command: String,
    },
    /// Get what a chat with `agent` needs: answer with
    /// [`ChatTabView::set_installing`].
    Install {
        agent: String,
    },
    /// Sign in with `command`, then say so with [`ChatTabView::signed_in`].
    /// `before`: what was known of the sign-in.
    SignIn {
        agent: String,
        account: Option<Uuid>,
        command: String,
        before: Option<Probe>,
    },
    /// Sign in to Dragent itself.
    DragentSignIn,
    /// A chat made from this one, to show in a tab of its own.
    /// With the folder it works in, when that isn't this one's.
    OpenChat(Address, Option<PathBuf>),
    /// A new chat with `agent`, these words quoted in its message box.
    NewChatAbout { agent: String, words: String },
    /// A new chat with `agent`, this message in its box to be edited.
    NewChatSaying { agent: String, text: String, files: Vec<PathBuf> },
    /// A new chat with each of these agents, the person staying in this one.
    AskOthers(Vec<(String, Beginning)>),
    /// From a side chat: quote these words in the main one.
    QuoteInMain(String),
    /// See [`ChatAction::OpenWorker`].
    OpenWorker(String, Option<PathBuf>),
    OpenTeam(String),
    /// The message about to go wants a picture of the page beside it: answer
    /// with [`ChatTabView::page_came`].
    PageWanted,
    /// The person looks for a project: answer with
    /// [`ChatTabView::projects_came`].
    ProjectsWanted,
    /// Nothing was said yet: go on in this project, or in none.
    MoveTo(Option<PathBuf>),
    /// The picture viewer opened, closed or changed.
    ViewerChanged,
    /// The person wants this chat put away until then.
    Snoozed { until_ms: i64 },
}

/// What a chat tab starts from.
pub struct Opening {
    pub pane_uuid: Uuid,
    pub folder: PathBuf,
    pub project_root: Option<PathBuf>,
    pub address: Address,
}

/// What a new chat is started with from elsewhere, such as the screen that
/// makes a workspace.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beginning {
    pub setup: Setup,
    /// `None`: the one the project uses.
    pub account: Option<String>,
    pub text: String,
    pub files: Vec<PathBuf>,
    /// The team its agent leads.
    pub leads: Option<String>,
}

/// What the tab strip and sidebar show of it.
#[derive(PartialEq)]
pub(super) struct Outline {
    title: String,
    agent: String,
    chat: Option<Uuid>,
    state: ChatState,
    working: bool,
    now: Now,
}

impl Outline {
    fn same_but_steps(&self, other: &Self) -> bool {
        (&self.title, &self.agent, self.chat, &self.state, self.working)
            == (&other.title, &other.agent, other.chat, &other.state, other.working)
    }
}

pub struct ChatTabView {
    pub(super) pane_uuid: Uuid,
    pub(super) folder: PathBuf,
    pub(super) project_root: Option<PathBuf>,
    pub(super) chat: ChatTab,
    pub(super) link: Link,
    pub(super) host: Arc<dyn Host>,
    /// Picked in its replies, in the message box now.
    pub(super) answers: Vec<Answer>,
    /// `None` until read from disk.
    pub(super) choices: Option<Choices>,
    /// The chat is to be created once `choices` is known.
    pub(super) start_waits: bool,
    /// Chosen before the tab opened; for this chat only.
    pub(super) given: Option<Setup>,
    /// The access picked before the chat was made, whichever agent it gets.
    pub(super) access_picked: Option<Access>,
    /// The access `/plan` came from, to go back to.
    pub(super) plan_before: Option<Access>,
    pub(super) leads: Option<String>,
    pub(super) installed: HashMap<String, bool>,
    /// Its agent is being installed now.
    pub(super) installing: bool,
    /// The agents and accounts known to be signed out.
    pub(super) signed_out: HashSet<(String, String)>,
    /// To be picked once it is signed in.
    pub(super) pick_after_sign_in: Option<String>,
    pub(super) learned_efforts: Option<dragent_host::chat::Efforts>,
    /// Each agent's accounts, and the one this folder uses.
    pub(super) accounts: HashMap<String, (Vec<Account>, String)>,
    /// The account picked for this chat, before it starts.
    pub(super) account: Option<String>,
    pub(super) place: Option<Place>,
    /// The projects a new chat can move to.
    pub(super) projects: Vec<ProjectChoice>,
    pub(super) message_box: ViewHandle<ChatComposer>,
    /// The team this chat leads.
    pub(super) crew: super::crew::Lead,
    /// Writes to the subagent on screen.
    pub(super) agent_box: ViewHandle<ChatComposer>,
    /// Keeps what is typed and not sent.
    pub(super) keeper: super::drafts::Keeper,
    pub(super) rows: Rows,
    pub(super) control: Control,
    pub(super) answering: Answering,
    pub(super) commenting: super::commenting::Commenting,
    pub(super) phone: super::phone::Phone,
    pub(super) pictures: PictureBook,
    /// The attached or sent file being looked at.
    pub(super) preview: Option<crate::chat::file_preview::FilePreview>,
    /// Where a pin's note is written while a picture is marked up.
    pub(super) note_field: ViewHandle<InputEditor>,
    pub(super) links: LinkCards,
    pub(super) pages: super::pages::Pages,
    pub(super) side: Side,
    pub(super) highlight: super::highlight::Highlight,
    pub(super) reading: super::reading::Reading,
    pub(super) menu: Option<super::menu::Menu>,
    /// Wanted once all of the conversation is loaded.
    pub(super) whole: Option<super::whole_chat::Whole>,
    /// What background commands wrote to their files.
    pub(super) job_files: super::job_output::Files,
    #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
    pub(super) share: super::share::Share,
    pub(super) mouse: welcome::Mouse,
    pub(super) notice: Option<String>,
    /// The service whose sign-in page is being fetched.
    pub(super) signing_in: Option<String>,
    /// The agent was refused what needs Dragent's account.
    pub(super) needs_account: bool,
    /// Who goes on with the chat from the next message.
    pub(super) hand_over: Option<dragent_host::chat::Successor>,
    /// The new chat starts in Ultracode. It costs much more, so it isn't
    /// remembered for the next one.
    pub(super) starts_ultracode: bool,
    pub(super) compacting: super::compact_first::CompactFirst,
    pub(super) copied: CopyConfirmation,
    pub(super) toast: CopiedToast,
    pub(super) tell: Tell,
    pub(super) theme: Theme,
    pub(super) ui: FamilyId,
    pub(super) mono: FamilyId,
    pub(super) active: bool,
    pub(super) ticking: bool,
    /// A redraw is on its way.
    pub(super) frame_due: bool,
    pub(super) last_frame: Option<(Instant, Duration)>,
    /// [`Self::command_names`] as of this render.
    commands_now: RefCell<Option<Rc<Vec<String>>>>,
    pub(super) move_noted: bool,
    /// The newest entry the host was told the person has seen.
    pub(super) told_seen: u64,
    pub(super) outline: Option<Outline>,
    pub(super) focus: warpui::FocusHandle,
}

impl ChatTabView {
    pub fn new(
        opening: Opening,
        host: Arc<dyn Host>,
        theme: Theme,
        ui: FamilyId,
        mono: FamilyId,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let Address {
            chat: id,
            agent,
            reading,
            seen,
        } = opening.address;
        let is_share_guest = agent == super::address::SHARED_AGENT;
        let chat = match id {
            Some(id) if !is_share_guest => ChatTab::reopened(id, &agent, seen),
            _ => ChatTab::new(&agent),
        };
        let (mut link, woken) = Link::new(host.clone());
        if let Some(id) = id {
            if !is_share_guest {
                link.follow(id, &agent, None);
            }
        }
        let (tell, acts) = Tell::new();
        let message_box = ctx.add_typed_action_view(move |ctx| {
            ChatComposer::new(theme, ComposerFonts { ui, mono }, ctx)
        });
        ctx.subscribe_to_view(&message_box, |view, _, event, ctx| {
            view.from_box(event.clone(), ctx)
        });
        let agent_box = super::to_agent::new_box(theme, ComposerFonts { ui, mono }, ctx);
        let note_field = super::picture_host::note_field(theme, ui, ctx);
        ctx.spawn_stream_on_main_thread(woken, |view, (), ctx| view.woken(ctx), |_, _| {});
        ctx.spawn_stream_on_main_thread(acts, |view, act, ctx| view.act(act, ctx), |_, _| {});
        let find_field = super::find::field(theme, ui, ctx);
        let answering = Answering::new(theme, ui, ctx);
        let commenting = super::commenting::Commenting::new(theme, ui, ctx);
        let (links, found) = LinkCards::new(opening.folder.clone());
        ctx.spawn_stream_on_main_thread(found, |view, (), ctx| view.links_found(ctx), |_, _| {});
        let mut view = ChatTabView {
            pane_uuid: opening.pane_uuid,
            pictures: PictureBook::new(opening.folder.clone()),
            preview: None,
            links,
            pages: Default::default(),
            side: Default::default(),
            highlight: Default::default(),
            reading: Default::default(),
            menu: None,
            whole: None,
            job_files: Default::default(),
            #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
            share: Default::default(),
            folder: opening.folder,
            project_root: opening.project_root,
            chat,
            link,
            host,
            answers: Vec::new(),
            choices: None,
            start_waits: false,
            given: None,
            access_picked: None,
            plan_before: None,
            leads: None,
            installed: HashMap::new(),
            installing: false,
            signed_out: HashSet::new(),
            pick_after_sign_in: None,
            learned_efforts: None,
            accounts: HashMap::new(),
            account: None,
            place: None,
            projects: Vec::new(),
            message_box,
            agent_box,
            crew: Default::default(),
            keeper: Default::default(),
            rows: Rows::new(reading, ctx.handle()),
            control: Control::new(find_field),
            answering,
            commenting,
            note_field,
            phone: Default::default(),
            mouse: Default::default(),
            notice: None,
            signing_in: None,
            needs_account: false,
            hand_over: None,
            starts_ultracode: false,
            compacting: Default::default(),
            copied: CopyConfirmation::default(),
            toast: CopiedToast::default(),
            tell,
            theme,
            ui,
            mono,
            active: true,
            ticking: false,
            frame_due: false,
            last_frame: None,
            commands_now: Default::default(),
            move_noted: false,
            told_seen: 0,
            outline: None,
            focus: ctx.focus_handle(),
        };
        if is_share_guest {
            #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
            view.begin_share_guest(ctx);
        } else {
            view.listen_to_phone(ctx);
            view.listen_to_models(ctx);
            view.load_choices(id.is_none(), ctx);
            view.load_draft(ctx);
            view.check_installed(ctx);
        }
        view.settle(ctx);
        view
    }

    // ── For the workspace ──

    /// Start the chat with a message written elsewhere.
    pub fn begin(&mut self, with: Beginning, ctx: &mut ViewContext<Self>) {
        self.set_up(with.setup, with.account);
        self.leads = with.leads;
        let orders = self
            .chat
            .send(Uuid::new_v4(), with.text, with.files, false, now_ms());
        self.carry_out(orders);
        self.settle(ctx);
    }

    fn set_up(&mut self, setup: Setup, account: Option<String>) {
        self.given = Some(setup);
        self.account = account;
    }

    /// Have the chat ready with what was picked elsewhere, waiting for its
    /// first message. The model and effort are remembered as if picked here.
    pub fn prepare(&mut self, setup: Setup, account: Option<String>, ctx: &mut ViewContext<Self>) {
        let (model, effort) = (setup.model.clone(), setup.effort.clone());
        self.set_up(setup, account);
        self.choose(move |kept| {
            kept.model = model.clone();
            kept.effort = effort.clone();
        });
        self.settle(ctx);
    }

    pub fn pane_uuid(&self) -> Uuid {
        self.pane_uuid
    }

    /// The folder the agent works in.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn project_root(&self) -> Option<PathBuf> {
        self.project_root.clone()
    }

    pub fn title(&self) -> String {
        match self.chat.chat() {
            Some(chat) if !chat.title.trim().is_empty() => chat.title.clone(),
            _ => crate::i18n::translate("chat.tab.title", "Agent chat"),
        }
    }

    /// "claude", "codex".
    pub fn agent(&self) -> &str {
        self.chat.agent()
    }

    pub fn agent_name(&self) -> String {
        self.chat.agent_name()
    }

    pub fn chat_id(&self) -> Option<Uuid> {
        // A guest's copy is no chat of this computer.
        self.chat.id().filter(|_| !self.is_share_guest())
    }

    /// Whether this tab shows a chat someone else shared.
    pub(crate) fn is_share_guest(&self) -> bool {
        self.chat.agent() == super::address::SHARED_AGENT
    }

    /// When this chat is snoozed until, when it is.
    pub fn snoozed_until(&self) -> Option<i64> {
        self.chat.chat().and_then(|chat| chat.more.snoozed_until_ms)
    }

    /// Agents that worked on this chat before, by CLI name.
    pub fn earlier_agents(&self) -> &[String] {
        self.chat.chat().map_or(&[], |chat| &chat.more.earlier)
    }

    /// Something was said in it.
    pub fn has_words(&self) -> bool {
        self.chat.conversation().last_seq() > 0
    }

    pub fn state(&self) -> ChatState {
        self.chat.state()
    }

    pub fn working(&self) -> bool {
        self.chat.working()
    }

    /// What its agent is doing, and what it asks.
    pub fn now(&self) -> &Now {
        self.chat.now()
    }

    /// For the saved layout.
    pub fn address(&self) -> Address {
        Address {
            chat: self.chat_id(),
            agent: self.chat.agent().to_string(),
            reading: self.rows.reading(),
            seen: self.chat.seen(),
        }
    }

    /// Closes the chat on the host, also once this view is gone.
    pub fn close_handle(&self) -> CloseHandle {
        self.link.close_handle()
    }

    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        self.message_box
            .update(ctx, |message_box, ctx| message_box.set_theme(theme, ctx));
        self.agent_box
            .update(ctx, |agent_box, ctx| agent_box.set_theme(theme, ctx));
        self.note_field
            .update(ctx, |field, ctx| field.set_theme(theme, ctx));
        self.control.set_theme(theme, ctx);
        self.answering.set_theme(theme, ctx);
        self.commenting.set_theme(theme, ctx);
        self.pages.set_theme(&theme);
        if let Some(view) = self.side.view.clone() {
            view.update(ctx, |side, ctx| side.set_theme(theme, ctx));
        }
        self.rows.redraw();
        ctx.notify();
    }

    /// Whether the workspace shows it. Hidden, it keeps up without drawing.
    pub fn set_active(&mut self, active: bool, ctx: &mut ViewContext<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if !active {
            self.links.clear_hover();
        }
        if active {
            self.chat.saw_everything();
            self.rows.sync(&self.chat, &self.tell);
            self.rows.shown_again();
            self.told_seen = 0;
            self.note_seen(ctx);
            // Accounts may have been added in Settings meanwhile.
            if !self.is_share_guest() && (self.missing().is_some() || self.chat.is_new()) {
                self.check_installed(ctx);
            }
            self.tick(ctx);
            ctx.notify();
        }
        if let Some(view) = self.side.view.clone() {
            view.update(ctx, |side, ctx| side.set_active(active, ctx));
        }
    }

    // ── What the host says ──

    fn woken(&mut self, ctx: &mut ViewContext<Self>) {
        if self.frame_due {
            return;
        }
        let wait = self.last_frame.map_or(Duration::ZERO, |(at, took)| {
            // Slow news leaves the thread to everything else most of the time.
            FRAME.max(took * 3).saturating_sub(at.elapsed())
        });
        if wait.is_zero() {
            return self.take_in(ctx);
        }
        self.frame_due = true;
        ctx.spawn(Timer::after(wait), |view, _, ctx| {
            view.frame_due = false;
            view.take_in(ctx);
        });
    }

    fn take_in(&mut self, ctx: &mut ViewContext<Self>) {
        let began = Instant::now();
        let (heard, more) = self.link.heard();
        if heard.is_empty() {
            return;
        }
        for heard in heard {
            self.hear(heard, ctx);
        }
        if self.active {
            self.chat.saw_everything();
        }
        self.settle(ctx);
        self.last_frame = Some((Instant::now(), began.elapsed()));
        if more {
            self.woken(ctx);
        }
    }

    pub(super) fn hear(&mut self, heard: Heard, ctx: &mut ViewContext<Self>) {
        match heard {
            Heard::News(news) => {
                #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
                self.share.hear(&news, &self.folder);
                for happened in self.chat.take(news) {
                    if matches!(happened, Happened::Finished { .. } | Happened::Failed) {
                        // Files may have come and gone: look them up again.
                        self.links.turn_ended();
                    }
                    ctx.emit(ChatTabEvent::Happened(happened));
                }
            }
            Heard::Created(Ok(chat)) => {
                let (id, agent) = (chat.id, chat.agent.clone());
                let orders = self.chat.created(chat);
                self.link.follow(id, &agent, Some(0));
                self.carry_out(orders);
            }
            Heard::Created(Err(why)) => self.chat.could_not_create(why),
            Heard::CouldNotSend { id, why } => self.chat.could_not_send(id, why),
            Heard::CouldNotAnswer { question, why } => {
                self.chat.could_not_answer(&question);
                self.notice = Some(why);
            }
            Heard::Unqueued { text, files } => {
                let orders = self.chat.send(Uuid::new_v4(), text, files, true, now_ms());
                self.carry_out(orders);
            }
            Heard::WentBack { text, files } => self.went_back(&text, files, ctx),
            Heard::Undoable { from, files } => {
                self.chat.undo_heard(from, files);
            }
            Heard::Branched(made) => self.branched(made, ctx),
            Heard::Sided(made) => self.sided(made, ctx),
            Heard::SignInPage(page) => self.sign_in_page(page, ctx),
            Heard::Refused(why) => self.notice = Some(why),
        }
    }

    /// After anything changed: tell the message box and the workspace, and
    /// draw when shown.
    pub(super) fn settle(&mut self, ctx: &mut ViewContext<Self>) {
        self.hand_over_landed();
        self.refresh_hand_over_offers();
        self.ready_field(ctx);
        self.remember_commands();
        self.learn_efforts();
        let state = self.box_state();
        self.message_box
            .update(ctx, |message_box, ctx| message_box.set_state(state, ctx));
        self.note_answers(ctx);
        self.ready_agent_box(ctx);
        let outline = Outline {
            title: self.title(),
            agent: self.chat.agent().to_string(),
            chat: self.chat.id(),
            state: self.chat.state(),
            working: self.chat.working(),
            now: self.chat.now().clone(),
        };
        if self.outline.as_ref() != Some(&outline) {
            let steps_only = self.outline.as_ref().is_some_and(|before| before.same_but_steps(&outline));
            self.outline = Some(outline);
            ctx.emit(if steps_only { ChatTabEvent::Stepped } else { ChatTabEvent::Changed });
        }
        self.tick(ctx);
        if !self.is_share_guest() {
            self.look_for_side(ctx);
            self.tell_phone(ctx);
        }
        if self.active {
            if self.rows.sync(&self.chat, &self.tell) {
                self.search_again(ctx);
            }
            self.note_seen(ctx);
            ctx.notify();
        }
        self.whole_chat_read(ctx);
    }

    /// Count the seconds of a running turn.
    fn tick(&mut self, ctx: &mut ViewContext<Self>) {
        let busy = self.chat.working() || self.chat.conversation().subagents().any_running() || self.crew.at_work();
        if self.ticking || !self.active || !busy {
            return;
        }
        self.ticking = true;
        ctx.spawn(Timer::after(Duration::from_secs(1)), |view, _, ctx| {
            view.ticking = false;
            if view.active {
                ctx.notify();
            }
            view.tick(ctx);
        });
    }

    pub(super) fn active(&self) -> bool {
        self.active
    }

    pub(super) fn set_access(&mut self, access: Access) {
        if !access.kept_by(self.chat.agent()) {
            self.notice = Some(crate::i18n::translate_fmt(
                "chat.access.cannot",
                "{name} doesn't offer that access level.",
                &[("name", self.chat.agent_name().as_str())],
            ));
            return;
        }
        self.access_picked = Some(access);
        self.ask(self.chat.id(), |chat| ChatRequest::SetAccess { chat, access });
    }

    pub(super) fn carry_out(&mut self, orders: Vec<Order>) {
        for order in orders {
            match order {
                Order::Create => self.start(),
                Order::Ask(request) => self.link.ask(request),
            }
        }
    }

    fn start(&mut self) {
        let agent = self.chat.agent().to_string();
        let setup = match (&self.given, &self.choices) {
            (Some(given), _) => given.clone(),
            (None, Some(choices)) => choices.setups.get(&agent).cloned().unwrap_or_default(),
            (None, None) => {
                self.start_waits = true;
                return;
            }
        };
        let Setup {
            model,
            effort,
            fast,
            ..
        } = setup;
        let access = self.new_access(&agent);
        let ultracode = std::mem::take(&mut self.starts_ultracode) && agent == "claude";
        self.link.create(Start {
            folder: self.folder.clone(),
            effort: crate::teams::efforts::in_use(&agent, model.as_deref(), effort.as_deref()),
            model,
            agent,
            access,
            fast,
            ultracode,
            account: self.account.clone(),
            leads: self.leads.clone(),
        });
    }

    // ── Choices ──

    /// What a chat with `agent` not made yet will start with: full access,
    /// unless less was picked.
    pub(super) fn new_access(&self, agent: &str) -> Access {
        self.access_picked
            .or(self.given.as_ref().map(|given| given.access))
            .unwrap_or(Access::Full)
            .for_agent(agent)
    }

    /// `pick`: a new chat, which takes the project's last agent.
    fn load_choices(&mut self, pick: bool, ctx: &mut ViewContext<Self>) {
        let folder = self.folder.clone();
        in_background(
            ctx,
            move || {
                image_sites::load();
                (remember::load(&folder), pick.then(|| super::project::place(&folder)))
            },
            move |view, (choices, place), ctx| {
                view.place = place;
                // Not one that was switched off since.
                let pick = pick && view.given.is_none() && crate::agent_offer::is_on(&choices.agent);
                if pick && view.chat.set_agent(&choices.agent) {
                    view.check_installed(ctx);
                }
                view.choices = Some(choices);
                if std::mem::take(&mut view.start_waits) {
                    view.start();
                }
                view.settle(ctx);
            },
        );
    }

    pub(super) fn hidden_sign_ins(&self) -> &[String] {
        let setup = self.choices.as_ref().and_then(|choices| choices.setups.get(self.chat.agent()));
        setup.map_or(&[], |setup| &setup.no_sign_in)
    }

    pub(super) fn hide_sign_in(&mut self, service: String) {
        self.choose(move |setup: &mut Setup| {
            if !setup.no_sign_in.contains(&service) {
                setup.no_sign_in.push(service.clone());
            }
        });
    }

    pub(super) fn choose(&mut self, change: impl Fn(&mut Setup) + Send + 'static) {
        let agent = self.chat.agent().to_string();
        if let Some(given) = &mut self.given {
            change(given);
        }
        let choices = self.choices.get_or_insert_with(Choices::default);
        choices.agent = agent.clone();
        choices.change(&change);
        let folder = self.folder.clone();
        crate::bg::detach(move || remember::choose(&folder, &agent, change));
    }

    // ── What the message box asks ──

    pub(super) fn from_box(&mut self, event: ComposerEvent, ctx: &mut ViewContext<Self>) {
        #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
        if self.guest_box(&event, ctx) {
            return;
        }
        let chat = self.chat.id();
        match event {
            // Every key press: nothing around the box changes with it.
            ComposerEvent::Drafted => return self.draft_changed(ctx),
            ComposerEvent::ProjectsWanted => return ctx.emit(ChatTabEvent::ProjectsWanted),
            ComposerEvent::Project(project) => return self.move_to(project, ctx),
            ComposerEvent::AlsoAsk { to, text, files } => return self.ask_others(to, text, files, ctx),
            ComposerEvent::PageWanted => return ctx.emit(ChatTabEvent::PageWanted),
            ComposerEvent::Send {
                id,
                text,
                files,
                steer,
            } => {
                self.notice = None;
                if files.is_empty() && self.answer_open_ask(&text, ctx) {
                    return;
                }
                // One that waits for the turn isn't in the conversation yet.
                if steer || !self.chat.working() {
                    self.rows.sent(id);
                }
                // Its message waits for that turn.
                let compacting = self.compact_before_send();
                let steer = steer && !compacting;
                let to = self.hand_over.clone();
                let orders = self.chat.send_to(to, id, text, files, steer, now_ms());
                self.carry_out(orders);
            }
            ComposerEvent::Agent(agent) => {
                if dragent_acp::is_chat_agent(&agent)
                    && self.installed.get(&agent) != Some(&false)
                    && self.chat.set_agent(&agent)
                {
                    self.account = self.other_account(&agent);
                    // What the chat may do was picked for it, not for one agent.
                    self.access_picked = self.access_picked.or(self.given.as_ref().map(|given| given.access));
                    self.given = None;
                    self.choose(|_| {});
                    let holds = Access::Plan.kept_by(&agent);
                    self.notice = (!holds).then(|| {
                        crate::i18n::translate_fmt(
                            "chat.access.never-asks",
                            "{name} can't ask first: it edits files and runs commands on its own.",
                            &[("name", agent_name(&agent).as_str())],
                        )
                    });
                    self.check_installed(ctx);
                }
            }
            ComposerEvent::InstallAgent(agent) => {
                match super::install::install_command_for(&agent) {
                    Some(_) => ctx.emit(ChatTabEvent::Install { agent }),
                    None => {
                        self.notice = Some(crate::i18n::translate_fmt(
                            "chat.missing.not-installed",
                            "{name} isn't installed",
                            &[("name", agent_name(&agent).as_str())],
                        ));
                    }
                }
            }
            ComposerEvent::SignInAgent(agent) => return self.sign_in_first(agent, ctx),
            ComposerEvent::Model(model) if self.hand_over.is_some() => self.next_model(model),
            ComposerEvent::Effort(effort) if self.hand_over.is_some() => self.next_effort(effort),
            ComposerEvent::Model(model) => self.change_model(model),
            ComposerEvent::Effort(effort) => {
                let kept = (!effort.is_empty()).then(|| effort.clone());
                self.choose(move |setup| setup.effort = kept.clone());
                self.ask(chat, |chat| ChatRequest::SetEffort { chat, effort });
            }
            ComposerEvent::Access(access) => self.set_access(access),
            // Only this chat's: it may cost more, so no new chat starts with it.
            ComposerEvent::Fast(fast) => self.ask(chat, |chat| ChatRequest::SetFast { chat, fast }),
            ComposerEvent::Ultracode(on) => {
                self.starts_ultracode = on && chat.is_none();
                self.ask(chat, |chat| ChatRequest::SetUltracode { chat, on });
            }
            ComposerEvent::Snooze(until_ms) => ctx.emit(ChatTabEvent::Snoozed { until_ms }),
            ComposerEvent::Account(account) => {
                self.account = Some(account);
                self.check_signed_in(ctx);
            }
            ComposerEvent::HandOverAgent(agent) => self.next_agent(agent, ctx),
            ComposerEvent::HandOverAccount(account) => self.next_account(account, ctx),
            ComposerEvent::Command(command) => {
                self.forget_compact_first();
                self.command(command, ctx)
            }
            ComposerEvent::Stop => self.ask(chat, |chat| ChatRequest::Stop { chat }),
            ComposerEvent::EditWaiting { id, text } => {
                let waiting = self.chat.chat().into_iter().flat_map(|chat| &chat.waiting);
                let held = waiting.filter(|held| held.id == id).find_map(|held| to_subagent(&held.text));
                let text = held.map_or(text.clone(), |to| to.saying(&text));
                self.chat.change_waiting(|chat| {
                    if let Some(entry) = chat.waiting.iter_mut().find(|entry| entry.id == id) {
                        entry.text = text.clone();
                    }
                });
                self.ask(chat, |chat| ChatRequest::EditWaiting { chat, id, text })
            }
            ComposerEvent::MoveWaiting { id, to } => {
                self.chat.change_waiting(|chat| {
                    if let Some(from) = chat.waiting.iter().position(|entry| entry.id == id) {
                        let entry = chat.waiting.remove(from);
                        chat.waiting.insert(to.min(chat.waiting.len()), entry);
                    }
                });
                self.ask(chat, |chat| ChatRequest::MoveWaiting { chat, id, to })
            }
            ComposerEvent::RemoveWaiting { id } => {
                self.chat
                    .change_waiting(|chat| chat.waiting.retain(|entry| entry.id != id));
                self.ask(chat, |chat| ChatRequest::RemoveWaiting { chat, id })
            }
            ComposerEvent::ResumeWaiting => {
                self.chat.change_waiting(|chat| chat.paused = None);
                self.ask(chat, |chat| ChatRequest::ResumeWaiting { chat })
            }
            ComposerEvent::SteerWaiting { id } => self.steer_waiting(id),
            ComposerEvent::OpenFile(path) => self.open_file(path, ctx),
            ComposerEvent::GoToQuote(words) => self.go_to_quote(&words, ctx),
            ComposerEvent::Resized => {}
        }
        self.settle(ctx);
    }

    /// The answer to [`ChatTabEvent::PageWanted`].
    pub fn page_came(&mut self, picture: Option<PathBuf>, ctx: &mut ViewContext<Self>) {
        self.message_box.update(ctx, |message_box, ctx| message_box.page_came(picture, ctx));
    }

    /// Put a picture Dragent took into the message box.
    pub fn attach_made(&mut self, picture: PathBuf, ctx: &mut ViewContext<Self>) {
        self.message_box.update(ctx, |message_box, ctx| message_box.attach_made(picture, ctx));
        self.focus_box(ctx);
    }

    /// Say `why` above the message box.
    pub fn say(&mut self, why: String, ctx: &mut ViewContext<Self>) {
        self.notice = Some(why);
        self.settle(ctx);
    }

    #[cfg(test)]
    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub(super) fn ask(&self, chat: Option<Uuid>, request: impl FnOnce(Uuid) -> ChatRequest) {
        if let Some(chat) = chat {
            self.link.ask(request(chat));
        }
    }

    /// Off the waiting list and into the running turn.
    fn steer_waiting(&mut self, id: Uuid) {
        let mut taken = None;
        self.chat.change_waiting(|chat| {
            if let Some(at) = chat.waiting.iter().position(|entry| entry.id == id) {
                taken = Some((chat.id, chat.waiting.remove(at)));
            }
        });
        if let Some((chat, waiting)) = taken {
            self.link.unqueue(chat, waiting);
        }
    }

    // ── What the rows ask ──

    pub(super) fn act(&mut self, act: Act, ctx: &mut ViewContext<Self>) {
        #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
        if self.share.is_guest() {
            if let Act::LoadPicture(path) = &act {
                self.request_guest_picture(path.clone(), ctx);
                return;
            }
            if !self.guest_may(&act) {
                return;
            }
        }
        match act {
            Act::Row(action) => self.row_action(action, ctx),
            Act::Selected(words) => self.selected(words, ctx),
            Act::CopySelected => self.copy_highlighted(ctx),
            Act::Highlight(act) => self.highlight_act(act, ctx),
            Act::Earlier => {
                if let Some((chat, before, after)) = self.chat.earlier() {
                    self.link
                        .read_earlier(chat, self.chat.agent(), before, after);
                }
                ctx.notify();
            }
            Act::Latest => {
                self.rows.go_to_end();
                ctx.notify();
            }
            Act::Redraw => {
                if self.active {
                    ctx.notify();
                }
            }
            Act::LoadPicture(path) => {
                self.pictures.load(path, &self.tell);
                self.picture_changed(ctx);
            }
            Act::PictureLoaded(path, state, bytes) => {
                self.pictures.loaded(path, state, bytes);
                self.picture_changed(ctx);
            }
            Act::AllowPictures { all, site, always } => {
                if always {
                    image_sites::allow(site);
                }
                for path in all {
                    self.pictures.load(path, &self.tell);
                }
                self.rows.redraw();
                self.picture_changed(ctx);
            }
            Act::OpenPicture { all, at } => {
                // Step through every picture of the chat, not just this row's.
                let (all, at) = self.pictures.every_picture(&self.chat, &all, at);
                self.pictures.view(all, at, &self.tell);
                // The viewer's keys come here, not to the message box.
                ctx.focus_self();
                self.picture_changed(ctx);
            }
            Act::Viewer(action) => self.viewer_or_preview(action, ctx),
            Act::Preview(act) => self.preview_act(act, ctx),
            Act::Media(act) => self.media_act(act, ctx),
            Act::Repair => self.repair(ctx),
            Act::Account(sign_in) => self.act_on_account(sign_in, ctx),
            Act::AnswerWorker(team, task, allow) => self.answer_worker(team, task, allow, ctx),
            Act::AnswerLead(team, asked, text) => self.answer_lead(team, asked, text, ctx),
            Act::OpenTeam(team) => ctx.emit(ChatTabEvent::OpenTeam(team)),
            Act::TryAgain => self.try_again(ctx),
            Act::Typed(text) => {
                self.message_box.update(ctx, |composer, cctx| composer.insert_text(&text, cctx));
            }
            Act::Choose(number) => {
                if self.pick_number(number) {
                    self.settle(ctx);
                } else if let Some((question, choice)) = self.chat.numbered_choice(number) {
                    self.answer(&question, &choice, ctx);
                }
            }
            Act::Find(act) => self.find(act, ctx),
            Act::GoTo(row) => {
                self.rows.show_row(&row, 24.0);
                ctx.notify();
            }
            Act::ReadOut(trouble) => {
                self.notice = trouble.or(self.notice.take());
                self.read_on(ctx);
            }
            Act::Reader(act) => self.reader_act(act, ctx),
            Act::Menu(on, at) => self.open_menu(on, at, ctx),
            Act::MenuPick(item) => self.pick_from_menu(item, ctx),
            Act::MenuClose => self.close_menu(ctx),
            Act::HideNotice => {
                self.notice = None;
                ctx.notify();
            }
            Act::HandOverCancel => self.cancel_hand_over(ctx),
            Act::CompactAndSend => self.compact_and_send(ctx),
            Act::KeepWhole => self.keep_whole(ctx),
            Act::Page(id, act) => self.page_act(id, act, ctx),
            Act::ReopenPage(id) => self.reopen_page(id, ctx),
            Act::Side(act) => self.side_act(act, ctx),
            #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
            Act::Share(act) => self.share_act(act, ctx),
            Act::Scrolled => {
                self.highlight.hide_bar();
                self.scrolled_reading();
                self.pages_scrolled(ctx);
                self.moved(ctx);
            }
            Act::Goal(act) => self.goal_act(act, ctx),
        }
    }

    /// The conversation shows another part of itself.
    pub(super) fn moved(&mut self, ctx: &mut ViewContext<Self>) {
        self.links.clear_hover();
        self.note_seen(ctx);
        if !std::mem::replace(&mut self.move_noted, true) {
            ctx.spawn(Timer::after(Duration::from_secs(1)), |view, _, ctx| {
                view.move_noted = false;
                ctx.emit(ChatTabEvent::Moved);
            });
        }
        // The button back to the newest message comes and goes.
        ctx.notify();
    }

    pub(super) fn answer(&mut self, question: &str, choice: &str, ctx: &mut ViewContext<Self>) {
        if let Some(request) = self.chat.answer(question, choice) {
            self.link.ask(request);
        }
        self.settle(ctx);
    }

    pub(super) fn copy(&mut self, key: String, text: String, ctx: &mut ViewContext<Self>) {
        ctx.clipboard().write(ClipboardContent::plain_text(text));
        let shown = self.copied.show(key);
        ctx.spawn(Timer::after(COPY_CONFIRMATION), move |view, _, ctx| {
            if view.copied.expire(shown) {
                ctx.notify();
            }
        });
        ctx.notify();
    }

    pub(super) fn show_toast(&mut self, ctx: &mut ViewContext<Self>) {
        let shown = self.toast.show();
        ctx.spawn(Timer::after(COPIED_TOAST_FOR), move |view, _, ctx| {
            if view.toast.expire(shown) {
                ctx.notify();
            }
        });
        ctx.notify();
    }

    // ── Drawing ──

    pub(super) fn props(&self) -> Props<'_> {
        Props {
            chat: &self.chat,
            pictures: &self.pictures,
            links: &self.links,
            pages: &self.pages,
            theme: self.theme,
            ui: self.ui,
            mono: self.mono,
            now_ms: now_ms(),
            copied: self.copied.key(),
            answers: &self.answers,
            tell: &self.tell,
            search: self.control.marked().is_some().then(|| self.control.find_text()),
            at: self.control.at.as_ref(),
            reading: self.reading.place(),
            field: self.answer_field(),
            commenting: self.takes_comments().then(|| self.commenting.offered()),
            commands: self.commands_now.borrow_mut().get_or_insert_with(|| Rc::new(self.command_names())).clone(),
        }
    }

    /// One row of the conversation, while it is laid out.
    pub(super) fn draw_row(&self, row: &Row<'_, ChatCard>) -> Box<dyn Element> {
        self.rows.draw(row, &self.props())
    }

    pub(super) fn stamp_row(&self, row: &Row<'_, ChatCard>) -> Option<u64> {
        self.rows.stamp(row, &self.props())
    }

    /// `body` fading into the pane where the message box begins.
    fn faded(&self, body: Box<dyn Element>) -> Box<dyn Element> {
        let end = self.theme.pane_surface();
        let start = warpui::color::ColorU { a: 0, ..end };
        let fade = Container::new(
            ConstrainedBox::new(warpui::elements::Empty::new().finish())
                // Short of the line beside a side chat or a page.
                .with_width((self.rows.width() - 1.0).max(0.0))
                .with_height(look::FADE)
                .finish(),
        )
        .with_background_gradient(
            vec2f(0.0, 0.0),
            vec2f(0.0, 1.0),
            warpui_core::Gradient { start, end },
        )
        .finish();
        Stack::new()
            .with_child(body)
            .with_positioned_child(
                fade,
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 0.0),
                    ParentOffsetBounds::ParentBySize,
                    ParentAnchor::BottomLeft,
                    ChildAnchor::BottomLeft,
                ),
            )
            .finish()
    }

    #[cfg(debug_assertions)]
    pub(crate) fn box_id(&self) -> warpui::EntityId {
        self.message_box.id()
    }

    pub(crate) fn dictate(&self, ctx: &mut ViewContext<Self>) {
        self.message_box.update(ctx, |message_box, ctx| message_box.toggle_dictation(ctx));
    }

    pub(crate) fn focus_box(&self, ctx: &mut ViewContext<Self>) {
        self.message_box
            .update(ctx, |message_box, ctx| message_box.focus(ctx));
    }

    fn toasted(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        if !self.toast.visible() {
            return root;
        }
        let theme = self.theme;
        let toast = Container::new(
            Text::new(
                crate::i18n::translate_static("chat.tab.copied", "Copied to clipboard"),
                self.ui,
                crate::theme::type_scale::title(),
            )
            .with_color(theme.main_text())
            .finish(),
        )
        .with_padding_left(22.0)
        .with_padding_right(22.0)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .with_background_color(theme.float_surface())
        .with_border(
            Border::new(4.0)
                .with_sides(false, true, false, true)
                .with_border_color(theme.accent),
        )
        .finish();
        Stack::new()
            .with_child(root)
            .with_positioned_child(
                toast,
                OffsetPositioning::offset_from_parent(
                    vec2f(-16.0, 16.0),
                    ParentOffsetBounds::ParentBySize,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            )
            .finish()
    }
}

pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Entity for ChatTabView {
    type Event = ChatTabEvent;
}

impl View for ChatTabView {
    fn ui_name() -> &'static str {
        "ChatTabView"
    }

    fn on_focus(&mut self, focus: &warpui::FocusContext, ctx: &mut ViewContext<Self>) {
        if focus.is_self_focused() && !self.viewing_picture() && self.chat.viewing().is_none() {
            self.focus_box(ctx);
        }
        ctx.emit(ChatTabEvent::Focused);
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        self.commands_now.take();
        let theme = self.theme;
        let name = self.chat.agent_name();
        let look = Look {
            agent: self.chat.agent(),
            name: &name,
            theme,
            ui: self.ui,
            mouse: &self.mouse,
            tell: &self.tell,
        };
        #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
        if self.share.is_guest() {
            return self.share.render_guest(self);
        }
        let missing = self.missing();
        let mut under: Vec<Box<dyn Element>> = Vec::new();
        let mut fresh = false;
        let body = if self.chat.gone() {
            welcome::quiet(&look, &crate::i18n::translate_static("chat.tab.deleted", "This conversation was deleted."))
        } else if self.chat.is_new() || self.chat.is_blank() {
            fresh = true;
            welcome::render(&look, missing, &self.folder)
        } else if !self.chat.loaded() {
            welcome::quiet(
                &look,
                self.chat.trouble().unwrap_or_else(|| crate::i18n::translate_static("chat.tab.opening", "Opening the conversation…")),
            )
        } else {
            if let Some(trouble) = self.chat.trouble() {
                under.push(welcome::notice(&look, trouble, false));
            }
            if let Some(missing) = missing {
                under.push(welcome::card(&look, missing));
            }
            // Settings may list more or less of the work than a moment ago.
            self.rows.sync(&self.chat, &self.tell);
            self.with_controls(self.rows.render(&self.props()), &look)
        };
        let agent = self.chat.viewing();
        let bar = agent.map(|agent| pinned::agent_bar(&look, agent, now_ms()));
        if agent.is_none() && self.chat.loaded() {
            let chat = self.chat.conversation();
            let can_open = |job: &Job| {
                job.call.as_deref().is_some_and(|call| chat.subagents().get(call).is_some())
            };
            under.extend(sign_ins::card(&look, &self.sign_ins(), self.signing_in.as_ref()));
            under.extend(pinned::render(
                &look,
                chat.tasks_now(),
                &chat.background(),
                &can_open,
                &|job| super::job_output::render(&look, self.mono, job, chat, &self.job_files),
                self.chat.open(),
                now_ms(),
            ));
            under.extend(self.crew.render(&look));
            under.extend(super::goal::render(
                &look,
                self.chat.chat().and_then(|chat| chat.more.goal.as_ref()),
                now_ms(),
                self.chat.open(),
            ));
        }
        under.extend(self.reader(&look));
        under.extend(self.needs_account.then(|| super::account::card(&look)));
        if let Some(words) = &self.notice {
            under.push(welcome::notice(&look, words, true));
        }
        under.extend(self.hand_over_line(&look));
        under.extend(self.compact_offer(&look));
        #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
        under.extend(self.share.above_box(&look));
        match agent {
            _ if self.chat.gone() => {}
            None => under.push(ChildView::new(&self.message_box).finish()),
            Some(agent) => {
                under.push(ChildView::new(&self.agent_box).finish());
                under.push(self.agent_box_words(&look, agent));
            }
        }
        let (side, _) = look::lane(self.rows.width());
        let mut below = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0);
        for element in under {
            below = below.with_child(element);
        }
        let below = Container::new(below.finish())
            .with_padding_left(side)
            .with_padding_right(side)
            .with_padding_bottom(if fresh { 0.0 } else { 12.0 })
            .finish();
        let root = if fresh {
            // Before the first message the box sits in the middle, right
            // under the greeting.
            let middle = Flex::column()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::Center)
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(body)
                .with_child(below)
                .finish();
            self.rows.measured(middle, self.pages.floor(), &self.tell)
        } else {
            Flex::column()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_children(bar)
                .with_child(
                    Expanded::new(1.0, self.faded(self.rows.measured(body, self.pages.floor(), &self.tell))).finish(),
                )
                .with_child(below)
                .finish()
        };
        let root = Container::new(root)
            .with_background_color(theme.pane_surface())
            .finish();
        let root = self.with_side(root, &look, app);
        let root = self.pages.with_open(root, self.chat.conversation().pages(), &theme, self.ui);
        Box::new(Keys {
            child: self.with_menu(self.toasted(self.links.overlay(root, theme, self.ui, self.mono)), &look),
            focus: self.focus.clone(),
            message_box: self.message_box.clone(),
            agent_box: self.agent_box.clone(),
            find: self.control.find_field(),
            side_box: self.side_box(app),
            viewing: self.viewing_picture(),
            menu: self.menu.is_some(),
            choices: self.number_keys(),
            filling: self.chat.form().is_some() && agent.is_none(),
            own_words: self.answer_field().clone(),
            highlighted: self.highlighted_words().is_some(),
            way_back: self
                .pages
                .way_back()
                .or_else(|| agent.map(|_| Act::Row(ChatAction::CloseAgent))),
            tell: self.tell.clone(),
        })
    }
}

impl TypedActionView for ChatTabView {
    /// Replies are drawn with the terminal's Markdown, which speaks this.
    type Action = TerminalAction;

    fn handle_action(&mut self, action: &TerminalAction, ctx: &mut ViewContext<Self>) {
        match action {
            TerminalAction::OpenLink { url, .. }
            | TerminalAction::OpenLinkExternal { url, .. } => {
                self.links.clear_hover();
                self.open_target(url, ctx)
            }
            TerminalAction::LinkHover { url, at, entered } => {
                self.link_hovered(url, (at.x(), at.y()), *entered, ctx)
            }
            TerminalAction::SelectLink { url, absolute_position, .. } => {
                self.link_menu(url, *absolute_position, ctx)
            }
            #[cfg(not(target_family = "wasm"))]
            TerminalAction::OpenDiagram { code } => self.open_diagram(code.clone(), ctx),
            TerminalAction::LinkCardHover(on) => self.link_card_hovered(*on, ctx),
            TerminalAction::CopyWithConfirmation { key, text } => {
                self.copy(key.clone(), text.clone(), ctx)
            }
            TerminalAction::CopyText { text } | TerminalAction::CopyHighlighted { text } => {
                ctx.clipboard()
                    .write(ClipboardContent::plain_text(text.clone()));
                self.show_toast(ctx);
            }
            _ => {}
        }
    }
}
