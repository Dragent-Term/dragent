//! Going on with a conversation in the other place: a chat in a terminal,
//! or a terminal agent's conversation in a chat.
//!
//! A chat gives the terminal a copy and stays as it is, so nothing is lost
//! when both go on. While both are open, each leads back to the other. A terminal's conversation moves: one session can't have
//! two agents writing it, so its tab closes once the chat has it.

use dragent_host::agent_history::PastSession;
use dragent_host::agent_sessions;
use dragent_host::chat::{Access, Chat, ChatAnswer, ChatRequest, FromTerminal, TerminalCopy};
use uuid::Uuid;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement, Text,
};
use warpui::{AppContext, ViewContext};
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::action::PromptAgent;
use super::action_projects::{agent_command_config, prompt_agent_for_key};
use super::agent_definition::AgentDefinition;
use super::agent_launch_picker::AgentLaunchExtras;
use super::chat_start::{can_chat, picked_access};
use super::chat_tabs::ChatTabAction;
use super::pane::WorkspacePane;
use super::pane_layout::SplitSide;
use super::project_prompt::{env_row, EnvRowCtx, EnvironmentTrailing};
use super::view::WorkspaceView;
use super::{ErrorNotice, WorkspaceAction};
use crate::chat::tab::link::host_of;
use crate::chat::tab::state::SEEN_ALL;
use crate::chat::tab::Address;
use crate::i18n::{translate, translate_fmt};
use crate::icons::AppIcon;
use crate::setup::agent_command::{build_prompt_command, PromptSource};
use crate::setup::settings::AgentCommandConfig;
use crate::terminal::view::agent_launch_choices as launch;

/// What the tab in front can go on as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Offer {
    /// A chat: the agent it has, then those that worked on it before.
    Terminal {
        chat: Uuid,
        agents: Vec<PromptAgent>,
        /// The terminals that went on from it and are open.
        copies: Vec<(PromptAgent, Uuid)>,
        busy: bool,
    },
    /// The agent in terminal `pane`.
    Chat {
        pane: Uuid,
        agent: PromptAgent,
        /// The open chat it went on from.
        from: Option<Uuid>,
        busy: bool,
    },
}

#[cfg(test)]
impl Offer {
    pub(super) fn offers(&self, keys: &[&str]) -> bool {
        matches!(self, Self::Terminal { agents, .. }
            if agents.iter().map(|agent| agent.command_key()).eq(keys.iter().copied()))
    }
}

fn access_for(access: Access) -> launch::Access {
    match access {
        // A terminal has no planning that ends by itself: asking is as careful.
        Access::Plan | Access::Ask => launch::Access::Ask,
        Access::AcceptEdits => launch::Access::AcceptEdits,
        Access::Full => launch::Access::Full,
    }
}

/// `command` allowing at most `access`, and what has to be set for that. What
/// the agent has no flag for becomes asking. `None`: it can't be told to ask.
fn allowing(command: &str, agent: &str, access: launch::Access) -> Option<(String, Variables)> {
    let as_it_is = || (command.trim().to_string(), NO_VARIABLES);
    if let Some(command) = launch::command_with_access(command, agent, access) {
        let asks = access == launch::Access::Ask;
        return Some((command, if asks { launch::asking_env(agent) } else { NO_VARIABLES }));
    }
    // One that never asks doesn't in the chat either.
    if access == launch::Access::Full || !Access::AcceptEdits.kept_by(agent) {
        return Some(as_it_is());
    }
    let command = launch::command_with_access(command, agent, launch::Access::Ask)?;
    Some((command, launch::asking_env(agent)))
}

type Variables = &'static [(&'static str, &'static str)];
const NO_VARIABLES: Variables = &[];

fn is_powershell(shell: &str) -> bool {
    let name = shell.rsplit(['/', '\\']).next().unwrap_or(shell);
    matches!(name.trim_end_matches(".exe"), "pwsh" | "powershell")
}

/// What sets `variables` for a command written after it. None of them holds
/// a quote.
fn setting(variables: &[(&str, &str)], powershell: bool) -> String {
    let one = |(name, value): &(&str, &str)| match powershell {
        true => format!("$env:{name}='{value}'; "),
        false => format!("{name}='{value}' "),
    };
    variables.iter().map(one).collect()
}

