//! Open tabs of the right sidebar: which of the five sidebar surfaces are
//! open in this workspace, and which one is active. A fresh workspace opens
//! none (the sidebar body then shows the card grid in `sidebar_empty`); the
//! strip's `+` button and every `SetProjectSidebarTab` add to the list.
//!
//! Display order is the strip order from `sidebar_tab_order` (the saved
//! drag order) filtered to the open set, so drag-reordering keeps working
//! through the existing `MoveSidebarTab` action without this list needing
//! to track positions. Membership here is a set kept in first-opened
//! order; `sanitized` restores that invariant after a restore.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, Hoverable,
    MainAxisAlignment, ParentElement, Text,
};
use warpui::fonts::FamilyId;
use warpui::{EntityId, UpdateView, ViewContext};
use warpui_core::elements::MouseStateHandle;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;
use crate::workspace::{WorkspaceAction, WorkspaceView};

use super::view::ProjectSidebarView;
use super::SidebarTab;

/// Where the sidebar strip's `+` button is saved, so its menu anchors
/// under it (the header new-tab button's `NEW_TAB_BUTTON_POSITION`, for
/// the sidebar strip).
pub(crate) const SIDEBAR_ADD_TAB_POSITION: &str = "sidebar_add_tab_btn";

/// The open set plus the active tab. Serialized with the workspace tab's
/// saved UI state; `#[serde(default)]` keeps older saves (no field)
/// loading as "no tabs open".
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SidebarOpenTabs {
    /// Open tabs, each at most once, in the order they were opened.
    pub open: Vec<SidebarTab>,
    /// The tab on screen; `None` exactly when `open` is empty (or after a
    /// hand-edited save that names none — `sanitized` then picks one).
    pub active: Option<SidebarTab>,
}

impl SidebarOpenTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self, tab: SidebarTab) -> bool {
        self.open.contains(&tab)
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Open `tab` (once) and make it active. The one entry point every
    /// "show this sidebar destination" flow goes through.
    pub fn open_tab(&mut self, tab: SidebarTab) {
        if !self.is_open(tab) {
            self.open.push(tab);
        }
        self.active = Some(tab);
    }

    /// Close `tab`. When it was active, its neighbour takes over: the next
    /// open tab after it in `display_order`, else the previous one, else
    /// any remaining open tab. Closing the last tab leaves `active` as
    /// `None` (the empty state). Returns the active tab afterwards.
    pub fn close_tab(
        &mut self,
        tab: SidebarTab,
        display_order: &[SidebarTab],
    ) -> Option<SidebarTab> {
        let was_active = self.active == Some(tab);
        self.open.retain(|open| *open != tab);
        if self.open.is_empty() {
            self.active = None;
            return None;
        }
        let active_missing = self
            .active
            .is_none_or(|active| !self.open.contains(&active));
        if was_active || active_missing {
            let neighbour = display_order
                .iter()
                .position(|shown| *shown == tab)
                .and_then(|pos| {
                    display_order[pos + 1..]
                        .iter()
                        .find(|shown| self.open.contains(shown))
                        .or_else(|| {
                            display_order[..pos]
                                .iter()
                                .rev()
                                .find(|shown| self.open.contains(shown))
                        })
                        .copied()
                })
                .or_else(|| self.open.first().copied());
            self.active = neighbour;
        }
        self.active
    }

    /// Deduplicated, with an active tab that is actually open.
    pub fn sanitized(&self) -> Self {
        let mut open: Vec<SidebarTab> = Vec::with_capacity(self.open.len());
        for tab in &self.open {
            if !open.contains(tab) {
                open.push(*tab);
            }
        }
        let active = match self.active {
            Some(active) if open.contains(&active) => Some(active),
            _ => open.last().copied(),
        };
        Self { open, active }
    }
}

/// The strip's display order for the open set: the saved drag order,
/// filtered to open tabs.
pub(crate) fn ordered_open_tabs(
    open: &SidebarOpenTabs,
    saved_order: &[SidebarTab],
) -> Vec<SidebarTab> {
    super::sidebar_tab_order(saved_order)
        .into_iter()
        .filter(|tab| open.is_open(*tab))
        .collect()
}

/// Mouse-state key of a tab's chip (stable across renders).
pub(crate) fn sidebar_tab_key(tab: SidebarTab) -> &'static str {
    match tab {
        SidebarTab::Files => "sidebar_tab_files",
        SidebarTab::Search => "sidebar_tab_search",
        SidebarTab::SourceControl => "sidebar_tab_git",
        SidebarTab::Review => "sidebar_tab_review",
        SidebarTab::Browser => "sidebar_tab_browser",
    }
}

