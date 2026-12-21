//! The Environment summary as a floating card over the main area.
//!
//! The right column is either the docked Environment summary (Home) or the
//! sidebar (Files/Search/Changes/Browser). When the sidebar is already open,
//! the Environment header toggle no longer swaps the column: the summary
//! floats over whatever the main area shows while the sidebar stays put.
//! This module owns the pure toggle decision for the two header buttons and
//! the floating card's rendering (a glass card at the Environment width,
//! anchored top-right of the main area, just left of the sidebar column).
//!
//! The card is a positioned overlay child, so it paints in an overlay layer
//! above the panes. Its opaque fill also makes the presenter report any
//! browser pane it overlaps as covered (the native page is captured/hidden
//! underneath), exactly like the workspace's other menus over the browser.

use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, Element, Empty, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Stack,
};
use warpui::geometry::vector::vec2f;
use warpui::AppContext;
use warpui_core::elements::{DispatchEventResult, EventHandler};
use warpui_core::scene::{CornerRadius, DropShadow, Radius};

use crate::theme::{Theme, HEADER_BAR_HEIGHT, WORKSPACE_PADDING};

use super::environment_panel::{EnvironmentPage, ENVIRONMENT_WIDTH};
use super::{WorkspaceAction, WorkspaceView};

/// Which of the two panel header buttons was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelButton {
    /// Show/hide the Environment summary (PanelTopOpen).
    Overlay,
    /// Show/hide the right sidebar (LayoutRight).
    Sidebar,
}

/// The panel state a toggle decision reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PanelToggleInput {
    /// The right column is open (docked overlay or sidebar).
    pub sidebar_open: bool,
    /// The open column shows the Environment summary itself.
    pub environment_home: bool,
    /// The floating Environment card is open over the main area.
    pub floating: bool,
    /// The docked overlay was showing when the sidebar replaced it, so
    /// closing the sidebar brings the docked overlay back.
    pub overlay_before_sidebar: bool,
    /// Which button was pressed.
    pub button: PanelButton,
}

/// What a panel toggle does. Show*Column outcomes resolve their page
/// (Home, or the sidebar tab's page) at the call site, where opening the
/// column may still defer on workspace trust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelToggleOutcome {
    /// Close only the floating card; the sidebar stays open.
    CloseFloating,
    /// Open the floating card over the main area; the sidebar stays open.
    OpenFloating,
    /// Closing the sidebar brings the docked Environment overlay back.
    RestoreDockedOverlay,
    /// Hide the whole right column.
    HideColumn,
    /// Open/show the column on the Environment summary.
    ShowOverlayColumn,
    /// Open/show the column on the sidebar's current tab page.
    ShowSidebarColumn,
}

/// Decide a header panel toggle from the current panel state.
///
/// The overlay button with the sidebar already open (and showing a sidebar
/// page) floats the summary instead of swapping or closing the column; with
/// the floating card open it closes just the card. The sidebar button
/// closes the column, restoring the docked overlay exactly when it was
/// showing before the sidebar took its place — floating or not.
pub(crate) fn decide_panel_toggle(input: PanelToggleInput) -> PanelToggleOutcome {
    match input.button {
        PanelButton::Overlay => {
            if input.floating {
                PanelToggleOutcome::CloseFloating
            } else if input.sidebar_open && !input.environment_home {
                PanelToggleOutcome::OpenFloating
            } else if input.sidebar_open {
                PanelToggleOutcome::HideColumn
            } else {
                PanelToggleOutcome::ShowOverlayColumn
            }
        }
        PanelButton::Sidebar => {
            if input.sidebar_open && !input.environment_home && input.overlay_before_sidebar {
                PanelToggleOutcome::RestoreDockedOverlay
            } else if input.sidebar_open && !input.environment_home {
                PanelToggleOutcome::HideColumn
            } else {
                PanelToggleOutcome::ShowSidebarColumn
            }
        }
    }
}

impl WorkspaceView {
    /// Whether the floating Environment card shows now: it exists only
    /// over an open sidebar page, never over the docked summary, the
    /// creation screen, or a full-window screen.
    pub(crate) fn environment_float_visible(&self) -> bool {
        self.environment_overlay_floating
            && self.right_panel_visible
            && self.environment_page != EnvironmentPage::Home
            && !self.project_start_visible
            && !self.full_window_screen()
    }

