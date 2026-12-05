//! A terminal agent's tab as a chat (Claude Code, Codex, OpenCode, MiMo Code,
//! Gemini, Qwen Code, Copilot, Cursor). The agent keeps running in its
//! terminal exactly as before and its input panel stays: only the terminal
//! picture above the panel is replaced by the conversation, read from the
//! record the agent itself writes on this machine. Switched per tab from the
//! "CLI | Chat" switch in the input (CLI is the agent's own terminal screen).

use std::collections::HashSet;
use std::time::Duration;

use super::terminal_view::TerminalView;
use crate::chat::{layout, steps, view as chat_view};
use dragent_host::agent_transcript::{self, Row};
use uuid::Uuid;
use warpui::elements::{
    ClippedScrollable, Container, CrossAxisAlignment, Element, Flex, ParentElement, ScrollbarWidth, SelectableArea,
    Text,
};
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
        (Some(at), Some(since)) => now.duration_since(at) <= RUN_GAP && at.duration_since(since) >= RUN_MIN,
        _ => false,
    };
    drawing || sent_at.is_some_and(|sent| now.duration_since(sent) <= SENT_GRACE)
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
    /// The whole conversation: this machine reads it straight from disk.
    pub rows: Vec<Row>,
    /// The agent is on a turn.
    pub working: bool,
    /// …and is held on a permission prompt only its terminal can answer.
    pub waiting: bool,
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
    unreadable: bool,
    seen: Option<(agent_transcript::Source, (u64, std::time::SystemTime))>,
    took: Duration,
}

/// Read pane `pane`'s agent conversation in full (blocking: call off the UI
/// thread). `provider` is the agent running there; `cwd` its folder, for an
/// agent started by hand (no session record): its newest conversation there.
/// `seen` is the previous read's file stamp: unchanged, nothing is re-read.
fn read_chat(
    pane: Uuid,
    provider: String,
    cwd: std::path::PathBuf,
    seen: Option<(agent_transcript::Source, (u64, std::time::SystemTime))>,
) -> ChatRead {
    use dragent_host::agent_sessions;
    let started = std::time::Instant::now();
    let record = agent_sessions::load(pane).filter(|r| r.provider == provider);
    // Working is read from the terminal (see `busy_from_output`): only some
    // agents report their turns. A permission prompt draws nothing, so that
    // still comes from the reports of the agents that send them.
    let (source, waiting) = match &record {
        Some(record) => (
            // The record may not name the conversation (it does once the
            // agent reports it; an agent opened from Claude's background
            // sessions view, `claude agents` / `claude attach`, never does):
            // then the conversation being written in the tab's folder.
            agent_transcript::source(record).or_else(|| agent_transcript::latest_source(&provider, &cwd)),
            agent_sessions::load_activity(pane).is_some_and(|activity| activity.event == "PermissionRequest"),
        ),
        None => (agent_transcript::latest_source(&provider, &cwd), false),
    };
    let unreadable = source.is_none() && !agent_transcript::reads_latest(&provider);
    let stamp = source.as_ref().and_then(|src| agent_transcript::signature(src).map(|sig| (src.clone(), sig)));
    let rows = if stamp.is_some() && stamp == seen {
        None
    } else {
        Some(source.as_ref().and_then(|src| agent_transcript::read_source(src, agent_transcript::Extent::Full).ok()).unwrap_or_default())
    };
    let model = match (&rows, provider.as_str(), &source) {
        (Some(_), "claude", Some(src)) => last_claude_model(&src.path),
        _ => None,
    };
    ChatRead { rows, model, waiting, unreadable, seen: stamp, took: started.elapsed() }
}

