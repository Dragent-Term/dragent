//! An agent chat's message box: what the chat tab tells it, and what it asks
//! the tab to do. It never talks to the host itself.

mod context;
mod dictation;
pub(in crate::chat) mod draft;
mod agent_menu;
mod compact;
mod input;
mod keys;
mod mention;
mod menu;
mod named;
mod others;
mod page_words;
mod paste;
pub(in crate::chat) mod pictures;
mod project;
pub mod answers;
pub mod quotes;
mod render;
mod render_menus;
mod render_slash;
mod render_waiting;
mod slash;
mod stash;
mod shortcuts;
#[cfg(test)]
pub(crate) mod tests;
mod view;
mod waiting;

use std::path::PathBuf;

use dragent_host::chat::{Access, AgentCommand, Chat};
use uuid::Uuid;
use warpui::fonts::FamilyId;

pub use compact::{is_cards, Compact};
pub use context::{count as token_count, Memory};
pub use draft::{delete_paste, new_paste_path, write_private, Draft};
pub use mention::no_prompt_link;
pub use menu::Menu;
pub use others::Other;
pub(in crate::chat) use paste::PasteCatcher;
pub(in crate::chat) use render::file_icon;
pub use project::{no_project, ProjectChoice};
pub use shortcuts::register as register_shortcuts;
pub use slash::{is_dragent, Command};
pub use view::{ChatComposer, ComposerAction};

/// The faces the box draws in.
#[derive(Clone, Copy, Debug)]
pub struct ComposerFonts {
    pub ui: FamilyId,
    pub mono: FamilyId,
}

/// One entry of a menu in the box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuChoice {
    pub id: String,
    pub name: String,
    pub about: Option<String>,
}

/// A sign-in the agent can work with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// "system", or a profile's id.
    pub id: String,
    pub name: String,
    /// The colour picked for it in Settings, by name.
    pub accent: Option<String>,
}

/// Where a new chat will work, shown over the field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub computer: String,
    pub project: String,
    pub branch: Option<String>,
    /// The project's own folder; `None` for no project.
    pub root: Option<PathBuf>,
    /// Another project can be picked until the first message.
    pub can_move: bool,
}

/// Everything the box shows, whole each time something changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComposerState {
    /// `None` until the first message creates the chat.
    pub chat: Option<Chat>,
    /// "claude", "codex": can be changed until the first message.
    pub agent: String,
    /// Agents that can be picked for a new chat.
    pub agents: Vec<MenuChoice>,
    /// Those of them installed where the chat runs; `None` until looked up.
    pub installed_agents: Option<Vec<String>>,
    /// Those of them that aren't signed in: they can't be picked.
    pub signed_out_agents: Vec<String>,
    pub models: Vec<MenuChoice>,
    pub model: Option<String>,
    pub efforts: Vec<MenuChoice>,
    /// The model is known to have no levels: the menu says so.
    pub no_effort: bool,
    pub effort: Option<String>,
    pub access: Access,
    /// Work faster, when the agent can.
    pub fast: bool,
    /// Split big work among many helpers, when the agent can.
    pub ultracode: bool,
    /// The agent's accounts, to pick from until the first message.
    pub accounts: Vec<Account>,
    pub account: String,
    pub place: Option<Place>,
    /// The projects to pick from, once asked for.
    pub projects: Vec<ProjectChoice>,
    /// A turn is running: Stop shows, and Enter makes a message wait.
    pub working: bool,
    /// The agent can take a message into the running turn.
    pub can_steer: bool,
    /// How full the agent's memory is, once it said so.
    pub context: Option<Memory>,
    /// The folder a new chat will work in, for `@` before it exists.
    pub folder: PathBuf,
    /// The person's setting: Enter steers and Cmd/Ctrl+Enter waits.
    pub steer_on_enter: bool,
    /// Markdown looks like it while it is typed.
    pub live_formatting: bool,
    /// What the person may want to say next: Tab takes it into an empty box.
    pub suggestion: Option<String>,
    /// A message can go to other models too, each in a chat of its own.
    pub can_ask_others: bool,
    /// What the empty field asks for, instead of the usual words.
    pub asks: Option<String>,
    /// Messages already sent in this chat, oldest first, for Up and Down.
    pub sent: Vec<String>,
    /// The `/` commands and skills the agent offers, last known.
    pub commands: Vec<AgentCommand>,
    /// The small box of a terminal's agent; `None`: a chat's own.
    pub compact: Option<Compact>,
}

impl ComposerState {
    /// Whether it has the Ultracode switch: a chat whose agent said it can,
    /// or a new one with a model that thinks as hard as that needs.
    pub fn can_ultracode(&self) -> bool {
        match &self.chat {
            Some(chat) => chat.more.can_ultracode,
            None => self.agent == "claude" && self.efforts.iter().any(|effort| effort.id == "xhigh"),
        }
    }

    /// The box of a side chat.
    pub fn is_side(&self) -> bool {
        self.chat.as_ref().is_some_and(|chat| chat.more.side_of.is_some())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ComposerEvent {
    /// `steer`: into the running turn; else it waits when one is running.
    Send { id: Uuid, text: String, files: Vec<PathBuf>, steer: bool },
    Stop,
    EditWaiting { id: Uuid, text: String },
    MoveWaiting { id: Uuid, to: usize },
    RemoveWaiting { id: Uuid },
    ResumeWaiting,
    /// Send a waiting message into the running turn now.
    SteerWaiting { id: Uuid },
    Agent(String),
    /// Install this agent (it isn't installed where the chat runs).
    InstallAgent(String),
    /// Sign in to this agent; then the chat is with it.
    SignInAgent(String),
    /// Another agent goes on with a chat that is already running, from the
    /// next message.
    HandOverAgent(String),
    /// Another account of this chat's agent, likewise.
    HandOverAccount(String),
    Model(String),
    Effort(String),
    Access(Access),
    Fast(bool),
    Ultracode(bool),
    /// Put the chat away until this time (ms since the epoch).
    Snooze(i64),
    /// The account a new chat should use.
    Account(String),
    /// The project menu opened: it wants the projects.
    ProjectsWanted,
    /// The project a new chat should work in; `None` for none.
    Project(Option<PathBuf>),
    /// The message about to go is about the page in the browser: answer with
    /// [`ChatComposer::page_came`].
    PageWanted,
    /// The person looked at an attached picture or file.
    OpenFile(PathBuf),
    /// Show where these quoted words are from.
    GoToQuote(String),
    /// These get this message too, each in a new chat.
    AlsoAsk { to: Vec<Other>, text: String, files: Vec<PathBuf> },
    /// What is typed or attached may have changed.
    Drafted,
    /// The box grew or shrank.
    Resized,
    /// A Dragent command typed as `/name` and sent from the box.
    Command(Command),
}
