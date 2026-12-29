//! `Entity`/`View` impls for `TerminalView` (split from `terminal_view`).

#[cfg(target_family = "wasm")]
use crate::channel_ext::SendBlockingCompat;
use crate::process_ext::NoWindow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

use parking_lot::{FairMutex, RwLock};
use uuid::Uuid;

use crate::icons::ICON_SIZE_SM;
use async_channel::Sender;
use dragent_pty::{resolve_shell, PtyEvent, SessionPlatform};
use dragent_resource_policy::{ActivityLevel, MemoryPressure, ResourceBudget};
use dragent_shell_hooks::ShellKind;
use dragent_terminal::{MouseButton, MouseEventKind, TermMode};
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

use super::terminal_helpers::*;
use super::terminal_side_shell::*;
use crate::agent::input_classifier::{
    heuristic::HeuristicInputClassifier, ClassifyContext, InputClassifier,
};
use crate::agent::{DetectedInputType, InputConfig, TabSessionKind};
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

use super::paint_index::BlockListPlacement;
use super::terminal_view::*;
use crate::terminal::view::actions::TerminalAction;

impl Entity for TerminalView {
    type Event = ();
}

impl View for TerminalView {
    fn ui_name() -> &'static str {
        "TerminalView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let conversation = self.uses_agent_transcript();
        let alt_active = self.model.read(app, |m, _| m.alt_screen_active());
        // A terminal agent shown as a chat keeps its input panel: same path.
        if (alt_active || self.showing_cli_chat(app)) && !conversation {
            // Alt-screen (vim, a TUI, an AI CLI) still needs the close-confirm
            // modal overlaid — otherwise quitting the app while a process runs
            // here silently returns Cancel with no visible modal, and the only
            // way out is closing the tab. Overlay it on top of the full-screen
            // grid, same as the normal path.
            let alt = self.render_docked_backdrop(self.render_alt_screen_full(app));
            let alt = self.overlay_phone_control(alt);
            return self.overlay_confirm_modals(alt, self.theme);
        }

