//! Agent mode's override of the terminal input position.
//!
//! In agent mode the input is the last line of a conversation, not a prompt
//! above a block list, so it always lays out pinned to the bottom whatever
//! position the person selected. The override is derived on every read from
//! (selected position, agent mode active) and never written back: the saved
//! preference stays exactly as chosen and is restored the moment agent mode
//! ends.
//!
//! The pure functions here are the override and the transition plan between
//! layouts; the `TerminalView` helpers resolve agent mode from the view's
//! state and apply the plan's cleanup. Unit tests at the bottom cover the
//! override and the enter/leave transitions.

use warpui::ViewContext;

use super::terminal_view::TerminalView;
use crate::agent::{DetectedInputType, TabSessionKind};
use crate::console::ai_toolbar::AiTool;
use crate::console::editor_settings::TerminalInputPosition;

/// The position a pane lays out with: agent mode pins the input to the
/// bottom; otherwise the person's selection, untouched.
pub fn effective_input_position(
    selected: TerminalInputPosition,
    agent_mode: bool,
) -> TerminalInputPosition {
    if agent_mode {
        TerminalInputPosition::PinToBottom
    } else {
        selected
    }
}

/// Layout cleanup a switch in or out of agent mode needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputPositionTransition {
    /// Nothing switched: leave the layout alone.
    None,
    /// Entered agent mode: the input is at the bottom now, so follow the
    /// newest output instead of leaving the view scrolled up above it.
    EnteredAgentMode,
    /// Left agent mode back to pin-to-bottom: nothing moves.
    LeftToPinToBottom,
    /// Left agent mode back to start-at-top: re-measure, its rule is top
    /// until output fills the pane, then pinned.
    LeftToStartAtTop,
    /// Left agent mode back to pin-to-top: drop the sticky header (its scan
    /// is chronological) and re-measure.
    LeftToPinToTop,
}

/// The transition between two agent-mode states, under the selected
/// position that a leave restores.
pub fn input_position_transition(
    selected: TerminalInputPosition,
    was_agent_mode: bool,
    agent_mode: bool,
) -> InputPositionTransition {
    match (was_agent_mode, agent_mode) {
        (false, true) => InputPositionTransition::EnteredAgentMode,
        (true, false) => match selected {
            TerminalInputPosition::PinToBottom => InputPositionTransition::LeftToPinToBottom,
            TerminalInputPosition::StartAtTop => InputPositionTransition::LeftToStartAtTop,
            TerminalInputPosition::PinToTop => InputPositionTransition::LeftToPinToTop,
        },
        _ => InputPositionTransition::None,
    }
}

impl TerminalView {
    /// Agent mode: the input belongs to an agent, not a shell prompt.
    ///
    /// Covered: the terminal's own agent input (an agent tab, or `/agent` in
    /// a shell tab), Dragent's agent conversation, a CLI agent's
    /// conversation shown as our chat (or its ACP session), a recognized AI
    /// CLI owning the input panel, and the expanded agent composer. A raw
    /// alt-screen agent TUI never reaches the block-list layout, so it needs
    /// no case here.
    pub(crate) fn agent_input_mode_active(&self) -> bool {
        self.tab_session_kind == TabSessionKind::Agent
            || self.input_config.input_type == DetectedInputType::Agent
            || self.cli_chat_on
            || self.acp_chat.is_some()
            || self.rich_input_active
            || self.cli_agent_owns_input()
    }

    pub(crate) fn cli_agent_owns_input(&self) -> bool {
        self.remote_ai_tool.is_some()
            || self
                .current_running_command
                .as_deref()
                .is_some_and(|command| AiTool::from_command(command).is_some())
    }