impl TerminalView {
    /// The terminal agent in this tab whose conversation can be shown as a
    /// chat: the one it was started as, else the one detected running.
    pub(crate) fn cli_chat_provider<C: warpui::ReadModel>(&self, ctx: &C) -> Option<String> {
        use dragent_host::agent_transcript::supported;
        if self.is_builtin_agent_tab() {
            return None;
        }
        if let Some(id) = self.agent_id.as_deref().filter(|id| supported(id)) {
            return Some(id.to_string());
        }
        let now = web_time::Instant::now();
        if let Some(cli) = self.active_ai_tool(ctx).map(|tool| tool.cli()).filter(|cli| supported(cli)) {
            self.cli_chat_seen.set(Some((cli, now)));
            return Some(cli.to_string());
        }
        // No agent running this instant (a pick restarting or redrawing it):
        // still its chat for a few seconds, or until a restart is over.
        let restarting = self.chat_relaunch.is_some_and(|since| since.elapsed() < Duration::from_secs(30));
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
            (core.output_at, core.output_run_since)
        };
        let waiting = self.cli_chat.as_ref().is_some_and(|chat| chat.waiting);
        !waiting
            && busy_from_output(web_time::Instant::now(), output_at, run_since, self.cli_chat_sent.as_ref().map(|s| s.at))
    }

    /// A message went out from the chat: show it at once (the agent may
    /// write it to its conversation only seconds later) and read again now.
    pub(crate) fn note_cli_chat_sent(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        let rows_before = self.cli_chat.as_ref().map_or(0, |chat| chat.rows.len());
        self.cli_chat_sent = Some(SentPrompt { text, at: web_time::Instant::now(), rows_before });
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
            ctx.spawn(Timer::after(Duration::from_millis(150)), move |view, _, _| {
                view.manager.writer().write(second);
            });
        }
        self.cli_chat_sent = None;
        ctx.notify();
    }

    /// The chat's input, drawn like the phone's message box: one rounded
    /// pill with a soft shadow, floating over the bottom of the conversation.
    /// What you type on top; along the bottom + (attach), the CLI / Chat
    /// switch, the model picker, then on the right the mic and the round
    /// Send / Stop button (shown while there is something to send, or while
    /// the agent works). Typing goes to the rich input editor, which the
    /// chat sends from.
    /// What goes with the next message, in a tab on top of the input: the
    /// input's top edge is its bottom, its top corners round. Files (each
    /// its type icon and name), linked work (its service's mark, number and
    /// title), each with an × to take it off. The chat's and Dragent's.
    pub(crate) fn render_context_tab(&self, app: &AppContext, theme: &crate::theme::Theme) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{ConstrainedBox, DispatchEventResult, EventHandler, Hoverable};
        use warpui_core::assets::asset_cache::AssetSource;
        use warpui_core::image_cache::CacheOption;
        use warpui_core::scene::{Border, CornerRadius, Radius};
        let theme = *theme;
        let font = crate::fonts::ui_role(self.mono_family);
        let chat = self.showing_cli_chat(app);
        let file_icon = |path: &std::path::Path| -> Box<dyn Element> {
            if path.is_dir() {
                crate::icons::render_icon(crate::icons::AppIcon::Folder, theme.sub_text(), 14.0)
            } else {
                ConstrainedBox::new(
                    warpui::elements::Image::new(
                        AssetSource::Bundled { path: dragent_editor::FileKind::from_path(path).icon_asset() },
                        CacheOption::BySize,
                    )
                    .contain()
                    .finish(),
                )
                .with_width(14.0)
                .with_height(14.0)
                .finish()
            }
        };
        // (icon, words, what the × does)
        let mut items: Vec<(Box<dyn Element>, String, TerminalAction)> = Vec::new();
        if chat {
            for (index, path) in self.chat_files.iter().enumerate() {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                items.push((file_icon(path), name, TerminalAction::RemoveChatFile { index }));
            }
        } else if self.is_builtin_agent_tab() {
            for (index, attachment) in self.pending_attachments.iter().enumerate() {
                let icon = match attachment.any_path() {
                    Some(path) => file_icon(path),
                    None => crate::icons::render_icon(crate::icons::AppIcon::File, theme.sub_text(), 14.0),
                };
                items.push((icon, attachment.name().to_string(), TerminalAction::RemovePendingAttachment { index }));
            }
        }
        for (index, link) in self.context_links.iter().enumerate() {
            let words = format!("{} {}", link.identifier, link.title).trim().to_string();
            items.push((
                crate::workspace::project_prompt::link_mark(&theme, font, link.kind, 13.0),
                words,
                TerminalAction::RemoveContextLink { index },
            ));
        }
        if items.is_empty() {
            return None;
        }
        let mut row = warpui::elements::Wrap::row().with_spacing(6.0).with_run_spacing(6.0);
        for (i, (icon, words, remove)) in items.into_iter().enumerate() {
            let words: String = if words.chars().count() > 40 { words.chars().take(39).chain(std::iter::once('…')).collect() } else { words };
            let close = Hoverable::new(self.block_render_context(app).mouse_state(&format!("context-chip-x-{i}")), move |state| {
                Container::new(crate::icons::render_icon(
                    crate::icons::AppIcon::XClose,
                    if state.is_hovered() { theme.main_text() } else { theme.disabled_text() },
                    10.0,
                ))
                .with_uniform_padding(2.0)
                .finish()
            })
            .finish();
            let close = EventHandler::new(close)
                .on_left_mouse_down(move |event_ctx, _, _| {
                    event_ctx.dispatch_typed_action(remove.clone());
                    DispatchEventResult::StopPropagation
                })
                .finish();
            row = row.with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(icon)
                        .with_child(Text::new(words, font, crate::theme::text_size(12.0)).with_color(theme.main_text()).finish())
                        .with_child(close)
                        .finish(),
                )
                .with_background_color(theme.panel_background())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_padding_left(7.0)
                .with_padding_right(5.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
        }
        let mut edge = Border::all(1.0).with_border_color(theme.outline());
        edge.bottom = false;
        Some(
            // Inset so its sides meet the input's straight top edge, clear
            // of its rounded corners.
            Container::new(
                Container::new(row.finish())
                    .with_background_color(theme.surface_1())
                    .with_border(edge)
                    .with_corner_radius(CornerRadius::with_top(Radius::Pixels(14.0)))
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .with_padding_top(8.0)
                    .with_padding_bottom(8.0)
                    .finish(),
            )
            .with_padding_left(18.0)
            .with_padding_right(18.0)
            .finish(),
        )
    }

    /// The input with its tab of what goes with the message on top, the
    /// tab's bottom meeting the input's top edge.
    pub(crate) fn with_context_tab(&self, input: Box<dyn Element>, app: &AppContext, theme: &crate::theme::Theme) -> Box<dyn Element> {
        match self.render_context_tab(app, theme) {
            Some(tab) => Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_child(tab).with_child(input).finish(),
            None => input,
        }
    }

    /// The input whose `@` / `/` menu is open: Dragent's own, else the
    /// chat's.
    pub(crate) fn menu_editor(&self, app: &AppContext) -> warpui::ViewHandle<crate::workspace::InputEditor> {
        if self.command_editor.read(app, |e, _| e.mention_active()) {
            self.command_editor.clone()
        } else {
            self.rich_input_editor.clone()
        }
    }

    /// The open `@` / `/` menu, as wide as the input it sits on. Compact
    /// single-line rows, seven at a time, following the highlight (the
    /// wheel scrolls). `/`: commands, then skills. `@`: attach files, the
    /// kinds of work to link, connecting a service, then files and folders
    /// (or, searching one kind, what it found). A small heading over each
    /// group when there's more than one.
    pub(crate) fn render_chat_menu(&self, app: &AppContext, theme: &crate::theme::Theme) -> Option<Box<dyn Element>> {
        use super::chat_mentions::MENU_VISIBLE_ROWS;
        use crate::console::mention_popup::MentionKind;
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{ConstrainedBox, DispatchEventResult, EventHandler, Expanded};
        use warpui_core::assets::asset_cache::AssetSource;
        use warpui_core::image_cache::CacheOption;
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        let theme = *theme;
        let font = crate::fonts::ui_role(self.mono_family);
        let (trigger, query, rows, selected, at_start) = self.menu_editor(app).read(app, |editor, _| {
            editor.chat_mention_menu().map(|(t, q, rows, sel, start)| (t, q, rows.to_vec(), sel, start))
        })?;
        let searching = self.mention_link_kind;
        // Nothing to show yet, or a mid-sentence `/` that may just be text.
        if rows.is_empty() && searching.is_none() && (query.is_empty() || (trigger == '/' && !at_start)) {
            return None;
        }
        // The window of rows on show follows the highlight (unless the wheel
        // moved it since the last key).
        let top = rows.len().saturating_sub(MENU_VISIBLE_ROWS);
        let mut offset = self.chat_menu_offset.get().min(top);
        if !self.chat_menu_scrolled.get() {
            if selected < offset {
                offset = selected;
            } else if selected >= offset + MENU_VISIBLE_ROWS {
                offset = selected + 1 - MENU_VISIBLE_ROWS;
            }
        }
        self.chat_menu_offset.set(offset);

        let dim = |text: String, size: f32| -> Box<dyn Element> {
            Text::new(text, font, crate::theme::text_size(size)).with_color(theme.sub_text()).finish()
        };
        let medium = warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium);
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(1.0);
        if let Some(kind) = searching {
            list = list.with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(crate::workspace::project_prompt::link_mark(&theme, font, kind, 12.0))
                        .with_child(dim(format!("Searching {}s · type to filter · Esc to close", kind.label()), 11.0))
                        .finish(),
                )
                .with_padding_left(8.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
        }
        if rows.is_empty() {
            let empty = if searching.is_some() {
                if query.is_empty() { "Loading…" } else { "Nothing found" }
            } else if trigger == '/' {
                "No matching commands or skills"
            } else {
                "No matching files"
            };
            list = list.with_child(Container::new(dim(empty.to_string(), 12.5)).with_uniform_padding(8.0).finish());
        }
        let group = |r: &crate::console::mention_popup::MentionEntry| -> &'static str {
            match r.kind {
                MentionKind::Skill => "Skills",
                MentionKind::Command => "Commands",
                MentionKind::Action if r.payload == "attach" => "Add",
                MentionKind::Action | MentionKind::LinkKind => "Link work",
                MentionKind::Link => "Results",
                MentionKind::File | MentionKind::Mcp => "Files",
            }
        };
        let groups: std::collections::HashSet<&str> = rows.iter().map(group).collect();
        for (index, row) in rows.iter().enumerate().skip(offset).take(MENU_VISIBLE_ROWS) {
            if groups.len() > 1 && searching.is_none() && (index == offset || group(&rows[index - 1]) != group(row)) {
                list = list.with_child(
                    Container::new(dim(group(row).to_string(), 11.0))
                        .with_padding_left(8.0)
                        .with_padding_top(if index == offset { 2.0 } else { 6.0 })
                        .with_padding_bottom(2.0)
                        .finish(),
                );
            }
            let icon: Option<Box<dyn Element>> = match row.kind {
                MentionKind::File if row.is_dir => Some(crate::icons::render_icon(crate::icons::AppIcon::Folder, theme.sub_text(), 14.0)),
                MentionKind::File => Some(
                    ConstrainedBox::new(
                        warpui::elements::Image::new(
                            AssetSource::Bundled { path: dragent_editor::FileKind::from_path(&row.path).icon_asset() },
                            CacheOption::BySize,
                        )
                        .contain()
                        .finish(),
                    )
                    .with_width(14.0)
                    .with_height(14.0)
                    .finish(),
                ),
                MentionKind::Skill => Some(crate::icons::render_icon(crate::icons::AppIcon::Sparkle, theme.sub_text(), 13.0)),
                MentionKind::Mcp => Some(crate::icons::render_icon(crate::icons::AppIcon::Plug, theme.sub_text(), 13.0)),
                MentionKind::Command => None,
                MentionKind::Action => Some(match row.payload.as_str() {
                    "attach" => crate::icons::render_icon(crate::icons::AppIcon::Asset("icons/paperclip.svg"), theme.sub_text(), 13.0),
                    "connect" => crate::icons::render_icon(crate::icons::AppIcon::Plug, theme.sub_text(), 13.0),
                    _ => crate::icons::render_icon(crate::icons::AppIcon::TriangleAlert, theme.ui_yellow(), 13.0),
                }),
                MentionKind::LinkKind | MentionKind::Link => Some(
                    serde_json::from_str::<crate::workspace::project_links::LinkKind>(&row.payload)
                        .ok()
                        .or_else(|| {
                            serde_json::from_str::<crate::workspace::project_links::PromptLink>(&row.payload).ok().map(|l| l.kind)
                        })
                        .map(|kind| crate::workspace::project_prompt::link_mark(&theme, font, kind, 13.0))
                        .unwrap_or_else(|| crate::icons::render_icon(crate::icons::AppIcon::TaskList, theme.sub_text(), 13.0)),
                ),
            };
            let (name, hint, detail) = if row.kind == MentionKind::File {
                let trimmed = row.label.trim_end_matches('/');
                let name = trimmed.rsplit('/').next().unwrap_or(trimmed).to_string();
                let folder = trimmed.strip_suffix(name.as_str()).unwrap_or("").trim_end_matches('/').to_string();
                (if row.is_dir { format!("{name}/") } else { name }, String::new(), folder)
            } else if row.kind == MentionKind::LinkKind {
                (row.label.clone(), "›".to_string(), row.detail.clone())
            } else {
                (row.label.clone(), row.hint.clone(), row.detail.lines().next().unwrap_or_default().to_string())
            };
            let mut line = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(8.0);
            // Every row keeps the icon's room, so names line up.
            line = line.with_child(
                ConstrainedBox::new(icon.unwrap_or_else(|| warpui::elements::Empty::new().finish())).with_width(14.0).finish(),
            );
            line = line.with_child(Text::new(name, font, crate::theme::text_size(12.5)).with_color(theme.main_text()).with_style(medium).finish());
            if !hint.is_empty() {
                line = line.with_child(dim(hint, 11.5));
            }
            line = line.with_child(Box::new(Expanded::new(1.0, warpui::elements::Clipped::new(dim(detail, 12.0)).finish())));
            // Where a skill lives (Project, Personal, Plugin), or that a
            // command shows the agent's own screen in the terminal.
            if (row.kind == MentionKind::Skill && !row.tag.is_empty()) || row.tag == "Terminal" || row.tag == "Recent" {
                line = line.with_child(dim(row.tag.clone(), 11.0));
            }
            let mut cell = Container::new(line.finish())
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
            if index == selected {
                cell = cell.with_background_color(theme.accent_overlay());
            }
            list = list.with_child(
                EventHandler::new(cell.finish())
                    .on_mouse_in(
                        move |event_ctx, _app, pos| {
                            event_ctx.dispatch_typed_action(TerminalAction::HoverChatMention { index, x: pos.x(), y: pos.y() });
                            DispatchEventResult::PropagateToParent
                        },
                        None,
                    )
                    .on_left_mouse_down(move |event_ctx, _app, _pos| {
                        event_ctx.dispatch_typed_action(TerminalAction::PickChatMention { index });
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
        }
        // The menu keeps its clicks and wheel to itself.
        let menu = EventHandler::new(
            Container::new(list.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .with_drop_shadow(DropShadow {
                    color: warpui::color::ColorU::new(0, 0, 0, 30),
                    offset: warpui::geometry::vector::vec2f(0.0, 3.0),
                    blur_radius: 12.0,
                    spread_radius: 0.0,
                })
                .with_uniform_padding(4.0)
                .finish(),
        )
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .on_scroll_wheel(|event_ctx, _app, _pos, delta, _precise, _mods| {
            if delta.y().abs() > 0.5 {
                event_ctx.dispatch_typed_action(TerminalAction::ScrollChatMenu { down: delta.y() < 0.0 });
            }
            DispatchEventResult::StopPropagation
        })
        .finish();
        // As wide as the input, whatever the pane's width.
        Some(ConstrainedBox::new(menu).with_min_width(100_000.0).finish())
    }

    /// The effort button beside the mic: a strength meter and the level's
    /// name. It opens a popover listing each level with what it means.
    fn render_effort_selector(&self, app: &AppContext, theme: &crate::theme::Theme) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{
            ChildAnchor, ConstrainedBox, DispatchEventResult, EventHandler, Expanded, Hoverable, OffsetPositioning,
            ParentAnchor, ParentOffsetBounds, Stack,
        };
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        let effort = self.chat_effort_picker(app)?;
        if effort.choices.is_empty() {
            return None;
        }
        let theme = *theme;
        let font = crate::fonts::ui_role(self.mono_family);
        let count = effort.choices.len();
        let at = effort.choices.iter().position(|c| c.id == effort.current);
        let open = self.effort_menu_open;
        let medium = warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium);

        // The button: meter + name, lit while its popover is open or hovered.
        let label = at.map(|i| effort.choices[i].name.clone()).unwrap_or_else(|| "Effort".to_string());
        let lit_bars = at.map(|i| effort_bars(i, count)).unwrap_or(0);
        let trigger = Hoverable::new(self.block_render_context(app).mouse_state("chat-effort-trigger"), move |state| {
            let hot = open || state.is_hovered();
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(7.0)
                    .with_child(effort_meter(lit_bars, theme.accent, theme.surface_3()))
                    .with_child(
                        Text::new(label.clone(), font, crate::theme::text_size(12.5))
                            .with_color(if hot { theme.main_text() } else { theme.sub_text() })
                            .with_style(medium)
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(11.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .with_background_color(if hot { theme.panel_background() } else { warpui::color::ColorU::transparent_black() })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(COMPOSER_CONTROL / 2.0)))
            .finish()
        })
        .finish();
        let trigger = EventHandler::new(trigger)
            .on_left_mouse_down(|event_ctx, _, _| {
                event_ctx.dispatch_typed_action(TerminalAction::ToggleEffortMenu);
                DispatchEventResult::StopPropagation
            })
            .finish();
        if !open {
            return Some(trigger);
        }

        // The popover: a title and a line on what effort does, then one row
        // per level (meter, name, what it means, a tick on the current one).
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(2.0);
        list = list.with_child(
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(2.0)
                    .with_child(
                        Text::new("Thinking effort".to_string(), font, crate::theme::text_size(13.0))
                            .with_color(theme.main_text())
                            .with_style(warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Semibold))
                            .finish(),
                    )
                    .with_child(
                        Text::new("How hard the agent thinks before it answers.".to_string(), font, crate::theme::text_size(11.5))
                            .with_color(theme.sub_text())
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish(),
        );
        for (index, choice) in effort.choices.iter().enumerate() {
            let current = at == Some(index);
            let (_, about) = super::terminal_panels::effort_words(Some(choice.id.as_str()));
            let about = choice.description.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| about.to_string());
            let name = choice.name.clone();
            let level = choice.id.clone();
            let bars = effort_bars(index, count);
            let row = Hoverable::new(self.block_render_context(app).mouse_state(&format!("chat-effort-{level}")), move |state| {
                let mut text = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Start).with_spacing(1.0).with_child(
                    Text::new(name.clone(), font, crate::theme::text_size(12.5))
                        .with_color(theme.main_text())
                        .with_style(medium)
                        .finish(),
                );
                if !about.is_empty() {
                    text = text.with_child(
                        Text::new(about.clone(), font, crate::theme::text_size(11.5)).with_color(theme.sub_text()).finish(),
                    );
                }
                let mut line = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(10.0)
                    .with_child(effort_meter(bars, if current { theme.accent } else { theme.sub_text() }, theme.surface_3()))
                    .with_child(Box::new(Expanded::new(1.0, text.finish())));
                if current {
                    line = line.with_child(crate::icons::render_icon(crate::icons::AppIcon::Check, theme.accent, 13.0));
                }
                let mut cell = Container::new(line.finish())
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .with_padding_top(7.0)
                    .with_padding_bottom(7.0)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
                if current {
                    cell = cell.with_background_color(theme.accent_overlay());
                } else if state.is_hovered() {
                    cell = cell.with_background_color(theme.panel_background());
                }
                cell.finish()
            })
            .finish();
            let level_for_click = choice.id.clone();
            list = list.with_child(
                EventHandler::new(row)
                    .on_left_mouse_down(move |event_ctx, _, _| {
                        event_ctx.dispatch_typed_action(TerminalAction::SetChatEffort { level: level_for_click.clone() });
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
        }
        let popover = ConstrainedBox::new(
            Container::new(list.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                .with_drop_shadow(DropShadow {
                    color: warpui::color::ColorU::new(0, 0, 0, 40),
                    offset: warpui::geometry::vector::vec2f(0.0, 4.0),
                    blur_radius: 16.0,
                    spread_radius: 0.0,
                })
                .with_uniform_padding(5.0)
                .finish(),
        )
        .with_width(300.0)
        .finish();
        let popover = Self::dismissible_popover(popover, TerminalAction::ToggleEffortMenu);
        Some(
            Stack::new()
                .with_child(trigger)
                .with_positioned_overlay_child(
                    popover,
                    OffsetPositioning::offset_from_parent(
                        warpui::geometry::vector::vec2f(0.0, -10.0),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::TopRight,
                        ChildAnchor::BottomRight,
                    ),
                )
                .finish(),
        )
    }

    /// The first screen of an agent conversation (Dragent's and every other
    /// agent's chat): the agent's icon in a soft disc, a title and a line
    /// under it, and three ways to begin as cards. A card puts its words
    /// in the input to edit and send.
    pub(crate) fn render_agent_welcome(&self, name: &str, app: &AppContext) -> Box<dyn Element> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{Align, ConstrainedBox, DispatchEventResult, EventHandler, Hoverable, MainAxisAlignment, MainAxisSize};
        use warpui_core::assets::asset_cache::AssetSource;
        use warpui_core::image_cache::CacheOption;
        use warpui_core::scene::{Border, CornerRadius, Radius};
        let theme = self.theme;
        let ui = crate::fonts::ui_role(self.mono_family);
        let image: Box<dyn Element> = match self.session_agent_image(theme.is_dark) {
            Some(crate::workspace::AgentImage::Bundled(path)) => {
                warpui::elements::Image::new(AssetSource::Bundled { path }, CacheOption::BySize).contain().finish()
            }
            Some(crate::workspace::AgentImage::File(path)) => {
                warpui::elements::Image::new(AssetSource::LocalFile { path }, CacheOption::BySize).contain().finish()
            }
            None => warpui::elements::Image::new(AssetSource::Bundled { path: "icons/dragent-icon.png" }, CacheOption::BySize)
                .contain()
                .finish(),
        };
        let disc = ConstrainedBox::new(
            Container::new(Align::new(ConstrainedBox::new(image).with_width(28.0).with_height(28.0).finish()).finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
                .finish(),
        )
        .with_width(56.0)
        .with_height(56.0)
        .finish();

        const STARTS: [(&str, &str, crate::icons::AppIcon); 3] = [
            ("Explain this project", "How is it organised, and where do things live?", crate::icons::AppIcon::FolderOpen),
            ("Find and fix a bug", "Look for something broken and repair it", crate::icons::AppIcon::Bolt),
            ("Write tests", "Cover my recent changes with tests", crate::icons::AppIcon::CircleCheck),
        ];
        let mut cards = warpui::elements::Wrap::row()
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_spacing(10.0)
            .with_run_spacing(10.0);
        for (i, (title, about, icon)) in STARTS.into_iter().enumerate() {
            let prompt = match i {
                0 => "Explain how this project is organised and where the main pieces live.",
                1 => "Find a bug in this project and fix it.",
                _ => "Write tests for my recent changes.",
            };
            let card = Hoverable::new(self.block_render_context(app).mouse_state(&format!("welcome-start-{i}")), move |state| {
                let hot = state.is_hovered();
                ConstrainedBox::new(
                    Container::new(
                        Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Start)
                            .with_spacing(6.0)
                            .with_child(crate::icons::render_icon(icon, if hot { theme.accent } else { theme.sub_text() }, 15.0))
                            .with_child(
                                Text::new(title.to_string(), ui, crate::theme::text_size(12.5))
                                    .with_color(theme.main_text())
                                    .with_style(warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium))
                                    .finish(),
                            )
                            .with_child(
                                Text::new(about.to_string(), ui, crate::theme::text_size(11.5))
                                    .with_color(theme.sub_text())
                                    .soft_wrap(true)
                                    .finish(),
                            )
                            .finish(),
                    )
                    .with_uniform_padding(12.0)
                    .with_background_color(if hot { theme.surface_2() } else { theme.surface_1() })
                    .with_border(Border::all(1.0).with_border_color(if hot { theme.accent } else { theme.outline() }))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                    .finish(),
                )
                .with_width(190.0)
                .finish()
            })
            .finish();
            cards = cards.with_child(
                EventHandler::new(card)
                    .on_left_mouse_down(move |event_ctx, _, _| {
                        event_ctx.dispatch_typed_action(TerminalAction::UseSuggestion { text: prompt.to_string() });
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
        }

        let column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(10.0)
            .with_child(disc)
            .with_child(
                Container::new(
                    Text::new("What should we work on?".to_string(), ui, crate::theme::text_size(20.0))
                        .with_color(theme.main_text())
                        .soft_wrap(true)
                        .with_alignment(warpui_core::text_layout::TextAlignment::Center)
                        .with_style(warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Semibold))
                        .finish(),
                )
                .with_padding_top(6.0)
                .finish(),
            )
            .with_child(
                Text::new(format!("{name} works in this workspace. Ask anything, or start with one of these."), ui, crate::theme::text_size(13.0))
                    .with_color(theme.sub_text())
                    .soft_wrap(true)
                    .with_alignment(warpui_core::text_layout::TextAlignment::Center)
                    .finish(),
            )
            .with_child(Container::new(cards.finish()).with_padding_top(14.0).finish())
            .finish();
        // Align (not a row) so the content learns the pane's real width:
        // the cards wrap onto more lines and the text wraps in a narrow
        // pane instead of running off its edge.
        Container::new(Align::new(ConstrainedBox::new(column).with_max_width(640.0).finish()).top_center().finish())
            .with_padding_top(72.0)
            .with_padding_bottom(32.0)
            .with_padding_left(16.0)
            .with_padding_right(16.0)
            .finish()
    }

    /// The composer's mic: plain while idle, a spinner while connecting,
    /// red and ringed while recording. None where voice isn't supported.
    pub(crate) fn composer_mic(&self, theme: &crate::theme::Theme) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        if !crate::voice::supported() {
            return None;
        }
        let (glyph, ring) = match self.voice_ui {
            crate::voice::VoiceUiState::Idle => {
                (crate::icons::render_icon(crate::icons::AppIcon::Microphone, theme.sub_text(), 19.0), None)
            }
            crate::voice::VoiceUiState::Connecting => {
                (crate::icons::render_spinner(self.voice_spin, theme.accent, 17.0), Some(theme.accent))
            }
            crate::voice::VoiceUiState::Recording => {
                (crate::icons::render_icon(crate::icons::AppIcon::Microphone, theme.ui_red(), 19.0), Some(theme.ui_red()))
            }
        };
        Some(composer_round_button(glyph, None, ring, TerminalAction::ToggleVoiceInput))
    }

    /// `pill` with the open `@` / `/` menu right on top of it, its full
    /// width (the chat's composer and Dragent's).
    pub(crate) fn with_menu_above(&self, pill: Box<dyn Element>, app: &AppContext, theme: &crate::theme::Theme) -> Box<dyn Element> {
        match self.render_chat_menu(app, theme) {
            Some(menu) => Self::above_full_width(pill, menu),
            None => pill,
        }
    }

    /// `over` placed right on top of `base`, exactly as wide as it.
    pub(crate) fn above_full_width(base: Box<dyn Element>, over: Box<dyn Element>) -> Box<dyn Element> {
        use warpui::elements::{AnchorPair, OffsetType, ParentOffsetBounds, PositioningAxis, Stack, XAxisAnchor, YAxisAnchor};
        let at = warpui::elements::OffsetPositioning::from_axes(
            PositioningAxis::relative_to_parent(
                ParentOffsetBounds::ParentBySize,
                OffsetType::Pixel(0.0),
                AnchorPair::new(XAxisAnchor::Left, XAxisAnchor::Left),
            ),
            PositioningAxis::relative_to_parent(
                ParentOffsetBounds::Unbounded,
                OffsetType::Pixel(-6.0),
                AnchorPair::new(YAxisAnchor::Top, YAxisAnchor::Bottom),
            ),
        );
        Stack::new().with_child(base).with_positioned_child(over, at).finish()
    }

    /// The phone-style pill both composers sit in.
    pub(crate) fn composer_pill(theme: &crate::theme::Theme, content: Box<dyn Element>) -> Box<dyn Element> {
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        Container::new(content)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(26.0)))
            .with_drop_shadow(DropShadow {
                color: warpui::color::ColorU::new(0, 0, 0, 26),
                offset: warpui::geometry::vector::vec2f(0.0, 2.0),
                blur_radius: 6.0,
                spread_radius: 0.0,
            })
            .with_padding_left(7.0)
            .with_padding_right(7.0)
            .with_padding_top(7.0)
            .with_padding_bottom(7.0)
            .finish()
    }

    pub(crate) fn render_chat_composer(&self, app: &AppContext) -> Box<dyn Element> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{ChildView, ConstrainedBox, Expanded};
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        let theme = self.theme;
        let mono = self.mono_family;

        // What you type: no prompt glyph, padded like the phone's field.
        let editor = ConstrainedBox::new(
            Container::new(ChildView::new(&self.rich_input_editor).finish())
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(9.0)
                .with_padding_bottom(9.0)
                .finish(),
        )
        .with_min_height(COMPOSER_CONTROL)
        .finish();

        let mut controls = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(6.0);
        // + opens the `@` menu: attach files, link work, files.
        controls = controls.with_child(composer_round_button(
            crate::icons::render_icon(crate::icons::AppIcon::Plus, theme.sub_text(), 18.0),
            Some(theme.panel_background()),
            None,
            TerminalAction::OpenContextMenu,
        ));
        // The same "CLI | Chat" switch as the CLI view's input: both views in
        // sight, the current one lit.
        let chrome = self.model.read(app, |m, _| {
            m.with_core(|core| crate::terminal::render::sample_ai_chrome(core.active_emulator(), &theme))
        });
        // The switch and pickers share the middle: it takes what the round
        // buttons leave, and cuts off its own end when the pane is narrow,
        // so + and mic / Send always stay inside the box. (Their menus
        // open on their own layer, so the cut never hides a menu.)
        let mut middle = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(6.0);
        middle = middle.with_child(crate::console::ai_toolbar::view_switch_chip(self.view_switch(app), chrome, &theme));
        if let Some(access) = self.render_access_selector(app, &theme, mono) {
            middle = middle.with_child(access);
        }
        if self.chat_model_picker(app).is_some() {
            middle = middle.with_child(self.render_model_selector(app, &theme, mono));
        }
        controls = controls.with_child(Box::new(Expanded::new(
            1.0,
            warpui::elements::Clipped::new(middle.finish()).finish(),
        )));

        // Effort sits on the right, beside the mic, where it's seen.
        if let Some(effort) = self.render_effort_selector(app, &theme) {
            controls = controls.with_child(effort);
        }
        let busy = self.cli_chat_busy(app);
        let has_text = !self.rich_input_editor.read(app, |e, _| e.get_text().trim().is_empty())
            || !self.chat_files.is_empty()
            || !self.context_links.is_empty();
        if let Some(mic) = self.composer_mic(&theme) {
            controls = controls.with_child(mic);
        }
        if self.chat_relaunching(app) {
            // Restarting: a spinner where Send sits; nothing is sent yet.
            controls = controls.with_child(composer_round_button(
                crate::icons::render_spinner(self.voice_spin, theme.sub_text(), 17.0),
                Some(theme.panel_background()),
                None,
                TerminalAction::SubmitRichInput,
            ));
        } else if let Some(send) =
            composer_send(busy, has_text, TerminalAction::SubmitRichInput, TerminalAction::StopChatAgent, &theme)
        {
            controls = controls.with_child(send);
        }

        let pill = Self::composer_pill(
            &theme,
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(2.0)
                .with_child(editor)
                .with_child(controls.finish())
                .finish(),
        );
        // What goes with the message sits in a tab on the box's top edge;
        // the `@` / `/` menu right on top of both, the box's full width.
        let pill = self.with_menu_above(self.with_context_tab(pill, app, &theme), app, &theme);
        // A notice (why a pick didn't apply) sits above the box, as the
        // phone shows its errors.
        let pill: Box<dyn Element> = match self.input_notice.as_deref() {
            Some(notice) => Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(
                    Container::new(
                        Text::new(notice.to_string(), crate::fonts::ui_role(self.mono_family), crate::theme::text_size(12.5))
                            .with_color(theme.main_text())
                            .finish(),
                    )
                    .with_background_color(theme.surface_1())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
                    .with_padding_left(12.0)
                    .with_padding_right(12.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .finish(),
                )
                .with_child(pill)
                .finish(),
            None => pill,
        };
        // Sits on the conversation's own background, inset like the phone's.
        Container::new(pill)
            .with_background_color(theme.pane_surface())
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(6.0)
            .with_padding_bottom(8.0)
            .finish()
    }

    /// The agent is being restarted for a new access level or model: keep
    /// the chat and its input, say so above it, and hold sending until the
    /// agent is back.
    pub(crate) fn begin_chat_relaunch(&mut self, notice: String, ctx: &mut ViewContext<Self>) {
        self.chat_relaunch = Some(web_time::Instant::now());
        self.input_notice = Some(notice.clone());
        // Look again while it comes back, so the notice and the held send
        // end without waiting for some other redraw.
        fn check(view: &mut TerminalView, notice: String, ctx: &mut ViewContext<TerminalView>) {
            // Over once the agent is back and drawing (or after 30 s).
            let timed_out = view.chat_relaunch.is_some_and(|since| since.elapsed() > Duration::from_secs(30));
            if !timed_out && (view.chat_relaunching(ctx) || view.active_ai_tool_inner(ctx).is_none()) {
                ctx.spawn(Timer::after(Duration::from_millis(500)), move |view, _, ctx| check(view, notice, ctx));
                return;
            }
            view.chat_relaunch = None;
            if view.input_notice.as_deref() == Some(notice.as_str()) {
                view.input_notice = None;
            }
            ctx.notify();
        }
        ctx.spawn(Timer::after(Duration::from_millis(500)), move |view, _, ctx| check(view, notice, ctx));
        ctx.notify();
    }

    /// The restart is still under way: the agent hasn't drawn its screen
    /// since it was stopped (at most 30 s, so a restart that never comes
    /// back doesn't hold the input forever).
    pub(crate) fn chat_relaunching<C: warpui::ReadModel>(&self, ctx: &C) -> bool {
        let Some(since) = self.chat_relaunch else {
            return false;
        };
        if since.elapsed() > Duration::from_secs(30) {
            return false;
        }
        let output_at = self.session_core.lock().output_at;
        // Back once its own screen is drawing: output well after the stop
        // (the shell's prompt and the typed command come first).
        let running = self.model.read(ctx, |model, _| model.is_command_running());
        let drawn = running && output_at.is_some_and(|at| at > since + Duration::from_millis(1500));
        !drawn
    }

    /// What the chat's agent is waiting on the person for, if anything: a
    /// question it asked (with its options), or a permission prompt (with
    /// what it wants to do).
    pub(crate) fn chat_prompt<C: warpui::ReadModel>(&self, ctx: &C) -> Option<ChatPrompt> {
        if self.acp_chat.is_some() || !self.showing_cli_chat(ctx) {
            return None;
        }
        let chat = self.cli_chat.as_ref()?;
        let last_tool = chat.rows.iter().rev().find(|row| row.role == "tool");
        if let Some(row) = last_tool.filter(|row| row.running && row.ask.is_some()) {
            return Some(ChatPrompt::Question { id: row.id.clone(), ask: row.ask.clone()?, by_message: false });
        }
        // A question the agent asked without waiting, at the end of its
        // turn: nothing said since, and it isn't working.
        let asked_at = chat.rows.iter().rposition(|row| {
            row.ask.is_some()
                && row.tool.as_deref().is_some_and(|tool| dragent_host::agent_transcript::ASYNC_QUESTION_TOOLS.contains(&tool))
        });
        if let Some(at) = asked_at {
            let answered = chat.rows[at + 1..].iter().any(|row| row.role == "user") || self.cli_chat_sent.is_some();
            if !answered && !self.cli_chat_busy(ctx) {
                let row = &chat.rows[at];
                return Some(ChatPrompt::Question { id: row.id.clone(), ask: row.ask.clone()?, by_message: true });
            }
        }
        if chat.waiting {
            let provider = self.cli_chat_provider(ctx)?;
            // What it wants to run: the tool step still waiting.
            let what = last_tool
                .filter(|row| row.running)
                .map(|row| match &row.tool {
                    Some(tool) if !row.text.is_empty() => format!("{tool}: {}", row.text),
                    Some(tool) => tool.clone(),
                    None => row.text.clone(),
                })
                .filter(|text| !text.trim().is_empty());
            // Allow / Deny are the keys the agent's own prompt takes; the
            // agents whose prompts are known to take them (as the phone's).
            let answerable = matches!(provider.as_str(), "claude" | "codex" | "gemini" | "qwen");
            return Some(ChatPrompt::Permission { what, answerable });
        }
        None
    }

    /// The answers in progress for form `id` (fresh when it's a new form).
    fn ask_progress(&mut self, id: &str, questions: usize) -> &mut CliAskProgress {
        use super::cli_question::Answer;
        if self.cli_ask.as_ref().is_none_or(|p| p.id != id || p.answers.len() != questions) {
            self.cli_ask = Some(CliAskProgress {
                id: id.to_string(),
                current: 0,
                answers: vec![Answer::Options(Vec::new()); questions],
                sending: false,
            });
        }
        self.cli_ask.as_mut().expect("just set")
    }

    /// A terminal agent's question form is open in the chat.
    pub(crate) fn cli_ask_open<C: warpui::ReadModel>(&self, ctx: &C) -> bool {
        matches!(self.chat_prompt(ctx), Some(ChatPrompt::Question { .. }))
    }

    /// The chat's agent, when its question form can be filled in from here.
    fn ask_form<C: warpui::ReadModel>(&self, ctx: &C) -> Option<super::cli_question::Form> {
        self.cli_chat_provider(ctx).and_then(|provider| super::cli_question::Form::of(&provider))
    }

    /// A click in the chat's prompt card. A question: option `n` answers
    /// the current question (one choice: and moves on; several: toggles it).
    /// A permission prompt: `Some(_)` allows (Enter), `None` denies (Esc).
    pub(crate) fn answer_chat_prompt(&mut self, option: Option<u32>, ctx: &mut ViewContext<Self>) {
        use super::cli_question::{Answer, ENTER, ESC};
        match self.chat_prompt(ctx) {
            None => {
                self.show_chat_notice("It isn't waiting for an answer any more.".into(), ctx);
            }
            Some(ChatPrompt::Permission { .. }) => {
                let key = if option.is_some() { ENTER } else { ESC };
                self.type_into_agent(vec![(key.to_string(), 0, None)], ctx);
            }
            Some(ChatPrompt::Question { id, ask, by_message }) => {
                if !by_message && self.ask_form(ctx).is_none() {
                    return;
                }
                let Some(pick) = option.map(|n| n as usize) else { return };
                let progress = self.ask_progress(&id, ask.questions.len());
                if progress.sending {
                    return;
                }
                let current = progress.current.min(ask.questions.len().saturating_sub(1));
                let Some(question) = ask.questions.get(current) else { return };
                if pick >= question.options.len() {
                    return;
                }
                // A reply by message can name any number of options: tick,
                // then Send (the agent's tool may not say it takes several).
                if question.multi_select || by_message {
                    let mut chosen = match &progress.answers[current] {
                        Answer::Options(chosen) => chosen.clone(),
                        Answer::Words(_) => Vec::new(),
                    };
                    if let Some(at) = chosen.iter().position(|&i| i == pick) {
                        chosen.remove(at);
                    } else {
                        chosen.push(pick);
                    }
                    progress.answers[current] = Answer::Options(chosen);
                    ctx.notify();
                } else {
                    progress.answers[current] = Answer::Options(vec![pick]);
                    self.continue_chat_question(ctx);
                }
            }
        }
    }

    /// The words typed in the question's field answer the current question.
    pub(crate) fn answer_chat_question_words(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(ChatPrompt::Question { id, ask, by_message }) = self.chat_prompt(ctx) else { return };
        if !by_message && self.ask_form(ctx).is_none() {
            return;
        }
        let words = self.question_editor.read(ctx, |e, _| e.get_text().to_string());
        if words.trim().is_empty() {
            return;
        }
        let progress = self.ask_progress(&id, ask.questions.len());
        if progress.sending {
            return;
        }
        let current = progress.current.min(ask.questions.len().saturating_sub(1));
        if ask.questions.get(current).is_none_or(|q| !q.custom || (q.multi_select && !by_message)) {
            return;
        }
        progress.answers[current] = super::cli_question::Answer::Words(words.trim().to_string());
        ctx.update_view(&self.question_editor, |e, ectx| e.set_text("", ectx));
        self.continue_chat_question(ctx);
    }

    /// The current question is answered: show the next, or after the last
    /// type every answer into the agent's form and submit it.
    pub(crate) fn continue_chat_question(&mut self, ctx: &mut ViewContext<Self>) {
        use super::cli_question::answer_keys;
        let Some(ChatPrompt::Question { id, ask, by_message }) = self.chat_prompt(ctx) else { return };
        let form = self.ask_form(ctx);
        if !by_message && form.is_none() {
            return;
        }
        let progress = self.ask_progress(&id, ask.questions.len());
        if progress.sending || progress.answers.get(progress.current).is_none_or(|a| !a.is_given()) {
            return;
        }
        if progress.current + 1 < ask.questions.len() {
            progress.current += 1;
            ctx.notify();
            return;
        }
        if by_message {
            // The agent asked and ended its turn: the answers go back as an
            // ordinary message, sent the way the chat sends anything typed.
            let message = answers_message(&ask, &progress.answers);
            progress.sending = true;
            ctx.update_view(&self.rich_input_editor, |e, ectx| e.set_text(&message, ectx));
            warpui::TypedActionView::handle_action(self, &crate::terminal::view::actions::TerminalAction::SubmitRichInput, ctx);
            ctx.notify();
            return;
        }
        let Some(form) = form else { return };
        let Some(keys) = answer_keys(form, &ask, &progress.answers) else {
            self.show_chat_notice("Those answers don't fit its form: answer it in its terminal.".into(), ctx);
            return;
        };
        progress.sending = true;
        let answers = progress.answers.clone();
        // Ticks wait to be confirmed: allow for that before the review.
        let typing: u64 = keys.iter().map(|(_, wait, ticks)| (*wait).max(40) + if ticks.is_some() { 800 } else { 0 }).sum();
        self.type_into_agent(keys, ctx);
        if let super::cli_question::Finish::Review(marker) = super::cli_question::finish(form, &ask) {
            // The agent shows the answers for review: submitted only once
            // that screen lists exactly the person's picks. Anything else
            // (a pick the agent missed or added) is never sent.
            fn submit_review(
                view: &mut TerminalView,
                marker: &'static str,
                ask: dragent_host::agent_transcript::AgentAsk,
                answers: Vec<super::cli_question::Answer>,
                tries: u32,
                ctx: &mut ViewContext<TerminalView>,
            ) {
                // Submitted once the review shows (as before). Whether it lists
                // exactly the picks is logged, not enforced: the chat's read
                // of an agent's screen isn't trusted to block an answer.
                let screen = view.agent_screen_text(ctx);
                match super::cli_question::review_matches(&screen, marker, &ask, &answers) {
                    Some(matches) => {
                        if !matches {
                            log::warn!("[chat-question] the review on screen doesn't read as the picks; submitting anyway");
                        }
                        view.manager.writer().write(super::cli_question::ENTER.as_bytes());
                    }
                    None if tries > 0 => {
                        ctx.spawn(Timer::after(Duration::from_millis(250)), move |view, _, ctx| {
                            submit_review(view, marker, ask, answers, tries - 1, ctx)
                        });
                    }
                    None => {
                        log::warn!("[chat-question] the agent's review never showed; not submitted");
                        view.show_chat_notice("Its form is waiting for you to submit: finish it in its terminal.".into(), ctx);
                    }
                }
            }
            let ask = ask.clone();
            ctx.spawn(Timer::after(Duration::from_millis(typing + 300)), move |view, _, ctx| {
                submit_review(view, marker, ask, answers, 16, ctx)
            });
        }
        ctx.notify();
    }

    /// Leave the agent's form to talk it over (Claude's "Chat about this")
    /// or reject it (OpenCode's Dismiss); then the chat's input is yours.
    pub(crate) fn leave_chat_question(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(ChatPrompt::Question { id, ask, by_message }) = self.chat_prompt(ctx) else { return };
        if by_message {
            return;
        }
        let Some(form) = self.ask_form(ctx) else { return };
        let progress = self.ask_progress(&id, ask.questions.len());
        if progress.sending {
            return;
        }
        let current = progress.current.min(ask.questions.len().saturating_sub(1));
        let Some(keys) = super::cli_question::leave_keys(form, &ask, &progress.answers, current) else { return };
        progress.sending = true;
        self.type_into_agent(keys, ctx);
        ctx.focus(&self.rich_input_editor);
        ctx.notify();
    }

    /// Type `keys` into the agent's terminal one at a time, as a person
    /// does (a burst can read as a paste), waiting after each as given. A
    /// tick in a several-choices list is confirmed on screen before going
    /// on; one the screen plainly shows unticked is pressed once more.
    pub(crate) fn type_into_agent(&mut self, keys: Vec<super::cli_question::Key>, ctx: &mut ViewContext<Self>) {
        use super::cli_question::{tick_state, Key};
        use std::collections::VecDeque;
        fn send(view: &mut TerminalView, mut keys: VecDeque<Key>, ctx: &mut ViewContext<TerminalView>) {
            let Some((key, wait, ticks)) = keys.pop_front() else { return };
            view.manager.writer().write(key.as_bytes());
            match ticks {
                Some(label) => {
                    let started = web_time::Instant::now();
                    ctx.spawn(Timer::after(Duration::from_millis(wait.max(40))), move |view, _, ctx| {
                        confirm(view, key, label, false, started, keys, ctx)
                    });
                }
                None if !keys.is_empty() => {
                    ctx.spawn(Timer::after(Duration::from_millis(wait.max(40))), move |view, _, ctx| send(view, keys, ctx));
                }
                None => {}
            }
        }
        /// Wait for the tick to show (up to ~2 s); a plainly unticked box
        /// gets the key once more. Then the rest of the keys.
        fn confirm(
            view: &mut TerminalView,
            key: String,
            label: String,
            retried: bool,
            started: web_time::Instant,
            keys: VecDeque<Key>,
            ctx: &mut ViewContext<TerminalView>,
        ) {
            let state = tick_state(&view.agent_screen_text(ctx), &label);
            let waited = started.elapsed();
            if state == Some(true) || waited > Duration::from_millis(1500) {
                if state != Some(true) {
                    log::info!("[chat-question] the tick on {label:?} hasn't shown yet; going on");
                }
                send(view, keys, ctx);
                return;
            }
            // Never pressed again: a tick that's merely slow to show would be
            // undone. The review check before submitting catches a lost one.
            let _ = retried;
            ctx.spawn(Timer::after(Duration::from_millis(100)), move |view, _, ctx| {
                confirm(view, key, label, retried, started, keys, ctx)
            });
        }
        send(self, keys.into_iter().collect(), ctx);
        self.agent_transcript_follow.set(true);
        ctx.notify();
    }

    /// What the agent waits on, as a card at the end of the conversation:
    /// its question (option rows to pick from) or its permission prompt
    /// (Allow / Deny), drawn like Dragent's own.
    pub(crate) fn render_chat_prompt(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        use crate::terminal::render::agent_block_approval::{build_cli_permission, build_cli_question};
        use crate::terminal::view::actions::TerminalAction;
        let prompt = self.chat_prompt(app)?;
        let agent = self
            .cli_chat_provider(app)
            .map(|provider| agent_display_name(&provider).to_string())
            .unwrap_or_else(|| "The agent".into());
        let ctx = self.block_render_context(app);
        let mono = self.mono_family;
        let terminal = TerminalAction::SetChatView { chat: false };
        Some(match prompt {
            ChatPrompt::Question { id, ask, by_message } => {
                use super::cli_question::Answer;
                // Answers in progress for this form (none yet: the first question).
                let progress = self
                    .cli_ask
                    .as_ref()
                    .filter(|p| p.id == id && p.answers.len() == ask.questions.len())
                    .cloned()
                    .unwrap_or_else(|| CliAskProgress {
                        id,
                        current: 0,
                        answers: vec![Answer::Options(Vec::new()); ask.questions.len()],
                        sending: false,
                    });
                build_cli_question(
                    &agent,
                    &ask,
                    &progress,
                    if by_message { super::terminal_cli_chat::QuestionWay::Message } else {
                        self.ask_form(app).map(super::terminal_cli_chat::QuestionWay::Form).unwrap_or(super::terminal_cli_chat::QuestionWay::Terminal)
                    },
                    &|i| TerminalAction::AnswerChatPrompt { option: Some(i as u32) },
                    terminal,
                    &ctx,
                    self.theme,
                    mono,
                )
            }
            ChatPrompt::Permission { what, answerable } => build_cli_permission(
                &agent,
                what.as_deref(),
                answerable.then_some((
                    TerminalAction::AnswerChatPrompt { option: Some(0) },
                    TerminalAction::AnswerChatPrompt { option: None },
                )),
                terminal,
                &ctx,
                self.theme,
                mono,
            ),
        })
    }

    /// A short message over the chat's input (why a pick didn't apply),
    /// gone after a few seconds.
    pub(crate) fn show_chat_notice(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        // A refused pick no longer shows as chosen.
        self.cli_chat_access_pick = None;
        self.cli_chat_model_pick = None;
        self.input_notice = Some(text.clone());
        ctx.spawn(Timer::after(Duration::from_secs(6)), move |view, _, ctx| {
            if view.input_notice.as_deref() == Some(text.as_str()) {
                view.input_notice = None;
                ctx.notify();
            }
        });
        ctx.notify();
    }

    /// The model selector's list for the CLI's own session: what it runs
    /// now and the models it can run. Claude Code switches live with its
    /// `/model`; every other agent is started again on the same
    /// conversation with its model flag (between turns).
    pub(crate) fn cli_model_picker<C: warpui::ReadModel>(&self, ctx: &C) -> Option<dragent_acp::Picker> {
        if self.acp_chat.is_some() || !self.showing_cli_chat(ctx) {
            return None;
        }
        let provider = self.cli_chat_provider(ctx)?;
        if provider == "claude" {
            let choices = claude_models()?;
            let current = self
                .cli_chat_model_pick
                .clone()
                .or_else(|| self.cli_chat.as_ref()?.model.as_deref().map(|m| claude_choice_for(&choices, m)))
                .unwrap_or_else(|| "default".into());
            return Some(dragent_acp::Picker { current, choices, via: dragent_acp::SetVia::Model });
        }
        if !super::agent_launch_choices::takes_model(&provider) {
            return None;
        }
        let choices = instant_choices(&provider);
        let launched = self
            .cli_launch_options()
            .and_then(|options| super::agent_launch_choices::current_model(&provider, &options));
        let current = self
            .cli_chat_model_pick
            .clone()
            .or(launched)
            .unwrap_or_else(|| "default".into());
        Some(dragent_acp::Picker { current, choices, via: dragent_acp::SetVia::Model })
    }

    /// The agent's screen as plain text (what it shows right now).
    fn agent_screen_text<C: warpui::ReadModel>(&self, ctx: &C) -> String {
        self.model.read(ctx, |m, _| {
            m.with_core(|core| {
                // Full-screen agents draw on the alternate screen, others
                // (Claude Code inline) on the normal one: read what shows.
                let alt = core.alt_screen_emulator();
                let lines = if alt.alt_screen_active() {
                    alt.alt_screen_all_lines()
                } else {
                    core.active_emulator().grid().screen_styled_lines()
                };
                lines.iter().map(|line| line.plain_text()).collect::<Vec<_>>().join("\n")
            })
        })
    }

    /// Switch OpenCode's model in the running session, as a person does:
    /// open its model list (`/models`), type the model's name, press Enter.
    /// (OpenCode takes a resumed session's model from its last message, so
    /// a restart with `--model` can't change it.) Nothing is typed unless
    /// OpenCode's list is on screen: typed into its prompt instead, the name
    /// would be sent as a message.
    pub(crate) fn switch_opencode_model(&mut self, id: String, name: String, ctx: &mut ViewContext<Self>) {
        if self.cli_chat_busy(ctx) {
            self.show_chat_notice("Wait until it finishes, then pick again.".into(), ctx);
            return;
        }
        self.cli_chat_model_pick = Some(id.clone());
        // The new model starts on its Default variant (picked below).
        self.cli_chat_effort_pick = None;
        self.manager.writer().write(b"/models");
        ctx.spawn(Timer::after(Duration::from_millis(250)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        // Wait for the list (up to ~3 s), then filter it by name and pick.
        fn when_open(view: &mut TerminalView, name: String, tries: u32, ctx: &mut ViewContext<TerminalView>) {
            if view.agent_screen_text(ctx).contains("Select model") {
                view.manager.writer().write(name.as_bytes());
                ctx.spawn(Timer::after(Duration::from_millis(450)), |view, _, ctx| {
                    view.manager.writer().write(b"\r");
                    // A model with variants opens a second list next.
                    ctx.spawn(Timer::after(Duration::from_millis(300)), |view, _, ctx| settle(view, 10, ctx));
                });
                return;
            }
            if tries == 0 {
                view.show_chat_notice("OpenCode didn't open its model list; nothing was changed.".into(), ctx);
                return;
            }
            ctx.spawn(Timer::after(Duration::from_millis(200)), move |view, _, ctx| {
                when_open(view, name, tries - 1, ctx)
            });
        }
        // After the pick: a model with variants asks which one in a second
        // list. Take its Default (typed as the filter, so the right row is
        // picked wherever the cursor starts). Whatever list is still open at
        // the end is closed with Esc, so the prompt always takes input again.
        fn settle(view: &mut TerminalView, tries: u32, ctx: &mut ViewContext<TerminalView>) {
            let screen = view.agent_screen_text(ctx);
            if screen.contains("Select variant") {
                view.manager.writer().write(b"Default");
                ctx.spawn(Timer::after(Duration::from_millis(400)), |view, _, ctx| {
                    view.manager.writer().write(b"\r");
                    ctx.spawn(Timer::after(Duration::from_millis(500)), |view, _, ctx| close_leftover(view, ctx));
                });
                return;
            }
            if tries == 0 {
                close_leftover(view, ctx);
                return;
            }
            ctx.spawn(Timer::after(Duration::from_millis(200)), move |view, _, ctx| settle(view, tries - 1, ctx));
        }
        fn close_leftover(view: &mut TerminalView, ctx: &mut ViewContext<TerminalView>) {
            let screen = view.agent_screen_text(ctx);
            if screen.contains("Select model") || screen.contains("Select variant") {
                view.manager.writer().write(b"\x1b");
                view.show_chat_notice("OpenCode's list didn't take the pick; it was closed. Try again.".into(), ctx);
            }
        }
        ctx.spawn(Timer::after(Duration::from_millis(400)), move |view, _, ctx| when_open(view, name, 14, ctx));
        ctx.notify();
    }

    /// Switch OpenCode's variant in the running session, as a person does:
    /// open its variant list (`/variants`), type the variant, press Enter.
    /// Nothing is typed unless the list is on screen; a list left open is
    /// closed, so the prompt always takes input again.
    pub(crate) fn switch_opencode_variant(&mut self, level: String, ctx: &mut ViewContext<Self>) {
        if self.cli_chat_busy(ctx) {
            self.show_chat_notice("Wait until it finishes, then pick again.".into(), ctx);
            return;
        }
        self.cli_chat_effort_pick = Some(level.clone());
        self.manager.writer().write(b"/variants");
        ctx.spawn(Timer::after(Duration::from_millis(250)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        // OpenCode's list names its first row "Default".
        let typed = if level == "default" { "Default".to_string() } else { level };
        fn when_open(view: &mut TerminalView, typed: String, tries: u32, ctx: &mut ViewContext<TerminalView>) {
            if view.agent_screen_text(ctx).contains("Select variant") {
                view.manager.writer().write(typed.as_bytes());
                ctx.spawn(Timer::after(Duration::from_millis(400)), |view, _, ctx| {
                    view.manager.writer().write(b"\r");
                    ctx.spawn(Timer::after(Duration::from_millis(600)), |view, _, ctx| {
                        if view.agent_screen_text(ctx).contains("Select variant") {
                            view.manager.writer().write(b"\x1b");
                            view.show_chat_notice("OpenCode's list didn't take the pick; it was closed. Try again.".into(), ctx);
                        }
                    });
                });
                return;
            }
            if tries == 0 {
                view.cli_chat_effort_pick = None;
                view.show_chat_notice("OpenCode didn't open its variant list; nothing was changed.".into(), ctx);
                return;
            }
            ctx.spawn(Timer::after(Duration::from_millis(200)), move |view, _, ctx| {
                when_open(view, typed, tries - 1, ctx)
            });
        }
        ctx.spawn(Timer::after(Duration::from_millis(400)), move |view, _, ctx| when_open(view, typed, 14, ctx));
        ctx.notify();
    }

    /// The options the agent in this pane was launched with, from its
    /// session record (read at most every couple of seconds: the chat's
    /// pickers ask on every frame).
    pub(crate) fn cli_launch_options(&self) -> Option<Vec<String>> {
        #[cfg(not(target_family = "wasm"))]
        {
            let fresh = self
                .cli_launch_options
                .borrow()
                .as_ref()
                .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(2));
            if !fresh {
                let options = dragent_host::agent_sessions::load(self.pane_uuid)
                    .filter(|record| record.active)
                    .and_then(|record| record.resume_options);
                *self.cli_launch_options.borrow_mut() = Some((std::time::Instant::now(), options));
            }
            self.cli_launch_options.borrow().as_ref().and_then(|(_, options)| options.clone())
        }
        #[cfg(target_family = "wasm")]
        None
    }

    /// The chat agent's access levels and the one it runs with now; `None`
    /// for an agent without access flags or one Dragent can't restart.
    pub(crate) fn chat_access<C: warpui::ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<(Vec<super::agent_launch_choices::Access>, super::agent_launch_choices::Access)> {
        use super::agent_launch_choices::{access_levels, current_access, Access};
        if self.acp_chat.is_some() || !self.showing_cli_chat(ctx) {
            return None;
        }
        let provider = self.cli_chat_provider(ctx)?;
        let levels = access_levels(&provider);
        let options = self.cli_launch_options()?;
        if levels.is_empty() {
            return None;
        }
        let launched = current_access(&provider, &options);
        // A pick shows at once; the record catches up when the agent is back.
        let picked = self
            .cli_chat_access_pick
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(30))
            .and_then(|(id, _)| Access::from_id(id))
            .filter(|picked| *picked != launched);
        Some((levels, picked.unwrap_or(launched)))
    }

    /// The access picker in the chat's input: a soft pill naming the level,
    /// its menu above it. Picking another restarts the agent with it.
    pub(crate) fn render_access_selector(
        &self,
        app: &AppContext,
        theme: &crate::theme::Theme,
        mono: warpui::fonts::FamilyId,
    ) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        use crate::terminal::view::terminal_chips::PillMenuRow;
        let (levels, current) = self.chat_access(app)?;
        let rows = levels
            .iter()
            .map(|level| PillMenuRow {
                label: level.label().to_string(),
                subtitle: level.subtitle().to_string(),
                selected: *level == current,
                action: TerminalAction::ChatAccessPicked { access: level.id().to_string() },
                then: (*level != current).then(|| crate::workspace::WorkspaceAction::RelaunchAgentWith {
                    pane_uuid: self.pane_uuid,
                    access: Some(level.id().to_string()),
                    model: None,
                    effort: None,
                }),
            })
            .collect();
        Some(self.render_pill_menu(app, theme, mono, current.short_label().to_string(), rows))
    }

    /// The effort (variant) picker for the CLI's own session, under the
    /// models: Claude Code's `/effort`; OpenCode's variants of the model it
    /// runs (switched live in its own list); Codex's and Copilot's reasoning
    /// effort (the agent restarted on the same conversation with its flag).
    /// `None` for an agent without one (Gemini, Qwen; Cursor's effort is in
    /// its model names).
    pub(crate) fn cli_effort_picker<C: warpui::ReadModel>(&self, ctx: &C) -> Option<dragent_acp::Picker> {
        let models = self.cli_model_picker(ctx)?;
        let provider = self.cli_chat_provider(ctx)?;
        let choice = |id: &str| dragent_acp::Choice { id: id.into(), name: id.into(), description: None };
        let (choices, current) = match provider.as_str() {
            "claude" => (known_efforts("claude")?, self.cli_chat_effort_pick.clone().unwrap_or_default()),
            "opencode" => {
                let variants = crate::teams::live_models::variants("opencode", &models.current)?;
                let mut choices = vec![choice("default")];
                choices.extend(variants.iter().map(|v| choice(v)));
                (choices, self.cli_chat_effort_pick.clone().unwrap_or_else(|| "default".into()))
            }
            "codex" | "copilot" => {
                let levels = super::agent_launch_choices::effort_levels(&provider)?;
                let launched = self
                    .cli_launch_options()
                    .and_then(|options| super::agent_launch_choices::current_effort(&provider, &options));
                let mut choices = vec![choice("default")];
                choices.extend(levels.iter().map(|level| choice(level)));
                let current = self.cli_chat_effort_pick.clone().or(launched).unwrap_or_else(|| "default".into());
                (choices, current)
            }
            _ => return None,
        };
        Some(dragent_acp::Picker { current, choices, via: dragent_acp::SetVia::ConfigOption("effort".into()) })
    }

    /// The effort picker in the chat, however the chat runs.
    pub(crate) fn chat_effort_picker<C: warpui::ReadModel>(&self, ctx: &C) -> Option<dragent_acp::Picker> {
        self.acp_effort_picker(ctx).or_else(|| self.cli_effort_picker(ctx))
    }

    /// Set the chat agent's effort, however the chat runs.
    pub(crate) fn set_chat_effort(&mut self, level: String, ctx: &mut ViewContext<Self>) {
        if self.chat_effort_picker(ctx).is_some_and(|picker| picker.current == level) {
            return;
        }
        if self.acp_effort_picker(ctx).is_some() {
            self.acp_choose_effort(level, ctx);
        } else if self.cli_effort_picker(ctx).is_some() {
            match self.cli_chat_provider(ctx).as_deref() {
                Some("claude") => self.switch_cli_effort(level, ctx),
                Some("opencode") => self.switch_opencode_variant(level, ctx),
                Some(_) => {
                    // Codex, Copilot: started again with the effort flag.
                    self.cli_chat_effort_pick = Some(level.clone());
                    self.model_menu_open = false;
                    ctx.dispatch_typed_action_deferred(crate::workspace::WorkspaceAction::RelaunchAgentWith {
                        pane_uuid: self.pane_uuid,
                        access: None,
                        model: None,
                        effort: Some(level),
                    });
                    ctx.notify();
                }
                None => {}
            }
        }
    }

    /// Where the effort slider's track is, by name in the frame.
    pub(crate) fn effort_track_id(&self) -> String {
        format!("chat-effort-track-{}", self.pane_uuid)
    }

    /// The effort level nearest window x on the slider's track.
    pub(crate) fn effort_level_at(&self, x: f32, ctx: &ViewContext<Self>) -> Option<String> {
        let picker = self.chat_effort_picker(ctx)?;
        let track = ctx.element_position_by_id(self.effort_track_id())?;
        let stops = picker.choices.len();
        if stops == 0 || track.width() <= 0.0 {
            return None;
        }
        // Each stop sits in the middle of an equal share of the track.
        let share = track.width() / stops as f32;
        let index = ((x - track.min_x()) / share).floor().clamp(0.0, (stops - 1) as f32) as usize;
        Some(picker.choices[index].id.clone())
    }

    /// Switch the CLI's own session to effort `level`, as you would: type
    /// `/effort <level>` at its prompt and press Enter.
    pub(crate) fn switch_cli_effort(&mut self, level: String, ctx: &mut ViewContext<Self>) {
        self.cli_chat_effort_pick = Some(level.clone());
        self.manager.writer().write(format!("/effort {level}").as_bytes());
        let delay = self.active_ai_tool(ctx).map(|t| t.submit_cr_delay_ms()).unwrap_or(160).max(300);
        ctx.spawn(Timer::after(Duration::from_millis(delay)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        ctx.notify();
    }

    /// The model selector's list in the chat, however the chat runs.
    pub(crate) fn chat_model_picker<C: warpui::ReadModel>(&self, ctx: &C) -> Option<dragent_acp::Picker> {
        self.acp_model_picker(ctx).or_else(|| self.cli_model_picker(ctx))
    }

    /// Switch the CLI's own session to model `id`, the way you would: type
    /// `/model <id>` at its prompt and press Enter. (Claude Code also keeps
    /// it as the default for new sessions, as when you type it yourself.)
    pub(crate) fn switch_cli_model(&mut self, id: String, ctx: &mut ViewContext<Self>) {
        self.cli_chat_model_pick = Some(id.clone());
        self.manager.writer().write(format!("/model {id}").as_bytes());
        let delay = self.active_ai_tool(ctx).map(|t| t.submit_cr_delay_ms()).unwrap_or(160).max(300);
        ctx.spawn(Timer::after(Duration::from_millis(delay)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        // Mid-conversation Claude asks "Switch model? This conversation is
        // cached for the current model…" (Yes is preselected). The pick
        // already said switch: answer it, or it holds every prompt after.
        fn confirm(view: &mut TerminalView, tries: u32, ctx: &mut ViewContext<TerminalView>) {
            let compact: String = view
                .agent_screen_text(ctx)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_lowercase();
            if compact.contains("switchmodel?") && compact.contains("thisconversationiscached") {
                view.manager.writer().write(b"\r");
                return;
            }
            if tries > 0 {
                ctx.spawn(Timer::after(Duration::from_millis(250)), move |view, _, ctx| confirm(view, tries - 1, ctx));
            }
        }
        ctx.spawn(Timer::after(Duration::from_millis(delay as u64 + 300)), |view, _, ctx| confirm(view, 16, ctx));
        ctx.notify();
    }

    /// The one terminal / quick chat button, the same in both views.
    pub(crate) fn view_switch(&self, app: &AppContext) -> crate::console::ai_toolbar::ViewSwitch<crate::terminal::view::actions::TerminalAction> {
        use crate::terminal::view::actions::TerminalAction;
        crate::console::ai_toolbar::ViewSwitch {
            chat: self.cli_chat_on,
            show_chat: TerminalAction::SetChatView { chat: true },
            show_terminal: TerminalAction::SetChatView { chat: false },
            mouse: self.block_render_context(app).mouse_state("chat-view-switch"),
            tooltip: self.branch_diff_tooltip_styles(),
        }
    }

    /// The input panel's actions, with the CLI / Chat switch when this
    /// tab's agent can be shown as a chat.
    pub(crate) fn ai_panel_actions_with_view(&self, app: &AppContext) -> crate::console::ai_toolbar::AiPanelActions<crate::terminal::view::actions::TerminalAction> {
        use crate::terminal::view::actions::TerminalAction;
        let mut actions = Self::ai_panel_actions();
        if self.cli_chat_available(app) {
            actions.view_switch = Some(self.view_switch(app));
            if self.cli_chat_on {
                let has_text = self.rich_input_editor.read(app, |editor, _| !editor.get_text().trim().is_empty());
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
        ctx.notify();
    }

    fn read_cli_chat(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        // An ACP chat hears from its agent directly: only the running clock
        // needs a tick.
        if self.acp_chat.is_some() {
            if self.acp_chat.as_ref().is_some_and(|chat| chat.working) {
                ctx.notify();
            }
            ctx.spawn(Timer::after(Duration::from_millis(1000)), move |view, _, ctx| {
                if view.cli_chat_generation == generation && view.showing_cli_chat(ctx) {
                    view.read_cli_chat(generation, ctx);
                }
            });
            return;
        }
        let pane = self.pane_uuid;
        let Some(provider) = self.cli_chat_provider(ctx) else {
            return;
        };
        let cwd = self.cwd(ctx);
        let seen = self.cli_chat.as_ref().and_then(|chat| chat.seen.clone());
        ctx.spawn(
            async move { tokio::task::spawn_blocking(move || read_chat(pane, provider, cwd, seen)).await.ok() },
            move |view, read, ctx| {
                if view.cli_chat_generation != generation || !view.showing_cli_chat(ctx) {
                    return;
                }
                let mut changed = false;
                if let Some(read) = &read {
                    let chat = view.cli_chat.get_or_insert_with(CliChat::default);
                    changed = read.rows.is_some() || chat.waiting != read.waiting || chat.unreadable != read.unreadable;
                    if let Some(rows) = read.rows.clone() {
                        chat.rows = rows;
                    }
                    chat.waiting = read.waiting;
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
                    let rows = view.cli_chat.as_ref().map_or(&[][..], |chat| &chat.rows[..]);
                    let arrived = rows.iter().skip(sent.rows_before).any(|row| row.role == "user");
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
                let base = if working || view.cli_chat_sent.is_some() { READ_WORKING } else { READ_IDLE };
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

    /// The conversation, in place of the terminal picture.
    pub(crate) fn render_cli_chat(&self, app: &AppContext) -> Box<dyn Element> {
        // Follow the newest line unless the person scrolled up to read.
        let offset = self.agent_transcript_scroll.scroll_start().as_f32();
        let (follow, last) = super::terminal_agent_transcript::follow_transition(
            offset,
            self.agent_transcript_last_scroll.get(),
            self.agent_transcript_scroll.max_scroll().as_f32(),
            self.agent_transcript_follow.get(),
        );
        self.agent_transcript_follow.set(follow);
        self.agent_transcript_last_scroll.set(last);
        let theme = self.theme;
        let ui = crate::fonts::ui_role(self.mono_family);
        let mut context = self.block_render_context(app);
        context.content_width_px = (self.output_viewport_width_px - 2.0 * crate::theme::TERMINAL_PADDING_LEFT).max(80.0);
        let empty_open = HashSet::new();
        let view = chat_view::ChatView {
            ctx: &context,
            theme,
            ui,
            mono: self.mono_family,
            now_ms: chrono::Utc::now().timestamp_millis(),
            open: if self.chat_open.is_empty() { &empty_open } else { &self.chat_open },
            you_extras: None,
        };
        let body: Box<dyn Element> = if let Some(acp) = &self.acp_chat {
            match self.acp_note() {
                Some(text) => note(&text, &view),
                None => {
                    let (rows, hidden) = recent_rows(&acp.conversation.rows, self.chat_window);
                    let entries = steps::entries_from_rows(rows, acp.working);
                    let lines = layout::layout(&entries, acp.working, acp.permission.is_some());
                    let conversation = with_earlier(
                        hidden,
                        chat_view::render(&lines, &view, &|_: &()| warpui::elements::Empty::new().finish()),
                        &view,
                    );
                    match self.render_acp_permission(app) {
                        Some(card) => Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .with_child(conversation)
                            .with_child(Container::new(card).with_padding_top(10.0).finish())
                            .finish(),
                        None => conversation,
                    }
                }
            }
        } else {
            match &self.cli_chat {
            None => note("Reading the conversation…", &view),
            Some(chat) if chat.unreadable => {
                note("This agent's conversation can't be shown as a chat. Switch back to CLI below.", &view)
            }
            Some(chat) if chat.rows.is_empty() && self.cli_chat_sent.is_none() => {
                let name = self.cli_chat_provider(app).map(|p| agent_display_name(&p).to_string()).unwrap_or_else(|| "The agent".into());
                self.render_agent_welcome(&name, app)
            }
            Some(chat) => {
                let (rows, hidden) = recent_rows(&chat.rows, self.chat_window);
                let mut entries = steps::entries_from_rows(rows, chat.working);
                if let Some(sent) = &self.cli_chat_sent {
                    entries.push(layout::Entry::You {
                        id: "chat-sending".into(),
                        text: sent.text.clone(),
                        at: Some(chrono::Utc::now().timestamp_millis() - sent.at.elapsed().as_millis() as i64),
                        note: Some(layout::YouNote::Sending),
                    });
                }
                let lines = layout::layout(&entries, chat.working, chat.waiting);
                let conversation =
                    with_earlier(hidden, chat_view::render(&lines, &view, &|_: &()| warpui::elements::Empty::new().finish()), &view);
                // What the agent waits on closes the conversation, where it
                // asked: the same card Dragent's own questions use.
                match self.render_chat_prompt(app) {
                    Some(card) => Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_spacing(12.0)
                        .with_child(conversation)
                        .with_child(card)
                        .finish(),
                    None => conversation,
                }
            }
            }
        };
        let document = Container::new(
            Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_child(body).finish(),
        )
        .with_padding_left(crate::theme::TERMINAL_PADDING_LEFT)
        .with_padding_right(crate::theme::TERMINAL_PADDING_LEFT)
        .with_padding_top(16.0)
        .with_padding_bottom(24.0)
        .finish();
        let selected = self.block_selected_text.clone();
        let selectable = SelectableArea::new(
            self.block_selectable_handle.clone(),
            move |args: warpui::elements::SelectionUpdateArgs, _: &mut warpui::EventContext, _: &AppContext| {
                *selected.write() = args.selection;
            },
            document,
        )
        .finish();
        if self.agent_transcript_follow.get() {
            self.agent_transcript_scroll.scroll_to(warpui_core::units::Pixels::new(f32::MAX));
        }
        // Scrolled up to read: a "Latest" button brings the newest line back.
        let away = !self.agent_transcript_follow.get() && self.agent_transcript_scroll.max_scroll().as_f32() > 0.0;
        let scroller = Container::new(
            ClippedScrollable::vertical(
                self.agent_transcript_scroll.clone(),
                selectable,
                ScrollbarWidth::Auto,
                theme.disabled_text().into(),
                theme.sub_text().into(),
                theme.pane_surface().into(),
            )
            .with_overlayed_scrollbar()
            .finish(),
        )
        .with_background_color(theme.pane_surface())
        .finish();
        if !away {
            return scroller;
        }
        use warpui::elements::{ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack};
        Box::new(Stack::new().with_child(scroller).with_positioned_child(
            latest_button(&theme, ui),
            OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, -16.0),
                ParentOffsetBounds::ParentBySize,
                ParentAnchor::BottomMiddle,
                ChildAnchor::BottomMiddle,
            ),
        ))
    }
}

/// An agent's name as the app shows it.
fn agent_display_name(provider: &str) -> &str {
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

/// The answers as one message: "Tools: Docker, Make" (one line a question).
pub(crate) fn answers_message(ask: &dragent_host::agent_transcript::AgentAsk, answers: &[super::cli_question::Answer]) -> String {
    use super::cli_question::Answer;
    ask.questions
        .iter()
        .zip(answers)
        .map(|(question, answer)| {
            let given = match answer {
                Answer::Words(words) => words.trim().to_string(),
                Answer::Options(chosen) => chosen
                    .iter()
                    .filter_map(|&i| question.options.get(i))
                    .map(|o| o.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            let name = if question.header.is_empty() { &question.question } else { &question.header };
            if ask.questions.len() == 1 && question.header.is_empty() { given } else { format!("{name}: {given}") }
        })
        .collect::<Vec<_>>()
        .join("\n")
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

/// What a terminal agent shown as a chat is waiting on the person for.
#[derive(Clone, Debug)]
pub(crate) enum ChatPrompt {
    /// The question(s) it asked (`id`: the transcript row, so answers in
    /// progress belong to this form and no other). `by_message`: the agent
    /// didn't wait for a form (Codex outside Plan mode): the answer goes as
    /// an ordinary message.
    Question { id: String, ask: dragent_host::agent_transcript::AgentAsk, by_message: bool },
    /// A permission prompt: what it wants to do (when known), and whether
    /// its Allow / Deny keys are known.
    Permission { what: Option<String>, answerable: bool },
}

/// The chat input's round controls: the phone's 38-point buttons.
pub(crate) const COMPOSER_CONTROL: f32 = 38.0;
/// A small strength meter: four bars rising left to right, the first
/// `filled` lit. Shows an effort level at a glance.
fn effort_meter(filled: usize, lit: warpui::color::ColorU, unlit: warpui::color::ColorU) -> Box<dyn Element> {
    use warpui::elements::{ConstrainedBox, Empty};
    use warpui_core::scene::{CornerRadius, Radius};
    let mut bars = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::End).with_spacing(2.0);
    for (i, height) in [5.0, 8.0, 11.0, 14.0].into_iter().enumerate() {
        bars = bars.with_child(
            Container::new(ConstrainedBox::new(Empty::new().finish()).with_width(3.0).with_height(height).finish())
                .with_background_color(if i < filled { lit } else { unlit })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.0)))
                .finish(),
        );
    }
    ConstrainedBox::new(bars.finish()).with_height(14.0).finish()
}

/// How many of the meter's four bars a level lights: spread evenly over
/// the agent's levels, the lowest one bar, the highest all four.
fn effort_bars(index: usize, count: usize) -> usize {
    if count <= 1 {
        return 4;
    }
    1 + (index * 3 + (count - 1) / 2) / (count - 1)
}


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
        crate::icons::render_icon(crate::icons::AppIcon::ArrowUp, theme.solid_background(), 19.0)
    };
    Some(composer_round_button(glyph, Some(theme.main_text()), None, if stop_mode { stop } else { send }))
}

pub(crate) fn composer_round_button(
    glyph: Box<dyn Element>,
    fill: Option<warpui::color::ColorU>,
    ring: Option<warpui::color::ColorU>,
    action: crate::terminal::view::actions::TerminalAction,
) -> Box<dyn Element> {
    use warpui::elements::{Align, ConstrainedBox, DispatchEventResult, EventHandler};
    use warpui_core::scene::{Border, CornerRadius, Radius};
    let mut circle = Container::new(Align::new(glyph).finish())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(COMPOSER_CONTROL / 2.0)));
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

/// The floating "↓ Latest" pill over a chat scrolled away from its end.
fn latest_button(theme: &crate::theme::Theme, ui: warpui::fonts::FamilyId) -> Box<dyn Element> {
    use crate::terminal::view::actions::TerminalAction;
    use warpui::elements::{DispatchEventResult, EventHandler};
    use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
    // A little see-through, so it floats over the conversation without
    // hiding it, with a light ring and a soft shadow so it stands out on
    // every theme.
    let tint = |color: warpui::color::ColorU, alpha: u8| warpui::color::ColorU::new(color.r, color.g, color.b, alpha);
    let pill = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(crate::icons::render_icon(crate::icons::AppIcon::ChevronDown, theme.main_text(), 13.0))
            .with_child(Text::new("Latest", ui, crate::theme::text_size(12.5)).with_color(theme.main_text()).finish())
            .finish(),
    )
    .with_background_color(tint(theme.surface_3(), 225))
    .with_border(Border::all(1.0).with_border_color(tint(theme.main_text(), 46)))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
    .with_drop_shadow(DropShadow {
        color: warpui::color::ColorU::new(0, 0, 0, 90),
        offset: warpui::geometry::vector::vec2f(0.0, 2.0),
        blur_radius: 10.0,
        spread_radius: 0.0,
    })
    .with_padding_left(12.0)
    .with_padding_right(14.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish();
    EventHandler::new(pill)
        .on_left_mouse_down(|event_ctx, _, _| {
            event_ctx.dispatch_typed_action(TerminalAction::JumpToLatestChat);
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// Claude Code's models, listed once per run by asking a throwaway
/// `claude` (in a scratch folder, no message sent, so no conversation is
/// made). `None` until the answer is in.
/// Claude Code's models for the chat's picker, at once: its own list when
/// known (this run or saved), else the bundled catalog, after its default.
fn claude_models() -> Option<Vec<dragent_acp::Choice>> {
    Some(instant_choices("claude"))
}

/// An agent's models as picker choices, without waiting for the agent: its
/// default first, then its own list (or the catalog).
pub(crate) fn instant_choices(key: &str) -> Vec<dragent_acp::Choice> {
    let mut choices = vec![dragent_acp::Choice { id: "default".into(), name: "Default".into(), description: None }];
    choices.extend(
        crate::teams::models::choices_for_key(key)
            .into_iter()
            .filter(|(id, _)| id != "default")
            .map(|(id, name)| dragent_acp::Choice { id, name, description: None }),
    );
    choices
}

/// The effort levels an agent takes, when known before it says so itself:
/// Claude Code's `--effort` / `/effort`, Codex's reasoning effort.
pub(crate) fn known_efforts(key: &str) -> Option<Vec<dragent_acp::Choice>> {
    matches!(key, "claude" | "codex").then(|| {
        ["low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .map(|level| dragent_acp::Choice { id: level.into(), name: level.into(), description: None })
            .collect()
    })
}

/// The choice a reply's model (`claude-opus-5-5`) belongs to: itself when
/// listed, else its family's alias (`opus`), else the id as it is.
fn claude_choice_for(choices: &[dragent_acp::Choice], model: &str) -> String {
    if choices.iter().any(|c| c.id == model) {
        return model.to_string();
    }
    ["opus", "sonnet", "haiku", "fable"]
        .into_iter()
        .find(|family| model.contains(family) && choices.iter().any(|c| c.id == *family))
        .map(str::to_string)
        .unwrap_or_else(|| model.to_string())
}

/// The model of the latest reply in a Claude Code transcript (its last part
/// is enough: replies name their model).
fn last_claude_model(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(512 * 1024))).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let key = "\"model\":\"claude-";
    let at = tail.rfind(key)? + "\"model\":\"".len();
    let rest = &tail[at..];
    Some(rest[..rest.find('"')?].to_string())
}

/// How many rows of a conversation are drawn at first, and how many more
/// each "Show earlier messages" adds. A long session holds thousands; drawing
/// them all on every frame froze the app.
pub(crate) const CHAT_WINDOW: usize = 200;

/// The last `window` rows (moved back to where a turn starts, so a turn is
/// never cut in half) and how many earlier rows are left out.
pub(crate) fn recent_rows(rows: &[Row], window: usize) -> (&[Row], usize) {
    if rows.len() <= window {
        return (rows, 0);
    }
    let mut start = rows.len() - window;
    // Back to your message that opens this turn, within one more window.
    let floor = start.saturating_sub(window);
    while start > floor && rows[start].role != "user" {
        start -= 1;
    }
    if rows[start].role != "user" {
        start = rows.len() - window;
    }
    (&rows[start..], start)
}

/// The conversation with a "Show earlier messages" row above it when rows
/// were left out.
fn with_earlier(hidden: usize, conversation: Box<dyn Element>, view: &chat_view::ChatView<'_>) -> Box<dyn Element> {
    use crate::terminal::view::actions::TerminalAction;
    use warpui::elements::{DispatchEventResult, EventHandler};
    if hidden == 0 {
        return conversation;
    }
    let label = format!("Show {} earlier message{}", hidden.min(CHAT_WINDOW), if hidden.min(CHAT_WINDOW) == 1 { "" } else { "s" });
    let link = EventHandler::new(
        Container::new(Text::new(label, view.ui, crate::theme::text_size(12.5)).with_color(view.theme.accent).finish())
            .with_padding_top(4.0)
            .with_padding_bottom(12.0)
            .finish(),
    )
    .on_left_mouse_down(|event_ctx, _, _| {
        event_ctx.dispatch_typed_action(TerminalAction::ShowEarlierChat);
        DispatchEventResult::StopPropagation
    })
    .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_child(link)
        .with_child(conversation)
        .finish()
}

fn note(words: &str, view: &chat_view::ChatView<'_>) -> Box<dyn Element> {
    Container::new(
        Text::new(words.to_string(), view.ui, crate::theme::text_size(13.0)).with_color(view.theme.sub_text()).finish(),
    )
    .with_padding_top(24.0)
    .finish()
}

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
        assert!(busy_from_output(start + ms(5000), Some(start + ms(4950)), Some(start), None));
        // Through a quiet stretch of a long tool call (under 3.5 s): still working.
        assert!(busy_from_output(start + ms(8000), Some(start + ms(5000)), Some(start), None));
        // Silent past that: done.
        assert!(!busy_from_output(start + ms(9000), Some(start + ms(5000)), Some(start), None));
    }

    #[test]
    fn a_single_redraw_is_not_work() {
        let start = web_time::Instant::now();
        // A resize or echo: one short burst.
        assert!(!busy_from_output(start + ms(200), Some(start + ms(100)), Some(start), None));
        assert!(!busy_from_output(start, None, None, None));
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

#[cfg(test)]
mod window_tests {
    use super::*;

    fn rows(roles: &[&'static str]) -> Vec<Row> {
        roles.iter().enumerate().map(|(i, r)| Row::new(i.to_string(), r, String::new())).collect()
    }

    #[test]
    fn a_short_conversation_is_drawn_whole() {
        let all = rows(&["user", "assistant"]);
        assert_eq!(recent_rows(&all, 200), (&all[..], 0));
    }

    #[test]
    fn a_long_one_starts_where_a_turn_starts() {
        // 10 turns of 30 rows: you, then 29 steps and replies.
        let mut roles = Vec::new();
        for _ in 0..10 {
            roles.push("user");
            roles.extend(std::iter::repeat_n("tool", 29));
        }
        let all = rows(&roles);
        let (shown, hidden) = recent_rows(&all, 100);
        assert_eq!(shown[0].role, "user", "never half a turn");
        assert_eq!(hidden + shown.len(), all.len());
        assert!(shown.len() >= 100 && shown.len() < 130);
    }
}

#[cfg(test)]
mod model_tests {
    use super::*;

    fn choices(ids: &[&str]) -> Vec<dragent_acp::Choice> {
        ids.iter().map(|id| dragent_acp::Choice { id: id.to_string(), name: id.to_string(), description: None }).collect()
    }

    #[test]
    fn a_replys_model_maps_to_its_listed_choice() {
        let list = choices(&["default", "opus", "sonnet", "haiku", "claude-sonnet-5"]);
        assert_eq!(claude_choice_for(&list, "claude-opus-5-5"), "opus", "the family's alias");
        assert_eq!(claude_choice_for(&list, "claude-sonnet-5"), "claude-sonnet-5", "listed as itself");
        assert_eq!(claude_choice_for(&list, "claude-mystery-1"), "claude-mystery-1", "unknown: as it is");
    }

    #[test]
    fn the_latest_model_is_read_from_the_transcripts_end() {
        let path = std::env::temp_dir().join(format!("claude-model-{}.jsonl", std::process::id()));
        std::fs::write(
            &path,
            "{\"message\":{\"model\":\"claude-opus-5-5\"}}\n{\"type\":\"user\"}\n{\"message\":{\"model\":\"claude-haiku-5-5\",\"id\":\"m\"}}\n",
        )
        .unwrap();
        assert_eq!(last_claude_model(&path).as_deref(), Some("claude-haiku-5-5"));
        std::fs::remove_file(&path).ok();
    }
}

#[cfg(test)]
mod question_message_tests {
    use super::answers_message;
    use crate::terminal::view::cli_question::Answer;
    use dragent_host::agent_transcript::AgentAsk;

    #[test]
    fn answers_go_back_as_one_plain_message() {
        let ask = AgentAsk::from_input(&serde_json::json!({"questions":[
            {"title":"Tools","question":"Which tools do you use?","options":["Git","Docker","Make","npm"]}
        ]})).unwrap();
        assert_eq!(answers_message(&ask, &[Answer::Options(vec![3, 1])]), "Tools: npm, Docker");
        let form = AgentAsk::from_input(&serde_json::json!({"questions":[
            {"question":"Pick a color","options":["Red","Blue"]},
            {"header":"Size","question":"Pick a size","options":["S","M"]}
        ]})).unwrap();
        assert_eq!(
            answers_message(&form, &[Answer::Options(vec![1]), Answer::Words("XL please".into())]),
            "Pick a color: Blue\nSize: XL please"
        );
        let one = AgentAsk::from_input(&serde_json::json!({"questions":[{"question":"Pick a fruit","options":["Apple"]}]})).unwrap();
        assert_eq!(answers_message(&one, &[Answer::Options(vec![0])]), "Apple", "a lone question needs no label");
    }
}


#[cfg(test)]
mod effort_meter_tests {
    #[test]
    fn levels_spread_over_the_four_bars() {
        let five: Vec<usize> = (0..5).map(|i| super::effort_bars(i, 5)).collect();
        assert_eq!(five, [1, 2, 3, 3, 4]);
        let three: Vec<usize> = (0..3).map(|i| super::effort_bars(i, 3)).collect();
        assert_eq!(three, [1, 3, 4]);
        assert_eq!(super::effort_bars(0, 1), 4);
    }
}