/// The command that starts `copy`'s agent in a terminal whose shell is `shell`.
fn start_command(
    copy: &TerminalCopy,
    config: &AgentCommandConfig,
    shell: &str,
) -> Result<String, String> {
    let agent = copy.agent.as_str();
    // A copied session is opened as a plain launch; a fresh one takes its
    // prompt the way the agent's own settings say.
    let fresh = copy.copy_of.is_none();
    let base = match fresh && !config.prompt_command.trim().is_empty() {
        true => &config.prompt_command,
        false => &config.command,
    };
    let (base, variables) = allowing(base, agent, access_for(copy.access)).ok_or_else(|| {
        translate_fmt(
            "workspace.chat_moves.cant-ask",
            "{name} can't be told to ask first in a terminal, as this chat does.",
            &[("name", &crate::chat::tab::state::agent_name(agent))],
        )
    })?;
    let base = base.trim().trim_end_matches(" --").to_string();
    let extras = AgentLaunchExtras {
        model: copy.model.clone(),
        effort: copy.effort.clone(),
    };
    let flags = super::action_workspace_tabs::picker_launch_flags(agent, &extras);
    let mut first: Vec<&str> = flags.split_whitespace().collect();
    let mut last = String::new();
    if let Some(session) = &copy.copy_of {
        // Agents name their own sessions: nothing a shell would act on.
        if !session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(format!("not a session: {session}"));
        }
        match agent {
            "claude" => last = format!(" --resume {session} --fork-session"),
            "opencode" => last = format!(" --session {session} --fork"),
            "codex" => {
                first.insert(0, "fork");
                last = format!(" {session}");
            }
            _ => return Err(format!("{agent} can't copy a session")),
        }
    }
    let command = format!("{}{last}", launch::after_program(&base, &first.join(" ")));
    // PowerShell sets them in a statement of its own, before everything.
    let powershell = is_powershell(shell);
    let mut variables: Vec<(&str, &str)> = variables.to_vec();
    let effort = super::action_workspace_tabs::picker_launch_variable(agent, &extras);
    variables.extend(effort.as_ref().map(|(name, value)| (*name, value.as_str())));
    let set = setting(&variables, powershell);
    let (before, command) = match powershell {
        true => (set, command),
        false => (String::new(), format!("{set}{command}")),
    };
    let Some(told) = &copy.told else {
        return Ok(before + &command);
    };
    // Some answer once and are then started again, with access of its own.
    let again = config.prompt_suffix.strip_prefix("; ").and_then(|again| {
        let (again, _) = allowing(again, agent, access_for(copy.access))?;
        Some(format!("; {again}"))
    });
    let suffix = again.as_ref().unwrap_or(&config.prompt_suffix);
    let (command, suffix, stdin) = match fresh {
        true => (command, suffix.as_str(), config.prompt_stdin),
        false if agent == "opencode" => (format!("{command} --prompt"), "", false),
        false => (command, "", false),
    };
    build_prompt_command(
        &command,
        "",
        suffix,
        stdin,
        PromptSource::File(told),
        shell,
        "copy",
    )
    .map(|command| before + &command)
}

/// The chat that takes over the conversation in terminal `pane`. Waits for
/// the host: background threads only.
fn take_over(pane: Uuid) -> Result<Chat, String> {
    let not_yet = || {
        translate(
            "workspace.chat_moves.not-saved-yet",
            "The agent hasn't saved this conversation yet. Try again after its first reply.",
        )
    };
    let record = agent_sessions::load(pane).ok_or_else(not_yet)?;
    let session = match record.conversation_id.clone() {
        None if record.used => return Err(not_yet()),
        session => session.unwrap_or_default(),
    };
    // Its own reports know better than its screen whether it waits for an answer.
    let settled = !record.active
        || agent_sessions::load_activity(pane).is_none()
        || agent_sessions::is_between_turns(pane);
    if !settled {
        return Err(translate(
            "workspace.chat_moves.still-working",
            "The agent is still working or waits for your answer. Try again when it has finished.",
        ));
    }
    let options = record.resume_options.clone().unwrap_or_default();
    let request = ChatRequest::FromTerminal(FromTerminal {
        pane,
        workspace: None,
        session,
        model: launch::current_model(&record.provider, &options),
        effort: launch::current_effort(&record.provider, &options),
        access: picked_access(launch::current_access(&record.provider, &options)),
    });
    match host_of(&record.cwd).chat(request)? {
        ChatAnswer::Chat(chat) => Ok(chat),
        _ => Err(translate(
            "workspace.chat_moves.no-answer",
            "The chat couldn't be opened. Try again.",
        )),
    }
}

