//! What the guided tour says, and where each step belongs.

use crate::i18n::{translate, translate_fmt};
use crate::icons::AppIcon;
use crate::terminal::view::terminal_tour::{ASK_BOX, ASK_BUTTON};

/// The switch between chat and terminal in the agent menu.
pub(crate) const MODE_ROW: &str = "prompt_mode_row";
/// The launch card's buttons.
pub(crate) const LAUNCH_BUTTONS: &str = "agent-picker-start";
/// The sidebar's Chats heading.
pub(crate) const CHATS_HEADER: &str = "chats-header-row";
/// The projects a new chat can start in, from the arrow beside the +.
pub(crate) const CHAT_PROJECTS: &str = "chats-projects-menu";
/// The row of agents in a workspace.
pub(crate) const AGENT_ROW: &str = "agent-strip-row";

/// A menu a step opens to point into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    Agent,
    ChatProjects,
    /// The agent's box in the terminal in front.
    AskBox,
}

/// The screen in front: each has its own part of the tour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The screen that starts a new workspace.
    Creation,
    /// The card that opens from an agent's icon.
    LaunchCard,
    Workspace,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    /// Kept once seen, so never reuse or rename one.
    pub id: &'static str,
    pub place: Place,
    /// The `SavePosition` it points at.
    pub anchor: &'static str,
    /// The menu it points into, which it opens.
    pub opens: Option<Menu>,
    /// Part of the first tour, which kept one mark for all of its steps.
    pub first_tour: bool,
    pub icon: AppIcon,
}

const fn step(id: &'static str, place: Place, anchor: &'static str, icon: AppIcon) -> Step {
    Step {
        id,
        place,
        anchor,
        opens: None,
        first_tour: false,
        icon,
    }
}

const fn first(step: Step) -> Step {
    Step {
        first_tour: true,
        ..step
    }
}

/// The sidebar's chats, and their projects: in both screens beside it.
const fn chats(place: Place) -> Step {
    step("chats", place, CHATS_HEADER, AppIcon::MessageSquare)
}

const fn chat_project(place: Place) -> Step {
    Step {
        opens: Some(Menu::ChatProjects),
        ..step("chat-project", place, CHAT_PROJECTS, AppIcon::FolderOpen)
    }
}

pub(crate) const CHAT_OR_TERMINAL: &str = "chat-or-terminal";
/// How to call the agent in a terminal, and what its box takes.
pub(crate) const ASK_AGENT: &str = "ask-agent";
pub(crate) const ASK_BOX_STEP: &str = "ask-box";

pub(crate) const STEPS: &[Step] = &[
    first(step(
        "prompt",
        Place::Creation,
        "prompt_add",
        AppIcon::Agent,
    )),
    step(
        "project",
        Place::Creation,
        "prompt_project",
        AppIcon::FolderOpen,
    ),
    step(
        "agent",
        Place::Creation,
        "prompt_agent_chip",
        AppIcon::Agent,
    ),
    Step {
        opens: Some(Menu::Agent),
        ..step(
            CHAT_OR_TERMINAL,
            Place::Creation,
            MODE_ROW,
            AppIcon::MessageSquare,
        )
    },
    step(
        "access",
        Place::Creation,
        "prompt_access_chip",
        AppIcon::Lock,
    ),
    step(
        "own-copy",
        Place::Creation,
        "prompt_worktree",
        AppIcon::GitBranch,
    ),
    step("team", Place::Creation, "prompt_team_chip", AppIcon::Layers),
    chats(Place::Creation),
    chat_project(Place::Creation),
    step(
        CHAT_OR_TERMINAL,
        Place::LaunchCard,
        LAUNCH_BUTTONS,
        AppIcon::MessageSquare,
    ),
    first(step("rail", Place::Workspace, "rail-home", AppIcon::Layers)),
    chats(Place::Workspace),
    chat_project(Place::Workspace),
    first(step(
        "open-tab",
        Place::Workspace,
        crate::workspace::header::NEW_TAB_BUTTON_POSITION,
        AppIcon::Terminal,
    )),
    first(step(
        "workspace",
        Place::Workspace,
        crate::workspace::view_render::PANE_AREA_TAG,
        AppIcon::Agent,
    )),
    step(ASK_AGENT, Place::Workspace, ASK_BUTTON, AppIcon::Agent),
    Step {
        opens: Some(Menu::AskBox),
        ..step(ASK_BOX_STEP, Place::Workspace, ASK_BOX, AppIcon::Agent)
    },
    first(step(
        "sidebar",
        Place::Workspace,
        "workspace_right_panel",
        AppIcon::LayoutRight,
    )),
    step("agent-row", Place::Workspace, AGENT_ROW, AppIcon::Agent),
    step(
        "usage",
        Place::Workspace,
        crate::workspace::app_rail::RAIL_USAGE_TAG,
        AppIcon::Asset("icons/activity.svg"),
    ),
];