/// The strip chip's label.
pub(crate) fn sidebar_tab_label(tab: SidebarTab) -> String {
    match tab {
        SidebarTab::Files => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.files", "Files"),
        SidebarTab::Search => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.search", "Search"),
        SidebarTab::SourceControl => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.changes", "Changes"),
        SidebarTab::Review => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.review-tab", "Review"),
        SidebarTab::Browser => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.browser", "Browser"),
    }
}

/// The label used by the empty-state cards and the `+` menu.
pub(crate) fn sidebar_tab_card_label(tab: SidebarTab) -> String {
    match tab {
        SidebarTab::Search => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.search-files", "Search Files"),
        other => sidebar_tab_label(other),
    }
}

/// The icon every surface of a tab (chip, card, menu row) uses.
pub(crate) fn sidebar_tab_icon(tab: SidebarTab) -> AppIcon {
    match tab {
        SidebarTab::Files => AppIcon::Folder,
        SidebarTab::Search => AppIcon::Search,
        SidebarTab::SourceControl => AppIcon::GitBranch,
        SidebarTab::Review => AppIcon::PullRequest,
        SidebarTab::Browser => AppIcon::Globe,
    }
}

impl ProjectSidebarView {
    /// Mirror the workspace's open-tab list into this view (which owns the
    /// body rendering): the empty list shows the card grid, and a present
    /// active tab selects that surface.
    pub(crate) fn set_open_sidebar_tabs(
        &mut self,
        open: Vec<SidebarTab>,
        active: Option<SidebarTab>,
        ctx: &mut ViewContext<Self>,
    ) {
        let changed = self.open_sidebar_tabs != open;
        self.open_sidebar_tabs = open;
        let active_changed = active.is_some_and(|tab| self.sidebar_tab != tab);
        if let Some(tab) = active {
            self.sidebar_tab = tab;
        }
        if changed || active_changed {
            ctx.notify();
        }
    }
}

impl WorkspaceView {
    /// Push the live open-tab list into the sidebar view that renders the
    /// body. Called wherever the list changes and after a workspace-tab
    /// restore installs a parked surface's list.
    pub(crate) fn sync_sidebar_open_tabs(&self, ctx: &mut ViewContext<Self>) {
        let open = self.sidebar_open_tabs.open.clone();
        let active = self.sidebar_open_tabs.active;
        ctx.update_view(&self.project_sidebar_view, move |view, view_ctx| {
            view.set_open_sidebar_tabs(open, active, view_ctx);
        });
    }
}