impl WorkspaceView {
    pub(super) fn move_offer(&self, app: &AppContext) -> Option<Offer> {
        if !crate::chat::tab::enabled() || self.project_start_visible {
            return None;
        }
        let tab = self.tabs.iter().find(|tab| tab.id == self.active_tab_id)?;
        match &tab.pane {
            WorkspacePane::Chat(chat) => chat.read(app, |view, app| {
                let chat = view.chat_id()?;
                let mut agents = vec![prompt_agent_for_key(view.agent())?];
                agents.extend(
                    view.earlier_agents()
                        .iter()
                        .filter_map(|agent| prompt_agent_for_key(agent)),
                );
                view.has_words().then(|| Offer::Terminal {
                    chat,
                    agents,
                    copies: self.open_copies_of(chat, app),
                    busy: view.working(),
                })
            }),
            WorkspacePane::Terminal(terminal) => {
                let pane = tab.pane.pane_uuid(app);
                let from = self.open_chat_behind(pane, app);
                let (provider, opened_as, busy) = terminal.read(app, |view, app| {
                    (view.cli_chat_provider(app), view.agent_id.clone(), view.cli_chat_busy(app))
                });
                // Back to the open chat it came from, any of them can go.
                let provider = provider.or(opened_as.filter(|_| from.is_some()));
                let agent = prompt_agent_for_key(&provider?).filter(|agent| can_chat(*agent))?;
                // Its record is on the other computer.
                if crate::remote_fs::is_remote(&tab.pane.cwd(app)) {
                    return None;
                }
                // Whose conversation it is, or that nothing was said yet, is
                // known only from the agent's own record.
                let known = || {
                    agent_sessions::load_cached(pane)
                        .is_some_and(|record| record.conversation_id.is_some() || !record.used)
                };
                if from.is_none() && !known() {
                    return None;
                }
                Some(Offer::Chat {
                    pane,
                    agent,
                    from,
                    busy,
                })
            }
            _ => None,
        }
    }

    /// The Environment card's row for going on in the other place.
    pub(super) fn render_continue_rows(
        &self,
        cx: &EnvRowCtx<'_>,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        let offer = self.move_offer(app)?;
        Some(continue_rows(
            cx,
            &offer,
            self.chat_tabs.choosing,
            self.chat_tabs.moving,
        ))
    }

    pub(super) fn continue_in_terminal(&mut self, agent: PromptAgent, ctx: &mut ViewContext<Self>) {
        let Some(Offer::Terminal { chat, copies, busy, .. }) = self.move_offer(ctx) else {
            return;
        };
        if let Some((_, pane)) = copies.into_iter().find(|(copy, _)| *copy == agent) {
            self.chat_tabs.choosing = false;
            return self.go_to_terminal(pane, ctx);
        }
        if busy {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == self.active_tab_id) else {
            return;
        };
        if std::mem::replace(&mut self.chat_tabs.moving, true) {
            return;
        }
        self.chat_tabs.choosing = false;
        let folder = tab.pane.cwd(ctx);
        let agent = agent.command_key().to_string();
        ctx.spawn(
            async move {
                match host_of(&folder).chat(ChatRequest::ToTerminal {
                    chat,
                    agent: Some(agent),
                })? {
                    ChatAnswer::Terminal(copy) => Ok((copy, crate::setup::UiSettings::load())),
                    _ => Err("not a copy".to_string()),
                }
            },
            move |view, found: Result<_, String>, ctx| {
                view.chat_tabs.moving = false;
                let before = view.active_tab_id;
                let opened =
                    found.and_then(|(copy, settings)| view.open_copy(copy, &settings, ctx));
                if let Err(error) = opened {
                    view.show_error_notice(ErrorNotice::ContinueConversation, error, ctx);
                }
                let copy = view.tabs.iter().find(|tab| tab.id == view.active_tab_id && tab.id != before);
                if let Some(pane) = copy.map(|tab| tab.pane.pane_uuid(ctx)) {
                    view.went_on_from(pane, chat, ctx);
                }
                ctx.notify();
            },
        );
        ctx.notify();
    }

