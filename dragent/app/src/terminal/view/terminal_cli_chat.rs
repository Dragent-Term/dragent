//! A terminal agent's tab as a chat (Claude Code, Codex, OpenCode, MiMo Code,
//! Gemini, Qwen Code, Copilot, Cursor). The agent keeps running in its
//! terminal exactly as before and its input panel stays: only the terminal
//! picture above the panel is replaced by the conversation, read from the
//! record the agent itself writes (on this machine, or on the SSH machine the
//! tab runs on: `remote_transcript`). Switched per tab from the
//! "CLI | Chat" switch in the input (CLI is the agent's own terminal screen).

use std::time::Duration;

use super::terminal_cli_chat_pickers::last_claude_model;
use super::terminal_view::TerminalView;
use dragent_host::agent_sessions::AgentSession;
use dragent_host::agent_transcript::{self, Row};
use uuid::Uuid;
use warpui::elements::{Container, Element};
use warpui::r#async::Timer;
use warpui::{AppContext, UpdateView, ViewContext};

/// How often the conversation is re-read while the agent works (or a sent
/// message is on its way), and while it is idle.
const READ_WORKING: Duration = Duration::from_millis(500);
const READ_IDLE: Duration = Duration::from_millis(1500);

/// Working = the terminal has been drawing without a break for at least
/// `RUN_MIN` and drew within `RUN_GAP`. Every one of these agents draws a
/// spinner or timer for as long as it works (never silent for more than
/// 3 s, even through long tool calls) and nothing once it stops; a single
/// redraw (a resize, a keypress echo) is too short to count.
const RUN_MIN: Duration = Duration::from_millis(1200);
const RUN_GAP: Duration = Duration::from_millis(3500);
/// A message just sent counts as work starting until the agent draws.
const SENT_GRACE: Duration = Duration::from_millis(4000);
/// A sent message the conversation never shows stops being drawn after this.
const SENT_GIVE_UP: Duration = Duration::from_secs(60);

/// A message sent from the chat, until the conversation has it.
#[derive(Clone, Debug)]
pub(crate) struct SentPrompt {
    pub text: String,
    pub at: web_time::Instant,
    /// How many rows the conversation had when it was sent.
    pub rows_before: usize,
}

/// Whether the agent is working, from its terminal's output: drawing for a
/// while and drawing now, or a message just went out.
pub(crate) fn busy_from_output(
    now: web_time::Instant,
    output_at: Option<web_time::Instant>,
    run_since: Option<web_time::Instant>,
    sent_at: Option<web_time::Instant>,
) -> bool {
    let drawing = match (output_at, run_since) {
        (Some(at), Some(since)) => {
            now.duration_since(at) <= RUN_GAP && at.duration_since(since) >= RUN_MIN
        }
        _ => false,
    };
    drawing || sent_at.is_some_and(|sent| now.duration_since(sent) <= SENT_GRACE)
}

/// Whether an agent that is drawing is at work. Its own report that the turn
/// ended decides: an idle agent draws too (scrolled, focused, resized, or
/// refreshing its status line). Only a message sent after that report, whose
/// turn it may not have reported yet, leaves it to the drawing.
pub(crate) fn turn_is_over(ended_ms: Option<u64>, last_sent_ms: u64) -> bool {
    ended_ms.is_some_and(|ended| ended > last_sent_ms)
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// What stops `provider` mid-turn. OpenCode and MiMo ask for Esc twice;
/// Cursor stops on Ctrl-C; the rest on one Esc.
pub(crate) fn stop_keys(provider: &str) -> &'static [&'static [u8]] {
    match provider {
        "opencode" | "mimo" => &[b"\x1b", b"\x1b"],
        "cursor-agent" => &[b"\x03"],
        _ => &[b"\x1b"],
    }
}

