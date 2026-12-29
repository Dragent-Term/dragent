//! Installs, updates and removals that run on their own, out of sight. They
//! run in a terminal nobody has to look at: the Updates popover shows how far
//! they are, and a notice says how they went. The terminal comes up over the
//! page only when what runs in it asks the person something, or when they
//! want to see it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dragent_host::provider_accounts::{push_output, strip_ansi};
use warpui::{ReadModel, TypedActionView, UpdateView, ViewContext, ViewHandle};

use super::action::PromptAgent;
use super::agent_definition::{custom_id, detect_custom_agents, CustomAgentDefinition};
use super::app_update::UpdateNotice;
use super::pane::WorkspacePane;
use super::remote_project::RemoteToolJob;
use super::view::WorkspaceView;
use crate::autoupdate::NoticeTone;
use crate::i18n::{translate, translate_fmt};
use crate::settings::tool_catalog::{self, JobKind};
use crate::terminal::{TerminalEvent, TerminalView};

/// Redraw cadence while the icon spins.
const TICK: Duration = Duration::from_millis(100);
/// A question is one once nothing follows it for this long.
const QUIET: Duration = Duration::from_secs(3);
/// Running this long is called slow. It is never stopped for it.
const SLOW: Duration = Duration::from_secs(5 * 60);

/// What is installed, and so what to look for afterwards.
#[derive(Clone, Debug)]
pub(crate) enum What {
    Agent(PromptAgent),
    Custom(CustomAgentDefinition),
    /// What a chat needs to talk to `agent`.
    Adapter { agent: String },
    /// Tools of a machine.
    Machine(RemoteToolJob),
}

impl What {
    /// The same thing in the same place.
    fn same(&self, other: &What) -> bool {
        match (self, other) {
            (What::Agent(one), What::Agent(two)) => one == two,
            (What::Custom(one), What::Custom(two)) => one.id == two.id,
            (What::Adapter { agent: one }, What::Adapter { agent: two }) => one == two,
            (What::Machine(one), What::Machine(two)) => {
                one.machine_id == two.machine_id && one.job.tools == two.job.tools
            }
            _ => false,
        }
    }

    fn name(&self) -> String {
        match self {
            What::Agent(agent) => agent.label().to_string(),
            What::Custom(custom) => custom.name.clone(),
            What::Adapter { agent } => tool_catalog::label(agent),
            What::Machine(job) => {
                job.job.tools.iter().map(|tool| tool_catalog::label(tool)).collect::<Vec<_>>().join(", ")
            }
        }
    }

    fn kind(&self) -> JobKind {
        match self {
            What::Machine(job) => job.job.kind,
            _ => JobKind::Install,
        }
    }

    /// Two at once in one place can break each other.
    fn place(&self) -> Option<&str> {
        match self {
            What::Machine(job) => Some(&job.machine_id),
            _ => None,
        }
    }