    fn open_copy(
        &mut self,
        copy: TerminalCopy,
        settings: &crate::setup::UiSettings,
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        let agent = prompt_agent_for_key(&copy.agent).ok_or_else(|| copy.agent.clone())?;
        let config = agent_command_config(agent, settings);
        // Said before a tab opens for it.
        start_command(&copy, &config, "/bin/sh")?;
        let session = PastSession {
            provider: copy.agent.clone(),
            id: copy.copy_of.clone().unwrap_or_default(),
            title: copy.title.clone(),
            cwd: copy.folder.clone(),
            account: copy.account.clone(),
            ..PastSession::default()
        };
        self.open_session(session, &|shell| start_command(&copy, &config, shell), ctx)
    }

    pub(super) fn continue_in_chat(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(Offer::Chat { pane, from, busy, .. }) = self.move_offer(ctx) else {
            return;
        };
        if from.is_some_and(|chat| self.go_to_chat(chat, ctx)) || busy {
            return;
        }
        if std::mem::replace(&mut self.chat_tabs.moving, true) {
            return;
        }
        ctx.spawn(async move { take_over(pane) }, move |view, taken, ctx| {
            view.chat_tabs.moving = false;
            match taken {
                Ok(chat) => view.chat_took_over(chat, pane, ctx),
                Err(error) => view.show_error_notice(ErrorNotice::ContinueConversation, error, ctx),
            }
            ctx.notify();
        });
        ctx.notify();
    }

    /// `chat` has the conversation of terminal `pane`: show it in the place
    /// the terminal has, and close the terminal.
    pub(super) fn chat_took_over(&mut self, chat: Chat, pane: Uuid, ctx: &mut ViewContext<Self>) {
        let address = Address {
            chat: Some(chat.id),
            agent: chat.agent,
            reading: None,
            seen: SEEN_ALL,
        };
        let place = self
            .tabs
            .iter()
            .position(|tab| !tab.pane.is_settings() && tab.pane.pane_uuid(ctx) == pane)
            .filter(|_| !self.project_start_visible);
        match place {
            Some(place) => {
                let (old, project) = (self.tabs[place].id, self.tabs[place].project_root.clone());
                let tab = self.chat_tab(address, Uuid::new_v4(), chat.folder, project, ctx);
                if let Some(layout) = self.split_tree.as_mut() {
                    layout.split_pane(old, tab.id, SplitSide::Right);
                }
                tab.pane.focus(ctx);
                self.active_pane_id = Some(tab.pane.id());
                self.active_tab_id = tab.id;
                self.tabs.insert(place + 1, tab);
                self.after_agent_surface_created(ctx);
            }
            // The person went to another tab meanwhile.
            None => {
                self.show_owner(&chat.folder, ctx);
                if self
                    .open_new_chat(address, Some(chat.folder), ctx)
                    .is_none()
                {
                    return;
                }
            }
        }
        self.close_agent_tab(pane, ctx);
    }
}