/// What was last read of the conversation.
#[derive(Clone, Debug, Default)]
pub(crate) struct CliChat {
    /// The agent whose conversation this is.
    pub provider: String,
    /// The whole conversation, read from the agent's own file.
    pub rows: Vec<Row>,
    /// The agent is on a turn.
    pub working: bool,
    /// …and is held on a permission prompt only its terminal can answer.
    pub waiting: bool,
    /// When the agent reported that its latest turn ended, if it has
    /// reported nothing since (milliseconds, its machine's clock).
    pub ended_ms: Option<u64>,
    /// This agent's conversation can't be read here.
    pub unreadable: bool,
    /// The model the conversation's latest reply came from (Claude Code's
    /// full id, e.g. `claude-opus-5-5`), read from the transcript.
    pub model: Option<String>,
    /// The conversation file and its size/time when `rows` were read, so an
    /// unchanged file isn't read again.
    seen: Option<(agent_transcript::Source, (u64, std::time::SystemTime))>,
}

/// One read: `rows` is `None` when the conversation hasn't changed.
struct ChatRead {
    rows: Option<Vec<Row>>,
    model: Option<String>,
    waiting: bool,
    ended_ms: Option<u64>,
    unreadable: bool,
    seen: Option<(agent_transcript::Source, (u64, std::time::SystemTime))>,
    took: Duration,
}

/// What [`read_chat`] reads. `provider` is the agent running in the pane;
/// `cwd` its folder, for an agent started by hand (no session record): its
/// newest conversation there. `seen` is the previous read's file stamp:
/// unchanged, nothing is re-read.
struct ChatAsk {
    pane: Uuid,
    provider: String,
    cwd: std::path::PathBuf,
    seen: Option<(agent_transcript::Source, (u64, std::time::SystemTime))>,
}

/// Where the conversation is.
enum Place {
    At(agent_transcript::Source),
    Nowhere,
    /// Not here yet, or its machine can't be reached: what is shown stays.
    Waiting,
    Unreadable,
}

/// The conversation of an agent on an SSH machine, as received so far.
/// `None` for a pane on this computer.
fn remote_place(
    ask: &ChatAsk,
    record: Option<&AgentSession>,
) -> Option<Place> {
    use dragent_host::agent_accounts::Selection;
    use dragent_host::remote_transcript::{view, Target, View};
    let remote = crate::remote_fs::resolve(&ask.cwd);
    let client = crate::remote_agent_sync::client_of(ask.pane).or_else(|| {
        remote
            .as_ref()
            .and_then(|at| crate::remote_fs::client(&at.machine_id).ok())
    });
    let Some(client) = client else {
        // A remote tab whose machine isn't connected never reads this disk.
        return remote.map(|_| Place::Waiting);
    };
    let connection = client.remote_connection()?;
    let target = Target {
        provider: ask.provider.clone(),
        conversation: record
            .and_then(|r| r.conversation_id.clone())
            .filter(|id| !id.is_empty()),
        // The mirrored record names the folder as its machine does.
        cwd: record
            .map(|r| r.cwd.as_path())
            .filter(|cwd| !crate::remote_fs::is_remote(cwd))
            .map_or_else(
                || remote.map_or_else(|| ask.cwd.to_string_lossy().into_owned(), |at| at.path),
                |cwd| cwd.to_string_lossy().into_owned(),
            ),
        profile: record.and_then(|r| r.account.as_ref()).and_then(|account| {
            match account.selection {
                Selection::Profile(id) => Some(id),
                _ => None,
            }
        }),
    };
    Some(match view(ask.pane, connection, target) {
        View::Loading => Place::Waiting,
        View::Missing => Place::Nowhere,
        View::Unreadable => Place::Unreadable,
        View::Ready(source) => Place::At(source),
    })
}