        // Mouse forwarding is also a person-level choice: with it off the
        // block list keeps local selection and scrolling even when the app
        // asked for the mouse.
        let mouse_passthrough = !conversation
            && self.editor_settings.terminal.mouse_reporting_enabled
            && self.model.read(app, |m, _| m.terminal_mouse_active());
        let theme = self.theme;
        let input_position = self.effective_input_position();
        let inverted = input_position.is_pinned_to_top();
        // Start-at-top rendered output height, carried out of the scroll
        // area build for the column assembly below.
        let mut start_at_top_output_h = 0.0f32;
        let scroll_area = if conversation {
            self.render_agent_transcript(app)
        } else {
            // Start-at-top sizes its output from the pane-minus-input
            // measurement (its own rect shrinks with the content); the
            // other modes' output rect is the available height itself.
            let viewport_h = if input_position.is_start_at_top() {
                let available = self.waterfall_available_height_cached();
                // Keep the standing field honest for scroll math and the
                // PTY row computation, which key off it.
                available
            } else {
                self.output_viewport_height_px.max(1.0)
            };

            // Where the list sits, worked out once the text to draw is held.
            let place = |index: &BlockHeightIndex| {
                // Compute which entries are visible given the current logical scroll position.
                let viewport_state = match input_position {
                    crate::console::editor_settings::TerminalInputPosition::PinToTop => {
                        ViewportState::compute_inverted(
                            index,
                            *self.block_scroll_pos.lock().unwrap(),
                            viewport_h,
                        )
                    }
                    crate::console::editor_settings::TerminalInputPosition::StartAtTop => {
                        ViewportState::compute_waterfall(
                            index,
                            *self.block_scroll_pos.lock().unwrap(),
                            viewport_h,
                        )
                    }
                    crate::console::editor_settings::TerminalInputPosition::PinToBottom => {
                        ViewportState::compute(
                            index,
                            *self.block_scroll_pos.lock().unwrap(),
                            viewport_h,
                        )
                    }
                };
                // Height the block-list element paints against: the exact
                // rendered content height in start-at-top (so short content
                // top-aligns and the input sits under it), the available
                // height otherwise. Floored at 1px so an empty pane still
                // reports a layout size to the resize channel.
                let element_viewport_h = if input_position.is_start_at_top() {
                    crate::terminal::view::terminal_input_position::waterfall_output_height_px(
                        viewport_state.visible_content_height_px,
                        viewport_h,
                    )
                    .max(1.0)
                } else {
                    viewport_h
                };
                let partial_first_px = if is_block_list_virtualization_enabled() {
                    viewport_state
                        .visible_entries
                        .first()
                        .map(|e| e.partial_offset_px)
                        .unwrap_or(0.0)
                } else {
                    viewport_state.scroll_offset_px
                };
                BlockListPlacement {
                    viewport: viewport_state,
                    first_entry_offset_px: partial_first_px,
                    element_height_px: element_viewport_h,
                    total_height_px: index.total_height_px(),
                }
            };

            let build_t0 = std::env::var_os("DRAGENT_LOG_PTY")
                .is_some()
                .then(web_time::Instant::now);
            let (inner_child, use_block_list, placement) =
                self.build_block_list_child(place, inverted, app);
            let element_viewport_h = placement.element_height_px;
            let partial_first_px = placement.first_entry_offset_px;
            start_at_top_output_h = element_viewport_h;
            // Scrollable range = content + a bottom gap, so the last block can always
            // be scrolled clear of the input bar instead of ending flush against it.
            let total_height_px = placement.total_height_px + BLOCK_LIST_BOTTOM_GAP_PX;
            if let Some(t0) = build_t0 {
                // This build runs under the shared core lock (model.read → with_core),
                // so its duration is how long each render blocks the PTY reader.
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                if ms > 3.0 {
                    log::info!(
                        "[render] block-list build held core lock {:.1}ms (visible_entries={})",
                        ms,
                        placement.viewport.visible_entries.len(),
                    );
                }
            }

            let pane_view_id = self.pane_view_id;
            let block_selected_text = self.block_selected_text.clone();
            let highlight_end = self.highlight_end.clone();
            let on_block_selection = move |args: SelectionUpdateArgs,
                                           ctx: &mut warpui::EventContext,
                                           _app: &AppContext| {
                *block_selected_text.write() = args.selection.clone();
                if args.selection.as_ref().is_some_and(|t| !t.is_empty()) {
                    ctx.dispatch_typed_action_for(
                        pane_view_id,
                        TerminalAction::ClearInputEditorSelection,
                    );
                    if let Some(text) = args.selection {
                        ctx.dispatch_typed_action_for(
                            pane_view_id,
                            TerminalAction::CopyHighlighted { text },
                        );
                    }
                }
            };

            // Phase 1.5 block-list path: Scrollable → BlockListScrollAdapter → SelectableArea → visible Flex.
            // Bootstrap/grid path: legacy ClippedScrollable (unchanged).
            let scrollable: Box<dyn Element> = if use_block_list {
                let pressed = self.agent_show.pressed.clone();
                let selectable_output = SelectableArea::new(
                    self.block_selectable_handle.clone(),
                    on_block_selection,
                    inner_child,
                )
                .on_selection_updated(move |event_ctx, _app, cursor_pos| {
                    super::agent_show::dragged_to(&pressed, cursor_pos);
                    highlight_end.set(cursor_pos);
                    event_ctx.dispatch_typed_action(TerminalAction::DragSelectScrollCheck {
                        cursor_y: cursor_pos.y(),
                    });
                })
                .finish();

                // While the content fits there is no scroll range: letting the
                // wheel engage would flip the position out of follow-bottom for
                // zero visible movement, and the next output would grow below a
                // frozen window instead of being followed (start-at-top sizes
                // its output to the content, which makes this reachable there
                // on every empty pane; pin-to-top is the same when short).
                // With no range, the wheel is left to the pane.
                let wheel_has_range = crate::terminal::viewport::has_scroll_range(
                    placement.total_height_px,
                    viewport_h,
                );
                // Nor is there a bar to show then: the room below the last
                // block is only for what has to be scrolled.
                let scrolled_height_px = if wheel_has_range { total_height_px } else { element_viewport_h };
                let adapter = BlockListScrollAdapter::new(
                    selectable_output,
                    self.block_scroll_pos.clone(),
                    scrolled_height_px,
                    partial_first_px,
                    !mouse_passthrough && wheel_has_range,
                    inverted,
                );
                // Overlaid scrollbar: a non-overlaid one SHRINKS the child's
                // constraint by the scrollbar width plus its padding, so block
                // separators and output stopped a few px short of the window edge
                // and left a permanent gutter — even with nothing to scroll. Float
                // it over the content instead so the output spans the full width.
                Scrollable::vertical(
                    self.block_scroll_handle.clone(),
                    adapter.finish_scrollable(),
                    ScrollbarWidth::Auto,
                    theme.disabled_text().into(),
                    theme.main_text().into(),
                    theme.content_background().into(),
                )
                .with_overlayed_scrollbar()
                .finish()
            } else {
                // Bootstrap / no-integration mode: keep old ClippedScrollable.
                let pressed = self.agent_show.pressed.clone();
                let selectable_output = SelectableArea::new(
                    self.block_selectable_handle.clone(),
                    on_block_selection,
                    inner_child,
                )
                .on_selection_updated(move |event_ctx, _app, cursor_pos| {
                    super::agent_show::dragged_to(&pressed, cursor_pos);
                    highlight_end.set(cursor_pos);
                    event_ctx.dispatch_typed_action(TerminalAction::DragSelectScrollCheck {
                        cursor_y: cursor_pos.y(),
                    });
                })
                .finish();
                // Pin-to-top anchors bootstrap content at the top under the
                // input; the other modes keep the follow-bottom alignment.
                let aligned_output = if !inverted && self.auto_scroll {
                    Align::new(selectable_output).bottom_left().finish()
                } else {
                    Align::new(selectable_output).top_left().finish()
                };
                let scroll_content = ConstrainedBox::new(aligned_output)
                    .with_min_height(element_viewport_h)
                    .finish();
                ClippedScrollable::vertical(
                    self.block_scroll_state.clone(),
                    scroll_content,
                    ScrollbarWidth::Auto,
                    theme.disabled_text().into(),
                    theme.main_text().into(),
                    theme.content_background().into(),
                )
                .with_overlayed_scrollbar()
                .finish()
            };

            // Overlay a sticky block header when the user has scrolled past a block's top.
            // A borrowed main-terminal pane can also be rendered in the editor's
            // dock. Keep sticky headers enabled for the main terminal, but never
            // paint them in the docked presentation.
            // No sticky header in pin-to-top: its scan is chronological,
            // and the newest block already sits at the visual top.
            let scroll_area: Box<dyn Element> =
                if self.sticky_headers_enabled && !self.docked_backdrop_enabled && !inverted {
                    // With no room under it, it would cover the agent's card.
                    let pinned = self.sticky_header.as_ref();
                    if let Some(info) = pinned.filter(|_| self.output_viewport_height_px > BLOCK_HEADER_HEIGHT) {
                        let render_ctx = self.block_render_context(app);
                        let sticky_el = build_sticky_block_header(info, &render_ctx);
                        let sticky_content = if let Some((filter_id, filter)) = self
                            .block_filter
                            .as_ref()
                            .filter(|(filter_id, _)| *filter_id == info.id)
                        {
                            let theme_for_filter = self.theme;
                            let match_count = self.model.read(app, |m, _| {
                                m.with_core(|core| {
                                    core.blocks()
                                        .blocks()
                                        .iter()
                                        .find(|block| block.id == *filter_id)
                                        .map(|block| {
                                            count_block_matches(block, filter, &theme_for_filter)
                                        })
                                        .unwrap_or(0)
                                })
                            });
                            let filter_bar =
                                crate::terminal::render::block_list_element::build_block_filter_bar(
                                    *filter_id,
                                    &self.block_filter_editor,
                                    filter.is_empty(),
                                    filter.use_regex,
                                    filter.regex_error,
                                    match_count,
                                    &render_ctx,
                                );
                            let filter_box = Container::new(filter_bar)
                                .with_padding_left(10.0)
                                .with_padding_right(13.0)
                                .with_padding_bottom(8.0)
                                .with_border(
                                    Border::left(3.0)
                                        .with_border_color(warpui::color::ColorU::new(0, 0, 0, 0)),
                                )
                                .finish();
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .with_child(sticky_el)
                                .with_child(filter_box)
                                .finish()
                        } else {
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .with_child(sticky_el)
                                .finish()
                        };
                        let offset = OffsetPositioning::offset_from_parent(
                            warpui::geometry::vector::vec2f(0.0, -self.sticky_push_offset),
                            // ParentBySize clamps the overlay to the parent's width so it
                            // does not bleed into the right sidebar.
                            ParentOffsetBounds::ParentBySize,
                            ParentAnchor::TopLeft,
                            ChildAnchor::TopLeft,
                        );
                        Box::new(
                            Stack::new()
                                .with_child(scrollable)
                                .with_positioned_child(sticky_content, offset),
                        )
                    } else {
                        scrollable
                    }
                } else {
                    scrollable
                };

            scroll_area
        };