/// The row that goes on with `offer`, and under it, once opened, the agents
/// of the chat to choose from.
pub(super) fn continue_rows(
    cx: &EnvRowCtx<'_>,
    offer: &Offer,
    choosing: bool,
    moving: bool,
) -> Box<dyn Element> {
    let copies: &[(PromptAgent, Uuid)] = match offer {
        Offer::Terminal { copies, .. } => copies,
        Offer::Chat { .. } => &[],
    };
    let has_copy = |agent: PromptAgent| copies.iter().any(|(copy, _)| *copy == agent);
    // The other side is open: only a tab to go to, also while either works.
    let open_already = match offer {
        Offer::Terminal { agents, .. } => agents.iter().any(|agent| has_copy(*agent)),
        Offer::Chat { from, .. } => from.is_some(),
    };
    let (icon, label, agents, busy) = match offer {
        Offer::Terminal { agents, busy, .. } => (
            AppIcon::Terminal,
            translate(
                "workspace.chat_moves.continue-in-terminal",
                "Continue in terminal",
            ),
            agents.clone(),
            *busy,
        ),
        Offer::Chat { agent, busy, .. } => (
            AppIcon::MessageSquare,
            translate("workspace.chat_moves.continue-in-chat", "Continue in chat"),
            vec![*agent],
            *busy,
        ),
    };
    let to_terminal = matches!(offer, Offer::Terminal { .. });
    let several = agents.len() > 1;
    let ready = (!busy || open_already) && !moving;
    let open = several && choosing && ready;
    let about = if moving {
        translate("workspace.chat_moves.opening", "Opening…")
    } else if open_already && to_terminal && !several {
        translate("workspace.chat_moves.back-to-terminal", "Goes to the terminal it opened")
    } else if open_already && !to_terminal {
        translate("workspace.chat_moves.back-to-chat", "Goes back to the chat it came from")
    } else if busy && !open_already {
        translate(
            "workspace.chat_moves.when-finished",
            "When the agent has finished",
        )
    } else if several {
        translate(
            "workspace.chat_moves.choose-agent",
            "Choose which agent goes on",
        )
    } else if to_terminal {
        translate("workspace.chat_moves.copy", "Opens a copy, this chat stays")
    } else {
        translate(
            "workspace.chat_moves.moves",
            "Moves it here, the terminal closes",
        )
    };
    let action = match (offer, several) {
        (Offer::Terminal { .. }, true) => ChatTabAction::ChooseAgent,
        (Offer::Terminal { .. }, false) => ChatTabAction::ContinueInTerminal(agents[0]),
        (Offer::Chat { .. }, _) => ChatTabAction::ContinueInChat,
    };
    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(env_row(
            cx,
            "wenv_continue",
            icon,
            &label,
            Some(about),
            EnvironmentTrailing::None,
            several,
            ready.then_some(WorkspaceAction::AgentChat(action)),
        ));
    if open {
        for (index, agent) in agents.into_iter().enumerate() {
            // While the chat works only its open terminals can be gone to.
            if busy && !has_copy(agent) {
                continue;
            }
            rows = rows.with_child(agent_row(cx, agent, index == 0, has_copy(agent)));
        }
    }
    rows.finish()
}