/// Read a pane's agent conversation in full (blocking: call off the UI
/// thread). `None` when there is nothing to say yet: a remote conversation
/// still on its way.
fn read_chat(ask: ChatAsk) -> Option<ChatRead> {
    use dragent_host::agent_sessions;
    let started = std::time::Instant::now();
    let record = agent_sessions::load(ask.pane).filter(|r| r.provider == ask.provider);
    // Working is read from the terminal (see `busy_from_output`): only some
    // agents report their turns. What they do report, a permission prompt or
    // the end of a turn, overrules it.
    let activity = record
        .as_ref()
        .and_then(|_| agent_sessions::load_activity(ask.pane));
    let waiting = activity
        .as_ref()
        .is_some_and(|activity| activity.event == "PermissionRequest");
    let ended_ms = activity
        .filter(|a| {
            matches!(
                a.event.as_str(),
                "Stop" | "Failed" | agent_sessions::ACTIVITY_QUIET
            )
        })
        .map(|a| a.at_ms);
    let place = remote_place(&ask, record.as_ref()).unwrap_or_else(|| {
        // The record may not name the conversation (it does once the
        // agent reports it; an agent opened from Claude's background
        // sessions view, `claude agents` / `claude attach`, never does):
        // then the conversation being written in the tab's folder.
        match record
            .as_ref()
            .and_then(agent_transcript::source)
            .or_else(|| agent_transcript::latest_source(&ask.provider, &ask.cwd))
        {
            Some(source) => Place::At(source),
            None if may_come(&ask.provider) => Place::Nowhere,
            None => Place::Unreadable,
        }
    });
    let (source, unreadable) = match place {
        Place::At(source) => (Some(source), false),
        Place::Nowhere => (None, false),
        Place::Unreadable => (None, true),
        Place::Waiting => return None,
    };
    let mut stamp = source
        .as_ref()
        .and_then(|src| agent_transcript::signature(src).map(|sig| (src.clone(), sig)));
    let rows = match &source {
        Some(_) if stamp.is_some() && stamp == ask.seen => None,
        Some(src) => match agent_transcript::read_source(src, agent_transcript::Extent::Full) {
            Ok(rows) => Some(rows),
            // Being written this instant: what is shown stays, and the next
            // look reads it again.
            Err(_) => {
                stamp = None;
                None
            }
        },
        None => Some(Vec::new()),
    };
    let model = match (&rows, ask.provider.as_str(), &source) {
        (Some(_), "claude", Some(src)) => last_claude_model(&src.path),
        _ => None,
    };
    Some(ChatRead {
        rows,
        model,
        waiting,
        ended_ms,
        unreadable,
        seen: stamp,
        took: started.elapsed(),
    })
}

/// Whether a conversation of `provider` that isn't found may still turn up:
/// nothing has been said yet, or the agent hasn't reported which it is.
fn may_come(provider: &str) -> bool {
    agent_transcript::reads_latest(provider)
        || dragent_host::agent_recovery::builtin(provider).is_some()
}

/// The agent whose conversation a terminal shows as a chat. `tool` is what
/// runs in it as its screen tells, `tab` what it was opened as. A tab opened
/// for one agent may run another by now: the one running counts, and when
/// its conversation can't be read there is no chat, never another agent's.
fn shown_agent(record: Option<&AgentSession>, tool: Option<&str>, tab: Option<&str>) -> Option<String> {
    let running = record.filter(|record| record.active).map(|record| record.provider.as_str());
    let agent = running.or(tool).or(tab)?;
    // Which conversation is its: found by its folder, said in its record, or
    // about to be, for one Dragent starts.
    let known = agent_transcript::reads_latest(agent)
        || record.is_some_and(|record| record.provider == agent)
        || (tab == Some(agent) && may_come(agent));
    (agent_transcript::supported(agent) && known).then(|| agent.to_string())
}

impl TerminalView {
    /// The terminal agent in this tab, when its conversation can be shown as
    /// a chat (see [`shown_agent`]).
    pub(crate) fn cli_chat_provider<C: warpui::ReadModel>(&self, ctx: &C) -> Option<String> {
        if self.is_builtin_agent_tab() {
            return None;
        }
        let record = dragent_host::agent_sessions::load_cached(self.pane_uuid);
        let tool = self.active_ai_tool(ctx).map(|tool| tool.cli());
        let now = web_time::Instant::now();
        if record.as_ref().is_some_and(|record| record.active) || tool.is_some() || self.agent_id.is_some() {
            let shown = shown_agent(record.as_ref(), tool, self.agent_id.as_deref());
            self.cli_chat_seen
                .set(tool.filter(|tool| shown.as_deref() == Some(*tool)).map(|tool| (tool, now)));
            return shown;
        }
        // No agent running this instant (a pick restarting or redrawing it):
        // still its chat for a few seconds, or until a restart is over.
        let restarting = self
            .chat_relaunch
            .is_some_and(|since| since.elapsed() < Duration::from_secs(30));
        self.cli_chat_seen
            .get()
            .filter(|(_, at)| restarting || now.duration_since(*at) < Duration::from_secs(4))
            .map(|(cli, _)| cli.to_string())
    }