        // Overlay the per-block options dropdown when open (the filter bar renders
        // inline inside the block header).
        let scroll_area = self.wrap_block_menu_overlay(scroll_area, app);
        // Overlay the link action menu ("Open in Editor" / "Reveal in
        // Finder", etc.) when a detected link/path was clicked.
        let scroll_area = self.wrap_link_menu_overlay(scroll_area, app);
        // Overlay the checkpoint restore preview popover when open.
        let scroll_area = self.wrap_checkpoint_preview_overlay(scroll_area, app);

        let block_id = format!("terminal_block_viewport_{}", self.pane_uuid);
        let scroll_viewport = SavePosition::new(
            Container::new(scroll_area)
                .with_background_color(theme.pane_surface())
                .finish(),
            &block_id,
        )
        .finish();
        // Right-click anywhere in the block output area applies the
        // right-click behaviour: the block's options menu at the click point
        // (the default; works even while a block is still running, unlike the
        // header's "⋯" button), paste, or copy-or-paste.
        let scroll_viewport = {
            let tag = block_id.clone();
            EventHandler::new(scroll_viewport)
                .on_right_mouse_down(move |event_ctx, _app, position| {
                    if conversation {
                        return DispatchEventResult::PropagateToParent;
                    }
                    if let Some(rect) = event_ctx.element_position_by_id(&tag) {
                        let local = position - rect.origin();
                        event_ctx.dispatch_typed_action(TerminalAction::RightClickBlock {
                            local_x: local.x(),
                            local_y: local.y(),
                        });
                    }
                    DispatchEventResult::StopPropagation
                })
                .finish()
        };
        let wrapped = self.wrap_terminal_input(scroll_viewport, false, mouse_passthrough);
        let terminal_area = TerminalSizeElement::new(self.resize_tx.clone(), wrapped).finish();