    pub(crate) fn agent(&self) -> Option<PromptAgent> {
        let named = |name: &str| PromptAgent::ALL.into_iter().find(|agent| agent.cli() == Some(name));
        match self {
            What::Agent(agent) => Some(*agent),
            What::Adapter { agent } => named(agent),
            What::Machine(job) => match job.job.tools.as_slice() {
                [tool] => named(tool),
                _ => None,
            },
            What::Custom(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum State {
    /// Another one runs there.
    Waiting,
    Running,
    /// It asked something: its terminal came up.
    Asks,
    /// It ended; whether it worked is being looked at.
    Checking,
    Failed(String),
}

impl State {
    pub(crate) fn busy(&self) -> bool {
        !matches!(self, State::Failed(_))
    }
}

pub(crate) struct Install {
    pub(crate) id: u64,
    pub(crate) what: What,
    command: String,
    cwd: Option<PathBuf>,
    terminal: Option<ViewHandle<TerminalView>>,
    pub(crate) state: State,
    since: Instant,
    output: String,
    heard: Instant,
}

impl Install {
    /// One line of how far it is.
    pub(crate) fn status(&self) -> String {
        let words = match (&self.state, self.what.kind()) {
            (State::Waiting, _) => translate("workspace.status_updates.waiting", "Waiting"),
            (State::Asks, _) => translate("workspace.installs.asks", "It needs an answer from you"),
            (State::Checking, _) => translate("workspace.installs.checking", "Almost done…"),
            (State::Failed(_), JobKind::Install) => translate("workspace.installs.not-installed", "Not installed"),
            (State::Failed(_), JobKind::Update) => translate("workspace.installs.not-updated", "Not updated"),
            (State::Failed(_), JobKind::Uninstall) => translate("workspace.installs.not-removed", "Not removed"),
            (State::Running, _) if self.since.elapsed() > SLOW => {
                translate("workspace.status_updates.taking-longer", "Taking longer than usual")
            }
            (State::Running, JobKind::Install) => translate("workspace.installs.installing", "Installing…"),
            (State::Running, JobKind::Update) => translate("workspace.installs.updating", "Updating…"),
            (State::Running, JobKind::Uninstall) => translate("workspace.installs.removing", "Removing…"),
        };
        match &self.what {
            What::Machine(job) => format!("{words} · {}", job.machine),
            _ => words,
        }
    }

    pub(crate) fn name(&self) -> String {
        self.what.name()
    }

    pub(crate) fn why(&self) -> Option<&str> {
        match &self.state {
            State::Failed(why) => Some(why),
            _ => None,
        }
    }

    /// Heading, subject, description, whether it is being checked, and
    /// whether it may be tried with more rights: for its window.
    pub(super) fn over_the_page(&self) -> (String, String, String, bool, bool) {
        let name = self.name();
        let heading = match &self.what {
            What::Machine(job) => job.job.title.clone(),
            _ => translate_fmt("workspace.render_overlays.install-label", "Install {label}", &[("label", &name)]),
        };
        let about = match self.state {
            State::Failed(_) => translate("workspace.installs.failed-about", "It didn't finish. You can put it right here, then check again."),
            State::Asks => translate("workspace.installs.asks-about", "It needs an answer. Click in the terminal to type it."),
            _ => translate("workspace.installs.running-about", "Close this and it goes on in the background."),
        };
        let can_retry = matches!(&self.what, What::Machine(job) if job.can_retry);
        (heading, name, about, self.state == State::Checking, can_retry)
    }

    pub(crate) fn can_show(&self) -> bool {
        self.terminal.is_some()
    }
}

/// What the person does with one.
#[derive(Clone, Debug, PartialEq)]
pub enum InstallAct {
    /// See its terminal.
    Show(u64),
    Again(u64),
    Stop(u64),
    /// Have `agent`, on `machine` or here, take the whole terminal.
    FullScreen { agent: String, machine: Option<String> },
    /// Sign in to Dragent, which an agent needs.
    DragentSignIn,
}

#[derive(Default)]
pub(crate) struct Installs {
    pub(crate) list: Vec<Install>,
    /// The one whose terminal is over the page.
    pub(crate) shown: Option<u64>,
    next: u64,
    following: bool,
}

impl Installs {
    pub(crate) fn get(&self, id: u64) -> Option<&Install> {
        self.list.iter().find(|one| one.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Install> {
        self.list.iter_mut().find(|one| one.id == id)
    }

    pub(crate) fn shown(&self) -> Option<&Install> {
        self.get(self.shown?)
    }

    pub(crate) fn busy(&self) -> bool {
        self.list.iter().any(|one| one.state.busy())
    }

    pub(crate) fn terminals(&self) -> impl Iterator<Item = &ViewHandle<TerminalView>> {
        self.list.iter().filter_map(|one| one.terminal.as_ref())
    }

    /// `agent` is being installed on `machine`, or on this computer.
    pub(crate) fn installing(&self, agent: &str, machine: Option<&str>) -> bool {
        self.list.iter().any(|one| {
            let same = match &one.what {
                What::Agent(known) => known.command_key() == agent,
                What::Adapter { agent: known } => known == agent,
                What::Custom(custom) => custom_id(&custom.id) == agent,
                What::Machine(job) => {
                    job.job.kind == JobKind::Install && job.job.tools.iter().any(|tool| tool == agent)
                }
            };
            same && one.state.busy() && one.what.place() == machine
        })
    }
}

/// Whether what `output` ends with waits for an answer, nothing having
/// followed for `quiet`.
fn asks(output: &str, quiet: Duration) -> bool {
    let clean = strip_ansi(output);
    // A question leaves the cursor behind it.
    let line = clean.rsplit('\n').next().unwrap_or_default().trim().to_lowercase();
    let secret = ["password", "passphrase", "passcode"].iter().any(|word| line.contains(word));
    if secret && line.ends_with(':') {
        return quiet >= Duration::from_millis(300);
    }
    if quiet < QUIET {
        return false;
    }
    let yes_or_no = ["y/n", "yes/no", "[y]", "press enter", "press return", "press any key"];
    let choice = ["enter ", "choose", "select", "choice", "selection", "proceed"];
    line.ends_with('?')
        || yes_or_no.iter().any(|sign| line.contains(sign))
        || (line.ends_with([':', '>']) && choice.iter().any(|sign| line.contains(sign)))
        // A list to pick from is drawn below its question.
        || clean.lines().rev().take(12).any(|line| {
            let line = line.to_lowercase();
            line.contains('❯') || line.contains("arrow keys") || line.contains("enter to select")
        })
}

/// Why it failed, from what it printed.
fn why(output: &str) -> String {
    #[cfg(not(target_family = "wasm"))]
    return super::agent_updates::reason(&strip_ansi(output));
    #[cfg(target_family = "wasm")]
    return strip_ansi(output).lines().last().unwrap_or_default().to_string();
}

/// How it ended, in the notice.
fn ended(what: &What, why: Option<&str>, id: u64) -> UpdateNotice {
    let name = what.name();
    let name = [("agent", name.as_str())];
    let title = match (what.kind(), why.is_none()) {
        (JobKind::Install, true) => translate_fmt("workspace.installs.agent-installed", "{agent} installed", &name),
        (JobKind::Install, false) => translate_fmt("workspace.installs.agent-not-installed", "{agent} wasn't installed", &name),
        (JobKind::Update, true) => translate_fmt("workspace.agent_updates.agent-updated", "{agent} updated", &name),
        (JobKind::Update, false) => translate_fmt("workspace.agent_updates.agent-not-updated", "{agent} wasn't updated", &name),
        (JobKind::Uninstall, true) => translate_fmt("workspace.installs.agent-removed", "{agent} removed", &name),
        (JobKind::Uninstall, false) => translate_fmt("workspace.installs.agent-not-removed", "{agent} wasn't removed", &name),
    };
    let detail = match (why, what) {
        (Some(why), _) => why.to_string(),
        (None, What::Machine(job)) => translate_fmt("workspace.installs.on-machine", "On {machine}.", &[("machine", &job.machine)]),
        (None, _) => translate("workspace.installs.ready", "It's ready to use."),
    };
    let tone = if why.is_some() { NoticeTone::Bad } else { NoticeTone::Good };
    UpdateNotice { title, detail, tone, id, button: None }
}

/// The spinner's frame now (one turn a second or so).
pub(super) fn spin() -> usize {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let elapsed = START.get_or_init(Instant::now).elapsed().as_millis();
    (elapsed / 100) as usize % crate::icons::SPINNER_FRAMES
}

impl WorkspaceView {
    /// Run `command` out of sight, or line it up behind the one running
    /// there. `in_sight` for one that is known to ask.
    pub(crate) fn begin_install(
        &mut self,
        what: What,
        command: String,
        cwd: Option<PathBuf>,
        in_sight: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.prompt_menu = None;
        if let Some(there) = self.installs.list.iter().find(|one| one.what.same(&what)) {
            let id = there.id;
            if there.state.busy() {
                self.say_installing(id, ctx);
                return;
            }
            self.drop_install(id, ctx);
        }
        self.installs.next += 1;
        let id = self.installs.next;
        let now = Instant::now();
        self.installs.list.push(Install {
            id,
            what,
            command,
            cwd,
            terminal: None,
            state: State::Waiting,
            since: now,
            output: String::new(),
            heard: now,
        });
        self.start_waiting_installs(ctx);
        if in_sight {
            self.show_install(id, true, ctx);
        } else {
            self.say_installing(id, ctx);
        }
        self.tell_chats_of_installs(false, ctx);
        self.follow_installs(ctx);
    }

    fn say_installing(&mut self, id: u64, ctx: &mut ViewContext<Self>) {
        let Some(install) = self.installs.get(id) else { return };
        let name = install.name();
        let name = [("agent", name.as_str())];
        let title = match install.what.kind() {
            JobKind::Install => translate_fmt("workspace.installs.installing-agent", "Installing {agent}…", &name),
            JobKind::Update => translate_fmt("workspace.status_updates.updating-agent", "Updating {agent}…", &name),
            JobKind::Uninstall => translate_fmt("workspace.installs.removing-agent", "Removing {agent}…", &name),
        };
        let detail = translate("workspace.installs.keep-working", "It runs in the background. You can keep working.");
        self.install_notice(UpdateNotice { title, detail, tone: NoticeTone::Neutral, id: 0, button: None }, ctx);
    }

    pub(super) fn install_notice(&mut self, mut notice: UpdateNotice, ctx: &mut ViewContext<Self>) {
        notice.id = self.update_notice.as_ref().map_or(1, |shown| shown.id + 1);
        self.show_notice(notice, ctx);
    }

    fn start_waiting_installs(&mut self, ctx: &mut ViewContext<Self>) {
        #[cfg(not(target_family = "wasm"))]
        let updating = super::status_updates::updating();
        #[cfg(target_family = "wasm")]
        let updating = false;
        let mut taken: Vec<Option<String>> = self
            .installs
            .list
            .iter()
            .filter(|one| one.state.busy() && one.state != State::Waiting)
            .map(|one| one.what.place().map(str::to_string))
            .collect();
        if updating {
            taken.push(None);
        }
        let mut next = Vec::new();
        for one in self.installs.list.iter().filter(|one| one.state == State::Waiting) {
            let place = one.what.place().map(str::to_string);
            if !taken.contains(&place) {
                taken.push(place);
                next.push(one.id);
            }
        }
        for id in next {
            self.start_install(id, ctx);
        }
    }

    fn start_install(&mut self, id: u64, ctx: &mut ViewContext<Self>) {
        let Some(install) = self.installs.get(id) else { return };
        let (command, cwd) = (install.command.clone(), install.cwd.clone());
        let terminal = self.new_installer_terminal(cwd, &command, false, ctx);
        let model = terminal.read(ctx, |view, _| view.terminal_model());
        ctx.subscribe_to_model(&model, move |view, _, event, ctx| match event {
            TerminalEvent::OutputChunk { bytes, .. } => {
                if let Some(install) = view.installs.get_mut(id) {
                    push_output(&mut install.output, &String::from_utf8_lossy(bytes));
                    install.heard = Instant::now();
                    if install.state == State::Asks {
                        install.state = State::Running;
                    }
                }
            }
            TerminalEvent::BlockCompleted { context } => {
                // What is run by hand afterwards counts as well: the person
                // may be putting it right.
                // No exit status means it ended out of reach; what is there
                // now says whether it worked.
                if context.success() || context.exit_code.is_none() {
                    view.check_install(id, ctx);
                } else if view.installs.get(id).is_some_and(|one| one.state.busy()) {
                    view.install_failed(id, &context.output_text, ctx);
                }
            }
            _ => {}
        });
        if let Some(install) = self.installs.get_mut(id) {
            install.terminal = Some(terminal);
            install.state = State::Running;
            install.since = Instant::now();
            install.heard = install.since;
            install.output.clear();
        }
    }

    fn install_failed(&mut self, id: u64, output: &str, ctx: &mut ViewContext<Self>) {
        let mut reason = why(output);
        if let Some(Install { what: What::Machine(job), .. }) = self.installs.get_mut(id) {
            let elevated = job.job.command.starts_with("sudo ");
            job.can_retry = tool_catalog::permission_denied(output) && job.job.may_elevate && !elevated;
            if job.can_retry {
                reason = translate("workspace.installs.needs-rights", "It needs administrator rights.");
            }
        }
        self.end_install(id, Err(reason), ctx);
    }

    /// See whether what it was for is there now.
    pub(crate) fn check_install(&mut self, id: u64, ctx: &mut ViewContext<Self>) {
        let Some(install) = self.installs.get_mut(id).filter(|one| one.state != State::Checking) else {
            return;
        };
        install.state = State::Checking;
        ctx.notify();
        match install.what.clone() {
            What::Machine(job) => self.check_machine_install(id, job, ctx),
            What::Adapter { .. } => self.end_install(id, Ok(()), ctx),
            What::Agent(agent) => {
                // Asks a login shell, so what the installer added to the
                // person's profile counts already.
                let found = async move { super::action_projects::prompt_agent_launch_command(agent).is_some() };
                ctx.spawn(found, move |view, found, ctx| {
                    if found {
                        view.prompt_installed_agents.insert(agent);
                    }
                    let name = agent.cli().unwrap_or(agent.command_key());
                    let ended = if found { Ok(()) } else { Err(not_found(name)) };
                    view.end_install(id, ended, ctx);
                });
            }
            What::Custom(custom) => {
                let found = async move { detect_custom_agents(&crate::setup::UiSettings::load()) };
                ctx.spawn(found, move |view, installed, ctx| {
                    let found = installed.contains(&custom_id(&custom.id));
                    view.custom_installed_agents = installed;
                    let command = custom.cli.as_deref().or_else(|| custom.launch.command.split_whitespace().next());
                    let ended = if found { Ok(()) } else { Err(not_found(command.unwrap_or(&custom.name))) };
                    view.end_install(id, ended, ctx);
                });
            }
        }
    }

    pub(super) fn end_install(&mut self, id: u64, ended_with: Result<(), String>, ctx: &mut ViewContext<Self>) {
        let Some(install) = self.installs.get_mut(id) else { return };
        let what = install.what.clone();
        log::info!("[installs] {}: {ended_with:?}", what.name());
        let words = ended(&what, ended_with.as_ref().err().map(String::as_str), 0);
        let worked = ended_with.is_ok();
        match ended_with {
            Ok(()) => self.drop_install(id, ctx),
            Err(why) => install.state = State::Failed(why),
        }
        // Over the page, its own window says why.
        if self.installs.shown != Some(id) {
            self.install_notice(words, ctx);
        }
        if worked && what.kind() == JobKind::Install {
            self.offer_full_screen(&what, ctx);
        }
        if !matches!(what, What::Machine(_)) {
            self.refresh_prompt_agents(ctx);
        }
        self.tell_chats_of_installs(true, ctx);
        self.start_waiting_installs(ctx);
        ctx.notify();
    }

    /// Forget one and end its terminal.
    fn drop_install(&mut self, id: u64, ctx: &mut ViewContext<Self>) {
        if self.installs.shown == Some(id) {
            self.close_prompt_agent_install(ctx);
        }
        let Some(at) = self.installs.list.iter().position(|one| one.id == id) else { return };
        if let Some(terminal) = self.installs.list.remove(at).terminal {
            self.close_host_pane_session(terminal.id());
            ctx.update_view(&terminal, |view, _| view.shutdown());
        }
    }

    /// Its terminal over the page.
    fn show_install(&mut self, id: u64, take_focus: bool, ctx: &mut ViewContext<Self>) {
        let Some(terminal) = self.installs.get(id).and_then(|one| one.terminal.clone()) else { return };
        self.close_prompt_agent_install(ctx);
        self.updates_menu_open = false;
        self.installs.shown = Some(id);
        self.prompt_install_terminal = Some(terminal.clone());
        if take_focus {
            ctx.focus(&terminal);
        }
        ctx.notify();
    }

    /// Its window was closed: what runs goes on, what failed is let go. True
    /// when the window was one of these.
    pub(super) fn hide_install(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let Some(id) = self.installs.shown.take() else { return false };
        self.prompt_install_terminal = None;
        if self.installs.get(id).is_some_and(|one| !one.state.busy()) {
            self.drop_install(id, ctx);
        }
        true
    }

    pub(crate) fn on_install_act(&mut self, act: &InstallAct, ctx: &mut ViewContext<Self>) {
        match act.clone() {
            InstallAct::FullScreen { agent, machine } => self.turn_on_full_screen(agent, machine, ctx),
            InstallAct::DragentSignIn => {
                self.dismiss_update_notice(ctx);
                self.handle_action(&super::WorkspaceAction::SignInFromHeader, ctx);
            }
            InstallAct::Show(id) => self.show_install(id, true, ctx),
            InstallAct::Stop(id) => {
                self.drop_install(id, ctx);
                self.tell_chats_of_installs(false, ctx);
                self.start_waiting_installs(ctx);
            }
            InstallAct::Again(id) => {
                if let Some(install) = self.installs.get(id) {
                    let (what, command, cwd) = (install.what.clone(), install.command.clone(), install.cwd.clone());
                    self.begin_install(what, command, cwd, false, ctx);
                }
            }
        }
        ctx.notify();
    }

    /// The shown one again, with administrator rights. These are asked for in
    /// its terminal.
    pub(super) fn retry_install_elevated(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(install) = self.installs.shown() else { return };
        let What::Machine(mut job) = install.what.clone() else { return };
        if !job.can_retry {
            return;
        }
        let cwd = install.cwd.clone();
        job.job.command = tool_catalog::elevated(&job.job.command);
        job.can_retry = false;
        let command = job.job.command.clone();
        self.begin_install(What::Machine(job), command, cwd, true, ctx);
    }

    /// Redraw while something installs, and bring up a terminal that waits
    /// for an answer.
    fn follow_installs(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.installs.following {
            self.installs.following = true;
            self.follow_installs_on(ctx);
        }
    }

    fn follow_installs_on(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.notify();
        self.installs.following = self.installs.busy();
        if !self.installs.following {
            return;
        }
        // An update that held one up may have ended.
        self.start_waiting_installs(ctx);
        let asking = self.installs.list.iter_mut().find(|one| {
            one.state == State::Running && one.terminal.is_some() && asks(&one.output, one.heard.elapsed())
        });
        if let Some(install) = asking {
            install.state = State::Asks;
            let id = install.id;
            // Never over another window, and never taking what the person is
            // typing somewhere else for an answer.
            if self.prompt_install_terminal.is_none() && self.prompt_install_error.is_none() {
                self.show_install(id, false, ctx);
            }
        }
        ctx.spawn(warpui::r#async::Timer::after(TICK), |view, _, ctx| view.follow_installs_on(ctx));
    }

    /// The chats open in this window.
    pub(super) fn chats(&self) -> Vec<warpui::ViewHandle<crate::chat::tab::ChatTabView>> {
        let panes = self.surfaces().flat_map(|(_, panes)| panes.iter());
        panes
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Chat(chat) => Some(chat.clone()),
                _ => None,
            })
            .collect()
    }

    /// Chats say what is being installed for them, and go on once it is.
    fn tell_chats_of_installs(&mut self, ended: bool, ctx: &mut ViewContext<Self>) {
        for chat in self.chats() {
            let (agent, folder) = chat.read(ctx, |chat, _| (chat.agent().to_string(), chat.folder().to_path_buf()));
            let machine = crate::remote_fs::resolve(&folder).map(|there| there.machine_id);
            let installing = self.installs.installing(&agent, machine.as_deref());
            chat.update(ctx, |chat, ctx| {
                chat.set_installing(installing, ctx);
                if ended {
                    chat.check_installed(ctx);
                    #[cfg(not(target_family = "wasm"))]
                    chat.look_again(ctx);
                }
            });
        }
    }

    /// A chat asks for what it needs to talk to `agent` in its folder.
    pub(super) fn install_for_chat(&mut self, agent: &str, folder: PathBuf, ctx: &mut ViewContext<Self>) {
        let adapter = dragent_acp::chat_agent(agent).and_then(|known| known.adapter);
        let known = PromptAgent::ALL.into_iter().find(|known| known.cli() == Some(agent));
        match (adapter, known) {
            (Some(adapter), _) => {
                let what = What::Adapter { agent: agent.to_string() };
                self.begin_install(what, adapter.to_string(), Some(folder), false, ctx);
            }
            (None, Some(known)) => match self.machine_agents(Some(&folder), ctx) {
                Some(machine) => self.install_agent_on_machine(&machine, known, ctx),
                None => self.open_prompt_agent_install(known, ctx),
            },
            (None, None) => {}
        }
    }
}

fn not_found(command: &str) -> String {
    translate_fmt(
        "workspace.installs.not-found",
        "The installer finished, but “{command}” can't be found.",
        &[("command", command)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_question_brings_the_terminal_up() {
        let long = Duration::from_secs(4);
        let short = Duration::from_millis(500);
        // A password is asked for at once.
        assert!(asks("Fetching…\n[sudo] password for me: ", short));
        assert!(asks("\u{1b}[1mPassword:\u{1b}[0m", short));
        for question in [
            "Proceed with installation? (y/N) ",
            "Do you want to continue?",
            "Press ENTER to continue",
            "Enter your choice:",
            "Pick one\n❯ Yes\n  No\n",
        ] {
            assert!(!asks(question, short), "{question}");
            assert!(asks(question, long), "{question}");
        }
        for work in ["", "Downloading 40%", "Downloading codex:\n", "added 3 packages\n", "==> Fetching: ", "me@mac ~ %"] {
            assert!(!asks(work, Duration::from_secs(600)), "{work}");
        }
    }
}