/// One agent of the chat, with what it knows of it.
fn agent_row(cx: &EnvRowCtx<'_>, agent: PromptAgent, now: bool, is_open: bool) -> Box<dyn Element> {
    let (theme, ui, view) = (*cx.theme, cx.ui_font, cx.workspace_view_id);
    let definition = AgentDefinition::builtin(agent, theme.is_dark);
    let about = match now {
        _ if is_open => translate("workspace.chat_moves.back-to-terminal", "Goes to the terminal it opened"),
        true => translate("workspace.chat_moves.knows-all", "Knows the whole chat"),
        false => translate(
            "workspace.chat_moves.whole-chat",
            "Gets the whole chat",
        ),
    };
    let key = format!("wenv_continue_{}", agent.command_key());
    let mouse = cx.mouse_states.borrow_mut().entry(key).or_default().clone();
    let row = Hoverable::new(mouse, move |state| {
        let line = |text: String, size, color| {
            Text::new(text, ui, size)
                .with_color(color)
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish()
        };
        let words = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(line(
                definition.name.clone(),
                crate::theme::type_scale::body(),
                theme.main_text(),
            ))
            .with_child(line(
                about.clone(),
                crate::theme::type_scale::small(),
                theme.disabled_text(),
            ));
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(super::agent_rail::definition_icon(
                &definition,
                &theme,
                16.0,
                false,
            ))
            .with_child(Expanded::new(1.0, words.finish()).finish());
        let mut row = Container::new(row.finish())
            .with_padding_left(26.0)
            .with_padding_right(8.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
        if state.is_hovered() {
            row = row.with_background_color(theme.surface_1());
        }
        row.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        let action = WorkspaceAction::AgentChat(ChatTabAction::ContinueInTerminal(agent));
        ctx.dispatch_typed_action_for(view, action)
    });
    row.finish()
}

/// The rows as the design preview shows them: a chat three agents worked in,
/// or a terminal agent.
pub(super) fn preview(cx: &EnvRowCtx<'_>, chat: bool) -> Box<dyn Element> {
    let agents: Vec<_> = ["claude", "opencode", "gemini"]
        .into_iter()
        .filter_map(prompt_agent_for_key)
        .collect();
    let offer = match chat {
        true => Offer::Terminal {
            chat: Uuid::nil(),
            agents,
            copies: Vec::new(),
            busy: false,
        },
        false => Offer::Chat {
            pane: Uuid::nil(),
            agent: agents[0],
            from: None,
            busy: false,
        },
    };
    continue_rows(cx, &offer, true, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(agent: &str, session: Option<&str>, told: bool) -> TerminalCopy {
        TerminalCopy {
            agent: agent.into(),
            account: "system".into(),
            model: Some("m1".into()),
            effort: None,
            access: Access::Ask,
            folder: "/work".into(),
            title: "Oak".into(),
            copy_of: session.map(str::to_string),
            told: told.then(|| "/chats/told.md".into()),
        }
    }

    fn command(copy: &TerminalCopy) -> Result<String, String> {
        let agent = prompt_agent_for_key(&copy.agent).unwrap();
        let config = super::super::action_projects::default_agent_command_config(agent);
        start_command(copy, &config, "/bin/zsh")
    }

    #[test]
    fn each_agent_copies_its_session_its_own_way_and_still_asks() {
        assert_eq!(
            command(&copy("claude", Some("s-1"), false)).unwrap(),
            "claude --model m1 --resume s-1 --fork-session"
        );
        let codex = command(&copy("codex", Some("s-1"), true)).unwrap();
        assert!(codex.starts_with("codex fork --model m1 "), "{codex}");
        assert!(
            codex.ends_with(" s-1 \"$(cat '/chats/told.md')\""),
            "{codex}"
        );
        assert!(!codex.contains("bypass-approvals"), "{codex}");
        let mut hard = copy("opencode", None, false);
        hard.effort = Some("high".into());
        let hard = command(&hard).unwrap();
        assert!(hard.contains(r#"OPENCODE_CONFIG_CONTENT='{"agent":{"build":{"model":"m1","variant":"high"}}}' opencode"#), "{hard}");
        assert_eq!(
            command(&copy("opencode", Some("ses_1"), true)).unwrap(),
            "OPENCODE_PERMISSION='{\"edit\":\"ask\",\"bash\":\"ask\",\"webfetch\":\"ask\",\"external_directory\":\"ask\"}' opencode --model m1 --session ses_1 --fork --prompt \"$(cat '/chats/told.md')\""
        );
    }

    #[test]
    fn an_agent_without_copies_is_told_in_words() {
        let gemini = command(&copy("gemini", None, true)).unwrap();
        assert!(gemini.starts_with("gemini --model m1"), "{gemini}");
        assert!(
            gemini.ends_with("\"$(cat '/chats/told.md')\"") && !gemini.contains("yolo"),
            "{gemini}"
        );
    }

    #[test]
    fn full_access_goes_along_and_a_strange_session_name_does_not() {
        let mut full = copy("claude", Some("s-1"), false);
        full.access = Access::Full;
        assert!(command(&full)
            .unwrap()
            .contains("--dangerously-skip-permissions"));
        full.copy_of = Some("s; rm x".into());
        assert!(command(&full).is_err());
        // It edits unasked in a terminal, though not in the chat.
        assert!(command(&copy("muse", None, true)).is_err());
        // It never asks, there or here.
        assert!(command(&copy("amp", None, true)).is_ok());
    }

    #[test]
    fn an_agent_is_told_to_ask_by_what_is_set_for_it() {
        let asks = command(&copy("goose", None, false)).unwrap();
        assert!(asks.starts_with("GOOSE_MODE='approve' goose"), "{asks}");
        let mut full = copy("goose", None, false);
        full.access = Access::Full;
        assert!(!command(&full).unwrap().contains("GOOSE_MODE"));
        let set = setting(launch::asking_env("goose"), true);
        assert_eq!(set, "$env:GOOSE_MODE='approve'; ");
        assert!(is_powershell("C:\\Program Files\\pwsh.exe") && !is_powershell("/bin/zsh"));
    }

    #[test]
    fn every_chat_agent_goes_to_a_terminal() {
        for agent in dragent_acp::agents::AGENTS.iter().filter(|agent| agent.id != "muse") {
            let command = command(&copy(agent.id, None, true));
            assert!(command.is_ok(), "{}: {command:?}", agent.id);
            let command = command.unwrap();
            let unasked = ["--yolo", "--auto ", "--auto-approve ", "dangerously-skip", "dangerously-bypass-approvals", "--unrestricted", "trust-all"];
            let found = unasked.iter().find(|flag| command.contains(**flag));
            let never_asks = matches!(agent.id, "amp" | "pi") || command.contains("--auto-approve false");
            assert!(found.is_none() || never_asks, "{}: {command}", agent.id);
        }
    }
}