/// The strip's `+` button, built like the header's new-tab button: a
/// bordered square after the (scrollable) chips, outside their scroll
/// state, so it stays pinned before the expand button while the chips
/// scroll underneath. Opens the add-tab menu below it.
pub(crate) fn render_sidebar_add_tab_button(
    theme: &Theme,
    workspace_view_id: EntityId,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    Box::new(
        Hoverable::new(mouse_state, move |state| {
            let hovered = state.is_hovered();
            let color = if hovered {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            ConstrainedBox::new(
                Container::new(Align::new(render_icon(AppIcon::Plus, color, 13.0)).finish())
                    .with_background_color(if hovered {
                        theme.surface_2()
                    } else {
                        ColorU::transparent_black()
                    })
                    .with_border(Border::all(1.0).with_border_color(if hovered {
                        theme.accent
                    } else {
                        theme.button_border()
                    }))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                    .finish(),
            )
            .with_width(26.0)
            .with_height(26.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(
                workspace_view_id,
                WorkspaceAction::ToggleSidebarTabMenu,
            );
        }),
    )
}

/// One row of the add-tab menu: the same card language as the header
/// new-tab menu's rows, with a check (and dimmed label) for a tab that is
/// already open — clicking it just switches to that tab.
fn sidebar_tab_menu_row(
    tab: SidebarTab,
    is_open: bool,
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    let theme = *theme;
    let label = sidebar_tab_card_label(tab);
    Hoverable::new(mouse_state, move |state| {
        let mark_color = if is_open {
            theme.sub_text()
        } else {
            theme.main_text()
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                ConstrainedBox::new(
                    Align::new(render_icon(sidebar_tab_icon(tab), mark_color, 14.0)).finish(),
                )
                .with_width(16.0)
                .with_height(16.0)
                .finish(),
            )
            .with_child(
                Text::new(label.to_string(), ui, crate::theme::type_scale::body())
                    .with_color(if is_open {
                        theme.sub_text()
                    } else {
                        theme.main_text()
                    })
                    .soft_wrap(false)
                    .finish(),
            );
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                .with_child(row.finish())
                .with_child(if is_open {
                    ConstrainedBox::new(
                        Align::new(render_icon(AppIcon::Check, theme.sub_text(), 13.0)).finish(),
                    )
                    .with_width(16.0)
                    .with_height(16.0)
                    .finish()
                } else {
                    ConstrainedBox::new(warpui::elements::Empty::new().finish())
                        .with_width(16.0)
                        .with_height(16.0)
                        .finish()
                })
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(
            workspace_view_id,
            WorkspaceAction::SetProjectSidebarTab { tab },
        );
    })
    .finish()
}

/// The `+` menu: every sidebar destination, open ones checked. Built on
/// the app's shared menu card, like the new-tab picker.
pub(crate) fn render_sidebar_tab_menu(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    open_tabs: &SidebarOpenTabs,
) -> Box<dyn Element> {
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0);
    for tab in SidebarTab::ALL {
        let mouse = mouse_states
            .borrow_mut()
            .entry(format!("sidebar_tab_menu_{}", sidebar_tab_key(tab)))
            .or_default()
            .clone();
        col = col.with_child(sidebar_tab_menu_row(
            tab,
            open_tabs.is_open(tab),
            workspace_view_id,
            theme,
            ui,
            mouse,
        ));
    }
    crate::workspace::project_prompt::menu_card(theme, col.finish(), 220.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use SidebarTab::*;

    #[test]
    fn opening_a_tab_adds_it_once_and_activates_it() {
        let mut tabs = SidebarOpenTabs::new();
        assert!(tabs.is_empty());
        assert_eq!(tabs.active, None);
        tabs.open_tab(Files);
        tabs.open_tab(SourceControl);
        // Opening again only switches; the set keeps one entry.
        tabs.open_tab(Files);
        assert_eq!(tabs.open, vec![Files, SourceControl]);
        assert_eq!(tabs.active, Some(Files));
    }

    #[test]
    fn closing_the_active_tab_activates_the_next_neighbour() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Files);
        tabs.open_tab(SourceControl);
        tabs.open_tab(Review);
        tabs.open_tab(SourceControl);
        let display = vec![Files, SourceControl, Review];
        assert_eq!(tabs.close_tab(SourceControl, &display), Some(Review));
        assert_eq!(tabs.open, vec![Files, Review]);
    }

    #[test]
    fn closing_the_last_tab_in_the_strip_activates_the_previous() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Files);
        tabs.open_tab(Review);
        let display = vec![Files, Review];
        assert_eq!(tabs.close_tab(Review, &display), Some(Files));
    }

    #[test]
    fn closing_a_background_tab_keeps_the_active_one() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Files);
        tabs.open_tab(Search);
        let display = vec![Files, Search];
        assert_eq!(tabs.close_tab(Search, &display), Some(Files));
        assert_eq!(tabs.open, vec![Files]);
    }

    #[test]
    fn closing_the_last_open_tab_leaves_the_list_empty() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Browser);
        assert_eq!(tabs.close_tab(Browser, &[Browser]), None);
        assert!(tabs.is_empty());
        assert_eq!(tabs.active, None);
    }

    #[test]
    fn closing_a_tab_that_is_not_open_changes_nothing() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Files);
        assert_eq!(tabs.close_tab(Review, &SidebarTab::ALL), Some(Files));
        assert_eq!(tabs.open, vec![Files]);
    }

    #[test]
    fn missing_fields_load_as_no_open_tabs() {
        // A save from before open tabs existed has neither field.
        let tabs: SidebarOpenTabs = serde_json::from_str("{}").unwrap();
        assert!(tabs.is_empty());
        assert_eq!(tabs.active, None);
        let partial: SidebarOpenTabs =
            serde_json::from_str(r#"{"open":["Files","Browser","Files"]}"#).unwrap();
        let restored = partial.sanitized();
        assert_eq!(restored.open, vec![Files, Browser]);
        assert_eq!(restored.active, Some(Browser));
    }

    #[test]
    fn round_trip_keeps_open_set_and_active() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Search);
        tabs.open_tab(Browser);
        tabs.open_tab(Search);
        let json = serde_json::to_string(&tabs).unwrap();
        let restored: SidebarOpenTabs = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, tabs);
    }

    #[test]
    fn display_order_is_the_saved_order_filtered_to_open() {
        let mut tabs = SidebarOpenTabs::new();
        tabs.open_tab(Browser);
        tabs.open_tab(Files);
        assert_eq!(ordered_open_tabs(&tabs, &[]), vec![Files, Browser]);
        assert_eq!(
            ordered_open_tabs(&tabs, &[Browser, Review, Files]),
            vec![Browser, Files]
        );
    }
}
