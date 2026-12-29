//! The screen that sets agents up. It only shows how far [`Engine`] is, so
//! closing it stops nothing.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use dragent_host::known_projects::{known_projects, KnownProject};
use warpui::fonts::FamilyId;
use warpui::{AppContext, Element, Entity, SingletonEntity as _, TypedActionView, UpdateModel as _, View, ViewContext, ViewHandle};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::{ClippedScrollStateHandle, MouseStateHandle};

use super::engine::{Engine, Stage};
use super::{offers, projects};
use crate::i18n::translate;
use crate::theme::Theme;
use crate::workspace::{InputEditor, InputEditorEvent, InputMode, PromptAgent};

/// Where it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A step of the welcome screens.
    FirstLaunch,
    /// Over the window.
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Agents,
    Projects,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SetupAction {
    SetUp(PromptAgent),
    /// It works already, but no menu offers it.
    TurnOn(PromptAgent),
    Stop(PromptAgent),
    OpenPage(PromptAgent),
    CopyPage(PromptAgent),
    CopyCode(PromptAgent),
    Answer(PromptAgent),
    GetNode,
    More,
    Toggle(PathBuf),
    BringIn,
    Projects,
    Next,
    Back,
    Close,
}

pub(crate) enum SetupEvent {
    /// It can be used from now on.
    Ready(PromptAgent),
    /// This one only signs in inside a terminal.
    InTerminal(PromptAgent),
    BringIn(Vec<PathBuf>),
    Next,
    Back,
    Close,
}

pub(crate) struct AgentSetupView {
    pub(super) engine: Engine,
    pub(super) place: Place,
    pub(super) page: Page,
    /// The one it was opened for.
    pub(super) asked: Option<PromptAgent>,
    pub(super) more: bool,
    /// What was last heard of each agent on show.
    pub(super) stages: HashMap<PromptAgent, Stage>,
    /// `None` until they were looked for.
    pub(super) projects: Option<Vec<KnownProject>>,
    pub(super) chosen: BTreeSet<PathBuf>,
    /// Already in Dragent.
    known: HashSet<PathBuf>,
    pub(super) code: ViewHandle<InputEditor>,
    pub(super) copied: Option<SetupAction>,
    pub(super) theme: Theme,
    pub(super) ui: FamilyId,
    pub(super) view_id: warpui::EntityId,
    pub(super) scroll: ClippedScrollStateHandle,
    hovers: RefCell<HashMap<String, MouseStateHandle>>,
}

impl AgentSetupView {
    pub fn new(place: Place, theme: Theme, ctx: &mut ViewContext<Self>) -> Self {
        let mut view = Self::with_engine(Engine::shared(), place, theme, ctx);
        view.look();
        view.look_for_projects(ctx);
        view
    }

    pub(super) fn with_engine(engine: Engine, place: Place, theme: Theme, ctx: &mut ViewContext<Self>) -> Self {
        let fonts = warpui::fonts::Cache::handle(ctx);
        let (ui, mono) = fonts.update(ctx, |cache, _| (crate::fonts::ui_family(cache), crate::fonts::code_family(cache)));
        // Two may be alive at once: over the windows.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let key = format!("agent_setup_code_{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let code = ctx.add_typed_action_view(|inner| {
            InputEditor::new(
                &translate("agent-setup.paste-code", "Paste the code here"),
                mono,
                crate::theme::scaled(13.0),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain { key },
                inner.focus_handle(),
            )
        });
        ctx.subscribe_to_view(&code, |_, _, event, ctx| {
            if let InputEditorEvent::Changed { .. } = event {
                ctx.notify();
            }
        });
        ctx.spawn_stream_local(engine.listen(), |view: &mut Self, _, ctx| view.heard(ctx), |_, _| {});
        Self {
            engine,
            place,
            page: Page::Agents,
            asked: None,
            more: false,
            stages: HashMap::new(),
            projects: None,
            chosen: BTreeSet::new(),
            known: HashSet::new(),
            code,
            copied: None,
            theme,
            ui,
            view_id: ctx.view_id(),
            scroll: ClippedScrollStateHandle::default(),
            hovers: RefCell::default(),
        }
    }

    /// Open it anew: for `asked`, whose set-up begins at once, or for a pick.
    pub fn open(&mut self, asked: Option<PromptAgent>, known: HashSet<PathBuf>, ctx: &mut ViewContext<Self>) {
        self.page = Page::Agents;
        self.asked = asked;
        self.more = false;
        self.copied = None;
        self.known = known;
        self.look();
        if let Some(agent) = asked {
            self.engine.begin(agent);
        }
        self.look_for_projects(ctx);
        ctx.notify();
    }

    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        self.code.clone().update(ctx, |code, ctx| code.set_theme(theme, ctx));
        ctx.notify();
    }

    /// The agents on show, from the top.
    pub(super) fn listed(&self) -> Vec<PromptAgent> {
        let mut listed: Vec<_> = self.asked.into_iter().collect();
        if self.asked.is_none() || self.more {
            listed.extend(offers::FIRST);
        }
        if self.more {
            listed.extend(offers::more(self.place == Place::Window));
        }
        let mut seen = HashSet::new();
        listed.retain(|agent| seen.insert(*agent));
        listed
    }

    fn look(&self) {
        let new = self.listed().into_iter().filter(|agent| offers::alone(*agent) && self.engine.stage(*agent) == Stage::Looking);
        self.engine.look(new.collect());
    }

    pub(super) fn stage(&self, agent: PromptAgent) -> Stage {
        self.stages.get(&agent).cloned().unwrap_or(Stage::Looking)
    }

    /// One of those on show can be used.
    pub(super) fn some_ready(&self) -> bool {
        self.stages.values().any(|stage| *stage == Stage::Ready)
    }

    pub(super) fn heard(&mut self, ctx: &mut ViewContext<Self>) {
        for agent in PromptAgent::ALL {
            let now = self.engine.stage(agent);
            let before = self.stages.insert(agent, now.clone());
            if now == Stage::Ready && before.is_some_and(|before| before.busy()) {
                ctx.emit(SetupEvent::Ready(agent));
            }
        }
        ctx.notify();
    }

    fn look_for_projects(&mut self, ctx: &mut ViewContext<Self>) {
        // A test's or a picture's own ones.
        if cfg!(test) || self.engine.is_still() {
            return;
        }
        let found = async { tokio::task::spawn_blocking(|| known_projects(projects::LIMIT)).await.unwrap_or_default() };
        ctx.spawn(found, |view, found, ctx| view.found_projects(found, ctx));
    }

    pub(super) fn found_projects(&mut self, found: Vec<KnownProject>, ctx: &mut ViewContext<Self>) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |now| now.as_secs() as i64);
        let new: Vec<_> = found.into_iter().filter(|project| !self.known.contains(&project.root)).collect();
        // What the person already ticked or unticked stays.
        if self.projects.is_none() {
            self.chosen = new.iter().filter(|project| project.suggested(now)).map(|project| project.root.clone()).collect();
        }
        self.chosen.retain(|root| new.iter().any(|project| project.root == *root));
        self.projects = Some(new);
        ctx.notify();
    }

    pub(super) fn has_projects(&self) -> bool {
        self.projects.as_ref().is_some_and(|projects| !projects.is_empty())
    }

    pub(super) fn hover(&self, key: &str) -> MouseStateHandle {
        self.hovers.borrow_mut().entry(key.to_string()).or_default().clone()
    }

    fn page_of(&self, agent: PromptAgent) -> Option<String> {
        match self.stage(agent) {
            Stage::SigningIn(how) => how.url,
            _ => None,
        }
    }
}