    /// Wrap the workspace in the floating Environment card, when open.
    ///
    /// `right_inset` is the sidebar column's width (tree plus docked
    /// editor): the card's right edge sits that far from the window's
    /// right edge, just left of the column and below the header. A
    /// transparent scrim over the rest of the main area (below the header,
    /// left of the sidebar) closes the card on an outside click without
    /// covering the sidebar or its header, so switching sidebar tabs and
    /// opening files there never close it.
    pub(crate) fn wrap_environment_float(
        &self,
        app: &AppContext,
        theme: &Theme,
        right_inset: f32,
        root: Box<dyn Element>,
    ) -> Box<dyn Element> {
        if !self.environment_float_visible() {
            return root;
        }
        let Some(window) = app.windows().platform_window(self.window_id) else {
            return root;
        };
        let size = window.size();
        let top = HEADER_BAR_HEIGHT + WORKSPACE_PADDING + 8.0;
        let max_inset = (size.x() - ENVIRONMENT_WIDTH - 12.0).max(12.0);
        let inset = if right_inset.is_finite() {
            right_inset.clamp(12.0, max_inset)
        } else {
            12.0
        };
        let available_height = (size.y() - top - 12.0).max(120.0);

        // Only the summary's own bordered card shows: no second card, fill
        // or shadow around it.
        let card = ConstrainedBox::new(self.render_environment_home(app, theme))
            .with_width(ENVIRONMENT_WIDTH)
            .with_max_height(available_height)
            .finish();
        let card = EventHandler::new(card)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();

        let workspace_view_id = self.workspace_view_id;
        let scrim_width = (size.x() - right_inset).max(0.0);
        let scrim_height = (size.y() - top).max(0.0);
        let scrim = EventHandler::new(
            ConstrainedBox::new(
                Container::new(Empty::new().finish())
                    .with_background_color(ColorU::transparent_black())
                    .finish(),
            )
            .with_width(scrim_width)
            .with_height(scrim_height)
            .finish(),
        )
        .on_left_mouse_down(move |event_ctx, _, _| {
            event_ctx.dispatch_typed_action_for(
                workspace_view_id,
                WorkspaceAction::ToggleEnvironmentOverlay,
            );
            DispatchEventResult::StopPropagation
        })
        .on_scroll_wheel(|_, _, _, _, _, _| DispatchEventResult::PropagateToParent)
        .finish();

        let scrim_offset = OffsetPositioning::offset_from_parent(
            vec2f(0.0, top),
            ParentOffsetBounds::WindowByPosition,
            ParentAnchor::TopLeft,
            ChildAnchor::TopLeft,
        );
        let card_offset = OffsetPositioning::offset_from_parent(
            vec2f(-inset, top),
            ParentOffsetBounds::WindowByPosition,
            ParentAnchor::TopRight,
            ChildAnchor::TopRight,
        );
        Stack::new()
            .with_child(root)
            .with_positioned_overlay_child(scrim, scrim_offset)
            .with_positioned_overlay_child(card, card_offset)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(
        sidebar_open: bool,
        environment_home: bool,
        floating: bool,
        overlay_before_sidebar: bool,
        button: PanelButton,
    ) -> PanelToggleOutcome {
        decide_panel_toggle(PanelToggleInput {
            sidebar_open,
            environment_home,
            floating,
            overlay_before_sidebar,
            button,
        })
    }

    #[test]
    fn overlay_button_opens_the_docked_overlay_when_the_column_is_closed() {
        assert_eq!(
            decide(false, false, false, false, PanelButton::Overlay),
            PanelToggleOutcome::ShowOverlayColumn
        );
        assert_eq!(
            decide(false, true, false, false, PanelButton::Overlay),
            PanelToggleOutcome::ShowOverlayColumn
        );
    }

    #[test]
    fn overlay_button_hides_the_column_while_the_docked_overlay_shows() {
        assert_eq!(
            decide(true, true, false, false, PanelButton::Overlay),
            PanelToggleOutcome::HideColumn
        );
    }

    #[test]
    fn overlay_button_floats_over_an_open_sidebar_without_closing_it() {
        assert_eq!(
            decide(true, false, false, false, PanelButton::Overlay),
            PanelToggleOutcome::OpenFloating
        );
        assert_eq!(
            decide(true, false, false, true, PanelButton::Overlay),
            PanelToggleOutcome::OpenFloating
        );
    }

    #[test]
    fn overlay_button_closes_only_the_floating_card() {
        assert_eq!(
            decide(true, false, true, false, PanelButton::Overlay),
            PanelToggleOutcome::CloseFloating
        );
        assert_eq!(
            decide(true, false, true, true, PanelButton::Overlay),
            PanelToggleOutcome::CloseFloating
        );
        // A stale flag with the column closed still just closes the card.
        assert_eq!(
            decide(false, false, true, false, PanelButton::Overlay),
            PanelToggleOutcome::CloseFloating
        );
    }

    #[test]
    fn sidebar_button_shows_the_sidebar_unless_it_is_already_showing() {
        assert_eq!(
            decide(false, true, false, false, PanelButton::Sidebar),
            PanelToggleOutcome::ShowSidebarColumn
        );
        assert_eq!(
            decide(false, false, false, false, PanelButton::Sidebar),
            PanelToggleOutcome::ShowSidebarColumn
        );
        // The docked overlay is showing: opening the sidebar replaces it
        // (and closing the sidebar later restores it).
        assert_eq!(
            decide(true, true, false, false, PanelButton::Sidebar),
            PanelToggleOutcome::ShowSidebarColumn
        );
    }

    #[test]
    fn sidebar_button_restores_the_overlay_it_replaced() {
        assert_eq!(
            decide(true, false, false, true, PanelButton::Sidebar),
            PanelToggleOutcome::RestoreDockedOverlay
        );
        assert_eq!(
            decide(true, false, false, false, PanelButton::Sidebar),
            PanelToggleOutcome::HideColumn
        );
    }

    #[test]
    fn sidebar_button_closes_the_floating_card_with_the_sidebar() {
        // Restores the docked overlay only when it was showing before.
        assert_eq!(
            decide(true, false, true, true, PanelButton::Sidebar),
            PanelToggleOutcome::RestoreDockedOverlay
        );
        assert_eq!(
            decide(true, false, true, false, PanelButton::Sidebar),
            PanelToggleOutcome::HideColumn
        );
    }
}