        let output_id = format!("terminal_output_viewport_{}", self.pane_uuid);
        // FocusOutput only fires when NO child handles the click (no with_always_handle here),
        // so clicks on embedded editors (e.g. feedback editor in approval blocks) keep their focus.
        let terminal_with_focus = EventHandler::new(
            Container::new(SavePosition::new(terminal_area, &output_id).finish())
                .with_background_color(theme.pane_surface())
                .finish(),
        )
        .on_left_mouse_down(|event_ctx, _app, _position| {
            event_ctx.dispatch_typed_action(TerminalAction::FocusOutput);
            DispatchEventResult::PropagateToParent
        })
        .finish();
        // Scroll and mouse-up always fire regardless of whether a child handled the event.
        let output_area = EventHandler::new(terminal_with_focus)
            .on_left_mouse_up(|event_ctx, _app, _position| {
                event_ctx.dispatch_typed_action(TerminalAction::ClearBlockHints);
                event_ctx.dispatch_typed_action(TerminalAction::UserScrollInteraction);
                DispatchEventResult::PropagateToParent
            })
            .on_scroll_wheel(
                move |event_ctx, _app, _position, delta, _precise, _modifiers| {
                    if !conversation && !mouse_passthrough && delta.y().abs() > f32::EPSILON {
                        event_ctx.dispatch_typed_action(TerminalAction::BlockScroll {
                            delta_y: delta.y(),
                        });
                    }
                    DispatchEventResult::StopPropagation
                },
            )
            .with_always_handle()
            .finish();