impl Step {
    pub(super) fn title(&self) -> String {
        match self.id {
            "prompt" => translate("workspace.tour.prompt-title", "The prompt"),
            "project" => translate("workspace.tour.project-title", "Where it works"),
            "chat-project" => translate(
                "workspace.tour.chat-project-title",
                "Start a chat in a project",
            ),
            "agent" => translate("workspace.tour.agent-title", "Who does the work"),
            CHAT_OR_TERMINAL => {
                translate("workspace.tour.chat-or-terminal-title", "Chat or terminal?")
            }
            "access" => translate("workspace.tour.access-title", "What it may do on its own"),
            "own-copy" => translate("workspace.tour.own-copy-title", "A copy of your project"),
            "team" => translate("workspace.tour.team-title", "A team for bigger jobs"),
            "rail" => translate("workspace.tour.rail-title", "The rail"),
            "chats" => translate("workspace.tour.chats-title", "Your chats"),
            "open-tab" => translate("workspace.tour.open-tab-title", "Open a tab"),
            "workspace" => translate("workspace.tour.workspace-title", "Your workspace"),
            "sidebar" => translate("workspace.tour.sidebar-title", "The right sidebar"),
            ASK_AGENT => translate("workspace.tour.ask-agent-title", "Call the agent"),
            ASK_BOX_STEP => translate("workspace.tour.ask-box-title", "Write to it here"),
            "agent-row" => translate("workspace.tour.agent-row-title", "Start another agent"),
            "usage" => translate("workspace.tour.usage-title", "What you have left"),
            _ => String::new(),
        }
    }

    pub(super) fn body(&self) -> String {
        match self.id {
            "prompt" => translate("workspace.tour.prompt-body", "Describe what you want done, or attach files and links. The agent works in this workspace."),
            "project" => translate("workspace.tour.project-body", "Pick the project the agent works in. The same list opens, creates or clones another one."),
            "chat-project" => translate("workspace.tour.chat-project-body", "The arrow beside + lists your projects. Pick one and a new chat opens in it, so the agent can read and change its files."),
            "agent" => translate("workspace.tour.agent-body", "Pick the agent, its model and its effort: how long it thinks. Dragent remembers what you last picked for each agent."),
            CHAT_OR_TERMINAL => translate("workspace.tour.chat-or-terminal-body", "It is the same agent, shown in two ways. With most agents you can move a conversation to the other one later."),
            "access" => translate("workspace.tour.access-body", "With full access it works without stopping. Pick another level here if you want it to ask you first."),
            "own-copy" => translate("workspace.tour.own-copy-body", "Pick where the agent works. A new worktree is a separate copy of your project on its own branch, so your files stay as they are."),
            "team" => translate("workspace.tour.team-body", "One agent leads and shares the work out to others. You follow them all in Agent Coordination."),
            "rail" => translate("workspace.tour.rail-body", "Workspaces, tasks, code reviews, automations and Agent Coordination live here."),
            "chats" => translate("workspace.tour.chats-body", "Every conversation with an agent is listed here. The + starts a new one without a project, to ask anything."),
            "open-tab" => translate("workspace.tour.open-tab-body", "The + opens a new terminal, agent or browser tab. Each tab keeps its own panes and layout."),
            "workspace" => translate("workspace.tour.workspace-body", "Run commands and agents here. Split panes, or switch tabs without losing your layout."),
            "sidebar" => translate("workspace.tour.sidebar-body", "Files, Changes, Review, Search and the Browser stay open beside your work as you switch tabs."),
            ASK_AGENT => translate_fmt("workspace.tour.ask-agent-body", "The line below is for commands. To write to the agent, press {keys} or click Ask. Its box stays closed until you do.", &[("keys", ask_keys())]),
            ASK_BOX_STEP => translate_fmt("workspace.tour.ask-box-body", "Say what you need, and add pictures, files or @ mentions. It sees this terminal and answers above. {keys} opens the box, Esc leaves it.", &[("keys", ask_keys())]),
            "agent-row" => translate("workspace.tour.agent-row-body", "Click an agent to open it in this workspace. The + installs more agents."),
            "usage" => translate("workspace.tour.usage-body", "See how much of each agent's plan you have used, and when it starts again."),
            _ => String::new(),
        }
    }
}

/// The keys that open the agent's box in a terminal.
pub(super) fn ask_keys() -> &'static str {
    crate::terminal::suggestion::key_name(crate::terminal::view::actions::SuggestAct::Ask)
}

/// What a chat is, in a line.
pub(crate) fn about_chat() -> String {
    translate(
        "workspace.tour.about-chat",
        "A clean conversation: messages, plans and file changes.",
    )
}

/// What an agent in a terminal is, in a line.
pub(crate) fn about_terminal() -> String {
    translate(
        "workspace.tour.about-terminal",
        "The agent's own command-line screen, with all its commands.",
    )
}

/// The steps of `place` still to show, in order: not `seen`, and on screen.
pub(super) fn to_show(
    place: Place,
    seen: impl Fn(&Step) -> bool,
    on_screen: impl Fn(&Step) -> bool,
) -> Vec<&'static Step> {
    STEPS
        .iter()
        .filter(|step| step.place == place && !seen(step) && on_screen(step))
        .collect()
}
