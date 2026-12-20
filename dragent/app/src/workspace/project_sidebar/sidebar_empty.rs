//! The sidebar's empty state: no tab is open, so the body shows a centred
//! grid of cards, one per destination. Clicking a card opens that tab.
//!
//! The grid is built from fixed-size cards (116×92) in a centred column —
//! never `Expanded` children in an unbounded flex, which crashed layout
//! in an earlier version of this surface.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Text,
};
use warpui::fonts::FamilyId;
use warpui::EntityId;
use warpui_core::elements::MouseStateHandle;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::render_icon;
use crate::theme::Theme;
use crate::workspace::WorkspaceAction;

use super::sidebar_open_tabs::{sidebar_tab_card_label, sidebar_tab_icon, sidebar_tab_key};
use super::SidebarTab;

const CARD_WIDTH: f32 = 116.0;
const CARD_HEIGHT: f32 = 92.0;
const GRID_GAP: f32 = 12.0;

/// Card order: Files, Changes, Review, Search Files, Browser.
const CARD_TABS: [SidebarTab; 5] = [
    SidebarTab::Files,
    SidebarTab::SourceControl,
    SidebarTab::Review,
    SidebarTab::Search,
    SidebarTab::Browser,
];

fn empty_state_card(
    tab: SidebarTab,
    workspace_view_id: EntityId,
    ui: FamilyId,
    theme: &Theme,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered();
        let icon_color = if hovered {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let content = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(8.0)
            .with_child(render_icon(sidebar_tab_icon(tab), icon_color, 22.0))
            .with_child(
                Text::new(
                    sidebar_tab_card_label(tab).to_string(),
                    ui,
                    crate::theme::type_scale::body(),
                )
                .with_color(if hovered {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .soft_wrap(false)
                .finish(),
            )
            .finish();
        ConstrainedBox::new(
            Container::new(content)
                .with_background_color(if hovered {
                    theme.surface_2()
                } else {
                    theme.surface_1()
                })
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .finish(),
        )
        .with_width(CARD_WIDTH)
        .with_height(CARD_HEIGHT)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _app, _pos| {
        ctx.dispatch_typed_action_for(
            workspace_view_id,
            WorkspaceAction::SetProjectSidebarTab { tab },
        );
    })
    .finish()
}

/// Centred card grid for a sidebar with no open tabs.
pub(crate) fn render_sidebar_empty_state(
    workspace_view_id: EntityId,
    ui: FamilyId,
    theme: &Theme,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(GRID_GAP);
    for pair in CARD_TABS.chunks(2) {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(GRID_GAP);
        for tab in pair {
            let mouse = mouse_states
                .borrow_mut()
                .entry(format!("sidebar_empty_{}", sidebar_tab_key(*tab)))
                .or_default()
                .clone();
            row = row.with_child(empty_state_card(
                *tab,
                workspace_view_id,
                ui,
                theme,
                mouse,
            ));
        }
        rows = rows.with_child(row.finish());
    }
    // One column, centred both ways, holding only fixed-width rows: the
    // grid measures 2 × 116 + 12 px wide however wide the sidebar is.
    let grid = ConstrainedBox::new(rows.finish())
        .with_width(CARD_WIDTH * 2.0 + GRID_GAP)
        .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_alignment(MainAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(grid)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::CARD_TABS;
    use crate::workspace::project_sidebar::SidebarTab;

    #[test]
    fn every_destination_has_exactly_one_card() {
        assert_eq!(CARD_TABS.len(), SidebarTab::ALL.len());
        for tab in SidebarTab::ALL {
            assert_eq!(CARD_TABS.iter().filter(|card| **card == tab).count(), 1);
        }
    }
}