    pub(crate) fn cli_chat_available<C: warpui::ReadModel>(&self, ctx: &C) -> bool {
        self.cli_chat_provider(ctx).is_some()
    }

    /// The chat is what this tab shows right now.
    pub(crate) fn showing_cli_chat<C: warpui::ReadModel>(&self, ctx: &C) -> bool {
        self.cli_chat_on && self.cli_chat_available(ctx)
    }

    /// The agent shown as a chat is working, read from its terminal.
    pub(crate) fn cli_chat_busy<C: warpui::ReadModel>(&self, _ctx: &C) -> bool {
        if let Some(chat) = &self.acp_chat {
            return chat.working;
        }
        let (output_at, run_since) = {
            let core = self.session_core.lock();
            core.drawing_run()
        };
        if self
            .cli_chat
            .as_ref()
            .is_some_and(|chat| turn_is_over(chat.ended_ms, self.cli_chat_sent_ms))
        {
            return false;
        }
        let waiting = self.cli_chat.as_ref().is_some_and(|chat| chat.waiting);
        !waiting
            && busy_from_output(
                web_time::Instant::now(),
                output_at,
                run_since,
                self.cli_chat_sent.as_ref().map(|s| s.at),
            )
    }

    /// A message went out from the chat: show it at once (the agent may
    /// write it to its conversation only seconds later) and read again now.
    pub(crate) fn note_cli_chat_sent(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        let rows_before = self.cli_chat.as_ref().map_or(0, |chat| chat.rows.len());
        self.cli_chat_sent = Some(SentPrompt {
            text,
            at: web_time::Instant::now(),
            rows_before,
        });
        self.cli_chat_sent_ms = now_ms();
        self.agent_transcript_follow.set(true);
        self.cli_chat_generation = self.cli_chat_generation.wrapping_add(1);
        let generation = self.cli_chat_generation;
        self.read_cli_chat(generation, ctx);
        ctx.notify();
    }

    /// Stop the agent's current turn with the key it stops on.
    pub(crate) fn stop_cli_agent(&mut self, ctx: &mut ViewContext<Self>) {
        if self.acp_chat.is_some() {
            self.acp_stop(ctx);
            return;
        }
        let Some(provider) = self.cli_chat_provider(ctx) else {
            return;
        };
        let keys = stop_keys(&provider);
        self.manager.writer().write(keys[0]);
        if let Some(second) = keys.get(1).copied() {
            // Sent apart, so it reads as a second press, not one sequence.
            ctx.spawn(
                Timer::after(Duration::from_millis(150)),
                move |view, _, _| {
                    view.manager.writer().write(second);
                },
            );
        }
        self.cli_chat_sent = None;
        ctx.notify();
    }

    /// The one terminal / quick chat button, the same in both views.
    pub(crate) fn view_switch(
        &self,
        app: &AppContext,
    ) -> crate::console::ai_toolbar::ViewSwitch<crate::terminal::view::actions::TerminalAction>
    {
        use crate::terminal::view::actions::TerminalAction;
        crate::console::ai_toolbar::ViewSwitch {
            chat: self.cli_chat_on,
            show_chat: TerminalAction::SetChatView { chat: true },
            show_terminal: TerminalAction::SetChatView { chat: false },
            mouse: self
                .block_render_context(app)
                .mouse_state("chat-view-switch"),
            tooltip: self.branch_diff_tooltip_styles(),
        }
    }