        let mut pane_col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max);
        // The history popover FLOATS over the bottom of the output area rather
        // than sitting in the column beside it. As a column sibling it consumed
        // real layout space, so the `Expanded` output above had to shrink and the
        // terminal content visibly slid up while the popover was being resized.
        // Stacked here it still lands directly on top of the input bar (the
        // output area ends exactly where the input begins), but growing it now
        // covers output instead of displacing it.
        //
        // The stack is inside `Expanded`, so its height is BOUNDED — unlike the
        // `MainAxisSize::Min` column the band used to live in, where an infinite
        // height constraint made a background Image resolve to an invalid rect.
        // A bottom-anchored Flex (spacer + band) is used rather than `Align`,
        // which re-anchors its child's layout each frame.
        // The rich `!` popover renders in the AI-tool alt-screen path instead.
        // Start-at-top: with little output above the input, the popover
        // would spill over the input, so it hangs below it instead.
        let hist_below = !self.cmd_hist_rich
            && self.cmd_hist_open
            && input_position.is_start_at_top()
            && crate::terminal::view::terminal_input_position::history_popover_opens_below(
                input_position,
                start_at_top_output_h,
                (self.waterfall_available_height_cached() - start_at_top_output_h).max(0.0),
                self.cmd_hist_band_height_px(),
            );
        let mut hist_popover_below = None;
        let hist_popover = if self.cmd_hist_rich {
            None
        } else if hist_below {
            hist_popover_below = self.render_cmd_history_popover_placed(true);
            None
        } else {
            self.render_cmd_history_popover_placed(inverted)
        };
        let output_area: Box<dyn Element> = match hist_popover {
            Some(cmd_hist) => {
                // Anchored to the input end of the output area: the bottom
                // normally, the top in pin-to-top (input sits above the
                // output there).
                let pinned_to_bottom = if inverted {
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_child(cmd_hist)
                        .with_child(Box::new(Expanded::new(
                            1.0,
                            warpui::elements::Empty::new().finish(),
                        )))
                        .finish()
                } else {
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_child(Box::new(Expanded::new(
                            1.0,
                            warpui::elements::Empty::new().finish(),
                        )))
                        .with_child(cmd_hist)
                        .finish()
                };
                Box::new(
                    Stack::new()
                        .with_child(output_area)
                        .with_child(pinned_to_bottom),
                )
            }
            None => output_area,
        };
        // Everything between the output and the pane edge travels as one
        // group — search overlays, status strips, then the input itself.
        // Where the group sits relative to the output is the
        // input-position setting, and grouping it gives start-at-top a
        // measured height to size its output area against.
        let mut input_group_children: Vec<Box<dyn Element>> = Vec::new();
        if let Some(history_overlay) = self.render_history_search_overlay(app) {
            input_group_children.push(history_overlay);
        }
        if let Some(workflow_overlay) = self.render_workflow_search_overlay(app) {
            input_group_children.push(workflow_overlay);
        }
        if let Some(path_overlay) = self.render_path_picker_overlay(app) {
            input_group_children.push(path_overlay);
        }

        let active_ai = self.active_ai_tool(app);
        let non_altscreen_ai = match active_ai {
            Some(t) if !t.is_alt_screen() => Some(t),
            _ => None,
        };
        if let Some(diff_bar) = self.render_git_diff_bar(app) {
            input_group_children.push(diff_bar);
        }
        if let Some(branch_panel) = self.render_branch_diff_panel(app) {
            input_group_children.push(branch_panel);
        }
        if self.branch_menu_open {
            input_group_children.push(self.render_branch_menu_panel(app, &theme, self.mono_family));
        }
        if let Some(activity_strip) = self.render_agent_activity_strip() {
            input_group_children.push(activity_strip);
        }
        if let Some(heal_strip) = self.render_self_heal_strip(app) {
            input_group_children.push(heal_strip);
        }
        input_group_children.extend(self.render_account(app));
        if let Some(card) = self.render_suggestion(app) {
            input_group_children.push(SavePosition::new(card, super::terminal_tour::ASK_BOX).for_single_frame().finish());
        }
        // `!`-command output card, pinned directly above the AI input.
        if let Some(side_card) = self.render_side_command_card() {
            input_group_children.push(side_card);
        }

        // Pending attachments: a strip of thumbnails/chips sitting directly ON
        // TOP of the input (its own surface, like the agent activity strip) —
        // never inside the input box.
        // Dragent's own tab shows them in the tab on its input instead.
        if !self.pending_attachments.is_empty() && !self.is_builtin_agent_tab() {
            input_group_children.push(self.render_attachment_strip(&theme, self.mono_family));
        }

        if self.host_session_lost() {
            input_group_children.push(self.render_host_session_panel(&theme));
        } else if let Some(ai_tool) = non_altscreen_ai {
            let git_status = self.git_repo_status.read(app, |m, _| m.status.clone());
            let git_cwd = self.git_repo_status.read(app, |m, _| m.cwd.clone());
            let chrome = self.model.read(app, |m, _| {
                m.with_core(|core| sample_ai_chrome(core.active_emulator(), &theme))
            });
            let panel = ai_toolbar::render_ai_input_panel(
                &self.rich_input_editor,
                &theme,
                chrome,
                self.mono_family,
                git_status.as_ref(),
                Some(git_cwd.as_path()),
                self.rich_input_active,
                self.rich_input_proxy_chars > 0,
                self.voice_ui,
                self.voice_spin,
                self.input_notice.as_deref(),
                None,
                ai_tool,
                self.session_agent_image(theme.is_dark),
                &self.ai_panel_actions_with_view(app),
                self.chat_model_picker(app)
                    .map(|_| self.render_model_selector(app, &theme, self.mono_family)),
            );
            input_group_children.push(crate::voice::place(self.pane_view_id, panel));
        } else {
            input_group_children.push(self.render_command_input_box(app));
        }

        let mut input_group = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for child in input_group_children {
            input_group = input_group.with_child(child);
        }
        let input_group: Box<dyn Element> =
            SavePosition::new(input_group.finish(), &self.input_group_save_position_id()).finish();

        // Assemble output + input group per the input-position setting.
        // Pin-to-bottom is the historical column. Start-at-top caps the
        // output at its content height and floats the remaining pane
        // space below the group, so the input rides directly under the
        // last block until the content fills the pane. Pin-to-top puts
        // the group first and lets the output fill what remains below it.
        pane_col = match input_position {
            crate::console::editor_settings::TerminalInputPosition::PinToTop => pane_col
                .with_child(input_group)
                .with_child(Box::new(Expanded::new(1.0, output_area))),
            crate::console::editor_settings::TerminalInputPosition::StartAtTop => pane_col
                // Its height is from the last measured input group. When that
                // has grown since (the agent's card opened), the output gives
                // way: the input never leaves the pane. All the space is
                // offered to it first; the filler gets what it leaves.
                .with_child(Box::new(warpui::elements::Shrinkable::new(
                    10_000.0,
                    ConstrainedBox::new(output_area)
                        .with_height(start_at_top_output_h.max(1.0))
                        .finish(),
                )))
                .with_child(input_group)
                .with_child(Box::new(Expanded::new(1.0, {
                    let filler: Box<dyn Element> =
                        EventHandler::new(warpui::elements::Empty::new().finish())
                            .on_left_mouse_down(|event_ctx, _app, _position| {
                                event_ctx.dispatch_typed_action(TerminalAction::FocusOutput);
                                DispatchEventResult::PropagateToParent
                            })
                            .finish();
                    match hist_popover_below {
                        // Floats in the free space under the input, top-anchored.
                        Some(popover) => Box::new(
                            Stack::new().with_child(filler).with_child(
                                Flex::column()
                                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                                    .with_main_axis_size(MainAxisSize::Max)
                                    .with_child(popover)
                                    .with_child(Box::new(Expanded::new(
                                        1.0,
                                        warpui::elements::Empty::new().finish(),
                                    )))
                                    .finish(),
                            ),
                        ),
                        None => filler,
                    }
                }))),
            crate::console::editor_settings::TerminalInputPosition::PinToBottom => pane_col
                .with_child(Box::new(Expanded::new(1.0, output_area)))
                .with_child(input_group),
        };

        let root: Box<dyn Element> = SavePosition::new(
            Container::new(pane_col.finish())
                .with_background_color(theme.pane_surface())
                .finish(),
            &self.pane_save_position_id(),
        )
        .finish();
        let root = self.render_docked_backdrop(root);
        // Uniform ~10% tint over the ENTIRE pane (output + input bar). Added here,
        // before the toast/viewer/confirm-modal overlays below, so those stay
        // crisp and untinted on top of it.
        let root = self.with_terminal_scrim(root);
        let root = self.with_quote_bar(root, app);
        let root = self.with_copied_toast(root);

        // Overlay the commit-error toast if one is pending.
        let root = if let Some((ref title, ref err)) = self.error_toast {
            let toast = self.render_error_toast(title, err, &theme);
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(-12.0, -12.0),
                ParentOffsetBounds::ParentBySize,
                ParentAnchor::BottomRight,
                ChildAnchor::BottomRight,
            );
            Box::new(
                Stack::new()
                    .with_child(root)
                    .with_positioned_child(toast, offset),
            ) as Box<dyn Element>
        } else {
            root
        };

        // Full-size Mermaid diagram viewer overlays the pane when open.
        let root = if let Some((ref path, width, height)) = self.diagram_viewer {
            let viewer =
                self.render_diagram_viewer(path, width, height, self.diagram_viewer_zoom, &theme);
            Box::new(Stack::new().with_child(root).with_child(viewer)) as Box<dyn Element>
        } else {
            root
        };

        // Confirmation guards overlay everything (close-confirm and pending
        // destructive-action modals) — shared with the alt-screen path.
        let root = self.with_open_page(root);
        let root = self.overlay_phone_control(root);
        let root = self.overlay_host_wait(root);
        let root = self.overlay_confirm_modals(root, theme);

        self.wrap_outer_key_handler(root, app, active_ai)
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        self.pane_has_focus = true;
        self.send_focus_csi(true, ctx);
        // Hand focus on to the input inside, if it has one. A full-screen
        // program or running command keeps it right here: asking to focus
        // itself again would queue that request behind any other pending one,
        // and two panes doing so pass focus back and forth forever.
        if focus_ctx.is_self_focused() && !self.keeps_focus_itself(ctx) {
            self.ensure_command_input_focused(ctx);
        }
        ctx.emit(());
        ctx.notify();
    }

    fn on_blur(&mut self, _blur_ctx: &warpui::BlurContext, ctx: &mut ViewContext<Self>) {
        // The command editor normally owns keyboard focus, so leaving this
        // pane arrives as DescendentBlurred. Keep focus only when it moved to
        // another child of this same terminal (e.g. its rich input).
        if self.pane_has_focus(ctx) {
            return;
        }
        self.pane_has_focus = false;
        self.drag_selecting = false;
        self.send_focus_csi(false, ctx);
        ctx.notify();
    }
}