impl Entity for AgentSetupView {
    type Event = SetupEvent;
}

impl View for AgentSetupView {
    fn ui_name() -> &'static str {
        "AgentSetupView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        super::render::render(self, app)
    }
}

impl TypedActionView for AgentSetupView {
    type Action = SetupAction;

    fn handle_action(&mut self, action: &SetupAction, ctx: &mut ViewContext<Self>) {
        match action {
            SetupAction::SetUp(agent) if !offers::alone(*agent) => ctx.emit(SetupEvent::InTerminal(*agent)),
            SetupAction::SetUp(agent) => self.engine.begin(*agent),
            SetupAction::TurnOn(agent) => {
                crate::agent_offer::switch(agent.command_key(), true);
                ctx.emit(SetupEvent::Ready(*agent));
            }
            SetupAction::Stop(agent) => self.engine.stop(*agent),
            SetupAction::OpenPage(agent) => {
                if let Some(page) = self.page_of(*agent) {
                    ctx.open_url(&page);
                }
            }
            SetupAction::CopyPage(agent) => {
                if let Some(page) = self.page_of(*agent) {
                    ctx.clipboard().write(ClipboardContent::plain_text(page));
                    self.copied = Some(action.clone());
                }
            }
            SetupAction::CopyCode(agent) => {
                if let Stage::SigningIn(super::engine::SigningIn { shows_code: Some(code), .. }) = self.stage(*agent) {
                    ctx.clipboard().write(ClipboardContent::plain_text(code));
                    self.copied = Some(action.clone());
                }
            }
            SetupAction::Answer(agent) => {
                let words = self.code.as_ref(ctx).get_text().to_string();
                if !words.trim().is_empty() {
                    self.engine.answer(*agent, &words);
                    self.code.clone().update(ctx, |code, ctx| code.set_text("", ctx));
                }
            }
            SetupAction::GetNode => ctx.open_url("https://nodejs.org/en/download"),
            SetupAction::More => {
                self.more = !self.more;
                self.look();
            }
            SetupAction::Toggle(root) => {
                if !self.chosen.remove(root) {
                    self.chosen.insert(root.clone());
                }
            }
            SetupAction::BringIn => {
                // The one used last comes first.
                let all = self.projects.iter().flatten().map(|project| project.root.clone());
                let chosen = all.filter(|root| self.chosen.contains(root)).collect();
                ctx.emit(SetupEvent::BringIn(chosen));
            }
            SetupAction::Projects => self.page = Page::Projects,
            SetupAction::Next if self.page == Page::Agents && self.has_projects() => self.page = Page::Projects,
            SetupAction::Next => ctx.emit(SetupEvent::Next),
            SetupAction::Back if self.page == Page::Projects => self.page = Page::Agents,
            SetupAction::Back => ctx.emit(SetupEvent::Back),
            SetupAction::Close => ctx.emit(SetupEvent::Close),
        }
        ctx.notify();
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