    /// The input panel's actions, with the CLI / Chat switch when this
    /// tab's agent can be shown as a chat.
    pub(crate) fn ai_panel_actions_with_view(
        &self,
        app: &AppContext,
    ) -> crate::console::ai_toolbar::AiPanelActions<crate::terminal::view::actions::TerminalAction>
    {
        use crate::terminal::view::actions::TerminalAction;
        let mut actions = Self::ai_panel_actions();
        if self.cli_chat_available(app) {
            actions.view_switch = Some(self.view_switch(app));
            if self.cli_chat_on {
                let has_text = self
                    .rich_input_editor
                    .read(app, |editor, _| !editor.get_text().trim().is_empty());
                actions.send = Some(crate::console::ai_toolbar::SendButton {
                    busy: self.cli_chat_busy(app),
                    has_text,
                    send: TerminalAction::SubmitRichInput,
                    stop: TerminalAction::StopChatAgent,
                });
            }
        }
        actions
    }

    /// Switch this tab between its chat and its terminal.
    pub(crate) fn set_cli_chat(&mut self, on: bool, ctx: &mut ViewContext<Self>) {
        if self.cli_chat_on == on {
            return;
        }
        self.cli_chat_on = on;
        self.cli_chat_generation = self.cli_chat_generation.wrapping_add(1);
        if on {
            crate::terminal::launch_timing::mark(self.pane_uuid, "chat_view_shown");
        }
        if on && self.cli_chat_available(ctx) {
            // Typing goes through the input panel while the chat is shown
            // (the same steps as switching rich input on by hand).
            if !self.rich_input_active {
                self.rich_input_active = true;
                if self.is_remote {
                    self.remote_rich_input_closed = false;
                }
                self.set_rich_input_proxy_chars(0, ctx);
                self.last_dims = None;
                ctx.update_view(&self.rich_input_editor, |_editor, ectx| ectx.focus_self());
            }
            self.agent_transcript_follow.set(true);
            self.chat_window = CHAT_WINDOW;
            // The chat is the CLI's own session: what you send goes to the
            // agent running in this tab and the conversation shown is that
            // agent's. A second agent process (a driver) would be another
            // session, so none runs here; any from before is stopped.
            if let Some(agent) = self.acp_chat.take().and_then(|chat| chat.agent) {
                agent.shutdown();
            }
            self.read_cli_chat(self.cli_chat_generation, ctx);
        }
        // The chat view is an agent-mode signal: entering or leaving it
        // re-plans the input position (never the saved preference).
        self.sync_agent_input_position(ctx);
        ctx.notify();
    }

