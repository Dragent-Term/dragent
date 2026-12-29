//! Terminal session construction (new_inner).
//!
//! The main TerminalView constructor. Moved verbatim; same behavior.

use super::actions::TerminalAction;
use super::terminal_helpers::*;
use super::terminal_side_shell::*;
use super::terminal_view::{BranchDiffOp, TerminalView, RESIZE_PADDING_X, RESIZE_PADDING_Y};
use crate::agent::input_classifier::{
    heuristic::HeuristicInputClassifier, ClassifyContext, InputClassifier,
};
use crate::agent::{DetectedInputType, InputConfig, TabSessionKind};
#[cfg(target_family = "wasm")]
use crate::channel_ext::SendBlockingCompat;
use crate::console::ai_toolbar::{self, AiPanelActions, AiTool};
use crate::console::block_filter::{block_output_lines, count_block_matches};
use crate::console::command_intel;
use crate::console::dir_listing::{resolve_entry_path, DirSort, DirView};
use crate::console::editor_settings::EditorSettings;
use crate::console::escape_parse::styled_to_colored;
use crate::console::fs_suggest::should_suggest_paths;
use crate::console::history_search::HistorySearchState;
use crate::console::input_bar;
use crate::console::input_editing;
use crate::console::input_overlays;
use crate::console::path_picker::PathPicker;
use crate::console::prefixed_history;
use crate::console::shell_aliases::ShellAliases;
use crate::console::suggest_engine::SuggestEngine;
use crate::console::workflow_search::WorkflowSearchState;
use crate::console::workflows::{Workflow, WorkflowSession, WorkflowStore};
use crate::icons::ICON_SIZE_SM;
use crate::process_ext::NoWindow;
use crate::setup::UiSettings;
use crate::terminal::input::{
    encode_keystroke, encode_paste, map_pointer_to_cell, modifiers_from_ui, mouse_event,
    scroll_arrow_bytes, should_encode_wheel_as_mouse,
    should_forward_key_to_pty_while_ai_panel_open, should_passthrough_mouse, wheel_button,
    RichInputKeyContext,
};
use crate::terminal::manager::TerminalManager;
use crate::terminal::model::block_height_tree::BlockHeightIndex;
use crate::terminal::model::{
    ShellLinkStatus, SizeInfo, SizeReason, SizeUpdate, TerminalEvent, TerminalModel,
};
use crate::terminal::render::{
    build_alt_screen_ui, build_block_options_menu, build_bootstrap_grid_ui,
    build_sticky_block_header, build_visible_block_list_column, dir_grid_content_width,
    extract_prompt_tail, sample_ai_chrome, BlockListScrollAdapter, BlockRenderContext,
    CellGlyphCache, CellMetrics, DiagramCanvasState, StickyBlockHeader, TerminalSizeElement,
    BLOCK_HEADER_HEIGHT, BLOCK_LIST_BOTTOM_POSITION_ID,
};
use crate::terminal::viewport::{
    is_block_list_virtualization_enabled, ScrollMode, ScrollPosition, ViewportState,
};
use crate::terminal::TerminalEventListener;
use crate::theme::{Theme, INPUT_FONT_SIZE, TERMINAL_PADDING_LEFT};
use crate::workspace::persistence::PersistedBlock;
use crate::workspace::{InputEditor, InputEditorEvent, InputMode, DEFAULT_SESSION_TITLE};
use async_channel::Sender;
use dragent_pty::{resolve_shell, PtyEvent, SessionPlatform};
use dragent_resource_policy::{ActivityLevel, MemoryPressure, ResourceBudget};
use dragent_shell_hooks::ShellKind;
use dragent_terminal::{MouseButton, MouseEventKind, TermMode};
use parking_lot::{FairMutex, RwLock};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;
use warpui::elements::{
    Align, ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, Dismiss, DispatchEventResult, Element, EventHandler, Expanded,
    Fill, Flex, Hoverable, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, PositionedElementAnchor, PositionedElementOffsetBounds, SavePosition,
    ScrollStateHandle, Scrollable, ScrollableElement, ScrollbarWidth, SelectableArea,
    SelectionHandle, SelectionUpdateArgs, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui::keymap::Keystroke;
use warpui::platform::Cursor;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::ui_components::tool_tip::Tooltip;
use warpui::units::{IntoPixels, Pixels};
use warpui::{
    r#async::Timer, AppContext, Entity, EntityId, FocusContext, GetSingletonModelHandle,
    ModelHandle, ReadModel, TypedActionView, UpdateModel, UpdateView, View, ViewContext,
    ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::{LiveElement, ScrollTarget, ScrollToPositionMode};
use warpui_core::event::{KeyState, ModifiersState};
use warpui_core::fonts::Cache as FontCache;
use warpui_core::platform::keyboard::KeyCode;
use warpui_core::scene::Border;
use warpui_core::scene::{CornerRadius, Radius};
use warpui_core::WindowId;
use web_time::Instant;

/// What backs a terminal view's PTY side.
pub(crate) enum TerminalBackend {
    /// Classic in-process shell. Spawns via `TerminalManager::spawn`.
    #[cfg(any(test, feature = "performance-harness"))]
    Local {
        preferred_shell: Option<String>,
        env: Vec<(String, String)>,
    },
    /// Shared-session mirror: no local shell; output arrives via
    /// `feed_remote_output`, input forwards through `sink`.
    Remote {
        sink: crate::terminal::manager::pty_writer::RemoteInputSink,
    },
    /// Host-OWNED tab: no local shell; same feed path as a mirror, but the
    /// view keeps local layout/input behavior while input/resize route to
    /// the daemon's PTY through the binding slot (buffered until bound).
    Host {
        binding: std::sync::Arc<crate::terminal::manager::pty_writer::HostPtyBinding>,
    },
}

/// What a terminal reports to apps asking about its colours under `theme`.
pub(crate) fn terminal_colors(theme: &Theme) -> dragent_host::screen_protocol::TerminalColors {
    let rgb = |c: warpui::color::ColorU| (c.r, c.g, c.b);
    let (foreground, background) = theme.reported_colors();
    dragent_host::screen_protocol::TerminalColors {
        foreground: rgb(foreground),
        background: rgb(background),
        is_dark: theme.is_dark,
    }
}

impl TerminalView {
    pub(crate) fn new_inner(
        cwd: PathBuf,
        backend: TerminalBackend,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let theme = UiSettings::load().theme();
        let mono_family = load_mono_font(ctx);
        let cell_metrics = compute_cell_metrics(ctx, mono_family);
        log::info!(
            "[fonts] session cell metrics: {:.3}x{:.3} px (family id {mono_family:?})",
            cell_metrics.width,
            cell_metrics.height,
        );

        let size = SizeInfo::from_pane(
            760.0,
            480.0,
            cell_metrics.width,
            cell_metrics.height,
            RESIZE_PADDING_X,
            RESIZE_PADDING_Y,
        );
        // Precedence: new-tab picker choice > Settings default shell > $SHELL.
        let settings_shell = crate::console::editor_settings::EditorSettings::global()
            .terminal
            .default_shell
            .clone();
        let preferred_shell = match &backend {
            #[cfg(any(test, feature = "performance-harness"))]
            TerminalBackend::Local {
                preferred_shell, ..
            } => Some(resolve_shell(
                preferred_shell
                    .clone()
                    .or(settings_shell)
                    .or_else(|| std::env::var("SHELL").ok()),
            )),
            TerminalBackend::Remote { .. } | TerminalBackend::Host { .. } => None,
        };
        #[cfg(any(test, feature = "performance-harness"))]
        let local_env: Vec<(String, String)> = match &backend {
            TerminalBackend::Local { env, .. } => env.clone(),
            _ => Vec::new(),
        };
        let shell = preferred_shell.clone();
        let is_remote = matches!(backend, TerminalBackend::Remote { .. });
        // Local shells only: mirrors and host-owned tabs have no local PTY.
        #[cfg(any(test, feature = "performance-harness"))]
        let drive_automation = matches!(backend, TerminalBackend::Local { .. });
        #[cfg(not(any(test, feature = "performance-harness")))]
        let drive_automation = false;
        // Mirrors join mid-session, so they never saw the host's first
        // `precmd` and must not reconstruct blocks from the byte stream
        // (the host's snapshots are authoritative instead). Host-owned
        // tabs are present from spawn: their stream is complete, so
        // blocks parse locally exactly like an in-process shell — without
        // this, no blocks ever form and the submit passthrough never
        // clears, leaving the input bar permanently inert.
        // A mirror joins mid-session, so it never saw the host's first `precmd`
        // and would otherwise FREEZE whatever partial output it accumulated
        // before that first hook fired — the stray shell prompt (`\$`, `%`) that
        // leaks above the first block. Suppressing startup output makes the first
        // precmd it sees CLEAR that pre-join junk (same as a fresh terminal drops
        // shell-startup noise), so the mirror shows only real block content.
        let suppress_startup_output = is_remote
            || shell
                .as_deref()
                .map(ShellKind::from_program)
                .is_some_and(|kind| kind.has_hooks());
        let session_core = {
            let mut core = crate::terminal::model::TerminalSessionCore::new(
                cwd.clone(),
                size,
                suppress_startup_output,
            );
            // A mirror's blocks come from the host's snapshots, so it must not also
            // build them from the byte stream — that rendered every command twice.
            core.set_suppress_local_blocks(is_remote);
            core.set_host_resume_pending(matches!(backend, TerminalBackend::Host { .. }));
            Arc::new(FairMutex::new(core))
        };
        let model = ctx.add_model(|_| TerminalModel::from_core(session_core.clone()));
        let event_listener = TerminalEventListener::new();
        let theme_for_feed = theme.clone();
        let feed_core = session_core.clone();
        let feed: dragent_pty::FeedCallback =
            Box::new(move |bytes| feed_core.lock().feed_pty_bytes(bytes, &theme_for_feed));
        // Real synchronized-output state: `Some` while DEC 2026 holds a
        // frame in the owning emulator, so the PTY loop suppresses
        // wakeups mid-frame and ticks the deadline flush. An empty feed
        // (the tick) reaches the emulator through the feed callback above.
        let sync_core = session_core.clone();
        let sync_buffer_len: dragent_pty::SyncBufferLenCallback =
            Box::new(move || sync_core.lock().sync_buffered_len());
        let listener_for_wakeup = event_listener.clone();
        let on_wakeup: dragent_pty::WakeupCallback =
            Box::new(move || listener_for_wakeup.send_wakeup());

        let (manager, pty_rx) = match backend {
            // Shared-session mirror: no local shell. Output is fed via
            // feed_remote_output; input forwards to the host through `sink`. A
            // never-firing channel stands in for the PTY lifecycle receiver.
            TerminalBackend::Remote { sink } => {
                let (_tx, rx) = async_channel::unbounded::<dragent_pty::PtyEvent>();
                (TerminalManager::remote(sink), rx)
            }
            // Host-owned tab: no local shell either. Same feed path as a
            // mirror, but the view keeps LOCAL layout/input behavior
            // (`is_remote` false) and input/resize route to the daemon's
            // PTY through the binding slot.
            TerminalBackend::Host { binding } => {
                let (_tx, rx) = async_channel::unbounded::<dragent_pty::PtyEvent>();
                (TerminalManager::host(binding), rx)
            }
            // Web viewer: there is no local PTY. A no-op input sink + never-firing
            // lifecycle channel stand in so the terminal still renders (output
            // arrives via the session mirror). Must come before the native spawn
            // path — on wasm the fallback's `std::env::temp_dir()` panics ("no
            // filesystem") and the PTY `.expect()` would abort the whole module.
            #[cfg(all(target_family = "wasm", any(test, feature = "performance-harness")))]
            TerminalBackend::Local { .. } => {
                let (_tx, rx) = async_channel::unbounded::<dragent_pty::PtyEvent>();
                let noop_sink: crate::terminal::manager::pty_writer::RemoteInputSink =
                    std::sync::Arc::new(|_: &[u8]| {});
                (TerminalManager::remote(noop_sink), rx)
            }
            #[cfg(all(
                not(target_family = "wasm"),
                any(test, feature = "performance-harness")
            ))]
            TerminalBackend::Local { .. } => {
                TerminalManager::spawn_with_env(
                    shell.clone(),
                    &cwd,
                    local_env.clone(),
                    feed,
                    sync_buffer_len,
                    on_wakeup,
                )
                .unwrap_or_else(|e| {
                    log::error!("Failed to spawn shell: {e:?}");
                    model.update(ctx, |m, mctx| {
                        m.set_link_status(ShellLinkStatus::Error, mctx);
                    });
                    let empty_feed: dragent_pty::FeedCallback =
                        Box::new(|_| dragent_pty::PtyFeedStats { bytes_processed: 0 });
                    let sync_len: dragent_pty::SyncBufferLenCallback = Box::new(|| None);
                    let noop_wakeup: dragent_pty::WakeupCallback = Box::new(|| {});
                    // Fall back only on the directory (the likely
                    // cause): same shell, same creation env.
                    TerminalManager::spawn_with_env(
                        shell,
                        std::env::temp_dir(),
                        local_env,
                        empty_feed,
                        sync_len,
                        noop_wakeup,
                    )
                    .expect("fallback PTY spawn")
                })
            }
        };
        // E2E automation (env-gated, first session only): drives this session
        // through the real PTY + hooks + session core. See app/src/automation.rs.
        // Local shells only: mirrors and host-owned tabs have no local PTY.
        if drive_automation {
            crate::automation::maybe_start(session_core.clone(), manager.writer().clone());
        }
        let command_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                &crate::i18n::translate(crate::terminal::ids::INPUT_RUN_COMMAND, "Run a command"),
                mono_family,
                crate::theme::text_size(INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::TerminalCommand,
                editor_ctx.focus_handle(),
            )
        });
        let chat_shown_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let chat_shown_for_input = chat_shown_flag.clone();
        let rich_input_editor = ctx.add_typed_action_view(|editor_ctx| {
            // The rich input is an AI-tool prompt (Claude Code, cursor-agent, …),
            // never a shell command — so it suppresses shell syntax highlighting.
            // It uses the ACTIVE theme's colors so the text follows light/dark:
            // dark text on a light (image) background, light text on a dark one.
            let mut editor = InputEditor::new(
                crate::i18n::translate_static("terminal.input.prompt-or-shell", "Enter your prompt, or ! to run a shell command..."),
                mono_family,
                crate::theme::text_size(INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::TerminalCommand,
                editor_ctx.focus_handle(),
            )
            .into_prompt();
            editor.set_suppress_command_highlight(true);
            // `@` (files) and `/` (commands, skills) open the chat's own
            // menus, only while the tab shows the chat.
            editor.set_mention_sources(true);
            editor.set_slash_menu(true);
            editor.set_chat_shown_flag(chat_shown_for_input);
            editor.enable_native_slash_commands();
            editor
        });
        let feedback_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                crate::i18n::translate_static("terminal.input.feedback", "Provide feedback to agent..."),
                mono_family,
                crate::theme::text_size(INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "agent-approval-feedback".to_string(),
                },
                editor_ctx.focus_handle(),
            )
            .into_prompt()
        });
        let question_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                crate::i18n::translate_static("terminal.input.type-answer", "Type your own answer…"),
                mono_family,
                crate::theme::text_size(INPUT_FONT_SIZE),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "agent-question-answer".to_string(),
                },
                editor_ctx.focus_handle(),
            )
            .into_prompt()
        });
        let agent_box = super::agent_box::new_box(theme, mono_family, ctx);
        let block_filter_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                crate::i18n::translate_static("terminal.input.filter-output", "Filter output…"),
                mono_family,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                // Plain single-line: emits `Changed` so the filter query syncs
                // live, and propagates Enter/Escape to the pane (Search mode does
                // neither, which is why the query never reached the filter).
                InputMode::Plain {
                    key: "block_filter".to_string(),
                },
                editor_ctx.focus_handle(),
            )
        });
        let branch_diff_commit_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                crate::i18n::translate_static("terminal.input.commit-message", "Commit message…"),
                mono_family,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.sub_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "branch_diff_commit_msg".to_string(),
                    max_height: 80,
                },
                editor_ctx.focus_handle(),
            )
        });
        // Plain (not Search) so Enter propagates to the pane handler, which is
        // how "type a name, press Enter" creates the branch.
        let new_branch_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                crate::i18n::translate_static("terminal.input.new-branch", "New branch name…"),
                mono_family,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "new_branch_name".to_string(),
                },
                editor_ctx.focus_handle(),
            )
        });
        let model_search_editor = ctx.add_typed_action_view(|editor_ctx| {
            InputEditor::new(
                crate::i18n::translate_static("terminal.input.search-models", "Search models…"),
                mono_family,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "model_search".to_string(),
                },
                editor_ctx.focus_handle(),
            )
        });
        let git_repo_status =
            ctx.add_model(|mctx| crate::git_status::GitRepoStatusModel::new(cwd.clone(), mctx));
        let path_picker = ctx.add_model(PathPicker::new);
        let project_root =
            crate::agent::project_context::ProjectContext::build(&cwd, None, "").project_root;
        let allowed_roots =
            crate::agent::permissions::AllowedRoots::for_session(&cwd, project_root.as_deref());
        let agent_controller = {
            let api = crate::agent::default_agent_api();
            let cwd_for_ctrl = cwd.clone();
            ctx.add_model(move |ctx| {
                let mut ctrl = crate::agent::AgentController::with_allowed_roots(
                    api,
                    allowed_roots.clone(),
                    cwd_for_ctrl,
                );
                ctrl.start_background_watcher(ctx);
                ctrl
            })
        };
        let allowed_roots_sh =
            crate::agent::permissions::AllowedRoots::for_session(&cwd, project_root.as_deref());
        let self_heal_store = {
            let api = crate::agent::default_agent_api();
            ctx.add_model(|_| {
                crate::agent::self_heal::SelfHealStore::with_allowed_roots(api, allowed_roots_sh)
            })
        };
        let editor_settings = (*EditorSettings::global()).clone();
        let vim_enabled = editor_settings.vim_mode_enabled;
        let autodetect_enabled = editor_settings.input_autodetection_enabled;

        model.update(ctx, |m, mctx| {
            m.set_link_status(ShellLinkStatus::Running, mctx);
        });
        manager
            .writer()
            .set_terminal_colors(terminal_colors(&theme));

        ctx.subscribe_to_model(&model, move |view, _, event, ctx| {
            if let TerminalEvent::PtyWrite(bytes) = event {
                // A shared-session mirror re-parses the HOST's output, and its
                // emulator auto-generates replies to queries in that stream
                // (cursor-position/device-attribute/mouse reports). On a local
                // terminal those go back to the PTY, but on a mirror the writer is
                // a remote sink → they'd be forwarded to the HOST's shell as if
                // the viewer typed them (`zsh: command not found: 31`, …). Only the
                // host answers its own queries; the mirror must stay silent.
                if !view.is_remote {
                    view.manager.writer().write(bytes);
                }
            }
            view.on_model_event(event, ctx);
        });
        // Real-time git chips: a filesystem watcher on the repo pushes the
        // changed paths into this channel; each batch refreshes git status
        // scoped to those paths (no throttle — the watcher already
        // debounces, and scoped fetches stay cheap). Capacity absorbs
        // bursts; the model coalesces anything arriving mid-fetch.
        let (git_watch_tx, git_watch_rx) = async_channel::bounded::<Vec<PathBuf>>(16);
        ctx.spawn_stream_local(
            git_watch_rx,
            |view, paths: Vec<PathBuf>, ctx| {
                // A stopped watcher may already have queued a notification.
                // Hidden panes do not render Git state, so discard it instead
                // of starting duplicate Git subprocesses in background tabs.
                if !view.workspace_active {
                    return;
                }
                log::info!(
                    "[git-watch] file change → refreshing git status ({} paths)",
                    paths.len()
                );
                let cwd = view.model.read(ctx, |m, _| m.cwd().to_path_buf());
                ctx.update_model(&view.git_repo_status, |model, mctx| {
                    model.refresh_scoped(cwd, paths, mctx);
                });
            },
            |_, _| {},
        );

        // A phone taking or leaving a terminal changes this pane's cover.
        ctx.spawn_stream_local(
            crate::realtime::phone_control::subscribe(),
            |_view, _unit: (), ctx| ctx.notify(),
            |_, _| {},
        );

        // Running commands live outside the UI model, so their registry emits
        // an explicit per-pane wakeup. This makes the activity strip appear and
        // disappear immediately without relying on subsequent model/tool calls.
        let initial_pane_uuid = Uuid::new_v4();
        // A phone's prompts and answers for this pane's built-in agent.
        ctx.spawn_stream_local(
            crate::realtime::phone_agent::register(initial_pane_uuid),
            |view, command, ctx| view.handle_phone_agent_command(command, ctx),
            |_, _| {},
        );
        let (agent_activity_tx, agent_activity_rx) = async_channel::bounded::<()>(8);
        crate::agent::local_tools::register_activity_sender(initial_pane_uuid, agent_activity_tx);
        ctx.spawn_stream_local(
            agent_activity_rx,
            |view, _unit: (), ctx| {
                view.arm_agent_ticker(ctx);
                ctx.notify();
            },
            |_, _| {},
        );

        ctx.subscribe_to_model(&git_repo_status, |view, _, event, ctx| {
            use crate::git_status::GitRepoStatusEvent;
            // Keep branch_diff_staged in sync with the actual git index so that
            // files staged outside the app (or before the panel was opened) are
            // automatically reflected without requiring the user to re-stage them.
            if let GitRepoStatusEvent::Updated {
                status: Some(ref status),
                ..
            } = event
            {
                view.branch_diff_staged = status.staged_rel_paths.iter().cloned().collect();
            }
            ctx.notify();
        });
        // Repaint when account data (the model list for the input-bar model
        // picker) arrives — the fetch is kicked lazily when the picker opens.
        {
            use warpui::SingletonEntity;
            let account = crate::settings::AccountStore::handle(ctx);
            ctx.subscribe_to_model(&account, |_, _, _, ctx| {
                ctx.notify();
            });
        }
        ctx.subscribe_to_model(&agent_controller, |view, handle, event, ctx| {
            use crate::agent::AgentControllerEvent;
            view.arm_agent_ticker(ctx);
            view.notify_agent_moments(&handle, event, ctx);
            // New agent edits re-surface a dismissed Agent Changes card.
            let file_count = ctx.read_model(&handle, |c: &crate::agent::AgentController, _| {
                c.agent_modified_files.len()
            });
            if file_count != view.last_agent_file_count {
                if file_count > view.last_agent_file_count {
                    view.git_diff_dismissed = false;
                }
                view.last_agent_file_count = file_count;
            }
            match event {
                AgentControllerEvent::BlocksChanged => {
                    view.phone_agent_changed(ctx);
                    view.rebuild_height_index(ctx);
                    ctx.notify();
                    view.follow_output_if_auto_scroll(ctx);
                    let block_count = ctx.read_model(
                        &handle,
                        |c: &crate::agent::AgentController, _| {
                            crate::agent::agent_share::agent_block_count(c.agent_blocks())
                        },
                    );
                    if block_count != view.last_shared_agent_block_count {
                        view.last_shared_agent_block_count = block_count;
                        view.broadcast_shared_agent_blocks(ctx);
                    } else {
                        view.broadcast_shared_agent_blocks_throttled(ctx);
                    }
                }
                AgentControllerEvent::ApprovalResolved { .. } => {
                    ctx.notify();
                }
                AgentControllerEvent::Error { message } => {
                    log::warn!("[agent] {message}");
                    ctx.notify();
                }
                AgentControllerEvent::BudgetUpdated { turns, input_tokens, output_tokens } => {
                    log::debug!(
                        "[agent] budget: {turns} turns, {input_tokens} in, {output_tokens} out tokens"
                    );
                    // Invalidate usage after every agent response so the account page stays current.
                    use warpui::SingletonEntity;
                    let account = crate::settings::AccountStore::handle(ctx);
                    ctx.update_model(&account, |store, mctx| store.fetch(mctx));
                    ctx.notify();
                }
                AgentControllerEvent::Agent(_) => {}
                // Embedded hosts consume this; the terminal already reacts to
                // BlocksChanged / BudgetUpdated for the same moment.
                AgentControllerEvent::TurnCompleted { .. }
                | AgentControllerEvent::ConsentRequested { .. }
                | AgentControllerEvent::QuestionOpened { .. }
                | AgentControllerEvent::QuestionAnswered { .. }
                | AgentControllerEvent::HostToolCall { .. } => {}
                AgentControllerEvent::RunCommandInTerminal {
                    task_id,
                    call_id,
                    command,
                    args_json,
                    allow_terminal_cwd_change,
                } => {
                    // Compatibility with older controller events: never lend
                    // the visible shell to an agent command.
                    let _ = (command, allow_terminal_cwd_change);
                    let task_id = task_id.clone();
                    let call_id = call_id.clone();
                    let args_json = args_json.clone();
                    let pane_uuid = view.pane_uuid;
                    crate::bg::detach(move || {
                        let (output, is_error) = crate::agent::local_tools::execute_with_call_id(
                            &call_id, "run_command", &args_json, pane_uuid,
                        );
                        if let Err(error) = crate::agent::pipeline::post_tool_result(
                            &task_id, &call_id, &output, is_error,
                        ) {
                            log::warn!("[agent-stream] post command result {call_id}: {error}");
                        }
                    });
                }

                AgentControllerEvent::SessionExpired => {
                    log::warn!("[agent] session expired — logging out");
                    use warpui::SingletonEntity;
                    let auth = crate::auth::AuthManager::handle(ctx);
                    ctx.update_model(&auth, |a: &mut crate::auth::AuthManager, auth_ctx| a.log_out(auth_ctx));
                    ctx.notify();
                }
            }
        });

        // Env-gated agent automation bridge (first pane only): lets the E2E
        // server submit agent queries, observe controller state, and resolve
        // approval prompts headlessly. No-op without DRAGENT_AUTOMATION_PORT.
        if let Some(bridge) = crate::automation::claim_agent_bridge() {
            let state_sink = bridge.state.clone();
            ctx.subscribe_to_model(&agent_controller, move |view, _, _event, ctx| {
                let snap = view.agent_controller.read(ctx, |c, _| {
                    serde_json::json!({
                        "streaming": c.is_streaming(),
                        "pending_approval": c
                            .frontmost_pending_approval()
                            .map(|u| u.to_string()),
                        "blocks": serde_json::to_value(c.agent_blocks())
                            .unwrap_or_default(),
                    })
                });
                if let Ok(mut guard) = state_sink.lock() {
                    *guard = snap;
                }
            });
            ctx.spawn_stream_local(
                bridge.query_rx,
                |view, query: String, ctx| {
                    log::info!("[automation] agent query: {query}");
                    view.submit_agent_query(query, ctx);
                },
                |_, _| {},
            );
            ctx.spawn_stream_local(
                bridge.sync_rx,
                |view, _unit: (), ctx| {
                    log::info!("[automation] sync_editor_settings requested");
                    view.sync_editor_settings(ctx);
                },
                |_, _| {},
            );
            // Named input-bar UI actions for E2E — drives the same handlers the
            // mouse does, so screenshots exercise the real render paths without
            // synthetic clicks (which race the user's own pointer).
            ctx.spawn_stream_local(
                bridge.ui_rx,
                |view, action: String, ctx| {
                    log::info!("[automation] ui action: {action}");
                    match action.as_str() {
                        "agent_input" => {
                            view.input_config.input_type = DetectedInputType::Agent;
                            view.input_config.is_locked = true;
                            view.sync_input_placeholder(ctx);
                            ctx.notify();
                        }
                        "toggle_mode_menu" => {
                            view.handle_action(&TerminalAction::ToggleModeMenu, ctx)
                        }
                        "toggle_model_menu" => {
                            view.handle_action(&TerminalAction::ToggleModelMenu, ctx)
                        }
                        "source_control" => ctx.dispatch_typed_action_deferred(
                            crate::workspace::WorkspaceAction::SetProjectSidebarTab {
                                tab: crate::workspace::project_sidebar::SidebarTab::SourceControl,
                            },
                        ),
                        "open_worktree_diff" => ctx.dispatch_typed_action_deferred(
                            crate::workspace::WorkspaceAction::OpenGitWorktreeDiff { repo: None },
                        ),
                        "toggle_document_terminal" => ctx.dispatch_typed_action_deferred(
                            crate::workspace::WorkspaceAction::ToggleDocumentTerminal,
                        ),
                        "layout_shape" => ctx.dispatch_typed_action_deferred(
                            crate::workspace::WorkspaceAction::SelectWorkspaceLayout(
                                dragent_workspace_model::BuiltInLayout::Shape,
                            ),
                        ),
                        "layout_coordinate" => ctx.dispatch_typed_action_deferred(
                            crate::workspace::WorkspaceAction::SelectWorkspaceLayout(
                                dragent_workspace_model::BuiltInLayout::Coordinate,
                            ),
                        ),
                        "layout_develop" => ctx.dispatch_typed_action_deferred(
                            crate::workspace::WorkspaceAction::SelectWorkspaceLayout(
                                dragent_workspace_model::BuiltInLayout::Develop,
                            ),
                        ),
                        other => {
                            if let Some(command) = other.strip_prefix("run:") {
                                view.submit_shell_command(command, ctx);
                            } else if let Some((id, option)) = other
                                .strip_prefix("pick:")
                                .and_then(|picked| picked.split_once(':'))
                            {
                                if let (Ok(action_id), Ok(option)) = (id.parse(), option.parse()) {
                                    view.handle_action(
                                        &TerminalAction::PickAgentQuestionOption { action_id, option },
                                        ctx,
                                    );
                                }
                            } else if let Some(words) = other.strip_prefix("reply:") {
                                view.ask_words(words.to_string(), ctx);
                            } else if let Some(at) = other.strip_prefix("click:") {
                                // Points from the window's top left.
                                let at = at.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                                if let Some((x, y)) = at {
                                    let window = ctx.window_id();
                                    ctx.click_soon(window, warpui::geometry::vector::vec2f(x, y));
                                }
                            } else if let Some(events) = super::driven::events(other) {
                                let window = ctx.window_id();
                                ctx.events_soon(window, events);
                            } else if let Some(act) = other.strip_prefix("card:") {
                                view.drive_suggestion(act, ctx);
                            } else if let Some(relative_path) = other.strip_prefix("open_working_diff:") {
                                ctx.dispatch_typed_action_deferred(
                                    crate::workspace::WorkspaceAction::OpenGitDiff {
                                        repo: None,
                                        rel_path: relative_path.to_string(),
                                        staged: false,
                                    },
                                );
                            } else {
                                log::warn!("[automation] unknown ui action: {other}");
                            }
                        }
                    }
                },
                |_, _| {},
            );
            ctx.spawn_stream_local(
                bridge.auto_fix_rx,
                |view, _unit: (), ctx| {
                    // Newest failed shell block → autonomous fix loop.
                    let target = view.model.read(ctx, |m, _| {
                        m.with_core(|core| {
                            core.blocks()
                                .blocks()
                                .iter()
                                .rev()
                                .find(|b| b.completion.as_ref().map(|c| c.failed).unwrap_or(false))
                                .map(|b| b.id)
                        })
                    });
                    if let Some(block_id) = target {
                        log::info!("[automation] auto_fix_last → block {block_id}");
                        view.handle_action(&TerminalAction::AutoFixBlock { block_id }, ctx);
                    } else {
                        log::warn!("[automation] auto_fix_last: no failed block found");
                    }
                },
                |_, _| {},
            );
            ctx.spawn_stream_local(
                bridge.resolve_rx,
                |view, approve: bool, ctx| {
                    let pending = view
                        .agent_controller
                        .read(ctx, |c, _| c.frontmost_pending_approval());
                    let Some(action_id) = pending else {
                        log::warn!("[automation] resolve_approval with nothing pending");
                        return;
                    };
                    log::info!("[automation] resolving approval {action_id} approve={approve}");
                    ctx.update_model(&view.agent_controller, move |c, mctx| {
                        c.resolve_streaming_approval(action_id, approve, None, mctx);
                    });
                },
                |_, _| {},
            );
        }

        ctx.subscribe_to_model(&self_heal_store, |view, _, event, ctx| {
            use crate::agent::self_heal::SelfHealEvent;
            use warpui::SingletonEntity;
            match event {
                SelfHealEvent::BlocksChanged => {
                    // Observability: log store state vs what the auto-fix
                    // gate will actually display.
                    let auto_fix = crate::settings::AppSettings::global()
                        .agent
                        .auto_fix_on_failure;
                    let states = view
                        .self_heal_store
                        .read(ctx, |store, _| store.all_states().clone());
                    for (bid, state) in &states {
                        let display = state.projected_for_display(
                            auto_fix,
                            view.auto_analyzed_blocks.contains(bid),
                            view.revealed_fix_blocks.contains(bid),
                        );
                        log::info!(
                            "[self-heal] block {bid}: store={} display={} (auto_fix={auto_fix})",
                            state.tag(),
                            display.tag(),
                        );
                    }
                    view.rebuild_height_index(ctx);
                    ctx.notify();
                }
                SelfHealEvent::Agent(agent_event) => {
                    log::info!("[self-heal] {:?}", agent_event);
                }
                SelfHealEvent::TokenRotated {
                    refresh_token,
                    access_token,
                    expires_in,
                } => {
                    let auth = crate::auth::AuthManager::handle(ctx);
                    let rt = refresh_token.clone();
                    let at = access_token.clone();
                    let exp = *expires_in;
                    ctx.update_model(&auth, move |a, _| {
                        a.update_refresh_token(rt);
                        a.cache_access_token(at, exp);
                    });
                }
            }
        });
        {
            use warpui::SingletonEntity;
            let session_manager = crate::realtime::manager::SessionManager::handle(ctx);
            ctx.subscribe_to_model(&session_manager, |view, _, event, ctx| {
                use crate::realtime::manager::SessionManagerEvent;
                // A new participant joined the shared session: replay this pane's
                // full current state so the late joiner isn't looking at a blank
                // terminal. No-op unless this pane is the one being shared.
                if matches!(event, SessionManagerEvent::ResyncViewers) {
                    view.resync_shared_state(ctx);
                }
            });
        }
        ctx.observe(&path_picker, |_this, _handle, ctx| ctx.notify());
        ctx.subscribe_to_view(&command_editor, |view, _, event, ctx| {
            view.on_command_editor_event(event, ctx);
        });
        ctx.subscribe_to_view(&rich_input_editor, |view, _, event, ctx| {
            view.on_rich_input_editor_event(event, ctx);
        });
        ctx.subscribe_to_view(&model_search_editor, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                view.model_search = text.to_string();
                ctx.notify();
            }
        });
        ctx.subscribe_to_view(&block_filter_editor, |view, _, event, ctx| {
            view.on_block_filter_editor_event(event, ctx);
        });
        if vim_enabled {
            ctx.update_view(&command_editor, |editor, ectx| {
                editor.set_vim_enabled(true, ectx);
            });
        }

        // While a foreground command runs the input bar is collapsed but can
        // still hold focus — this flag makes the editor propagate every key so
        // the pane forwards them to the PTY (raw-mode prompts need them).
        let command_input_passthrough =
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let flag = command_input_passthrough.clone();
            ctx.update_view(&command_editor, move |editor, _| {
                editor.set_passthrough_flag(flag);
            });
        }

        // Output wakeups, lifecycle, sizes and heights are polled on the main
        // thread: a background-polled stream waits for a free background
        // thread, and slow git work once held all of them, freezing every pane.
        ctx.spawn_stream_on_main_thread(
            event_listener.wakeup_receiver(),
            move |view, _, ctx| {
                view.handle_terminal_wakeup(ctx);
            },
            |_, _| {},
        );

        ctx.spawn_stream_on_main_thread(
            pty_rx,
            move |view, event, ctx| {
                view.on_pty_lifecycle_event(event, ctx);
            },
            |_, _| {},
        );

        let (resize_tx, resize_rx) = async_channel::unbounded::<Vector2F>();
        let pending_sizes = resize_rx.clone();
        ctx.spawn_stream_on_main_thread(
            resize_rx,
            move |view, mut size, ctx| {
                while let Ok(latest) = pending_sizes.try_recv() {
                    size = latest;
                }
                view.after_terminal_view_layout(size, ctx);
            },
            |_, _| {},
        );

        let (heights_tx, heights_rx) = async_channel::unbounded::<
            crate::terminal::render::block_list_element::MeasuredHeightChanges,
        >();
        ctx.spawn_stream_on_main_thread(
            heights_rx,
            move |view, changes, ctx| {
                view.sync_height_index_measured(changes, ctx);
                ctx.notify();
            },
            |_, _| {},
        );

        ctx.spawn(
            Timer::after(Duration::from_millis(0)),
            move |view, _, mut ctx| {
                if !view.leaves_focus {
                    view.focus_command_editor(&mut ctx);
                }
            },
        );

        let mut view = Self {
            launch_shell: preferred_shell,
            theme,
            mono_family,
            cell_metrics,
            model,
            manager,
            session_core,
            remote_feed_pending: Vec::new(),
            remote_feed_scheduled: false,
            is_remote,
            // A shared-session mirror starts view-only; the host grants control
            // explicitly. A local terminal is never read-only.
            remote_read_only: is_remote,
            links_open_in_system_browser: false,
            pending_shell_setup: None,
            leaves_focus: false,
            remote_ai_tool: None,
            remote_is_host_account: false,
            remote_rich_input_closed: false,
            remote_alt_h_scroll: ClippedScrollStateHandle::new(),
            alt_pan_drag: Arc::new(Mutex::new(None)),
            last_local_input_edit: Instant::now(),
            remote_dims: None,
            remote_requested_dims: None,
            resize_tx,
            heights_tx,
            pane_has_focus: false,
            shift_held: false,
            ctrl_held: false,
            alt_held: false,
            cmd_held: false,
            drag_selecting: false,
            alt_left_gesture: None,
            alt_press: None,
            last_mouse_pos: Vector2F::zero(),
            last_dims: None,
            last_alt_active: false,
            last_rich_input_active: false,
            last_agent_input_mode: false,
            block_scroll_state: ClippedScrollStateHandle::new(),
            agent_transcript_scroll: ClippedScrollStateHandle::new(),
            agent_transcript_follow: std::cell::Cell::new(true),
            agent_transcript_last_scroll: std::cell::Cell::new(0.0),
            block_scroll_pos: Arc::new(Mutex::new(ScrollPosition::follow_bottom())),
            block_scroll_handle: Arc::new(Mutex::new(Default::default())),
            block_height_index: BlockHeightIndex::new(),
            height_sync: crate::terminal::view::height_sync::HeightSyncState::new(),
            auto_scroll: true, // Default to parsing follow mode
            command_input_passthrough,
            command_editor,
            rich_input_editor,
            feedback_editor,
            question_editor,
            agent_box,
            agent_box_more: Default::default(),
            quote_bar: None,
            highlight_end: Default::default(),
            suggestion: None,
            needs_account: false,
            agent_did: Default::default(),
            suggestion_scroll: Default::default(),
            suggestion_turns: 0,
            suggestion_asked_at: None,
            suggestion_told: None,
            block_filter_editor,
            command_history: Vec::new(),
            rich_input_history_idx: None,
            command_history_idx: None,
            history_recall_prefix: None,
            previous_command: None,
            ended_command: None,
            shell_aliases: ShellAliases::load(),
            suggest_engine: SuggestEngine::new(),
            git_repo_status,
            current_running_command: None,
            unrecorded_commands: Vec::new(),
            rich_input_active: false,
            rich_input_proxy_chars: 0,
            pane_view_id: ctx.view_id(),
            window_id: ctx.window_id(),
            output_viewport_width_px: 760.0,
            output_viewport_height_px: 480.0,
            pane_height_px: 0.0,
            input_group_height_px: 75.0,
            entry_hint: None,
            link_hint: None,
            entry_mouse_states: RefCell::new(HashMap::new()),
            shimmer_states: RefCell::new(HashMap::new()),
            diagram_states: RefCell::new(HashMap::new()),
            pending_attachments: Vec::new(),
            chat_files: Vec::new(),
            context_links: Vec::new(),
            mention_link_kind: None,
            link_search_generation: 0,
            chat_shown_flag,
            chat_menu_offset: std::cell::Cell::new(0),
            chat_menu_scrolled: std::cell::Cell::new(false),
            chat_menu_pointer: std::cell::Cell::new(None),
            recent_chat_files: Vec::new(),
            side_shell: None,
            side_card_open: false,
            side_poll_armed: false,
            side_cmd_history: Vec::new(),
            side_card_height_px: 220.0,
            side_card_drag: warpui_core::elements::drag_resize_handle(),
            side_scroll: ClippedScrollStateHandle::new(),
            side_selectable: SelectionHandle::default(),
            side_follow_tail: true,
            side_activity_seen: 0,
            // In the past so the Stop button isn't shown until real output arrives.
            side_activity_at: web_time::Instant::now()
                .checked_sub(std::time::Duration::from_secs(60))
                .unwrap_or_else(web_time::Instant::now),
            voice_ui: Default::default(),
            voice_gen: 0,
            voice_spin: 0,
            voice_session: None,
            voice_fold: Default::default(),
            voice_pending_confirm: None,
            voice_rebase_pending: false,
            input_notice: None,
            host_notice_active: false,
            shell_starting_notice: false,
            host_error_notice: None,
            host_recovery_actions: Vec::new(),
            host_wait: None,
            host_restart_command: None,
            agent_show: Default::default(),
            diagram_viewer: None,
            diagram_viewer_zoom: 1.0,
            diagram_horizontal_scroll: ClippedScrollStateHandle::new(),
            diagram_drag_last: Arc::new(Mutex::new(None)),
            block_selectable_handle: SelectionHandle::default(),
            block_selected_text: Arc::new(RwLock::new(None)),
            path_picker,
            history_search: HistorySearchState::default(),
            cmd_hist_open: false,
            cmd_hist_items: Vec::new(),
            cmd_hist_selected: 0,
            cmd_hist_saved: String::new(),
            cmd_hist_previous_input_config: None,
            cmd_hist_rich: false,
            cmd_hist_height_px: 240.0,
            cmd_hist_drag: warpui_core::elements::drag_resize_handle(),
            editor_settings,
            workflow_store: WorkflowStore::load(),
            workflow_search: WorkflowSearchState::default(),
            workflow_session: None,
            workflow_scroll_state: ClippedScrollStateHandle::new(),
            completion_scroll_state: ClippedScrollStateHandle::new(),
            dir_sort: DirSort::default(),
            dir_view: DirView::default(),
            pane_uuid: initial_pane_uuid,
            event_listener,
            sticky_header: None,
            sticky_headers_enabled: true,
            docked_backdrop_enabled: false,
            open_block_menu: None,
            block_menu_anchor: None,
            copy_confirmation: Default::default(),
            copied_toast: Default::default(),
            open_link_menu: None,
            link_menu_anchor: None,
            hovered_link: None,
            alt_hovered_link: None,
            dir_hover: Default::default(),
            open_checkpoint_preview: None,
            block_filter: None,
            block_filter_match_index: 0,
            sticky_push_offset: 0.0,
            measured_block_heights: Arc::new(Mutex::new(HashMap::new())),
            measured_agent_block_heights: Arc::new(Mutex::new(HashMap::new())),
            glyph_cache: Arc::new(Mutex::new(CellGlyphCache::new())),
            block_text_cache: Arc::new(Mutex::new(Default::default())),
            live_prompt_height_px: 0.0,
            input_config: InputConfig::for_tab_kind(TabSessionKind::Shell, autodetect_enabled),
            chat_mode: crate::agent::chat_mode::ChatMode::default(),
            mode_menu_open: false,
            model_menu_open: false,
            effort_menu_open: false,
            agent_model_override: None,
            slash_palette_selected: 0,
            slash_scroll_state: ClippedScrollStateHandle::new(),
            slash_menu_offset: std::cell::Cell::new(0),
            history_panel_open: false,
            chat_open: std::collections::HashSet::new(),
            cli_chat_on: false,
            cli_chat: None,
            cli_chat_generation: 0,
            cli_chat_sent: None,
            cli_chat_sent_ms: 0,
            acp_chat: None,
            chat_window: super::terminal_cli_chat::CHAT_WINDOW,
            cli_chat_model_pick: None,
            cli_chat_access_pick: None,
            chat_relaunch: None,
            cli_ask: None,
            cli_chat_seen: std::cell::Cell::new(None),
            cli_launch_options: std::cell::RefCell::new(None),
            cli_chat_effort_pick: None,
            effort_drag: None,
            effort_drag_moves: 0,
            conversation_summaries: Vec::new(),
            tab_session_kind: TabSessionKind::Shell,
            // Bound at launch (rail, composer, agent tab) or on restore;
            // plain shells keep `None` and fall back to detection.
            agent_id: None,
            classify_generation: 0,
            last_submit_was_agent: false,
            automation_submit: false,
            agent_turn_busy: false,
            automation_service_writes: false,
            agent_api: crate::agent::default_agent_api(),
            agent_controller,
            self_heal_store,
            auto_analyzed_blocks: std::collections::HashSet::new(),
            revealed_fix_blocks: std::collections::HashSet::new(),
            agent_ticker_armed: false,
            pending_confirm: None,
            showing_close_confirm: false,
            git_watch_tx,
            git_watch_cwd: None,
            git_watch_stop: None,
            agent_roots_sync_generation: 0,
            agent_roots_sync_key: None,
            alt_cursor_blink_on: true,
            alt_blink_timer_armed: false,
            attached_blocks: Vec::new(),
            last_height_rebuild_at: None,
            output_rebuild_pending: false,
            workspace_active: true,
            pending_agent_run_command: None,
            git_diff_dismissed: false,
            last_agent_file_count: 0,
            last_shared_agent_block_count: 0,
            phone_agent_published_at: None,
            phone_agent_timer: false,
            branch_diff_expanded: false,
            branch_diff_staged: std::collections::HashSet::new(),
            branch_diff_scroll: ClippedScrollStateHandle::new(),
            checkpoint_preview_scroll: ClippedScrollStateHandle::new(),
            branch_diff_commit_editor,
            branch_diff_op: BranchDiffOp::None,
            error_toast: None,
            branch_diff_error_scroll: ClippedScrollStateHandle::new(),
            commit_error_copied: false,
            branch_menu_open: false,
            branch_list: None,
            new_branch_editor,
            folder_menu_open: false,
            folder_list: None,
            branch_scroll: ClippedScrollStateHandle::new(),
            folder_scroll: ClippedScrollStateHandle::new(),
            model_search_editor,
            model_search: String::new(),
            model_scroll: ClippedScrollStateHandle::new(),
        };
        crate::terminal::output_activity::register(
            view.pane_uuid,
            std::sync::Arc::downgrade(&view.session_core),
        );
        view.listen_to_blocks(ctx);
        view.rebuild_height_index(ctx);
        view
    }
}