    /// Apply the layout cleanup for a switch in or out of agent mode.
    /// Idempotent: the last applied state is remembered on the view, so it
    /// is safe to call from every path that can flip a mode bit.
    pub(crate) fn sync_agent_input_position(&mut self, ctx: &mut ViewContext<Self>) {
        let agent_mode = self.agent_input_mode_active();
        let selected = self.editor_settings.terminal.input_position;
        let transition =
            input_position_transition(selected, self.last_agent_input_mode, agent_mode);
        if transition == InputPositionTransition::None {
            return;
        }
        self.last_agent_input_mode = agent_mode;
        match transition {
            InputPositionTransition::None => {}
            InputPositionTransition::EnteredAgentMode => {
                // The input is at the bottom now: follow the newest output
                // instead of leaving the view scrolled up above it.
                self.sticky_header = None;
                self.sticky_push_offset = 0.0;
                self.pin_to_bottom(ctx);
                self.schedule_viewport_geometry_sync(ctx);
            }
            InputPositionTransition::LeftToPinToBottom => {}
            InputPositionTransition::LeftToStartAtTop => {
                // Content-sized layout: re-measure the pane and input group
                // so the input sits under the content until it fills.
                self.schedule_viewport_geometry_sync(ctx);
                ctx.notify();
            }
            InputPositionTransition::LeftToPinToTop => {
                // Its sticky-header scan is chronological; drop any left over
                // from the previous layout.
                self.sticky_header = None;
                self.sticky_push_offset = 0.0;
                self.schedule_viewport_geometry_sync(ctx);
                ctx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::view::terminal_input_position::{
        available_output_height_px, input_top_offset_px,
    };

    const BOTTOM: TerminalInputPosition = TerminalInputPosition::PinToBottom;
    const START: TerminalInputPosition = TerminalInputPosition::StartAtTop;
    const TOP: TerminalInputPosition = TerminalInputPosition::PinToTop;
    const ALL: [TerminalInputPosition; 3] = [BOTTOM, START, TOP];

    #[test]
    fn agent_mode_pins_to_bottom_whatever_is_selected() {
        for selected in ALL {
            assert_eq!(effective_input_position(selected, true), BOTTOM);
        }
    }

    #[test]
    fn leaving_agent_mode_restores_the_selection() {
        for selected in ALL {
            assert_eq!(effective_input_position(selected, false), selected);
        }
    }

    #[test]
    fn the_override_is_idempotent_and_never_changes_the_selection() {
        for selected in ALL {
            let entered = effective_input_position(selected, true);
            assert_eq!(effective_input_position(entered, true), BOTTOM);
            // The saved preference is untouched: leaving returns to it.
            assert_eq!(effective_input_position(selected, false), selected);
        }
    }

    #[test]
    fn agent_layout_is_the_bottom_layout() {
        let available = available_output_height_px(600.0, 80.0);
        for selected in ALL {
            let position = effective_input_position(selected, true);
            assert_eq!(input_top_offset_px(position, 120.0, available), available);
            assert_eq!(input_top_offset_px(position, 5_000.0, available), available);
        }
    }

    #[test]
    fn leaving_to_start_at_top_keeps_its_top_until_filled_rule() {
        let available = available_output_height_px(600.0, 80.0);
        let position = effective_input_position(START, false);
        assert_eq!(position, START);
        // Short output: the input sits directly under it.
        assert_eq!(input_top_offset_px(position, 120.0, available), 120.0);
        // Output fills the pane: pinned at the bottom from then on.
        assert_eq!(input_top_offset_px(position, 5_000.0, available), available);
    }

    #[test]
    fn entering_agent_mode_plans_a_bottom_pin() {
        for selected in ALL {
            assert_eq!(
                input_position_transition(selected, false, true),
                InputPositionTransition::EnteredAgentMode
            );
        }
    }

    #[test]
    fn leaving_agent_mode_plans_the_selected_layout() {
        assert_eq!(
            input_position_transition(BOTTOM, true, false),
            InputPositionTransition::LeftToPinToBottom
        );
        assert_eq!(
            input_position_transition(START, true, false),
            InputPositionTransition::LeftToStartAtTop
        );
        assert_eq!(
            input_position_transition(TOP, true, false),
            InputPositionTransition::LeftToPinToTop
        );
    }

    #[test]
    fn no_mode_change_is_no_transition() {
        for selected in ALL {
            for agent in [false, true] {
                assert_eq!(
                    input_position_transition(selected, agent, agent),
                    InputPositionTransition::None
                );
            }
        }
    }

    #[test]
    fn an_enter_leave_cycle_ends_where_it_started() {
        for selected in ALL {
            let enter = input_position_transition(selected, false, true);
            assert_eq!(enter, InputPositionTransition::EnteredAgentMode);
            let leave = input_position_transition(selected, true, false);
            let expected = match selected {
                BOTTOM => InputPositionTransition::LeftToPinToBottom,
                START => InputPositionTransition::LeftToStartAtTop,
                TOP => InputPositionTransition::LeftToPinToTop,
            };
            assert_eq!(leave, expected);
            assert_eq!(effective_input_position(selected, false), selected);
        }
    }
}