    fn read_cli_chat(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        // An ACP chat hears from its agent directly: only the running clock
        // needs a tick.
        if self.acp_chat.is_some() {
            if self.acp_chat.as_ref().is_some_and(|chat| chat.working) {
                ctx.notify();
            }
            ctx.spawn(
                Timer::after(Duration::from_millis(1000)),
                move |view, _, ctx| {
                    if view.cli_chat_generation == generation && view.showing_cli_chat(ctx) {
                        view.read_cli_chat(generation, ctx);
                    }
                },
            );
            return;
        }
        let pane = self.pane_uuid;
        let Some(provider) = self.cli_chat_provider(ctx) else {
            return;
        };
        // Another agent runs here now: nothing of the last one's stays.
        if self
            .cli_chat
            .as_ref()
            .is_some_and(|chat| chat.provider != provider)
        {
            self.cli_chat = None;
            if let Some(sent) = self.cli_chat_sent.as_mut() {
                sent.rows_before = 0;
            }
            ctx.notify();
        }
        let running = provider.clone();
        let cwd = self.cwd(ctx);
        let seen = self.cli_chat.as_ref().and_then(|chat| chat.seen.clone());
        ctx.spawn(
            async move {
                let ask = ChatAsk {
                    pane,
                    provider,
                    cwd,
                    seen,
                };
                tokio::task::spawn_blocking(move || read_chat(ask))
                    .await
                    .ok()
                    .flatten()
            },
            move |view, read, ctx| {
                if view.cli_chat_generation != generation || !view.showing_cli_chat(ctx) {
                    return;
                }
                let mut changed = false;
                if let Some(read) = &read {
                    let chat = view.cli_chat.get_or_insert_with(|| CliChat {
                        provider: running,
                        ..Default::default()
                    });
                    changed = read.rows.is_some()
                        || chat.waiting != read.waiting
                        || chat.unreadable != read.unreadable;
                    if let Some(rows) = read.rows.clone() {
                        chat.rows = rows;
                    }
                    chat.waiting = read.waiting;
                    chat.ended_ms = read.ended_ms;
                    chat.unreadable = read.unreadable;
                    chat.seen = read.seen.clone();
                    if read.model.is_some() && read.model != chat.model {
                        chat.model = read.model.clone();
                        // The session says which model it runs now.
                        view.cli_chat_model_pick = None;
                    }
                }
                // The sent message is in the conversation now (or never will be).
                if let Some(sent) = &view.cli_chat_sent {
                    let rows = view
                        .cli_chat
                        .as_ref()
                        .map_or(&[][..], |chat| &chat.rows[..]);
                    let arrived = rows
                        .iter()
                        .skip(sent.rows_before)
                        .any(|row| row.role == "user");
                    if arrived || sent.at.elapsed() > SENT_GIVE_UP {
                        view.cli_chat_sent = None;
                        changed = true;
                    }
                }
                let working = view.cli_chat_busy(ctx);
                if let Some(chat) = view.cli_chat.as_mut() {
                    changed |= chat.working != working;
                    chat.working = working;
                }
                // The timer counts seconds while the agent works.
                if changed || working {
                    ctx.notify();
                }
                let base = if working || view.cli_chat_sent.is_some() {
                    READ_WORKING
                } else {
                    READ_IDLE
                };
                // A huge conversation takes a while to read: never spend more
                // than about a third of the time reading it.
                let next = read.as_ref().map_or(base, |r| base.max(r.took * 3));
                ctx.spawn(Timer::after(next), move |view, _, ctx| {
                    if view.cli_chat_generation == generation {
                        view.read_cli_chat(generation, ctx);
                    }
                });
            },
        );
    }
}

/// An agent's name as the app shows it.
pub(super) fn agent_display_name(provider: &str) -> &str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        "qwen" => "Qwen Code",
        "opencode" => "OpenCode",
        "mimo" => "MiMo",
        "copilot" => "Copilot CLI",
        "cursor-agent" => "Cursor",
        other => other,
    }
}

/// How a question card's answers reach the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuestionWay {
    /// Typed into the agent's own form.
    Form(super::cli_question::Form),
    /// Sent as an ordinary message (the agent didn't wait for a form).
    Message,
    /// Not from here: its form's keys aren't known.
    Terminal,
}

/// The person's way through an agent's question form, in the chat.
#[derive(Clone, Debug, Default)]
pub(crate) struct CliAskProgress {
    /// The form's transcript row.
    pub id: String,
    /// The question shown.
    pub current: usize,
    /// Per question, the answer so far.
    pub answers: Vec<super::cli_question::Answer>,
    /// All answered and being typed into the agent's form.
    pub sending: bool,
}

/// The chat input's round controls: the phone's 38-point buttons.
pub(crate) const COMPOSER_CONTROL: f32 = 38.0;

/// A round control in the chat input (+, mic, Send / Stop), centred glyph,
/// optional fill and ring.
/// The composer's Send / Stop: ↑ while there is something to send, a
/// filled square while the agent works and there isn't; nothing otherwise.
pub(crate) fn composer_send(
    busy: bool,
    has_text: bool,
    send: crate::terminal::view::actions::TerminalAction,
    stop: crate::terminal::view::actions::TerminalAction,
    theme: &crate::theme::Theme,
) -> Option<Box<dyn Element>> {
    use warpui::elements::ConstrainedBox;
    use warpui_core::scene::{CornerRadius, Radius};
    if !has_text && !busy {
        return None;
    }
    let stop_mode = busy && !has_text;
    let glyph = if stop_mode {
        ConstrainedBox::new(
            Container::new(warpui::elements::Empty::new().finish())
                .with_background_color(theme.solid_background())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                .finish(),
        )
        .with_width(13.0)
        .with_height(13.0)
        .finish()
    } else {
        crate::icons::render_icon(
            crate::icons::AppIcon::ArrowUp,
            theme.solid_background(),
            19.0,
        )
    };
    Some(composer_round_button(
        glyph,
        Some(theme.main_text()),
        None,
        if stop_mode { stop } else { send },
    ))
}

