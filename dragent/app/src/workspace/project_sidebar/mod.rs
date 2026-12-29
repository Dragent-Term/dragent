pub(crate) mod detect;
mod document_tools;
mod model;
mod sidebar_actions;
mod sidebar_construct;
pub(crate) mod sidebar_diff_comments;
mod sidebar_line_comments;
mod sidebar_document;
mod sidebar_documents;
mod sidebar_empty;
mod sidebar_explorer;
mod sidebar_find;
#[cfg(test)]
pub(crate) use sidebar_explorer::render_documents_section;
mod sidebar_gitdiff_file;
mod sidebar_gitdiff_multi;
mod sidebar_githistory;
mod sidebar_githistory_fetch;
pub(crate) use sidebar_githistory::{render_sidebar_tab_header, render_sidebar_tab_row};
mod sidebar_gitstatus;
pub(crate) mod sidebar_open_tabs;
mod sidebar_panels;
mod sidebar_repositories;
mod sidebar_review;
mod sidebar_search;
pub(crate) use sidebar_search::render_project_search_multi;
mod sidebar_search_panel;
mod view;

pub use document_tools::DocumentAction;
pub use crate::console::git_status::GitStatus;
pub(crate) use detect::find_git_root;
pub use model::{
    BlockSnapshot, ProjectSidebarModel, ReviewCheck, ReviewCheckStatus, ReviewComment,
    ReviewPrState, ReviewPullRequest, SidebarEvent,
};
pub(crate) use sidebar_documents::render_buffer_search_bar;
pub(crate) use sidebar_open_tabs::{
    ordered_open_tabs, render_sidebar_add_tab_button, render_sidebar_tab_menu, SidebarOpenTabs,
    SIDEBAR_ADD_TAB_POSITION,
};
pub use view::{LanguageLocationItem, ProjectSidebarView};

use warpui::EntityId;

/// Which surface the right sidebar is showing. The sidebar is the workspace's
/// primary dock, so it hosts both the file explorer and the source-control
/// workspace behind one tab strip — the same information hierarchy VS Code
/// uses for its explorer/scm switch, without a second dock column.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum SidebarTab {
    #[default]
    Files,
    Search,
    SourceControl,
    Review,
    /// Web pages, with their own tabs under the address bar.
    Browser,
}

impl SidebarTab {
    /// Every tab, in the order the strip shows them before anyone drags one.
    pub const ALL: [SidebarTab; 5] = [
        SidebarTab::Files,
        SidebarTab::Search,
        SidebarTab::SourceControl,
        SidebarTab::Review,
        SidebarTab::Browser,
    ];
}

/// The tabs in the order the person arranged them: the saved order first,
/// then any tab it doesn't name (a new one, or a hand-edited file) in its
/// usual place. Each tab appears once.
pub(crate) fn sidebar_tab_order(saved: &[SidebarTab]) -> Vec<SidebarTab> {
    let mut order: Vec<SidebarTab> = Vec::with_capacity(SidebarTab::ALL.len());
    for tab in saved.iter().chain(SidebarTab::ALL.iter()) {
        if !order.contains(tab) {
            order.push(*tab);
        }
    }
    order
}

/// `order` with `source` moved to where `target` is: dragged right it lands
/// after the target, dragged left before it.
pub(crate) fn move_sidebar_tab(
    order: &[SidebarTab],
    source: SidebarTab,
    target: SidebarTab,
) -> Vec<SidebarTab> {
    let mut order = sidebar_tab_order(order);
    let (Some(from), Some(to)) = (
        order.iter().position(|tab| *tab == source),
        order.iter().position(|tab| *tab == target),
    ) else {
        return order;
    };
    if from != to {
        let moved = order.remove(from);
        order.insert(to.min(order.len()), moved);
    }
    order
}

/// One git repository of a workspace that holds several.
#[derive(Clone)]
pub struct GitPanelRepository {
    pub name: String,
    pub root: std::path::PathBuf,
    pub model: warpui::ModelHandle<crate::git_status::GitRepoStatusModel>,
}

/// Live wiring for the sidebar's source-control panel. The git status model
/// is owned by the active terminal session (single source of truth), falling
/// back to a workspace-owned model in folder-only state; the panel reads it
/// at render time and subscribes to it so diagnostics and file states update
/// the moment the model refreshes.
#[derive(Clone, Default)]
pub struct GitPanelState {
    pub git_model: Option<warpui::ModelHandle<crate::git_status::GitRepoStatusModel>>,
    /// Active session that owns the git model — panel actions dispatch here.
    /// `None` in folder-only state, where actions route to the workspace.
    pub terminal_view_id: Option<EntityId>,
    /// Session cwd — branch listing and diff commands run against it.
    pub cwd: Option<std::path::PathBuf>,
    /// Two-click discard confirm without a terminal: armed path (or group
    /// key) plus arming time. Rendered as "click again to confirm".
    pub armed_discard: Option<(String, std::time::Instant)>,
    /// The workspace's git repositories in project order when it holds two
    /// or more, else empty. The fields above are then the active one's.
    pub repositories: Vec<GitPanelRepository>,
}

#[cfg(test)]
mod tab_order_tests {
    use super::{move_sidebar_tab, sidebar_tab_order, SidebarTab::*};

    #[test]
    fn a_partial_saved_order_keeps_every_tab_once() {
        assert_eq!(
            sidebar_tab_order(&[Browser, Files, Browser]),
            vec![Browser, Files, Search, SourceControl, Review]
        );
    }

    #[test]
    fn a_dragged_tab_lands_where_it_was_dropped() {
        // Right: after the target. Left: before it.
        assert_eq!(
            move_sidebar_tab(&[], Files, Review),
            vec![Search, SourceControl, Review, Files, Browser]
        );
        assert_eq!(
            move_sidebar_tab(&[], Browser, Search),
            vec![Files, Browser, Search, SourceControl, Review]
        );
    }
}