pub(crate) fn composer_round_button<A: warpui::Action + Clone>(
    glyph: Box<dyn Element>,
    fill: Option<warpui::color::ColorU>,
    ring: Option<warpui::color::ColorU>,
    action: A,
) -> Box<dyn Element> {
    use warpui::elements::{Align, ConstrainedBox, DispatchEventResult, EventHandler};
    use warpui_core::scene::{Border, CornerRadius, Radius};
    let mut circle = Container::new(Align::new(glyph).finish()).with_corner_radius(
        CornerRadius::with_all(Radius::Pixels(COMPOSER_CONTROL / 2.0)),
    );
    if let Some(fill) = fill {
        circle = circle.with_background_color(fill);
    }
    if let Some(ring) = ring {
        circle = circle.with_border(Border::all(1.0).with_border_color(ring));
    }
    let sized = ConstrainedBox::new(circle.finish())
        .with_width(COMPOSER_CONTROL)
        .with_height(COMPOSER_CONTROL)
        .finish();
    EventHandler::new(sized)
        .on_left_mouse_down(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(action.clone());
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// An agent's models as picker choices, without waiting for the agent: its own
/// list (or the catalog), the one it uses by itself first.
pub(crate) fn instant_choices(key: &str) -> Vec<dragent_acp::Choice> {
    crate::teams::usual_model::first(key, crate::teams::models::choices_for_key(key))
        .into_iter()
        .filter(|(id, _)| id != "default")
        .map(|(id, name)| dragent_acp::Choice { id, name, description: None })
        .collect()
}

/// The model to show when none is known to be chosen.
pub(super) fn usual_choice(key: &str) -> String {
    crate::teams::usual_model::of(key).unwrap_or_else(|| "default".into())
}

/// The effort levels an agent takes, when known before it says so itself:
/// Claude Code's `--effort` / `/effort`, Codex's reasoning effort.
pub(crate) fn known_efforts(key: &str) -> Option<Vec<dragent_acp::Choice>> {
    matches!(key, "claude" | "codex").then(|| {
        ["low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .map(|level| dragent_acp::Choice {
                id: level.into(),
                name: level.into(),
                description: None,
            })
            .collect()
    })
}

/// How many rows of a conversation are drawn at first, and how many more
/// each "Show earlier messages" adds. A long session holds thousands; drawing
/// them all on every frame froze the app.
pub(crate) const CHAT_WINDOW: usize = 200;

#[cfg(test)]
mod busy_tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_spinner_drawing_steadily_reads_as_working_and_silence_as_done() {
        let start = web_time::Instant::now();
        // Drawing for 5 s, last frame just now: working.
        assert!(busy_from_output(
            start + ms(5000),
            Some(start + ms(4950)),
            Some(start),
            None
        ));
        // Through a quiet stretch of a long tool call (under 3.5 s): still working.
        assert!(busy_from_output(
            start + ms(8000),
            Some(start + ms(5000)),
            Some(start),
            None
        ));
        // Silent past that: done.
        assert!(!busy_from_output(
            start + ms(9000),
            Some(start + ms(5000)),
            Some(start),
            None
        ));
    }

    #[test]
    fn a_single_redraw_is_not_work() {
        let start = web_time::Instant::now();
        // A resize or echo: one short burst.
        assert!(!busy_from_output(
            start + ms(200),
            Some(start + ms(100)),
            Some(start),
            None
        ));
        assert!(!busy_from_output(start, None, None, None));
    }

    #[test]
    fn a_reported_end_outranks_drawing_until_the_next_message() {
        assert!(
            turn_is_over(Some(2_000), 1_000),
            "answered: idle, whatever it draws"
        );
        assert!(
            !turn_is_over(Some(2_000), 3_000),
            "a newer message: its turn may be on"
        );
        assert!(
            !turn_is_over(None, 0),
            "working, or an agent that reports nothing"
        );
    }

    #[test]
    fn the_chat_is_the_running_agents_or_none() {
        let mut record: AgentSession = serde_json::from_value(serde_json::json!({
            "pane_uuid": Uuid::nil(), "generation": Uuid::nil(), "provider": "codex",
            "cwd": "/tmp", "executable": "codex", "resume_options": null,
            "conversation_id": null, "active": true, "workspace_id": "", "terminal_id": "",
        }))
        .unwrap();
        let shown = |record: Option<&AgentSession>, tool, tab| shown_agent(record, tool, tab);
        // Codex's conversation is known only from its record.
        assert_eq!(shown(Some(&record), None, None).as_deref(), Some("codex"));
        assert_eq!(shown(None, Some("codex"), None), None);
        assert_eq!(shown(None, Some("claude"), None).as_deref(), Some("claude"));
        // Opened by Dragent, about to report.
        assert_eq!(shown(None, None, Some("codex")).as_deref(), Some("codex"));
        // Another agent runs in a tab opened for Claude: never Claude's chat.
        assert_eq!(shown(None, Some("crush"), Some("claude")), None);
        record.provider = "muse".into();
        assert_eq!(shown(Some(&record), None, Some("claude")), None);
        // One that ended leaves its conversation readable.
        record.provider = "gemini".into();
        record.active = false;
        assert_eq!(shown(Some(&record), None, Some("gemini")).as_deref(), Some("gemini"));
        // Nothing tells which conversation is Hermes's; the others have none to read.
        for agent in ["hermes", "goose", "amp", "crush"] {
            assert_eq!(shown(None, Some(agent), Some(agent)), None, "{agent}");
        }
    }

    #[test]
    fn a_redraw_this_app_asked_for_is_not_work() {
        use crate::terminal::model::TerminalSessionCore;
        let size = crate::terminal::model::SizeInfo {
            cols: 20,
            rows: 4,
            cell_width: 8.0,
            cell_height: 14.0,
            viewport_width_px: 160.0,
            viewport_height_px: 56.0,
        };
        let mut core = TerminalSessionCore::new("/tmp".into(), size, true);
        let asked = web_time::Instant::now();
        let busy = |core: &TerminalSessionCore, at| {
            let (output_at, since) = core.drawing_run();
            busy_from_output(at, output_at, since, None)
        };
        // Focused: two bursts 1.5 s apart.
        core.redraw_asked_at = Some(asked);
        core.output_run_since = Some(asked + ms(100));
        core.output_at = Some(asked + ms(1600));
        assert!(!busy(&core, asked + ms(1700)));
        // Still drawing well after: at work.
        core.output_at = Some(asked + ms(3500));
        assert!(busy(&core, asked + ms(3600)));
        // At work before the focus: stays so.
        core.output_run_since = Some(asked - ms(5000));
        core.output_at = Some(asked + ms(100));
        assert!(busy(&core, asked + ms(200)));
    }

    #[test]
    fn a_message_just_sent_counts_as_work_starting() {
        let start = web_time::Instant::now();
        assert!(busy_from_output(start + ms(1000), None, None, Some(start)));
        // The agent never drew: not working once the grace is over.
        assert!(!busy_from_output(start + ms(5000), None, None, Some(start)));
    }

    #[test]
    fn each_agent_stops_on_its_own_key() {
        assert_eq!(stop_keys("claude"), &[b"\x1b" as &[u8]]);
        assert_eq!(stop_keys("codex"), &[b"\x1b" as &[u8]]);
        assert_eq!(stop_keys("opencode").len(), 2);
        assert_eq!(stop_keys("mimo").len(), 2);
        assert_eq!(stop_keys("cursor-agent"), &[b"\x03" as &[u8]]);
    }
}
